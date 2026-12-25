use crate::agent::{self, Answer, Policy, Report};
use crate::areas::{self, AreaKind};
use crate::commands::{self, Row};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::doctor::Level;
use crate::model::Status;
use crate::output::n;
use crate::state::State;
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const NAMESPACE: &str = "heimr-request";
pub const REPORT_NAMESPACE: &str = "heimr-report";
pub const REQUESTS: &str = "requests";
pub const REPORTS: &str = "heimr/reports";
pub const POLL_LABEL: &str = "dev.heimr.poll";
pub const DEFAULT_POLL: u64 = 60;
pub const DEFAULT_EXPIRES: u64 = 24 * 3600;
pub const MAX_LIFETIME: u64 = 7 * 24 * 3600;
const FORMAT: u32 = 1;
const SKEW: u64 = 300;
const MAX_BLOB: u64 = 1024 * 1024;
const MAX_LIST: usize = 500;
const HEARTBEAT: u64 = 6 * 3600;
const LOG_LINES: usize = 2000;
const NETWORK_SECS: u64 = 60;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Off,
    Read,
    Settings,
    Manage,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "off" => Some(Mode::Off),
            "read" => Some(Mode::Read),
            "settings" => Some(Mode::Settings),
            "manage" => Some(Mode::Manage),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Read => "read",
            Mode::Settings => "settings",
            Mode::Manage => "manage",
        }
    }

    pub fn meaning(self) -> String {
        match self {
            Mode::Off => "other Macs can do nothing here".into(),
            Mode::Read => "other Macs can ask for plan and doctor".into(),
            Mode::Settings => format!(
                "other Macs can also ask this Mac to apply {}",
                areas::names(&mode_areas(self))
            ),
            Mode::Manage => format!(
                "other Macs can also ask this Mac to run upgrade and to apply {}",
                areas::names(&mode_areas(self))
            ),
        }
    }

    pub fn needed(command: &str) -> Option<Mode> {
        match command {
            "plan" | "doctor" => Some(Mode::Read),
            "apply" => Some(Mode::Settings),
            "upgrade" => Some(Mode::Manage),
            _ => None,
        }
    }
}

pub fn mode_areas(mode: Mode) -> Vec<AreaKind> {
    AreaKind::ALL
        .into_iter()
        .filter(|a| match mode {
            Mode::Off | Mode::Read => false,
            Mode::Settings => a.unattended(),
            Mode::Manage => a.from_afar(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub mode: String,
    pub keys: Vec<String>,
    #[serde(default)]
    pub areas: Vec<String>,
    #[serde(default)]
    pub until: Option<u64>,
    #[serde(default)]
    pub poll: u64,
    #[serde(default)]
    pub granted: u64,
}

impl Grant {
    pub fn mode(&self) -> Mode {
        Mode::parse(&self.mode).unwrap_or(Mode::Off)
    }

    pub(crate) fn covers(&self, new: &Grant) -> bool {
        let areas = new.mode() == Mode::Read
            || self.areas.is_empty()
            || !new.areas.is_empty() && new.areas.iter().all(|a| self.areas.contains(a));
        let time = self
            .until
            .is_none_or(|until| new.until.is_some_and(|wanted| wanted <= until));
        self.mode() >= new.mode() && areas && time
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Memo {
    #[serde(default)]
    pub requests: Option<String>,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub handled: Option<String>,
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default)]
    pub published_at: u64,
    #[serde(default)]
    pub publish_error: Option<String>,
    #[serde(default)]
    pub last: Option<Answer>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub heimr: u32,
    pub machines: Vec<String>,
    pub command: String,
    pub seq: u64,
    pub issued: u64,
    pub expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_quit: bool,
    #[serde(default)]
    pub by: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub kind: String,
    pub blob: String,
    pub comment: String,
}

pub enum Incoming {
    Accepted {
        req: Request,
        signer: String,
        digest: String,
    },
    Refused {
        seq: u64,
        command: String,
        signer: String,
        reason: String,
        digest: String,
    },
}

pub struct Ground<'a> {
    pub policy: &'a Policy,
    pub trusted: bool,
    pub signed: bool,
    pub uncommitted: &'a [String],
    pub may_apply: bool,
}

pub struct Ask {
    pub command: &'static str,
    pub new: bool,
    pub areas: Vec<String>,
    pub no_quit: bool,
    pub expires: u64,
    pub key: Option<String>,
}

pub struct AllowArgs {
    pub mode: String,
    pub keys: Vec<String>,
    pub areas: Vec<String>,
    pub until: Option<String>,
    pub poll: Option<u64>,
}

pub(crate) fn beside_state(ctx: &Ctx, stem: &str) -> PathBuf {
    let name = ctx
        .state_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = match name.strip_prefix("state") {
        Some(rest) => format!("{stem}{rest}"),
        None => format!("{stem}.json"),
    };
    ctx.state_path.with_file_name(file)
}

pub fn grant_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote")
}

pub fn memo_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote-state")
}

pub fn log_path(ctx: &Ctx) -> PathBuf {
    agent::log_dir(ctx).join("remote.log")
}

pub fn poll_plist(ctx: &Ctx) -> PathBuf {
    ctx.home
        .join("Library/LaunchAgents")
        .join(format!("{POLL_LABEL}.plist"))
}

pub fn load_grant(ctx: &Ctx) -> Result<Option<Grant>> {
    let path = grant_path(ctx);
    let Some(bytes) = ctx.sys.read(&path)? else {
        return Ok(None);
    };
    let grant: Grant = serde_json::from_slice(&bytes)
        .with_context(|| format!("the remote grant {} is unreadable", path.display()))?;
    check_grant(&grant)
        .with_context(|| format!("the remote grant {} is invalid", path.display()))?;
    Ok(Some(grant))
}

fn check_grant(grant: &Grant) -> Result<()> {
    let mode = Mode::parse(&grant.mode)
        .filter(|m| *m != Mode::Off)
        .with_context(|| format!("mode {:?} is not read, settings or manage", grant.mode))?;
    if grant.keys.is_empty() {
        bail!("it names no key");
    }
    for k in &grant.keys {
        parse_key(k)?;
    }
    check_areas(mode, &grant.areas)
}

pub fn check_areas(mode: Mode, list: &[String]) -> Result<()> {
    let allowed = mode_areas(mode);
    for a in list {
        let Some(kind) = AreaKind::parse(a) else {
            bail!(
                "unknown area {a:?}; areas are {}",
                areas::names(&AreaKind::ALL)
            );
        };
        if allowed.is_empty() {
            bail!("mode {} applies nothing, so it takes no areas", mode.name());
        }
        if !allowed.contains(&kind) {
            bail!(
                "mode {} does not apply {a}; it applies {}",
                mode.name(),
                areas::names(&allowed)
            );
        }
    }
    Ok(())
}

fn write_atomic(ctx: &Ctx, path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    ctx.sys.write(&tmp, bytes, Some(0o600))?;
    ctx.sys.rename(&tmp, path)
}

fn read_memo(ctx: &Ctx) -> Result<Memo> {
    let path = memo_path(ctx);
    match ctx.sys.read(&path)? {
        None => Ok(Memo::default()),
        Some(b) => {
            serde_json::from_slice(&b).with_context(|| format!("{} is damaged", path.display()))
        }
    }
}

pub fn load_memo(ctx: &Ctx) -> Memo {
    read_memo(ctx).unwrap_or_default()
}

fn save_memo(ctx: &Ctx, memo: &Memo) -> Result<()> {
    write_atomic(ctx, &memo_path(ctx), &serde_json::to_vec_pretty(memo)?)
}

pub fn cap(ctx: &Ctx) -> Option<Mode> {
    ctx.config
        .root
        .automation
        .remote
        .as_deref()
        .map(|m| Mode::parse(m).unwrap_or(Mode::Off))
}

fn granted(grant: Option<&Grant>) -> Mode {
    match grant {
        Some(g) if g.until.is_none_or(|u| u > agent::now()) => g.mode(),
        _ => Mode::Off,
    }
}

pub fn effective(ctx: &Ctx, grant: Option<&Grant>) -> Mode {
    let mode = granted(grant);
    match cap(ctx) {
        Some(c) if c < mode => c,
        _ => mode,
    }
}

pub fn parse_duration(text: &str) -> Result<u64> {
    let t = text.trim();
    let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (number, unit) = t.split_at(split);
    let wrong = || ui::wrong_use(format!("{text:?} is not a duration such as 30m, 8h or 2d"));
    let value: u64 = number.parse().map_err(|_| wrong())?;
    let factor = match unit {
        "s" => 1,
        "m" | "min" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return Err(wrong()),
    };
    let secs = value.checked_mul(factor).ok_or_else(wrong)?;
    if secs == 0 {
        return Err(ui::wrong_use("a duration must be longer than zero"));
    }
    Ok(secs)
}

pub fn span(secs: u64) -> String {
    if secs < 120 {
        format!("{secs} s")
    } else if secs < 2 * 3600 {
        format!("{} min", secs / 60)
    } else if secs < 2 * 86400 {
        format!("{} h", secs / 3600)
    } else {
        format!("{} days", secs / 86400)
    }
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in text.trim_end_matches('=').bytes() {
        let v = ALPHABET.iter().position(|&a| a == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn base64_plain(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let v = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(v >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn wire_type(raw: &[u8]) -> Option<&str> {
    let len = u32::from_be_bytes(raw.get(0..4)?.try_into().ok()?) as usize;
    std::str::from_utf8(raw.get(4..4usize.checked_add(len)?)?).ok()
}

pub fn parse_key(line: &str) -> Result<Key> {
    let mut words = line.split_whitespace();
    let kind = words.next().unwrap_or_default().to_string();
    let blob = words.next().unwrap_or_default().to_string();
    let comment = words.collect::<Vec<_>>().join(" ");
    let fits = base64_decode(&blob)
        .as_deref()
        .and_then(wire_type)
        .is_some_and(|t| t == kind);
    if kind.is_empty() || !fits {
        let shown: String = line.chars().take(40).collect();
        bail!("{shown:?} is not an SSH public key line such as ssh-ed25519 AAAA… name");
    }
    Ok(Key {
        kind,
        blob,
        comment,
    })
}

pub fn key_line(key: &Key) -> String {
    if key.comment.is_empty() {
        format!("{} {}", key.kind, key.blob)
    } else {
        format!("{} {} {}", key.kind, key.blob, key.comment)
    }
}

pub fn fingerprint(key: &Key) -> String {
    let raw = base64_decode(&key.blob).unwrap_or_default();
    format!("SHA256:{}", base64_plain(&Sha256::digest(&raw)))
}

pub fn describe(key: &Key) -> String {
    if key.comment.is_empty() {
        fingerprint(key)
    } else {
        format!("{} {}", key.comment, fingerprint(key))
    }
}

pub fn read_key(ctx: &Ctx, given: &str) -> Result<String> {
    let literal = ["ssh-", "ecdsa-", "sk-"]
        .iter()
        .any(|p| given.starts_with(p));
    let line = if literal {
        given.to_string()
    } else {
        let path = ctx.expand_home(given);
        let bytes = ctx
            .sys
            .read(&path)?
            .with_context(|| format!("{given} does not exist"))?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let first = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .with_context(|| format!("{given} holds no key"))?
            .to_string();
        if first.contains("PRIVATE KEY") {
            bail!("{given} is a private key; give its public half, the .pub file");
        }
        first
    };
    Ok(key_line(&parse_key(&line)?))
}

fn allowed_signers(keys: &[Key]) -> String {
    keys.iter()
        .enumerate()
        .map(|(i, k)| format!("key{i} namespaces=\"{NAMESPACE}\" {} {}\n", k.kind, k.blob))
        .collect()
}

pub fn slot(machine: &str) -> String {
    let mut out = String::new();
    for (i, c) in machine.chars().enumerate() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ') || (c == '.' && i > 0) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

pub fn request_path(machine: &str) -> String {
    format!("{REQUESTS}/{}.json", slot(machine))
}

pub fn signature_path(machine: &str) -> String {
    format!("{}.sig", request_path(machine))
}

pub fn report_path(machine: &str) -> String {
    format!("reports/{}.json", slot(machine))
}

pub fn report_branch(machine: &str) -> String {
    let mut out = format!("{REPORTS}/");
    for b in machine.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn report_signature_path(machine: &str) -> String {
    format!("{}.sig", report_path(machine))
}

pub fn report_key_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote-key").with_extension("")
}

pub fn fleet_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "fleet")
}

fn watch_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote-poll")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Signer {
    pub line: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fleet {
    #[serde(default)]
    pub sent: u64,
    #[serde(default)]
    pub trusted: BTreeMap<String, String>,
    #[serde(default)]
    pub seen: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<Signer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
}

pub fn commit_signing_socket(ctx: &Ctx) -> Option<String> {
    let signer = read_fleet(ctx).ok()?.signer?;
    let agent = signer.agent?;
    let local = local_git_config(ctx)?;
    let blob = signer.line.split_whitespace().nth(1)?;
    local.contains(blob).then_some(agent)
}

fn lexical(path: &std::path::Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn local_git_config(ctx: &Ctx) -> Option<String> {
    let read = |p: &std::path::Path| {
        ctx.sys
            .read(p)
            .ok()
            .flatten()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let mut dir = ctx.repo.clone();
    loop {
        let dot = dir.join(".git");
        if let Some(text) = read(&dot.join("config")) {
            return Some(text);
        }
        if let Some(link) = read(&dot) {
            let gitdir = lexical(&dir.join(link.trim().strip_prefix("gitdir:")?.trim()));
            let common = read(&gitdir.join("commondir"))
                .map(|c| lexical(&gitdir.join(c.trim())))
                .unwrap_or_else(|| gitdir.clone());
            let mut text = read(&common.join("config")).unwrap_or_default();
            text.push_str(&read(&gitdir.join("config.worktree")).unwrap_or_default());
            return Some(text);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn read_fleet(ctx: &Ctx) -> Result<Fleet> {
    let path = fleet_path(ctx);
    match ctx.sys.read(&path)? {
        None => Ok(Fleet::default()),
        Some(b) => serde_json::from_slice(&b).with_context(|| {
            format!(
                "{} is damaged; remove it to start over, and take each Mac's report key again with heimr fleet trust",
                path.display()
            )
        }),
    }
}

pub fn load_fleet(ctx: &Ctx) -> Fleet {
    read_fleet(ctx).unwrap_or_default()
}

pub fn remember_signer(ctx: &Ctx, signer: &Signer) -> Result<()> {
    with_fleet(ctx, |f| {
        f.signer = Some(signer.clone());
        Ok(())
    })
}

pub fn remember_web(ctx: &Ctx, web: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        f.web = Some(web.to_string());
        Ok(())
    })
}

fn with_fleet<T>(ctx: &Ctx, change: impl FnOnce(&mut Fleet) -> Result<T>) -> Result<T> {
    let lock_path = fleet_path(ctx).with_extension("lock");
    let mut lock = None;
    for _ in 0..40 {
        if let Some(l) = ctx.sys.try_lock(&lock_path)? {
            lock = Some(l);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let Some(_lock) = lock else {
        bail!(
            "another heimr fleet command is using {}; try again when it is done",
            fleet_path(ctx).display()
        );
    };
    let mut fleet = read_fleet(ctx)?;
    let before = fleet.clone();
    let out = change(&mut fleet)?;
    if fleet != before {
        write_atomic(ctx, &fleet_path(ctx), &serde_json::to_vec_pretty(&fleet)?)?;
    }
    Ok(out)
}

pub fn report_key_public(ctx: &Ctx) -> PathBuf {
    PathBuf::from(format!("{}.pub", report_key_path(ctx).display()))
}

pub fn report_key(ctx: &Ctx) -> Result<String> {
    let path = report_key_path(ctx);
    let public = report_key_public(ctx);
    if !ctx.sys.exists(&path) {
        agent::make_parent(ctx, &path);
        let shown = path.to_string_lossy().into_owned();
        let comment = format!("heimr report {}", ctx.machine);
        let made = ctx.sys.run(
            "/usr/bin/ssh-keygen",
            &[
                "-q", "-t", "ed25519", "-N", "", "-C", &comment, "-f", &shown,
            ],
        )?;
        need(&made, "ssh-keygen")?;
        agent::keep_out_of_backups(ctx, &path);
    }
    let line = match ctx.sys.read(&public)? {
        Some(line) => line,
        None => {
            let derived = ctx.sys.run(
                "/usr/bin/ssh-keygen",
                &["-y", "-f", &path.to_string_lossy()],
            )?;
            need(&derived, "ssh-keygen -y")?;
            ctx.sys.write(&public, &derived.stdout, Some(0o644))?;
            derived.stdout
        }
    };
    Ok(key_line(&parse_key(String::from_utf8_lossy(&line).trim())?))
}

pub(crate) fn git(ctx: &Ctx, args: &[&str]) -> Result<Output> {
    git_env(ctx, args, &[])
}

pub(crate) fn git_env(ctx: &Ctx, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let mut full: Vec<&str> = vec!["-C", &repo];
    full.extend_from_slice(args);
    let mut with: Vec<(&str, &str)> = vec![("LC_ALL", "C")];
    with.extend_from_slice(env);
    ctx.sys.run_env("git", &full, &with)
}

pub(crate) fn git_net(ctx: &Ctx, args: &[&str]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let mut full: Vec<&str> = vec!["-C", &repo];
    full.extend_from_slice(args);
    ctx.sys
        .run_env_timeout("git", &full, &[("LC_ALL", "C")], NETWORK_SECS)
}

fn git_input(ctx: &Ctx, args: &[&str], input: &[u8]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let mut full: Vec<&str> = vec!["-C", &repo];
    full.extend_from_slice(args);
    ctx.sys.run_input("git", &full, input)
}

pub(crate) fn trimmed(o: &Output) -> String {
    o.stdout_str().trim().to_string()
}

pub(crate) fn git_text(ctx: &Ctx, args: &[&str]) -> Option<String> {
    git(ctx, args).ok().filter(|o| o.ok()).map(|o| trimmed(&o))
}

pub fn accepted_key(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .rev()
        .find_map(|l| l.split_once("Server accepts key: "))
        .map(|(_, rest)| {
            let before = rest.split(" SHA256:").next().unwrap_or(rest);
            before.rsplit_once(' ').map_or(before, |(path, _)| path)
        })
        .filter(|p| !p.is_empty())
        .map(String::from)
}

pub(crate) fn without_debug(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| {
            ![
                "debug",
                "OpenSSH_",
                "Authenticated ",
                "Transferred:",
                "Bytes per",
            ]
            .iter()
            .any(|p| l.starts_with(p))
        })
        .collect();
    first_line(&kept.join("\n"))
}

pub(crate) fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no reason given")
        .to_string()
}

fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

fn need(o: &Output, what: &str) -> Result<()> {
    if o.ok() {
        Ok(())
    } else {
        bail!("{what} failed: {}", first_line(&o.stderr))
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn digest(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p);
    }
    format!("{:x}", h.finalize())
}

fn full_commit(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn remote_name(ctx: &Ctx) -> String {
    let branch =
        git_text(ctx, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    branch
        .and_then(|b| git_text(ctx, &["config", "--get", &format!("branch.{b}.remote")]))
        .filter(|r| !r.is_empty() && r != ".")
        .unwrap_or_else(|| "origin".to_string())
}

fn local_ref(branch: &str) -> String {
    format!("refs/heimr/{branch}")
}

pub fn fetch_branch(ctx: &Ctx, remote: &str, branch: &str) -> Result<Option<String>> {
    fetch_into(ctx, remote, branch, &local_ref(branch))
}

fn fetch_reports(ctx: &Ctx, remote: &str) -> Result<()> {
    let spec = format!("+refs/heads/{REPORTS}/*:{}/*", local_ref(REPORTS));
    let fetched = git_net(
        ctx,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--prune",
            remote,
            &spec,
        ],
    )?;
    if !fetched.ok() {
        bail!(
            "git fetch of the reports from {remote} failed: {}",
            first_line(&fetched.stderr)
        );
    }
    Ok(())
}

fn ref_commit(ctx: &Ctx, local: &str) -> Option<String> {
    let name = format!("{local}^{{commit}}");
    git_text(ctx, &["rev-parse", "--verify", "--quiet", &name]).filter(|c| !c.is_empty())
}

fn fetch_into(ctx: &Ctx, remote: &str, branch: &str, local: &str) -> Result<Option<String>> {
    let spec = format!("+refs/heads/{branch}:{local}");
    let fetched = git_net(
        ctx,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            remote,
            &spec,
        ],
    )?;
    if !fetched.ok() {
        if fetched.stderr.contains("couldn't find remote ref") {
            let _ = git(ctx, &["update-ref", "-d", local]);
            return Ok(None);
        }
        bail!(
            "git fetch of {branch} from {remote} failed: {}",
            first_line(&fetched.stderr)
        );
    }
    Ok(ref_commit(ctx, local))
}

pub(crate) fn read_blob(ctx: &Ctx, commit: &str, path: &str) -> Result<Option<Vec<u8>>> {
    let spec = format!("{commit}:{path}");
    let size = git(ctx, &["cat-file", "-s", &spec])?;
    if !size.ok() {
        return Ok(None);
    }
    let bytes: u64 = trimmed(&size).parse().unwrap_or(u64::MAX);
    if bytes > MAX_BLOB {
        bail!("{path} is {bytes} bytes, more than heimr reads from a request or a report");
    }
    let shown = git(ctx, &["cat-file", "blob", &spec])?;
    Ok(shown.ok().then_some(shown.stdout))
}

fn build(
    ctx: &Ctx,
    old: Option<&str>,
    files: &[(String, Vec<u8>)],
    gone: &[String],
    message: &str,
) -> Result<Option<String>> {
    let index = ctx
        .sys
        .temp_dir()
        .join(format!("heimr-index-{}-{}", std::process::id(), nanos()));
    let index_text = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_text.as_str())];
    let built = (|| -> Result<Option<String>> {
        let read = match old {
            Some(c) => git_env(ctx, &["read-tree", c], &env)?,
            None => git_env(ctx, &["read-tree", "--empty"], &env)?,
        };
        need(&read, "git read-tree")?;
        for (path, bytes) in files {
            let blob = git_input(ctx, &["hash-object", "-w", "--stdin"], bytes)?;
            need(&blob, "git hash-object")?;
            let info = format!("100644,{},{path}", trimmed(&blob));
            let added = git_env(ctx, &["update-index", "--add", "--cacheinfo", &info], &env)?;
            need(&added, "git update-index")?;
        }
        for path in gone {
            let removed = git_env(ctx, &["update-index", "--force-remove", "--", path], &env)?;
            need(&removed, "git update-index")?;
        }
        let tree = git_env(ctx, &["write-tree"], &env)?;
        need(&tree, "git write-tree")?;
        let tree = trimmed(&tree);
        if let Some(c) = old {
            let before = git(ctx, &["rev-parse", &format!("{c}^{{tree}}")])?;
            if before.ok() && trimmed(&before) == tree {
                return Ok(None);
            }
        }
        let ident = [
            ("GIT_AUTHOR_NAME", "heimr"),
            ("GIT_AUTHOR_EMAIL", "heimr@localhost"),
            ("GIT_COMMITTER_NAME", "heimr"),
            ("GIT_COMMITTER_EMAIL", "heimr@localhost"),
        ];
        let commit = git_env(
            ctx,
            &["commit-tree", &tree, "--no-gpg-sign", "-m", message],
            &ident,
        )?;
        need(&commit, "git commit-tree")?;
        Ok(Some(trimmed(&commit)))
    })();
    let _ = ctx.sys.remove(&index);
    built
}

pub fn put_files(
    ctx: &Ctx,
    remote: &str,
    branch: &str,
    files: &[(String, Vec<u8>)],
    message: &str,
) -> Result<()> {
    let change = Change {
        files,
        gone: &[],
        message,
    };
    change_files(ctx, remote, branch, &change)
}

struct Change<'a> {
    files: &'a [(String, Vec<u8>)],
    gone: &'a [String],
    message: &'a str,
}

fn change_files(ctx: &Ctx, remote: &str, branch: &str, change: &Change) -> Result<()> {
    let Change {
        files,
        gone,
        message,
    } = *change;
    let mut last = String::new();
    for _ in 0..4 {
        let old = fetch_branch(ctx, remote, branch)?;
        if old.is_none() && files.is_empty() {
            return Ok(());
        }
        let Some(commit) = build(ctx, old.as_deref(), files, gone, message)? else {
            return Ok(());
        };
        let lease = format!(
            "--force-with-lease=refs/heads/{branch}:{}",
            old.as_deref().unwrap_or("")
        );
        let target = format!("{commit}:refs/heads/{branch}");
        let pushed = git_net(ctx, &["push", "--quiet", &lease, remote, &target])?;
        if pushed.ok() {
            let _ = git(ctx, &["update-ref", &local_ref(branch), &commit]);
            return Ok(());
        }
        last = first_line(&pushed.stderr);
        if pushed.stderr.contains("stale info") {
            continue;
        }
        if ["non-fast-forward", "fetch first", "denying", "protected"]
            .iter()
            .any(|w| pushed.stderr.contains(w))
        {
            bail!("{remote} does not let heimr replace the branch {branch}; allow force pushes for the branch {REQUESTS} and the branches under {REPORTS}/: {last}");
        }
        bail!("git push of {branch} to {remote} failed: {last}");
    }
    bail!("{branch} on {remote} kept changing while heimr wrote to it: {last}")
}

pub fn take_back(ctx: &Ctx) {
    let mut memo = load_memo(ctx);
    if memo.published.is_none() {
        return;
    }
    let spinner = ui::Spinner::start("Taking this Mac's report out of the repository");
    withdraw(ctx, &mut memo);
    spinner.stop();
    if let Err(e) = save_memo(ctx, &memo) {
        ui::warn(&format!("{e:#}"));
    }
}

fn withdraw(ctx: &Ctx, memo: &mut Memo) {
    let remote = remote_name(ctx);
    let gone = [
        report_path(&ctx.machine),
        report_signature_path(&ctx.machine),
    ];
    let change = Change {
        files: &[],
        gone: &gone,
        message: &format!("heimr: {} stopped reporting", ctx.machine),
    };
    match change_files(ctx, &remote, &report_branch(&ctx.machine), &change) {
        Ok(()) => {
            memo.published = None;
            memo.published_at = 0;
            memo.publish_error = None;
        }
        Err(e) => {
            ui::warn(&format!(
                "the last report stays in the repository for now: {e:#}"
            ));
            memo.publish_error = Some(format!("{e:#}"));
        }
    }
}

fn verify(ctx: &Ctx, grant: &Grant, payload: &[u8], signature: &[u8]) -> Result<Option<String>> {
    let keys: Vec<Key> = grant
        .keys
        .iter()
        .map(|k| parse_key(k))
        .collect::<Result<_>>()?;
    let signers = ctx
        .sys
        .temp_file("signers", allowed_signers(&keys).as_bytes(), 0o600)?;
    let sig = match ctx.sys.temp_file("request.sig", signature, 0o600) {
        Ok(p) => p,
        Err(e) => {
            let _ = ctx.sys.remove(&signers);
            return Err(e);
        }
    };
    let found = find_signer(ctx, &keys, &sig, &signers, payload);
    let _ = ctx.sys.remove(&signers);
    let _ = ctx.sys.remove(&sig);
    found
}

fn find_signer(
    ctx: &Ctx,
    keys: &[Key],
    sig: &Path,
    signers: &Path,
    payload: &[u8],
) -> Result<Option<String>> {
    let signers_text = signers.to_string_lossy().into_owned();
    let sig_text = sig.to_string_lossy().into_owned();
    let named = ctx.sys.run(
        "/usr/bin/ssh-keygen",
        &[
            "-Y",
            "find-principals",
            "-s",
            &sig_text,
            "-f",
            &signers_text,
        ],
    )?;
    if !named.ok() {
        return Ok(None);
    }
    for principal in named
        .stdout_str()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let checked = ctx.sys.run_input(
            "/usr/bin/ssh-keygen",
            &[
                "-Y",
                "verify",
                "-f",
                &signers_text,
                "-I",
                principal,
                "-n",
                NAMESPACE,
                "-s",
                &sig_text,
            ],
            payload,
        )?;
        if checked.ok() {
            let index = principal
                .strip_prefix("key")
                .and_then(|i| i.parse::<usize>().ok());
            return Ok(Some(
                index
                    .and_then(|i| keys.get(i))
                    .map(describe)
                    .unwrap_or_else(|| principal.to_string()),
            ));
        }
    }
    Ok(None)
}

pub fn pick_up(ctx: &Ctx, grant: &Grant, mode: Mode, memo: &mut Memo) -> Result<Option<Incoming>> {
    let Some((payload, signature)) = fetch_request(ctx, memo)? else {
        return Ok(None);
    };
    let sent = digest(&[&payload]);
    if memo.handled.as_deref() == Some(sent.as_str()) {
        return Ok(None);
    }
    let checked = if signature.is_empty() {
        None
    } else {
        verify(ctx, grant, &payload, &signature)?
    };
    memo.handled = Some(sent.clone());
    if signature.is_empty() {
        return Ok(Some(early_refusal(
            &payload,
            "",
            "it carries no signature".into(),
            sent,
        )));
    }
    let Some(signer) = checked else {
        return Ok(Some(early_refusal(
            &payload,
            "",
            "it is not signed by a key this Mac allows".into(),
            sent,
        )));
    };
    let req = match parse_request(&payload) {
        Ok(r) => r,
        Err(reason) => return Ok(Some(early_refusal(&payload, &signer, reason, sent))),
    };
    Ok(take_request(ctx, memo, (grant, mode), (req, signer, sent)))
}

fn take_request(
    ctx: &Ctx,
    memo: &mut Memo,
    (grant, mode): (&Grant, Mode),
    (req, signer, sent): (Request, String, String),
) -> Option<Incoming> {
    let now = agent::now();
    if req.seq > now.saturating_add(SKEW).saturating_mul(1000) {
        return Some(refusal(
            req,
            signer,
            "its number lies in the future; check the clocks of both Macs".into(),
            sent,
        ));
    }
    if let Some(why) = came_late(ctx, memo, &req, &signer) {
        return Some(refusal(req, signer, why, sent));
    }
    memo.seq = req.seq;
    if grant.granted > 0 && req.issued.saturating_add(SKEW) < grant.granted {
        return Some(refusal(
            req,
            signer,
            "it was signed before this Mac allowed remote requests".into(),
            sent,
        ));
    }
    Some(match request_reason(ctx, &req, mode, now) {
        Some(reason) => refusal(req, signer, reason, sent),
        None => Incoming::Accepted {
            req,
            signer,
            digest: sent,
        },
    })
}

fn refusal(req: Request, signer: String, reason: String, digest: String) -> Incoming {
    Incoming::Refused {
        seq: req.seq,
        command: req.command,
        signer,
        reason,
        digest,
    }
}

fn came_late(ctx: &Ctx, memo: &Memo, req: &Request, signer: &str) -> Option<String> {
    if req.seq > memo.seq {
        return None;
    }
    log(
        ctx,
        &format!(
            "refused request {} ({}) from {signer}: request {} came first",
            req.seq, req.command, memo.seq
        ),
    );
    Some(format!(
        "its number is not higher than that of the last request this Mac took ({}); either the request was sent again, or the clock on the Mac that sent it ({}) is behind",
        memo.seq,
        if req.by.is_empty() { "unknown" } else { req.by.as_str() }
    ))
}

fn fetch_request(ctx: &Ctx, memo: &mut Memo) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    let remote = remote_name(ctx);
    let commit = fetch_branch(ctx, &remote, REQUESTS)?;
    memo.requests = commit.clone();
    let Some(commit) = commit else {
        return Ok(None);
    };
    let Some(payload) = read_blob(ctx, &commit, &request_path(&ctx.machine))? else {
        return Ok(None);
    };
    let signature = read_blob(ctx, &commit, &signature_path(&ctx.machine))?.unwrap_or_default();
    Ok(Some((payload, signature)))
}

fn early_refusal(payload: &[u8], signer: &str, reason: String, digest: String) -> Incoming {
    let claimed = serde_json::from_slice::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v["seq"].as_u64())
        .unwrap_or(0);
    Incoming::Refused {
        seq: claimed,
        command: String::new(),
        signer: signer.to_string(),
        reason,
        digest,
    }
}

fn parse_request(payload: &[u8]) -> Result<Request, String> {
    let loose: serde_json::Value = serde_json::from_slice(payload).unwrap_or_default();
    let format = loose["heimr"].as_u64().unwrap_or(0);
    if format != FORMAT as u64 {
        return Err(format!("it is written in request format {format}, and this heimr reads format {FORMAT}; update heimr here"));
    }
    serde_json::from_slice(payload).map_err(|e| format!("it does not parse: {e}"))
}

fn request_reason(ctx: &Ctx, req: &Request, mode: Mode, now: u64) -> Option<String> {
    if !req.machines.contains(&ctx.machine) {
        return Some(format!("it is meant for {}", req.machines.join(", ")));
    }
    if req.issued > now + SKEW {
        return Some("it was issued in the future; check the clocks of both Macs".into());
    }
    if req.expires <= now {
        return Some(format!("it expired {} ago", span(now - req.expires)));
    }
    if req.expires.saturating_sub(req.issued) > MAX_LIFETIME {
        return Some(format!("it is valid for more than {}", span(MAX_LIFETIME)));
    }
    command_reason(req, mode)
}

fn command_reason(req: &Request, mode: Mode) -> Option<String> {
    let Some(needed) = Mode::needed(&req.command) else {
        return Some(format!("{:?} is not a request heimr knows", req.command));
    };
    if needed > mode {
        return Some(format!(
            "this Mac allows mode {}, and {} needs {}",
            mode.name(),
            req.command,
            needed.name()
        ));
    }
    if let Some(at) = req.at.as_deref().filter(|a| !full_commit(a)) {
        return Some(format!("{at:?} is not a full commit id"));
    }
    if lasting(&req.command) && req.at.is_none() {
        return Some(format!(
            "it names no commit, and {} runs only at the commit the plan showed",
            req.command
        ));
    }
    req.areas
        .iter()
        .find(|a| !AreaKind::parse(a).is_some_and(|k| mode_areas(Mode::Manage).contains(&k)))
        .map(|a| format!("{a:?} is not an area heimr applies remotely"))
}

fn refuse(a: &mut Answer, reason: String) {
    a.outcome = "refused".into();
    a.reason = Some(reason);
}

#[derive(Clone, Copy)]
pub struct Terms<'a> {
    pub mode: Mode,
    pub grant: &'a Grant,
    pub ground: &'a Ground<'a>,
}

impl<'a> Terms<'a> {
    pub fn new(mode: Mode, grant: &'a Grant, ground: &'a Ground<'a>) -> Self {
        Terms {
            mode,
            grant,
            ground,
        }
    }
}

pub fn answer(ctx: &Ctx, state: &mut State, incoming: Incoming, terms: Terms) -> Answer {
    let (req, signer, sent) = match incoming {
        Incoming::Refused {
            seq,
            command,
            signer,
            reason,
            digest,
        } => {
            return Answer {
                seq,
                command,
                by: signer,
                outcome: "refused".into(),
                reason: Some(reason),
                digest: Some(digest),
                ..Default::default()
            }
        }
        Incoming::Accepted {
            req,
            signer,
            digest,
        } => (req, signer, digest),
    };
    let mut a = Answer {
        seq: req.seq,
        command: req.command.clone(),
        by: signer,
        outcome: "done".into(),
        at: req.at.clone(),
        digest: Some(sent),
        ..Default::default()
    };
    let ran = match req.command.as_str() {
        "plan" => plan_answer(ctx, state, &mut a),
        "doctor" => doctor_answer(ctx, &mut a),
        "apply" => apply_answer(ctx, state, &req, terms, &mut a),
        _ => upgrade_answer(ctx, state, &req, terms, &mut a),
    };
    if let Err(e) = ran {
        a.outcome = "failed".into();
        a.reason = Some(format!("{e:#}"));
    }
    a
}

fn ready(ctx: &Ctx, req: &Request, ground: &Ground, needs_signed: bool) -> Result<Option<String>> {
    if !ground.may_apply {
        return Ok(Some(
            "this agent run only plans and reports (agent run --no-apply)".into(),
        ));
    }
    if !ground.trusted {
        return Ok(Some(
            "the repository here did not pass the agent's checks; its report says why".into(),
        ));
    }
    if needs_signed && !ground.signed {
        return Ok(Some(format!(
            "{} from another Mac runs here only at commits signed by a key this Mac allows; heimr remote setup --mode manage names those keys",
            req.command
        )));
    }
    let at = req.at.as_deref().unwrap_or_default();
    match git_text(ctx, &["rev-parse", "HEAD"]) {
        Some(h) if h == at => {}
        Some(h) => {
            return Ok(Some(format!(
                "this Mac is at {}, and the request is for {}; ask again after looking at the plan",
                short(&h),
                short(at)
            )))
        }
        None => {
            return Ok(Some(
                "this Mac cannot read the commit of its repository".into(),
            ))
        }
    }
    if !ground.uncommitted.is_empty() {
        return Ok(Some(format!(
            "the repository here has uncommitted changes: {}",
            agent::listing(ground.uncommitted)
        )));
    }
    let problems = commands::problems(ctx)?;
    if let Some(first) = problems.first() {
        return Ok(Some(format!(
            "check finds {} here: {first}",
            n(problems.len(), "problem", "problems")
        )));
    }
    Ok(None)
}

fn plan_answer(ctx: &Ctx, state: &mut State, a: &mut Answer) -> Result<()> {
    a.at = git_text(ctx, &["rev-parse", "HEAD"]);
    let rows = commands::collect(ctx, state, None, None)?;
    commands::remember_in_sync(&rows, state);
    let count = |s: Status| rows.iter().filter(|r| r.status == s).count();
    a.lines.push(format!(
        "{} to apply, {} new, {} in conflict, {} to capture",
        count(Status::Apply),
        count(Status::New),
        count(Status::Conflict),
        count(Status::Capture)
    ));
    a.left = rows
        .iter()
        .filter_map(|r| {
            let word = match r.status {
                Status::Apply => "apply",
                Status::New => "new",
                Status::Conflict => "conflict",
                _ => return None,
            };
            Some(format!("{word}: {}", r.entry.label))
        })
        .collect();
    Ok(())
}

fn doctor_answer(ctx: &Ctx, a: &mut Answer) -> Result<()> {
    let findings = crate::doctor::checks(ctx)?;
    for f in &findings {
        match f.level {
            Level::Problem => a.left.push(format!("problem: {}", f.text)),
            Level::Note => a.lines.push(format!("note: {}", f.text)),
            Level::Ok => {}
        }
    }
    a.lines.insert(
        0,
        format!("{} found", n(a.left.len(), "problem", "problems")),
    );
    Ok(())
}

fn apply_answer(
    ctx: &Ctx,
    state: &mut State,
    req: &Request,
    terms: Terms,
    a: &mut Answer,
) -> Result<()> {
    let Terms {
        mode,
        grant,
        ground,
    } = terms;
    if let Some(why) = ready(ctx, req, ground, false)? {
        refuse(a, why);
        return Ok(());
    }
    let scope = Scope::new(mode, grant, req, ground);
    let rows = commands::collect(ctx, state, None, None)?;
    commands::remember_in_sync(&rows, state);
    let sel = scope.applicable(ctx, &rows, req, a);
    if sel.is_empty() {
        a.lines.push("nothing to apply".into());
        return Ok(());
    }
    if sel.iter().any(|r| r.entry.area() == AreaKind::Packages) {
        let _ = ctx.sys.run(crate::runner::SUDO, &["-k"]);
    }
    let applied = commands::apply_selected(ctx, state, &sel, false)?;
    a.applied = sel
        .iter()
        .filter(|r| applied.keys.contains(&r.entry.key()))
        .map(|r| r.entry.label.clone())
        .collect();
    a.lines.extend(applied.notes);
    let missing = sel.len().saturating_sub(a.applied.len());
    if !applied.failed.is_empty() || missing > 0 {
        a.outcome = "failed".into();
        a.lines.extend(applied.failed);
        a.reason = Some(format!(
            "{} could not be applied",
            n(missing.max(1), "entry", "entries")
        ));
    }
    Ok(())
}

struct Scope<'a> {
    granted: Vec<AreaKind>,
    allowed: Vec<AreaKind>,
    mode: Mode,
    policy: &'a Policy,
}

impl<'a> Scope<'a> {
    fn new(mode: Mode, grant: &Grant, req: &Request, ground: &Ground<'a>) -> Self {
        let wanted = |m: Mode| -> Vec<AreaKind> {
            mode_areas(m)
                .into_iter()
                .filter(|x| grant.areas.is_empty() || grant.areas.iter().any(|g| g == x.name()))
                .filter(|x| req.areas.is_empty() || req.areas.iter().any(|r| r == x.name()))
                .collect()
        };
        let granted = wanted(mode);
        let mode = if mode == Mode::Manage && !ground.signed {
            Mode::Settings
        } else {
            mode
        };
        Scope {
            granted,
            allowed: wanted(mode),
            mode,
            policy: ground.policy,
        }
    }

    fn applicable<'r>(
        &self,
        ctx: &Ctx,
        rows: &'r [Row],
        req: &Request,
        a: &mut Answer,
    ) -> Vec<&'r Row> {
        let mut sel: Vec<&Row> = Vec::new();
        for r in rows {
            let label = &r.entry.label;
            match r.status {
                Status::Apply => {}
                Status::New if req.new => {}
                Status::New => {
                    a.left
                        .push(format!("new, fleet apply --new takes it: {label}"));
                    continue;
                }
                Status::Conflict => {
                    a.left.push(format!("changed on this Mac too: {label}"));
                    continue;
                }
                Status::Unreadable => {
                    a.left.push(format!("not readable on this Mac: {label}"));
                    continue;
                }
                Status::InSync | Status::Capture | Status::Unmanaged => continue,
            }
            let area = r.entry.area();
            if !self.allowed.contains(&area) && self.granted.contains(&area) {
                a.left.push(format!(
                    "needs a commit signed by a key this Mac allows: {label}"
                ));
            } else if !self.allowed.contains(&area) {
                a.left.push(format!("{area} is not allowed here: {label}"));
            } else if self.mode < Mode::Manage && agent::is_held(ctx, self.policy, &r.entry) {
                a.left
                    .push(format!("held for a person at this Mac: {label}"));
            } else if agent::waits_for_session(ctx, &r.entry) {
                a.left
                    .push(format!("waits for a login at the screen: {label}"));
            } else if r.entry.needs_root {
                a.left.push(format!("needs administrator rights: {label}"));
            } else {
                sel.push(r);
            }
        }
        sel
    }
}

fn upgrade_answer(
    ctx: &Ctx,
    state: &mut State,
    req: &Request,
    terms: Terms,
    a: &mut Answer,
) -> Result<()> {
    let Terms { grant, ground, .. } = terms;
    if !grant.areas.is_empty() && !grant.areas.iter().any(|x| x == "packages") {
        refuse(
            a,
            format!(
                "this Mac allows apply only for {}, and upgrade changes packages",
                grant.areas.join(", ")
            ),
        );
        return Ok(());
    }
    if let Some(why) = ready(ctx, req, ground, true)? {
        refuse(a, why);
        return Ok(());
    }
    let _ = ctx.sys.run(crate::runner::SUDO, &["-k"]);
    let before = commands::version_survey(ctx, state)?;
    let done = commands::upgrade_report(
        ctx,
        state,
        &[],
        &[],
        commands::UpgradeOptions::default()
            .yes(true)
            .no_quit(req.no_quit),
    )?;
    let after = commands::version_survey(ctx, state)?;
    upgrade_results(&before, &after, &done, a);
    Ok(())
}

fn upgrade_results(
    before: &commands::Survey,
    after: &commands::Survey,
    done: &commands::Upgraded,
    a: &mut Answer,
) {
    a.applied = after
        .installed
        .iter()
        .filter(|(name, v)| before.installed.get(*name).is_some_and(|old| old != *v))
        .map(|(name, v)| format!("{name} {v}"))
        .collect();
    a.left = after
        .behind
        .iter()
        .map(|x| format!("still behind: {x}"))
        .collect();
    a.left
        .extend(after.unchecked.iter().map(|x| format!("not checked: {x}")));
    if let Some(why) = &done.heimr {
        a.lines.push(format!("heimr itself was not updated: {why}"));
    }
    a.lines.extend(done.waiting.iter().cloned());
    if done.password > 0 {
        a.lines.push(format!(
            "{} {} administrator rights, so {} for heimr upgrade by a person at that Mac",
            n(done.password, "package", "packages"),
            if done.password == 1 { "needs" } else { "need" },
            if done.password == 1 {
                "it waits"
            } else {
                "they wait"
            }
        ));
    }
    match done.code {
        0 | 2 => {}
        code => {
            a.outcome = "failed".into();
            a.lines.push(format!(
                "heimr upgrade ended with exit {code}; the log on that Mac has the details"
            ));
        }
    }
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub fn summary(a: &Answer) -> String {
    let by = if a.by.is_empty() {
        "an unknown key"
    } else {
        a.by.as_str()
    };
    let command = if a.command.is_empty() {
        "of unknown kind"
    } else {
        a.command.as_str()
    };
    let mut text = format!("request {} {command} from {by}: {}", a.seq, a.outcome);
    if let Some(r) = &a.reason {
        text.push_str(&format!(", {r}"));
    }
    if !a.applied.is_empty() {
        text.push_str(&format!(", {} applied", a.applied.len()));
    }
    clean(&text)
}

fn log(ctx: &Ctx, text: &str) {
    let path = log_path(ctx);
    let mut bytes = ctx.sys.read(&path).ok().flatten().unwrap_or_default();
    bytes.extend_from_slice(format!("{} {}\n", ui::iso_now(), clean(text)).as_bytes());
    let _ = ctx
        .sys
        .write(&path, &agent::tail_lines(&bytes, LOG_LINES), Some(0o600));
}

fn shorten(list: &mut Vec<String>) {
    if list.len() > MAX_LIST {
        let more = list.len() - MAX_LIST;
        list.truncate(MAX_LIST);
        list.push(format!("and {more} more"));
    }
}

pub fn publish(ctx: &Ctx, report: &Report, memo: &mut Memo) {
    let mut report = report.clone();
    report.key = match report_key(ctx) {
        Ok(k) => Some(k),
        Err(e) => return publish_failed(memo, "the report could not be signed", &e),
    };
    shorten(&mut report.waiting);
    shorten(&mut report.notes);
    if let Some(a) = report.answer.as_mut() {
        shorten(&mut a.applied);
        shorten(&mut a.left);
        shorten(&mut a.lines);
    }
    let mut substance = report.clone();
    substance.at = 0;
    let seen = digest(&[&serde_json::to_vec(&substance).unwrap_or_default()]);
    let now = agent::now();
    if memo.published.as_deref() == Some(seen.as_str())
        && now.saturating_sub(memo.published_at) < HEARTBEAT
    {
        return;
    }
    let mut body =
        agent::without_credentials(&serde_json::to_string_pretty(&report).unwrap_or_default())
            .into_bytes();
    body.push(b'\n');
    let signature = match sign_report(ctx, &body) {
        Ok(s) => s,
        Err(e) => return publish_failed(memo, "the report could not be signed", &e),
    };
    let remote = remote_name(ctx);
    match put_files(
        ctx,
        &remote,
        &report_branch(&ctx.machine),
        &[
            (report_path(&ctx.machine), body),
            (report_signature_path(&ctx.machine), signature),
        ],
        &format!("heimr: report from {}", ctx.machine),
    ) {
        Ok(()) => {
            memo.published = Some(seen);
            memo.published_at = now;
            memo.publish_error = None;
        }
        Err(e) => publish_failed(memo, "the report did not reach the repository", &e),
    }
}

fn publish_failed(memo: &mut Memo, what: &str, e: &anyhow::Error) {
    ui::warn(&format!("{what}: {e:#}"));
    memo.publish_error = Some(format!("{e:#}"));
}

fn sign_report(ctx: &Ctx, body: &[u8]) -> Result<Vec<u8>> {
    let key_file = report_key_path(ctx).to_string_lossy().into_owned();
    ctx.sys
        .run_input(
            "/usr/bin/ssh-keygen",
            &["-Y", "sign", "-n", REPORT_NAMESPACE, "-f", &key_file],
            body,
        )
        .and_then(|o| {
            if o.ok() && !o.stdout.is_empty() {
                Ok(o.stdout)
            } else {
                Err(anyhow!(
                    "ssh-keygen could not sign: {}",
                    first_line(&o.stderr)
                ))
            }
        })
}

pub struct Run {
    pub grant: Option<Grant>,
    pub mode: Mode,
    pub memo: Memo,
    pub fresh: Option<Answer>,
}

impl Run {
    pub fn load(ctx: &Ctx, notes: &mut Vec<String>) -> Run {
        let grant = match load_grant(ctx) {
            Ok(g) => g,
            Err(e) => {
                notes.push(format!(
                    "{e:#}; requests from other Macs wait until heimr remote setup or heimr remote off runs here"
                ));
                None
            }
        };
        let mode = effective(ctx, grant.as_ref());
        let memo = match read_memo(ctx) {
            Ok(m) if grant.is_some() && !ctx.sys.exists(&memo_path(ctx)) => {
                notes.push("the remote state is missing; heimr starts it again and counts every older request as taken".into());
                log(
                    ctx,
                    "the remote state was missing and has been started again",
                );
                Memo { seq: now_ms(), ..m }
            }
            Ok(m) => m,
            Err(e) => {
                notes.push(format!(
                    "{e:#}; heimr resets it and counts every older request as taken"
                ));
                log(ctx, "the remote state was damaged and has been reset");
                Memo {
                    seq: now_ms(),
                    ..Default::default()
                }
            }
        };
        Run {
            grant,
            mode,
            memo,
            fresh: None,
        }
    }

    pub fn settle(&mut self, ctx: &Ctx) {
        self.mode = effective(ctx, self.grant.as_ref());
    }

    fn reread(&mut self, ctx: &Ctx) {
        self.grant = load_grant(ctx).ok().flatten();
        self.mode = self.mode.min(granted(self.grant.as_ref()));
    }

    pub fn handle(&mut self, ctx: &Ctx, state: &mut State, ground: &Ground) -> Result<bool> {
        self.reread(ctx);
        let Some(grant) = self.grant.clone() else {
            return Ok(false);
        };
        if self.mode == Mode::Off {
            return Ok(false);
        }
        let picked = pick_up(ctx, &grant, self.mode, &mut self.memo);
        if let Ok(Some(Incoming::Accepted {
            req,
            signer,
            digest,
        })) = &picked
        {
            self.memo.last = Some(interrupted(req, signer, digest));
        }
        save_memo(ctx, &self.memo)?;
        let Some(incoming) = picked? else {
            return Ok(false);
        };
        let answer = answer(ctx, state, incoming, Terms::new(self.mode, &grant, ground));
        self.record(ctx, answer);
        save_memo(ctx, &self.memo)?;
        Ok(true)
    }

    pub fn refuse_waiting(&mut self, ctx: &Ctx, why: &str) -> Result<()> {
        self.reread(ctx);
        let Some(grant) = self.grant.clone() else {
            return Ok(());
        };
        if self.mode == Mode::Off {
            return Ok(());
        }
        let picked = pick_up(ctx, &grant, self.mode, &mut self.memo);
        save_memo(ctx, &self.memo)?;
        let Some(incoming) = picked? else {
            return Ok(());
        };
        let answer = match incoming {
            Incoming::Accepted {
                req,
                signer,
                digest,
            } => Answer {
                seq: req.seq,
                command: req.command,
                by: signer,
                outcome: "refused".into(),
                reason: Some(why.to_string()),
                at: req.at,
                digest: Some(digest),
                ..Default::default()
            },
            Incoming::Refused {
                seq,
                command,
                signer,
                reason,
                digest,
            } => Answer {
                seq,
                command,
                by: signer,
                outcome: "refused".into(),
                reason: Some(reason),
                digest: Some(digest),
                ..Default::default()
            },
        };
        self.record(ctx, answer);
        Ok(())
    }

    fn record(&mut self, ctx: &Ctx, answer: Answer) {
        log(ctx, &summary(&answer));
        self.memo.last = Some(answer.clone());
        self.fresh = Some(answer);
    }

    pub fn shown(&self) -> Option<Answer> {
        self.fresh.clone().or_else(|| self.memo.last.clone())
    }

    pub fn mode_name(&self) -> Option<String> {
        self.grant.as_ref().map(|_| self.mode.name().to_string())
    }

    pub fn finish(&mut self, ctx: &Ctx, report: &Report) {
        let had = self.grant.is_some();
        self.reread(ctx);
        if self.mode >= Mode::Read {
            publish(ctx, report, &mut self.memo);
        } else if self.memo.published.is_some() {
            withdraw(ctx, &mut self.memo);
        } else if !had {
            return;
        }
        if let Err(e) = save_memo(ctx, &self.memo) {
            ui::warn(&format!("{e:#}"));
        }
    }
}

fn interrupted(req: &Request, signer: &str, digest: &str) -> Answer {
    Answer {
        seq: req.seq,
        command: req.command.clone(),
        by: signer.to_string(),
        outcome: "interrupted".into(),
        reason: Some(
            "the run that took the request ended before it answered; heimr agent status on that Mac shows its last run, and the log shows what it did".into(),
        ),
        at: req.at.clone(),
        digest: Some(digest.to_string()),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Watch {
    #[serde(default)]
    tip: Option<String>,
    #[serde(default)]
    kicked: bool,
    #[serde(default)]
    at: u64,
}

fn signed_request_waits(ctx: &Ctx, grant: &Grant, memo: &Memo) -> Result<bool> {
    let remote = remote_name(ctx);
    let Some(commit) = fetch_into(ctx, &remote, REQUESTS, "refs/heimr/poll")? else {
        return Ok(false);
    };
    let Some(payload) = read_blob(ctx, &commit, &request_path(&ctx.machine))? else {
        return Ok(false);
    };
    let signature = read_blob(ctx, &commit, &signature_path(&ctx.machine))?.unwrap_or_default();
    if signature.is_empty() || memo.handled.as_deref() == Some(digest(&[&payload]).as_str()) {
        return Ok(false);
    }
    if verify(ctx, grant, &payload, &signature)?.is_none() {
        return Ok(false);
    }
    let Ok(req) = serde_json::from_slice::<Request>(&payload) else {
        return Ok(false);
    };
    let now = agent::now();
    Ok(req.heimr == FORMAT
        && req.machines.contains(&ctx.machine)
        && req.seq > memo.seq
        && req.seq <= now.saturating_add(SKEW).saturating_mul(1000)
        && req.issued <= now.saturating_add(SKEW)
        && req.expires > now)
}

pub fn request_due(ctx: &Ctx) -> Result<bool> {
    let grant = load_grant(ctx)?;
    let Some(grant) = grant.filter(|g| effective(ctx, Some(g)) != Mode::Off) else {
        return Ok(false);
    };
    let remote = remote_name(ctx);
    let listed = git_net(
        ctx,
        &["ls-remote", &remote, &format!("refs/heads/{REQUESTS}")],
    )?;
    if !listed.ok() {
        bail!(
            "git ls-remote {remote} failed: {}",
            first_line(&listed.stderr)
        );
    }
    let Some(tip) = listed
        .stdout_str()
        .split_whitespace()
        .next()
        .map(String::from)
    else {
        return Ok(false);
    };
    let memo = load_memo(ctx);
    if memo.requests.as_deref() == Some(tip.as_str()) {
        return Ok(false);
    }
    worth_a_run(ctx, &grant, &memo, tip)
}

pub fn poll(ctx: &Ctx) -> Result<i32> {
    agent::trim_stream(ctx, "poll.out")?;
    agent::trim_stream(ctx, "poll.err")?;
    match request_due(ctx) {
        Ok(true) => {}
        Ok(false) => return Ok(0),
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            return Ok(1);
        }
    }
    let uid = agent::uid(ctx)?;
    let kicked = ctx.sys.run(
        "launchctl",
        &["kickstart", &format!("gui/{uid}/{}", agent::LABEL)],
    )?;
    if !kicked.ok() {
        ui::warn(&format!(
            "launchctl could not start the agent: {}",
            first_line(&kicked.stderr)
        ));
        return Ok(1);
    }
    Ok(0)
}

fn worth_a_run(ctx: &Ctx, grant: &Grant, memo: &Memo, tip: String) -> Result<bool> {
    let now = agent::now();
    let watch: Watch = ctx
        .sys
        .read(&watch_path(ctx))
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if watch.tip.as_deref() == Some(tip.as_str())
        && (!watch.kicked || now.saturating_sub(watch.at) < 120)
    {
        return Ok(false);
    }
    let worth = signed_request_waits(ctx, grant, memo)?;
    let seen = Watch {
        tip: Some(tip),
        kicked: worth,
        at: now,
    };
    ctx.sys.write(
        &watch_path(ctx),
        &serde_json::to_vec_pretty(&seen)?,
        Some(0o600),
    )?;
    Ok(worth)
}

pub fn sync_poll(ctx: &Ctx, binary: &str) -> Result<()> {
    match load_grant(ctx)? {
        Some(g) if g.poll > 0 => install_poll(ctx, g.poll, binary),
        _ => {
            remove_poll(ctx);
            Ok(())
        }
    }
}

fn install_poll(ctx: &Ctx, secs: u64, binary: &str) -> Result<()> {
    let dir = agent::log_dir(ctx);
    let machine = if ctx.machine_explicit {
        format!(
            "<string>--machine</string><string>{}</string>",
            agent::xml(&ctx.machine)
        )
    } else {
        String::new()
    };
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{POLL_LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{bin}</string><string>--repo</string><string>{repo}</string>{machine}<string>--state</string><string>{state}</string><string>agent</string><string>poll</string></array>
  <key>StartInterval</key><integer>{secs}</integer>
  <key>StandardOutPath</key><string>{out}</string>
  <key>StandardErrorPath</key><string>{err}</string>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>{git}</dict>
</dict>
</plist>
"#,
        git = agent::git_env_entry(ctx, &agent::load_policy(ctx).unwrap_or_default()),
        bin = agent::xml(binary),
        repo = agent::xml(&ctx.repo.to_string_lossy()),
        state = agent::xml(&ctx.state_path.to_string_lossy()),
        out = agent::xml(&dir.join("poll.out").to_string_lossy()),
        err = agent::xml(&dir.join("poll.err").to_string_lossy())
    );
    let path = poll_plist(ctx);
    ctx.sys.write(&path, plist.as_bytes(), Some(0o644))?;
    let uid = agent::uid(ctx)?;
    let _ = ctx.sys.run(
        "launchctl",
        &["bootout", &format!("gui/{uid}/{POLL_LABEL}")],
    );
    let out = ctx.sys.run(
        "launchctl",
        &["bootstrap", &format!("gui/{uid}"), &path.to_string_lossy()],
    )?;
    if !out.ok() {
        return agent::loads_at_login(ctx, POLL_LABEL, &out);
    }
    Ok(())
}

fn restore_poll(ctx: &Ctx, earlier: Option<&[u8]>) {
    let Some(bytes) = earlier else {
        remove_poll(ctx);
        return;
    };
    let path = poll_plist(ctx);
    if ctx.sys.write(&path, bytes, Some(0o644)).is_err() {
        return;
    }
    if let Ok(uid) = agent::uid(ctx) {
        let _ = ctx.sys.run(
            "launchctl",
            &["bootstrap", &format!("gui/{uid}"), &path.to_string_lossy()],
        );
    }
}

pub fn remove_poll(ctx: &Ctx) {
    let path = poll_plist(ctx);
    if !ctx.sys.exists(&path) {
        return;
    }
    if let Ok(uid) = agent::uid(ctx) {
        let _ = ctx.sys.run(
            "launchctl",
            &["bootout", &format!("gui/{uid}/{POLL_LABEL}")],
        );
    }
    let _ = ctx.sys.remove(&path);
}

pub(crate) fn show_grant(ctx: &Ctx, grant: &Grant) {
    let mode = grant.mode();
    let mut rows: Vec<(String, String)> = vec![(
        "mode".into(),
        format!("{}: {}", mode.name(), mode.meaning()),
    )];
    rows.extend(grant.keys.iter().enumerate().map(|(i, k)| {
        let shown = parse_key(k)
            .map(|k| describe(&k))
            .unwrap_or_else(|_| k.clone());
        let name = if grant.keys.len() == 1 {
            "key".to_string()
        } else {
            format!("key {}", i + 1)
        };
        (name, shown)
    }));
    if mode >= Mode::Settings {
        rows.push((
            "areas".into(),
            if grant.areas.is_empty() {
                format!("all the mode allows: {}", areas::names(&mode_areas(mode)))
            } else {
                grant.areas.join(", ")
            },
        ));
    }
    rows.push((
        "until".into(),
        match grant.until {
            Some(u) => agent::local_time(u),
            None => "heimr remote off".into(),
        },
    ));
    rows.push((
        "looks".into(),
        if grant.poll == 0 {
            "for requests with each agent run".into()
        } else {
            format!("for requests every {} s", grant.poll)
        },
    ));
    rows.push((
        "never".into(),
        "anything that needs administrator rights, or what was changed on this Mac".into(),
    ));
    rows.push((
        "kept".into(),
        format!(
            "{}, on this Mac only and never in the repo",
            ui::tilde(&ctx.home, &grant_path(ctx))
        ),
    ));
    rows.extend(report_key_row(ctx));
    ui::facts(&rows);
}

fn report_key_row(ctx: &Ctx) -> Option<(String, String)> {
    let key = ctx
        .sys
        .read(&report_key_public(ctx))
        .ok()
        .flatten()
        .and_then(|b| parse_key(String::from_utf8_lossy(&b).trim()).ok())?;
    Some((
        "reports".into(),
        format!("signed with {}", fingerprint(&key)),
    ))
}

pub fn allow(ctx: &Ctx, args: AllowArgs, binary: &str) -> Result<i32> {
    let mode = allowed_mode(ctx, &args.mode)?;
    if args.keys.is_empty() {
        return Ok(not_switched_on(
            "--key names the public key of each Mac that may send requests",
            vec![format!(
                "heimr remote allow --mode {} --key ~/.ssh/control.pub",
                mode.name()
            )],
        ));
    }
    let grant = new_grant(ctx, args, mode)?;
    show_grant(ctx, &grant);
    if !(ctx.interactive && ui::out().tty) {
        return Ok(not_switched_on(
            "a person at this Mac switches it on, so heimr remote allow asks in a terminal and has no --yes",
            Vec::new(),
        ));
    }
    if !confirm_grant(ctx, &grant, mode)? {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    }
    record_grant(ctx, &grant, mode, binary)?;
    let until = grant
        .until
        .map(|u| format!(" until {}", agent::local_time(u)))
        .unwrap_or_default();
    ui::blank();
    ui::hint(
        "heimr doctor --remote",
        "checks that this Mac can take requests unattended, without Touch ID or a password",
    );
    ui::done(
        Mark::Ok,
        &format!("Remote control is on in mode {}{until}.", mode.name()),
    );
    Ok(0)
}

pub fn record_grant(ctx: &Ctx, grant: &Grant, mode: Mode, binary: &str) -> Result<()> {
    let earlier = ctx.sys.read(&grant_path(ctx))?;
    let earlier_poll = ctx.sys.read(&poll_plist(ctx))?;
    write_grant(ctx, grant, mode)?;
    let agent_there = ctx.sys.exists(&agent::plist_path(ctx));
    if agent_there && grant.poll > 0 {
        if let Err(e) = install_poll(ctx, grant.poll, binary) {
            match earlier {
                Some(bytes) => ctx.sys.write(&grant_path(ctx), &bytes, Some(0o600))?,
                None => {
                    ctx.sys.remove(&grant_path(ctx))?;
                }
            }
            restore_poll(ctx, earlier_poll.as_deref());
            log(
                ctx,
                "the new permission was taken back, because the poll did not start",
            );
            return Err(e.context(
                "the poll that looks for requests did not start, so this Mac keeps the permission it had before",
            ));
        }
    } else {
        remove_poll(ctx);
    }
    if !agent_there {
        ui::warn("the agent is not installed, so nothing picks requests up; heimr agent install sets it up");
    }
    Ok(())
}

pub(crate) fn write_grant(ctx: &Ctx, grant: &Grant, mode: Mode) -> Result<()> {
    ctx.sys.write(
        &grant_path(ctx),
        &serde_json::to_vec_pretty(grant)?,
        Some(0o600),
    )?;
    if !ctx.sys.exists(&memo_path(ctx)) {
        let start = Memo {
            seq: grant.granted.saturating_sub(SKEW).saturating_mul(1000),
            ..Default::default()
        };
        save_memo(ctx, &start)?;
    }
    let until = grant
        .until
        .map(|u| format!(" until {}", agent::local_time(u)))
        .unwrap_or_default();
    let described: Vec<String> = grant
        .keys
        .iter()
        .filter_map(|k| parse_key(k).ok())
        .map(|k| describe(&k))
        .collect();
    log(
        ctx,
        &format!(
            "allowed mode {} for {}{until}",
            mode.name(),
            described.join(", ")
        ),
    );
    Ok(())
}

fn allowed_mode(ctx: &Ctx, asked: &str) -> Result<Mode> {
    let mode = Mode::parse(asked)
        .ok_or_else(|| ui::wrong_use(format!("mode {asked:?} is not read, settings or manage")))?;
    if mode == Mode::Off {
        return Err(ui::wrong_use(
            "heimr remote off switches remote control off",
        ));
    }
    if mode == Mode::Manage && agent::load_policy(ctx)?.signers.is_none() {
        bail!("mode manage runs requests only at commits signed by a key this Mac allows, and the agent names none; heimr remote setup --mode manage does both steps, and heimr agent install --signers <file> names them first");
    }
    Ok(mode)
}

pub(crate) fn not_switched_on(why: &str, commands: Vec<String>) -> i32 {
    ui::failure(&ui::Failure {
        what: "Remote control not switched on".into(),
        why: vec![why.into()],
        commands,
    });
    2
}

pub(crate) fn new_grant(ctx: &Ctx, args: AllowArgs, mode: Mode) -> Result<Grant> {
    let keys: Vec<String> = args
        .keys
        .iter()
        .map(|k| read_key(ctx, k))
        .collect::<Result<_>>()?;
    let until = match args.until.as_deref() {
        Some(d) => Some(agent::now() + parse_duration(d)?),
        None => None,
    };
    let poll = args.poll.unwrap_or(DEFAULT_POLL);
    if poll != 0 && poll < 30 {
        bail!("--poll {poll}: look at least 30 s apart, or 0 to look with each agent run");
    }
    let grant = Grant {
        mode: mode.name().into(),
        keys,
        areas: args.areas,
        until,
        poll,
        granted: agent::now(),
    };
    check_grant(&grant)?;
    Ok(grant)
}

fn confirm_grant(ctx: &Ctx, grant: &Grant, mode: Mode) -> Result<bool> {
    let signs = parse_key(&report_key(ctx)?)?;
    ui::note(&format!(
        "this Mac signs its reports with {}; the Mac that sends requests takes them only after heimr fleet trust {} {}",
        fingerprint(&signs),
        crate::output::shell_quote(&ctx.machine),
        fingerprint(&signs)
    ));
    ui::blank();
    Ok(ui::confirm(
        &format!(
            "Let {} send requests in mode {}?",
            if grant.keys.len() == 1 {
                "this key".to_string()
            } else {
                format!("these {} keys", grant.keys.len())
            },
            mode.name()
        ),
        "no",
    )?)
}

pub fn off(ctx: &Ctx) -> Result<i32> {
    let mut others = agent::under_other_states(ctx);
    let (lost, elsewhere) = match allowed_elsewhere(ctx) {
        Some(other) if !ctx.sys.exists(&other.repo) => (Some(other), None),
        other => (None, other),
    };
    if let Some(other) = &lost {
        ui::note(&format!(
            "this Mac also allowed requests for {}, where no repository is any more; that permission is removed",
            ui::tilde(&other.home, &other.repo)
        ));
    }
    others.extend(lost);
    let mut had = ctx.sys.remove(&grant_path(ctx))?;
    for other in &others {
        had |= ctx.sys.remove(&grant_path(other))?;
    }
    if elsewhere.is_none() {
        remove_poll(ctx);
    }
    if had {
        log(ctx, "switched off");
    }
    take_back(ctx);
    others.iter().for_each(take_back);
    if let Some(other) = &elsewhere {
        still_allowed(other);
        return Ok(0);
    }
    ui::done(
        Mark::Ok,
        if had {
            "Remote control is off."
        } else {
            "Remote control was already off."
        },
    );
    Ok(0)
}

fn allowed_elsewhere<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let here = std::env::current_dir().unwrap_or_default();
    let around = here.ancestors().filter_map(|dir| {
        let machine = Some(ctx.machine.clone());
        Ctx::without_config(ctx.sys, Some(dir.to_path_buf()), machine, None).ok()
    });
    agent::elsewhere(ctx)
        .into_iter()
        .chain(around)
        .find(|other| {
            let allowed = grant_path(other);
            allowed != grant_path(ctx) && ctx.sys.exists(&allowed)
        })
}

fn still_allowed(other: &Ctx) {
    let repo = crate::output::shell_quote(&other.repo.to_string_lossy());
    ui::hint(
        &format!("heimr --repo {repo} remote off"),
        "switches it off",
    );
    let shown = ui::tilde(&other.home, &other.repo);
    let run_out = matches!(load_grant(other), Ok(Some(grant)) if grant.until.is_some_and(|u| u <= agent::now()));
    let line = if run_out {
        format!("The permission for the repository in {shown} has run out.")
    } else {
        format!("Remote control is still on for the repository in {shown}.")
    };
    ui::done(Mark::Warn, &line);
}

pub(crate) fn still_on(ctx: &Ctx) -> Option<PathBuf> {
    agent::under_other_states(ctx)
        .into_iter()
        .find(|other| ctx.sys.exists(&grant_path(other)))
        .map(|other| other.state_path)
}

pub fn status(ctx: &Ctx) -> Result<i32> {
    let Some(grant) = load_grant(ctx)? else {
        if let Some(state) = still_on(ctx) {
            ui::note(&agent::other_state_note(ctx, &state));
            ui::blank();
            ui::hint("heimr remote off", "switches it off");
            ui::hint("heimr remote setup", "sets it up again for this folder");
            ui::done(
                Mark::Warn,
                "Remote control is still on, because the agent uses its earlier setup.",
            );
            return Ok(0);
        }
        ui::facts(&[("mode".into(), format!("off: {}", Mode::Off.meaning()))]);
        ui::blank();
        ui::hint(
            "heimr remote setup",
            "takes a key, sets up the agent and switches remote control on",
        );
        match allowed_elsewhere(ctx) {
            Some(other) => still_allowed(&other),
            None => ui::done(Mark::Skip, "Remote control is off."),
        }
        return Ok(0);
    };
    show_grant(ctx, &grant);
    let mode = effective(ctx, Some(&grant));
    let memo = load_memo(ctx);
    let notes = grant_notes(ctx, &grant, &memo);
    if !notes.is_empty() {
        ui::blank();
        for note in &notes {
            ui::note(note);
        }
    }
    if let Some(a) = &memo.last {
        ui::blank();
        ui::heading("last request");
        ui::facts(&last_request_rows(a));
    }
    let recent = recent_log(ctx);
    if !recent.is_empty() {
        ui::blank();
        ui::heading("recent");
        for l in &recent {
            ui::line(&format!("  {l}"));
        }
    }
    ui::done(
        if mode == Mode::Off {
            Mark::Warn
        } else {
            Mark::Ok
        },
        &if mode == Mode::Off {
            "Remote control is set up, but this Mac accepts no request right now.".to_string()
        } else {
            format!("Remote control is on in mode {}.", mode.name())
        },
    );
    Ok(0)
}

fn grant_notes(ctx: &Ctx, grant: &Grant, memo: &Memo) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    if grant.until.is_some_and(|u| u <= agent::now()) {
        notes.push(
            "the grant has run out; requests wait until heimr remote setup runs again".into(),
        );
    }
    if let Some(c) = cap(ctx).filter(|c| *c < grant.mode()) {
        notes.push(format!(
            "{CONFIG_FILE} limits remote control to mode {}",
            c.name()
        ));
    }
    if !ctx.sys.exists(&agent::plist_path(ctx)) {
        notes.push("the agent is not installed, so nothing picks requests up; heimr agent install sets it up".into());
    }
    if let Some(other) = agent::under_other_states(ctx).first() {
        notes.push(format!(
            "{}; heimr remote setup sets it up again for this folder",
            agent::other_state_note(ctx, &other.state_path)
        ));
    }
    if let Some(e) = &memo.publish_error {
        notes.push(format!("the last report did not reach the repository: {e}"));
    }
    notes
}

fn last_request_rows(a: &Answer) -> Vec<(String, String)> {
    let mut rows = vec![
        ("request".to_string(), format!("{} {}", a.seq, a.command)),
        (
            "from".to_string(),
            if a.by.is_empty() {
                "an unknown key".to_string()
            } else {
                a.by.clone()
            },
        ),
        ("outcome".to_string(), a.outcome.clone()),
    ];
    if let Some(r) = &a.reason {
        rows.push(("why".to_string(), r.clone()));
    }
    if !a.applied.is_empty() {
        rows.push(("applied".to_string(), a.applied.join(", ")));
    }
    rows
}

fn recent_log(ctx: &Ctx) -> Vec<String> {
    ctx.sys
        .read(&log_path(ctx))
        .ok()
        .flatten()
        .map(|b| {
            let text = String::from_utf8_lossy(&b).into_owned();
            let lines: Vec<String> = text.lines().map(String::from).collect();
            lines[lines.len().saturating_sub(5)..].to_vec()
        })
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn pushed_head(ctx: &Ctx, remote: &str) -> Result<String> {
    let head = git(ctx, &["rev-parse", "HEAD"])?;
    need(&head, "git rev-parse HEAD")?;
    let head = trimmed(&head);
    let fetched = git_net(ctx, &["fetch", "--quiet", remote])?;
    if !fetched.ok() {
        bail!("git fetch {remote} failed: {}", first_line(&fetched.stderr));
    }
    let up = git(ctx, &["rev-parse", "@{u}"])?;
    if !up.ok() {
        bail!("this branch has no upstream, so the other Macs cannot fetch the commit a request names");
    }
    let up = trimmed(&up);
    if up != head {
        bail!(
            "this Mac is at {}, and {remote} is at {}; run heimr sync, and heimr commit --push if you have changes of your own, so the other Macs apply what you see here",
            short(&head),
            short(&up)
        );
    }
    Ok(head)
}

struct SigningKey {
    path: PathBuf,
    temporary: bool,
    agent: Option<String>,
}

impl SigningKey {
    fn file(path: PathBuf) -> SigningKey {
        SigningKey {
            path,
            temporary: false,
            agent: None,
        }
    }

    fn line(ctx: &Ctx, line: &str, agent: Option<String>) -> Result<SigningKey> {
        Ok(SigningKey {
            path: ctx
                .sys
                .temp_file("signing.pub", format!("{line}\n").as_bytes(), 0o600)?,
            temporary: true,
            agent,
        })
    }
}

fn chosen_key(ctx: &Ctx, signer: &Signer) -> Result<SigningKey> {
    match &signer.file {
        Some(f) => {
            let path = ctx.expand_home(f);
            if !ctx.sys.exists(&path) {
                bail!("{f} does not exist; heimr fleet key chooses another key");
            }
            Ok(SigningKey::file(path))
        }
        None => {
            let agent = signer
                .agent
                .clone()
                .filter(|socket| ctx.sys.exists(Path::new(socket)));
            SigningKey::line(ctx, &signer.line, agent)
        }
    }
}

fn signing_key(ctx: &Ctx, given: Option<&str>) -> Result<SigningKey> {
    if let Some(k) = given {
        let path = ctx.expand_home(k);
        if !ctx.sys.exists(&path) {
            bail!("{k} does not exist");
        }
        return Ok(SigningKey::file(path));
    }
    if let Some(signer) = read_fleet(ctx)?.signer {
        return chosen_key(ctx, &signer);
    }
    let config = |name: &str| git_text(ctx, &["config", "--get", name]).filter(|v| !v.is_empty());
    let (Some(format), Some(key)) = (config("gpg.format"), config("user.signingkey")) else {
        bail!("no key to sign requests with; choose one with heimr fleet key, pass a key file with --key, or set up Git to sign with SSH (git config gpg.format ssh, git config user.signingkey <key>)");
    };
    if format != "ssh" {
        bail!("Git signs with {format}, and requests need an SSH key: give --key with a key file");
    }
    let literal = key.strip_prefix("key::").map(String::from).or_else(|| {
        ["ssh-", "ecdsa-", "sk-"]
            .iter()
            .any(|p| key.starts_with(p))
            .then(|| key.clone())
    });
    match literal {
        Some(line) => SigningKey::line(ctx, &line, None),
        None => Ok(SigningKey::file(ctx.expand_home(&key))),
    }
}

fn sign(ctx: &Ctx, payload: &[u8], given: Option<&str>) -> Result<Vec<u8>> {
    sign_with(ctx, signing_key(ctx, given)?, NAMESPACE, payload)
}

pub(crate) fn sign_as(
    ctx: &Ctx,
    signer: &Signer,
    namespace: &str,
    payload: &[u8],
) -> Result<Vec<u8>> {
    sign_with(ctx, chosen_key(ctx, signer)?, namespace, payload)
}

fn sign_with(ctx: &Ctx, key: SigningKey, namespace: &str, payload: &[u8]) -> Result<Vec<u8>> {
    let shown = key.path.to_string_lossy().into_owned();
    let socket: Vec<(&str, &str)> = key
        .agent
        .as_deref()
        .map(|a| ("SSH_AUTH_SOCK", a))
        .into_iter()
        .collect();
    let signed = ctx.sys.run_input_env(
        "/usr/bin/ssh-keygen",
        &["-Y", "sign", "-n", namespace, "-f", &shown],
        payload,
        &socket,
    );
    if key.temporary {
        let _ = ctx.sys.remove(&key.path);
    }
    let signed = signed?;
    if !signed.ok() || signed.stdout.is_empty() {
        let name = if key.temporary {
            "the chosen key".to_string()
        } else {
            ui::tilde(&ctx.home, &key.path)
        };
        bail!(
            "ssh-keygen could not sign with {name}: {}",
            first_line(&signed.stderr)
        );
    }
    Ok(signed.stdout)
}

#[derive(Debug, Clone)]
pub struct Sent {
    pub req: Request,
    pub digest: String,
    pub held: Vec<(String, String)>,
}

fn lasting(command: &str) -> bool {
    matches!(command, "apply" | "upgrade")
}

fn waiting_requests(ctx: &Ctx, remote: &str, machines: &[String]) -> Vec<(String, Request, bool)> {
    let Ok(Some(commit)) = fetch_branch(ctx, remote, REQUESTS) else {
        return Vec::new();
    };
    let now = agent::now();
    let found: Vec<(String, Request)> = machines
        .iter()
        .filter_map(|m| {
            let bytes = read_blob(ctx, &commit, &request_path(m)).ok()??;
            let req: Request = serde_json::from_slice(&bytes).ok()?;
            (lasting(&req.command) && req.expires > now).then(|| (m.clone(), req))
        })
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    let look = reports(ctx, machines).ok();
    found
        .into_iter()
        .filter_map(
            |(m, req)| match look.as_ref().and_then(|l| l.seen.get(&m)) {
                Some(Seen::Trusted(r)) => {
                    (!r.answer.as_ref().is_some_and(|a| a.seq >= req.seq)).then_some((m, req, true))
                }
                _ => Some((m, req, false)),
            },
        )
        .collect()
}

type Held = Vec<(String, String)>;

fn hold_back(ctx: &Ctx, remote: &str, machines: &[String], command: &str) -> (Vec<String>, Held) {
    let mut held = Vec::new();
    for (m, req, known) in waiting_requests(ctx, remote, machines) {
        if lasting(command) {
            let earlier = format!(
                "the {} request from {}",
                req.command,
                agent::local_time(req.issued)
            );
            ui::warn(&if known {
                format!("{m} has not taken {earlier} yet, and this {command} request replaces it")
            } else {
                format!("no trusted report from {m} says whether it took {earlier}; this {command} request replaces it")
            });
            continue;
        }
        if !known {
            ui::note(&format!(
                "no trusted report from {m} says whether it took the {} request from {}, so that request stays until {}; heimr fleet trust {m} lets its report tell",
                req.command,
                agent::local_time(req.issued),
                agent::local_time(req.expires)
            ));
        }
        held.push((m, req.command));
    }
    let rest = machines
        .iter()
        .filter(|m| !held.iter().any(|(h, _)| h == *m))
        .cloned()
        .collect();
    (rest, held)
}

pub fn send(ctx: &Ctx, machines: &[String], ask: &Ask) -> Result<Sent> {
    let remote = remote_name(ctx);
    let (machines, held) = hold_back(ctx, &remote, machines, ask.command);
    if machines.is_empty() {
        return Ok(Sent {
            req: Request::default(),
            digest: String::new(),
            held,
        });
    }
    let at = if lasting(ask.command) {
        Some(pushed_head(ctx, &remote)?)
    } else {
        git_text(ctx, &["rev-parse", "HEAD"])
    };
    let (seq, ceiling) = next_seq(ctx)?;
    let now = agent::now();
    let req = Request {
        heimr: FORMAT,
        machines: machines.clone(),
        command: ask.command.to_string(),
        seq,
        issued: now,
        expires: now + ask.expires,
        at,
        new: ask.new,
        areas: ask.areas.clone(),
        no_quit: ask.no_quit,
        by: ctx.machine.clone(),
    };
    let mut payload = serde_json::to_vec_pretty(&req)?;
    payload.push(b'\n');
    let signature = sign(ctx, &payload, ask.key.as_deref())?;
    let mut files = Vec::new();
    for m in &machines {
        files.push((request_path(m), payload.clone()));
        files.push((signature_path(m), signature.clone()));
    }
    put_files(
        ctx,
        &remote,
        REQUESTS,
        &files,
        &format!("heimr: {} for {}", ask.command, machines.join(", ")),
    )?;
    if let Err(e) = with_fleet(ctx, |f| {
        if f.sent < seq || f.sent > ceiling {
            f.sent = seq;
        }
        Ok(())
    }) {
        ui::warn(&format!("{e:#}"));
    }
    Ok(Sent {
        digest: digest(&[&payload]),
        req,
        held,
    })
}

fn next_seq(ctx: &Ctx) -> Result<(u64, u64)> {
    let floor = with_fleet(ctx, |f| Ok(f.sent))?;
    let clock = now_ms();
    let ceiling = clock.saturating_add(SKEW * 1000);
    let floor = if floor > ceiling {
        ui::warn("the number of the last request lies ahead of this Mac's clock, so heimr counts from the clock again");
        0
    } else {
        floor
    };
    Ok((clock.max(floor.saturating_add(1)), ceiling))
}

#[derive(Debug, Clone)]
pub enum Seen {
    Trusted(Box<Report>),
    Missing,
    Untrusted(String),
}

pub struct Look {
    pub seen: BTreeMap<String, Seen>,
}

fn signed_by(ctx: &Ctx, key: &Key, body: &[u8], signature: &[u8]) -> Result<bool> {
    signed_in(ctx, key, REPORT_NAMESPACE, body, signature)
}

pub(crate) fn signed_in(
    ctx: &Ctx,
    key: &Key,
    namespace: &str,
    body: &[u8],
    signature: &[u8],
) -> Result<bool> {
    let signers = ctx.sys.temp_file(
        "report-signers",
        format!(
            "report namespaces=\"{namespace}\" {} {}\n",
            key.kind, key.blob
        )
        .as_bytes(),
        0o600,
    )?;
    let sig = match ctx.sys.temp_file("report.sig", signature, 0o600) {
        Ok(p) => p,
        Err(e) => {
            let _ = ctx.sys.remove(&signers);
            return Err(e);
        }
    };
    let checked = ctx.sys.run_input(
        "/usr/bin/ssh-keygen",
        &[
            "-Y",
            "verify",
            "-f",
            &signers.to_string_lossy(),
            "-I",
            "report",
            "-n",
            namespace,
            "-s",
            &sig.to_string_lossy(),
        ],
        body,
    );
    let _ = ctx.sys.remove(&signers);
    let _ = ctx.sys.remove(&sig);
    Ok(checked?.ok())
}

fn judge(ctx: &Ctx, commit: &str, machine: &str, fleet: &mut Fleet) -> Seen {
    let body = match read_blob(ctx, commit, &report_path(machine)) {
        Ok(Some(b)) => b,
        Ok(None) => return Seen::Missing,
        Err(e) => return Seen::Untrusted(format!("its report cannot be read: {e:#}")),
    };
    let signature = match read_blob(ctx, commit, &report_signature_path(machine)) {
        Ok(Some(s)) => s,
        Ok(None) => return Seen::Untrusted("its report carries no signature".into()),
        Err(e) => return Seen::Untrusted(format!("its signature cannot be read: {e:#}")),
    };
    let loose: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(key) = loose["key"].as_str().and_then(|k| parse_key(k).ok()) else {
        return Seen::Untrusted("its report names no valid key".into());
    };
    match signed_by(ctx, &key, &body, &signature) {
        Ok(true) => {}
        Ok(false) => return Seen::Untrusted("the signature of its report does not match".into()),
        Err(e) => return Seen::Untrusted(format!("its signature could not be checked: {e:#}")),
    }
    let report: Report = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return Seen::Untrusted(format!("its report does not parse: {e}")),
    };
    if report.machine != machine {
        return Seen::Untrusted(format!("its report is written for {}", report.machine));
    }
    let print = fingerprint(&key);
    let quoted = crate::output::shell_quote(machine);
    match fleet.trusted.get(machine) {
        None => {
            return Seen::Untrusted(format!(
                "its report is signed with {print}, a key not trusted yet; if heimr remote status on {machine} shows {print}, heimr fleet trust {quoted} {print} accepts it"
            ))
        }
        Some(kept) if *kept != print => {
            return Seen::Untrusted(format!(
                "its report is signed with {print}, but the key trusted for it is {kept}; when heimr remote status on {machine} shows {print}, heimr fleet trust {quoted} {print} accepts it"
            ))
        }
        Some(_) => {}
    }
    if fleet.seen.get(machine).is_some_and(|at| report.at < *at) {
        return Seen::Untrusted(format!(
            "its report is older than one already seen; if the clock of {machine} was ahead, heimr fleet trust {} {print} starts the count again",
            crate::output::shell_quote(machine)
        ));
    }
    let latest = fleet.seen.entry(machine.to_string()).or_insert(0);
    *latest = (*latest).max(report.at);
    Seen::Trusted(Box::new(report))
}

pub fn reports(ctx: &Ctx, machines: &[String]) -> Result<Look> {
    let remote = remote_name(ctx);
    fetch_reports(ctx, &remote)?;
    with_fleet(ctx, |fleet| {
        let mut seen = BTreeMap::new();
        for m in machines {
            let entry = match ref_commit(ctx, &local_ref(&report_branch(m))) {
                Some(c) => judge(ctx, &c, m, fleet),
                None => Seen::Missing,
            };
            seen.insert(m.clone(), entry);
        }
        Ok(Look { seen })
    })
}

pub fn answer_for<'a>(seen: Option<&'a Seen>, sent: &Sent) -> Option<Result<&'a Answer, String>> {
    match seen? {
        Seen::Trusted(r) => {
            let a = r.answer.as_ref().filter(|a| a.seq == sent.req.seq)?;
            match &a.digest {
                Some(d) if *d != sent.digest => Some(Err(
                    "the request was replaced in the repository before that Mac read it; send it again".into(),
                )),
                _ => Some(Ok(a)),
            }
        }
        Seen::Untrusted(why) => Some(Err(why.clone())),
        Seen::Missing => None,
    }
}

pub fn wait(ctx: &Ctx, machines: &[String], sent: &Sent, secs: u64) -> Result<Look> {
    let start = std::time::Instant::now();
    let spinner = ui::Spinner::start(&format!(
        "Waiting for {}",
        n(machines.len(), "answer", "answers")
    ));
    let mut good: Option<Look> = None;
    let waited = (|| -> Result<Look> {
        loop {
            let latest = match reports(ctx, machines) {
                Ok(l) => l,
                Err(e) => {
                    if start.elapsed().as_secs() >= secs {
                        return good.take().ok_or(e);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    continue;
                }
            };
            let settled = machines
                .iter()
                .filter(|m| match latest.seen.get(*m) {
                    Some(Seen::Trusted(r)) => {
                        r.answer.as_ref().is_some_and(|a| a.seq == sent.req.seq)
                    }
                    Some(Seen::Untrusted(_)) => true,
                    _ => false,
                })
                .count();
            spinner.detail(&format!("{settled} of {}", machines.len()));
            if settled == machines.len() || start.elapsed().as_secs() >= secs {
                return Ok(latest);
            }
            good = Some(latest);
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    })();
    spinner.stop();
    waited
}

pub(crate) fn known_machine(ctx: &Ctx, machine: &str) -> Result<()> {
    let names = ctx.config.machine_names();
    if !names.is_empty() && !names.iter().any(|n| n == machine) {
        bail!(
            "{CONFIG_FILE} has no machine {machine}; it knows {}",
            names.join(", ")
        );
    }
    Ok(())
}

pub(crate) fn pin(ctx: &Ctx, machine: &str, print: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        f.trusted.insert(machine.to_string(), print.to_string());
        f.seen.remove(machine);
        Ok(())
    })
}

pub fn report_print(ctx: &Ctx, machine: &str) -> Result<Option<String>> {
    let remote = remote_name(ctx);
    let Some(commit) = fetch_branch(ctx, &remote, &report_branch(machine))? else {
        return Ok(None);
    };
    let body = read_blob(ctx, &commit, &report_path(machine))?;
    let signature = read_blob(ctx, &commit, &report_signature_path(machine))?;
    let (Some(body), Some(signature)) = (body, signature) else {
        return Ok(None);
    };
    let loose: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(key) = loose["key"].as_str().and_then(|k| parse_key(k).ok()) else {
        return Ok(None);
    };
    let meant = loose["machine"].as_str() == Some(machine);
    Ok((meant && signed_by(ctx, &key, &body, &signature)?).then(|| fingerprint(&key)))
}

pub fn trust(ctx: &Ctx, machine: &str, print: &str) -> Result<i32> {
    let valid = print
        .strip_prefix("SHA256:")
        .is_some_and(|b| b.len() == 43 && b.bytes().all(|c| ALPHABET.contains(&c)));
    if !valid {
        bail!("{print:?} is not a key fingerprint such as SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98; heimr remote status on {machine} shows it");
    }
    known_machine(ctx, machine)?;
    pin(ctx, machine, print)?;
    ui::done(
        Mark::Ok,
        &format!("Reports from {machine} now count only when they are signed with {print}."),
    );
    Ok(0)
}

pub fn replaced(ctx: &Ctx, machines: &[String], sent: &Sent) -> Vec<String> {
    let remote = remote_name(ctx);
    let Ok(Some(commit)) = fetch_branch(ctx, &remote, REQUESTS) else {
        return Vec::new();
    };
    machines
        .iter()
        .filter(|m| {
            !matches!(
                read_blob(ctx, &commit, &request_path(m)),
                Ok(Some(bytes)) if digest(&[&bytes]) == sent.digest
            )
        })
        .cloned()
        .collect()
}
