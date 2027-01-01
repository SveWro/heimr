use crate::agent::without_credentials;
use crate::ctx::Ctx;
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod steps;

pub use steps::*;

#[derive(Debug, Clone, Default)]
pub struct Item {
    pub key: String,
    pub label: String,
    pub version: String,
    pub target: String,
    pub names: Vec<String>,
    pub quiet: bool,
    pub fresh: bool,
}

impl Item {
    pub fn new(key: &str, label: &str, version: &str) -> Item {
        Item {
            key: key.to_string(),
            label: label.to_string(),
            version: version.to_string(),
            target: version.to_string(),
            names: vec![key.to_string()],
            quiet: false,
            fresh: false,
        }
    }

    fn shown(&self) -> String {
        if self.version.is_empty() {
            self.label.clone()
        } else {
            format!("{} {}", self.label, self.version)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Brew,
    AppStore,
    Cargo,
    Rustup,
    Npm,
    Uv,
    Go,
    Editor(&'static str),
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Brew => "Homebrew",
            Tool::AppStore => "App Store",
            Tool::Cargo => "cargo",
            Tool::Rustup => "rustup",
            Tool::Npm => "npm",
            Tool::Uv => "uv",
            Tool::Go => "go",
            Tool::Editor(name) => name,
        }
    }

    fn events(self, line: &str, items: &[Item]) -> Vec<Event> {
        match self {
            Tool::Brew => brew_events(line, items),
            Tool::AppStore => mas_events(line, items),
            Tool::Cargo => cargo_events(line, items),
            Tool::Rustup => rustup_events(line, items),
            Tool::Editor(_) => editor_events(line, items),
            Tool::Npm | Tool::Uv | Tool::Go => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Working(usize, &'static str),
    Phase(&'static str),
    Detail(String),
    Done(usize),
    Failed(usize),
    NeedsRust(String),
    Password,
    Warning(String),
    UntrustedTaps,
    UntrustedTap(String),
    Unindexed,
    Unreachable(String),
    Error(String),
    Reason(String),
}

impl Event {
    fn names_taps(&self) -> bool {
        matches!(self, Event::UntrustedTaps | Event::UntrustedTap(_))
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub code: i32,
    pub started: Vec<bool>,
    pub reported: Vec<bool>,
    pub failed: Vec<bool>,
    pub needs: Vec<Option<String>>,
    pub password: bool,
    pub asked: Vec<bool>,
    pub errors: Vec<String>,
    pub untrusted: Vec<String>,
    pub log: Option<PathBuf>,
}

pub const BREW_ENV: [(&str, &str); 7] = [
    ("HOMEBREW_NO_COLOR", "1"),
    ("HOMEBREW_NO_EMOJI", "1"),
    ("HOMEBREW_NO_ENV_HINTS", "1"),
    ("SUDO_ASKPASS", "/usr/bin/false"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("SSH_ASKPASS", "/usr/bin/false"),
    ("SSH_ASKPASS_REQUIRE", "force"),
];

const NO_INTEL_BOTTLES: &str = "it no longer makes ready-built packages for Intel Macs, so some are built on this Mac, and that takes longer";

fn old_macos(warning: &str) -> Option<String> {
    let version = warning.trim().strip_prefix("You are using macOS ")?;
    let version = version.strip_suffix('.')?;
    let plain = version.chars().all(|c| c.is_ascii_digit() || c == '.');
    plain.then(|| {
        format!("it does not support macOS {version}, so some packages may be built on this Mac, and that takes longer")
    })
}

fn bare(name: &str) -> String {
    name.trim_matches(|c: char| matches!(c, '\'' | '"' | '`' | ':' | ','))
        .to_lowercase()
}

fn same_package(one: &str, other: &str) -> bool {
    let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    let with_source = |n: &str| n.contains('/') && !n.starts_with('/');
    if with_source(one) && with_source(other) {
        return one == other;
    }
    last(one) == last(other)
}

fn find(items: &[Item], name: &str) -> Option<usize> {
    let want = bare(name);
    if want.is_empty() || want.ends_with('/') {
        return None;
    }
    let named = |same: &dyn Fn(&str) -> bool| {
        items
            .iter()
            .position(|i| i.names.iter().any(|n| same(&bare(n))))
    };
    named(&|n| n == want).or_else(|| named(&|n| same_package(n, &want)))
}

fn password_line(t: &str) -> bool {
    let l = t.to_lowercase();
    l.contains("a password is required")
        || l.contains("no password was provided")
        || l.contains("a terminal is required to read the password")
        || l.contains("askpass")
}

pub fn brew_events(line: &str, items: &[Item]) -> Vec<Event> {
    let t = line.trim();
    if t.starts_with("sudo:") && password_line(t) {
        return vec![Event::Password];
    }
    if let Some(rest) = t.strip_prefix("Warning:") {
        return vec![if rest.contains("taps are not trusted") {
            Event::UntrustedTaps
        } else if rest.contains("You are using macOS on Intel") {
            Event::Warning(NO_INTEL_BOTTLES.to_string())
        } else {
            Event::Warning(old_macos(rest).unwrap_or_else(|| rest.trim().to_string()))
        }];
    }
    if let Some((_, tap)) = t.split_once(" from untrusted tap ") {
        let tap = tap.trim_end_matches('.').to_string();
        return vec![Event::UntrustedTaps, Event::UntrustedTap(tap)];
    }
    if let Some(tap) = line.strip_prefix("  ").filter(|t| tap_name(t)) {
        return vec![Event::UntrustedTap(tap.to_string())];
    }
    if let Some(rest) = t.strip_prefix("Error:") {
        return brew_error(rest, items);
    }
    if t.starts_with("because it is required ") || t.starts_with("because they are required ") {
        return vec![Event::Reason(t.trim_end_matches('.').to_string())];
    }
    if t.starts_with("sudo rm -rf /") && t.contains("/Cellar/") {
        return vec![Event::Reason(format!("`{t}`"))];
    }
    if let Some(rest) = t.strip_prefix("==> ") {
        return brew_step(rest, items).into_iter().collect();
    }
    if t.starts_with('✔') || t.starts_with('✘') {
        return bundle_mark(t, items).into_iter().collect();
    }
    if let Some(host) = unreachable_host(t) {
        return vec![Event::Unreachable(host)];
    }
    brew_line(t, items)
}

fn tap_name(t: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    t.split_once('/')
        .is_some_and(|(user, repo)| part(user) && part(repo))
}

fn unreachable_host(t: &str) -> Option<String> {
    let rest = t.strip_prefix("curl: (")?;
    let (_, text) = rest.split_once(") ")?;
    let host = text
        .strip_prefix("Could not resolve host: ")
        .or_else(|| text.strip_prefix("Failed to connect to "))?
        .split_whitespace()
        .next()?;
    (!host.is_empty()).then(|| host.to_string())
}

fn brew_error(rest: &str, items: &[Item]) -> Vec<Event> {
    let mut out = Vec::new();
    let rest = rest.trim();
    if let Some((name, _)) = rest.split_once(": ") {
        out.extend(find(items, name).map(Event::Failed));
    }
    if password_line(rest) {
        out.push(Event::Password);
    }
    out.push(Event::Error(rest.to_string()));
    out
}

fn brew_step(rest: &str, items: &[Item]) -> Option<Event> {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let at = |name: &str, what: &'static str| find(items, name).map(|i| Event::Working(i, what));
    match words.as_slice() {
        ["Upgrading", name] => at(name, "upgrading"),
        ["Installing", "Cask", name, ..] => at(name, "installing"),
        ["Uninstalling", "Cask", name, ..] => at(name, "removing"),
        ["Pouring", file] => at(file.split("--").next().unwrap_or(file), "installing"),
        ["Fetching", "downloads", ..] => Some(Event::Phase("downloading")),
        ["Fetching", name, ..] => at(name, "downloading").or(Some(Event::Phase("downloading"))),
        ["Downloading", ..] => Some(Event::Phase("downloading")),
        ["Installing", "dependencies:", ..] => Some(Event::Phase("installing dependencies")),
        ["Checking", "for", "dependents", ..] => Some(Event::Phase("checking dependents")),
        ["Purging", "files", "for", "version", version, "of", "Cask", name, ..] => {
            find(items, name).map(|i| {
                if items[i].fresh || (!items[i].target.is_empty() && *version == items[i].target) {
                    Event::Failed(i)
                } else {
                    Event::Done(i)
                }
            })
        }
        ["Running", ..] if rest.contains("brew cleanup") => Some(Event::Phase("cleaning up")),
        [verb, _, "dependents", ..] | [verb, _, "dependent", ..]
            if matches!(*verb, "Upgrading" | "Reinstalling") =>
        {
            Some(Event::Phase("upgrading dependents"))
        }
        _ => None,
    }
}

fn bundle_mark(t: &str, items: &[Item]) -> Option<Event> {
    let body = t.trim_start_matches(['✔', '✘', '\u{fe0e}', '\u{fe0f}', ' ']);
    let paren = body.rfind(" (")?;
    let head = &body[..paren];
    let i = find(items, head.rsplit(' ').next().unwrap_or(head))?;
    Some(if t.starts_with('✘') {
        Event::Failed(i)
    } else {
        Event::Working(i, "downloaded")
    })
}

fn brew_line(t: &str, items: &[Item]) -> Vec<Event> {
    let mut out = Vec::new();
    let words: Vec<&str> = t.split_whitespace().collect();
    match words.as_slice() {
        [verb, name, "has", "failed!"]
            if matches!(*verb, "Installing" | "Upgrading" | "Tapping") =>
        {
            out.extend(find(items, name).map(Event::Failed));
        }
        [verb, name] if matches!(*verb, "Installing" | "Upgrading" | "Tapping") => {
            out.extend(find(items, name).map(|i| Event::Working(i, "installing")));
        }
        ["Using", name] => out.extend(find(items, name).map(Event::Done)),
        ["Untapping", name, ..] => {
            out.extend(find(items, name.trim_end_matches('.')).map(Event::Done));
        }
        ["Uninstalling", path, ..] if path.contains("/Cellar/") => {
            let name = path
                .split("/Cellar/")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .unwrap_or("");
            out.extend(find(items, name).map(Event::Done));
            return out;
        }
        ["Removing:", ..] => out.push(Event::Phase("cleaning up")),
        _ => {}
    }
    if let Some(at) = t.find(" was successfully ") {
        let name = t[..at].rsplit(' ').next().unwrap_or("");
        out.extend(find(items, name).map(Event::Done));
    }
    if let Some(at) = t.find("/Cellar/") {
        let name = t[at + "/Cellar/".len()..].split('/').next().unwrap_or("");
        if t.contains(": ") {
            out.extend(find(items, name).map(Event::Done));
        }
    }
    out
}

const SIGN_IN_CANCELED: &str = "ISErrorDomain Code=-128";

fn longest_named(lower: &str, items: &[Item]) -> Option<usize> {
    let named = |item: &Item| {
        item.names
            .iter()
            .map(|n| n.to_lowercase())
            .filter(|n| !n.is_empty() && lower.contains(n))
            .map(|n| n.len())
            .max()
    };
    (0..items.len())
        .rev()
        .filter_map(|i| named(&items[i]).map(|len| (len, i)))
        .max_by_key(|(len, _)| *len)
        .map(|(_, i)| i)
}

pub fn mas_events(line: &str, items: &[Item]) -> Vec<Event> {
    let t = line.trim();
    let mut out = Vec::new();
    if password_line(t) {
        out.push(Event::Password);
        return out;
    }
    if let Some(rest) = t.strip_prefix("Warning:") {
        let text = rest.trim();
        out.push(if text.contains("not indexed in Spotlight") {
            Event::Unindexed
        } else {
            Event::Warning(text.to_string())
        });
        return out;
    }
    if let Some(rest) = t.strip_prefix("Error:") {
        let text = rest.trim();
        out.extend(
            adam_id(text)
                .and_then(|id| items.iter().position(|item| item.key == id))
                .map(Event::Failed),
        );
        out.push(Event::Error(text.to_string()));
        return out;
    }
    if t.contains(SIGN_IN_CANCELED) {
        out.push(Event::Error("no user signed in to the App Store".into()));
        return out;
    }
    let lower = t.to_lowercase();
    let Some(i) = longest_named(&lower, items) else {
        return out;
    };
    out.push(
        if ["installed", "updated", "upgraded"]
            .iter()
            .any(|w| lower.contains(w))
        {
            Event::Done(i)
        } else if lower.contains("fail") {
            Event::Failed(i)
        } else if lower.contains("download") {
            Event::Working(i, "downloading")
        } else {
            Event::Working(i, "updating")
        },
    );
    out
}

pub fn adam_id(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("ADAM ID ")?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

pub fn asked_for(outcome: &Outcome, ids: &[String], id: &str) -> bool {
    let Some(i) = ids.iter().position(|x| x == id) else {
        return false;
    };
    let placed = outcome.asked.iter().any(|a| *a);
    !placed || outcome.asked.get(i).copied().unwrap_or(false)
}

pub fn went_through(outcome: &Outcome, at: usize) -> bool {
    let is = |all: &[bool]| all.get(at).copied().unwrap_or(false);
    is(&outcome.started) && !is(&outcome.failed) && outcome.failed.contains(&true)
}

pub fn rights_again<'a>(
    ctx: &'a Ctx<'a>,
    outcome: &Outcome,
    rooted: bool,
    items: &[Item],
) -> Option<Rights<'a>> {
    if !outcome.password || rooted {
        return None;
    }
    let names: Vec<String> = items.iter().map(|i| i.label.clone()).collect();
    let rights = Rights::ask(ctx, &homebrew_asked("remove", &names));
    rights.held().then_some(rights)
}

fn rustc_needed(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("requires rustc ")?;
    let version = rest.split([' ', ',']).next()?;
    version
        .starts_with(|c: char| c.is_ascii_digit())
        .then(|| version.to_string())
}

pub const NO_PROGRAM: &str = "no bin target named ";

pub fn features_needed(text: &str) -> Option<(&str, Vec<&str>)> {
    let (target, features) = text.split_once(" requires the features: ")?;
    let program = target.strip_prefix("target `")?.split('`').next()?;
    let names = features.split(", ").map(|f| f.trim_matches('`')).collect();
    Some((program, names))
}

pub fn cargo_events(line: &str, items: &[Item]) -> Vec<Event> {
    let t = line.trim();
    let mut out = Vec::new();
    if t.starts_with("error") {
        let text = t.trim_start_matches("error:").trim();
        if text == "some crates failed to install" {
            return out;
        }
        let named = [
            "cannot install package `",
            "failed to compile `",
            "could not find `",
        ]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .and_then(|rest| rest.split([' ', '`']).next());
        out.extend(named.and_then(|n| find(items, n)).map(Event::Failed));
        out.extend(rustc_needed(text).map(Event::NeedsRust));
        out.push(Event::Error(text.to_string()));
        return out;
    }
    if t.starts_with(NO_PROGRAM) || features_needed(t).is_some() {
        out.push(Event::Error(t.to_string()));
        return out;
    }
    if let Some(v) = rustc_needed(t) {
        out.push(Event::NeedsRust(v));
        return out;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    match words.as_slice() {
        ["Installing", name, ..] => {
            out.extend(find(items, name).map(|i| Event::Working(i, "building")));
        }
        ["Compiling", krate, ..] => out.push(Event::Detail(format!("compiling {krate}"))),
        ["Updating", ..] | ["Downloading", ..] | ["Downloaded", ..] | ["Locking", ..] => {
            out.push(Event::Phase("downloading"))
        }
        ["Replaced", "package", name, ..] | ["Installed", "package", name, ..] => {
            let name = name.trim_matches('`');
            out.extend(find(items, name).map(Event::Done));
        }
        ["Ignored", "package", name, version, ..] => {
            let kept = version.trim_matches('`').trim_start_matches('v');
            out.extend(find(items, name.trim_matches('`')).map(|i| {
                if items[i].version.is_empty() || items[i].version == kept {
                    Event::Done(i)
                } else {
                    Event::Failed(i)
                }
            }));
        }
        _ => {}
    }
    out
}

pub fn rustup_events(line: &str, items: &[Item]) -> Vec<Event> {
    let t = line.trim();
    let mut out = Vec::new();
    if let Some(rest) = t.strip_prefix("error:") {
        out.push(Event::Error(rest.trim().to_string()));
        return out;
    }
    let body = t.strip_prefix("info:").map(str::trim).unwrap_or(t);
    let words: Vec<&str> = body.split_whitespace().collect();
    match words.as_slice() {
        ["syncing", "channel", "updates", "for", name, ..] => {
            let name = name.trim_matches(['\'', '`']);
            out.extend(find(items, name).map(|i| Event::Working(i, "updating")));
        }
        ["downloading", ..] => out.push(Event::Phase("downloading")),
        ["installing", ..] => out.push(Event::Phase("installing")),
        ["removing", ..] => out.push(Event::Phase("removing the old version")),
        [name, "updated", ..] => {
            out.extend(find(items, name).map(Event::Done));
        }
        _ => {}
    }
    out
}

pub const SUDO: &str = "/usr/bin/sudo";

pub const MAS_PLACES: [&str; 2] = ["/opt/homebrew/bin/mas", "/usr/local/bin/mas"];

pub fn mas_for_root(ctx: &Ctx) -> std::result::Result<String, String> {
    let Some(place) = MAS_PLACES
        .iter()
        .map(std::path::Path::new)
        .find(|p| ctx.sys.exists(p))
    else {
        return Err(format!(
            "mas is not where Homebrew installs it ({}), and heimr runs no other mas with administrator rights",
            MAS_PLACES.join(" or ")
        ));
    };
    let real = ctx.sys.resolve(place);
    match changeable_by_others(ctx, &real) {
        None => Ok(real.to_string_lossy().into_owned()),
        Some(why) => Err(format!(
            "{why}, so heimr does not run {} with administrator rights",
            real.display()
        )),
    }
}

const SUDO_GROUPS: [u32; 2] = [0, 80];

fn changeable_by_others(ctx: &Ctx, real: &std::path::Path) -> Option<String> {
    if ctx.sys.mode_of(real).is_none() || open_to_others(ctx, real) {
        return Some(format!("{} can be changed by other users", real.display()));
    }
    let mut around: Vec<PathBuf> = real.ancestors().skip(1).map(PathBuf::from).collect();
    if let Some(keg) = keg_of(real) {
        let Ok(files) = ctx.sys.list_files(&keg) else {
            return Some(format!("{} cannot be read", keg.display()));
        };
        for file in files {
            around.extend(
                file.ancestors()
                    .filter(|a| !a.as_os_str().is_empty())
                    .map(|a| keg.join(a)),
            );
        }
    }
    around
        .into_iter()
        .find(|p| open_to_others(ctx, p))
        .map(|p| format!("{} can be changed by other users", p.display()))
}

fn open_to_others(ctx: &Ctx, path: &std::path::Path) -> bool {
    let Some(mode) = ctx.sys.mode_of(path) else {
        return false;
    };
    mode & 0o002 != 0
        || (mode & 0o020 != 0
            && !ctx
                .sys
                .group_of(path)
                .is_some_and(|g| SUDO_GROUPS.contains(&g)))
}

fn keg_of(path: &std::path::Path) -> Option<PathBuf> {
    let parts: Vec<_> = path.components().collect();
    let cellar = parts.iter().position(|c| c.as_os_str() == "Cellar")?;
    (parts.len() > cellar + 3).then(|| parts[..cellar + 3].iter().collect())
}

pub struct Rights<'a> {
    ctx: &'a Ctx<'a>,
    held: bool,
}

impl<'a> Rights<'a> {
    pub fn ask(ctx: &'a Ctx<'a>, why: &str) -> Rights<'a> {
        Rights {
            ctx,
            held: root(ctx, why),
        }
    }

    pub fn held(&self) -> bool {
        self.held
    }
}

impl Drop for Rights<'_> {
    fn drop(&mut self) {
        if self.held {
            let _ = self.ctx.sys.run(SUDO, &["-k"]);
        }
    }
}

pub fn root(ctx: &Ctx, why: &str) -> bool {
    if ctx.no_root {
        return false;
    }
    if ctx
        .sys
        .run(SUDO, &["-n", "true"])
        .map(|o| o.ok())
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(password) = &ctx.password {
        return ctx
            .sys
            .run_input(
                SUDO,
                &["-S", "-v", "-p", ""],
                format!("{password}\n").as_bytes(),
            )
            .map(|o| o.ok())
            .unwrap_or(false);
    }
    if !ctx.terminal || ui::ui().quiet {
        return false;
    }
    ask_password(ctx.sys, why)
}

pub fn ask_password(sys: &dyn crate::system::System, why: &str) -> bool {
    let why = ui::flat(why);
    let explained = ui::asking(&format!("{why}; {}", answer_with(sys)));
    ui::title_show(&format!("heimr: {why}"));
    let prompt = sudo_prompt(&why, explained);
    let held = sys
        .run_inherit_env(SUDO, &["-v"], &[("SUDO_PROMPT", prompt.as_str())])
        .map(|c| c == 0)
        .unwrap_or(false);
    ui::title_back();
    held
}

pub fn sudo_prompt(why: &str, explained: bool) -> String {
    if explained {
        "Password for %p: ".into()
    } else {
        format!("heimr: {}. Password for %p: ", why.replace('%', "%%"))
    }
}

pub fn answer_with(sys: &dyn crate::system::System) -> &'static str {
    let pam = sys
        .read(std::path::Path::new(crate::areas::sudo::SUDO_LOCAL))
        .ok()
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let remote = sys.env_var("SSH_CONNECTION").is_some() || sys.env_var("SSH_TTY").is_some();
    let detached = sys.env_var("TMUX").is_some() && !crate::areas::sudo::reaches_tmux(&pam);
    if crate::areas::sudo::has_touch_id(&pam) && !remote && !detached {
        "macOS asks for Touch ID or the password"
    } else {
        "macOS asks for the password"
    }
}

pub fn homebrew_asked(doing: &str, names: &[String]) -> String {
    if names.is_empty() {
        return "Homebrew asked for administrator rights".into();
    }
    format!(
        "Homebrew asked for administrator rights to {doing} {}",
        crate::agent::listing(names)
    )
}

type LogKey = (PathBuf, String, PathBuf);

static LOGS: Mutex<Vec<LogKey>> = Mutex::new(Vec::new());

fn local_stamp() -> String {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!(
        "{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn log_for(ctx: &Ctx, tag: &str) -> (PathBuf, bool) {
    let mut logs = LOGS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, path)) = logs.iter().find(|(h, t, _)| h == &ctx.home && t == tag) {
        return (path.clone(), false);
    }
    let stamp = local_stamp();
    let dir = ctx.home.join("Library/Logs/heimr");
    let mut n = 1;
    let path = loop {
        let name = if n == 1 {
            format!("{tag}-{stamp}.log")
        } else {
            format!("{tag}-{stamp}-{n}.log")
        };
        let path = dir.join(name);
        if !ctx.sys.exists(&path) {
            break path;
        }
        n += 1;
    };
    logs.push((ctx.home.clone(), tag.to_string(), path.clone()));
    (path, true)
}

#[derive(Clone, Copy)]
pub struct Job<'a> {
    pub tag: &'a str,
    pub title: &'a str,
    pub tool: Tool,
    pub cmd: &'a str,
    pub args: &'a [&'a str],
    pub env: &'a [(&'a str, &'a str)],
    pub items: &'a [Item],
    pub keep_root: bool,
}

pub fn run(ctx: &Ctx, job: &Job) -> Result<Outcome> {
    run_showing(ctx, job, true)
}

pub fn run_holding_errors(ctx: &Ctx, job: &Job) -> Result<Outcome> {
    run_showing(ctx, job, false)
}

fn run_showing(ctx: &Ctx, job: &Job, show_errors: bool) -> Result<Outcome> {
    let Job {
        tag,
        title,
        tool,
        cmd,
        args,
        env,
        items,
        keep_root,
    } = *job;
    let log = open_log(ctx, tag, cmd, args);
    let progress = ui::Progress::start(title, items.len());
    let mut track = Tracker::new(items.len());
    let mut refreshed = Instant::now();
    let (mut looked, mut asked): (Option<Instant>, bool) = (None, false);
    let mut env: Vec<(&str, &str)> = env.to_vec();
    if keep_root && tool == Tool::Brew {
        env.push(("HOMEBREW_SUDO_CHECKED", "1"));
    }
    let code = ctx.sys.run_lines(cmd, args, &env, &mut |line| {
        if keep_root && refreshed.elapsed() >= Duration::from_secs(60) {
            let _ = ctx.sys.run(SUDO, &["-n", "-v"]);
            refreshed = Instant::now();
        }
        let Some(line) = &line.map(without_credentials) else {
            if tool == Tool::Brew && !asked && permission_wanted(ctx, &mut looked) {
                asked = true;
                write_log(ctx, log.as_deref(), PERMISSION);
                ui::warn(PERMISSION);
            }
            return;
        };
        write_log(ctx, log.as_deref(), &ui::sanitize(line));
        progress.trace(line);
        let events = tool.events(line, items);
        let mut detail_now: Option<String> = None;
        track.lists_taps &= events.iter().any(Event::names_taps);
        for ev in events {
            if let Some(text) = track.take(ev, items, &progress) {
                detail_now = Some(text);
            }
        }
        let detail = track.detail(detail_now, items);
        progress.set(track.finished(), detail.trim());
    });
    progress.stop();
    track.note_unindexed();
    track.note_unreachable();
    for w in &track.warnings {
        ui::warn(&format!("{}: {w}", tool.name()));
    }
    if show_errors {
        for e in &track.errors {
            ui::mark(Mark::Fail, &format!("{}: {e}", tool.name()));
        }
    }
    Ok(track.outcome(code?, log))
}

fn open_log(ctx: &Ctx, tag: &str, cmd: &str, args: &[&str]) -> Option<PathBuf> {
    let (path, fresh) = log_for(ctx, tag);
    let header = without_credentials(&format!("$ {cmd} {}\n", args.join(" ")));
    let written = if fresh {
        ctx.sys.write(&path, header.as_bytes(), Some(0o600))
    } else {
        ctx.sys.append(&path, format!("\n{header}").as_bytes())
    };
    written.ok().map(|_| path)
}

fn write_log(ctx: &Ctx, log: Option<&std::path::Path>, line: &str) {
    if let Some(p) = log {
        let _ = ctx.sys.append(p, format!("{line}\n").as_bytes());
    }
}

const LOOK_EVERY: Duration = Duration::from_secs(5);
const ASKING_SECS: u64 = 15;
const PERMISSION: &str = "macOS may be asking on the screen of this Mac whether another app may be controlled; without an answer Homebrew continues after 2 minutes";

fn permission_wanted(ctx: &Ctx, looked: &mut Option<Instant>) -> bool {
    if looked.is_some_and(|at| at.elapsed() < LOOK_EVERY) {
        return false;
    }
    *looked = Some(Instant::now());
    ctx.sys
        .run("/bin/ps", &["-axo", "pid=,ppid=,etime=,ucomm="])
        .is_ok_and(|table| script_waits(&table.stdout_str(), std::process::id()))
}

pub fn script_waits(table: &str, root: u32) -> bool {
    let mut parents: HashMap<u32, u32> = HashMap::new();
    let mut waiting: Vec<u32> = Vec::new();
    for line in table.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [pid, parent, age, name, ..] = words[..] else {
            continue;
        };
        let (Ok(pid), Ok(parent)) = (pid.parse(), parent.parse()) else {
            continue;
        };
        parents.insert(pid, parent);
        if name == "osascript" && seconds(age).is_some_and(|s| s >= ASKING_SECS) {
            waiting.push(pid);
        }
    }
    waiting.iter().any(|pid| {
        std::iter::successors(Some(*pid), |p| parents.get(p).copied())
            .take(parents.len() + 1)
            .any(|p| p == root)
    })
}

fn seconds(age: &str) -> Option<u64> {
    let (days, clock) = age.split_once('-').unwrap_or(("0", age));
    clock
        .split(':')
        .try_fold(0, |sum, part| Some(sum * 60 + part.parse::<u64>().ok()?))
        .and_then(|s| Some(days.parse::<u64>().ok()? * 86_400 + s))
}

pub fn keep_output(
    ctx: &Ctx,
    tag: &str,
    (cmd, args): (&str, &[&str]),
    said: &Output,
) -> Option<PathBuf> {
    let text = [said.stdout_str().trim_end(), said.stderr.trim_end()]
        .iter()
        .filter(|t| !t.is_empty())
        .flat_map(|t| t.lines())
        .map(|l| format!("{}\n", ui::sanitize(&without_credentials(l))))
        .collect::<String>();
    if text.is_empty() {
        return None;
    }
    let log = open_log(ctx, tag, cmd, args)?;
    ctx.sys.append(&log, text.as_bytes()).ok().map(|_| log)
}

fn push_new(list: &mut Vec<String>, text: String) {
    if !list.contains(&text) {
        list.push(text);
    }
}

struct Tracker {
    started: Vec<bool>,
    reported: Vec<bool>,
    failed: Vec<bool>,
    needs: Vec<Option<String>>,
    last_failed: Option<usize>,
    last_named: Option<usize>,
    warnings: Vec<String>,
    errors: Vec<String>,
    unreachable: Vec<String>,
    password: bool,
    asked: Vec<bool>,
    password_pending: bool,
    current: Option<usize>,
    phase: &'static str,
    unindexed: usize,
    lists_taps: bool,
    untrusted: Vec<String>,
}

impl Tracker {
    fn new(len: usize) -> Self {
        Tracker {
            started: vec![false; len],
            reported: vec![false; len],
            failed: vec![false; len],
            needs: vec![None; len],
            last_failed: None,
            last_named: None,
            warnings: Vec::new(),
            errors: Vec::new(),
            unreachable: Vec::new(),
            password: false,
            asked: vec![false; len],
            password_pending: false,
            current: None,
            phase: "",
            unindexed: 0,
            lists_taps: false,
            untrusted: Vec::new(),
        }
    }

    fn take(&mut self, ev: Event, items: &[Item], progress: &ui::Progress) -> Option<String> {
        match ev {
            Event::Working(i, what) => {
                self.started[i] = true;
                self.current = Some(i);
                self.last_named = Some(i);
                self.phase = what;
            }
            Event::Phase(what) => {
                self.current = None;
                self.last_named = None;
                self.phase = what;
            }
            Event::Detail(text) => return Some(text),
            Event::Done(i) => {
                if !self.reported[i] && !self.failed[i] {
                    self.reported[i] = true;
                    if !items[i].quiet {
                        progress.result(Mark::Ok, &items[i].shown());
                    }
                }
            }
            Event::Failed(i) => {
                self.last_failed = Some(i);
                self.last_named = Some(i);
                if std::mem::take(&mut self.password_pending) {
                    self.asked[i] = true;
                }
                if !self.failed[i] {
                    self.failed[i] = true;
                    progress.result(Mark::Fail, &format!("{}: failed", items[i].label));
                }
            }
            Event::NeedsRust(v) => self.needs_rust(v),
            Event::Password => self.password_asked(),
            Event::Unindexed => self.unindexed += 1,
            Event::Warning(w) => push_new(&mut self.warnings, w),
            Event::UntrustedTaps => self.lists_taps = true,
            Event::UntrustedTap(tap) if self.lists_taps => push_new(&mut self.untrusted, tap),
            Event::UntrustedTap(_) => {}
            Event::Unreachable(host) => push_new(&mut self.unreachable, host),
            Event::Error(e) => push_new(&mut self.errors, e),
            Event::Reason(why) => {
                if let Some(last) = self.errors.last_mut() {
                    last.push_str(&format!(" {why}"));
                }
            }
        }
        None
    }

    fn password_asked(&mut self) {
        self.password = true;
        match self.last_named {
            Some(i) => self.asked[i] = true,
            None => self.password_pending = true,
        }
    }

    fn note_unreachable(&mut self) {
        if self.errors.is_empty() || self.unreachable.is_empty() {
            return;
        }
        self.errors.push(format!(
            "{} could not be reached, so the download failed; once the network is back, the next run tries again",
            crate::agent::listing(&self.unreachable)
        ));
    }

    fn needs_rust(&mut self, v: String) {
        if let Some(i) = self.last_failed {
            let higher = self.needs[i]
                .as_deref()
                .is_none_or(|n| crate::areas::packages::older(n, &v) == Some(true));
            if higher {
                self.needs[i] = Some(v);
            }
        }
    }

    fn note_unindexed(&mut self) {
        if self.unindexed > 0 {
            self.warnings.push(format!(
                "Spotlight had not indexed {}, and mas asked it to catch up",
                crate::output::n(self.unindexed, "app", "apps")
            ));
        }
    }

    fn finished(&self) -> usize {
        self.reported
            .iter()
            .zip(&self.failed)
            .filter(|(r, f)| **r || **f)
            .count()
    }

    fn detail(&self, detail_now: Option<String>, items: &[Item]) -> String {
        match (detail_now, self.current) {
            (Some(text), _) => text,
            (None, Some(i)) => format!("{} {}", self.phase, items[i].label),
            (None, None) => self.phase.to_string(),
        }
    }

    fn outcome(self, code: i32, log: Option<PathBuf>) -> Outcome {
        Outcome {
            code,
            started: self.started,
            reported: self.reported,
            failed: self.failed,
            needs: self.needs,
            password: self.password,
            asked: self.asked,
            errors: self.errors,
            untrusted: self.untrusted,
            log,
        }
    }
}
