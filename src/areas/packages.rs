use crate::areas::{self, Area, AreaKind, Done};
use crate::config::Desired;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val, Versions};
use crate::search;
use crate::system::System;
use crate::taps::tap_key;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, InlineTable, Item, TableLike, Value};

pub struct Packages;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PackageKind {
    Tap,
    Formula,
    Cask,
    Mas,
    Vscode,
    Cargo,
    Go,
    Npm,
    Uv,
}

impl PackageKind {
    pub const ALL: [PackageKind; 9] = [
        PackageKind::Tap,
        PackageKind::Formula,
        PackageKind::Cask,
        PackageKind::Mas,
        PackageKind::Vscode,
        PackageKind::Cargo,
        PackageKind::Go,
        PackageKind::Npm,
        PackageKind::Uv,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PackageKind::Tap => "tap",
            PackageKind::Formula => "formula",
            PackageKind::Cask => "cask",
            PackageKind::Mas => "mas",
            PackageKind::Vscode => "vscode",
            PackageKind::Cargo => "cargo",
            PackageKind::Go => "go",
            PackageKind::Npm => "npm",
            PackageKind::Uv => "uv",
        }
    }

    pub fn parse(text: &str) -> Option<PackageKind> {
        PackageKind::ALL.into_iter().find(|k| k.name() == text)
    }

    pub fn list_key(self) -> &'static str {
        match self {
            PackageKind::Tap => "taps",
            PackageKind::Formula => "formulae",
            PackageKind::Cask => "casks",
            PackageKind::Mas => "appstore",
            PackageKind::Vscode => "vscode",
            PackageKind::Cargo => "cargo",
            PackageKind::Go => "go",
            PackageKind::Npm => "npm",
            PackageKind::Uv => "uv",
        }
    }
}

impl std::fmt::Display for PackageKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self.name())
    }
}

pub const UNREADABLE: &str = "list not readable";

pub const FOLDER_FIRST: &str = "records its folder first";

#[derive(Debug, Default)]
pub struct Installed {
    pub formulae: HashSet<String>,
    pub formulae_requested: Vec<String>,
    pub outdated_deps: Vec<String>,
    pub casks: HashSet<String>,
    pub cask_tokens: Vec<String>,
    pub cask_apps: HashSet<String>,
    pub taps: HashSet<String>,
    pub taps_read: bool,
    pub mas: Option<HashMap<u64, String>>,
    pub vscode: Option<Vec<String>>,
    pub cargo: Option<Vec<String>>,
    pub cargo_present: Option<Vec<String>>,
    pub cargo_foreign: HashMap<String, String>,
    pub go: Option<Vec<String>>,
    pub npm: Option<Vec<String>>,
    pub uv: Option<Vec<String>>,
    pub versions: HashMap<EntryId, Versions>,
    pub formula_aliases: HashMap<String, String>,
    pub cask_aliases: HashMap<String, String>,
}

impl Installed {
    pub fn has_formula(&self, wanted: &str) -> bool {
        self.formulae.contains(wanted) || self.formulae.contains(&wanted.to_lowercase())
    }

    pub fn has_cask(&self, wanted: &str) -> bool {
        self.casks.contains(wanted) || self.casks.contains(&wanted.to_lowercase())
    }

    pub fn has_tap(&self, wanted: &str) -> bool {
        self.taps.contains(wanted) || self.taps.contains(&wanted.to_lowercase())
    }
}

fn other_names(v: &serde_json::Value, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .flat_map(|k| v[*k].as_array().into_iter().flatten())
        .filter_map(|n| n.as_str())
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

fn third_party(full: &str, core: &str) -> bool {
    full.contains('/') && !full.starts_with(core)
}

pub fn parse_brew_info(json: &[u8], inst: &mut Installed) -> Result<()> {
    let v: serde_json::Value =
        serde_json::from_slice(json).context("brew info returned no JSON")?;
    if !v["formulae"].is_array() || !v["casks"].is_array() {
        bail!("brew info --json=v2 has no formulae and casks lists; a newer Homebrew may have changed its format");
    }
    for f in v["formulae"].as_array().into_iter().flatten() {
        read_formula(f, inst);
    }
    for c in v["casks"].as_array().into_iter().flatten() {
        read_cask(c, inst);
    }
    Ok(())
}

fn read_formula(f: &serde_json::Value, inst: &mut Installed) {
    let name = f["name"].as_str().unwrap_or("").to_string();
    let full = f["full_name"].as_str().unwrap_or("").to_string();
    let requested = f["installed"]
        .as_array()
        .map(|a| {
            a.iter()
                .any(|i| i["installed_on_request"].as_bool().unwrap_or(false))
        })
        .unwrap_or(false);
    let versions = formula_versions(f);
    if versions.outdated && !versions.held && !requested {
        inst.outdated_deps
            .push(if third_party(&full, "homebrew/core/") {
                full.clone()
            } else {
                name.clone()
            });
    }
    inst.versions.insert(
        EntryId::Package(PackageKind::Formula, name.clone()),
        versions.clone(),
    );
    inst.versions.insert(
        EntryId::Package(PackageKind::Formula, full.clone()),
        versions,
    );
    inst.formulae.insert(name.clone());
    inst.formulae.insert(full.clone());
    let known_as = if third_party(&full, "homebrew/core/") {
        full
    } else {
        name
    };
    for other in other_names(f, &["aliases", "oldnames"]) {
        inst.formulae.insert(other.clone());
        inst.formula_aliases.insert(other, known_as.clone());
    }
    if requested {
        inst.formulae_requested.push(known_as);
    }
}

fn formula_versions(f: &serde_json::Value) -> Versions {
    let stable = f["versions"]["stable"].as_str().unwrap_or("");
    let revision = f["revision"].as_u64().unwrap_or(0);
    Versions {
        installed: f["linked_keg"]
            .as_str()
            .or_else(|| {
                f["installed"]
                    .as_array()
                    .and_then(|a| a.last())
                    .and_then(|i| i["version"].as_str())
            })
            .unwrap_or("")
            .to_string(),
        available: if revision > 0 && !stable.is_empty() {
            format!("{stable}_{revision}")
        } else {
            stable.to_string()
        },
        outdated: f["outdated"].as_bool().unwrap_or(false),
        held: f["pinned"].as_bool().unwrap_or(false),
        updates_itself: false,
        brew_pinned: f["pinned"].as_bool().unwrap_or(false),
        needs: None,
    }
}

fn read_cask(c: &serde_json::Value, inst: &mut Installed) {
    let tok = c["token"].as_str().unwrap_or("").to_string();
    let full = c["full_token"].as_str().unwrap_or("").to_string();
    let versions = cask_versions(c);
    inst.versions.insert(
        EntryId::Package(PackageKind::Cask, tok.clone()),
        versions.clone(),
    );
    inst.versions
        .insert(EntryId::Package(PackageKind::Cask, full.clone()), versions);
    inst.casks.insert(tok.clone());
    inst.casks.insert(full.clone());
    let artifacts = c["artifacts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    inst.cask_apps.extend(
        crate::bundles::from_artifacts(artifacts)
            .iter()
            .map(|a| app_bare(a)),
    );
    let known_as = if third_party(&full, "homebrew/cask/") {
        full
    } else {
        tok
    };
    for other in other_names(c, &["old_tokens"]) {
        inst.casks.insert(other.clone());
        inst.cask_aliases.insert(other, known_as.clone());
    }
    inst.cask_tokens.push(known_as);
}

fn cask_versions(c: &serde_json::Value) -> Versions {
    let offered = c["version"].as_str().unwrap_or("").to_string();
    let first = offered.split(',').next().unwrap_or("").to_string();
    let bundle = c["bundle_short_version"]
        .as_str()
        .filter(|b| !placeholder(b));
    let long = c["bundle_version"].as_str();
    Versions {
        installed: bundle
            .or_else(|| c["installed"].as_str())
            .unwrap_or("")
            .to_string(),
        outdated: c["outdated"].as_bool().unwrap_or(false)
            && bundle.is_none_or(|b| behind(b, long, &offered).unwrap_or(!same_version(b, &first))),
        available: offered,
        held: c["pinned"].as_bool().unwrap_or(false),
        updates_itself: c["auto_updates"].as_bool().unwrap_or(false),
        brew_pinned: c["pinned"].as_bool().unwrap_or(false),
        needs: None,
    }
}

pub fn parse_mas_list(text: &str) -> HashMap<u64, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((id, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(id) = id.parse::<u64>() else { continue };
        let name = match rest.trim().rsplit_once(" (") {
            Some((n, _)) => n.trim(),
            None => rest.trim(),
        };
        out.insert(id, name.to_string());
    }
    out
}

pub fn parse_crates2(json: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else {
        return vec![];
    };
    let mut out: Vec<String> = v["installs"]
        .as_object()
        .map(|m| {
            m.keys()
                .filter(|k| !k.contains("path+file"))
                .filter_map(|k| k.split_whitespace().next().map(String::from))
                .filter(|name| name != "heimr")
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CargoSource {
    Registry,
    Git {
        url: String,
        reference: Option<(String, String)>,
        rev: String,
    },
    Path(String),
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoInstall {
    pub name: String,
    pub version: String,
    pub source: CargoSource,
    pub options: Vec<String>,
}

fn cargo_options(record: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let features: Vec<&str> = record["features"]
        .as_array()
        .map(|a| a.iter().filter_map(|f| f.as_str()).collect())
        .unwrap_or_default();
    if !features.is_empty() {
        out.push("--features".to_string());
        out.push(features.join(","));
    }
    if record["all_features"].as_bool() == Some(true) {
        out.push("--all-features".to_string());
    }
    if record["no_default_features"].as_bool() == Some(true) {
        out.push("--no-default-features".to_string());
    }
    if let Some(profile) = record["profile"].as_str().filter(|p| *p != "release") {
        out.push("--profile".to_string());
        out.push(profile.to_string());
    }
    out
}

pub fn git_env() -> Vec<(String, String)> {
    let ssh = std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh".to_string());
    vec![
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        (
            "GIT_SSH_COMMAND".into(),
            format!("{ssh} -o BatchMode=yes -o ConnectTimeout=10"),
        ),
        ("SSH_ASKPASS".into(), "/usr/bin/false".into()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        ("CARGO_NET_GIT_FETCH_WITH_CLI".into(), "true".into()),
    ]
}

pub fn parse_cargo_key(key: &str) -> Option<CargoInstall> {
    let (head, source) = key.split_once(" (")?;
    let (name, version) = head.split_once(' ')?;
    let source = source.strip_suffix(')')?;
    let source = if source == "registry+https://github.com/rust-lang/crates.io-index"
        || source.starts_with("sparse+https://index.crates.io/")
    {
        CargoSource::Registry
    } else if let Some(git) = source.strip_prefix("git+") {
        let (address, rev) = git.split_once('#')?;
        let (url, query) = match address.split_once('?') {
            Some((u, q)) => (u, Some(q)),
            None => (address, None),
        };
        let reference = query.and_then(|q| {
            q.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        });
        CargoSource::Git {
            url: url.to_string(),
            reference,
            rev: rev.to_string(),
        }
    } else if let Some(path) = source.strip_prefix("path+file://") {
        CargoSource::Path(percent_decoded(path))
    } else {
        CargoSource::Other(source.to_string())
    };
    Some(CargoInstall {
        name: name.to_string(),
        version: version.to_string(),
        source,
        options: Vec::new(),
    })
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn foreign_source(install: &CargoInstall) -> Option<String> {
    match &install.source {
        CargoSource::Registry => None,
        CargoSource::Git { url, .. } => Some(url.clone()),
        CargoSource::Path(dir) => Some(dir.clone()),
        CargoSource::Other(source) => Some(
            source
                .strip_prefix("registry+")
                .or_else(|| source.strip_prefix("sparse+"))
                .unwrap_or(source)
                .to_string(),
        ),
    }
}

pub fn foreign_note(source: &str) -> String {
    format!("installed from {source}; heimr reproduces only crates from crates.io")
}

pub fn cargo_installs(sys: &dyn System) -> Vec<CargoInstall> {
    let Ok(Some(bytes)) = sys.read(&sys.cargo_home().join(".crates2.json")) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    v["installs"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, record)| {
                    let mut install = parse_cargo_key(k)?;
                    install.options = cargo_options(record);
                    Some(install)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn index_path(name: &str) -> String {
    let n = name.to_lowercase();
    match n.len() {
        1 => format!("1/{n}"),
        2 => format!("2/{n}"),
        3 => format!("3/{}/{n}", &n[..1]),
        _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

pub fn latest_stable_needs(index: &str) -> Option<(String, Option<String>)> {
    index
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| !v["yanked"].as_bool().unwrap_or(false))
        .filter_map(|v| {
            let version = v["vers"].as_str()?.to_string();
            let needs = v["rust_version"].as_str().map(String::from);
            Some((version, needs))
        })
        .filter(|(v, _)| !v.contains('-'))
        .max_by(|a, b| compare(&a.0, &b.0).unwrap_or(std::cmp::Ordering::Equal))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Found(String),
    Missing,
    Offline,
}

pub fn cargo_latest_needs(sys: &dyn System, name: &str) -> (Lookup, Option<String>) {
    let url = format!("https://index.crates.io/{}", index_path(name));
    let Ok(out) = sys.run(
        "curl",
        &[
            "-q",
            "-sL",
            "--max-time",
            "5",
            "-w",
            "%{stderr}%{http_code}",
            &url,
        ],
    ) else {
        return (Lookup::Offline, None);
    };
    if !out.ok() {
        return (Lookup::Offline, None);
    }
    match out.stderr.trim() {
        "200" => match latest_stable_needs(&out.stdout_str()) {
            Some((v, needs)) => (Lookup::Found(v), needs),
            None => (Lookup::Missing, None),
        },
        "404" => (Lookup::Missing, None),
        _ => (Lookup::Offline, None),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolchain {
    pub name: String,
    pub installed: String,
    pub available: Option<String>,
}

pub fn parse_rustup_check(text: &str) -> Vec<Toolchain> {
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_string();
    text.lines()
        .filter_map(|line| {
            let (name, tail) = line.trim().split_once(" - ")?;
            let (status, rest) = tail.split_once(':')?;
            let status = status.trim().to_lowercase();
            let (installed, available) = match rest.split_once("->") {
                Some((from, to)) => (first(from), Some(first(to))),
                None => (first(rest), None),
            };
            let current = status.starts_with("up to date");
            if installed.is_empty() || !(current || status.starts_with("update available")) {
                return None;
            }
            Some(Toolchain {
                name: name.trim().to_string(),
                installed,
                available: available.filter(|_| !current),
            })
        })
        .collect()
}

pub fn rustup_check(sys: &dyn System) -> Result<Vec<Toolchain>> {
    let out = sys.run_timeout("rustup", &["check"], 60)?;
    if !matches!(out.code, 0 | 100) {
        let stdout = out.stdout_str();
        let why = out
            .stderr
            .lines()
            .chain(stdout.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("no reason given")
            .to_string();
        anyhow::bail!(why);
    }
    Ok(parse_rustup_check(&out.stdout_str()))
}

pub fn rustc_version(sys: &dyn System) -> Option<String> {
    let out = sys.run("rustc", &["--version"]).ok().filter(|o| o.ok())?;
    out.stdout_str().split_whitespace().nth(1).map(String::from)
}

pub fn rustc_path(sys: &dyn System) -> Option<String> {
    let out = sys
        .run("/usr/bin/which", &["rustc"])
        .ok()
        .filter(|o| o.ok())?;
    let path = out.stdout_str().trim().to_string();
    (!path.is_empty()).then_some(path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub name: String,
    pub overridden: Option<String>,
}

pub fn parse_active_toolchain(text: &str) -> Option<Active> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (name, why) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let why = why
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    Some(Active {
        name: name.to_string(),
        overridden: (!why.is_empty() && why != "default").then(|| why.to_string()),
    })
}

pub fn active_toolchain(sys: &dyn System) -> Option<Active> {
    let out = sys
        .run("rustup", &["show", "active-toolchain"])
        .ok()
        .filter(|o| o.ok())?;
    parse_active_toolchain(&out.stdout_str())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Release {
    Found { version: String, tag: String },
    NoReleases,
    Unreachable,
}

pub fn latest_release(sys: &dyn System, url: &str) -> Release {
    match release_tags(sys, url) {
        None => Release::Unreachable,
        Some(tags) => tags
            .into_iter()
            .next()
            .map(|(version, tag)| Release::Found { version, tag })
            .unwrap_or(Release::NoReleases),
    }
}

pub fn release_tags(sys: &dyn System, url: &str) -> Option<Vec<(String, String)>> {
    let env = git_env();
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let out = sys
        .run_env_timeout("git", &["ls-remote", "--tags", "--refs", url], &env, 20)
        .ok()
        .filter(|o| o.ok())?;
    let mut tags: Vec<(String, String)> = out
        .stdout_str()
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(_, r)| r.trim().to_string()))
        .filter_map(|r| r.strip_prefix("refs/tags/").map(String::from))
        .filter_map(|tag| {
            let version = tag.strip_prefix('v').unwrap_or(&tag).to_string();
            let parts: Vec<&str> = version.split('.').collect();
            let semver = parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
            semver.then_some((version, tag))
        })
        .collect();
    tags.sort_by(|a, b| compare(&b.0, &a.0).unwrap_or(std::cmp::Ordering::Equal));
    Some(tags)
}

pub fn untracked_copy(sys: &dyn System, exe: &Path) -> bool {
    sys.resolve(exe) == sys.resolve(&sys.cargo_home().join("bin/heimr"))
        && !cargo_installs(sys).iter().any(|i| i.name == "heimr")
}

pub fn from_installer(sys: &dyn System) -> bool {
    std::env::current_exe().is_ok_and(|exe| untracked_copy(sys, &exe))
}

pub fn repository() -> Option<&'static str> {
    let repo = env!("CARGO_PKG_REPOSITORY");
    (!repo.is_empty() && !repo.contains("OWNER")).then_some(repo)
}

pub fn installer_command() -> Option<String> {
    repository().map(|repo| {
        format!(
            "curl --proto '=https' --tlsv1.2 -LsSf {repo}/releases/latest/download/heimr-installer.sh | sh"
        )
    })
}

pub fn from_homebrew() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .is_some_and(|p| p.to_string_lossy().contains("/Cellar/heimr/"))
}

pub fn git_head(
    sys: &dyn System,
    url: &str,
    reference: Option<&(String, String)>,
) -> Option<String> {
    let wanted: Vec<String> = match reference {
        Some((kind, name)) if kind == "branch" => vec![format!("refs/heads/{name}")],
        Some((kind, name)) if kind == "tag" => {
            vec![
                format!("refs/tags/{name}"),
                format!("refs/tags/{name}^{{}}"),
            ]
        }
        Some(_) => return None,
        None => vec!["HEAD".to_string()],
    };
    let env = git_env();
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut args = vec!["ls-remote", url];
    args.extend(wanted.iter().map(String::as_str));
    let out = sys.run_env_timeout("git", &args, &env, 20).ok()?;
    if !out.ok() {
        return None;
    }
    let text = out.stdout_str();
    let lines: Vec<(&str, &str)> = text.lines().filter_map(|l| l.split_once('\t')).collect();
    lines
        .iter()
        .find(|(_, name)| name.ends_with("^{}"))
        .or_else(|| lines.first())
        .map(|(hash, _)| hash.trim().to_string())
}

fn npm_listed(json: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(json)
        .is_ok_and(|v| v.is_object() && v.get("error").is_none())
}

pub fn parse_npm_ls(json: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else {
        return vec![];
    };
    let mut out: Vec<String> = v["dependencies"]
        .as_object()
        .map(|m| {
            m.keys()
                .filter(|k| *k != "npm" && *k != "corepack")
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

pub fn parse_go_version(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        (it.next() == Some("path"))
            .then(|| it.next().map(String::from))
            .flatten()
    })
}

pub fn parse_uv_tool_list(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.starts_with(' ') && !l.starts_with('-') && !l.trim().is_empty())
        .filter_map(|l| l.split_whitespace().next().map(String::from))
        .collect()
}

pub fn parse_uv_spellings(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| l.starts_with(|c: char| c.is_ascii_alphanumeric()))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?;
            let version = words.next()?;
            if version.len() < 2 || !version.starts_with('v') {
                return None;
            }
            let mut extras: Vec<&str> = line
                .split_once("[extras:")
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(inside, _)| {
                    inside
                        .split(',')
                        .map(str::trim)
                        .filter(|e| !e.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            extras.sort_unstable();
            extras.dedup();
            let spelled = if extras.is_empty() {
                name.to_string()
            } else {
                format!("{name}[{}]", extras.join(","))
            };
            Some((name.to_string(), spelled))
        })
        .collect()
}

pub fn uv_spellings(sys: &dyn System) -> Vec<(String, String)> {
    match sys.run(
        "uv",
        &[
            "tool",
            "list",
            "--show-with",
            "--show-extras",
            "--show-version-specifiers",
        ],
    ) {
        Ok(o) if o.ok() => parse_uv_spellings(&o.stdout_str()),
        _ => Vec::new(),
    }
}

fn filled_lines(o: &crate::system::Output) -> Vec<String> {
    o.stdout_str()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn lines_of(sys: &dyn System, cmd: &str, args: &[&str]) -> Option<Vec<String>> {
    match sys.run(cmd, args) {
        Ok(o) if o.ok() => Some(filled_lines(&o)),
        _ => None,
    }
}

pub fn not_installed(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    })
}

fn tool_lines(sys: &dyn System, cmd: &str, args: &[&str]) -> Option<Vec<String>> {
    match sys.run_timeout(cmd, args, 60) {
        Ok(o) if o.ok() => Some(filled_lines(&o)),
        Err(e) if not_installed(&e) => Some(Vec::new()),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreUpdate {
    pub id: String,
    pub name: String,
    pub installed: String,
    pub available: String,
}

pub fn app_store_updates(sys: &dyn System) -> Result<Vec<StoreUpdate>> {
    let out = sys.run_timeout("mas", &["outdated", "--json"], 60)?;
    if !out.ok() {
        bail!(
            "mas outdated failed: {}",
            out.stderr
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with("Error"))
                .unwrap_or("no reason given")
        );
    }
    Ok(out
        .stdout_str()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            Some(StoreUpdate {
                id: v["adamID"].as_u64()?.to_string(),
                name: v["name"].as_str().unwrap_or("").to_string(),
                installed: v["version"].as_str().unwrap_or("").to_string(),
                available: v["newVersion"].as_str()?.to_string(),
            })
        })
        .collect())
}

fn brew_installed(sys: &dyn System) -> Result<Installed> {
    let out = sys.run("brew", &["info", "--json=v2", "--installed"])?;
    if !out.ok() {
        bail!("brew info --installed failed: {}", out.stderr.trim());
    }
    let mut inst = Installed::default();
    parse_brew_info(&out.stdout, &mut inst)?;
    Ok(inst)
}

pub fn outdated_dependencies(sys: &dyn System) -> Result<Vec<String>> {
    Ok(brew_installed(sys)?.outdated_deps)
}

pub fn installed_formula(sys: &dyn System, name: &str) -> Option<Versions> {
    brew_installed(sys)
        .ok()?
        .versions
        .remove(&EntryId::Package(PackageKind::Formula, name.to_string()))
}

pub fn go_binaries(sys: &dyn System) -> Result<Option<Vec<(PathBuf, String)>>> {
    let gobin = match sys.run("go", &["env", "GOBIN"]) {
        Ok(o) if o.ok() => filled_lines(&o).into_iter().next(),
        Err(e) if not_installed(&e) => return Ok(Some(Vec::new())),
        _ => None,
    };
    let bin = match gobin {
        Some(g) => Some(PathBuf::from(g.trim())),
        None => lines_of(sys, "go", &["env", "GOPATH"])
            .and_then(|l| l.into_iter().next())
            .map(|g| Path::new(g.split(':').next().unwrap_or(&g)).join("bin")),
    };
    let Some(bin) = bin else {
        return Ok(None);
    };
    let mut found = Vec::new();
    if sys.is_dir(&bin) {
        for f in sys.list_files(&bin)? {
            let p = bin.join(&f);
            if let Ok(o) = sys.run("go", &["version", "-m", &p.to_string_lossy()]) {
                if o.ok() {
                    if let Some(m) =
                        parse_go_version(&o.stdout_str()).filter(|m| m != "command-line-arguments")
                    {
                        found.push((p, m));
                    }
                }
            }
        }
    }
    Ok(Some(found))
}

pub fn read_installed(sys: &dyn System) -> Result<Installed> {
    let mut inst = brew_installed(sys)?;
    let taps = lines_of(sys, "brew", &["tap"]);
    inst.taps_read = taps.is_some();
    inst.taps = taps.unwrap_or_default().into_iter().collect();
    inst.mas = match sys.run_timeout("mas", &["list"], 60) {
        Ok(o) if o.ok() => Some(parse_mas_list(&o.stdout_str())),
        Err(e) if not_installed(&e) => Some(HashMap::new()),
        _ => None,
    };
    inst.vscode = tool_lines(sys, "code", &["--list-extensions"]);
    match sys.read(&sys.cargo_home().join(".crates2.json")) {
        Ok(None) => {
            inst.cargo = Some(Vec::new());
            inst.cargo_present = Some(Vec::new());
        }
        Ok(Some(bytes)) if serde_json::from_slice::<serde_json::Value>(&bytes).is_ok() => {
            inst.cargo = Some(parse_crates2(&bytes));
            let installs = cargo_installs(sys);
            inst.cargo_present = Some(installs.iter().map(|i| i.name.clone()).collect());
            inst.cargo_foreign = installs
                .iter()
                .filter_map(|i| foreign_source(i).map(|s| (i.name.clone(), s)))
                .collect();
        }
        Ok(Some(_)) | Err(_) => {}
    }
    if let Some(found) = go_binaries(sys)? {
        let mut mods: Vec<String> = found.into_iter().map(|(_, m)| m).collect();
        mods.sort();
        mods.dedup();
        inst.go = Some(mods);
    }
    inst.npm = match sys.run_timeout("npm", &["ls", "-g", "--json", "--depth=0"], 60) {
        Ok(o) if npm_listed(&o.stdout) => Some(parse_npm_ls(&o.stdout)),
        Err(e) if not_installed(&e) => Some(Vec::new()),
        _ => None,
    };
    inst.uv = match sys.run_timeout("uv", &["tool", "list"], 60) {
        Ok(o) if o.ok() => Some(parse_uv_tool_list(&o.stdout_str())),
        Err(e) if not_installed(&e) => Some(Vec::new()),
        _ => None,
    };
    Ok(inst)
}

fn without_extras(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

pub fn same_package(kind: PackageKind, installed: &str, wanted: &str) -> bool {
    match kind {
        PackageKind::Vscode => installed.eq_ignore_ascii_case(wanted),
        PackageKind::Uv | PackageKind::Cargo => {
            normalized(kind, installed) == normalized(kind, wanted)
        }
        _ => installed == wanted,
    }
}

fn normalized(kind: PackageKind, name: &str) -> String {
    let lower = without_extras(name).to_lowercase();
    match kind {
        PackageKind::Cargo => lower.replace('_', "-"),
        _ => {
            let excluded = if lower.starts_with('-') { "-" } else { "" };
            let joined = lower
                .split(['-', '_', '.'])
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            format!("{excluded}{joined}")
        }
    }
}

fn seen_key(kind: PackageKind, name: &str) -> EntryId {
    match kind {
        PackageKind::Vscode => EntryId::Package(kind, name.to_lowercase()),
        PackageKind::Uv | PackageKind::Cargo => EntryId::Package(kind, normalized(kind, name)),
        _ => EntryId::Package(kind, name.to_string()),
    }
}

fn present(b: bool) -> Option<Val> {
    if b {
        Some(Val::Present)
    } else {
        None
    }
}

pub fn rb(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('#', "\\#")
            .replace('\n', " ")
    )
}

pub fn safe_token(name: &str) -> bool {
    let bare = name.strip_prefix('-').unwrap_or(name);
    !bare.is_empty()
        && bare
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._+/-".contains(c))
}

pub fn safe_text(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

pub fn appdir_path(home: &Path, dir: &str) -> String {
    let dir = match dir.trim_end_matches('/') {
        "" => "/",
        d => d,
    };
    match dir.strip_prefix("~/") {
        Some(rest) => home.join(rest).to_string_lossy().into_owned(),
        None if dir == "~" => home.to_string_lossy().into_owned(),
        None => dir.to_string(),
    }
}

fn install_words(d: &Desired, kind: PackageKind, name: &str) -> String {
    let origin = match name.rsplit_once('/') {
        Some((tap, _)) => format!("install from the tap {tap}"),
        None => "install from Homebrew".to_string(),
    };
    match kind {
        PackageKind::Formula => origin,
        PackageKind::Cask => {
            let cask = d.casks.iter().find(|c| c.name == name);
            match cask.and_then(|c| c.appdir.as_ref()) {
                Some(dir) => format!("{origin} into {dir}"),
                None => origin,
            }
        }
        PackageKind::Tap => {
            let tap = d.taps.iter().find(|t| t.name == name);
            match tap.and_then(|t| t.url.as_ref()) {
                Some(url) => format!("add to Homebrew from {url}"),
                None => "add to Homebrew".into(),
            }
        }
        PackageKind::Mas => "install from the Apple App Store (needs root)".into(),
        PackageKind::Vscode => "install in Visual Studio Code".into(),
        PackageKind::Cargo | PackageKind::Go | PackageKind::Npm | PackageKind::Uv => {
            format!("install with {kind}")
        }
    }
}

pub fn brewfile_line(d: &Desired, home: &Path, kind: PackageKind, name: &str) -> Option<String> {
    Some(match kind {
        PackageKind::Tap => {
            let t = d.taps.iter().find(|t| t.name == name)?;
            let mut l = format!("tap {}", rb(&t.name));
            if let Some(u) = &t.url {
                l.push_str(&format!(", {}", rb(u)));
            }
            if t.trusted {
                l.push_str(", trusted: true");
            }
            l
        }
        PackageKind::Formula => format!("brew {}", rb(name)),
        PackageKind::Cask => {
            let appdir = d
                .casks
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.appdir.clone());
            match appdir {
                Some(dir) => format!(
                    "cask {}, args: {{ appdir: {} }}",
                    rb(name),
                    rb(&appdir_path(home, &dir))
                ),
                None => format!("cask {}", rb(name)),
            }
        }
        PackageKind::Mas => {
            let m = d.appstore.iter().find(|m| m.id.to_string() == name)?;
            format!("mas {}, id: {}", rb(&m.name), m.id)
        }
        PackageKind::Vscode
        | PackageKind::Cargo
        | PackageKind::Go
        | PackageKind::Npm
        | PackageKind::Uv => format!("{kind} {}", rb(name)),
    })
}

pub fn brewfile(d: &Desired, home: &Path, only: Option<&HashSet<EntryId>>) -> String {
    let want = |kind: PackageKind, name: &str| {
        only.map(|s| s.contains(&EntryId::Package(kind, name.to_string())))
            .unwrap_or(true)
    };
    let needed: HashSet<String> = only
        .into_iter()
        .flatten()
        .filter_map(|key| {
            let parts: Vec<&str> = key.package()?.1.split('/').collect();
            (parts.len() == 3).then(|| format!("{}/{}", parts[0], parts[1]).to_lowercase())
        })
        .collect();
    let mut lines = Vec::new();
    for t in &d.taps {
        let low = t.name.to_lowercase();
        if want(PackageKind::Tap, &t.name) || want(PackageKind::Tap, &low) || needed.contains(&low)
        {
            lines.extend(brewfile_line(d, home, PackageKind::Tap, &t.name));
        }
    }
    for f in &d.formulae {
        if want(PackageKind::Formula, f) {
            lines.extend(brewfile_line(d, home, PackageKind::Formula, f));
        }
    }
    for c in &d.casks {
        if want(PackageKind::Cask, &c.name) {
            lines.extend(brewfile_line(d, home, PackageKind::Cask, &c.name));
        }
    }
    for m in &d.appstore {
        if want(PackageKind::Mas, &m.id.to_string()) {
            lines.extend(brewfile_line(d, home, PackageKind::Mas, &m.id.to_string()));
        }
    }
    for (kind, list) in [
        (PackageKind::Vscode, &d.vscode),
        (PackageKind::Cargo, &d.cargo),
        (PackageKind::Go, &d.go),
        (PackageKind::Npm, &d.npm),
        (PackageKind::Uv, &d.uv),
    ] {
        for n in list {
            if want(kind, n) {
                lines.extend(brewfile_line(d, home, kind, n));
            }
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub fn add_package(
    doc: &mut DocumentMut,
    layer: &Layer,
    kind: PackageKind,
    value: Value,
) -> Result<bool> {
    let table = tomlutil::packages_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open [packages] in {}", layer.label()))?;
    let list_key = kind.list_key();
    let item = table
        .entry(list_key)
        .or_insert(Item::Value(Value::Array(Array::new())));
    let arr = item
        .as_array_mut()
        .ok_or_else(|| anyhow!("packages.{list_key} is not an array"))?;
    let name = tomlutil::value_name(&value);
    let id = value
        .as_inline_table()
        .and_then(|t| t.get("id"))
        .and_then(Value::as_integer);
    let listed = match id {
        Some(id) if kind == PackageKind::Mas => arr
            .iter()
            .any(|v| entry_matches(PackageKind::Mas, v, &id.to_string())),
        _ => tomlutil::array_contains(arr, &name),
    };
    if listed {
        return Ok(false);
    }
    tomlutil::insert_sorted(arr, value);
    Ok(true)
}

fn short_name(n: &str) -> &str {
    n.rsplit('/').next().unwrap_or(n)
}

fn app_bare(name: &str) -> String {
    let file = Path::new(name)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.trim_end_matches(".app").to_string()
}

pub fn ignores(d: &Desired, kind: PackageKind, name: &str) -> bool {
    d.ignore.iter().any(|i| ignore_matches(kind, i, name))
}

pub fn ignore_matches(kind: PackageKind, ignored: &str, name: &str) -> bool {
    match kind {
        PackageKind::Vscode | PackageKind::Tap => ignored.eq_ignore_ascii_case(name),
        PackageKind::Uv | PackageKind::Cargo => same_package(kind, name, ignored),
        PackageKind::Formula | PackageKind::Cask => {
            ignored.eq_ignore_ascii_case(name) || ignored.eq_ignore_ascii_case(short_name(name))
        }
        PackageKind::Mas | PackageKind::Go | PackageKind::Npm => ignored == name,
    }
}

fn display_name(e: &Entry, name: &str) -> String {
    e.display.clone().unwrap_or_else(|| name.to_string())
}

pub fn entry_matches(kind: PackageKind, v: &Value, name: &str) -> bool {
    if kind == PackageKind::Mas {
        return v
            .as_inline_table()
            .and_then(|t| t.get("id"))
            .and_then(Value::as_integer)
            .map(|id| id.to_string() == name)
            .unwrap_or(false);
    }
    tomlutil::value_name(v) == name
}

pub fn exclusion_matches(kind: PackageKind, v: &Value, name: &str, display: &str) -> bool {
    let text = tomlutil::value_name(v);
    match text.strip_prefix('-') {
        Some(rest) => rest == name || (kind == PackageKind::Mas && rest == display),
        None => false,
    }
}

#[derive(Debug, Clone)]
pub struct Refusal {
    pub key: String,
    pub tok: String,
    pub apps: Vec<std::path::PathBuf>,
    pub here: String,
    pub offered: String,
}

impl Refusal {
    pub fn summary(&self) -> String {
        let shown = |v: &str| {
            if v.is_empty() {
                "?".to_string()
            } else {
                v.to_string()
            }
        };
        format!(
            "{} here, {} from Homebrew",
            shown(&self.here),
            shown(&self.offered)
        )
    }
}

pub fn pinned_in_repo(ctx: &Ctx, id: &EntryId, installed: &str) -> bool {
    let Some((tap_of, name)) = id
        .package_of(PackageKind::Cask)
        .and_then(|t| t.rsplit_once('/'))
    else {
        return false;
    };
    let tap = ctx.tap.as_ref().map(|(t, _)| t.to_lowercase());
    Some(tap_of.to_lowercase()) == tap
        && name
            .rsplit_once('@')
            .is_some_and(|(_, held_at)| crate::casks::major(installed) == held_at)
}

pub fn misplaced(ctx: &Ctx, e: &Entry) -> Option<(String, String)> {
    let tok = e.id.package_of(PackageKind::Cask)?;
    let Some(Val::Manual(dir)) = &e.mac else {
        return None;
    };
    let target = cask_folder(ctx, tok);
    let here = folder_path(&ctx.home, dir.as_deref());
    (here != target).then_some((here, target))
}

fn folder_path(home: &Path, dir: Option<&str>) -> String {
    dir.map(|d| appdir_path(home, d))
        .unwrap_or_else(|| "/Applications".to_string())
}

fn cask_folder(ctx: &Ctx, tok: &str) -> String {
    let dir = ctx
        .desired
        .casks
        .iter()
        .find(|c| c.name == tok)
        .and_then(|c| c.appdir.as_deref());
    folder_path(&ctx.home, dir)
}

fn download_cached(ctx: &Ctx, tok: &str) -> bool {
    match ctx.sys.run("brew", &["--cache", "--cask", tok]) {
        Ok(o) if o.ok() => {
            let path = o.stdout_str().trim().to_string();
            !path.is_empty() && ctx.sys.exists(Path::new(&path))
        }
        _ => false,
    }
}

struct Takeover {
    key: EntryId,
    tok: String,
    app: std::path::PathBuf,
    installed: String,
    offered: String,
}

fn plist_string(ctx: &Ctx, app: &Path, key: &str) -> Option<String> {
    ctx.sys
        .read(&app.join("Contents/Info.plist"))
        .ok()
        .flatten()
        .and_then(|b| {
            crate::plistutil::parse_dict(&b)
                .get(key)
                .and_then(|v| v.as_string())
                .map(String::from)
        })
}

fn bundle_version(ctx: &Ctx, app: &Path) -> String {
    plist_string(ctx, app, "CFBundleShortVersionString").unwrap_or_default()
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    let mut parts: Vec<u64> = version
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

pub fn placeholder(version: &str) -> bool {
    matches!(version.trim(), "" | "0" | "0.0")
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Pre(u8),
    Word(String),
    Num(String),
}

fn pre_word(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    let stem = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    matches!(stem, "dev" | "alpha" | "beta" | "pre" | "preview" | "rc")
        || (matches!(stem, "a" | "b") && stem.len() < lower.len())
}

fn parts(version: &str) -> Vec<Part> {
    let trimmed = version.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut kept: Vec<&str> = Vec::new();
    let mut after_pre = false;
    for word in trimmed.split_whitespace() {
        if kept.is_empty() {
            kept.push(word);
        } else if pre_word(word) {
            kept.push(word);
            after_pre = true;
        } else if after_pre && word.chars().all(|c| c.is_ascii_digit() || c == '.') {
            kept.push(word);
            after_pre = false;
        } else {
            break;
        }
    }
    let v = kept.join("-");
    let mut out = Vec::new();
    for chunk in v.split(['.', '-', '_', '+', '~', ',', '(', ')']) {
        let mut runs: Vec<&str> = Vec::new();
        let mut start = 0;
        let mut digits = None;
        for (i, c) in chunk.char_indices() {
            let d = c.is_ascii_digit();
            if digits.is_some_and(|was| was != d) {
                runs.push(&chunk[start..i]);
                start = i;
            }
            digits = Some(d);
        }
        if start < chunk.len() {
            runs.push(&chunk[start..]);
        }
        for (k, run) in runs.iter().enumerate() {
            if run.chars().all(|c| c.is_ascii_digit()) {
                out.push(Part::Num(run.trim_start_matches('0').to_string()));
                continue;
            }
            let word = run.to_ascii_lowercase();
            let digit_follows = k + 1 < runs.len();
            let rank = match word.as_str() {
                "dev" => Some(0),
                "alpha" => Some(1),
                "a" if digit_follows => Some(1),
                "beta" => Some(2),
                "b" if digit_follows => Some(2),
                "pre" | "preview" => Some(3),
                "rc" => Some(4),
                _ => None,
            };
            out.push(match rank {
                Some(r) => Part::Pre(r),
                None => Part::Word(word),
            });
        }
    }
    out
}

fn part_order(a: Option<&Part>, b: Option<&Part>) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    use Part::*;
    match (a, b) {
        (None, None) => Equal,
        (Some(Num(x)), Some(Num(y))) => (x.len(), x).cmp(&(y.len(), y)),
        (None, Some(Num(y))) => {
            if y.is_empty() {
                Equal
            } else {
                Less
            }
        }
        (Some(Num(x)), None) => {
            if x.is_empty() {
                Equal
            } else {
                Greater
            }
        }
        (Some(Pre(x)), Some(Pre(y))) => x.cmp(y),
        (Some(Pre(_)), _) => Less,
        (_, Some(Pre(_))) => Greater,
        (Some(Word(x)), Some(Word(y))) => x.cmp(y),
        (Some(Word(_)), None) => Greater,
        (None, Some(Word(_))) => Less,
        (Some(Word(_)), Some(Num(_))) => Less,
        (Some(Num(_)), Some(Word(_))) => Greater,
    }
}

pub fn compare(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let (x, y) = (parts(a), parts(b));
    let numeric = |p: &[Part]| p.iter().any(|t| matches!(t, Part::Num(_)));
    if !numeric(&x) || !numeric(&y) {
        return None;
    }
    Some(
        (0..x.len().max(y.len()))
            .map(|i| part_order(x.get(i), y.get(i)))
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal),
    )
}

pub fn older(installed: &str, offered: &str) -> Option<bool> {
    compare(installed, offered).map(|o| o.is_lt())
}

fn extends(short: &str, long: &str) -> bool {
    let (s, l) = (parts(short), parts(long));
    !s.is_empty()
        && s.len() <= l.len()
        && s.iter()
            .zip(&l)
            .all(|(a, b)| part_order(Some(a), Some(b)).is_eq())
}

fn builds_on(short: &str, offered: &str) -> bool {
    offered
        .trim()
        .strip_prefix(short.trim())
        .is_some_and(|rest| rest.starts_with('-'))
}

pub fn behind(short: &str, long: Option<&str>, offered: &str) -> Option<bool> {
    let first = offered.split(',').next().unwrap_or(offered);
    if let Some(long) = long.filter(|l| !placeholder(l)) {
        let combined = format!("{short}-{long}");
        let against: Vec<std::cmp::Ordering> = offered
            .split(',')
            .filter(|c| builds_on(short, c))
            .filter_map(|c| compare(&combined, c))
            .collect();
        if against.iter().any(|o| o.is_eq())
            || (!against.is_empty() && against.iter().all(|o| o.is_gt()))
            || (extends(short, long) && compare(long, first).is_some_and(|o| o.is_eq()))
        {
            return Some(false);
        }
    }
    older(short, first)
}

pub fn same_version(installed: &str, offered: &str) -> bool {
    if installed == offered {
        return true;
    }
    if let Some(want) = numbers(offered) {
        return installed
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .map(|t| t.trim_matches('.'))
            .filter(|t| !t.is_empty())
            .any(|t| numbers(t).as_ref() == Some(&want));
    }
    let bytes = installed.as_bytes();
    let edge =
        |i: usize| i >= bytes.len() || !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.');
    installed
        .match_indices(offered)
        .any(|(at, _)| (at == 0 || edge(at - 1)) && edge(at + offered.len()))
}

pub fn cask_apps(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    own: &[(String, crate::casks::CaskFile)],
    token: &str,
) -> Vec<String> {
    let short = short_name(token);
    if let Some(p) = idx.and_then(|i| i.get(search::Kind::Cask, short)) {
        return p.apps.clone();
    }
    if let Some((_, c)) = own.iter().find(|(t, _)| t == short) {
        return c.apps.clone();
    }
    let Ok(o) = ctx.sys.run("brew", &["info", "--json=v2", "--cask", token]) else {
        return Vec::new();
    };
    if !o.ok() {
        return Vec::new();
    }
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for c in v["casks"].as_array().into_iter().flatten() {
        let artifacts = c["artifacts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for name in crate::bundles::from_artifacts(artifacts) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

pub fn first_state(ctx: &Ctx, kind: PackageKind, token: &str) -> String {
    let absent = Val::Absent.canon();
    if kind != PackageKind::Cask {
        return absent;
    }
    let Ok(inst) = read_installed(ctx.sys) else {
        return absent;
    };
    if inst.casks.contains(token) {
        return absent;
    }
    let idx = search::load_index(ctx.sys).ok().flatten();
    let own = crate::casks::own_casks(ctx).unwrap_or_default();
    let names: HashSet<String> = cask_apps(ctx, idx.as_ref(), &own, token)
        .iter()
        .map(|n| crate::by_hand::app_key(n))
        .collect();
    let scan = crate::by_hand::scan(ctx, Some(&inst), idx.as_ref());
    let owned = idx
        .as_ref()
        .and_then(|i| i.get(search::Kind::Cask, short_name(token)))
        .map(|p| {
            p.owned.iter().any(|o| {
                let dir = ctx.expand_home(o);
                ctx.sys.exists(&dir) && !scan.owned_dirs.contains(&dir)
            })
        })
        .unwrap_or(false);
    let by_hand = scan
        .apps
        .iter()
        .map(|a| &a.path)
        .chain(scan.no_cask.iter())
        .any(|a| {
            names.contains(&crate::by_hand::app_key(
                &a.file_name().unwrap_or_default().to_string_lossy(),
            ))
        });
    if owned || by_hand {
        Val::Manual(None).canon()
    } else {
        absent
    }
}

fn replace_listed(
    doc: &mut DocumentMut,
    layer: &Layer,
    kind: PackageKind,
    name: &str,
    value: &Value,
) -> bool {
    let Some(arr) = tomlutil::packages_table_mut(doc, layer, false)
        .and_then(|p| p.get_mut(kind.list_key()))
        .and_then(Item::as_array_mut)
    else {
        return false;
    };
    let Some(pos) = arr.iter().position(|v| entry_matches(kind, v, name)) else {
        return false;
    };
    let mut fresh = value.clone();
    if let Some(old) = arr.get(pos) {
        *fresh.decor_mut() = old.decor().clone();
    }
    arr.replace(pos, fresh);
    true
}

fn placed_at(value: Value, name: &str, dir: Option<&str>) -> Value {
    let mut t = match value {
        Value::InlineTable(t) => t,
        _ => {
            let mut t = InlineTable::new();
            t.insert("name", Value::from(name));
            t
        }
    };
    match dir {
        Some(d) => {
            t.insert("appdir", Value::from(d));
        }
        None => {
            t.remove("appdir");
        }
    }
    if t.len() == 1 && t.contains_key("name") {
        return Value::from(name);
    }
    Value::InlineTable(t)
}

fn list_of<'a>(t: &'a dyn TableLike, key: &str) -> Option<&'a Array> {
    tomlutil::nested_ref(t, &["packages"])
        .and_then(|p| p.get(key))
        .and_then(Item::as_array)
}

fn is_listed(t: &dyn TableLike, kind: PackageKind, name: &str) -> bool {
    list_of(t, kind.list_key())
        .map(|a| a.iter().any(|v| entry_matches(kind, v, name)))
        .unwrap_or(false)
}

pub fn retain_list(t: &mut dyn TableLike, key: &str, keep: &dyn Fn(&Value) -> bool) -> bool {
    let Some(arr) = tomlutil::nested_mut(t, &["packages"], false)
        .and_then(|p| p.get_mut(key))
        .and_then(Item::as_array_mut)
    else {
        return false;
    };
    let hit = tomlutil::remove_where(arr, &|v| !keep(v));
    let bare = arr.is_empty()
        && !tomlutil::nested_ref(t, &["packages"])
            .map(|p| tomlutil::key_commented(p, key))
            .unwrap_or(false);
    if hit && bare {
        tomlutil::remove_key(t, &["packages"], key);
    }
    hit
}

#[derive(Clone, Copy)]
struct PackageRef<'a> {
    kind: PackageKind,
    name: &'a str,
    display: &'a str,
}

fn verdict(doc: &DocumentMut, layer: &Layer, package: PackageRef) -> Option<bool> {
    let PackageRef {
        kind,
        name,
        display,
    } = package;
    let t = tomlutil::layer_table_ref(doc, layer)?;
    let excludes = list_of(t, kind.list_key())
        .map(|a| a.iter().any(|v| exclusion_matches(kind, v, name, display)))
        .unwrap_or(false);
    if excludes {
        Some(false)
    } else if is_listed(t, kind, name) {
        Some(true)
    } else {
        None
    }
}

fn decider(doc: &DocumentMut, layers: &[Layer], package: PackageRef) -> Option<(Layer, bool)> {
    let say = |l: &Layer| verdict(doc, l, package);
    let layer = crate::layers::deciding(layers, &|l| say(l).is_some())?;
    let lists = say(&layer)?;
    Some((layer, lists))
}

fn deciding_above(
    ctx: &Ctx,
    doc: &DocumentMut,
    target: &Layer,
    package: PackageRef,
) -> Option<(String, bool)> {
    decider(doc, &ctx.above(target), package).map(|(l, lists)| (l.label(), lists))
}

fn blocked_note(label: &str, decider: Option<(String, bool)>) -> String {
    match decider {
        Some((layer, lists)) => format!(
            "{label}: {layer} still {} it and wins on this Mac; removing that would change what other Macs get. `--to here` changes what this Mac uses",
            if lists { "lists" } else { "excludes" }
        ),
        None => format!("{label}: a layer above still decides it on this Mac. `--to here` changes what this Mac uses"),
    }
}

fn effective_upto(ctx: &Ctx, doc: &DocumentMut, upto: &Layer, package: PackageRef) -> bool {
    let chain = ctx.chain();
    let layers = crate::layers::through(&chain, upto).unwrap_or(chain);
    decider(doc, &layers, package).is_some_and(|(_, lists)| lists)
}

fn is_effective(ctx: &Ctx, doc: &DocumentMut, package: PackageRef) -> bool {
    decider(doc, &ctx.chain(), package).is_some_and(|(_, lists)| lists)
}

pub fn entries_from(
    ctx: &Ctx,
    inst: &Installed,
    idx: Option<&search::Index>,
    scan: &crate::by_hand::Scan,
) -> Result<Vec<Entry>> {
    let mut seen: HashSet<EntryId> = HashSet::new();
    let mut out = listed_entries(&ctx.desired, inst, scan, &mut seen);
    out.extend(unlisted_entries(&ctx.desired, inst, scan, &seen));
    let own = crate::casks::own_casks(ctx).unwrap_or_default();
    for e in out.iter_mut().filter(|e| e.repo.is_some()) {
        if let Some((here, target)) = misplaced(ctx, e) {
            e.note = Some(format!(
                "in {here}, the entry installs into {target}; `heimr capture packages {}` {FOLDER_FIRST}",
                e.id
            ));
        }
    }
    for e in out.iter_mut() {
        e.versions = versions_of(ctx, inst, idx, &own, e);
    }
    Ok(out)
}

pub fn cask_label(name: &str) -> String {
    if name.starts_with("font-") {
        format!("Homebrew font {name}")
    } else {
        format!("Homebrew app {name}")
    }
}

fn package_entry(kind: PackageKind, name: &str, label: String) -> Entry {
    Entry {
        id: EntryId::Package(kind, name.to_string()),
        label,
        display: None,
        repo: None,
        mac: None,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

fn listed(kind: PackageKind, name: &str, label: String) -> Entry {
    Entry {
        repo: Some(Val::Present),
        ..package_entry(kind, name, label)
    }
}

fn unlisted(kind: PackageKind, name: &str, label: String, mac: Val) -> Entry {
    Entry {
        mac: Some(mac),
        ..package_entry(kind, name, label)
    }
}

fn no_list(why: String) -> (Option<Val>, Option<String>, Option<Unreadable>) {
    (None, Some(why), Some(Unreadable::List))
}

fn seen_as(seen: &HashSet<EntryId>, kind: PackageKind, name: &str) -> bool {
    seen.contains(&EntryId::Package(kind, name.to_string()))
        || seen.contains(&EntryId::Package(kind, short_name(name).to_string()))
}

fn listed_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    scan: &crate::by_hand::Scan,
    seen: &mut HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out = tap_entries(d, inst);
    out.extend(formula_entries(d, inst, seen));
    out.extend(cask_entries(d, inst, &by_hand_folders(scan), seen));
    out.extend(store_entries(d, inst, seen));
    out.extend(tool_entries(d, inst, seen));
    out
}

fn by_hand_folders(scan: &crate::by_hand::Scan) -> HashMap<String, Option<String>> {
    let mut by_hand: HashMap<String, Option<String>> = scan
        .apps
        .iter()
        .filter(|a| a.listed)
        .map(|a| (a.cask.clone(), a.appdir.clone()))
        .collect();
    for (_, cask) in &scan.owned {
        by_hand.entry(cask.clone()).or_insert(None);
    }
    by_hand
}

fn tap_entries(d: &crate::config::Desired, inst: &Installed) -> Vec<Entry> {
    d.taps
        .iter()
        .map(|t| {
            let (mac, note, unreadable) = if inst.taps_read {
                (present(inst.has_tap(&t.name)), None, None)
            } else {
                no_list(format!("brew tap failed, {UNREADABLE}"))
            };
            Entry {
                mac,
                note,
                unreadable,
                ..listed(PackageKind::Tap, &t.name, format!("tap {}", t.name))
            }
        })
        .collect()
}

fn formula_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    seen: &mut HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    for f in &d.formulae {
        seen.insert(EntryId::Package(PackageKind::Formula, f.to_string()));
        seen.insert(EntryId::Package(
            PackageKind::Formula,
            short_name(f).to_string(),
        ));
        seen.insert(EntryId::Package(
            PackageKind::Formula,
            short_name(f).to_lowercase(),
        ));
        if let Some(real) = inst.formula_aliases.get(&f.to_lowercase()) {
            seen.insert(EntryId::Package(PackageKind::Formula, real.clone()));
        }
        out.push(Entry {
            mac: present(inst.has_formula(f)),
            ..listed(PackageKind::Formula, f, format!("formula {f}"))
        });
    }
    out
}

fn cask_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    by_hand: &HashMap<String, Option<String>>,
    seen: &mut HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    for c in &d.casks {
        seen.insert(EntryId::Package(PackageKind::Cask, c.name.clone()));
        seen.insert(EntryId::Package(
            PackageKind::Cask,
            short_name(&c.name).to_string(),
        ));
        seen.insert(EntryId::Package(
            PackageKind::Cask,
            short_name(&c.name).to_lowercase(),
        ));
        if let Some(real) = inst.cask_aliases.get(&c.name.to_lowercase()) {
            seen.insert(EntryId::Package(PackageKind::Cask, real.clone()));
        }
        let mac = if inst.has_cask(&c.name) {
            Some(Val::Present)
        } else {
            by_hand.get(&c.name).cloned().map(Val::Manual)
        };
        out.push(Entry {
            mac,
            note: c.appdir.as_ref().map(|a| format!("appdir {a}")),
            ..listed(PackageKind::Cask, &c.name, cask_label(&c.name))
        });
    }
    out
}

fn store_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    seen: &mut HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    for m in &d.appstore {
        seen.insert(EntryId::Package(PackageKind::Mas, m.id.to_string()));
        let (mac, note, unreadable) = match &inst.mas {
            Some(list) => (present(list.contains_key(&m.id)), None, None),
            None => no_list(format!("mas list failed, {UNREADABLE}")),
        };
        out.push(Entry {
            display: Some(m.name.clone()),
            mac,
            needs_root: true,
            note,
            unreadable,
            ..listed(
                PackageKind::Mas,
                &m.id.to_string(),
                format!("mas {} ({})", m.name, m.id),
            )
        });
    }
    out
}

fn tool_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    seen: &mut HashSet<EntryId>,
) -> Vec<Entry> {
    type Other<'a> = (
        PackageKind,
        &'a Vec<String>,
        &'a Option<Vec<String>>,
        &'a str,
    );
    let others: [Other; 5] = [
        (
            PackageKind::Vscode,
            &d.vscode,
            &inst.vscode,
            "code --list-extensions failed",
        ),
        (
            PackageKind::Cargo,
            &d.cargo,
            &inst.cargo_present,
            "cargo's .crates2.json cannot be read or does not parse",
        ),
        (PackageKind::Go, &d.go, &inst.go, "go env failed"),
        (PackageKind::Npm, &d.npm, &inst.npm, "npm ls -g failed"),
        (PackageKind::Uv, &d.uv, &inst.uv, "uv tool list failed"),
    ];
    let mut out = Vec::new();
    for (kind, wanted, installed, why) in others {
        for n in wanted {
            seen.insert(seen_key(kind, n));
            let (mac, note, unreadable) = match installed {
                Some(list) => (
                    present(list.iter().any(|x| same_package(kind, x, n))),
                    None,
                    None,
                ),
                None => no_list(format!("{why}, {UNREADABLE}")),
            };
            out.push(Entry {
                mac,
                note,
                unreadable,
                ..listed(kind, n, format!("{kind} {n}"))
            });
        }
    }
    out
}

fn unlisted_entries(
    d: &crate::config::Desired,
    inst: &Installed,
    scan: &crate::by_hand::Scan,
    seen: &HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out: Vec<Entry> = inst
        .formulae_requested
        .iter()
        .filter(|f| !seen_as(seen, PackageKind::Formula, f) && !ignores(d, PackageKind::Formula, f))
        .map(|f| {
            unlisted(
                PackageKind::Formula,
                f,
                format!("formula {f}"),
                Val::Present,
            )
        })
        .collect();
    out.extend(
        inst.cask_tokens
            .iter()
            .filter(|c| !seen_as(seen, PackageKind::Cask, c) && !ignores(d, PackageKind::Cask, c))
            .map(|c| unlisted(PackageKind::Cask, c, cask_label(c), Val::Present)),
    );
    out.extend(by_hand_casks(d, inst, scan, seen));
    out.extend(unlisted_store_apps(d, inst, seen));
    out.extend(unlisted_tools(d, inst, seen));
    out
}

fn by_hand_casks(
    d: &crate::config::Desired,
    inst: &Installed,
    scan: &crate::by_hand::Scan,
    seen: &HashSet<EntryId>,
) -> Vec<Entry> {
    let mut offered: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for app in scan.apps.iter().filter(|a| !a.listed) {
        if seen_as(seen, PackageKind::Cask, &app.cask)
            || inst.cask_tokens.contains(&app.cask)
            || ignores(d, PackageKind::Cask, &app.cask)
            || !offered.insert(app.cask.clone())
        {
            continue;
        }
        out.push(Entry {
            note: app.appdir.as_ref().map(|d| format!("in {d}")),
            ..unlisted(
                PackageKind::Cask,
                &app.cask,
                cask_label(&app.cask),
                Val::Manual(app.appdir.clone()),
            )
        });
    }
    out
}

fn unlisted_store_apps(
    d: &crate::config::Desired,
    inst: &Installed,
    seen: &HashSet<EntryId>,
) -> Vec<Entry> {
    let Some(list) = &inst.mas else {
        return Vec::new();
    };
    let mut ids: Vec<&u64> = list.keys().collect();
    ids.sort();
    ids.into_iter()
        .filter(|id| {
            !seen.contains(&EntryId::Package(PackageKind::Mas, id.to_string()))
                && !ignores(d, PackageKind::Mas, &id.to_string())
                && !d.ignore.iter().any(|i| i.eq_ignore_ascii_case(&list[*id]))
        })
        .map(|id| Entry {
            display: Some(list[id].clone()),
            needs_root: true,
            ..unlisted(
                PackageKind::Mas,
                &id.to_string(),
                format!("mas {} ({id})", list[id]),
                Val::Present,
            )
        })
        .collect()
}

fn unlisted_tools(
    d: &crate::config::Desired,
    inst: &Installed,
    seen: &HashSet<EntryId>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    for (kind, installed) in [
        (PackageKind::Vscode, &inst.vscode),
        (PackageKind::Cargo, &inst.cargo),
        (PackageKind::Go, &inst.go),
        (PackageKind::Npm, &inst.npm),
        (PackageKind::Uv, &inst.uv),
    ] {
        for n in installed.iter().flatten() {
            if seen.contains(&seen_key(kind, n)) || ignores(d, kind, n) {
                continue;
            }
            let note = (kind == PackageKind::Cargo)
                .then(|| inst.cargo_foreign.get(n).map(|s| foreign_note(s)))
                .flatten();
            out.push(Entry {
                note,
                ..unlisted(kind, n, format!("{kind} {n}"), Val::Present)
            });
        }
    }
    out
}

fn versions_of(
    ctx: &Ctx,
    inst: &Installed,
    idx: Option<&search::Index>,
    own: &[(String, crate::casks::CaskFile)],
    e: &Entry,
) -> Option<Versions> {
    match &e.mac {
        Some(Val::Present) => {
            installed_versions(inst, &e.id).map(|v| with_upstream(ctx, idx, &e.id, v))
        }
        Some(Val::Manual(dir)) => {
            e.id.package_of(PackageKind::Cask)
                .and_then(|tok| manual_versions(ctx, idx, own, tok, dir))
        }
        _ => None,
    }
}

fn installed_versions(inst: &Installed, id: &EntryId) -> Option<Versions> {
    if let Some(v) = inst.versions.get(id) {
        return Some(v.clone());
    }
    let EntryId::Package(kind, name) = id else {
        return None;
    };
    let aliases = match kind {
        PackageKind::Formula => &inst.formula_aliases,
        PackageKind::Cask => &inst.cask_aliases,
        _ => return None,
    };
    let lower = name.to_lowercase();
    let real = aliases.get(&lower).cloned().unwrap_or(lower);
    inst.versions.get(&EntryId::Package(*kind, real)).cloned()
}

fn with_upstream(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    id: &EntryId,
    mut v: Versions,
) -> Versions {
    if v.outdated {
        return v;
    }
    if let Some(newer) = pinned_upstream(ctx, idx, id, &v.installed) {
        let first = newer.split(',').next().unwrap_or("");
        if older(&v.installed, first) == Some(true) {
            v.held = true;
            v.brew_pinned = false;
            v.outdated = true;
            v.available = newer;
        }
    }
    v
}

fn pinned_upstream(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    id: &EntryId,
    installed: &str,
) -> Option<String> {
    if !pinned_in_repo(ctx, id, installed) {
        return None;
    }
    let (_, tok) = id.package()?;
    let (base, _) = tok.rsplit('/').next()?.rsplit_once('@')?;
    let cask = idx?.get(search::Kind::Cask, base)?;
    Some(cask.version.clone()).filter(|v| !v.is_empty() && v != "latest")
}

fn manual_versions(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    own: &[(String, crate::casks::CaskFile)],
    tok: &str,
    dir: &Option<String>,
) -> Option<Versions> {
    let cask = idx.and_then(|i| i.get(search::Kind::Cask, short_name(tok)))?;
    let offered = cask.version.split(',').next().unwrap_or("").to_string();
    if offered.is_empty() || offered == "latest" {
        return None;
    }
    let folder = folder_path(&ctx.home, dir.as_deref());
    let app = cask_apps(ctx, idx, own, tok)
        .iter()
        .map(|a| Path::new(&folder).join(a))
        .find(|p| ctx.sys.exists(p))?;
    let installed = Some(bundle_version(ctx, &app)).filter(|v| !placeholder(v))?;
    let long = plist_string(ctx, &app, "CFBundleVersion");
    Some(Versions {
        outdated: behind(&installed, long.as_deref(), &cask.version)
            .unwrap_or(!same_version(&installed, &offered)),
        installed,
        available: cask.version.clone(),
        held: false,
        updates_itself: cask.auto_updates,
        brew_pinned: false,
        needs: None,
    })
}

impl Area for Packages {
    fn kind(&self) -> AreaKind {
        AreaKind::Packages
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let inst = read_installed(ctx.sys)?;
        let idx = search::load_index(ctx.sys).ok().flatten();
        let scan = crate::by_hand::scan(ctx, Some(&inst), idx.as_ref());
        entries_from(ctx, &inst, idx.as_ref(), &scan)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        let Some((kind, name)) = e.id.package() else {
            return "?".into();
        };
        if let (Some(Val::Manual(dir)), PackageKind::Cask) = (&e.mac, kind) {
            if let Some((here, target)) = misplaced(ctx, e) {
                return format!(
                    "the app is in {here} while the entry installs into {target}; `heimr capture packages {}` records its folder first",
                    e.id
                );
            }
            let folder = dir.as_deref().unwrap_or("/Applications");
            let versions = match e.versions.as_ref() {
                Some(v) if v.outdated => format!(
                    "; the copy has {}, Homebrew {}, so apply offers to replace it",
                    v.installed,
                    v.available.split(',').next().unwrap_or("")
                ),
                Some(v) => format!("; the copy has {}", v.installed),
                None => String::new(),
            };
            return format!("Homebrew takes over the copy installed by hand in {folder}{versions}");
        }
        install_words(&ctx.desired, kind, name)
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        let (mut bundle_keys, store_apps) = split_by_store(sel);
        let mut takeovers = if bundle_keys.is_empty() {
            Vec::new()
        } else {
            check_takeovers(ctx, sel, &mut bundle_keys, &mut done)
        };
        wait_for_pushed_casks(ctx, &mut bundle_keys, &mut done);
        let held = held_casks(ctx, &bundle_keys);
        takeovers.retain(|t| bundle_keys.contains(&t.key) && !held.contains(&t.key));
        if !bundle_keys.is_empty() {
            self.apply_bundle(ctx, bundle_keys, (&held, &takeovers), &mut done)?;
        }
        if !store_apps.is_empty() {
            install_store_apps(ctx, store_apps, &mut done)?;
        }
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let (kind, name) = e.id.package()?;
        if e.repo.is_some() {
            return Some(areas::place(ctx, doc, to, &|t| is_listed(t, kind, name)));
        }
        Some(to.cloned().unwrap_or(Layer::Shared))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut run = PackageCapture {
            ctx,
            to,
            earlier: None,
            done: Done::default(),
        };
        let foreign: HashMap<String, String> = cargo_installs(ctx.sys)
            .iter()
            .filter_map(|i| foreign_source(i).map(|s| (i.name.clone(), s)))
            .collect();
        for e in sel {
            let Some((kind, name)) = e.id.package() else {
                continue;
            };
            if kind == PackageKind::Cargo && e.repo.is_none() {
                if let Some(source) = foreign.get(name) {
                    run.done.notes.push(format!(
                        "{name} stays out of the repo: {}",
                        foreign_note(source)
                    ));
                    run.done.left_out.push(e.key());
                    continue;
                }
            }
            let display = display_name(e, name);
            let package = PackageRef {
                kind,
                name,
                display: &display,
            };
            match (e.repo.is_some(), e.mac.is_some()) {
                (true, true) => run.move_listed(doc, e, package)?,
                (true, false) => run.remove_listed(doc, e, package)?,
                _ => run.add_new(doc, e, package)?,
            }
        }
        Ok(run.done)
    }
}

struct PackageCapture<'a> {
    ctx: &'a Ctx<'a>,
    to: Option<&'a Layer>,
    earlier: Option<(Vec<String>, Vec<Option<crate::config::Desired>>)>,
    done: Done,
}

impl PackageCapture<'_> {
    fn move_listed(&mut self, doc: &mut DocumentMut, e: &Entry, package: PackageRef) -> Result<()> {
        let ctx = self.ctx;
        let PackageRef { kind, name, .. } = package;
        let layer = areas::place(ctx, doc, self.to, &|t| is_listed(t, kind, name));
        let value = listed_value(ctx, doc, package);
        let from = clear_listed(ctx, doc, &layer, package);
        drop_exclusions(ctx, doc, &layer, package);
        let mut value = self.placed_value(e, &layer, value, package);
        value.decor_mut().clear();
        if !replace_listed(doc, &layer, kind, name, &value) {
            add_package(doc, &layer, kind, value)?;
        }
        if !is_effective(ctx, doc, package) {
            self.blocked(doc, e, &layer, package);
        }
        if !from.is_empty() {
            let note = self.moved_note(doc, e, &from, &layer);
            self.done.notes.push(note);
        }
        self.done.keys.push(e.key());
        Ok(())
    }

    fn placed_value(
        &mut self,
        e: &Entry,
        layer: &Layer,
        value: Value,
        package: PackageRef,
    ) -> Value {
        let home = &self.ctx.home;
        let before = value
            .as_inline_table()
            .and_then(|t| t.get("appdir"))
            .and_then(Value::as_str)
            .map(|d| appdir_path(home, d));
        match &e.mac {
            Some(Val::Manual(dir)) if package.kind == PackageKind::Cask => {
                let after = dir.as_deref().map(|d| appdir_path(home, d));
                if after != before {
                    self.done.notes.push(format!(
                        "{}: the folder in {} changes from {} to {}, for every Mac that uses that layer",
                        e.label,
                        layer.label(),
                        before.as_deref().unwrap_or("/Applications"),
                        after.as_deref().unwrap_or("/Applications")
                    ));
                }
                placed_at(value, package.name, dir.as_deref())
            }
            _ => value,
        }
    }

    fn moved_note(
        &mut self,
        doc: &DocumentMut,
        e: &Entry,
        from: &[String],
        layer: &Layer,
    ) -> String {
        let ctx = self.ctx;
        let (others, old) = self.earlier.get_or_insert_with(|| {
            let names = ctx.other_machines();
            let old = names
                .iter()
                .map(|m| ctx.config.desired_for(m).ok())
                .collect();
            (names, old)
        });
        let after = areas::resolved_values(doc, others, &e.id).unwrap_or_default();
        let losing: Vec<String> = others
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let had = old[*i]
                    .as_ref()
                    .and_then(|d| areas::entry_value(d, &e.id))
                    .is_some();
                had && after.get(*i).cloned().flatten().is_none()
            })
            .map(|(_, m)| m.clone())
            .collect();
        format!(
            "moved {} from {} to {}{}",
            e.label,
            from.join(", "),
            layer.label(),
            if losing.is_empty() {
                String::new()
            } else if losing.len() == others.len() {
                "; the other Macs no longer get it".to_string()
            } else {
                format!(
                    "; {} no longer {} it",
                    losing.join(", "),
                    if losing.len() == 1 { "gets" } else { "get" }
                )
            }
        )
    }

    fn blocked(&mut self, doc: &DocumentMut, e: &Entry, layer: &Layer, package: PackageRef) {
        let above = deciding_above(self.ctx, doc, layer, package);
        self.done.notes.push(blocked_note(&e.label, above));
    }

    fn remove_listed(
        &mut self,
        doc: &mut DocumentMut,
        e: &Entry,
        package: PackageRef,
    ) -> Result<()> {
        let ctx = self.ctx;
        let PackageRef { kind, name, .. } = package;
        let layer = areas::place(ctx, doc, self.to, &|t| is_listed(t, kind, name));
        let removed = remove_from_scope(ctx, doc, &layer, package);
        if is_effective(ctx, doc, package) {
            if effective_upto(ctx, doc, &layer, package) {
                add_package(doc, &layer, kind, Value::from(format!("-{name}")))?;
                self.done.notes.push(format!(
                    "{}: still listed in a lower layer, excluded in {} with \"-{name}\"",
                    e.label,
                    layer.label()
                ));
            }
            if is_effective(ctx, doc, package) {
                self.blocked(doc, e, &layer, package);
            }
            self.done.keys.push(e.key());
        } else if removed.is_empty() {
            self.done.notes.push(format!(
                "{}: not found in heimr.toml, nothing removed",
                e.label
            ));
        } else {
            self.done
                .notes
                .push(format!("removed {} from {}", e.label, removed.join(", ")));
            self.done.keys.push(e.key());
        }
        Ok(())
    }

    fn add_new(&mut self, doc: &mut DocumentMut, e: &Entry, package: PackageRef) -> Result<()> {
        let ctx = self.ctx;
        let value = new_value(e, package);
        let layer = self.to.cloned().unwrap_or(Layer::Shared);
        drop_exclusions(ctx, doc, &layer, package);
        if is_effective(ctx, doc, package) {
            self.done.notes.push(format!(
                "{}: the exclusion is gone, a lower layer already lists it",
                e.label
            ));
        } else if add_package(doc, &layer, package.kind, value)? {
            self.done
                .notes
                .push(format!("added {} to {}", e.label, layer.label()));
            if !is_effective(ctx, doc, package) {
                self.blocked(doc, e, &layer, package);
            }
        } else {
            self.done.notes.push(format!(
                "{}: already listed in {}, nothing added",
                e.label,
                layer.label()
            ));
            if !is_effective(ctx, doc, package) {
                self.blocked(doc, e, &layer, package);
            }
        }
        self.done.keys.push(e.key());
        Ok(())
    }
}

fn listed_value(ctx: &Ctx, doc: &DocumentMut, package: PackageRef) -> Value {
    let PackageRef { kind, name, .. } = package;
    ctx.chain()
        .iter()
        .rev()
        .find_map(|l| {
            tomlutil::layer_table_ref(doc, l)
                .and_then(|t| list_of(t, kind.list_key()))
                .and_then(|a| a.iter().find(|v| entry_matches(kind, v, name)))
                .cloned()
        })
        .unwrap_or_else(|| Value::from(name))
}

fn clear_listed(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    package: PackageRef,
) -> Vec<String> {
    let PackageRef { kind, name, .. } = package;
    let clearable = ctx.clearable_above(layer);
    let mut from = Vec::new();
    for l in ctx.chain() {
        if l == *layer || (ctx.rank(&l) > ctx.rank(layer) && !clearable.contains(&l)) {
            continue;
        }
        let hit = tomlutil::layer_table_mut(doc, &l, false)
            .map(|t| retain_list(t, kind.list_key(), &|v| !entry_matches(kind, v, name)))
            .unwrap_or(false);
        if hit {
            from.push(l.label());
        }
    }
    from
}

fn remove_from_scope(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    package: PackageRef,
) -> Vec<String> {
    let PackageRef { kind, name, .. } = package;
    let mut scope = vec![layer.clone()];
    scope.extend(ctx.clearable_above(layer));
    let mut removed = Vec::new();
    for l in &scope {
        let hit = tomlutil::layer_table_mut(doc, l, false)
            .map(|t| retain_list(t, kind.list_key(), &|v| !entry_matches(kind, v, name)))
            .unwrap_or(false);
        if hit {
            removed.push(l.label());
        }
    }
    removed
}

fn drop_exclusions(ctx: &Ctx, doc: &mut DocumentMut, layer: &Layer, package: PackageRef) {
    let PackageRef {
        kind,
        name,
        display,
    } = package;
    let mut scope = vec![layer.clone()];
    scope.extend(ctx.clearable_above(layer));
    for l in &scope {
        if let Some(t) = tomlutil::layer_table_mut(doc, l, false) {
            retain_list(t, kind.list_key(), &|v| {
                !exclusion_matches(kind, v, name, display)
            });
        }
    }
}

fn new_value(e: &Entry, package: PackageRef) -> Value {
    let PackageRef {
        kind,
        name,
        display,
    } = package;
    if kind == PackageKind::Mas {
        let id: i64 = name.parse().unwrap_or(0);
        let mut t = InlineTable::new();
        t.insert("name", Value::from(display));
        t.insert("id", Value::from(id));
        Value::InlineTable(t)
    } else if let (Some(Val::Manual(dir)), PackageKind::Cask) = (&e.mac, kind) {
        placed_at(Value::from(name), name, dir.as_deref())
    } else {
        Value::from(name)
    }
}

struct StoreApp {
    key: String,
    id: String,
    label: String,
    app: String,
}

#[derive(Default)]
struct BundleRun {
    arrived: HashSet<EntryId>,
    code: i32,
    log: String,
    refused: HashSet<EntryId>,
    untrusted: Vec<String>,
}

impl BundleRun {
    fn note(&mut self, ctx: &Ctx, outcome: &crate::runner::Outcome) {
        if outcome.code != 0 {
            self.code = outcome.code;
        }
        if let Some(p) = &outcome.log {
            self.log = crate::ui::tilde(&ctx.home, p);
        }
        for tap in &outcome.untrusted {
            if !self.untrusted.contains(tap) {
                self.untrusted.push(tap.clone());
            }
        }
    }

    fn hold(&mut self, casks: &HashSet<EntryId>) {
        let mut taps: Vec<&str> = casks.iter().filter_map(tap_of_cask).collect();
        taps.sort_unstable();
        for tap in taps {
            if !self.untrusted.iter().any(|t| t.eq_ignore_ascii_case(tap)) {
                self.untrusted.push(tap.to_string());
            }
        }
    }
}

fn tap_of_cask(id: &EntryId) -> Option<&str> {
    let (tap, _) = id.package_of(PackageKind::Cask)?.rsplit_once('/')?;
    Some(tap)
}

fn held_casks(ctx: &Ctx, keys: &HashSet<EntryId>) -> HashSet<EntryId> {
    let names: Vec<&str> = keys
        .iter()
        .filter_map(|k| k.package_of(PackageKind::Cask))
        .collect();
    crate::taps::untrusted_casks(ctx, &names)
        .into_iter()
        .map(|name| EntryId::Package(PackageKind::Cask, name))
        .collect()
}

fn new_taps_of(ctx: &Ctx, casks: &HashSet<EntryId>) -> Vec<EntryId> {
    let wanted: HashSet<String> = casks.iter().filter_map(tap_of_cask).map(tap_key).collect();
    if wanted.is_empty() {
        return vec![];
    }
    let there = lines_of(ctx.sys, "brew", &["tap"]).unwrap_or_default();
    let there: HashSet<String> = there.iter().map(|t| tap_key(t)).collect();
    let listed = ctx.desired.taps.iter().map(|t| &t.name);
    listed
        .filter(|name| wanted.contains(&tap_key(name)) && !there.contains(&tap_key(name)))
        .map(|name| EntryId::Package(PackageKind::Tap, name.clone()))
        .collect()
}

pub fn needs_trust(names: &str, tap: &str, again: &str) -> String {
    format!(
        "{names}: Homebrew installs nothing from the tap {tap} until you trust it on this Mac; look at what it offers, then run `brew trust --tap {tap}` and {again} again"
    )
}

fn split_by_store(sel: &[&Entry]) -> (HashSet<EntryId>, Vec<StoreApp>) {
    let mut bundle_keys: HashSet<EntryId> = HashSet::new();
    let mut store_apps: Vec<StoreApp> = Vec::new();
    for e in sel {
        let Some((kind, name)) = e.id.package() else {
            continue;
        };
        if kind == PackageKind::Mas {
            store_apps.push(StoreApp {
                key: e.key(),
                id: name.to_string(),
                label: e.label.clone(),
                app: display_name(e, name),
            });
        } else {
            bundle_keys.insert(e.id.clone());
        }
    }
    (bundle_keys, store_apps)
}

struct TakeoverCheck<'a> {
    ctx: &'a Ctx<'a>,
    idx: Option<&'a search::Index>,
    own: &'a [(String, crate::casks::CaskFile)],
    blocked: Vec<EntryId>,
    takeovers: Vec<Takeover>,
}

impl TakeoverCheck<'_> {
    fn entry(&mut self, e: &Entry, tok: &str) -> Vec<String> {
        let ctx = self.ctx;
        if let Some((here, target)) = misplaced(ctx, e) {
            self.blocked.push(e.id.clone());
            return vec![format!(
                "{tok}: the app is in {here}, but the entry installs into {target}, which would leave two copies; `heimr capture packages cask/{tok}` records its folder first"
            )];
        }
        let target = cask_folder(ctx, tok);
        let by_hand = matches!(e.mac, Some(Val::Manual(_)));
        let mut notes = Vec::new();
        for app in cask_apps(ctx, self.idx, self.own, tok) {
            let at = Path::new(&target).join(&app);
            if ctx.sys.exists(&at) {
                notes.extend(self.app(e, tok, at, by_hand));
            }
        }
        notes
    }

    fn app(
        &mut self,
        e: &Entry,
        tok: &str,
        at: std::path::PathBuf,
        by_hand: bool,
    ) -> Option<String> {
        if !by_hand {
            self.blocked.push(e.id.clone());
            return Some(format!(
                "{tok}: {} belongs to another installed package, the App Store or JetBrains Toolbox, so heimr leaves it alone",
                at.display()
            ));
        }
        let writable = self
            .ctx
            .sys
            .run("test", &["-w", &at.to_string_lossy()])
            .map(|o| o.ok())
            .unwrap_or(false);
        if !writable {
            self.blocked.push(e.id.clone());
            return Some(format!(
                "{tok}: the terminal cannot change {}, so Homebrew would remove it on a failed takeover; allow App Management for the terminal under System Settings, Privacy & Security, then apply again",
                at.display()
            ));
        }
        let cask = self
            .idx
            .and_then(|i| i.get(search::Kind::Cask, short_name(tok)));
        self.takeovers.push(Takeover {
            key: e.id.clone(),
            tok: tok.to_string(),
            installed: bundle_version(self.ctx, &at),
            offered: cask
                .map(|p| p.version.split(',').next().unwrap_or("").to_string())
                .unwrap_or_default(),
            app: at,
        });
        None
    }
}

fn check_takeovers(
    ctx: &Ctx,
    sel: &[&Entry],
    bundle_keys: &mut HashSet<EntryId>,
    done: &mut Done,
) -> Vec<Takeover> {
    let idx = search::load_index(ctx.sys).ok().flatten();
    let own = crate::casks::own_casks(ctx).unwrap_or_default();
    let mut check = TakeoverCheck {
        ctx,
        idx: idx.as_ref(),
        own: &own,
        blocked: Vec::new(),
        takeovers: Vec::new(),
    };
    for e in sel {
        let Some(tok) = e.id.package_of(PackageKind::Cask) else {
            continue;
        };
        if bundle_keys.contains(&e.id) {
            done.notes.extend(check.entry(e, tok));
        }
    }
    for k in &check.blocked {
        bundle_keys.remove(k);
    }
    check.takeovers
}

pub fn every_cask_may_need_root(ctx: &Ctx, idx: Option<&search::Index>) -> bool {
    ctx.no_root
        && (idx.is_none()
            || ctx
                .sys
                .run("/usr/bin/sudo", &["-n", "true"])
                .is_ok_and(|o| o.ok()))
}

fn installer_keys(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    keys: &HashSet<EntryId>,
) -> HashSet<EntryId> {
    let every = every_cask_may_need_root(ctx, idx);
    keys.iter()
        .filter(|k| {
            k.package_of(PackageKind::Cask).is_some_and(|tok| {
                every
                    || idx
                        .and_then(|i| i.get(search::Kind::Cask, short_name(tok)))
                        .is_some_and(|p| p.pkg)
            })
        })
        .cloned()
        .collect()
}

fn installer_name(k: &EntryId) -> String {
    short_name(k.package().map_or("", |(_, n)| n)).to_string()
}

struct Bundle<'a> {
    ctx: &'a Ctx<'a>,
    tapped: Vec<String>,
    unsure: bool,
}

impl<'a> Bundle<'a> {
    fn new(ctx: &'a Ctx<'a>, idx: Option<&search::Index>, keys: &HashSet<EntryId>) -> Self {
        let tapped: Vec<String> = lines_of(ctx.sys, "brew", &["tap"]).unwrap_or_default();
        let unsure = idx.is_none()
            && keys.iter().any(|k| {
                matches!(
                    k.package(),
                    Some((PackageKind::Formula | PackageKind::Cask, n)) if !n.contains('/')
                )
            });
        Bundle {
            ctx,
            tapped,
            unsure,
        }
    }

    fn run(&self, keys: &HashSet<EntryId>, rooted: bool) -> Result<crate::runner::Outcome> {
        let ctx = self.ctx;
        let mut lines = keys.clone();
        lines.extend(
            self.tapped
                .iter()
                .map(|t| EntryId::Package(PackageKind::Tap, t.clone())),
        );
        if self.unsure {
            lines.extend(
                ctx.desired
                    .taps
                    .iter()
                    .map(|t| EntryId::Package(PackageKind::Tap, t.name.clone())),
            );
        }
        let text = brewfile(&ctx.desired, &ctx.home, Some(&lines));
        let file = ctx.sys.temp_file("Brewfile", text.as_bytes(), 0o600)?;
        let mut sorted: Vec<String> = keys.iter().map(EntryId::to_string).collect();
        sorted.sort();
        let items: Vec<crate::runner::Item> = sorted
            .iter()
            .map(|k| {
                let name = k.split_once('/').map(|(_, n)| n).unwrap_or(k);
                crate::runner::Item::new(name, short_name(name), "")
            })
            .collect();
        let path = file.to_string_lossy();
        let outcome = crate::runner::run(
            ctx,
            &crate::runner::Job {
                tag: "apply",
                title: "Installing",
                tool: crate::runner::Tool::Brew,
                cmd: "brew",
                args: &[
                    "bundle",
                    "install",
                    "--no-upgrade",
                    "--verbose",
                    "--file",
                    &path,
                ],
                env: &crate::runner::BREW_ENV,
                items: &items,
                keep_root: rooted,
            },
        );
        let _ = ctx.sys.remove(&file);
        outcome
    }
}

impl Packages {
    fn apply_bundle(
        &self,
        ctx: &Ctx,
        selected: HashSet<EntryId>,
        (held, takeovers): (&HashSet<EntryId>, &[Takeover]),
        done: &mut Done,
    ) -> Result<()> {
        let mut keys: HashSet<EntryId> = selected.difference(held).cloned().collect();
        keys.extend(new_taps_of(ctx, held));
        let idx = search::load_index(ctx.sys).ok().flatten();
        let installers = installer_keys(ctx, idx.as_ref(), &keys);
        let mut installed = self.install_bundle(ctx, idx.as_ref(), &keys, &installers)?;
        installed.hold(held);
        keys.extend(held.iter().cloned());
        for k in &installed.refused {
            keys.remove(k);
            done.notes.push(format!(
                "{}: its installer needs administrator rights; heimr apply in a terminal asks for them",
                installer_name(k)
            ));
        }
        let arrived = installed.arrived.iter().filter(|k| selected.contains(*k));
        done.keys.extend(arrived.map(EntryId::key));
        takeover_results(ctx, takeovers, &installed, done);
        bundle_failures(&keys, &installed, done);
        Ok(())
    }

    fn install_bundle(
        &self,
        ctx: &Ctx,
        idx: Option<&search::Index>,
        keys: &HashSet<EntryId>,
        installers: &HashSet<EntryId>,
    ) -> Result<BundleRun> {
        let bundle = Bundle::new(ctx, idx, keys);
        let plain: HashSet<EntryId> = keys.difference(installers).cloned().collect();
        let rooted: HashSet<EntryId> = keys.intersection(installers).cloned().collect();
        let mut run = BundleRun {
            log: "the log".to_string(),
            ..BundleRun::default()
        };
        if !plain.is_empty() {
            self.bundle_step(ctx, &bundle, &plain, &mut run)?;
        }
        if !rooted.is_empty() {
            let names: Vec<String> = rooted.iter().map(installer_name).collect();
            let rights = crate::runner::Rights::ask(
                ctx,
                &format!("installing {} needs administrator rights", names.join(", ")),
            );
            if rights.held() {
                let outcome = bundle.run(&rooted, true)?;
                run.arrived
                    .extend(self.arrived(ctx, &rooted, outcome.code)?);
                run.note(ctx, &outcome);
            } else {
                run.refused.extend(rooted);
            }
        }
        if run.arrived.len() == keys.len() - run.refused.len() {
            run.code = 0;
        }
        Ok(run)
    }

    fn bundle_step(
        &self,
        ctx: &Ctx,
        bundle: &Bundle,
        keys: &HashSet<EntryId>,
        run: &mut BundleRun,
    ) -> Result<()> {
        let outcome = bundle.run(keys, false)?;
        let mut arrived = self.arrived(ctx, keys, outcome.code)?;
        run.note(ctx, &outcome);
        if outcome.password {
            let mut ids: Vec<String> = keys.iter().map(EntryId::to_string).collect();
            ids.sort();
            let missing: HashSet<EntryId> = keys
                .difference(&arrived)
                .filter(|k| crate::runner::asked_for(&outcome, &ids, &k.to_string()))
                .cloned()
                .collect();
            let mut names: Vec<String> = missing.iter().map(installer_name).collect();
            names.sort();
            let rights = (!missing.is_empty()).then(|| {
                crate::runner::Rights::ask(ctx, &crate::runner::homebrew_asked("install", &names))
            });
            if rights.as_ref().is_some_and(crate::runner::Rights::held) {
                let again = bundle.run(&missing, true)?;
                arrived.extend(self.arrived(ctx, &missing, again.code)?);
                run.note(ctx, &again);
            } else {
                run.refused.extend(missing);
            }
        }
        run.arrived.extend(arrived);
        Ok(())
    }

    fn arrived(&self, ctx: &Ctx, keys: &HashSet<EntryId>, code: i32) -> Result<HashSet<EntryId>> {
        if code == 0 {
            return Ok(keys.clone());
        }
        let Ok(now) = self.entries(ctx) else {
            return Ok(HashSet::new());
        };
        Ok(keys
            .iter()
            .filter(|k| {
                now.iter()
                    .any(|e| &e.id == *k && e.mac == Some(Val::Present))
            })
            .cloned()
            .collect())
    }
}

fn takeover_results(ctx: &Ctx, takeovers: &[Takeover], installed: &BundleRun, done: &mut Done) {
    let mut left: Vec<Refusal> = Vec::new();
    for t in takeovers {
        if installed.arrived.contains(&t.key) {
            done.notes
                .push(format!("{}: Homebrew took over {}", t.tok, t.app.display()));
            continue;
        }
        if !ctx.sys.exists(&t.app) {
            continue;
        }
        let key = t.key.key();
        match left.iter_mut().find(|r| r.key == key) {
            Some(r) => r.apps.push(t.app.clone()),
            None => left.push(Refusal {
                key,
                tok: t.tok.clone(),
                apps: vec![t.app.clone()],
                here: t.installed.clone(),
                offered: t.offered.clone(),
            }),
        }
    }
    for r in left {
        let apps = r
            .apps
            .iter()
            .map(|a| a.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        if download_cached(ctx, &r.tok) {
            done.notes.push(format!(
                "{}: Homebrew left {apps} as it is, {}; it takes over only the same version or an app that updates itself. Homebrew's copy is already downloaded, so `heimr apply --replace` can move the installed copy to the Trash and install Homebrew's in its place; you can also update the app by hand",
                r.tok,
                r.summary()
            ));
            done.refused.push(r);
        } else {
            done.notes.push(format!(
                "{}: Homebrew did not take over {apps}; {} says why",
                r.tok, installed.log
            ));
        }
    }
}

fn wait_for_pushed_casks(ctx: &Ctx, keys: &mut HashSet<EntryId>, done: &mut Done) {
    let Some((own, _)) = &ctx.tap else {
        return;
    };
    let from = format!("{own}/").to_lowercase();
    let token = |k: &EntryId| -> Option<String> {
        let name = k.package_of(PackageKind::Cask)?;
        let ours = name.to_lowercase().starts_with(&from);
        ours.then(|| short_name(name).to_string())
    };
    let tokens: Vec<String> = keys.iter().filter_map(token).collect();
    if tokens.is_empty() {
        return;
    }
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    for behind in crate::taps::own_casks_behind(ctx, &tokens) {
        keys.retain(|k| token(k).as_deref() != Some(&behind));
        done.notes.push(format!(
            "{behind}: Homebrew takes your own casks from the pushed repository, and Casks/{behind}.rb there is missing or different; run `heimr commit --push`, then apply again"
        ));
    }
}

fn bundle_failures(keys: &HashSet<EntryId>, installed: &BundleRun, done: &mut Done) {
    let mut missing: Vec<String> = keys
        .iter()
        .filter(|k| !installed.arrived.contains(*k))
        .map(EntryId::to_string)
        .collect();
    missing.sort_unstable();
    for tap in &installed.untrusted {
        let from = format!("/{tap}/").to_lowercase();
        let (waiting, rest): (Vec<String>, Vec<String>) = missing
            .into_iter()
            .partition(|m| m.to_lowercase().contains(&from));
        missing = rest;
        if !waiting.is_empty() {
            done.notes
                .push(needs_trust(&waiting.join(", "), tap, "apply"));
        }
    }
    if missing.is_empty() {
        return;
    }
    done.notes.push(format!(
        "brew bundle install failed (exit {}) for {}; {} says why",
        installed.code,
        missing.join(", "),
        installed.log
    ));
}

type StoreRun = fn(&Ctx, &crate::runner::Job) -> Result<crate::runner::Outcome>;

fn run_store(
    ctx: &Ctx,
    verb: &str,
    ids: &[&str],
    items: &[crate::runner::Item],
    run: StoreRun,
) -> Result<crate::runner::Outcome> {
    let mas = crate::runner::mas_for_root(ctx).map_err(anyhow::Error::msg)?;
    let mut args = vec!["-n", mas.as_str(), verb];
    args.extend(ids.iter().copied());
    run(
        ctx,
        &crate::runner::Job {
            tag: "apply",
            title: "App Store",
            tool: crate::runner::Tool::AppStore,
            cmd: crate::runner::SUDO,
            args: &args,
            env: &[],
            items,
            keep_root: true,
        },
    )
}

fn store_list(ctx: &Ctx) -> Option<HashMap<String, String>> {
    ctx.sys
        .run_timeout("mas", &["list"], 60)
        .ok()
        .filter(|o| o.ok())
        .map(|o| {
            parse_mas_list(&o.stdout_str())
                .into_iter()
                .map(|(id, name)| (id.to_string(), name))
                .collect()
        })
}

struct StoreState {
    there: HashSet<String>,
    seen: Option<HashSet<String>>,
}

fn bring_mas(ctx: &Ctx) -> Result<()> {
    let there = |p: &&str| ctx.sys.exists(Path::new(*p));
    if crate::runner::MAS_PLACES.iter().any(there) {
        return Ok(());
    }
    crate::ui::note("App Store apps need mas, so Homebrew installs it first");
    crate::runner::run(
        ctx,
        &crate::runner::Job {
            tag: "apply",
            title: "Installing",
            tool: crate::runner::Tool::Brew,
            cmd: "brew",
            args: &["install", "mas"],
            env: &crate::runner::BREW_ENV,
            items: &[crate::runner::Item::new("mas", "mas", "")],
            keep_root: false,
        },
    )?;
    Ok(())
}

fn install_store_apps(ctx: &Ctx, apps: Vec<StoreApp>, done: &mut Done) -> Result<()> {
    bring_mas(ctx)?;
    if let Err(why) = crate::runner::mas_for_root(ctx) {
        for a in apps {
            done.notes.push(format!("{}: {why}", a.label));
        }
        return Ok(());
    }
    let names: Vec<String> = apps.iter().map(|a| a.app.clone()).collect();
    let asked = format!(
        "installing {} from the App Store needs administrator rights",
        names.join(", ")
    );
    let rights = crate::runner::Rights::ask(ctx, &asked);
    if !rights.held() {
        for a in apps {
            done.notes.push(format!(
                "{}: needs administrator rights; heimr apply in a terminal asks for them",
                a.label
            ));
        }
        return Ok(());
    }
    let items: Vec<crate::runner::Item> = apps
        .iter()
        .map(|a| {
            let mut item = crate::runner::Item::new(&a.id, &a.app, "");
            item.names.push(a.app.clone());
            item
        })
        .collect();
    let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
    if store_list(ctx).is_none_or(|l| l.is_empty()) {
        crate::ui::note("if nobody is signed in to the App Store yet, macOS opens a window for it, and heimr waits until you are done there");
    }
    let first = run_store(
        ctx,
        "install",
        &ids,
        &items,
        crate::runner::run_holding_errors,
    )?;
    let mut store = state_after(ctx, &apps, first.code);
    let missing: Vec<&StoreApp> = apps
        .iter()
        .filter(|a| !store.there.contains(&a.id))
        .collect();
    let signed_out = first.errors.iter().any(|e| says_signed_out(e));
    let mut code = first.code;
    if !missing.is_empty() && !signed_out {
        code = get_missing(ctx, &missing, items, &mut store, done)?;
    }
    wait_for_store_list(ctx, &apps, &mut store);
    store_results(apps, &store, (code, &first.errors), done);
    Ok(())
}

pub fn says_signed_out(text: &str) -> bool {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.contains(&"signin")
        || words
            .windows(2)
            .any(|w| matches!(w[0], "sign" | "signed") && w[1] == "in")
}

fn state_after(ctx: &Ctx, apps: &[StoreApp], code: i32) -> StoreState {
    if code == 0 {
        return StoreState {
            there: apps.iter().map(|a| a.id.clone()).collect(),
            seen: None,
        };
    }
    let now: HashSet<String> = store_list(ctx).unwrap_or_default().into_keys().collect();
    StoreState {
        there: now.clone(),
        seen: Some(now),
    }
}

fn store_results(
    apps: Vec<StoreApp>,
    store: &StoreState,
    (code, errors): (i32, &[String]),
    done: &mut Done,
) {
    if apps.iter().any(|a| !store.there.contains(&a.id)) {
        for e in errors {
            crate::ui::mark(crate::ui::Mark::Fail, &format!("App Store: {e}"));
        }
    }
    for a in apps {
        if store.there.contains(&a.id) {
            done.keys.push(a.key);
        } else {
            done.notes.push(format!(
                "{}: the App Store did not install it (exit {code}); signed in to the App Store?",
                a.label
            ));
        }
    }
}

fn get_missing(
    ctx: &Ctx,
    missing: &[&StoreApp],
    items: Vec<crate::runner::Item>,
    store: &mut StoreState,
    done: &mut Done,
) -> Result<i32> {
    let items: Vec<crate::runner::Item> = items
        .into_iter()
        .filter(|i| missing.iter().any(|a| a.id == i.key))
        .collect();
    let ids: Vec<&str> = missing.iter().map(|a| a.id.as_str()).collect();
    let outcome = run_store(ctx, "get", &ids, &items, crate::runner::run)?;
    let fresh = store_list(ctx);
    store.seen = fresh.as_ref().map(|n| n.keys().cloned().collect());
    let now = fresh.unwrap_or_default();
    for a in missing {
        let wanted = a.app.to_lowercase();
        if let Some(name) = now.get(&a.id).filter(|n| {
            let n = n.to_lowercase();
            !n.contains(&wanted) && !wanted.contains(&n)
        }) {
            done.notes.push(format!(
                "{}: the App Store gave id {} as {name}; check the id in {}",
                a.label,
                a.id,
                crate::ctx::CONFIG_FILE
            ));
        }
    }
    if outcome.code == 0 {
        store.there.extend(missing.iter().map(|a| a.id.clone()));
    } else {
        store.there.extend(now.into_keys());
    }
    Ok(outcome.code)
}

fn wait_for_store_list(ctx: &Ctx, apps: &[StoreApp], store: &mut StoreState) {
    let counted: Vec<&String> = apps
        .iter()
        .map(|a| &a.id)
        .filter(|id| store.there.contains(*id))
        .collect();
    for round in 0..10 {
        if counted.is_empty() {
            break;
        }
        let shown = match store.seen.take() {
            Some(s) => s,
            None => match store_list(ctx) {
                Some(l) => l.into_keys().collect(),
                None => break,
            },
        };
        if round == 9 || counted.iter().all(|id| shown.contains(*id)) {
            break;
        }
        ctx.sys.pause(1000);
    }
}
