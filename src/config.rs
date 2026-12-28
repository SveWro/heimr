use crate::areas::packages::PackageKind;
use crate::areas::AreaKind;
use crate::model::EntryId;
use crate::system::System;
use crate::tomlutil::Layer;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum TapSpec {
    Name(String),
    Full {
        name: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        trusted: bool,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum CaskSpec {
    Name(String),
    Full {
        name: String,
        #[serde(default)]
        appdir: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MasSpec {
    Full { name: String, id: u64 },
    Remove(String),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawPackages {
    #[serde(default)]
    pub taps: Vec<TapSpec>,
    #[serde(default)]
    pub formulae: Vec<String>,
    #[serde(default)]
    pub casks: Vec<CaskSpec>,
    #[serde(default)]
    pub appstore: Vec<MasSpec>,
    #[serde(default)]
    pub vscode: Vec<String>,
    #[serde(default)]
    pub cargo: Vec<String>,
    #[serde(default)]
    pub go: Vec<String>,
    #[serde(default)]
    pub npm: Vec<String>,
    #[serde(default)]
    pub uv: Vec<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawDock {
    #[serde(default)]
    pub left: Option<Vec<String>>,
    #[serde(default)]
    pub right: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawFiles {
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub early: Vec<String>,
    #[serde(default)]
    pub mode: BTreeMap<String, String>,
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub not_secret: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawApp {
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub launch: Option<bool>,
    #[serde(default)]
    pub values: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawMenubar {
    #[serde(default)]
    pub hide_extras: Vec<String>,
    #[serde(default)]
    pub show_extras: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawServices {
    #[serde(default)]
    pub brew: Vec<String>,
    #[serde(default)]
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Wallpaper {
    pub source: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawTerminal {
    pub plist: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawSudo {
    #[serde(default)]
    pub touch_id: bool,
}

pub type DefaultsMap = BTreeMap<String, BTreeMap<String, toml::Value>>;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawLayer {
    #[serde(default)]
    pub packages: Option<RawPackages>,
    #[serde(default)]
    pub defaults: DefaultsMap,
    #[serde(default)]
    pub defaults_host: DefaultsMap,
    #[serde(default)]
    pub defaults_reset: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub defaults_host_reset: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub defaults_whole: BTreeMap<String, String>,
    #[serde(default)]
    pub apps: BTreeMap<String, RawApp>,
    #[serde(default)]
    pub appearance: BTreeMap<String, toml::Value>,
    #[serde(default)]
    pub headless: BTreeMap<String, toml::Value>,
    #[serde(default)]
    pub system: BTreeMap<String, toml::Value>,
    #[serde(default)]
    pub menubar: Option<RawMenubar>,
    #[serde(default)]
    pub services: Option<RawServices>,
    #[serde(default)]
    pub default_apps: BTreeMap<String, String>,
    #[serde(default)]
    pub dock: Option<RawDock>,
    #[serde(default)]
    pub wallpaper: Option<Wallpaper>,
    #[serde(default)]
    pub terminal: Option<RawTerminal>,
    #[serde(default)]
    pub sudo: Option<RawSudo>,
    #[serde(default)]
    pub files: Option<RawFiles>,
    #[serde(default)]
    pub manage: BTreeMap<String, bool>,
    #[serde(skip)]
    pub dotted: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawMachine {
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub ssh: Option<String>,
    #[serde(default)]
    pub control: bool,
    #[serde(flatten)]
    pub layer: RawLayer,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawProfile {
    #[serde(default)]
    pub ssh: Option<String>,
    #[serde(flatten)]
    pub layer: RawLayer,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Automation {
    #[serde(default)]
    pub auto_apply: Vec<String>,
    #[serde(default)]
    pub notify: BTreeMap<String, String>,
    #[serde(default)]
    pub require_signed: bool,
    #[serde(default)]
    pub interval: Option<u64>,
    #[serde(default)]
    pub remote: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub noise: Vec<String>,
    #[serde(default)]
    pub wallpaper_dir: Option<String>,
    #[serde(default)]
    pub wallpaper_max_repo_size: Option<u64>,
    #[serde(default)]
    pub catalog: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub advice: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawTap {
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawRoot {
    #[serde(flatten)]
    pub shared: RawLayer,
    #[serde(default)]
    pub tap: Option<RawTap>,
    #[serde(default)]
    pub machine: BTreeMap<String, RawMachine>,
    #[serde(default)]
    pub profile: BTreeMap<String, RawProfile>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub automation: Automation,
    #[serde(default)]
    pub capture: BTreeMap<String, String>,
    #[serde(default)]
    pub heimr: HeimrSection,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HeimrSection {
    #[serde(default)]
    pub requires: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tap {
    pub name: String,
    pub url: Option<String>,
    pub trusted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cask {
    pub name: String,
    pub appdir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mas {
    pub name: String,
    pub id: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dock {
    pub left: Option<Vec<String>>,
    pub right: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct App {
    pub name: String,
    pub domain: String,
    pub process: String,
    pub launch: bool,
    pub values: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Desired {
    pub taps: Vec<Tap>,
    pub formulae: Vec<String>,
    pub casks: Vec<Cask>,
    pub appstore: Vec<Mas>,
    pub vscode: Vec<String>,
    pub cargo: Vec<String>,
    pub go: Vec<String>,
    pub npm: Vec<String>,
    pub uv: Vec<String>,
    pub ignore: Vec<String>,
    pub defaults: BTreeMap<(String, bool), BTreeMap<String, toml::Value>>,
    pub shadowed: BTreeMap<(String, bool, String), toml::Value>,
    pub defaults_reset: BTreeMap<String, Vec<String>>,
    pub defaults_host_reset: BTreeMap<String, Vec<String>>,
    pub defaults_whole: BTreeMap<String, String>,
    pub apps: BTreeMap<String, App>,
    pub appearance: BTreeMap<String, toml::Value>,
    pub headless: BTreeMap<String, toml::Value>,
    pub system: BTreeMap<String, toml::Value>,
    pub hide_extras: Vec<String>,
    pub show_extras: Vec<String>,
    pub services_brew: Vec<String>,
    pub services_agents: Vec<String>,
    pub default_apps: BTreeMap<String, String>,
    pub dock: Option<Dock>,
    pub wallpaper: Option<Wallpaper>,
    pub terminal_plist: Option<String>,
    pub terminal_keys: Vec<String>,
    pub sudo_touch_id: bool,
    pub files_dir: String,
    pub files_early: Vec<String>,
    pub files_mode: BTreeMap<String, String>,
    pub files_secrets: Vec<String>,
    pub files_not_secret: Vec<String>,
    pub manage: BTreeMap<String, bool>,
}

impl Desired {
    pub fn has_packages(&self) -> bool {
        let lists = [
            &self.formulae,
            &self.vscode,
            &self.cargo,
            &self.go,
            &self.npm,
            &self.uv,
        ];
        !self.taps.is_empty()
            || !self.casks.is_empty()
            || !self.appstore.is_empty()
            || lists.iter().any(|l| !l.is_empty())
    }

    pub fn resets(&self, host: bool) -> &BTreeMap<String, Vec<String>> {
        if host {
            &self.defaults_host_reset
        } else {
            &self.defaults_reset
        }
    }

    fn resets_mut(&mut self, host: bool) -> &mut BTreeMap<String, Vec<String>> {
        if host {
            &mut self.defaults_host_reset
        } else {
            &mut self.defaults_reset
        }
    }

    pub fn app_undoing_reset(&self, domain: &str, key: &str) -> Option<&App> {
        let keys = self.defaults_reset.get(domain)?;
        if !keys.iter().any(|k| k == key) {
            return None;
        }
        self.apps
            .values()
            .find(|a| a.domain == domain && a.values.contains_key(key))
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub root: RawRoot,
    pub base: crate::base::Shared,
    terminal_files: BTreeMap<String, Vec<String>>,
}

pub fn tap_name(t: &TapSpec) -> &str {
    match t {
        TapSpec::Name(n) => n,
        TapSpec::Full { name, .. } => name,
    }
}

pub fn cask_name(c: &CaskSpec) -> &str {
    match c {
        CaskSpec::Name(n) => n,
        CaskSpec::Full { name, .. } => name,
    }
}

fn merge_names(list: &mut Vec<String>, items: &[String]) {
    merge_alike(list, items, |a, b| a == b);
}

fn merge_alike(list: &mut Vec<String>, items: &[String], same: impl Fn(&str, &str) -> bool) {
    for it in items {
        if let Some(rest) = it.strip_prefix('-') {
            list.retain(|x| !same(x, rest));
        } else if !list.iter().any(|x| same(x, it)) {
            list.push(it.clone());
        }
    }
}

fn merge_packages(list: &mut Vec<String>, items: &[String], kind: PackageKind) {
    merge_alike(list, items, |a, b| same_listed(kind, a, b));
}

fn merge_ignored(list: &mut Vec<String>, items: &[String]) {
    for it in items {
        match it.strip_prefix('-') {
            Some(rest) => list.retain(|x| !same_listed(PackageKind::Formula, x, rest)),
            None if list.contains(it) => {}
            None => list.push(it.clone()),
        }
    }
}

pub fn same_listed(kind: PackageKind, a: &str, b: &str) -> bool {
    match kind {
        PackageKind::Uv | PackageKind::Cargo => crate::areas::packages::same_package(kind, a, b),
        PackageKind::Go | PackageKind::Npm | PackageKind::Mas => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

pub const FILES_DIR: &str = "files/home";

pub const MAX_CONFIG: usize = 2 * 1024 * 1024;

pub const DEFAULT_TAPS: [&str; 2] = ["homebrew/core", "homebrew/cask"];

pub fn default_tap(name: &str) -> bool {
    DEFAULT_TAPS.iter().any(|t| t.eq_ignore_ascii_case(name))
}

pub fn plain_name(name: &str) -> String {
    let (minus, bare) = match name.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", name),
    };
    match bare.rsplit_once('/') {
        Some((tap, short)) if default_tap(tap) => format!("{minus}{short}"),
        _ => name.to_string(),
    }
}

fn plain_names(root: &mut RawRoot) {
    let layers = std::iter::once(&mut root.shared)
        .chain(root.profile.values_mut().map(|p| &mut p.layer))
        .chain(root.machine.values_mut().map(|m| &mut m.layer));
    for p in layers.filter_map(|l| l.packages.as_mut()) {
        for name in p.formulae.iter_mut().chain(p.ignore.iter_mut()) {
            *name = plain_name(name);
        }
        for cask in &mut p.casks {
            match cask {
                CaskSpec::Name(name) | CaskSpec::Full { name, .. } => *name = plain_name(name),
            }
        }
    }
}

const TOP_LEVEL: [&str; 30] = [
    "app", "biz", "cloud", "codes", "com", "design", "dev", "edu", "games", "gov", "info", "inc",
    "link", "mobi", "name", "net", "ninja", "one", "online", "org", "page", "pro", "site",
    "software", "space", "studio", "systems", "tech", "tools", "xyz",
];

fn top_level(domain: &str) -> bool {
    (domain.len() == 2 && domain.bytes().all(|b| b.is_ascii_lowercase()))
        || TOP_LEVEL.contains(&domain)
}

fn dotted_name(domain: &str, key: &str, item: &toml_edit::Item) -> String {
    let mut name = format!("{domain}.{key}");
    let mut table = item.as_table_like();
    while let Some(t) = table.filter(|t| t.len() == 1) {
        let Some((k, inner)) = t.iter().next().filter(|(_, v)| v.is_table_like()) else {
            break;
        };
        name.push('.');
        name.push_str(k);
        table = inner.as_table_like();
    }
    name
}

fn lowercase_token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn reads_as_domain(domain: &str, key: &str) -> bool {
    !domain.contains('.')
        && (top_level(domain) || (lowercase_token(domain) && lowercase_token(key)))
}

fn domain_problems(section: &str, domain: &str, keys: &dyn toml_edit::TableLike) -> Vec<String> {
    keys.iter()
        .filter(|(k, v)| {
            let header = v
                .as_table()
                .is_some_and(|t| !t.is_dotted() || top_level(domain));
            (header || (keys.is_dotted() && v.is_table_like())) && reads_as_domain(domain, k)
        })
        .map(|(k, v)| {
            let name = dotted_name(domain, k, v);
            format!(
                "[{section}.{name}] reads as the domain {domain:?}; a domain with dots needs quotes: [{section}.\"{name}\"]"
            )
        })
        .collect()
}

fn dotted_key(place: &str, key: &str, table: &dyn toml_edit::TableLike) -> String {
    let mut name = key.to_string();
    let mut table = table;
    while let Some((k, v)) = table.iter().next() {
        name.push('.');
        name.push_str(k);
        match v
            .as_table_like()
            .filter(|t| t.is_dotted() && table.len() == 1)
        {
            Some(inner) => table = inner,
            None => break,
        }
    }
    format!(
        "{place} has {name} as a dictionary under {key:?}; a key with dots needs quotes: \"{name}\" = <value>, and a dictionary is written as {key} = {{ ... }}"
    )
}

fn dotted_in(place: &str, table: &dyn toml_edit::TableLike) -> Vec<String> {
    table
        .iter()
        .filter_map(|(k, v)| {
            let inner = v.as_table_like().filter(|t| t.is_dotted())?;
            Some(dotted_key(place, k, inner))
        })
        .collect()
}

fn dotted_problems(layer: &dyn toml_edit::TableLike) -> Vec<String> {
    let mut out = Vec::new();
    for section in ["defaults", "defaults_host"] {
        let Some(domains) = layer.get(section).and_then(toml_edit::Item::as_table_like) else {
            continue;
        };
        for (domain, item) in domains.iter() {
            let Some(keys) = item.as_table_like() else {
                continue;
            };
            let split = domain_problems(section, domain, keys);
            if !split.is_empty() {
                out.extend(split);
                continue;
            }
            out.extend(dotted_in(&format!("[{section}.\"{domain}\"]"), keys));
        }
    }
    let apps = layer.get("apps").and_then(toml_edit::Item::as_table_like);
    for (app, item) in apps.into_iter().flat_map(|a| a.iter()) {
        let values = item
            .as_table_like()
            .and_then(|a| a.get("values"))
            .and_then(toml_edit::Item::as_table_like);
        if let Some(values) = values {
            out.extend(dotted_in(&format!("[apps.{app}.values]"), values));
        }
    }
    out
}

fn mark_dotted(root: &mut RawRoot, text: &str) {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        return;
    };
    root.shared.dotted = dotted_problems(doc.as_table());
    let layer_of = |kind: &str, name: &str| {
        doc.get(kind)
            .and_then(|t| t.get(name))
            .and_then(toml_edit::Item::as_table_like)
            .map(dotted_problems)
            .unwrap_or_default()
    };
    for (name, m) in root.machine.iter_mut() {
        m.layer.dotted = layer_of("machine", name);
    }
    for (name, p) in root.profile.iter_mut() {
        p.layer.dotted = layer_of("profile", name);
    }
}

pub fn split_domains(l: &RawLayer) -> Vec<String> {
    l.dotted.clone()
}

fn plain_dir(dir: &str) -> String {
    if crate::ctx::safe_rel(dir) {
        crate::areas::norm_rel(dir)
    } else {
        dir.to_string()
    }
}

fn apply_layer(d: &mut Desired, l: &RawLayer) {
    if let Some(p) = &l.packages {
        apply_packages(d, p);
    }
    apply_defaults(d, l);
    apply_apps(d, &l.apps);
    d.appearance.extend(l.appearance.clone());
    d.headless.extend(l.headless.clone());
    d.default_apps.extend(l.default_apps.clone());
    d.system.extend(l.system.clone());
    if let Some(m) = &l.menubar {
        d.show_extras.retain(|n| !m.hide_extras.contains(n));
        merge_names(&mut d.hide_extras, &m.hide_extras);
        d.hide_extras.retain(|n| !m.show_extras.contains(n));
        merge_names(&mut d.show_extras, &m.show_extras);
    }
    if let Some(s) = &l.services {
        merge_packages(&mut d.services_brew, &s.brew, PackageKind::Formula);
        merge_names(&mut d.services_agents, &s.agents);
    }
    if let Some(dock) = &l.dock {
        let current = d.dock.get_or_insert_with(Dock::default);
        if let Some(left) = &dock.left {
            current.left = Some(left.clone());
        }
        if let Some(right) = &dock.right {
            current.right = Some(right.clone());
        }
    }
    if let Some(w) = &l.wallpaper {
        d.wallpaper = Some(w.clone());
    }
    if let Some(t) = &l.terminal {
        d.terminal_plist = Some(t.plist.clone());
    }
    if let Some(s) = &l.sudo {
        d.sudo_touch_id = s.touch_id;
    }
    if let Some(f) = &l.files {
        if let Some(dir) = &f.dir {
            d.files_dir = plain_dir(dir);
        }
        merge_names(&mut d.files_early, &f.early);
        merge_names(&mut d.files_secrets, &f.secrets);
        merge_names(&mut d.files_not_secret, &f.not_secret);
        d.files_mode.extend(f.mode.clone());
    }
    d.manage.extend(l.manage.clone());
}

fn apply_packages(d: &mut Desired, p: &RawPackages) {
    merge_taps(d, &p.taps);
    merge_packages(&mut d.formulae, &p.formulae, PackageKind::Formula);
    merge_casks(d, &p.casks);
    merge_appstore(d, &p.appstore);
    merge_packages(&mut d.vscode, &p.vscode, PackageKind::Vscode);
    merge_packages(&mut d.cargo, &p.cargo, PackageKind::Cargo);
    merge_packages(&mut d.go, &p.go, PackageKind::Go);
    merge_packages(&mut d.npm, &p.npm, PackageKind::Npm);
    merge_packages(&mut d.uv, &p.uv, PackageKind::Uv);
    merge_ignored(&mut d.ignore, &p.ignore);
}

fn merge_taps(d: &mut Desired, taps: &[TapSpec]) {
    for t in taps {
        let (name, url) = match t {
            TapSpec::Name(n) => (n.clone(), None),
            TapSpec::Full { name, url, .. } => (name.clone(), url.clone()),
        };
        if let Some(rest) = name.strip_prefix('-') {
            d.taps.retain(|x| !x.name.eq_ignore_ascii_case(rest));
        } else if let Some(known) = d
            .taps
            .iter_mut()
            .find(|x| x.name.eq_ignore_ascii_case(&name))
        {
            if url.is_some() {
                known.url = url;
            }
        } else {
            d.taps.push(Tap {
                name,
                url,
                trusted: false,
            });
        }
    }
}

fn merge_casks(d: &mut Desired, casks: &[CaskSpec]) {
    for c in casks {
        let (name, appdir) = match c {
            CaskSpec::Name(n) => (n.clone(), None),
            CaskSpec::Full { name, appdir } => (name.clone(), appdir.clone()),
        };
        if let Some(rest) = name.strip_prefix('-') {
            d.casks.retain(|x| !x.name.eq_ignore_ascii_case(rest));
        } else if let Some(known) = d
            .casks
            .iter_mut()
            .find(|x| x.name.eq_ignore_ascii_case(&name))
        {
            if appdir.is_some() {
                known.appdir = appdir;
            }
        } else {
            d.casks.push(Cask { name, appdir });
        }
    }
}

fn merge_appstore(d: &mut Desired, apps: &[MasSpec]) {
    for m in apps {
        match m {
            MasSpec::Full { name, id } => {
                if !d.appstore.iter().any(|x| x.id == *id) {
                    d.appstore.push(Mas {
                        name: name.clone(),
                        id: *id,
                    });
                }
            }
            MasSpec::Remove(s) => {
                if let Some(rest) = s.strip_prefix('-') {
                    d.appstore
                        .retain(|x| x.name != rest && x.id.to_string() != rest);
                }
            }
        }
    }
}

fn apply_defaults(d: &mut Desired, l: &RawLayer) {
    let resets = [&l.defaults_reset, &l.defaults_host_reset];
    for ((host, values), resets) in [(false, &l.defaults), (true, &l.defaults_host)]
        .into_iter()
        .zip(resets)
    {
        for (domain, keys) in values {
            d.defaults
                .entry((domain.clone(), host))
                .or_default()
                .extend(keys.clone());
            if let Some(list) = d.resets_mut(host).get_mut(domain) {
                list.retain(|k| !keys.contains_key(k));
            }
            for k in keys.keys() {
                d.shadowed.remove(&(domain.clone(), host, k.clone()));
            }
        }
        for (domain, keys) in resets {
            apply_resets(d, (domain, host), keys);
        }
        d.resets_mut(host).retain(|_, keys| !keys.is_empty());
    }
    d.defaults.retain(|_, values| !values.is_empty());
    d.defaults_whole.extend(l.defaults_whole.clone());
}

fn apply_resets(d: &mut Desired, (domain, host): (&str, bool), keys: &[String]) {
    let list = d.resets_mut(host).entry(domain.to_string()).or_default();
    merge_names(list, keys);
    if let Some(values) = d.defaults.get_mut(&(domain.to_string(), host)) {
        for k in keys.iter().filter(|k| !k.starts_with('-')) {
            if let Some(v) = values.remove(k) {
                d.shadowed.insert((domain.to_string(), host, k.clone()), v);
            }
        }
    }
    for k in keys.iter().filter_map(|k| k.strip_prefix('-')) {
        if let Some(v) = d
            .shadowed
            .remove(&(domain.to_string(), host, k.to_string()))
        {
            d.defaults
                .entry((domain.to_string(), host))
                .or_default()
                .entry(k.to_string())
                .or_insert(v);
        }
    }
}

fn apply_apps(d: &mut Desired, apps: &BTreeMap<String, RawApp>) {
    for (name, raw) in apps {
        let app = d.apps.entry(name.clone()).or_insert_with(|| App {
            name: name.clone(),
            domain: raw.domain.clone(),
            process: raw.process.clone().unwrap_or_else(|| name.clone()),
            launch: raw.launch.unwrap_or(false),
            values: BTreeMap::new(),
        });
        if !raw.domain.is_empty() {
            app.domain = raw.domain.clone();
        }
        if let Some(p) = &raw.process {
            app.process = p.clone();
        }
        if let Some(l) = raw.launch {
            app.launch = l;
        }
        app.values.extend(raw.values.clone());
    }
}

fn only(whole: &toml::Table, path: &[String]) -> Option<toml::Table> {
    let (first, rest) = path.split_first()?;
    let value = whole.get(first)?;
    let kept = if rest.is_empty() {
        value.clone()
    } else {
        toml::Value::Table(only(value.as_table()?, rest)?)
    };
    let mut out = toml::Table::new();
    out.insert(first.clone(), kept);
    Some(out)
}

fn fails_alone(whole: &toml::Table, path: &[String], message: &str) -> bool {
    only(whole, path)
        .and_then(|t| toml::Value::Table(t).try_into::<RawRoot>().err())
        .is_some_and(|e| e.message() == message)
}

fn culprit(whole: &toml::Table, message: &str) -> Vec<String> {
    let mut path: Vec<String> = Vec::new();
    while let Some(here) = path.iter().try_fold(whole, |t, k| t.get(k)?.as_table()) {
        let next = here.keys().find(|k| {
            let mut longer = path.clone();
            longer.push((*k).clone());
            fails_alone(whole, &longer, message)
        });
        match next {
            Some(k) => path.push(k.clone()),
            None => break,
        }
    }
    path
}

fn key_path(path: &[String]) -> String {
    let bare = |k: &str| {
        !k.is_empty()
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    path.iter()
        .map(|k| if bare(k) { k.clone() } else { format!("{k:?}") })
        .collect::<Vec<_>>()
        .join(".")
}

fn located(text: &str, message: &str) -> Option<Misread> {
    let whole: toml::Table = toml::from_str(text).ok()?;
    let path = culprit(&whole, message);
    if path.is_empty() {
        return None;
    }
    let span = toml_edit::ImDocument::parse(text).ok().and_then(|doc| {
        path.iter()
            .try_fold(doc.as_item(), |item, k| item.get(k))
            .and_then(toml_edit::Item::span)
    });
    let place = span.map_or(String::new(), |s| {
        let before = &text[..s.start];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        format!("line {line}, column {column}, ")
    });
    Some(Misread {
        place: format!("{place}{}", key_path(&path)),
        message: message.to_string(),
    })
}

#[derive(Debug)]
struct Misread {
    place: String,
    message: String,
}

impl std::fmt::Display for Misread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.place, self.message)
    }
}

impl std::error::Error for Misread {}

pub(crate) fn without_source(e: &anyhow::Error) -> String {
    let told = e.chain().map(|cause| {
        if let Some(misread) = cause.downcast_ref::<Misread>() {
            return misread.place.clone();
        }
        let said = cause.to_string();
        if cause.is::<toml::de::Error>() || cause.is::<toml_edit::TomlError>() {
            let place = said.lines().next().unwrap_or_default();
            return place.to_string();
        }
        said
    });
    told.collect::<Vec<_>>().join(": ")
}

pub(crate) fn shown_where_it_runs(e: anyhow::Error) -> anyhow::Error {
    let started_by = [crate::fleet::FOR_FLEET, crate::fleet::NAME_RUN];
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    match started_by.into_iter().any(set) {
        true => anyhow::anyhow!(without_source(&e)),
        false => e,
    }
}

fn read_root(text: &str, file: &str) -> Result<RawRoot> {
    let error = match toml::from_str::<RawRoot>(text) {
        Ok(mut root) => {
            mark_dotted(&mut root, text);
            plain_names(&mut root);
            return Ok(root);
        }
        Err(e) => e,
    };
    let what = format!("cannot parse {file}");
    let told = match located(text, error.message()) {
        Some(better) => anyhow::Error::new(better),
        None => anyhow::Error::new(error),
    };
    Err(shown_where_it_runs(told)).context(what)
}

pub fn shared_layer(text: &str, file: &str) -> Result<RawLayer> {
    Ok(read_root(text, file)?.shared)
}

impl Config {
    pub fn parse(text: &str) -> Result<Config> {
        if text.len() > MAX_CONFIG {
            anyhow::bail!(
                "heimr.toml is {} bytes, larger than the {} heimr reads; a file this large is not meant as a configuration",
                text.len(),
                MAX_CONFIG
            );
        }
        let config = Config {
            root: read_root(text, crate::ctx::CONFIG_FILE)?,
            base: None,
            terminal_files: BTreeMap::new(),
        };
        crate::names::refuse_options(&config)?;
        Ok(config)
    }

    pub fn with_base(self, base: crate::base::Shared) -> Config {
        Config { base, ..self }
    }

    pub fn with_files(self, sys: &dyn System, repo: &Path) -> Config {
        let layers = self.all_layers();
        let named = layers.iter().filter_map(|(_, l)| l.terminal.as_ref());
        let terminal_files = named
            .map(|t| {
                let keys = crate::areas::terminal::keys_in(sys, repo, &t.plist);
                (t.plist.clone(), keys)
            })
            .collect();
        Config {
            terminal_files,
            ..self
        }
    }

    pub fn beside(&self, text: &str) -> Result<Config> {
        Ok(Config {
            base: self.base.clone(),
            terminal_files: self.terminal_files.clone(),
            ..Config::parse(text)?
        })
    }

    pub fn table<'a>(
        &'a self,
        doc: &'a toml_edit::DocumentMut,
        layer: &Layer,
    ) -> Option<&'a dyn toml_edit::TableLike> {
        match (layer, &self.base) {
            (Layer::Base, Some(base)) => Some(base.doc.as_table()),
            _ => crate::tomlutil::layer_table_ref(doc, layer),
        }
    }

    fn base_layer(&self) -> Option<&RawLayer> {
        self.base.as_ref().map(|b| &b.layer)
    }

    pub fn requires(&self) -> Option<&str> {
        self.root.heimr.requires.as_deref()
    }

    pub fn machine_names(&self) -> Vec<String> {
        self.root.machine.keys().cloned().collect()
    }

    pub fn controls(&self, machine: &str) -> bool {
        self.root.machine.get(machine).is_some_and(|m| m.control)
    }

    pub fn managed_machines(&self) -> Vec<String> {
        self.machine_names()
            .into_iter()
            .filter(|m| !self.controls(m))
            .collect()
    }

    pub fn trust_claims(&self) -> Vec<String> {
        let layers = self
            .base_layer()
            .into_iter()
            .chain(std::iter::once(&self.root.shared))
            .chain(self.root.profile.values().map(|p| &p.layer))
            .chain(self.root.machine.values().map(|m| &m.layer));
        let mut names: Vec<String> = layers
            .filter_map(|l| l.packages.as_ref())
            .flat_map(|p| p.taps.iter())
            .filter_map(|t| match t {
                TapSpec::Full {
                    name,
                    trusted: true,
                    ..
                } => Some(name.clone()),
                _ => None,
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn profiles_for(&self, machine: &str) -> Vec<String> {
        self.root
            .machine
            .get(machine)
            .map(|m| m.profiles.clone())
            .unwrap_or_default()
    }

    pub fn ssh_for(&self, machine: &str) -> Option<String> {
        let raw = self.root.machine.get(machine)?;
        raw.ssh.clone().or_else(|| self.ssh_from_profiles(machine))
    }

    pub fn ssh_from_profiles(&self, machine: &str) -> Option<String> {
        let raw = self.root.machine.get(machine)?;
        raw.profiles
            .iter()
            .rev()
            .find_map(|p| self.root.profile.get(p).and_then(|p| p.ssh.as_deref()))
            .map(|template| template.replace("{machine}", machine))
    }

    pub fn capture_default(&self, area: &str) -> Result<Option<&str>> {
        let raw = self
            .root
            .capture
            .get(area)
            .or_else(|| self.root.capture.get("default"));
        match raw.map(String::as_str) {
            None | Some("origin") => Ok(None),
            Some(v @ ("machine" | "shared")) => Ok(Some(v)),
            Some(other) => bail!(
                "[capture] {area} takes \"origin\", \"machine\" or \"shared\", and {other:?} is none of them"
            ),
        }
    }

    pub fn raw_layer(&self, layer: &crate::tomlutil::Layer) -> Option<&RawLayer> {
        use crate::tomlutil::Layer;
        match layer {
            Layer::Base => self.base_layer(),
            Layer::Shared => Some(&self.root.shared),
            Layer::Profile(p) => self.root.profile.get(p).map(|p| &p.layer),
            Layer::Machine(m) => self.root.machine.get(m).map(|m| &m.layer),
        }
    }

    pub fn noise(&self) -> &[String] {
        &self.root.settings.noise
    }

    pub fn chain_for(&self, machine: &str) -> Vec<Layer> {
        self.over_base(crate::layers::chain(&self.profiles_for(machine), machine))
    }

    pub fn over_base(&self, chain: Vec<Layer>) -> Vec<Layer> {
        let base = self.base.as_ref().map(|_| Layer::Base);
        base.into_iter().chain(chain).collect()
    }

    pub fn desired_for(&self, machine: &str) -> Result<Desired> {
        self.desired_along(machine, &self.chain_for(machine))
    }

    pub fn desired_along(&self, machine: &str, layers: &[Layer]) -> Result<Desired> {
        let d = self.layered(machine, layers)?;
        if let Some(app) = d.apps.values().find(|a| a.domain.is_empty()) {
            bail!(
                "[apps.{}] has no domain in any layer that applies to {machine}",
                app.name
            );
        }
        Ok(d)
    }

    pub(crate) fn layered(&self, machine: &str, layers: &[Layer]) -> Result<Desired> {
        let mut d = self.stacked(machine, layers)?;
        crate::areas::system::check::give_way(self, layers, &mut d);
        if layers.contains(&Layer::Base) {
            let mut own = layers.to_vec();
            own.retain(|l| *l != Layer::Base);
            crate::precedence::give_way(&mut d, self.stacked(machine, &own)?);
        }
        if self.controls(machine) {
            d.manage = AreaKind::ALL
                .iter()
                .map(|a| (a.name().to_string(), false))
                .collect();
        }
        Ok(d)
    }

    fn stacked(&self, machine: &str, layers: &[Layer]) -> Result<Desired> {
        let mut d = Desired {
            files_dir: FILES_DIR.into(),
            ..Default::default()
        };
        for l in layers {
            let raw = match l {
                Layer::Base => self.base_layer(),
                Layer::Shared => Some(&self.root.shared),
                Layer::Profile(p) => {
                    let Some(layer) = self.root.profile.get(p) else {
                        bail!("machine {machine} uses the profile {p:?}, which has no [profile.{p}] section");
                    };
                    Some(&layer.layer)
                }
                Layer::Machine(m) => self.root.machine.get(m).map(|raw| &raw.layer),
            };
            let Some(raw) = raw else {
                continue;
            };
            if let Some(problem) = split_domains(raw).into_iter().next() {
                bail!("heimr.toml: {problem}");
            }
            apply_layer(&mut d, raw);
        }
        let file = d.terminal_plist.as_ref();
        d.terminal_keys = file
            .and_then(|rel| self.terminal_files.get(rel))
            .cloned()
            .unwrap_or_default();
        Ok(d)
    }

    pub fn without_base(&self, machine: &str) -> Option<Desired> {
        self.base.as_ref()?;
        let mut own = self.chain_for(machine);
        own.retain(|l| *l != Layer::Base);
        self.stacked(machine, &own).ok()
    }

    pub fn from_base(&self, machine: &str, id: &EntryId) -> bool {
        let held = |d: Desired| crate::areas::entry_value(&d, id).is_some();
        self.base.is_some() && !self.without_base(machine).is_some_and(held)
    }

    pub fn base_values(&self, machine: &str, domain: &str, key: &str) -> Vec<EntryId> {
        if self.base.is_none() {
            return Vec::new();
        }
        let Ok(mut base) = self.stacked(machine, &[Layer::Base]) else {
            return Vec::new();
        };
        let chain = self.chain_for(machine);
        for app in base.apps.values_mut() {
            let named = chain.iter().rev().find_map(|l| {
                let domain = &self.raw_layer(l)?.apps.get(&app.name)?.domain;
                (!domain.is_empty()).then(|| domain.clone())
            });
            app.domain = named.unwrap_or_default();
        }
        let mut found = crate::precedence::writers(&base, domain, key);
        let absent = Some(crate::areas::ABSENT.to_string());
        found.retain(|id| crate::areas::entry_value(&base, id) != absent);
        found
    }

    pub fn files_dir_along(&self, layers: &[Layer]) -> String {
        layers
            .iter()
            .rev()
            .find_map(|l| self.raw_layer(l)?.files.as_ref()?.dir.as_deref())
            .map_or_else(|| FILES_DIR.to_string(), plain_dir)
    }

    pub fn files_dirs(&self) -> Vec<(String, Vec<String>)> {
        let mut dirs = vec![(self.files_dir_along(&[Layer::Shared]), Vec::new())];
        let mut note = |dir: String, mac: Option<&String>| {
            let at = dirs.iter().position(|(d, _)| *d == dir);
            let at = at.unwrap_or_else(|| {
                dirs.push((dir, Vec::new()));
                dirs.len() - 1
            });
            dirs[at].1.extend(mac.cloned());
        };
        for p in self.root.profile.keys() {
            note(
                self.files_dir_along(&[Layer::Shared, Layer::Profile(p.clone())]),
                None,
            );
        }
        for m in self.root.machine.keys() {
            note(self.files_dir_along(&self.chain_for(m)), Some(m));
        }
        dirs
    }

    pub fn all_layers(&self) -> Vec<(String, &RawLayer)> {
        let base = self.base_layer().map(|l| (Layer::Base.label(), l));
        let mut v: Vec<(String, &RawLayer)> = base.into_iter().collect();
        v.push(("shared".to_string(), &self.root.shared));
        for (p, l) in &self.root.profile {
            v.push((format!("profile:{p}"), &l.layer));
        }
        for (m, raw) in &self.root.machine {
            v.push((format!("machine:{m}"), &raw.layer));
        }
        v
    }

    pub fn all_packages(&self) -> Vec<(String, &RawPackages)> {
        self.all_layers()
            .into_iter()
            .filter_map(|(n, l)| l.packages.as_ref().map(|p| (n, p)))
            .collect()
    }

    pub fn covers(&self, existing: &str, target: &Layer) -> bool {
        if existing == "shared" || existing == crate::base::LABEL || existing == target.label() {
            return true;
        }
        match target {
            Layer::Machine(m) => self
                .profiles_for(m)
                .iter()
                .any(|p| existing == format!("profile:{p}")),
            _ => false,
        }
    }

    pub fn layers_with_package(&self, kind: PackageKind, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (label, p) in self.all_packages() {
            let same = |x: &str| x.eq_ignore_ascii_case(name);
            let found = match kind {
                PackageKind::Formula => p.formulae.iter().any(|f| same(f)),
                PackageKind::Cask => p.casks.iter().any(|c| same(cask_name(c))),
                PackageKind::Tap => p.taps.iter().any(|t| same(tap_name(t))),
                PackageKind::Mas => p.appstore.iter().any(|m| match m {
                    MasSpec::Full { name: n, id } => n == name || id.to_string() == name,
                    MasSpec::Remove(_) => false,
                }),
                PackageKind::Vscode => p.vscode.iter().any(|x| same(x)),
                PackageKind::Cargo => p
                    .cargo
                    .iter()
                    .any(|x| crate::areas::packages::same_package(kind, x, name)),
                PackageKind::Go => p.go.iter().any(|x| x == name),
                PackageKind::Npm => p.npm.iter().any(|x| x == name),
                PackageKind::Uv => {
                    p.uv.iter()
                        .any(|x| crate::areas::packages::same_package(kind, x, name))
                }
            };
            if found {
                out.push(label);
            }
        }
        out
    }
}
