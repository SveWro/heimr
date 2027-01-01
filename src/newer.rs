use crate::agent::without_credentials;
use crate::areas::packages::{self, PackageKind};
use crate::system::{Output, System};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering as Order};
use std::sync::Mutex;
use std::time::Instant;

pub const KINDS: [PackageKind; 4] = [
    PackageKind::Go,
    PackageKind::Npm,
    PackageKind::Uv,
    PackageKind::Vscode,
];

const LOCAL_SECS: u64 = 20;
const NETWORK_SECS: u64 = 30;
const AT_ONCE: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub module: String,
    pub tags: String,
    pub limits: String,
    pub follows_previews: bool,
    pub keeps: Option<String>,
}

impl Package {
    pub fn exact(&self) -> bool {
        self.limits
            .strip_prefix("==")
            .is_some_and(|v| !v.contains(['*', ',']))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Newest {
    Version(String),
    Unknown,
    Missing,
    Kept(String),
    Silent(String),
}

#[derive(Default)]
pub struct Known(Mutex<HashMap<(PackageKind, String), Newest>>);

impl Known {
    fn get(&self, kind: PackageKind, name: &str) -> Option<Newest> {
        let held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.get(&(kind, name.to_string())).cloned()
    }

    fn keep(&self, kind: PackageKind, name: &str, newest: &Newest) {
        if !matches!(newest, Newest::Silent(_)) {
            let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
            held.insert((kind, name.to_string()), newest.clone());
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    pub packages: BTreeMap<PackageKind, Vec<(Package, Newest)>>,
    pub unread: BTreeMap<PackageKind, String>,
}

impl Found {
    pub fn of(&self, kind: PackageKind) -> &[(Package, Newest)] {
        self.packages.get(&kind).map_or(&[], Vec::as_slice)
    }

    pub fn package(&self, kind: PackageKind, name: &str) -> Option<&(Package, Newest)> {
        self.of(kind)
            .iter()
            .find(|(p, _)| packages::same_package(kind, &p.name, name))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub kinds: Vec<PackageKind>,
    pub names: Vec<(PackageKind, String)>,
}

impl Wanted {
    fn has(&self, kind: PackageKind, name: &str) -> bool {
        self.names
            .iter()
            .any(|(k, n)| *k == kind && packages::same_package(kind, n, name))
    }
}

pub fn look(sys: &dyn System, wanted: &Wanted, known: &Known) -> Found {
    let mut found = Found::default();
    std::thread::scope(|all| {
        let asked: Vec<_> = wanted
            .kinds
            .iter()
            .map(|kind| (*kind, all.spawn(|| look_at(sys, *kind, wanted, known))))
            .collect();
        for (kind, thread) in asked {
            let seen = thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            match seen {
                Ok(seen) => {
                    found.packages.insert(kind, seen);
                }
                Err(why) => {
                    found.unread.insert(kind, without_credentials(why.trim()));
                }
            }
        }
    });
    found
}

fn look_at(
    sys: &dyn System,
    kind: PackageKind,
    wanted: &Wanted,
    known: &Known,
) -> Result<Vec<(Package, Newest)>, String> {
    let installed = match kind {
        PackageKind::Go => go_packages(sys)?,
        PackageKind::Npm => npm_packages(sys)?,
        PackageKind::Uv => uv_packages(sys)?,
        PackageKind::Vscode => return Ok(without_answers(extensions(sys)?)),
        _ => Vec::new(),
    };
    let free = || installed.iter().filter(|p| p.keeps.is_none());
    let open: Vec<&Package> = free()
        .filter(|p| wanted.has(kind, &p.name) && known.get(kind, &p.name).is_none())
        .collect();
    let answers = match kind {
        _ if open.is_empty() => HashMap::new(),
        PackageKind::Go => go_newest(sys, &open),
        PackageKind::Npm => npm_newest(sys, &open, open.len() == free().count()),
        _ => uv_newest(sys, &open),
    };
    for (name, newest) in &answers {
        known.keep(kind, name, newest);
    }
    let seen = installed
        .into_iter()
        .map(|p| {
            let newest = answers
                .get(&p.name)
                .cloned()
                .or_else(|| known.get(kind, &p.name))
                .unwrap_or(Newest::Unknown);
            (p, newest)
        })
        .collect();
    Ok(seen)
}

fn listing(asked: anyhow::Result<Output>) -> Result<Option<Output>, String> {
    match asked {
        Ok(out) => Ok(Some(out)),
        Err(e) if packages::not_installed(&e) => Ok(None),
        Err(e) => Err(format!("{e:#}")),
    }
}

fn at_once<T: Sync>(all: &[T], ask: impl Fn(&T, u64) -> Newest + Sync) -> Vec<Newest> {
    let start = Instant::now();
    let next = AtomicUsize::new(0);
    let answers = Mutex::new(vec![Newest::Unknown; all.len()]);
    std::thread::scope(|threads| {
        for _ in 0..all.len().min(AT_ONCE) {
            threads.spawn(|| loop {
                let at = next.fetch_add(1, Order::Relaxed);
                let Some(one) = all.get(at) else {
                    return;
                };
                let answer = match NETWORK_SECS.saturating_sub(start.elapsed().as_secs()) {
                    0 => Newest::Silent(format!("no answer within {NETWORK_SECS} s")),
                    left => ask(one, left),
                };
                answers.lock().unwrap_or_else(|e| e.into_inner())[at] = answer;
            });
        }
    });
    answers.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn without_answers(installed: Vec<Package>) -> Vec<(Package, Newest)> {
    installed
        .into_iter()
        .map(|p| (p, Newest::Unknown))
        .collect()
}

fn all_silent(open: &[&Package], why: &str) -> HashMap<String, Newest> {
    let why = without_credentials(why.trim());
    open.iter()
        .map(|p| (p.name.clone(), Newest::Silent(why.clone())))
        .collect()
}

fn said_first(out: &Output) -> String {
    out.stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(|| format!("exit {}", out.code), String::from)
}

fn number(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-!".contains(c))
}

fn plain(name: &str, more: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
}

pub fn usable(kind: PackageKind, name: &str) -> bool {
    match kind {
        PackageKind::Npm => match name.strip_prefix('@').map(|n| n.split_once('/')) {
            Some(Some((scope, rest))) => plain(scope, "-._~") && plain(rest, "-._~"),
            Some(None) => false,
            None => plain(name, "-._~"),
        },
        PackageKind::Go => {
            plain(name, "-._~/+")
                && name.contains('/')
                && name.split('/').all(|p| !p.is_empty() && p != "..")
        }
        PackageKind::Uv => plain(name, "-._"),
        PackageKind::Vscode => plain(name, "-._") && name.contains('.'),
        _ => false,
    }
}

fn checked(kind: PackageKind, mut p: Package) -> Package {
    if p.keeps.is_none() && !usable(kind, &p.name) {
        p.keeps = Some("heimr does not put a name like this on a command line".into());
    }
    p
}

fn identifiers(version: &str) -> Option<(Vec<u64>, Vec<&str>)> {
    let bare = version.trim_start_matches('v');
    let bare = bare.split('+').next().unwrap_or(bare);
    let (release, before) = bare.split_once('-').unwrap_or((bare, ""));
    let numbers = release
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    let before = before.split('.').filter(|p| !p.is_empty()).collect();
    Some((numbers, before))
}

fn identifier_order(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

pub fn semver_older(installed: &str, offered: &str) -> bool {
    let (Some((a, a_pre)), Some((b, b_pre))) = (identifiers(installed), identifiers(offered))
    else {
        return false;
    };
    let previews = match (a_pre.is_empty(), b_pre.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => a_pre
            .iter()
            .zip(&b_pre)
            .map(|(a, b)| identifier_order(a, b))
            .find(|o| o.is_ne())
            .unwrap_or(a_pre.len().cmp(&b_pre.len())),
    };
    a.cmp(&b).then(previews) == Ordering::Less
}

pub fn outdated(kind: PackageKind, installed: &str, newest: &str) -> bool {
    match kind {
        PackageKind::Uv => packages::older(installed, newest).unwrap_or(installed != newest),
        _ => semver_older(installed, newest),
    }
}

pub fn parse_npm_packages(json: &[u8]) -> Vec<Package> {
    let v: Value = serde_json::from_slice(json).unwrap_or_default();
    let listed = v["dependencies"].as_object().cloned().unwrap_or_default();
    listed
        .into_iter()
        .filter(|(name, _)| name != "npm" && name != "corepack")
        .map(|(name, about)| {
            let version = about["version"].as_str().unwrap_or_default().to_string();
            let from = about["resolved"].as_str().unwrap_or_default();
            let elsewhere =
                !from.is_empty() && !(from.starts_with("http://") || from.starts_with("https://"));
            let keeps = if elsewhere {
                Some("npm installed it from a folder, a file or Git".to_string())
            } else if !number(&version) {
                Some("npm names no version of it".to_string())
            } else {
                None
            };
            let p = Package {
                name,
                version,
                keeps,
                ..Default::default()
            };
            checked(PackageKind::Npm, p)
        })
        .collect()
}

fn npm_packages(sys: &dyn System) -> Result<Vec<Package>, String> {
    let args = ["ls", "-g", "--json", "--depth=0"];
    match listing(sys.run_timeout("npm", &args, NETWORK_SECS))? {
        Some(o) if packages::npm_listed(&o.stdout) => Ok(parse_npm_packages(&o.stdout)),
        Some(o) => Err(said_first(&o)),
        None => Ok(Vec::new()),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub latest: String,
    pub folder: String,
}

pub fn parse_npm_outdated(json: &[u8]) -> Result<HashMap<String, Offer>, String> {
    let text = String::from_utf8_lossy(json);
    if text.trim().is_empty() {
        return Ok(HashMap::new());
    }
    let v: Value =
        serde_json::from_slice(json).map_err(|_| "npm outdated gave no JSON".to_string())?;
    let all = v
        .as_object()
        .ok_or_else(|| "npm outdated gave no JSON object".to_string())?;
    let failed = &v["error"];
    if failed.is_object() && failed.get("latest").is_none() {
        return Err(npm_reason(failed));
    }
    let offer = |about: &Value| {
        let one = about.as_array().and_then(|l| l.first()).unwrap_or(about);
        Some(Offer {
            latest: one["latest"].as_str()?.to_string(),
            folder: one["location"].as_str().unwrap_or_default().to_string(),
        })
    };
    Ok(all
        .iter()
        .filter_map(|(name, about)| Some((name.clone(), offer(about)?)))
        .collect())
}

fn npm_reason(failed: &Value) -> String {
    let why = failed["summary"].as_str().or(failed["code"].as_str());
    let why = why.and_then(|w| w.lines().next()).unwrap_or("no reason");
    if failed["code"].as_str() == Some("E404") {
        return why.to_string();
    }
    let words: Vec<&str> = why.split(' ').map(without_the_path).collect();
    words.join(" ")
}

fn without_the_path(word: &str) -> &str {
    let address = |scheme: &str| {
        word.strip_prefix(scheme)?
            .find('/')
            .map(|n| n + scheme.len())
    };
    let end = address("https://").or_else(|| address("http://"));
    end.map_or(word, |end| &word[..end])
}

const NPM_QUIETLY: [&str; 4] = [
    "--json",
    "--fetch-retries=0",
    "--fetch-timeout=10000",
    "--no-update-notifier",
];

fn npm_offers(
    sys: &dyn System,
    names: &[&str],
    secs: u64,
) -> Result<HashMap<String, Offer>, String> {
    let args = [&["outdated", "-g"], &NPM_QUIETLY[..], names].concat();
    let out = ask(sys, "npm", &args, secs)?;
    let found = parse_npm_outdated(&out.stdout)?;
    if found.is_empty() && !out.ok() {
        return Err(said_first(&out));
    }
    Ok(found)
}

fn npm_newest(sys: &dyn System, open: &[&Package], all: bool) -> HashMap<String, Newest> {
    let names: Vec<&str> = open.iter().map(|p| p.name.as_str()).collect();
    let named = if all { &[] } else { names.as_slice() };
    let together = npm_offers(sys, named, NETWORK_SECS);
    let answers = at_once(open, |p, secs| {
        let offer = match &together {
            Ok(found) => Ok(found.get(&p.name).cloned()),
            Err(why) if open.len() == 1 && !all => Err(why.clone()),
            Err(_) => npm_offers(sys, &[&p.name], secs).map(|mut found| found.remove(&p.name)),
        };
        offer
            .and_then(|offer| npm_answer(sys, p, offer.unwrap_or_default(), secs))
            .unwrap_or_else(|why| Newest::Silent(without_credentials(why.trim())))
    });
    names.into_iter().map(String::from).zip(answers).collect()
}

fn npm_answer(sys: &dyn System, p: &Package, offer: Offer, secs: u64) -> Result<Newest, String> {
    if let Some(real) = npm_alias(sys, p, &offer) {
        return Ok(Newest::Kept(format!(
            "npm installed {real} under this name"
        )));
    }
    let latest = Some(offer.latest).filter(|v| number(v));
    if !npm_published(sys, p, secs)? {
        let newer = latest.filter(|v| semver_older(&p.version, v));
        return Ok(Newest::Kept(npm_unknown(p, newer)));
    }
    Ok(Newest::Version(latest.unwrap_or_else(|| p.version.clone())))
}

fn npm_unknown(p: &Package, newer: Option<String>) -> String {
    let Package { name, version, .. } = p;
    let unknown = format!("npm finds no version {version} of it in the registry");
    match newer {
        Some(newer) => format!(
            "{newer} is out, but {unknown}, so {version} was withdrawn or came from somewhere else; `npm install -g {name}@{newer}` replaces it"
        ),
        None => format!(
            "{unknown}, so {version} was withdrawn, came from somewhere else, or the registry requires a login"
        ),
    }
}

fn npm_alias(sys: &dyn System, p: &Package, offer: &Offer) -> Option<String> {
    let folder = Some(Path::new(&offer.folder)).filter(|f| f.is_absolute())?;
    let bytes = sys.read(&folder.join("package.json")).ok().flatten()?;
    let about: Value = serde_json::from_slice(&bytes).ok()?;
    let real = about["name"].as_str().filter(|name| *name != p.name)?;
    Some(real.to_string())
}

fn npm_published(sys: &dyn System, p: &Package, secs: u64) -> Result<bool, String> {
    let installed = format!("{}@{}", p.name, p.version);
    let args = [&["view", &installed, "version"], &NPM_QUIETLY[..]].concat();
    let out = ask(sys, "npm", &args, secs)?;
    if out.ok() {
        return Ok(!out.stdout_str().trim().is_empty());
    }
    let said: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    match &said["error"] {
        failed if failed["code"] == "E404" => Ok(false),
        failed if failed.is_object() => Err(npm_reason(failed)),
        _ => Err(said_first(&out)),
    }
}

fn ask(sys: &dyn System, cmd: &str, args: &[&str], secs: u64) -> Result<Output, String> {
    let env = quiet_env(cmd);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    sys.run_env_timeout(cmd, args, &env, secs)
        .map_err(|e| format!("{e:#}"))
}

pub fn quiet_env(cmd: &str) -> Vec<(String, String)> {
    let mut env = packages::git_env();
    if cmd == "go" {
        env.push(("GOWORK".into(), "off".into()));
    }
    env
}

pub fn go_program(path: &str) -> &str {
    let mut parts = path.rsplit('/');
    let last = parts.next().unwrap_or(path);
    let major = last
        .strip_prefix('v')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if major {
        parts.next().unwrap_or(last)
    } else {
        last
    }
}

pub fn parse_go_package(file: &str, text: &str) -> Option<Package> {
    let mut p = Package::default();
    let mut summed = false;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["path", path, ..] => p.name = path.to_string(),
            ["mod", module, version, rest @ ..] => {
                p.module = module.to_string();
                p.version = version.to_string();
                summed = rest.first().is_some_and(|s| s.starts_with("h1:"));
            }
            ["build", setting, ..] => {
                if let Some(tags) = setting.strip_prefix("-tags=") {
                    p.tags = tags.to_string();
                }
            }
            _ => {}
        }
    }
    if p.name.is_empty() || p.name == "command-line-arguments" {
        return None;
    }
    let plain_tags = p
        .tags
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.,".contains(c));
    p.keeps = if !summed || !number(p.version.trim_start_matches('v')) {
        Some("it was built from a folder on this Mac".into())
    } else if go_program(&p.name) != file {
        Some(format!(
            "its file is called {file}, and go install would write {} next to it",
            go_program(&p.name)
        ))
    } else if !plain_tags || !usable(PackageKind::Go, &p.module) {
        Some("heimr does not put its build settings on a command line".into())
    } else {
        None
    };
    Some(checked(PackageKind::Go, p))
}

fn go_packages(sys: &dyn System) -> Result<Vec<Package>, String> {
    let built = packages::go_build_info(sys).map_err(|e| format!("{e:#}"))?;
    let mut found: Vec<Package> = Vec::new();
    for (path, text) in built.ok_or("go env failed")? {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(p) = parse_go_package(&file, &text) else {
            continue;
        };
        match found.iter_mut().find(|f| f.name == p.name) {
            Some(f) if f.keeps.is_some() && p.keeps.is_none() => *f = p,
            Some(_) => {}
            None => found.push(p),
        }
    }
    Ok(found)
}

const GO_MISSING: [&str; 4] = [
    "404 Not Found",
    "410 Gone",
    "no matching versions",
    "unknown revision",
];

fn short_go_error<'a>(path: &str, said: &'a str) -> &'a str {
    let line = said.lines().next().unwrap_or(said);
    let line = line
        .strip_prefix(&format!("module {path}: "))
        .unwrap_or(line);
    let after_the_address = line
        .strip_prefix("Get \"")
        .and_then(|rest| rest.split_once("\": "));
    after_the_address.map_or(line, |(_, why)| why)
}

pub fn parse_go_modules(json: &[u8]) -> HashMap<String, Newest> {
    let mut found = HashMap::new();
    for v in serde_json::Deserializer::from_slice(json)
        .into_iter::<Value>()
        .map_while(Result::ok)
    {
        let Some(path) = v["Path"].as_str() else {
            continue;
        };
        let version = v["Version"].as_str().unwrap_or_default();
        let newest = match v["Error"]["Err"].as_str() {
            Some(e) if GO_MISSING.iter().any(|m| e.contains(m)) => Newest::Missing,
            Some(e) => Newest::Silent(without_credentials(short_go_error(path, e))),
            None if number(version.trim_start_matches('v')) => Newest::Version(version.to_string()),
            None => Newest::Missing,
        };
        found.insert(path.to_string(), newest);
    }
    found
}

fn go_newest(sys: &dyn System, open: &[&Package]) -> HashMap<String, Newest> {
    let mut modules: Vec<&str> = open.iter().map(|p| p.module.as_str()).collect();
    modules.sort_unstable();
    modules.dedup();
    let answers = at_once(&modules, |module, secs| go_module(sys, module, secs));
    let found: HashMap<&str, Newest> = modules.into_iter().zip(answers).collect();
    open.iter()
        .filter_map(|p| Some((p.name.clone(), found.get(p.module.as_str())?.clone())))
        .collect()
}

fn go_module(sys: &dyn System, module: &str, secs: u64) -> Newest {
    let latest = format!("{module}@latest");
    let args = ["list", "-C", "/", "-e", "-m", "-json", &latest];
    let silent = |why: &str| Newest::Silent(without_credentials(why.trim()));
    match ask(sys, "go", &args, secs) {
        Ok(out) => parse_go_modules(&out.stdout)
            .remove(module)
            .unwrap_or_else(|| silent(&said_first(&out))),
        Err(why) => silent(&why),
    }
}

pub fn parse_uv_versions(text: &str) -> Vec<Package> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let name = words.next().filter(|_| !l.starts_with([' ', '-']))?;
            let version = words.next()?.strip_prefix('v')?;
            let p = Package {
                name: name.to_string(),
                version: version.to_string(),
                ..Default::default()
            };
            Some(checked(PackageKind::Uv, p))
        })
        .collect()
}

pub fn parse_uv_outdated(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let name = l
                .split_whitespace()
                .next()
                .filter(|_| !l.starts_with([' ', '-']))?;
            let (_, rest) = l.split_once("[latest: ")?;
            let version = rest.split(']').next()?.trim();
            number(version).then(|| (name.to_string(), version.to_string()))
        })
        .collect()
}

pub fn read_uv_receipt(text: &str, p: &mut Package) {
    let Ok(receipt) = text.parse::<toml::Table>() else {
        return;
    };
    let lists = ["requirements", "constraints"];
    for wanted in lists
        .iter()
        .filter_map(|k| receipt.get("tool")?.get(k)?.as_array())
    {
        for r in wanted.iter().filter_map(toml::Value::as_table) {
            let name = r.get("name").and_then(toml::Value::as_str);
            if !name.is_some_and(|n| packages::same_package(PackageKind::Uv, n, &p.name)) {
                continue;
            }
            let elsewhere = ["git", "url", "path", "directory", "editable"];
            if elsewhere.iter().any(|k| r.contains_key(*k)) {
                p.keeps = Some("uv installed it from a folder, a file or a repository".into());
            }
            if let Some(s) = r.get("specifier").and_then(toml::Value::as_str) {
                if !p.exact() {
                    p.limits = s.replace(' ', "");
                }
            }
        }
    }
}

fn uv_packages(sys: &dyn System) -> Result<Vec<Package>, String> {
    let Some(out) = listing(sys.run_timeout("uv", &["tool", "list"], NETWORK_SECS))? else {
        return Ok(Vec::new());
    };
    if !out.ok() {
        return Err(said_first(&out));
    }
    let mut found = parse_uv_versions(&out.stdout_str());
    let dir = sys
        .run_timeout("uv", &["tool", "dir"], LOCAL_SECS)
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str().trim().to_string())
        .filter(|d| !d.is_empty());
    let Some(dir) = dir else {
        return Ok(found);
    };
    for p in found.iter_mut().filter(|p| p.keeps.is_none()) {
        let path = Path::new(&dir).join(&p.name).join("uv-receipt.toml");
        if let Ok(Some(bytes)) = sys.read(&path) {
            read_uv_receipt(&String::from_utf8_lossy(&bytes), p);
        }
    }
    Ok(found)
}

fn uv_newest(sys: &dyn System, open: &[&Package]) -> HashMap<String, Newest> {
    let out = match ask(sys, "uv", &["tool", "list", "--outdated"], NETWORK_SECS) {
        Ok(o) => o,
        Err(why) => return all_silent(open, &why),
    };
    if !out.ok() && !out.stderr.contains("--outdated") {
        return all_silent(open, &said_first(&out));
    }
    let old_uv = !out.ok();
    let found = parse_uv_outdated(&out.stdout_str());
    open.iter()
        .map(|p| {
            let newest = match found.get(&p.name) {
                _ if old_uv => Newest::Unknown,
                None => Newest::Version(p.version.clone()),
                Some(_) if !p.limits.is_empty() && !p.exact() => Newest::Unknown,
                Some(v) => Newest::Version(v.clone()),
            };
            (p.name.clone(), newest)
        })
        .collect()
}

fn extension_folder(cmd: &str) -> &'static str {
    match cmd {
        "codium" => ".vscode-oss",
        "cursor" => ".cursor",
        "code-insiders" => ".vscode-insiders",
        _ => ".vscode",
    }
}

pub fn editor_name(cmd: &str) -> &'static str {
    match cmd {
        "codium" => "VSCodium",
        "cursor" => "Cursor",
        "code-insiders" => "VS Code Insiders",
        _ => "VS Code",
    }
}

pub fn parse_extensions(listed: &str, records: &[u8]) -> Vec<Package> {
    let records: Vec<Value> = serde_json::from_slice(records).unwrap_or_default();
    listed
        .lines()
        .filter_map(|l| l.trim().rsplit_once('@'))
        .map(|(name, version)| {
            let about = records
                .iter()
                .find(|r| {
                    let id = r["identifier"]["id"].as_str().unwrap_or_default();
                    id.eq_ignore_ascii_case(name) && r["version"].as_str() == Some(version)
                })
                .map(|r| &r["metadata"]);
            let flag = |key: &str| about.is_some_and(|a| a[key].as_bool() == Some(true));
            let from = about.and_then(|a| a["source"].as_str());
            let keeps = if from.is_some_and(|s| s != "gallery") {
                Some("it was installed from a file".to_string())
            } else if flag("pinned") {
                Some("its version is pinned in the editor".to_string())
            } else {
                None
            };
            let p = Package {
                name: name.to_string(),
                version: version.to_string(),
                follows_previews: about.is_none()
                    || flag("preRelease")
                    || flag("isPreReleaseVersion"),
                keeps,
                ..Default::default()
            };
            checked(PackageKind::Vscode, p)
        })
        .collect()
}

fn extensions(sys: &dyn System) -> Result<Vec<Package>, String> {
    let cmd = packages::editor(sys);
    let args = ["--list-extensions", "--show-versions"];
    let Some(out) = listing(sys.run_timeout(cmd, &args, LOCAL_SECS))? else {
        return Ok(Vec::new());
    };
    if !out.ok() {
        return Err(said_first(&out));
    }
    let folder = match sys.env_var("VSCODE_EXTENSIONS") {
        Some(dir) => dir.into(),
        None => sys.home().join(extension_folder(cmd)).join("extensions"),
    };
    let records = sys.read(&folder.join("extensions.json")).ok().flatten();
    Ok(parse_extensions(
        &out.stdout_str(),
        &records.unwrap_or_default(),
    ))
}
