use crate::support::committed;
use heimr::areas::{self, Area, AreaKind};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions, Side, UndoOptions};
use heimr::config::{Config, RawLayer};
use heimr::ctx::Ctx;
use heimr::edit::DockPlace;
use heimr::edit::FileOptions;
use heimr::edit::Setting;
use heimr::fake::FakeSystem;
use heimr::model::DockSide;
use heimr::model::{EntryId, Status};
use heimr::state::State;
use heimr::system::System;
use heimr::tomlutil::{self, Layer};
use plist::{Dictionary, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use toml_edit::{DocumentMut, Item, TableLike};

thread_local! {
    static BASE: std::cell::RefCell<heimr::base::Shared> = const { std::cell::RefCell::new(None) };
}

fn cfgp(text: &str) -> anyhow::Result<Config> {
    Ok(Config::parse(text)?.with_base(BASE.with(|b| b.borrow().clone())))
}

fn use_base(cfg: &ConfigSpec) -> Option<String> {
    let text = cfg.base.as_ref().map(|l| {
        let mut cm = Comments::default();
        let mut r = Render {
            out: String::new(),
            seed: 7,
            with: false,
            cm: &mut cm,
        };
        r.layer(cfg, "base", "", l);
        heimr::base::stamped(&"a".repeat(40), &r.out)
    });
    let b = text.as_ref().map(|t| {
        std::sync::Arc::new(heimr::base::Base::parse(t).unwrap_or_else(|e| panic!("{e:#}\n{t}")))
    });
    BASE.with(|x| *x.borrow_mut() = b);
    text
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi + 1 - lo)
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
    fn shuffle<T>(&mut self, xs: &mut [T]) {
        for i in (1..xs.len()).rev() {
            let j = self.below(i + 1);
            xs.swap(i, j);
        }
    }
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|s| s.trim().parse().ok())
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq)]
enum Anchor {
    Key(String, Vec<String>, String),
    Elem(String, Vec<String>, String, String),
    Array(String, Vec<String>, String),
    Table(String, Vec<String>),
}

fn layer_of(label: &str) -> Layer {
    if label == "shared" {
        Layer::Shared
    } else {
        Layer::parse(label).unwrap()
    }
}

fn anchor_exists(doc: &DocumentMut, a: &Anchor) -> bool {
    let table = |label: &str, path: &[String]| -> Option<&dyn TableLike> {
        let lt = tomlutil::layer_table_ref(doc, &layer_of(label))?;
        let refs: Vec<&str> = path.iter().map(String::as_str).collect();
        tomlutil::nested_ref(lt, &refs)
    };
    match a {
        Anchor::Key(l, p, k) => table(l, p).map(|t| t.contains_key(k)).unwrap_or(false),
        Anchor::Array(l, p, k) => table(l, p)
            .and_then(|t| t.get(k))
            .and_then(Item::as_array)
            .is_some(),
        Anchor::Elem(l, p, k, name) => table(l, p)
            .and_then(|t| t.get(k))
            .and_then(Item::as_array)
            .map(|arr| arr.iter().any(|v| tomlutil::value_name(v) == *name))
            .unwrap_or(false),
        Anchor::Table(l, p) => table(l, p).is_some(),
    }
}

#[derive(Clone, Debug, Default)]
struct Comments {
    next: usize,
    anchors: Vec<(String, Anchor, &'static str)>,
}

impl Comments {
    fn mark(&mut self, a: Anchor, kind: &'static str) -> String {
        self.next += 1;
        let m = format!("# c{}_", self.next);
        self.anchors.push((m.clone(), a, kind));
        m
    }
}

fn mix(seed: u64, text: &str, slot: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ seed.wrapping_mul(0x100000001b3);
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= slot.wrapping_mul(0x9E3779B97F4A7C15);
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 32;
    h
}

#[derive(Clone, Debug, PartialEq)]
enum TVal {
    Int(i64),
    Bool(bool),
    Str(String),
    Date(String),
    Data(Vec<u8>),
}

impl TVal {
    fn toml(&self) -> String {
        match self {
            TVal::Int(i) => i.to_string(),
            TVal::Bool(b) => b.to_string(),
            TVal::Str(s) => format!("{s:?}"),
            TVal::Date(d) => d.clone(),
            TVal::Data(d) => format!("{{ base64 = {:?} }}", heimr::values::encode(d)),
        }
    }
    fn text(&self) -> String {
        match self {
            TVal::Int(i) => i.to_string(),
            TVal::Bool(b) => b.to_string(),
            TVal::Str(s) | TVal::Date(s) => s.clone(),
            TVal::Data(d) => heimr::values::encode(d),
        }
    }
    fn plist(&self) -> Value {
        match self {
            TVal::Int(i) => Value::Integer((*i).into()),
            TVal::Bool(b) => Value::Boolean(*b),
            TVal::Str(s) => Value::String(if let Some(r) = s.strip_prefix("~/") {
                format!("/Users/test/{r}")
            } else {
                s.clone()
            }),
            TVal::Date(d) => Value::Date(plist::Date::from_xml_format(d).unwrap()),
            TVal::Data(d) => Value::Data(d.clone()),
        }
    }
    fn from_plist_home(v: Value) -> Value {
        match v {
            Value::String(s) if s.starts_with("~/") => Value::String(format!("{HOME}/{}", &s[2..])),
            other => other,
        }
    }
    fn from_toml(v: &toml::Value) -> TVal {
        match v {
            toml::Value::Integer(i) => TVal::Int(*i),
            toml::Value::Boolean(b) => TVal::Bool(*b),
            toml::Value::String(s) => TVal::Str(s.clone()),
            toml::Value::Datetime(d) => TVal::Date(d.to_string()),
            toml::Value::Table(t) => heimr::values::data_text(t)
                .and_then(heimr::values::decode)
                .map_or(TVal::Int(0), TVal::Data),
            _ => TVal::Int(0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct WallSpec {
    source: String,
    path: String,
    inline: bool,
}

#[derive(Clone, Debug, Default)]
struct LayerSpec {
    defaults: BTreeMap<String, Vec<(String, TVal)>>,
    host: BTreeMap<String, Vec<(String, TVal)>>,
    resets: BTreeMap<String, Vec<String>>,
    app_domain: bool,
    app_process: Option<String>,
    app_values: Vec<(String, TVal)>,
    taps: Vec<(String, bool)>,
    formulae: Vec<String>,
    casks: Vec<String>,
    cask_appdir: Option<String>,
    appstore: Vec<(String, u64)>,
    appstore_excl: Vec<String>,
    dock_left: Option<Vec<String>>,
    dock_right: Option<Vec<String>>,
    appearance: Vec<(String, TVal)>,
    hide: Vec<String>,
    show: Vec<String>,
    files_mode: Vec<(String, String)>,
    wallpaper: Option<WallSpec>,
    terminal: Option<(String, bool)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct TermSpec {
    profiles: BTreeMap<String, i64>,
    keys: BTreeMap<String, TVal>,
}

#[derive(Clone, Debug, Default)]
struct ConfigSpec {
    base: Option<LayerSpec>,
    machines: Vec<(String, Vec<String>)>,
    profiles: Vec<String>,
    shared: LayerSpec,
    profile_layers: BTreeMap<String, LayerSpec>,
    machine_layers: BTreeMap<String, LayerSpec>,
    app_name: String,
    app_domain: String,
    app_keys: Vec<String>,
    with_comments: bool,
    max_repo_size: Option<u64>,
    term_files: BTreeMap<String, TermSpec>,
    wall_files: BTreeMap<String, String>,
}

const DOMAINS: [&str; 4] = [
    "com.apple.dock",
    "com.apple.finder",
    "dev.fuzz.one",
    "dev.fuzz.two",
];

const KEYS: [&str; 5] = ["tilesize", "autohide", "ShowPathbar", "label", "home"];

const HOST_DOMAINS: [&str; 2] = ["com.apple.screensaver", "dev.fuzz.host"];

const HOST_KEYS: [&str; 3] = ["idleTime", "askForPassword", "moduleName"];

const FORMULAE: [&str; 7] = ["gh", "jq", "wget", "rust", "bat", "acme/tools/zeta", "zeta"];

const CASKS: [&str; 4] = ["alpha", "bravo", "charlie", "delta"];

const TAPS: [&str; 3] = ["acme/tools", "homebrew/cask-fonts", "me/mac"];

const MAS: [(&str, u64); 3] = [
    ("Keynote", 361285480),
    ("Pages", 409201541),
    ("Numbers", 409203825),
];

const APPS: [&str; 5] = [
    "/Applications/Safari.app",
    "/Applications/Mail.app",
    "/Applications/Notes.app",
    "/Applications/Xcode.app",
    "/System/Applications/Music.app",
];

const FOLDERS: [&str; 3] = ["~/Downloads", "~/Documents", "~/Desktop"];

const EXTRAS: [&str; 4] = ["Siri", "Bluetooth", "Clock", "TimeMachine"];

const FILES: [&str; 3] = [".zshrc", ".gitconfig", ".ssh/config"];

const MODES: [&str; 3] = ["600", "644", "700"];

const MACHINE_NAMES: [&str; 4] = ["Air", "Mini", "Pro", "Studio"];

const PROFILE_NAMES: [&str; 3] = ["work", "dev", "home"];

const PROCESSES: [&str; 2] = ["Stats", "StatsHelper"];

const APPEARANCE_KEYS: [&str; 5] = ["dark", "auto_switch", "accent", "highlight", "scrollbars"];

const SYSTEM_PICTURES: [&str; 2] = [
    "/System/Library/Desktop Pictures/Sonoma.heic",
    "/System/Library/Desktop Pictures/Ventura.heic",
];

const REPO_PICTURES: [&str; 2] = ["files/wallpaper/lake.jpg", "files/wallpaper/peak.png"];

const PATH_PICTURES: [&str; 2] = ["~/Pictures/mine.jpg", "/Library/Desktop Pictures/corp.jpg"];

const TERMINAL_FILES: [&str; 4] = [
    "files/defaults/com.apple.Terminal.plist",
    "files/defaults/com.apple.Terminal.Air.plist",
    "files/defaults/com.apple.Terminal.work.plist",
    "files/terminal/custom.plist",
];

const TERM_PROFILES: [&str; 3] = ["Basic", "Pro", "Homebrew"];

const TERM_KEYS: [&str; 3] = [
    "Default Window Settings",
    "Startup Window Settings",
    "SecureKeyboardEntry",
];

const HOME: &str = "/Users/test";

const CONFIG: &str = "/repo/heimr.toml";

const STATE: &str = "/state.json";

fn gen_value(rng: &mut Rng, key: &str) -> TVal {
    match key {
        "tilesize" => TVal::Int([36, 40, 48, 64][rng.below(4)]),
        "idleTime" => TVal::Int([60, 300, 600][rng.below(3)]),
        "autohide" | "ShowPathbar" | "askForPassword" => TVal::Bool(rng.chance(50)),
        "label" => match rng.below(5) {
            3 => TVal::Date(["1999-01-01T00:00:00Z", "2026-12-24T08:30:00Z"][rng.below(2)].into()),
            4 => TVal::Data([vec![], vec![0, 255, 16]][rng.below(2)].clone()),
            n => TVal::Str(["one", "two", "x y"][n].to_string()),
        },
        "moduleName" => TVal::Str(["Flurry", "Arabesque"][rng.below(2)].to_string()),
        _ => TVal::Str(["~/Documents", "~/Music", "/tmp"][rng.below(3)].to_string()),
    }
}

fn gen_appearance(rng: &mut Rng, key: &str) -> TVal {
    match key {
        "dark" | "auto_switch" => TVal::Bool(rng.chance(50)),
        "accent" => TVal::Str(["blue", "red", "multicolor", "graphite"][rng.below(4)].to_string()),
        "highlight" => {
            TVal::Str(["blue", "default", "0.1 0.2 0.3 Other"][rng.below(3)].to_string())
        }
        "scrollbars" => TVal::Str(["Always", "Automatic", "default"][rng.below(3)].to_string()),
        _ => TVal::Str(["default", "Dark", "Light"][rng.below(3)].to_string()),
    }
}

fn gen_list(rng: &mut Rng, pool: &[&str], lo: usize, hi: usize) -> Vec<String> {
    let mut v: Vec<String> = pool.iter().map(|s| s.to_string()).collect();
    rng.shuffle(&mut v);
    v.truncate(rng.range(lo.min(pool.len()), hi.min(pool.len())));
    v
}

fn gen_term(rng: &mut Rng) -> TermSpec {
    let mut t = TermSpec::default();
    for p in gen_list(rng, &TERM_PROFILES, 1, 3) {
        t.profiles.insert(p, [11, 12, 13][rng.below(3)]);
    }
    for k in gen_list(rng, &TERM_KEYS, 0, 3) {
        let v = if k == "SecureKeyboardEntry" {
            TVal::Bool(rng.chance(50))
        } else {
            TVal::Str(rng.pick(&TERM_PROFILES).to_string())
        };
        t.keys.insert(k, v);
    }
    t
}

fn term_value(t: &TermSpec) -> Value {
    let mut profiles = Dictionary::new();
    for (name, size) in &t.profiles {
        let mut p = Dictionary::new();
        p.insert("name".into(), Value::String(name.clone()));
        p.insert("FontSize".into(), Value::Integer((*size).into()));
        profiles.insert(name.clone(), Value::Dictionary(p));
    }
    let mut d = Dictionary::new();
    d.insert("Window Settings".into(), Value::Dictionary(profiles));
    for (k, v) in &t.keys {
        d.insert(k.clone(), v.plist());
    }
    Value::Dictionary(d)
}

fn xml(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    v.to_writer_xml(&mut out).unwrap();
    out
}

fn gen_wallpaper(rng: &mut Rng) -> WallSpec {
    let (source, path) = match rng.below(3) {
        0 => ("file", rng.pick(&REPO_PICTURES).to_string()),
        1 => ("system", rng.pick(&SYSTEM_PICTURES).to_string()),
        _ => ("path", rng.pick(&PATH_PICTURES).to_string()),
    };
    WallSpec {
        source: source.into(),
        path,
        inline: rng.chance(60),
    }
}

fn gen_layer(rng: &mut Rng, cfg: &ConfigSpec, top: bool) -> LayerSpec {
    let mut l = LayerSpec::default();
    let density = if top { 70 } else { 35 };
    if rng.chance(density) {
        for d in gen_list(rng, &DOMAINS, if top { 2 } else { 1 }, 3) {
            let keys = gen_list(rng, &KEYS, 1, 3);
            let vals = keys
                .iter()
                .map(|k| (k.clone(), gen_value(rng, k)))
                .collect();
            l.defaults.insert(d, vals);
        }
    }
    if rng.chance(density / 2 + 5) {
        for d in gen_list(rng, &HOST_DOMAINS, 1, 2) {
            let keys = gen_list(rng, &HOST_KEYS, 1, 2);
            let vals = keys
                .iter()
                .map(|k| (k.clone(), gen_value(rng, k)))
                .collect();
            l.host.insert(d, vals);
        }
    }
    if !top && rng.chance(25) {
        let d = rng.pick(&DOMAINS).to_string();
        let keys = gen_list(rng, &KEYS, 1, 2);
        let mut keys: Vec<String> = keys
            .into_iter()
            .filter(|k| {
                !l.defaults
                    .get(&d)
                    .map(|v| v.iter().any(|(kk, _)| kk == k))
                    .unwrap_or(false)
            })
            .collect();
        if rng.chance(20) {
            let k = rng.pick(&KEYS).to_string();
            if !keys.contains(&k) {
                keys.push(format!("-{k}"));
            }
        }
        if !keys.is_empty() {
            l.resets.insert(d, keys);
        }
    }
    if !cfg.app_name.is_empty() && rng.chance(density) {
        l.app_domain = top || rng.chance(30);
        let keys = gen_list(rng, &KEYS[..3], 1, 2);
        l.app_values = keys
            .iter()
            .map(|k| (k.clone(), gen_value(rng, k)))
            .collect();
        if rng.chance(30) {
            l.app_process = Some(rng.pick(&PROCESSES).to_string());
        }
    }
    if rng.chance(density / 2) {
        for t in gen_list(rng, &TAPS, 1, 2) {
            let trusted = rng.chance(40);
            l.taps.push((t, trusted));
        }
        if !top && rng.chance(40) {
            let excl = rng.pick(&TAPS).to_string();
            if !l.taps.iter().any(|(t, _)| t == &excl) {
                l.taps.push((format!("-{excl}"), false));
            }
        }
    }
    if rng.chance(density) {
        l.formulae = gen_list(rng, &FORMULAE, 1, 3);
        if !top && rng.chance(50) {
            let excl = rng.pick(&FORMULAE).to_string();
            if !l.formulae.contains(&excl) {
                l.formulae.push(format!("-{excl}"));
            }
        }
    }
    if rng.chance(density) {
        l.casks = gen_list(rng, &CASKS, 1, 3);
        if rng.chance(40) {
            l.cask_appdir = Some("/Applications".to_string());
        }
        if !top && rng.chance(50) {
            let excl = rng.pick(&CASKS).to_string();
            if !l.casks.contains(&excl) {
                l.casks.push(format!("-{excl}"));
            }
        }
    }
    if rng.chance(25) {
        let mut m: Vec<(String, u64)> = MAS.iter().map(|(n, i)| (n.to_string(), *i)).collect();
        rng.shuffle(&mut m);
        m.truncate(rng.range(1, 2));
        l.appstore = m;
        if !top && rng.chance(40) {
            let (n, id) = rng.pick(&MAS);
            if !l.appstore.iter().any(|(_, i)| i == id) {
                l.appstore_excl.push(if rng.chance(50) {
                    format!("-{id}")
                } else {
                    format!("-{n}")
                });
            }
        }
    }
    if rng.chance(density) {
        if rng.chance(75) {
            let mut left = gen_list(rng, &APPS, 1, 4);
            if rng.chance(30) {
                left.insert(rng.below(left.len() + 1), "spacer".into());
            }
            l.dock_left = Some(left);
        }
        if rng.chance(60) {
            l.dock_right = Some(gen_list(rng, &FOLDERS, 0, 2));
        }
        if l.dock_left.is_none() && l.dock_right.is_none() {
            l.dock_left = Some(gen_list(rng, &APPS, 1, 3));
        }
    }
    if rng.chance(density) {
        let keys = gen_list(rng, &APPEARANCE_KEYS, 1, 3);
        l.appearance = keys
            .iter()
            .map(|k| (k.clone(), gen_appearance(rng, k)))
            .collect();
    }
    if rng.chance(density) {
        let mut names = gen_list(rng, &EXTRAS, 1, 3);
        let n = rng.below(names.len() + 1);
        l.hide = names.split_off(n);
        l.show = names;
        if !top && rng.chance(25) {
            let list = if rng.chance(50) && !l.hide.is_empty() {
                &mut l.hide
            } else {
                &mut l.show
            };
            if !list.is_empty() {
                let i = rng.below(list.len());
                list[i] = format!("-{}", list[i]);
            }
        }
    }
    if rng.chance(density) {
        let files = gen_list(rng, &FILES, 1, 2);
        l.files_mode = files
            .into_iter()
            .map(|f| (f, rng.pick(&MODES).to_string()))
            .collect();
    }
    if rng.chance(if top { 35 } else { 18 }) {
        l.wallpaper = Some(gen_wallpaper(rng));
    }
    if rng.chance(if top { 35 } else { 18 }) {
        l.terminal = Some((rng.pick(&TERMINAL_FILES).to_string(), rng.chance(40)));
    }
    l
}

fn keep_one_section(l: &mut LayerSpec, app_domain: &str, app_keys: &[String]) {
    let theirs = |k: &str| app_keys.iter().any(|a| a == k.trim_start_matches('-'));
    l.app_values.retain(|(k, _)| theirs(k));
    if let Some(values) = l.defaults.get_mut(app_domain) {
        values.retain(|(k, _)| !theirs(k));
    }
    if let Some(keys) = l.resets.get_mut(app_domain) {
        keys.retain(|k| !theirs(k));
    }
    l.defaults.retain(|_, values| !values.is_empty());
    l.resets.retain(|_, keys| !keys.is_empty());
}

fn share_a_domain(rng: &mut Rng, cfg: &mut ConfigSpec) {
    cfg.app_domain = rng.pick(&DOMAINS[1..]).to_string();
    let mut some = || -> Vec<String> {
        let keys = KEYS[..3].iter().filter(|_| rng.chance(50));
        keys.map(|k| k.to_string()).collect()
    };
    let (own, shared) = (some(), some());
    let layers = std::iter::once(&mut cfg.shared)
        .chain(cfg.profile_layers.values_mut())
        .chain(cfg.machine_layers.values_mut());
    for l in layers {
        keep_one_section(l, &cfg.app_domain, &own);
    }
    if let Some(base) = &mut cfg.base {
        keep_one_section(base, &cfg.app_domain, &shared);
    }
    cfg.app_keys = own;
}

fn gen_base(rng: &mut Rng, cfg: &ConfigSpec) -> LayerSpec {
    let top = rng.chance(50);
    let mut l = gen_layer(rng, cfg, top);
    l.files_mode.clear();
    l.wallpaper = None;
    l.terminal = None;
    l
}

fn gen_config(rng: &mut Rng, with_base: bool) -> ConfigSpec {
    let mut cfg = ConfigSpec::default();
    let wide = rng.chance(35);
    let n_machines = if wide {
        rng.range(3, 4)
    } else {
        rng.range(2, 3)
    };
    let n_profiles = if wide { 3 } else { rng.range(0, 2) };
    cfg.profiles = PROFILE_NAMES[..n_profiles]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for m in &MACHINE_NAMES[..n_machines] {
        let mut ps: Vec<String> = cfg
            .profiles
            .iter()
            .filter(|_| rng.chance(50))
            .cloned()
            .collect();
        if wide {
            rng.shuffle(&mut ps);
        } else if rng.chance(30) {
            ps.reverse();
        }
        if !ps.is_empty() && rng.chance(8) {
            let twice = ps[rng.below(ps.len())].clone();
            let at = rng.below(ps.len() + 1);
            ps.insert(at, twice);
        }
        cfg.machines.push((m.to_string(), ps));
    }
    if rng.chance(60) {
        cfg.app_name = "Stats".into();
        cfg.app_domain = "eu.exelban.Stats".into();
    }
    cfg.with_comments = rng.chance(70);
    if rng.chance(15) {
        cfg.max_repo_size = Some(4);
    }
    cfg.shared = gen_layer(rng, &cfg, true);
    for p in cfg.profiles.clone() {
        let l = gen_layer(rng, &cfg, false);
        cfg.profile_layers.insert(p, l);
    }
    for (m, _) in cfg.machines.clone() {
        let l = gen_layer(rng, &cfg, false);
        cfg.machine_layers.insert(m, l);
    }
    cfg.app_keys = KEYS[..3].iter().map(|k| k.to_string()).collect();
    if with_base {
        cfg.base = Some(gen_base(rng, &cfg));
        if !cfg.app_name.is_empty() && rng.chance(70) {
            share_a_domain(rng, &mut cfg);
        }
    }
    if !cfg.app_name.is_empty() {
        let any_values = std::iter::once(&cfg.shared)
            .chain(cfg.base.iter())
            .chain(cfg.profile_layers.values())
            .chain(cfg.machine_layers.values())
            .any(|l| !l.app_values.is_empty() || l.app_process.is_some());
        if any_values {
            match cfg.base.as_mut() {
                Some(b) if rng.chance(50) => {
                    b.app_domain = true;
                    cfg.shared.app_domain = rng.chance(30);
                }
                _ => cfg.shared.app_domain = true,
            }
        } else {
            cfg.app_name.clear();
            cfg.shared.app_domain = false;
            for l in cfg.base.iter_mut().chain(cfg.profile_layers.values_mut()) {
                l.app_domain = false;
            }
            for l in cfg.machine_layers.values_mut() {
                l.app_domain = false;
            }
        }
    }
    for f in TERMINAL_FILES {
        cfg.term_files.insert(f.to_string(), gen_term(rng));
    }
    for f in REPO_PICTURES {
        cfg.wall_files.insert(
            f.to_string(),
            format!("GIF89a\u{1}IMG {f} v{}", rng.below(2)),
        );
    }
    cfg
}

fn all_layers(cfg: &ConfigSpec) -> Vec<&LayerSpec> {
    let mut v = vec![&cfg.shared];
    v.extend(cfg.base.iter());
    v.extend(cfg.profile_layers.values());
    v.extend(cfg.machine_layers.values());
    v
}

fn q(s: &str) -> String {
    format!("{s:?}")
}

fn tkey(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.to_string()
    } else {
        q(s)
    }
}

struct Render<'a> {
    out: String,
    seed: u64,
    with: bool,
    cm: &'a mut Comments,
}

impl<'a> Render<'a> {
    fn decide(&self, what: &str, slot: u64, percent: u64) -> bool {
        mix(self.seed, what, slot) % 100 < percent
    }

    fn header(&mut self, label: &str, path: &[&str], text: &str) {
        if self.with && self.decide(&format!("table {label} {path:?}"), 0, 30) {
            let m = self.cm.mark(
                Anchor::Table(label.into(), path.iter().map(|s| s.to_string()).collect()),
                "own",
            );
            writeln!(self.out, "{m}").unwrap();
        }
        writeln!(self.out, "[{text}]").unwrap();
    }

    fn kv(&mut self, anchor: Anchor, key: &str, value: &str) {
        let what = format!("{anchor:?}");
        if self.with && self.decide(&what, 1, 25) {
            let m = self.cm.mark(anchor.clone(), "own");
            writeln!(self.out, "{m}").unwrap();
        }
        write!(self.out, "{key} = {value}").unwrap();
        if self.with && self.decide(&what, 2, 35) {
            let m = self.cm.mark(anchor, "eol");
            write!(self.out, " {m}").unwrap();
        }
        self.out.push('\n');
    }

    fn array(&mut self, label: &str, path: &[&str], key: &str, items: &[(String, String)]) {
        let p: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        let arr = format!("{label} {path:?} {key}");
        let any = self.with && self.decide(&arr, 0, 55);
        if !any && items.len() <= 3 {
            let texts: Vec<&str> = items.iter().map(|(t, _)| t.as_str()).collect();
            writeln!(self.out, "{key} = [{}]", texts.join(", ")).unwrap();
            return;
        }
        write!(self.out, "{key} = [").unwrap();
        if self.with && self.decide(&arr, 1, 25) {
            let m = self
                .cm
                .mark(Anchor::Array(label.into(), p.clone(), key.into()), "top");
            write!(self.out, " {m}").unwrap();
        }
        self.out.push('\n');
        for (i, (text, name)) in items.iter().enumerate() {
            let elem = Anchor::Elem(label.into(), p.clone(), key.into(), name.clone());
            let what = format!("{elem:?}");
            if self.with && self.decide(&what, 1, 30) {
                let m = self.cm.mark(elem.clone(), "own");
                writeln!(self.out, "  {m}").unwrap();
            }
            let last = i + 1 == items.len();
            let comma = !last || self.decide(&what, 3, 60);
            write!(self.out, "  {text}{}", if comma { "," } else { "" }).unwrap();
            if self.with && self.decide(&what, 2, 40) {
                let m = self.cm.mark(elem, "eol");
                write!(self.out, " {m}").unwrap();
            }
            self.out.push('\n');
        }
        if self.with && self.decide(&arr, 2, 25) {
            let m = self
                .cm
                .mark(Anchor::Array(label.into(), p, key.into()), "trailing");
            writeln!(self.out, "  {m}").unwrap();
        }
        writeln!(self.out, "]").unwrap();
    }

    fn strings(&mut self, label: &str, path: &[&str], key: &str, names: &[String]) {
        let items: Vec<(String, String)> = names.iter().map(|n| (q(n), n.clone())).collect();
        self.array(label, path, key, &items);
    }

    fn root_keys(&mut self, label: &str, l: &LayerSpec) {
        if let Some(w) = l.wallpaper.as_ref().filter(|w| w.inline) {
            self.kv(
                Anchor::Key(label.into(), vec![], "wallpaper".into()),
                "wallpaper",
                &format!("{{ source = {}, path = {} }}", q(&w.source), q(&w.path)),
            );
        }
        if let Some((rel, true)) = &l.terminal {
            self.kv(
                Anchor::Key(label.into(), vec![], "terminal".into()),
                "terminal",
                &format!("{{ plist = {} }}", q(rel)),
            );
        }
    }

    fn layer(&mut self, cfg: &ConfigSpec, label: &str, prefix: &str, l: &LayerSpec) {
        let p = |s: &str| format!("{prefix}{s}");
        let has_packages = !l.taps.is_empty()
            || !l.formulae.is_empty()
            || !l.casks.is_empty()
            || !l.appstore.is_empty()
            || !l.appstore_excl.is_empty();
        if has_packages {
            self.header(label, &["packages"], &p("packages"));
            if !l.taps.is_empty() {
                let items: Vec<(String, String)> = l
                    .taps
                    .iter()
                    .map(|(t, trusted)| {
                        if *trusted && !t.starts_with('-') {
                            (format!("{{ name = {}, trusted = true }}", q(t)), t.clone())
                        } else {
                            (q(t), t.clone())
                        }
                    })
                    .collect();
                self.array(label, &["packages"], "taps", &items);
            }
            if !l.formulae.is_empty() {
                self.strings(label, &["packages"], "formulae", &l.formulae);
            }
            if !l.casks.is_empty() {
                let items: Vec<(String, String)> = l
                    .casks
                    .iter()
                    .enumerate()
                    .map(|(i, c)| match (&l.cask_appdir, i) {
                        (Some(dir), 0) if !c.starts_with('-') => (
                            format!("{{ name = {}, appdir = {} }}", q(c), q(dir)),
                            c.clone(),
                        ),
                        _ => (q(c), c.clone()),
                    })
                    .collect();
                self.array(label, &["packages"], "casks", &items);
            }
            if !l.appstore.is_empty() || !l.appstore_excl.is_empty() {
                let mut items: Vec<(String, String)> = l
                    .appstore
                    .iter()
                    .map(|(n, id)| (format!("{{ name = {}, id = {id} }}", q(n)), n.clone()))
                    .collect();
                items.extend(l.appstore_excl.iter().map(|e| (q(e), e.clone())));
                self.array(label, &["packages"], "appstore", &items);
            }
            self.out.push('\n');
        }
        for (domain, keys) in &l.defaults {
            self.header(
                label,
                &["defaults", domain],
                &p(&format!("defaults.{}", q(domain))),
            );
            for (k, v) in keys {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["defaults".into(), domain.clone()],
                        k.clone(),
                    ),
                    &tkey(k),
                    &v.toml(),
                );
            }
            self.out.push('\n');
        }
        for (domain, keys) in &l.host {
            self.header(
                label,
                &["defaults_host", domain],
                &p(&format!("defaults_host.{}", q(domain))),
            );
            for (k, v) in keys {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["defaults_host".into(), domain.clone()],
                        k.clone(),
                    ),
                    &tkey(k),
                    &v.toml(),
                );
            }
            self.out.push('\n');
        }
        if !l.resets.is_empty() {
            self.header(label, &["defaults_reset"], &p("defaults_reset"));
            for (domain, keys) in &l.resets {
                self.strings(label, &["defaults_reset"], &q(domain), keys);
            }
            self.out.push('\n');
        }
        if l.app_domain || l.app_process.is_some() {
            let app = cfg.app_name.clone();
            self.header(label, &["apps", &app], &p(&format!("apps.{app}")));
            if l.app_domain {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["apps".into(), app.clone()],
                        "domain".into(),
                    ),
                    "domain",
                    &q(&cfg.app_domain),
                );
            }
            if let Some(proc_name) = &l.app_process {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["apps".into(), app.clone()],
                        "process".into(),
                    ),
                    "process",
                    &q(proc_name),
                );
            }
            self.out.push('\n');
        }
        if !l.app_values.is_empty() {
            let app = cfg.app_name.clone();
            self.header(
                label,
                &["apps", &app, "values"],
                &p(&format!("apps.{app}.values")),
            );
            for (k, v) in &l.app_values {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["apps".into(), app.clone(), "values".into()],
                        k.clone(),
                    ),
                    &tkey(k),
                    &v.toml(),
                );
            }
            self.out.push('\n');
        }
        if !l.appearance.is_empty() {
            self.header(label, &["appearance"], &p("appearance"));
            for (k, v) in &l.appearance {
                self.kv(
                    Anchor::Key(label.into(), vec!["appearance".into()], k.clone()),
                    k,
                    &v.toml(),
                );
            }
            self.out.push('\n');
        }
        if !l.hide.is_empty() || !l.show.is_empty() {
            self.header(label, &["menubar"], &p("menubar"));
            if !l.hide.is_empty() {
                self.strings(label, &["menubar"], "hide_extras", &l.hide);
            }
            if !l.show.is_empty() {
                self.strings(label, &["menubar"], "show_extras", &l.show);
            }
            self.out.push('\n');
        }
        if l.dock_left.is_some() || l.dock_right.is_some() {
            self.header(label, &["dock"], &p("dock"));
            if let Some(left) = &l.dock_left {
                self.strings(label, &["dock"], "left", left);
            }
            if let Some(right) = &l.dock_right {
                self.strings(label, &["dock"], "right", right);
            }
            self.out.push('\n');
        }
        if !l.files_mode.is_empty() {
            self.header(label, &["files", "mode"], &p("files.mode"));
            for (rel, mode) in &l.files_mode {
                self.kv(
                    Anchor::Key(
                        label.into(),
                        vec!["files".into(), "mode".into()],
                        rel.clone(),
                    ),
                    &q(rel),
                    &q(mode),
                );
            }
            self.out.push('\n');
        }
        if let Some(w) = l.wallpaper.as_ref().filter(|w| !w.inline) {
            self.header(label, &["wallpaper"], &p("wallpaper"));
            self.kv(
                Anchor::Key(label.into(), vec!["wallpaper".into()], "source".into()),
                "source",
                &q(&w.source),
            );
            self.kv(
                Anchor::Key(label.into(), vec!["wallpaper".into()], "path".into()),
                "path",
                &q(&w.path),
            );
            self.out.push('\n');
        }
        if let Some((rel, false)) = &l.terminal {
            self.header(label, &["terminal"], &p("terminal"));
            self.kv(
                Anchor::Key(label.into(), vec!["terminal".into()], "plist".into()),
                "plist",
                &q(rel),
            );
            self.out.push('\n');
        }
    }
}

fn render(cfg: &ConfigSpec, seed: u64, cm: &mut Comments) -> String {
    let mut r = Render {
        out: String::new(),
        seed,
        with: cfg.with_comments,
        cm,
    };
    r.root_keys("shared", &cfg.shared);
    if !r.out.is_empty() {
        r.out.push('\n');
    }
    let shared_first = r.decide("shared first", 0, 50);
    if shared_first {
        r.layer(cfg, "shared", "", &cfg.shared);
    }
    for p in &cfg.profiles {
        let label = format!("profile:{p}");
        r.header(&label, &[], &format!("profile.{p}"));
        if let Some(l) = cfg.profile_layers.get(p) {
            r.root_keys(&label, l);
        }
        r.out.push('\n');
        if let Some(l) = cfg.profile_layers.get(p) {
            r.layer(cfg, &label, &format!("profile.{p}."), l);
        }
    }
    for (m, profiles) in &cfg.machines {
        let label = format!("machine:{m}");
        r.header(&label, &[], &format!("machine.{m}"));
        if !profiles.is_empty() {
            let texts: Vec<String> = profiles.iter().map(|p| q(p)).collect();
            writeln!(r.out, "profiles = [{}]", texts.join(", ")).unwrap();
        }
        if let Some(l) = cfg.machine_layers.get(m) {
            r.root_keys(&label, l);
        }
        r.out.push('\n');
        if let Some(l) = cfg.machine_layers.get(m) {
            r.layer(cfg, &label, &format!("machine.{m}."), l);
        }
    }
    if !shared_first {
        r.layer(cfg, "shared", "", &cfg.shared);
    }
    if let Some(max) = cfg.max_repo_size {
        writeln!(r.out, "[settings]\nwallpaper_max_repo_size = {max}").unwrap();
    }
    r.out
}

fn dict(pairs: Vec<(String, Value)>) -> Value {
    let mut d = Dictionary::new();
    for (k, v) in pairs {
        d.insert(k, v);
    }
    Value::Dictionary(d)
}

#[derive(Clone, Debug, Default)]
struct MacSpec {
    defaults: BTreeMap<String, Option<BTreeMap<String, TVal>>>,
    host: BTreeMap<String, Option<BTreeMap<String, TVal>>>,
    formulae: Vec<(String, bool)>,
    casks: Vec<String>,
    taps: Vec<String>,
    mas: Vec<(u64, String)>,
    dock_left: Vec<String>,
    dock_right: Vec<String>,
    on_disk: BTreeSet<String>,
    global: BTreeMap<String, TVal>,
    extras: Vec<String>,
    home_files: BTreeMap<String, (String, Option<u32>)>,
    repo_files: BTreeMap<String, String>,
    wall: Vec<String>,
    pictures: BTreeMap<String, String>,
    terminal: Option<TermSpec>,
    running: bool,
}

fn expand(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(r) => format!("{HOME}/{r}"),
        None => p.to_string(),
    }
}

fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn wall_target(w: &heimr::config::Wallpaper) -> Option<String> {
    let path = w.path.as_deref()?;
    Some(match w.source.as_str() {
        "file" => format!("{HOME}/Pictures/heimr/{}", basename(path)),
        _ => expand(path),
    })
}

fn gen_domain_values(
    rng: &mut Rng,
    want: Vec<(String, toml::Value)>,
    keys: &[&str],
) -> Option<BTreeMap<String, TVal>> {
    if rng.chance(8) {
        return None;
    }
    let mut out: BTreeMap<String, TVal> = BTreeMap::new();
    for (k, v) in want {
        match rng.below(4) {
            0 => {}
            1 => {
                out.insert(k.clone(), gen_value(rng, &k));
            }
            _ => {
                out.insert(k.clone(), TVal::from_toml(&v));
            }
        }
    }
    for k in keys {
        if !out.contains_key(*k) && rng.chance(20) {
            out.insert(k.to_string(), gen_value(rng, k));
        }
    }
    Some(out)
}

fn gen_mac(rng: &mut Rng, cfg: &ConfigSpec, machine: &str) -> MacSpec {
    let mut mac = MacSpec::default();
    let text = {
        let mut cm = Comments::default();
        render(cfg, 1, &mut cm)
    };
    use_base(cfg);
    let desired = cfgp(&text).unwrap().desired_for(machine).unwrap();
    let mut domains: BTreeSet<String> = BTreeSet::new();
    let mut host_domains: BTreeSet<String> = BTreeSet::new();
    for l in all_layers(cfg) {
        domains.extend(l.defaults.keys().cloned());
        domains.extend(l.resets.keys().cloned());
        host_domains.extend(l.host.keys().cloned());
    }
    if !cfg.app_name.is_empty() {
        domains.insert(cfg.app_domain.clone());
    }
    for d in domains {
        let app = desired
            .apps
            .get(&cfg.app_name)
            .filter(|_| d == cfg.app_domain);
        let single = desired.defaults.get(&(d.clone(), false));
        let want: Vec<(String, toml::Value)> = app
            .into_iter()
            .flat_map(|a| &a.values)
            .chain(single.into_iter().flatten())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let values = gen_domain_values(rng, want, &KEYS);
        mac.defaults.insert(d, values);
    }
    for d in host_domains {
        let want: Vec<(String, toml::Value)> = desired
            .defaults
            .get(&(d.clone(), true))
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let values = gen_domain_values(rng, want, &HOST_KEYS);
        mac.host.insert(d, values);
    }
    for f in FORMULAE {
        if f != "zeta" && rng.chance(50) {
            mac.formulae.push((f.to_string(), rng.chance(80)));
        }
    }
    for c in CASKS {
        if rng.chance(50) {
            mac.casks.push(c.to_string());
        }
    }
    for t in TAPS {
        if rng.chance(40) {
            mac.taps.push(t.to_string());
        }
    }
    for (n, id) in MAS {
        if rng.chance(40) {
            mac.mas.push((id, n.to_string()));
        }
    }
    for a in APPS {
        if rng.chance(70) {
            mac.on_disk.insert(a.to_string());
        }
    }
    for f in FOLDERS {
        if rng.chance(70) {
            mac.on_disk.insert(f.to_string());
        }
    }
    let same = rng.chance(40);
    if let (true, Some(dock)) = (same, &desired.dock) {
        mac.dock_left = dock.left.clone().unwrap_or_default();
        mac.dock_right = dock.right.clone().unwrap_or_default();
    } else {
        mac.dock_left = gen_list(rng, &APPS, 0, 3);
        if rng.chance(30) {
            mac.dock_left
                .insert(rng.below(mac.dock_left.len() + 1), "spacer".into());
        }
        mac.dock_right = gen_list(rng, &FOLDERS, 0, 2);
    }
    for a in mac.dock_left.iter().chain(mac.dock_right.iter()) {
        if a != "spacer" && rng.chance(85) {
            mac.on_disk.insert(a.clone());
        }
    }
    for (friendly, key) in heimr::areas::appearance::KEYS {
        let want = desired.appearance.get(friendly);
        let set: Option<TVal> = match rng.below(3) {
            0 => None,
            1 => match friendly {
                "dark" => Some(TVal::Str("Dark".into())),
                "auto_switch" => Some(TVal::Bool(true)),
                "accent" => Some(TVal::Int([4, 0, -1, 7][rng.below(4)])),
                "highlight" => Some(TVal::Str(
                    ["0.698039 0.843137 1.000000 Blue", "0.1 0.2 0.3 Other"][rng.below(2)].into(),
                )),
                "scrollbars" => Some(TVal::Str(["Always", "Automatic"][rng.below(2)].into())),
                _ => Some(TVal::Str(["Dark", "Light"][rng.below(2)].into())),
            },
            _ => want.and_then(
                |v| match heimr::areas::appearance::to_plist(friendly, v).ok()? {
                    heimr::model::Val::Plist(Value::String(s)) => Some(TVal::Str(s)),
                    heimr::model::Val::Plist(Value::Integer(i)) => Some(TVal::Int(i.as_signed()?)),
                    heimr::model::Val::Plist(Value::Boolean(b)) => Some(TVal::Bool(b)),
                    _ => None,
                },
            ),
        };
        if let Some(v) = set {
            mac.global.insert(key.to_string(), v);
        }
    }
    for e in EXTRAS {
        if rng.chance(50) {
            mac.extras.push(e.to_string());
        }
    }
    let mut rels: BTreeSet<String> = BTreeSet::new();
    for l in all_layers(cfg) {
        rels.extend(l.files_mode.iter().map(|(r, _)| r.clone()));
    }
    if rng.chance(50) {
        rels.insert(rng.pick(&FILES).to_string());
    }
    let dirs = all_layers_folders(cfg);
    for rel in &rels {
        for d in &dirs {
            let p = if d == "files/home" { 80 } else { 30 };
            if rng.chance(p) {
                mac.repo_files.insert(
                    format!("{d}/{rel}"),
                    format!("{d} {rel} v{}\n", rng.below(3)),
                );
            }
        }
        if rng.chance(75) {
            let content = if rng.chance(50) {
                mac.repo_files
                    .get(&format!("files/home/{rel}"))
                    .cloned()
                    .unwrap_or_else(|| format!("mac {rel}\n"))
            } else {
                format!("mac {rel} v{}\n", rng.below(3))
            };
            let mode = match rng.below(4) {
                0 => None,
                1 => Some(0o600),
                2 => Some(0o644),
                _ => Some(0o755),
            };
            mac.home_files.insert(rel.clone(), (content, mode));
        }
    }
    for extra in FILES {
        if !mac.home_files.contains_key(extra) && rng.chance(30) {
            mac.home_files.insert(
                extra.to_string(),
                (format!("mac {extra} extra\n"), Some(0o644)),
            );
        }
    }
    let picture_pool: Vec<String> = vec![
        SYSTEM_PICTURES[0].to_string(),
        SYSTEM_PICTURES[1].to_string(),
        format!("{HOME}/Pictures/lake.jpg"),
        format!("{HOME}/Pictures/heimr/lake.jpg"),
        format!("{HOME}/Pictures/heimr/peak.png"),
        format!("{HOME}/Pictures/mine.jpg"),
        "/Library/Desktop Pictures/corp.jpg".to_string(),
    ];
    let repo_lake = cfg
        .wall_files
        .get(REPO_PICTURES[0])
        .cloned()
        .unwrap_or_default();
    let repo_peak = cfg
        .wall_files
        .get(REPO_PICTURES[1])
        .cloned()
        .unwrap_or_default();
    let content_for = |rng: &mut Rng, p: &str| -> String {
        if p.starts_with("/System/") {
            format!("SYS {}", basename(p))
        } else if p.ends_with("lake.jpg") && rng.chance(50) {
            repo_lake.clone()
        } else if p.ends_with("peak.png") && rng.chance(60) {
            repo_peak.clone()
        } else {
            format!("PIC {p} v{}", rng.below(2))
        }
    };
    let n = match rng.below(20) {
        0 => 0,
        1..=3 => 2,
        _ => 1,
    };
    let mut shown: Vec<String> = Vec::new();
    if let Some(w) = &desired.wallpaper {
        if let Some(t) = wall_target(w) {
            if n > 0 && rng.chance(40) {
                shown.push(t.clone());
                let content = match w.source.as_str() {
                    "file" => w
                        .path
                        .as_ref()
                        .and_then(|p| cfg.wall_files.get(p).cloned())
                        .filter(|_| rng.chance(80))
                        .unwrap_or_else(|| content_for(rng, &t)),
                    _ => content_for(rng, &t),
                };
                mac.pictures.insert(t.clone(), content);
            }
            if w.source != "file" && rng.chance(85) && !mac.pictures.contains_key(&t) {
                let c = content_for(rng, &t);
                mac.pictures.insert(t, c);
            }
        }
    }
    while shown.len() < n {
        let p = rng.pick(&picture_pool).clone();
        if !shown.contains(&p) {
            shown.push(p);
        } else if rng.chance(50) {
            break;
        }
    }
    for p in &shown {
        if !mac.pictures.contains_key(p) {
            let c = content_for(rng, p);
            mac.pictures.insert(p.clone(), c);
        }
    }
    mac.wall = shown;
    if !rng.chance(8) {
        let mut t = match &desired.terminal_plist {
            Some(rel) if rng.chance(50) => cfg.term_files.get(rel).cloned().unwrap_or_default(),
            _ => gen_term(rng),
        };
        if rng.chance(40) {
            let p = rng.pick(&TERM_PROFILES).to_string();
            if rng.chance(50) {
                t.profiles.insert(p, [11, 12, 13][rng.below(3)]);
            } else {
                t.profiles.remove(&p);
            }
        }
        mac.terminal = Some(t);
    }
    mac.running = rng.chance(40);
    mac
}

fn short_formula(n: &str) -> &str {
    n.rsplit('/').next().unwrap_or(n)
}

fn brew_json(formulae: &[(String, bool)], casks: &[String]) -> String {
    let f: Vec<String> = formulae
        .iter()
        .map(|(n, req)| {
            format!(
                "{{\"name\":\"{}\",\"full_name\":\"{n}\",\"installed\":[{{\"installed_on_request\":{req}}}]}}",
                short_formula(n)
            )
        })
        .collect();
    let c: Vec<String> = casks
        .iter()
        .map(|c| format!("{{\"token\":\"{c}\",\"full_token\":\"{c}\"}}"))
        .collect();
    format!(
        "{{\"formulae\":[{}],\"casks\":[{}]}}",
        f.join(","),
        c.join(",")
    )
}

fn mas_text(mas: &[(u64, String)]) -> String {
    mas.iter()
        .map(|(id, n)| format!("{id}  {n}  (1.0)\n"))
        .collect()
}

fn script_packages(sys: &FakeSystem, mac: &MacSpec) {
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        brew_json(&mac.formulae, &mac.casks),
    );
    let mut taps = mac.taps.join("\n");
    if !taps.is_empty() {
        taps.push('\n');
    }
    sys.set_output("brew tap", 0, taps);
    sys.set_output("mas list", 0, mas_text(&mac.mas));
}

fn domain_plist(keys: &BTreeMap<String, TVal>) -> Value {
    dict(keys.iter().map(|(k, v)| (k.clone(), v.plist())).collect())
}

fn dock_tiles(sys: &FakeSystem, specs: &[String], right: bool) -> Value {
    let home = Path::new(HOME);
    Value::Array(
        specs
            .iter()
            .filter_map(|s| heimr::areas::dock::build_tile(s, right, sys, home))
            .collect(),
    )
}

fn all_layers_folders(cfg: &ConfigSpec) -> Vec<String> {
    let mut dirs = vec!["files/home".to_string()];
    dirs.extend(cfg.profiles.iter().map(|p| format!("files/profiles/{p}")));
    dirs.extend(
        cfg.machines
            .iter()
            .map(|(m, _)| format!("files/machines/{m}")),
    );
    dirs
}

fn install_mac(sys: &FakeSystem, cfg: &ConfigSpec, cfg_text: &str, mac: &MacSpec) {
    sys.add_file(Path::new(CONFIG), cfg_text.as_bytes());
    if let Some(b) = use_base(cfg) {
        sys.add_file(Path::new("/repo/base.toml"), b.as_bytes());
    }
    for name in EXTRAS {
        sys.add_dir(Path::new(&heimr::areas::menubar::extra_path(name)));
    }
    let folders = all_layers_folders(cfg);
    let every = |rel: &&str| folders.iter().map(|d| format!("{d}/{rel}")).collect();
    let copies: Vec<Vec<String>> = FILES.iter().map(every).collect();
    committed(sys, &copies.concat());
    for (rel, content) in &mac.repo_files {
        sys.add_file(&Path::new("/repo").join(rel), content.as_bytes());
    }
    for (rel, t) in &cfg.term_files {
        sys.add_file(&Path::new("/repo").join(rel), &xml(&term_value(t)));
    }
    for (rel, content) in &cfg.wall_files {
        sys.add_file(&Path::new("/repo").join(rel), content.as_bytes());
    }
    for (rel, (content, mode)) in &mac.home_files {
        sys.write(&Path::new(HOME).join(rel), content.as_bytes(), *mode)
            .unwrap();
    }
    for (d, keys) in &mac.defaults {
        let cmd = format!("defaults export {d} -");
        match keys {
            None => sys.set_output(&cmd, 1, ""),
            Some(keys) => sys.set_plist(&cmd, &domain_plist(keys)),
        }
    }
    for (d, keys) in &mac.host {
        let cmd = format!("defaults -currentHost export {d} -");
        match keys {
            None => sys.set_output(&cmd, 1, ""),
            Some(keys) => sys.set_plist(&cmd, &domain_plist(keys)),
        }
    }
    script_packages(sys, mac);
    sys.set_output(
        "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_prefix("/usr/bin/sudo -n /opt/homebrew/bin/mas install ", 0, "");
    for p in &mac.on_disk {
        sys.add_dir(Path::new(&expand(p)));
    }
    let mut dock = Dictionary::new();
    if let Some(Some(keys)) = mac.defaults.get("com.apple.dock") {
        for (k, v) in keys {
            dock.insert(k.clone(), v.plist());
        }
    } else {
        dock.insert("tilesize".into(), Value::Integer(48.into()));
    }
    dock.insert(
        "persistent-apps".into(),
        dock_tiles(sys, &mac.dock_left, false),
    );
    dock.insert(
        "persistent-others".into(),
        dock_tiles(sys, &mac.dock_right, true),
    );
    sys.set_plist("defaults export com.apple.dock -", &Value::Dictionary(dock));
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(
            mac.global
                .iter()
                .map(|(k, v)| (k.clone(), v.plist()))
                .collect(),
        ),
    );
    let extras: Vec<Value> = mac
        .extras
        .iter()
        .map(|n| Value::String(heimr::areas::menubar::extra_path(n)))
        .collect();
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(vec![("menuExtras".into(), Value::Array(extras))]),
    );
    for (p, content) in &mac.pictures {
        sys.add_file(Path::new(p), content.as_bytes());
    }
    let mut wall: String = mac.wall.iter().map(|p| format!("{p}\n")).collect();
    if wall.is_empty() {
        wall.push('\n');
    }
    sys.set_output("wallpaper get", 0, wall);
    match &mac.terminal {
        Some(t) => sys.set_plist("defaults export com.apple.Terminal -", &term_value(t)),
        None => sys.set_output("defaults export com.apple.Terminal -", 1, ""),
    }
    if mac.running {
        for p in PROCESSES {
            sys.set_output(&format!("pgrep -x {p}"), 0, "123\n");
        }
    }
}

fn brewfile_name(line: &str, prefix: &str) -> Option<String> {
    let rest = line.strip_prefix(prefix)?.strip_prefix('"')?;
    Some(rest.split('"').next()?.to_string())
}

fn simulate_installs(sys: &FakeSystem, mac: &mut MacSpec, calls: &[String]) -> (usize, usize) {
    let mut changed = false;
    let mut bundles = 0;
    let mut mas_installs = 0;
    if calls.iter().any(|c| c.starts_with("brew bundle install")) {
        bundles += 1;
        if let Some(text) = sys.removed_text(Path::new("/tmp/heimr-Brewfile")) {
            for line in text.lines() {
                if let Some(n) = brewfile_name(line, "brew ") {
                    let full = if n == "zeta" {
                        "acme/tools/zeta".to_string()
                    } else {
                        n
                    };
                    if !mac.formulae.iter().any(|(f, _)| f == &full) {
                        mac.formulae.push((full, true));
                        changed = true;
                    }
                } else if let Some(n) = brewfile_name(line, "cask ") {
                    if !mac.casks.contains(&n) {
                        mac.casks.push(n);
                        changed = true;
                    }
                } else if let Some(n) = brewfile_name(line, "tap ") {
                    if !mac.taps.contains(&n) {
                        mac.taps.push(n);
                        changed = true;
                    }
                }
            }
        }
    }
    for c in calls {
        for id in c
            .strip_prefix("/usr/bin/sudo -n /opt/homebrew/bin/mas install ")
            .into_iter()
            .flat_map(str::split_whitespace)
        {
            mas_installs += 1;
            if let Ok(id) = id.trim().parse::<u64>() {
                if !mac.mas.iter().any(|(i, _)| *i == id) {
                    let name = MAS
                        .iter()
                        .find(|(_, i)| *i == id)
                        .map(|(n, _)| n.to_string())
                        .unwrap_or_else(|| format!("App{id}"));
                    mac.mas.push((id, name));
                    changed = true;
                }
            }
        }
    }
    if changed {
        script_packages(sys, mac);
    }
    (bundles, mas_installs)
}

#[derive(Clone, Debug)]
struct Violation {
    class: String,
    detail: String,
}

fn v(class: &str, detail: String) -> Violation {
    Violation {
        class: class.to_string(),
        detail,
    }
}

fn text_of(sys: &FakeSystem) -> String {
    sys.file_text(Path::new(CONFIG)).unwrap_or_default()
}

fn load<'a>(sys: &'a FakeSystem, machine: &str) -> Result<(Ctx<'a>, State), String> {
    let mut ctx = Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some(machine.to_string()),
        Some(PathBuf::from(STATE)),
    )
    .map_err(|e| format!("{e:#}"))?;
    ctx.interactive = true;
    ctx.terminal = true;
    let state = State::load(sys, &ctx.state_path).map_err(|e| format!("{e:#}"))?;
    Ok((ctx, state))
}

fn state_values(sys: &FakeSystem) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(bytes) = sys.file(Path::new(STATE)) {
        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(entries) = json["entries"].as_object() {
                for (k, v) in entries {
                    out.insert(k.clone(), v["value"].as_str().unwrap_or("").to_string());
                }
            }
        }
    }
    out
}

fn markers_in(text: &str, cm: &Comments) -> BTreeMap<String, usize> {
    cm.anchors
        .iter()
        .map(|(m, _, _)| (m.clone(), text.matches(m.as_str()).count()))
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    heimr::areas::files::sha256(bytes)[..12].to_string()
}

fn repo_file(sys: &FakeSystem, rel: &str) -> String {
    match sys.file(&Path::new("/repo").join(rel)) {
        Some(b) => digest(&b),
        None => "missing".into(),
    }
}

fn files_snapshot(sys: &FakeSystem, dirs: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for d in dirs {
        let dir = Path::new("/repo").join(d);
        for rel in sys.list_files(&dir).unwrap_or_default() {
            let p = dir.join(&rel);
            out.insert(
                p.to_string_lossy().into_owned(),
                digest(&sys.file(&p).unwrap_or_default()),
            );
        }
    }
    out
}

fn pointer_blobs(sys: &FakeSystem, l: &RawLayer, out: &mut BTreeMap<String, String>, tag: &str) {
    if let Some(t) = &l.terminal {
        out.insert(
            format!("{tag} terminal {}", t.plist),
            repo_file(sys, &t.plist),
        );
    }
    if let Some(w) = &l.wallpaper {
        if w.source == "file" {
            if let Some(p) = &w.path {
                out.insert(format!("{tag} wallpaper {p}"), repo_file(sys, p));
            }
        }
    }
    for (d, rel) in &l.defaults_whole {
        out.insert(format!("{tag} whole {d} {rel}"), repo_file(sys, rel));
    }
}

fn resolved_view(sys: &FakeSystem, text: &str, machine: &str) -> String {
    let c = match cfgp(text) {
        Ok(c) => c,
        Err(e) => return format!("parse error: {e:#}"),
    };
    let mut d = match c.desired_for(machine) {
        Ok(d) => d,
        Err(e) => return format!("error: {e:#}"),
    };
    d.shadowed.clear();
    d.show_extras.sort();
    d.hide_extras.sort();
    let mut s = format!("{d:?}");
    let mut dirs = vec!["files/home".to_string()];
    for p in c.profiles_for(machine) {
        dirs.push(format!("files/profiles/{p}"));
    }
    dirs.push(format!("files/machines/{machine}"));
    let mut effective: BTreeMap<String, String> = BTreeMap::new();
    for d in &dirs {
        let dir = Path::new("/repo").join(d);
        for rel in sys.list_files(&dir).unwrap_or_default() {
            let p = dir.join(&rel);
            effective.insert(
                rel.to_string_lossy().into_owned(),
                digest(&sys.file(&p).unwrap_or_default()),
            );
        }
    }
    for (p, h) in effective {
        write!(s, "\n~/{p} {h}").unwrap();
    }
    if let Some(t) = &d.terminal_plist {
        write!(s, "\nterminal {t} {}", repo_file(sys, t)).unwrap();
    }
    if let Some(w) = &d.wallpaper {
        if w.source == "file" {
            if let Some(p) = &w.path {
                write!(s, "\nwallpaper {p} {}", repo_file(sys, p)).unwrap();
            }
        }
    }
    for (dom, rel) in &d.defaults_whole {
        write!(s, "\nwhole {dom} {rel} {}", repo_file(sys, rel)).unwrap();
    }
    s
}

fn desired_exclusive(text: &str, machine: &str, blanked: &[String]) -> String {
    let Ok(mut c) = cfgp(text) else {
        return "parse error".into();
    };
    let blank = |l: &mut RawLayer| {
        let apps = std::mem::take(&mut l.apps);
        *l = RawLayer::default();
        for (name, mut raw) in apps {
            raw.values.clear();
            raw.process = None;
            raw.launch = None;
            l.apps.insert(name, raw);
        }
    };
    blank(&mut c.root.shared);
    for p in blanked {
        if let Some(l) = c.root.profile.get_mut(p) {
            blank(&mut l.layer);
        }
    }
    if let Some(b) = c.base.clone() {
        let mut b = (*b).clone();
        blank(&mut b.layer);
        c.base = Some(std::sync::Arc::new(b));
    }
    match c.desired_for(machine) {
        Ok(d) => format!("{d:?}"),
        Err(e) => format!("error: {e:#}"),
    }
}

fn chain_profiles(cfg: &ConfigSpec, me: &str) -> Vec<String> {
    cfg.machines
        .iter()
        .find(|(m, _)| m == me)
        .map(|(_, ps)| ps.clone())
        .unwrap_or_default()
}

fn other_machines(cfg: &ConfigSpec, me: &str) -> Vec<String> {
    cfg.machines
        .iter()
        .map(|(m, _)| m.clone())
        .filter(|m| m != me)
        .collect()
}

fn exclusive_blobs(
    sys: &FakeSystem,
    text: &str,
    cfg: &ConfigSpec,
    me: &str,
) -> BTreeMap<String, String> {
    let chain = chain_profiles(cfg, me);
    let mut dirs: Vec<String> = other_machines(cfg, me)
        .into_iter()
        .map(|m| format!("files/machines/{m}"))
        .collect();
    dirs.extend(
        cfg.profiles
            .iter()
            .filter(|p| !chain.contains(p))
            .map(|p| format!("files/profiles/{p}")),
    );
    let mut out = files_snapshot(sys, &dirs);
    if let Ok(c) = cfgp(text) {
        for (p, l) in &c.root.profile {
            if !chain.contains(p) {
                pointer_blobs(sys, &l.layer, &mut out, &format!("profile:{p}"));
            }
        }
        for (m, raw) in &c.root.machine {
            if m != me {
                pointer_blobs(sys, &raw.layer, &mut out, &format!("machine:{m}"));
            }
        }
    }
    out
}

fn repo_digest(sys: &FakeSystem) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for rel in sys.list_files(Path::new("/repo")).unwrap_or_default() {
        let p = Path::new("/repo").join(&rel);
        out.insert(
            rel.to_string_lossy().into_owned(),
            digest(&sys.file(&p).unwrap_or_default()),
        );
    }
    out
}

struct Snapshot {
    text: String,
    state: BTreeMap<String, String>,
    full: BTreeMap<String, String>,
    exclusive: BTreeMap<String, String>,
    exclusive_blobs: BTreeMap<String, String>,
    repo: BTreeMap<String, String>,
}

fn snapshot(sys: &FakeSystem, cfg: &ConfigSpec, me: &str) -> Snapshot {
    let text = text_of(sys);
    let chain = chain_profiles(cfg, me);
    let mut full = BTreeMap::new();
    let mut exclusive = BTreeMap::new();
    for (m, _) in &cfg.machines {
        full.insert(m.clone(), resolved_view(sys, &text, m));
        if m != me {
            exclusive.insert(m.clone(), desired_exclusive(&text, m, &chain));
        }
    }
    Snapshot {
        exclusive_blobs: exclusive_blobs(sys, &text, cfg, me),
        repo: repo_digest(sys),
        state: state_values(sys),
        text,
        full,
        exclusive,
    }
}

fn check_parse(text: &str, cfg: &ConfigSpec) -> Result<(), Violation> {
    let c = cfgp(text).map_err(|e| v("a:parse", format!("{e:#}")))?;
    for (m, _) in &cfg.machines {
        c.desired_for(m)
            .map_err(|e| v("a:desired", format!("{m}: {e:#}")))?;
    }
    Ok(())
}

fn writes_of(cfg: &ConfigSpec, d: &heimr::config::Desired) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut add = |domain: &str, key: &str, what: String| {
        out.entry(format!("{domain} {key}")).or_default().push(what);
    };
    for ((domain, host), values) in &d.defaults {
        for (key, value) in values.iter().filter(|_| !host) {
            add(domain, key, format!("defaults {value}"));
        }
    }
    for (domain, keys) in &d.defaults_reset {
        for key in keys {
            add(domain, key, "reset".into());
        }
    }
    if let Some(app) = d.apps.get(&cfg.app_name) {
        for (key, value) in &app.values {
            add(&cfg.app_domain, key, format!("app {value}"));
        }
    }
    out
}

fn check_precedence(text: &str, cfg: &ConfigSpec) -> Result<(), Violation> {
    if cfg.base.is_none() {
        return Ok(());
    }
    let whole = cfgp(text).map_err(|e| v("p:parse", format!("{e:#}")))?;
    for (m, _) in &cfg.machines {
        let Some(own) = whole.without_base(m) else {
            continue;
        };
        let all = whole
            .desired_for(m)
            .map_err(|e| v("p:desired", format!("{m}: {e:#}")))?;
        let all = writes_of(cfg, &all);
        let own = writes_of(cfg, &own);
        for (at, wanted) in &own {
            if all.get(at) != Some(wanted) {
                return Err(v(
                    "p:base-over-project",
                    format!(
                        "{m}: heimr.toml shows {wanted:?} for {at}, this Mac receives {:?}",
                        all.get(at)
                    ),
                ));
            }
        }
        let mut of_the_base = all.iter().filter(|(at, _)| !own.contains_key(*at));
        if let Some((at, both)) = of_the_base.find(|(_, w)| w.len() > 1) {
            return Err(v("p:twice", format!("{m}: {at} is written by {both:?}")));
        }
    }
    Ok(())
}

fn check_slices(text: &str, cfg: &ConfigSpec) -> Result<(), Violation> {
    let doc: DocumentMut = text.parse().map_err(|e| v("s:parse", format!("{e}")))?;
    let c = cfgp(text).map_err(|e| v("s:parse", format!("{e:#}")))?;
    let machines: Vec<String> = cfg.machines.iter().map(|(m, _)| m.clone()).collect();
    let full: Vec<Option<heimr::config::Desired>> =
        machines.iter().map(|m| c.desired_for(m).ok()).collect();
    for area in AREAS {
        for id in filter_pool(area) {
            if id.ends_with('/') || id.ends_with(':') || id.ends_with('.') {
                continue;
            }
            let kind = AreaKind::parse(area).unwrap();
            let eid = EntryId::parse(kind, &id)
                .ok_or_else(|| v("s:slice", format!("{area} {id} is not an entry id")))?;
            let sliced = areas::resolved_values(&c, &doc, &machines, &eid)
                .ok_or_else(|| v("s:slice", format!("{area} {id}: the slice does not load")))?;
            for (i, m) in machines.iter().enumerate() {
                let same = match &full[i] {
                    Some(d) => sliced[i] == areas::entry_value(d, &eid),
                    None => sliced[i]
                        .as_deref()
                        .map(|s| s.starts_with('\u{0}'))
                        .unwrap_or(false),
                };
                if !same {
                    return Err(v(
                        "s:slice",
                        format!(
                            "{m} {area} {id}: the slice gives {:?}, the whole file {:?}",
                            sliced[i],
                            full[i].as_ref().map(|d| areas::entry_value(d, &eid))
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_problems(sys: &FakeSystem, me: &str) -> Result<(), Violation> {
    let (ctx, _) = load(sys, me).map_err(|e| v("b:load", e))?;
    let problems: Vec<String> = commands::problems(&ctx)
        .map_err(|e| v("b:error", format!("{e:#}")))?
        .into_iter()
        .filter(|p| !p.ends_with("is listed twice"))
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(v("b:problems", problems.join("\n")))
    }
}

fn check_unknown(text: &str) -> Result<(), Violation> {
    let doc: DocumentMut = text.parse().map_err(|e| v("c:parse", format!("{e}")))?;
    let unknown = commands::unknown_config_keys(&doc);
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(v("c:unknown", unknown.join("\n")))
    }
}

fn rows_of(
    sys: &FakeSystem,
    me: &str,
    area: Option<&str>,
    filter: Option<&str>,
) -> Result<Vec<commands::Row>, Violation> {
    let (ctx, state) = load(sys, me).map_err(|e| v("rows:load", e))?;
    commands::collect(&ctx, &state, area, filter).map_err(|e| v("rows:collect", format!("{e:#}")))
}

fn settle(sys: &FakeSystem, me: &str) -> Result<(), Violation> {
    let (ctx, mut state) = load(sys, me).map_err(|e| v("settle:load", e))?;
    let rows = commands::collect(&ctx, &state, None, None)
        .map_err(|e| v("settle:collect", format!("{e:#}")))?;
    commands::remember_in_sync(&rows, &mut state);
    state
        .save(ctx.sys)
        .map_err(|e| v("settle:save", format!("{e:#}")))
}

fn describe_rows(rows: &[&commands::Row]) -> String {
    rows.iter()
        .map(|r| {
            format!(
                "{} {:?} repo={} mac={} note={:?}",
                r.entry.key(),
                r.status,
                r.entry.repo_canon(),
                r.entry.mac_canon(),
                r.entry.note
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn left_alone(r: &commands::Row) -> Option<&'static str> {
    if commands::unreadable(r) {
        return Some("unreadable domain");
    }
    let e = &r.entry;
    match (e.area(), &e.mac) {
        (AreaKind::Files, None) => Some("file missing on the Mac"),
        (AreaKind::Apps, None) => Some("app value absent on the Mac, set below"),
        (AreaKind::Defaults, None) if matches!(e.id, EntryId::Default { host: true, .. }) => {
            Some("host key absent on the Mac, set below")
        }
        (AreaKind::Wallpaper, Some(heimr::model::Val::List(l))) if l.len() > 1 => {
            Some("wallpaper differs between screens")
        }
        (AreaKind::Wallpaper, Some(heimr::model::Val::List(l))) if l.is_empty() => {
            Some("no screen reports a picture")
        }
        _ => None,
    }
}

fn kept_above(sys: &FakeSystem, me: &str, to: Option<&str>, r: &commands::Row) -> bool {
    let Some(target) = target_layer(to, me) else {
        return false;
    };
    let Ok((ctx, _)) = load(sys, me) else {
        return false;
    };
    let Ok(doc) = ctx.load_doc() else {
        return false;
    };
    let above = ctx.above(&target);
    if r.entry.area() == AreaKind::Packages {
        let Some((_, name)) = r.entry.id.package() else {
            return false;
        };
        return above.iter().filter(|l| shared_profile(&ctx, l)).any(|l| {
            let text = tomlutil::layer_table_ref(&doc, l)
                .and_then(|t| t.get("packages"))
                .map(|p| p.to_string())
                .unwrap_or_default();
            let bare = name.rsplit('/').next().unwrap_or(name);
            let shown = r.entry.display.clone().unwrap_or_default();
            (!shown.is_empty() && text.contains(&format!("\"-{shown}\"")))
                || text.contains(&format!("\"{name}\""))
                || text.contains(&format!("\"-{name}\""))
                || text.contains(&format!("\"-{bare}\""))
                || text.contains(&format!("name = \"{name}\""))
                || text.contains(&format!("id = {name}"))
        });
    }
    if let EntryId::File(rel) = &r.entry.id {
        return above.iter().filter(|l| shared_profile(&ctx, l)).any(|l| {
            tomlutil::layer_table_ref(&doc, l)
                .and_then(|t| tomlutil::nested_ref(t, &["files", "mode"]))
                .map(|m| m.contains_key(rel))
                .unwrap_or(false)
                || sys.exists(&heimr::copies::layer_dir(&ctx, l).join(rel))
        });
    }
    let Some(origin) = origin_of(&ctx, &doc, &areas::all(), &r.entry) else {
        return false;
    };
    behind_kept(&ctx, &target, &origin)
}

fn shared_profile(ctx: &Ctx, l: &Layer) -> bool {
    match l {
        Layer::Profile(p) => ctx
            .config
            .root
            .machine
            .iter()
            .any(|(m, raw)| *m != ctx.machine && raw.profiles.contains(p)),
        _ => false,
    }
}

fn behind_kept(ctx: &Ctx, target: &Layer, origin: &Layer) -> bool {
    let above = ctx.above(target);
    let Some(at) = above.iter().position(|l| l == origin) else {
        return false;
    };
    above[..=at].iter().any(|l| shared_profile(ctx, l))
}

fn check_capture_sync(
    sys: &FakeSystem,
    me: &str,
    op: &Op,
    exempt: &mut BTreeMap<String, usize>,
) -> Result<usize, Violation> {
    let Op::Capture {
        area,
        to,
        all,
        filter,
        mv,
    } = op
    else {
        return Ok(0);
    };
    let (area, filter, to, all, mv) = (*area, filter.as_deref(), to.as_deref(), *all, *mv);
    let rows = rows_of(sys, me, area, filter)?;
    let named_by_filter = commands::named(&rows, filter);
    let mut checked = 0;
    let mut bad: Vec<&commands::Row> = Vec::new();
    for r in &rows {
        if r.status == Status::Unmanaged && (area.is_none() || mv) {
            continue;
        }
        checked += 1;
        if r.status == Status::InSync && !commands::unreadable(r) {
            continue;
        }
        if let Some(why) = left_alone(r) {
            *exempt.entry(why.to_string()).or_default() += 1;
            continue;
        }
        let named = named_by_filter(r);
        if !all && !named && matches!(r.status, Status::Apply | Status::Conflict | Status::New) {
            *exempt
                .entry("the other direction needs the entry named".to_string())
                .or_default() += 1;
            continue;
        }
        if !named && r.status == Status::New && in_key_folder(&r.entry) {
            *exempt
                .entry("a new file among keys and logins needs its path".to_string())
                .or_default() += 1;
            continue;
        }
        if kept_above(sys, me, to, r) {
            *exempt
                .entry("a profile other Macs use without the target still wins".to_string())
                .or_default() += 1;
            continue;
        }
        bad.push(r);
    }
    if bad.is_empty() {
        Ok(checked)
    } else {
        Err(v(
            &format!("d:{}", bad[0].entry.area()),
            describe_rows(&bad),
        ))
    }
}

fn in_key_folder(e: &heimr::model::Entry) -> bool {
    matches!(&e.id, heimr::model::EntryId::File(rel) if heimr::areas::files::in_key_folder(rel))
}

fn check_apply_sync(
    sys: &FakeSystem,
    me: &str,
    area: Option<&str>,
    filter: Option<&str>,
    all: bool,
) -> Result<usize, Violation> {
    let rows = rows_of(sys, me, area, filter)?;
    let named = commands::named(&rows, filter);
    let relevant: Vec<&commands::Row> = rows
        .iter()
        .filter(|r| r.status != Status::Unmanaged)
        .filter(|r| {
            all || named(r) || !matches!(r.status, Status::Capture | Status::Conflict | Status::New)
        })
        .collect();
    let bad: Vec<&commands::Row> = relevant
        .iter()
        .copied()
        .filter(|r| r.status != Status::InSync)
        .filter(|r| !commands::unreadable(r))
        .collect();
    if bad.is_empty() {
        Ok(relevant.len())
    } else {
        Err(v(
            &format!("i:{}", bad[0].entry.area()),
            describe_rows(&bad),
        ))
    }
}

fn rows_with(sys: &FakeSystem, me: &str, config: &str) -> Result<Vec<commands::Row>, Violation> {
    let now = text_of(sys);
    let path = Path::new("/repo/heimr.toml");
    sys.add_file(path, config.as_bytes());
    let rows = rows_of(sys, me, None, None);
    sys.add_file(path, now.as_bytes());
    rows
}

type MacValues = BTreeMap<String, String>;

fn mac_values(sys: &FakeSystem, me: &str, config: &str) -> Result<MacValues, Violation> {
    let rows = rows_with(sys, me, config)?;
    let value = |r: &commands::Row| (r.entry.key(), r.entry.mac_canon());
    Ok(rows.iter().map(value).collect())
}

fn check_undo(sys: &FakeSystem, me: &str, had: &[(String, MacValues)]) -> Result<usize, Violation> {
    let mut back = 0;
    for (config, had) in had {
        let rows = rows_with(sys, me, config)?;
        let changed = |r: &&commands::Row| had.get(&r.entry.key()) != Some(&r.entry.mac_canon());
        let taken: Vec<&commands::Row> = rows.iter().filter(changed).collect();
        back += taken.len();
        let lost: Vec<&commands::Row> = taken
            .into_iter()
            .filter(|r| r.status == Status::Apply)
            .collect();
        if !lost.is_empty() {
            return Err(v("u:applied-again", describe_rows(&lost)));
        }
    }
    Ok(back)
}

fn layer_tables(doc: &DocumentMut) -> Vec<(String, &dyn TableLike)> {
    let mut out: Vec<(String, &dyn TableLike)> =
        vec![("shared".into(), doc.as_table() as &dyn TableLike)];
    for group in ["profile", "machine"] {
        if let Some(t) = doc.as_table().get(group).and_then(Item::as_table_like) {
            for (name, item) in t.iter() {
                if let Some(l) = item.as_table_like() {
                    out.push((format!("{group}:{name}"), l));
                }
            }
        }
    }
    out
}

fn list_names(arr: &toml_edit::Array, key: &str) -> Vec<String> {
    arr.iter()
        .map(|x| {
            if key == "appstore" {
                if let Some(t) = x.as_inline_table() {
                    if let Some(id) = t.get("id").and_then(|i| i.as_integer()) {
                        return format!("id:{id}");
                    }
                }
            }
            tomlutil::value_name(x)
        })
        .collect()
}

fn check_lists(text: &str) -> Result<(), Violation> {
    let doc: DocumentMut = text.parse().map_err(|e| v("g:parse", format!("{e}")))?;
    let mut bad = Vec::new();
    for (label, t) in layer_tables(&doc) {
        let mut lists: Vec<(String, String, Vec<String>)> = Vec::new();
        for (path, keys) in [
            (
                "packages",
                vec![
                    "taps", "formulae", "casks", "appstore", "vscode", "cargo", "go", "npm", "uv",
                ],
            ),
            ("dock", vec!["left", "right"]),
            ("menubar", vec!["hide_extras", "show_extras"]),
            ("files", vec!["early", "secrets"]),
        ] {
            if let Some(sub) = tomlutil::nested_ref(t, &[path]) {
                for k in keys {
                    if let Some(arr) = sub.get(k).and_then(Item::as_array) {
                        lists.push((format!("{path}.{k}"), k.to_string(), list_names(arr, k)));
                    }
                }
            }
        }
        if let Some(sub) = tomlutil::nested_ref(t, &["defaults_reset"]) {
            for (d, item) in sub.iter() {
                if let Some(arr) = item.as_array() {
                    lists.push((
                        format!("defaults_reset.{d}"),
                        d.to_string(),
                        list_names(arr, ""),
                    ));
                }
            }
        }
        for (where_, key, names) in &lists {
            let mut seen = BTreeSet::new();
            for n in names {
                let spacer = where_.starts_with("dock.") && n.starts_with("spacer");
                if !spacer && !seen.insert(n.clone()) {
                    bad.push(format!("{label} {where_}: {n:?} listed twice: {names:?}"));
                }
            }
            for n in names {
                if let Some(rest) = n.strip_prefix('-') {
                    let hit = names
                        .iter()
                        .any(|x| x == rest || (key == "appstore" && x == &format!("id:{rest}")));
                    if hit {
                        bad.push(format!(
                            "{label} {where_}: {n:?} coexists with {rest:?}: {names:?}"
                        ));
                    }
                }
            }
        }
        let find = |k: &str| {
            lists
                .iter()
                .find(|(w, _, _)| w == &format!("menubar.{k}"))
                .map(|(_, _, n)| n.clone())
        };
        if let (Some(h), Some(s)) = (find("hide_extras"), find("show_extras")) {
            for n in &h {
                if s.contains(n) {
                    bad.push(format!("{label} menubar: {n:?} is both hidden and shown"));
                }
            }
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(v("g:lists", bad.join("\n")))
    }
}

fn anchor_kind(a: &Anchor) -> &'static str {
    match a {
        Anchor::Key(..) => "key",
        Anchor::Elem(..) => "elem",
        Anchor::Array(..) => "array",
        Anchor::Table(..) => "table",
    }
}

fn anchor_section(a: &Anchor) -> String {
    match a {
        Anchor::Key(_, p, k) if p.is_empty() => k.clone(),
        Anchor::Key(_, p, _)
        | Anchor::Elem(_, p, _, _)
        | Anchor::Array(_, p, _)
        | Anchor::Table(_, p) => p.first().cloned().unwrap_or_else(|| "layer".into()),
    }
}

fn orphans_in(text: &str, cm: &Comments, orphans: &mut BTreeSet<String>) {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return;
    };
    for (m, a, _) in &cm.anchors {
        if text.contains(m.as_str()) && !anchor_exists(&doc, a) {
            orphans.insert(m.clone());
        }
    }
}

fn check_comments(
    before: &BTreeMap<String, usize>,
    text: &str,
    cm: &Comments,
    orphans: &BTreeSet<String>,
    allowed: &mut usize,
) -> Result<(), Violation> {
    let doc: DocumentMut = text.parse().map_err(|e| v("h:parse", format!("{e}")))?;
    let after = markers_in(text, cm);
    let mut bad = Vec::new();
    for (m, a, kind) in &cm.anchors {
        if orphans.contains(m) {
            continue;
        }
        let was = before.get(m).copied().unwrap_or(0);
        let now = after.get(m).copied().unwrap_or(0);
        if now > was.max(1) {
            bad.push((
                "h:dup".to_string(),
                format!("{m} appears {now} times (anchor {a:?})"),
            ));
        }
        if was > 0 && now == 0 {
            if anchor_exists(&doc, a) {
                let section = anchor_section(a);
                bad.push((
                    format!("h:{}:{section}:{kind}", anchor_kind(a)),
                    format!("{m} ({kind} comment) vanished although its anchor {a:?} still exists"),
                ));
            } else {
                *allowed += 1;
            }
        }
    }
    if bad.is_empty() {
        bad.extend(misplaced(text, &doc, cm, orphans));
    }
    if bad.is_empty() {
        Ok(())
    } else {
        let class = bad[0].0.clone();
        Err(v(
            &class,
            bad.iter()
                .map(|(_, d)| d.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }
}

fn next_code_line<'a>(lines: &[&'a str], from: usize) -> Option<&'a str> {
    lines[from + 1..]
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !l.starts_with('#'))
}

fn misplaced(
    text: &str,
    doc: &DocumentMut,
    cm: &Comments,
    orphans: &BTreeSet<String>,
) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut bad = Vec::new();
    for (m, a, kind) in &cm.anchors {
        if orphans.contains(m) {
            continue;
        }
        let Some(at) = lines.iter().position(|l| l.contains(m.as_str())) else {
            continue;
        };
        if !anchor_exists(doc, a) {
            continue;
        }
        let line = lines[at];
        let code = line.split(" # ").next().unwrap_or(line).trim();
        let holds = |l: &str| -> bool {
            match a {
                Anchor::Key(_, _, k) => l.contains(k.as_str()) && l.contains('='),
                Anchor::Elem(_, _, _, n) => l.contains(&format!("{n:?}")),
                Anchor::Array(..) => l.contains("= ["),
                Anchor::Table(..) => l.starts_with('['),
            }
        };
        let ok = match *kind {
            "eol" => holds(code),
            "own" => next_code_line(&lines, at).map(holds).unwrap_or(false),
            "top" => holds(code),
            _ => next_code_line(&lines, at)
                .map(|l| l.starts_with(']'))
                .unwrap_or(false),
        };
        if !ok {
            let section = anchor_section(a);
            bad.push((
                format!("h:pos:{}:{section}:{kind}", anchor_kind(a)),
                format!(
                    "{m} ({kind} comment of {a:?}) is no longer next to its entry: line {:?}",
                    line.trim()
                ),
            ));
        }
    }
    bad
}

fn check_headers(text: &str, cfg: &ConfigSpec) -> Result<(), Violation> {
    let mut bad = Vec::new();
    for (m, _) in &cfg.machines {
        if !text.lines().any(|l| l.trim() == format!("[machine.{m}]")) {
            bad.push(format!("[machine.{m}] header has been removed"));
        }
    }
    for p in &cfg.profiles {
        if !text.lines().any(|l| l.trim() == format!("[profile.{p}]")) {
            bad.push(format!("[profile.{p}] header has been removed"));
        }
    }
    let known: BTreeSet<&str> = cfg.machines.iter().map(|(m, _)| m.as_str()).collect();
    for l in text.lines() {
        let l = l.trim();
        if let Some(rest) = l.strip_prefix("[machine.") {
            let name: String = rest
                .chars()
                .take_while(|c| *c != '.' && *c != ']')
                .collect();
            if !known.contains(name.as_str()) {
                bad.push(format!("header for unknown machine: {l}"));
            }
        }
    }
    if let Ok(c) = cfgp(text) {
        for m in c.machine_names() {
            if !known.contains(m.as_str()) {
                bad.push(format!("parsed config has unknown machine {m}"));
            }
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(v("j:headers", bad.join("\n")))
    }
}

fn origin_of(
    ctx: &Ctx,
    doc: &DocumentMut,
    all: &[Box<dyn Area>],
    e: &heimr::model::Entry,
) -> Option<Layer> {
    all.iter()
        .find(|a| a.kind() == e.area())
        .and_then(|a| a.destination(ctx, doc, e, None))
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Capture {
        area: Option<&'static str>,
        to: Option<String>,
        all: bool,
        filter: Option<String>,
        mv: bool,
    },
    Apply {
        area: Option<&'static str>,
        filter: Option<String>,
        all: bool,
    },
    BadProfile(String),
    Set {
        domain: String,
        key: String,
        text: String,
        host: bool,
        app: bool,
        to: Option<String>,
    },
    Unset {
        domain: String,
        key: String,
        host: bool,
        app: bool,
    },
    Reset {
        domain: String,
        key: String,
        to: Option<String>,
    },
    DockAdd {
        path: String,
        right: bool,
        after: Option<String>,
        to: Option<String>,
    },
    DockRemove {
        needle: String,
        to: Option<String>,
    },
    FilesAdd {
        rel: String,
        mode: Option<String>,
        to: Option<String>,
    },
    Undo,
    Drift(u64),
}

impl Op {
    fn kind(&self) -> &'static str {
        match self {
            Op::Capture { .. } => "capture",
            Op::Apply { .. } => "apply",
            Op::BadProfile(_) => "probe",
            Op::Set { .. } => "set",
            Op::Unset { .. } => "unset",
            Op::Reset { .. } => "reset",
            Op::DockAdd { .. } => "dock add",
            Op::DockRemove { .. } => "dock remove",
            Op::FilesAdd { .. } => "files add",
            Op::Undo => "undo",
            Op::Drift(_) => "drift",
        }
    }
    fn target(&self) -> Option<&str> {
        match self {
            Op::Capture { to, .. }
            | Op::Set { to, .. }
            | Op::Reset { to, .. }
            | Op::DockAdd { to, .. }
            | Op::DockRemove { to, .. }
            | Op::FilesAdd { to, .. } => to.as_deref(),
            _ => None,
        }
    }
    fn edits(&self) -> bool {
        matches!(
            self,
            Op::Set { .. }
                | Op::Unset { .. }
                | Op::Reset { .. }
                | Op::DockAdd { .. }
                | Op::DockRemove { .. }
                | Op::FilesAdd { .. }
        )
    }
}

const AREAS: [&str; 9] = [
    "files",
    "packages",
    "defaults",
    "apps",
    "appearance",
    "menubar",
    "terminal",
    "dock",
    "wallpaper",
];

fn filter_pool(area: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match area {
        "defaults" => {
            for d in DOMAINS {
                for k in KEYS {
                    out.push(format!("{d}/{k}"));
                }
                out.push(format!("{d}/"));
            }
            for d in HOST_DOMAINS {
                for k in HOST_KEYS {
                    out.push(format!("host:{d}/{k}"));
                }
            }
            out.push("host:".into());
            out.push("com.apple.".into());
        }
        "apps" => {
            for k in &KEYS[..3] {
                out.push(format!("Stats/{k}"));
            }
            out.push("Stats/".into());
        }
        "packages" => {
            out.extend(FORMULAE.iter().map(|f| format!("formula/{f}")));
            out.extend(CASKS.iter().map(|c| format!("cask/{c}")));
            out.extend(TAPS.iter().map(|t| format!("tap/{t}")));
            out.extend(MAS.iter().map(|(_, id)| format!("mas/{id}")));
            out.extend(
                ["formula/", "cask/", "tap/", "mas/"]
                    .iter()
                    .map(|s| s.to_string()),
            );
        }
        "dock" => out.extend(["left".to_string(), "right".to_string()]),
        "appearance" => out.extend(APPEARANCE_KEYS.iter().map(|s| s.to_string())),
        "menubar" => {
            out.extend(EXTRAS.iter().map(|e| format!("extra/{e}")));
            out.push("extra/".into());
        }
        "files" => {
            out.extend(FILES.iter().map(|s| s.to_string()));
            out.push(".".into());
        }
        "terminal" => {
            out.extend(TERM_PROFILES.iter().map(|p| format!("profile/{p}")));
            out.extend(TERM_KEYS.iter().map(|k| format!("key/{k}")));
            out.push("profile/".into());
        }
        _ => out.push("desktop".into()),
    }
    out
}

fn edit_target(rng: &mut Rng, cfg: &ConfigSpec, me: &str) -> Option<String> {
    let chain = chain_profiles(cfg, me);
    let foreign: Vec<String> = cfg
        .profiles
        .iter()
        .filter(|p| !chain.contains(p))
        .cloned()
        .collect();
    let others = other_machines(cfg, me);
    match rng.below(20) {
        0..=7 => None,
        8..=11 => Some("here".into()),
        12..=14 => Some("shared".into()),
        15..=16 if !chain.is_empty() => Some(format!("profile:{}", rng.pick(&chain))),
        17..=18 if !others.is_empty() => Some(format!("machine:{}", rng.pick(&others))),
        19 if !foreign.is_empty() => Some(format!("profile:{}", rng.pick(&foreign))),
        _ => None,
    }
}

fn gen_ops(rng: &mut Rng, cfg: &ConfigSpec, me: &str) -> Vec<Op> {
    let chain = chain_profiles(cfg, me);
    let foreign: Vec<String> = cfg
        .profiles
        .iter()
        .filter(|p| !chain.contains(p))
        .cloned()
        .collect();
    let n = rng.range(6, 14);
    let mut ops = Vec::new();
    for _ in 0..n {
        let roll = rng.below(100);
        let op = if roll < 30 {
            let area = if rng.chance(6) {
                None
            } else {
                Some(*rng.pick(&AREAS))
            };
            let to = match rng.below(4) {
                0 => None,
                1 => Some("here".to_string()),
                2 => Some("shared".to_string()),
                _ if !chain.is_empty() => Some(format!("profile:{}", rng.pick(&chain))),
                _ => None,
            };
            let filter = match area {
                Some(a) if rng.chance(20) => Some(rng.pick(&filter_pool(a)).clone()),
                _ => None,
            };
            let mv = area.is_some() && to.is_some() && rng.chance(15);
            Op::Capture {
                area,
                to,
                all: rng.chance(70),
                filter,
                mv,
            }
        } else if roll < 48 {
            let area = if rng.chance(25) {
                None
            } else {
                Some(*rng.pick(&AREAS))
            };
            let filter = match area {
                Some(a) if rng.chance(15) => Some(rng.pick(&filter_pool(a)).clone()),
                _ => None,
            };
            Op::Apply {
                area,
                filter,
                all: rng.chance(80),
            }
        } else if roll < 56 {
            let to = edit_target(rng, cfg, me);
            if !cfg.app_name.is_empty() && rng.chance(20) {
                let key = rng.pick(&KEYS[..3]).to_string();
                let key = match cfg.app_keys.first() {
                    Some(own) if !cfg.app_keys.contains(&key) => own.clone(),
                    _ => key,
                };
                let text = gen_value(rng, &key).text();
                Op::Set {
                    domain: cfg.app_name.clone(),
                    key,
                    text,
                    host: false,
                    app: true,
                    to,
                }
            } else if rng.chance(20) {
                let key = rng.pick(&HOST_KEYS).to_string();
                let text = gen_value(rng, &key).text();
                Op::Set {
                    domain: rng.pick(&HOST_DOMAINS).to_string(),
                    key,
                    text,
                    host: true,
                    app: false,
                    to,
                }
            } else {
                let key = rng.pick(&KEYS).to_string();
                let text = if rng.chance(5) {
                    "not-a-number".to_string()
                } else {
                    gen_value(rng, &key).text()
                };
                Op::Set {
                    domain: rng.pick(&DOMAINS).to_string(),
                    key,
                    text,
                    host: false,
                    app: false,
                    to,
                }
            }
        } else if roll < 60 {
            if !cfg.app_name.is_empty() && rng.chance(20) {
                Op::Unset {
                    domain: cfg.app_name.clone(),
                    key: rng.pick(&KEYS[..3]).to_string(),
                    host: false,
                    app: true,
                }
            } else if rng.chance(20) {
                Op::Unset {
                    domain: rng.pick(&HOST_DOMAINS).to_string(),
                    key: rng.pick(&HOST_KEYS).to_string(),
                    host: true,
                    app: false,
                }
            } else {
                Op::Unset {
                    domain: rng.pick(&DOMAINS).to_string(),
                    key: rng.pick(&KEYS).to_string(),
                    host: false,
                    app: false,
                }
            }
        } else if roll < 64 {
            Op::Reset {
                domain: rng.pick(&DOMAINS).to_string(),
                key: rng.pick(&KEYS).to_string(),
                to: edit_target(rng, cfg, me),
            }
        } else if roll < 70 {
            let right = rng.chance(30);
            let path = if right {
                rng.pick(&FOLDERS).to_string()
            } else if rng.chance(15) {
                "/Applications/Zed.app".to_string()
            } else {
                rng.pick(&APPS).to_string()
            };
            let after = if rng.chance(25) {
                Some(if right {
                    rng.pick(&FOLDERS).to_string()
                } else {
                    rng.pick(&APPS).to_string()
                })
            } else {
                None
            };
            Op::DockAdd {
                path,
                right,
                after,
                to: edit_target(rng, cfg, me),
            }
        } else if roll < 74 {
            let needle = match rng.below(4) {
                0 => basename(rng.pick::<&str>(&APPS))
                    .trim_end_matches(".app")
                    .to_string(),
                1 => rng.pick(&FOLDERS).to_string(),
                2 => "spacer".to_string(),
                _ => rng.pick(&APPS).to_string(),
            };
            Op::DockRemove {
                needle,
                to: edit_target(rng, cfg, me),
            }
        } else if roll < 79 {
            Op::FilesAdd {
                rel: rng.pick(&FILES).to_string(),
                mode: if rng.chance(50) {
                    Some(rng.pick(&MODES).to_string())
                } else {
                    None
                },
                to: edit_target(rng, cfg, me),
            }
        } else if roll < 95 {
            Op::Drift(rng.next())
        } else if !foreign.is_empty() {
            Op::BadProfile(rng.pick(&foreign).clone())
        } else {
            Op::Apply {
                area: None,
                filter: None,
                all: true,
            }
        };
        ops.push(op);
    }
    ops
}

fn export_dict(sys: &FakeSystem, args: &[&str]) -> Option<Dictionary> {
    let out = sys.run("defaults", args).ok()?;
    if !out.ok() {
        return None;
    }
    Some(heimr::plistutil::parse_dict(&out.stdout))
}

fn drift(sys: &FakeSystem, mac: &mut MacSpec, cfg: &ConfigSpec, seed: u64) -> String {
    let mut rng = Rng::new(seed);
    match rng.below(9) {
        0 | 1 => {
            let host = rng.chance(25);
            let domain = if host {
                rng.pick(&HOST_DOMAINS).to_string()
            } else if !cfg.app_name.is_empty() && rng.chance(25) {
                cfg.app_domain.clone()
            } else {
                rng.pick(&DOMAINS).to_string()
            };
            let args: Vec<&str> = if host {
                vec!["-currentHost", "export", &domain, "-"]
            } else {
                vec!["export", &domain, "-"]
            };
            let Some(mut d) = export_dict(sys, &args) else {
                return format!("{domain} unreadable, nothing changed");
            };
            let key = if host {
                rng.pick(&HOST_KEYS).to_string()
            } else {
                rng.pick(&KEYS).to_string()
            };
            let what = if rng.chance(30) {
                d.remove(&key);
                format!("deleted {domain} {key}")
            } else {
                let val = gen_value(&mut rng, &key);
                d.insert(key.clone(), val.plist());
                format!("{domain} {key} = {}", val.toml())
            };
            let cmd = if host {
                format!("defaults -currentHost export {domain} -")
            } else {
                format!("defaults export {domain} -")
            };
            sys.set_plist(&cmd, &Value::Dictionary(d));
            what
        }
        2 => {
            let what = match rng.below(3) {
                0 => {
                    let f = rng.pick(&FORMULAE[..6]).to_string();
                    if let Some(i) = mac.formulae.iter().position(|(n, _)| n == &f) {
                        mac.formulae.remove(i);
                        format!("uninstalled formula {f}")
                    } else {
                        mac.formulae.push((f.clone(), true));
                        format!("installed formula {f}")
                    }
                }
                1 => {
                    let c = rng.pick(&CASKS).to_string();
                    if let Some(i) = mac.casks.iter().position(|n| n == &c) {
                        mac.casks.remove(i);
                        format!("uninstalled cask {c}")
                    } else {
                        mac.casks.push(c.clone());
                        format!("installed cask {c}")
                    }
                }
                _ => {
                    let t = rng.pick(&TAPS).to_string();
                    if let Some(i) = mac.taps.iter().position(|n| n == &t) {
                        mac.taps.remove(i);
                        format!("untapped {t}")
                    } else {
                        mac.taps.push(t.clone());
                        format!("tapped {t}")
                    }
                }
            };
            script_packages(sys, mac);
            what
        }
        3 => {
            let Some(mut d) = export_dict(sys, &["export", "com.apple.dock", "-"]) else {
                return "dock unreadable".into();
            };
            let right = rng.chance(30);
            let key = if right {
                "persistent-others"
            } else {
                "persistent-apps"
            };
            let mut tiles: Vec<Value> = d
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let present: Vec<String> = tiles
                .iter()
                .map(|t| heimr::areas::dock::tile_to_spec(t, Path::new(HOME)))
                .collect();
            let spec = if right {
                rng.pick(&FOLDERS).to_string()
            } else {
                rng.pick(&APPS).to_string()
            };
            let what = if !tiles.is_empty() && (rng.chance(40) || present.contains(&spec)) {
                let i = rng.below(tiles.len());
                tiles.remove(i);
                format!("removed tile {i} from {key}")
            } else {
                match heimr::areas::dock::build_tile(&spec, right, sys, Path::new(HOME)) {
                    Some(t) => {
                        let at = rng.below(tiles.len() + 1);
                        tiles.insert(at, t);
                        format!("added {spec} to {key} at {at}")
                    }
                    None => "nothing".into(),
                }
            };
            d.insert(key.into(), Value::Array(tiles));
            sys.set_plist("defaults export com.apple.dock -", &Value::Dictionary(d));
            what
        }
        4 => {
            let Some(mut d) = export_dict(sys, &["export", "com.apple.systemuiserver", "-"]) else {
                return "menu bar unreadable".into();
            };
            let e = heimr::areas::menubar::extra_path(rng.pick::<&str>(&EXTRAS));
            let mut list: Vec<Value> = d
                .get("menuExtras")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let what = if let Some(i) = list.iter().position(|x| x.as_string() == Some(e.as_str()))
            {
                list.remove(i);
                format!("hid {e}")
            } else {
                list.push(Value::String(e.clone()));
                format!("showed {e}")
            };
            d.insert("menuExtras".into(), Value::Array(list));
            sys.set_plist(
                "defaults export com.apple.systemuiserver -",
                &Value::Dictionary(d),
            );
            what
        }
        5 => {
            let Some(mut d) = export_dict(sys, &["export", "NSGlobalDomain", "-"]) else {
                return "global domain unreadable".into();
            };
            let (friendly, key) = *rng.pick(&heimr::areas::appearance::KEYS);
            let what = if rng.chance(40) {
                d.remove(key);
                format!("removed {friendly}")
            } else {
                let v = match friendly {
                    "dark" => Value::String("Dark".into()),
                    "auto_switch" => Value::Boolean(true),
                    "accent" => Value::Integer([4i64, 0, -1, 7][rng.below(4)].into()),
                    "highlight" => Value::String("0.1 0.2 0.3 Other".into()),
                    "scrollbars" => {
                        Value::String(["Always", "Automatic", "WhenScrolling"][rng.below(3)].into())
                    }
                    _ => Value::String(["Dark", "Light"][rng.below(2)].into()),
                };
                d.insert(key.into(), v);
                format!("changed {friendly}")
            };
            sys.set_plist("defaults export NSGlobalDomain -", &Value::Dictionary(d));
            what
        }
        6 => {
            let rel = rng.pick(&FILES).to_string();
            let path = Path::new(HOME).join(&rel);
            match sys.file(&path) {
                Some(content) if rng.chance(40) => {
                    let mode = [0o600, 0o644, 0o755][rng.below(3)];
                    sys.write(&path, &content, Some(mode)).unwrap();
                    format!("chmod {mode:o} ~/{rel}")
                }
                _ => {
                    let content = format!("drift {rel} {}\n", rng.below(3));
                    let mode = sys.mode_of(&path).or(Some(0o644));
                    sys.write(&path, content.as_bytes(), mode).unwrap();
                    format!("rewrote ~/{rel}")
                }
            }
        }
        7 => {
            let pool: Vec<String> = mac.pictures.keys().cloned().collect();
            if pool.is_empty() {
                return "no pictures".into();
            }
            let p = rng.pick(&pool).clone();
            sys.set_output("wallpaper get", 0, format!("{p}\n"));
            format!("desktop picture {p}")
        }
        _ => {
            let Some(mut d) = export_dict(sys, &["export", heimr::areas::terminal::DOMAIN, "-"])
            else {
                return "Terminal unreadable".into();
            };
            let mut profiles = d
                .get("Window Settings")
                .and_then(Value::as_dictionary)
                .cloned()
                .unwrap_or_default();
            let name = rng.pick(&TERM_PROFILES).to_string();
            let what = if profiles.contains_key(&name) && rng.chance(30) {
                profiles.remove(&name);
                format!("deleted Terminal profile {name}")
            } else {
                let mut p = Dictionary::new();
                p.insert("name".into(), Value::String(name.clone()));
                p.insert(
                    "FontSize".into(),
                    Value::Integer([11i64, 12, 13, 14][rng.below(4)].into()),
                );
                profiles.insert(name.clone(), Value::Dictionary(p));
                format!("changed Terminal profile {name}")
            };
            d.insert("Window Settings".into(), Value::Dictionary(profiles));
            sys.set_plist(
                "defaults export com.apple.Terminal -",
                &Value::Dictionary(d),
            );
            what
        }
    }
}

enum OpResult {
    Ran,
    Refused(String),
}

fn apply_refusal(err: &str) -> Option<String> {
    if err.contains("does not exist on this Mac") {
        Some("apply refused: wallpaper target missing on the Mac".into())
    } else if err.contains("cannot read com.apple.Terminal") {
        Some("apply refused: Terminal domain unreadable".into())
    } else if err.contains("cannot read com.apple.systemuiserver") {
        Some("apply refused: menu bar domain unreadable".into())
    } else if err.contains("the repository has") && err.contains("nothing was applied") {
        Some("apply refused: heimr check finds problems in the repository".into())
    } else {
        None
    }
}

fn edit_refusal(err: &str) -> Option<String> {
    const EXPECTED: [&str; 20] = [
        "heimr.toml holds a ",
        "so heimr apply would delete the key and write it again in turn",
        "holds a data value",
        "holds a date value",
        "binary data is written as Base64",
        "write it in UTC",
        "is not a boolean",
        "is not an integer",
        "is not a number",
        "is not in the Dock list",
        "is not in this Mac's Dock list",
        "has no Dock list on ",
        "side of the Dock on ",
        "is not on the",
        "does not exist",
        "is not a preference domain",
        "no [apps.",
        "the key holds",
        "symbolic link",
        "is not under",
    ];
    EXPECTED
        .iter()
        .find(|e| err.contains(*e))
        .map(|e| format!("edit refused: {e}"))
}

fn run_op(
    sys: &FakeSystem,
    mac: &mut MacSpec,
    cfg: &ConfigSpec,
    me: &str,
    op: &Op,
) -> Result<OpResult, Violation> {
    if let Op::Drift(seed) = op {
        drift(sys, mac, cfg, *seed);
        return Ok(OpResult::Ran);
    }
    let (ctx, mut state) = load(sys, me).map_err(|e| v("op:load", e))?;
    let edit = |r: anyhow::Result<i32>, what: String| -> Result<OpResult, Violation> {
        match r {
            Ok(_) => Ok(OpResult::Ran),
            Err(e) => {
                let msg = format!("{e:#}");
                match edit_refusal(&msg) {
                    Some(reason) => Ok(OpResult::Refused(reason)),
                    None => Err(v("op:edit-error", format!("{what}: {msg}"))),
                }
            }
        }
    };
    match op {
        Op::Capture {
            area,
            to,
            all,
            filter,
            mv,
        } => {
            let result = commands::capture_to(
                &ctx,
                &mut state,
                *area,
                filter.as_deref(),
                CaptureOptions::default()
                    .all(*all)
                    .to(to.as_deref())
                    .move_in_sync(*mv)
                    .yes(true),
            );
            if let Err(e) = &result {
                let msg = format!("{e:#}");
                if msg.contains("would change what other Macs receive")
                    || msg.contains("would change what this Mac and other Macs receive")
                {
                    return Ok(OpResult::Refused(
                        "capture refused: another Mac would receive a third value".into(),
                    ));
                }
                if msg.contains("would change what this Mac receives") {
                    return Ok(OpResult::Refused(
                        "capture refused: this Mac's own value would change".into(),
                    ));
                }
                if msg.contains("has no Terminal file of its own yet") {
                    return Ok(OpResult::Refused(
                        "capture refused: a Terminal file from a layer another Mac does not use"
                            .into(),
                    ));
                }
            }
            let code = result.map_err(|e| {
                let msg = format!("{e:#}");
                let kind = if msg.contains("would not load") {
                    "would-not-load"
                } else if msg.contains("does not apply to this Mac") {
                    "target-outside-the-chain"
                } else {
                    "other"
                };
                v(
                    &format!("op:capture-error:{kind}"),
                    format!("{op:?}: {msg}"),
                )
            })?;
            if code != 0 {
                return Err(v("op:capture-code", format!("{op:?} returned {code}")));
            }
            Ok(OpResult::Ran)
        }
        Op::Apply { area, filter, all } => {
            match commands::apply(
                &ctx,
                &mut state,
                *area,
                filter.as_deref(),
                ApplyOptions::default().all(*all).yes(true),
            ) {
                Ok(_) => Ok(OpResult::Ran),
                Err(e) => {
                    let msg = format!("{e:#}");
                    match apply_refusal(&msg) {
                        Some(reason) => Ok(OpResult::Refused(reason)),
                        None => Err(v("op:apply-error", format!("{op:?}: {msg}"))),
                    }
                }
            }
        }
        Op::BadProfile(p) => {
            let to = format!("profile:{p}");
            let r = commands::capture_to(
                &ctx,
                &mut state,
                Some("defaults"),
                None,
                CaptureOptions::default().all(true).to(Some(&to)).yes(true),
            );
            if r.is_ok() {
                return Err(v(
                    "probe:bad-profile",
                    format!(
                        "capture --to {to} was accepted although {p} is not in the chain of {me}"
                    ),
                ));
            }
            Ok(OpResult::Refused(
                "capture refused: profile not in the chain".into(),
            ))
        }
        Op::Set {
            domain,
            key,
            text,
            host,
            app,
            to,
        } => edit(
            heimr::edit::set(
                &ctx,
                &mut state,
                Setting::new(domain, key, text).host(*host).app(if *app {
                    Some(domain.as_str())
                } else {
                    None
                }),
                to.as_deref(),
            ),
            format!("{op:?}"),
        ),
        Op::Unset {
            domain,
            key,
            host,
            app,
        } => edit(
            heimr::edit::unset(
                &ctx,
                &mut state,
                heimr::edit::Unsetting {
                    domain,
                    key,
                    host: *host,
                    app: if *app { Some(domain.as_str()) } else { None },
                },
            ),
            format!("{op:?}"),
        ),
        Op::Reset { domain, key, to } => edit(
            heimr::edit::reset(&ctx, &mut state, domain, key, to.as_deref()),
            format!("{op:?}"),
        ),
        Op::DockAdd {
            path,
            right,
            after,
            to,
        } => edit(
            heimr::edit::dock_add(
                &ctx,
                &mut state,
                path,
                DockPlace::default()
                    .after(after.as_deref())
                    .side(if *right {
                        DockSide::Right
                    } else {
                        DockSide::Left
                    }),
                to.as_deref(),
            ),
            format!("{op:?}"),
        ),
        Op::DockRemove { needle, to } => edit(
            heimr::edit::dock_remove(&ctx, &mut state, needle, to.as_deref()),
            format!("{op:?}"),
        ),
        Op::FilesAdd { rel, mode, to } => edit(
            heimr::edit::files_add(
                &ctx,
                &mut state,
                &format!("~/{rel}"),
                FileOptions::default().mode(mode.as_deref()),
                to.as_deref(),
            ),
            format!("{op:?}"),
        ),
        Op::Undo => match commands::undo(
            &ctx,
            &mut state,
            None,
            None,
            UndoOptions::default().yes(true),
        ) {
            Ok(_) => Ok(OpResult::Ran),
            Err(e) => Err(v("op:undo-error", format!("{e:#}"))),
        },
        Op::Drift(_) => Ok(OpResult::Ran),
    }
}

fn target_layer(to: Option<&str>, me: &str) -> Option<Layer> {
    match to {
        None => None,
        Some("here") => Some(Layer::Machine(me.to_string())),
        Some(t) => Layer::parse(t).ok(),
    }
}

fn in_chain(layer: &Layer, cfg: &ConfigSpec, me: &str) -> bool {
    match layer {
        Layer::Base => false,
        Layer::Shared => true,
        Layer::Profile(p) => chain_profiles(cfg, me).contains(p),
        Layer::Machine(m) => m == me,
    }
}

fn chain_layers(cfg: &ConfigSpec, me: &str) -> Vec<Layer> {
    let mut v = vec![Layer::Shared];
    for p in chain_profiles(cfg, me) {
        v.push(Layer::Profile(p));
    }
    v.push(Layer::Machine(me.to_string()));
    v
}

fn layers_above(cfg: &ConfigSpec, me: &str, layer: &Layer) -> Vec<Layer> {
    let chain = chain_layers(cfg, me);
    match chain.iter().position(|l| l == layer) {
        Some(i) => chain[i + 1..].to_vec(),
        None => vec![],
    }
}

fn raw_layer<'a>(c: &'a Config, layer: &Layer) -> Option<&'a RawLayer> {
    match layer {
        Layer::Base => c.base.as_ref().map(|b| &b.layer),
        Layer::Shared => Some(&c.root.shared),
        Layer::Profile(p) => c.root.profile.get(p).map(|r| &r.layer),
        Layer::Machine(m) => c.root.machine.get(m).map(|r| &r.layer),
    }
}

fn changed_machines(
    before: &Snapshot,
    after: &Snapshot,
    keep: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    before
        .full
        .iter()
        .filter(|(m, _)| keep(m))
        .filter(|(m, view)| after.full.get(*m) != Some(*view))
        .map(|(m, view)| {
            let now = after.full.get(m).cloned().unwrap_or_default();
            let first = view
                .lines()
                .zip(now.lines())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            let show = |s: &str| {
                s.lines()
                    .nth(first)
                    .unwrap_or("")
                    .chars()
                    .take(700)
                    .collect::<String>()
            };
            format!(
                "{m} changed\n  before: {}\n  after:  {}",
                show(view),
                show(&now)
            )
        })
        .collect()
}

fn check_third_value(
    before: &Snapshot,
    after: &Snapshot,
    me: &str,
    op: &Op,
) -> Result<(), Violation> {
    let Op::Capture { to: Some(to), .. } = op else {
        return Ok(());
    };
    let Some(target) = target_layer(Some(to.as_str()), me) else {
        return Ok(());
    };
    let (Ok(b), Ok(a)) = (cfgp(&before.text), cfgp(&after.text)) else {
        return Ok(());
    };
    let Some(t) = raw_layer(&a, &target) else {
        return Ok(());
    };
    let mut bad = Vec::new();
    for (m, raw) in &a.root.machine {
        let uses = match &target {
            Layer::Base => false,
            Layer::Shared => true,
            Layer::Profile(p) => raw.profiles.contains(p),
            Layer::Machine(x) => x == m,
        };
        if m == me || !uses {
            continue;
        }
        let (Ok(db), Ok(da)) = (b.desired_for(m), a.desired_for(m)) else {
            continue;
        };
        let keys: BTreeSet<(String, bool, String)> = db
            .defaults
            .iter()
            .chain(da.defaults.iter())
            .flat_map(|((d, h), vals)| vals.keys().map(move |k| (d.clone(), *h, k.clone())))
            .collect();
        for (d, h, k) in keys {
            let vb = db.defaults.get(&(d.clone(), h)).and_then(|x| x.get(&k));
            let va = da.defaults.get(&(d.clone(), h)).and_then(|x| x.get(&k));
            if vb == va {
                continue;
            }
            let section = if h { &t.defaults_host } else { &t.defaults };
            let tv = section.get(&d).and_then(|x| x.get(&k));
            if va != tv {
                bad.push(format!(
                    "{m}: {d} {k} went from {vb:?} to {va:?}, but {} has {tv:?}",
                    target.label()
                ));
            }
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(v(
            "f:third-value",
            format!("{op:?} on {me}:\n{}", bad.join("\n")),
        ))
    }
}

fn check_others(
    before: &Snapshot,
    after: &Snapshot,
    op: &Op,
    cfg: &ConfigSpec,
    me: &str,
) -> Result<(), Violation> {
    if !matches!(op, Op::Capture { .. }) && !op.edits() {
        return Ok(());
    }
    let target = target_layer(op.target(), me);
    let chain = chain_profiles(cfg, me);
    let in_scope = target
        .as_ref()
        .map(|l| in_chain(l, cfg, me))
        .unwrap_or(true);
    if in_scope {
        for m in other_machines(cfg, me) {
            if before.exclusive.get(&m) != after.exclusive.get(&m) {
                return Err(v(
                    "f:exclusive",
                    format!(
                        "{op:?} on {me} changed layers exclusive to {m}\nbefore: {:?}\nafter:  {:?}",
                        before.exclusive.get(&m),
                        after.exclusive.get(&m)
                    ),
                ));
            }
        }
        if before.exclusive_blobs != after.exclusive_blobs {
            let diff: Vec<String> = before
                .exclusive_blobs
                .iter()
                .filter(|(k, h)| after.exclusive_blobs.get(*k) != Some(*h))
                .map(|(k, h)| format!("{k}: {h} -> {:?}", after.exclusive_blobs.get(k)))
                .chain(
                    after
                        .exclusive_blobs
                        .keys()
                        .filter(|k| !before.exclusive_blobs.contains_key(*k))
                        .map(|k| format!("{k}: new")),
                )
                .collect();
            return Err(v(
                "f:exclusive-files",
                format!(
                    "{op:?} on {me} changed files of layers that do not apply to it:\n{}",
                    diff.join("\n")
                ),
            ));
        }
    }
    let documented = matches!(
        op,
        Op::Capture {
            area: Some("packages"),
            mv: true,
            ..
        }
    );
    let (class, changed) = match &target {
        _ if documented => ("", vec![]),
        Some(Layer::Machine(m)) if m == me => {
            ("f:here", changed_machines(before, after, &|x| x != me))
        }
        Some(Layer::Profile(p)) if chain.contains(p) => (
            "f:profile",
            changed_machines(before, after, &|x| {
                x != me && !chain_profiles(cfg, x).contains(p)
            }),
        ),
        Some(Layer::Machine(x)) => (
            "f:other-machine",
            changed_machines(before, after, &|y| y != x),
        ),
        Some(Layer::Profile(qq)) => (
            "f:other-profile",
            changed_machines(before, after, &|y| !chain_profiles(cfg, y).contains(qq)),
        ),
        _ => ("", vec![]),
    };
    if !changed.is_empty() {
        let mut cause = String::new();
        if let Some(Layer::Profile(p)) = &target {
            if let (Ok(a), Ok(b)) = (cfgp(&before.text), cfgp(&after.text)) {
                let files_changed = |q: &str| {
                    let prefix = format!("files/profiles/{q}/");
                    before
                        .repo
                        .iter()
                        .filter(|(k, _)| k.starts_with(&prefix))
                        .any(|(k, h)| after.repo.get(k) != Some(h))
                };
                let later: Vec<String> = layers_above(cfg, me, &Layer::Profile(p.clone()))
                    .into_iter()
                    .filter(|l| match l {
                        Layer::Profile(q) => {
                            format!("{:?}", raw_layer(&a, l)) != format!("{:?}", raw_layer(&b, l))
                                || files_changed(q)
                        }
                        _ => false,
                    })
                    .map(|l| l.label())
                    .collect();
                if !later.is_empty() {
                    cause = format!(
                        " (a later profile of this Mac changed: {})",
                        later.join(", ")
                    );
                }
            }
        }
        return Err(v(
            class,
            format!("{op:?} on {me}{cause}:\n{}", changed.join("\n")),
        ));
    }
    if !in_scope && before.state != after.state {
        return Err(v(
            "m:state",
            format!("{op:?} edits a layer that does not apply to {me} but changed its last-synced state"),
        ));
    }
    Ok(())
}

fn first_contact_only(sys: &FakeSystem, me: &str, op: &Op) -> Result<bool, Violation> {
    let Op::Capture {
        area,
        to: None,
        all,
        filter,
        mv: false,
    } = op
    else {
        return Ok(false);
    };
    let mut rows = rows_of(sys, me, *area, filter.as_deref())?;
    if filter.is_some() {
        let (ctx, _) = load(sys, me).map_err(|e| v("rows:load", e))?;
        let more = commands::undeclared(&ctx, &rows, *area, filter.as_deref());
        rows.extend(more);
    }
    let mut sel = commands::selection(&rows, Side::Mac, *all, filter.as_deref());
    if area.is_some() {
        sel.extend(rows.iter().filter(|r| r.status == Status::Unmanaged));
    }
    Ok(!sel.is_empty()
        && sel
            .iter()
            .all(|r| r.status == Status::New && r.entry.mac.is_none()))
}

fn check_idempotent(sys: &FakeSystem, me: &str, op: &Op) -> Result<(), Violation> {
    let Op::Capture {
        area,
        to,
        all,
        filter,
        mv,
    } = op
    else {
        return Ok(());
    };
    let label = area.unwrap_or("all");
    settle(sys, me)?;
    let text1 = text_of(sys);
    let state1 = state_values(sys);
    let repo1 = repo_digest(sys);
    let (ctx, mut state) = load(sys, me).map_err(|e| v("e:load", e))?;
    commands::capture_to(
        &ctx,
        &mut state,
        *area,
        filter.as_deref(),
        CaptureOptions::default()
            .all(*all)
            .to(to.as_deref())
            .move_in_sync(*mv)
            .yes(true),
    )
    .map_err(|e| v("e:error", format!("second {op:?} failed: {e:#}")))?;
    let text2 = text_of(sys);
    if text1 != text2 {
        let (a, b) = text1
            .lines()
            .zip(text2.lines())
            .find(|(a, b)| a != b)
            .unwrap_or(("", ""));
        return Err(v(
            &format!("e:text:{label}"),
            format!("the same {op:?} again changed the file; first difference: {a} -> {b}\n--- first ---\n{text1}\n--- second ---\n{text2}"),
        ));
    }
    let repo2 = repo_digest(sys);
    if repo1 != repo2 {
        return Err(v(
            &format!("e:files:{label}"),
            format!("the same {op:?} again changed repository files"),
        ));
    }
    let state2 = state_values(sys);
    if state1 != state2 {
        let keys: Vec<&String> = state1
            .keys()
            .chain(state2.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|k| state1.get(*k) != state2.get(*k))
            .collect();
        let diff: Vec<String> = keys
            .iter()
            .map(|k| format!("{k}: {:?} -> {:?}", state1.get(*k), state2.get(*k)))
            .collect();
        return Err(v(
            &format!("e:state:{label}"),
            format!(
                "the same {op:?} again changed the state of {keys:?}\n{}",
                diff.join("\n")
            ),
        ));
    }
    Ok(())
}

fn canon_toml(v: &toml::Value) -> String {
    match heimr::plistutil::toml_to_plist(v) {
        Some(p) => heimr::plistutil::canon(&TVal::from_plist_home(p)),
        None => "?".into(),
    }
}

#[derive(Clone, Copy)]
struct Pref<'a> {
    domain: &'a str,
    key: &'a str,
    host: bool,
    app: bool,
}

struct Step<'a> {
    cfg: &'a ConfigSpec,
    me: &'a str,
    op: &'a Op,
}

fn value_in(d: &heimr::config::Desired, pref: Pref) -> Option<toml::Value> {
    let Pref {
        domain,
        key,
        host,
        app,
    } = pref;
    if app {
        d.apps.get(domain).and_then(|a| a.values.get(key)).cloned()
    } else {
        d.defaults
            .get(&(domain.to_string(), host))
            .and_then(|m| m.get(key))
            .cloned()
    }
}

fn raw_has_value(l: &RawLayer, pref: Pref) -> bool {
    let Pref {
        domain,
        key,
        host,
        app,
    } = pref;
    if app {
        l.apps
            .get(domain)
            .map(|a| a.values.contains_key(key))
            .unwrap_or(false)
    } else if host {
        l.defaults_host
            .get(domain)
            .map(|m| m.contains_key(key))
            .unwrap_or(false)
    } else {
        l.defaults
            .get(domain)
            .map(|m| m.contains_key(key))
            .unwrap_or(false)
    }
}

fn raw_mentions_reset(l: &RawLayer, domain: &str, key: &str) -> bool {
    l.defaults_reset
        .get(domain)
        .map(|v| {
            v.iter()
                .any(|k| k == key || k.strip_prefix('-') == Some(key))
        })
        .unwrap_or(false)
}

fn changed_layers(before: &str, after: &str) -> Vec<String> {
    let (Ok(a), Ok(b)) = (cfgp(before), cfgp(after)) else {
        return vec![];
    };
    let mut labels: Vec<Layer> = vec![Layer::Shared];
    labels.extend(b.root.profile.keys().map(|p| Layer::Profile(p.clone())));
    labels.extend(b.root.machine.keys().map(|m| Layer::Machine(m.clone())));
    labels
        .into_iter()
        .filter(|l| format!("{:?}", raw_layer(&a, l)) != format!("{:?}", raw_layer(&b, l)))
        .map(|l| l.label())
        .collect()
}

fn check_set(
    typed_like: Option<Value>,
    before_text: &str,
    after_text: &str,
    step: &Step,
) -> Result<(), Violation> {
    let Step { cfg, me, op } = *step;
    let Op::Set {
        domain,
        key,
        text,
        host,
        app,
        to,
    } = op
    else {
        return Ok(());
    };
    let target = target_layer(to.as_deref(), me);
    if let Some(l) = &target {
        if !in_chain(l, cfg, me) {
            return Ok(());
        }
    }
    let Ok(parsed) = heimr::edit::parse_value(text, None, typed_like.as_ref()) else {
        return Ok(());
    };
    let want = heimr::plistutil::canon(&TVal::from_plist_home(parsed));
    let c = cfgp(after_text).map_err(|e| v("l:set", format!("{e:#}")))?;
    let d = c
        .desired_for(me)
        .map_err(|e| v("l:set", format!("{e:#}")))?;
    let got = value_in(
        &d,
        Pref {
            domain,
            key,
            host: *host,
            app: *app,
        },
    )
    .map(|x| canon_toml(&x));
    if got.as_deref() == Some(want.as_str()) {
        return Ok(());
    }
    if let Some(l) = &target {
        let hidden = layers_above(cfg, me, l)
            .iter()
            .filter_map(|x| raw_layer(&c, x))
            .any(|x| {
                raw_has_value(
                    x,
                    Pref {
                        domain,
                        key,
                        host: *host,
                        app: *app,
                    },
                ) || (!*host
                    && !*app
                    && x.defaults_reset
                        .get(domain.as_str())
                        .map(|v| v.iter().any(|k| k == key))
                        .unwrap_or(false))
            });
        if hidden {
            return Ok(());
        }
    }
    let resets = d
        .defaults_reset
        .get(domain.as_str())
        .cloned()
        .unwrap_or_default();
    let written = changed_layers(before_text, after_text);
    let reason = if resets.contains(key) {
        "a reset for the key wins".to_string()
    } else {
        match (
            &target,
            first_listed_owner(
                before_text,
                cfg,
                me,
                Pref {
                    domain,
                    key,
                    host: *host,
                    app: *app,
                },
            ),
        ) {
            (None, Some((picked, above))) if !above.is_empty() => format!(
                "picked {} although {} overrides it",
                picked.label(),
                above
                    .iter()
                    .map(|l| l.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            _ => format!("resets for the domain: {resets:?}"),
        }
    };
    Err(v(
        "l:set",
        format!("{op:?} on {me}: written to {written:?}; this Mac now resolves {domain} {key} to {got:?}, expected {want}; {reason}"),
    ))
}

fn first_listed_owner(
    text: &str,
    cfg: &ConfigSpec,
    me: &str,
    pref: Pref,
) -> Option<(Layer, Vec<Layer>)> {
    let c = cfgp(text).ok()?;
    let mut order = vec![Layer::Machine(me.to_string())];
    order.extend(chain_profiles(cfg, me).into_iter().map(Layer::Profile));
    order.push(Layer::Shared);
    let picked = order.into_iter().find(|l| {
        raw_layer(&c, l)
            .map(|x| raw_has_value(x, pref))
            .unwrap_or(false)
    })?;
    let above: Vec<Layer> = layers_above(cfg, me, &picked)
        .into_iter()
        .filter(|l| {
            raw_layer(&c, l)
                .map(|x| raw_has_value(x, pref))
                .unwrap_or(false)
        })
        .collect();
    Some((picked, above))
}

fn chain_profiles_of(c: &Config, me: &str) -> Vec<Layer> {
    let mut v = vec![Layer::Shared];
    if let Some(m) = c.root.machine.get(me) {
        v.extend(m.profiles.iter().cloned().map(Layer::Profile));
    }
    v.push(Layer::Machine(me.to_string()));
    v
}

fn check_unset(after_text: &str, me: &str, op: &Op) -> Result<(), Violation> {
    let Op::Unset {
        domain,
        key,
        host,
        app,
    } = op
    else {
        return Ok(());
    };
    let c = cfgp(after_text).map_err(|e| v("l:unset", format!("{e:#}")))?;
    let d = c
        .desired_for(me)
        .map_err(|e| v("l:unset", format!("{e:#}")))?;
    let value = value_in(
        &d,
        Pref {
            domain,
            key,
            host: *host,
            app: *app,
        },
    );
    let reset = !*host
        && !*app
        && d.defaults_reset
            .get(domain.as_str())
            .map(|r| r.contains(key))
            .unwrap_or(false);
    let from_base = c.base.as_ref().is_some_and(|b| {
        raw_has_value(
            &b.layer,
            Pref {
                domain,
                key,
                host: *host,
                app: *app,
            },
        ) || raw_mentions_reset(&b.layer, domain, key)
    });
    let only = |text: &str| -> bool {
        let c2 = cfgp(text).unwrap();
        chain_profiles_of(&c2, me)
            .iter()
            .filter_map(|l| raw_layer(&c2, l))
            .any(|l| {
                raw_has_value(
                    l,
                    Pref {
                        domain,
                        key,
                        host: *host,
                        app: *app,
                    },
                ) || (!*host && !*app && raw_mentions_reset(l, domain, key))
            })
    };
    if from_base && !only(after_text) {
        return Ok(());
    }
    if value.is_some() || reset {
        return Err(v(
            "l:unset",
            format!(
                "{op:?} on {me}: the key is still managed here (value {value:?}, reset {reset})"
            ),
        ));
    }
    Ok(())
}

fn check_reset(
    before_text: &str,
    after_text: &str,
    cfg: &ConfigSpec,
    me: &str,
    op: &Op,
) -> Result<(), Violation> {
    let Op::Reset { domain, key, to } = op else {
        return Ok(());
    };
    let target = target_layer(to.as_deref(), me);
    if let Some(l) = &target {
        if !in_chain(l, cfg, me) {
            return Ok(());
        }
    }
    let c = cfgp(after_text).map_err(|e| v("l:reset", format!("{e:#}")))?;
    let d = c
        .desired_for(me)
        .map_err(|e| v("l:reset", format!("{e:#}")))?;
    let value = value_in(
        &d,
        Pref {
            domain,
            key,
            host: false,
            app: false,
        },
    );
    let reset = d
        .defaults_reset
        .get(domain.as_str())
        .map(|r| r.contains(key))
        .unwrap_or(false);
    if reset && value.is_none() {
        return Ok(());
    }
    if let Some(l) = &target {
        let hidden = layers_above(cfg, me, l)
            .iter()
            .filter_map(|x| raw_layer(&c, x))
            .any(|x| {
                raw_has_value(
                    x,
                    Pref {
                        domain,
                        key,
                        host: false,
                        app: false,
                    },
                ) || raw_mentions_reset(x, domain, key)
            });
        if hidden {
            return Ok(());
        }
    }
    let reason = match (
        &target,
        first_listed_owner(
            before_text,
            cfg,
            me,
            Pref {
                domain,
                key,
                host: false,
                app: false,
            },
        ),
    ) {
        (None, Some((picked, above))) if !above.is_empty() => format!(
            "; picked {} although {} overrides it",
            picked.label(),
            above
                .iter()
                .map(|l| l.label())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => {
            let unreset = chain_layers(cfg, me)
                .iter()
                .filter_map(|x| raw_layer(&c, x))
                .any(|x| {
                    x.defaults_reset
                        .get(domain.as_str())
                        .map(|r| r.iter().any(|k| k.strip_prefix('-') == Some(key.as_str())))
                        .unwrap_or(false)
                });
            if unreset && value.is_none() && !reset {
                "; a -key in a layer above cancels the reset".to_string()
            } else {
                String::new()
            }
        }
    };
    Err(v(
        "l:reset",
        format!(
            "{op:?} on {me}: written to {:?}; this Mac resolves the key to value {value:?}, reset listed: {reset}{reason}",
            changed_layers(before_text, after_text)
        ),
    ))
}

fn dock_view(text: &str, layer: &Layer, side: &str) -> Vec<String> {
    let Ok(c) = cfgp(text) else {
        return vec![];
    };
    let side_of = |l: &RawLayer| -> Option<Vec<String>> {
        l.dock.as_ref().and_then(|d| {
            if side == "left" {
                d.left.clone()
            } else {
                d.right.clone()
            }
        })
    };
    let got = match layer {
        Layer::Base => None,
        Layer::Shared => {
            side_of(&c.root.shared).or_else(|| c.base.as_ref().and_then(|b| side_of(&b.layer)))
        }
        Layer::Profile(p) => c
            .root
            .profile
            .get(p)
            .and_then(|p| side_of(&p.layer))
            .or_else(|| side_of(&c.root.shared))
            .or_else(|| c.base.as_ref().and_then(|b| side_of(&b.layer))),
        Layer::Machine(m) => c.desired_for(m).ok().and_then(|d| d.dock).and_then(|d| {
            if side == "left" {
                d.left
            } else {
                d.right
            }
        }),
    };
    got.unwrap_or_default()
}

fn dock_matches(entry: &str, needle: &str) -> bool {
    if entry == needle {
        return true;
    }
    let base = |s: &str| basename(s).trim_end_matches(".app").to_lowercase();
    !needle.starts_with("spacer") && base(entry) == base(needle)
}

fn dock_edit(left: &[String], right: &[String], op: &Op) -> Option<(Vec<String>, Vec<String>)> {
    let (mut l, mut r) = (left.to_vec(), right.to_vec());
    match op {
        Op::DockAdd {
            path,
            right: to_right,
            after,
            ..
        } => {
            let list = if *to_right { &mut r } else { &mut l };
            if !list.contains(path) {
                let pos = match after {
                    Some(a) => list.iter().position(|e| dock_matches(e, a))? + 1,
                    None => list.len(),
                };
                list.insert(pos, path.clone());
            }
        }
        Op::DockRemove { needle, .. } => {
            if let Some(i) = l.iter().rposition(|e| dock_matches(e, needle)) {
                l.remove(i);
            } else {
                let i = r.iter().rposition(|e| dock_matches(e, needle))?;
                r.remove(i);
            }
        }
        _ => return None,
    }
    Some((l, r))
}

fn started_from_this_dock(
    op: &Op,
    (base_left, base_right): (&Vec<String>, &Vec<String>),
    (left, right): (&Vec<String>, &Vec<String>),
) -> bool {
    match op {
        Op::DockAdd {
            path, right: true, ..
        } => base_right.is_empty() && left == base_left && right.contains(path),
        Op::DockAdd { path, .. } => {
            base_left.is_empty() && right == base_right && left.contains(path)
        }
        _ => false,
    }
}

fn check_dock_edit(
    before_text: &str,
    after_text: &str,
    me: &str,
    op: &Op,
) -> Result<(), Violation> {
    let to = match op {
        Op::DockAdd { to, .. } | Op::DockRemove { to, .. } => to,
        _ => return Ok(()),
    };
    let layer = match target_layer(to.as_deref(), me) {
        Some(l) => l,
        None => default_dock_layer(before_text, me, op),
    };
    let base_left = dock_view(before_text, &layer, "left");
    let base_right = dock_view(before_text, &layer, "right");
    let Some((expected_left, expected_right)) = dock_edit(&base_left, &base_right, op) else {
        return Ok(());
    };
    let left = dock_view(after_text, &layer, "left");
    let right = dock_view(after_text, &layer, "right");
    if left == expected_left && right == expected_right {
        return Ok(());
    }
    if started_from_this_dock(op, (&base_left, &base_right), (&left, &right)) {
        return Ok(());
    }
    let mine = Layer::Machine(me.to_string());
    let mine_left = dock_view(before_text, &mine, "left");
    let mine_right = dock_view(before_text, &mine, "right");
    let copied = dock_edit(&mine_left, &mine_right, op)
        .map(|(ml, mr)| {
            (left != expected_left && left == ml) || (right != expected_right && right == mr)
        })
        .unwrap_or(false);
    let already_here = match op {
        Op::DockAdd {
            path, right: side, ..
        } => {
            let here = if *side { &mine_right } else { &mine_left };
            here.contains(path) && left == base_left && right == base_right
        }
        _ => false,
    };
    Err(v(
        "l:dock",
        format!(
            "{op:?} on {me} edits {}: before left {base_left:?} right {base_right:?}; expected left {expected_left:?} right {expected_right:?}; received left {left:?} right {right:?}{}",
            layer.label(),
            if copied || already_here {
                "; the result is this Mac's own list with the edit"
            } else {
                ""
            }
        ),
    ))
}

fn default_dock_layer(text: &str, me: &str, op: &Op) -> Layer {
    let (Ok(doc), Ok(c)) = (text.parse::<DocumentMut>(), cfgp(text)) else {
        return Layer::Shared;
    };
    let side = match op {
        Op::DockAdd { right: true, .. } => "right",
        Op::DockRemove { needle, .. } => {
            let left = c
                .desired_for(me)
                .ok()
                .and_then(|d| d.dock)
                .and_then(|d| d.left)
                .unwrap_or_default();
            if left.iter().any(|e| dock_matches(e, needle)) {
                "left"
            } else {
                "right"
            }
        }
        _ => "left",
    };
    let mut chain = vec![Layer::Shared];
    if let Some(m) = c.root.machine.get(me) {
        chain.extend(m.profiles.iter().cloned().map(Layer::Profile));
    }
    chain.push(Layer::Machine(me.to_string()));
    chain
        .into_iter()
        .rev()
        .find(|l| {
            tomlutil::layer_table_ref(&doc, l)
                .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
                .map(|d| d.contains_key(side))
                .unwrap_or(false)
        })
        .unwrap_or(Layer::Shared)
}

fn layer_dir_rel(layer: &Layer) -> String {
    match layer {
        Layer::Base => unreachable!(),
        Layer::Shared => "files/home".into(),
        Layer::Profile(p) => format!("files/profiles/{p}"),
        Layer::Machine(m) => format!("files/machines/{m}"),
    }
}

fn check_files_add(
    sys: &FakeSystem,
    before_repo: &BTreeMap<String, String>,
    after_text: &str,
    step: &Step,
) -> Result<(), Violation> {
    let Step { cfg, me, op } = *step;
    let Op::FilesAdd { rel, mode, to } = op else {
        return Ok(());
    };
    let layer = target_layer(to.as_deref(), me).unwrap_or_else(|| {
        chain_layers(cfg, me)
            .into_iter()
            .rev()
            .find(|l| before_repo.contains_key(&format!("{}/{rel}", layer_dir_rel(l))))
            .unwrap_or(Layer::Shared)
    });
    let home = sys.file(&Path::new(HOME).join(rel));
    let repo = sys.file(&Path::new("/repo").join(layer_dir_rel(&layer)).join(rel));
    if home != repo {
        return Err(v(
            "l:files",
            format!("{op:?}: the repository copy differs from the Mac's file"),
        ));
    }
    if let Some(m) = mode {
        let c = cfgp(after_text).map_err(|e| v("l:files", format!("{e:#}")))?;
        let got = raw_layer(&c, &layer)
            .and_then(|l| l.files.as_ref())
            .and_then(|f| f.mode.get(rel))
            .cloned();
        if got.as_deref() != Some(m.as_str()) {
            return Err(v(
                "l:files",
                format!("{op:?}: {} records mode {got:?}", layer.label()),
            ));
        }
    }
    if !in_chain(&layer, cfg, me) {
        return Ok(());
    }
    let shadowed = layers_above(cfg, me, &layer)
        .iter()
        .any(|l| sys.exists(&Path::new("/repo").join(layer_dir_rel(l)).join(rel)));
    if shadowed {
        return Ok(());
    }
    let rows = rows_of(sys, me, Some("files"), None)?;
    match rows.iter().find(|r| r.entry.id == rel.as_str()) {
        Some(r) if r.status == Status::InSync || r.status == Status::Apply => Ok(()),
        Some(r) => Err(v(
            "l:files",
            format!("{op:?} on {me}: the row is {}", describe_rows(&[r])),
        )),
        None => Err(v(
            "l:files",
            format!("{op:?} on {me}: no files row for {rel}"),
        )),
    }
}

fn plain_selection(sys: &FakeSystem, me: &str, op: &Op) -> Result<Vec<String>, Violation> {
    let (area, taken): (Option<&str>, &[Status]) = match op {
        Op::Capture {
            area,
            all: false,
            filter: None,
            mv: false,
            ..
        } => (*area, &[Status::Capture]),
        Op::Apply {
            area,
            all: false,
            filter: None,
        } => (*area, &[Status::Apply]),
        _ => return Ok(vec![]),
    };
    let rows = rows_of(sys, me, area, None)?;
    let unmanaged = matches!(op, Op::Capture { area: Some(_), .. });
    Ok(rows
        .iter()
        .filter(|r| taken.contains(&r.status) || (unmanaged && r.status == Status::Unmanaged))
        .map(|r| r.entry.key())
        .collect())
}

fn check_plain(
    sys: &FakeSystem,
    me: &str,
    op: &Op,
    keys: &[String],
    exempt: &mut BTreeMap<String, usize>,
) -> Result<usize, Violation> {
    let area = match op {
        Op::Capture { area, .. } | Op::Apply { area, .. } => *area,
        _ => return Ok(0),
    };
    let rows = rows_of(sys, me, area, None)?;
    let mut bad: Vec<&commands::Row> = Vec::new();
    let mut checked = 0;
    for k in keys {
        let Some(r) = rows.iter().find(|r| &r.entry.key() == k) else {
            continue;
        };
        checked += 1;
        if r.status == Status::InSync && !commands::unreadable(r) {
            continue;
        }
        let applying = matches!(op, Op::Apply { .. });
        if let Some(why) = left_alone(r).filter(|w| !applying || *w == "unreadable domain") {
            *exempt.entry(why.to_string()).or_default() += 1;
            continue;
        }
        if let Op::Capture { to, .. } = op {
            if kept_above(sys, me, to.as_deref(), r) {
                *exempt
                    .entry("a profile other Macs use without the target still wins".to_string())
                    .or_default() += 1;
                continue;
            }
        }
        bad.push(r);
    }
    if bad.is_empty() {
        Ok(checked)
    } else {
        let class = if matches!(op, Op::Apply { .. }) {
            "i:plain"
        } else {
            "d:plain"
        };
        Err(v(
            class,
            format!(
                "{op:?} on {me} left rows it selected out of sync:\n{}",
                describe_rows(&bad)
            ),
        ))
    }
}

fn move_candidates(sys: &FakeSystem, me: &str, op: &Op) -> Result<Vec<String>, Violation> {
    let Op::Capture { area, mv: true, .. } = op else {
        return Ok(vec![]);
    };
    let rows = rows_of(sys, me, *area, None)?;
    Ok(rows
        .iter()
        .filter(|r| r.status == Status::InSync && r.entry.mac.is_some() && !commands::unreadable(r))
        .map(|r| r.entry.key())
        .collect())
}

fn check_moved(sys: &FakeSystem, me: &str, op: &Op, keys: &[String]) -> Result<usize, Violation> {
    let Op::Capture {
        area, to, filter, ..
    } = op
    else {
        return Ok(0);
    };
    let target = target_layer(to.as_deref(), me);
    let (ctx, state) = load(sys, me).map_err(|e| v("k:load", e))?;
    let rows = commands::collect(&ctx, &state, *area, None)
        .map_err(|e| v("k:collect", format!("{e:#}")))?;
    let doc = ctx.load_doc().map_err(|e| v("k:doc", format!("{e:#}")))?;
    let all = areas::all();
    let mut bad = Vec::new();
    let mut checked = 0;
    for k in keys {
        let Some(r) = rows.iter().find(|r| &r.entry.key() == k) else {
            bad.push(format!("{k}: the row has been removed"));
            continue;
        };
        if let Some(f) = filter {
            if !commands::filter_matches(&r.entry, f) {
                continue;
            }
        }
        checked += 1;
        let origin = origin_of(&ctx, &doc, &all, &r.entry);
        let kept = match (&target, &origin) {
            (Some(t), Some(o)) => behind_kept(&ctx, t, o),
            _ => false,
        };
        if kept && r.status == Status::InSync {
            continue;
        }
        if r.status != Status::InSync || origin != target {
            bad.push(format!(
                "{} now {:?}, lives in {:?} instead of {:?}",
                describe_rows(&[r]),
                r.status,
                origin.map(|l| l.label()),
                target.as_ref().map(|l| l.label())
            ));
        }
    }
    if bad.is_empty() {
        Ok(checked)
    } else {
        Err(v("k:move", format!("{op:?} on {me}:\n{}", bad.join("\n"))))
    }
}

#[derive(Clone, Debug)]
struct Case {
    seed: u64,
    cfg: ConfigSpec,
    mac: MacSpec,
    me: String,
    ops: Vec<Op>,
}

fn doubles_a_key(cfg: &ConfigSpec, op: &Op) -> bool {
    let Op::Set {
        domain, key, app, ..
    } = op
    else {
        return false;
    };
    let by_app = cfg.app_keys.contains(key);
    match app {
        true => !by_app,
        false => *domain == cfg.app_domain && !cfg.app_name.is_empty() && by_app,
    }
}

fn with_undos(ops: Vec<Op>, seed: u64) -> Vec<Op> {
    let mut rng = Rng::new(!seed);
    let mut applied = false;
    let mut out = Vec::new();
    for op in ops {
        applied |= matches!(op, Op::Apply { .. });
        out.push(op);
        if applied && rng.chance(20) {
            out.push(Op::Undo);
        }
    }
    out
}

fn gen_case(seed: u64, with_base: bool) -> Case {
    let mut rng = Rng::new(seed);
    let cfg = gen_config(&mut rng, with_base);
    let me = rng.pick(&cfg.machines).0.clone();
    let mac = gen_mac(&mut rng, &cfg, &me);
    let mut ops = gen_ops(&mut rng, &cfg, &me);
    ops.retain(|op| !doubles_a_key(&cfg, op));
    let ops = with_undos(ops, seed);
    Case {
        seed,
        cfg,
        mac,
        me,
        ops,
    }
}

#[derive(Default)]
struct Tally {
    n: BTreeMap<String, usize>,
    rows_d: BTreeMap<String, usize>,
    rows_i: BTreeMap<String, usize>,
    exempt: BTreeMap<String, usize>,
    refused: BTreeMap<String, usize>,
    filtered: BTreeMap<String, usize>,
    known: BTreeMap<String, (usize, u64)>,
}

impl Tally {
    fn note_known(&mut self, e: &Violation, seed: u64) {
        let k = self.known.entry(known_label(e)).or_insert((0, seed));
        k.0 += 1;
        k.1 = k.1.min(seed);
    }
    fn add(&mut self, key: &str, by: usize) {
        *self.n.entry(key.to_string()).or_default() += by;
    }
    fn merge(&mut self, other: Tally) {
        let sum = |a: &mut BTreeMap<String, usize>, b: BTreeMap<String, usize>| {
            for (k, x) in b {
                *a.entry(k).or_default() += x;
            }
        };
        sum(&mut self.n, other.n);
        sum(&mut self.rows_d, other.rows_d);
        sum(&mut self.rows_i, other.rows_i);
        sum(&mut self.exempt, other.exempt);
        sum(&mut self.refused, other.refused);
        sum(&mut self.filtered, other.filtered);
        for (k, (c, s)) in other.known {
            let e = self.known.entry(k).or_insert((0, s));
            e.0 += c;
            e.1 = e.1.min(s);
        }
    }
}

enum Outcome {
    Ok,
    Filtered(String),
    Fail(Violation, usize, String, String),
}

fn typing_value(sys: &FakeSystem, text: &str, me: &str, op: &Op) -> Option<Value> {
    let Op::Set {
        domain,
        key,
        host,
        app,
        ..
    } = op
    else {
        return None;
    };
    let desired = cfgp(text).ok()?.desired_for(me).ok()?;
    let read_dom = if *app {
        desired.apps.get(domain)?.domain.clone()
    } else {
        domain.clone()
    };
    let pref = Pref {
        domain,
        key,
        host: *host,
        app: *app,
    };
    let in_repo = || heimr::plistutil::toml_to_plist(&value_in(&desired, pref)?);
    heimr::areas::defaults::read_domain(sys, &read_dom, *host)
        .get(key)
        .cloned()
        .or_else(in_repo)
}

fn run_case(case: &Case, tally: &mut Tally, stop: &dyn Fn(&Violation) -> bool) -> Outcome {
    let sys = FakeSystem::new(&case.me);
    let mut cm = Comments::default();
    let text0 = render(&case.cfg, case.seed, &mut cm);
    let mut mac = case.mac.clone();
    install_mac(&sys, &case.cfg, &text0, &mac);
    for check in [
        check_parse(&text0, &case.cfg),
        check_precedence(&text0, &case.cfg),
        check_unknown(&text0),
        check_problems(&sys, &case.me),
    ] {
        if let Err(e) = check {
            return Outcome::Filtered(format!("{}: {}", e.class, e.detail));
        }
    }
    let base0 = sys.file_text(Path::new("/repo/base.toml"));
    let mut markers = markers_in(&text0, &cm);
    let mut orphans: BTreeSet<String> = BTreeSet::new();
    for (i, op) in case.ops.iter().enumerate() {
        tally.add("steps", 1);
        tally.add(&format!("op {}", op.kind()), 1);
        let before = snapshot(&sys, &case.cfg, &case.me);
        let typed_like = typing_value(&sys, &before.text, &case.me, op);
        let candidates = match move_candidates(&sys, &case.me, op) {
            Ok(c) => c,
            Err(e) => return Outcome::Fail(e, i, before.text.clone(), before.text.clone()),
        };
        let first_contact = match first_contact_only(&sys, &case.me, op) {
            Ok(b) => b,
            Err(e) => return Outcome::Fail(e, i, before.text.clone(), before.text.clone()),
        };
        let plain = match plain_selection(&sys, &case.me, op) {
            Ok(k) => k,
            Err(e) => return Outcome::Fail(e, i, before.text.clone(), before.text.clone()),
        };
        let mut had = Vec::new();
        if *op == Op::Undo {
            for config in [&before.text, &text0] {
                match mac_values(&sys, &case.me, config) {
                    Ok(values) => had.push((config.clone(), values)),
                    Err(e) => return Outcome::Fail(e, i, before.text.clone(), before.text.clone()),
                }
            }
        }
        let calls0 = sys.calls().len();
        let result = run_op(&sys, &mut mac, &case.cfg, &case.me, op);
        let calls: Vec<String> = sys.calls()[calls0..].to_vec();
        if calls
            .iter()
            .any(|c| c.starts_with("defaults import com.apple.dock"))
        {
            tally.add("dock rebuilds", 1);
        }
        let (bundles, mas_installs) = simulate_installs(&sys, &mut mac, &calls);
        tally.add("brew bundle runs", bundles);
        tally.add("mas installs", mas_installs);
        let after_text = text_of(&sys);
        let fail = |e: Violation| Outcome::Fail(e, i, before.text.clone(), after_text.clone());
        let done = match result {
            Ok(d) => d,
            Err(e) => {
                let e = if e.class.starts_with("op:capture-error")
                    && before.repo != repo_digest(&sys)
                {
                    let changed: Vec<String> = repo_digest(&sys)
                        .into_iter()
                        .filter(|(k, h)| before.repo.get(k) != Some(h))
                        .map(|(k, _)| k)
                        .chain(
                            before
                                .repo
                                .keys()
                                .filter(|k| !sys.exists(&Path::new("/repo").join(k)))
                                .map(|k| format!("{k} (removed)")),
                        )
                        .collect();
                    v(
                        "m:failed-capture-wrote",
                        format!(
                            "{} but the repository changed nevertheless: {changed:?}",
                            e.detail
                        ),
                    )
                } else {
                    e
                };
                if stop(&e) {
                    return fail(e);
                }
                tally.note_known(&e, case.seed);
                if corrupting(&e) {
                    return Outcome::Ok;
                }
                markers = markers_in(&after_text, &cm);
                orphans_in(&after_text, &cm, &mut orphans);
                continue;
            }
        };
        let after = snapshot(&sys, &case.cfg, &case.me);
        let mut allowed = 0;
        let checks: Result<(), Violation> = (|| {
            if sys.file_text(Path::new("/repo/base.toml")) != base0 {
                return Err(v("z:base", format!("{op:?} changed base.toml")));
            }
            check_parse(&after_text, &case.cfg)?;
            check_precedence(&after_text, &case.cfg)?;
            check_slices(&after_text, &case.cfg)?;
            check_problems(&sys, &case.me)?;
            check_unknown(&after_text)?;
            check_lists(&after_text)?;
            check_comments(&markers, &after_text, &cm, &orphans, &mut allowed)?;
            check_headers(&after_text, &case.cfg)?;
            let refused = matches!(done, OpResult::Refused(_));
            if let OpResult::Refused(reason) = &done {
                *tally.refused.entry(reason.clone()).or_default() += 1;
            }
            let writes_repo = matches!(op, Op::Capture { .. }) || op.edits();
            if (refused || !writes_repo) && (before.text != after.text || before.repo != after.repo)
            {
                return Err(v(
                    "m:wrote",
                    format!(
                        "{op:?} {} but changed the repository",
                        if refused {
                            "was refused"
                        } else {
                            "only reads the repo"
                        }
                    ),
                ));
            }
            if refused {
                if op.edits() && before.state != after.state {
                    return Err(v("m:state", format!("refused {op:?} changed the state")));
                }
                return Ok(());
            }
            match op {
                Op::Capture {
                    area,
                    all,
                    filter,
                    mv,
                    ..
                } => {
                    if *mv {
                        let n = check_moved(&sys, &case.me, op, &candidates)?;
                        tally.add("rows moved and checked", n);
                        tally.add("captures with --move", 1);
                    }
                    if *all || filter.is_some() {
                        let n = check_capture_sync(&sys, &case.me, op, &mut tally.exempt)?;
                        *tally
                            .rows_d
                            .entry(area.unwrap_or("all").to_string())
                            .or_default() += n;
                        tally.add("captures checked for sync", 1);
                    } else if !*mv {
                        let n = check_plain(&sys, &case.me, op, &plain, &mut tally.exempt)?;
                        tally.add("rows in sync after a plain capture", n);
                    }
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    check_third_value(&before, &after, &case.me, op)?;
                    if first_contact {
                        tally.add("first-contact captures checked", 1);
                        let changed = changed_machines(&before, &after, &|m| m != case.me);
                        if !changed.is_empty() {
                            return Err(v(
                                "f:first-contact",
                                format!(
                                    "{op:?} on {} only recorded what this Mac lacks, yet:\n{}",
                                    case.me,
                                    changed.join("\n")
                                ),
                            ));
                        }
                    }
                    check_idempotent(&sys, &case.me, op)?;
                }
                Op::Apply { area, filter, all } => {
                    if *all || filter.is_some() {
                        let n = check_apply_sync(&sys, &case.me, *area, filter.as_deref(), *all)?;
                        *tally
                            .rows_i
                            .entry(area.unwrap_or("all").to_string())
                            .or_default() += n;
                    } else {
                        let mut ignored = BTreeMap::new();
                        let n = check_plain(&sys, &case.me, op, &plain, &mut ignored)?;
                        tally.add("rows in sync after a plain apply", n);
                    }
                }
                Op::Set { .. } => {
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    let step = Step {
                        cfg: &case.cfg,
                        me: &case.me,
                        op,
                    };
                    check_set(typed_like.clone(), &before.text, &after_text, &step)?;
                }
                Op::Unset { .. } => {
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    check_unset(&after_text, &case.me, op)?;
                }
                Op::Reset { .. } => {
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    check_reset(&before.text, &after_text, &case.cfg, &case.me, op)?;
                }
                Op::DockAdd { .. } | Op::DockRemove { .. } => {
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    check_dock_edit(&before.text, &after_text, &case.me, op)?;
                }
                Op::FilesAdd { .. } => {
                    check_others(&before, &after, op, &case.cfg, &case.me)?;
                    let step = Step {
                        cfg: &case.cfg,
                        me: &case.me,
                        op,
                    };
                    check_files_add(&sys, &before.repo, &after_text, &step)?;
                }
                Op::Undo => {
                    let n = check_undo(&sys, &case.me, &had)?;
                    tally.add("rows reverted", n);
                }
                Op::BadProfile(_) | Op::Drift(_) => {}
            }
            Ok(())
        })();
        tally.add("comment drops with their entry", allowed);
        if let Err(e) = checks {
            if stop(&e) {
                return fail(e);
            }
            tally.note_known(&e, case.seed);
            if corrupting(&e) {
                return Outcome::Ok;
            }
        }
        let now = text_of(&sys);
        markers = markers_in(&now, &cm);
        orphans_in(&now, &cm, &mut orphans);
    }
    Outcome::Ok
}

fn fails_with(case: &Case, class: &str) -> bool {
    let mut scratch = Tally::default();
    matches!(
        run_case(case, &mut scratch, &|e| e.class == class),
        Outcome::Fail(..)
    )
}

type Mut<T> = Box<dyn Fn(&mut T) + Send + Sync>;

fn layer_mutators(l: &LayerSpec) -> Vec<Mut<LayerSpec>> {
    let mut v: Vec<Mut<LayerSpec>> = Vec::new();
    for (d, keys) in &l.defaults {
        let d1 = d.clone();
        v.push(Box::new(move |x| {
            x.defaults.remove(&d1);
        }));
        for (k, _) in keys {
            let (d2, k2) = (d.clone(), k.clone());
            v.push(Box::new(move |x| {
                if let Some(keys) = x.defaults.get_mut(&d2) {
                    keys.retain(|(kk, _)| kk != &k2);
                    if keys.is_empty() {
                        x.defaults.remove(&d2);
                    }
                }
            }));
        }
    }
    for (d, keys) in &l.host {
        let d1 = d.clone();
        v.push(Box::new(move |x| {
            x.host.remove(&d1);
        }));
        for (k, _) in keys {
            let (d2, k2) = (d.clone(), k.clone());
            v.push(Box::new(move |x| {
                if let Some(keys) = x.host.get_mut(&d2) {
                    keys.retain(|(kk, _)| kk != &k2);
                    if keys.is_empty() {
                        x.host.remove(&d2);
                    }
                }
            }));
        }
    }
    for (d, keys) in &l.resets {
        let d1 = d.clone();
        v.push(Box::new(move |x| {
            x.resets.remove(&d1);
        }));
        for k in keys {
            let (d2, k2) = (d.clone(), k.clone());
            v.push(Box::new(move |x| {
                if let Some(keys) = x.resets.get_mut(&d2) {
                    keys.retain(|kk| kk != &k2);
                    if keys.is_empty() {
                        x.resets.remove(&d2);
                    }
                }
            }));
        }
    }
    for (k, _) in &l.app_values {
        let k = k.clone();
        v.push(Box::new(move |x| x.app_values.retain(|(kk, _)| kk != &k)));
    }
    if l.app_process.is_some() {
        v.push(Box::new(|x| x.app_process = None));
    }
    for (i, _) in l.taps.iter().enumerate() {
        v.push(Box::new(move |x| {
            if i < x.taps.len() {
                x.taps.remove(i);
            }
        }));
    }
    for (i, _) in l.formulae.iter().enumerate() {
        v.push(Box::new(move |x| {
            if i < x.formulae.len() {
                x.formulae.remove(i);
            }
        }));
    }
    for (i, _) in l.casks.iter().enumerate() {
        v.push(Box::new(move |x| {
            if i < x.casks.len() {
                x.casks.remove(i);
            }
        }));
    }
    if l.cask_appdir.is_some() {
        v.push(Box::new(|x| x.cask_appdir = None));
    }
    for (i, _) in l.appstore.iter().enumerate() {
        v.push(Box::new(move |x| {
            if i < x.appstore.len() {
                x.appstore.remove(i);
            }
        }));
    }
    if !l.appstore_excl.is_empty() {
        v.push(Box::new(|x| x.appstore_excl.clear()));
    }
    for right in [false, true] {
        let side = if right { &l.dock_right } else { &l.dock_left };
        if let Some(s) = side {
            v.push(Box::new(move |x| {
                if right {
                    x.dock_right = None
                } else {
                    x.dock_left = None
                }
            }));
            for i in 0..s.len() {
                v.push(Box::new(move |x| {
                    let s = if right {
                        x.dock_right.as_mut()
                    } else {
                        x.dock_left.as_mut()
                    };
                    if let Some(s) = s {
                        if i < s.len() {
                            s.remove(i);
                        }
                    }
                }));
            }
        }
    }
    for (k, _) in &l.appearance {
        let k = k.clone();
        v.push(Box::new(move |x| x.appearance.retain(|(kk, _)| kk != &k)));
    }
    for n in &l.hide {
        let n = n.clone();
        v.push(Box::new(move |x| x.hide.retain(|m| m != &n)));
    }
    for n in &l.show {
        let n = n.clone();
        v.push(Box::new(move |x| x.show.retain(|m| m != &n)));
    }
    for (r, _) in &l.files_mode {
        let r = r.clone();
        v.push(Box::new(move |x| x.files_mode.retain(|(rr, _)| rr != &r)));
    }
    if l.wallpaper.is_some() {
        v.push(Box::new(|x| x.wallpaper = None));
    }
    if l.terminal.is_some() {
        v.push(Box::new(|x| x.terminal = None));
    }
    v
}

fn mac_mutators(m: &MacSpec) -> Vec<Mut<MacSpec>> {
    let mut v: Vec<Mut<MacSpec>> = Vec::new();
    for (host, map) in [(false, &m.defaults), (true, &m.host)] {
        for (d, keys) in map {
            match keys {
                None => {
                    let d = d.clone();
                    v.push(Box::new(move |x| {
                        let map = if host { &mut x.host } else { &mut x.defaults };
                        map.insert(d.clone(), Some(BTreeMap::new()));
                    }));
                }
                Some(keys) => {
                    for k in keys.keys() {
                        let (d, k) = (d.clone(), k.clone());
                        v.push(Box::new(move |x| {
                            let map = if host { &mut x.host } else { &mut x.defaults };
                            if let Some(Some(keys)) = map.get_mut(&d) {
                                keys.remove(&k);
                            }
                        }));
                    }
                }
            }
        }
    }
    macro_rules! drop_each {
        ($field:ident) => {
            for i in 0..m.$field.len() {
                v.push(Box::new(move |x| {
                    if i < x.$field.len() {
                        x.$field.remove(i);
                    }
                }));
            }
        };
    }
    drop_each!(formulae);
    drop_each!(casks);
    drop_each!(taps);
    drop_each!(mas);
    drop_each!(dock_left);
    drop_each!(dock_right);
    drop_each!(extras);
    drop_each!(wall);
    for p in &m.on_disk {
        let p = p.clone();
        v.push(Box::new(move |x| {
            x.on_disk.remove(&p);
        }));
    }
    for k in m.global.keys() {
        let k = k.clone();
        v.push(Box::new(move |x| {
            x.global.remove(&k);
        }));
    }
    for r in m.home_files.keys() {
        let r = r.clone();
        v.push(Box::new(move |x| {
            x.home_files.remove(&r);
        }));
    }
    for r in m.repo_files.keys() {
        let r = r.clone();
        v.push(Box::new(move |x| {
            x.repo_files.remove(&r);
        }));
    }
    for r in m.pictures.keys() {
        let r = r.clone();
        v.push(Box::new(move |x| {
            x.pictures.remove(&r);
        }));
    }
    if let Some(t) = &m.terminal {
        for p in t.profiles.keys() {
            let p = p.clone();
            v.push(Box::new(move |x| {
                if let Some(t) = x.terminal.as_mut() {
                    t.profiles.remove(&p);
                }
            }));
        }
        for k in t.keys.keys() {
            let k = k.clone();
            v.push(Box::new(move |x| {
                if let Some(t) = x.terminal.as_mut() {
                    t.keys.remove(&k);
                }
            }));
        }
    }
    if m.running {
        v.push(Box::new(|x| x.running = false));
    }
    v
}

fn variants(case: &Case, step: usize) -> Vec<Case> {
    let mut out = Vec::new();
    if step + 1 < case.ops.len() {
        let mut c = case.clone();
        c.ops.truncate(step + 1);
        out.push(c);
    }
    for i in (0..case.ops.len()).rev() {
        if case.ops.len() > 1 {
            let mut c = case.clone();
            c.ops.remove(i);
            out.push(c);
        }
    }
    for i in 0..case.ops.len() {
        let simpler: Vec<Op> = match &case.ops[i] {
            Op::Capture {
                area,
                to,
                all,
                filter,
                mv,
            } => {
                let mut s = Vec::new();
                if filter.is_some() {
                    s.push(Op::Capture {
                        area: *area,
                        to: to.clone(),
                        all: *all,
                        filter: None,
                        mv: *mv,
                    });
                }
                if *mv {
                    s.push(Op::Capture {
                        area: *area,
                        to: to.clone(),
                        all: *all,
                        filter: filter.clone(),
                        mv: false,
                    });
                }
                s
            }
            Op::Apply {
                area,
                filter: Some(_),
                all,
            } => vec![Op::Apply {
                area: *area,
                filter: None,
                all: *all,
            }],
            _ => vec![],
        };
        for op in simpler {
            let mut c = case.clone();
            c.ops[i] = op;
            out.push(c);
        }
    }
    if case.cfg.with_comments {
        let mut c = case.clone();
        c.cfg.with_comments = false;
        out.push(c);
    }
    if case.cfg.max_repo_size.is_some() {
        let mut c = case.clone();
        c.cfg.max_repo_size = None;
        out.push(c);
    }
    let mentions = |op: &Op, label: &str| {
        op.target() == Some(label)
            || *op == Op::BadProfile(label.trim_start_matches("profile:").to_string())
    };
    for (m, _) in &case.cfg.machines {
        if m != &case.me {
            let mut c = case.clone();
            c.cfg.machines.retain(|(x, _)| x != m);
            c.cfg.machine_layers.remove(m);
            let label = format!("machine:{m}");
            c.ops.retain(|op| !mentions(op, &label));
            if !c.ops.is_empty() {
                out.push(c);
            }
        }
    }
    for p in &case.cfg.profiles {
        let mut c = case.clone();
        c.cfg.profiles.retain(|x| x != p);
        c.cfg.profile_layers.remove(p);
        for (_, ps) in c.cfg.machines.iter_mut() {
            ps.retain(|x| x != p);
        }
        let label = format!("profile:{p}");
        c.ops.retain(|op| !mentions(op, &label));
        if !c.ops.is_empty() {
            out.push(c);
        }
    }
    for (m, ps) in &case.cfg.machines {
        for p in ps {
            let mut c = case.clone();
            if let Some((_, list)) = c.cfg.machines.iter_mut().find(|(x, _)| x == m) {
                list.retain(|x| x != p);
            }
            if m == &case.me {
                let label = format!("profile:{p}");
                c.ops.retain(|op| !mentions(op, &label));
            }
            if !c.ops.is_empty() {
                out.push(c);
            }
        }
    }
    if !case.cfg.app_name.is_empty() {
        let mut c = case.clone();
        c.cfg.app_name.clear();
        for l in std::iter::once(&mut c.cfg.shared)
            .chain(c.cfg.base.iter_mut())
            .chain(c.cfg.profile_layers.values_mut())
            .chain(c.cfg.machine_layers.values_mut())
        {
            l.app_domain = false;
            l.app_values.clear();
            l.app_process = None;
        }
        out.push(c);
    }
    if let Some(b) = &case.cfg.base {
        let mut c = case.clone();
        c.cfg.base = None;
        out.push(c);
        for f in layer_mutators(b) {
            let mut c = case.clone();
            f(c.cfg.base.as_mut().unwrap());
            c.cfg.base.as_mut().unwrap().files_mode.clear();
            out.push(c);
        }
    }
    for f in layer_mutators(&case.cfg.shared) {
        let mut c = case.clone();
        f(&mut c.cfg.shared);
        out.push(c);
    }
    for p in case.cfg.profile_layers.keys() {
        for f in layer_mutators(&case.cfg.profile_layers[p]) {
            let mut c = case.clone();
            f(c.cfg.profile_layers.get_mut(p).unwrap());
            out.push(c);
        }
    }
    for m in case.cfg.machine_layers.keys() {
        for f in layer_mutators(&case.cfg.machine_layers[m]) {
            let mut c = case.clone();
            f(c.cfg.machine_layers.get_mut(m).unwrap());
            out.push(c);
        }
    }
    for f in mac_mutators(&case.mac) {
        let mut c = case.clone();
        f(&mut c.mac);
        out.push(c);
    }
    out
}

fn first_failing(cands: Vec<Case>, class: &str, threads: usize, runs: &mut usize) -> Option<Case> {
    for chunk in cands.chunks(threads.max(1)) {
        *runs += chunk.len();
        let hits: Vec<bool> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|c| s.spawn(move || fails_with(c, class)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or(false))
                .collect()
        });
        if let Some(i) = hits.iter().position(|h| *h) {
            return Some(chunk[i].clone());
        }
    }
    None
}

fn step_of(case: &Case, class: &str) -> usize {
    let mut scratch = Tally::default();
    match run_case(case, &mut scratch, &|e| e.class == class) {
        Outcome::Fail(_, step, ..) => step,
        _ => case.ops.len(),
    }
}

fn reduce(case: &Case, class: &str) -> (Case, usize) {
    let threads = env_u64("FUZZ_THREADS").unwrap_or(32) as usize;
    let budget = env_u64("FUZZ_REDUCE_RUNS").unwrap_or(4000) as usize;
    let started = std::time::Instant::now();
    let limit = std::time::Duration::from_secs(env_u64("FUZZ_REDUCE_SECS").unwrap_or(240));
    let mut cur = case.clone();
    let mut runs = 0;
    while runs < budget && started.elapsed() < limit {
        let step = step_of(&cur, class);
        match first_failing(variants(&cur, step), class, threads, &mut runs) {
            Some(c) => cur = c,
            None => break,
        }
    }
    (cur, runs)
}

fn mac_description(m: &MacSpec) -> String {
    let mut s = String::new();
    let show = |map: &BTreeMap<String, Option<BTreeMap<String, TVal>>>,
                host: bool,
                s: &mut String| {
        for (d, keys) in map {
            let flag = if host { "-currentHost " } else { "" };
            match keys {
                None => writeln!(s, "  defaults {flag}export {d}: exit 1 (not readable)").unwrap(),
                Some(k) => writeln!(
                    s,
                    "  defaults {flag}export {d}: {:?}",
                    k.iter()
                        .map(|(a, b)| format!("{a}={}", b.toml()))
                        .collect::<Vec<_>>()
                )
                .unwrap(),
            }
        }
    };
    show(&m.defaults, false, &mut s);
    show(&m.host, true, &mut s);
    writeln!(s, "  brew formulae (name, requested): {:?}", m.formulae).unwrap();
    writeln!(s, "  brew casks: {:?}", m.casks).unwrap();
    writeln!(s, "  brew tap: {:?}", m.taps).unwrap();
    writeln!(s, "  mas list: {:?}", m.mas).unwrap();
    writeln!(
        s,
        "  dock left: {:?}  right: {:?}",
        m.dock_left, m.dock_right
    )
    .unwrap();
    writeln!(s, "  on disk: {:?}", m.on_disk).unwrap();
    writeln!(
        s,
        "  NSGlobalDomain: {:?}",
        m.global
            .iter()
            .map(|(a, b)| format!("{a}={}", b.toml()))
            .collect::<Vec<_>>()
    )
    .unwrap();
    writeln!(s, "  menuExtras: {:?}", m.extras).unwrap();
    writeln!(
        s,
        "  home files (rel, content, mode): {:?}",
        m.home_files
            .iter()
            .map(|(r, (c, md))| format!("{r} {c:?} {:?}", md.map(|x| format!("{x:o}"))))
            .collect::<Vec<_>>()
    )
    .unwrap();
    writeln!(s, "  repo files: {:?}", m.repo_files).unwrap();
    writeln!(s, "  wallpaper get: {:?}", m.wall).unwrap();
    writeln!(s, "  pictures on the Mac: {:?}", m.pictures).unwrap();
    match &m.terminal {
        Some(t) => writeln!(
            s,
            "  com.apple.Terminal: profiles {:?} keys {:?}",
            t.profiles, t.keys
        )
        .unwrap(),
        None => writeln!(s, "  com.apple.Terminal: exit 1 (not readable)").unwrap(),
    }
    writeln!(s, "  app process running: {}", m.running).unwrap();
    s
}

fn describe_case(case: &Case, outcome: &Outcome) -> String {
    let mut cm = Comments::default();
    let text = render(&case.cfg, case.seed, &mut cm);
    let mut s = String::new();
    writeln!(s, "seed {} machine {}", case.seed, case.me).unwrap();
    writeln!(s, "--- heimr.toml ---\n{text}--- end ---").unwrap();
    writeln!(
        s,
        "--- base.toml ---\n{}--- end ---",
        use_base(&case.cfg).unwrap_or_default()
    )
    .unwrap();
    let used: BTreeSet<String> = all_layers(&case.cfg)
        .iter()
        .filter_map(|l| l.terminal.as_ref().map(|(r, _)| r.clone()))
        .collect();
    for rel in used {
        if let Some(t) = case.cfg.term_files.get(&rel) {
            writeln!(
                s,
                "--- repo {rel}: profiles {:?} keys {:?}",
                t.profiles, t.keys
            )
            .unwrap();
        }
    }
    let pics: BTreeSet<String> = all_layers(&case.cfg)
        .iter()
        .filter_map(|l| {
            l.wallpaper
                .as_ref()
                .filter(|w| w.source == "file")
                .map(|w| w.path.clone())
        })
        .collect();
    for rel in pics {
        writeln!(s, "--- repo {rel}: {:?}", case.cfg.wall_files.get(&rel)).unwrap();
    }
    writeln!(s, "--- Mac state ---\n{}", mac_description(&case.mac)).unwrap();
    writeln!(s, "--- operations ---").unwrap();
    for (i, op) in case.ops.iter().enumerate() {
        writeln!(s, "  {}. {op:?}", i + 1).unwrap();
    }
    if let Outcome::Fail(e, step, before, after) = outcome {
        writeln!(
            s,
            "--- violation at step {} ({}) ---\n{}",
            step + 1,
            e.class,
            e.detail
        )
        .unwrap();
        writeln!(
            s,
            "--- file before step ---\n{before}--- file after step ---\n{after}--- end ---"
        )
        .unwrap();
    }
    s
}

const KNOWN: [(&str, &str, &str); 0] = [];

fn known_of(e: &Violation) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|(_, class, detail)| {
            e.class.starts_with(class) && detail.split(" && ").all(|part| e.detail.contains(part))
        })
        .map(|(name, _, _)| *name)
}

fn corrupting(e: &Violation) -> bool {
    e.class.starts_with("m:")
        || e.class.starts_with("op:")
        || e.class.starts_with("a:")
        || e.class.starts_with("b:")
}

fn known_label(e: &Violation) -> String {
    match known_of(e) {
        Some(name) => format!("{name} ({})", e.class),
        None => e.class.clone(),
    }
}

fn report(tally: &Tally, cases: u64, secs: f64) -> String {
    let mut r = String::new();
    let n = |k: &str| tally.n.get(k).copied().unwrap_or(0);
    writeln!(
        r,
        "fuzz_layers: {cases} cases in {secs:.1} s, {} ran, {} filtered before the start, {} steps",
        n("cases ok"),
        tally.filtered.values().sum::<usize>(),
        n("steps")
    )
    .unwrap();
    let ops: Vec<String> = tally
        .n
        .iter()
        .filter(|(k, _)| k.starts_with("op "))
        .map(|(k, x)| format!("{} {x}", &k[3..]))
        .collect();
    writeln!(r, "  operations: {}", ops.join(", ")).unwrap();
    for k in [
        "first-contact captures checked",
        "captures checked for sync",
        "rows in sync after a plain capture",
        "rows in sync after a plain apply",
        "captures with --move",
        "rows moved and checked",
        "dock rebuilds",
        "brew bundle runs",
        "mas installs",
        "comment drops with their entry",
    ] {
        writeln!(r, "  {k}: {}", n(k)).unwrap();
    }
    writeln!(
        r,
        "  rows in sync after capture, per area: {:?}",
        tally.rows_d
    )
    .unwrap();
    writeln!(
        r,
        "  rows in sync after apply --all, per area: {:?}",
        tally.rows_i
    )
    .unwrap();
    for (k, x) in &tally.exempt {
        writeln!(r, "  exempt from the capture check: {x} x {k}").unwrap();
    }
    for (k, x) in &tally.refused {
        writeln!(r, "  {x} x {k}").unwrap();
    }
    for (k, x) in &tally.filtered {
        writeln!(r, "  filtered: {x} x {k}").unwrap();
    }
    for (k, (x, seed)) in &tally.known {
        let class = k
            .rsplit_once(" (")
            .map(|(_, c)| c.trim_end_matches(')'))
            .unwrap_or(k);
        writeln!(r, "  known product bug, {k}: {x} cases, first seed {seed} (FUZZ_CLASS={class} FUZZ_SEED={seed} reduces it)").unwrap();
    }
    let unseen: Vec<&str> = KNOWN
        .iter()
        .map(|(name, _, _)| *name)
        .filter(|name| !tally.known.keys().any(|k| k.starts_with(name)))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !unseen.is_empty() {
        writeln!(
            r,
            "  known product bugs not seen in this run: {}",
            unseen.join("; ")
        )
        .unwrap();
    }
    r
}

const DEFAULT_CASES: u64 = if cfg!(debug_assertions) { 120 } else { 500 };

#[test]
fn layering_and_capture_hold_under_random_sequences() {
    hold_under_random_sequences(false);
}

#[test]
fn layering_and_capture_hold_with_a_base() {
    hold_under_random_sequences(true);
}

fn hold_under_random_sequences(with_base: bool) {
    let started = std::time::Instant::now();
    let single = env_u64("FUZZ_SEED");
    let (base, count) = match single {
        Some(s) => (s, 1),
        None => (
            env_u64("FUZZ_BASE").unwrap_or(1),
            env_u64("FUZZ_CASES").unwrap_or(DEFAULT_CASES),
        ),
    };
    let threads = env_u64("FUZZ_THREADS").unwrap_or(32).max(1);
    let keep_going = env_flag("FUZZ_CONTINUE");
    let strict = env_flag("FUZZ_STRICT");
    let wanted = std::env::var("FUZZ_CLASS").ok().filter(|c| !c.is_empty());
    let next = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let total = Mutex::new(Tally::default());
    let failures: Mutex<BTreeMap<String, (u64, Case, Violation, usize)>> =
        Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut local = Tally::default();
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count {
                        break;
                    }
                    let seed = base + i;
                    let case = gen_case(seed, with_base);
                    let halt = |e: &Violation| match &wanted {
                        Some(c) => e.class.starts_with(c.as_str()),
                        None => strict || known_of(e).is_none(),
                    };
                    match run_case(&case, &mut local, &halt) {
                        Outcome::Ok => local.add("cases ok", 1),
                        Outcome::Filtered(r) => {
                            let key = r
                                .lines()
                                .next()
                                .unwrap_or("")
                                .chars()
                                .take(100)
                                .collect::<String>();
                            *local.filtered.entry(key).or_default() += 1;
                        }
                        Outcome::Fail(e, step, ..) => {
                            let mut f = failures.lock().unwrap();
                            let slot = f.entry(e.class.clone()).or_insert((
                                seed,
                                case.clone(),
                                e.clone(),
                                step,
                            ));
                            if seed < slot.0 {
                                *slot = (seed, case.clone(), e.clone(), step);
                            }
                            if !keep_going {
                                stop.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
                total.lock().unwrap().merge(local);
            });
        }
    });
    let tally = total.into_inner().unwrap();
    let failures = failures.into_inner().unwrap();
    let summary = report(
        &tally,
        next.load(Ordering::Relaxed).min(count),
        started.elapsed().as_secs_f64(),
    );
    eprintln!("{summary}");
    if single.is_some() && failures.is_empty() {
        let case = gen_case(base, with_base);
        eprintln!("{}", describe_case(&case, &Outcome::Ok));
    }
    let mut messages = Vec::new();
    for (class, (seed, case, e, step)) in &failures {
        eprintln!(
            "seed {seed}: violation {class} at step {}: {}",
            step + 1,
            e.detail
        );
        let (reduced, runs) = if env_flag("FUZZ_NO_REDUCE") {
            (case.clone(), 0)
        } else {
            reduce(case, class)
        };
        let mut scratch = Tally::default();
        let outcome = run_case(&reduced, &mut scratch, &|e| &e.class == class);
        let confirmed = matches!(&outcome, Outcome::Fail(r, ..) if &r.class == class);
        eprintln!(
            "=== {class}: reduced reproducer of seed {seed} after {runs} runs (reproduces: {confirmed}) ===\n{}",
            describe_case(&reduced, &outcome)
        );
        let of = if with_base { "with-base-" } else { "" };
        let saved =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fuzz_layers-{of}seed{seed}.txt"));
        let text = format!("{}\n{}", e.detail, describe_case(&reduced, &outcome));
        let at = match std::fs::write(&saved, text) {
            Ok(()) => format!(", reproducer in {}", saved.display()),
            Err(_) => String::new(),
        };
        messages.push(format!(
            "{class} (seed {seed}, rerun with FUZZ_SEED={seed}{at})"
        ));
    }
    assert!(
        failures.is_empty(),
        "invariants violated: {}",
        messages.join("; ")
    );
    assert!(
        tally.n.get("cases ok").copied().unwrap_or(0) > 0,
        "no case ran"
    );
}

#[test]
fn sequences_that_misled_the_model_hold() {
    for seed in [6002, 9082, 9527] {
        let mut tally = Tally::default();
        let outcome = run_case(&gen_case(seed, false), &mut tally, &|_| true);
        if let Outcome::Fail(e, step, ..) = outcome {
            panic!("seed {seed}, step {}: {} {}", step + 1, e.class, e.detail);
        }
    }
}

#[derive(Clone, Debug)]
struct ArrElem {
    name: String,
    table: bool,
    own: Option<String>,
    eol: Option<String>,
}

#[derive(Clone, Debug)]
struct ArrSpec {
    elems: Vec<ArrElem>,
    top: Option<String>,
    trailing_own: Option<String>,
    last_comma: bool,
}

fn arr_text(a: &ArrSpec) -> String {
    let render = |e: &ArrElem| {
        if e.table {
            format!("{{ name = {:?}, appdir = \"/Applications\" }}", e.name)
        } else {
            format!("{:?}", e.name)
        }
    };
    let commented = a.top.is_some()
        || a.trailing_own.is_some()
        || a.elems.iter().any(|e| e.own.is_some() || e.eol.is_some());
    if !commented && a.elems.len() <= 3 {
        let parts: Vec<String> = a.elems.iter().map(render).collect();
        return format!("x = [{}]\n", parts.join(", "));
    }
    let mut s = String::from("x = [");
    if let Some(t) = &a.top {
        s.push_str(&format!(" {t}"));
    }
    s.push('\n');
    for (i, e) in a.elems.iter().enumerate() {
        if let Some(o) = &e.own {
            s.push_str(&format!("  {o}\n"));
        }
        let last = i + 1 == a.elems.len();
        s.push_str(&format!(
            "  {}{}",
            render(e),
            if !last || a.last_comma { "," } else { "" }
        ));
        if let Some(c) = &e.eol {
            s.push_str(&format!(" {c}"));
        }
        s.push('\n');
    }
    if let Some(t) = &a.trailing_own {
        s.push_str(&format!("  {t}\n"));
    }
    s.push_str("]\n");
    s
}

const ARR_POOL: [&str; 8] = [
    "alpha",
    "Bravo",
    "charlie",
    "x/y/delta",
    "Echo",
    "foxtrot",
    "golf",
    "acme/tap/India",
];

const ARR_EXTRA: [&str; 6] = [
    "hotel",
    "acme/tap/Aardvark",
    "Juliet",
    "kilo",
    "z/lima",
    "Mike",
];

fn sort_key(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_lowercase()
}

fn gen_arr(rng: &mut Rng, counter: &mut usize) -> ArrSpec {
    let fresh = |counter: &mut usize| {
        *counter += 1;
        format!("# k{}_", *counter)
    };
    let mut names: Vec<&str> = ARR_POOL.to_vec();
    rng.shuffle(&mut names);
    names.truncate(rng.range(0, 5));
    if rng.chance(50) {
        names.sort_by_key(|n| sort_key(n));
    }
    let elems = names
        .iter()
        .map(|n| ArrElem {
            name: n.to_string(),
            table: rng.chance(20),
            own: rng.chance(30).then(|| fresh(counter)),
            eol: rng.chance(40).then(|| fresh(counter)),
        })
        .collect();
    ArrSpec {
        elems,
        top: rng.chance(25).then(|| fresh(counter)),
        trailing_own: rng.chance(25).then(|| fresh(counter)),
        last_comma: rng.chance(60),
    }
}

#[derive(Clone, Debug)]
enum ArrOp {
    Insert(String, bool),
    Remove(String),
    Set(Vec<String>),
    Format,
}

fn arr_names(doc: &DocumentMut) -> Vec<String> {
    doc["x"]
        .as_array()
        .map(|a| a.iter().map(tomlutil::value_name).collect())
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
enum Owner {
    Top,
    Trailing,
    Own(String),
    Eol(String),
}

fn value_line(lines: &[&str], name: &str) -> Option<usize> {
    let needle = format!("{name:?}");
    lines.iter().position(|l| {
        let code = l.split(" # ").next().unwrap_or(l);
        code.contains(&needle) && !l.trim_start().starts_with('#')
    })
}

fn inherit_own(
    owners: &mut [(String, Owner)],
    order: &[String],
    gone: &dyn Fn(&str) -> bool,
) -> usize {
    let mut moved = 0;
    for (_, o) in owners.iter_mut() {
        if let Owner::Own(n) = o.clone() {
            if gone(&n) {
                let at = order.iter().position(|x| x == &n).unwrap_or(0);
                *o = match order[at + 1..].iter().find(|x| !gone(x)) {
                    Some(next) => Owner::Own(next.clone()),
                    None => Owner::Trailing,
                };
                moved += 1;
            }
        }
    }
    moved
}

#[derive(Default)]
struct ArrTally {
    checks: usize,
    refilled_with_top: usize,
    appended_unsorted: usize,
    comments_inherited: usize,
}

fn run_arr_case(seed: u64, rng: &mut Rng, tally: &mut ArrTally) -> Result<usize, String> {
    let mut counter = 0usize;
    let spec = gen_arr(rng, &mut counter);
    let src = arr_text(&spec);
    let mut doc: DocumentMut = src
        .parse()
        .map_err(|e| format!("seed {seed}: generated array does not parse: {e}\n{src}"))?;
    let mut owners: Vec<(String, Owner)> = Vec::new();
    if let Some(t) = &spec.top {
        owners.push((t.clone(), Owner::Top));
    }
    for e in &spec.elems {
        if let Some(c) = &e.own {
            owners.push((c.clone(), Owner::Own(e.name.clone())));
        }
        if let Some(c) = &e.eol {
            owners.push((c.clone(), Owner::Eol(e.name.clone())));
        }
    }
    if let Some(t) = &spec.trailing_own {
        owners.push((t.clone(), Owner::Trailing));
    }
    let mut tables: BTreeSet<String> = spec
        .elems
        .iter()
        .filter(|e| e.table)
        .map(|e| e.name.clone())
        .collect();
    let mut expect: Vec<String> = spec.elems.iter().map(|e| e.name.clone()).collect();
    let mut checks = 0;
    let n_ops = rng.range(1, 6);
    let mut history: Vec<String> = vec![format!("start:\n{src}")];
    for _ in 0..n_ops {
        let op = match rng.below(4) {
            0 => {
                let candidates: Vec<&str> = ARR_EXTRA
                    .iter()
                    .chain(ARR_POOL.iter())
                    .copied()
                    .filter(|n| !expect.contains(&n.to_string()))
                    .collect();
                if candidates.is_empty() {
                    ArrOp::Format
                } else {
                    ArrOp::Insert(rng.pick(&candidates).to_string(), rng.chance(25))
                }
            }
            1 if !expect.is_empty() => ArrOp::Remove(rng.pick(&expect).clone()),
            2 => {
                let mut items = expect.clone();
                rng.shuffle(&mut items);
                items.truncate(rng.below(items.len() + 1));
                if rng.chance(40) {
                    let n = rng.pick(&ARR_EXTRA).to_string();
                    if !items.contains(&n) {
                        items.push(n);
                    }
                }
                ArrOp::Set(items)
            }
            _ => ArrOp::Format,
        };
        match &op {
            ArrOp::Insert(name, table) => {
                let value = if *table {
                    let mut t = toml_edit::InlineTable::new();
                    t.insert("name", toml_edit::Value::from(name.as_str()));
                    toml_edit::Value::InlineTable(t)
                } else {
                    toml_edit::Value::from(name.as_str())
                };
                tomlutil::insert_sorted(doc["x"].as_array_mut().unwrap(), value);
                if *table {
                    tables.insert(name.clone());
                }
                let keys: Vec<String> = expect.iter().map(|n| sort_key(n)).collect();
                let sorted = keys.windows(2).all(|w| w[0] <= w[1]);
                let key = sort_key(name);
                let pos = if sorted {
                    keys.iter().position(|k| *k > key).unwrap_or(keys.len())
                } else {
                    tally.appended_unsorted += 1;
                    keys.len()
                };
                if expect.is_empty() && owners.iter().any(|(_, o)| *o == Owner::Top) {
                    tally.refilled_with_top += 1;
                }
                expect.insert(pos, name.clone());
            }
            ArrOp::Remove(name) => {
                let gone = name.clone();
                let before = doc.to_string();
                let hit = tomlutil::remove_where(doc["x"].as_array_mut().unwrap(), &|x| {
                    tomlutil::value_name(x) == gone
                });
                if !hit {
                    return Err(format!(
                        "seed {seed}: remove_where({name}) found nothing in\n{before}"
                    ));
                }
                owners.retain(|(_, o)| *o != Owner::Eol(name.clone()));
                tally.comments_inherited +=
                    inherit_own(&mut owners, &expect, &|n| n == name.as_str());
                expect.retain(|n| n != name);
                tables.remove(name);
            }
            ArrOp::Set(items) => {
                let t = doc.as_table_mut() as &mut dyn TableLike;
                tomlutil::set_string_array(t, "x", items);
                let kept = |n: &str| items.iter().any(|i| i == n) && !tables.contains(n);
                owners.retain(|(_, o)| match o {
                    Owner::Eol(n) => kept(n),
                    _ => true,
                });
                if expect.is_empty()
                    && !items.is_empty()
                    && owners.iter().any(|(_, o)| *o == Owner::Top)
                {
                    tally.refilled_with_top += 1;
                }
                tally.comments_inherited += inherit_own(&mut owners, &expect, &|n| !kept(n));
                expect = items.clone();
                tables.clear();
            }
            ArrOp::Format => {
                tomlutil::format_array(doc["x"].as_array_mut().unwrap());
            }
        }
        let text = doc.to_string();
        history.push(format!("{op:?}:\n{text}"));
        let fail = |what: &str| -> String {
            format!(
                "seed {seed}: {what}\n--- history ---\n{}",
                history.join("\n")
            )
        };
        let reparsed: DocumentMut = text
            .parse()
            .map_err(|e| fail(&format!("output does not parse: {e}")))?;
        let names = arr_names(&reparsed);
        if names != expect {
            return Err(fail(&format!("values {names:?}, expected {expect:?}")));
        }
        let mut again = reparsed.clone();
        tomlutil::format_array(again["x"].as_array_mut().unwrap());
        if again.to_string() != text {
            return Err(fail(&format!("format_array is not idempotent:\n{again}")));
        }
        let lines: Vec<&str> = text.lines().collect();
        let value_lines: Vec<usize> = expect
            .iter()
            .filter_map(|n| value_line(&lines, n))
            .collect();
        for (c, owner) in &owners {
            let hits = text.matches(c.as_str()).count();
            if hits != 1 {
                return Err(fail(&format!(
                    "comment {c} owned by {owner:?} appears {hits} times"
                )));
            }
            let at = lines.iter().position(|l| l.contains(c.as_str())).unwrap();
            match owner {
                Owner::Eol(name) => {
                    let Some(line) = value_line(&lines, name) else {
                        return Err(fail(&format!("entry {name} not found as a line")));
                    };
                    if line != at {
                        return Err(fail(&format!(
                            "end-of-line comment {c} of {name} left its line"
                        )));
                    }
                }
                Owner::Top => {
                    if !lines[at].starts_with("x = [") {
                        return Err(fail(&format!(
                            "top comment {c} left the array line: {:?}",
                            lines[at]
                        )));
                    }
                }
                Owner::Own(name) => {
                    let Some(line) = value_line(&lines, name) else {
                        return Err(fail(&format!("entry {name} not found as a line")));
                    };
                    let between_clean = at < line
                        && lines[at..line]
                            .iter()
                            .all(|l| l.trim_start().starts_with('#'));
                    if !between_clean {
                        return Err(fail(&format!(
                            "comment {c} is no longer right above {name}"
                        )));
                    }
                }
                Owner::Trailing => {
                    let last = value_lines.iter().copied().max();
                    let below = last.map(|l| at > l).unwrap_or(at > 0);
                    if !below || !lines[at].trim_start().starts_with('#') {
                        return Err(fail(&format!(
                            "trailing comment {c} is not on its own line after the last entry"
                        )));
                    }
                }
            }
        }
        checks += 1;
        tally.checks += 1;
    }
    Ok(checks)
}

#[test]
fn tomlutil_arrays_keep_values_order_and_comments() {
    let cases = env_u64("FUZZ_ARRAY_CASES").unwrap_or(3000);
    let mut tally = ArrTally::default();
    let mut failures: Vec<String> = Vec::new();
    for seed in 1..=cases {
        let mut rng = Rng::new(seed * 7919 + 13);
        if let Err(e) = run_arr_case(seed, &mut rng, &mut tally) {
            failures.push(e);
            if failures.len() >= 3 {
                break;
            }
        }
    }
    eprintln!(
        "tomlutil harness: {cases} arrays, {} operation checks, {} refills of an emptied list with a top comment, {} inserts into unsorted lists, {} own comments handed to the next entry, {} failures",
        tally.checks,
        tally.refilled_with_top,
        tally.appended_unsorted,
        tally.comments_inherited,
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn fresh(machine: &str, config: &str) -> FakeSystem {
    let sys = FakeSystem::new(machine);
    sys.add_file(Path::new(CONFIG), config.as_bytes());
    script_packages(&sys, &MacSpec::default());
    sys
}

fn capture_ok(sys: &FakeSystem, me: &str, area: &str, to: Option<&str>) {
    let (ctx, mut state) = load(sys, me).unwrap();
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some(area),
        None,
        CaptureOptions::default().all(true).to(to).yes(true),
    )
    .unwrap_or_else(|e| panic!("capture {area}: {e:#}"));
    assert_eq!(code, 0);
}

fn status_of(sys: &FakeSystem, me: &str, area: &str, key: &str) -> Status {
    let rows = rows_of(sys, me, Some(area), None).unwrap();
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| {
            panic!(
                "no row {key} in {}",
                describe_rows(&rows.iter().collect::<Vec<_>>())
            )
        })
        .status
}

#[test]
fn a_captured_mode_replaces_the_one_declared_above_and_ends_in_sync() {
    let sys = fresh(
        "Air",
        "[machine.Air]\n\n[machine.Air.files.mode]\n\".gitconfig\" = \"600\"\n",
    );
    sys.add_file(Path::new("/repo/files/home/.gitconfig"), b"x\n");
    sys.write(Path::new("/Users/test/.gitconfig"), b"x\n", Some(0o640))
        .unwrap();
    assert_eq!(
        status_of(&sys, "Air", "files", "files/.gitconfig"),
        Status::New
    );
    capture_ok(&sys, "Air", "files", Some("shared"));
    let t = text_of(&sys);
    assert!(t.contains("[files.mode]\n\".gitconfig\" = \"640\""), "{t}");
    assert!(!t.contains("\"600\""), "{t}");
    assert_eq!(
        status_of(&sys, "Air", "files", "files/.gitconfig"),
        Status::InSync
    );
    capture_ok(&sys, "Air", "files", Some("shared"));
    assert_eq!(text_of(&sys), t);
    assert_eq!(
        status_of(&sys, "Air", "files", "files/.gitconfig"),
        Status::InSync
    );
}

#[test]
fn capture_of_swept_in_rows_remembers_the_macs_value() {
    let sys = fresh("Air", "[machine.Air]\n");
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(vec![(
            "AppleInterfaceStyle".into(),
            Value::String("Dark".into()),
        )]),
    );
    capture_ok(&sys, "Air", "appearance", None);
    settle(&sys, "Air").unwrap();
    assert!(text_of(&sys).contains("dark = true"), "{}", text_of(&sys));
    assert_eq!(state_values(&sys)["appearance/dark"], "s:\"Dark\"");
    assert_eq!(
        status_of(&sys, "Air", "appearance", "appearance/dark"),
        Status::InSync
    );
    sys.set_plist("defaults export NSGlobalDomain -", &dict(vec![]));
    assert_eq!(
        status_of(&sys, "Air", "appearance", "appearance/dark"),
        Status::Capture
    );

    let sys = fresh("Air", "[machine.Air]\n");
    let home = Path::new(HOME);
    let tile = |p: &str| heimr::areas::dock::build_tile(p, false, &sys, home).unwrap();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(vec![
            (
                "persistent-apps".into(),
                Value::Array(vec![tile("/Applications/Safari.app")]),
            ),
            ("persistent-others".into(), Value::Array(vec![])),
        ]),
    );
    capture_ok(&sys, "Air", "dock", None);
    settle(&sys, "Air").unwrap();
    assert_eq!(
        state_values(&sys)["dock/left"],
        "list:/Applications/Safari.app"
    );
    assert_eq!(status_of(&sys, "Air", "dock", "dock/left"), Status::InSync);
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(vec![
            (
                "persistent-apps".into(),
                Value::Array(vec![
                    tile("/Applications/Safari.app"),
                    tile("/Applications/Mail.app"),
                ]),
            ),
            ("persistent-others".into(), Value::Array(vec![])),
        ]),
    );
    assert_eq!(status_of(&sys, "Air", "dock", "dock/left"), Status::Capture);
}

#[test]
fn rewriting_a_scalar_keeps_the_comment_above_and_at_the_end_of_the_line() {
    let cfg = "[machine.Air]\n\n[defaults.\"dev.test\"]\n# above tilesize\ntilesize = 40 # after tilesize\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\n# above theme\ntheme = \"light\" # after theme\n\n[appearance]\n# above scrollbars\nscrollbars = \"Always\" # after scrollbars\n\n[files.mode]\n# above gitconfig\n\".gitconfig\" = \"600\" # after gitconfig\n";
    let sys = fresh("Air", cfg);
    sys.set_plist(
        "defaults export dev.test -",
        &dict(vec![("tilesize".into(), Value::Integer(48.into()))]),
    );
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(vec![("theme".into(), Value::String("dark".into()))]),
    );
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(vec![(
            "AppleShowScrollBars".into(),
            Value::String("Automatic".into()),
        )]),
    );
    sys.add_file(Path::new("/repo/files/home/.gitconfig"), b"x\n");
    sys.write(Path::new("/Users/test/.gitconfig"), b"x\n", Some(0o644))
        .unwrap();
    for area in ["defaults", "apps", "appearance", "files"] {
        capture_ok(&sys, "Air", area, Some("shared"));
    }
    let t = text_of(&sys);
    for kept in [
        "# above tilesize\ntilesize = 48 # after tilesize",
        "# above theme\ntheme = \"dark\" # after theme",
        "# above scrollbars\nscrollbars = \"Automatic\" # after scrollbars",
        "# above gitconfig\n\".gitconfig\" = \"644\" # after gitconfig",
    ] {
        assert!(t.contains(kept), "{kept:?} missing in\n{t}");
    }
    for area in ["defaults", "apps", "appearance", "files"] {
        let rows = rows_of(&sys, "Air", Some(area), None).unwrap();
        assert!(
            rows.iter().all(|r| r.status == Status::InSync),
            "{}",
            describe_rows(&rows.iter().collect::<Vec<_>>())
        );
    }
}

#[test]
fn an_emptied_list_keeps_its_comment_and_hands_it_to_the_next_entry() {
    let cfg = "[machine.Air]\n\n[packages]\nformulae = [ # tools\n  \"rust\", # compiler\n]\n";
    let sys = fresh("Air", cfg);
    let mut mac = MacSpec::default();
    mac.formulae.push(("jq".into(), true));
    script_packages(&sys, &mac);
    capture_ok(&sys, "Air", "packages", Some("shared"));
    let refilled = text_of(&sys);
    assert!(
        refilled.contains("formulae = [ # tools\n  \"jq\",\n]"),
        "{refilled}"
    );
    assert!(!refilled.contains("# compiler"), "{refilled}");
    let sys = fresh("Air", cfg);
    capture_ok(&sys, "Air", "packages", Some("shared"));
    let emptied = text_of(&sys);
    assert!(emptied.contains("formulae = [ # tools\n]"), "{emptied}");
    let mut mac = MacSpec::default();
    mac.formulae.push(("gh".into(), true));
    script_packages(&sys, &mac);
    capture_ok(&sys, "Air", "packages", Some("shared"));
    let again = text_of(&sys);
    assert!(
        again.contains("formulae = [ # tools\n  \"gh\",\n]"),
        "{again}"
    );

    let cfg = "[machine.Air]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n# values of Stats\n[apps.Stats.values]\nautohide = true\n\n[machine.Air.apps.Stats.values]\ntilesize = 64\n";
    let sys = fresh("Air", cfg);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(vec![("tilesize".into(), Value::Integer(40.into()))]),
    );
    capture_ok(&sys, "Air", "apps", Some("shared"));
    let t = text_of(&sys);
    assert!(
        t.contains("# values of Stats\n[apps.Stats.values]\ntilesize = 40"),
        "{t}"
    );
    assert!(!t.contains("machine.Air.apps"), "{t}");
}

#[test]
fn a_comment_after_the_last_element_survives_with_or_without_a_trailing_comma() {
    let run = |cfg: &str| {
        let sys = fresh("Air", cfg);
        let mut mac = MacSpec::default();
        mac.casks.push("alpha".into());
        script_packages(&sys, &mac);
        capture_ok(&sys, "Air", "packages", Some("shared"));
        text_of(&sys)
    };
    for comma in ["", ","] {
        let t = run(&format!(
            "[machine.Air]\n\n[packages]\ncasks = [\n  \"alpha\",\n  \"delta\"{comma}\n  # end of casks\n]\n"
        ));
        assert!(
            t.contains("casks = [\n  \"alpha\",\n  # end of casks\n]"),
            "comma {comma:?}:\n{t}"
        );
    }
    let t = run("[machine.Air]\n\n[packages]\ncasks = [\n  \"delta\",\n  \"alpha\" # mine\n  # end of casks\n]\n");
    assert!(
        t.contains("casks = [\n  \"alpha\", # mine\n  # end of casks\n]"),
        "{t}"
    );
}

#[test]
fn a_mode_that_lets_others_write_is_captured_without_those_bits() {
    let sys = fresh(
        "Air",
        "[machine.Air]\n\n[machine.Air.files.mode]\n\".gitconfig\" = \"600\"\n",
    );
    sys.add_file(Path::new("/repo/files/home/.gitconfig"), b"x\n");
    sys.write(Path::new("/Users/test/.gitconfig"), b"x\n", Some(0o777))
        .unwrap();
    capture_ok(&sys, "Air", "files", Some("shared"));
    let t = text_of(&sys);
    assert!(t.contains("\".gitconfig\" = \"755\""), "{t}");
    assert!(!t.contains("777"), "{t}");
}
