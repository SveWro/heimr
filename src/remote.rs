use crate::agent::{self, Answer, Policy, Report};
use crate::areas::{self, AreaKind, PutBack};
use crate::commands::{self, Row};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::doctor::Level;
use crate::journal::{self, UNDOS_KEPT};
use crate::launchd;
use crate::machines::rename::follow_command;
use crate::machines::{is_the_noted_mac, stopped_here};
use crate::model::{Entry, EntryId, Status, Unreadable};
use crate::output::n;
use crate::state::State;
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub mod authorized;
pub mod direct;
mod forgetting;
pub mod leaving;

pub(crate) use forgetting::{allow_without, granted_keys};

pub const NAMESPACE: &str = "heimr-request";
pub const REPORT_NAMESPACE: &str = "heimr-report";
pub const REQUESTS: &str = "requests";
pub const REPORTS: &str = "heimr/reports";
pub const UPSTREAM: &str = "refs/heimr/upstream";
pub const POLL_LABEL: &str = "dev.heimr.poll";
pub const DEFAULT_POLL: u64 = 60;
pub const DEFAULT_EXPIRES: u64 = 24 * 3600;
pub const MAX_LIFETIME: u64 = 7 * 24 * 3600;
const FORMAT: u32 = 1;
pub(crate) const SKEW: u64 = 300;
const MAX_BLOB: u64 = 1024 * 1024;
const MAX_LIST: usize = 500;
const HEARTBEAT: u64 = 6 * 3600;
pub const STALE_SECS: u64 = 2 * HEARTBEAT;
pub const MAX_STALE_SECS: u64 = 3 * 24 * 3600;
const LOG_LINES: usize = 2000;
pub const LOG: &str = "remote.log";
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
                "other Macs can also ask this Mac to apply {} and to undo that",
                areas::names(&mode_areas(self))
            ),
            Mode::Manage => format!(
                "other Macs can also ask this Mac to run upgrade, to apply {} and to undo that",
                areas::names(&mode_areas(self))
            ),
        }
    }

    pub fn needed(command: &str) -> Option<Mode> {
        match command {
            "plan" | "doctor" => Some(Mode::Read),
            "apply" | "undo" => Some(Mode::Settings),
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

    pub(crate) fn has_run_out(&self) -> bool {
        self.until.is_some_and(|until| until <= agent::now())
    }

    pub(crate) fn covers(&self, new: &Grant) -> bool {
        let areas = new.mode() == Mode::Read
            || self.areas.is_empty()
            || !new.areas.is_empty() && new.areas.iter().all(|a| self.areas.contains(a));
        let time = self
            .until
            .is_none_or(|until| new.until.is_some_and(|new| new <= until));
        !self.has_run_out() && self.mode() >= new.mode() && areas && time
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Memo {
    #[serde(default)]
    pub requests: Option<String>,
    #[serde(default)]
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<u64>,
    #[serde(default)]
    pub handled: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put_off: Option<PutOff>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<String, u64>,
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_as: Option<String>,
    #[serde(default)]
    pub published_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_commit: Option<String>,
    #[serde(default)]
    pub publish_error: Option<String>,
    #[serde(default)]
    pub last: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted: Option<Answer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub taken_back: BTreeMap<u64, usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PutOff {
    pub digest: String,
    pub seq: u64,
    pub command: String,
    pub issued: u64,
}

impl Memo {
    fn note_undo(&mut self, a: &Answer) {
        let run = a
            .run
            .filter(|_| a.command == "undo" && a.outcome != "refused");
        let Some(run) = run else {
            return;
        };
        *self.taken_back.entry(run).or_default() += a.applied.len();
        while self.taken_back.len() > UNDOS_KEPT {
            self.taken_back.pop_first();
        }
    }

    fn note_answer(&mut self, a: &Answer, used_up: bool) {
        let before = self.last.replace(a.clone());
        self.counted = match used_up {
            true => None,
            false => self.counted.take().or(before),
        };
    }

    fn waits_for(&self, sent: &str) -> bool {
        self.put_off.as_ref().is_some_and(|w| w.digest == sent)
    }

    fn put_off_before(&self, req: &Request) -> bool {
        self.put_off.as_ref().is_some_and(|w| w.seq < req.seq)
    }

    fn knows(&self, sent: &str) -> bool {
        [&self.handled, &self.direct]
            .into_iter()
            .any(|known| known.as_deref() == Some(sent))
    }

    fn keep(&mut self, way: Way, sent: &str) {
        let place = match way {
            Way::Repository => &mut self.handled,
            Way::Direct => &mut self.direct,
        };
        *place = Some(sent.to_string());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Repository,
    Direct,
}

pub struct Delivery {
    pub way: Way,
    pub payload: Vec<u8>,
    pub signature: Vec<u8>,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub runs: BTreeMap<String, u64>,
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
    pub unfinished: Option<&'a agent::Unfinished>,
    pub may_apply: bool,
    pub rows: Option<&'a [commands::Row]>,
}

pub struct Ask {
    pub command: &'static str,
    pub at: Option<String>,
    pub new: bool,
    pub areas: Vec<String>,
    pub no_quit: bool,
    pub runs: BTreeMap<String, u64>,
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

impl AllowArgs {
    fn limits(&self) -> String {
        let mut words = String::new();
        if !self.areas.is_empty() {
            words.push_str(&format!(
                " --areas {}",
                crate::output::shell_quote(&self.areas.join(","))
            ));
        }
        if let Some(d) = &self.until {
            words.push_str(&format!(" --for {}", crate::output::shell_quote(d)));
        }
        if let Some(s) = self.poll {
            words.push_str(&format!(" --poll {s}"));
        }
        words
    }
}

pub(crate) fn beside_state(ctx: &Ctx, stem: &str) -> PathBuf {
    beside(&ctx.state_path, stem)
}

pub(crate) fn beside(state: &Path, stem: &str) -> PathBuf {
    let name = state
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = match name.strip_prefix("state") {
        Some(rest) => format!("{stem}{rest}"),
        None => format!("{stem}.json"),
    };
    state.with_file_name(file)
}

pub fn grant_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote")
}

pub fn memo_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote-state")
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
        .map_err(|e| anyhow!("{e:#}"))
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
            return Err(ui::wrong_use(format!(
                "unknown area {a:?}; areas are {}",
                areas::names(&AreaKind::ALL)
            )));
        };
        if allowed.is_empty() {
            return Err(ui::wrong_use(format!(
                "mode {} applies nothing, so it takes no areas",
                mode.name()
            )));
        }
        if !allowed.contains(&kind) {
            return Err(ui::wrong_use(format!(
                "mode {} does not apply {a}; it applies {}",
                mode.name(),
                areas::names(&allowed)
            )));
        }
    }
    Ok(())
}

pub(crate) fn write_atomic(ctx: &Ctx, path: &Path, bytes: &[u8]) -> Result<()> {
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

fn memo_from_now() -> Memo {
    Memo {
        seq: now_ms(),
        taken: Some(0),
        ..Default::default()
    }
}

fn memo_is_lost(ctx: &Ctx) -> bool {
    !ctx.sys.exists(&memo_path(ctx)) || read_memo(ctx).is_err()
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
        Some(g) if !g.has_run_out() => g.mode(),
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

pub fn renewed_within(report: &Report) -> u64 {
    let every = report.every.unwrap_or(0);
    every
        .saturating_mul(2)
        .saturating_add(HEARTBEAT)
        .clamp(STALE_SECS, MAX_STALE_SECS)
}

pub fn stale(report: &Report, now: u64) -> bool {
    now.saturating_sub(report.at) > renewed_within(report)
}

pub fn stopped(report: &Report) -> bool {
    report.mode.as_deref() == Some(Mode::Off.name())
}

pub(crate) fn heimr_there(report: &Report) -> String {
    match report.version.as_str() {
        "" => "an older heimr".to_string(),
        version => format!("heimr {version}"),
    }
}

fn older_heimr(report: &Report) -> Option<String> {
    let older = report.undo.is_none() && !stopped(report);
    older.then(|| heimr_there(report))
}

fn gone(machine: &str, print: Option<&String>) -> String {
    let why = "its report was removed without the signed last report heimr leaves when a Mac stops reporting, so another Mac with write access to the repository may have deleted it";
    match print {
        Some(p) => format!(
            "{why}; if an older heimr stopped reporting there, heimr fleet trust {} {p} starts the count again",
            crate::output::quoted_names(&[machine])
        ),
        None => why.into(),
    }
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

pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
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

pub(crate) fn base64_plain(bytes: &[u8]) -> String {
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

fn is_whole(key: &Key) -> bool {
    let raw = base64_decode(&key.blob).unwrap_or_default();
    let mut rest = raw.as_slice();
    let mut sizes = Vec::new();
    while !rest.is_empty() {
        let field = rest.get(0..4).and_then(|len| {
            let len = u32::from_be_bytes(len.try_into().ok()?) as usize;
            rest.get(4..4usize.checked_add(len)?)
        });
        let Some(field) = field.filter(|f| !f.is_empty()) else {
            return false;
        };
        sizes.push(field.len());
        rest = &rest[4 + field.len()..];
    }
    match key.kind.as_str() {
        "ssh-ed25519" => sizes.len() == 2 && sizes[1] == 32,
        k if k.starts_with("sk-ecdsa-") => sizes.len() == 4,
        k if k.starts_with("ecdsa-") || k.starts_with("sk-") || k == "ssh-rsa" => sizes.len() == 3,
        _ => sizes.len() > 1,
    }
}

pub(crate) fn can_sign(line: &str) -> bool {
    parse_key(line).is_ok_and(|key| is_whole(&key))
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
    let key = parse_key(&line)?;
    if !is_whole(&key) {
        bail!(
            "the {} key {} is cut off or not a plain public key; give the whole line of the .pub file",
            key.kind,
            fingerprint(&key)
        );
    }
    Ok(key_line(&key))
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
    format!("{REPORTS}/{}", branch_name(machine))
}

fn report_ref(machine: &str) -> String {
    format!("refs/heimr/report/{}/at", branch_name(machine))
}

fn branch_name(machine: &str) -> String {
    let mut out = String::new();
    for b in machine.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn name_of_branch(branch: &str) -> Option<String> {
    let mut parts = branch.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    let name = String::from_utf8(bytes).ok()?;
    let readable = !name.starts_with('-') && !name.chars().any(ui::unprintable);
    (branch_name(&name) == branch && readable).then_some(name)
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<String, Report>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<Signer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_signer: Option<Signer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_host: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub web_confirmed: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub deploy_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub offered_keys: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub deleted_keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub renamed: BTreeMap<String, Before>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub went_on_as: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub name: String,
    #[serde(default)]
    pub ended: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<String>,
}

pub fn commit_signing_socket(ctx: &Ctx) -> Option<String> {
    let fleet = read_fleet(ctx).ok()?;
    let signers = [fleet.signer, fleet.commit_signer];
    if signers.iter().flatten().all(|s| s.agent.is_none()) {
        return None;
    }
    let local = local_git_config(ctx)?;
    signers
        .into_iter()
        .flatten()
        .filter(|s| names_key(&local, s))
        .find_map(|s| s.agent)
}

fn names_key(config: &str, signer: &Signer) -> bool {
    signer
        .line
        .split_whitespace()
        .nth(1)
        .is_some_and(|blob| config.contains(blob))
}

pub(crate) fn commits_signed_with(ctx: &Ctx, signer: &Signer) -> bool {
    let set = |args: &[&str]| git_text(ctx, args).unwrap_or_default();
    if set(&["config", "--type=bool", "--get", "commit.gpgsign"]) != "true" {
        return false;
    }
    let key = set(&["config", "--get", "user.signingkey"]);
    names_key(&key, signer) || signer.file.as_ref().is_some_and(|f| *f == key)
}

pub(crate) fn lexical(path: &std::path::Path) -> std::path::PathBuf {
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
    let config = local_git_config(ctx).unwrap_or_default();
    with_fleet(ctx, |f| {
        let before = f.signer.replace(signer.clone());
        let signs = |s: &Signer| s != signer && s.agent.is_some() && names_key(&config, s);
        if let Some(old) = before.filter(signs) {
            f.commit_signer = Some(old);
        }
        Ok(())
    })
}

pub(crate) fn restore_signers(ctx: &Ctx, before: &Fleet) -> Result<()> {
    with_fleet(ctx, |f| {
        f.signer = before.signer.clone();
        f.commit_signer = before.commit_signer.clone();
        Ok(())
    })
}

pub fn remember_web(ctx: &Ctx, web: &str, host: Option<&str>, confirmed: bool) -> Result<()> {
    with_fleet(ctx, |f| {
        f.web = Some(web.to_string());
        f.web_host = host.map(String::from);
        f.web_confirmed = confirmed && host.is_some();
        Ok(())
    })
}

pub fn trusts_apart(ctx: &Ctx, old: &str, new: &str) -> Result<Option<String>> {
    let fleet = read_fleet(ctx)?;
    let (before, after) = (fleet.trusted.get(old), fleet.trusted.get(new));
    Ok(before.filter(|b| after.is_some_and(|a| a != *b)).cloned())
}

pub fn knows_another(ctx: &Ctx, old: &str, new: &str) -> Result<bool> {
    let trusted = read_fleet(ctx)?.trusted;
    let same = trusted.contains_key(old) && trusted.get(old) == trusted.get(new);
    Ok(!same && knows_mac(ctx, new)?)
}

pub fn trusts(ctx: &Ctx, name: &str) -> Result<bool> {
    Ok(read_fleet(ctx)?.trusted.contains_key(name))
}

pub fn knows_mac(ctx: &Ctx, name: &str) -> Result<bool> {
    let fleet = read_fleet(ctx)?;
    Ok(fleet.controls(name) || fleet.offered_keys.contains_key(name))
}

impl Fleet {
    pub fn controls(&self, name: &str) -> bool {
        self.trusted.contains_key(name)
            || self.seen.contains_key(name)
            || self.answers.contains_key(name)
            || self.deploy_keys.contains_key(name)
    }
}

pub fn rename_trust(ctx: &Ctx, old: &str, new: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        if let Some(print) = f.trusted.remove(old) {
            f.trusted.insert(new.to_string(), print);
        }
        if let Some(at) = f.seen.remove(old) {
            let latest = f.seen.get(new).copied().unwrap_or(0).max(at);
            f.seen.insert(new.to_string(), latest);
        }
        if let Some(line) = f.deploy_keys.remove(old) {
            f.deploy_keys.insert(new.to_string(), line);
        }
        if let Some(lines) = f.offered_keys.remove(old) {
            f.offered_keys
                .entry(new.to_string())
                .or_default()
                .extend(lines);
        }
        if let Some(mut report) = f.answers.remove(old) {
            report.machine = new.to_string();
            f.answers.entry(new.to_string()).or_insert(report);
        }
        let before = match f.renamed.remove(old) {
            Some(mut earlier) => {
                earlier.via.push(old.to_string());
                earlier
            }
            None => Before {
                name: old.to_string(),
                ended: false,
                via: Vec::new(),
            },
        };
        f.renamed.remove(new);
        if before.ended || before.name != new {
            f.renamed.insert(new.to_string(), before);
        }
        Ok(())
    })
}

pub fn note_rename(ctx: &Ctx, before: &str, (old, new): (&str, &str)) -> Result<()> {
    with_fleet(ctx, |f| {
        let noted = f.went_on_as.values_mut().filter(|now| *now == old);
        noted.for_each(|now| *now = new.to_string());
        f.went_on_as.insert(before.to_string(), new.to_string());
        f.went_on_as.retain(|before, now| before != now);
        Ok(())
    })
}

pub fn noted_rename(ctx: &Ctx, before: &str) -> Option<String> {
    load_fleet(ctx).went_on_as.remove(before)
}

pub fn noted_before(ctx: &Ctx, now: &str) -> Vec<String> {
    let noted = load_fleet(ctx).went_on_as.into_iter();
    noted.filter(|(_, n)| n == now).map(|(b, _)| b).collect()
}

pub fn old_report_ended(ctx: &Ctx, new: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        if let Some(before) = f.renamed.get_mut(new) {
            before.ended = true;
        }
        Ok(())
    })
}

pub fn reported_as(ctx: &Ctx, name: &str) -> bool {
    let memo = load_memo(ctx);
    memo.published.is_some() && memo.published_as.as_deref() == Some(name)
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
    own_key(ctx, &report_key_path(ctx), "report")
}

fn own_key(ctx: &Ctx, path: &Path, purpose: &str) -> Result<String> {
    let shown = path.to_string_lossy().into_owned();
    let public = PathBuf::from(format!("{shown}.pub"));
    if !ctx.sys.exists(path) {
        agent::make_parent(ctx, path);
        let comment = format!("heimr {purpose} {}", ctx.machine);
        let made = ctx.sys.run(
            "/usr/bin/ssh-keygen",
            &[
                "-q", "-t", "ed25519", "-N", "", "-C", &comment, "-f", &shown,
            ],
        )?;
        need(&made, "ssh-keygen")?;
        agent::keep_out_of_backups(ctx, path);
    }
    let line = match ctx.sys.read(&public)? {
        Some(line) => line,
        None => {
            let derived = ctx.sys.run("/usr/bin/ssh-keygen", &["-y", "-f", &shown])?;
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
    git_net_as(ctx, args, None)
}

fn git_net_as(ctx: &Ctx, args: &[&str], ssh: Option<&str>) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let mut full: Vec<&str> = vec!["-C", &repo];
    full.extend_from_slice(args);
    let mut env = vec![("LC_ALL", "C")];
    env.extend(ssh.map(|command| ("GIT_SSH_COMMAND", command)));
    let run = || ctx.sys.run_env_timeout("git", &full, &env, NETWORK_SECS);
    if args.first() == Some(&"fetch") {
        crate::repo::leftovers::fetching(ctx.sys, &ctx.repo, run)
    } else {
        run()
    }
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

pub(crate) fn head(ctx: &Ctx) -> Option<String> {
    git_text(ctx, &["rev-parse", "HEAD"]).filter(|commit| full_commit(commit))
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

pub(crate) fn full_commit(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn branch_here(ctx: &Ctx) -> Option<String> {
    let short = git_text(ctx, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    if !short.starts_with("heads/") {
        return Some(short).filter(|b| !b.is_empty());
    }
    let whole = git_text(ctx, &["symbolic-ref", "-q", "HEAD"])?;
    whole.strip_prefix("refs/heads/").map(String::from)
}

pub fn remote_name(ctx: &Ctx) -> String {
    branch_here(ctx)
        .and_then(|b| git_text(ctx, &["config", "--get", &format!("branch.{b}.remote")]))
        .filter(|r| !r.is_empty() && r != ".")
        .or_else(|| only_remote(ctx))
        .unwrap_or_else(|| "origin".to_string())
}

pub(crate) fn remotes(ctx: &Ctx) -> Vec<String> {
    git_text(ctx, &["remote"])
        .map(|names| names.lines().map(|n| n.trim().to_string()).collect())
        .unwrap_or_default()
}

fn only_remote(ctx: &Ctx) -> Option<String> {
    match remotes(ctx).as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

pub(crate) struct Source {
    pub(crate) remote: String,
    pub(crate) branch: String,
    spec: String,
    tracking: String,
}

impl Source {
    pub(crate) fn push_spec(&self) -> String {
        format!("HEAD:{}", self.branch)
    }

    pub(crate) fn unknown_there(fetched: &Output) -> bool {
        !fetched.ok() && fetched.stderr.contains("couldn't find remote ref")
    }

    fn followed_before(&self, ctx: &Ctx) -> bool {
        let seen = crate::agent::seen_tips(ctx).unwrap_or_default();
        ref_commit(ctx, &self.tracking).is_some()
            || seen.iter().any(|tip| ref_commit(ctx, tip).is_some())
            || self.came_from_there(ctx)
    }

    fn branches(&self, ctx: &Ctx, only: &[&str]) -> Vec<String> {
        let under = format!("refs/remotes/{}/", self.remote);
        let list = [
            &["for-each-ref", "--format=%(refname)"],
            only,
            &[under.as_str()],
        ]
        .concat();
        let listed = git_text(ctx, &list).unwrap_or_default();
        listed.lines().map(String::from).collect()
    }

    fn came_from_there(&self, ctx: &Ctx) -> bool {
        let related = |name: &String| git(ctx, &["merge-base", "HEAD", name]).is_ok_and(|o| o.ok());
        self.branches(ctx, &[]).iter().any(related)
    }

    fn holds_head(&self, ctx: &Ctx) -> bool {
        !self.branches(ctx, &["--contains", "HEAD"]).is_empty()
    }

    pub(crate) fn name(&self) -> Option<&str> {
        self.branch.strip_prefix("refs/heads/")
    }

    pub(crate) fn waits_for_first_push(&self, ctx: &Ctx, fetched: &Output) -> bool {
        Self::unknown_there(fetched) && !self.followed_before(ctx)
    }

    pub(crate) fn gone(&self, ctx: &Ctx, fetched: &Output) -> Option<String> {
        let known = Self::unknown_there(fetched) && self.followed_before(ctx);
        let name = self.name()?;
        known.then(|| format!("the branch {name} is no longer on {}", self.remote))
    }
}

pub(crate) fn upstream_source(ctx: &Ctx) -> Option<Source> {
    let head = git_text(ctx, &["symbolic-ref", "-q", "HEAD"])?;
    let format = "--format=%(upstream:remotename) %(upstream:remoteref) %(upstream)";
    let line = git_text(ctx, &["for-each-ref", format, &head])?;
    let [remote, branch, tracking] = line.split(' ').collect::<Vec<_>>()[..] else {
        return None;
    };
    (remote != "." && branch.starts_with("refs/heads/")).then(|| Source {
        remote: remote.to_string(),
        branch: branch.to_string(),
        spec: format!("+{branch}:{UPSTREAM}"),
        tracking: tracking.to_string(),
    })
}

pub(crate) fn followed_branch(ctx: &Ctx) -> Option<String> {
    upstream_source(ctx)?.name().map(String::from)
}

pub(crate) enum Unpushed {
    Waiting,
    BranchGone(String),
}

pub(crate) fn unpushed(ctx: &Ctx) -> Option<Unpushed> {
    let source = upstream_source(ctx).filter(|s| !s.holds_head(ctx))?;
    let gone = ref_commit(ctx, &source.tracking).is_none() && source.followed_before(ctx);
    Some(match source.name().filter(|_| gone) {
        Some(name) => Unpushed::BranchGone(format!("{name} is no longer on {}", source.remote)),
        None => Unpushed::Waiting,
    })
}

pub(crate) fn pushed_names(ctx: &Ctx) -> Vec<String> {
    let text = last_pushed(ctx).and_then(|commit| {
        let file = format!("{commit}:./{CONFIG_FILE}");
        git_text(ctx, &["show", &file])
    });
    let doc: Option<toml::Table> = text.and_then(|t| t.parse().ok());
    let machines = doc.as_ref().and_then(|d| d.get("machine")?.as_table());
    machines.map_or_else(Vec::new, |m| m.keys().cloned().collect())
}

pub(crate) fn last_pushed(ctx: &Ctx) -> Option<String> {
    if remotes(ctx).is_empty() {
        return None;
    }
    let source = upstream_source(ctx).filter(|s| !s.holds_head(ctx));
    let commit = match source {
        None => git_text(ctx, &["rev-parse", "HEAD"]),
        Some(s) => {
            let known = ref_commit(ctx, &s.tracking).is_some();
            let there = if known {
                vec![s.tracking]
            } else {
                s.branches(ctx, &[])
            };
            if there.is_empty() {
                return None;
            }
            let shared = ["merge-base", "HEAD"];
            let there = there.iter().map(String::as_str);
            git_text(ctx, &shared.into_iter().chain(there).collect::<Vec<_>>())
        }
    };
    commit.filter(|c| full_commit(c))
}

fn reported_commit(ctx: &Ctx, report: &Report) -> Option<String> {
    let commit = crate::repo::whole_commit(ctx.sys, &ctx.repo, report.commit.as_deref()?)?;
    ref_commit(ctx, &commit)
}

fn holds_pushed(ctx: &Ctx, commit: &str) -> Option<bool> {
    let pushed = last_pushed(ctx)?;
    let held = git(ctx, &["merge-base", "--is-ancestor", &pushed, commit]).ok()?;
    matches!(held.code, 0 | 1).then_some(held.ok())
}

fn fetch_followed(ctx: &Ctx, remote: &str, branch: &str) -> Option<String> {
    let full = format!("refs/heads/{branch}");
    git_text(ctx, &["check-ref-format", &full])?;
    fetch_into(ctx, remote, branch, "refs/heimr/followed").ok()?
}

fn followed_tip(ctx: &Ctx, report: &Report) -> Option<String> {
    let source = upstream_source(ctx)?;
    let tip = fetch_followed(ctx, &source.remote, report.branch.as_ref()?)?;
    Some(reported_commit(ctx, report).unwrap_or(tip))
}

fn other_branch(ctx: &Ctx, report: &Report) -> Option<String> {
    let there = report.branch.as_ref()?;
    followed_branch(ctx).filter(|here| here != there)
}

fn apart(ctx: &Ctx, report: &Report) -> Option<String> {
    let here = other_branch(ctx, report)?;
    let head = git_text(ctx, &["rev-parse", "HEAD"]);
    (head.is_none() || reported_commit(ctx, report) != head).then_some(here)
}

fn compare_with_pushed(ctx: &Ctx, report: &mut Report) {
    if report.behind.as_deref() == Some(agent::NOT_PUSHED) && other_branch(ctx, report).is_some() {
        report.behind = None;
    }
    let unfollowed = report.behind.as_deref() == Some(agent::NO_UPSTREAM);
    if report.behind.is_none() {
        report.apart = apart(ctx, report);
    }
    if !unfollowed && report.apart.is_none() {
        return;
    }
    let commit = reported_commit(ctx, report).or_else(|| followed_tip(ctx, report));
    report.caught_up = commit
        .and_then(|c| holds_pushed(ctx, &c))
        .unwrap_or(!unfollowed);
}

pub(crate) enum Pushed {
    At(String),
    Nowhere(String),
    Unknown,
}

pub(crate) fn pushed_branch(ctx: &Ctx) -> Pushed {
    let Some(branch) = branch_here(ctx) else {
        return Pushed::Unknown;
    };
    let name = remote_name(ctx);
    if !remotes(ctx).contains(&name) {
        return Pushed::Unknown;
    }
    let followed = upstream_source(ctx).map(|s| s.tracking);
    let found = followed
        .into_iter()
        .chain([format!("refs/remotes/{name}/{branch}")])
        .find(|r| ref_commit(ctx, r).is_some());
    found.map_or(Pushed::Nowhere(branch), Pushed::At)
}

pub(crate) fn branches_to_clone(ctx: &Ctx) -> Vec<String> {
    let under = format!("refs/remotes/{}/", remote_name(ctx));
    let listed = git_text(ctx, &["for-each-ref", "--format=%(refname)", &under]);
    let mut branches: Vec<String> = listed
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let default = format!("{under}HEAD");
    if branches.contains(&default) {
        return vec![default];
    }
    let usual = ["main", "master"].map(|b| format!("{under}{b}"));
    branches.sort_by_key(|b| usual.iter().position(|u| u == b).unwrap_or(usual.len()));
    branches
}

pub(crate) fn fetch_args(source: Option<&Source>) -> Vec<&str> {
    let mut args = vec!["fetch", "--quiet", "--no-tags"];
    if let Some(s) = source {
        args.extend([s.remote.as_str(), s.spec.as_str()]);
    }
    args
}

pub(crate) fn settle(ctx: &Ctx, source: Option<&Source>, fetched: Output) -> Result<Output> {
    match source {
        Some(s) if fetched.ok() => git(ctx, &["update-ref", &s.tracking, UPSTREAM]),
        _ => Ok(fetched),
    }
}

fn local_ref(branch: &str) -> String {
    format!("refs/heimr/{branch}")
}

pub fn fetch_branch(ctx: &Ctx, remote: &str, branch: &str) -> Result<Option<String>> {
    fetch_into(ctx, remote, branch, &local_ref(branch))
}

fn agent_ssh(ctx: &Ctx) -> Option<String> {
    let policy = agent::load_policy(ctx).ok()?;
    let ssh = agent::own_ssh_command(ctx, &policy)?;
    (ctx.sys.env_var(agent::GIT_SSH).as_deref() != Some(ssh.as_str())).then_some(ssh)
}

pub fn fetch_requests(ctx: &Ctx, remote: &str) -> Result<Option<String>> {
    let own = fetch_branch(ctx, remote, REQUESTS);
    let settled = match &own {
        Ok(_) => true,
        Err(e) => crate::repo::no_connection(&e.to_string()),
    };
    if settled {
        return own;
    }
    let Some(ssh) = agent_ssh(ctx) else {
        return own;
    };
    let line = Line {
        remote,
        branch: REQUESTS,
        ssh: Some(&ssh),
    };
    fetch_over(ctx, line, &local_ref(REQUESTS)).or(own)
}

fn fetch_reports(ctx: &Ctx, remote: &str, machines: &[String]) -> Result<BTreeMap<String, String>> {
    let Err(together) = fetch_all_reports(ctx, remote, machines) else {
        return Ok(BTreeMap::new());
    };
    let branches: Vec<String> = machines.iter().map(|m| report_branch(m)).collect();
    let Ok(tips) = remote_tips(ctx, remote, &branches) else {
        return Err(together);
    };
    let mut failed = BTreeMap::new();
    for (m, branch) in machines.iter().zip(&branches) {
        let local = report_ref(m);
        let tip = tips.get(branch);
        if tip.is_some() && tip == ref_commit(ctx, &local).as_ref() {
            continue;
        }
        if let Err(e) = fetch_into(ctx, remote, branch, &local) {
            failed.insert(m.clone(), format!("{e:#}"));
        }
    }
    Ok(failed)
}

fn fetch_all_reports(ctx: &Ctx, remote: &str, machines: &[String]) -> Result<()> {
    if machines.is_empty() {
        return Ok(());
    }
    let specs: Vec<String> = machines
        .iter()
        .map(|m| format!("+refs/heads/{}*:{}*", report_branch(m), report_ref(m)))
        .collect();
    let mut args = vec![
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
        "--prune",
        remote,
    ];
    args.extend(specs.iter().map(String::as_str));
    let fetched = git_net(ctx, &args)?;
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

#[derive(Clone, Copy)]
struct Line<'a> {
    remote: &'a str,
    branch: &'a str,
    ssh: Option<&'a str>,
}

fn fetch_into(ctx: &Ctx, remote: &str, branch: &str, local: &str) -> Result<Option<String>> {
    let line = Line {
        remote,
        branch,
        ssh: None,
    };
    fetch_over(ctx, line, local)
}

fn fetch_over(ctx: &Ctx, line: Line, local: &str) -> Result<Option<String>> {
    let Line {
        remote,
        branch,
        ssh,
    } = line;
    let spec = format!("+refs/heads/{branch}:{local}");
    let fetched = git_net_as(
        ctx,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            remote,
            &spec,
        ],
        ssh,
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

const INDEX_BATCH: usize = 200;

fn stored_blobs(ctx: &Ctx, files: &[(String, Vec<u8>)]) -> Result<Vec<String>> {
    let mut known: BTreeMap<&[u8], String> = BTreeMap::new();
    let mut infos = Vec::new();
    for (path, bytes) in files {
        if !known.contains_key(bytes.as_slice()) {
            let blob = git_input(ctx, &["hash-object", "-w", "--stdin"], bytes)?;
            need(&blob, "git hash-object")?;
            known.insert(bytes, trimmed(&blob));
        }
        infos.push(format!("100644,{},{path}", known[bytes.as_slice()]));
    }
    Ok(infos)
}

fn build(ctx: &Ctx, branch: &str, old: Option<&str>, change: &Change) -> Result<Option<String>> {
    let Change {
        files,
        gone,
        message,
    } = *change;
    let shared = old.filter(|_| branch == REQUESTS);
    let index = ctx
        .sys
        .temp_dir()
        .join(format!("heimr-index-{}-{}", std::process::id(), nanos()));
    let index_text = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_text.as_str())];
    let built = (|| -> Result<Option<String>> {
        let read = match shared {
            Some(c) => git_env(ctx, &["read-tree", c], &env)?,
            None => git_env(ctx, &["read-tree", "--empty"], &env)?,
        };
        need(&read, "git read-tree")?;
        let infos = stored_blobs(ctx, files)?;
        for some in infos.chunks(INDEX_BATCH) {
            let mut args = vec!["update-index", "--add", "--replace"];
            args.extend(some.iter().flat_map(|i| ["--cacheinfo", i.as_str()]));
            need(&git_env(ctx, &args, &env)?, "git update-index")?;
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
    let line = Line {
        remote,
        branch,
        ssh: None,
    };
    put_over(ctx, line, files, message)
}

fn put_over(ctx: &Ctx, line: Line, files: &[(String, Vec<u8>)], message: &str) -> Result<()> {
    let change = Change {
        files,
        gone: &[],
        message,
    };
    keep_pushing(ctx, line, None, &mut |old| {
        push_change(ctx, line, old, &change)
    })
}

struct Change<'a> {
    files: &'a [(String, Vec<u8>)],
    gone: &'a [String],
    message: &'a str,
}

type Attempt<'a> = dyn FnMut(Option<&str>) -> Result<Option<String>> + 'a;

fn keep_pushing(
    ctx: &Ctx,
    line: Line,
    mut known: Option<Option<String>>,
    attempt: &mut Attempt,
) -> Result<()> {
    let mut last = String::new();
    for _ in 0..4 {
        let old = match known.take() {
            Some(tip) => tip,
            None => fetch_over(ctx, line, &local_ref(line.branch))?,
        };
        match attempt(old.as_deref())? {
            None => return Ok(()),
            Some(overtaken) => last = overtaken,
        }
    }
    let Line { remote, branch, .. } = line;
    bail!("{branch} on {remote} kept changing while heimr wrote to it: {last}")
}

fn push_change(
    ctx: &Ctx,
    line: Line,
    old: Option<&str>,
    change: &Change,
) -> Result<Option<String>> {
    let Line {
        remote,
        branch,
        ssh,
    } = line;
    if old.is_none() && change.files.is_empty() {
        return Ok(None);
    }
    let Some(commit) = build(ctx, branch, old, change)? else {
        return Ok(None);
    };
    let lease = format!(
        "--force-with-lease=refs/heads/{branch}:{}",
        old.unwrap_or("")
    );
    let target = format!("{commit}:refs/heads/{branch}");
    let args = ["push", "--quiet", &lease, remote, &target];
    let pushed = git_net_as(ctx, &args, ssh)
        .map_err(|e| Broke(format!("git push of {branch} to {remote} failed: {e:#}")))?;
    if pushed.ok() {
        let _ = git(ctx, &["update-ref", &local_ref(branch), &commit]);
        return Ok(None);
    }
    let said = first_line(&pushed.stderr);
    if pushed.stderr.contains("stale info") {
        return Ok(Some(said));
    }
    if ["non-fast-forward", "fetch first", "denying", "protected"]
        .iter()
        .any(|w| pushed.stderr.contains(w))
    {
        bail!("{remote} does not let heimr replace the branch {branch}; allow force pushes for the branch {REQUESTS} and the branches under {REPORTS}/: {said}");
    }
    let why = format!("git push of {branch} to {remote} failed: {said}");
    if pushed.stderr.contains("rejected]") || never_connected(&pushed.stderr) {
        bail!(why);
    }
    Err(Broke(why).into())
}

#[derive(Debug)]
struct Broke(String);

impl std::fmt::Display for Broke {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Broke {}

pub(crate) fn never_connected(stderr: &str) -> bool {
    [
        "connect to host ",
        "Could not resolve host",
        "Failed to connect to ",
        "Permission denied (",
        "Host key verification failed",
    ]
    .iter()
    .any(|why| stderr.contains(why))
}

pub fn reports_as(ctx: &Ctx) -> String {
    published_name(ctx, &load_memo(ctx))
}

fn published_name(ctx: &Ctx, memo: &Memo) -> String {
    memo.published_as
        .clone()
        .or_else(|| agent::runs_as(ctx))
        .unwrap_or_else(|| ctx.machine.clone())
}

pub fn speaks(ctx: &Ctx) -> bool {
    !matches!(load_grant(ctx), Ok(None)) || load_memo(ctx).published.is_some()
}

pub fn may_speak_as(ctx: &Ctx, state: &State, name: &str) -> bool {
    let tip = || remote_tip(ctx, &remote_name(ctx), &report_branch(name));
    let known = |tip: Option<String>| tip.is_none() || tip == load_memo(ctx).published_commit;
    !speaks(ctx) || (is_the_noted_mac(ctx, state) && tip().is_ok_and(known))
}

pub fn end_grant(ctx: &Ctx) -> Result<bool> {
    let had = ctx.sys.remove(&grant_path(ctx))?;
    if had {
        log(ctx, "switched off");
    }
    Ok(had)
}

pub fn leave(ctx: &Ctx, going: &[&Ctx]) {
    authorized::close_along(ctx);
    remove_poll_along(ctx, going);
    take_back(ctx, reports_as(ctx));
}

pub fn report_left(ctx: &Ctx) -> Option<String> {
    let memo = load_memo(ctx);
    memo.published.as_ref()?;
    Some(published_name(ctx, &memo))
}

pub fn take_back(ctx: &Ctx, name: String) {
    let mut memo = load_memo(ctx);
    let lost = memo_is_lost(ctx) && ctx.sys.exists(&report_key_public(ctx));
    if memo.published.is_none() && !lost {
        return;
    }
    let spinner = ui::Spinner::start("Taking this Mac's report out of the repository");
    if lost {
        if !holds_report_of(ctx, &name) {
            return;
        }
        memo = memo_from_now();
    }
    memo.published.get_or_insert_with(String::new);
    memo.published_as = Some(name);
    let answer = memo.last.clone().filter(|a| a.outcome != INTERRUPTED);
    withdraw(ctx, &mut memo, answer);
    spinner.stop();
    if let Err(e) = save_memo(ctx, &memo) {
        ui::warn(&format!("{e:#}"));
    }
}

fn forget_published(memo: &mut Memo) {
    memo.published = None;
    memo.published_as = None;
    memo.published_at = 0;
    memo.published_commit = None;
    memo.publish_error = None;
}

pub fn give_up_last_report(ctx: &Ctx) -> Result<()> {
    let mut memo = load_memo(ctx);
    if memo.published.is_none() {
        return Ok(());
    }
    forget_published(&mut memo);
    save_memo(ctx, &memo)
}

fn put_last_report(
    ctx: &Ctx,
    remote: &str,
    (name, published): (&str, Option<&str>),
    files: &[(String, Vec<u8>)],
) -> Result<bool> {
    let branch = report_branch(name);
    let change = Change {
        files,
        gone: &[],
        message: &format!("heimr: {name} stopped reporting"),
    };
    let put = |line: Line| {
        let mut left = true;
        keep_pushing(ctx, line, None, &mut |tip| {
            let newer = tip.filter(|tip| Some(*tip) != published);
            left = newer.is_none_or(|tip| is_own_report(ctx, tip, name) != Some(false));
            if !left {
                return Ok(None);
            }
            push_change(ctx, line, tip, &change)
        })
        .map(|()| left)
    };
    let own = put(Line {
        remote,
        branch: &branch,
        ssh: None,
    });
    if own.is_ok() {
        return own;
    }
    let Some(ssh) = agent_ssh(ctx) else {
        return own;
    };
    put(Line {
        remote,
        branch: &branch,
        ssh: Some(&ssh),
    })
    .or(own)
}

fn is_on_other_hardware(ctx: &Ctx) -> bool {
    let state = State::load(ctx.sys, &ctx.state_path);
    state.is_ok_and(|state| stopped_here(ctx, &state).is_some())
}

fn withdraw(ctx: &Ctx, memo: &mut Memo, answer: Option<Answer>) {
    if is_on_other_hardware(ctx) {
        ui::note("heimr leaves the last report in the repository unchanged, because it noted that report on other hardware");
        return forget_published(memo);
    }
    let remote = remote_name(ctx);
    let name = published_name(ctx, memo);
    let known = (name.as_str(), memo.published_commit.as_deref());
    let counted = memo.counted.clone();
    let stored = last_report(ctx, &name, answer, memo)
        .map(|r| Report {
            counted: counted.map(shortened),
            taken: Some(highest_taken(memo)),
            ..r
        })
        .and_then(|r| signed_report(ctx, &r))
        .and_then(|files| put_last_report(ctx, &remote, known, &files));
    match stored {
        Ok(left) => {
            if !left {
                ui::warn(&format!(
                    "the report of {name} in the repository is signed with another key, so heimr leaves it there and writes no last report over it; if no other Mac is called {name}, it was put there by another person"
                ));
            }
            forget_published(memo);
        }
        Err(e) => {
            ui::warn(&format!(
                "the last report remains in the repository for now: {e:#}"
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
    let delivery = Delivery {
        way: Way::Repository,
        payload,
        signature,
    };
    take(ctx, (grant, mode), memo, &delivery)
}

fn take(
    ctx: &Ctx,
    allowed: (&Grant, Mode),
    memo: &mut Memo,
    delivery: &Delivery,
) -> Result<Option<Incoming>> {
    let mut said = Vec::new();
    let checked = check_request(ctx, allowed, memo, delivery, &mut said);
    said.iter().for_each(|line| log(ctx, line));
    checked
}

fn check_request(
    ctx: &Ctx,
    (grant, mode): (&Grant, Mode),
    memo: &mut Memo,
    delivery: &Delivery,
    said: &mut Vec<String>,
) -> Result<Option<Incoming>> {
    let payload = delivery.payload.as_slice();
    let sent = digest(&[payload]);
    let from_repository = delivery.way == Way::Repository;
    if memo.knows(&sent) {
        if from_repository {
            memo.keep(delivery.way, &sent);
        }
        return Ok(None);
    }
    let unsigned = delivery.signature.is_empty();
    let checked = if unsigned {
        None
    } else {
        verify(ctx, grant, payload, &delivery.signature)?
    };
    memo.keep(delivery.way, &sent);
    let Some(signer) = checked else {
        let why = if unsigned {
            "it carries no signature"
        } else {
            "it is not signed by a key this Mac allows"
        };
        return Ok(Some(early_refusal(payload, "", why.into(), sent)));
    };
    let req = match parse_request(payload) {
        Ok(r) => r,
        Err(reason) => return Ok(Some(early_refusal(payload, &signer, reason, sent))),
    };
    if !from_repository && memo.waits_for(&sent) {
        return Ok(Some(refusal(req, signer, WAITS_THERE.into(), sent)));
    }
    let newer = memo.put_off_before(&req) && req.seq <= latest_number();
    if from_repository && newer && req.machines.contains(&ctx.machine) {
        memo.put_off = None;
    }
    Ok(take_request(
        ctx,
        memo,
        (grant, mode),
        (req, signer, sent),
        said,
    ))
}

fn take_request(
    ctx: &Ctx,
    memo: &mut Memo,
    (grant, mode): (&Grant, Mode),
    (req, signer, sent): (Request, String, String),
    said: &mut Vec<String>,
) -> Option<Incoming> {
    let now = agent::now();
    memo.refused.retain(|_, until| *until > now);
    if memo.refused.contains_key(&sent) {
        return Some(refusal(
            req,
            signer,
            "this Mac refused it before because of its number; send a new request".into(),
            sent,
        ));
    }
    if req.seq > latest_number() {
        memo.refused.insert(sent.clone(), req.expires);
        return Some(refusal(
            req,
            signer,
            "its number lies in the future; check the clocks of both Macs".into(),
            sent,
        ));
    }
    let put_off = memo.waits_for(&sent);
    if let Some(why) = came_late(ctx, memo, &req).filter(|_| !put_off) {
        said.push(format!(
            "refused request {} ({}) from {signer}: request {} came first",
            req.seq, req.command, memo.seq
        ));
        return Some(refusal(req, signer, why, sent));
    }
    if !req.machines.contains(&ctx.machine) {
        let mut why = format!("it is meant for {}", req.machines.join(", "));
        if let [name] = &req.machines[..] {
            why = format!(
                "{why}, and that Mac uses the name {me}; if {name} is its new name, run heimr sync and {} there",
                crate::machines::rename::follow_command(&ctx.machine, name),
                me = ctx.machine
            );
        }
        return Some(refusal(req, signer, why, sent));
    }
    if req.seq > memo.seq {
        memo.seq = req.seq;
        memo.taken = Some(req.seq);
    }
    if put_off {
        memo.put_off = None;
    }
    if grant.granted > 0 && req.issued.saturating_add(SKEW) < grant.granted {
        let mut why = "it was signed before this Mac allowed remote requests".to_string();
        if grant.granted > latest_time() {
            why = format!("{why}: {}", wrong_start(ctx));
        }
        return Some(refusal(req, signer, why, sent));
    }
    Some(match request_reason(&req, mode, now) {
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

const WAITS_THERE: &str =
    "it already waits in the repository for its commit, and that Mac runs it from there";

const WRONG_START: &str = "this Mac counts requests from a time its clock has not reached, because the clock was ahead when the count began";

fn wrong_start(ctx: &Ctx) -> String {
    format!(
        "{WRONG_START}; heimr remote setup on {} starts it again",
        ctx.machine
    )
}

fn latest_time() -> u64 {
    agent::now().saturating_add(SKEW)
}

fn latest_number() -> u64 {
    latest_time().saturating_mul(1000)
}

fn highest_taken(memo: &Memo) -> u64 {
    memo.taken.unwrap_or_else(|| {
        let answered = memo.last.as_ref().is_some_and(|a| a.seq == memo.seq);
        let from_the_clock = memo.handled.is_none() || (memo.seq.is_multiple_of(1000) && !answered);
        if from_the_clock {
            0
        } else {
            memo.seq
        }
    })
}

fn count_is_ahead(memo: &Memo) -> bool {
    memo.seq > latest_number() && memo.seq > highest_taken(memo)
}

pub(crate) fn started_ahead(ctx: &Ctx, grant: &Grant) -> bool {
    grant.granted > latest_time() || count_is_ahead(&load_memo(ctx))
}

fn came_late(ctx: &Ctx, memo: &Memo, req: &Request) -> Option<String> {
    if req.seq > memo.seq {
        return None;
    }
    if count_is_ahead(memo) {
        return Some(wrong_start(ctx));
    }
    let late = format!(
        "its number is not higher than that of the last request this Mac took ({})",
        memo.seq
    );
    if memo.seq > now_ms() {
        return Some(format!(
            "{late}, which came from a Mac whose clock is ahead; a new request works after {}",
            agent::local_time(memo.seq / 1000 + 60)
        ));
    }
    Some(format!(
        "{late}; either the request was sent again, another request came first, or the clock on the Mac that sent it ({}) is behind; if that clock is right, send a new request",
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
    serde_json::from_slice(payload).map_err(|e| match loose["command"].as_str() {
        Some(command) if Mode::needed(command).is_none() => unknown_command(command),
        _ => format!("it does not parse: {e}"),
    })
}

fn unknown_command(command: &str) -> String {
    format!(
        "{:?} is not a request heimr knows; this is heimr {}, and a newer one may know it",
        ui::foreign(command, 40),
        env!("CARGO_PKG_VERSION")
    )
}

fn request_reason(req: &Request, mode: Mode, now: u64) -> Option<String> {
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
        return Some(unknown_command(&req.command));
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
    if bound_to_commit(&req.command) && req.at.is_none() {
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
        "plan" => plan_answer(ctx, state, terms.ground.rows, &mut a),
        "doctor" => doctor_answer(ctx, &mut a),
        "apply" => apply_answer(ctx, state, &req, terms, &mut a),
        "undo" => undo_answer(ctx, state, &req, terms, &mut a),
        _ => upgrade_answer(ctx, state, &req, terms, &mut a),
    };
    if let Err(e) = ran {
        a.outcome = "failed".into();
        a.reason = Some(crate::config::without_source(&e));
    }
    a
}

fn may_change(ground: &Ground) -> Option<String> {
    if !ground.may_apply {
        return Some("this agent run only plans and reports (agent run --no-apply)".into());
    }
    (!ground.trusted).then(|| {
        "the repository here did not pass the agent's checks; its report shows the reason"
            .to_string()
    })
}

fn ready(ctx: &Ctx, req: &Request, ground: &Ground, needs_signed: bool) -> Result<Option<String>> {
    if let Some(why) = may_change(ground) {
        return Ok(Some(why));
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
    if let Some(work) = ground.unfinished {
        return Ok(Some(work.refusal()));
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

fn plan_answer(
    ctx: &Ctx,
    state: &mut State,
    known: Option<&[commands::Row]>,
    a: &mut Answer,
) -> Result<()> {
    a.at = git_text(ctx, &["rev-parse", "HEAD"]);
    let read;
    let rows = match known {
        Some(rows) => rows,
        None => {
            read = commands::collect(ctx, state, None, None)?;
            commands::remember_here(ctx, &read, state);
            &read
        }
    };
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
    a.waits = agent::login_needed(ctx)
        && (req.areas.is_empty()
            || req
                .areas
                .iter()
                .any(|x| AreaKind::parse(x).is_some_and(AreaKind::needs_session)));
    let at = req.at.clone().unwrap_or_default();
    let scope = Scope::new(mode, grant, req, ground);
    let rows = commands::collect(ctx, state, None, None)?;
    commands::remember_here(ctx, &rows, state);
    let earlier = commands::earlier_runs(ctx, (&at, &req.areas), &rows);
    if journal::commit_taken_back(ctx, &at) {
        a.left.extend(scope.taken_back(state, &rows));
    }
    let sel = scope.applicable(ctx, &rows, req, a);
    let taken = sel.iter().map(|r| r.entry.key()).collect();
    let mut differ = earlier.differ_beside(&taken);
    a.earlier = earlier.held;
    if sel.is_empty() {
        a.lines.push("nothing to apply".into());
        note_differing(a, &differ);
        return Ok(());
    }
    if sel.iter().any(|r| r.entry.area() == AreaKind::Packages) {
        let _ = ctx.sys.run(crate::runner::SUDO, &["-k"]);
    }
    let by = journal::Origin::Remote(Some(req.by.clone()));
    let _recording = journal::begin_at(ctx, by, Some(at));
    let applied = commands::apply_selected(ctx, state, &sel, false)?;
    a.run = journal::being_recorded();
    if sel.iter().any(|r| r.entry.area() == AreaKind::Packages) {
        crate::areas::packages::keep_formulae(ctx, &ctx.desired.formulae);
    }
    let written = commands::written(ctx, state, &sel, &applied.keys)?;
    let missing = sel.len().saturating_sub(written.count());
    a.applied = written.held;
    differ.splice(0..0, written.differ);
    a.lines.extend(applied.notes);
    if !applied.failed.is_empty() || missing > 0 {
        a.outcome = "failed".into();
        a.lines.extend(applied.failed);
        a.reason = Some(format!(
            "{} could not be applied",
            n(missing.max(1), "entry", "entries")
        ));
    }
    note_differing(a, &differ);
    Ok(())
}

fn note_differing(a: &mut Answer, labels: &[String]) {
    if labels.is_empty() {
        return;
    }
    a.outcome = "failed".into();
    let why = a.reason.iter().cloned();
    let why = why.chain([commands::still_differ(labels)]);
    a.reason = Some(why.collect::<Vec<_>>().join("; "));
}

fn undo_answer(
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
    let Some(run) = req.runs.get(&ctx.machine).copied() else {
        refuse(a, "it does not name the run to revert on this Mac".into());
        return Ok(());
    };
    a.run = Some(run);
    if let Some(why) = may_change(ground) {
        refuse(a, why);
        return Ok(());
    }
    let scope = Scope::new(mode, grant, req, ground);
    let packages = AreaKind::Packages;
    let asked = req.areas.iter().any(|x| x == packages.name());
    let removes = asked && scope.allowed.contains(&packages);
    if removes {
        let _ = ctx.sys.run(crate::runner::SUDO, &["-k"]);
    }
    let mut areas: Vec<AreaKind> = req
        .areas
        .iter()
        .filter_map(|x| AreaKind::parse(x))
        .collect();
    if mode_areas(Mode::Manage).iter().all(|a| areas.contains(a)) {
        areas.clear();
    }
    let taken = commands::undo_from_afar(
        ctx,
        state,
        &commands::FromAfar {
            run,
            areas: &areas,
            packages: removes,
            asked: &load_memo(ctx).taken_back,
            stays: &|put| scope.undo_leaves(ctx, put),
        },
    )?;
    let why = scope.area_kept(packages).filter(|_| asked);
    undo_results(taken, why, a);
    Ok(())
}

pub const NOTHING_TO_UNDO: &str = "nothing to take back";

fn undo_results(taken: commands::TakenBack, packages_stay: Option<String>, a: &mut Answer) {
    if let Some(why) = taken.refused {
        refuse(a, why);
        return;
    }
    let missing = taken.tried.saturating_sub(taken.back.len());
    a.applied = taken.back;
    a.left = taken.left;
    match packages_stay {
        Some(why) => a
            .left
            .extend(taken.packages.iter().map(|p| format!("{why}: {p}"))),
        None if !taken.packages.is_empty() => a.lines.push(format!(
            "{} that run installed {}; fleet undo --packages removes what mode manage allows",
            n(taken.packages.len(), "package", "packages"),
            if taken.packages.len() == 1 {
                "remains"
            } else {
                "remain"
            }
        )),
        None => {}
    }
    if taken.elsewhere > 0 {
        a.lines.push(format!(
            "{} of that run in other areas not reverted",
            n(taken.elsewhere, "change", "changes")
        ));
    }
    if a.applied.is_empty() && missing == 0 {
        a.lines.insert(0, NOTHING_TO_UNDO.into());
    }
    a.lines.extend(taken.notes);
    if !taken.failed.is_empty() || missing > 0 {
        a.outcome = "failed".into();
        a.lines.extend(taken.failed);
        a.reason = Some(format!(
            "{} could not be reverted",
            n(missing.max(1), "change", "changes")
        ));
    }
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
        let mut left: Vec<(&Row, String)> = Vec::new();
        for r in rows {
            if matches!(
                r.status,
                Status::InSync | Status::Capture | Status::Unmanaged
            ) {
                continue;
            }
            match self.left_because(ctx, r, req) {
                Some(why) => left.push((r, why)),
                None => sel.push(r),
            }
        }
        let comes_along = commands::comes_along(&sel);
        a.left.extend(
            left.iter()
                .filter(|(r, _)| !comes_along(&r.entry))
                .map(|(r, why)| format!("{why}: {}", r.entry.label)),
        );
        sel
    }

    fn taken_back(&self, state: &State, rows: &[Row]) -> Vec<String> {
        commands::taken_back(state, rows)
            .filter(|r| self.allowed.contains(&r.entry.area()))
            .map(|r| taken_back_there(&r.entry.label))
            .collect()
    }

    fn reloads_unasked(&self, ctx: &Ctx, e: &Entry) -> bool {
        let EntryId::File(rel) = &e.id else {
            return false;
        };
        let label = launchd::label_at(rel);
        !self.allowed.contains(&AreaKind::Services)
            && ctx.is_managed(AreaKind::Services)
            && label.is_some_and(|l| ctx.desired.services_agents.iter().any(|a| a == l))
    }

    fn left_because(&self, ctx: &Ctx, r: &Row, req: &Request) -> Option<String> {
        let why = match r.status {
            Status::New if !req.new => NEW_THERE,
            Status::Conflict => CHANGED_THERE,
            Status::Unreadable if r.entry.unreadable == Some(Unreadable::LeftAlone) => {
                r.entry.note.as_deref().unwrap_or("left unchanged")
            }
            Status::Unreadable => NOT_READABLE,
            _ if !self.allowed.contains(&r.entry.area()) => return self.area_kept(r.entry.area()),
            _ if self.mode < Mode::Manage && agent::is_held(ctx, self.policy, &r.entry) => {
                HELD_FOR_A_PERSON
            }
            _ if self.reloads_unasked(ctx, &r.entry) => OF_A_SERVICE,
            _ if r.entry.needs_root => "needs administrator rights",
            _ if areas::default_apps::asks(&r.entry) => areas::default_apps::AT_THE_SCREEN,
            _ => return None,
        };
        Some(why.to_string())
    }

    fn area_kept(&self, area: AreaKind) -> Option<String> {
        if self.allowed.contains(&area) {
            return None;
        }
        Some(if self.granted.contains(&area) {
            NEEDS_SIGNATURE.into()
        } else {
            format!("{area}{AREA_KEPT}")
        })
    }

    fn undo_leaves(&self, ctx: &Ctx, put: &PutBack) -> Option<String> {
        if let Some(why) = self.area_kept(put.entry.area()) {
            return Some(why);
        }
        if agent::waits_for_session(ctx, &put.entry) {
            return Some("waits until a user is logged in at the screen".into());
        }
        if self.mode < Mode::Manage && agent::undo_is_held(ctx, self.policy, put) {
            return Some(HELD_FOR_A_PERSON.to_string());
        }
        if self.reloads_unasked(ctx, &put.entry) {
            return Some(OF_A_SERVICE.to_string());
        }
        let asks = areas::default_apps::asks(&put.entry);
        asks.then(|| areas::default_apps::AT_THE_SCREEN.to_string())
    }
}

const OF_A_SERVICE: &str = "it belongs to a service, and services are not allowed here";
const HELD_FOR_A_PERSON: &str = "held for a person at this Mac";
const NEW_THERE: &str = "new, fleet apply --new takes it";
const CHANGED_THERE: &str = "changed on this Mac too";
const NOT_READABLE: &str = "not readable on this Mac";
const AREA_KEPT: &str = " is not allowed here";
const NEEDS_SIGNATURE: &str = "needs a commit signed by a key this Mac allows";
const TAKEN_BACK_THERE: &str = "taken back there with heimr undo";

pub(crate) fn left_undecided(line: &str) -> bool {
    let undecided = [
        NEW_THERE,
        CHANGED_THERE,
        NOT_READABLE,
        NEEDS_SIGNATURE,
        TAKEN_BACK_THERE,
        HELD_FOR_A_PERSON,
        OF_A_SERVICE,
    ];
    let starts = |why: &&str| line.strip_prefix(*why).is_some_and(|l| l.starts_with(": "));
    undecided.iter().any(starts) || left_in_kept_area(line).is_some()
}

pub(crate) fn left_in_kept_area(line: &str) -> Option<AreaKind> {
    let (why, _) = line.split_once(": ")?;
    AreaKind::parse(why.strip_suffix(AREA_KEPT)?)
}

pub(crate) fn left_new(line: &str) -> Option<&str> {
    line.strip_prefix(NEW_THERE)?.strip_prefix(": ")
}

pub(crate) fn taken_back_there(label: &str) -> String {
    format!("{TAKEN_BACK_THERE}: {label}")
}

pub(crate) fn left_taken_back(line: &str) -> bool {
    line.starts_with(TAKEN_BACK_THERE)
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
    a.left
        .extend(after.kept.iter().map(|x| format!("left unchanged: {x}")));
    if let Some(why) = &done.heimr {
        a.lines.push(format!("heimr itself was not updated: {why}"));
    }
    a.lines.extend(done.waiting.iter().cloned());
    if done.password > 0 {
        a.lines.push(format!(
            "{} {} administrator rights, so {} for heimr upgrade by a user at that Mac",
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
        let what = if a.command == "undo" {
            "reverted"
        } else {
            "applied"
        };
        text.push_str(&format!(", {} {what}", a.applied.len()));
    }
    clean(&text)
}

pub fn typed_here(text: &str) -> String {
    ["heimr remote setup", "heimr agent status"]
        .iter()
        .fold(text.to_string(), |text, command| {
            ui::as_typed(&text, command)
        })
}

pub(crate) fn log(ctx: &Ctx, text: &str) {
    let path = agent::settled_log(ctx, LOG);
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

pub(crate) fn left_unnamed(list: &[String]) -> usize {
    let last = list.last().and_then(|l| l.strip_prefix("and "));
    let more = last.and_then(|l| l.strip_suffix(" more"));
    more.and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn shortened(mut answer: Answer) -> Answer {
    for list in [&mut answer.applied, &mut answer.left, &mut answer.lines] {
        shorten(list);
    }
    answer
}

fn ready_to_sign(ctx: &Ctx, report: &Report) -> Result<Report> {
    let mut report = report.clone();
    report.key = Some(report_key(ctx)?);
    shorten(&mut report.waiting);
    shorten(&mut report.unread);
    shorten(&mut report.notes);
    report.answer = report.answer.map(shortened);
    report.counted = report.counted.map(shortened);
    Ok(report)
}

pub fn publish(ctx: &Ctx, report: &Report, memo: &mut Memo) {
    let report = match ready_to_sign(ctx, report) {
        Ok(r) => r,
        Err(e) => return publish_failed(memo, "the report could not be signed", &e),
    };
    let mut substance = report.clone();
    substance.at = 0;
    let seen = digest(&[&serde_json::to_vec(&substance).unwrap_or_default()]);
    let now = agent::now();
    let remote = remote_name(ctx);
    let branch = report_branch(&ctx.machine);
    let renewed = agent::within(memo.published_at, now, HEARTBEAT);
    if memo.published.as_deref() == Some(seen.as_str()) && renewed {
        match remote_tip(ctx, &remote, &branch) {
            Ok(tip) if tip.is_some() && tip == memo.published_commit => {
                memo.publish_error = None;
                return;
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
    let files = match signed_report(ctx, &report) {
        Ok(f) => f,
        Err(e) => return publish_failed(memo, "the report could not be signed", &e),
    };
    match put_files(
        ctx,
        &remote,
        &branch,
        &files,
        &format!("heimr: report from {}", ctx.machine),
    ) {
        Ok(()) => {
            memo.published = Some(seen);
            memo.published_as = Some(ctx.machine.clone());
            memo.published_at = now;
            memo.published_commit = ref_commit(ctx, &local_ref(&branch));
            memo.publish_error = None;
        }
        Err(e) => publish_failed(memo, "the report did not reach the repository", &e),
    }
}

fn remote_tip(ctx: &Ctx, remote: &str, branch: &str) -> Result<Option<String>> {
    Ok(remote_tips(ctx, remote, &[branch.to_string()])?.remove(branch))
}

fn remote_tips(ctx: &Ctx, remote: &str, branches: &[String]) -> Result<BTreeMap<String, String>> {
    let mut tips = listed_tips(ctx, remote, branches)?;
    tips.retain(|branch, _| branches.contains(branch));
    Ok(tips)
}

fn listed_tips(ctx: &Ctx, remote: &str, branches: &[String]) -> Result<BTreeMap<String, String>> {
    let wanted: Vec<String> = branches.iter().map(|b| format!("refs/heads/{b}")).collect();
    let mut args = vec!["ls-remote", remote];
    args.extend(wanted.iter().map(String::as_str));
    let listed = git_net(ctx, &args)?;
    if !listed.ok() {
        bail!(
            "git ls-remote {remote} failed: {}",
            first_line(&listed.stderr)
        );
    }
    Ok(listed
        .stdout_str()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(tip, name)| Some((name.strip_prefix("refs/heads/")?, tip)))
        .map(|(branch, tip)| (branch.to_string(), tip.to_string()))
        .collect())
}

fn signed_report(ctx: &Ctx, report: &Report) -> Result<Vec<(String, Vec<u8>)>> {
    let mut body =
        agent::without_credentials(&serde_json::to_string_pretty(report).unwrap_or_default())
            .into_bytes();
    body.push(b'\n');
    let signature = sign_report(ctx, &body)?;
    Ok(vec![
        (report_path(&report.machine), body),
        (report_signature_path(&report.machine), signature),
    ])
}

fn undone_runs(ctx: &Ctx, memo: &Memo) -> Option<agent::LastRun> {
    let taken = commands::undone(ctx, &memo.taken_back);
    (!taken.is_empty()).then(|| agent::LastRun {
        taken,
        ..Default::default()
    })
}

fn last_report(ctx: &Ctx, name: &str, answer: Option<Answer>, memo: &Memo) -> Result<Report> {
    Ok(Report {
        machine: name.to_string(),
        at: agent::now(),
        ok: true,
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: Some(Mode::Off.name().to_string()),
        answer: answer.map(shortened),
        undo: undone_runs(ctx, memo),
        key: Some(report_key(ctx)?),
        ..Default::default()
    })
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
    pub behind: Option<String>,
    pub unfetched: Option<String>,
    pub started: u64,
    pub direct: Option<String>,
    pub replaced: Option<PutOff>,
}

const ON_ITS_WAY: u64 = 600;

enum Commit {
    Settled,
    OnItsWay,
    CutOff(String),
}

fn wanted_commit(ctx: &Ctx, req: &Request, behind: Option<&str>) -> Commit {
    let Some(at) = req.at.as_deref().filter(|_| bound_to_commit(&req.command)) else {
        return Commit::Settled;
    };
    let named = format!("{at}^{{commit}}");
    let unknown = git(ctx, &["cat-file", "-e", &named]).is_ok_and(|o| o.code == 128);
    let elsewhere = || git_text(ctx, &["rev-parse", "HEAD"]).is_some_and(|head| head != at);
    match behind {
        Some(agent::NOT_PUSHED) if !unknown => {
            if ref_commit(ctx, UPSTREAM).as_deref() == Some(at) && elsewhere() {
                Commit::CutOff(format!(
                    "{} has commits that are not pushed, so it is not at commit {}; run heimr commit --push there, and then heimr sync on the Mac that asks",
                    ctx.machine,
                    short(at)
                ))
            } else {
                Commit::Settled
            }
        }
        Some(why) if unknown || elsewhere() => Commit::CutOff(format!(
            "commit {} does not arrive on {}: {why}",
            short(at),
            ctx.machine
        )),
        None if unknown && agent::now().saturating_sub(req.issued) < ON_ITS_WAY => Commit::OnItsWay,
        _ => Commit::Settled,
    }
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
            Ok(_) if grant.is_some() && !ctx.sys.exists(&memo_path(ctx)) => {
                notes.push("the remote state is missing; heimr starts it again and counts every older request as taken".into());
                log(
                    ctx,
                    "the remote state was missing and has been started again",
                );
                memo_from_now()
            }
            Ok(m) => m,
            Err(e) => {
                notes.push(format!(
                    "{e:#}; heimr resets it and counts every older request as taken"
                ));
                log(ctx, "the remote state was damaged and has been reset");
                memo_from_now()
            }
        };
        Run {
            grant,
            mode,
            memo,
            fresh: None,
            behind: None,
            unfetched: None,
            started: agent::now(),
            direct: None,
            replaced: None,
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
        let Some(grant) = self.allowed_now(ctx) else {
            return Ok(false);
        };
        let before = highest_taken(&self.memo);
        let picked = self.look_in_repository(ctx, &grant);
        let Some(incoming) = self.or_look_in_inbox(ctx, &grant, picked)? else {
            return Ok(false);
        };
        let used_up = self.used_up(&incoming, before);
        let answer = answer(ctx, state, incoming, Terms::new(self.mode, &grant, ground));
        self.record(ctx, answer, used_up);
        save_memo(ctx, &self.memo)?;
        Ok(true)
    }

    fn used_up(&self, incoming: &Incoming, before: u64) -> bool {
        matches!(incoming, Incoming::Accepted { .. }) || highest_taken(&self.memo) > before
    }

    fn allowed_now(&mut self, ctx: &Ctx) -> Option<Grant> {
        self.reread(ctx);
        self.grant.clone().filter(|_| self.mode != Mode::Off)
    }

    fn look_in_repository(&mut self, ctx: &Ctx, grant: &Grant) -> Result<Option<Incoming>> {
        let before = self.memo.clone();
        let mut picked = self.pick_up_here(ctx, grant);
        if let Ok(Some(Incoming::Accepted {
            req,
            signer,
            digest,
        })) = &picked
        {
            match wanted_commit(ctx, req, self.behind.as_deref()) {
                Commit::Settled => {}
                Commit::OnItsWay => {
                    self.memo = Memo {
                        requests: None,
                        put_off: Some(PutOff {
                            digest: digest.clone(),
                            seq: req.seq,
                            command: req.command.clone(),
                            issued: req.issued,
                        }),
                        ..before
                    };
                    save_memo(ctx, &self.memo)?;
                    return Ok(None);
                }
                Commit::CutOff(why) => {
                    let (signer, digest) = (signer.clone(), digest.clone());
                    picked = Ok(Some(refusal(req.clone(), signer, why, digest)));
                }
            }
        }
        self.save_taken(ctx, picked.as_ref().ok().and_then(Option::as_ref))?;
        picked
    }

    fn pick_up_here(&mut self, ctx: &Ctx, grant: &Grant) -> Result<Option<Incoming>> {
        let waited = self.memo.put_off.clone();
        let picked = pick_up(ctx, grant, self.mode, &mut self.memo);
        let ended = waited.filter(|w| {
            self.memo.put_off.is_none() && self.memo.handled.as_ref() != Some(&w.digest)
        });
        self.note_replaced(ctx, ended);
        picked
    }

    fn replace_waiting(&mut self, ctx: &Ctx, req: &Request) {
        if lasting(&req.command) && self.memo.put_off_before(req) {
            let ended = self.memo.put_off.take();
            self.memo.handled = ended.as_ref().map(|w| w.digest.clone());
            self.note_replaced(ctx, ended);
        }
    }

    fn note_replaced(&mut self, ctx: &Ctx, ended: Option<PutOff>) {
        if let Some(w) = ended {
            log(
                ctx,
                &format!(
                    "request {} {}: replaced by a newer request before its commit arrived",
                    w.seq, w.command
                ),
            );
            self.replaced = Some(w);
        }
    }

    fn save_taken(&mut self, ctx: &Ctx, picked: Option<&Incoming>) -> Result<()> {
        if let Some(Incoming::Accepted {
            req,
            signer,
            digest,
        }) = picked
        {
            let cut_off = interrupted(req, signer, digest);
            self.memo.note_answer(&cut_off, true);
        }
        save_memo(ctx, &self.memo)
    }

    fn or_look_in_inbox(
        &mut self,
        ctx: &Ctx,
        grant: &Grant,
        picked: Result<Option<Incoming>>,
    ) -> Result<Option<Incoming>> {
        if matches!(picked, Ok(Some(_))) {
            return picked;
        }
        let Some(incoming) = self.look_in_inbox(ctx, grant)? else {
            return picked;
        };
        if let Err(e) = picked {
            log(
                ctx,
                &format!("the requests in the repository could not be read: {e:#}"),
            );
        }
        Ok(Some(incoming))
    }

    fn look_in_inbox(&mut self, ctx: &Ctx, grant: &Grant) -> Result<Option<Incoming>> {
        let Some(delivery) = direct::waiting(ctx, self.started) else {
            return Ok(None);
        };
        let sent = digest(&[&delivery.payload]);
        if self.memo.waits_for(&sent) {
            direct::take_out(ctx)?;
            return Ok(None);
        }
        let checked = take(ctx, (grant, self.mode), &mut self.memo, &delivery);
        let picked = checked.map(|found| found.map(|incoming| self.reachable(ctx, incoming)));
        if let Ok(Some(Incoming::Accepted { req, .. })) = &picked {
            self.replace_waiting(ctx, req);
        }
        self.save_taken(ctx, picked.as_ref().ok().and_then(Option::as_ref))?;
        direct::take_out(ctx)?;
        self.direct = Some(sent);
        picked
    }

    fn reachable(&self, ctx: &Ctx, incoming: Incoming) -> Incoming {
        let Incoming::Accepted {
            req,
            signer,
            digest,
        } = incoming
        else {
            return incoming;
        };
        let why = match wanted_commit(ctx, &req, self.behind.as_deref()) {
            Commit::Settled => {
                return Incoming::Accepted {
                    req,
                    signer,
                    digest,
                }
            }
            Commit::CutOff(why) => why,
            Commit::OnItsWay => {
                let commit = short(req.at.as_deref().unwrap_or_default());
                match &self.unfetched {
                    Some(why) => format!(
                        "commit {commit} did not arrive, because {} could not fetch from its Git host: {why}",
                        ctx.machine
                    ),
                    None => format!(
                        "commit {commit} is not among the commits {} has just fetched; check that both Macs follow the same branch",
                        ctx.machine
                    ),
                }
            }
        };
        refusal(req, signer, why, digest)
    }

    pub fn changed_this_mac(&self) -> bool {
        self.memo.last.as_ref().is_none_or(|a| lasting(&a.command))
    }

    pub fn refuse_waiting(&mut self, ctx: &Ctx, why: &str) -> Result<()> {
        let Some(grant) = self.allowed_now(ctx) else {
            return Ok(());
        };
        let before = highest_taken(&self.memo);
        let picked = self.pick_up_here(ctx, &grant);
        save_memo(ctx, &self.memo)?;
        let Some(incoming) = self.or_look_in_inbox(ctx, &grant, picked)? else {
            return Ok(());
        };
        let used_up = self.used_up(&incoming, before);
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
        self.record(ctx, answer, used_up);
        Ok(())
    }

    fn leave_answer(&self, ctx: &Ctx, report: &Report) -> Result<()> {
        let (Some(sent), Some(_)) = (&self.direct, &self.grant) else {
            return Ok(());
        };
        let report = if self.mode >= Mode::Read {
            ready_to_sign(ctx, report)?
        } else {
            last_report(ctx, &ctx.machine, self.shown(), &self.memo)?
        };
        direct::leave(ctx, sent, &signed_report(ctx, &report)?)
    }

    fn record(&mut self, ctx: &Ctx, mut answer: Answer, used_up: bool) {
        if let Some(w) = &self.replaced {
            answer.lines.push(format!(
                "the {} request from {} waited for its commit; this newer request replaced it, so it does not run",
                w.command,
                agent::local_time(w.issued)
            ));
        }
        log(ctx, &summary(&answer));
        self.memo.note_undo(&answer);
        self.memo.note_answer(&answer, used_up);
        self.fresh = Some(answer);
    }

    pub fn shown(&self) -> Option<Answer> {
        self.fresh.clone().or_else(|| self.memo.last.clone())
    }

    pub fn counted(&self) -> Option<Answer> {
        self.memo.counted.clone()
    }

    pub fn taken(&self) -> Option<u64> {
        self.grant.as_ref().map(|_| highest_taken(&self.memo))
    }

    pub fn settled(&self) -> Option<String> {
        let handled = self.memo.handled.clone().unwrap_or_default();
        self.grant.as_ref().map(|_| handled)
    }

    pub fn put_off(&self) -> Option<String> {
        self.grant.as_ref()?;
        self.memo.put_off.as_ref().map(|w| w.digest.clone())
    }

    pub fn last_run(&self, ctx: &Ctx) -> Option<agent::LastRun> {
        self.grant.as_ref()?;
        Some(commands::last_run(ctx, &self.memo.taken_back))
    }

    pub fn mode_name(&self) -> Option<String> {
        self.grant.as_ref().map(|_| self.mode.name().to_string())
    }

    pub fn finish(&mut self, ctx: &Ctx, report: &Report) {
        let had = self.grant.is_some();
        self.reread(ctx);
        if let Err(e) = self.leave_answer(ctx, report) {
            ui::warn(&format!("the direct request received no answer: {e:#}"));
        }
        if self.mode >= Mode::Read {
            publish(ctx, report, &mut self.memo);
        } else if self.memo.published.is_some() || self.fresh.is_some() {
            let answer = self.shown();
            withdraw(ctx, &mut self.memo, answer);
        } else if !had {
            return;
        }
        if let Err(e) = save_memo(ctx, &self.memo) {
            ui::warn(&format!("{e:#}"));
        }
    }
}

const INTERRUPTED: &str = "interrupted";

fn interrupted(req: &Request, signer: &str, digest: &str) -> Answer {
    Answer {
        seq: req.seq,
        command: req.command.clone(),
        by: signer.to_string(),
        outcome: INTERRUPTED.into(),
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
    #[serde(default)]
    failed: u32,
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
    let sent = digest(&[&payload]);
    if signature.is_empty() || memo.knows(&sent) {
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
        && (req.seq > memo.seq || count_is_ahead(memo) || memo.waits_for(&sent))
        && req.seq <= latest_number()
        && req.issued <= latest_time()
        && req.expires > now)
}

pub fn request_due(ctx: &Ctx) -> Result<bool> {
    let grant = load_grant(ctx)?;
    let Some(grant) = grant.filter(|g| effective(ctx, Some(g)) != Mode::Off) else {
        return Ok(false);
    };
    let Some(tip) = remote_tip(ctx, &remote_name(ctx), REQUESTS)? else {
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
    if agent::owner_elsewhere(ctx, &agent::plist_path(ctx)).is_some() {
        return Ok(0);
    }
    match request_due(ctx) {
        Ok(true) => {}
        Ok(false) => return Ok(0),
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            return Ok(1);
        }
    }
    let uid = agent::uid(ctx)?;
    let target = format!("gui/{uid}/{}", agent::LABEL);
    let kicked = launchd::change(ctx.sys, &["kickstart", &target])?;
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
    let same = watch.tip.as_deref() == Some(tip.as_str());
    let failed = if same { watch.failed } else { 0 };
    let wait = match failed {
        0 => 120,
        n => 60 << n.min(6),
    };
    if same && ((failed == 0 && !watch.kicked) || agent::within(watch.at, now, wait)) {
        return Ok(false);
    }
    let waits = signed_request_waits(ctx, grant, memo);
    let seen = Watch {
        tip: Some(tip),
        kicked: matches!(waits, Ok(true)),
        at: agent::now(),
        failed: if waits.is_err() { failed + 1 } else { 0 },
    };
    ctx.sys.write(
        &watch_path(ctx),
        &serde_json::to_vec_pretty(&seen)?,
        Some(0o600),
    )?;
    waits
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
    let machine = agent::name_words(ctx);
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
        repo = agent::xml(&agent::absolute(&ctx.repo).to_string_lossy()),
        state = agent::xml(&agent::absolute(&ctx.state_path).to_string_lossy()),
        out = agent::xml(&dir.join("poll.out").to_string_lossy()),
        err = agent::xml(&dir.join("poll.err").to_string_lossy())
    );
    put_poll(ctx, plist.as_bytes())
}

pub fn put_poll(ctx: &Ctx, plist: &[u8]) -> Result<()> {
    let path = poll_plist(ctx);
    ctx.sys.write(&path, plist, Some(0o644))?;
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

pub fn restore_poll(ctx: &Ctx, earlier: Option<&[u8]>) {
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
    remove_poll_along(ctx, &[]);
}

pub fn remove_poll_along(ctx: &Ctx, going: &[&Ctx]) {
    let path = poll_plist(ctx);
    if !ctx.sys.exists(&path) {
        return;
    }
    if let Some(repo) = agent::owner_elsewhere(ctx, &path) {
        if !agent::goes_along(&path, going) {
            ui::note(&format!(
                "the job that looks for requests on this Mac belongs to {repo} and remains"
            ));
        }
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
        "checks".into(),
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
    rows.extend(authorized::rows(ctx));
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
                "heimr remote allow --mode {} --key ~/.ssh/control.pub{}",
                mode.name(),
                args.limits()
            )],
        ));
    }
    let named_poll = args.poll.is_some();
    let grant = new_grant(ctx, args, mode)?;
    show_grant(ctx, &grant);
    if let Some(old) = load_grant(ctx).ok().flatten() {
        name_forgotten(&old, &grant, named_poll);
    }
    if !(ctx.interactive && ui::out().tty) {
        return Ok(not_switched_on(
            "a user at this Mac switches it on, so heimr remote allow asks in a terminal and has no --yes",
            Vec::new(),
        ));
    }
    if !confirm_grant(ctx, &grant, mode)? {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    }
    record_grant(ctx, &grant, mode, binary)?;
    ui::blank();
    ui::hint(
        "heimr doctor --remote",
        "checks that this Mac can take requests unattended, without Touch ID or a password",
    );
    let (mark, said) = allowed(ctx, &grant);
    ui::done(mark, &said);
    Ok(0)
}

fn name_forgotten(old: &Grant, new: &Grant, named_poll: bool) {
    let mode = new.mode();
    if !old.areas.is_empty() && new.areas.is_empty() {
        let so_far = format!("this Mac allowed only {} so far", old.areas.join(", "));
        ui::note(&match mode {
            Mode::Read => format!("{so_far}, and mode read keeps no list of areas; when the mode is raised later, --areas sets the limit again"),
            _ => format!("{so_far}, and without --areas the grant covers every area of mode {}", mode.name()),
        });
    }
    if let Some(until) = old.until.filter(|_| new.until.is_none()) {
        let so_far = match old.has_run_out() {
            true => "the time this Mac allowed requests for is over".to_string(),
            false => format!(
                "this Mac allowed requests only until {} so far",
                agent::local_time(until)
            ),
        };
        ui::note(&format!("{so_far}, and without --for the grant has no end"));
    }
    if !named_poll && old.poll != new.poll {
        let looked = match old.poll {
            0 => "with each agent run".to_string(),
            secs => format!("every {secs} s"),
        };
        ui::note(&format!(
            "this Mac looked for requests {looked} so far, and without --poll it looks every {} s",
            new.poll
        ));
    }
    if !old.has_run_out() {
        name_narrowed(old, new);
        name_dropped_keys(old, new);
    }
}

fn name_narrowed(old: &Grant, new: &Grant) {
    let (had, has) = (old.mode(), new.mode());
    if has < had {
        ui::note(&format!(
            "this Mac allowed mode {} so far, and the new grant allows only mode {}",
            had.name(),
            has.name()
        ));
    }
    name_fewer_areas(old, new);
    let Some(end) = new.until else {
        return;
    };
    let ends = agent::local_time(end);
    match old.until {
        None => ui::note(&format!(
            "this Mac allowed requests without an end so far, and the new grant ends on {ends}"
        )),
        Some(until) if end < until => ui::note(&format!(
            "this Mac allowed requests until {} so far, and the new grant ends earlier, on {ends}",
            agent::local_time(until)
        )),
        Some(_) => {}
    }
}

fn name_fewer_areas(old: &Grant, new: &Grant) {
    let gone = |area: &str| !new.areas.is_empty() && !new.areas.iter().any(|a| a == area);
    if old.areas.is_empty() {
        let had = old.mode();
        if mode_areas(had).iter().any(|a| gone(a.name())) {
            ui::note(&format!(
                "this Mac allowed every area of mode {} so far, and the new grant covers only {}",
                had.name(),
                new.areas.join(", ")
            ));
        }
        return;
    }
    let listed = old.areas.iter().map(String::as_str);
    let dropped: Vec<&str> = listed.filter(|a| gone(a)).collect();
    if !dropped.is_empty() {
        let them = if dropped.len() == 1 { "it" } else { "them" };
        ui::note(&format!(
            "this Mac allowed {} so far, and the new grant does not cover {them}",
            dropped.join(", ")
        ));
    }
}

fn name_dropped_keys(old: &Grant, new: &Grant) {
    let keys = |grant: &Grant| -> Vec<Key> {
        let lines = grant.keys.iter();
        lines.filter_map(|line| parse_key(line).ok()).collect()
    };
    let mut named = keys(new);
    for key in keys(old) {
        if !named.iter().any(|k| k.blob == key.blob) {
            named.push(key.clone());
            ui::note(&format!(
                "this Mac allowed {} so far, and a grant without its --key takes no more requests from it",
                describe(&key)
            ));
        }
    }
}

pub fn allowed(ctx: &Ctx, grant: &Grant) -> (Mark, String) {
    let until = grant
        .until
        .map(|u| format!(" until {}", agent::local_time(u)))
        .unwrap_or_default();
    let mode = &grant.mode;
    let live = effective(ctx, Some(grant));
    if live != grant.mode() {
        let said = format!(
            "This Mac allows mode {mode}{until}, and [automation] remote in {CONFIG_FILE} holds it at {}.",
            live.name()
        );
        return (Mark::Warn, said);
    }
    if agent::unanswered(ctx).is_some() {
        let said =
            format!("This Mac allows mode {mode}{until}, but no agent processes requests yet.");
        return (Mark::Warn, said);
    }
    if agent::switched_off(ctx) {
        let said = format!("This Mac allows mode {mode}{until}, but macOS does not run the agent; `heimr agent install` starts it again.");
        return (Mark::Warn, said);
    }
    if let Some(path) = forgetting::empty_signers(ctx).filter(|_| live == Mode::Manage) {
        let said = format!(
            "This Mac allows mode {mode}{until}, but {} holds no key, so the agent applies nothing; `heimr remote setup --mode manage --key <public key>` puts one there.",
            ui::tilde(&ctx.home, &path)
        );
        return (Mark::Warn, said);
    }
    (
        Mark::Ok,
        format!("Remote control is on in mode {mode}{until}."),
    )
}

pub fn record_grant(ctx: &Ctx, grant: &Grant, mode: Mode, binary: &str) -> Result<()> {
    let earlier = ctx.sys.read(&grant_path(ctx))?;
    let earlier_poll = ctx.sys.read(&poll_plist(ctx))?;
    write_grant(ctx, grant, mode)?;
    let unanswered = agent::unanswered(ctx);
    if unanswered.is_none() && grant.poll > 0 {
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
                "the new permission was revoked, because the poll did not start",
            );
            return Err(e.context(
                "the poll that looks for requests did not start, so this Mac keeps the permission it had before",
            ));
        }
    } else {
        remove_poll(ctx);
    }
    match unanswered {
        None => wake_agent(ctx),
        Some(why) => ui::warn(&why),
    }
    Ok(())
}

pub fn wake_agent(ctx: &Ctx) {
    if let Ok(uid) = agent::uid(ctx) {
        let target = format!("gui/{uid}/{}", agent::LABEL);
        let _ = launchd::change(ctx.sys, &["kickstart", &target]);
    }
}

pub(crate) fn write_grant(ctx: &Ctx, grant: &Grant, mode: Mode) -> Result<()> {
    start_count(ctx, grant)?;
    ctx.sys.write(
        &grant_path(ctx),
        &serde_json::to_vec_pretty(grant)?,
        Some(0o600),
    )?;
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

fn start_count(ctx: &Ctx, grant: &Grant) -> Result<()> {
    if !ctx.sys.exists(&memo_path(ctx)) {
        let start = Memo {
            seq: grant.granted.saturating_sub(SKEW).saturating_mul(1000),
            taken: Some(0),
            ..Default::default()
        };
        return save_memo(ctx, &start);
    }
    let memo = load_memo(ctx);
    if !count_is_ahead(&memo) {
        return Ok(());
    }
    let taken = highest_taken(&memo);
    let start = Memo {
        seq: now_ms().max(taken),
        taken: Some(taken),
        put_off: None,
        ..memo
    };
    save_memo(ctx, &start)?;
    log(
        ctx,
        "counts requests from the clock again, because the earlier number lay ahead of it",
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
        return Err(ui::wrong_use(format!(
            "--poll {poll}: the interval is at least 30 s, or 0 for a check with each agent run"
        )));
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
        crate::output::quoted_names(&[&ctx.machine]),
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

fn trusted_for_commits(ctx: &Ctx) -> Option<String> {
    load_grant(ctx).ok().flatten()?;
    commits_note(ctx, granted_keys(ctx))
}

fn commits_note(ctx: &Ctx, mut held: Vec<Key>) -> Option<String> {
    if !agent::signatures_required(ctx).unwrap_or(false) {
        return None;
    }
    let path = ctx.expand_home(&agent::load_policy(ctx).ok()?.signers?);
    let text = ctx.sys.read(&path).ok().flatten()?;
    let text = String::from_utf8_lossy(&text);
    for key in crate::setup::signers_from_heimr(&text) {
        if !held.iter().any(|k| k.blob == key.blob) {
            held.push(key);
        }
    }
    let (mut keys, mut lines) = (Vec::new(), Vec::new());
    for key in held {
        let listed = crate::setup::signer_lines(&text, &key.blob);
        if !listed.is_empty() {
            keys.push(describe(&key));
            lines.extend(listed);
        }
    }
    lines.sort_unstable();
    lines.dedup();
    let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
    let several = if lines.len() > 1 { "lines" } else { "line" };
    (!keys.is_empty()).then(|| {
        format!(
            "this Mac still takes commits signed by {}; to end that, delete {several} {} of {}",
            keys.join(", "),
            lines.join(", "),
            ui::tilde(&ctx.home, &path)
        )
    })
}

#[derive(Default, Clone, Copy)]
pub struct Forget {
    pub keys: bool,
    pub yes: bool,
    pub without_report: bool,
}

pub fn off(ctx: &Ctx) -> Result<i32> {
    off_with(ctx, Forget::default())
}

pub fn off_with(ctx: &Ctx, forget: Forget) -> Result<i32> {
    let earlier = earlier_setups(ctx);
    let here = earlier.iter().filter(|setup| setup.folder == Folder::Here);
    let setups: Vec<&Ctx> = std::iter::once(ctx)
        .chain(here.map(|setup| &setup.known))
        .collect();
    let known: Vec<Vec<Key>> = setups.iter().map(|c| granted_keys(c)).collect();
    let trusted: Vec<String> = match forget.keys {
        true => Vec::new(),
        false => setups
            .iter()
            .filter_map(|c| trusted_for_commits(c))
            .collect(),
    };
    let own = ctx.sys.remove(&grant_path(ctx))?;
    let had = forbid_earlier(ctx, &earlier)? || own;
    let kept = still_allowed(ctx);
    if own && (kept.is_some() || !stands_in(ctx)) {
        let shown = ui::tilde(&ctx.home, &ctx.repo);
        ui::note(&format!("the permission for {shown} is removed"));
    }
    trusted.iter().for_each(|note| ui::note(note));
    authorized::close_along(ctx);
    remove_poll(ctx);
    if had {
        log(ctx, "switched off");
    }
    take_back(ctx, reports_as(ctx));
    take_back_earlier(ctx, &earlier);
    let mut code = 0;
    if forget.keys {
        let pairs = setups.into_iter().zip(known);
        let setups: Vec<_> = pairs
            .map(|(c, keys)| forgetting::Setup::of(c, keys))
            .collect();
        code = forgetting::forget(ctx, &setups, forget)?;
    }
    if let Some(known) = &kept {
        ends_allowed(known);
        return Ok(code);
    }
    ui::done(
        Mark::Ok,
        if had {
            "Remote control is off."
        } else {
            "Remote control was already off."
        },
    );
    Ok(code)
}

fn ends_allowed(known: &Ctx) {
    let shown = ui::tilde(&known.home, &known.repo);
    ui::done(
        Mark::Warn,
        &format!("This Mac still allows requests for {shown}."),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Folder {
    Here,
    Gone,
    Kept,
}

pub struct Earlier<'a> {
    known: Ctx<'a>,
    name: String,
    folder: Folder,
}

impl Earlier<'_> {
    fn allows(&self) -> bool {
        self.known.sys.exists(&grant_path(&self.known))
    }

    fn shown(&self) -> String {
        ui::tilde(&self.known.home, &self.known.repo)
    }

    fn off_command(&self) -> String {
        let known = &self.known;
        let quoted = |path: &Path| crate::output::shell_quote(&path.to_string_lossy());
        let mut command = format!("heimr --repo {}", quoted(&known.repo));
        if !agent::has_its_default_state(known) {
            command.push_str(&format!(" --state {}", quoted(&known.state_path)));
        }
        command + " remote off"
    }

    fn takes_requests(&self) -> bool {
        self.allows() && !has_run_out(&self.known)
    }

    fn still_there(&self) -> String {
        let shown = self.shown();
        if has_run_out(&self.known) {
            let command = match self.folder {
                Folder::Kept => self.off_command(),
                _ => "heimr remote off".to_string(),
            };
            return format!("the permission for {shown} has run out, so this Mac takes no requests for it; `{command}` removes that permission");
        }
        if self.folder == Folder::Kept {
            let command = self.off_command();
            let state = if self.known.sys.exists(&self.known.config_path()) {
                String::new()
            } else {
                format!(", where no {CONFIG_FILE} is now")
            };
            return format!("this Mac still allows requests for {shown}{state}; `{command}` removes that permission");
        }
        format!("this Mac still allows requests for {shown}, where no repository is any more; `heimr remote off` removes that permission")
    }

    fn no_longer_allows(&self) -> String {
        if self.folder == Folder::Gone {
            return format!(
                "this Mac also allowed requests for {}, where no repository is any more; that permission is removed",
                self.shown()
            );
        }
        format!(
            "the permission of the earlier setup with {} is removed",
            ui::tilde(&self.known.home, &self.known.state_path)
        )
    }
}

pub fn earlier_setups<'a>(ctx: &Ctx<'a>) -> Vec<Earlier<'a>> {
    let mut found: Vec<Earlier<'a>> = Vec::new();
    let mut add = |known: Ctx<'a>, folder: Folder| {
        found.push(Earlier {
            name: reports_as(&known),
            known,
            folder,
        })
    };
    for known in agent::under_other_states(ctx) {
        add(known, Folder::Here);
    }
    for known in agent::without_a_repository(ctx) {
        let stays = ctx.sys.exists(&known.repo);
        add(known, if stays { Folder::Kept } else { Folder::Gone });
    }
    for known in allowed_here(ctx)
        .into_iter()
        .chain(allowed_to_the_agent(ctx))
    {
        let grant = grant_path(&known);
        if found.iter().any(|s| grant_path(&s.known) == grant) {
            continue;
        }
        found.push(Earlier {
            name: reports_as(&known),
            known,
            folder: Folder::Kept,
        });
    }
    found
}

fn allowed_to_the_agent<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    let others = agent::for_another_repository(ctx).into_iter();
    others.filter_map(permitted).collect()
}

fn still_allowed<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let mut others = allowed_here(ctx)
        .into_iter()
        .chain(allowed_to_the_agent(ctx));
    others.find(|known| !has_run_out(known))
}

fn has_run_out(known: &Ctx) -> bool {
    matches!(load_grant(known), Ok(Some(grant)) if grant.has_run_out())
}

fn allowed_here<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let known = where_you_stand(ctx).into_iter().find_map(permitted)?;
    (grant_path(&known) != grant_path(ctx)).then_some(known)
}

fn permitted<'a>(known: Ctx<'a>) -> Option<Ctx<'a>> {
    let allows = |c: &Ctx| c.sys.exists(&grant_path(c));
    if allows(&known) {
        return Some(known);
    }
    agent::under_other_states(&known).into_iter().find(allows)
}

fn stands_in(ctx: &Ctx) -> bool {
    let repo = ctx.sys.resolve(&agent::absolute(&ctx.repo));
    let mut above = where_you_stand(ctx).into_iter();
    above.any(|known| ctx.sys.resolve(&known.repo) == repo)
}

fn where_you_stand<'a>(ctx: &Ctx<'a>) -> Vec<Ctx<'a>> {
    crate::ctx::folders_up_to_a_repo(ctx.sys)
        .into_iter()
        .filter_map(|dir| Ctx::with_default_state(ctx.sys, dir, &ctx.machine).ok())
        .collect()
}

pub fn permitted_here(ctx: &Ctx) -> Option<PathBuf> {
    let known = where_you_stand(ctx).into_iter().find_map(permitted)?;
    Some(known.repo)
}

pub fn permitted_or_worked_here(ctx: &Ctx) -> Option<PathBuf> {
    let mut stood_in = where_you_stand(ctx).into_iter();
    let known = stood_in.find_map(|known| {
        if agent::has_a_job_for(&known) {
            return Some(known);
        }
        permitted(known)
    })?;
    Some(known.repo)
}

pub fn forbid_earlier(ctx: &Ctx, earlier: &[Earlier]) -> Result<bool> {
    let mut had = false;
    for setup in earlier.iter().filter(|setup| setup.allows()) {
        if setup.folder == Folder::Kept {
            ui::note(&setup.still_there());
            continue;
        }
        ctx.sys.remove(&grant_path(&setup.known))?;
        had = true;
        authorized::close_along(&setup.known);
        log(&setup.known, "switched off");
        ui::note(&setup.no_longer_allows());
    }
    Ok(had)
}

pub fn replace_earlier(ctx: &Ctx, earlier: &[Earlier]) -> Result<()> {
    forbid_earlier(ctx, earlier)?;
    if load_grant(ctx)?.is_none() {
        take_back_earlier(ctx, earlier);
    }
    Ok(())
}

pub fn take_back_earlier(ctx: &Ctx, earlier: &[Earlier]) {
    for setup in earlier {
        let known = &setup.known;
        if setup.folder == Folder::Here {
            take_back(known, setup.name.clone());
            continue;
        }
        if setup.folder == Folder::Kept || load_memo(known).published.is_none() {
            continue;
        }
        let state = Some(known.state_path.clone());
        let machine = Some(known.machine.clone());
        let moved = Ctx::without_config(ctx.sys, Some(ctx.repo.clone()), machine, state).ok();
        match moved.filter(|moved| holds_report_of(moved, &setup.name)) {
            Some(moved) => take_back(&moved, setup.name.clone()),
            None => ui::note(&format!(
                "the last report of {} for {} remains in its repository, because heimr does not find that repository here",
                setup.name,
                setup.shown()
            )),
        }
    }
}

fn holds_report_of(moved: &Ctx, name: &str) -> bool {
    let branch = report_branch(name);
    let kept = ref_commit(moved, &local_ref(&branch));
    let commit = kept.or_else(|| {
        let fetched = fetch_branch(moved, &remote_name(moved), &branch);
        fetched.ok().flatten()
    });
    commit.is_some_and(|c| is_own_report(moved, &c, name) == Some(true))
}

fn is_own_report(ctx: &Ctx, commit: &str, name: &str) -> Option<bool> {
    let body = read_blob(ctx, commit, &report_path(name)).ok().flatten()?;
    let report: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let key = parse_key(report["key"].as_str()?).ok()?;
    let own = ctx.sys.read(&report_key_public(ctx)).ok().flatten()?;
    let own = parse_key(String::from_utf8_lossy(&own).trim()).ok()?;
    Some(key.blob == own.blob)
}

pub(crate) fn lost_permissions(ctx: &Ctx) -> Vec<String> {
    earlier_setups(ctx)
        .iter()
        .filter(|setup| setup.folder != Folder::Here && setup.allows())
        .map(Earlier::still_there)
        .collect()
}

pub(crate) fn takes_requests_elsewhere(ctx: &Ctx) -> bool {
    let earlier = earlier_setups(ctx);
    let mut others = earlier.iter().filter(|setup| setup.folder != Folder::Here);
    others.any(Earlier::takes_requests)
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
        let kept = still_allowed(ctx);
        let meaning = match &kept {
            Some(_) => "off for this repository".to_string(),
            None => format!("off: {}", Mode::Off.meaning()),
        };
        ui::facts(&[("mode".into(), meaning)]);
        ui::blank();
        lost_permissions(ctx).iter().for_each(|note| ui::note(note));
        ui::hint(
            "heimr remote setup",
            "takes a key, sets up the agent and switches remote control on",
        );
        match kept {
            Some(known) => ends_allowed(&known),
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
            ui::line(&format!("  {}", typed_here(l)));
        }
    }
    let (mark, said) = conclusion(ctx, &grant, mode);
    ui::done(mark, &said);
    Ok(0)
}

fn conclusion(ctx: &Ctx, grant: &Grant, mode: Mode) -> (Mark, String) {
    if mode == Mode::Off {
        let said = "Remote control is set up, but this Mac accepts no request right now.";
        return (Mark::Warn, said.into());
    }
    if agent::unanswered(ctx).is_some() || agent::switched_off(ctx) {
        let said = format!(
            "This Mac allows mode {}, but no agent processes requests.",
            mode.name()
        );
        return (Mark::Warn, said);
    }
    if started_ahead(ctx, grant) {
        let said = format!(
            "This Mac allows mode {}, but refuses every request for now.",
            mode.name()
        );
        return (Mark::Warn, said);
    }
    let said = format!("Remote control is on in mode {}.", mode.name());
    (Mark::Ok, said)
}

fn grant_notes(ctx: &Ctx, grant: &Grant, memo: &Memo) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    if grant.has_run_out() {
        notes.push(
            "the grant has run out; requests wait until `heimr remote setup` runs again".into(),
        );
    }
    if started_ahead(ctx, grant) {
        notes.push(format!(
            "{WRONG_START}; `heimr remote setup` starts it again"
        ));
    }
    if let Some(c) = cap(ctx).filter(|c| *c < grant.mode()) {
        notes.push(format!(
            "{CONFIG_FILE} limits remote control to mode {}",
            c.name()
        ));
    }
    notes.extend(agent::unanswered(ctx));
    if agent::switched_off(ctx) {
        notes.push(format!(
            "{}; `heimr agent install` starts it again",
            agent::SWITCHED_OFF
        ));
    }
    if let Some(other) = agent::under_other_states(ctx).first() {
        notes.push(format!(
            "{}; `heimr remote setup` sets it up again for this folder",
            agent::other_state_note(ctx, &other.state_path)
        ));
    }
    notes.extend(lost_permissions(ctx));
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
        rows.push(("why".to_string(), typed_here(r)));
    }
    if !a.applied.is_empty() {
        rows.push(("applied".to_string(), a.applied.join(", ")));
    }
    rows
}

fn recent_log(ctx: &Ctx) -> Vec<String> {
    ctx.sys
        .read(&agent::earlier_log(ctx, LOG))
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
    let (head, up) = upstream_commit(ctx, remote)?;
    if up != head {
        bail!(
            "this Mac is at {}, and {remote} is at {}; run `heimr sync`, and `heimr commit --push` if there are local changes, so that the other Macs apply the state shown here",
            short(&head),
            short(&up)
        );
    }
    Ok(head)
}

pub(crate) fn upstream_commit(ctx: &Ctx, remote: &str) -> Result<(String, String)> {
    let head = git(ctx, &["rev-parse", "HEAD"])?;
    need(&head, "git rev-parse HEAD")?;
    let head = trimmed(&head);
    let source = upstream_source(ctx);
    let mut args = fetch_args(source.as_ref());
    if source.is_none() {
        args.push(remote);
    }
    let fetched = settle(ctx, source.as_ref(), git_net(ctx, &args)?)?;
    if source
        .as_ref()
        .is_some_and(|s| s.waits_for_first_push(ctx, &fetched))
    {
        bail!("this branch is not on {remote} yet, so the other Macs cannot fetch the commit a request names; `heimr commit --push` sends it");
    }
    if !fetched.ok() {
        bail!("git fetch {remote} failed: {}", first_line(&fetched.stderr));
    }
    let up = git(ctx, &["rev-parse", "@{u}"])?;
    if !up.ok() {
        bail!("this branch has no upstream, so the other Macs cannot fetch the commit a request names");
    }
    Ok((head, trimmed(&up)))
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
                bail!("{f} does not exist; `heimr fleet key` chooses another key");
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
        bail!("no key to sign requests with; choose one with `heimr fleet key`, pass a key file with --key, or set up Git to sign with SSH (git config gpg.format ssh, git config user.signingkey <key>)");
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
    pub doubt: Option<Doubt>,
    pub reported: BTreeMap<String, u64>,
}

#[derive(Debug, Clone)]
pub struct Doubt {
    pub broke: String,
    pub after: String,
}

pub(crate) fn lasting(command: &str) -> bool {
    bound_to_commit(command) || command == "undo"
}

fn bound_to_commit(command: &str) -> bool {
    matches!(command, "apply" | "upgrade")
}

fn took(report: &Report, req: &Request, sent: &str) -> bool {
    if let Some(settled) = &report.settled {
        return settled == sent;
    }
    let shown = report.answer.as_ref().and_then(|a| a.digest.as_deref());
    shown == Some(sent) || highest_used(report) >= req.seq
}

fn waiting_requests(
    ctx: &Ctx,
    commit: &str,
    machines: &[String],
    checked: &mut Checked,
) -> Vec<(String, Request, bool)> {
    let now = agent::now();
    let found: Vec<(String, Request, String)> = machines
        .iter()
        .filter_map(|m| {
            let bytes = read_blob(ctx, commit, &request_path(m)).ok()??;
            let signature = read_blob(ctx, commit, &signature_path(m)).ok()??;
            let req: Request = serde_json::from_slice(&bytes).ok()?;
            (!signature.is_empty() && lasting(&req.command) && req.expires > now)
                .then(|| (m.clone(), req, digest(&[&bytes])))
        })
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    let look = reports_since(ctx, machines, checked).ok();
    found
        .into_iter()
        .filter_map(
            |(m, req, sent)| match look.as_ref().and_then(|l| l.seen.get(&m)) {
                Some(Seen::Trusted(r)) => (!took(r, &req, &sent)).then_some((m, req, true)),
                _ => Some((m, req, false)),
            },
        )
        .collect()
}

type Held = Vec<(String, String)>;

struct Waiting<'a> {
    command: &'static str,
    checked: &'a mut Checked,
    held: Held,
    named: BTreeSet<(String, u64)>,
}

impl Waiting<'_> {
    fn still_free(&mut self, ctx: &Ctx, commit: &str, machines: Vec<String>) -> Vec<String> {
        for (m, req, known) in waiting_requests(ctx, commit, &machines, self.checked) {
            if !lasting(self.command) {
                if !known {
                    note_unknown(&m, &req);
                }
                self.held.push((m, req.command));
            } else if self.named.insert((m.clone(), req.seq)) {
                warn_replaced(&m, &req, (self.command, known));
            }
        }
        machines
            .into_iter()
            .filter(|m| !self.held.iter().any(|(h, _)| h == m))
            .collect()
    }
}

fn warn_replaced(m: &str, req: &Request, (command, known): (&str, bool)) {
    let earlier = format!(
        "the {} request from {}",
        req.command,
        agent::local_time(req.issued)
    );
    ui::warn(&if known {
        format!("{m} has not taken {earlier} yet, and this {command} request replaces it")
    } else {
        format!("no trusted report from {m} shows whether it took {earlier}; this {command} request replaces it")
    });
}

fn note_unknown(m: &str, req: &Request) {
    ui::note(&format!(
        "no trusted report from {m} shows whether it took the {} request from {}, so that request remains valid until {}; {} --machines {} shows what is wrong with its report",
        req.command,
        agent::local_time(req.issued),
        agent::local_time(req.expires),
        ui::with_prefix("heimr fleet status"),
        crate::output::shell_quote(m)
    ));
}

pub fn send(ctx: &Ctx, machines: &[String], ask: &Ask) -> Result<Sent> {
    send_after(ctx, machines, ask, &mut Checked::default())
}

pub fn send_after(
    ctx: &Ctx,
    machines: &[String],
    ask: &Ask,
    checked: &mut Checked,
) -> Result<Sent> {
    let remote = remote_name(ctx);
    let known = fetch_branch(ctx, &remote, REQUESTS).ok();
    let mut waiting = Waiting {
        command: ask.command,
        checked,
        held: Vec::new(),
        named: BTreeSet::new(),
    };
    let mut looked_at = known.clone().flatten();
    let mut free = machines.to_vec();
    if let Some(commit) = &looked_at {
        free = waiting.still_free(ctx, commit, free);
    }
    if free.is_empty() {
        return Ok(Sent {
            req: Request::default(),
            digest: String::new(),
            held: waiting.held,
            doubt: None,
            reported: BTreeMap::new(),
        });
    }
    let at = match &ask.at {
        Some(at) => Some(at.clone()),
        None => named_commit(ctx, &remote, ask.command)?,
    };
    let (req, ceiling) = new_request(ctx, &free, ask, at)?;
    let mut payload = serde_json::to_vec_pretty(&req)?;
    payload.push(b'\n');
    let signature = sign(ctx, &payload, ask.key.as_deref())?;
    let letter = Envelope {
        message: format!("heimr: {} for {}", ask.command, req.machines.join(", ")),
        payload,
        signature,
    };
    let mut doubt = None;
    let line = Line {
        remote: &remote,
        branch: REQUESTS,
        ssh: None,
    };
    keep_pushing(ctx, line, known, &mut |tip| {
        if let Some(commit) = tip.filter(|t| looked_at.as_deref() != Some(*t)) {
            free = waiting.still_free(ctx, commit, std::mem::take(&mut free));
            looked_at = Some(commit.to_string());
        }
        if free.is_empty() {
            return Ok(None);
        }
        letter.post(ctx, line, (tip, &free), &mut doubt)
    })?;
    remember_sent(ctx, req.seq, ceiling);
    waiting.checked.request_sent();
    Ok(Sent {
        digest: digest(&[&letter.payload]),
        req,
        held: waiting.held,
        doubt,
        reported: load_fleet(ctx).seen,
    })
}

struct Envelope {
    message: String,
    payload: Vec<u8>,
    signature: Vec<u8>,
}

const LATE_MS: u64 = 2000;

impl Envelope {
    fn post(
        &self,
        ctx: &Ctx,
        line: Line,
        (tip, machines): (Option<&str>, &[String]),
        doubt: &mut Option<Doubt>,
    ) -> Result<Option<String>> {
        let files = request_files(machines, &self.payload, &self.signature);
        let change = Change {
            files: &files,
            gone: &[],
            message: &self.message,
        };
        let pushed = push_change(ctx, line, tip, &change);
        let Err(e) = pushed else {
            return pushed;
        };
        if !e.is::<Broke>() {
            return Err(e);
        }
        let mut arrived = self.arrived(ctx, line, (tip, machines));
        if let Ok(false) = arrived {
            ctx.sys.pause(LATE_MS);
            arrived = self.arrived(ctx, line, (tip, machines));
        }
        match arrived {
            Ok(false) => return Err(e),
            Ok(true) => {}
            Err(after) => {
                let broke = format!("{e:#}");
                *doubt = Some(Doubt { broke, after });
            }
        }
        Ok(None)
    }

    fn arrived(
        &self,
        ctx: &Ctx,
        line: Line,
        (before, machines): (Option<&str>, &[String]),
    ) -> Result<bool, String> {
        let unread = "the branch with the requests could not be read again afterwards";
        let now = fetch_over(ctx, line, &local_ref(line.branch)).map_err(|_| unread)?;
        let lies = |commit: Option<&str>, m: &str| {
            commit.and_then(|c| read_blob(ctx, c, &request_path(m)).ok().flatten())
        };
        let mut in_its_place = None;
        for m in machines {
            let there = lies(now.as_deref(), m);
            if there.as_ref() == Some(&self.payload) {
                return Ok(true);
            }
            if there != lies(before, m) {
                in_its_place = Some(match there {
                    Some(_) => format!("another request for {m} is now stored there"),
                    None => format!("the request that lay there for {m} before has been removed"),
                });
            }
        }
        in_its_place.map_or(Ok(false), Err)
    }
}

fn request_files(machines: &[String], payload: &[u8], signature: &[u8]) -> Vec<(String, Vec<u8>)> {
    machines
        .iter()
        .flat_map(|m| {
            [
                (request_path(m), payload.to_vec()),
                (signature_path(m), signature.to_vec()),
            ]
        })
        .collect()
}

fn named_commit(ctx: &Ctx, remote: &str, command: &str) -> Result<Option<String>> {
    if bound_to_commit(command) {
        return pushed_head(ctx, remote).map(Some);
    }
    if command == "undo" {
        return Ok(None);
    }
    Ok(git_text(ctx, &["rev-parse", "HEAD"]))
}

fn new_request(
    ctx: &Ctx,
    machines: &[String],
    ask: &Ask,
    at: Option<String>,
) -> Result<(Request, u64)> {
    let (seq, ceiling) = next_seq(ctx)?;
    let now = agent::now();
    let req = Request {
        heimr: FORMAT,
        machines: machines.to_vec(),
        command: ask.command.to_string(),
        seq,
        issued: now,
        expires: now + ask.expires,
        at,
        new: ask.new,
        areas: ask.areas.clone(),
        no_quit: ask.no_quit,
        runs: ask
            .runs
            .iter()
            .filter(|(m, _)| machines.contains(m))
            .map(|(m, at)| (m.clone(), *at))
            .collect(),
        by: ctx.machine.clone(),
    };
    Ok((req, ceiling))
}

fn remember_sent(ctx: &Ctx, seq: u64, ceiling: u64) {
    if let Err(e) = with_fleet(ctx, |f| {
        if f.sent < seq || f.sent > ceiling {
            f.sent = seq;
        }
        Ok(())
    }) {
        ui::warn(&format!("{e:#}"));
    }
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
    Renamed(String),
    Missing,
    Untrusted(String),
}

#[derive(Default)]
pub struct Look {
    pub seen: BTreeMap<String, Seen>,
    pub unfetched: BTreeSet<String>,
    pub open: BTreeSet<String>,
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

const FOREIGN_TEXT: usize = 300;

fn tame_text(text: &mut String) {
    *text = ui::foreign(text, FOREIGN_TEXT);
}

fn tame_list(list: &mut Vec<String>) {
    list.truncate(MAX_LIST + 1);
    list.iter_mut().for_each(tame_text);
}

fn tame_run(last: &mut agent::LastRun) {
    tame_text(&mut last.by);
    tame_list(&mut last.changes);
    last.why.iter_mut().for_each(tame_text);
    while last.taken.len() > UNDOS_KEPT {
        last.taken.pop_first();
    }
}

fn tame(report: &mut Report) {
    for text in [&mut report.version]
        .into_iter()
        .chain(report.mode.as_mut())
        .chain(report.commit.as_mut())
        .chain(report.behind.as_mut())
        .chain(report.branch.as_mut())
        .chain(report.blocked.as_mut())
        .chain(report.why.as_mut())
        .chain(report.settled.as_mut())
        .chain(report.put_off.as_mut())
        .chain(report.macos.as_mut())
        .chain(report.called.as_mut())
    {
        tame_text(text);
    }
    if let Some(key) = report.key.as_mut() {
        *key = ui::foreign(key, 4096);
    }
    for list in [
        &mut report.applied,
        &mut report.skipped_root,
        &mut report.held,
        &mut report.waiting,
        &mut report.unread,
        &mut report.notes,
    ] {
        tame_list(list);
    }
    if let Some(last) = report.undo.as_mut() {
        tame_run(last);
        if let Some(before) = last.before.as_mut() {
            tame_run(before);
            before.before = None;
        }
    }
    for a in [&mut report.answer, &mut report.counted]
        .into_iter()
        .flatten()
    {
        tame_answer(a);
    }
}

fn tame_answer(a: &mut Answer) {
    for text in [&mut a.command, &mut a.by, &mut a.outcome]
        .into_iter()
        .chain(a.reason.as_mut())
        .chain(a.at.as_mut())
        .chain(a.digest.as_mut())
    {
        tame_text(text);
    }
    for list in [&mut a.applied, &mut a.left, &mut a.lines] {
        tame_list(list);
    }
    while a.earlier.len() > UNDOS_KEPT {
        a.earlier.pop_first();
    }
}

const NO_SIGNATURE: &str = "its report carries no signature";
const NO_KEY: &str = "its report names no valid key";
const WRONG_SIGNATURE: &str = "the signature of its report does not match";

fn replaced_soon(why: &str, machine: &str) -> String {
    format!("{why}; unless remote control is off there, the next agent run on {machine} replaces it, and heimr agent run there does so at once")
}

fn judge(ctx: &Ctx, commit: &str, machine: &str, fleet: &mut Fleet) -> Seen {
    let body = match read_blob(ctx, commit, &report_path(machine)) {
        Ok(Some(b)) => b,
        Ok(None) => return Seen::Missing,
        Err(e) => return Seen::Untrusted(format!("its report cannot be read: {e:#}")),
    };
    let signature = match read_blob(ctx, commit, &report_signature_path(machine)) {
        Ok(Some(s)) => s,
        Ok(None) => return Seen::Untrusted(replaced_soon(NO_SIGNATURE, machine)),
        Err(e) => return Seen::Untrusted(format!("its signature cannot be read: {e:#}")),
    };
    let mut report = match genuine(ctx, machine, (&body, &signature), fleet) {
        Ok(r) => r,
        Err(why) if [NO_KEY, WRONG_SIGNATURE].contains(&why.as_str()) => {
            return Seen::Untrusted(replaced_soon(&why, machine))
        }
        Err(why) => return Seen::Untrusted(why),
    };
    let latest = fleet.seen.get(machine).copied().unwrap_or(0);
    if report.at < latest {
        return over_ssh(ctx, machine, fleet).unwrap_or_else(|| {
            let print = fleet.trusted.get(machine).cloned().unwrap_or_default();
            Seen::Untrusted(format!(
                "its report is older than one already seen; if the clock of {machine} was ahead, heimr fleet trust {} {print} starts the count again",
                crate::output::quoted_names(&[machine])
            ))
        });
    }
    fleet.seen.insert(machine.to_string(), report.at);
    fleet.renamed.remove(machine);
    compare_with_pushed(ctx, &mut report);
    Seen::Trusted(report)
}

fn under_the_old_name(ctx: &Ctx, machine: &str, fleet: &Fleet) -> Option<String> {
    if let Some((name, report)) = report_before_rename(ctx, machine, fleet) {
        return Some(if stopped(&report) {
            not_yet_called(name, machine, None)
        } else {
            still_called(name, machine, older_heimr(&report))
        });
    }
    let before = fleet.renamed.get(machine)?;
    if before.ended {
        let between = before.via.last().map(String::as_str);
        return Some(not_yet_called(&before.name, machine, between));
    }
    let mut names = before.via.iter().rev().chain(Some(&before.name));
    names
        .find(|name| another_reports_as(ctx, name, machine, fleet))
        .map(|name| taken_by_another(name, machine))
}

fn another_reports_as(ctx: &Ctx, name: &str, machine: &str, fleet: &Fleet) -> bool {
    let there = signed_report_of(ctx, name).ok().flatten();
    there.is_some_and(|report| fleet.trusted.get(machine) != Some(&report.print))
}

fn report_before_rename<'f>(
    ctx: &Ctx,
    machine: &str,
    fleet: &'f Fleet,
) -> Option<(&'f str, Box<Report>)> {
    let before = fleet.renamed.get(machine)?;
    let first = (!before.ended).then_some(&before.name);
    let mut names = before.via.iter().rev().chain(first);
    names.find_map(|name| Some((name.as_str(), last_report_as(ctx, name, machine, fleet)?)))
}

pub(crate) fn mode_under_the_old_name(ctx: &Ctx, machine: &str) -> Option<String> {
    let fleet = load_fleet(ctx);
    report_before_rename(ctx, machine, &fleet)?.1.mode
}

fn last_report_as(ctx: &Ctx, name: &str, machine: &str, fleet: &Fleet) -> Option<Box<Report>> {
    let commit = fetch_branch(ctx, &remote_name(ctx), &report_branch(name)).ok()??;
    let body = read_blob(ctx, &commit, &report_path(name)).ok()??;
    let signature = read_blob(ctx, &commit, &report_signature_path(name)).ok()??;
    let mut before = fleet.clone();
    let print = fleet.trusted.get(machine)?.clone();
    before.trusted.insert(name.to_string(), print);
    let report = genuine(ctx, name, (&body, &signature), &before).ok()?;
    let latest = fleet.seen.get(machine).copied().unwrap_or(0);
    (report.at >= latest).then_some(report)
}

fn not_yet_called(old: &str, new: &str, between: Option<&str>) -> String {
    match between {
        None => format!("that Mac stopped reporting as {old}, its name before the rename, and nothing has come as {new} yet; its next agent run sends that"),
        Some(last) => format!(
            "that Mac stopped reporting as {old}, and nothing has come since; if it is not called {new} there yet, heimr sync and then {} on that Mac change it",
            follow_command(last, new)
        ),
    }
}

fn still_called(old: &str, new: &str, older: Option<String>) -> String {
    if let Some(heimr) = older {
        return format!(
            "that Mac still reports as {old}, its name before the rename, and runs {heimr}, which does not support heimr machine rename; once the new name is published, update heimr there, then heimr sync and {} on that Mac change it there",
            follow_command(old, new)
        );
    }
    format!(
        "that Mac still reports as {old}, its name before the rename; once the new one is published, heimr sync and then {} on that Mac change it there",
        follow_command(old, new)
    )
}

fn taken_by_another(old: &str, new: &str) -> String {
    format!(
        "a report signed with another key took the place of the one that Mac sent as {old}, its name before the rename, as when a new Mac takes that name; once the new name is published, heimr sync and then {} on the renamed Mac change it there",
        follow_command(old, new)
    )
}

fn over_ssh(ctx: &Ctx, machine: &str, fleet: &Fleet) -> Option<Seen> {
    let newest = |r: &&Report| fleet.seen.get(machine) == Some(&r.at);
    let mut report = fleet.answers.get(machine).filter(newest)?.clone();
    report.over_ssh = true;
    compare_with_pushed(ctx, &mut report);
    Some(Seen::Trusted(Box::new(report)))
}

fn genuine(
    ctx: &Ctx,
    machine: &str,
    (body, signature): (&[u8], &[u8]),
    fleet: &Fleet,
) -> Result<Box<Report>, String> {
    let loose: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let Some(key) = loose["key"].as_str().and_then(|k| parse_key(k).ok()) else {
        return Err(NO_KEY.into());
    };
    match signed_by(ctx, &key, body, signature) {
        Ok(true) => {}
        Ok(false) => return Err(WRONG_SIGNATURE.into()),
        Err(e) => return Err(format!("its signature could not be checked: {e:#}")),
    }
    let mut report: Report = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(e) => return Err(format!("its report does not parse: {e}")),
    };
    tame(&mut report);
    if report.machine != machine {
        let other = ui::foreign(&report.machine, FOREIGN_TEXT);
        return Err(format!("its report is written for {other}"));
    }
    let print = fingerprint(&key);
    let quoted = crate::output::quoted_names(&[machine]);
    match fleet.trusted.get(machine) {
        None => {
            return Err(format!(
                "its report is signed with {print}, a key not trusted yet; if heimr remote status on {machine} shows {print}, heimr fleet trust {quoted} {print} accepts it"
            ))
        }
        Some(kept) if *kept != print => {
            return Err(format!(
                "its report is signed with {print}, but the key trusted for it is {kept}; when heimr remote status on {machine} shows {print}, heimr fleet trust {quoted} {print} accepts it"
            ))
        }
        Some(_) => {}
    }
    if report.at > latest_time() {
        return Err(format!(
            "its report is dated {}, ahead of the clock of this Mac; check the clocks of both Macs",
            agent::local_time(report.at)
        ));
    }
    Ok(Box::new(report))
}

#[derive(Default)]
pub struct Checked {
    judged: BTreeMap<String, (String, Seen)>,
    latest: BTreeMap<String, String>,
    before: BTreeMap<String, String>,
    looked: BTreeMap<String, bool>,
    unknown: BTreeSet<String>,
}

impl Checked {
    fn request_sent(&mut self) {
        self.before = self.latest.clone();
        let never = self.looked.iter().filter(|(_, worked)| !**worked);
        self.unknown = never.map(|(m, _)| m.clone()).collect();
    }

    fn missed(&mut self, machine: &str) {
        self.looked.entry(machine.to_string()).or_insert(false);
    }

    fn found(&mut self, machine: &str, commit: Option<&String>) {
        self.looked.insert(machine.to_string(), true);
        let late = self.unknown.remove(machine);
        let Some(commit) = commit else {
            self.latest.remove(machine);
            return;
        };
        self.latest.insert(machine.to_string(), commit.clone());
        if late {
            self.before.insert(machine.to_string(), commit.clone());
        }
    }

    fn wrote_since(&self, machine: &str) -> bool {
        let latest = self.latest.get(machine);
        latest.is_some() && latest != self.before.get(machine)
    }

    fn still_open(&self, look: &Look, machine: &str, sent: &Sent) -> bool {
        if look.unfetched.contains(machine) {
            return true;
        }
        match look.seen.get(machine) {
            Some(Seen::Trusted(r)) => {
                let answered = answer_in(r, sent).is_some();
                !stopped(r) && !answered && !settled_since(r, sent)
            }
            Some(Seen::Untrusted(_)) => !self.wrote_since(machine),
            _ => true,
        }
    }
}

pub fn reports(ctx: &Ctx, machines: &[String]) -> Result<Look> {
    reports_since(ctx, machines, &mut Checked::default())
}

pub fn reports_since(ctx: &Ctx, machines: &[String], checked: &mut Checked) -> Result<Look> {
    let remote = remote_name(ctx);
    let failed = fetch_reports(ctx, &remote, machines)
        .inspect_err(|_| machines.iter().for_each(|m| checked.missed(m)))?;
    let mut fleet = read_fleet(ctx)?;
    let before = fleet.seen.clone();
    let mut seen = BTreeMap::new();
    for m in machines {
        if let Some(e) = failed.get(m) {
            checked.missed(m);
            let why = format!("its report could not be fetched, so nothing from it counts: {e}");
            seen.insert(m.clone(), Seen::Untrusted(why));
            continue;
        }
        let commit = ref_commit(ctx, &report_ref(m));
        checked.found(m, commit.as_ref());
        let known = checked
            .judged
            .get(m)
            .filter(|(c, _)| Some(c) == commit.as_ref());
        let entry = match (known, commit) {
            (Some((_, entry)), _) => entry.clone(),
            (None, Some(c)) => {
                let entry = judge(ctx, &c, m, &mut fleet);
                checked.judged.insert(m.clone(), (c, entry.clone()));
                entry
            }
            (None, None) => Seen::Missing,
        };
        let entry = match entry {
            Seen::Missing if fleet.seen.get(m).is_some_and(|at| *at > 0) => {
                over_ssh(ctx, m, &fleet)
                    .or_else(|| under_the_old_name(ctx, m, &fleet).map(Seen::Renamed))
                    .unwrap_or_else(|| Seen::Untrusted(gone(m, fleet.trusted.get(m))))
            }
            other => other,
        };
        seen.insert(m.clone(), entry);
    }
    if fleet.seen != before {
        remember_seen(ctx, &fleet)?;
    }
    let unfetched = failed.into_keys().collect();
    Ok(Look {
        seen,
        unfetched,
        ..Default::default()
    })
}

fn remember_seen(ctx: &Ctx, judged: &Fleet) -> Result<()> {
    with_fleet(ctx, |fleet| {
        for (m, at) in &judged.seen {
            if fleet.trusted.get(m) == judged.trusted.get(m) {
                let latest = fleet.seen.entry(m.clone()).or_insert(0);
                *latest = (*latest).max(*at);
            }
            if !judged.renamed.contains_key(m) {
                fleet.renamed.remove(m);
            }
        }
        Ok(())
    })
}

fn settled_since(report: &Report, sent: &Sent) -> bool {
    report.settled.as_deref() == Some(sent.digest.as_str())
}

pub(crate) fn reported_since(report: &Report, sent: &Sent) -> bool {
    let known = sent.reported.get(&report.machine);
    known.is_none_or(|at| report.at > *at)
}

pub(crate) fn highest_used(report: &Report) -> u64 {
    let answered = report.answer.iter().filter(|a| a.outcome != "refused");
    report
        .taken
        .unwrap_or_else(|| answered.map(|a| a.seq).max().unwrap_or(0))
}

fn answer_in<'a>(report: &'a Report, sent: &Sent) -> Option<&'a Answer> {
    let both = [&report.counted, &report.answer].into_iter().flatten();
    let mut same_number = both.filter(|a| a.seq == sent.req.seq);
    let own = |a: &&Answer| a.digest.as_ref().is_none_or(|d| *d == sent.digest);
    let used_up = highest_used(report) >= sent.req.seq;
    let answered = same_number.clone().find(own);
    answered.or_else(|| same_number.find(|_| used_up))
}

const REPLACED: &str =
    "the request was replaced in the repository before that Mac read it; send it again";

const NEVER_RAN: &str =
    "another request took its place in the repository, and that Mac did not run this one; send it again for an answer";

const REPLACED_MAYBE_READ: &str =
    "another request took its place in the repository, and that Mac answered it, so no answer to this one will come; it may have run before that";

pub type Instead = BTreeMap<String, Option<String>>;

pub fn read_instead(seen: Option<&Seen>, sent: &Sent, there: Option<&str>) -> Option<&'static str> {
    let Seen::Trusted(r) = seen? else {
        return None;
    };
    let answered = r.answer.as_ref().and_then(|a| a.digest.as_deref());
    let last_read = r.settled.as_deref().or(answered)?;
    let took_none = r
        .taken
        .is_some_and(|taken| (1..sent.req.seq).contains(&taken));
    (reported_since(r, sent) && there == Some(last_read)).then_some(match took_none {
        true => NEVER_RAN,
        false => REPLACED_MAYBE_READ,
    })
}

pub fn answer_for<'a>(seen: Option<&'a Seen>, sent: &Sent) -> Option<Result<&'a Answer, String>> {
    match seen? {
        Seen::Trusted(r) => {
            let Some(a) = answer_in(r, sent) else {
                if settled_since(r, sent) {
                    return Some(Err(format!(
                        "it is done with the request, and a newer one has taken the place of its answer; heimr remote status on {} shows the outcome in its log",
                        r.machine
                    )));
                }
                return stopped(r).then(|| {
                    Err("remote control is off there now, and that Mac has not answered the request".into())
                });
            };
            match &a.digest {
                Some(d) if *d != sent.digest => Some(Err(REPLACED.into())),
                _ => Some(Ok(a)),
            }
        }
        Seen::Untrusted(why) => Some(Err(why.clone())),
        Seen::Renamed(_) | Seen::Missing => None,
    }
}

pub fn wait(ctx: &Ctx, machines: &[String], sent: &Sent, secs: u64) -> Result<Look> {
    wait_after(ctx, machines, sent, secs, &mut Checked::default())
}

pub fn wait_after(
    ctx: &Ctx,
    machines: &[String],
    sent: &Sent,
    secs: u64,
    checked: &mut Checked,
) -> Result<Look> {
    let start = std::time::Instant::now();
    let spinner = ui::Spinner::start(&format!(
        "Waiting for {}",
        n(machines.len(), "answer", "answers")
    ));
    let mut good: Option<Look> = None;
    let waited = (|| -> Result<Look> {
        loop {
            let mut latest = match reports_since(ctx, machines, checked) {
                Ok(l) => l,
                Err(e) => {
                    if start.elapsed().as_secs() >= secs {
                        return good.take().ok_or(e);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    continue;
                }
            };
            latest.open = machines
                .iter()
                .filter(|m| checked.still_open(&latest, m, sent))
                .cloned()
                .collect();
            let settled = machines.len() - latest.open.len();
            spinner.detail(&format!("{settled} of {}", machines.len()));
            if latest.open.is_empty() || start.elapsed().as_secs() >= secs {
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
        return Err(ui::wrong_use(format!(
            "{CONFIG_FILE} has no machine {machine}; it contains {}",
            names.join(", ")
        )));
    }
    Ok(())
}

pub(crate) fn pin(ctx: &Ctx, machine: &str, print: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        f.trusted.insert(machine.to_string(), print.to_string());
        f.seen.remove(machine);
        f.answers.remove(machine);
        Ok(())
    })
}

pub(crate) struct SignedReport {
    pub commit: String,
    pub print: String,
}

pub(crate) fn report_commit(ctx: &Ctx, machine: &str) -> Result<Option<String>> {
    fetch_branch(ctx, &remote_name(ctx), &report_branch(machine))
}

pub(crate) fn signed_report_of(ctx: &Ctx, machine: &str) -> Result<Option<SignedReport>> {
    let Some(commit) = report_commit(ctx, machine)? else {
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
    let signed = meant && signed_by(ctx, &key, &body, &signature)?;
    Ok(signed.then(|| SignedReport {
        commit,
        print: fingerprint(&key),
    }))
}

pub fn trust(ctx: &Ctx, machine: &str, print: &str) -> Result<i32> {
    let valid = print
        .strip_prefix("SHA256:")
        .is_some_and(|b| b.len() == 43 && b.bytes().all(|c| ALPHABET.contains(&c)));
    if !valid {
        return Err(ui::wrong_use(format!("{print:?} is not a key fingerprint such as SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98; heimr remote status on {machine} shows it")));
    }
    known_machine(ctx, machine)?;
    pin(ctx, machine, print)?;
    ui::done(
        Mark::Ok,
        &format!("Reports from {machine} now count only when they are signed with {print}."),
    );
    Ok(0)
}

pub fn lies_there(ctx: &Ctx, machine: &str, sent: &Sent) -> bool {
    let fetched = fetch_branch(ctx, &remote_name(ctx), REQUESTS);
    fetched.ok().flatten().is_some_and(|commit| {
        matches!(
            read_blob(ctx, &commit, &request_path(machine)),
            Ok(Some(bytes)) if digest(&[&bytes]) == sent.digest
        )
    })
}

pub fn replaced(ctx: &Ctx, asked: &[(&str, &Sent)]) -> Instead {
    if asked.is_empty() {
        return Instead::new();
    }
    let Ok(Some(commit)) = fetch_branch(ctx, &remote_name(ctx), REQUESTS) else {
        return Instead::new();
    };
    let there = |m: &str| {
        let bytes = read_blob(ctx, &commit, &request_path(m)).ok()??;
        Some(digest(&[&bytes]))
    };
    asked
        .iter()
        .map(|(m, sent)| (m.to_string(), there(m), sent))
        .filter(|(_, there, sent)| there.as_ref() != Some(&sent.digest))
        .map(|(m, there, _)| (m, there))
        .collect()
}
