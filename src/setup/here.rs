use super::forge::{confirm_web, get_access, Access, Need};
use super::offer::{accept_offer, read_offer, web_offered};
use super::{command_line, mode_for, person_here, print_of, yes};
use crate::agent;
use crate::areas::AreaKind;
use crate::base;
use crate::config::{without_source, Config};
use crate::ctx::{config_text, Ctx, CONFIG_FILE};
use crate::doctor;
use crate::output::{quoted_names, shell_quote};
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
                web: args.web.clone().or_else(|| web_offered(&offer, allowed)),
            }));
        }
    }
    let kept = usable_keys(old).len();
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

fn usable_keys(old: Option<&Grant>) -> Vec<String> {
    let mut keys = old.map(|g| g.keys.clone()).unwrap_or_default();
    keys.retain(|line| remote::can_sign(line));
    keys
}

fn merged_keys(old: Option<&Grant>, new: &[String]) -> Vec<String> {
    let mut all = usable_keys(old);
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
    ui::json(&serde_json::to_string(&answer)?);
    Ok(0)
}

struct Signers {
    path: PathBuf,
    in_the_repo: Option<PathBuf>,
    held: Option<String>,
    text: String,
}

impl Signers {
    fn with(ctx: &Ctx, keys: &[String], existing: Option<&str>) -> Result<Signers> {
        let path = existing
            .map(|p| ctx.expand_home(p))
            .unwrap_or_else(|| remote::beside_state(ctx, "allowed-signers").with_extension(""));
        Signers::at(ctx, keys, path)
    }

    fn at(ctx: &Ctx, keys: &[String], path: PathBuf) -> Result<Signers> {
        let held = ctx
            .sys
            .read(&path)?
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let mut text = held.clone().unwrap_or_default();
        for line in keys {
            text = with_signer(text, &remote::parse_key(line)?);
        }
        Ok(Signers {
            in_the_repo: in_working_copy(ctx, &path),
            path,
            held,
            text,
        })
    }

    fn file(&self) -> &Path {
        self.in_the_repo.as_ref().unwrap_or(&self.path)
    }

    fn write_early(&self, ctx: &Ctx) -> Result<()> {
        if self.in_the_repo.is_some() && self.held.is_some() {
            return Ok(());
        }
        self.write(ctx)
    }

    fn write(&self, ctx: &Ctx) -> Result<()> {
        if self.held.as_ref() == Some(&self.text) {
            return Ok(());
        }
        ctx.sys
            .write(self.file(), self.text.as_bytes(), Some(0o644))
    }
}

pub(crate) fn in_working_copy(ctx: &Ctx, path: &Path) -> Option<PathBuf> {
    let real = match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if !ctx.sys.exists(path) => ctx.sys.resolve(folder).join(name),
        _ => ctx.sys.resolve(path),
    };
    let top = ctx.sys.resolve(&crate::repo::top_folder(ctx));
    real.starts_with(top).then_some(real)
}

fn with_signer(text: String, key: &remote::Key) -> String {
    if !signer_lines(&text, &key.blob).is_empty() {
        return text;
    }
    let own = format!("heimr namespaces=\"git\" {} {}", key.kind, key.blob);
    let mut lines: Vec<&str> = text.lines().collect();
    let at = lines
        .iter()
        .position(|l| names_key(l, &key.blob))
        .unwrap_or(lines.len());
    lines.insert(at, &own);
    lines.join("\n") + "\n"
}

fn names_key(line: &str, blob: &str) -> bool {
    !line.trim_start().starts_with('#') && line.split_whitespace().any(|w| w == blob)
}

pub fn signer_lines(text: &str, blob: &str) -> Vec<usize> {
    let counts = |line: &str| names_key(line, blob) && signs_commits(line, blob);
    let numbered = text.lines().zip(1..);
    numbered
        .filter_map(|(line, at)| counts(line).then_some(at))
        .collect()
}

pub fn signers_from_heimr(text: &str) -> Vec<remote::Key> {
    let own = text.lines().filter(|line| line.starts_with("heimr "));
    own.filter_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [.., kind, blob] = words[..] else {
            return None;
        };
        remote::parse_key(&format!("{kind} {blob}")).ok()
    })
    .collect()
}

fn signs_commits(line: &str, blob: &str) -> bool {
    let options = line
        .split(blob)
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if options.contains("cert-authority") {
        return false;
    }
    let spaces = options
        .split_once("namespaces=\"")
        .and_then(|(_, rest)| rest.split('"').next());
    spaces.is_none_or(|list| list.split(',').any(|n| n == "git"))
}

enum Upstream {
    OutOfReach,
    Refused,
    Nothing,
    Signed(String),
}

fn check_upstream(ctx: &Ctx, git_key: &GitKey, signers: &Path) -> Result<Upstream> {
    let ssh = agent::ssh_command(&git_key.path);
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", ssh.as_str()),
    ];
    let source = remote::upstream_source(ctx);
    let args = remote::fetch_args(source.as_ref());
    let fetched =
        crate::repo::leftovers::fetching(ctx.sys, &ctx.repo, || remote::git_env(ctx, &args, &env))?;
    let fetched = remote::settle(ctx, source.as_ref(), fetched)?;
    if !fetched.ok() {
        ui::warn(&format!(
            "this Mac could not fetch the repository: {}; it remains at its own commit, and from now on the agent takes only signed commits",
            remote::first_line(&fetched.stderr)
        ));
        return Ok(Upstream::OutOfReach);
    }
    match new_commits(ctx, signers)? {
        Ok(None) => Ok(Upstream::Nothing),
        Ok(Some(tip)) => match agent::incoming_problem(ctx, &tip)? {
            None => Ok(Upstream::Signed(tip)),
            Some(e) => {
                let remedy = if e.is::<agent::SectionGone>() {
                    ""
                } else {
                    "; it has to be fixed on the Mac that pushed it"
                };
                ui::warn(&format!(
                    "{CONFIG_FILE} on the remote does not load ({}), so this Mac remains at its own commit{remedy}",
                    without_source(&e)
                ));
                Ok(Upstream::Refused)
            }
        },
        Err(why) => {
            ui::warn(&format!(
                "{why}, so this Mac remains at its own commit; after a review, git pull here brings it in by hand and heimr agent install accepts it"
            ));
            Ok(Upstream::Refused)
        }
    }
}

fn catch_up(ctx: &Ctx, tip: &str) -> Result<bool> {
    let merged = remote::git(ctx, &["merge", "--ff-only", "--quiet", tip])?;
    if !merged.ok() {
        ui::warn(&format!(
            "this Mac could not catch up with the repository: {}; from now on the agent takes only signed commits, so heimr sync here brings it up to date first",
            remote::first_line(&merged.stderr)
        ));
        return Ok(false);
    }
    agent::remember_verified(ctx)?;
    Ok(true)
}

fn new_commits(ctx: &Ctx, signers: &Path) -> Result<Result<Option<String>, String>> {
    let listed = remote::git(ctx, &["rev-list", "HEAD..@{u}"])?;
    if !listed.ok() {
        return Ok(Err(format!(
            "git could not list the commits from the remote ({})",
            remote::first_line(&listed.stderr)
        )));
    }
    let listed = listed.stdout_str();
    let commits: Vec<&str> = listed.split_whitespace().collect();
    for commit in &commits {
        if !signed_by(ctx, signers, commit)? {
            return Ok(Err(format!(
                "commit {} on the remote is not signed by an allowed key",
                commit.chars().take(7).collect::<String>()
            )));
        }
    }
    Ok(Ok(commits.first().map(|tip| tip.to_string())))
}

fn top_is_signed(ctx: &Ctx, signers: &Path) -> Result<bool> {
    signed_by(ctx, signers, "HEAD")
}

fn signed_by(ctx: &Ctx, signers: &Path, commit: &str) -> Result<bool> {
    let setting = format!("gpg.ssh.allowedSignersFile={}", signers.display());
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
    let ask = match mode {
        Mode::Manage => "In mode manage, requests at a signed commit write these too. May requests at an unsigned commit and the agent by itself write them as well?",
        _ => "May requests write these too?",
    };
    let question = format!(
        "{CONFIG_FILE} also sets {}. {ask}",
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

fn meet_upstream(ctx: &Ctx, git_key: &GitKey, signers: &Signers) -> Result<(Upstream, bool)> {
    let trial = ctx
        .sys
        .temp_file("allowed-signers", signers.text.as_bytes(), 0o600)?;
    let met = check_upstream(ctx, git_key, &trial)
        .and_then(|upstream| Ok((upstream, top_is_signed(ctx, &trial)?)));
    let _ = ctx.sys.remove(&trial);
    met
}

fn take_upstream(ctx: &Ctx, (upstream, signed): (Upstream, bool)) -> Result<bool> {
    let caught_up = match &upstream {
        Upstream::Signed(tip) => catch_up(ctx, tip)?,
        Upstream::Nothing => {
            agent::remember_verified(ctx)?;
            false
        }
        Upstream::OutOfReach | Upstream::Refused => false,
    };
    let signed = signed || caught_up;
    if !signed {
        ui::warn("the top commit of this repository is not signed by an allowed key, so this Mac applies nothing until a signed commit arrives; heimr fleet add --mode manage on the Mac that sends requests makes one");
    }
    Ok(matches!(upstream, Upstream::Refused) || !signed)
}

fn take_upstream_and_list(
    ctx: &Ctx,
    keys: &[String],
    signers: Signers,
    met: (Upstream, bool),
) -> Result<bool> {
    if signers.in_the_repo.is_none() {
        return take_upstream(ctx, met);
    }
    if signers.held.is_none() {
        ctx.sys.remove(signers.file())?;
    }
    let held = take_upstream(ctx, met);
    Signers::at(ctx, keys, signers.path)?.write(ctx)?;
    held
}

fn with_incoming_config<'a>(ctx: &Ctx<'a>, tip: &str) -> Option<Ctx<'a>> {
    let shown = remote::git(ctx, &["show", &format!("{tip}:./{CONFIG_FILE}")]).ok()?;
    let text = shown.ok().then_some(shown.stdout)?;
    let config = Config::parse(&config_text(text).ok()?).ok()?;
    let base = base::at(&|args| remote::git(ctx, args), tip).ok()?;
    ctx.with_config(config.with_base(base)).ok()
}

fn switch_on(
    ctx: &Ctx,
    (grant, commit_keys): (&Grant, &[String]),
    git_key: &GitKey,
    domains: Vec<String>,
    binary: &str,
) -> Result<(u64, bool)> {
    let mut policy = agent::load_policy(ctx)?;
    policy.git_key = Some(git_key.shown.clone());
    policy.domains = domains;
    let mut fresh: Option<Ctx> = None;
    let mut manage: Option<(Signers, (Upstream, bool))> = None;
    if grant.mode() == Mode::Manage {
        let wanted = Signers::with(ctx, commit_keys, policy.signers.as_deref())?;
        let upstream = meet_upstream(ctx, git_key, &wanted)?;
        if let Upstream::Signed(tip) = &upstream.0 {
            fresh = with_incoming_config(ctx, tip);
        }
        policy.signers = Some(ui::tilde(&ctx.home, &wanted.path));
        policy.require_signed = true;
        manage = Some((wanted, upstream));
    }
    let ctx = fresh.as_ref().unwrap_or(ctx);
    let signers = manage.as_ref().map(|(signers, _)| signers);
    let before = Earlier::take(ctx, signers);
    let worked_for = agent::owner_elsewhere(ctx, &agent::plist_path(ctx));
    let earlier = remote::earlier_setups(ctx);
    let interval = ctx
        .config
        .root
        .automation
        .interval
        .or_else(|| agent::installed_interval(ctx));
    let placed = remote::write_grant(ctx, grant, grant.mode())
        .and_then(|_| signers.map_or(Ok(()), |s| s.write_early(ctx)))
        .and_then(|_| agent::put_in_place(ctx, interval, binary, policy));
    if placed.is_err() {
        before.put_back(ctx);
    }
    agent::tell_takeover(ctx, worked_for);
    let (_, every) = placed.with_context(|| {
        format!(
            "the agent could not start, so remote control remains unchanged; the agent runs in the login session, so a user has to be logged in on {}",
            ctx.machine
        )
    })?;
    remote::replace_earlier(ctx, &earlier)?;
    let held = manage.map_or(Ok(false), |(signers, met)| {
        take_upstream_and_list(ctx, commit_keys, signers, met)
    })?;
    Ok((every, held))
}

struct Earlier {
    files: Vec<(PathBuf, Option<Vec<u8>>, u32)>,
    poll: Option<Vec<u8>>,
}

impl Earlier {
    fn take(ctx: &Ctx, signers: Option<&Signers>) -> Earlier {
        let trusted = signers.map(|s| {
            let file = s.file().to_path_buf();
            let mode = ctx.sys.mode_of(&file).unwrap_or(0o644);
            (file, mode)
        });
        let own = [
            (remote::grant_path(ctx), 0o600),
            (agent::policy_path(ctx), 0o600),
            (agent::plist_path(ctx), 0o644),
            (agent::verified_path(ctx), 0o600),
            (agent::upstream_path(ctx), 0o600),
        ];
        let files = trusted.into_iter().chain(own).map(|(path, mode)| {
            let held = ctx.sys.read(&path).ok().flatten();
            (path, held, mode)
        });
        let files = files.collect();
        let poll = ctx.sys.read(&remote::poll_plist(ctx)).ok().flatten();
        Earlier { files, poll }
    }

    fn restore_files(&self, ctx: &Ctx) -> Result<()> {
        let mut outcome = Ok(());
        for (path, held, mode) in &self.files {
            let restored = match held {
                Some(bytes) => ctx.sys.write(path, bytes, Some(*mode)),
                None => ctx.sys.remove(path).map(|_| ()),
            };
            outcome = outcome.and(restored);
        }
        outcome
    }

    fn put_back(&self, ctx: &Ctx) {
        remote::restore_poll(ctx, self.poll.as_deref());
        if let Err(e) = self.restore_files(ctx) {
            ui::warn(&format!(
                "the earlier settings could not be restored: {e:#}; heimr remote off switches remote control off"
            ));
            return;
        }
        remote::log(ctx, "setup failed, so the earlier settings are back");
        if let Err(e) = agent::restart(ctx) {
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
    if !dropped.is_empty() {
        let (name, listed) = (mode.name(), dropped.join(", "));
        let them = if dropped.len() == 1 { "it" } else { "them" };
        ui::note(&if mode == Mode::Read {
            format!("this Mac allowed only {listed} so far, and mode {name} keeps no list of areas; if the mode is raised later, --areas sets the limit again")
        } else if kept.is_empty() {
            format!("this Mac allowed only {listed} so far, and mode {name} does not apply {them}; without --areas the grant covers every area of that mode")
        } else {
            format!("mode {name} does not apply {listed}, so the grant no longer names {them}; --areas sets the list")
        });
    }
    kept
}

fn lifted_limits(old: Option<&Grant>, new: &Grant) -> Vec<&'static str> {
    let Some(old) = old else {
        return Vec::new();
    };
    let areas = !old.areas.is_empty() && new.areas.is_empty() && new.mode() != Mode::Read;
    let time = old.has_run_out() && new.until.is_none();
    if time {
        ui::note(
            "the time this Mac allowed requests for is over, and without --for the grant has no end",
        );
    }
    let options = [(areas, "--areas <areas>"), (time, "--for <duration>")];
    let lifted = options.into_iter().filter(|(lifted, _)| *lifted);
    lifted.map(|(_, option)| option).collect()
}

fn not_agreed(args: &SetupArgs, grant: &Grant, lifted: &[&str]) -> i32 {
    if !lifted.is_empty() {
        let keys = args
            .keys
            .iter()
            .map(|k| format!(" --key {}", shell_quote(k)));
        let keys: String = keys.collect();
        let mode = &grant.mode;
        let command = format!(
            "heimr remote setup{keys} --mode {mode} {}",
            lifted.join(" ")
        );
        ui::hint(&command, "limits the grant");
    }
    ui::done(Mark::Skip, "Nothing changed.");
    2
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

fn sign_commits(ctx: &Ctx, policy: &agent::Policy, keys: &[String]) -> bool {
    let path = policy.signers.as_deref().map(|p| ctx.expand_home(p));
    let Some(text) = path.and_then(|path| ctx.sys.read(&path).ok().flatten()) else {
        return false;
    };
    let text = String::from_utf8_lossy(&text);
    let listed = |key: remote::Key| !signer_lines(&text, &key.blob).is_empty();
    keys.iter().all(|k| remote::parse_key(k).is_ok_and(listed))
}

fn nothing_to_change(
    ctx: &Ctx,
    args: &SetupArgs,
    old: Option<&Grant>,
    (keys, chosen): (&[String], &[String]),
    mode: Mode,
) -> bool {
    let Some(grant) = old else {
        return false;
    };
    let policy = agent::load_policy(ctx).unwrap_or_default();
    let same = grant.mode() == mode
        && keys.iter().all(|k| same_key_in(&grant.keys, k))
        && grant.keys.iter().all(|k| same_key_in(keys, k));
    let plain = args.areas.is_empty()
        && args.domains.is_empty()
        && args.until.is_none()
        && args.poll.is_none();
    let live = remote::effective(ctx, Some(grant)) == mode;
    let installed = agent::works_here(ctx, &agent::plist_path(ctx))
        && (grant.poll == 0 || agent::works_here(ctx, &remote::poll_plist(ctx)))
        && agent::missing_program(ctx).is_none()
        && (agent::loaded(ctx).unwrap_or(true)
            || crate::background::session_here(ctx.sys) == Some(false));
    let keyed =
        policy.git_key.is_some() && (mode != Mode::Manage || sign_commits(ctx, &policy, chosen));
    let ours = agent::under_other_states(ctx).is_empty() && !remote::started_ahead(ctx, grant);
    same && plain && live && installed && ours && keyed
}

pub fn setup(ctx: &Ctx, args: SetupArgs, binary: &str) -> Result<i32> {
    if !person_here(ctx) {
        return Ok(remote::not_switched_on(
            "a user at this Mac switches it on, so heimr remote setup asks in a terminal and has no --yes",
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
    if nothing_to_change(ctx, &args, old.as_ref(), (&keys, &chosen.keys), mode) {
        return already_on(ctx, &args, &chosen, binary, mode);
    }
    let git_key = ensure_git_key(ctx)?;
    remote::report_key(ctx)?;
    let reached = reach_here(ctx, &args, &chosen, &git_key)?;
    let grant = grant_for(ctx, &args, old.as_ref(), keys, mode)?;
    let domains = domains_for(ctx, &args, mode)?;
    show_terms(ctx, &grant, &domains);
    let signing = commit_keys(ctx, old.as_ref(), &chosen.keys, &grant.keys);
    let lifted = lifted_limits(old.as_ref(), &grant);
    if agreed_there(&args, mode, &chosen.keys)
        && !changes_for_others(old.as_ref(), &grant, &chosen.keys, &signing)
        && lifted.is_empty()
    {
        ui::mark(
            Mark::Ok,
            "Confirmed on the Mac that is setting this one up, for the same keys and mode",
        );
    } else if !yes(ctx, &consent_question(&grant), false)? {
        return Ok(not_agreed(&args, &grant, &lifted));
    }
    let (every, held) = switch_on(ctx, (&grant, &signing), &git_key, domains, binary)?;
    let fresh = ctx.reread().ok();
    let ctx = fresh.as_ref().unwrap_or(ctx);
    let code = finish_setup(ctx, &args, &grant, &reached, every)?;
    if code != 0 {
        return Ok(code);
    }
    wrap_up(ctx, &args, binary, held)
}

fn wrap_up(ctx: &Ctx, args: &SetupArgs, binary: &str, held: bool) -> Result<i32> {
    if args.background && !background_on(ctx, binary) {
        return Ok(NO_BACKGROUND);
    }
    crate::background::tell_outdated(ctx);
    if held {
        ui::done(
            Mark::Warn,
            "The agent here applies nothing until a signed commit it may take arrives.",
        );
        return Ok(HELD_BACK);
    }
    Ok(without_session(ctx))
}

pub const HELD_BACK: i32 = 3;
pub const NO_SESSION: i32 = 5;
pub const NO_BACKGROUND: i32 = 6;

fn background_on(ctx: &Ctx, binary: &str) -> bool {
    let why = match crate::background::install(ctx, binary) {
        Ok(0) => return true,
        Ok(_) => String::new(),
        Err(e) => format!(": {e:#}"),
    };
    ui::hint(crate::background::RENEW, "tries that step again");
    ui::done(
        Mark::Warn,
        &format!("Remote control is set up, and the background agent is not installed{why}."),
    );
    false
}

fn nobody_at_screen(ctx: &Ctx) -> bool {
    crate::background::console_user(ctx.sys).as_deref() == Some("root")
}

fn no_agent_runs(ctx: &Ctx) -> bool {
    if nobody_at_screen(ctx) {
        return !crate::background::runs(ctx);
    }
    crate::background::session_here(ctx.sys) == Some(false)
}

fn without_session(ctx: &Ctx) -> i32 {
    if !no_agent_runs(ctx) {
        return 0;
    }
    if nobody_at_screen(ctx) {
        ui::hint(
            "heimr agent install --background",
            "runs the agent until a user logs in",
        );
        ui::done(
            Mark::Warn,
            "Nobody is logged in to this account at the screen, so no agent runs here yet.",
        );
    } else {
        ui::done(
            Mark::Warn,
            "Another account is logged in at the screen, so the agent runs only once this account logs in there.",
        );
    }
    NO_SESSION
}

fn already_on(
    ctx: &Ctx,
    args: &SetupArgs,
    chosen: &Chosen,
    binary: &str,
    mode: Mode,
) -> Result<i32> {
    let reached = match args.driven {
        true => None,
        false => Some(reach_again(ctx, args, chosen)?),
    };
    let refused = reached.filter(|reached| !reached.pushes);
    if refused.is_none() {
        ui::done(
            Mark::Ok,
            &format!("Remote control was already on in mode {}.", mode.name()),
        );
    }
    let renew = !crate::background::runs(ctx) || crate::background::outdated(ctx);
    if args.background && renew && !background_on(ctx, binary) {
        return Ok(NO_BACKGROUND);
    }
    crate::background::tell_outdated(ctx);
    if remote::load_memo(ctx).published.is_none() {
        remote::wake_agent(ctx);
    }
    if let Some(refused) = refused {
        return Ok(tell_refused(mode, &refused));
    }
    still_held(ctx, mode)
}

fn tell_refused(mode: Mode, refused: &Access) -> i32 {
    ui::done(
        Mark::Warn,
        &format!(
            "Remote control was already on in mode {}, but the agent {}.",
            mode.name(),
            refused.without_push()
        ),
    );
    1
}

fn still_held(ctx: &Ctx, mode: Mode) -> Result<i32> {
    let signers = agent::load_policy(ctx).unwrap_or_default().signers;
    let Some(signers) = signers.filter(|_| mode == Mode::Manage) else {
        return Ok(without_session(ctx));
    };
    if top_is_signed(ctx, &ctx.expand_home(&signers))? {
        return Ok(without_session(ctx));
    }
    ui::done(
        Mark::Warn,
        "The top commit of this repository is not signed by an allowed key, so the agent here applies nothing until a signed commit it may take arrives.",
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

fn unnamed(keys: &[String], chosen: &[String]) -> Vec<String> {
    keys.iter()
        .filter(|k| !same_key_in(chosen, k))
        .filter_map(|k| remote::parse_key(k).ok())
        .map(|k| remote::describe(&k))
        .collect()
}

fn changes_for_others(
    old: Option<&Grant>,
    new: &Grant,
    chosen: &[String],
    signing: &[String],
) -> bool {
    let less = takes_from_others(old, new, chosen);
    let more = gives_others_more(old, new, chosen, signing);
    less || more
}

fn takes_from_others(old: Option<&Grant>, new: &Grant, chosen: &[String]) -> bool {
    let Some(old) = old.filter(|old| !old.has_run_out() && !new.covers(old)) else {
        return false;
    };
    let others = unnamed(&old.keys, chosen);
    if others.is_empty() {
        return false;
    }
    ui::note(&format!(
        "the Mac that is setting this one up did not name {}, which would lose rights here",
        others.join(", ")
    ));
    true
}

fn gives_others_more(
    old: Option<&Grant>,
    new: &Grant,
    chosen: &[String],
    signing: &[String],
) -> bool {
    let covered = old.is_some_and(|old| old.covers(new));
    let get_more = |k: &&String| !covered || new.mode() == Mode::Manage && same_key_in(signing, k);
    let keys: Vec<String> = new.keys.iter().filter(get_more).cloned().collect();
    let others = unnamed(&keys, chosen);
    if others.is_empty() {
        return false;
    }
    ui::note(&format!(
        "the Mac that is setting this one up did not name {}, which would receive more rights here too",
        others.join(", ")
    ));
    true
}

fn commit_keys(ctx: &Ctx, old: Option<&Grant>, chosen: &[String], all: &[String]) -> Vec<String> {
    let signers = agent::load_policy(ctx).unwrap_or_default().signers;
    let listed = signers.is_some_and(|file| ctx.sys.exists(&ctx.expand_home(&file)));
    if listed && old.is_some_and(|g| g.mode() == Mode::Manage) {
        return chosen.to_vec();
    }
    all.to_vec()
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
    let now = try_here(ctx, args, git_key)?;
    if now.pushes || args.driven {
        return Ok(now);
    }
    ask_for_access(ctx, chosen, git_key)
}

fn reach_again(ctx: &Ctx, args: &SetupArgs, chosen: &Chosen) -> Result<Access> {
    let git_key = ensure_git_key(ctx)?;
    let now = try_here(ctx, args, &git_key)?;
    if now.pushes || crate::repo::no_connection(&now.why) {
        return Ok(now);
    }
    ask_for_access(ctx, chosen, &git_key)
}

fn try_here(ctx: &Ctx, args: &SetupArgs, git_key: &GitKey) -> Result<Access> {
    if let Some(given) = &args.web {
        confirm_web(ctx, given)?;
    }
    let spinner = ui::Spinner::start("Trying the repository with the agent's key");
    let now = access(ctx, &git_key.path);
    spinner.stop();
    Ok(now)
}

fn ask_for_access(ctx: &Ctx, chosen: &Chosen, git_key: &GitKey) -> Result<Access> {
    let check = || -> Result<Access> { Ok(access(ctx, &git_key.path)) };
    let need = Need {
        machine: &ctx.machine,
        line: &git_key.line,
        web: chosen.web.as_deref(),
        reached: &|_| Ok(()),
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
    let rhythm = if grant.poll == 0 {
        format!("The agent runs every {every} s and looks for requests with each run")
    } else {
        format!(
            "The agent runs every {every} s and looks for requests every {} s",
            grant.poll
        )
    };
    if args.background || !no_agent_runs(ctx) {
        ui::mark(Mark::Ok, &rhythm);
    }
    let spinner = ui::Spinner::start("Checking remote control");
    let problems = doctor::remote_problems(ctx);
    spinner.stop();
    let later = |p: &str| {
        p == crate::background::OUTDATED || (args.background && p == crate::background::NOT_LOADED)
    };
    for problem in problems.iter().filter(|p| !later(p)) {
        ui::warn(problem);
    }
    if !reached.pushes {
        ui::note(&format!(
            "the agent {}; heimr doctor --remote shows the state",
            reached.without_push()
        ));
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
            quoted_names(&[&ctx.machine])
        )));
    }
    let (mark, said) = remote::allowed(ctx, grant);
    ui::done(mark, &said);
    Ok(0)
}
