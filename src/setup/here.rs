use super::forge::{get_access, Access, Need};
use super::offer::{accept_offer, read_offer};
use super::{command_line, mode_for, person_here, print_of, yes};
use crate::agent;
use crate::areas::AreaKind;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::doctor;
use crate::output::shell_quote;
use crate::remote::{self, AllowArgs, Grant, Mode};
use crate::repo;
use crate::ui::{self, Mark};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct SetupArgs {
    pub keys: Vec<String>,
    pub mode: Option<String>,
    pub areas: Vec<String>,
    pub until: Option<String>,
    pub poll: Option<u64>,
    pub web: Option<String>,
    pub domains: Vec<String>,
    pub driven: bool,
    pub agreed: Option<String>,
    pub background: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Prepared {
    pub version: String,
    pub git_key: String,
    pub report_key: String,
    #[serde(default)]
    pub reaches: bool,
    #[serde(default)]
    pub pushes: bool,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub ssh_command: String,
}

struct Chosen {
    keys: Vec<String>,
    web: Option<String>,
}

fn keys_for(ctx: &Ctx, args: &SetupArgs, old: Option<&Grant>) -> Result<Option<Chosen>> {
    if !args.keys.is_empty() {
        let keys = args
            .keys
            .iter()
            .map(|k| remote::read_key(ctx, k))
            .collect::<Result<Vec<_>>>()?;
        return Ok(Some(Chosen {
            keys,
            web: args.web.clone(),
        }));
    }
    let offer = match read_offer(ctx) {
        Ok(found) => found,
        Err(e) => {
            ui::warn(&format!("the repository could not be read: {e:#}"));
            None
        }
    };
    if let Some(offer) = offer.filter(|o| o.by != ctx.machine) {
        let allowed = old.is_some_and(|g| same_key_in(&g.keys, &offer.key));
        if allowed || accept_offer(ctx, &offer)? {
            return Ok(Some(Chosen {
                keys: vec![remote::read_key(ctx, &offer.key)?],
                web: args.web.clone().or(offer.web),
            }));
        }
    }
    let kept = old.map(|g| g.keys.len()).unwrap_or(0);
    let question = if kept == 0 {
        "Public key of the Mac that sends requests: the line or a .pub file".to_string()
    } else {
        format!(
            "Public key of another Mac that sends requests, the line or a .pub file; Return keeps the {} already allowed",
            crate::output::n(kept, "key", "keys")
        )
    };
    let Some(typed) = ctx.sys.ask(&question, "")? else {
        return Ok(None);
    };
    if typed.trim().is_empty() {
        return Ok((kept > 0).then(|| Chosen {
            keys: Vec::new(),
            web: args.web.clone(),
        }));
    }
    Ok(Some(Chosen {
        keys: vec![remote::read_key(ctx, &typed)?],
        web: args.web.clone(),
    }))
}

fn same_key_in(keys: &[String], line: &str) -> bool {
    let print = print_of(line);
    keys.iter().any(|k| print_of(k) == print)
}

fn merged_keys(old: Option<&Grant>, new: &[String]) -> Vec<String> {
    let mut all: Vec<String> = old.map(|g| g.keys.clone()).unwrap_or_default();
    for line in new {
        if !same_key_in(&all, line) {
            all.push(line.clone());
        }
    }
    all
}

pub struct GitKey {
    pub path: PathBuf,
    pub shown: String,
    pub line: String,
}

fn ensure_git_key(ctx: &Ctx) -> Result<GitKey> {
    let policy = agent::load_policy(ctx)?;
    let path = policy
        .git_key
        .as_deref()
        .map(|k| ctx.expand_home(k))
        .unwrap_or_else(|| agent::git_key_path(ctx));
    let (line, _) = agent::ensure_key(ctx, &path)?;
    Ok(GitKey {
        shown: ui::tilde(&ctx.home, &path),
        path,
        line,
    })
}

pub fn borrowed_key(ctx: &Ctx, stderr: &str, key: &Path) -> Option<String> {
    remote::accepted_key(stderr)
        .filter(|taken| ctx.expand_home(taken) != key)
        .map(|taken| ui::tilde(&ctx.home, &ctx.expand_home(&taken)))
}

fn borrowed_access(ctx: &Ctx, stderr: &str, key: &Path) -> Option<Access> {
    borrowed_key(ctx, stderr, key).map(|taken| Access {
        why: format!(
            "the repository let in {taken}, a key from the SSH configuration of this Mac, and not the agent's own key"
        ),
        ..Default::default()
    })
}

fn access_url(ctx: &Ctx, key: &Path, url: &str) -> Access {
    let told = format!("{} -v", agent::ssh_command(key));
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", told.as_str()),
        ("LC_ALL", "C"),
    ];
    let listed = ctx
        .sys
        .run_env_timeout("git", &["ls-remote", "--heads", "--", url], &env, 30);
    match listed {
        Ok(l) if l.ok() => borrowed_access(ctx, &l.stderr, key).unwrap_or(Access {
            reaches: true,
            pushes: true,
            why: String::new(),
        }),
        Ok(l) => Access {
            why: remote::without_debug(&l.stderr),
            ..Default::default()
        },
        Err(e) => Access {
            why: format!("{e:#}"),
            ..Default::default()
        },
    }
}

pub fn access(ctx: &Ctx, key: &Path) -> Access {
    let ssh = agent::ssh_command(key);
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", ssh.as_str()),
        ("LC_ALL", "C"),
    ];
    let told = format!("{ssh} -v");
    let telling = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", told.as_str()),
        ("LC_ALL", "C"),
    ];
    let name = remote::remote_name(ctx);
    match doctor::list_probe(ctx, &name, &telling) {
        Ok(listed) if listed.ok() => match borrowed_access(ctx, &listed.stderr, key) {
            Some(borrowed) => borrowed,
            None => match doctor::push_probe(ctx, &name, &env) {
                Ok(pushed) if pushed.ok() => Access {
                    reaches: true,
                    pushes: true,
                    why: String::new(),
                },
                Ok(pushed) => Access {
                    reaches: true,
                    pushes: false,
                    why: remote::first_line(&pushed.stderr),
                },
                Err(e) => Access {
                    reaches: true,
                    pushes: false,
                    why: format!("{e:#}"),
                },
            },
        },
        Ok(listed) => Access {
            why: remote::without_debug(&listed.stderr),
            ..Default::default()
        },
        Err(e) => Access {
            why: format!("{e:#}"),
            ..Default::default()
        },
    }
}

pub fn prepare(ctx: &Ctx, url: Option<&str>) -> Result<i32> {
    let git_key = ensure_git_key(ctx)?;
    let report_key = remote::report_key(ctx)?;
    let reached = match url {
        Some(url) => access_url(ctx, &git_key.path, url),
        None => access(ctx, &git_key.path),
    };
    let answer = Prepared {
        version: env!("CARGO_PKG_VERSION").to_string(),
        ssh_command: agent::ssh_command(&git_key.path),
        git_key: git_key.line,
        report_key,
        reaches: reached.reaches,
        pushes: reached.pushes,
        why: reached.why,
    };
    println!("{}", serde_json::to_string(&answer)?);
    Ok(0)
}

fn signers_file(ctx: &Ctx, keys: &[String], existing: Option<&str>) -> Result<String> {
    let path = existing
        .map(|p| ctx.expand_home(p))
        .unwrap_or_else(|| remote::beside_state(ctx, "allowed-signers").with_extension(""));
    let mut text = ctx
        .sys
        .read(&path)?
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    for line in keys {
        let key = remote::parse_key(line)?;
        if text.contains(&key.blob) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!(
            "heimr namespaces=\"git\" {} {}\n",
            key.kind, key.blob
        ));
    }
    ctx.sys.write(&path, text.as_bytes(), Some(0o644))?;
    Ok(ui::tilde(&ctx.home, &path))
}

fn catch_up(ctx: &Ctx, git_key: &GitKey, signers: &str) -> Result<bool> {
    let ssh = agent::ssh_command(&git_key.path);
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", ssh.as_str()),
    ];
    let fetched = remote::git_env(ctx, &["fetch", "--quiet"], &env)?;
    if !fetched.ok() {
        ui::warn(&format!(
            "this Mac could not fetch the repository: {}; it stays at its own commit, and from now on the agent takes only signed commits",
            remote::first_line(&fetched.stderr)
        ));
        return Ok(false);
    }
    if let Some(why) = unsigned_upstream(ctx, signers)? {
        ui::warn(&format!(
            "{why}, so this Mac stays at its own commit; after a review, git pull here brings it in by hand and heimr agent install accepts it"
        ));
        return Ok(true);
    }
    if let Err(e) = crate::repo::plain_config(&|args| remote::git(ctx, args), "@{u}") {
        ui::warn(&format!(
            "{CONFIG_FILE} on the remote does not load ({e:#}), so this Mac stays at its own commit; it has to be fixed on the Mac that pushed it"
        ));
        return Ok(true);
    }
    let merged = remote::git(
        ctx,
        &[
            "-c",
            "merge.autoStash=false",
            "merge",
            "--ff-only",
            "--quiet",
            "@{u}",
        ],
    )?;
    if !merged.ok() {
        ui::warn(&format!(
            "this Mac could not catch up with the repository: {}; from now on the agent takes only signed commits, so heimr sync here brings it up to date first",
            remote::first_line(&merged.stderr)
        ));
    }
    Ok(false)
}

fn unsigned_upstream(ctx: &Ctx, signers: &str) -> Result<Option<String>> {
    let listed = remote::git(ctx, &["rev-list", "HEAD..@{u}"])?;
    if !listed.ok() {
        return Ok(Some(format!(
            "git could not list the commits from the remote ({})",
            remote::first_line(&listed.stderr)
        )));
    }
    for commit in listed.stdout_str().lines().map(str::trim) {
        if !commit.is_empty() && !signed_by(ctx, signers, commit)? {
            return Ok(Some(format!(
                "commit {} on the remote is not signed by an allowed key",
                commit.chars().take(7).collect::<String>()
            )));
        }
    }
    Ok(None)
}

fn top_is_signed(ctx: &Ctx, signers: &str) -> Result<bool> {
    signed_by(ctx, signers, "HEAD")
}

fn signed_by(ctx: &Ctx, signers: &str, commit: &str) -> Result<bool> {
    let setting = format!(
        "gpg.ssh.allowedSignersFile={}",
        ctx.expand_home(signers).display()
    );
    let checked = remote::git(
        ctx,
        &[
            "-c",
            &setting,
            "-c",
            "gpg.ssh.program=/usr/bin/ssh-keygen",
            "-c",
            "gpg.program=/usr/bin/false",
            "-c",
            "gpg.x509.program=/usr/bin/false",
            "verify-commit",
            commit,
        ],
    )?;
    Ok(checked.ok())
}

fn domains_for(ctx: &Ctx, args: &SetupArgs, mode: Mode) -> Result<Vec<String>> {
    let policy = agent::load_policy(ctx)?;
    if !args.domains.is_empty() {
        return Ok(args.domains.clone());
    }
    let outside = agent::domains_outside(ctx, &policy);
    if mode == Mode::Read || outside.is_empty() {
        return Ok(policy.domains);
    }
    let question = format!(
        "{CONFIG_FILE} also sets {}. May requests write these too?",
        agent::listing(&outside)
    );
    if !yes(ctx, &question, false)? {
        return Ok(policy.domains);
    }
    let mut all = policy.domains;
    if all.is_empty() {
        all.extend(agent::DEFAULT_DOMAINS.map(String::from));
    }
    all.extend(outside);
    Ok(all)
}

fn switch_on(
    ctx: &Ctx,
    grant: &Grant,
    git_key: &GitKey,
    domains: Vec<String>,
    binary: &str,
) -> Result<(u64, bool)> {
    let mut held = false;
    let mut policy = agent::load_policy(ctx)?;
    policy.git_key = Some(git_key.shown.clone());
    policy.domains = domains;
    let mut fresh: Option<Ctx> = None;
    if grant.mode() == Mode::Manage {
        let signers = signers_file(ctx, &grant.keys, policy.signers.as_deref())?;
        held = catch_up(ctx, git_key, &signers)?;
        fresh = ctx.reread().ok();
        if !top_is_signed(ctx, &signers)? {
            held = true;
            ui::warn("the top commit of this repository is not signed by an allowed key, so this Mac holds back until a signed commit arrives; heimr fleet add --mode manage on the Mac that sends requests makes one");
        }
        policy.signers = Some(signers);
        policy.require_signed = true;
    }
    let ctx = fresh.as_ref().unwrap_or(ctx);
    let before = Earlier::take(ctx);
    let interval = ctx
        .config
        .root
        .automation
        .interval
        .or_else(|| agent::installed_interval(ctx));
    let placed = remote::write_grant(ctx, grant, grant.mode())
        .and_then(|_| agent::put_in_place(ctx, interval, binary, policy));
    if placed.is_err() {
        before.put_back(ctx, binary);
    }
    let (_, every) = placed.with_context(|| {
        format!(
            "the agent could not start, so remote control stays as it was; the agent runs in the login session and needs someone logged in on {}",
            ctx.machine
        )
    })?;
    Ok((every, held))
}

struct Earlier {
    files: Vec<(PathBuf, Option<Vec<u8>>, u32)>,
}

impl Earlier {
    fn take(ctx: &Ctx) -> Earlier {
        let files = [
            (remote::grant_path(ctx), 0o600),
            (agent::policy_path(ctx), 0o600),
            (agent::plist_path(ctx), 0o644),
        ]
        .into_iter()
        .map(|(path, mode)| {
            let held = ctx.sys.read(&path).ok().flatten();
            (path, held, mode)
        })
        .collect();
        Earlier { files }
    }

    fn restore_files(&self, ctx: &Ctx) -> Result<()> {
        for (path, held, mode) in &self.files {
            match held {
                Some(bytes) => ctx.sys.write(path, bytes, Some(*mode))?,
                None if ctx.sys.exists(path) => {
                    ctx.sys.remove(path)?;
                }
                None => {}
            }
        }
        Ok(())
    }

    fn put_back(&self, ctx: &Ctx, binary: &str) {
        if let Err(e) = self.restore_files(ctx) {
            ui::warn(&format!(
                "the earlier settings could not be put back: {e:#}; heimr remote off switches remote control off"
            ));
            return;
        }
        if let Err(e) = agent::restart(ctx).and_then(|_| remote::sync_poll(ctx, binary)) {
            ui::warn(&format!(
                "the earlier settings are back, but the agent did not restart: {e:#}; macOS starts it at the next login"
            ));
        }
    }
}

fn inherited_areas(old: Option<&Grant>, mode: Mode) -> Vec<String> {
    let Some(grant) = old else {
        return Vec::new();
    };
    let allowed = remote::mode_areas(mode);
    let (kept, dropped): (Vec<String>, Vec<String>) = grant
        .areas
        .iter()
        .cloned()
        .partition(|a| AreaKind::parse(a).is_some_and(|k| allowed.contains(&k)));
    if !dropped.is_empty() && mode != Mode::Read {
        ui::note(&format!(
            "mode {} does not apply {}, so the grant no longer names {}; --areas sets the list",
            mode.name(),
            dropped.join(", "),
            if dropped.len() == 1 { "it" } else { "them" }
        ));
    }
    kept
}

fn grant_for(
    ctx: &Ctx,
    args: &SetupArgs,
    old: Option<&Grant>,
    keys: Vec<String>,
    mode: Mode,
) -> Result<Grant> {
    let areas = if args.areas.is_empty() {
        inherited_areas(old, mode)
    } else {
        args.areas.clone()
    };
    let mut grant = remote::new_grant(
        ctx,
        AllowArgs {
            mode: mode.name().to_string(),
            keys,
            areas,
            until: args.until.clone(),
            poll: args.poll.or(old.map(|g| g.poll)),
        },
        mode,
    )?;
    if args.until.is_none() {
        grant.until = old.and_then(|g| g.until).filter(|u| *u > agent::now());
    }
    Ok(grant)
}

fn nothing_to_change(
    ctx: &Ctx,
    args: &SetupArgs,
    old: Option<&Grant>,
    keys: &[String],
    mode: Mode,
) -> bool {
    let Some(grant) = old else {
        return false;
    };
    let policy = agent::load_policy(ctx).unwrap_or_default();
    let same = grant.keys.len() == keys.len() && grant.mode() == mode;
    let plain = args.areas.is_empty()
        && args.domains.is_empty()
        && args.until.is_none()
        && args.poll.is_none();
    let live = remote::effective(ctx, Some(grant)) == mode;
    let installed = ctx.sys.exists(&agent::plist_path(ctx))
        && (grant.poll == 0 || ctx.sys.exists(&remote::poll_plist(ctx)));
    let keyed = policy.git_key.is_some() && (mode != Mode::Manage || policy.signers.is_some());
    let ours = agent::under_other_states(ctx).is_empty();
    same && plain && live && installed && ours && keyed
}

pub fn setup(ctx: &Ctx, args: SetupArgs, binary: &str) -> Result<i32> {
    if !person_here(ctx) {
        return Ok(remote::not_switched_on(
            "a person at this Mac switches it on, so heimr remote setup asks in a terminal and has no --yes",
            Vec::new(),
        ));
    }
    if !repo::is_git(ctx.sys, &ctx.repo) {
        bail!(
            "{} is not a Git working copy, and requests travel through its remote",
            ctx.repo.display()
        );
    }
    let old = remote::load_grant(ctx)?;
    let Some(chosen) = keys_for(ctx, &args, old.as_ref())? else {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    };
    let default = old
        .as_ref()
        .map(Grant::mode)
        .filter(|m| *m != Mode::Off)
        .unwrap_or(Mode::Settings);
    let Some(mode) = mode_for(ctx, args.mode.as_deref(), default)? else {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    };
    let keys = merged_keys(old.as_ref(), &chosen.keys);
    if nothing_to_change(ctx, &args, old.as_ref(), &keys, mode) {
        return already_on(ctx, &args, binary, mode);
    }
    let git_key = ensure_git_key(ctx)?;
    remote::report_key(ctx)?;
    let reached = reach_here(ctx, &args, &chosen, &git_key)?;
    let grant = grant_for(ctx, &args, old.as_ref(), keys, mode)?;
    let domains = domains_for(ctx, &args, mode)?;
    show_terms(ctx, &grant, &domains);
    if agreed_there(&args, mode, &chosen.keys)
        && !gives_others_more(ctx, old.as_ref(), &grant, &chosen.keys)
    {
        ui::mark(
            Mark::Ok,
            "Confirmed on the Mac that is setting this one up, for the same keys and mode",
        );
    } else if !yes(ctx, &consent_question(&grant), false)? {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    }
    let (every, held) = switch_on(ctx, &grant, &git_key, domains, binary)?;
    let fresh = ctx.reread().ok();
    let ctx = fresh.as_ref().unwrap_or(ctx);
    let code = finish_setup(ctx, &args, &grant, &reached, every)?;
    if code != 0 {
        return Ok(code);
    }
    wrap_up(ctx, &args, binary, held)
}

fn wrap_up(ctx: &Ctx, args: &SetupArgs, binary: &str, held: bool) -> Result<i32> {
    if args.background {
        let installed = crate::background::install(ctx, binary)?;
        if installed != 0 {
            return Ok(installed);
        }
    }
    if held {
        ui::done(
            Mark::Warn,
            "The agent here holds back until a signed commit it may take arrives.",
        );
        return Ok(HELD_BACK);
    }
    Ok(0)
}

pub const HELD_BACK: i32 = 3;

fn already_on(ctx: &Ctx, args: &SetupArgs, binary: &str, mode: Mode) -> Result<i32> {
    ui::done(
        Mark::Ok,
        &format!("Remote control was already on in mode {}.", mode.name()),
    );
    if args.background && !crate::background::installed(ctx) {
        let installed = crate::background::install(ctx, binary)?;
        if installed != 0 {
            return Ok(installed);
        }
    }
    still_held(ctx, mode)
}

fn still_held(ctx: &Ctx, mode: Mode) -> Result<i32> {
    let signers = agent::load_policy(ctx).unwrap_or_default().signers;
    let Some(signers) = signers.filter(|_| mode == Mode::Manage) else {
        return Ok(0);
    };
    if top_is_signed(ctx, &signers)? {
        return Ok(0);
    }
    ui::done(
        Mark::Warn,
        "The top commit of this repository is not signed by an allowed key, so the agent here holds back until a signed commit it may take arrives.",
    );
    Ok(HELD_BACK)
}

fn show_terms(ctx: &Ctx, grant: &Grant, domains: &[String]) {
    remote::show_grant(ctx, grant);
    if grant.mode() != Mode::Read {
        ui::facts(&[(
            "domains".to_string(),
            if domains.is_empty() {
                agent::DEFAULT_DOMAINS.join(", ")
            } else {
                domains.join(", ")
            },
        )]);
    }
    ui::blank();
}

pub fn agreement(mode: Mode, keys: &[String]) -> String {
    let mut prints: Vec<String> = keys.iter().map(|k| print_of(k)).collect();
    prints.sort();
    let joined = prints.join("\n");
    remote::digest(&[
        b"heimr-agreement",
        mode.name().as_bytes(),
        joined.as_bytes(),
    ])
}

fn agreed_there(args: &SetupArgs, mode: Mode, keys: &[String]) -> bool {
    args.driven
        && !keys.is_empty()
        && args.domains.is_empty()
        && args.agreed.as_deref() == Some(agreement(mode, keys).as_str())
}

fn gives_others_more(ctx: &Ctx, old: Option<&Grant>, new: &Grant, chosen: &[String]) -> bool {
    let covered = old.is_some_and(|old| old.covers(new));
    let others: Vec<String> = new
        .keys
        .iter()
        .filter(|k| !same_key_in(chosen, k))
        .filter_map(|k| remote::parse_key(k).ok())
        .filter(|k| !covered || new.mode() == Mode::Manage && !signs_here(ctx, k))
        .map(|k| remote::describe(&k))
        .collect();
    if others.is_empty() {
        return false;
    }
    ui::note(&format!(
        "the Mac that is setting this one up did not name {}, which would get more rights here too",
        others.join(", ")
    ));
    true
}

fn signs_here(ctx: &Ctx, key: &remote::Key) -> bool {
    agent::load_policy(ctx)
        .ok()
        .and_then(|policy| policy.signers)
        .and_then(|file| ctx.sys.read(&ctx.expand_home(&file)).ok().flatten())
        .is_some_and(|text| String::from_utf8_lossy(&text).contains(&key.blob))
}

fn consent_question(grant: &Grant) -> String {
    format!(
        "Let {} send requests in mode {}?",
        if grant.keys.len() == 1 {
            "this key".to_string()
        } else {
            format!("these {} keys", grant.keys.len())
        },
        grant.mode
    )
}

fn reach_here(ctx: &Ctx, args: &SetupArgs, chosen: &Chosen, git_key: &GitKey) -> Result<Access> {
    let spinner = ui::Spinner::start("Trying the repository with the agent's key");
    let now = access(ctx, &git_key.path);
    spinner.stop();
    if now.pushes || args.driven {
        return Ok(now);
    }
    let check = || -> Result<Access> { Ok(access(ctx, &git_key.path)) };
    let need = Need {
        machine: &ctx.machine,
        line: &git_key.line,
        web: chosen.web.as_deref(),
    };
    get_access(ctx, &need, &check)
}

fn finish_setup(
    ctx: &Ctx,
    args: &SetupArgs,
    grant: &Grant,
    reached: &Access,
    every: u64,
) -> Result<i32> {
    ui::mark(
        Mark::Ok,
        &if grant.poll == 0 {
            format!("The agent runs every {every} s and looks for requests with each run")
        } else {
            format!(
                "The agent runs every {every} s and looks for requests every {} s",
                grant.poll
            )
        },
    );
    let spinner = ui::Spinner::start("Checking remote control");
    let problems = doctor::remote_problems(ctx);
    spinner.stop();
    for problem in &problems {
        ui::warn(problem);
    }
    if !reached.pushes {
        ui::note("requests wait until the agent's key reaches the repository; heimr doctor --remote shows the state");
    }
    if !args.driven {
        let print = print_of(&remote::report_key(ctx)?);
        ui::blank();
        ui::mark(
            Mark::Bullet,
            &format!("This Mac signs its reports with {print}. On the Mac that sends requests, this command compares that key:"),
        );
        ui::line(&command_line(&format!(
            "heimr fleet trust {}",
            shell_quote(&ctx.machine)
        )));
    }
    let live = remote::effective(ctx, Some(grant));
    if live == grant.mode() {
        ui::done(
            Mark::Ok,
            &format!("Remote control is on in mode {}.", grant.mode),
        );
    } else {
        ui::done(
            Mark::Warn,
            &format!(
                "This Mac allows mode {}, and [automation] remote in {CONFIG_FILE} holds it at {}.",
                grant.mode,
                live.name()
            ),
        );
    }
    Ok(0)
}
