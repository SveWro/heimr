use crate::areas::{
    self, appearance, default_apps, headless, menubar, system, wallpaper, AreaKind,
};
use crate::base::BASE_FILE;
use crate::config::Desired;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::default_app_commands;
use crate::edit::{self, Setting, Unsetting};
use crate::handlers::app_problem;
use crate::model::{EntryId, Unreadable};
use crate::output::{named_command, quoted_names, shell_quote};
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Result};
use toml_edit::{Array, DocumentMut, InlineTable, Item, TableLike, Value};

pub const MANAGE: &str = "manage";
pub const SUM_FOR: &str =
    "--sha256 is the checksum of the picture in `heimr set wallpaper url <address>`";
const ON_OR_OFF: &str = "true or false";
const SHOW: &str = "show_extras";
const HIDE: &str = "hide_extras";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    Keys,
    Extras,
    Picture,
}

pub struct Settable {
    pub name: &'static str,
    pub keys: fn() -> Vec<&'static str>,
    pub takes: fn(&str) -> &'static str,
    pub check: fn(&str, &toml::Value) -> bool,
    pub id: fn(&str) -> Option<EntryId>,
    pub store: Store,
    pub root: bool,
}

static SETTABLE: [Settable; 8] = [
    Settable {
        name: default_apps::SECTION,
        keys: Vec::new,
        takes: |_| "the bundle id or the name of an app",
        check: |_, v| v.as_str().is_some_and(|app| app_problem(app).is_none()),
        id: |kind| Some(EntryId::DefaultApp(kind.into())),
        store: Store::Keys,
        root: false,
    },
    Settable {
        name: "appearance",
        keys: || {
            appearance::KEYS
                .iter()
                .map(|(friendly, _)| *friendly)
                .collect()
        },
        takes: appearance::takes,
        check: |key, v| appearance::to_plist(key, v).is_ok(),
        id: |key| Some(EntryId::Appearance(key.into())),
        store: Store::Keys,
        root: false,
    },
    Settable {
        name: "headless",
        keys: || headless::KEYS.to_vec(),
        takes: headless::takes,
        check: |key, v| headless::to_val(key, v).is_ok(),
        id: |key| Some(EntryId::Headless(key.into())),
        store: Store::Keys,
        root: true,
    },
    Settable {
        name: system::SECTION,
        keys: || system::KEYS.to_vec(),
        takes: system::takes,
        check: |key, v| system::to_val(key, v).is_ok(),
        id: |key| Some(EntryId::System(key.into())),
        store: Store::Keys,
        root: true,
    },
    Settable {
        name: "sudo",
        keys: || vec!["touch_id"],
        takes: |_| ON_OR_OFF,
        check: |_, v| v.is_bool(),
        id: |_| Some(EntryId::TouchId),
        store: Store::Keys,
        root: true,
    },
    Settable {
        name: MANAGE,
        keys: || AreaKind::ALL.map(AreaKind::name).to_vec(),
        takes: |_| ON_OR_OFF,
        check: |_, v| v.is_bool(),
        id: |_| None,
        store: Store::Keys,
        root: false,
    },
    Settable {
        name: "menubar",
        keys: Vec::new,
        takes: |_| "show or hide",
        check: |_, v| matches!(v.as_str(), Some("show" | "hide")),
        id: |name| Some(EntryId::MenuExtra(name.into())),
        store: Store::Extras,
        root: false,
    },
    Settable {
        name: "wallpaper",
        keys: || wallpaper::SOURCES.to_vec(),
        takes: |_| "a picture",
        check: |_, v| v.is_str(),
        id: |_| Some(EntryId::Wallpaper),
        store: Store::Picture,
        root: false,
    },
];

pub enum Named {
    Settable(&'static Settable),
    Other(AreaKind),
}

impl Named {
    fn name(&self) -> &'static str {
        match self {
            Named::Settable(s) => s.name,
            Named::Other(area) => area.name(),
        }
    }
}

pub fn named(domain: &str) -> Option<Named> {
    let known = SETTABLE
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(domain));
    let other = || AreaKind::parse(&domain.to_ascii_lowercase()).map(Named::Other);
    known.map(Named::Settable).or_else(other)
}

fn other_way(area: AreaKind) -> &'static str {
    match area {
        AreaKind::Packages => "`heimr add`, `heimr remove` and `heimr ignore` change the lists",
        AreaKind::Dock => "`heimr dock add`, `heimr dock move` and `heimr dock remove` change the lists, and settings such as the size belong to the domain com.apple.dock",
        AreaKind::Services => {
            "`heimr services add` and `heimr services remove` change the lists"
        }
        AreaKind::Files => "`heimr files add` and `heimr files remove` change it",
        AreaKind::Terminal => "`heimr capture terminal` takes the profiles of this Mac",
        AreaKind::Defaults => "name the domain of the setting itself, such as com.apple.finder",
        AreaKind::Apps => "name the app, as in `heimr set Stats CPU_state true --app Stats`",
        _ => "`heimr --help` lists the commands",
    }
}

fn no_settings_here(area: AreaKind) -> anyhow::Error {
    ui::wrong_use(format!(
        "{area} is an area of heimr and has no single settings for this command; {}",
        other_way(area)
    ))
}

impl Settable {
    fn section<'t>(&self, t: &'t dyn TableLike) -> Option<&'t dyn TableLike> {
        tomlutil::nested_ref(t, &[self.name])
    }

    fn holds(&self, t: &dyn TableLike, key: &str) -> bool {
        match self.store {
            Store::Keys => self.section(t).is_some_and(|s| s.contains_key(key)),
            Store::Extras => [SHOW, HIDE]
                .iter()
                .any(|list| tomlutil::array_has(t, &[self.name], list, key)),
            Store::Picture => {
                let source = || self.section(t)?.get("source")?.as_str();
                t.contains_key(self.name) && (key.is_empty() || source() == Some(key))
            }
        }
    }

    fn mentions(&self, t: &dyn TableLike, key: &str) -> bool {
        self.holds(t, key) || (self.store == Store::Extras && self.holds(t, &format!("-{key}")))
    }

    fn remove(&self, t: &mut dyn TableLike, key: &str) -> bool {
        match self.store {
            Store::Keys => tomlutil::remove_key(t, &[self.name], key),
            Store::Extras => {
                let unmark = format!("-{key}");
                let mut hit = false;
                for list in [SHOW, HIDE] {
                    for name in [key, unmark.as_str()] {
                        hit |= tomlutil::remove_from_array(t, &[self.name], list, name);
                    }
                }
                hit
            }
            Store::Picture => self.holds(t, key) && t.remove(self.name).is_some(),
        }
    }

    fn put(&self, t: &mut dyn TableLike, key: &str, new: &New) -> Result<()> {
        let no_table = || anyhow!("[{}] is not a table", self.name);
        match new {
            New::Picture(fields) => tomlutil::put_fields(t, self.name, fields.clone()),
            New::Extra(show) => {
                let (to, from) = if *show { (SHOW, HIDE) } else { (HIDE, SHOW) };
                tomlutil::remove_from_array(t, &[self.name], from, key);
                tomlutil::remove_from_array(t, &[self.name], to, &format!("-{key}"));
                let section = tomlutil::nested_mut(t, &[self.name], true).ok_or_else(no_table)?;
                let list = section
                    .entry(to)
                    .or_insert(Item::Value(Value::Array(Array::new())))
                    .as_array_mut()
                    .ok_or_else(|| anyhow!("{}.{to} is not a list", self.name))?;
                if !tomlutil::array_contains(list, key) {
                    tomlutil::insert_at(list, list.len(), Value::from(key));
                }
            }
            New::Value(value) => {
                let section = tomlutil::nested_mut(t, &[self.name], true).ok_or_else(no_table)?;
                tomlutil::put(section, key, Item::Value(value.clone()));
                if let Some(item) = t.get_mut(self.name) {
                    tomlutil::tidy_inline(item);
                }
            }
        }
        Ok(())
    }

    fn effect(&self, d: &Desired, key: &str) -> Option<String> {
        match (self.id)(key) {
            Some(id) => areas::entry_value(d, &id),
            None => d.manage.get(key).map(bool::to_string),
        }
    }

    fn known(&self, key: &str) -> Result<()> {
        let keys = (self.keys)();
        if keys.is_empty() || keys.contains(&key) {
            return Ok(());
        }
        Err(ui::wrong_use(format!(
            "{} has nothing named {key:?}; it takes {}",
            self.name,
            keys.join(", ")
        )))
    }

    fn command(&self, verb: &str, key: &str, layer: &Layer) -> String {
        let command = format!("heimr {verb} {}", self.name);
        let to = format!(" --to {}", shell_quote(&layer.label()));
        match key.is_empty() {
            true => format!("{command}{to}"),
            false => named_command(&command, &[key], &to),
        }
    }

    fn label(&self, key: &str) -> String {
        format!("{} {key}", self.name).trim_end().to_string()
    }
}

enum New {
    Value(Value),
    Extra(bool),
    Picture(InlineTable),
}

fn readings(text: &str, takes: &str) -> Vec<toml::Value> {
    let mut out = Vec::new();
    if let Ok(i) = text.parse::<i64>() {
        out.push(toml::Value::Integer(i));
    }
    let on = match text.to_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" => Some(false),
        _ => None,
    };
    out.extend(on.map(toml::Value::Boolean));
    let listed = || {
        takes
            .split([' ', ','])
            .any(|word| word == text && word != "true" && word != "false")
    };
    if on.is_none() || listed() {
        out.push(toml::Value::String(text.to_string()));
    }
    out
}

fn checked_value(s: &Settable, key: &str, text: &str) -> Result<Value> {
    s.known(key)?;
    let takes = (s.takes)(key);
    let usable = !text.is_empty() && !text.chars().any(char::is_control);
    let read = readings(text, takes)
        .into_iter()
        .find(|v| usable && (s.check)(key, v));
    match read {
        Some(toml::Value::Integer(i)) => Ok(Value::from(i)),
        Some(toml::Value::Boolean(b)) => Ok(Value::from(b)),
        Some(toml::Value::String(t)) => Ok(Value::from(t)),
        _ => Err(ui::wrong_use(format!(
            "{} {key} takes {takes}, and {text:?} is none of these",
            s.name
        ))),
    }
}

fn checked_extra(s: &Settable, key: &str, text: &str) -> Result<New> {
    if matches!(key, "show" | "hide") {
        return Err(ui::wrong_use(format!(
            "the name of the menu extra comes first, as in `heimr set menubar {} {key}`",
            shell_quote(text)
        )));
    }
    if !menubar::valid_extra(key) || key.starts_with('-') {
        return Err(ui::wrong_use(format!(
            "{key:?} is not the name of a menu extra; the names are those of the files in {}, without .menu",
            menubar::EXTRAS_DIR
        )));
    }
    let value = checked_value(s, key, text)?;
    Ok(New::Extra(value.as_str() == Some("show")))
}

fn refuse_flags(name: &str, setting: &Setting) -> Result<()> {
    let flag = match (setting.host, setting.ty) {
        (true, _) => "--host",
        (_, Some(_)) => "--type",
        _ => return Ok(()),
    };
    Err(ui::wrong_use(format!(
        "{flag} belongs to a preference domain, and {name} is an area of heimr; leave it out"
    )))
}

struct Written {
    layer: Layer,
    shown: String,
    file: Option<(String, Vec<u8>)>,
    replaced: Option<String>,
}

fn write(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    s: &Settable,
    setting: &Setting,
    to: Option<&str>,
) -> Result<Written> {
    let Setting { key, value, .. } = *setting;
    let place = if s.store == Store::Picture { "" } else { key };
    let mut explicit = to.map(|l| ctx.layer_from(l)).transpose()?;
    if s.name == system::SECTION {
        explicit = system::before_set(ctx, (key, value), explicit)?;
    }
    let early = match s.store {
        Store::Keys => Some(New::Value(checked_value(s, key, value)?)),
        Store::Extras => Some(checked_extra(s, key, value)?),
        Store::Picture => {
            s.known(key)?;
            None
        }
    };
    let layer = areas::place(ctx, doc, explicit.as_ref(), &|t| s.mentions(t, place));
    let mut file = None;
    let new = match early {
        Some(new) => new,
        None => {
            let asked = (key, value, setting.sha256);
            let picture = wallpaper::from_command(ctx, doc, &layer, asked)?;
            file = picture.file;
            New::Picture(picture.fields)
        }
    };
    let shown = match &new {
        New::Value(v) => v.to_string().trim().to_string(),
        New::Extra(_) => value.to_string(),
        New::Picture(t) => ["path", "url"]
            .iter()
            .find_map(|k| t.get(k)?.as_str())
            .unwrap_or(value)
            .to_string(),
    };
    let replaced = stored_picture(doc, &layer);
    let table = tomlutil::layer_table_mut(doc, &layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    s.put(table, key, &new)?;
    Ok(Written {
        layer,
        shown,
        file,
        replaced,
    })
}

fn stored_picture(doc: &DocumentMut, layer: &Layer) -> Option<String> {
    let table = tomlutil::layer_table_ref(doc, layer)?;
    let held = tomlutil::nested_ref(table, &["wallpaper"])?;
    let file = held.get("source")?.as_str() == Some("file");
    held.get("path")
        .and_then(Item::as_str)
        .filter(|_| file)
        .map(String::from)
}

fn picture_stays(ctx: &Ctx, doc: &DocumentMut, rel: Option<&str>) {
    let Some(rel) = rel.filter(|rel| crate::ctx::safe_rel(rel)) else {
        return;
    };
    let unused = areas::pointing(doc, &["wallpaper"], "path", rel).is_empty();
    if unused && ctx.sys.exists(&ctx.repo.join(rel)) {
        ui::note(&format!(
            "nothing uses {rel} any longer; the file remains in the repository"
        ));
    }
}

pub fn set(ctx: &Ctx, state: &mut State, setting: &Setting, to: Option<&str>) -> Result<i32> {
    let s = match named(setting.domain) {
        Some(Named::Settable(s)) => s,
        Some(Named::Other(area)) => return Err(no_settings_here(area)),
        None => bail!("{:?} is not an area", setting.domain),
    };
    refuse_flags(s.name, setting)?;
    let typed = match s.name == default_apps::SECTION {
        true => Some(default_app_commands::typed(ctx, setting)?),
        false => None,
    };
    let setting = &match &typed {
        Some((key, value)) => Setting {
            key,
            value,
            ..*setting
        },
        None => *setting,
    };
    let key = setting.key;
    if setting.sha256.is_some() && (s.store != Store::Picture || key != "url") {
        return Err(ui::wrong_use(SUM_FOR));
    }
    let mut doc = ctx.load_doc()?;
    let first = s.name == system::SECTION && system::unused(&ctx.config);
    let new = write(ctx, &mut doc, s, setting, to)?;
    let table = tomlutil::layer_table_mut(&mut doc, &new.layer, false);
    let stray = table.is_some_and(|t| remove_stray(t, s.name, key));
    crate::reset_look::after_set(ctx, &mut doc, &new.layer, (s.name, key))?;
    if let Some((rel, bytes)) = &new.file {
        ctx.refuse_if_edited()?;
        wallpaper::keep_in_repo(ctx, rel, bytes)?;
    }
    ctx.save_doc(&doc)?;
    if stray {
        ui::note(&format!(
            "[defaults.{}] {key} in {} has been removed; an earlier call had written the setting there, where it did nothing",
            s.name,
            new.layer.label()
        ));
    }
    if first && !crate::service_commands::needs_new_heimr(ctx) {
        ui::note(&format!(
            "a heimr older than {} does not support [{}] and applies nothing until it is updated",
            crate::projects::SINCE,
            s.name
        ));
    }
    picture_stays(ctx, &doc, new.replaced.as_deref());
    after_set(ctx, state, (s, key), &doc, &new)?;
    ui::done(
        Mark::Ok,
        &format!(
            "Set {} {key} = {} in {}.",
            s.name,
            new.shown,
            new.layer.label()
        ),
    );
    Ok(0)
}

fn hidden_by(
    ctx: &Ctx,
    doc: &DocumentMut,
    (s, key): (&Settable, &str),
    layer: &Layer,
) -> Result<Vec<String>> {
    let place = if s.store == Store::Picture { "" } else { key };
    let mentions = |l: &Layer| ctx.table(doc, l).is_some_and(|t| s.mentions(t, place));
    let above: Vec<Layer> = ctx.above(layer).into_iter().filter(mentions).collect();
    let mut bare = doc.clone();
    for l in &above {
        if let Some(t) = tomlutil::layer_table_mut(&mut bare, l, false) {
            s.remove(t, place);
        }
    }
    let now = s.effect(&edit::desired_here(ctx, doc)?, key);
    if now == s.effect(&edit::desired_here(ctx, &bare)?, key) {
        return Ok(Vec::new());
    }
    Ok(above.iter().map(Layer::label).collect())
}

fn after_set(
    ctx: &Ctx,
    state: &mut State,
    (s, key): (&Settable, &str),
    doc: &DocumentMut,
    new: &Written,
) -> Result<()> {
    let layer = &new.layer;
    if ctx.rank(layer).is_none() {
        ui::note(&format!(
            "this Mac does not use {}; the Macs that use it follow the setting",
            layer.label()
        ));
        return Ok(());
    }
    let hidden = hidden_by(ctx, doc, (s, key), layer)?;
    if !hidden.is_empty() {
        ui::note(&format!(
            "{} {} {} for this Mac, so nothing changes here",
            hidden.join(", "),
            if hidden.len() == 1 {
                "decides"
            } else {
                "decide"
            },
            s.label(key)
        ));
        return Ok(());
    }
    if let Some(other) = decided_by_headless(ctx, doc, s, key)? {
        ui::note(&format!(
            "headless {other} of a more specific section decides that for this Mac, so nothing changes here"
        ));
        return Ok(());
    }
    let Some(id) = (s.id)(key) else {
        manage_note(ctx, key, new.shown == "true");
        return Ok(());
    };
    if let Some(off) = crate::commands::switched_off(ctx, id.area()) {
        ui::note(&off);
        return Ok(());
    }
    if s.store == Store::Picture {
        ui::hint(
            "heimr apply wallpaper --all",
            "shows the picture on this Mac",
        );
        return Ok(());
    }
    if id == EntryId::TouchId && new.shown == "false" {
        ui::note("heimr leaves Touch ID on this Mac unchanged; heimr sudo off turns it off");
        state.forget(&id.key());
        return state.save(ctx.sys);
    }
    compare(ctx, state, s, &id)
}

fn decided_by_headless(
    ctx: &Ctx,
    doc: &DocumentMut,
    s: &Settable,
    key: &str,
) -> Result<Option<&'static str>> {
    if s.name != system::SECTION {
        return Ok(None);
    }
    let here = edit::desired_here(ctx, doc)?;
    Ok(system::check::decided_by_headless(&here, key))
}

fn manage_note(ctx: &Ctx, area: &str, on: bool) {
    if ctx.only_controls() {
        ui::note(&format!(
            "{} only controls the other Macs, so nothing changes here",
            ctx.machine
        ));
    } else if on {
        ui::hint(
            &format!("heimr status {area}"),
            "compares the area on this Mac",
        );
    } else {
        ui::note(&format!(
            "heimr neither compares nor changes {area} on this Mac from now on; what is there is left as it is"
        ));
    }
}

fn compare(ctx: &Ctx, state: &mut State, s: &Settable, id: &EntryId) -> Result<()> {
    let fresh = crate::repo::reload(ctx)?;
    let entries = areas::all()
        .into_iter()
        .find(|a| a.kind() == id.area())
        .map(|a| a.entries(&fresh))
        .transpose()?
        .unwrap_or_default();
    let Some(entry) = entries.into_iter().find(|e| e.id == *id) else {
        return Ok(());
    };
    if entry.unreadable == Some(Unreadable::LeftAlone) {
        ui::note(entry.note.as_deref().unwrap_or_default());
        return Ok(());
    }
    if entry.unreadable.is_some() {
        ui::note("this Mac does not report what it has; status shows the setting as unreadable until it does");
        return Ok(());
    }
    state.set(&id.key(), entry.mac_canon());
    state.save(ctx.sys)?;
    if entry.mac_canon() == entry.repo_canon() {
        ui::note("the Mac already has it");
        return Ok(());
    }
    match crate::commands::shown(&entry, &entry.mac).as_str() {
        "absent" => ui::note("this Mac does not have it yet"),
        has => ui::note(&format!("the Mac has {has}")),
    }
    if let (default_apps::SECTION, Some(note)) = (s.name, &entry.note) {
        ui::note(note);
    }
    if s.root {
        ui::hint(
            &format!("heimr apply {}", s.name),
            "in a terminal writes it to this Mac, with administrator rights",
        );
    } else {
        ui::hint("heimr apply", "writes it to this Mac");
    }
    Ok(())
}

pub fn unset(ctx: &Ctx, state: &mut State, what: &Unsetting, to: Option<&str>) -> Result<i32> {
    let Some(area) = named(what.domain) else {
        bail!("{:?} is not an area", what.domain);
    };
    let canonical = default_app_commands::written(ctx, area.name(), what.key);
    let (name, key) = (area.name(), canonical.as_deref().unwrap_or(what.key));
    if what.host {
        return Err(ui::wrong_use(format!(
            "--host belongs to a preference domain, and {name} is an area of heimr; leave it out"
        )));
    }
    let mut doc = ctx.load_doc()?;
    let tried: Vec<Layer> = match to {
        Some(l) => vec![ctx.existing_layer(l)?],
        None => ctx.own_chain().into_iter().rev().collect(),
    };
    let stray = take_out(&mut doc, &tried, &|t| remove_stray(t, name, key));
    match area {
        Named::Settable(s) if key.is_empty() && s.store != Store::Picture => Err(ui::wrong_use(
            format!("name what to take out of {name}, as in `heimr unset {name} <key>`"),
        )),
        Named::Settable(s) => {
            let removed = take_out(&mut doc, &tried, &|t| s.remove(t, key));
            if !removed.is_empty() {
                return unset_in(ctx, state, (s, key), &doc, (&removed, &stray));
            }
            if stray.is_empty() {
                return Ok(not_there(ctx, &doc, (s, key), &tried));
            }
            only_stray(ctx, &doc, name, key, &stray)
        }
        Named::Other(area) if stray.is_empty() => Err(no_settings_here(area)),
        Named::Other(_) => only_stray(ctx, &doc, name, key, &stray),
    }
}

fn take_out(
    doc: &mut DocumentMut,
    tried: &[Layer],
    remove: &dyn Fn(&mut dyn TableLike) -> bool,
) -> Vec<Layer> {
    let mut hit = Vec::new();
    for layer in tried {
        if tomlutil::layer_table_mut(doc, layer, false).is_some_and(remove) {
            hit.push(layer.clone());
        }
    }
    hit
}

fn labels(layers: &[Layer]) -> String {
    let labels: Vec<String> = layers.iter().map(Layer::label).collect();
    labels.join(", ")
}

fn unset_in(
    ctx: &Ctx,
    state: &mut State,
    (s, key): (&Settable, &str),
    doc: &DocumentMut,
    (removed, stray): (&[Layer], &[Layer]),
) -> Result<i32> {
    let before = ctx.load_doc()?;
    let old = removed.iter().find_map(|l| stored_picture(&before, l));
    after_unset(ctx, state, (s, key), doc, removed)?;
    if !stray.is_empty() {
        ui::note(&format!(
            "{key} under [defaults.{}] in {} has been removed as well; it did nothing there",
            s.name,
            labels(stray)
        ));
    }
    if s.store == Store::Picture {
        picture_stays(ctx, doc, old.as_deref());
    }
    ui::done(
        Mark::Ok,
        &format!("Removed {} from {}.", s.label(key), labels(removed)),
    );
    Ok(0)
}

fn only_stray(
    ctx: &Ctx,
    doc: &DocumentMut,
    name: &str,
    key: &str,
    layers: &[Layer],
) -> Result<i32> {
    ctx.save_doc(doc)?;
    ui::done(
        Mark::Ok,
        &format!(
            "Removed {key} under [defaults.{name}] from {}, where it did nothing.",
            labels(layers)
        ),
    );
    Ok(0)
}

fn after_unset(
    ctx: &Ctx,
    state: &mut State,
    (s, key): (&Settable, &str),
    doc: &DocumentMut,
    removed: &[Layer],
) -> Result<()> {
    let used = removed.iter().any(|l| ctx.rank(l).is_some());
    let left = s.effect(&edit::desired_here(ctx, doc)?, key);
    let id = (s.id)(key);
    if let (Some(id), true, true) = (&id, used, left.is_some()) {
        crate::commands::settle_capture(ctx, state, id);
    }
    ctx.save_doc(doc)?;
    if !used {
        ui::note("this Mac did not use that layer, so nothing changes here");
        return Ok(());
    }
    let Some(left) = left else {
        if let Some(id) = &id {
            state.forget(&id.key());
            state.save(ctx.sys)?;
        }
        ui::note(&match id {
            Some(_) => format!(
                "{} is no longer managed; the Mac keeps what it has",
                s.label(key)
            ),
            None => format!("no layer of this Mac switches {key} on or off, so heimr manages it"),
        });
        return Ok(());
    };
    let place = if s.store == Store::Picture { "" } else { key };
    let holds = |l: &&Layer| ctx.table(doc, l).is_some_and(|t| s.holds(t, place));
    let chain = ctx.chain();
    let still: Vec<String> = chain.iter().filter(holds).map(Layer::label).collect();
    let value = match s.store {
        Store::Picture => String::new(),
        _ => format!(" ({left})"),
    };
    ui::note(&format!(
        "{} still {} it for this Mac{value}",
        still.join(", "),
        if still.len() == 1 { "sets" } else { "set" }
    ));
    if let Some(id) = &id {
        let next = crate::commands::settle_entry(ctx, state, id)?;
        state.save(ctx.sys)?;
        edit::hint_after_unset(ctx, id, next);
    }
    Ok(())
}

fn not_there(ctx: &Ctx, doc: &DocumentMut, (s, key): (&Settable, &str), tried: &[Layer]) -> i32 {
    let mentions = |l: &Layer| ctx.table(doc, l).is_some_and(|t| s.mentions(t, key));
    let elsewhere: Vec<Layer> = ctx
        .every_layer()
        .into_iter()
        .filter(|l| !tried.contains(l) && mentions(l))
        .collect();
    let place = match tried {
        [one] => one.label(),
        _ => "the layers of this Mac".to_string(),
    };
    let labels: Vec<String> = elsewhere.iter().map(Layer::label).collect();
    let why = if !elsewhere.is_empty() {
        format!("nothing was changed; it is set in {}", labels.join(", "))
    } else if mentions(&Layer::Base) {
        let way = match s.store {
            Store::Extras => format!(
                "`heimr set {} {} show` or `hide` decides it here",
                s.name,
                quoted_names(&[key])
            ),
            _ => format!(
                "`heimr set {} {key} <value>` gives it another value here",
                s.name
            ),
        };
        format!(
            "it comes from {}; {BASE_FILE} is a copy of another repository, so nothing was changed. {way}",
            Layer::Base.label()
        )
    } else {
        format!("nothing was changed; {CONFIG_FILE} does not have it")
    };
    ui::failure(&ui::Failure {
        what: format!("{} is not in {place}", s.label(key)),
        why: vec![why],
        commands: elsewhere
            .iter()
            .map(|l| s.command("unset", key, l))
            .collect(),
    });
    4
}

pub fn refuse_reset(domain: &str, key: &str) -> Result<()> {
    let Some(area) = named(domain) else {
        return Ok(());
    };
    let name = area.name();
    Err(match area {
        Named::Settable(_) => ui::wrong_use(format!(
            "heimr reset deletes a key of a preference domain, and {name} is an area of heimr; `heimr unset {name} {}` ends the management and leaves the Mac unchanged",
            quoted_names(&[key])
        )),
        Named::Other(area) => no_settings_here(area),
    })
}

const STRAY: [&str; 2] = ["defaults", "defaults_host"];

fn stray_domains(t: &dyn TableLike, section: &str, name: &str) -> Vec<String> {
    tomlutil::nested_ref(t, &[section])
        .map(|domains| {
            domains
                .iter()
                .map(|(domain, _)| domain)
                .filter(|domain| domain.eq_ignore_ascii_case(name))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn remove_stray(t: &mut dyn TableLike, name: &str, key: &str) -> bool {
    let mut hit = false;
    for section in STRAY {
        for domain in stray_domains(t, section, name) {
            hit |= tomlutil::remove_key(t, &[section, &domain], key);
        }
    }
    for section in STRAY.into_iter().filter_map(tomlutil::reset_section) {
        for domain in stray_domains(t, section, name) {
            hit |= tomlutil::remove_from_array(t, &[section], &domain, key);
        }
    }
    hit
}

pub fn stray_notes(ctx: &Ctx) -> Vec<String> {
    let mut notes = Vec::new();
    for layer in ctx.config.over_base(ctx.every_layer()) {
        let Some(raw) = ctx.config.raw_layer(&layer) else {
            continue;
        };
        let values = [
            ("defaults", &raw.defaults),
            ("defaults_host", &raw.defaults_host),
        ]
        .into_iter()
        .flat_map(|(section, domains)| {
            domains
                .iter()
                .map(move |(domain, keys)| (section, domain, keys.keys().collect::<Vec<_>>()))
        });
        let resets = [
            ("defaults_reset", &raw.defaults_reset),
            ("defaults_host_reset", &raw.defaults_host_reset),
        ]
        .into_iter()
        .flat_map(|(section, domains)| {
            domains
                .iter()
                .map(move |(domain, keys)| (section, domain, keys.iter().collect()))
        });
        for (section, domain, keys) in values.chain(resets) {
            let (Some(area), Some(first)) = (named(domain), keys.first()) else {
                continue;
            };
            let way = if layer == Layer::Base {
                format!("remove the lines from the project {BASE_FILE} comes from")
            } else {
                format!(
                    "`{}` removes {}",
                    named_command(
                        &format!("heimr unset {}", area.name()),
                        &[first],
                        &format!(" --to {}", shell_quote(&layer.label()))
                    ),
                    if keys.len() == 1 { "it" } else { "the first" }
                )
            };
            let names: Vec<&str> = keys.iter().map(|k| k.as_str()).collect();
            notes.push(format!(
                "{}: [{section}] has {} under {domain}, which is the name of an area and not of a preference domain, so it changes nothing in {}; {way}",
                layer.label(),
                names.join(", "),
                area.name()
            ));
        }
    }
    notes
}
