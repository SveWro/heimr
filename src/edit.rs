use crate::areas::defaults::{read_domain, section};
use crate::areas::dock::parse_tiles;
use crate::areas::files::sha256;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{DockSide, EntryId, Val};
use crate::plistutil;
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Result};
use plist::Value;
use toml_edit::{Array, Item};

pub fn parse_value(text: &str, ty: Option<&str>, like: Option<&Value>) -> Result<Value> {
    let given = ty.is_some();
    let ty: Option<String> = ty
        .map(str::to_string)
        .or_else(|| like.map(|v| plistutil::type_name(v).to_string()));
    Ok(match ty.as_deref() {
        Some("bool") => match text.to_lowercase().as_str() {
            "true" | "yes" | "1" | "on" => Value::Boolean(true),
            "false" | "no" | "0" | "off" => Value::Boolean(false),
            _ => bail!("{text:?} is not a boolean"),
        },
        Some("int") => Value::Integer(
            text.parse::<i64>()
                .map_err(|_| anyhow!("{text:?} is not an integer"))?
                .into(),
        ),
        Some("float") => Value::Real(
            text.parse::<f64>()
                .map_err(|_| anyhow!("{text:?} is not a number"))?,
        ),
        Some("string") => Value::String(text.into()),
        Some(other) if given => {
            return Err(crate::ui::wrong_use(format!(
                "--type takes bool, int, float or string, and {other:?} is none of them"
            )))
        }
        Some(other) => bail!(
            "the key holds {} on this Mac, and heimr set writes only single values",
            match other.chars().next() {
                Some('a' | 'e' | 'i' | 'o' | 'u') => format!("an {other}"),
                _ => format!("a {other}"),
            }
        ),
        None => guessed(text)?,
    })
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
        bail!("{text} is out of range for an integer; pass --type string to store it as text")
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
}

impl<'a> Setting<'a> {
    pub fn new(domain: &'a str, key: &'a str, value: &'a str) -> Self {
        Setting {
            domain,
            key,
            value,
            ty: None,
            host: false,
            app: None,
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
}

pub fn set(ctx: &Ctx, state: &mut State, setting: Setting, to: Option<&str>) -> Result<i32> {
    let read_dom = setting_domain(ctx, &setting)?;
    let readable = crate::areas::defaults::try_read_domain(ctx.sys, &read_dom, setting.host);
    let dict = readable.clone().unwrap_or_default();
    let like = dict.get(setting.key);
    let mut doc = ctx.load_doc()?;
    let before = doc.clone();
    let explicit: Option<Layer> = to.map(|l| ctx.layer_from(l)).transpose()?;
    let for_here = explicit.as_ref().is_none_or(|l| ctx.rank(l).is_some());
    let in_repo = repo_scalar(ctx, &doc, &setting)?.filter(|_| for_here);
    let held = like.filter(|_| for_here).or(in_repo.as_ref());
    let value = parse_value(setting.value, setting.ty, held)
        .map_err(|e| with_a_way_out(e, &setting, &read_dom, held))?;
    let tv = plistutil::plist_to_toml_edit(&ctx.contract_value(value.clone()))
        .ok_or_else(|| anyhow!("value has no TOML form"))?;
    let placed = match setting.app {
        Some(a) => place_app_value(ctx, &mut doc, explicit.as_ref(), (a, setting.key), tv)?,
        None => place_default(ctx, &mut doc, explicit.as_ref(), &setting, tv)?,
    };
    loads_for_every_mac(ctx, &before, &doc)?;
    ctx.save_doc(&doc)?;
    if for_here && setting.app.is_none() {
        set_notes(ctx, &read_dom, setting.key, readable.as_ref());
    }
    if ctx.rank(&placed.layer).is_some() && readable.is_some() && placed.hidden.is_empty() {
        let mac = like
            .map(|v| Val::Plist(ctx.expand_value(v.clone())).canon())
            .unwrap_or_else(|| Val::Absent.canon());
        state.set(&placed.key, mac);
        state.save(ctx.sys)?;
    }
    let (after, apply) = what_the_mac_has(ctx, &placed, readable.is_some(), like, &value);
    ui::note(&after);
    if apply {
        ui::hint("heimr apply", "writes it to this Mac");
    }
    ui::done(
        Mark::Ok,
        &format!(
            "Set {} {} = {} ({}) in {}.",
            read_dom,
            setting.key,
            plistutil::short(&value),
            plistutil::type_name(&value),
            placed.layer.label(),
        ),
    );
    Ok(0)
}

fn with_a_way_out(
    e: anyhow::Error,
    setting: &Setting,
    domain: &str,
    held: Option<&Value>,
) -> anyhow::Error {
    let empty = match held.filter(|_| setting.ty.is_none()) {
        Some(Value::Array(_)) => "[]",
        Some(Value::Dictionary(_)) => "{}",
        Some(Value::Date(_) | Value::Data(_)) => {
            return anyhow!("{e}; heimr stores no dates or binary data in {CONFIG_FILE}, but a file under [defaults_whole] can hold the whole domain");
        }
        _ => return e,
    };
    if setting.app.is_some() {
        return anyhow!("{e}; the values of an app can't hold lists or tables");
    }
    let section = if setting.host {
        "defaults_host"
    } else {
        "defaults"
    };
    let key = toml_edit::Key::new(setting.key);
    let entry = crate::output::shell_quote(&format!("{domain}/{}", setting.key));
    anyhow!("{e}; add the line `{key} = {empty}` under [{section}.\"{domain}\"] in {CONFIG_FILE}, then `heimr capture defaults {entry}` fills in the Mac's value")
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

fn set_notes(ctx: &Ctx, domain: &str, key: &str, readable: Option<&plist::Dictionary>) {
    if readable.is_some_and(|d| d.is_empty()) {
        ui::note(&unknown_domain_note(ctx, domain));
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

fn setting_domain(ctx: &Ctx, setting: &Setting) -> Result<String> {
    let Setting { domain, app, .. } = *setting;
    let read_dom = match app {
        Some(a) => {
            let d = app_domain(ctx, a).ok_or_else(|| {
                anyhow!("no [apps.{a}] section in {CONFIG_FILE}; add one with domain = \"…\" first")
            })?;
            if !(domain.is_empty() || domain == "-" || domain == a || domain == d) {
                return Err(crate::ui::wrong_use(format!(
                    "with --app {a}, the first argument is the app's name or its domain {d}, and {domain:?} is neither"
                )));
            }
            d
        }
        None => domain.to_string(),
    };
    if !crate::areas::defaults::valid_domain(&read_dom) {
        bail!("{read_dom:?} is not a preference domain (no paths, no leading -, ~ or .)");
    }
    Ok(read_dom)
}

fn repo_scalar(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    setting: &Setting,
) -> Result<Option<Value>> {
    let Setting {
        domain,
        key,
        host,
        app,
        ..
    } = *setting;
    let found = match app {
        Some(a) => resolved_app(ctx, doc, a, key)?,
        None => resolved(ctx, doc, domain, key, host)?,
    };
    Ok(found.filter(|v| {
        matches!(
            v,
            Value::Boolean(_) | Value::Integer(_) | Value::Real(_) | Value::String(_)
        )
    }))
}

struct Placed {
    layer: Layer,
    key: String,
    hidden: Vec<String>,
}

fn place_app_value(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    explicit: Option<&Layer>,
    (a, key): (&str, &str),
    tv: toml_edit::Value,
) -> Result<Placed> {
    let layer = crate::areas::apps::target(ctx, doc, explicit, a, key);
    let lt =
        tomlutil::layer_table_mut(doc, &layer, true).ok_or_else(|| anyhow!("cannot open layer"))?;
    let vt = tomlutil::nested_mut(lt, &["apps", a, "values"], true)
        .ok_or_else(|| anyhow!("[apps.{a}.values] is not a table"))?;
    tomlutil::put(vt, key, Item::Value(tv));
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
            hidden_note(&hidden, "value", resolved_app(ctx, doc, a, key)?);
        }
    }
    Ok(Placed {
        layer,
        key: entry_key,
        hidden,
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
    tomlutil::set_default(doc, &layer, at, tv)?;
    if !host {
        tomlutil::remove_reset(doc, &layer, domain, key);
    }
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
            hidden_note(&hidden, "key", resolved(ctx, doc, domain, key, host)?);
        }
    }
    Ok(Placed {
        layer,
        key: entry_key,
        hidden,
    })
}

fn hidden_note(hidden: &[String], what: &str, now: Option<Value>) {
    ui::note(&format!(
        "{} {} this {what} for this Mac, so it {}",
        hidden.join(", "),
        if hidden.len() == 1 {
            "decides"
        } else {
            "decide"
        },
        now.as_ref()
            .map(|v| format!("keeps {}", plistutil::short(v)))
            .unwrap_or_else(|| "stays absent".to_string())
    ));
}

fn what_the_mac_has(
    ctx: &Ctx,
    placed: &Placed,
    readable: bool,
    like: Option<&Value>,
    value: &Value,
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
        Some(v)
            if plistutil::canon(&ctx.expand_value(v.clone()))
                == plistutil::canon(&ctx.expand_value(value.clone())) =>
        {
            ("the Mac already has it".to_string(), false)
        }
        Some(v) => (format!("the Mac has {}", plistutil::short(v)), true),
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
    fn remove_in(&self, doc: &mut toml_edit::DocumentMut, layer: &Layer) -> bool {
        match self.app {
            Some(a) => tomlutil::layer_table_mut(doc, layer, false)
                .and_then(|lt| tomlutil::nested_mut(lt, &["apps", a, "values"], false))
                .map(|vt| vt.remove(self.key).is_some())
                .unwrap_or(false),
            None => {
                let section = section(self.host);
                let value = tomlutil::remove_default(doc, layer, section, self.domain, self.key);
                let reset = !self.host && tomlutil::remove_reset(doc, layer, self.domain, self.key);
                value || reset
            }
        }
    }

    fn held_in(&self, doc: &toml_edit::DocumentMut, layer: &Layer) -> bool {
        let Some(t) = tomlutil::layer_table_ref(doc, layer) else {
            return false;
        };
        match self.app {
            Some(a) => tomlutil::nested_ref(t, &["apps", a, "values"])
                .is_some_and(|vt| vt.contains_key(self.key)),
            None => tomlutil::sets_default(t, section(self.host), self.domain, self.key),
        }
    }

    fn named(&self) -> String {
        match self.app {
            Some(a) => format!("{a} {}", self.key),
            None => format!("{} {}", self.domain, self.key),
        }
    }

    fn command(&self, layer: &Layer) -> String {
        let mut words = vec!["heimr unset".to_string()];
        words.push(crate::output::shell_quote(self.domain));
        words.push(crate::output::shell_quote(self.key));
        if self.host {
            words.push("--host".into());
        }
        if let Some(a) = self.app {
            words.push(format!("--app {}", crate::output::shell_quote(a)));
        }
        words.push(format!(
            "--to {}",
            crate::output::shell_quote(&layer.label())
        ));
        words.join(" ")
    }
}

fn not_set(ctx: &Ctx, doc: &toml_edit::DocumentMut, what: &Unsetting, tried: &[Layer]) -> i32 {
    let elsewhere: Vec<Layer> = ctx
        .every_layer()
        .into_iter()
        .filter(|l| !tried.contains(l) && what.held_in(doc, l))
        .collect();
    let place = match tried {
        [one] => one.label(),
        _ => "the layers of this Mac".to_string(),
    };
    let why = if elsewhere.is_empty() {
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

pub fn unset(ctx: &Ctx, domain: &str, key: &str, host: bool, app: Option<&str>) -> Result<i32> {
    unset_in(
        ctx,
        Unsetting {
            domain,
            key,
            host,
            app,
        },
        None,
    )
}

pub fn unset_in(ctx: &Ctx, what: Unsetting, to: Option<&str>) -> Result<i32> {
    let Unsetting { domain, app, .. } = what;
    if let Some(a) = app {
        let d = app_domain(ctx, a).unwrap_or_default();
        if !(domain.is_empty() || domain == "-" || domain == a || (!d.is_empty() && domain == d)) {
            return Err(crate::ui::wrong_use(format!(
                "with --app {a}, the first argument is the app's name or its domain, and {domain:?} is neither"
            )));
        }
    }
    let mut doc = ctx.load_doc()?;
    let tried: Vec<Layer> = match to {
        Some(l) => vec![ctx.existing_layer(l)?],
        None => ctx.chain().into_iter().rev().collect(),
    };
    let removed: Vec<String> = tried
        .iter()
        .filter(|layer| what.remove_in(&mut doc, layer))
        .map(Layer::label)
        .collect();
    if removed.is_empty() {
        return Ok(not_set(ctx, &doc, &what, &tried));
    }
    ctx.save_doc(&doc)?;
    if to.is_none() && removed.len() > 1 {
        ui::note("it was set in several layers and is gone from all of them; --to <layer> removes it from one");
    }
    ui::note("the key is no longer managed; the Mac keeps its value");
    ui::done(
        Mark::Ok,
        &format!("Removed {} from {}.", what.named(), removed.join(", ")),
    );
    Ok(0)
}

pub fn reset(
    ctx: &Ctx,
    state: &mut State,
    domain: &str,
    key: &str,
    to: Option<&str>,
) -> Result<i32> {
    if !crate::areas::defaults::valid_domain(domain) {
        bail!("{domain:?} is not a preference domain (no paths, no leading -, ~ or .)");
    }
    let mut doc = ctx.load_doc()?;
    let layer = match to {
        Some(l) => ctx.layer_from(l)?,
        None => crate::areas::place(ctx, &doc, None, &|t| {
            tomlutil::sets_default(t, "defaults", domain, key)
        }),
    };
    tomlutil::remove_default(&mut doc, &layer, "defaults", domain, key);
    tomlutil::push_reset(&mut doc, &layer, domain, key)?;
    let applies_here = ctx.rank(&layer).is_some();
    let kept = if applies_here {
        resolved(ctx, &doc, domain, key, false)?
    } else {
        None
    };
    let at = tomlutil::DefaultsKey {
        section: "defaults",
        domain,
        key,
    };
    let above = reset_decided_above(ctx, &doc, &layer, at, kept.as_ref())?;
    ctx.save_doc(&doc)?;
    let readable = crate::areas::defaults::try_read_domain(ctx.sys, domain, false);
    let mac = readable
        .as_ref()
        .and_then(|d| d.get(key))
        .map(|v| Val::Plist(ctx.expand_value(v.clone())).canon());
    if applies_here && readable.is_some() && above.is_empty() {
        record_reset(ctx, state, at, mac.clone())?;
    }
    if !applies_here {
        ui::note("this Mac does not use that layer; the Macs that use it delete the key");
    } else if kept.is_some() {
        ui::note("this Mac keeps the value from the layer above");
    } else if mac.is_some() {
        ui::note("the Mac has a value");
        ui::hint("heimr apply", "deletes it on this Mac");
    }
    ui::done(
        Mark::Ok,
        &format!(
            "{domain} {key} must be absent (factory setting), recorded in {}.",
            layer.label()
        ),
    );
    Ok(0)
}

fn record_reset(
    ctx: &Ctx,
    state: &mut State,
    at: tomlutil::DefaultsKey,
    mac: Option<String>,
) -> Result<()> {
    let id = EntryId::Default {
        host: false,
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
        .defaults_reset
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
            kept.map(|v| format!(" and it keeps {}", plistutil::short(v)))
                .unwrap_or_default()
        ));
    }
    Ok(above)
}

fn loads_for_every_mac(
    ctx: &Ctx,
    before: &toml_edit::DocumentMut,
    after: &toml_edit::DocumentMut,
) -> Result<()> {
    let parse = |doc: &toml_edit::DocumentMut| -> Result<crate::config::Config> {
        let mut shown = doc.clone();
        tomlutil::keep_layer_headers(&mut shown);
        crate::config::Config::parse(&shown.to_string())
    };
    let old = parse(before).ok();
    let new = parse(after)?;
    let mut names = new.machine_names();
    if !names.contains(&ctx.machine) {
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
    if !host {
        tomlutil::remove_reset(&mut trial, layer, domain, key);
    }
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
    let host = sec == "defaults_host";
    let unreset = format!("-{key}");
    ctx.above(layer)
        .into_iter()
        .filter(|l| {
            tomlutil::layer_table_ref(doc, l).is_some_and(|t| {
                tomlutil::nested_ref(t, &[sec, domain]).is_some_and(|d| d.contains_key(key))
                    || (!host && tomlutil::array_has(t, &["defaults_reset"], domain, key))
                    || (!host
                        && cancels_count
                        && tomlutil::array_has(t, &["defaults_reset"], domain, &unreset))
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

pub fn desired_here(ctx: &Ctx, doc: &toml_edit::DocumentMut) -> Result<crate::config::Desired> {
    let mut shown = doc.clone();
    tomlutil::keep_layer_headers(&mut shown);
    let config = crate::config::Config::parse(&shown.to_string())?;
    config.desired_for(&ctx.machine)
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

fn declares_side(doc: &toml_edit::DocumentMut, layer: &Layer, side: &str) -> bool {
    tomlutil::layer_table_ref(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
        .map(|d| d.contains_key(side))
        .unwrap_or(false)
}

fn dock_target(ctx: &Ctx, to: Option<&str>, side: &str) -> Result<Layer> {
    let doc = ctx.load_doc()?;
    let layer = match to {
        Some(l) => ctx.layer_from(l)?,
        None => crate::layers::deciding(&ctx.chain(), &|l| declares_side(&doc, l, side))
            .unwrap_or(Layer::Shared),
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
        s.rsplit('/')
            .next()
            .unwrap_or(s)
            .trim_end_matches(".app")
            .to_lowercase()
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
        .filter(|l| declares_side(&doc, l, side.name()))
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
    remember_dock(ctx, state, side)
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
                "the {side_key} side now matches the layer below, so the override in {} is gone",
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
    if in_sync || state.get(&key).is_none_or(|last| last == mac) {
        state.set(&key, mac);
    }
    state.save(ctx.sys)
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

fn next_dock(ctx: &Ctx, layer: &Layer) {
    if ctx.rank(layer).is_some() {
        ui::hint("heimr apply dock", "rebuilds the Dock");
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
    let stored = {
        let expanded = dock_path(ctx, path)?;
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
    if list.iter().any(|e| spelled(e) == stored) {
        if adopted {
            write_dock(ctx, state, &layer, list, side)?;
        }
        ui::done(
            Mark::Skip,
            &format!("{stored} is already in the Dock list."),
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
    let declared = declares_side(&doc, layer, name)
        || crate::layers::deciding(&ctx.chain(), &|l| declares_side(&doc, l, name)).is_some();
    if declared {
        return Ok(false);
    }
    if ctx.rank(layer).is_none() {
        ui::note(&format!(
            "{} had no {name} side yet, so the list holds only what you add; heimr apply on a Mac that uses the layer replaces the {name} side of its Dock with that list",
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
                crate::ui::not_found(format!(
                    "{needle:?} is not in this Mac's Dock list; name the layer with --to to edit another one"
                ))
            })?
        }
    };
    Ok((dock_target(ctx, to, side.name())?, side))
}

pub fn dock_remove(ctx: &Ctx, state: &mut State, needle: &str, to: Option<&str>) -> Result<i32> {
    let tidy = crate::areas::dock::tidy_spec;
    let needle = &tidy(needle);
    let finder = DockNeedle {
        needle,
        stored: tidy(&crate::areas::dock::contract(
            &ctx.expand_home(needle).to_string_lossy(),
            &ctx.home,
        )),
    };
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

fn home_rel(ctx: &Ctx, path: &str) -> Result<(std::path::PathBuf, String)> {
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
    if !crate::ctx::safe_rel(&rel) {
        bail!("{path} is not a file inside {}", ctx.home.display());
    }
    Ok((abs, rel))
}

fn file_row(ctx: &Ctx, rel: &str, listed: &Layer) -> Result<Vec<String>> {
    let copy = crate::copies::deciding(ctx, rel)
        .unwrap_or_else(|| crate::copies::copy_in(ctx, listed, rel));
    let held = ctx.sys.read(&copy.path)?;
    let here = match ctx.sys.read(&ctx.home.join(rel)) {
        Ok(Some(data)) if Some(&data) == held.as_ref() => "same",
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

pub fn files_remove(ctx: &Ctx, path: &str, to: Option<&str>) -> Result<i32> {
    crate::copies::refuse_bad_dir(ctx)?;
    let (_, rel) = home_rel(ctx, path)?;
    let copy = match to {
        Some(l) => crate::copies::copy_in(ctx, &ctx.layer_from(l)?, &rel),
        None => crate::copies::deciding(ctx, &rel)
            .ok_or_else(|| crate::ui::not_found(format!("~/{rel} is not managed by heimr")))?,
    };
    if let Some(link) = &copy.link {
        bail!(
            "{} is a symbolic link inside the repository, and heimr removes nothing through it",
            link.display()
        );
    }
    let dir = crate::copies::layer_rel(ctx, &copy.layer);
    if !ctx.sys.remove(&copy.path)? {
        return Err(crate::ui::not_found(format!(
            "{dir}/{rel} does not exist in the repository"
        )));
    }
    let mut doc = ctx.load_doc()?;
    if let Some(lt) = tomlutil::layer_table_mut(&mut doc, &copy.layer, false) {
        tomlutil::remove_key(lt, &["files", "mode"], &rel);
        tomlutil::remove_from_array(lt, &["files"], "early", &rel);
        let bare = tomlutil::nested_ref(lt, &["files"]).is_some_and(|t| t.is_empty());
        if bare && !tomlutil::key_commented(lt, "files") {
            tomlutil::remove_key(lt, &[], "files");
        }
    }
    ctx.save_doc(&doc)?;
    ui::note("the file on this Mac stays as it is");
    match crate::copies::deciding(ctx, &rel) {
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
    ui::done(Mark::Ok, &format!("Removed {dir}/{rel}."));
    Ok(0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileOptions<'a> {
    pub mode: Option<&'a str>,
    pub early: bool,
}

impl<'a> FileOptions<'a> {
    pub fn mode(self, mode: Option<&'a str>) -> Self {
        FileOptions { mode, ..self }
    }

    pub fn early(self, early: bool) -> Self {
        FileOptions { early, ..self }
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
    let (abs, rel) = home_rel(ctx, path)?;
    let kept = private_mode(ctx, &abs, &rel, options.mode);
    let options = options.mode(options.mode.or(kept.as_deref()));
    let FileOptions { mode, early } = options;
    let target = match to {
        Some(l) => crate::copies::copy_in(ctx, &ctx.layer_from(l)?, &rel),
        None => crate::copies::deciding(ctx, &rel)
            .unwrap_or_else(|| crate::copies::copy_in(ctx, &Layer::Shared, &rel)),
    };
    let data = file_to_add(ctx, &abs, &target)?;
    note_kept_mode(&rel, kept.as_deref());
    replaces_copy(ctx, state, &target, &rel, &data)?;
    let layer = target.layer;
    let target_dir = crate::copies::layer_rel(ctx, &layer);
    let copy = target.path;
    let undeclared = mode.is_none() && !ctx.desired.files_mode.contains_key(&rel);
    let exec = if undeclared {
        crate::areas::files::exec_mode(ctx, &abs, &copy)
    } else {
        None
    };
    ctx.sys.write(&copy, &data, exec)?;
    let mut doc = ctx.load_doc()?;
    declare_file(&mut doc, &layer, &rel, options)?;
    ctx.save_doc(&doc)?;
    let decides = decides_here(ctx, &rel, &layer);
    if ctx.rank(&layer).is_some() && decides {
        let want = mode.and_then(crate::areas::files::parse_mode);
        let actual = want.map(|w| ctx.sys.mode_of(&abs).unwrap_or(w));
        let runs = |p: &std::path::Path| ctx.sys.mode_of(p).is_some_and(|m| m & 0o111 != 0);
        let value = if undeclared && runs(&copy) {
            Val::Hash(format!("{} +x", sha256(&data)))
        } else {
            crate::areas::files::with_mode(sha256(&data), actual)
        };
        state.set(&EntryId::File(rel.to_string()).key(), value.canon());
        state.save(ctx.sys)?;
    }
    ui::done(
        Mark::Ok,
        &format!(
            "~/{rel} is now managed ({}/{rel}{}{}).",
            target_dir,
            mode.map(|m| format!(", mode {m}")).unwrap_or_default(),
            if early { ", early" } else { "" }
        ),
    );
    Ok(0)
}

fn replaces_copy(
    ctx: &Ctx,
    state: &State,
    target: &crate::copies::Copy,
    rel: &str,
    data: &[u8],
) -> Result<()> {
    if ctx.sys.read(&target.path)?.is_none_or(|held| held == data) {
        return Ok(());
    }
    if crate::only_copy::only_there(ctx, state, rel, target) {
        let copy = format!("{}/{rel}", crate::copies::layer_rel(ctx, &target.layer));
        let decides = crate::copies::deciding(ctx, rel).is_some_and(|c| c.layer == target.layer);
        let way = if decides {
            let file = crate::areas::files::quoted_home(&format!("~/{rel}"));
            format!("`heimr capture files {file}` takes the file from this Mac, `heimr apply files {file}` takes the copy")
        } else {
            format!(
                "{}, then add the file again",
                crate::only_copy::way_out(ctx)
            )
        };
        bail!("{copy} in the repository differs from the file on this Mac and is not in the last commit, so nothing was changed; {way}");
    }
    ui::note(&format!(
        "~/{rel} was already managed; the copy in {} differed and now holds this Mac's version",
        target.layer.label()
    ));
    Ok(())
}

fn note_kept_mode(rel: &str, kept: Option<&str>) {
    if let Some(mode) = kept {
        ui::note(&format!(
            "~/{rel} is readable by you alone; heimr records mode {mode}, so other Macs create it the same way"
        ));
    }
}

fn private_mode(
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

fn file_to_add(ctx: &Ctx, abs: &std::path::Path, target: &crate::copies::Copy) -> Result<Vec<u8>> {
    if ctx.sys.is_symlink(abs) {
        bail!(
            "{} is a symbolic link; heimr manages regular files. Replace the link with a copy of its target first, or add the target instead",
            abs.display()
        );
    }
    if !ctx.sys.exists(abs) {
        bail!("{} does not exist", abs.display());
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
    if ctx.sys.is_dir(abs) {
        bail!(
            "{} is a folder; heimr manages single files, so add the files inside it one by one",
            abs.display()
        );
    }
    let data = ctx
        .sys
        .read(abs)?
        .ok_or_else(|| anyhow!("{} does not exist", abs.display()))?;
    let rel = abs.strip_prefix(&ctx.home).unwrap_or(abs).to_string_lossy();
    if let Some(why) = crate::areas::files::secret(&rel, &data) {
        bail!(
            "{} {why}; secrets do not belong in the repository",
            abs.display()
        );
    }
    if let Some(link) = &target.link {
        bail!(
            "{} is a symbolic link inside the repository, and heimr writes nothing through it",
            link.display()
        );
    }
    Ok(data)
}

fn declare_file(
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
