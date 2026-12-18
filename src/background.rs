use crate::agent::{self, xml};
use crate::ctx::Ctx;
use crate::remote;
use crate::runner::SUDO;
use crate::state::State;
use crate::system::{Output, System};
use crate::ui::{self, Mark};
use anyhow::{bail, Result};
use std::path::PathBuf;

pub const LABEL: &str = "dev.heimr.background";
pub const TICK: u64 = 60;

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
    let path = agent::log_dir(ctx).join("report.json");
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
    agent::now().saturating_sub(last_run(ctx)) >= every
}

pub fn tick(ctx: &mut Ctx, state: &mut State) -> Result<i32> {
    agent::trim_stream(ctx, "background.out")?;
    agent::trim_stream(ctx, "background.err")?;
    if console_user(ctx.sys).as_deref() != Some("root") {
        return Ok(0);
    }
    ctx.no_session = true;
    let waiting = match remote::request_due(ctx) {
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
    let machine = if ctx.machine_explicit {
        format!(
            "<string>--machine</string><string>{}</string>",
            xml(&ctx.machine)
        )
    } else {
        String::new()
    };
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
  <dict><key>HOME</key><string>{home}</string><key>USER</key><string>{user}</string><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>{git}</dict>
</dict>
</plist>
"#,
        user = xml(user),
        bin = xml(binary),
        repo = xml(&ctx.repo.to_string_lossy()),
        state = xml(&ctx.state_path.to_string_lossy()),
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
        bail!("run heimr agent install first; the background agent runs that agent while nobody is logged in");
    }
    let Some(user) = account(ctx.sys) else {
        bail!("cannot read the name of this account (id -un)");
    };
    let plist = daemon_plist(ctx, binary, &user)?;
    if !ctx.terminal {
        bail!("installing the background agent in /Library/LaunchDaemons needs administrator rights, which heimr asks for only in a terminal; run the command again there");
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "the background agent goes to /Library/LaunchDaemons and needs administrator rights",
    );
    if !rights.held() {
        bail!("the background agent needs administrator rights, and none were given");
    }
    if let Some(why) = written(ctx, &plist)? {
        ui::done(Mark::Fail, &why);
        return Ok(1);
    }
    ui::done(
        Mark::Ok,
        &format!("Background agent installed: {LABEL} checks every {TICK} s and runs the agent as {user} while nobody is logged in at the screen."),
    );
    Ok(0)
}

pub fn installed(ctx: &Ctx) -> bool {
    ctx.sys.exists(&plist_path())
}

pub fn uninstall(ctx: &Ctx) -> Result<bool> {
    if !installed(ctx) {
        return Ok(true);
    }
    if !ctx.terminal {
        ui::warn(&format!(
            "{} stays, because removing it needs administrator rights; heimr agent uninstall in a terminal removes it",
            plist_path().display()
        ));
        return Ok(false);
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "removing the background agent from /Library/LaunchDaemons needs administrator rights",
    );
    if !rights.held() {
        ui::warn("the background agent stays, because no administrator rights were given");
        return Ok(false);
    }
    let _ = as_root(
        ctx,
        &["/bin/launchctl", "bootout", &format!("system/{LABEL}")],
    );
    let path = plist_path().to_string_lossy().into_owned();
    let gone = as_root(ctx, &["/bin/rm", "-f", &path])?;
    if !gone.ok() {
        ui::warn(&format!("removing {path} failed: {}", gone.stderr.trim()));
        return Ok(false);
    }
    ui::mark(Mark::Ok, "Background agent removed");
    Ok(true)
}
