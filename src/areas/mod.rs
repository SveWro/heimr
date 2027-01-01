pub mod appearance;
pub mod apps;
pub mod default_apps;
pub mod defaults;
pub mod dock;
pub mod files;
pub mod headless;
pub mod menubar;
pub mod packages;
pub mod services;
pub mod sudo;
pub mod system;
pub mod terminal;
pub mod wallpaper;

use crate::ctx::Ctx;
use crate::layers::Cleared;
use crate::model::{DockSide, Entry, EntryId};
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use defaults::Write;
use packages::PackageKind;
use toml_edit::{DocumentMut, Item, TableLike};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AreaKind {
    Files,
    Sudo,
    Packages,
    Services,
    DefaultApps,
    Defaults,
    Apps,
    Appearance,
    Menubar,
    Terminal,
    Dock,
    Wallpaper,
    Headless,
    System,
}

impl AreaKind {
    pub const ALL: [AreaKind; 14] = [
        AreaKind::Files,
        AreaKind::Sudo,
        AreaKind::Packages,
        AreaKind::Services,
        AreaKind::DefaultApps,
        AreaKind::Defaults,
        AreaKind::Apps,
        AreaKind::Appearance,
        AreaKind::Menubar,
        AreaKind::Terminal,
        AreaKind::Dock,
        AreaKind::Wallpaper,
        AreaKind::Headless,
        AreaKind::System,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AreaKind::Files => "files",
            AreaKind::Sudo => "sudo",
            AreaKind::Packages => "packages",
            AreaKind::Services => "services",
            AreaKind::DefaultApps => "default_apps",
            AreaKind::Defaults => "defaults",
            AreaKind::Apps => "apps",
            AreaKind::Appearance => "appearance",
            AreaKind::Menubar => "menubar",
            AreaKind::Terminal => "terminal",
            AreaKind::Dock => "dock",
            AreaKind::Wallpaper => "wallpaper",
            AreaKind::Headless => "headless",
            AreaKind::System => "system",
        }
    }

    pub fn parse(text: &str) -> Option<AreaKind> {
        AreaKind::ALL.into_iter().find(|a| a.name() == text)
    }

    pub fn unattended(self) -> bool {
        match self {
            AreaKind::Defaults
            | AreaKind::Apps
            | AreaKind::Appearance
            | AreaKind::Menubar
            | AreaKind::Dock
            | AreaKind::Wallpaper => true,
            AreaKind::Files
            | AreaKind::Sudo
            | AreaKind::Packages
            | AreaKind::Services
            | AreaKind::DefaultApps
            | AreaKind::Terminal
            | AreaKind::Headless
            | AreaKind::System => false,
        }
    }

    pub fn needs_session(self) -> bool {
        match self {
            AreaKind::Services
            | AreaKind::DefaultApps
            | AreaKind::Defaults
            | AreaKind::Apps
            | AreaKind::Appearance
            | AreaKind::Menubar
            | AreaKind::Terminal
            | AreaKind::Dock
            | AreaKind::Wallpaper => true,
            AreaKind::Files
            | AreaKind::Sudo
            | AreaKind::Packages
            | AreaKind::Headless
            | AreaKind::System => false,
        }
    }

    pub fn from_afar(self) -> bool {
        match self {
            AreaKind::Sudo | AreaKind::Headless | AreaKind::System => false,
            AreaKind::Files
            | AreaKind::Packages
            | AreaKind::Services
            | AreaKind::DefaultApps
            | AreaKind::Defaults
            | AreaKind::Apps
            | AreaKind::Appearance
            | AreaKind::Menubar
            | AreaKind::Terminal
            | AreaKind::Dock
            | AreaKind::Wallpaper => true,
        }
    }
}

impl std::fmt::Display for AreaKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self.name())
    }
}

pub fn names(list: &[AreaKind]) -> String {
    list.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FollowUp {
    ActivateSettings,
    RefreshSettings,
    KillSystemUIServer,
    KillDock,
    RestartApp(String),
    WriteAgain { process: String, write: Write },
    LaunchApp { process: String, domain: String },
    ReloadAgent(String),
    Note(String),
}

#[derive(Default)]
pub struct Done {
    pub keys: Vec<String>,
    pub followups: Vec<FollowUp>,
    pub notes: Vec<String>,
    pub drop_files: Vec<String>,
    pub writes: Vec<(String, Vec<u8>)>,
    pub modes: Vec<(String, u32)>,
    pub placed: Vec<(String, Layer)>,
    pub refused: Vec<crate::areas::packages::Refusal>,
    pub left_out: Vec<String>,
}

pub struct PutBack {
    pub entry: Entry,
    pub old: Option<plist::Value>,
    pub keys: Vec<String>,
    pub app: Option<crate::journal::AppOf>,
}

pub trait Area {
    fn kind(&self) -> AreaKind;
    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>>;
    fn undeclared(&self, _ctx: &Ctx) -> Vec<Entry> {
        Vec::new()
    }
    fn describe(&self, ctx: &Ctx, e: &Entry) -> String;
    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done>;
    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer>;
    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done>;
}

pub fn area_writing(d: &crate::config::Desired, domain: &str, key: &str) -> Option<AreaKind> {
    let dock = |side: fn(&crate::config::Dock) -> bool| d.dock.as_ref().is_some_and(side);
    let extras = !(d.hide_extras.is_empty() && d.show_extras.is_empty());
    let (area, used) = match (domain, key) {
        ("com.apple.dock", "persistent-apps") => (AreaKind::Dock, dock(|d| d.left.is_some())),
        ("com.apple.dock", "persistent-others") => (AreaKind::Dock, dock(|d| d.right.is_some())),
        (menubar::DOMAIN, "menuExtras") => (AreaKind::Menubar, extras),
        (terminal::DOMAIN, terminal::PROFILES) => (AreaKind::Terminal, d.terminal_plist.is_some()),
        (terminal::DOMAIN, _) => {
            let in_file = d.terminal_keys.iter().any(|k| k == key);
            (AreaKind::Terminal, in_file)
        }
        _ => return None,
    };
    used.then_some(area)
}

pub fn origin(ctx: &Ctx, doc: &DocumentMut, has: &dyn Fn(&dyn TableLike) -> bool) -> Option<Layer> {
    crate::layers::deciding(&ctx.chain(), &|l| {
        ctx.table(doc, l).map(has).unwrap_or(false)
    })
}

pub fn writable(layer: Layer) -> Layer {
    match layer {
        Layer::Base => Layer::Shared,
        other => other,
    }
}

pub fn place(
    ctx: &Ctx,
    doc: &DocumentMut,
    to: Option<&Layer>,
    has: &dyn Fn(&dyn TableLike) -> bool,
) -> Layer {
    to.cloned()
        .or_else(|| origin(ctx, doc, has).map(writable))
        .unwrap_or(Layer::Shared)
}

pub const ABSENT: &str = "\u{0}absent";

pub fn plan_clear(
    ctx: &Ctx,
    target: &Layer,
    value: &dyn Fn(&Layer) -> Option<String>,
) -> (Vec<Layer>, Cleared) {
    let others = ctx.other_machines();
    let mut chains = vec![ctx.chain()];
    chains.extend(others.iter().map(|n| ctx.config.chain_for(n)));
    let mut known: Vec<(Layer, Option<String>)> = Vec::new();
    for l in chains.iter().flatten() {
        if *l != Layer::Base && !known.iter().any(|(k, _)| k == l) {
            known.push((l.clone(), value(l)));
        }
    }
    let at = |l: &Layer| {
        known
            .iter()
            .find(|(k, _)| k == l)
            .and_then(|(_, v)| v.clone())
    };
    let candidates: Vec<Layer> = ctx
        .above(target)
        .into_iter()
        .filter(|l| at(l).is_some())
        .collect();
    let uses: Vec<(String, bool)> = others
        .iter()
        .zip(&chains[1..])
        .map(|(n, c)| (n.clone(), c.contains(target)))
        .collect();
    let resolve = |stripped: &[Layer]| -> crate::layers::Resolved {
        Some(
            chains
                .iter()
                .map(|c| {
                    c.iter()
                        .rev()
                        .filter(|l| !stripped.contains(l))
                        .find_map(at)
                })
                .collect(),
        )
    };
    crate::layers::clear(&candidates, &uses, &resolve)
}

pub fn entry_value(d: &crate::config::Desired, id: &EntryId) -> Option<String> {
    match id {
        EntryId::Domain(domain) => d.defaults_whole.get(domain).map(|r| norm_rel(r)),
        EntryId::Default { host, domain, key } => default_value(d, domain, key, *host),
        EntryId::AppValue { app, key } => d
            .apps
            .get(app)
            .and_then(|a| a.values.get(key))
            .map(|v| v.to_string()),
        EntryId::Appearance(key) => d.appearance.get(key).map(|v| v.to_string()),
        EntryId::Headless(key) => d.headless.get(key).map(|v| v.to_string()),
        EntryId::DefaultApp(key) => d.default_apps.get(key).cloned(),
        EntryId::System(key) => d.system.get(key).map(|v| v.to_string()),
        EntryId::MenuExtra(name) => menu_extra_value(d, name),
        EntryId::Dock(side) => d
            .dock
            .as_ref()
            .and_then(|k| match side {
                DockSide::Left => k.left.clone(),
                DockSide::Right => k.right.clone(),
            })
            .map(|l| l.join("\u{1f}")),
        EntryId::Wallpaper => d.wallpaper.as_ref().map(wallpaper_value),
        EntryId::TerminalProfile(_) | EntryId::TerminalKey(_) => {
            d.terminal_plist.as_deref().map(norm_rel)
        }
        EntryId::File(rel) => d.files_mode.get(rel).cloned(),
        EntryId::Package(kind, name) => {
            package_present(d, *kind, name).then(|| "present".to_string())
        }
        EntryId::Service(kind, name) => {
            services::listed_name(d, *kind, name).map(|_| "present".to_string())
        }
        EntryId::Toolchain(_) => None,
        EntryId::TouchId => d.sudo_touch_id.then(|| "present".to_string()),
    }
}

fn default_value(
    d: &crate::config::Desired,
    domain: &str,
    key: &str,
    host: bool,
) -> Option<String> {
    let reset = d
        .resets(host)
        .get(domain)
        .is_some_and(|l| l.iter().any(|k| k == key));
    if reset {
        return Some(ABSENT.to_string());
    }
    d.defaults
        .get(&(domain.to_string(), host))
        .and_then(|m| m.get(key))
        .map(|v| v.to_string())
}

pub fn menu_extra_value(d: &crate::config::Desired, name: &str) -> Option<String> {
    if d.show_extras.iter().any(|x| x == name) {
        Some("shown".into())
    } else if d.hide_extras.iter().any(|x| x == name) {
        Some("hidden".into())
    } else {
        None
    }
}

fn wallpaper_value(w: &crate::config::Wallpaper) -> String {
    let mut w = w.clone();
    if w.source == "file" {
        w.path = w.path.as_deref().map(norm_rel);
    }
    format!("{w:?}")
}

fn package_present(d: &crate::config::Desired, kind: PackageKind, name: &str) -> bool {
    let listed = |list: &[String]| {
        list.iter()
            .any(|x| x == name || x.rsplit('/').next() == Some(name))
    };
    match kind {
        PackageKind::Tap => d.taps.iter().any(|t| t.name == name),
        PackageKind::Formula => listed(&d.formulae),
        PackageKind::Cask => d
            .casks
            .iter()
            .any(|c| c.name == name || c.name.rsplit('/').next() == Some(name)),
        PackageKind::Mas => d.appstore.iter().any(|m| m.id.to_string() == name),
        PackageKind::Vscode => listed(&d.vscode),
        PackageKind::Cargo => listed(&d.cargo),
        PackageKind::Go => listed(&d.go),
        PackageKind::Npm => listed(&d.npm),
        PackageKind::Uv => listed(&d.uv),
    }
}

fn copy_item(src: &dyn TableLike, out: &mut dyn TableLike, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let Some(item) = tomlutil::nested_ref(src, parents).and_then(|t| t.get(last)) else {
        return;
    };
    if let Some(t) = tomlutil::nested_mut(out, parents, true) {
        t.insert(last, item.clone());
    }
}

fn layer_slice(src: &dyn TableLike, id: &EntryId) -> toml_edit::Table {
    let mut out = toml_edit::Table::new();
    if let Some(apps) = src.get("apps").and_then(Item::as_table_like) {
        for (name, app) in apps.iter() {
            let domain = app.as_table_like().and_then(|a| a.get("domain")).cloned();
            if let Some(t) = tomlutil::nested_mut(&mut out, &["apps", name], true) {
                if let Some(d) = domain {
                    t.insert("domain", d);
                }
            }
        }
    }
    match id {
        EntryId::Domain(domain) => copy_item(src, &mut out, &["defaults_whole", domain]),
        EntryId::Default { host, domain, key } => {
            let sec = defaults::section(*host);
            copy_item(src, &mut out, &[sec, domain, key]);
            if let Some(resets) = tomlutil::reset_section(sec) {
                copy_resets(src, &mut out, (resets, domain), key);
            }
        }
        EntryId::AppValue { app, key } => {
            copy_item(src, &mut out, &["apps", app, "process"]);
            copy_item(src, &mut out, &["apps", app, "launch"]);
            copy_item(src, &mut out, &["apps", app, "values", key]);
        }
        EntryId::Appearance(key) => copy_item(src, &mut out, &["appearance", key]),
        EntryId::Headless(key) => copy_item(src, &mut out, &["headless", key]),
        EntryId::DefaultApp(key) => copy_item(src, &mut out, &[default_apps::SECTION, key]),
        EntryId::System(key) => copy_item(src, &mut out, &[system::SECTION, key]),
        EntryId::Package(kind, name) => packages_slice(src, &mut out, *kind, name),
        EntryId::Toolchain(_) => copy_item(src, &mut out, &["packages"]),
        EntryId::File(_)
        | EntryId::TouchId
        | EntryId::Service(..)
        | EntryId::MenuExtra(_)
        | EntryId::TerminalProfile(_)
        | EntryId::TerminalKey(_)
        | EntryId::Dock(_)
        | EntryId::Wallpaper => copy_item(src, &mut out, &[id.area().name()]),
    }
    if let Some(key) = written_key(id) {
        copy_writers(src, &mut out, key);
    }
    out
}

fn written_key(id: &EntryId) -> Option<&str> {
    match id {
        EntryId::Default {
            host: false, key, ..
        }
        | EntryId::AppValue { key, .. } => Some(key),
        EntryId::Appearance(friendly) => appearance::domain_key(friendly),
        EntryId::Dock(side) => Some(side.plist_key()),
        EntryId::MenuExtra(_) => Some(menubar::LIST),
        _ => None,
    }
}

fn copy_resets(
    src: &dyn TableLike,
    out: &mut toml_edit::Table,
    (section, domain): (&str, &str),
    key: &str,
) {
    let list = tomlutil::nested_ref(src, &[section])
        .and_then(|t| t.get(domain))
        .and_then(Item::as_array);
    let Some(list) = list else {
        return;
    };
    let unreset = format!("-{key}");
    let named = |v: &&toml_edit::Value| v.as_str().is_some_and(|k| k == key || k == unreset);
    let kept: toml_edit::Array = list.iter().filter(named).cloned().collect();
    if let Some(t) = tomlutil::nested_mut(out, &[section], true) {
        t.insert(domain, toml_edit::value(kept));
    }
}

fn copy_writers(src: &dyn TableLike, out: &mut toml_edit::Table, key: &str) {
    let names = |section: &str| -> Vec<String> {
        tomlutil::nested_ref(src, &[section])
            .map(|t| t.iter().map(|(name, _)| name.to_string()).collect())
            .unwrap_or_default()
    };
    for domain in names("defaults") {
        copy_item(src, out, &["defaults", &domain, key]);
    }
    for domain in names("defaults_reset") {
        copy_resets(src, out, ("defaults_reset", &domain), key);
    }
    for app in names("apps") {
        copy_item(src, out, &["apps", &app, "values", key]);
    }
    for section in [
        "defaults_whole",
        "appearance",
        "dock",
        "menubar",
        "terminal",
    ] {
        copy_item(src, out, &[section]);
    }
}

fn packages_slice(src: &dyn TableLike, out: &mut toml_edit::Table, kind: PackageKind, name: &str) {
    if kind == PackageKind::Mas {
        copy_item(src, out, &["packages"]);
        return;
    }
    let list = kind.list_key();
    let Some(items) = tomlutil::nested_ref(src, &["packages"])
        .and_then(|p| p.get(list))
        .and_then(Item::as_array)
    else {
        return;
    };
    let last = |s: &str| {
        s.trim_start_matches('-')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let want = last(name);
    let mut kept = toml_edit::Array::new();
    for v in items.iter() {
        let named = match v {
            toml_edit::Value::String(s) => Some(s.value().as_str()),
            toml_edit::Value::InlineTable(t) => t.get("name").and_then(|n| n.as_str()),
            _ => None,
        };
        if named.map(|n| last(n) == want).unwrap_or(true) {
            kept.push(v.clone());
        }
    }
    if let Some(t) = tomlutil::nested_mut(out, &["packages"], true) {
        t.insert(list, toml_edit::value(kept));
    }
}

pub fn entry_slice(doc: &DocumentMut, id: &EntryId) -> DocumentMut {
    let root = doc.as_table();
    let mut out = DocumentMut::new();
    for (k, item) in layer_slice(root, id).iter() {
        out.insert(k, item.clone());
    }
    for group in ["profile", "machine"] {
        let Some(layers) = root.get(group).and_then(Item::as_table_like) else {
            continue;
        };
        let mut sliced = toml_edit::Table::new();
        for (name, item) in layers.iter() {
            let Some(src) = item.as_table_like() else {
                continue;
            };
            let mut t = layer_slice(src, id);
            if group == "machine" {
                if let Some(p) = src.get("profiles") {
                    t.insert("profiles", p.clone());
                }
            }
            sliced.insert(name, Item::Table(t));
        }
        out.insert(group, Item::Table(sliced));
    }
    tomlutil::keep_layer_headers(&mut out);
    out
}

pub fn resolved_values(
    config: &crate::config::Config,
    doc: &DocumentMut,
    machines: &[String],
    id: &EntryId,
) -> Option<Vec<Option<String>>> {
    let shown = entry_slice(doc, id);
    let base = match &config.base {
        Some(base) => Some(std::sync::Arc::new(
            base.only(&|doc| entry_slice(doc, id)).ok()?,
        )),
        None => None,
    };
    let config = crate::config::Config::parse(&shown.to_string())
        .ok()?
        .with_base(base);
    Some(
        machines
            .iter()
            .map(|m| match config.desired_for(m) {
                Ok(d) => entry_value(&d, id),
                Err(e) => Some(format!("\u{0}error {e}")),
            })
            .collect(),
    )
}

pub fn clear_above(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    id: &EntryId,
    remove: &dyn Fn(&mut dyn TableLike) -> bool,
) -> Cleared {
    let base = entry_slice(doc, id);
    let strip = |layers: &[Layer]| -> DocumentMut {
        let mut copy = base.clone();
        for l in layers {
            if let Some(t) = tomlutil::layer_table_mut(&mut copy, l, false) {
                remove(t);
            }
        }
        copy
    };
    let candidates: Vec<Layer> = ctx
        .above(layer)
        .into_iter()
        .filter(|l| {
            let mut copy = base.clone();
            tomlutil::layer_table_mut(&mut copy, l, false)
                .map(remove)
                .unwrap_or(false)
        })
        .collect();
    let others = ctx.other_machines();
    let uses: Vec<(String, bool)> = others
        .iter()
        .map(|m| (m.clone(), ctx.config.chain_for(m).contains(layer)))
        .collect();
    let mut machines = vec![ctx.machine.clone()];
    machines.extend(others);
    let resolve =
        |stripped: &[Layer]| resolved_values(&ctx.config, &strip(stripped), &machines, id);
    let (gone, cleared) = crate::layers::clear(&candidates, &uses, &resolve);
    for l in &gone {
        if let Some(t) = tomlutil::layer_table_mut(doc, l, false) {
            remove(t);
        }
    }
    cleared
}

pub fn defined_below_any(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    has: &dyn Fn(&dyn TableLike) -> bool,
) -> bool {
    let mut chains = vec![ctx.chain()];
    chains.extend(ctx.other_machines().iter().map(|n| ctx.config.chain_for(n)));
    chains
        .iter()
        .any(|chain| match chain.iter().position(|l| l == layer) {
            Some(at) => chain[..at]
                .iter()
                .any(|l| ctx.table(doc, l).map(has).unwrap_or(false)),
            None => false,
        })
}

pub fn elsewhere(
    ctx: &Ctx,
    doc: &DocumentMut,
    has: &dyn Fn(&dyn TableLike) -> bool,
) -> Vec<String> {
    let chain = ctx.chain();
    let mut out = Vec::new();
    let root = doc.as_table();
    for (group, make) in [
        ("profile", Layer::Profile as fn(String) -> Layer),
        ("machine", Layer::Machine as fn(String) -> Layer),
    ] {
        let Some(t) = root.get(group).and_then(Item::as_table) else {
            continue;
        };
        for (name, item) in t.iter() {
            let layer = make(name.to_string());
            if chain.contains(&layer) {
                continue;
            }
            if item.as_table_like().map(has).unwrap_or(false) {
                out.push(layer.label());
            }
        }
    }
    out
}

pub fn kept_note(label: &str, cleared: &Cleared) -> Option<String> {
    if cleared.kept.is_empty() {
        return None;
    }
    let one = cleared.kept.len() == 1;
    let kept = cleared.kept.join(", ");
    let sets = if one { "sets" } else { "set" };
    let stays = if one { "remains" } else { "remain" };
    let above = if cleared.shielded.is_empty() {
        String::new()
    } else {
        format!(
            ", and {} above it {} as well",
            cleared.shielded.join(", "),
            if cleared.shielded.len() == 1 {
                "remains"
            } else {
                "remain"
            }
        )
    };
    if !cleared.decides {
        return Some(format!(
            "{label}: {kept} also {sets} it for other Macs and {stays} unchanged{above}; this Mac uses the captured value nonetheless"
        ));
    }
    if !cleared.shielded.is_empty() {
        return Some(format!(
            "{label}: {kept} also {sets} it for other Macs and {stays} unchanged{above}, so this Mac keeps its value. `--to here` changes what this Mac uses"
        ));
    }
    Some(format!(
        "{label}: {kept} also {sets} it and still {} on this Mac; removing it there would change what other Macs receive, so {} remains there. `--to here` changes what this Mac uses",
        if one { "wins" } else { "win" },
        if one { "it" } else { "each" },
    ))
}

fn gone_note(label: &str, layer: &Layer, cleared: &Cleared, what: (&str, &str)) -> Option<String> {
    if cleared.gone.is_empty() {
        return None;
    }
    let others = cleared.follow.join(", ");
    let on = match (cleared.kept.is_empty(), others.is_empty()) {
        (true, true) => "this Mac".to_string(),
        (true, false) => format!("this Mac and on {others}"),
        (false, false) => others,
        (false, true) => String::new(),
    };
    Some(format!(
        "{label}: the {} in {} has been removed{}",
        what.0,
        cleared.gone.join(", "),
        if on.is_empty() {
            String::new()
        } else {
            format!(", so the {} from {} applies on {on}", what.1, layer.label())
        }
    ))
}

pub fn file_notes(done: &mut Done, label: &str, layer: &Layer, cleared: &Cleared) {
    done.notes
        .extend(gone_note(label, layer, cleared, ("copy", "file")));
    done.notes.extend(kept_note(label, cleared));
}

pub fn layering_notes(
    ctx: &Ctx,
    label: &str,
    layer: &Layer,
    cleared: &Cleared,
    others: &[String],
) -> Vec<String> {
    let mut notes: Vec<String> = kept_note(label, cleared).into_iter().collect();
    notes.extend(gone_note(label, layer, cleared, ("override", "value")));
    if !others.is_empty() && !matches!(layer, Layer::Machine(m) if m == &ctx.machine) {
        notes.push(format!(
            "{label}: {} keep their own value",
            others.join(", ")
        ));
    }
    notes
}

pub fn end_reset(
    table: &mut dyn TableLike,
    layer: &Layer,
    (domain, key): (&str, &str),
) -> Option<String> {
    let gone = tomlutil::remove_from_array(table, &["defaults_reset"], domain, key);
    gone.then(|| {
        format!(
            "{domain} {key}: the reset in {} has been removed, because it would undo the captured value",
            layer.label()
        )
    })
}

pub const AUTOMATION: &str = "System Events did not answer within 30 s; a permission prompt may be waiting. Allow this app under System Settings, Privacy & Security, Automation";

pub fn system_events(
    sys: &dyn crate::system::System,
    script: &str,
) -> std::result::Result<(), String> {
    match sys.run_timeout("osascript", &["-e", script], 30) {
        Ok(o) if o.ok() => Ok(()),
        Ok(o) if o.stderr.contains("-1743") || o.stderr.contains("-1744") => Err(
            "this app has no permission to control System Events; allow it under System Settings, Privacy & Security, Automation".into(),
        ),
        Ok(o) => Err(format!("System Events refused: {}", o.stderr.trim())),
        Err(_) => Err(AUTOMATION.into()),
    }
}

pub fn norm_rel(rel: &str) -> String {
    let parts: Vec<String> = std::path::Path::new(rel)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        rel.to_string()
    } else {
        parts.join("/")
    }
}

pub fn pointer_of(table: &dyn TableLike, path: &[&str], key: &str) -> Option<String> {
    tomlutil::nested_ref(table, path)
        .and_then(|t| t.get(key))
        .and_then(Item::as_str)
        .map(norm_rel)
}

fn split_dir(rel: &str) -> (String, &str) {
    match rel.rsplit_once('/') {
        Some((d, f)) => (format!("{d}/"), f),
        None => (String::new(), rel),
    }
}

pub fn tagged_path(rel: &str, layer: &Layer) -> String {
    let Some(tag) = layer.file_tag() else {
        return rel.to_string();
    };
    let (dir, file) = split_dir(rel);
    match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{dir}{stem}.{tag}.{ext}"),
        _ => format!("{dir}{file}.{tag}"),
    }
}

pub fn untagged_path(rel: &str, layer: &Layer) -> String {
    let Some(tag) = layer.file_tag() else {
        return rel.to_string();
    };
    let (dir, file) = split_dir(rel);
    let inner = format!(".{tag}.");
    if let Some(i) = file.rfind(&inner) {
        return format!("{dir}{}{}", &file[..i], &file[i + inner.len() - 1..]);
    }
    match file.strip_suffix(&format!(".{tag}")) {
        Some(stem) if !stem.is_empty() => format!("{dir}{stem}"),
        _ => rel.to_string(),
    }
}

fn pointer_used(doc: &DocumentMut, path: &[&str], key: &str, rel: &str) -> bool {
    let root = doc.as_table();
    if pointer_of(root, path, key).as_deref() == Some(rel) {
        return true;
    }
    for group in ["profile", "machine"] {
        let Some(t) = root.get(group).and_then(Item::as_table) else {
            continue;
        };
        for (_, item) in t.iter() {
            if item
                .as_table_like()
                .map(|t| pointer_of(t, path, key).as_deref() == Some(rel))
                .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

pub struct Pointer {
    pub layer: Layer,
    pub rel: String,
    pub before: Option<String>,
    pub cleared: Cleared,
    pub orphans: Vec<String>,
}

pub fn pointing(doc: &DocumentMut, path: &[&str], key: &str, rel: &str) -> Vec<Layer> {
    let mut layers = vec![Layer::Shared];
    for (group, make) in [
        ("profile", Layer::Profile as fn(String) -> Layer),
        ("machine", Layer::Machine as fn(String) -> Layer),
    ] {
        if let Some(t) = doc.as_table().get(group).and_then(Item::as_table) {
            layers.extend(t.iter().map(|(n, _)| make(n.to_string())));
        }
    }
    layers
        .into_iter()
        .filter(|l| {
            tomlutil::layer_table_ref(doc, l)
                .and_then(|t| pointer_of(t, path, key))
                .as_deref()
                == Some(rel)
        })
        .collect()
}

fn free_path(ctx: &Ctx, doc: &DocumentMut, path: &[&str], key: &str, wanted: &str) -> String {
    let taken = |r: &str| !pointing(doc, path, key, r).is_empty();
    if !taken(wanted) {
        return wanted.to_string();
    }
    let (dir, file) = split_dir(wanted);
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (file.to_string(), String::new()),
    };
    (2..)
        .map(|n| format!("{dir}{stem}.{n}{ext}"))
        .find(|r| !taken(r) && !ctx.sys.exists(&ctx.repo.join(r)))
        .unwrap_or_else(|| wanted.to_string())
}

#[derive(Clone, Copy, Debug)]
pub struct PointerAt<'a> {
    pub table: &'a [&'a str],
    pub key: &'a str,
}

pub fn pointer_file(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    to: Option<&Layer>,
    at: PointerAt,
    effective: &str,
) -> Result<Pointer> {
    let PointerAt { table: path, key } = at;
    if !crate::ctx::safe_rel(effective) {
        return Err(outside_repo(effective, at));
    }
    let effective = norm_rel(effective);
    let effective = effective.as_str();
    let has = |t: &dyn TableLike| pointer_of(t, path, key).is_some();
    let from = origin(ctx, doc, &has).map_or(Layer::Shared, writable);
    let layer = to.cloned().unwrap_or_else(|| from.clone());
    let own = tomlutil::layer_table_ref(doc, &layer).and_then(|t| pointer_of(t, path, key));
    if let Some(r) = own.as_deref().filter(|r| !crate::ctx::safe_rel(r)) {
        return Err(anyhow!(
            "{r:?} in {} is not a path inside the repository; fix [{}] {key} first",
            layer.label(),
            path.join(".")
        ));
    }
    let before = own.clone();
    let shared_with_others = |r: &str| pointing(doc, path, key, r).into_iter().any(|l| l != layer);
    let rel = match own {
        Some(r) if !shared_with_others(&r) => r,
        own => {
            let wanted = match &own {
                Some(r) => tagged_path(r, &layer),
                None if ctx.rank(&layer) > ctx.rank(&from) => tagged_path(effective, &layer),
                None => untagged_path(effective, &from),
            };
            let r = free_path(ctx, doc, path, key, &wanted);
            set_pointer(doc, &layer, at, &r)?;
            r
        }
    };
    if !crate::ctx::safe_rel(&rel) {
        return Err(outside_repo(&rel, at));
    }
    let (gone, cleared) = {
        let snapshot: &DocumentMut = doc;
        let value = |l: &Layer| {
            tomlutil::layer_table_ref(snapshot, l).and_then(|t| pointer_of(t, path, key))
        };
        plan_clear(ctx, &layer, &value)
    };
    let orphans = remove_pointers(doc, &gone, at, &rel);
    Ok(Pointer {
        layer,
        rel,
        before,
        cleared,
        orphans,
    })
}

fn outside_repo(rel: &str, at: PointerAt) -> anyhow::Error {
    anyhow!(
        "{rel:?} is not a path inside the repository; fix [{}] {} first",
        at.table.join("."),
        at.key
    )
}

fn set_pointer(doc: &mut DocumentMut, layer: &Layer, at: PointerAt, rel: &str) -> Result<()> {
    let lt = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let t = tomlutil::nested_mut(lt, at.table, true)
        .ok_or_else(|| anyhow!("[{}] is not a table", at.table.join(".")))?;
    tomlutil::put(t, at.key, toml_edit::value(rel));
    Ok(())
}

fn remove_pointers(doc: &mut DocumentMut, gone: &[Layer], at: PointerAt, rel: &str) -> Vec<String> {
    let PointerAt { table: path, key } = at;
    let mut orphans = Vec::new();
    for l in gone {
        let Some(t) = tomlutil::layer_table_mut(doc, l, false) else {
            continue;
        };
        let old = pointer_of(t, path, key);
        if tomlutil::remove_key(t, path, key) {
            if let Some(o) = old.filter(|o| o != rel) {
                orphans.push(o);
            }
        }
    }
    orphans
        .into_iter()
        .filter(|o| crate::ctx::safe_rel(o) && !pointer_used(doc, path, key, o))
        .collect()
}

pub fn all() -> Vec<Box<dyn Area>> {
    vec![
        Box::new(files::Files),
        Box::new(sudo::Sudo),
        Box::new(packages::Packages),
        Box::new(services::ServicesArea),
        Box::new(default_apps::DefaultApps),
        Box::new(defaults::Defaults),
        Box::new(apps::Apps),
        Box::new(appearance::Appearance),
        Box::new(menubar::Menubar),
        Box::new(terminal::Terminal),
        Box::new(dock::Dock),
        Box::new(wallpaper::WallpaperArea),
        Box::new(headless::Headless),
        Box::new(system::SystemArea),
    ]
}
