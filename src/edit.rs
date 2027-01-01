use crate::areas::defaults::{read_domain, section};
use crate::areas::dock::parse_tiles;
use crate::areas::files::sha256;
use crate::areas::AreaKind;
use crate::base::BASE_FILE;
use crate::by_area;
use crate::copies::Copy;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::file_delete::{self, Delete, Deleted};
use crate::folder_remove;
use crate::model::{DockSide, EntryId, Status, Val};
use crate::nested::{self, Shape};
use crate::new_app::{self, AppSection};
use crate::only_copy;
use crate::plistutil;
use crate::reset_look;
use crate::secrets::question::{while_text_is, Text};
use crate::secrets::{self, seen::Seen};
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use crate::unicode::{composed, same};
use anyhow::{anyhow, bail, Result};
use plist::Value;
use std::collections::BTreeSet;
use toml_edit::{Array, Item, TableLike};

pub fn parse_value(text: &str, ty: Option<&str>, like: Option<&Value>) -> Result<Value> {
    let given = ty.is_some();
    let ty: Option<String> = ty
        .map(str::to_string)
        .or_else(|| like.map(|v| plistutil::type_name(v).to_string()));
    Ok(match ty.as_deref() {
        Some("bool") => match text.to_lowercase().as_str() {
            "true" | "yes" | "1" | "on" => Value::Boolean(true),
            "false" | "no" | "0" | "off" => Value::Boolean(false),
            _ => return Err(ui::wrong_use(format!("{text:?} is not a boolean"))),
        },
        Some("int") => Value::Integer(
            text.parse::<i64>()
                .map_err(|_| ui::wrong_use(format!("{text:?} is not an integer")))?
                .into(),
        ),
        Some("float") => Value::Real(
            text.parse::<f64>()
                .map_err(|_| ui::wrong_use(format!("{text:?} is not a number")))?,
        ),
        Some("string") => Value::String(text.into()),
        Some("data") => Value::Data(data_argument(text)?),
        Some("date") => crate::values::date_from_text(text)
            .map(Value::Date)
            .map_err(|why| {
                ui::wrong_use(format!(
                    "{} is not a date for a preference; {why}",
                    cut(text)
                ))
            })?,
        Some(other) if Shape::named(other).is_some() => json_argument(text, other, given)?,
        Some(other) if given => {
            return Err(crate::ui::wrong_use(format!(
                "--type takes bool, int, float, string, date, data, list or dict, and {other:?} is none of them"
            )))
        }
        Some(other) => bail!(
            "the key holds a value of the type {other} on this Mac, which heimr set cannot write"
        ),
        None => guessed(text)?,
    })
}

fn json_argument(text: &str, ty: &str, given: bool) -> Result<Value> {
    let shape = Shape::named(ty).unwrap_or(Shape::List);
    let value = nested::from_json(text, shape).map_err(|why| {
        let shown = cut(text);
        crate::ui::wrong_use(if given {
            format!("--type {ty} takes {}; {shown} is not one: {why}", shape.example())
        } else {
            let holds = if ty == "array" { "an array" } else { "a dictionary" };
            format!(
                "the key holds {holds} on this Mac, so heimr set needs {}; {shown} is not one: {why}",
                shape.example()
            )
        })
    })?;
    if let Some(text) = nested::date_kept_as_text(&value) {
        ui::note(&format!(
            "{text} is kept as text; {{\"{}\": \"{text}\"}} in its place stores it as a date",
            nested::DATE_KEY
        ));
    }
    Ok(value)
}

fn data_argument(text: &str) -> Result<Vec<u8>> {
    let shown = cut(text);
    if nested::looks_like_hex(text) {
        return Err(ui::wrong_use(format!(
            "{shown} looks like hexadecimal digits; binary data is written as Base64"
        )));
    }
    crate::values::data_from_text(text).map_err(|why| {
        ui::wrong_use(format!(
            "{shown} is {why}; binary data is written as Base64"
        ))
    })
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((at, _)) => format!("{:?}", format!("{}…", &text[..at])),
        None => format!("{text:?}"),
    }
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

fn comma_number(text: &str, digits: &str) -> Option<String> {
    let parts: Vec<&str> = digits.split(',').collect();
    if parts.len() < 2 || !parts.iter().all(|p| all_digits(p)) {
        return None;
    }
    let grouped = parts[0].len() <= 3 && parts[1..].iter().all(|p| p.len() == 3);
    if parts.len() > 2 && !grouped {
        return None;
    }
    let sign = &text[..text.len() - digits.len()];
    let whole = format!("{sign}{}", parts.concat());
    let keep = "or pass --type string to keep it as text";
    Some(match parts.as_slice() {
        [int, fraction] if fraction.len() == 3 => format!(
            "{text} has a comma; write {sign}{int}.{fraction} for a decimal number or {whole} for a whole number, {keep}"
        ),
        [int, fraction] => format!(
            "{text} has a decimal comma; write {sign}{int}.{fraction} for the number, {keep}"
        ),
        _ => format!("{text} has commas; write {whole} for the number, {keep}"),
    })
}

fn guessed(text: &str) -> Result<Value> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let value = if text.starts_with('+') {
        Value::String(text.into())
    } else if text == "true" || text == "false" {
        Value::Boolean(text == "true")
    } else if let Ok(i) = text.parse::<i64>() {
        Value::Integer(i.into())
    } else if all_digits(digits) {
        return Err(ui::wrong_use(format!(
            "{text} is out of range for an integer; pass --type string to store it as text"
        )));
    } else if let Some(why) = comma_number(text, digits) {
        return Err(crate::ui::wrong_use(why));
    } else if let Some(r) = text.parse::<f64>().ok().filter(|_| text.contains('.')) {
        Value::Real(r)
    } else {
        Value::String(text.into())
    };
    Ok(keep_number_text(value, text))
}

fn keep_number_text(value: Value, text: &str) -> Value {
    let digits = text.strip_prefix('-').unwrap_or(text);
    match &value {
        Value::String(_) if crate::values::date_from_text(text).is_ok() => {
            ui::note(&format!(
                "{text} is kept as text; --type date stores it as a date"
            ));
            value
        }
        Value::Integer(_) if digits.len() > 1 && digits.starts_with('0') => {
            ui::note(&format!(
                "{text} would lose its leading zeros as a number, so heimr keeps it as the text {text:?}; --type int stores the number"
            ));
            Value::String(text.into())
        }
        Value::Real(_)
            if digits
                .split('.')
                .next()
                .is_some_and(|w| w.len() > 1 && w.starts_with('0')) =>
        {
            ui::note(&format!(
                "{text} would lose its leading zeros as a number, so heimr keeps it as the text {text:?}; --type float stores the number"
            ));
            Value::String(text.into())
        }
        Value::Real(r) => {
            let fraction = text.split_once('.').map(|(_, f)| f).unwrap_or("");
            if fraction.len() > 1 && fraction.ends_with('0') {
                ui::note(&format!(
                    "{text} is stored as the number {r}; --type string keeps it as the text {text:?}"
                ));
            }
            value
        }
        _ => value,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Setting<'a> {
    pub domain: &'a str,
    pub key: &'a str,
    pub value: &'a str,
    pub ty: Option<&'a str>,
    pub host: bool,
    pub app: Option<&'a str>,
    pub app_domain: Option<&'a str>,
    pub sha256: Option<&'a str>,
}

impl<'a> Setting<'a> {
    fn id(&self) -> EntryId {
        let Setting {
            domain,
            key,
            host,
            app,
            ..
        } = *self;
        let what = Unsetting {
            domain,
            key,
            host,
            app,
        };
        what.id()
    }

    fn area(&self) -> AreaKind {
        if self.app.is_some() {
            AreaKind::Apps
        } else {
            AreaKind::Defaults
        }
    }

    pub fn new(domain: &'a str, key: &'a str, value: &'a str) -> Self {
        Setting {
            domain,
            key,
            value,
            ty: None,
            host: false,
            app: None,
            app_domain: None,
            sha256: None,
        }
    }

    pub fn ty(self, ty: Option<&'a str>) -> Self {
        Setting { ty, ..self }
    }

    pub fn host(self, host: bool) -> Self {
        Setting { host, ..self }
    }

    pub fn app(self, app: Option<&'a str>) -> Self {
        Setting { app, ..self }
    }

    pub fn app_domain(self, app_domain: Option<&'a str>) -> Self {
        Setting { app_domain, ..self }
    }

    pub fn sha256(self, sha256: Option<&'a str>) -> Self {
        Setting { sha256, ..self }
    }
}

fn managed_in(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    setting: &Setting,
) -> Result<Option<&'static str>> {
    if in_config(ctx, doc, setting)?.is_none() {
        return Ok(None);
    }
    let from_base = ctx.config.from_base(&ctx.machine, &setting.id());
    Ok(Some(if from_base { BASE_FILE } else { CONFIG_FILE }))
}

pub fn set(ctx: &Ctx, state: &mut State, setting: Setting, to: Option<&str>) -> Result<i32> {
    if setting.app.is_none() && setting.app_domain.is_some() {
        return Err(ui::wrong_use(
            "--domain specifies where the app after --app keeps its settings; without --app the domain is the first argument",
        ));
    }
    if setting.app.is_none() && by_area::named(setting.domain).is_some() {
        return by_area::set(ctx, state, &setting, to);
    }
    if setting.sha256.is_some() {
        return Err(ui::wrong_use(by_area::SUM_FOR));
    }
    let Some(typed) = setting.app else {
        return set_key(ctx, state, setting, None, to);
    };
    let section = app_section(ctx, typed, setting.app_domain)?;
    let same = setting.domain == typed || setting.domain.is_empty();
    let named = Setting {
        domain: if same { "-" } else { setting.domain },
        app: Some(&section.name),
        ..setting
    };
    set_key(ctx, state, named, Some(&section), to)
}

fn app_section(ctx: &Ctx, app: &str, domain: Option<&str>) -> Result<AppSection> {
    let Some(known) = app_domain(ctx, app) else {
        return new_app::look_up(ctx, app, domain);
    };
    if domain.is_some_and(|d| d != known) {
        return Err(ui::wrong_use(format!(
            "[apps.{app}] in the repository names the domain {known}; change it there, or leave out --domain"
        )));
    }
    let layers = ctx.config.all_layers();
    let mut held = layers.iter().filter_map(|(_, layer)| layer.apps.get(app));
    Ok(AppSection {
        name: app.to_string(),
        domain: known,
        process: held.find_map(|a| a.process.clone()),
        from: None,
    })
}

fn to_store(ctx: &Ctx, key: &str, value: &Value) -> Result<toml_edit::Value> {
    let stored = plistutil::plist_to_toml_edit(&ctx.contract_value(key, value.clone()))
        .ok_or_else(|| anyhow!("the value {}", plistutil::unstorable(value)))?;
    secrets::warn_before_writing(ctx, value);
    Ok(stored)
}

fn set_key(
    ctx: &Ctx,
    state: &mut State,
    setting: Setting,
    app: Option<&AppSection>,
    to: Option<&str>,
) -> Result<i32> {
    let read_dom = setting_domain(&setting, app)?;
    let explicit: Option<Layer> = to.map(|l| ctx.layer_from(l)).transpose()?;
    if !setting.host {
        refuse_a_whole_domain(ctx, &read_dom, explicit.as_ref())?;
    }
    let readable = crate::areas::defaults::try_read_domain(ctx.sys, &read_dom, setting.host);
    let there = readable.is_some();
    let dict = readable.clone().unwrap_or_default();
    let like = dict.get(setting.key);
    let mut doc = ctx.load_doc()?;
    let for_here = explicit.as_ref().is_none_or(|l| ctx.rank(l).is_some());
    let in_repo = repo_scalar(ctx, &doc, &setting)?.filter(|_| for_here);
    let managed = managed_in(ctx, &doc, &setting)?;
    let held = like.filter(|_| for_here).or(in_repo.as_ref());
    if held.is_none() && setting.ty.is_none() {
        refuse_a_list(ctx, &doc, &setting, explicit.as_ref())?;
    }
    let value = parse_value(setting.value, setting.ty, held)
        .map_err(|e| with_a_way_out(e, &setting, &read_dom, held, managed))?;
    let tv = to_store(ctx, setting.key, &value)?;
    let placed = match app {
        Some(a) => place_app_value(ctx, &mut doc, explicit.as_ref(), (a, setting.key), tv)?,
        None => place_default(ctx, &mut doc, explicit.as_ref(), &setting, tv)?,
    };
    let raised = secrets::commands::raise_for_values(&mut doc, std::iter::once(&value))?;
    ctx.save_doc(&doc)?;
    raised.iter().for_each(|note| ui::note(note));
    if let Some(app) = app.filter(|_| placed.section) {
        new_app::tell(ctx, &placed.layer, app);
    }
    if for_here && (app.is_none() || placed.section) {
        set_notes(
            ctx,
            (&read_dom, setting.host),
            setting.key,
            readable.as_ref(),
        );
    }
    if ctx.rank(&placed.layer).is_some() && there && placed.hidden.is_empty() {
        state.set(&placed.key, canon_here(ctx, setting.key, like));
        state.save(ctx.sys)?;
    }
    let (after, apply) = what_the_mac_has(ctx, &placed, there, like, (setting.key, &value));
    ui::note(&after);
    if apply {
        apply_hint(ctx, setting.area(), "heimr apply", "writes it to this Mac");
    }
    ui::done(
        Mark::Ok,
        &format!(
            "Set {} {} = {} ({}) in {}.",
            read_dom,
            setting.key,
            secrets::veil::short(ctx, &value),
            plistutil::type_name(&value),
            placed.layer.label(),
        ),
    );
    Ok(0)
}

fn canon_here(ctx: &Ctx, key: &str, value: Option<&Value>) -> String {
    let here = value.map(|v| Val::Plist(ctx.expand_value(key, v.clone())));
    here.unwrap_or(Val::Absent).canon()
}

pub(crate) fn whole_file<'c>(
    ctx: &'c Ctx,
    domain: &str,
    to: Option<&Layer>,
) -> Option<(&'c str, &'c str)> {
    let layers = match to.filter(|l| ctx.rank(l).is_none()) {
        Some(Layer::Machine(m)) => ctx.config.chain_for(m),
        Some(l) => vec![Layer::Shared, l.clone()],
        None => ctx.chain(),
    };
    layers
        .iter()
        .rev()
        .filter_map(|l| ctx.config.raw_layer(l))
        .flat_map(|l| &l.defaults_whole)
        .find(|(d, _)| crate::commands::same_domain(d, domain))
        .map(|(d, file)| (d.as_str(), file.as_str()))
}

fn refuse_a_whole_domain(ctx: &Ctx, domain: &str, to: Option<&Layer>) -> Result<()> {
    let Some((name, file)) = whole_file(ctx, domain, to) else {
        return Ok(());
    };
    Err(crate::ui::wrong_use(format!(
        "{name} is kept as a whole in {file}, and a single key beside it would be undone with every apply; change the setting on a Mac and run `heimr capture defaults {}`",
        crate::output::shell_quote(name)
    )))
}

fn named_kind(item: &Item, key: &str) -> Option<anyhow::Error> {
    let kind = if crate::values::holds_data(item) {
        "data"
    } else if item.is_datetime() {
        "date"
    } else {
        return None;
    };
    Some(anyhow!(
        "{CONFIG_FILE} holds a {kind} value for {key}; pass --type {kind} for a new one, or another type to replace it"
    ))
}

fn refuse_a_list(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    setting: &Setting,
    explicit: Option<&Layer>,
) -> Result<()> {
    let Setting {
        domain, key, host, ..
    } = *setting;
    let path = match setting.app {
        Some(a) => vec!["apps", a, "values"],
        None => vec![section(host), domain],
    };
    let single = match explicit {
        Some(l) => tomlutil::layer_table_ref(doc, l)
            .and_then(|t| tomlutil::nested_ref(t, &path))
            .and_then(|t| t.get(key))
            .map(|i| named_kind(i, key).map_or(Ok(i), Err))
            .transpose()?
            .is_none_or(|i| !(i.is_array() || i.is_table_like() || i.is_array_of_tables())),
        None => {
            let found = in_config(ctx, doc, setting)?;
            !matches!(found, Some(Value::Array(_) | Value::Dictionary(_)))
        }
    };
    if single {
        return Ok(());
    }
    if explicit.is_none() && ctx.config.from_base(&ctx.machine, &setting.id()) {
        let path: Vec<String> = path
            .iter()
            .map(|p| toml_edit::Key::new(*p).to_string())
            .collect();
        return Err(ui::wrong_use(format!(
            "{BASE_FILE} holds a list or a table for {key}, and heimr set replaces it only as a whole; pass --type list or --type dict and the new value as JSON, which is written under [{}] in {CONFIG_FILE}, or another --type for a single value there",
            path.join(".")
        )));
    }
    Err(ui::wrong_use(format!("{CONFIG_FILE} holds a list or a table for {key}, and heimr set replaces it only as a whole; pass --type list or --type dict and the new value as JSON, or another --type for a single value")))
}

fn with_a_way_out(
    e: anyhow::Error,
    setting: &Setting,
    domain: &str,
    held: Option<&Value>,
    managed: Option<&str>,
) -> anyhow::Error {
    let empty = match held.filter(|_| setting.ty.is_none()) {
        Some(Value::Array(_)) => "[]",
        Some(Value::Dictionary(_)) => "{}",
        _ => return e,
    };
    let area = setting.area().name();
    let section = match setting.app {
        Some(app) => format!("apps.{}.values", toml_edit::Key::new(app)),
        None if setting.host => format!("defaults_host.\"{domain}\""),
        None => format!("defaults.\"{domain}\""),
    };
    let key = toml_edit::Key::new(setting.key);
    let holder = setting.app.unwrap_or(domain);
    let entry = crate::output::quoted_names(&[format!("{holder}/{}", setting.key)]);
    let capture = format!("heimr capture {area} {entry}");
    if managed == Some(BASE_FILE) {
        return ui::wrong_use(format!("{e}; {BASE_FILE} has `{key}`, so write one under [{section}] in {CONFIG_FILE}, or take the Mac's value with `{capture}`"));
    }
    if managed.is_some() {
        return ui::wrong_use(format!("{e}; {CONFIG_FILE} already has `{key}`, so change it there, or take the Mac's value with `{capture}`"));
    }
    ui::wrong_use(format!("{e}; add the line `{key} = {empty}` under [{section}] in {CONFIG_FILE}, then `{capture}` fills in the Mac's value"))
}

pub fn unknown_domain_note(ctx: &Ctx, domain: &str) -> String {
    let known = ctx
        .sys
        .run_timeout("defaults", &["domains"], 60)
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str())
        .unwrap_or_default();
    let near = known
        .split(',')
        .map(str::trim)
        .find(|d| {
            d.eq_ignore_ascii_case(domain)
                || d.rsplit('.')
                    .next()
                    .is_some_and(|last| last.eq_ignore_ascii_case(domain))
        })
        .map(|d| format!("; this Mac has {d}"))
        .unwrap_or_default();
    format!(
        "this Mac stores nothing under the domain {domain}{near}. Domains are names such as com.apple.dock, and an app writes its own only once it has run"
    )
}

fn set_notes(
    ctx: &Ctx,
    (domain, host): (&str, bool),
    key: &str,
    readable: Option<&plist::Dictionary>,
) {
    if readable.is_some_and(|d| d.is_empty()) {
        ui::note(&if host {
            format!("this Mac has no settings of its own for {domain} under --host yet")
        } else {
            unknown_domain_note(ctx, domain)
        });
    }
    let global = matches!(domain, "NSGlobalDomain" | ".GlobalPreferences" | "-g");
    let friendly = crate::areas::appearance::KEYS
        .iter()
        .find(|(_, k)| global && *k == key);
    if let Some((friendly, _)) = friendly {
        ui::note(&format!(
            "{key} is the key behind [appearance] {friendly}; set it in one of the two places, or they can disagree"
        ));
    }
}

fn app_domain(ctx: &Ctx, app: &str) -> Option<String> {
    let here = ctx.desired.apps.get(app).map(|x| x.domain.clone());
    here.or_else(|| {
        ctx.config
            .all_layers()
            .into_iter()
            .filter_map(|(_, l)| l.apps.get(app).map(|a| a.domain.clone()))
            .find(|d| !d.is_empty())
    })
}

fn refuse_no_domain(domain: &str) -> Result<()> {
    if crate::areas::defaults::valid_domain(domain) {
        return Ok(());
    }
    Err(ui::wrong_use(format!(
        "{domain:?} is not a preference domain (no paths, no leading -, ~ or .)"
    )))
}

fn setting_domain(setting: &Setting, app: Option<&AppSection>) -> Result<String> {
    let domain = setting.domain;
    let read_dom = match app {
        Some(AppSection {
            name, domain: d, ..
        }) => {
            if !(domain == "-" || domain == name || domain == d) {
                return Err(crate::ui::wrong_use(format!(
                    "with --app {name}, the first argument is the app's name or its domain {d}, and {domain:?} is neither"
                )));
            }
            d.clone()
        }
        None => domain.to_string(),
    };
    refuse_no_domain(&read_dom)?;
    Ok(read_dom)
}

fn repo_scalar(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    setting: &Setting,
) -> Result<Option<Value>> {
    let found = in_config(ctx, doc, setting)?;
    Ok(found.filter(|v| !matches!(v, Value::Array(_) | Value::Dictionary(_))))
}

fn in_config(ctx: &Ctx, doc: &toml_edit::DocumentMut, setting: &Setting) -> Result<Option<Value>> {
    let Setting {
        domain, key, host, ..
    } = *setting;
    match setting.app {
        Some(a) => resolved_app(ctx, doc, a, key),
        None => resolved(ctx, doc, domain, key, host),
    }
}

struct Placed {
    layer: Layer,
    key: String,
    hidden: Vec<String>,
    section: bool,
}

fn place_app_value(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    explicit: Option<&Layer>,
    (app, key): (&AppSection, &str),
    tv: toml_edit::Value,
) -> Result<Placed> {
    let a = app.name.as_str();
    let layer = crate::areas::apps::target(ctx, doc, explicit, a, key);
    let section = new_app::put_section(ctx, doc, &layer, app)?;
    let lt =
        tomlutil::layer_table_mut(doc, &layer, true).ok_or_else(|| anyhow!("cannot open layer"))?;
    let vt = tomlutil::nested_mut(lt, &["apps", a, "values"], true)
        .ok_or_else(|| anyhow!("[apps.{a}.values] is not a table"))?;
    let set = tv.to_string();
    nested::settle(vt, key, tv);
    tomlutil::remove_reset(doc, &layer, &app.domain, key);
    refuse_value_and_reset(ctx, doc, (&app.domain, key), false)?;
    let entry_key = EntryId::AppValue {
        app: a.to_string(),
        key: key.to_string(),
    }
    .key();
    let mut hidden = Vec::new();
    if ctx.rank(&layer).is_some() && !reaches_app(ctx, doc, &layer, a, key)? {
        hidden = or_above(
            ctx.above(&layer)
                .into_iter()
                .filter(|l| {
                    tomlutil::layer_table_ref(doc, l)
                        .and_then(|t| tomlutil::nested_ref(t, &["apps", a, "values"]))
                        .is_some_and(|vt| vt.contains_key(key))
                })
                .map(|l| l.label())
                .collect(),
        );
        if !hidden.is_empty() {
            hidden_note(ctx, &hidden, "value", resolved_app(ctx, doc, a, key)?, &set);
        }
    }
    Ok(Placed {
        layer,
        key: entry_key,
        hidden,
        section,
    })
}

fn place_default(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    explicit: Option<&Layer>,
    setting: &Setting,
    tv: toml_edit::Value,
) -> Result<Placed> {
    let Setting {
        domain, key, host, ..
    } = *setting;
    let sec = section(host);
    let layer = crate::areas::place(ctx, doc, explicit, &|t| {
        tomlutil::sets_default(t, sec, domain, key)
    });
    let at = tomlutil::DefaultsKey {
        section: sec,
        domain,
        key,
    };
    let set = tv.to_string();
    nested::settle_default(doc, &layer, at, tv)?;
    tomlutil::remove_reset_of(doc, &layer, at);
    let entry_key = EntryId::Default {
        host,
        domain: domain.to_string(),
        key: key.to_string(),
    }
    .key();
    let mut hidden = Vec::new();
    if ctx.rank(&layer).is_some() {
        if !reaches(ctx, doc, &layer, at)? {
            hidden = or_above(defined_above(ctx, doc, &layer, at, false));
        }
        if !hidden.is_empty() {
            hidden_note(
                ctx,
                &hidden,
                "key",
                resolved(ctx, doc, domain, key, host)?,
                &set,
            );
        }
    }
    Ok(Placed {
        layer,
        key: entry_key,
        hidden,
        section: false,
    })
}

fn hidden_note(ctx: &Ctx, hidden: &[String], what: &str, now: Option<Value>, set: &str) {
    ui::note(&format!(
        "{} {} this {what} for this Mac, so it {}",
        hidden.join(", "),
        if hidden.len() == 1 {
            "decides"
        } else {
            "decide"
        },
        now.as_ref()
            .map(|v| {
                let login = crate::agent::login_suffix(&plistutil::canon(v), set);
                format!("keeps {}{login}", secrets::veil::short(ctx, v))
            })
            .unwrap_or_else(|| "remains absent".to_string())
    ));
}

fn what_the_mac_has(
    ctx: &Ctx,
    placed: &Placed,
    readable: bool,
    like: Option<&Value>,
    (key, value): (&str, &Value),
) -> (String, bool) {
    if ctx.rank(&placed.layer).is_none() {
        return (
            format!(
                "this Mac does not use {}; the Macs that use it apply the value",
                placed.layer.label()
            ),
            false,
        );
    }
    if !placed.hidden.is_empty() {
        return (
            format!("this Mac keeps the value from {}", placed.hidden.join(", ")),
            false,
        );
    }
    if !readable {
        return (
            "the domain could not be read on this Mac; status shows it as unreadable until it can be"
                .to_string(),
            false,
        );
    }
    match like {
        Some(v) => {
            let full = |v: &Value| plistutil::canon(&ctx.expand_value(key, v.clone()));
            let (mac, new) = (full(v), full(value));
            if mac == new {
                return ("the Mac already has it".to_string(), false);
            }
            let login = crate::agent::login_suffix(&mac, &new);
            (
                format!("the Mac has {}{login}", secrets::veil::short(ctx, v)),
                true,
            )
        }
        None => ("the Mac does not have the key yet".to_string(), true),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Unsetting<'a> {
    pub domain: &'a str,
    pub key: &'a str,
    pub host: bool,
    pub app: Option<&'a str>,
}

impl Unsetting<'_> {
    fn id(&self) -> EntryId {
        match self.app {
            Some(a) => EntryId::AppValue {
                app: a.to_string(),
                key: self.key.to_string(),
            },
            None => EntryId::Default {
                host: self.host,
                domain: self.domain.to_string(),
                key: self.key.to_string(),
            },
        }
    }

    fn remove_in(&self, doc: &mut toml_edit::DocumentMut, layer: &Layer) -> bool {
        match self.app {
            Some(a) => tomlutil::layer_table_mut(doc, layer, false)
                .and_then(|lt| tomlutil::nested_mut(lt, &["apps", a, "values"], false))
                .map(|vt| vt.remove(self.key).is_some())
                .unwrap_or(false),
            None => {
                let at = tomlutil::DefaultsKey {
                    section: section(self.host),
                    domain: self.domain,
                    key: self.key,
                };
                let value = tomlutil::remove_default(doc, layer, at.section, at.domain, at.key);
                tomlutil::remove_reset_of(doc, layer, at) || value
            }
        }
    }

    fn held_in(&self, ctx: &Ctx, doc: &toml_edit::DocumentMut, layer: &Layer) -> bool {
        ctx.table(doc, layer).is_some_and(|t| self.held_by(t))
    }

    fn held_by(&self, t: &dyn TableLike) -> bool {
        match self.app {
            Some(a) => tomlutil::nested_ref(t, &["apps", a, "values"])
                .is_some_and(|vt| vt.contains_key(self.key)),
            None => tomlutil::sets_default(t, section(self.host), self.domain, self.key),
        }
    }

    fn left_note(&self, ctx: &Ctx, doc: &toml_edit::DocumentMut) -> Result<Option<String>> {
        let now = match self.app {
            Some(a) => resolved_app(ctx, doc, a, self.key)?,
            None => resolved(ctx, doc, self.domain, self.key, self.host)?,
        };
        let reset = self.app.is_none()
            && desired_here(ctx, doc)?
                .resets(self.host)
                .get(self.domain)
                .is_some_and(|keys| keys.iter().any(|k| k == self.key));
        if now.is_none() && !reset {
            return Ok(None);
        }
        let holds = |l: &&Layer| {
            ctx.table(doc, l).is_some_and(|t| match self.app {
                Some(a) => tomlutil::nested_ref(t, &["apps", a, "values"])
                    .is_some_and(|v| v.contains_key(self.key)),
                None if now.is_none() => tomlutil::reset_section(section(self.host))
                    .is_some_and(|resets| tomlutil::array_has(t, &[resets], self.domain, self.key)),
                None => tomlutil::nested_ref(t, &[section(self.host), self.domain])
                    .is_some_and(|v| v.contains_key(self.key)),
            })
        };
        let chain = ctx.chain();
        let layers: Vec<String> = chain.iter().filter(holds).map(Layer::label).collect();
        let one = layers.len() == 1;
        let (verb, result) = match &now {
            Some(v) => (
                if one { "sets" } else { "set" },
                gets(ctx, &secrets::veil::short(ctx, v)),
            ),
            None => (if one { "resets" } else { "reset" }, gets_nothing(ctx)),
        };
        Ok(Some(format!(
            "{} still {verb} it, so {result}",
            layers.join(", ")
        )))
    }

    fn checked(&self, ctx: &Ctx) -> Result<()> {
        let Unsetting { domain, app, .. } = *self;
        let Some(a) = app else {
            return Ok(());
        };
        let d = app_domain(ctx, a).unwrap_or_default();
        if domain.is_empty() || domain == "-" || domain == a || (!d.is_empty() && domain == d) {
            return Ok(());
        }
        Err(crate::ui::wrong_use(format!(
            "with --app {a}, the first argument is the app's name or its domain, and {domain:?} is neither"
        )))
    }

    fn domain_here(&self, ctx: &Ctx) -> String {
        match self.app {
            Some(a) => app_domain(ctx, a).unwrap_or_default(),
            None => self.domain.to_string(),
        }
    }

    fn taken_over(
        &self,
        ctx: &Ctx,
        doc: &toml_edit::DocumentMut,
    ) -> Result<Option<(EntryId, String)>> {
        let config = parsed(ctx, doc)?;
        let d = config.desired_for(&ctx.machine)?;
        let domain = self.domain_here(ctx);
        let Some(id) = crate::precedence::writers(&d, &domain, self.key).pop() else {
            return Ok(None);
        };
        let place = section_of(&d, &id);
        let from = if config.from_base(&ctx.machine, &id) {
            format!("{place} in {}", Layer::Base.label())
        } else {
            place
        };
        let absent = Some(crate::areas::ABSENT.to_string());
        let result = if crate::areas::entry_value(&d, &id) == absent {
            gets_nothing(ctx)
        } else {
            let value = single_value(&d, &id).map(|v| secrets::veil::short(ctx, &v));
            gets(
                ctx,
                value.as_deref().unwrap_or("the value that is set there"),
            )
        };
        Ok(Some((id, format!("{from} still decides it, so {result}"))))
    }

    fn named(&self) -> String {
        match self.app {
            Some(a) => format!("{a} {}", self.key),
            None if self.host => format!("{} {} (host)", self.domain, self.key),
            None => format!("{} {}", self.domain, self.key),
        }
    }

    pub(crate) fn command(&self, layer: &Layer) -> String {
        let quoted = crate::output::shell_quote;
        let host = if self.host { " --host" } else { "" };
        let app = self.app.map(|a| format!(" --app {}", quoted(a)));
        let app = app.unwrap_or_default();
        let options = format!("{host}{app} --to {}", quoted(&layer.label()));
        crate::output::named_command("heimr unset", &[self.domain, self.key], &options)
    }
}

fn gets(ctx: &Ctx, value: &str) -> String {
    if ctx.only_controls() {
        format!("the Macs that use it get {value}")
    } else {
        format!("this Mac gets {value}")
    }
}

fn gets_nothing(ctx: &Ctx) -> String {
    let place = if ctx.only_controls() {
        "the Macs that use it"
    } else {
        "this Mac"
    };
    format!("the key must be absent on {place}")
}

fn why_base_keeps(ctx: &Ctx, what: &Unsetting) -> String {
    let base = Layer::Base.label();
    let id = what.id();
    let here = &ctx.desired;
    if crate::areas::entry_value(here, &id).is_none() {
        let domain = what.domain_here(ctx);
        let deciding = crate::precedence::writers(here, &domain, what.key);
        let by = deciding.first().map(|id| section_of(here, id));
        return format!(
            "{base} sets it, but {} not receive that value, because {} decides over it; nothing was changed",
            if ctx.only_controls() {
                "the Macs that use it do"
            } else {
                "this Mac does"
            },
            by.unwrap_or_else(|| "another part of heimr.toml".to_string())
        );
    }
    let domain = what.domain_here(ctx);
    let words = [domain.as_str(), what.key];
    let host = if what.host { " --host" } else { "" };
    let reset = format!(
        ", `{}` lets this repository delete the key",
        crate::output::named_command("heimr reset", &words, host)
    );
    format!(
        "it comes from {base}; {BASE_FILE} is a copy of another repository, so nothing was changed, and the next copy brings it again. `heimr set` gives it another value here{reset}, and to drop it for every project, remove it from the base"
    )
}

fn single_value(d: &crate::config::Desired, id: &EntryId) -> Option<Value> {
    let found = match id {
        EntryId::Default { host, domain, key } => {
            d.defaults.get(&(domain.clone(), *host))?.get(key)?
        }
        EntryId::AppValue { app, key } => d.apps.get(app)?.values.get(key)?,
        _ => return None,
    };
    plistutil::toml_to_plist(found)
}

fn section_of(d: &crate::config::Desired, id: &EntryId) -> String {
    match id {
        EntryId::AppValue { app, .. } => format!("[apps.{}.values]", toml_edit::Key::new(app)),
        EntryId::Default { host, .. } => {
            let absent = crate::areas::entry_value(d, id);
            let reset = absent.as_deref() == Some(crate::areas::ABSENT);
            let resets = tomlutil::reset_section(section(*host)).filter(|_| reset);
            format!("[{}]", resets.unwrap_or(section(*host)))
        }
        _ => format!("[{}]", id.area()),
    }
}

fn not_set(ctx: &Ctx, doc: &toml_edit::DocumentMut, what: &Unsetting, tried: &[Layer]) -> i32 {
    let elsewhere: Vec<Layer> = ctx
        .every_layer()
        .into_iter()
        .filter(|l| !tried.contains(l) && what.held_in(ctx, doc, l))
        .collect();
    let place = match tried {
        [one] => one.label(),
        _ => "the layers of this Mac".to_string(),
    };
    let set_here = elsewhere.iter().any(|l| ctx.rank(l).is_some());
    let why = if what.held_in(ctx, doc, &Layer::Base) && !set_here {
        why_base_keeps(ctx, what)
    } else if elsewhere.is_empty() {
        "nothing was changed".to_string()
    } else {
        format!(
            "nothing was changed; it is set in {}",
            elsewhere
                .iter()
                .map(Layer::label)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    ui::failure(&ui::Failure {
        what: format!("{} is not in {place}", what.named()),
        why: vec![why],
        commands: elsewhere.iter().map(|l| what.command(l)).collect(),
    });
    4
}

pub fn unset(ctx: &Ctx, state: &mut State, what: Unsetting) -> Result<i32> {
    unset_in(ctx, state, what, None)
}

pub fn unset_in(ctx: &Ctx, state: &mut State, what: Unsetting, to: Option<&str>) -> Result<i32> {
    if what.app.is_none() && by_area::named(what.domain).is_some() {
        return by_area::unset(ctx, state, &what, to);
    }
    if what.key.is_empty() {
        return Err(ui::wrong_use(
            "name the key as well, as in `heimr unset com.apple.dock tilesize`",
        ));
    }
    unset_key(ctx, state, what, to)
}

fn unset_key(ctx: &Ctx, state: &mut State, what: Unsetting, to: Option<&str>) -> Result<i32> {
    what.checked(ctx)?;
    let mut doc = ctx.load_doc()?;
    let tried: Vec<Layer> = match to {
        Some(l) => vec![ctx.existing_layer(l)?],
        None => ctx.own_chain().into_iter().rev().collect(),
    };
    let decider = crate::layers::deciding(&ctx.chain(), &|l| what.held_in(ctx, &doc, l));
    let removed: Vec<String> = tried
        .iter()
        .filter(|layer| what.remove_in(&mut doc, layer))
        .map(Layer::label)
        .collect();
    if removed.is_empty() {
        return Ok(not_set(ctx, &doc, &what, &tried));
    }
    let left = what.left_note(ctx, &doc)?;
    let over = match &left {
        None if !what.host => what.taken_over(ctx, &doc)?,
        _ => None,
    };
    let decided = decider.is_some_and(|l| removed.contains(&l.label()));
    if decided && left.is_some() {
        crate::commands::settle_capture(ctx, state, &what.id());
    }
    ctx.save_doc(&doc)?;
    if decided && left.is_none() {
        hand_over(ctx, state, &what.id(), over.as_ref().map(|(id, _)| id));
    }
    let used = ctx.chain().iter().any(|l| removed.contains(&l.label()));
    let (now, left) = match over {
        Some((id, note)) => (id, Some(note)),
        None => (what.id(), left),
    };
    let next = match &left {
        Some(_) if used => crate::commands::settle_entry(ctx, state, &now)?,
        _ => None,
    };
    state.save(ctx.sys)?;
    if to.is_none() && removed.len() > 1 {
        ui::note("it was set in several layers and has been removed from all of them; --to <layer> removes it from one");
    }
    match left {
        _ if !used => ui::note("this Mac did not use that layer, so nothing changes here"),
        Some(note) => {
            ui::note(&note);
            hint_after_unset(ctx, &now, next);
        }
        None if ctx.only_controls() => {
            ui::note("the key is no longer managed; the Macs keep their values");
        }
        None => ui::note("the key is no longer managed; the Mac keeps its value"),
    }
    ui::done(
        Mark::Ok,
        &format!("Removed {} from {}.", what.named(), removed.join(", ")),
    );
    Ok(0)
}

fn hand_over(ctx: &Ctx, state: &mut State, from: &EntryId, to: Option<&EntryId>) {
    let before = state.get(&from.key()).map(String::from);
    let wrote = state.taken_back(&from.key()).map(String::from);
    state.forget(&from.key());
    let new = to.filter(|id| crate::areas::entry_value(&ctx.desired, id).is_none());
    match (new, before) {
        (Some(id), Some(value)) => {
            state.set(&id.key(), value);
            if let Some(wrote) = wrote {
                state.take_back(&id.key(), wrote);
            }
        }
        (Some(id), None) => state.forget(&id.key()),
        (None, _) => {}
    }
}

pub(crate) fn hint_after_unset(ctx: &Ctx, id: &EntryId, next: Option<Status>) {
    match next {
        Some(Status::InSync) => {}
        Some(Status::New | Status::Conflict | Status::Capture) => apply_hint(
            ctx,
            id.area(),
            &format!(
                "heimr apply {} {}",
                id.area(),
                crate::output::quoted_names(&[id.to_string()])
            ),
            "writes it to this Mac",
        ),
        _ => apply_hint(
            ctx,
            id.area(),
            "heimr plan",
            "shows what apply would change on this Mac",
        ),
    }
}

pub fn reset(
    ctx: &Ctx,
    state: &mut State,
    domain: &str,
    key: &str,
    to: Option<&str>,
) -> Result<i32> {
    let what = Unsetting {
        domain,
        key,
        host: false,
        app: None,
    };
    reset_key(ctx, state, &what, to)
}

pub fn reset_key(ctx: &Ctx, state: &mut State, what: &Unsetting, to: Option<&str>) -> Result<i32> {
    let Unsetting {
        domain, key, host, ..
    } = *what;
    by_area::refuse_reset(domain, key)?;
    refuse_no_domain(domain)?;
    let mut doc = ctx.load_doc()?;
    let names = if host {
        BTreeSet::new()
    } else {
        apps_of(ctx, domain)
    };
    let mut in_apps = values_of_apps(&names, domain, key);
    let at = tomlutil::DefaultsKey {
        section: section(host),
        domain,
        key,
    };
    let layer = match to {
        Some(l) => ctx.layer_from(l)?,
        None => crate::areas::place(ctx, &doc, None, &|t| {
            let look = reset_look::held_by(t, what);
            look || what.held_by(t) || in_apps.iter().any(|v| v.held_by(t))
        }),
    };
    if !host {
        refuse_a_whole_domain(ctx, domain, Some(&layer))?;
    }
    tomlutil::remove_default(&mut doc, &layer, at.section, domain, key);
    in_apps.retain(|v| v.remove_in(&mut doc, &layer));
    tomlutil::push_reset_of(&mut doc, &layer, at)?;
    if !host {
        refuse_value_and_reset(ctx, &doc, (domain, key), true)?;
    }
    let look = reset_look::before_reset(ctx, &mut doc, &layer, what)?;
    let raised = host && crate::secrets::commands::raise_requires(&mut doc)?;
    let applies_here = ctx.rank(&layer).is_some();
    let kept = if applies_here {
        resolved(ctx, &doc, domain, key, host)?
    } else {
        None
    };
    let above = reset_decided_above(ctx, &doc, &layer, at, kept.as_ref())?;
    ctx.save_doc(&doc)?;
    if raised {
        ui::note(&requires_note());
    }
    left_the_apps(ctx, state, &doc, &layer, &in_apps)?;
    reset_look::tell_gone(ctx, state, &doc, (&layer, look))?;
    tell_reset(ctx, state, at, applies_here, (kept.is_some(), &above))?;
    ui::done(
        Mark::Ok,
        &format!(
            "{} must be absent (factory setting), recorded in {}.",
            what.named(),
            layer.label()
        ),
    );
    Ok(0)
}

pub(crate) fn requires_note() -> String {
    format!(
        "{CONFIG_FILE} now contains requires = \"{}\", because an older heimr does not support [defaults_host_reset]",
        crate::secrets::commands::NEEDS
    )
}

fn tell_reset(
    ctx: &Ctx,
    state: &mut State,
    at: tomlutil::DefaultsKey,
    applies_here: bool,
    (kept, above): (bool, &[String]),
) -> Result<()> {
    let host = at.section == section(true);
    let readable = crate::areas::defaults::try_read_domain(ctx.sys, at.domain, host);
    let mac = readable
        .as_ref()
        .and_then(|d| d.get(at.key))
        .map(|v| Val::Plist(ctx.expand_value(at.key, v.clone())).canon());
    if applies_here && readable.is_some() && above.is_empty() {
        record_reset(ctx, state, at, mac.clone())?;
    }
    if !applies_here {
        ui::note("this Mac does not use that layer; the Macs that use it delete the key");
    } else if kept {
        ui::note("this Mac keeps the value from the layer above");
    } else if let Some(off) = crate::commands::switched_off(ctx, AreaKind::Defaults) {
        ui::note(&off);
    } else if mac.is_some() {
        ui::note("the Mac has a value");
        ui::hint("heimr apply", "deletes it on this Mac");
    }
    Ok(())
}

fn apps_of(ctx: &Ctx, domain: &str) -> BTreeSet<String> {
    ctx.config
        .all_layers()
        .into_iter()
        .flat_map(|(_, l)| l.apps.keys())
        .filter(|name| app_domain(ctx, name).as_deref() == Some(domain))
        .cloned()
        .collect()
}

fn values_of_apps<'a>(
    names: &'a BTreeSet<String>,
    domain: &'a str,
    key: &'a str,
) -> Vec<Unsetting<'a>> {
    names
        .iter()
        .map(|name| Unsetting {
            domain,
            key,
            host: false,
            app: Some(name),
        })
        .collect()
}

fn left_the_apps(
    ctx: &Ctx,
    state: &mut State,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    gone: &[Unsetting],
) -> Result<()> {
    for value in gone {
        let Some(app) = value.app else {
            continue;
        };
        ui::note(&format!(
            "the value under [apps.{app}.values] in {} has been removed, because it would undo the reset",
            layer.label()
        ));
        if resolved_app(ctx, doc, app, value.key)?.is_none() {
            state.forget(&value.id().key());
            state.save(ctx.sys)?;
        }
    }
    Ok(())
}

fn refuse_value_and_reset(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    (domain, key): (&str, &str),
    resetting: bool,
) -> Result<()> {
    let config = parsed(ctx, doc)?;
    let mut machines = config.managed_machines();
    if !machines.contains(&ctx.machine) {
        machines.push(ctx.machine.clone());
    }
    for m in machines {
        let Ok(d) = config.desired_for(&m) else {
            continue;
        };
        let Some(app) = d.app_undoing_reset(domain, key) else {
            continue;
        };
        let other = Unsetting {
            domain,
            key,
            host: false,
            app: resetting.then_some(app.name.as_str()),
        };
        let holds = |t: &dyn TableLike| {
            if resetting {
                other.held_by(t)
            } else {
                tomlutil::array_has(t, &["defaults_reset"], domain, key)
            }
        };
        let commands: Vec<String> = config
            .chain_for(&m)
            .iter()
            .filter(|l| tomlutil::layer_table_ref(doc, l).is_some_and(holds))
            .map(|l| format!("`{}`", other.command(l)))
            .collect();
        if commands.is_empty() {
            continue;
        }
        let has = if resetting {
            format!("a value under [apps.{}.values]", app.name)
        } else {
            "a reset under [defaults_reset]".to_string()
        };
        return Err(crate::ui::wrong_use(format!(
            "nothing was changed: {domain} {key} has {has} for {m} as well, so heimr apply would delete the key and write it again in turn; take that out first with {}",
            commands.join(" and ")
        )));
    }
    Ok(())
}

fn record_reset(
    ctx: &Ctx,
    state: &mut State,
    at: tomlutil::DefaultsKey,
    mac: Option<String>,
) -> Result<()> {
    let id = EntryId::Default {
        host: at.section == section(true),
        domain: at.domain.to_string(),
        key: at.key.to_string(),
    };
    state.set(&id.key(), mac.unwrap_or_else(|| Val::Absent.canon()));
    state.save(ctx.sys)
}

fn reset_decided_above(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    at: tomlutil::DefaultsKey,
    kept: Option<&Value>,
) -> Result<Vec<String>> {
    let tomlutil::DefaultsKey { domain, key, .. } = at;
    let reset_here = desired_here(ctx, doc)?
        .resets(at.section == section(true))
        .get(domain)
        .is_some_and(|keys| keys.iter().any(|k| k == key));
    let applies_here = ctx.rank(layer).is_some();
    let above = if applies_here && !(kept.is_none() && reset_here && reaches(ctx, doc, layer, at)?)
    {
        or_above(defined_above(ctx, doc, layer, at, true))
    } else {
        Vec::new()
    };
    if !above.is_empty() {
        ui::note(&format!(
            "{} {} this key for this Mac, so the reset does not reach it{}",
            above.join(", "),
            if above.len() == 1 {
                "decides"
            } else {
                "decide"
            },
            kept.map(|v| format!(" and it keeps {}", secrets::veil::short(ctx, v)))
                .unwrap_or_default()
        ));
    }
    Ok(above)
}

pub(crate) fn loads_for_every_mac(
    ctx: &Ctx,
    before: &toml_edit::DocumentMut,
    after: &toml_edit::DocumentMut,
) -> Result<()> {
    let old = parsed(ctx, before).ok();
    let new = parsed(ctx, after)?;
    let mut names = new.machine_names();
    let had_section = |c: &crate::config::Config| c.root.machine.contains_key(&ctx.machine);
    if !names.contains(&ctx.machine) && !old.as_ref().is_some_and(had_section) {
        names.push(ctx.machine.clone());
    }
    for m in names {
        let loaded = old.as_ref().is_some_and(|c| c.desired_for(&m).is_ok());
        if let (true, Err(e)) = (loaded, new.desired_for(&m)) {
            bail!("nothing was written: with this change {CONFIG_FILE} no longer loads for {m}: {e:#}");
        }
    }
    Ok(())
}

const PROBE: &str = "heimr-probe-7f3a9c";

fn reaches(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    at: tomlutil::DefaultsKey,
) -> Result<bool> {
    let host = at.section == section(true);
    let tomlutil::DefaultsKey { domain, key, .. } = at;
    let mut trial = doc.clone();
    tomlutil::set_default(&mut trial, layer, at, toml_edit::Value::from(PROBE))?;
    tomlutil::remove_reset_of(&mut trial, layer, at);
    Ok(resolved(ctx, &trial, domain, key, host)? == Some(Value::String(PROBE.into())))
}

fn reaches_app(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    app: &str,
    key: &str,
) -> Result<bool> {
    let mut trial = doc.clone();
    let lt = tomlutil::layer_table_mut(&mut trial, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer"))?;
    let vt = tomlutil::nested_mut(lt, &["apps", app, "values"], true)
        .ok_or_else(|| anyhow!("[apps.{app}.values] is not a table"))?;
    tomlutil::put(vt, key, Item::Value(toml_edit::Value::from(PROBE)));
    Ok(resolved_app(ctx, &trial, app, key)? == Some(Value::String(PROBE.into())))
}

fn or_above(names: Vec<String>) -> Vec<String> {
    if names.is_empty() {
        vec!["a layer above".to_string()]
    } else {
        names
    }
}

fn defined_above(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    at: tomlutil::DefaultsKey,
    cancels_count: bool,
) -> Vec<String> {
    let tomlutil::DefaultsKey {
        section: sec,
        domain,
        key,
    } = at;
    let resets = tomlutil::reset_section(sec).unwrap_or_default();
    let unreset = format!("-{key}");
    ctx.above(layer)
        .into_iter()
        .filter(|l| {
            tomlutil::layer_table_ref(doc, l).is_some_and(|t| {
                tomlutil::nested_ref(t, &[sec, domain]).is_some_and(|d| d.contains_key(key))
                    || tomlutil::array_has(t, &[resets], domain, key)
                    || (cancels_count && tomlutil::array_has(t, &[resets], domain, &unreset))
            })
        })
        .map(|l| l.label())
        .collect()
}

pub fn defining_layer(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    host: bool,
    domain: &str,
    key: &str,
) -> Layer {
    crate::areas::place(ctx, doc, None, &|t| {
        tomlutil::sets_default(t, section(host), domain, key)
    })
}

pub(crate) fn parsed(ctx: &Ctx, doc: &toml_edit::DocumentMut) -> Result<crate::config::Config> {
    let mut shown = doc.clone();
    tomlutil::keep_layer_headers(&mut shown);
    ctx.config.beside(&shown.to_string())
}

pub fn desired_here(ctx: &Ctx, doc: &toml_edit::DocumentMut) -> Result<crate::config::Desired> {
    parsed(ctx, doc)?.desired_for(&ctx.machine)
}

fn resolved(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    domain: &str,
    key: &str,
    host: bool,
) -> Result<Option<Value>> {
    Ok(desired_here(ctx, doc)?
        .defaults
        .get(&(domain.to_string(), host))
        .and_then(|m| m.get(key))
        .and_then(plistutil::toml_to_plist))
}

fn resolved_app(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    app: &str,
    key: &str,
) -> Result<Option<Value>> {
    Ok(desired_here(ctx, doc)?
        .apps
        .get(app)
        .and_then(|a| a.values.get(key))
        .and_then(plistutil::toml_to_plist))
}

fn declares_side(ctx: &Ctx, doc: &toml_edit::DocumentMut, layer: &Layer, side: &str) -> bool {
    ctx.table(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
        .map(|d| d.contains_key(side))
        .unwrap_or(false)
}

fn dock_target(ctx: &Ctx, to: Option<&str>, side: &str) -> Result<Layer> {
    let doc = ctx.load_doc()?;
    let layer = match to {
        Some(l) => ctx.layer_from(l)?,
        None => crate::layers::deciding(&ctx.chain(), &|l| declares_side(ctx, &doc, l, side))
            .map_or(Layer::Shared, crate::areas::writable),
    };
    Ok(layer)
}

fn lists(ctx: &Ctx) -> (Vec<String>, Vec<String>) {
    match &ctx.desired.dock {
        Some(d) => (
            d.left.clone().unwrap_or_default(),
            d.right.clone().unwrap_or_default(),
        ),
        None => (vec![], vec![]),
    }
}

fn is_match(entry: &str, needle: &str) -> bool {
    if entry == needle {
        return true;
    }
    let base = |s: &str| {
        let s = s.trim_end_matches('/');
        let last = s.rsplit('/').next().unwrap_or(s);
        composed(last.trim_end_matches(".app")).to_lowercase()
    };
    !needle.starts_with("spacer") && base(entry) == base(needle)
}

fn anchor(ctx: &Ctx, list: &[String], given: &str) -> Result<usize> {
    let tidy = crate::areas::dock::tidy_spec;
    let needle = tidy(given);
    let finder = DockNeedle {
        needle: &needle,
        stored: tidy(&crate::areas::dock::contract(
            &ctx.expand_home(&needle).to_string_lossy(),
            &ctx.home,
        )),
    };
    list.iter()
        .position(|e| finder.exact(e))
        .or_else(|| list.iter().position(|e| is_match(&tidy(e), &needle)))
        .ok_or_else(|| crate::ui::not_found(format!("{needle:?} is not in the Dock list")))
}

fn position(
    ctx: &Ctx,
    list: &[String],
    after: Option<&str>,
    before: Option<&str>,
) -> Result<usize> {
    if let Some(a) = after {
        return anchor(ctx, list, a).map(|i| i + 1);
    }
    if let Some(b) = before {
        return anchor(ctx, list, b);
    }
    Ok(list.len())
}

fn write_dock(
    ctx: &Ctx,
    state: &mut State,
    layer: &Layer,
    list: &[String],
    side: DockSide,
) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    store_side(ctx, &mut doc, layer, list, side)?;
    ctx.save_doc(&doc)?;
    if ctx.rank(layer).is_none() {
        return Ok(());
    }
    let deciders: Vec<String> = ctx
        .above(layer)
        .into_iter()
        .filter(|l| declares_side(ctx, &doc, l, side.name()))
        .map(|l| l.label())
        .collect();
    if !deciders.is_empty() {
        ui::note(&format!(
            "{} {} the {} side of the Dock for this Mac, so it keeps that list",
            deciders.join(", "),
            if deciders.len() == 1 {
                "decides"
            } else {
                "decide"
            },
            side.name()
        ));
        return Ok(());
    }
    remember_dock(ctx, state, side)?;
    crate::commands::settle_entry(ctx, state, &EntryId::Dock(side))?;
    state.save(ctx.sys)
}

fn store_side(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    list: &[String],
    side: DockSide,
) -> Result<()> {
    let side_key = side.name();
    let own = matches!(layer, Layer::Machine(m) if *m == ctx.machine);
    let commented = tomlutil::layer_table_ref(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
        .map(|d| tomlutil::key_commented(d, side_key))
        .unwrap_or(false);
    let below = own
        .then(|| crate::areas::dock::effective_below(ctx, doc, layer, side_key))
        .flatten();
    if !commented && below.as_deref() == Some(list) {
        let gone = tomlutil::layer_table_mut(doc, layer, false)
            .map(|t| tomlutil::remove_key(t, &["dock"], side_key))
            .unwrap_or(false);
        if gone {
            ui::note(&format!(
                "the {side_key} side now matches the layer below, so the override in {} has been removed",
                layer.label()
            ));
        }
        return Ok(());
    }
    let lt = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let dt = tomlutil::nested_mut(lt, &["dock"], true)
        .ok_or_else(|| anyhow!("[dock] is not a table"))?;
    tomlutil::set_string_array(dt, side_key, list);
    Ok(())
}

fn remember_dock(ctx: &Ctx, state: &mut State, side: DockSide) -> Result<()> {
    let dict = read_domain(ctx.sys, crate::areas::dock::DOMAIN, false);
    let id = EntryId::Dock(side);
    let mac = Val::List(parse_tiles(dict.get(side.plist_key()), &ctx.home)).canon();
    let key = id.key();
    let in_sync = crate::areas::Area::entries(&crate::areas::dock::Dock, ctx)
        .ok()
        .and_then(|es| es.into_iter().find(|e| e.id == id))
        .is_some_and(|e| e.repo_canon() == e.mac_canon());
    let waits = state.taken_back(&key).is_some();
    if in_sync || (!waits && state.get(&key).is_none_or(|last| same(last, &mac))) {
        state.set(&key, mac);
    }
    Ok(())
}

fn compared_side(ctx: &Ctx, side: DockSide) -> Result<(Vec<String>, Option<String>)> {
    let entries = crate::areas::Area::entries(&crate::areas::dock::Dock, ctx)?;
    let found = entries.into_iter().find(|e| e.id == EntryId::Dock(side));
    Ok(match found {
        Some(e) => match e.repo {
            Some(Val::List(list)) => (list, e.note),
            _ => (Vec::new(), e.note),
        },
        None => (Vec::new(), None),
    })
}

pub fn dock_list(ctx: &Ctx) -> Result<i32> {
    let (left, left_note) = compared_side(ctx, DockSide::Left)?;
    let (right, right_note) = compared_side(ctx, DockSide::Right)?;
    let dict = read_domain(ctx.sys, crate::areas::dock::DOMAIN, false);
    let mac_left = parse_tiles(dict.get(DockSide::Left.plist_key()), &ctx.home);
    let mac_right = parse_tiles(dict.get(DockSide::Right.plist_key()), &ctx.home);
    let o = ui::out();
    let mut differ = 0;
    for (title, repo, mac, note) in [
        ("left", &left, &mac_left, &left_note),
        ("right", &right, &mac_right, &right_note),
    ] {
        if title == "right" {
            ui::blank();
        }
        ui::line(&format!(
            "{}  {} in the repo, {} on this Mac",
            o.dim(&title.to_uppercase()),
            repo.len(),
            mac.len()
        ));
        let mut table = ui::Table::new(&["#", "repo", "this mac"]).align(0, ui::Align::Right);
        let n = repo.len().max(mac.len());
        for i in 0..n {
            let a = repo.get(i).map(String::as_str).unwrap_or("");
            let b = mac.get(i).map(String::as_str).unwrap_or("");
            if a != b {
                differ += 1;
            }
            table.row(vec![
                (i + 1).to_string(),
                a.to_string(),
                if a == b { String::new() } else { b.to_string() },
            ]);
        }
        ui::table(&table);
        if let Some(note) = note {
            ui::note(note);
        }
    }
    if differ == 0 {
        ui::done(Mark::Ok, "The Dock on this Mac matches the repo.");
    } else {
        ui::done(
            Mark::Warn,
            &format!(
                "{} {} from the repo.",
                crate::output::n(differ, "position", "positions"),
                if differ == 1 { "differs" } else { "differ" }
            ),
        );
    }
    Ok(0)
}

fn apply_hint(ctx: &Ctx, area: AreaKind, command: &str, what: &str) {
    match crate::commands::switched_off(ctx, area) {
        Some(off) => ui::note(&off),
        None => ui::hint(command, what),
    }
}

fn next_dock(ctx: &Ctx, layer: &Layer) {
    if ctx.rank(layer).is_some() {
        apply_hint(ctx, AreaKind::Dock, "heimr apply dock", "rebuilds the Dock");
    } else {
        ui::note(&format!(
            "this Mac does not use {}; the Macs that use it rebuild their Docks",
            layer.label()
        ));
    }
}

type Sides = (Vec<String>, Vec<String>);

fn side_mut(sides: &mut Sides, side: DockSide) -> &mut Vec<String> {
    match side {
        DockSide::Left => &mut sides.0,
        DockSide::Right => &mut sides.1,
    }
}

fn layer_lists(ctx: &Ctx, layer: &Layer) -> Result<Sides> {
    let doc = ctx.load_doc()?;
    Ok((
        crate::areas::dock::layer_side(ctx, &doc, layer, "left"),
        crate::areas::dock::layer_side(ctx, &doc, layer, "right"),
    ))
}

#[derive(Clone, Copy, Debug)]
pub struct DockPlace<'a> {
    pub after: Option<&'a str>,
    pub before: Option<&'a str>,
    pub side: DockSide,
}

impl Default for DockPlace<'_> {
    fn default() -> Self {
        DockPlace {
            after: None,
            before: None,
            side: DockSide::Left,
        }
    }
}

impl<'a> DockPlace<'a> {
    pub fn after(self, after: Option<&'a str>) -> Self {
        DockPlace { after, ..self }
    }

    pub fn before(self, before: Option<&'a str>) -> Self {
        DockPlace { before, ..self }
    }

    pub fn side(self, side: DockSide) -> Self {
        DockPlace { side, ..self }
    }
}

pub fn dock_add(
    ctx: &Ctx,
    state: &mut State,
    path: &str,
    place: DockPlace,
    to: Option<&str>,
) -> Result<i32> {
    let DockPlace {
        after,
        before,
        side,
    } = place;
    let layer = dock_target(ctx, to, side.name())?;
    let mut sides = layer_lists(ctx, &layer)?;
    let expanded = dock_path(ctx, path)?;
    let stored = {
        if !ctx.sys.exists(&expanded) {
            ui::note(&format!(
                "{} does not exist on this Mac; the entry is skipped here until it does",
                expanded.display()
            ));
        }
        crate::areas::dock::tidy_spec(&crate::areas::dock::contract(
            &expanded.to_string_lossy(),
            &ctx.home,
        ))
    };
    let list = side_mut(&mut sides, side);
    let adopted = start_from_this_dock(ctx, &layer, side, list)?;
    let spelled =
        |e: &str| crate::areas::dock::tidy_spec(&crate::areas::dock::contract(e, &ctx.home));
    let target = ctx.sys.resolve(&expanded);
    let same = |e: &str| spelled(e) == stored || ctx.sys.resolve(&ctx.expand_home(e)) == target;
    if let Some(there) = list.iter().find(|e| same(e)).cloned() {
        if adopted {
            write_dock(ctx, state, &layer, list, side)?;
        }
        ui::done(
            Mark::Skip,
            &format!("{} is already in the Dock list.", spelled(&there)),
        );
        return Ok(0);
    }
    let pos = position(ctx, list, after, before)?;
    list.insert(pos, stored.clone());
    write_dock(ctx, state, &layer, list, side)?;
    next_dock(ctx, &layer);
    ui::done(
        Mark::Ok,
        &format!(
            "Added {stored} at position {} of the {} side in {}.",
            pos + 1,
            side.name(),
            layer.label()
        ),
    );
    Ok(0)
}

fn dock_path(ctx: &Ctx, given: &str) -> Result<std::path::PathBuf> {
    let expanded = ctx.expand_home(given);
    if expanded.is_absolute() || given.starts_with("other:") {
        return Ok(expanded);
    }
    let here = std::env::current_dir().map(|d| d.join(&expanded));
    match here {
        Ok(full) if full.exists() => Ok(full),
        _ => Err(crate::ui::wrong_use(format!(
            "{given:?} is not a path; a Dock entry is the path of an app or a folder, such as /Applications/Safari.app or ~/Downloads"
        ))),
    }
}

fn start_from_this_dock(
    ctx: &Ctx,
    layer: &Layer,
    side: DockSide,
    list: &mut Vec<String>,
) -> Result<bool> {
    if !list.is_empty() {
        return Ok(false);
    }
    let doc = ctx.load_doc()?;
    let name = side.name();
    let declared = declares_side(ctx, &doc, layer, name)
        || crate::layers::deciding(&ctx.chain(), &|l| declares_side(ctx, &doc, l, name)).is_some();
    if declared {
        return Ok(false);
    }
    if ctx.rank(layer).is_none() || ctx.controller().is_some() {
        ui::note(&format!(
            "{} had no {name} side yet, so the list holds only the entries that this command adds; heimr apply on a Mac that uses the layer replaces the {name} side of its Dock with that list",
            layer.label()
        ));
        return Ok(false);
    }
    let dict = read_domain(ctx.sys, crate::areas::dock::DOMAIN, false);
    let here = parse_tiles(dict.get(side.plist_key()), &ctx.home);
    if here.is_empty() {
        return Ok(false);
    }
    ui::note(&format!(
        "the repo had no {name} side of the Dock yet, so the list starts from this Mac's Dock ({})",
        crate::output::n(here.len(), "entry", "entries")
    ));
    *list = here;
    Ok(true)
}

struct DockNeedle<'a> {
    needle: &'a str,
    stored: String,
}

impl DockNeedle<'_> {
    fn exact(&self, e: &str) -> bool {
        let tidy = crate::areas::dock::tidy_spec(e);
        tidy == self.needle || tidy == self.stored
    }

    fn find(&self, list: &[String]) -> Option<usize> {
        list.iter()
            .rposition(|e| self.exact(e))
            .or_else(|| list.iter().rposition(|e| is_match(e, self.needle)))
    }

    fn side(&self, left: &[String], right: &[String]) -> Option<DockSide> {
        if left.iter().any(|e| self.exact(e)) {
            Some(DockSide::Left)
        } else if right.iter().any(|e| self.exact(e)) {
            Some(DockSide::Right)
        } else if left.iter().any(|e| is_match(e, self.needle)) {
            Some(DockSide::Left)
        } else if right.iter().any(|e| is_match(e, self.needle)) {
            Some(DockSide::Right)
        } else {
            None
        }
    }
}

fn needle_for<'a>(ctx: &Ctx, needle: &'a str) -> DockNeedle<'a> {
    let path = ctx.expand_home(needle);
    let stored = crate::areas::dock::contract(&path.to_string_lossy(), &ctx.home);
    DockNeedle {
        needle,
        stored: crate::areas::dock::tidy_spec(&stored),
    }
}

fn no_dock_list(ctx: &Ctx, finder: &DockNeedle) -> Option<String> {
    let dock = ctx.desired.dock.as_ref();
    let has_left = dock.is_some_and(|d| d.left.is_some());
    let has_right = dock.is_some_and(|d| d.right.is_some());
    let side = match (has_left, has_right) {
        (true, true) => return None,
        (false, false) => None,
        (true, false) => Some(DockSide::Right),
        (false, true) => Some(DockSide::Left),
    };
    let missing = match side {
        None => "Dock list".to_string(),
        Some(side) => {
            let dict = read_domain(ctx.sys, crate::areas::dock::DOMAIN, false);
            finder.find(&parse_tiles(dict.get(side.plist_key()), &ctx.home))?;
            format!("list for the {} side of the Dock", side.name())
        }
    };
    let way = match ctx.controller() {
        None => "; `heimr capture dock` takes over the Dock as it is",
        Some(_) => "",
    };
    Some(format!(
        "{CONFIG_FILE} has no {missing} on {} yet{way}",
        ctx.machine
    ))
}

fn removal_side(ctx: &Ctx, to: Option<&str>, finder: &DockNeedle) -> Result<(Layer, DockSide)> {
    let needle = finder.needle;
    let side = match to {
        Some(l) => {
            let layer = ctx.layer_from(l)?;
            let (left, right) = layer_lists(ctx, &layer)?;
            finder.side(&left, &right).ok_or_else(|| {
                crate::ui::not_found(format!(
                    "{needle:?} is not in the Dock list of {}",
                    layer.label()
                ))
            })?
        }
        None => {
            let (now_left, now_right) = lists(ctx);
            finder.side(&now_left, &now_right).ok_or_else(|| {
                crate::ui::not_found(no_dock_list(ctx, finder).unwrap_or_else(|| format!(
                    "{needle:?} is not in this Mac's Dock list; name the layer with --to to edit another one"
                )))
            })?
        }
    };
    Ok((dock_target(ctx, to, side.name())?, side))
}

pub fn dock_remove(ctx: &Ctx, state: &mut State, needle: &str, to: Option<&str>) -> Result<i32> {
    let needle = &crate::areas::dock::tidy_spec(needle);
    let finder = needle_for(ctx, needle);
    let (layer, side) = removal_side(ctx, to, &finder)?;
    let mut sides = layer_lists(ctx, &layer)?;
    let list = side_mut(&mut sides, side);
    let Some(pos) = finder.find(list) else {
        return Err(crate::ui::not_found(format!(
            "{needle:?} is not on the {} side of {}",
            side.name(),
            layer.label()
        )));
    };
    list.remove(pos);
    let alike = sides
        .0
        .iter()
        .chain(sides.1.iter())
        .filter(|e| is_match(e, needle))
        .count();
    write_dock(ctx, state, &layer, side_mut(&mut sides, side), side)?;
    if alike > 0 {
        ui::note(&format!(
            "the Dock list still has {alike} more with the same name; run the command again to remove the next one"
        ));
    }
    next_dock(ctx, &layer);
    ui::done(
        Mark::Ok,
        &format!("Removed {needle} from the Dock list in {}.", layer.label()),
    );
    Ok(0)
}

#[derive(Clone, Copy, Debug)]
pub enum DockSpot<'a> {
    Before(&'a str),
    After(&'a str),
    First,
    Last,
}

fn spot_in(
    ctx: &Ctx,
    list: &[String],
    entry: &str,
    (spot, side): (DockSpot, DockSide),
) -> Result<usize> {
    let (given, past) = match spot {
        DockSpot::First => return Ok(0),
        DockSpot::Last => return Ok(list.len()),
        DockSpot::Before(given) => (given, 0),
        DockSpot::After(given) => (given, 1),
    };
    anchor(ctx, list, given).map(|at| at + past).map_err(|_| {
        let given = crate::areas::dock::tidy_spec(given);
        if needle_for(ctx, &given).exact(entry) || is_match(entry, &given) {
            return ui::wrong_use(format!(
                "{given} is the entry to move; name another one after --before or --after"
            ));
        }
        ui::not_found(format!(
            "{given:?} is not on the {} side, where {entry} is; an entry moves only within its side",
            side.name()
        ))
    })
}

pub fn dock_move(
    ctx: &Ctx,
    state: &mut State,
    needle: &str,
    spot: DockSpot,
    to: Option<&str>,
) -> Result<i32> {
    let needle = &crate::areas::dock::tidy_spec(needle);
    let finder = needle_for(ctx, needle);
    let (layer, side) = removal_side(ctx, to, &finder)?;
    let mut sides = layer_lists(ctx, &layer)?;
    let list = side_mut(&mut sides, side);
    let Some(from) = finder.find(list) else {
        return Err(ui::not_found(format!(
            "{needle:?} is not on the {} side of {}",
            side.name(),
            layer.label()
        )));
    };
    let entry = list.remove(from);
    let at = spot_in(ctx, list, &entry, (spot, side))?;
    let place = format!("position {} of the {} side", at + 1, side.name());
    if at == from {
        ui::done(Mark::Skip, &format!("{entry} is already at {place}."));
        return Ok(0);
    }
    list.insert(at, entry.clone());
    write_dock(ctx, state, &layer, list, side)?;
    next_dock(ctx, &layer);
    ui::done(
        Mark::Ok,
        &format!(
            "Moved {entry} from position {} to {place} in {}.",
            from + 1,
            layer.label()
        ),
    );
    Ok(0)
}

pub fn dock_spacer(
    ctx: &Ctx,
    state: &mut State,
    kind: &str,
    place: DockPlace,
    to: Option<&str>,
) -> Result<i32> {
    let DockPlace {
        after,
        before,
        side,
    } = place;
    let layer = dock_target(ctx, to, side.name())?;
    let mut sides = layer_lists(ctx, &layer)?;
    let list = side_mut(&mut sides, side);
    start_from_this_dock(ctx, &layer, side, list)?;
    let pos = position(ctx, list, after, before)?;
    list.insert(pos, kind.to_string());
    write_dock(ctx, state, &layer, list, side)?;
    next_dock(ctx, &layer);
    ui::done(
        Mark::Ok,
        &format!(
            "Added a {kind} at position {} in {}.",
            pos + 1,
            layer.label()
        ),
    );
    Ok(0)
}

pub(crate) fn home_rel(ctx: &Ctx, path: &str) -> Result<(std::path::PathBuf, String)> {
    let raw = if path.starts_with('/') || path.starts_with('~') {
        ctx.expand_home(path)
    } else {
        ctx.home.join(path)
    };
    let mut abs = std::path::PathBuf::new();
    for c in raw.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                abs.pop();
            }
            other => abs.push(other.as_os_str()),
        }
    }
    let rel = abs
        .strip_prefix(&ctx.home)
        .map_err(|_| anyhow!("{} is not under {}", abs.display(), ctx.home.display()))?
        .to_string_lossy()
        .into_owned();
    if rel.is_empty() {
        bail!("{path} is the home folder itself; name a file or a folder in it");
    }
    if crate::ctx::in_git(&rel) {
        bail!("{path} belongs to a Git repository of its own, and Git takes nothing named .git into another one");
    }
    if !crate::ctx::safe_rel(&rel) {
        bail!("{path} is not a file inside {}", ctx.home.display());
    }
    Ok((abs, rel))
}

fn file_row(ctx: &Ctx, rel: &str, listed: &Layer) -> Result<Vec<String>> {
    let copy = crate::copies::deciding(ctx, rel)
        .unwrap_or_else(|| crate::copies::copy_in(ctx, listed, rel));
    let held = ctx.sys.read(&copy.path)?;
    let same = |data: &[u8]| {
        let copy = held.as_deref().unwrap_or_default();
        match secrets::mac_side(ctx, &mut Seen::open(ctx), rel, (copy, data)) {
            secrets::Side::Compared(value) => value == sha256(copy),
            _ => Some(data) == held.as_deref(),
        }
    };
    let here = match ctx.sys.read(&ctx.home.join(rel)) {
        Ok(Some(data)) if same(&data) => "same",
        Ok(Some(_)) => "differs",
        Ok(None) => "not on this Mac",
        Err(_) => "cannot be read",
    };
    let mut how: Vec<String> = Vec::new();
    if let Some(mode) = ctx.desired.files_mode.get(rel) {
        how.push(format!("mode {mode}"));
    }
    if ctx.desired.files_early.iter().any(|e| e == rel) {
        how.push("early".to_string());
    }
    if secrets::listed(ctx, rel) {
        how.push(match secrets::count(ctx, &copy.path) {
            Some(count) => crate::output::n(count, "reference", "references"),
            None => "references".to_string(),
        });
    }
    Ok(vec![
        format!("~/{rel}"),
        copy.layer.label(),
        format!("{}/{rel}", crate::copies::layer_rel(ctx, &copy.layer)),
        how.join(", "),
        here.to_string(),
    ])
}

pub fn files_list(ctx: &Ctx) -> Result<i32> {
    let sources = crate::copies::sources(ctx)?;
    if sources.is_empty() {
        ui::hint("heimr files add ~/.zshrc", "manages a first file");
        ui::done(Mark::Skip, "No files are managed for this Mac.");
        return Ok(0);
    }
    let mut table = ui::Table::new(&["file", "layer", "copy in the repo", "set", "this mac"]);
    for (rel, listed) in &sources {
        table.row(file_row(ctx, rel, listed)?);
    }
    ui::table(&table);
    ui::done(
        Mark::Ok,
        &format!(
            "{} managed for this Mac.",
            crate::output::n(sources.len(), "file", "files")
        ),
    );
    Ok(0)
}

pub fn files_remove(ctx: &Ctx, state: &mut State, path: &str, to: Option<&str>) -> Result<i32> {
    let wish = FileRemoval {
        to,
        ..Default::default()
    };
    files_remove_and(ctx, state, path, wish)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileRemoval<'a> {
    pub to: Option<&'a str>,
    pub delete: Option<Delete>,
    pub yes: bool,
}

fn delete_refused(
    ctx: &Ctx,
    rel: &str,
    copy: &Copy,
    delete: Option<Delete>,
) -> Result<Option<ui::Failure>> {
    match delete.filter(|_| ctx.sys.exists(&copy.path)) {
        Some(wish) => file_delete::refusal(ctx, rel, copy, wish),
        None => Ok(None),
    }
}

fn delete_here(
    ctx: &Ctx,
    rel: &str,
    copy: &Copy,
    delete: Option<Delete>,
) -> Result<Option<Deleted>> {
    let Some(wish) = delete.filter(|_| ctx.sys.exists(&copy.path)) else {
        return Ok(None);
    };
    file_delete::delete(ctx, rel, copy, wish).map(Some)
}

fn removed_notes(ctx: &Ctx, rel: &str, layer: &Layer, deleted: Option<&Deleted>) {
    match deleted {
        Some(Deleted::Gone) => ui::note(&format!("~/{rel} is in the Trash")),
        Some(_) => ui::note(&format!(
            "this Mac has no ~/{rel}, so there was nothing to delete"
        )),
        None => ui::note("the file on this Mac remains unchanged"),
    }
    match crate::copies::deciding(ctx, rel) {
        Some(c) => match c.link {
            Some(link) => ui::note(&format!(
                "{} still provides ~/{rel}, behind the symbolic link {}",
                c.layer.label(),
                link.display()
            )),
            None => ui::note(&format!("{} still provides ~/{rel}", c.layer.label())),
        },
        None => ui::note(&format!("~/{rel} is no longer managed")),
    }
    file_delete::tell_elsewhere(&file_delete::left_unmanaged(ctx, rel, layer), "file");
}

pub fn files_remove_and(
    ctx: &Ctx,
    state: &mut State,
    path: &str,
    wish: FileRemoval,
) -> Result<i32> {
    crate::copies::refuse_bad_dir(ctx)?;
    let (_, rel) = home_rel(ctx, path)?;
    let to = wish.to.map(|l| ctx.layer_from(l)).transpose()?;
    let rel = crate::copies::spelled(ctx, &rel, to.as_ref());
    let copy = match to {
        Some(layer) => Some(crate::copies::copy_in(ctx, &layer, &rel)),
        None => crate::copies::deciding(ctx, &rel),
    };
    if copy.as_ref().is_none_or(|c| ctx.sys.is_dir(&c.path)) {
        if let Some(code) = folder_remove::remove(ctx, state, &rel, wish)? {
            return Ok(code);
        }
    }
    let Some(copy) = copy else {
        return Err(crate::ui::not_found(format!(
            "~/{rel} is not managed by heimr"
        )));
    };
    file_remove(ctx, state, &rel, (copy, wish))
}

pub(crate) fn undeclare_file(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    rel: &str,
    layer: &Layer,
) {
    crate::file_settings::keep_above(ctx, doc, rel, layer);
    if let Some(lt) = tomlutil::layer_table_mut(doc, layer, false) {
        tomlutil::remove_key(lt, &["files", "mode"], rel);
        tomlutil::remove_from_array(lt, &["files"], "early", rel);
    }
    secrets::commands::forget_listing(ctx, doc, rel, layer);
    if let Some(lt) = tomlutil::layer_table_mut(doc, layer, false) {
        let bare = tomlutil::nested_ref(lt, &["files"]).is_some_and(|t| t.is_empty());
        if bare && !tomlutil::key_commented(lt, "files") {
            tomlutil::remove_key(lt, &[], "files");
        }
    }
}

fn file_remove(
    ctx: &Ctx,
    state: &mut State,
    rel: &str,
    (copy, wish): (Copy, FileRemoval),
) -> Result<i32> {
    if let Some(link) = &copy.link {
        bail!(
            "{} is a symbolic link inside the repository, and heimr removes nothing through it",
            link.display()
        );
    }
    let dir = crate::copies::layer_rel(ctx, &copy.layer);
    let decided = crate::copies::deciding(ctx, rel).is_some_and(|c| c.layer == copy.layer);
    let linked = only_copy::linked(ctx, rel, std::iter::once((rel, &copy)));
    if let Some(why) = linked.map_or_else(
        || delete_refused(ctx, rel, &copy, wish.delete),
        |why| Ok(Some(why)),
    )? {
        ui::failure(&why);
        return Ok(2);
    }
    only_copy::tell_other_links(ctx, std::iter::once(&copy));
    let only = only_copy::look(ctx, std::iter::once((rel, &copy)));
    if !only.none() {
        only.tell();
        let command = folder_remove::command(rel, wish.to, wish.delete);
        let question = format!("Remove {dir}/{rel}?");
        if !wish.yes && !crate::machines::agreed(ctx, &question, &command)? {
            return Ok(2);
        }
    }
    let deleted = delete_here(ctx, rel, &copy, wish.delete)?;
    if let Some(Deleted::Refused(why)) = &deleted {
        ui::failure(why);
        return Ok(2);
    }
    only.to_trash(ctx)?;
    if only.none() && !ctx.sys.remove(&copy.path)? {
        return Err(crate::ui::not_found(format!(
            "{dir}/{rel} does not exist in the repository"
        )));
    }
    if !only.none() {
        ui::note("the copy from the repository is in the Trash");
    }
    crate::copies::clear_folders(ctx, std::iter::once(&copy));
    let mut doc = ctx.load_doc()?;
    undeclare_file(ctx, &mut doc, rel, &copy.layer);
    ctx.save_doc(&doc)?;
    if decided {
        let id = EntryId::File(rel.to_string());
        state.forget(&id.key());
        crate::commands::settle_entry(ctx, state, &id)?;
        state.save(ctx.sys)?;
    }
    removed_notes(ctx, rel, &copy.layer, deleted.as_ref());
    ui::done(Mark::Ok, &format!("Removed {dir}/{rel}."));
    Ok(0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileOptions<'a> {
    pub mode: Option<&'a str>,
    pub early: bool,
    pub secrets: &'a [String],
    pub plain: bool,
    pub follow: bool,
    pub exclude: &'a [String],
    pub yes: bool,
    pub allow_text: bool,
}

impl<'a> FileOptions<'a> {
    pub fn allow_text(self, allow_text: bool) -> Self {
        FileOptions { allow_text, ..self }
    }

    pub fn follow(self, follow: bool) -> Self {
        FileOptions { follow, ..self }
    }

    pub fn exclude(self, exclude: &'a [String]) -> Self {
        FileOptions { exclude, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        FileOptions { yes, ..self }
    }

    pub fn mode(self, mode: Option<&'a str>) -> Self {
        FileOptions { mode, ..self }
    }

    pub fn early(self, early: bool) -> Self {
        FileOptions { early, ..self }
    }

    pub fn secrets(self, secrets: &'a [String]) -> Self {
        FileOptions { secrets, ..self }
    }

    pub fn plain(self, plain: bool) -> Self {
        FileOptions { plain, ..self }
    }
}

fn settable_mode(given: Option<&str>) -> Result<()> {
    if let Some(m) = given.filter(|m| crate::areas::files::parse_mode(m).is_none()) {
        return Err(crate::ui::wrong_use(format!(
            "--mode {m} is not a mode heimr sets; use an octal mode that has no setuid, setgid or sticky bit and gives group and others no write permission, such as 600, 644 or 755"
        )));
    }
    Ok(())
}

pub fn files_add(
    ctx: &Ctx,
    state: &mut State,
    path: &str,
    options: FileOptions,
    to: Option<&str>,
) -> Result<i32> {
    settable_mode(options.mode)?;
    crate::copies::refuse_bad_dir(ctx)?;
    let (_, rel) = home_rel(ctx, path)?;
    let layer = to.map(|l| ctx.layer_from(l)).transpose()?;
    let rel = crate::copies::spelled(ctx, &rel, layer.as_ref());
    let abs = ctx.home.join(&rel);
    crate::folder_add::refuse_notes(ctx, &rel)?;
    if ctx.sys.is_dir(&abs) {
        place_to_add(ctx, &abs, &rel, options.follow)?;
        return crate::folder_add::add(ctx, state, &rel, options, to);
    }
    file_add(ctx, state, (&abs, &rel), options, to)
}

fn value_added(
    ctx: &Ctx,
    abs: &std::path::Path,
    copy: &std::path::Path,
    (sha, mode, undeclared): (String, Option<&str>, bool),
) -> Val {
    let want = mode.and_then(crate::areas::files::parse_mode);
    let actual = want.map(|w| ctx.sys.mode_of(abs).unwrap_or(w));
    let runs = ctx.sys.mode_of(copy).is_some_and(|m| m & 0o111 != 0);
    if undeclared && runs {
        Val::Hash(format!("{sha} +x"))
    } else {
        crate::areas::files::with_mode(sha, actual)
    }
}

fn no_folder(rel: &str) -> anyhow::Error {
    crate::ui::wrong_use(format!(
        "--exclude leaves out files of a folder, and ~/{rel} is no folder"
    ))
}

fn refuse_clash(ctx: &Ctx, target: &crate::copies::Copy, rel: &str) -> Result<()> {
    let clash = || crate::copies::Beside::of(ctx, &target.layer).file(rel);
    let there = ctx.sys.exists(&target.path) && !ctx.sys.is_dir(&target.path);
    match (!there).then(clash).flatten() {
        Some(why) => bail!("~/{rel} was not added: {why}"),
        None => Ok(()),
    }
}

fn file_add(
    ctx: &Ctx,
    state: &mut State,
    (abs, rel): (&std::path::Path, &str),
    options: FileOptions,
    to: Option<&str>,
) -> Result<i32> {
    if !options.exclude.is_empty() {
        return Err(no_folder(rel));
    }
    let added = secrets::commands::references(ctx, rel, options.secrets, options.mode)?;
    let target = copy_to_write(ctx, rel, to)?;
    let moved = moved_mode(ctx, &target.layer, rel).filter(|_| to.is_some());
    let kept = private_mode(ctx, abs, rel, options.mode);
    let options = options.mode(options.mode.or(moved.as_deref()).or(kept.as_deref()));
    let mode = options.mode;
    place_to_add(ctx, abs, rel, options.follow)?;
    refuse_clash(ctx, &target, rel)?;
    let on_mac = file_to_add(ctx, abs, &target)?;
    let own = to.map(|_| &target.layer);
    let wish = secrets::Wish {
        added: &added,
        to: own,
    };
    let text = Text::wanted((options.allow_text, options.yes));
    let filled = while_text_is(ctx, text, || {
        secrets::commands::copy_for(ctx, rel, &on_mac, (wish, options.plain))
    })?;
    let data = filled.as_ref().map_or(&on_mac, |f| &f.bytes);
    let mut doc = ctx.load_doc()?;
    let raised = match &filled {
        Some(_) => secrets::commands::declare(ctx, &mut doc, &target.layer, rel)?,
        None => refuse_secret(abs, rel, data)
            .and_then(|()| refuse_secret_behind(ctx, abs, data))
            .and_then(|()| secrets::commands::raise_for_login(&mut doc, rel, data))?,
    };
    replaces_copy(ctx, state, &target, rel, (data, &on_mac))?;
    note_kept_mode(rel, kept.as_deref());
    let layer = target.layer;
    let target_dir = crate::copies::layer_rel(ctx, &layer);
    let copy = target.path;
    let undeclared = mode.is_none() && !ctx.desired.files_mode.contains_key(rel);
    let exec = || crate::areas::files::exec_mode(ctx, abs, &copy);
    let exec = undeclared.then(exec).flatten();
    ctx.sys.write(&copy, data, exec)?;
    declare_file(&mut doc, &layer, rel, options)?;
    ctx.save_doc(&doc)?;
    raised.iter().for_each(|note| ui::note(note));
    secret_noted(ctx, rel, filled.as_ref(), options.plain);
    note_other_mode(ctx, &doc, &layer, rel, mode)?;
    let decides = decides_here(ctx, rel, &layer);
    if ctx.rank(&layer).is_some() && decides {
        if let Some(filled) = &filled {
            filled.remember(ctx, rel, &on_mac);
        }
        let value = value_added(ctx, abs, &copy, (sha256(data), mode, undeclared));
        let key = EntryId::File(rel.to_string()).key();
        state.set(&key, value.canon());
        state.mark_copied(&key, value.canon());
        state.save(ctx.sys)?;
    }
    now_managed(&format!("{target_dir}/{rel}"), rel, options);
    if ctx.rank(&layer).is_some() {
        note_link(ctx, rel);
    }
    Ok(0)
}

fn now_managed(copy: &str, rel: &str, options: FileOptions) {
    let mode = options.mode.map(|m| format!(", mode {m}"));
    let early = if options.early { ", early" } else { "" };
    ui::done(
        Mark::Ok,
        &format!(
            "~/{rel} is now managed ({copy}{}{early}).",
            mode.unwrap_or_default()
        ),
    );
}

fn secret_noted(ctx: &Ctx, rel: &str, filled: Option<&secrets::Stored>, plain: bool) {
    if plain {
        secrets::forget(ctx, rel);
    }
    if let Some(note) = filled.and_then(|f| f.note.as_ref()) {
        ui::note(&format!("~/{rel}: {note}"));
    }
}

fn copy_to_write(ctx: &Ctx, rel: &str, to: Option<&str>) -> Result<crate::copies::Copy> {
    Ok(match to {
        Some(l) => crate::copies::copy_in(ctx, &ctx.layer_from(l)?, rel),
        None => crate::copies::deciding(ctx, rel)
            .unwrap_or_else(|| crate::copies::copy_in(ctx, &Layer::Shared, rel)),
    })
}

fn note_other_mode(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    layer: &Layer,
    rel: &str,
    given: Option<&str>,
) -> Result<()> {
    let parse = crate::areas::files::parse_mode;
    let Some(wanted) = given.and_then(parse).filter(|_| ctx.rank(layer).is_some()) else {
        return Ok(());
    };
    let decider = ctx.above(layer).into_iter().rev().find_map(|l| {
        let table = tomlutil::layer_table_ref(doc, &l)?;
        let mode = tomlutil::nested_ref(table, &["files", "mode"])?.get(rel)?;
        Some((l, mode.as_str()?.to_string()))
    });
    if let Some((l, mode)) = decider.filter(|(_, m)| parse(m) != Some(wanted)) {
        ui::note(&format!(
            "{} sets mode {mode} for ~/{rel}, so this Mac uses that one",
            l.label()
        ));
    }
    Ok(())
}

fn replaces_copy(
    ctx: &Ctx,
    state: &State,
    target: &crate::copies::Copy,
    rel: &str,
    (data, on_mac): (&[u8], &[u8]),
) -> Result<()> {
    let Some(held) = ctx.sys.read(&target.path)?.filter(|held| held != data) else {
        return Ok(());
    };
    if held == on_mac {
        ui::note(&format!(
            "the copy in {} held the file as it is on this Mac, and now holds the references in place of the values",
            target.layer.label()
        ));
        return Ok(());
    }
    let copy = format!("{}/{rel}", crate::copies::layer_rel(ctx, &target.layer));
    let only = only_copy::look(ctx, std::iter::once((rel, target)));
    let open = !only.none();
    let sum = crate::areas::files::sha256(&held);
    let seen = secrets::seen::Seen::open(ctx);
    let on_this_mac = seen
        .filled_from(rel, on_mac)
        .is_some_and(|from| from == sum);
    if open && !on_this_mac && !only_copy::came_from_here(state, rel, &held) {
        let decides = crate::copies::deciding(ctx, rel).is_some_and(|c| c.layer == target.layer);
        let key = EntryId::File(rel.to_string()).key();
        let undone = state.taken_back(&key).is_some();
        let unmerged = crate::repo::unmerged_among(ctx, std::slice::from_ref(&target.path));
        let way = if unmerged.contains(&ctx.sys.resolve(&target.path)) {
            "Git could not merge it, and `heimr commit` names the way to settle that, or `git status` in the submodule that holds it".to_string()
        } else if decides && !undone && data == on_mac && !secrets::listed(ctx, rel) {
            let file = crate::areas::files::quoted_home(&format!("~/{rel}"));
            format!("`heimr capture files {file}` takes the file from this Mac, `heimr apply files {file}` takes the copy")
        } else {
            format!("{}, then add the file again", only.way_out())
        };
        bail!("{copy} in the repository differs from the file on this Mac and is not in the last commit, so nothing was changed; {way}");
    }
    ui::note(&format!(
        "~/{rel} was already managed; the copy in {} differed and now holds this Mac's version{}",
        target.layer.label(),
        if open {
            ""
        } else {
            ". `git diff` in the repo shows what changed"
        }
    ));
    Ok(())
}

fn note_kept_mode(rel: &str, kept: Option<&str>) {
    if let Some(mode) = kept {
        ui::note(&format!(
            "~/{rel} is readable only by its owner; heimr records mode {mode}, so other Macs create it the same way"
        ));
    }
}

pub(crate) fn moved_mode(ctx: &Ctx, layer: &Layer, rel: &str) -> Option<String> {
    let mode = ctx.desired.files_mode.get(rel)?;
    (!crate::areas::files::mode_reaches(ctx, layer, rel)).then(|| mode.clone())
}

pub(crate) fn private_mode(
    ctx: &Ctx,
    abs: &std::path::Path,
    rel: &str,
    given: Option<&str>,
) -> Option<String> {
    if given.is_some() || ctx.desired.files_mode.contains_key(rel) {
        return None;
    }
    let mode = ctx.sys.mode_of(abs)?;
    if mode & 0o077 != 0 || mode & 0o400 == 0 {
        return None;
    }
    Some(format!("{:o}", mode & 0o700))
}

fn link_to_add(ctx: &Ctx, abs: &std::path::Path, rel: &str) -> anyhow::Error {
    let raw = ctx.sys.read_link(abs);
    let leads = raw.map(|raw| format!(" to {}", crate::links::shown(ctx, abs, &raw)));
    let leads = leads.unwrap_or_default();
    let file = crate::areas::files::quoted_home(&format!("~/{rel}"));
    anyhow!(
        "{} is a symbolic link{leads}; `heimr files add {file} --follow` stores what it points at",
        abs.display()
    )
}

fn place_to_add(ctx: &Ctx, abs: &std::path::Path, rel: &str, follow: bool) -> Result<()> {
    if ctx.sys.is_symlink(abs) && !follow {
        return Err(link_to_add(ctx, abs, rel));
    }
    if !ctx.sys.exists(abs) {
        match ctx.sys.read_link(abs) {
            Some(raw) => bail!(
                "{} is a symbolic link to {}, and there is nothing",
                abs.display(),
                crate::links::shown(ctx, abs, &raw)
            ),
            None => bail!("{} does not exist", abs.display()),
        }
    }
    let resolved = ctx.sys.resolve(abs);
    if !resolved.starts_with(ctx.sys.resolve(&ctx.home)) {
        bail!(
            "{} leads to {} through a link, outside the home folder; heimr manages files of the home folder",
            abs.display(),
            resolved.display()
        );
    }
    if abs.starts_with(&ctx.repo) || resolved.starts_with(ctx.sys.resolve(&ctx.repo)) {
        bail!(
            "{} lies inside the repository itself; heimr manages files of the home folder outside it",
            abs.display()
        );
    }
    Ok(())
}

fn file_to_add(ctx: &Ctx, abs: &std::path::Path, target: &crate::copies::Copy) -> Result<Vec<u8>> {
    let data = ctx
        .sys
        .read(abs)?
        .ok_or_else(|| anyhow!("{} does not exist", abs.display()))?;
    if let Some(link) = &target.link {
        bail!(
            "{} is a symbolic link inside the repository, and heimr writes nothing through it",
            link.display()
        );
    }
    Ok(data)
}

fn refuse_secret_behind(ctx: &Ctx, abs: &std::path::Path, data: &[u8]) -> Result<()> {
    let end = ctx.sys.resolve(abs);
    let Ok(rel) = end.strip_prefix(ctx.sys.resolve(&ctx.home)) else {
        return Ok(());
    };
    refuse_secret(&end, &rel.to_string_lossy(), data)
}

fn note_link(ctx: &Ctx, rel: &str) {
    let file = crate::areas::files::quoted_home(&format!("~/{rel}"));
    if crate::links::over(ctx, rel).is_some() {
        crate::ui::hint(
            &format!("heimr apply files {file}"),
            "puts a file where the link is",
        );
    } else if let Some(link) = crate::copies::mac_link(ctx, rel) {
        folder_link_note(ctx, &link, rel);
    }
}

pub(crate) fn folder_link_note(ctx: &Ctx, link: &std::path::Path, rel: &str) {
    let shown = crate::ui::tilde(&ctx.home, link);
    let way = match *link == ctx.home.join(rel) {
        true => format!(
            "`rm {}` removes only the link, then `heimr apply files {} --all` writes the files heimr has",
            crate::areas::files::quoted_home(&shown),
            crate::areas::files::quoted_home(&format!("~/{rel}"))
        ),
        false => "`heimr apply` leaves what is below it unchanged until a folder is there".to_string(),
    };
    ui::note(&format!(
        "{shown} is a link to a folder, and heimr does not write through it; {way}"
    ));
}

fn refuse_secret(abs: &std::path::Path, rel: &str, data: &[u8]) -> Result<()> {
    let Some(why) = crate::areas::files::secret(rel, data) else {
        return Ok(());
    };
    let way = match crate::areas::files::private_key(data) {
        Some(_) => String::new(),
        None => format!(
            "; `heimr files add {} --secret <reference>` puts a reference in their place",
            crate::areas::files::quoted_home(&format!("~/{rel}"))
        ),
    };
    bail!(
        "{} {why}; secrets do not belong in the repository{way}",
        abs.display()
    );
}

pub(crate) fn declare_file(
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    rel: &str,
    options: FileOptions,
) -> Result<()> {
    if options.mode.is_none() && !options.early {
        return Ok(());
    }
    let lt = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let ft = tomlutil::nested_mut(lt, &["files"], true)
        .ok_or_else(|| anyhow!("[files] is not a table"))?;
    if let Some(m) = options.mode {
        let item = ft
            .entry("mode")
            .or_insert(Item::Value(toml_edit::Value::InlineTable(
                toml_edit::InlineTable::new(),
            )));
        {
            let mt = item
                .as_table_like_mut()
                .ok_or_else(|| anyhow!("files.mode is not a table"))?;
            tomlutil::put(mt, rel, toml_edit::value(m));
        }
        tomlutil::tidy_inline(item);
    }
    if options.early {
        let item = ft
            .entry("early")
            .or_insert(Item::Value(toml_edit::Value::Array(Array::new())));
        if let Some(arr) = item.as_array_mut() {
            if !arr.iter().any(|v| v.as_str() == Some(rel)) {
                let at = arr.len();
                tomlutil::insert_at(arr, at, toml_edit::Value::from(rel));
            }
        }
    }
    Ok(())
}

fn decides_here(ctx: &Ctx, rel: &str, layer: &Layer) -> bool {
    let decider = crate::copies::deciding(ctx, rel);
    let decides = decider.as_ref().map(|c| &c.layer) == Some(layer);
    if ctx.rank(layer).is_some() && !decides {
        match decider {
            Some(crate::copies::Copy {
                link: Some(link), ..
            }) => ui::note(&format!(
                "the copy that decides ~/{rel} for this Mac lies behind the symbolic link {}",
                link.display()
            )),
            Some(c) => ui::note(&format!(
                "{} decides ~/{rel} for this Mac, so it keeps that copy",
                c.layer.label()
            )),
            None => {}
        }
    }
    decides
}
