use crate::agent::{self, xml};
use crate::ctx::Ctx;
use crate::remote;
use crate::runner::SUDO;
use crate::state::State;
use crate::system::{Output, System};
use crate::ui::{self, Mark};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub const LABEL: &str = "dev.heimr.background";
pub const TICK: u64 = 60;
const UNLOAD_TRIES: usize = 5;
const UNLOAD_PAUSE_MS: u64 = 1000;

pub fn plist_path() -> PathBuf {
    PathBuf::from(format!("/Library/LaunchDaemons/{LABEL}.plist"))
}

fn answer(sys: &dyn System, cmd: &str, args: &[&str]) -> Option<String> {
    sys.run(cmd, args)
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str().trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn console_user(sys: &dyn System) -> Option<String> {
    answer(sys, "stat", &["-f", "%Su", "/dev/console"])
}

pub fn account(sys: &dyn System) -> Option<String> {
    answer(sys, "id", &["-un"])
}

pub fn session_here(sys: &dyn System) -> Option<bool> {
    Some(console_user(sys)? == account(sys)?)
}

fn last_run(ctx: &Ctx) -> u64 {
    let path = agent::earlier_log(ctx, agent::REPORT);
    ctx.sys
        .read(&path)
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["at"].as_u64())
        .unwrap_or(0)
}

fn run_due(ctx: &Ctx) -> bool {
    let every = agent::installed_interval(ctx)
        .or(ctx.config.root.automation.interval)
        .unwrap_or(900)
        .max(TICK);
    !agent::within(last_run(ctx), agent::now(), every)
}

fn request_waits(ctx: &Ctx) -> Result<bool> {
    let grant = remote::load_grant(ctx)?;
    if grant.is_some() && remote::direct::waits(ctx) {
        return Ok(true);
    }
    match grant {
        Some(grant) if grant.poll > 0 => remote::request_due(ctx),
        _ => Ok(false),
    }
}

pub fn tick(ctx: &mut Ctx, state: &mut State) -> Result<i32> {
    agent::trim_stream(ctx, "background.out")?;
    agent::trim_stream(ctx, "background.err")?;
    if console_user(ctx.sys).as_deref() != Some("root") {
        return Ok(0);
    }
    ctx.no_session = true;
    let policy = agent::load_policy(ctx).ok();
    if let Some(ssh) = policy.and_then(|p| agent::own_ssh_command(ctx, &p)) {
        ctx.sys.set_env(agent::GIT_SSH, &ssh);
    }
    let waiting = match request_waits(ctx) {
        Ok(w) => w,
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            false
        }
    };
    if !waiting && !run_due(ctx) {
        return Ok(0);
    }
    agent::run(ctx, state, true)
}

pub fn daemon_plist(ctx: &Ctx, binary: &str, user: &str) -> Result<String> {
    let policy = agent::load_policy(ctx)?;
    let dir = agent::log_dir(ctx);
    let machine = agent::name_words(ctx);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>UserName</key><string>{user}</string>
  <key>ProgramArguments</key>
  <array><string>{bin}</string><string>--repo</string><string>{repo}</string>{machine}<string>--state</string><string>{state}</string><string>agent</string><string>tick</string></array>
  <key>StartInterval</key><integer>{TICK}</integer>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>{out}</string>
  <key>StandardErrorPath</key><string>{err}</string>
  <key>EnvironmentVariables</key>
  <dict><key>HOME</key><string>{home}</string><key>USER</key><string>{user}</string><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>{cargo}{git}</dict>
</dict>
</plist>
"#,
        user = xml(user),
        bin = xml(binary),
        repo = xml(&agent::absolute(&ctx.repo).to_string_lossy()),
        state = xml(&agent::absolute(&ctx.state_path).to_string_lossy()),
        cargo = agent::cargo_env_entry(ctx),
        out = xml(&dir.join("background.out").to_string_lossy()),
        err = xml(&dir.join("background.err").to_string_lossy()),
        home = xml(&ctx.home.to_string_lossy()),
        git = agent::git_env_entry(ctx, &policy),
    ))
}

fn as_root(ctx: &Ctx, args: &[&str]) -> Result<Output> {
    let mut all = vec!["-n"];
    all.extend_from_slice(args);
    ctx.sys.run(SUDO, &all)
}

fn written(ctx: &Ctx, plist: &str) -> Result<Option<String>> {
    let path = plist_path().to_string_lossy().into_owned();
    let wrote = ctx
        .sys
        .run_input(SUDO, &["-n", "/usr/bin/tee", &path], plist.as_bytes())?;
    if !wrote.ok() {
        return Ok(Some(format!(
            "writing {path} failed: {}",
            wrote.stderr.trim()
        )));
    }
    for step in [
        ["/usr/sbin/chown", "root:wheel", path.as_str()],
        ["/bin/chmod", "644", path.as_str()],
    ] {
        let out = as_root(ctx, &step)?;
        if !out.ok() {
            return Ok(Some(format!(
                "{} failed: {}",
                step.join(" "),
                out.stderr.trim()
            )));
        }
    }
    let target = format!("system/{LABEL}");
    let _ = as_root(ctx, &["/bin/launchctl", "bootout", &target]);
    let loaded = as_root(ctx, &["/bin/launchctl", "bootstrap", "system", &path])?;
    Ok((!loaded.ok()).then(|| format!("launchctl bootstrap failed: {}", loaded.stderr.trim())))
}

pub fn install(ctx: &Ctx, binary: &str) -> Result<i32> {
    if !ctx.sys.exists(&agent::policy_path(ctx)) {
        bail!("run heimr agent install first; the background agent runs that agent while no user is logged in");
    }
    let Some(user) = account(ctx.sys) else {
        bail!("cannot read the name of this account (id -un)");
    };
    if let Some(other) = other_account(ctx) {
        bail!("the background agent of this Mac belongs to the account {other}, and a Mac has only one; heimr agent uninstall in that account removes it");
    }
    let plist = daemon_plist(ctx, binary, &user)?;
    if !ctx.terminal {
        bail!("installing the background agent in /Library/LaunchDaemons needs administrator rights, which heimr asks for only in a terminal; run the command again there");
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "installing the background agent in /Library/LaunchDaemons needs administrator rights",
    );
    if !rights.held() {
        bail!("the background agent needs administrator rights, and none were given");
    }
    let before = agent::owner_elsewhere(ctx, &plist_path());
    if let Some(why) = written(ctx, &plist)? {
        ui::done(Mark::Fail, &why);
        return Ok(1);
    }
    if let Some(repo) = before {
        ui::warn(&format!(
            "the background agent worked for {} until now and works for this repository from now on",
            ui::tilde(&ctx.home, Path::new(&repo))
        ));
    }
    ui::done(
        Mark::Ok,
        &format!("Background agent installed: {LABEL} checks every {TICK} s and runs the agent as {user} while no user is logged in at the screen."),
    );
    Ok(0)
}

pub fn renew(ctx: &Ctx) -> Result<Option<String>> {
    let installed = agent::Installed::read(ctx, &plist_path());
    let Some(binary) = installed.and_then(|i| i.words.into_iter().next()) else {
        return Ok(None);
    };
    let Some(user) = account(ctx.sys) else {
        return Ok(Some("cannot read the name of this account (id -un)".into()));
    };
    let plist = daemon_plist(ctx, &binary, &user)?;
    let rights = crate::runner::Rights::ask(
        ctx,
        "giving the background agent in /Library/LaunchDaemons the new name needs administrator rights",
    );
    if !rights.held() {
        return Ok(Some("no administrator rights were given".into()));
    }
    written(ctx, &plist)
}

pub fn other_account(ctx: &Ctx) -> Option<String> {
    let user = agent::Installed::read(ctx, &plist_path())?.user?;
    let known = |name: &str| ctx.sys.run("id", &["-u", name]).is_ok_and(|o| o.ok());
    (account(ctx.sys)? != user && known(&user)).then_some(user)
}

fn owner_elsewhere(ctx: &Ctx) -> Option<String> {
    match other_account(ctx) {
        Some(user) => Some(format!("the account {user}")),
        None => agent::owner_elsewhere(ctx, &plist_path()),
    }
}

pub fn installed(ctx: &Ctx) -> bool {
    ctx.sys.exists(&plist_path()) && owner_elsewhere(ctx).is_none()
}

pub fn loaded(ctx: &Ctx) -> bool {
    let target = format!("system/{LABEL}");
    let shown = crate::launchd::ask(ctx.sys, &["print", &target]);
    shown.is_ok_and(|o| o.ok())
}

pub fn runs(ctx: &Ctx) -> bool {
    installed(ctx) && loaded(ctx)
}

pub const NOT_LOADED: &str = "The background agent is installed, but launchd has not loaded it";

pub const OUTDATED: &str = "The background agent was installed with other settings than the agent";
pub const RENEW: &str = "heimr agent install --background";

pub fn outdated(ctx: &Ctx) -> bool {
    let agent = agent::Installed::read(ctx, &agent::plist_path(ctx));
    let daemon = agent::Installed::read(ctx, &plist_path());
    let (Some(agent), Some(daemon)) = (agent, daemon) else {
        return false;
    };
    let differs = !agent.acts_like(ctx, &daemon)
        || (daemon.is_named() && !agent.is_named())
        || (agent.git_ssh.is_none() && daemon.git_ssh.is_some());
    differs && other_account(ctx).is_none()
}

pub fn tell_outdated(ctx: &Ctx) {
    if outdated(ctx) {
        ui::warn(OUTDATED);
        ui::hint(
            RENEW,
            "installs it again with the settings of the agent; needs administrator rights",
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Gone,
    Stays,
    StillLoaded,
}

pub fn uninstall(ctx: &Ctx, going: &[&Ctx]) -> Result<Removal> {
    if !ctx.sys.exists(&plist_path()) {
        return Ok(if loaded(ctx) {
            Removal::StillLoaded
        } else {
            Removal::Gone
        });
    }
    if let Some(owner) = owner_elsewhere(ctx) {
        if other_account(ctx).is_some() || !agent::goes_along(&plist_path(), going) {
            ui::note(&format!(
                "the background agent on this Mac belongs to {owner} and remains installed"
            ));
        }
        return Ok(Removal::Gone);
    }
    if !ctx.terminal {
        ui::warn(&format!(
            "{} remains, because removing it needs administrator rights; heimr agent uninstall in a terminal removes it",
            plist_path().display()
        ));
        return Ok(Removal::Stays);
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "removing the background agent from /Library/LaunchDaemons needs administrator rights",
    );
    if !rights.held() {
        ui::warn("the background agent remains, because no administrator rights were given");
        return Ok(Removal::Stays);
    }
    let _ = as_root(
        ctx,
        &["/bin/launchctl", "bootout", &format!("system/{LABEL}")],
    );
    let path = plist_path().to_string_lossy().into_owned();
    let gone = as_root(ctx, &["/bin/rm", "-f", &path])?;
    if !gone.ok() {
        ui::warn(&format!("removing {path} failed: {}", gone.stderr.trim()));
        return Ok(Removal::Stays);
    }
    if !unloaded(ctx) {
        return Ok(Removal::StillLoaded);
    }
    ui::mark(Mark::Ok, "Background agent removed");
    Ok(Removal::Gone)
}

fn unloaded(ctx: &Ctx) -> bool {
    for _ in 0..UNLOAD_TRIES {
        if !loaded(ctx) {
            return true;
        }
        ctx.sys.pause(UNLOAD_PAUSE_MS);
    }
    !loaded(ctx)
}
