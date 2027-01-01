use crate::areas::packages::{
    add_package, cask_label, listed_folder, place_package, same_folder, PackageKind,
};
use crate::config::MasSpec;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{EntryId, Val};
use crate::state::State;
use crate::system::System;
use crate::taps::TapPkg;
use crate::tomlutil;
use crate::ui::{self, Mark};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use toml_edit::{InlineTable, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Formula,
    Cask,
}

impl Kind {
    pub fn package(self) -> PackageKind {
        match self {
            Kind::Formula => PackageKind::Formula,
            Kind::Cask => PackageKind::Cask,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Pkg {
    pub kind: Kind,
    pub name: String,
    pub desc: String,
    pub homepage: String,
    pub names: Vec<String>,
    pub apps: Vec<String>,
    pub execs: Vec<String>,
    pub binaries: Vec<String>,
    pub owned: Vec<String>,
    pub pkgutil: Vec<String>,
    pub zap: Vec<String>,
    pub conflicts: Vec<String>,
    pub version: String,
    pub auto_updates: bool,
    pub font: bool,
    pub pkg: bool,
    pub deprecated: bool,
    pub disabled: bool,
    pub disabled_on: Option<String>,
    pub service: bool,
}

impl Pkg {
    pub fn named(kind: Kind, name: &str) -> Pkg {
        Pkg {
            kind,
            name: name.to_string(),
            desc: String::new(),
            homepage: String::new(),
            names: vec![],
            apps: vec![],
            execs: vec![],
            binaries: vec![],
            owned: vec![],
            pkgutil: vec![],
            zap: vec![],
            conflicts: vec![],
            version: String::new(),
            auto_updates: false,
            font: false,
            pkg: false,
            deprecated: false,
            disabled: false,
            disabled_on: None,
            service: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct Index {
    pub pkgs: Vec<Pkg>,
    pub cask_renames: HashMap<String, String>,
    pub formula_renames: HashMap<String, String>,
    pub formula_aliases: HashMap<String, String>,
    pub generated_at: Option<u64>,
    pub path: Option<PathBuf>,
}

impl Index {
    pub fn get(&self, kind: Kind, name: &str) -> Option<&Pkg> {
        self.pkgs.iter().find(|p| p.kind == kind && p.name == name)
    }
    pub fn has(&self, kind: Kind, name: &str) -> bool {
        self.get(kind, name).is_some()
    }
    pub fn now(&self, kind: Kind, name: &str) -> Option<&String> {
        match kind {
            Kind::Formula => self
                .formula_aliases
                .get(name)
                .or_else(|| self.formula_renames.get(name)),
            Kind::Cask => self.cask_renames.get(name),
        }
    }
    pub fn current(&self, kind: Kind, name: &str) -> Option<&Pkg> {
        self.get(kind, name)
            .or_else(|| self.get(kind, self.now(kind, name)?))
    }
    pub fn listed_cask(&self, listed: &str) -> Option<&Pkg> {
        let short = listed.rsplit('/').next().unwrap_or(listed);
        self.get(Kind::Cask, short)
            .or_else(|| self.current(Kind::Cask, &crate::config::plain_name(listed)))
    }
}

fn strs(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn args_date<'a>(v: &'a serde_json::Value, key: &str) -> Option<Option<&'a str>> {
    match v.get(key) {
        None | Some(serde_json::Value::Null) => None,
        Some(args) => Some(args.get(":date").and_then(|d| d.as_str())),
    }
}

fn in_effect(v: &serde_json::Value, key: &str, today: &str) -> bool {
    match args_date(v, key) {
        None => false,
        Some(None) => true,
        Some(Some(date)) => date <= today,
    }
}

fn scheduled(v: &serde_json::Value, key: &str, today: &str) -> Option<String> {
    match args_date(v, key) {
        Some(Some(date)) if date > today => Some(date.to_string()),
        _ => None,
    }
}

pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn parse_index(bytes: &[u8]) -> Result<Index> {
    parse_index_on(bytes, &today())
}

pub fn parse_index_on(bytes: &[u8], today: &str) -> Result<Index> {
    let outer: serde_json::Value = serde_json::from_slice(bytes).context("index is not JSON")?;
    let payload = outer["payload"].as_str().context("index has no payload")?;
    let p: serde_json::Value =
        serde_json::from_str(payload).context("index payload is not JSON")?;
    let mut idx = Index {
        generated_at: p["metadata"]["generated_at"].as_u64(),
        ..Default::default()
    };
    if let Some(f) = p["formulae"].as_object() {
        idx.pkgs
            .extend(f.iter().map(|(name, v)| formula_pkg(name, v, today)));
    }
    if let Some(c) = p["casks"].as_object() {
        idx.pkgs
            .extend(c.iter().map(|(tok, v)| cask_pkg(tok, v, today)));
    }
    for (field, map) in [
        ("cask_renames", &mut idx.cask_renames),
        ("formula_renames", &mut idx.formula_renames),
        ("formula_aliases", &mut idx.formula_aliases),
    ] {
        if let Some(m) = p[field].as_object() {
            for (k, v) in m {
                if let Some(s) = v.as_str() {
                    map.insert(k.clone(), s.to_string());
                }
            }
        }
    }
    Ok(idx)
}

fn has_service(v: &serde_json::Value) -> bool {
    let empty = |x: &serde_json::Value| {
        x.is_null()
            || x == false
            || x.as_array().is_some_and(Vec::is_empty)
            || x.as_object().is_some_and(serde_json::Map::is_empty)
    };
    v.as_object()
        .into_iter()
        .flatten()
        .any(|(key, x)| key.starts_with("service") && !empty(x))
}

fn formula_pkg(name: &str, v: &serde_json::Value, today: &str) -> Pkg {
    Pkg {
        desc: v["desc"].as_str().unwrap_or("").to_string(),
        homepage: v["homepage"].as_str().unwrap_or("").to_string(),
        execs: strs(&v["executables"]),
        version: v["stable_version"].as_str().unwrap_or("").to_string(),
        deprecated: in_effect(v, "deprecate_args", today),
        disabled: in_effect(v, "disable_args", today),
        disabled_on: scheduled(v, "disable_args", today),
        service: has_service(v),
        ..Pkg::named(Kind::Formula, name)
    }
}

fn artifact_kind(x: &serde_json::Value) -> String {
    x.get(0).and_then(|k| k.as_str()).unwrap_or("").to_string()
}

fn one_or_many(x: &serde_json::Value) -> Vec<String> {
    match x.as_str() {
        Some(s) => vec![s.to_string()],
        None => strs(x),
    }
}

#[derive(Default)]
struct Artifacts {
    binaries: Vec<String>,
    owned: Vec<String>,
    pkgutil: Vec<String>,
}

fn cask_artifacts(arts: &[serde_json::Value]) -> Artifacts {
    let mut found = Artifacts::default();
    for x in arts {
        match artifact_kind(x).as_str() {
            ":binary" => {
                if let Some(b) = x.get(1) {
                    found.binaries.extend(strs(b));
                }
            }
            ":uninstall" => {
                if let Some(d) = x.get(1).and_then(|b| b.get(":delete")) {
                    found.owned.extend(one_or_many(d));
                }
                if let Some(p) = x.get(1).and_then(|b| b.get(":pkgutil")) {
                    found.pkgutil.extend(one_or_many(p));
                }
            }
            _ => {}
        }
    }
    found
}

fn cask_pkg(tok: &str, v: &serde_json::Value, today: &str) -> Pkg {
    let arts = v["raw_artifacts"].as_array();
    let has = |kind: &str| arts.is_some_and(|a| a.iter().any(|x| artifact_kind(x) == kind));
    let names = strs(&v["names"]);
    let apps = arts
        .map(|a| crate::bundles::from_raw_artifacts(a))
        .unwrap_or_default();
    let found = arts.map(|a| cask_artifacts(a)).unwrap_or_default();
    Pkg {
        desc: v["desc"].as_str().unwrap_or("").to_string(),
        homepage: v["homepage"].as_str().unwrap_or("").to_string(),
        names,
        apps,
        binaries: found.binaries,
        owned: found
            .owned
            .into_iter()
            .filter(|o| o.starts_with("/Applications/") || o.starts_with("~/Applications/"))
            .collect(),
        pkgutil: found.pkgutil,
        zap: arts
            .map(|a| crate::bundles::zap_from_raw_artifacts(a))
            .unwrap_or_default(),
        conflicts: one_or_many(&v["conflicts_with_args"][":cask"]),
        version: v["version"].as_str().unwrap_or("").to_string(),
        auto_updates: v["auto_updates"].as_bool().unwrap_or(false),
        font: has(":font"),
        pkg: has(":pkg"),
        deprecated: in_effect(v, "deprecate_args", today),
        disabled: in_effect(v, "disable_args", today),
        disabled_on: scheduled(v, "disable_args", today),
        ..Pkg::named(Kind::Cask, tok)
    }
}

pub fn index_dir(sys: &dyn System) -> PathBuf {
    sys.home().join("Library/Caches/Homebrew/api/internal")
}

fn read_index(sys: &dyn System, path: PathBuf) -> Result<Option<Index>> {
    let Some(bytes) = sys.read(&path)? else {
        return Ok(None);
    };
    let mut idx = parse_index(&bytes).with_context(|| format!("cannot read {}", path.display()))?;
    idx.path = Some(path);
    Ok(Some(idx))
}

fn for_this_chip(sys: &dyn System, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let arm = crate::bootstrap::brew_prefix(sys) == "/opt/homebrew";
    let (fitting, others): (Vec<PathBuf>, Vec<PathBuf>) = files
        .into_iter()
        .partition(|f| f.to_string_lossy().starts_with("packages.arm64_") == arm);
    if fitting.is_empty() {
        others
    } else {
        fitting
    }
}

pub fn load_index(sys: &dyn System) -> Result<Option<Index>> {
    let dir = index_dir(sys);
    if !sys.is_dir(&dir) {
        return Ok(None);
    }
    let mut files: Vec<PathBuf> = sys
        .list_files(&dir)?
        .into_iter()
        .filter(|p| {
            let n = p.to_string_lossy();
            n.starts_with("packages.") && n.ends_with(".jws.json")
        })
        .collect();
    files.sort();
    if files.len() > 1 {
        files = for_this_chip(sys, files);
    }
    if files.len() < 2 {
        return match files.pop() {
            Some(f) => read_index(sys, dir.join(f)),
            None => Ok(None),
        };
    }
    let mut newest: Option<Index> = None;
    for f in files {
        let Ok(Some(idx)) = read_index(sys, dir.join(f)) else {
            continue;
        };
        if newest
            .as_ref()
            .is_none_or(|n| idx.generated_at >= n.generated_at)
        {
            newest = Some(idx);
        }
    }
    Ok(newest)
}

pub fn score(p: &Pkg, q: &str) -> u32 {
    let q = q.to_lowercase();
    let name = p.name.to_lowercase();
    if name == q {
        return 100;
    }
    let app = format!("{q}.app");
    if p.names.iter().chain(&p.apps).any(|n| {
        let n = n.to_lowercase();
        n == q || n == app
    }) {
        return 90;
    }
    if name.split('@').next() == Some(q.as_str()) {
        return 88;
    }
    if p.execs.iter().any(|e| e.to_lowercase() == q) {
        return 85;
    }
    if name.starts_with(&q) {
        return 80;
    }
    if p.execs.iter().any(|e| e.to_lowercase().contains(&q)) {
        return 74;
    }
    if p.names
        .iter()
        .chain(&p.apps)
        .any(|n| n.to_lowercase().contains(&q))
    {
        return 70;
    }
    if name.contains(&q) {
        return 65;
    }
    let desc = p.desc.to_lowercase();
    if desc
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| !w.is_empty() && w.starts_with(&q))
    {
        return 40;
    }
    if desc.contains(&q) {
        return 30;
    }
    0
}

const OTHER_NAME: u32 = 95;

fn index_score(idx: &Index, p: &Pkg, q: &str) -> u32 {
    let low = q.to_lowercase();
    let target = match p.kind {
        Kind::Formula => idx
            .formula_aliases
            .get(&low)
            .or_else(|| idx.formula_renames.get(&low)),
        Kind::Cask => idx.cask_renames.get(&low),
    };
    let known = score(p, q);
    if target.is_some_and(|t| *t == p.name) {
        known.max(OTHER_NAME)
    } else {
        known
    }
}

struct Found<'a> {
    pkg: &'a Pkg,
    tap: Option<&'a str>,
    score: u32,
}

impl Found<'_> {
    fn name(&self) -> String {
        match self.tap {
            Some(tap) => format!("{tap}/{}", self.pkg.name),
            None => self.pkg.name.clone(),
        }
    }

    fn source(&self, own_tap: Option<&str>) -> &'static str {
        match self.tap {
            Some(tap) if own_tap.is_some_and(|own| own.eq_ignore_ascii_case(tap)) => "repository",
            Some(_) => "Homebrew tap",
            None => homebrew_source(self.pkg),
        }
    }
}

fn homebrew_source(p: &Pkg) -> &'static str {
    if p.kind == Kind::Formula {
        "Homebrew tool"
    } else if p.pkg || !p.apps.is_empty() {
        "Homebrew app"
    } else if p.font {
        "Homebrew font"
    } else if !p.binaries.is_empty() {
        "Homebrew tool"
    } else {
        "Homebrew"
    }
}

const FORGES: [&str; 5] = [
    "github.com",
    "gitlab.com",
    "codeberg.org",
    "bitbucket.org",
    "git.sr.ht",
];

pub fn publisher_of(homepage: &str) -> String {
    let page = match homepage.rfind("http") {
        Some(at) if homepage.contains("://web.archive.org/") => &homepage[at..],
        _ => homepage,
    };
    let rest = page.split_once("://").map_or(page, |(_, rest)| rest);
    let mut parts = rest.split(['/', '?', '#']);
    let server = parts.next().unwrap_or("").to_lowercase();
    let server = server.rsplit('@').next().unwrap_or("");
    let host = server.split(':').next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    match parts.next().filter(|owner| !owner.is_empty()) {
        Some(owner) if FORGES.contains(&host) => format!("{host}/{owner}"),
        _ => host.to_string(),
    }
}

fn found<'a>(idx: Option<&'a Index>, taps: &'a [TapPkg], query: &Query) -> Vec<Found<'a>> {
    let indexed = idx.into_iter().flat_map(|i| {
        i.pkgs.iter().map(move |p| Found {
            pkg: p,
            tap: None,
            score: index_score(i, p, query.text),
        })
    });
    let tapped = taps.iter().map(|t| Found {
        pkg: &t.pkg,
        tap: Some(t.tap.as_str()),
        score: score(&t.pkg, query.text),
    });
    let mut hits: Vec<Found> = indexed
        .chain(tapped)
        .filter(|f| f.score > 0 && query.kinds.contains(&f.pkg.kind))
        .collect();
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| (a.pkg.kind == Kind::Formula).cmp(&(b.pkg.kind == Kind::Formula)))
            .then_with(|| a.pkg.name.cmp(&b.pkg.name))
            .then_with(|| a.tap.cmp(&b.tap))
    });
    hits
}

pub fn rank<'a>(idx: &'a Index, q: &str, kinds: &[Kind]) -> Vec<(&'a Pkg, u32)> {
    let query = Query {
        text: q,
        kinds,
        limit: usize::MAX,
    };
    found(Some(idx), &[], &query)
        .into_iter()
        .map(|f| (f.pkg, f.score))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct MasHit {
    pub id: u64,
    pub name: String,
    pub version: String,
    pub developer: String,
}

pub fn parse_mas_search(text: &str) -> Vec<MasHit> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((id, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(id) = id.parse::<u64>() else { continue };
        let rest = rest.trim();
        let (name, version) = match rest.rsplit_once('(') {
            Some((n, v)) => (
                n.trim().to_string(),
                v.trim_end_matches(')').trim().to_string(),
            ),
            None => (rest.to_string(), String::new()),
        };
        out.push(MasHit {
            id,
            name,
            version,
            developer: String::new(),
        });
    }
    out
}

pub fn parse_mas_json(text: &str) -> Vec<MasHit> {
    let field = |v: &serde_json::Value, key: &str| v[key].as_str().unwrap_or("").to_string();
    serde_json::Deserializer::from_str(text)
        .into_iter::<serde_json::Value>()
        .map_while(|v| v.ok())
        .filter_map(|v| {
            Some(MasHit {
                id: v["adamID"].as_u64()?,
                name: field(&v, "name"),
                version: field(&v, "version"),
                developer: field(&v, "developerName"),
            })
        })
        .collect()
}

fn mas_hits(sys: &dyn System, args: &[&str]) -> Vec<MasHit> {
    match sys.run_timeout("mas", args, 60) {
        Ok(o) if o.ok() => parse_mas_search(&o.stdout_str()),
        _ => vec![],
    }
}

pub fn mas_search(sys: &dyn System, q: &str) -> Vec<MasHit> {
    match sys.run_timeout("mas", &["search", "--json", q], 60) {
        Ok(o) if o.ok() => parse_mas_json(&o.stdout_str()),
        Ok(o) if o.stderr.contains("--json") => mas_hits(sys, &["search", q]),
        _ => vec![],
    }
}

fn listed_apps(ctx: &Ctx) -> Vec<MasHit> {
    let mut out: Vec<MasHit> = Vec::new();
    for (_, p) in ctx.config.all_packages() {
        for spec in &p.appstore {
            if let MasSpec::Full { name, id } = spec {
                if !out.iter().any(|h| h.id == *id) {
                    out.push(MasHit {
                        id: *id,
                        name: name.clone(),
                        version: String::new(),
                        developer: String::new(),
                    });
                }
            }
        }
    }
    out
}

struct StoreHit {
    hit: MasHit,
    installed: bool,
    score: u32,
}

fn store_score(name: &str, text: &str) -> u32 {
    let name = name.to_lowercase();
    let text = text.trim().to_lowercase();
    if name == text {
        100
    } else if name.starts_with(&text) {
        80
    } else if text.split_whitespace().all(|w| name.contains(w)) {
        65
    } else {
        0
    }
}

fn store_hits(ctx: &Ctx, text: &str, offline: bool) -> Vec<StoreHit> {
    let installed = mas_hits(ctx.sys, &["list"]);
    let searched = if offline {
        vec![]
    } else {
        mas_search(ctx.sys, text)
    };
    let mut hits: Vec<StoreHit> = Vec::new();
    let known = searched
        .into_iter()
        .chain(installed.iter().cloned())
        .chain(listed_apps(ctx));
    for hit in known {
        let score = store_score(&hit.name, text);
        if score == 0 || hits.iter().any(|h| h.hit.id == hit.id) {
            continue;
        }
        hits.push(StoreHit {
            installed: installed.iter().any(|i| i.id == hit.id),
            hit,
            score,
        });
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.score));
    if !offline {
        name_developers(ctx.sys, &mut hits);
    }
    hits
}

fn name_developers(sys: &dyn System, hits: &mut [StoreHit]) {
    let unnamed: Vec<String> = hits
        .iter()
        .filter(|h| h.hit.developer.is_empty())
        .map(|h| h.hit.id.to_string())
        .collect();
    if unnamed.is_empty() {
        return;
    }
    let mut args = vec!["info", "--json"];
    args.extend(unnamed.iter().map(String::as_str));
    let Ok(out) = sys.run_timeout("mas", &args, 60) else {
        return;
    };
    for known in parse_mas_json(&out.stdout_str()) {
        if let Some(h) = hits.iter_mut().find(|h| h.hit.id == known.id) {
            h.hit.developer = known.developer;
        }
    }
}

#[derive(Default)]
struct Installed {
    formulae: HashSet<String>,
    casks: HashSet<String>,
}

impl Installed {
    fn read(sys: &dyn System) -> Installed {
        Installed {
            formulae: brew_list(sys, "--formula"),
            casks: brew_list(sys, "--cask"),
        }
    }

    fn has(&self, kind: Kind, name: &str) -> bool {
        let name = name.to_lowercase();
        match kind {
            Kind::Formula => self.formulae.contains(&name),
            Kind::Cask => self.casks.contains(&name),
        }
    }
}

fn brew_list(sys: &dyn System, flag: &str) -> HashSet<String> {
    match sys.run("brew", &["list", flag, "--full-name"]) {
        Ok(o) if o.ok() => o
            .stdout_str()
            .lines()
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => HashSet::new(),
    }
}

fn state_of(layers: &[String], installed: bool) -> String {
    let mut parts = Vec::new();
    if !layers.is_empty() {
        parts.push(format!("repo ({})", layers.join(", ")));
    }
    if installed {
        parts.push("installed".into());
    }
    parts.join(", ")
}

fn command_note(p: &Pkg, text: &str) -> Option<String> {
    let low = text.to_lowercase();
    let shown = p
        .execs
        .iter()
        .find(|e| e.to_lowercase() == low)
        .or_else(|| p.execs.iter().find(|e| e.to_lowercase().contains(&low)))
        .or(p.execs.first())?;
    Some(if p.execs.len() > 1 {
        format!("{shown} +{}", p.execs.len() - 1)
    } else {
        shown.clone()
    })
}

fn notes_of(p: &Pkg, text: &str) -> String {
    let mut n: Vec<String> = Vec::new();
    if p.disabled {
        n.push("disabled".into());
    } else if p.deprecated {
        n.push("deprecated".into());
    }
    if let Some(app) = p.apps.first() {
        n.push(app.clone());
    }
    n.extend(command_note(p, text));
    if p.pkg {
        n.push("pkg, needs sudo".into());
    }
    if p.kind == Kind::Cask && !p.auto_updates {
        n.push("no auto-updates".into());
    }
    n.join("; ")
}

#[derive(Clone, Debug)]
pub struct SearchOptions {
    pub kinds: Vec<Kind>,
    pub with_mas: bool,
    pub offline: bool,
    pub limit: usize,
}

pub const USUAL_LIMIT: usize = 15;

impl SearchOptions {
    fn again(&self, text: &str, limit: usize, wide: bool) -> String {
        let mut words = vec!["heimr search".to_string(), crate::output::shell_quote(text)];
        if let [one] = self.kinds.as_slice() {
            words.push(format!("--{}", one.package().name()));
        } else if self.offline {
            words.push("--offline".into());
        }
        if limit != USUAL_LIMIT {
            words.push(format!("--limit {limit}"));
        }
        if wide {
            words.push("--wide".into());
        }
        words.join(" ")
    }
}

const HEADERS: [&str; 7] = [
    "source",
    "name",
    "version",
    "publisher",
    "description",
    "state",
    "notes",
];
const STALE_DAYS: u64 = 14;

pub fn search(ctx: &Ctx, text: &str, options: SearchOptions) -> Result<i32> {
    let text = text.trim();
    if text.is_empty() {
        return Err(crate::ui::wrong_use(
            "heimr search needs a word to look for",
        ));
    }
    let idx = load_index(ctx.sys)?;
    let taps = crate::taps::tap_packages(ctx);
    let query = Query {
        text,
        kinds: &options.kinds,
        limit: options.limit,
    };
    let hits = found(idx.as_ref(), &taps, &query);
    let mut more = hits.len().saturating_sub(query.limit);
    let installed = Installed::read(ctx.sys);
    let mut rows: Vec<Row> = hits
        .iter()
        .take(query.limit)
        .map(|f| {
            let url = page_url(f.tap, f.pkg.kind, &f.pkg.name);
            (package_row(ctx, f, &query, &installed), url)
        })
        .collect();
    if idx.is_none() {
        let mut found = brew_search_rows(ctx, &query)?;
        let room = query.limit.saturating_sub(rows.len());
        more += found.len().saturating_sub(room);
        found.truncate(room);
        rows.extend(found);
    }
    if options.with_mas {
        rows.extend(store_rows(ctx, &query, options.offline));
    }
    let shown = rows.len();
    let shortened = show_rows(rows);
    let notes = idx.as_ref().map(|i| index_notes_for(i, text));
    more_notes(
        &notes.unwrap_or_default(),
        more,
        &options.again(text, options.limit + more, false),
    );
    if shortened {
        ui::hint(
            &options.again(text, options.limit, true),
            "shows every column in full",
        );
    }
    found_line(text, shown, more);
    Ok(0)
}

type Row = (Vec<String>, Option<String>);

fn show_rows(rows: Vec<Row>) -> bool {
    if rows.is_empty() {
        return false;
    }
    let mut t = ui::Table::new(&HEADERS)
        .fit_from(6, 13)
        .fit_from(4, 11)
        .fit_from(2, 8)
        .fit_from(3, 22)
        .link(1);
    for (cells, url) in rows {
        t.linked_row(cells, url);
    }
    ui::table(&t)
}

fn more_notes(notes: &[String], more: usize, again: &str) {
    if !notes.is_empty() || more > 0 {
        ui::blank();
    }
    for n in notes {
        ui::note(n);
    }
    if more > 0 {
        ui::hint(again, &format!("shows the {more} more Homebrew matches"));
    }
}

fn found_line(text: &str, shown: usize, more: usize) {
    if shown == 0 {
        ui::done(Mark::Skip, &format!("No match for {text:?}."));
        return;
    }
    let rest = if more > 0 {
        format!(", {more} more in Homebrew")
    } else {
        String::new()
    };
    ui::done(
        Mark::Ok,
        &format!(
            "{} for {text:?}{rest}.",
            crate::output::n(shown, "match", "matches")
        ),
    );
}

struct Query<'a> {
    text: &'a str,
    kinds: &'a [Kind],
    limit: usize,
}

fn package_row(ctx: &Ctx, f: &Found, query: &Query, installed: &Installed) -> Vec<String> {
    let name = f.name();
    let kind = f.pkg.kind;
    let layers = ctx.config.layers_with_package(kind.package(), &name);
    let own_tap = ctx.tap.as_ref().map(|(tap, _)| tap.as_str());
    vec![
        f.source(own_tap).into(),
        name.clone(),
        f.pkg.version.clone(),
        publisher_of(&f.pkg.homepage),
        f.pkg.desc.clone(),
        state_of(&layers, installed.has(kind, &name)),
        notes_of(f.pkg, query.text),
    ]
}

pub fn page_url(tap: Option<&str>, kind: Kind, name: &str) -> Option<String> {
    tap.is_none()
        .then(|| format!("https://formulae.brew.sh/{}/{name}", kind.package().name()))
}

pub fn store_url(id: u64) -> String {
    format!("https://apps.apple.com/app/id{id}")
}

fn brew_search_rows(ctx: &Ctx, query: &Query) -> Result<Vec<Row>> {
    ui::note("no Homebrew index under ~/Library/Caches/Homebrew/api/internal, using brew search; brew update fetches it");
    let (flag, source) = match query.kinds {
        [Kind::Formula] => (Some("--formula"), "Homebrew tool"),
        [Kind::Cask] => (Some("--cask"), "Homebrew"),
        _ => (None, "Homebrew"),
    };
    let args: Vec<&str> = ["search"]
        .into_iter()
        .chain(flag)
        .chain([query.text])
        .collect();
    let out = ctx.sys.run("brew", &args)?;
    if !out.ok() && !out.stderr.contains("No formulae or casks found") {
        bail!(
            "brew search failed: {}",
            crate::commands::brew_failure(&format!("{}\n{}", out.stdout_str(), out.stderr))
        );
    }
    Ok(out
        .stdout_str()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with("==>"))
        .map(|l| {
            let cells = vec![
                source.into(),
                l.trim().into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ];
            (cells, None)
        })
        .collect())
}

fn store_rows(ctx: &Ctx, query: &Query, offline: bool) -> Vec<Row> {
    store_hits(ctx, query.text, offline)
        .into_iter()
        .take(query.limit)
        .map(|h| {
            let layers = ctx
                .config
                .layers_with_package(PackageKind::Mas, &h.hit.id.to_string());
            let url = Some(store_url(h.hit.id));
            let cells = vec![
                "Apple App Store".into(),
                h.hit.name,
                h.hit.version,
                h.hit.developer,
                String::new(),
                state_of(&layers, h.installed),
                format!("id {}", h.hit.id),
            ];
            (cells, url)
        })
        .collect()
}

fn index_age_days(idx: &Index) -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(now.saturating_sub(idx.generated_at?) / 86_400)
}

fn index_notes_for(idx: &Index, text: &str) -> Vec<String> {
    let low = text.to_lowercase();
    let mut notes = Vec::new();
    if let Some(to) = idx.cask_renames.get(&low) {
        notes.push(format!("the cask {text:?} was renamed to {to}"));
    }
    if let Some(to) = idx.formula_renames.get(&low) {
        notes.push(format!("the formula {text:?} was renamed to {to}"));
    }
    if let Some(to) = idx.formula_aliases.get(&low) {
        notes.push(format!("{text:?} is another name for the formula {to}"));
    }
    if let Some(days) = index_age_days(idx).filter(|d| *d >= STALE_DAYS) {
        notes.push(format!(
            "Homebrew's index is {days} days old; brew update fetches the current one"
        ));
    }
    notes
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AddOptions<'a> {
    pub kind: Option<&'a str>,
    pub mas_id: Option<u64>,
    pub appdir: Option<&'a str>,
}

impl<'a> AddOptions<'a> {
    pub fn kind(self, kind: Option<&'a str>) -> Self {
        AddOptions { kind, ..self }
    }

    pub fn mas_id(self, mas_id: Option<u64>) -> Self {
        AddOptions { mas_id, ..self }
    }

    pub fn appdir(self, appdir: Option<&'a str>) -> Self {
        AddOptions { appdir, ..self }
    }
}

const TYPE_CHOICES: &str =
    "--type must be formula, cask, tap, vscode, cargo, go, npm or uv (App Store apps take --mas <id>)";

pub fn add(ctx: &Ctx, state: &mut State, name: &str, options: AddOptions, to: &str) -> Result<i32> {
    let AddOptions {
        kind,
        mas_id,
        appdir,
    } = options;
    let kind = kind
        .map(|k| PackageKind::parse(k).ok_or_else(|| crate::ui::wrong_use(TYPE_CHOICES)))
        .transpose()?;
    let layer = ctx.layer_from(to)?;
    let typed = name;
    let kind = kind.or_else(|| default_tap_kind(name));
    let spelled = homebrew_name(name, kind, mas_id);
    let name = spelled.as_str();
    let as_typed = |e: anyhow::Error| respelled(e, &spelled, typed);
    let own = own_cask_for(ctx, typed, name, kind);
    let (name, kind) = match &own {
        Some(full) => (full.as_str(), Some(PackageKind::Cask)),
        None => (name, kind),
    };
    let index = if mas_id.is_none() && own.is_none() {
        load_index(ctx.sys)?
    } else {
        None
    };
    let aliased = formula_alias(index.as_ref(), name, kind)?;
    let (name, kind) = match &aliased {
        Some(t) => {
            ui::note(&format!(
                "{name} is another name for the formula {t}; the repo lists {t}"
            ));
            (t.as_str(), Some(PackageKind::Formula))
        }
        None => (name, kind),
    };
    let (kind, value, label) = match mas_id {
        Some(id) => store_package(name, id),
        None => {
            let kind = kind.or_else(|| tap_kind(ctx, name));
            let kind = package_kind(index.as_ref(), name, kind).map_err(as_typed)?;
            without_version(kind, name)?;
            if own.is_none() {
                check_package(index.as_ref(), name, kind).map_err(as_typed)?;
                note_own_versions(ctx, name, kind);
                note_renamed_cask(index.as_ref(), name, kind);
            }
            let (value, label) = package_value(ctx, name, kind, appdir)?;
            (kind, value, label)
        }
    };
    let addition = Addition {
        kind,
        value,
        label,
        name,
        mas_id,
        own_tap: own.is_some(),
        appdir,
        service: runs_service(index.as_ref(), kind, name),
    };
    add_to_layer(ctx, state, &layer, &addition)
}

fn runs_service(index: Option<&Index>, kind: PackageKind, name: &str) -> bool {
    let formula = index.and_then(|i| i.get(Kind::Formula, name));
    kind == PackageKind::Formula && formula.is_some_and(|p| p.service)
}

fn homebrew_name(name: &str, kind: Option<PackageKind>, mas_id: Option<u64>) -> String {
    let brew = matches!(
        kind,
        None | Some(PackageKind::Formula | PackageKind::Cask | PackageKind::Tap)
    );
    if brew && mas_id.is_none() {
        crate::config::plain_name(&name.to_lowercase())
    } else {
        name.to_string()
    }
}

fn default_tap_kind(name: &str) -> Option<PackageKind> {
    let (tap, _) = name.rsplit_once('/')?;
    match tap.to_lowercase().as_str() {
        "homebrew/core" => Some(PackageKind::Formula),
        "homebrew/cask" => Some(PackageKind::Cask),
        _ => None,
    }
}

fn note_own_versions(ctx: &Ctx, name: &str, kind: PackageKind) {
    if kind != PackageKind::Cask {
        return;
    }
    let base = |n: &str| {
        let last = n.rsplit('/').next().unwrap_or(n);
        last.split('@').next().unwrap_or(last).to_string()
    };
    for own in crate::taps::own_casks(ctx) {
        if base(&own.pkg.name) == base(name) {
            let full = own.full_name();
            ui::note(&format!(
                "{name} comes from Homebrew; the repo has its own cask {full}, and `heimr add {full}` lists that one"
            ));
        }
    }
}

fn respelled(e: anyhow::Error, spelled: &str, typed: &str) -> anyhow::Error {
    if spelled == typed {
        return e;
    }
    let text = e.to_string().replace(spelled, typed);
    if e.downcast_ref::<ui::WrongUse>().is_some() {
        ui::wrong_use(text)
    } else {
        anyhow::anyhow!(text)
    }
}

fn without_version(kind: PackageKind, name: &str) -> Result<()> {
    match crate::commands::tool_version(kind, name) {
        Some(bare) => Err(crate::ui::wrong_use(format!(
            "heimr lists {kind} tools without a version, because it compares names and {name} would never count as installed; write heimr add {bare} --type {kind}"
        ))),
        None => Ok(()),
    }
}

fn note_renamed_cask(index: Option<&Index>, name: &str, kind: PackageKind) {
    if kind != PackageKind::Formula {
        return;
    }
    if let Some(now) = index.and_then(|i| i.cask_renames.get(name)) {
        ui::note(&format!(
            "{name} is the formula; the cask that used to be called {name} is now {now}, and `heimr add {now}` lists that one"
        ));
    }
}

fn tap_of(add: &Addition) -> Option<String> {
    let brew = matches!(add.kind, PackageKind::Formula | PackageKind::Cask);
    let parts: Vec<&str> = add.name.split('/').collect();
    (brew && !add.own_tap && parts.len() == 3).then(|| format!("{}/{}", parts[0], parts[1]))
}

fn tap_value(ctx: &Ctx, tap: &str) -> Result<Value> {
    crate::taps::listed_value(ctx, tap)
        .map_err(|why| anyhow::anyhow!("{why}; nothing was added, because another Mac would look for the tap somewhere else without its address"))
}

fn list_tap(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<()> {
    let Some(tap) = tap_of(add) else {
        return Ok(());
    };
    let listed = ctx.config.all_packages().into_iter().any(|(_, p)| {
        p.taps
            .iter()
            .any(|t| crate::config::tap_name(t).eq_ignore_ascii_case(&tap))
    });
    if listed {
        return Ok(());
    }
    let value = tap_value(ctx, &tap)?;
    if add_package(doc, layer, PackageKind::Tap, value)? {
        ui::note(&format!(
            "also listed the tap {tap} in {}, so every Mac receives {} from the same place",
            layer.label(),
            add.name
        ));
    }
    Ok(())
}

fn own_cask_for(ctx: &Ctx, typed: &str, name: &str, kind: Option<PackageKind>) -> Option<String> {
    if default_tap_kind(typed).is_some() {
        return None;
    }
    own_cask(ctx, name, kind)
}

fn own_cask(ctx: &Ctx, name: &str, kind: Option<PackageKind>) -> Option<String> {
    ctx.tap
        .as_ref()
        .filter(|_| kind.is_none() || kind == Some(PackageKind::Cask))
        .and_then(|(tap, _)| {
            let bare = match name.rsplit_once('/') {
                Some((from, bare)) if from.eq_ignore_ascii_case(tap) => bare,
                Some(_) => return None,
                None => name,
            };
            crate::casks::own_casks(ctx)
                .ok()?
                .into_iter()
                .find(|(token, _)| token.eq_ignore_ascii_case(bare))
                .map(|(token, _)| format!("{tap}/{token}"))
        })
}

fn tap_kind(ctx: &Ctx, name: &str) -> Option<PackageKind> {
    name.contains('/')
        .then(|| crate::taps::kind_of(ctx, name))
        .flatten()
        .map(Kind::package)
}

fn formula_alias(
    index: Option<&Index>,
    name: &str,
    kind: Option<PackageKind>,
) -> Result<Option<String>> {
    let aliased = match (index, kind) {
        (Some(i), None | Some(PackageKind::Formula)) if !i.has(Kind::Formula, name) => {
            i.formula_aliases.get(name).cloned()
        }
        _ => None,
    };
    if let (Some(i), Some(t), None) = (index, &aliased, kind) {
        if i.has(Kind::Cask, name) {
            return Err(ui::wrong_use(format!("{name} is a cask and another name for the formula {t}; pass --type cask or --type formula")));
        }
    }
    Ok(aliased)
}

fn store_package(name: &str, id: u64) -> (PackageKind, Value, String) {
    let mut t = InlineTable::new();
    t.insert("name", Value::from(name));
    t.insert("id", Value::from(id as i64));
    (
        PackageKind::Mas,
        Value::InlineTable(t),
        format!("App Store {name} ({id})"),
    )
}

fn package_kind(
    index: Option<&Index>,
    name: &str,
    kind: Option<PackageKind>,
) -> Result<PackageKind> {
    match kind {
        Some(PackageKind::Mas) => Err(ui::wrong_use(TYPE_CHOICES)),
        Some(k) => Ok(k),
        None => match index {
            Some(idx) => match (idx.has(Kind::Formula, name), idx.has(Kind::Cask, name)) {
                (true, true) => Err(ui::wrong_use(format!(
                    "{name} is both a formula and a cask; pass --type formula or --type cask"
                ))),
                (true, false) => Ok(PackageKind::Formula),
                (false, true) => Ok(PackageKind::Cask),
                (false, false) => Err(not_in_index(idx, name)),
            },
            None => Err(ui::wrong_use(format!("no Homebrew index on this Mac, so heimr cannot determine whether {name} is a formula or a cask; `brew update` fetches the index, or pass --type"))),
        },
    }
}

fn not_in_index(idx: &Index, name: &str) -> anyhow::Error {
    if let Some(t) = idx.cask_renames.get(name) {
        return anyhow::anyhow!("no package {name:?}; the cask was renamed to {t}");
    }
    if let Some(t) = idx.formula_renames.get(name) {
        return anyhow::anyhow!("no package {name:?}; the formula was renamed to {t}");
    }
    if name.contains('/') {
        return ui::wrong_use(format!(
            "{name} is not in the index (a tap package?); pass --type formula or --type cask"
        ));
    }
    anyhow::anyhow!("no formula or cask named {name:?}; try `heimr search {name}` or pass --type")
}

fn check_package(index: Option<&Index>, name: &str, kind: PackageKind) -> Result<()> {
    if matches!(
        kind,
        PackageKind::Formula | PackageKind::Cask | PackageKind::Tap
    ) && !crate::areas::packages::safe_token(name)
    {
        bail!("{name:?} is not a Homebrew name (letters, digits and @ . _ + / - only)");
    }
    if !matches!(kind, PackageKind::Formula | PackageKind::Cask) {
        return Ok(());
    }
    let k = if kind == PackageKind::Cask {
        Kind::Cask
    } else {
        Kind::Formula
    };
    if let Some(i) = index {
        if i.get(k, name).is_none() && !name.contains('/') {
            bail!("no {kind} named {name:?} in Homebrew's index; `heimr search {name}` finds the right name, and a tap package is written as user/tap/name");
        }
    }
    match index.and_then(|i| i.get(k, name)) {
        Some(p) => index_notes(p, name, k),
        None => Ok(()),
    }
}

pub fn within_a_year(date: &str, today: &str) -> bool {
    let next = today.split_once('-').and_then(|(year, rest)| {
        let year: i32 = year.parse().ok()?;
        Some(format!("{:04}-{rest}", year + 1))
    });
    next.is_none_or(|n| date <= n.as_str())
}

fn index_notes(p: &Pkg, name: &str, k: Kind) -> Result<()> {
    if p.disabled {
        bail!("{name} is disabled in Homebrew");
    }
    if p.deprecated {
        ui::warn(&format!("{name} is deprecated in Homebrew"));
    }
    if let Some(date) = p
        .disabled_on
        .as_ref()
        .filter(|d| within_a_year(d, &today()))
    {
        ui::warn(&format!("Homebrew will disable {name} on {date}"));
    }
    if p.pkg {
        ui::note(&format!("{name} installs a pkg and will ask for sudo"));
    }
    if k == Kind::Cask && !p.auto_updates {
        ui::note(&format!(
            "{name} does not update itself; adopting an existing copy needs the exact version"
        ));
    }
    Ok(())
}

fn package_value(
    ctx: &Ctx,
    name: &str,
    kind: PackageKind,
    appdir: Option<&str>,
) -> Result<(Value, String)> {
    if appdir.is_some() && kind != PackageKind::Cask {
        return Err(crate::ui::wrong_use(format!(
            "--appdir is the folder in which the app of a cask is installed, and {name} is a {kind}"
        )));
    }
    let value = match (kind, appdir) {
        (PackageKind::Cask, Some(dir)) => {
            let mut t = InlineTable::new();
            t.insert("name", Value::from(name));
            t.insert("appdir", Value::from(dir));
            Value::InlineTable(t)
        }
        (PackageKind::Tap, _) => tap_value(ctx, name)?,
        _ => Value::from(name),
    };
    let label = match appdir {
        Some(d) if kind == PackageKind::Cask => format!("{} (appdir {d})", cask_label(name)),
        _ if kind == PackageKind::Cask => cask_label(name),
        _ => format!("{kind} {name}"),
    };
    Ok((value, label))
}

struct Addition<'a> {
    kind: PackageKind,
    value: Value,
    label: String,
    name: &'a str,
    mas_id: Option<u64>,
    own_tap: bool,
    appdir: Option<&'a str>,
    service: bool,
}

impl Addition<'_> {
    fn listed_name(&self) -> String {
        match self.mas_id {
            Some(id) => id.to_string(),
            None => tomlutil::value_name(&self.value),
        }
    }

    fn key(&self) -> String {
        match self.kind {
            PackageKind::Mas => {
                EntryId::Package(PackageKind::Mas, self.mas_id.unwrap_or(0).to_string())
            }
            k => EntryId::Package(k, tomlutil::value_name(&self.value)),
        }
        .key()
    }

    fn first_state(&self, ctx: &Ctx) -> String {
        crate::areas::packages::first_state(ctx, self.kind, &self.listed_name())
    }
}

fn add_to_layer(
    ctx: &Ctx,
    state: &mut State,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<i32> {
    let listed_name = add.listed_name();
    let existing = ctx.config.layers_with_package(add.kind, &listed_name);
    let covering: Vec<String> = existing
        .iter()
        .filter(|l| ctx.config.covers(l, layer))
        .cloned()
        .collect();
    let mut doc = ctx.load_doc()?;
    let unexcluded = drop_exclusion(&mut doc, layer, add, &listed_name);
    let covered = match layer {
        tomlutil::Layer::Machine(m) => machine_gets(ctx, &doc, m, add.kind, &listed_name)?,
        _ => covering.iter().any(|l| {
            l != crate::base::LABEL || !excludes(&doc, &tomlutil::Layer::Shared, add, &listed_name)
        }),
    };
    let moved = covered && names_other_folder(ctx, &doc, layer, add)?;
    if covered && !unexcluded && !moved {
        left_out_here(ctx, &doc, layer, add)?;
        ui::done(
            Mark::Skip,
            &format!(
                "{} is already in the repo for {} ({}).",
                add.label,
                layer.label(),
                covering.join(", ")
            ),
        );
        return Ok(0);
    }
    if !existing.is_empty() && !covered {
        ui::note(&format!(
            "{} is also listed in {}",
            add.label,
            existing.join(", ")
        ));
    }
    if moved {
        place_package(&mut doc, layer, add.kind, (&listed_name, add.value.clone()))?;
    } else if !covered && !add_package(&mut doc, layer, add.kind, add.value.clone())? {
        ui::done(
            Mark::Skip,
            &format!("{} is already listed in {}.", add.label, layer.label()),
        );
        return Ok(0);
    }
    list_tap(ctx, &mut doc, layer, add)?;
    ctx.save_doc(&doc)?;
    if moved && !unexcluded {
        moved_notes(ctx, &doc, layer, add)?;
    } else if !left_out_here(ctx, &doc, layer, add)? {
        remember_added(ctx, state, layer, add)?;
    }
    let from = covered.then(|| covering.join(", "));
    let folder = add.appdir.filter(|_| moved);
    ui::done(Mark::Ok, &added_text(layer, add, from, folder));
    Ok(0)
}

fn added_text(
    layer: &tomlutil::Layer,
    add: &Addition,
    from: Option<String>,
    folder: Option<&str>,
) -> String {
    let to = layer.label();
    match (folder, from) {
        (Some(dir), _) => format!(
            "{} now has {dir} as its install folder for {to} in {CONFIG_FILE}.",
            cask_label(add.name)
        ),
        (None, Some(from)) => format!("{} reaches {to} again from {from}.", add.label),
        (None, None) => format!("Added {} to {to} in {CONFIG_FILE}.", add.label),
    }
}

fn folder_for(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    name: &str,
) -> Result<Option<String>> {
    if let tomlutil::Layer::Machine(m) = layer {
        let casks = desired_of(ctx, doc, m)?.casks;
        return Ok(casks
            .into_iter()
            .find(|c| crate::config::same_listed(PackageKind::Cask, &c.name, name))
            .and_then(|c| c.appdir));
    }
    Ok([layer, &tomlutil::Layer::Shared, &tomlutil::Layer::Base]
        .into_iter()
        .find_map(|l| listed_folder(ctx, doc, l, name)))
}

fn names_other_folder(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<bool> {
    let Some(dir) = add.appdir else {
        return Ok(false);
    };
    let now = folder_for(ctx, doc, layer, add.name)?;
    Ok(!same_folder(&ctx.home, now.as_deref(), Some(dir)))
}

fn moved_notes(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<()> {
    if ctx.rank(layer).is_none() || left_out_here(ctx, doc, layer, add)? {
        return Ok(());
    }
    let here = tomlutil::Layer::Machine(ctx.machine.clone());
    if names_other_folder(ctx, doc, &here, add)? {
        let dir = folder_for(ctx, doc, &here, add.name)?.unwrap_or_default();
        ui::note(&format!(
            "this Mac still uses the folder {dir} for it, which another layer sets"
        ));
    } else if add.first_state(ctx) == Val::Present.canon() {
        ui::note(
            "Homebrew has installed it on this Mac already, and that copy remains where it is",
        );
    } else {
        added_notes(ctx, layer, add);
    }
    Ok(())
}

fn remember_added(
    ctx: &Ctx,
    state: &mut State,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<()> {
    let first = ctx.rank(layer).map(|_| add.first_state(ctx));
    let installed = first.as_ref() == Some(&Val::Present.canon());
    if let Some(first) = first {
        state.set(&add.key(), first);
        state.save(ctx.sys)?;
    }
    added_notes(ctx, layer, add);
    if add.kind == PackageKind::Formula && installed {
        crate::areas::packages::keep_formulae(ctx, &[add.listed_name()]);
    }
    Ok(())
}

fn left_out_here(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
) -> Result<bool> {
    let name = add.listed_name();
    if ctx.rank(layer).is_none() || machine_gets(ctx, doc, &ctx.machine, add.kind, &name)? {
        return Ok(false);
    }
    if let Some(rest) = name.strip_prefix('-') {
        ui::note(&format!(
            "{} leaves {rest} out, so heimr apply installs nothing",
            layer.label()
        ));
        return Ok(true);
    }
    let excluder = ctx
        .own_chain()
        .into_iter()
        .rev()
        .find(|l| excludes(doc, l, add, &name));
    if let Some(l) = excluder {
        ui::note(&format!(
            "{} excludes it, so this Mac does not receive it",
            l.label()
        ));
        let kind = match add.mas_id {
            Some(id) => format!("--mas {id}"),
            None => format!("--type {}", add.kind),
        };
        ui::hint(
            &format!(
                "heimr add {} {kind} --to {}",
                crate::output::shell_quote(add.name),
                crate::output::shell_quote(&l.label())
            ),
            "restores it for this Mac",
        );
    }
    Ok(true)
}

fn excludes(
    doc: &toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
    name: &str,
) -> bool {
    tomlutil::layer_table_ref(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["packages"]))
        .and_then(|p| p.get(add.kind.list_key()))
        .and_then(toml_edit::Item::as_array)
        .is_some_and(|a| {
            a.iter()
                .any(|v| crate::areas::packages::exclusion_matches(add.kind, v, name, add.name))
        })
}

fn drop_exclusion(
    doc: &mut toml_edit::DocumentMut,
    layer: &tomlutil::Layer,
    add: &Addition,
    listed_name: &str,
) -> bool {
    let taken = tomlutil::layer_table_mut(doc, layer, false)
        .map(|t| crate::areas::packages::take_exclusions(t, add.kind, listed_name, add.name))
        .unwrap_or_default();
    if !taken.is_empty() {
        ui::note(&format!(
            "removed the exclusion {} from {}",
            taken.join(", "),
            layer.label()
        ));
    }
    !taken.is_empty()
}

fn added_notes(ctx: &Ctx, layer: &tomlutil::Layer, add: &Addition) {
    if add.own_tap {
        let derived = ctx
            .config
            .root
            .tap
            .as_ref()
            .map(|t| t.url.is_none())
            .unwrap_or(false);
        if derived {
            ui::note("it comes from this repository's own tap; the generated Brewfile marks that tap trusted");
        } else {
            ui::note("it comes from this repository's own tap; [tap] names its own url, so the Brewfile does not mark it trusted and Homebrew asks once");
        }
    }
    let off = crate::commands::switched_off(ctx, crate::areas::AreaKind::Packages);
    if let Some(off) = off.filter(|_| ctx.rank(layer).is_some()) {
        ui::note(&off);
    } else if ctx.rank(layer).is_some() {
        if add.service && ctx.is_managed(crate::areas::AreaKind::Services) {
            ui::note(&format!(
                "it comes with a service; heimr services add {} makes it start at login",
                add.name
            ));
        }
        ui::blank();
        ui::hints(&[
            (
                "heimr plan packages".to_string(),
                "shows what apply would install".to_string(),
            ),
            (
                "heimr apply packages".to_string(),
                "installs it".to_string(),
            ),
        ]);
    } else {
        ui::note(&format!(
            "this Mac does not use {}; the Macs that use it install it",
            layer.label()
        ));
    }
}

fn desired_of(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    machine: &str,
) -> Result<crate::config::Desired> {
    let mut shown = doc.clone();
    tomlutil::keep_layer_headers(&mut shown);
    ctx.config.beside(&shown.to_string())?.desired_for(machine)
}

pub(crate) fn machine_gets(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    machine: &str,
    kind: PackageKind,
    name: &str,
) -> Result<bool> {
    Ok(desired_has(&desired_of(ctx, doc, machine)?, kind, name))
}

pub(crate) fn desired_has(d: &crate::config::Desired, kind: PackageKind, name: &str) -> bool {
    let same = |x: &str| crate::config::same_listed(kind, x, name);
    match kind {
        PackageKind::Formula => d.formulae.iter().any(|x| same(x)),
        PackageKind::Cask => d.casks.iter().any(|c| same(&c.name)),
        PackageKind::Tap => d.taps.iter().any(|t| same(&t.name)),
        PackageKind::Mas => d
            .appstore
            .iter()
            .any(|m| m.id.to_string() == name || m.name == name),
        PackageKind::Vscode => d.vscode.iter().any(|x| same(x)),
        PackageKind::Cargo => d.cargo.iter().any(|x| same(x)),
        PackageKind::Go => d.go.iter().any(|x| same(x)),
        PackageKind::Npm => d.npm.iter().any(|x| same(x)),
        PackageKind::Uv => d.uv.iter().any(|x| same(x)),
    }
}
