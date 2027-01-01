use crate::areas::{self, AreaKind};
use crate::background::Removal;
use crate::base;
use crate::commands::{self, Row};
use crate::config::{Config, Desired};
use crate::ctx::{config_text, Ctx, CONFIG_FILE};
use crate::journal;
use crate::machines::{belongs_to_another, held};
use crate::model::{Entry, EntryId, Status};
use crate::remote;
use crate::repo;
use crate::state::State;
use crate::system::{is_unfinished, Output, System};
use crate::ui;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const LABEL: &str = "dev.heimr.agent";
const HELD_DOMAINS: [&str; 4] = [
    "com.apple.Terminal",
    "com.apple.loginwindow",
    "com.apple.screensaver",
    "com.apple.ScreenSaverPhotoChooser",
];
const LOG_LINES: usize = 2000;
const STREAM_MAX: usize = 1024 * 1024;
const STREAM_KEEP: usize = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub require_signed: bool,
    #[serde(default)]
    pub signers: Option<String>,
    #[serde(default)]
    pub notify_headers: Option<String>,
    #[serde(default)]
    pub notify: BTreeMap<String, String>,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub git_key: Option<String>,
}

pub const DEFAULT_DOMAINS: [&str; 2] = ["com.apple.*", "NSGlobalDomain"];

pub fn domain_allowed(policy: &Policy, domain: &str) -> bool {
    let patterns: Vec<&str> = if policy.domains.is_empty() {
        DEFAULT_DOMAINS.to_vec()
    } else {
        policy.domains.iter().map(String::as_str).collect()
    };
    patterns
        .iter()
        .any(|p| crate::record::glob_match(p, domain))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub seq: u64,
    pub command: String,
    #[serde(default)]
    pub by: String,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub earlier: BTreeMap<u64, usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LastRun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    #[serde(default)]
    pub total: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub packages: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub earlier: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Box<LastRun>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub taken: BTreeMap<u64, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Report {
    pub machine: String,
    pub at: u64,
    pub commit: Option<String>,
    pub in_sync: usize,
    pub to_apply: usize,
    pub to_capture: usize,
    pub conflicts: usize,
    pub new: usize,
    pub unmanaged: usize,
    pub applied: Vec<String>,
    pub skipped_root: Vec<String>,
    #[serde(default)]
    pub held: Vec<String>,
    #[serde(default)]
    pub waiting: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip)]
    pub unfetched: Option<String>,
    #[serde(skip)]
    pub offline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfetched_since: Option<u64>,
    #[serde(skip)]
    pub apart: Option<String>,
    #[serde(skip)]
    pub caught_up: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub notes: Vec<String>,
    pub ok: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_off: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<LastRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<usize>,
    #[serde(skip)]
    pub over_ssh: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

pub fn local_time(at: u64) -> String {
    let t = at as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return at.to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn within(at: u64, now: u64, secs: u64) -> bool {
    now.checked_sub(at).is_some_and(|since| since < secs)
}

pub fn git_key_path(ctx: &Ctx) -> PathBuf {
    crate::remote::beside_state(ctx, "agent-git-key").with_extension("")
}

pub const GIT_SSH: &str = "GIT_SSH_COMMAND";

pub fn ssh_command(key: &Path) -> String {
    format!(
        "ssh -i {} -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes",
        crate::output::shell_quote(&key.to_string_lossy())
    )
}

pub fn own_ssh_command(ctx: &Ctx, policy: &Policy) -> Option<String> {
    let key = policy.git_key.as_ref()?;
    Some(ssh_command(&ctx.expand_home(key)))
}

fn policy_for_the_run(ctx: &Ctx) -> Result<Policy> {
    let policy = load_policy(ctx)?;
    if let (None, Some(ssh)) = (ctx.sys.env_var(GIT_SSH), own_ssh_command(ctx, &policy)) {
        ctx.sys.set_env(GIT_SSH, &ssh);
    }
    Ok(policy)
}

pub fn before_git(ssh: &str) -> String {
    format!("GIT_SSH_COMMAND={} ", crate::output::shell_quote(ssh))
}

pub fn git_env_entry(ctx: &Ctx, policy: &Policy) -> String {
    policy
        .git_key
        .as_ref()
        .map(|k| {
            format!(
                "<key>GIT_SSH_COMMAND</key><string>{}</string>",
                xml(&ssh_command(&ctx.expand_home(k)))
            )
        })
        .unwrap_or_default()
}

pub fn install_command(policy: &Policy) -> String {
    let quote = crate::output::shell_quote;
    let mut words = vec!["heimr agent install".to_string()];
    if !policy.allow.is_empty() {
        words.push(format!("--allow {}", quote(&policy.allow.join(","))));
    }
    if !policy.domains.is_empty() {
        words.push(format!("--domains {}", quote(&policy.domains.join(","))));
    }
    match &policy.signers {
        Some(f) => words.push(format!("--signers {}", quote(f))),
        None if policy.require_signed => words.push("--require-signed".to_string()),
        None => {}
    }
    if let Some(h) = &policy.notify_headers {
        words.push(format!("--notify-headers {}", quote(h)));
    }
    if let Some(k) = &policy.git_key {
        words.push(format!("--git-key {}", quote(k)));
    }
    words.join(" ")
}

pub fn key(ctx: &Ctx) -> Result<i32> {
    let path = git_key_path(ctx);
    let (line, created) = ensure_key(ctx, &path)?;
    let parsed = crate::remote::parse_key(&line)?;
    let remote = crate::remote::remote_name(ctx);
    let url = git(
        ctx,
        &Policy::default(),
        &["config", "--get", &format!("remote.{remote}.url")],
    )
    .ok()
    .filter(|o| o.ok())
    .map(|o| o.stdout_str().trim().to_string())
    .filter(|u| !u.is_empty());
    let shown = ui::tilde(&ctx.home, &path);
    ui::facts(&[
        ("key".to_string(), shown.clone()),
        (
            "fingerprint".to_string(),
            crate::remote::fingerprint(&parsed),
        ),
        (
            "repository".to_string(),
            url.clone().unwrap_or_else(|| "no remote".to_string()),
        ),
    ]);
    ui::blank();
    ui::line(&line);
    ui::blank();
    ui::note(&format!(
        "add the line above as a deploy key with write access to {}; write access lets the agent publish its report, and the branch protection of the Git host can keep deploy keys off the main branch",
        url.as_deref().unwrap_or("the repository")
    ));
    ui::blank();
    key_hints(ctx, &shown);
    ui::done(
        ui::Mark::Ok,
        if created {
            "Created a key for the agent."
        } else {
            "The agent's key is ready."
        },
    );
    Ok(0)
}

pub fn ensure_key(ctx: &Ctx, path: &Path) -> Result<(String, bool)> {
    let file = path.to_string_lossy().into_owned();
    let created = !ctx.sys.exists(path);
    if created {
        create_key(ctx, path, &file)?;
    }
    Ok((public_key_line(ctx, path, &file)?, created))
}

pub(crate) fn make_parent(ctx: &Ctx, path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = ctx
            .sys
            .run("/bin/mkdir", &["-p", &parent.to_string_lossy()]);
    }
}

fn create_key(ctx: &Ctx, path: &Path, file: &str) -> Result<()> {
    make_parent(ctx, path);
    let comment = format!("heimr agent {}", ctx.machine);
    let made = ctx.sys.run(
        "/usr/bin/ssh-keygen",
        &["-q", "-t", "ed25519", "-N", "", "-C", &comment, "-f", file],
    )?;
    if !made.ok() {
        bail!(
            "ssh-keygen could not create {}: {}",
            path.display(),
            made.stderr.trim()
        );
    }
    keep_out_of_backups(ctx, path);
    Ok(())
}

fn public_key_line(ctx: &Ctx, path: &Path, file: &str) -> Result<String> {
    let public = PathBuf::from(format!("{file}.pub"));
    if let Some(b) = ctx.sys.read(&public)? {
        return Ok(String::from_utf8_lossy(&b).trim().to_string());
    }
    let derived = ctx.sys.run("/usr/bin/ssh-keygen", &["-y", "-f", file])?;
    if !derived.ok() {
        bail!(
            "ssh-keygen could not read {}: {}",
            path.display(),
            derived.stderr.trim()
        );
    }
    ctx.sys.write(&public, &derived.stdout, Some(0o644))?;
    Ok(String::from_utf8_lossy(&derived.stdout).trim().to_string())
}

fn key_hints(ctx: &Ctx, shown: &str) {
    let kept = Policy {
        git_key: Some(shown.to_string()),
        ..load_policy(ctx).unwrap_or_default()
    };
    ui::hints(&[
        (
            install_command(&kept),
            "lets the agent and the poll use this key; git in the terminal continues to use the keys of the SSH setup"
                .to_string(),
        ),
        (
            "heimr doctor --remote".to_string(),
            "checks that the repository takes the key without a prompt".to_string(),
        ),
    ]);
}

pub fn log_dir(ctx: &Ctx) -> PathBuf {
    ctx.home.join("Library/Logs/heimr")
}

pub fn own_log(ctx: &Ctx, name: &str) -> PathBuf {
    let (stem, kind) = name.split_once('.').unwrap_or((name, "log"));
    let beside = remote::beside_state(ctx, stem).with_extension(kind);
    log_dir(ctx).join(beside.file_name().unwrap_or(name.as_ref()))
}

pub fn earlier_log(ctx: &Ctx, name: &str) -> PathBuf {
    let own = own_log(ctx, name);
    if !ctx.sys.exists(&own) && shares_state(ctx, &plist_path(ctx)) {
        return log_dir(ctx).join(name);
    }
    own
}

pub fn settled_log(ctx: &Ctx, name: &str) -> PathBuf {
    let (own, earlier) = (own_log(ctx, name), earlier_log(ctx, name));
    if own != earlier && ctx.sys.exists(&earlier) {
        let _ = ctx.sys.rename(&earlier, &own);
    }
    own
}

fn settle_logs(ctx: &Ctx) {
    let Some(owner) = Installed::read(ctx, &plist_path(ctx)).and_then(|job| job.ctx(ctx)) else {
        return;
    };
    for name in [REPORT, remote::LOG] {
        settled_log(&owner, name);
    }
}

pub fn policy_path(ctx: &Ctx) -> PathBuf {
    remote::beside_state(ctx, "agent")
}

pub fn load_policy(ctx: &Ctx) -> Result<Policy> {
    let path = policy_path(ctx);
    match ctx.sys.read(&path)? {
        Some(bytes) => {
            let policy: Policy = serde_json::from_slice(&bytes)
                .with_context(|| format!("the agent policy {} is unreadable", path.display()))?;
            validate_allow(&policy.allow)
                .and_then(|_| validate_domains(&policy.domains))
                .map_err(|e| anyhow::anyhow!("{e:#}"))
                .with_context(|| format!("the agent policy {} is invalid", path.display()))?;
            Ok(policy)
        }
        None => Ok(Policy::default()),
    }
}

pub fn save_policy(ctx: &Ctx, policy: &Policy) -> Result<()> {
    validate_allow(&policy.allow)?;
    validate_domains(&policy.domains)?;
    ctx.sys.write(
        &policy_path(ctx),
        &serde_json::to_vec_pretty(policy)?,
        Some(0o600),
    )
}

pub fn validate_domains(list: &[String]) -> Result<()> {
    for d in list {
        if !areas::defaults::valid_domain(&d.replace('*', "x")) {
            return Err(ui::wrong_use(format!(
                "{d:?} is not a domain pattern such as com.apple.* or NSGlobalDomain"
            )));
        }
    }
    Ok(())
}

fn never_unattended() -> Vec<AreaKind> {
    AreaKind::ALL
        .into_iter()
        .filter(|a| !a.unattended())
        .collect()
}

pub fn validate_allow(list: &[String]) -> Result<()> {
    for a in list {
        match AreaKind::parse(a) {
            None => {
                return Err(ui::wrong_use(format!(
                    "unknown area {a:?}; areas are {}",
                    areas::names(&AreaKind::ALL)
                )))
            }
            Some(k) if !k.unattended() => {
                return Err(ui::wrong_use(format!(
                    "the agent never applies {a} unattended ({} are left to a user)",
                    areas::names(&never_unattended())
                )))
            }
            Some(_) => {}
        }
    }
    Ok(())
}

pub fn effective_areas(policy: &Policy, config: &Config) -> Vec<String> {
    policy
        .allow
        .iter()
        .filter(|a| AreaKind::parse(a).is_some_and(AreaKind::unattended))
        .filter(|a| config.root.automation.auto_apply.contains(a))
        .cloned()
        .collect()
}

pub fn domains_outside(ctx: &Ctx, policy: &Policy) -> Vec<String> {
    let mut out: Vec<String> = ctx
        .desired
        .defaults
        .keys()
        .map(|(domain, _)| domain.clone())
        .chain(ctx.desired.apps.values().map(|app| app.domain.clone()))
        .filter(|domain| {
            !domain_allowed(policy, domain)
                && areas::defaults::valid_domain(domain)
                && !HELD_DOMAINS.iter().any(|h| h.eq_ignore_ascii_case(domain))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn held_domain(policy: &Policy, domain: &str) -> bool {
    HELD_DOMAINS.iter().any(|h| h.eq_ignore_ascii_case(domain))
        || !areas::defaults::valid_domain(domain)
        || !domain_allowed(policy, domain)
}

pub fn waits_for_session(ctx: &Ctx, e: &Entry) -> bool {
    ctx.no_session && e.area().needs_session()
}

pub const NO_SESSION: &str = "nobody is logged in at the screen, so settings, services, default apps, the Dock, the menu bar and the wallpaper wait for the next login";

pub const NO_NOTES: &str = "heimr cannot tell there where a value it filled in is, because its notes about them are damaged or missing; `heimr check` on that Mac names the way";

pub fn login_needed(ctx: &Ctx) -> bool {
    ctx.no_session
        && AreaKind::ALL
            .into_iter()
            .any(|a| ctx.is_managed(a) && sets_in_session(&ctx.desired, a))
}

fn sets_in_session(d: &Desired, area: AreaKind) -> bool {
    match area {
        AreaKind::Defaults => {
            d.defaults.values().any(|values| !values.is_empty())
                || d.defaults_reset.values().any(|keys| !keys.is_empty())
                || !d.defaults_host_reset.is_empty()
                || !d.defaults_whole.is_empty()
        }
        AreaKind::Apps => d.apps.values().any(|app| !app.values.is_empty()),
        AreaKind::Appearance => !d.appearance.is_empty(),
        AreaKind::Menubar => !d.hide_extras.is_empty() || !d.show_extras.is_empty(),
        AreaKind::Terminal => d.terminal_plist.is_some(),
        AreaKind::Services => !d.services_brew.is_empty() || !d.services_agents.is_empty(),
        AreaKind::DefaultApps => !d.default_apps.is_empty(),
        AreaKind::Dock => d
            .dock
            .as_ref()
            .is_some_and(|dock| dock.left.is_some() || dock.right.is_some()),
        AreaKind::Wallpaper => d.wallpaper.is_some(),
        AreaKind::Files
        | AreaKind::Sudo
        | AreaKind::Packages
        | AreaKind::Headless
        | AreaKind::System => false,
    }
}

pub fn undo_is_held(ctx: &Ctx, policy: &Policy, put: &areas::PutBack) -> bool {
    match (&put.entry.id, &put.app) {
        (EntryId::AppValue { .. }, Some(app)) => held_domain(policy, &app.domain),
        _ => is_held(ctx, policy, &put.entry),
    }
}

pub fn is_held(ctx: &Ctx, policy: &Policy, e: &Entry) -> bool {
    match &e.id {
        EntryId::Domain(_) => true,
        EntryId::Default { domain, .. } => held_domain(policy, domain),
        EntryId::AppValue { app, .. } => match ctx.desired.apps.get(app) {
            Some(app) => held_domain(policy, &app.domain),
            None => true,
        },
        EntryId::Wallpaper => areas::wallpaper::writes_elsewhere(ctx),
        EntryId::Appearance(_) | EntryId::MenuExtra(_) | EntryId::Dock(_) => false,
        EntryId::File(_)
        | EntryId::TouchId
        | EntryId::Package(..)
        | EntryId::Toolchain(_)
        | EntryId::Service(..)
        | EntryId::DefaultApp(_)
        | EntryId::TerminalProfile(_)
        | EntryId::TerminalKey(_)
        | EntryId::Headless(_)
        | EntryId::System(_) => true,
    }
}

fn count(rows: &[Row], s: Status) -> usize {
    rows.iter().filter(|r| r.status == s).count()
}

fn git(ctx: &Ctx, policy: &Policy, args: &[&str]) -> Result<Output> {
    git_within(ctx, policy, args, None)
}

fn git_within(ctx: &Ctx, policy: &Policy, args: &[&str], secs: Option<u64>) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let signers = policy
        .signers
        .as_ref()
        .map(|p| {
            format!(
                "gpg.ssh.allowedSignersFile={}",
                ctx.expand_home(p).display()
            )
        })
        .unwrap_or_default();
    let mut full: Vec<&str> = vec!["-C", &repo];
    if !signers.is_empty() {
        full.extend([
            "-c",
            signers.as_str(),
            "-c",
            "gpg.ssh.program=/usr/bin/ssh-keygen",
            "-c",
            "gpg.program=/usr/bin/false",
            "-c",
            "gpg.x509.program=/usr/bin/false",
        ]);
    }
    full.extend(args);
    match secs {
        Some(secs) => ctx.sys.run_timeout("git", &full, secs),
        None => ctx.sys.run("git", &full),
    }
}

pub fn keep_git_plain(sys: &dyn System) {
    let set = |name: &str, value: &str| sys.set_env(name, value);
    let given = sys.env_var("GIT_CONFIG_COUNT").and_then(|n| n.parse().ok());
    let given: usize = given.unwrap_or(0);
    let plain = [
        ("core.hooksPath", "/dev/null"),
        ("merge.autoStash", "false"),
    ];
    for (at, (key, value)) in plain.iter().enumerate() {
        set(&format!("GIT_CONFIG_KEY_{}", given + at), key);
        set(&format!("GIT_CONFIG_VALUE_{}", given + at), value);
    }
    set("GIT_CONFIG_COUNT", &(given + plain.len()).to_string());
}

fn fetch(ctx: &Ctx, policy: &Policy, source: Option<&remote::Source>) -> Output {
    let args = remote::fetch_args(source);
    repo::leftovers::fetching(ctx.sys, &ctx.repo, || {
        git_within(ctx, policy, &args, Some(60))
    })
    .unwrap_or_else(|e| Output {
        code: 124,
        stdout: Vec::new(),
        stderr: format!("{e:#}"),
    })
}

pub const NO_BRANCH: &str = "no branch is checked out there";
pub const BRANCH_WAY: &str = "`git switch <branch>` in the repository on that Mac returns to one";
pub const NOT_PUSHED: &str = "it has commits that are not pushed";
pub const PUSH_WAY: &str = "run heimr commit --push on that Mac and then heimr sync on this one";
pub const NO_UPSTREAM: &str = "the branch there follows none on the Git host";
pub const STEP_OPEN: &str = " is not finished there";
pub const STEP_WAY: &str = "finish or abort it on that Mac";
const FETCH_FAILED: &str = "git fetch failed";
pub const FETCH_FAILS: &str = "its fetches have failed since";
pub const UPSTREAM_WAY: &str = "`git switch <branch>` in the repository on that Mac switches to one that does, and `git branch -u origin/<branch>` makes this one follow it";

fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

fn update_repo(
    ctx: &Ctx,
    policy: &Policy,
    signed: bool,
    state: &mut State,
    report: &mut Report,
) -> Result<bool> {
    if ctx.controller().is_some() {
        return Ok(false);
    }
    if let Some(why) = repo::git_fails(ctx.sys, &ctx.repo) {
        report.notes.push(format!("{why}; nothing applied"));
        return Ok(false);
    }
    if !repo::is_git(ctx.sys, &ctx.repo) {
        if signed {
            report
                .notes
                .push("signed commits are required but the repo is not a Git working copy; nothing applied".into());
            return Ok(false);
        }
        return Ok(true);
    }
    if signed {
        if let Some(why) = unchecked_history(ctx, policy)? {
            report.notes.push(why);
            return Ok(false);
        }
    }
    let update = Update {
        ctx,
        policy,
        signed,
    };
    let source = remote::upstream_source(ctx);
    let fetched = fetch(ctx, policy, source.as_ref());
    note_fetch(ctx, source.as_ref(), &fetched, report);
    note_followed(ctx, source.as_ref(), report);
    let upstream = update.upstream()?;
    let target = upstream
        .as_deref()
        .map(|u| source.as_ref().map_or(u, |_| remote::UPSTREAM))
        .and_then(|u| update.target(u));
    let held_up = || upstream.is_none() || update.is_awaited(target.as_deref());
    if let (true, Some(upstream), Some(target)) = (fetched.ok(), &upstream, &target) {
        let (tips, rewritten) = upstream_tips(ctx, policy, target, report)?;
        if !update.take((upstream, target), rewritten, state, report)? {
            return Ok(false);
        }
        remember_upstream(ctx, &tips)?;
    } else if let Some(step) = open_step(ctx).filter(|_| held_up()) {
        note_open_step(step, report);
    } else if !update.git(&["symbolic-ref", "-q", "HEAD"])?.ok() {
        report.notes.push(format!(
            "{NO_BRANCH}, so new commits do not arrive; `git -C {} switch <branch>` returns to one",
            crate::output::shell_quote(&ctx.repo.to_string_lossy())
        ));
        report.behind = Some(NO_BRANCH.to_string());
    }
    checked_head(ctx, policy, signed, report)
}

fn note_followed(ctx: &Ctx, source: Option<&remote::Source>, report: &mut Report) {
    report.branch = source.and_then(|s| s.name()).map(String::from);
    let on_a_branch = || remote::git_text(ctx, &["symbolic-ref", "-q", "HEAD"]).is_some();
    let remotes = remote::remotes(ctx);
    if source.is_some() || remotes.is_empty() || !on_a_branch() {
        return;
    }
    report.notes.push(format!(
        "{NO_UPSTREAM}, so new commits do not arrive; `git -C {} branch -u {}/<branch>` makes it follow one",
        crate::output::shell_quote(&ctx.repo.to_string_lossy()),
        remote::remote_name(ctx)
    ));
    report.behind = Some(NO_UPSTREAM.to_string());
}

fn note_fetch(ctx: &Ctx, source: Option<&remote::Source>, fetched: &Output, report: &mut Report) {
    if let Some(gone) = source.and_then(|s| s.gone(ctx, fetched)) {
        report.notes.push(format!(
            "{gone}, so new commits do not arrive; `heimr sync` on the agent's Mac shows how to follow a renamed branch"
        ));
        report.behind = Some(gone);
    } else if !fetched.ok() && !source.is_some_and(|s| s.waits_for_first_push(ctx, fetched)) {
        let said = fetched.stderr.trim();
        let way = if said.contains("did not answer within") {
            "; if this keeps happening, `heimr sync` on the agent's Mac fetches without that limit"
        } else {
            ""
        };
        report.notes.push(format!("{FETCH_FAILED}: {said}{way}"));
        report.unfetched = Some(remote::first_line(&fetched.stderr));
        report.offline = repo::no_connection(&fetched.stderr);
    }
}

fn note_failing_fetches(ctx: &Ctx, report: &mut Report) {
    let Some(why) = &report.unfetched else {
        return;
    };
    let before = previous_report(ctx).and_then(|p| p.unfetched_since);
    let new = (!report.offline).then_some(report.at);
    report.unfetched_since = before.filter(|since| *since <= report.at).or(new);
    let Some(since) = report.unfetched_since else {
        return;
    };
    let long = report.at - since > remote::renewed_within(report);
    if long && !report.offline && report.behind.is_none() {
        let why = why.trim_end_matches('.');
        report.behind = Some(format!("{FETCH_FAILS} {}: {why}", local_time(since)));
    }
}

pub fn fetch_way(why: &str, there: &str) -> String {
    if why.contains(".lock'") && why.contains("File exists") {
        format!("if no Git runs on {there}, delete that lock file")
    } else {
        format!(
            "run heimr sync on {there}, which waits longer than the agent and shows the message from Git"
        )
    }
}

fn checked_head(ctx: &Ctx, policy: &Policy, signed: bool, report: &mut Report) -> Result<bool> {
    if signed && !git(ctx, policy, &["verify-commit", "HEAD"])?.ok() {
        report
            .notes
            .push("HEAD is not signed by an allowed key; nothing applied".into());
        return Ok(false);
    }
    report.commit = repo::head(ctx.sys, &ctx.repo);
    if signed {
        remember_verified(ctx)?;
    }
    Ok(true)
}

fn unchecked_history(ctx: &Ctx, policy: &Policy) -> Result<Option<String>> {
    if policy.signers.is_none() {
        return Ok(Some(
            "signed commits are required, but no allowed signers are named; heimr agent install --signers on the agent's Mac names them; nothing applied".into(),
        ));
    }
    let Some(checked) = verified_base(ctx) else {
        return Ok(None);
    };
    let since = |base: String| -> Result<Option<(String, Vec<String>)>> {
        let commits = rev_list(ctx, policy, &format!("{base}..HEAD"))?;
        Ok(commits.map(|commits| (base, commits)))
    };
    let base = repo::whole_commit(ctx.sys, &ctx.repo, &checked);
    let Some((base, commits)) = base.map_or(Ok(None), since)? else {
        return Ok(Some(format!(
            "the last checked commit {} is no longer in the agent's repository, so heimr cannot determine which commits came in without a check; nothing applied; after a review, heimr agent install on the agent's Mac accepts the history as it is",
            short(&checked)
        )));
    };
    let arrived = !commits.is_empty();
    for commit in commits {
        if !git(ctx, policy, &["verify-commit", &commit])?.ok() {
            return Ok(Some(format!(
                "commit {} came into the agent's repository without a check and is not signed by an allowed key; nothing applied",
                short(&commit)
            )));
        }
    }
    let moved = repo::head(ctx.sys, &ctx.repo).as_deref() != Some(base.as_str());
    if moved
        && !git(ctx, policy, &["merge-base", "--is-ancestor", &base, "HEAD"])?.ok()
        && !(arrived && repo::newer(ctx, &base, "HEAD"))
    {
        return Ok(Some(format!(
            "the agent's repository is now behind the last checked commit {}, so an older configuration would come back; nothing applied; after a review, heimr agent install on the agent's Mac accepts the history as it is",
            short(&base)
        )));
    }
    Ok(None)
}

struct Signing {
    policy: Policy,
    local: bool,
    own: Option<String>,
}

fn signing(ctx: &Ctx) -> Result<Option<Signing>> {
    let policy = if ctx.sys.exists(&policy_path(ctx)) {
        load_policy(ctx)?
    } else {
        Policy::default()
    };
    let named = policy.signers.is_some();
    let runs = ctx.sys.exists(&policy_path(ctx))
        && (ctx.sys.exists(&plist_path(ctx)) || crate::background::installed(ctx));
    let local = named || (runs && !ctx.only_controls());
    let own = if named {
        None
    } else {
        controller_signers(ctx)?
    };
    let controls = ctx.only_controls() && (named || own.is_some() || git_signers(ctx).is_some());
    let required = policy.require_signed || ctx.config.root.automation.require_signed || controls;
    Ok(required.then_some(Signing { policy, local, own }))
}

pub fn signatures_required(ctx: &Ctx) -> Result<bool> {
    Ok(signing(ctx)?.is_some())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checked {
    ByNobody,
    ByTheFleetKey,
    ByGit,
}

pub fn checked_without_signers(ctx: &Ctx) -> Option<Checked> {
    let signing = signing(ctx).ok().flatten()?;
    Some(match (signing.local, signing.own) {
        (true, _) => Checked::ByNobody,
        (false, Some(_)) => Checked::ByTheFleetKey,
        (false, None) if git_signers(ctx).is_some() => Checked::ByGit,
        (false, None) => Checked::ByNobody,
    })
}

fn controller_signers(ctx: &Ctx) -> Result<Option<String>> {
    if !ctx.only_controls() || git_signers(ctx).is_some() {
        return Ok(None);
    }
    let Some(signer) = remote::load_fleet(ctx).signer else {
        return Ok(None);
    };
    let key = remote::parse_key(&signer.line)?;
    Ok(Some(format!(
        "heimr namespaces=\"git\" {} {}\n",
        key.kind, key.blob
    )))
}

fn git_signers(ctx: &Ctx) -> Option<String> {
    let repo = ctx.repo.to_string_lossy();
    let o = ctx
        .sys
        .run(
            "git",
            &["-C", &repo, "config", "--get", "gpg.ssh.allowedSignersFile"],
        )
        .ok()?;
    let file = o.stdout_str().trim().to_string();
    (o.ok() && !file.is_empty()).then_some(file)
}

pub fn unsigned_incoming(ctx: &Ctx, upstream: &str) -> Result<Option<String>> {
    let Some(signing) = signing(ctx)? else {
        return Ok(None);
    };
    let Some(commits) = rev_list(ctx, &signing.policy, &format!("HEAD..{upstream}"))? else {
        return Ok(Some("a commit that git could not list".to_string()));
    };
    let against = match (signing.local, &signing.own) {
        (true, _) => "the signers the agent allows",
        (false, Some(_)) => "the key heimr fleet key chose on this Mac",
        (false, None) => "gpg.ssh.allowedSignersFile of Git, since no agent runs here",
    };
    let file = match &signing.own {
        Some(line) => Some(
            ctx.sys
                .temp_file("allowed-signers", line.as_bytes(), 0o600)?,
        ),
        None => None,
    };
    let unsigned = first_unsigned(ctx, &signing, file.as_deref(), commits);
    if let Some(f) = &file {
        let _ = ctx.sys.remove(f);
    }
    Ok(unsigned?.map(|c| format!("commit {}, checked against {against},", short(&c))))
}

fn first_unsigned(
    ctx: &Ctx,
    signing: &Signing,
    signers: Option<&Path>,
    commits: Vec<String>,
) -> Result<Option<String>> {
    for commit in commits {
        let good = if signing.local {
            signing.policy.signers.is_some()
                && git(ctx, &signing.policy, &["verify-commit", &commit])?.ok()
        } else {
            ssh_signed(ctx, signers, &commit)?
        };
        if !good {
            return Ok(Some(commit));
        }
    }
    Ok(None)
}

fn ssh_signed(ctx: &Ctx, signers: Option<&Path>, commit: &str) -> Result<bool> {
    let repo = ctx.repo.to_string_lossy();
    let allowed = signers
        .map(|f| format!("gpg.ssh.allowedSignersFile={}", f.display()))
        .unwrap_or_default();
    let mut args = vec!["-C", repo.as_ref()];
    if !allowed.is_empty() {
        args.extend(["-c", allowed.as_str()]);
    }
    args.extend([
        "-c",
        "gpg.ssh.program=/usr/bin/ssh-keygen",
        "-c",
        "gpg.program=/usr/bin/false",
        "-c",
        "gpg.x509.program=/usr/bin/false",
        "verify-commit",
        commit,
    ]);
    Ok(ctx.sys.run("git", &args)?.ok())
}

fn rev_list(ctx: &Ctx, policy: &Policy, range: &str) -> Result<Option<Vec<String>>> {
    let listed = git(ctx, policy, &["rev-list", range])?;
    if !listed.ok() {
        return Ok(None);
    }
    Ok(Some(
        listed
            .stdout_str()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
    ))
}

pub(crate) fn verified_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("verified")
}

fn verified_base(ctx: &Ctx) -> Option<String> {
    let bytes = ctx.sys.read(&verified_path(ctx)).ok().flatten()?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    (text.len() >= 7 && text.chars().all(|c| c.is_ascii_hexdigit())).then_some(text)
}

pub(crate) fn remember_verified(ctx: &Ctx) -> Result<()> {
    if let Some(head) = repo::head(ctx.sys, &ctx.repo) {
        ctx.sys.write(
            &verified_path(ctx),
            format!("{head}\n").as_bytes(),
            Some(0o600),
        )?;
    }
    Ok(())
}

pub(crate) fn upstream_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("upstream")
}

pub(crate) fn seen_tips(ctx: &Ctx) -> Result<Vec<String>> {
    let text = ctx.sys.read(&upstream_path(ctx))?.unwrap_or_default();
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|t| t.len() >= 7 && t.chars().all(|c| c.is_ascii_hexdigit()))
        .take(2)
        .collect())
}

fn upstream_tips(
    ctx: &Ctx,
    policy: &Policy,
    tip: &str,
    report: &mut Report,
) -> Result<(Vec<String>, bool)> {
    let within = |old: &str, new: &str| -> Result<bool> {
        Ok(old == new || git(ctx, policy, &["merge-base", "--is-ancestor", old, new])?.ok())
    };
    let mut seen = seen_tips(ctx)?;
    let mut lost = None;
    for s in seen.iter().rev() {
        if !within(s, tip)? {
            lost = Some(s.clone());
            break;
        }
    }
    let Some(lost) = lost else {
        return Ok((vec![tip.to_string()], false));
    };
    if seen.len() == 2 && within(&seen[0], tip)? && repo::newer(ctx, &lost, tip) {
        return Ok((vec![tip.to_string()], false));
    }
    report.notes.push(format!(
        "the upstream branch moved back from {} to {}; it was rewritten, so newer commits the agent saw there are gone, and a signed fix among them does not arrive; after a review, heimr agent install on the agent's Mac accepts the branch as it is",
        short(&lost),
        short(tip)
    ));
    if seen.len() == 1 {
        seen.push(tip.to_string());
    } else if within(&seen[1], tip)? {
        seen[1] = tip.to_string();
    }
    Ok((seen, true))
}

pub(crate) fn still_has_lost(ctx: &Ctx, upstream: &str) -> Result<bool> {
    let repo = ctx.repo.to_string_lossy();
    let within = |old: &str, new: &str| -> Result<bool> {
        let args = ["-C", &repo, "merge-base", "--is-ancestor", old, new];
        Ok(ctx.sys.run("git", &args)?.ok())
    };
    for seen in seen_tips(ctx)? {
        if within(&seen, "HEAD")? && !within(&seen, upstream)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn accept_upstream(ctx: &Ctx, tip: &str) -> Result<()> {
    if ctx.sys.exists(&upstream_path(ctx)) {
        remember_upstream(ctx, &[tip.to_string()])?;
    }
    Ok(())
}

fn remember_upstream(ctx: &Ctx, tips: &[String]) -> Result<()> {
    ctx.sys.write(
        &upstream_path(ctx),
        format!("{}\n", tips.join("\n")).as_bytes(),
        Some(0o600),
    )
}

pub fn keep_out_of_backups(ctx: &Ctx, path: &Path) {
    let _ = ctx.sys.run(
        "/usr/bin/tmutil",
        &["addexclusion", &path.to_string_lossy()],
    );
}

struct Update<'a> {
    ctx: &'a Ctx<'a>,
    policy: &'a Policy,
    signed: bool,
}

impl Update<'_> {
    fn git(&self, args: &[&str]) -> Result<Output> {
        git(self.ctx, self.policy, args)
    }

    fn upstream(&self) -> Result<Option<String>> {
        repo::upstream_name(&|args| self.git(args))
    }

    fn target(&self, upstream: &str) -> Option<String> {
        let o = self
            .git(&["rev-parse", "--verify", &format!("{upstream}^{{commit}}")])
            .ok()?;
        o.ok()
            .then(|| o.stdout_str().trim().to_string())
            .filter(|c| !c.is_empty())
    }

    fn ahead_of(&self, target: &str) -> Result<bool> {
        let within = self.git(&["merge-base", "--is-ancestor", "HEAD", target])?;
        Ok(within.code == 1)
    }

    fn why_not_forward(&self, target: &str, rewritten: bool, said: &str) -> Result<String> {
        if rewritten {
            return Ok("the branch was rewritten".into());
        }
        let own = rev_list(self.ctx, self.policy, &format!("{target}..HEAD"))?;
        if own.is_some_and(|o| !o.is_empty()) {
            return Ok("commits were made that the branch does not have".into());
        }
        let first = said.lines().map(str::trim).find(|l| !l.is_empty());
        if let Some(line) = first.filter(|_| !said.contains("would be overwritten")) {
            return Ok(format!("Git reported: {line}"));
        }
        let changed = "files were changed and not committed";
        let named = said.lines().filter_map(|l| l.strip_prefix('\t'));
        let files: Vec<String> = named.map(String::from).collect();
        Ok(match files.is_empty() {
            true => changed.into(),
            false => format!("{changed}: {}", listing(&files)),
        })
    }

    fn is_awaited(&self, target: Option<&str>) -> bool {
        let range = target.map(|target| format!("HEAD..{target}"));
        let known = range.map(|range| rev_list(self.ctx, self.policy, &range));
        known.is_some_and(|known| matches!(known, Ok(Some(commits)) if !commits.is_empty()))
    }

    fn take(
        &self,
        (upstream, target): (&str, &str),
        rewritten: bool,
        state: &mut State,
        report: &mut Report,
    ) -> Result<bool> {
        let Some(incoming) = rev_list(self.ctx, self.policy, &format!("HEAD..{target}"))? else {
            report.notes.push(format!(
                "git could not list the commits from {upstream}; not merged, nothing applied"
            ));
            return Ok(false);
        };
        if incoming.is_empty() {
            if self.ahead_of(target)? {
                let why = match rewritten {
                    true => "commits it has were taken off the branch",
                    false => NOT_PUSHED,
                };
                report.behind = Some(why.to_string());
            }
            return Ok(true);
        }
        if self.signed {
            for commit in &incoming {
                if !self.git(&["verify-commit", commit])?.ok() {
                    report.notes.push(format!(
                        "commit {} on {upstream} is not signed by an allowed key; not merged, nothing applied",
                        short(commit)
                    ));
                    return Ok(false);
                }
            }
        }
        if let Some(e) = self.load_problem(target)? {
            report.notes.push(format!(
                "{CONFIG_FILE} on {upstream} does not load ({}); not merged, nothing applied",
                crate::config::without_source(&e)
            ));
            return Ok(false);
        }
        if !self.signed {
            if let Some(why) = self.reaches_out(upstream, target)? {
                report.notes.push(why);
                return Ok(false);
            }
        }
        let own = rev_list(self.ctx, self.policy, &format!("{target}..HEAD"))?;
        if own.is_none_or(|o| o.is_empty()) {
            if waits_for_commit(self.ctx, (upstream, target), report) {
                return Ok(true);
            }
            let coming = self.config_at(target)?.ok();
            commands::settle(self.ctx, state, coming.as_ref())?;
        }
        self.forward((upstream, target), rewritten, report)
    }

    fn forward(
        &self,
        (upstream, target): (&str, &str),
        rewritten: bool,
        report: &mut Report,
    ) -> Result<bool> {
        let merged = self.git(&["merge", "--ff-only", "--quiet", target])?;
        if merged.ok() {
            return Ok(true);
        }
        if let Some(step) = open_step(self.ctx) {
            note_open_step(step, report);
        } else {
            let why = self.why_not_forward(target, rewritten, &merged.stderr)?;
            report.notes.push(format!(
                "cannot fast-forward to {upstream} because {why}; the agent's repository remains unchanged until `heimr sync` is run on the agent's Mac"
            ));
            report.behind = Some(why);
        }
        Ok(true)
    }

    fn config_at(&self, target: &str) -> Result<Result<Config>> {
        let spec = format!("{target}:./{CONFIG_FILE}");
        if let Err(e) = repo::plain_config(
            (self.ctx.sys, &self.ctx.repo),
            &|args| self.git(args),
            target,
        ) {
            return Ok(Err(e));
        }
        let shown = self.git(&["show", &spec])?;
        Ok(shown
            .ok()
            .then_some(shown.stdout)
            .context("missing")
            .and_then(config_text)
            .and_then(|text| Config::parse(&text))
            .and_then(|c| Ok(c.with_base(base::at(&|args| self.git(args), target)?))))
    }

    fn load_problem(&self, target: &str) -> Result<Option<anyhow::Error>> {
        let ctx = self.ctx;
        let loads = self
            .config_at(target)?
            .and_then(|c| {
                let names = c.machine_names();
                let listed_here = ctx.machine_explicit
                    || ctx.config.root.machine.contains_key(&ctx.machine);
                if listed_here && !names.is_empty() && !names.contains(&ctx.machine) {
                    anyhow::bail!(SectionGone(format!(
                        "it has no {section} section any more (known: {}); if that Mac has a new name there, run `heimr sync` on the agent's Mac and then `heimr machine rename {old} <new name>`, otherwise restore the section",
                        names.join(", "), section = crate::tomlutil::machine_header(&ctx.machine), old = crate::output::quoted_names(&[&ctx.machine]))));
                }
                c.desired_for(&ctx.machine)
            });
        Ok(loads.err())
    }

    fn reaches_out(&self, upstream: &str, target: &str) -> Result<Option<String>> {
        let range = format!("HEAD...{target}");
        let changed = self.git(&[
            "diff",
            "--name-only",
            "--no-relative",
            "-z",
            &range,
            "--",
            ":(top,icase).lfsconfig",
            ":(top,icase).gitmodules",
        ])?;
        if !changed.ok() {
            return Ok(Some(format!(
                "git could not compare .lfsconfig and .gitmodules with {upstream} ({}); not merged, nothing applied",
                changed.stderr.trim()
            )));
        }
        Ok(changed
            .stdout_str()
            .split('\0')
            .find(|f| !f.is_empty())
            .map(|file| {
                format!(
                    "{file} changes on {upstream} and names the servers Git and git-lfs fetch from; the agent takes such a change only from signed commits, and `heimr sync` in a terminal takes it now; not merged, nothing applied"
                )
            }))
    }
}

#[derive(Debug)]
pub(crate) struct SectionGone(String);

impl std::fmt::Display for SectionGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SectionGone {}

pub(crate) fn incoming_problem(ctx: &Ctx, tip: &str) -> Result<Option<anyhow::Error>> {
    let update = Update {
        ctx,
        policy: &load_policy(ctx)?,
        signed: true,
    };
    update.load_problem(tip)
}

fn header_args(ctx: &Ctx, policy: &Policy, notes: &mut Vec<String>) -> Option<String> {
    let path = ctx.expand_home(policy.notify_headers.as_ref()?);
    if !ctx.sys.exists(&path) {
        notes.push(format!("the header file {} is missing", path.display()));
        return None;
    }
    let mode = ctx
        .sys
        .run("stat", &["-f", "%Lp", &path.to_string_lossy()])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim().to_string());
    if let Some(m) = mode {
        if m != "600" && m != "400" {
            notes.push(format!(
                "{} has mode {m}; chmod 600 keeps the credentials private",
                path.display()
            ));
        }
    }
    Some(format!("@{}", path.display()))
}

#[derive(Serialize, Deserialize)]
struct News {
    at: u64,
    title: String,
    text: String,
    body: String,
    kinds: Vec<String>,
    #[serde(default)]
    refused: BTreeMap<String, usize>,
}

const NEWS_KEPT: u64 = 24 * 3600;
const MOST_UNSENT: usize = 20;
const MOST_REFUSALS: usize = 3;
const REFUSED_TEXTS: [&str; 5] = ["400", "413", "414", "415", "422"];
const HTTP_ERROR: i32 = 22;
pub const REPORT: &str = "report.json";

enum Delivery {
    Settled,
    Refused,
    NoAnswer,
}

fn unsent_path(ctx: &Ctx) -> PathBuf {
    remote::beside_state(ctx, "unsent")
}

fn still_agreed(here: &Ctx, policy: &Policy) -> Policy {
    let wanted = &here.config.root.automation.notify;
    let mut agreed = policy.clone();
    agreed
        .notify
        .retain(|kind, url| wanted.get(kind) == Some(url));
    agreed
}

fn news_from(here: &Ctx, policy: &Policy, report: &Report, fresh: Option<&Answer>) -> News {
    for (kind, url) in &here.config.root.automation.notify {
        if policy.notify.get(kind) != Some(url) {
            ui::warn(&format!(
                "the repo points {kind} to {url}, which was not recorded when the agent was installed; reinstall the agent to accept it"
            ));
        }
    }
    News {
        at: now(),
        title: format!(
            "Title: heimr {}",
            report.machine.replace(|c: char| c.is_control(), " ")
        ),
        text: without_credentials(&notify_text(report, fresh)),
        body: without_credentials(&serde_json::to_string(report).unwrap_or_default()),
        kinds: policy.notify.keys().cloned().collect(),
        refused: BTreeMap::new(),
    }
}

fn unsent(ctx: &Ctx) -> Vec<News> {
    let bytes = ctx.sys.read(&unsent_path(ctx)).ok().flatten();
    let mut kept: Vec<News> = bytes
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    kept.retain(|n| now() < n.at.saturating_add(NEWS_KEPT));
    kept
}

fn send_news(ctx: &Ctx, policy: &Policy, headers: Option<&str>, fresh: Option<News>) {
    let mut queue = unsent(ctx);
    queue.extend(fresh);
    if policy.notify_headers.is_some() && headers.is_none() && !queue.is_empty() {
        ui::warn("nothing was sent; fix the header file first");
    } else {
        for target in &policy.notify {
            send_to_target(ctx, target, headers, &mut queue);
        }
    }
    for news in &mut queue {
        news.kinds.retain(|k| policy.notify.contains_key(k));
    }
    queue.retain(|n| !n.kinds.is_empty());
    keep_unsent(ctx, &queue);
}

fn send_to_target(
    ctx: &Ctx,
    (kind, url): (&String, &String),
    headers: Option<&str>,
    queue: &mut [News],
) {
    let waiting = queue.iter_mut().filter(|n| n.kinds.contains(kind));
    let mut least_refused_first: Vec<&mut News> = waiting.collect();
    least_refused_first.sort_by_key(|n| n.refused.get(kind).copied().unwrap_or_default());
    let mut refusals = 0;
    for news in least_refused_first {
        match sent_to(ctx, (kind, url), headers, news) {
            Delivery::Settled => news.kinds.retain(|k| k != kind),
            Delivery::Refused => {
                *news.refused.entry(kind.clone()).or_default() += 1;
                refusals += 1;
            }
            Delivery::NoAnswer => return,
        }
        if refusals == MOST_REFUSALS {
            return;
        }
    }
}

fn keep_unsent(ctx: &Ctx, queue: &[News]) {
    let path = unsent_path(ctx);
    if queue.is_empty() {
        if ctx.sys.exists(&path) {
            let _ = ctx.sys.remove(&path);
        }
        return;
    }
    let latest = &queue[queue.len().saturating_sub(MOST_UNSENT)..];
    if let Ok(bytes) = serde_json::to_vec_pretty(latest) {
        let _ = ctx.sys.write(&path, &bytes, Some(0o600));
    }
}

fn sent_to(ctx: &Ctx, (kind, url): (&str, &str), headers: Option<&str>, news: &News) -> Delivery {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        ui::warn(&format!(
            "notification target {url:?} is not a URL, skipped"
        ));
        return Delivery::Settled;
    }
    if headers.is_some() && !url.starts_with("https://") {
        ui::warn(&format!(
            "notification target {url:?} is not https, so the header file is not sent there; skipped"
        ));
        return Delivery::Settled;
    }
    let mut args: Vec<&str> = vec!["-fsS", "-m", "10"];
    if let Some(h) = headers {
        args.extend(["-H", h]);
    }
    match kind {
        "ntfy" => args.extend(["-H", news.title.as_str(), "--data-raw", news.text.as_str()]),
        "webhook" => args.extend([
            "-H",
            "content-type: application/json",
            "--data-raw",
            news.body.as_str(),
        ]),
        _ => return Delivery::Settled,
    }
    args.push("--");
    args.push(url);
    let (answered, why) = match ctx.sys.run("curl", &args) {
        Ok(o) if o.ok() => return Delivery::Settled,
        Ok(o) => (o.code == HTTP_ERROR, o.stderr.trim().to_string()),
        Err(e) => (false, format!("{e:#}")),
    };
    if answered && refuses_the_text(&why) {
        ui::warn(&format!(
            "{kind} refused a notification, and heimr does not send it again: {why}"
        ));
        return Delivery::Settled;
    }
    ui::warn(&format!(
        "notification to {kind} failed, and a later run tries it again: {why}"
    ));
    if answered {
        Delivery::Refused
    } else {
        Delivery::NoAnswer
    }
}

fn refuses_the_text(why: &str) -> bool {
    why.rsplit_once("returned error: ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .is_some_and(|status| REFUSED_TEXTS.contains(&status))
}

fn notify_text(report: &Report, fresh: Option<&Answer>) -> String {
    format!(
        "{}: {} applied, {} to apply, {} to capture, {} in conflict{}{}{}",
        report.machine,
        report.applied.len(),
        report.to_apply,
        report.to_capture,
        report.conflicts,
        if report.unread.is_empty() {
            String::new()
        } else {
            format!("; {} could not be read", listing(&report.unread))
        },
        if report.notes.is_empty() {
            String::new()
        } else {
            format!("; {}", report.notes.join("; "))
        },
        fresh
            .map(|a| format!("; {}", remote::summary(a)))
            .unwrap_or_default()
    )
}

pub fn without_credentials(text: &str) -> String {
    hidden_in_addresses(text, |_, _| true)
}

pub fn without_secrets(text: &str) -> String {
    hidden_in_addresses(text, |before, login| {
        !before.ends_with("ssh://") || login.contains(':')
    })
}

pub fn without_login(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let over_ssh = scheme.to_lowercase().split('+').any(|part| part == "ssh");
    let place = match authority.rsplit_once('@') {
        Some((login, host)) if over_ssh => {
            let user = login.split_once(':').map_or(login, |(user, _)| user);
            format!("{user}@{host}")
        }
        Some((_, host)) => host.to_string(),
        None => authority.to_string(),
    };
    format!("{scheme}://{place}{}", without_tokens(path))
}

const TOKEN_NAMES: [&str; 14] = [
    "token",
    "access_token",
    "auth_token",
    "private_token",
    "refresh_token",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "pass",
    "secret",
    "client_secret",
    "sig",
    "signature",
];

pub fn filled_in_later(value: &str) -> bool {
    let braces = value
        .split_once('{')
        .is_some_and(|(_, rest)| rest.contains('}'));
    let variable = value.starts_with('$') || value.contains("$(") || braces;
    variable || value.contains("%s") || value.contains("%@")
}

fn token_in(part: &str) -> bool {
    let Some((name, value)) = part.split_once('=') else {
        return false;
    };
    let number = value
        .chars()
        .all(|c| c.is_ascii_digit() || "+-.,".contains(c));
    TOKEN_NAMES.contains(&name.to_lowercase().as_str())
        && value.chars().count() >= crate::secrets::template::SHORTEST_VALUE
        && !number
        && !filled_in_later(value)
}

fn without_tokens(path: &str) -> String {
    let starts = |c: char| "?&#".contains(c);
    let mut out = String::with_capacity(path.len());
    let mut opened = None;
    let mut rest = path;
    while !rest.is_empty() {
        let first = rest.chars().next().filter(|c| starts(*c));
        let from = first.map_or(0, char::len_utf8);
        let end = rest[from..].find(starts).map_or(rest.len(), |at| from + at);
        let part = &rest[from..end];
        rest = &rest[end..];
        let sign = match first {
            Some('&') => opened.take().or(first),
            _ => first,
        };
        if token_in(part) {
            opened = sign.filter(|c| *c != '&');
            continue;
        }
        opened = None;
        out.extend(sign);
        out.push_str(part);
    }
    out
}

fn with_hidden_tokens(text: &str) -> String {
    let ends = |c: char| c.is_whitespace() || "\"'<>`\\".contains(c);
    let starts = ['?', '&', '#'];
    let hide = |piece: &str| {
        let part = piece.strip_suffix(starts).unwrap_or(piece);
        match part.split_once('=').filter(|_| token_in(part)) {
            Some((name, _)) => format!("{name}=***{}", &piece[part.len()..]),
            None => piece.to_string(),
        }
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let end = rest[at..].find(ends).map_or(rest.len(), |i| at + i);
        out.push_str(&rest[..at]);
        out.extend(rest[at..end].split_inclusive(starts).map(hide));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn addresses_with_secrets(text: &str) -> Vec<&str> {
    let ends = |c: char| c.is_whitespace() || c.is_control() || "\"'<>`\\".contains(c);
    let in_scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("://").map(|i| from + i) {
        let start = from + text[from..at].trim_end_matches(in_scheme).len();
        let end = text[at..].find(ends).map_or(text.len(), |i| at + i);
        let address = &text[start..end];
        if without_secrets(address) != address {
            found.push(address);
        }
        from = end;
    }
    found
}

pub fn login_note(one: &str, other: &str) -> Option<String> {
    let (one, other) = (addresses_with_secrets(one), addresses_with_secrets(other));
    let hidden = |list: &[&str], known: &[&str]| -> BTreeSet<String> {
        let changed = list.iter().filter(|a| !known.contains(a));
        changed.map(|a| without_secrets(a)).collect()
    };
    let (ours, theirs) = (hidden(&one, &other), hidden(&other, &one));
    let both: Vec<String> = ours.intersection(&theirs).cloned().collect();
    match both.len() {
        0 => None,
        1 => Some(format!("the login in {} differs", both[0])),
        _ => Some(format!("the logins in {} differ", listing(&both))),
    }
}

pub fn login_suffix(one: &str, other: &str) -> String {
    login_note(one, other)
        .map(|n| format!("; {n}"))
        .unwrap_or_default()
}

fn hidden_in_addresses(text: &str, hidden: fn(&str, &str) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || "/?#\"'<>`\\".contains(c))
            .unwrap_or(tail.len());
        rest = match tail[..end].rfind('@') {
            Some(sign) if hidden(head, &tail[..sign]) => {
                out.push_str("***");
                &tail[sign..]
            }
            _ => tail,
        };
    }
    out.push_str(rest);
    with_hidden_tokens(&out)
}

pub fn macos_version(ctx: &Ctx) -> Option<String> {
    let said = ctx.sys.run("sw_vers", &["-productVersion"]).ok()?;
    let version = said.stdout_str().trim().to_string();
    (said.ok() && !version.is_empty()).then_some(version)
}

fn fill_counts(ctx: &Ctx, report: &mut Report, rows: &[Row]) {
    report.updates = commands::updates_waiting(ctx, rows);
    report.in_sync = count(rows, Status::InSync);
    report.to_apply = count(rows, Status::Apply);
    report.to_capture = count(rows, Status::Capture);
    report.conflicts = count(rows, Status::Conflict);
    report.new = count(rows, Status::New);
    report.unmanaged = count(rows, Status::Unmanaged);
    report.waiting = rows
        .iter()
        .filter(|r| matches!(r.status, Status::New | Status::Conflict))
        .map(|r| r.entry.label.clone())
        .collect();
    report.unread = unread_names(rows);
}

pub(crate) fn unread_names(rows: &[Row]) -> Vec<String> {
    let mut unread: Vec<String> = crate::commands::unread_areas()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    unread.extend(
        rows.iter()
            .filter(|r| r.status == Status::Unreadable)
            .map(|r| r.entry.label.clone()),
    );
    unread
}

fn refuse_waiting(ctx: &Ctx, far: &mut remote::Run, why: &str, report: &mut Report) {
    if let Err(e) = far.refuse_waiting(ctx, why) {
        report
            .notes
            .push(format!("requests from other Macs could not be read: {e:#}"));
    }
    note_requests(far, report);
}

fn note_requests(far: &remote::Run, report: &mut Report) {
    report.mode = far.mode_name();
    report.answer = far.shown();
    report.counted = far.counted();
    report.taken = far.taken();
    report.settled = far.settled();
    report.put_off = far.put_off();
}

fn before_the_run(ctx: &Ctx, state: &State, trusted: bool, report: &mut Report) {
    let number = crate::machines::number_note(ctx, state, "the agent's Mac");
    report.notes.extend(number);
    if login_needed(ctx) {
        report.notes.push(NO_SESSION.into());
    }
    if crate::secrets::trouble(ctx).is_some() {
        report.notes.push(NO_NOTES.into());
    }
    if trusted {
        crate::taps::follow_checked_copy(ctx);
    }
    crate::machines::left::settle_without_files(ctx);
}

pub fn run(ctx: &Ctx, state: &mut State, do_apply: bool) -> Result<i32> {
    let (policy, damaged) = own_records(ctx);
    settle_logs(ctx);
    let mut run = AgentRun::start(ctx);
    if let Some(why) = damaged.or_else(|| broken_by_hand(ctx)) {
        return run.not_loaded(&policy, ctx, state, &why);
    }
    let signed = policy.require_signed || ctx.config.root.automation.require_signed;
    let trusted = update_repo(ctx, &policy, signed, state, &mut run.report)?;
    if !trusted {
        run.report.ok = false;
        run.report.why = run.report.notes.last().cloned();
    }
    let mut ctx2 = match with_its_section(ctx) {
        Ok(c) => c,
        Err(e) => return run.not_loaded(&policy, ctx, state, &not_loading(&e)),
    };
    ctx2.no_root = true;
    ctx2.no_session = ctx.no_session;
    before_the_run(&ctx2, state, trusted, &mut run.report);
    run.far.settle(&ctx2);
    if let Some(text) = commands::too_old(&ctx2) {
        run.report.notes.push(too_old_note(&ctx2, &text));
        return run.give_up(&policy, &ctx2, state, &text);
    }
    if let Some(why) = nothing_to_do_here(&ctx2, state) {
        run.report.notes.push(format!("{why}; nothing applied"));
        return run.give_up(&policy, &ctx2, state, &why);
    }
    run.report.notes.extend(daily_interfaces(&ctx2));
    let rows = commands::collect(&ctx2, state, None, None)?;
    commands::remember_here(&ctx2, &rows, state);
    fill_counts(&ctx2, &mut run.report, &rows);
    let auto = effective_areas(&policy, &ctx2.config);
    let wanted: Vec<&Row> = rows
        .iter()
        .filter(|r| r.status == Status::Apply && auto.iter().any(|a| a == r.entry.area().name()))
        .collect();
    let unfinished = unfinished_work(ctx, &policy);
    if let Some(work) = unfinished
        .as_ref()
        .filter(|_| do_apply && !wanted.is_empty())
    {
        run.report.notes.push(work.note());
        run.report.blocked = Some(work.there());
    }
    if trusted && do_apply && !wanted.is_empty() && unfinished.is_none() {
        run.apply_wanted(&policy, &ctx2, state, wanted)?;
    }
    note_changed_base(&ctx2, &mut run.report);
    let ground = remote::Ground {
        policy: &policy,
        trusted,
        signed: trusted && signed && policy.signers.is_some(),
        unfinished: unfinished.as_ref(),
        may_apply: do_apply,
        rows: run.report.applied.is_empty().then_some(rows.as_slice()),
    };
    run.answer_requests(&ctx2, state, &ground)?;
    state.save(ctx.sys)?;
    finish(ctx, &ctx2, &policy, run.report, &mut run.far)
}

fn note_changed_base(ctx: &Ctx, report: &mut Report) {
    let problem = ctx.config.base.as_ref().and_then(|base| base.problem());
    let told = |problem: &String| report.notes.iter().any(|note| note.contains(problem));
    if let Some(problem) = problem.filter(|problem| !told(problem)) {
        report.notes.push(problem);
    }
}

fn own_records(ctx: &Ctx) -> (Policy, Option<String>) {
    match policy_for_the_run(ctx) {
        Ok(policy) => (policy, damaged_state(ctx)),
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            let why = format!(
                "the agent policy {} cannot be used; `heimr agent install --reset` writes a new one",
                ui::tilde(&ctx.home, &policy_path(ctx))
            );
            (Policy::default(), Some(why))
        }
    }
}

fn damaged_state(ctx: &Ctx) -> Option<String> {
    State::load(ctx.sys, &ctx.state_path).err()?;
    Some(format!(
        "the state file {} cannot be read; it only records what heimr last saw in sync, so it can be deleted, and heimr then treats every difference as new",
        ui::tilde(&ctx.home, &ctx.state_path)
    ))
}

fn broken_by_hand(ctx: &Ctx) -> Option<String> {
    let here = Ctx::load_with(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(ctx.machine.clone()),
        Some(ctx.state_path.clone()),
        true,
    );
    let loads = here.is_ok();
    let e = match here {
        Ok(here) if !here.has_no_section() => return None,
        Ok(here) => here.no_such_section(),
        Err(e) => e,
    };
    let last = repo::config_of_the_last_commit(ctx.sys, &ctx.repo)?;
    let machines = &last.root.machine;
    if machines.is_empty() || machines.contains_key(&ctx.machine) {
        return Some(not_loading(&e));
    }
    (!loads).then(|| {
        format!(
            "{}, and the last commit has no {} section",
            not_loading(&e),
            crate::tomlutil::machine_header(&ctx.machine)
        )
    })
}

pub fn lost_its_section(ctx: &Ctx) -> bool {
    let ran = previous_report(ctx).is_some_and(|last| last.machine == ctx.machine);
    let state = State::load(ctx.sys, &ctx.state_path);
    let state = state.unwrap_or_else(|_| State::empty(&ctx.state_path));
    ctx.has_no_section() && ran && held(ctx, &state).is_none()
}

fn with_its_section<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    let fresh = fresh_ctx(ctx)?;
    if fresh.machine_unknown() {
        return Err(fresh.no_such_section());
    }
    Ok(fresh)
}

fn waits_for_commit(ctx: &Ctx, (upstream, target): (&str, &str), report: &mut Report) -> bool {
    let Some(why) = repo::waits_for_commit(ctx, target) else {
        return false;
    };
    report.notes.push(format!(
        "nothing taken from {upstream}: {why}; `heimr commit` on the agent's Mac takes them along, and `heimr sync` then moves them to the new name"
    ));
    report.behind = Some(why);
    true
}

fn nothing_to_do_here(ctx: &Ctx, state: &State) -> Option<String> {
    match ctx.controller() {
        Some(name) => Some(format!(
            "{name} only controls the other Macs of this repository"
        )),
        None => held(ctx, state)
            .map(|held| held.note_from_afar())
            .or_else(|| belongs_to_another(ctx, state).map(|failure| failure.what)),
    }
}

fn not_loading(e: &anyhow::Error) -> String {
    let why = crate::config::without_source(e);
    format!("{CONFIG_FILE} does not load ({why})")
}

fn fresh_ctx<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        ctx.machine_explicit.then(|| ctx.machine.clone()),
        Some(ctx.state_path.clone()),
    )
}

fn too_old_note(ctx: &Ctx, text: &str) -> String {
    let way = commands::self_update_commands(ctx);
    if way.is_empty() {
        format!("{text}; nothing applied until heimr is updated here")
    } else {
        format!(
            "{text}; nothing applied until it is updated here: {}",
            way.join(", then ")
        )
    }
}

struct AgentRun<'a> {
    ctx: &'a Ctx<'a>,
    report: Report,
    far: remote::Run,
}

impl<'a> AgentRun<'a> {
    fn start(ctx: &'a Ctx<'a>) -> Self {
        let mut report = Report {
            machine: ctx.machine.clone(),
            at: now(),
            ok: true,
            version: env!("CARGO_PKG_VERSION").to_string(),
            macos: macos_version(ctx),
            called: crate::machines::new_name(ctx),
            every: installed_here(ctx).and_then(|_| installed_interval(ctx)),
            ..Default::default()
        };
        report.commit = repo::head(ctx.sys, &ctx.repo);
        let far = remote::Run::load(ctx, &mut report.notes);
        AgentRun { ctx, report, far }
    }

    fn not_loaded(
        mut self,
        policy: &Policy,
        here: &Ctx,
        state: &mut State,
        why: &str,
    ) -> Result<i32> {
        self.report.notes.push(format!("{why}; nothing applied"));
        self.give_up(policy, here, state, why)
    }

    fn give_up(mut self, policy: &Policy, here: &Ctx, state: &mut State, why: &str) -> Result<i32> {
        self.report.ok = false;
        self.report.why = Some(why.to_string());
        refuse_waiting(here, &mut self.far, why, &mut self.report);
        state.save(self.ctx.sys)?;
        finish(self.ctx, here, policy, self.report, &mut self.far)
    }

    fn apply_wanted(
        &mut self,
        policy: &Policy,
        here: &Ctx,
        state: &mut State,
        wanted: Vec<&Row>,
    ) -> Result<()> {
        let report = &mut self.report;
        let problems = commands::problems(here)?;
        if let Some(first) = problems.first() {
            let why = format!(
                "check found {} problem(s), nothing applied: {first}",
                problems.len()
            );
            report.why = Some(why.clone());
            report.notes.push(why);
            report.ok = false;
            return Ok(());
        }
        let (held, free): (Vec<&Row>, Vec<&Row>) = wanted
            .into_iter()
            .partition(|r| is_held(here, policy, &r.entry) || waits_for_session(here, &r.entry));
        report.held = held.iter().map(|r| r.entry.label.clone()).collect();
        let (safe, root): (Vec<&Row>, Vec<&Row>) =
            free.into_iter().partition(|r| !r.entry.needs_root);
        report.skipped_root = root.iter().map(|r| r.entry.label.clone()).collect();
        if safe.is_empty() {
            return Ok(());
        }
        let _recording = journal::begin_at(here, journal::Origin::Agent, remote::head(here));
        let applied = commands::apply_selected(here, state, &safe, false)?;
        let written = commands::written(here, state, &safe, &applied.keys)?;
        let missing = safe.len().saturating_sub(written.count());
        let differ = (!written.differ.is_empty()).then(|| commands::still_differ(&written.differ));
        report.applied = written.held;
        let reason = applied.failed.first().cloned().or(applied.missed);
        report.notes.extend(applied.notes);
        if !applied.failed.is_empty() || missing > 0 {
            report.ok = false;
            report.why = reason;
            report.notes.extend(applied.failed);
        }
        if let Some(why) = differ {
            report.ok = false;
            report.why.get_or_insert_with(|| why.clone());
            report.notes.push(why);
        }
        if missing > 0 {
            report.notes.push(format!(
                "{} could not be applied; the notes above show the reason",
                crate::output::n(missing, "entry", "entries")
            ));
        }
        report.to_apply = report.to_apply.saturating_sub(report.applied.len());
        report.in_sync += report.applied.len();
        Ok(())
    }

    fn answer_requests(
        &mut self,
        here: &Ctx,
        state: &mut State,
        ground: &remote::Ground,
    ) -> Result<()> {
        self.far.behind = self.report.behind.clone();
        self.far.unfetched = self.report.unfetched.clone();
        match self.far.handle(here, state, ground) {
            Ok(true) if self.far.changed_this_mac() => {
                let rows = commands::collect(here, state, None, None)?;
                commands::remember_here(here, &rows, state);
                fill_counts(here, &mut self.report, &rows);
            }
            Ok(_) => {}
            Err(e) => self
                .report
                .notes
                .push(format!("requests from other Macs could not be read: {e:#}")),
        }
        note_requests(&self.far, &mut self.report);
        Ok(())
    }
}

pub enum Unfinished {
    Step(&'static str),
    Files(Vec<String>),
}

impl Unfinished {
    fn note(&self) -> String {
        match self {
            Unfinished::Step(what) => format!(
                "{what} is not finished in the repository; nothing applied until it is finished or aborted"
            ),
            Unfinished::Files(files) => format!(
                "the repository has uncommitted changes ({}); nothing applied until they are committed or discarded",
                listing(files)
            ),
        }
    }

    fn there(&self) -> String {
        match self {
            Unfinished::Step(what) => format!("{what} is not finished in its repository"),
            Unfinished::Files(files) => {
                format!("its repository has uncommitted changes: {}", listing(files))
            }
        }
    }

    pub fn refusal(&self) -> String {
        match self {
            Unfinished::Step(what) => format!("{what} is not finished in the repository here"),
            Unfinished::Files(files) => format!(
                "the repository here has uncommitted changes: {}",
                listing(files)
            ),
        }
    }
}

fn open_step(ctx: &Ctx) -> Option<&'static str> {
    let kept_by_git = [
        ("MERGE_HEAD", "a merge"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
        ("REVERT_HEAD", "a revert"),
    ];
    let open = |(name, step)| repo::left_open(ctx.sys, &ctx.repo, name).then_some(step);
    let left = || kept_by_git.into_iter().find_map(open);
    repo::history_step(ctx.sys, &ctx.repo).or_else(left)
}

fn note_open_step(step: &str, report: &mut Report) {
    report.notes.push(format!(
        "{step} is not finished in the repository, so new commits do not arrive until it is finished or aborted"
    ));
    report.behind = Some(format!("{step}{STEP_OPEN}"));
}

fn unfinished_work(ctx: &Ctx, policy: &Policy) -> Option<Unfinished> {
    if let Some(step) = open_step(ctx) {
        return Some(Unfinished::Step(step));
    }
    let files = uncommitted_files(ctx, policy);
    (!files.is_empty()).then_some(Unfinished::Files(files))
}

const UNSAVED_CONFIG: &str = "heimr.toml.tmp";

fn uncommitted_files(ctx: &Ctx, policy: &Policy) -> Vec<String> {
    if !repo::is_git(ctx.sys, &ctx.repo) {
        return Vec::new();
    }
    let listed = |args: &[&str]| -> Vec<String> {
        git(ctx, policy, args)
            .map(|o| {
                o.stdout_str()
                    .split('\0')
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut files = listed(&["ls-files", "--others", "--exclude-standard", "-z"]);
    files.retain(|f| !is_unfinished(f) && f.as_str() != UNSAVED_CONFIG);
    files.extend(listed(&["diff", "--name-only", "-z", "HEAD"]));
    files.retain(|f| f.rsplit('/').next() != Some(".DS_Store"));
    files.sort();
    files.dedup();
    files
}

pub fn listing(names: &[String]) -> String {
    const SHOWN: usize = 10;
    let mut text = names
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > SHOWN {
        text.push_str(&format!(" and {} more", names.len() - SHOWN));
    }
    text
}

pub fn tail_lines(bytes: &[u8], keep: usize) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(keep);
    let mut out = lines[start..].join("\n");
    out.push('\n');
    out.into_bytes()
}

pub fn trim_stream(ctx: &Ctx, name: &str) -> Result<()> {
    let path = log_dir(ctx).join(name);
    if let Some(bytes) = ctx.sys.read(&path)? {
        if bytes.len() > STREAM_MAX {
            ctx.sys
                .overwrite(&path, &bytes[bytes.len() - STREAM_KEEP..])?;
        }
    }
    Ok(())
}

fn previous_report(ctx: &Ctx) -> Option<Report> {
    let bytes = ctx.sys.read(&earlier_log(ctx, REPORT)).ok().flatten()?;
    serde_json::from_slice(&bytes).ok()
}

fn is_news(ctx: &Ctx, report: &Report) -> bool {
    if !report.applied.is_empty() {
        return true;
    }
    match previous_report(ctx) {
        Some(p) => {
            p.ok != report.ok
                || p.conflicts != report.conflicts
                || p.notes != report.notes
                || p.held != report.held
                || p.unread != report.unread
                || p.to_apply < report.to_apply
                || p.new < report.new
                || p.answer != report.answer
        }
        None => {
            !report.ok
                || report.conflicts > 0
                || !report.unread.is_empty()
                || !report.notes.is_empty()
                || report.to_apply > 0
                || report.new > 0
                || report.answer.is_some()
        }
    }
}

fn finish(
    ctx: &Ctx,
    here: &Ctx,
    policy: &Policy,
    mut report: Report,
    far: &mut remote::Run,
) -> Result<i32> {
    let policy = &still_agreed(here, policy);
    let dir = log_dir(ctx);
    let mut header_notes = Vec::new();
    let headers = header_args(ctx, policy, &mut header_notes);
    report.notes.extend(header_notes);
    report.undo = far.last_run(ctx);
    note_failing_fetches(ctx, &mut report);
    let news = is_news(ctx, &report);
    ctx.sys.write(
        &settled_log(ctx, REPORT),
        &serde_json::to_vec_pretty(&report)?,
        Some(0o600),
    )?;
    let line = format!(
        "{} {} commit {} in_sync {} apply {} capture {} conflict {} new {} unmanaged {} applied {} held {} notes {}\n",
        report.at,
        report.machine,
        report.commit.as_deref().map_or("-", short),
        report.in_sync,
        report.to_apply,
        report.to_capture,
        report.conflicts,
        report.new,
        report.unmanaged,
        report.applied.len(),
        report.held.len(),
        report.notes.len()
    );
    let mut log = ctx.sys.read(&dir.join("agent.log"))?.unwrap_or_default();
    log.extend_from_slice(line.as_bytes());
    ctx.sys.write(
        &dir.join("agent.log"),
        &tail_lines(&log, LOG_LINES),
        Some(0o600),
    )?;
    trim_stream(ctx, "agent.out")?;
    trim_stream(ctx, "agent.err")?;
    let at_terminal = ui::out().tty;
    if !at_terminal {
        ui::text(&line);
    }
    for n in &report.notes {
        ui::note(n);
    }
    let fresh = news.then(|| news_from(here, policy, &report, far.fresh.as_ref()));
    send_news(ctx, policy, headers.as_deref(), fresh);
    far.finish(ctx, &report);
    if at_terminal {
        show_run(&report);
    }
    Ok(if report.ok { 0 } else { 1 })
}

fn show_run(report: &Report) {
    for key in &report.applied {
        ui::note(&format!("applied {key}"));
    }
    if !report.waiting.is_empty() {
        ui::hint("heimr status", "shows the entries that require a decision");
    }
    let mark = if report.ok {
        ui::Mark::Ok
    } else {
        ui::Mark::Fail
    };
    ui::done(mark, &run_summary(report));
}

pub fn run_summary(report: &Report) -> String {
    let open: Vec<(usize, &str)> = [
        (report.to_apply, "to apply"),
        (report.to_capture, "to capture"),
        (report.conflicts, "in conflict"),
        (report.new, "new"),
        (report.unmanaged, "unmanaged"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .collect();
    let total = report.in_sync + open.iter().map(|(count, _)| count).sum::<usize>();
    if !report.ok && total == 0 {
        return "The run stopped before it compared anything.".into();
    }
    let entries = crate::output::n(total, "entry", "entries");
    let mut text = format!("{} of {entries} in sync", report.in_sync);
    if !open.is_empty() {
        let parts: Vec<String> = open.iter().map(|(c, what)| format!("{c} {what}")).collect();
        text.push_str(&format!("; {}", parts.join(", ")));
    }
    if !report.unread.is_empty() {
        text.push_str(&format!("; {} could not be read", listing(&report.unread)));
    }
    text.push('.');
    text
}

pub fn plist_path(ctx: &Ctx) -> PathBuf {
    ctx.home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

pub fn uid(ctx: &Ctx) -> Result<String> {
    let out = ctx.sys.run("id", &["-u"])?;
    if !out.ok() {
        bail!("cannot read the user id");
    }
    Ok(out.stdout_str().trim().to_string())
}

pub fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn carried_policy(ctx: &Ctx, given: Policy, fresh: bool) -> Result<Policy> {
    if fresh {
        return Ok(given);
    }
    let earlier = load_policy(ctx).context("--reset starts from an empty policy")?;
    let merged = Policy {
        allow: if given.allow.is_empty() {
            earlier.allow.clone()
        } else {
            given.allow.clone()
        },
        require_signed: given.require_signed || earlier.require_signed,
        signers: given.signers.clone().or(earlier.signers.clone()),
        notify_headers: given
            .notify_headers
            .clone()
            .or(earlier.notify_headers.clone()),
        notify: earlier.notify.clone(),
        domains: if given.domains.is_empty() {
            earlier.domains.clone()
        } else {
            given.domains.clone()
        },
        git_key: given.git_key.clone().or(earlier.git_key.clone()),
    };
    if merged != given {
        ui::note("policy settings left out of this call keep their values from the last install; --reset starts from an empty policy");
    }
    Ok(merged)
}

fn remote_note(ctx: &Ctx, installed: bool) {
    let Ok(Some(grant)) = remote::load_grant(ctx) else {
        return;
    };
    ui::note(&if installed {
        format!(
            "this Mac still allows requests from other Macs in mode {}, and the agent answers them again; heimr remote off switches remote control off",
            grant.mode
        )
    } else {
        format!(
            "this Mac still allows requests from other Macs in mode {}, but nothing answers them until the next heimr agent install; heimr remote off switches remote control off",
            grant.mode
        )
    });
}

pub fn install(ctx: &Ctx, interval: Option<u64>, binary: &str, policy: Policy) -> Result<i32> {
    let interval = interval
        .or(ctx.config.root.automation.interval)
        .or_else(|| installed_interval(ctx));
    let before = owner_elsewhere(ctx, &plist_path(ctx));
    let earlier = remote::earlier_setups(ctx);
    let placed = put_in_place(ctx, interval, binary, policy);
    tell_takeover(ctx, before);
    let (policy, interval) = placed?;
    remote::replace_earlier(ctx, &earlier)?;
    print_policy(ctx, &policy);
    let hold = hold(ctx);
    if hold.is_none() {
        remote_note(ctx, true);
    }
    if ctx.config.root.automation.require_signed && policy.signers.is_none() {
        ui::note(
            "the repo requires signed commits, and without --signers the agent applies nothing",
        );
    }
    ui::done(
        ui::Mark::Ok,
        &format!(
            "Agent installed: {} every {interval} s, repo {}, log in {}.",
            LABEL,
            absolute(&ctx.repo).display(),
            log_dir(ctx).display()
        ),
    );
    hold.iter().for_each(ui::failure);
    Ok(i32::from(hold.is_some()))
}

pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn state_file(ctx: &Ctx, path: &Path) -> PathBuf {
    let path = absolute(path);
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => ctx.sys.resolve(folder).join(name),
        _ => path,
    }
}

pub fn has_its_default_state(ctx: &Ctx) -> bool {
    let (repo, machine) = (ctx.repo.clone(), ctx.machine.clone());
    Ctx::without_config(ctx.sys, Some(repo), Some(machine), None)
        .is_ok_and(|own| state_file(ctx, &own.state_path) == state_file(ctx, &ctx.state_path))
}

fn job_plists(ctx: &Ctx) -> Vec<PathBuf> {
    let mut plists = vec![plist_path(ctx), remote::poll_plist(ctx)];
    if crate::background::other_account(ctx).is_none() {
        plists.push(crate::background::plist_path());
    }
    plists
}

pub fn without_a_repository<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    worked_for(ctx, |owner| matches!(owner, Owner::Nowhere(_)))
}

pub fn for_another_repository<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    worked_for(ctx, |owner| matches!(owner, Owner::Elsewhere(_)))
}

fn worked_for<'a>(ctx: &Ctx<'a>, wanted: fn(&Owner) -> bool) -> Vec<Ctx<'a>> {
    let mut found: Vec<Ctx<'a>> = Vec::new();
    for plist in job_plists(ctx) {
        if !owner(ctx, &plist).is_some_and(|owner| wanted(&owner)) {
            continue;
        }
        let Some(other) = Installed::read(ctx, &plist).and_then(|job| job.ctx(ctx)) else {
            continue;
        };
        let known = std::iter::once(&ctx.state_path)
            .chain(found.iter().map(|earlier| &earlier.state_path))
            .any(|path| state_file(ctx, path) == state_file(ctx, &other.state_path));
        if !known {
            found.push(other);
        }
    }
    found
}

pub fn under_other_states<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    let mut found: Vec<Ctx<'a>> = Vec::new();
    for plist in job_plists(ctx) {
        let Some(job) = Installed::read(ctx, &plist) else {
            continue;
        };
        let (Some(repo), Some(state)) = (job.path("--repo"), job.path("--state")) else {
            continue;
        };
        let known = std::iter::once(&ctx.state_path)
            .chain(found.iter().map(|other| &other.state_path))
            .any(|path| state_file(ctx, path) == state_file(ctx, &state));
        if known || ctx.sys.resolve(&repo) != ctx.sys.resolve(&ctx.repo) {
            continue;
        }
        let machine = job.option("--machine").unwrap_or(&ctx.machine).to_string();
        found.extend(
            Ctx::without_config(ctx.sys, Some(ctx.repo.clone()), Some(machine), Some(state)).ok(),
        );
    }
    found
}

pub fn other_state_note(ctx: &Ctx, state: &Path) -> String {
    format!(
        "the agent works with {}, because it was set up before the folder of the repository was moved or renamed, or with another --state",
        ui::tilde(&ctx.home, state)
    )
}

fn run_command(ctx: &Ctx) -> String {
    let others = under_other_states(ctx);
    let Some(other) = others.first() else {
        return "heimr agent run".into();
    };
    let quoted = crate::output::shell_quote;
    let machine = if other.machine == ctx.machine {
        String::new()
    } else {
        format!(" --machine {}", quoted(&other.machine))
    };
    format!(
        "heimr{machine} --state {} agent run",
        quoted(&other.state_path.to_string_lossy())
    )
}

pub fn installed_interval(ctx: &Ctx) -> Option<u64> {
    if owner_elsewhere(ctx, &plist_path(ctx)).is_some() {
        return None;
    }
    let bytes = ctx.sys.read(&plist_path(ctx)).ok().flatten()?;
    crate::plistutil::try_parse_dict(&bytes)?
        .get("StartInterval")?
        .as_unsigned_integer()
}

pub fn fresh_interval(ctx: &Ctx) -> u64 {
    ctx.config.root.automation.interval.unwrap_or(900)
}

pub struct Installed {
    pub words: Vec<String>,
    pub git_ssh: Option<String>,
    pub user: Option<String>,
}

impl Installed {
    pub fn read(ctx: &Ctx, path: &Path) -> Option<Installed> {
        let bytes = ctx.sys.read(path).ok().flatten()?;
        let table = crate::plistutil::try_parse_dict(&bytes)?;
        let words = table
            .get("ProgramArguments")?
            .as_array()?
            .iter()
            .filter_map(|w| w.as_string().map(String::from))
            .collect();
        let git_ssh = table
            .get("EnvironmentVariables")
            .and_then(|v| v.as_dictionary())
            .and_then(|d| d.get("GIT_SSH_COMMAND"))
            .and_then(|v| v.as_string())
            .map(String::from);
        let user = table
            .get("UserName")
            .and_then(|v| v.as_string())
            .map(String::from);
        Some(Installed {
            words,
            git_ssh,
            user,
        })
    }

    fn option(&self, name: &str) -> Option<&str> {
        let at = self.words.iter().position(|w| w == name)?;
        self.words.get(at + 1).map(String::as_str)
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        self.option(name).map(|p| Path::new("/").join(p))
    }

    fn ctx<'a>(&self, ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
        let (repo, state) = (self.path("--repo")?, self.path("--state")?);
        let machine = self.option("--machine").unwrap_or(&ctx.machine).to_string();
        Ctx::without_config(ctx.sys, Some(repo), Some(machine), Some(state)).ok()
    }

    fn machine(&self, ctx: &Ctx) -> Option<String> {
        match self.option("--machine") {
            Some(name) => Some(name.to_string()),
            None => ctx.sys.computer_name().ok(),
        }
    }

    fn goes_by(&self, ctx: &Ctx) -> Option<String> {
        if let Some(name) = self.option("--machine") {
            return Some(name.to_string());
        }
        ctx.name_found((&self.path("--repo")?, &self.path("--state")?))
    }

    pub fn acts_like(&self, ctx: &Ctx, other: &Installed) -> bool {
        self.words.first() == other.words.first()
            && self.option("--repo") == other.option("--repo")
            && self.option("--state") == other.option("--state")
            && self.goes_by(ctx) == other.goes_by(ctx)
    }

    pub fn is_named(&self) -> bool {
        self.option("--machine").is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    Here,
    Elsewhere(String),
    Nowhere(String),
}

pub fn owner(ctx: &Ctx, plist: &Path) -> Option<Owner> {
    let job = Installed::read(ctx, plist)?;
    let named = job.option("--repo")?.to_string();
    let repo = job.path("--repo")?;
    Some(
        if ctx.sys.resolve(&repo) == ctx.sys.resolve(&absolute(&ctx.repo)) {
            Owner::Here
        } else if ctx.sys.exists(&repo.join(CONFIG_FILE)) {
            Owner::Elsewhere(named)
        } else {
            Owner::Nowhere(named)
        },
    )
}

pub fn owner_elsewhere(ctx: &Ctx, plist: &Path) -> Option<String> {
    match owner(ctx, plist)? {
        Owner::Elsewhere(repo) => Some(repo),
        _ => None,
    }
}

pub fn repository_elsewhere(ctx: &Ctx) -> Option<String> {
    job_plists(ctx)
        .iter()
        .find_map(|plist| owner_elsewhere(ctx, plist))
}

pub fn has_a_job_for(ctx: &Ctx) -> bool {
    job_plists(ctx)
        .iter()
        .any(|plist| owner(ctx, plist) == Some(Owner::Here))
}

pub fn works_here(ctx: &Ctx, plist: &Path) -> bool {
    shares_state(ctx, plist) && named(ctx, plist, &ctx.machine)
}

fn shares_state(ctx: &Ctx, plist: &Path) -> bool {
    let state = Installed::read(ctx, plist).and_then(|job| job.path("--state"));
    owner(ctx, plist) == Some(Owner::Here)
        && state.is_none_or(|s| state_file(ctx, &s) == state_file(ctx, &ctx.state_path))
}

pub fn lost_note(ctx: &Ctx, repo: &str) -> String {
    if Path::new(repo).is_relative() {
        return format!("the agent on this Mac was installed with the relative path {repo}, which launchd cannot find, so every run fails");
    }
    format!(
        "the agent on this Mac works for {}, and there is no {CONFIG_FILE} there, so every run fails",
        ui::tilde(&ctx.home, Path::new(repo))
    )
}

pub fn unanswered(ctx: &Ctx) -> Option<String> {
    let plist = plist_path(ctx);
    if !ctx.sys.exists(&plist) {
        return Some("the agent is not installed, so no requests are processed; `heimr agent install` sets it up".into());
    }
    match owner(ctx, &plist)? {
        Owner::Here => None,
        Owner::Elsewhere(repo) => Some(format!(
            "the agent on this Mac works for {}, so no requests are processed for this repository; `heimr agent install` takes it over",
            ui::tilde(&ctx.home, Path::new(&repo))
        )),
        Owner::Nowhere(repo) => Some(format!(
            "{}; `heimr agent install` sets it up for this repository",
            lost_note(ctx, &repo)
        )),
    }
}

pub fn switched_off(ctx: &Ctx) -> bool {
    let Ok(uid) = uid(ctx) else {
        return false;
    };
    let session = crate::launchd::ask(ctx.sys, &["print", &format!("gui/{uid}")]);
    installed_here(ctx).is_some()
        && session.is_ok_and(|o| o.ok())
        && loaded(ctx).is_ok_and(|there| !there)
}

pub const SWITCHED_OFF: &str = "The agent is installed, but macOS does not run it. Someone may have switched heimr off in System Settings under General, Login Items, and with that switch off it does not start at login either";

fn installed_here(ctx: &Ctx) -> Option<Installed> {
    let plist = plist_path(ctx);
    (owner(ctx, &plist)? == Owner::Here).then(|| Installed::read(ctx, &plist))?
}

pub fn installed_machine(ctx: &Ctx) -> Option<String> {
    installed_here(ctx)?.option("--machine").map(String::from)
}

pub fn runs_as(ctx: &Ctx) -> Option<String> {
    installed_here(ctx)?.machine(ctx)
}

pub fn as_it_runs<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let job = installed_here(ctx)?;
    let machine = job.option("--machine").map(String::from);
    let state = job.path("--state").or(Some(ctx.state_path.clone()));
    Ctx::load(ctx.sys, Some(ctx.repo.clone()), machine, state).ok()
}

pub fn hold(ctx: &Ctx) -> Option<ui::Failure> {
    let runs = as_it_runs(ctx)?;
    let state = State::load(ctx.sys, &runs.state_path).ok()?;
    let anew = || {
        crate::machines::called_anew(&runs, &state)?;
        crate::machines::held(&runs, &state).map(|held| held.failure())
    };
    crate::machines::no_right_to_speak(&runs, &state).or_else(anew)
}

pub fn named(ctx: &Ctx, plist: &Path, name: &str) -> bool {
    let here = owner(ctx, plist) == Some(Owner::Here);
    let installed = Installed::read(ctx, plist).filter(|_| here);
    installed.and_then(|i| i.machine(ctx)).as_deref() == Some(name)
}

pub(crate) fn finds_itself(ctx: &Ctx, name: &str) -> bool {
    ctx.sys.computer_name().is_ok_and(|own| own == name)
}

pub fn with_name(ctx: &Ctx, plist: &Path, new: &str) -> Result<Vec<u8>> {
    let shown = ui::tilde(&ctx.home, plist);
    let broken = || format!("{shown} is not a file heimr wrote");
    let bytes = ctx.sys.read(plist)?.with_context(broken)?;
    let mut table = crate::plistutil::try_parse_dict(&bytes).with_context(broken)?;
    let words = table
        .get_mut("ProgramArguments")
        .and_then(plist::Value::as_array_mut)
        .with_context(broken)?;
    let at = |words: &[plist::Value], option: &str| {
        words.iter().position(|w| w.as_string() == Some(option))
    };
    match at(words, "--machine") {
        Some(option) if finds_itself(ctx, new) => {
            words.drain(option..words.len().min(option + 2));
        }
        Some(option) => {
            *words.get_mut(option + 1).with_context(broken)? = new.into();
        }
        None => {
            let place = at(words, "--state").with_context(broken)?;
            words.splice(place..place, ["--machine".into(), new.into()]);
        }
    }
    crate::plistutil::to_xml(&plist::Value::Dictionary(table))
}

pub fn missing_program(ctx: &Ctx) -> Option<String> {
    [plist_path(ctx), remote::poll_plist(ctx)]
        .iter()
        .filter_map(|path| Installed::read(ctx, path)?.words.into_iter().next())
        .find(|program| !ctx.sys.exists(Path::new(program)))
}

pub fn loaded(ctx: &Ctx) -> Result<bool> {
    let target = format!("gui/{}/{LABEL}", uid(ctx)?);
    Ok(crate::launchd::ask(ctx.sys, &["print", &target])?.ok())
}

pub fn put_in_place(
    ctx: &Ctx,
    interval: Option<u64>,
    binary: &str,
    mut policy: Policy,
) -> Result<(Policy, u64)> {
    check_install(ctx, &policy)?;
    for file in [
        &mut policy.signers,
        &mut policy.notify_headers,
        &mut policy.git_key,
    ] {
        *file = file.take().map(|f| from_anywhere(&f));
    }
    if policy.notify != ctx.config.root.automation.notify {
        policy.notify = confirmed_targets(ctx)?;
    }
    save_policy(ctx, &policy)?;
    ctx.sys.remove(&upstream_path(ctx))?;
    if policy.require_signed {
        remember_verified(ctx)?;
    }
    let interval = interval
        .or(ctx.config.root.automation.interval)
        .unwrap_or(900)
        .max(60);
    if binary.contains("/target/") {
        ui::warn(&format!(
            "{binary} is in a build directory, and the agent breaks when that directory is cleaned; cargo install --path . installs a copy outside it"
        ));
    }
    let plist = agent_plist(ctx, binary, interval, &policy);
    if owner(ctx, &plist_path(ctx)) != Some(Owner::Here) {
        settle_logs(ctx);
    }
    ctx.sys
        .write(&plist_path(ctx), plist.as_bytes(), Some(0o644))?;
    crate::machines::settle_this_mac(ctx)?;
    restart(ctx)?;
    remote::sync_poll(ctx, binary)?;
    Ok((policy, interval))
}

pub fn tell_takeover(ctx: &Ctx, before: Option<String>) {
    let Some(repo) = before else {
        return;
    };
    if owner(ctx, &plist_path(ctx)) == Some(Owner::Here) {
        ui::warn(&format!(
            "the agent on this Mac worked for {} until now and is set up for this repository from now on",
            ui::tilde(&ctx.home, Path::new(&repo))
        ));
    }
}

fn from_anywhere(file: &str) -> String {
    if file == "~" || file.starts_with("~/") {
        return file.to_string();
    }
    absolute(Path::new(file)).to_string_lossy().into_owned()
}

pub fn restart(ctx: &Ctx) -> Result<()> {
    let path = plist_path(ctx);
    let uid = uid(ctx)?;
    let _ = ctx
        .sys
        .run("launchctl", &["bootout", &format!("gui/{uid}/{LABEL}")]);
    if !ctx.sys.exists(&path) {
        return Ok(());
    }
    let out = ctx.sys.run(
        "launchctl",
        &["bootstrap", &format!("gui/{uid}"), &path.to_string_lossy()],
    )?;
    if !out.ok() {
        return loads_at_login(ctx, LABEL, &out);
    }
    Ok(())
}

pub fn loads_at_login(ctx: &Ctx, label: &str, out: &Output) -> Result<()> {
    if crate::background::session_here(ctx.sys) != Some(false) {
        let uid = uid(ctx)?;
        if crate::launchd::disabled(ctx, &uid)
            .iter()
            .any(|l| l == label)
        {
            bail!("launchd does not start {label}, because it is switched off there\n`launchctl enable gui/{uid}/{label}` switches it on, then run this again");
        }
        bail!("launchctl bootstrap failed: {}", out.stderr.trim());
    }
    let at_screen = crate::background::console_user(ctx.sys).unwrap_or_default();
    if at_screen != "root" {
        ui::note(&format!(
            "{at_screen} is logged in at the screen, so launchd takes {label} only once this account logs in there"
        ));
        return Ok(());
    }
    ui::note(&format!(
        "no user is logged in at the screen, so launchd takes {label} only at the next login there; heimr agent install --background runs the agent until then"
    ));
    Ok(())
}

fn confirmed_targets(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let wanted = ctx.config.root.automation.notify.clone();
    if wanted.is_empty() {
        return Ok(wanted);
    }
    for (kind, url) in &wanted {
        ui::note(&format!(
            "the repo sends the agent's reports by {kind} to {url}"
        ));
    }
    if !ctx.interactive {
        ui::note("reports are not sent anywhere at present; heimr agent install in a terminal asks whether they may be sent there, and no option answers that question");
        return Ok(BTreeMap::new());
    }
    let yes = ui::confirm("Send the reports there?", "no")?;
    Ok(if yes { wanted } else { BTreeMap::new() })
}

fn check_install(ctx: &Ctx, policy: &Policy) -> Result<()> {
    validate_allow(&policy.allow)?;
    let wanted = &ctx.config.root.automation.notify;
    if let Some(url) = wanted
        .values()
        .find(|u| policy.notify_headers.is_some() && !u.starts_with("https://"))
    {
        bail!("{url} is not https, and the header file would travel unencrypted; name an https address in the repo or leave --notify-headers out");
    }
    validate_domains(&policy.domains).context("--domains")?;
    if policy.require_signed && policy.signers.is_none() {
        bail!("--require-signed needs --signers with the allowed signers; without them Git would trust every key in the existing Git and GPG setup");
    }
    for path in [&policy.signers, &policy.notify_headers, &policy.git_key]
        .into_iter()
        .flatten()
    {
        if !ctx.sys.exists(&ctx.expand_home(path)) {
            bail!("{path} does not exist");
        }
    }
    if let Some(k) = &policy.git_key {
        let file = ctx.expand_home(k).to_string_lossy().into_owned();
        let open = ctx
            .sys
            .run("/usr/bin/ssh-keygen", &["-y", "-P", "", "-f", &file])?;
        if !open.ok() {
            bail!("{k} cannot be read without a passphrase, and an unattended run cannot type one; heimr agent key creates a key that can");
        }
    }
    Ok(())
}

pub fn cargo_env_entry(ctx: &Ctx) -> String {
    let home = ctx.sys.cargo_home();
    if home == ctx.home.join(".cargo") {
        return String::new();
    }
    format!(
        "<key>CARGO_HOME</key><string>{}</string>",
        xml(&home.to_string_lossy())
    )
}

pub(crate) fn name_words(ctx: &Ctx) -> String {
    let named = |name| format!("<string>--machine</string><string>{}</string>", xml(name));
    ctx.name_for_a_job().map(named).unwrap_or_default()
}

fn agent_plist(ctx: &Ctx, binary: &str, interval: u64, policy: &Policy) -> String {
    let dir = log_dir(ctx);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{bin}</string><string>--repo</string><string>{repo}</string>{machine}<string>--state</string><string>{state}</string><string>agent</string><string>run</string></array>
  <key>StartInterval</key><integer>{interval}</integer>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>{out}</string>
  <key>StandardErrorPath</key><string>{err}</string>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>{cargo}{git}</dict>
</dict>
</plist>
"#,
        bin = xml(binary),
        repo = xml(&absolute(&ctx.repo).to_string_lossy()),
        machine = name_words(ctx),
        state = xml(&absolute(&ctx.state_path).to_string_lossy()),
        cargo = cargo_env_entry(ctx),
        out = xml(&dir.join("agent.out").to_string_lossy()),
        err = xml(&dir.join("agent.err").to_string_lossy()),
        git = git_env_entry(ctx, policy)
    )
}

fn print_policy(ctx: &Ctx, policy: &Policy) {
    let list = |v: &[String]| {
        if v.is_empty() {
            "nothing".to_string()
        } else {
            v.join(", ")
        }
    };
    let rows = vec![
        ("policy", ui::tilde(&ctx.home, &policy_path(ctx))),
        ("kept", "on this Mac only and never in the repo".to_string()),
        ("allowed", list(&policy.allow)),
        (
            "domains",
            if policy.domains.is_empty() {
                format!("{} (default)", DEFAULT_DOMAINS.join(", "))
            } else {
                policy.domains.join(", ")
            },
        ),
        ("repo asks", list(&ctx.config.root.automation.auto_apply)),
        (
            "applies",
            format!(
                "{}; never {}, whole domains, Terminal, anything that needs root, new entries or conflicts",
                list(&effective_areas(policy, &ctx.config)),
                areas::names(&never_unattended())
            ),
        ),
        (
            "git",
            match &policy.git_key {
                Some(k) => format!("with its own key {k}"),
                None => "with the keys of the SSH setup".to_string(),
            },
        ),
        (
            "signed",
            if policy.require_signed || ctx.config.root.automation.require_signed {
                match &policy.signers {
                    Some(p) => format!("required, allowed signers in {p}"),
                    None => "required".to_string(),
                }
            } else {
                "not required".to_string()
            },
        ),
    ];
    let rows: Vec<(String, String)> = rows.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    ui::facts(&rows);
}

pub fn uninstall(ctx: &Ctx) -> Result<i32> {
    if let Some(repo) = owner_elsewhere(ctx, &plist_path(ctx)) {
        remote::take_back(ctx, remote::reports_as(ctx));
        ui::hint(
            &format!(
                "heimr --repo {} agent uninstall",
                crate::output::shell_quote(&repo)
            ),
            "removes it",
        );
        ui::done(
            ui::Mark::Fail,
            &format!(
                "The agent on this Mac belongs to {repo}, so it remains; nothing was removed."
            ),
        );
        return Ok(1);
    }
    let there = is_there(ctx);
    if let Some(why) = take_down(ctx, &[])? {
        ui::done(ui::Mark::Fail, &why);
        return Ok(1);
    }
    if there {
        ui::done(ui::Mark::Ok, "Agent removed.");
    } else {
        ui::done(ui::Mark::Skip, "No agent was installed on this Mac.");
    }
    Ok(0)
}

fn is_there(ctx: &Ctx) -> bool {
    let own = |plist: &PathBuf| ctx.sys.exists(plist) && owner_elsewhere(ctx, plist).is_none();
    job_plists(ctx).iter().any(own) || loaded(ctx).unwrap_or(false)
}

pub fn goes_along(plist: &Path, going: &[&Ctx]) -> bool {
    let here = |c: &&Ctx| owner(c, plist) == Some(Owner::Here);
    going.iter().any(here)
}

pub fn take_down(ctx: &Ctx, going: &[&Ctx]) -> Result<Option<String>> {
    if let Some(Owner::Nowhere(repo)) = owner(ctx, &plist_path(ctx)) {
        ui::note(&lost_note(ctx, &repo));
    }
    settle_logs(ctx);
    let earlier = remote::earlier_setups(ctx);
    let name = remote::reports_as(ctx);
    let daemon = crate::background::uninstall(ctx, going)?;
    let uid = uid(ctx)?;
    let path = plist_path(ctx);
    let of_another = owner_elsewhere(ctx, &path);
    if let Some(repo) = &of_another {
        if !goes_along(&path, going) {
            ui::note(&format!(
                "the agent on this Mac belongs to {repo} and remains"
            ));
        }
    } else {
        let _ = ctx
            .sys
            .run("launchctl", &["bootout", &format!("gui/{uid}/{LABEL}")]);
        if ctx.sys.exists(&path) {
            let _ = ctx.sys.run("rm", &["-f", &path.to_string_lossy()]);
        }
    }
    remote::remove_poll_along(ctx, going);
    remote::authorized::close_along(ctx);
    remote::take_back(ctx, name);
    remote::forbid_earlier(ctx, &earlier)?;
    remote::take_back_earlier(ctx, &earlier);
    if let Some(why) = background_stays(daemon) {
        return Ok(Some(why));
    }
    remote_note(ctx, false);
    let print = ["print", &format!("gui/{uid}/{LABEL}")];
    let loaded = of_another.is_none() && ctx.sys.run("launchctl", &print).is_ok_and(|o| o.ok());
    Ok(loaded.then(|| {
        format!(
            "The agent is still there: launchd keeps it loaded. launchctl bootout gui/{uid}/{LABEL} unloads it by hand."
        )
    }))
}

fn background_stays(daemon: Removal) -> Option<String> {
    match daemon {
        Removal::Gone => None,
        Removal::Stays => Some("The background agent remains and still answers requests at the login window; heimr agent uninstall in a terminal removes it.".into()),
        Removal::StillLoaded => Some(format!(
            "The background agent is still there: launchd keeps it loaded until the next restart. sudo launchctl bootout system/{} unloads it by hand.",
            crate::background::LABEL
        )),
    }
}

fn tell_held(ctx: &Ctx, policy: &Policy, held: &[String]) {
    if held.is_empty() {
        return;
    }
    ui::note(&format!("held for a user: {}", held.join(", ")));
    let held_as = |name: &str| {
        held.iter()
            .any(|label| label.starts_with(&format!("{name} ")))
    };
    let mut waiting = domains_outside(ctx, policy);
    waiting.retain(|domain| {
        let mut apps = ctx
            .desired
            .apps
            .values()
            .filter(|app| app.domain == *domain);
        held_as(domain) || apps.any(|app| held_as(&app.name))
    });
    if waiting.is_empty() {
        return;
    }
    let mut all = match policy.domains.is_empty() {
        true => DEFAULT_DOMAINS.map(String::from).to_vec(),
        false => policy.domains.clone(),
    };
    all.append(&mut waiting);
    let all = crate::output::shell_quote(&all.join(","));
    ui::hint(
        &format!("heimr agent install --domains {all}"),
        "lets the agent write these settings of other apps",
    );
}

pub fn status(ctx: &Ctx) -> Result<i32> {
    let policy = load_policy(ctx)?;
    print_policy(ctx, &policy);
    note_owner(ctx);
    let others = under_other_states(ctx);
    if let Some(other) = others.first() {
        ui::note(&other_state_note(ctx, &other.state_path));
        ui::hint("heimr agent install", "sets it up again for this folder");
    }
    if let Some(hold) = hold(ctx) {
        ui::failure(&hold);
        return Ok(1);
    }
    let runs = others.first().unwrap_or(ctx);
    let Some(b) = ctx.sys.read(&earlier_log(runs, REPORT))? else {
        no_report(ctx, &ui::tilde(&ctx.home, &own_log(runs, REPORT)));
        return Ok(0);
    };
    let r: Report = serde_json::from_slice(&b)?;
    if !r.waiting.is_empty() {
        ui::blank();
        ui::note(&format!(
            "waiting for a user, new or in conflict: {}",
            r.waiting.join(", ")
        ));
    }
    tell_held(ctx, &policy, &r.held);
    if !r.unread.is_empty() {
        ui::note(&format!("could not be read: {}", r.unread.join(", ")));
    }
    for n in &r.notes {
        ui::note(n);
    }
    if let Some(why) = failing_fetches(&r) {
        ui::note(&format!(
            "no new commits arrive here, because {why}; {}",
            fetch_way(why, "this Mac")
        ));
    }
    ui::blank();
    ui::heading("last run");
    ui::facts(&report_facts(&r));
    if let Some(idle) = idle(ctx) {
        idle.tell(ctx);
        return Ok(0);
    }
    if let Some(late) = overdue(ctx, r.at, now()) {
        ui::done(ui::Mark::Warn, &late);
        return Ok(0);
    }
    let (mark, how) = how_it_went(&r);
    ui::done(mark, &format!("Last run {} {how}.", local_time(r.at)));
    Ok(0)
}

pub(crate) fn failing_fetches(r: &Report) -> Option<&str> {
    r.behind
        .as_deref()
        .filter(|why| why.starts_with(FETCH_FAILS))
}

fn how_it_went(r: &Report) -> (ui::Mark, &'static str) {
    if !r.ok {
        (ui::Mark::Warn, "needs attention")
    } else if failing_fetches(r).is_some() {
        (ui::Mark::Warn, "was completed, but no new commits arrive")
    } else if !r.unread.is_empty() {
        (
            ui::Mark::Warn,
            "was completed, but not everything could be read",
        )
    } else if r.notes.iter().any(|note| note.starts_with(FETCH_FAILED)) {
        (
            ui::Mark::Step,
            "was completed without new commits, because the fetch failed",
        )
    } else {
        (ui::Mark::Ok, "was completed")
    }
}

fn no_report(ctx: &Ctx, place: &str) {
    let idle = idle(ctx);
    ui::blank();
    if idle.is_some() {
        ui::note(&format!("there is no report yet in {place}"));
    }
    if !ctx.only_controls() {
        ui::hint(&run_command(ctx), "runs the agent once now");
    }
    match idle {
        Some(idle) => idle.tell(ctx),
        None => ui::done(ui::Mark::Skip, &format!("No report yet in {place}.")),
    }
}

enum Idle {
    Missing,
    ForAnother,
    SwitchedOff,
}

fn idle(ctx: &Ctx) -> Option<Idle> {
    let plist = plist_path(ctx);
    if !ctx.sys.exists(&plist) {
        return (!crate::background::installed(ctx)).then_some(Idle::Missing);
    }
    match owner(ctx, &plist)? {
        Owner::Here => switched_off(ctx).then_some(Idle::SwitchedOff),
        Owner::Elsewhere(_) | Owner::Nowhere(_) => Some(Idle::ForAnother),
    }
}

impl Idle {
    fn tell(&self, ctx: &Ctx) {
        let (mark, said, then) = match self {
            Idle::Missing => (
                ui::Mark::Skip,
                "No agent is installed on this Mac.".to_string(),
                "sets one up",
            ),
            Idle::ForAnother => (
                ui::Mark::Skip,
                "No agent runs for this repository.".to_string(),
                "sets the agent up for this repository",
            ),
            Idle::SwitchedOff => (
                ui::Mark::Warn,
                format!("{SWITCHED_OFF}."),
                "starts it again",
            ),
        };
        if !ctx.only_controls() || matches!(self, Idle::SwitchedOff) {
            ui::hint("heimr agent install", then);
        }
        ui::done(mark, &said);
    }
}

fn note_owner(ctx: &Ctx) {
    match owner(ctx, &plist_path(ctx)) {
        Some(Owner::Elsewhere(repo)) => ui::note(&format!(
            "the agent on this Mac works for {} and does nothing for this repository",
            ui::tilde(&ctx.home, Path::new(&repo))
        )),
        Some(Owner::Nowhere(repo)) => {
            ui::note(&lost_note(ctx, &repo));
            ui::hint("heimr agent uninstall", "removes it");
        }
        _ => {}
    }
}

pub fn overdue(ctx: &Ctx, last: u64, now: u64) -> Option<String> {
    let every = installed_interval(ctx)?;
    let Some(since) = now.checked_sub(last) else {
        return Some(format!(
            "The last run is dated {}, which is in the future, so the clock of this Mac was ahead then. `{}` runs the agent now and replaces that report.",
            local_time(last),
            ui::with_prefix(&run_command(ctx))
        ));
    };
    if since <= every.saturating_mul(3).max(every + 900) {
        return None;
    }
    Some(format!(
        "The last run was {} ago ({}), and the agent is set to run every {}. Unless this Mac was asleep, the agent has stopped; `{}` asks launchd.",
        remote::span(since),
        local_time(last),
        remote::span(every),
        ui::with_prefix("heimr doctor --remote")
    ))
}

fn report_facts(r: &Report) -> Vec<(String, String)> {
    vec![
        ("when".to_string(), local_time(r.at)),
        ("machine".to_string(), r.machine.clone()),
        (
            "commit".to_string(),
            r.commit.as_deref().map_or("", short).to_string(),
        ),
        (
            "entries".to_string(),
            format!(
                "{} in sync, {} to apply, {} to capture, {} in conflict, {} new, {} unmanaged",
                r.in_sync, r.to_apply, r.to_capture, r.conflicts, r.new, r.unmanaged
            ),
        ),
        (
            "applied".to_string(),
            format!(
                "{}; root skipped {}, held for a user {}",
                r.applied.len(),
                r.skipped_root.len(),
                r.held.len()
            ),
        ),
        (
            "remote".to_string(),
            match (&r.mode, &r.answer) {
                (None, _) => "off".to_string(),
                (Some(m), None) => format!("mode {m}, no request yet"),
                (Some(m), Some(a)) => {
                    format!("mode {m}; {}", remote::typed_here(&remote::summary(a)))
                }
            },
        ),
    ]
}

fn daily_interfaces(ctx: &Ctx) -> Vec<String> {
    let stamp = ctx.state_path.with_extension("interfaces");
    let today: String = crate::ui::iso_now().chars().take(10).collect();
    if let Ok(Some(bytes)) = ctx.sys.read(&stamp) {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let mut lines = text.lines();
        if lines.next() == Some(today.as_str()) {
            return lines.map(String::from).collect();
        }
    }
    let problems: Vec<String> = crate::doctor::interfaces(ctx)
        .into_iter()
        .filter(|x| x.level == crate::doctor::Level::Problem)
        .map(|x| format!("{}: {}", x.text, x.detail.join("; ")))
        .collect();
    let mut body = today;
    for p in &problems {
        body.push('\n');
        body.push_str(p);
    }
    let _ = ctx.sys.write(&stamp, body.as_bytes(), Some(0o600));
    problems
}
