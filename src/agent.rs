use crate::areas::{self, AreaKind};
use crate::commands::{self, Row};
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{Entry, EntryId, Status};
use crate::remote;
use crate::repo;
use crate::state::State;
use crate::system::Output;
use crate::ui;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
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
    pub notes: Vec<String>,
    pub ok: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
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

pub fn git_key_path(ctx: &Ctx) -> PathBuf {
    crate::remote::beside_state(ctx, "agent-git-key").with_extension("")
}

pub fn ssh_command(key: &Path) -> String {
    format!(
        "ssh -i {} -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes",
        crate::output::shell_quote(&key.to_string_lossy())
    )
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
        "add the line above as a deploy key with write access to {}; write access lets the agent publish its report, and the branch protection of your Git host can keep deploy keys off the main branch",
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
            "lets the agent and the poll use this key; git in your terminal keeps your own keys"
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
            bail!("{d:?} is not a domain pattern such as com.apple.* or NSGlobalDomain");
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
            None => bail!(
                "unknown area {a:?}; areas are {}",
                areas::names(&AreaKind::ALL)
            ),
            Some(k) if !k.unattended() => bail!(
                "the agent never applies {a} unattended ({} stay with a person)",
                areas::names(&never_unattended())
            ),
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

pub const NO_SESSION: &str = "nobody is logged in at the screen, so settings, the Dock, the menu bar and the wallpaper wait for the next login";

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
        | EntryId::TerminalProfile(_)
        | EntryId::TerminalKey(_)
        | EntryId::Headless(_) => true,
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

pub fn keep_git_plain() {
    let set = |name: &str, value: &str| std::env::set_var(name, value);
    let given = std::env::var("GIT_CONFIG_COUNT").ok();
    let given = given.and_then(|n| n.parse().ok());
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

fn fetch(ctx: &Ctx, policy: &Policy) -> Output {
    git_within(ctx, policy, &["fetch", "--quiet"], Some(60)).unwrap_or_else(|e| Output {
        code: 124,
        stdout: Vec::new(),
        stderr: format!("{e:#}"),
    })
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(8)]
}

fn update_repo(ctx: &Ctx, policy: &Policy, signed: bool, report: &mut Report) -> Result<bool> {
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
    let fetched = fetch(ctx, policy);
    if !fetched.ok() {
        report
            .notes
            .push(format!("git fetch failed: {}", fetched.stderr.trim()));
    }
    let upstream = update.upstream()?;
    let target = upstream.as_deref().and_then(|u| update.target(u));
    if let (true, Some(tip)) = (fetched.ok(), target.as_deref()) {
        watch_upstream(ctx, policy, tip, report)?;
    }
    if let (true, Some(upstream), Some(target)) = (fetched.ok(), upstream, target) {
        if !update.take(&upstream, &target, report)? {
            return Ok(false);
        }
    }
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
            "signed commits are required, but this Mac names no allowed signers (heimr agent install --signers); nothing applied".into(),
        ));
    }
    let Some(base) = verified_base(ctx) else {
        return Ok(None);
    };
    let Some(commits) = rev_list(ctx, policy, &format!("{base}..HEAD"))? else {
        return Ok(Some(format!(
            "the last checked commit {} is no longer in this Mac's history, so heimr cannot tell which commits came in without a check; nothing applied; after a review, heimr agent install accepts the history as it is",
            short(&base)
        )));
    };
    for commit in commits {
        if !git(ctx, policy, &["verify-commit", &commit])?.ok() {
            return Ok(Some(format!(
                "commit {} came into this Mac's history without a check and is not signed by an allowed key; nothing applied",
                short(&commit)
            )));
        }
    }
    Ok(None)
}

pub fn unsigned_incoming(ctx: &Ctx, upstream: &str) -> Result<Option<String>> {
    let local = ctx.sys.exists(&policy_path(ctx));
    let policy = if local {
        load_policy(ctx)?
    } else {
        Policy::default()
    };
    if !(policy.require_signed || ctx.config.root.automation.require_signed) {
        return Ok(None);
    }
    let Some(commits) = rev_list(ctx, &policy, &format!("HEAD..{upstream}"))? else {
        return Ok(Some("a commit that git could not list".to_string()));
    };
    let against = if local {
        "the signers the agent allows"
    } else {
        "gpg.ssh.allowedSignersFile of Git, since no agent runs here"
    };
    for commit in commits {
        let good = if local {
            policy.signers.is_some() && git(ctx, &policy, &["verify-commit", &commit])?.ok()
        } else {
            ssh_signed(ctx, &commit)?
        };
        if !good {
            return Ok(Some(format!(
                "commit {}, checked against {against},",
                short(&commit)
            )));
        }
    }
    Ok(None)
}

fn ssh_signed(ctx: &Ctx, commit: &str) -> Result<bool> {
    let repo = ctx.repo.to_string_lossy();
    let checked = ctx.sys.run(
        "git",
        &[
            "-C",
            &repo,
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

fn verified_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("verified")
}

fn verified_base(ctx: &Ctx) -> Option<String> {
    let bytes = ctx.sys.read(&verified_path(ctx)).ok().flatten()?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    (text.len() >= 7 && text.chars().all(|c| c.is_ascii_hexdigit())).then_some(text)
}

fn remember_verified(ctx: &Ctx) -> Result<()> {
    if let Some(head) = repo::head(ctx.sys, &ctx.repo) {
        ctx.sys.write(
            &verified_path(ctx),
            format!("{head}\n").as_bytes(),
            Some(0o600),
        )?;
    }
    Ok(())
}

fn upstream_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("upstream")
}

fn watch_upstream(ctx: &Ctx, policy: &Policy, tip: &str, report: &mut Report) -> Result<()> {
    let seen = ctx
        .sys
        .read(&upstream_path(ctx))?
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .filter(|t| t.len() >= 7 && t.chars().all(|c| c.is_ascii_hexdigit()));
    if let Some(seen) = seen.filter(|s| s != tip) {
        let ahead = git(ctx, policy, &["merge-base", "--is-ancestor", &seen, tip])?;
        if ahead.code == 1 {
            report.notes.push(format!(
                "the upstream branch went back from {} to {}; someone rewrote it, so newer commits this Mac saw there are gone, and a signed fix among them does not arrive",
                short(&seen),
                short(tip)
            ));
        }
    }
    ctx.sys.write(
        &upstream_path(ctx),
        format!("{tip}\n").as_bytes(),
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
        let upstream = self.git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])?;
        Ok(upstream
            .ok()
            .then(|| upstream.stdout_str().trim().to_string())
            .filter(|u| !u.is_empty()))
    }

    fn target(&self, upstream: &str) -> Option<String> {
        let o = self
            .git(&["rev-parse", "--verify", &format!("{upstream}^{{commit}}")])
            .ok()?;
        o.ok()
            .then(|| o.stdout_str().trim().to_string())
            .filter(|c| !c.is_empty())
    }

    fn take(&self, upstream: &str, target: &str, report: &mut Report) -> Result<bool> {
        let Some(incoming) = rev_list(self.ctx, self.policy, &format!("HEAD..{target}"))? else {
            report.notes.push(format!(
                "git could not list the commits from {upstream}; not merged, nothing applied"
            ));
            return Ok(false);
        };
        if incoming.is_empty() {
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
            let e = crate::config::without_source(&e);
            report.notes.push(format!(
                "{CONFIG_FILE} on {upstream} does not load ({e}); not merged, nothing applied"
            ));
            return Ok(false);
        }
        if !self.signed {
            if let Some(why) = self.reaches_out(upstream, target)? {
                report.notes.push(why);
                return Ok(false);
            }
        }
        let merged = self.git(&["merge", "--ff-only", "--quiet", target])?;
        if !merged.ok() {
            report.notes.push(format!(
                "cannot fast-forward to {upstream} because this Mac has its own commits or uncommitted changes; the repo here stays as it is, and `heimr sync` on this Mac combines the two"
            ));
        }
        Ok(true)
    }

    fn load_problem(&self, target: &str) -> Result<Option<anyhow::Error>> {
        let ctx = self.ctx;
        if let Err(e) = crate::repo::plain_config(&|args| self.git(args), target) {
            return Ok(Some(e));
        }
        let spec = format!("{target}:{CONFIG_FILE}");
        let shown = self.git(&["show", &spec])?;
        let loads = shown
            .ok()
            .then(|| shown.stdout_str())
            .context("missing")
            .and_then(|text| Config::parse(&text))
            .and_then(|c| {
                let names = c.machine_names();
                let listed_here = ctx.machine_explicit
                    || ctx.config.root.machine.contains_key(&ctx.machine);
                if listed_here && !names.is_empty() && !names.contains(&ctx.machine) {
                    anyhow::bail!(
                        "it has no {section} section any more (known: {}); reinstall the agent with the new name, or put the section back",
                        names.join(", "), section = crate::tomlutil::machine_header(&ctx.machine));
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
            "-z",
            &range,
            "--",
            ".lfsconfig",
            ".gitmodules",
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

fn notify(
    ctx: &Ctx,
    policy: &Policy,
    report: &Report,
    headers: Option<&str>,
    fresh: Option<&Answer>,
) {
    let text = without_credentials(&notify_text(report, fresh));
    if policy.notify_headers.is_some() && headers.is_none() {
        ui::warn("nothing was sent; fix the header file first");
        return;
    }
    for (kind, url) in &ctx.config.root.automation.notify {
        if policy.notify.get(kind) != Some(url) {
            ui::warn(&format!(
                "the repo points {kind} to {url}, which was not recorded when the agent was installed; reinstall the agent to accept it"
            ));
        }
    }
    for (kind, url) in &policy.notify {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            ui::warn(&format!(
                "notification target {url:?} is not a URL, skipped"
            ));
            continue;
        }
        if headers.is_some() && !url.starts_with("https://") {
            ui::warn(&format!(
                "notification target {url:?} is not https, so the header file does not go there; skipped"
            ));
            continue;
        }
        let title = format!(
            "Title: heimr {}",
            report.machine.replace(|c: char| c.is_control(), " ")
        );
        let body = without_credentials(&serde_json::to_string(report).unwrap_or_default());
        let mut args: Vec<&str> = vec!["-fsS", "-m", "10"];
        if let Some(h) = headers {
            args.extend(["-H", h]);
        }
        match kind.as_str() {
            "ntfy" => args.extend(["-H", title.as_str(), "--data-raw", text.as_str()]),
            "webhook" => args.extend([
                "-H",
                "content-type: application/json",
                "--data-raw",
                body.as_str(),
            ]),
            _ => continue,
        }
        args.push("--");
        args.push(url.as_str());
        if let Ok(o) = ctx.sys.run("curl", &args) {
            if !o.ok() {
                ui::warn(&format!(
                    "notification to {kind} failed: {}",
                    o.stderr.trim()
                ));
            }
        }
    }
}

fn notify_text(report: &Report, fresh: Option<&Answer>) -> String {
    format!(
        "{}: {} applied, {} to apply, {} to capture, {} conflicts{}{}{}",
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
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || "/?#\"'<>`\\".contains(c))
            .unwrap_or(tail.len());
        rest = match tail[..end].rfind('@') {
            Some(sign) => {
                out.push_str("***");
                &tail[sign..]
            }
            None => tail,
        };
    }
    out.push_str(rest);
    out
}

fn fill_counts(report: &mut Report, rows: &[Row]) {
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
    let mut unread: Vec<String> = crate::commands::unread_areas()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    unread.extend(
        rows.iter()
            .filter(|r| r.status == Status::Unreadable)
            .map(|r| r.entry.label.clone()),
    );
    report.unread = unread;
}

fn refuse_waiting(ctx: &Ctx, far: &mut remote::Run, why: &str, report: &mut Report) {
    if let Err(e) = far.refuse_waiting(ctx, why) {
        report
            .notes
            .push(format!("requests from other Macs could not be read: {e:#}"));
    }
    report.mode = far.mode_name();
    report.answer = far.shown();
}

pub fn run(ctx: &Ctx, state: &mut State, do_apply: bool) -> Result<i32> {
    let policy = load_policy(ctx)?;
    let mut run = AgentRun::start(ctx);
    let signed = policy.require_signed || ctx.config.root.automation.require_signed;
    let trusted = update_repo(ctx, &policy, signed, &mut run.report)?;
    if !trusted {
        run.report.ok = false;
    }
    let mut ctx2 = match fresh_ctx(ctx) {
        Ok(c) => c,
        Err(e) => {
            let e = crate::config::without_source(&e);
            let why = format!("{CONFIG_FILE} does not load for this Mac ({e})");
            run.report.notes.push(format!("{why}; nothing applied"));
            return run.give_up(&policy, ctx, state, &why);
        }
    };
    ctx2.no_root = true;
    ctx2.no_session = ctx.no_session;
    if ctx.no_session {
        run.report.notes.push(NO_SESSION.into());
    }
    run.far.settle(&ctx2);
    if let Some(text) = commands::too_old(&ctx2) {
        run.report.notes.push(too_old_note(&ctx2, &text));
        return run.give_up(&policy, &ctx2, state, &text);
    }
    run.report.notes.extend(daily_interfaces(&ctx2));
    let rows = commands::collect(&ctx2, state, None, None)?;
    commands::remember_in_sync(&rows, state);
    fill_counts(&mut run.report, &rows);
    let auto = effective_areas(&policy, &ctx2.config);
    let wanted: Vec<&Row> = rows
        .iter()
        .filter(|r| r.status == Status::Apply && auto.iter().any(|a| a == r.entry.area().name()))
        .collect();
    let uncommitted = uncommitted_files(ctx, &policy);
    if do_apply && !wanted.is_empty() && !uncommitted.is_empty() {
        run.report.notes.push(format!(
            "the repository has uncommitted changes ({}); nothing applied until they are committed or discarded",
            listing(&uncommitted)
        ));
    }
    if trusted && do_apply && !wanted.is_empty() && uncommitted.is_empty() {
        run.apply_wanted(&policy, &ctx2, state, wanted)?;
    }
    let ground = remote::Ground {
        policy: &policy,
        trusted,
        signed: trusted && signed && policy.signers.is_some(),
        uncommitted: &uncommitted,
        may_apply: do_apply,
    };
    run.answer_requests(&ctx2, state, &ground)?;
    state.save(ctx.sys)?;
    finish(ctx, &policy, run.report, &mut run.far)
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
            ..Default::default()
        };
        report.commit = repo::head(ctx.sys, &ctx.repo);
        let far = remote::Run::load(ctx, &mut report.notes);
        AgentRun { ctx, report, far }
    }

    fn give_up(mut self, policy: &Policy, here: &Ctx, state: &mut State, why: &str) -> Result<i32> {
        self.report.ok = false;
        refuse_waiting(here, &mut self.far, why, &mut self.report);
        state.save(self.ctx.sys)?;
        finish(self.ctx, policy, self.report, &mut self.far)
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
            report.notes.push(format!(
                "check found {} problem(s), nothing applied: {first}",
                problems.len()
            ));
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
        let applied = commands::apply_selected(here, state, &safe, false)?;
        report.applied = safe
            .iter()
            .filter(|r| applied.keys.contains(&r.entry.key()))
            .map(|r| r.entry.label.clone())
            .collect();
        report.notes.extend(applied.notes);
        let missing = safe.len().saturating_sub(report.applied.len());
        if !applied.failed.is_empty() || missing > 0 {
            report.ok = false;
            report.notes.extend(applied.failed);
        }
        if missing > 0 {
            report.notes.push(format!(
                "{} could not be applied; the notes above say why",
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
        match self.far.handle(here, state, ground) {
            Ok(true) => {
                let rows = commands::collect(here, state, None, None)?;
                commands::remember_in_sync(&rows, state);
                fill_counts(&mut self.report, &rows);
            }
            Ok(false) => {}
            Err(e) => self
                .report
                .notes
                .push(format!("requests from other Macs could not be read: {e:#}")),
        }
        self.report.mode = self.far.mode_name();
        self.report.answer = self.far.shown();
        Ok(())
    }
}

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
    let mut files = listed(&["diff", "--name-only", "-z", "HEAD"]);
    files.extend(listed(&[
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
    ]));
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

fn is_news(ctx: &Ctx, report: &Report) -> bool {
    if !report.applied.is_empty() {
        return true;
    }
    let previous: Option<Report> = ctx
        .sys
        .read(&log_dir(ctx).join("report.json"))
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok());
    match previous {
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

fn finish(ctx: &Ctx, policy: &Policy, mut report: Report, far: &mut remote::Run) -> Result<i32> {
    let dir = log_dir(ctx);
    let mut header_notes = Vec::new();
    let headers = header_args(ctx, policy, &mut header_notes);
    report.notes.extend(header_notes);
    let news = is_news(ctx, &report);
    ctx.sys.write(
        &dir.join("report.json"),
        &serde_json::to_vec_pretty(&report)?,
        Some(0o600),
    )?;
    let line = format!(
        "{} {} commit {} in_sync {} apply {} capture {} conflict {} new {} unmanaged {} applied {} held {} notes {}\n",
        report.at,
        report.machine,
        report.commit.as_deref().unwrap_or("-"),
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
    if news {
        notify(ctx, policy, &report, headers.as_deref(), far.fresh.as_ref());
    }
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
        ui::hint("heimr status", "shows what waits for you");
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
    let entries = crate::output::n(total, "entry", "entries");
    let mut text = format!("{} of {entries} in sync", report.in_sync);
    if !open.is_empty() {
        let parts: Vec<String> = open.iter().map(|(c, what)| format!("{c} {what}")).collect();
        text.push_str(&format!("; {}", parts.join(", ")));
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
    let (policy, interval) = put_in_place(ctx, interval, binary, policy)?;
    print_policy(ctx, &policy);
    remote_note(ctx, true);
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
            ctx.repo.display(),
            log_dir(ctx).display()
        ),
    );
    Ok(0)
}

fn job_option(ctx: &Ctx, plist: &Path, name: &str) -> Option<String> {
    let bytes = ctx.sys.read(plist).ok().flatten()?;
    let value: plist::Value = plist::from_bytes(&bytes).ok()?;
    let words = value.as_dictionary()?.get("ProgramArguments")?.as_array()?;
    let at = words.iter().position(|w| w.as_string() == Some(name))?;
    words.get(at + 1)?.as_string().map(String::from)
}

fn state_file(ctx: &Ctx, path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => ctx.sys.resolve(folder).join(name),
        _ => path.to_path_buf(),
    }
}

pub fn under_other_states<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    let mut found: Vec<Ctx<'a>> = Vec::new();
    for plist in [
        plist_path(ctx),
        remote::poll_plist(ctx),
        crate::background::plist_path(),
    ] {
        let option = |name: &str| job_option(ctx, &plist, name);
        let (Some(repo), Some(state)) = (option("--repo"), option("--state")) else {
            continue;
        };
        let state = PathBuf::from(state);
        let known = std::iter::once(&ctx.state_path)
            .chain(found.iter().map(|other| &other.state_path))
            .any(|path| state_file(ctx, path) == state_file(ctx, &state));
        if known || ctx.sys.resolve(Path::new(&repo)) != ctx.sys.resolve(&ctx.repo) {
            continue;
        }
        let machine = option("--machine").unwrap_or_else(|| ctx.machine.clone());
        found.extend(
            Ctx::without_config(ctx.sys, Some(ctx.repo.clone()), Some(machine), Some(state)).ok(),
        );
    }
    found
}

pub fn elsewhere<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let plists = [
        plist_path(ctx),
        remote::poll_plist(ctx),
        crate::background::plist_path(),
    ];
    let other = |plist: &PathBuf| {
        let repo = PathBuf::from(job_option(ctx, plist, "--repo")?);
        let state = PathBuf::from(job_option(ctx, plist, "--state")?);
        if ctx.sys.resolve(&repo) == ctx.sys.resolve(&ctx.repo) {
            return None;
        }
        let machine = Some(ctx.machine.clone());
        Ctx::without_config(ctx.sys, Some(repo), machine, Some(state)).ok()
    };
    plists.iter().find_map(other)
}

pub fn other_state_note(ctx: &Ctx, state: &Path) -> String {
    format!(
        "the agent works with {}, because it was set up before the folder of the repository was moved or renamed, or with another --state",
        ui::tilde(&ctx.home, state)
    )
}

pub fn installed_interval(ctx: &Ctx) -> Option<u64> {
    let bytes = ctx.sys.read(&plist_path(ctx)).ok().flatten()?;
    let value: plist::Value = plist::from_bytes(&bytes).ok()?;
    value
        .as_dictionary()?
        .get("StartInterval")?
        .as_unsigned_integer()
}

pub fn put_in_place(
    ctx: &Ctx,
    interval: Option<u64>,
    binary: &str,
    mut policy: Policy,
) -> Result<(Policy, u64)> {
    check_install(ctx, &policy)?;
    if policy.notify != ctx.config.root.automation.notify {
        policy.notify = confirmed_targets(ctx, &policy)?;
    }
    save_policy(ctx, &policy)?;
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
    ctx.sys
        .write(&plist_path(ctx), plist.as_bytes(), Some(0o644))?;
    restart(ctx)?;
    remote::sync_poll(ctx, binary)?;
    Ok((policy, interval))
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
        "nobody is logged in at the screen, so launchd takes {label} only at the next login there; heimr agent install --background runs the agent until then"
    ));
    Ok(())
}

fn confirmed_targets(ctx: &Ctx, policy: &Policy) -> Result<BTreeMap<String, String>> {
    let wanted = ctx.config.root.automation.notify.clone();
    if wanted.is_empty() {
        return Ok(wanted);
    }
    if policy.notify_headers.is_some() {
        if let Some(url) = wanted.values().find(|u| !u.starts_with("https://")) {
            bail!("{url} is not https, and the header file would travel unencrypted; name an https address in the repo or leave --notify-headers out");
        }
    }
    for (kind, url) in &wanted {
        ui::note(&format!(
            "the repo sends the agent's reports by {kind} to {url}"
        ));
    }
    if !ctx.interactive {
        ui::note("reports go nowhere for now; heimr agent install in a terminal asks whether they may go there");
        return Ok(BTreeMap::new());
    }
    let yes = ui::confirm("Send the reports there?", "no")?;
    Ok(if yes { wanted } else { BTreeMap::new() })
}

fn check_install(ctx: &Ctx, policy: &Policy) -> Result<()> {
    validate_domains(&policy.domains).context("--domains")?;
    if policy.require_signed && policy.signers.is_none() {
        bail!("--require-signed needs --signers with the allowed signers; without them Git would trust every key in your own Git and GPG setup");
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
        repo = xml(&ctx.repo.to_string_lossy()),
        machine = if ctx.machine_explicit {
            format!(
                "<string>--machine</string><string>{}</string>",
                xml(&ctx.machine)
            )
        } else {
            String::new()
        },
        state = xml(&ctx.state_path.to_string_lossy()),
        cargo = if ctx.sys.cargo_home() == ctx.home.join(".cargo") {
            String::new()
        } else {
            format!(
                "<key>CARGO_HOME</key><string>{}</string>",
                xml(&ctx.sys.cargo_home().to_string_lossy())
            )
        },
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
                None => "with the keys of your SSH setup".to_string(),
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
    let others = under_other_states(ctx);
    let daemon_gone = crate::background::uninstall(ctx)?;
    let uid = uid(ctx)?;
    let _ = ctx
        .sys
        .run("launchctl", &["bootout", &format!("gui/{uid}/{LABEL}")]);
    let path = plist_path(ctx);
    if ctx.sys.exists(&path) {
        let _ = ctx.sys.run("rm", &["-f", &path.to_string_lossy()]);
    }
    remote::remove_poll(ctx);
    remote::take_back(ctx);
    others.iter().for_each(remote::take_back);
    if !daemon_gone {
        ui::done(
            ui::Mark::Fail,
            "The background agent stays and still answers requests at the login window; heimr agent uninstall in a terminal removes it.",
        );
        return Ok(1);
    }
    remote_note(ctx, false);
    let loaded = ctx
        .sys
        .run("launchctl", &["print", &format!("gui/{uid}/{LABEL}")])
        .is_ok_and(|o| o.ok());
    if loaded {
        ui::done(
            ui::Mark::Fail,
            &format!(
                "The agent is still there: launchd keeps it loaded. launchctl bootout gui/{uid}/{LABEL} unloads it by hand."
            ),
        );
        return Ok(1);
    }
    ui::done(ui::Mark::Ok, "Agent removed.");
    Ok(0)
}

pub fn status(ctx: &Ctx) -> Result<i32> {
    print_policy(ctx, &load_policy(ctx)?);
    if let Some(other) = under_other_states(ctx).first() {
        ui::note(&other_state_note(ctx, &other.state_path));
        ui::hint("heimr agent install", "sets it up again for this folder");
    }
    let path = log_dir(ctx).join("report.json");
    let Some(b) = ctx.sys.read(&path)? else {
        ui::blank();
        ui::hint("heimr agent run", "runs the agent once now");
        ui::done(
            ui::Mark::Skip,
            &format!("No report yet in {}.", ui::tilde(&ctx.home, &path)),
        );
        return Ok(0);
    };
    let r: Report = serde_json::from_slice(&b)?;
    if !r.waiting.is_empty() {
        ui::blank();
        ui::note(&format!(
            "waiting for a person, new or in conflict: {}",
            r.waiting.join(", ")
        ));
    }
    for n in &r.notes {
        ui::note(n);
    }
    ui::blank();
    ui::heading("last run");
    ui::facts(&report_facts(&r));
    if let Some(late) = overdue(ctx, r.at, now()) {
        ui::done(ui::Mark::Warn, &late);
        return Ok(0);
    }
    ui::done(
        if r.ok { ui::Mark::Ok } else { ui::Mark::Warn },
        &format!(
            "Last run {} {}.",
            local_time(r.at),
            if r.ok { "went through" } else { "needs a look" }
        ),
    );
    Ok(0)
}

pub fn overdue(ctx: &Ctx, last: u64, now: u64) -> Option<String> {
    let every = installed_interval(ctx)?;
    let since = now.saturating_sub(last);
    if since <= every.saturating_mul(3).max(every + 900) {
        return None;
    }
    Some(format!(
        "The last run was {} ago ({}), and the agent is set to run every {}. Unless this Mac was asleep, the agent has stopped; heimr doctor --remote asks launchd.",
        remote::span(since),
        local_time(last),
        remote::span(every)
    ))
}

fn report_facts(r: &Report) -> Vec<(String, String)> {
    vec![
        ("when".to_string(), local_time(r.at)),
        ("machine".to_string(), r.machine.clone()),
        ("commit".to_string(), r.commit.clone().unwrap_or_default()),
        (
            "entries".to_string(),
            format!(
                "{} in sync, {} to apply, {} to capture, {} conflicts, {} new, {} unmanaged",
                r.in_sync, r.to_apply, r.to_capture, r.conflicts, r.new, r.unmanaged
            ),
        ),
        (
            "applied".to_string(),
            format!(
                "{}; root skipped {}, held for a person {}",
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
                (Some(m), Some(a)) => format!("mode {m}; {}", remote::summary(a)),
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
