use super::{apply, ApplyOptions};
use crate::areas::headless::{self, entries_for, on_mac, to_toml_value, to_val, KEYS};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const PRESET: [(&str, PresetValue); 8] = [
    ("sleep", PresetValue::Minutes(0)),
    ("disk_sleep", PresetValue::Minutes(0)),
    ("wake_on_network", PresetValue::Switch(true)),
    ("restart_after_power_loss", PresetValue::Switch(true)),
    ("remote_login", PresetValue::Switch(true)),
    ("screen_sharing", PresetValue::Switch(true)),
    ("bluetooth_assistant", PresetValue::Switch(false)),
    ("updates", PresetValue::Word("download")),
];

#[derive(Clone, Copy, Debug)]
pub enum PresetValue {
    Minutes(i64),
    Switch(bool),
    Word(&'static str),
}

impl PresetValue {
    fn toml(self) -> toml::Value {
        match self {
            PresetValue::Minutes(n) => toml::Value::Integer(n),
            PresetValue::Switch(b) => toml::Value::Boolean(b),
            PresetValue::Word(w) => toml::Value::String(w.into()),
        }
    }
}

pub fn before_path(ctx: &Ctx) -> PathBuf {
    crate::remote::beside_state(ctx, "headless-before")
}

fn wanted(auto_login: Option<&str>) -> Result<BTreeMap<String, toml::Value>> {
    let mut out: BTreeMap<String, toml::Value> = PRESET
        .iter()
        .map(|(k, v)| (k.to_string(), v.toml()))
        .collect();
    if let Some(user) = auto_login {
        let v = toml::Value::String(user.into());
        to_val("auto_login", &v)?;
        out.insert("auto_login".into(), v);
    }
    Ok(out)
}

const LAYERS: &str = "layers";

fn saved(ctx: &Ctx) -> Result<serde_json::Map<String, serde_json::Value>> {
    let path = before_path(ctx);
    let Some(bytes) = ctx.sys.read(&path)? else {
        return Ok(serde_json::Map::new());
    };
    serde_json::from_slice(&bytes).with_context(|| format!("cannot read {}", path.display()))
}

fn remember(ctx: &Ctx, keys: &[String], layer: &Layer) -> Result<bool> {
    let mut kept = saved(ctx)?;
    let fresh = kept.is_empty();
    let seen = headless::read(ctx.sys);
    let mut added = false;
    let missing: Vec<String> = keys
        .iter()
        .filter(|k| !kept.contains_key(*k))
        .cloned()
        .collect();
    for key in &missing {
        let value = on_mac(&seen, key)
            .ok()
            .and_then(|mac| to_toml_value(key, mac.as_ref()));
        kept.insert(key.clone(), value.map_or(serde_json::Value::Null, json_of));
        added = true;
    }
    keep_repo_values(ctx, &mut kept, keys, &missing, layer)?;
    let label = serde_json::Value::from(layer.label());
    let layers = kept
        .entry(LAYERS)
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    if let Some(list) = layers.as_array_mut().filter(|l| !l.contains(&label)) {
        list.push(label);
    }
    let body = serde_json::to_vec_pretty(&serde_json::Value::Object(kept))?;
    ctx.sys.write(&before_path(ctx), &body, Some(0o600))?;
    Ok(fresh || added)
}

const REPO: &str = "repo";

fn keep_repo_values(
    ctx: &Ctx,
    kept: &mut serde_json::Map<String, serde_json::Value>,
    keys: &[String],
    new: &[String],
    layer: &Layer,
) -> Result<()> {
    let doc = ctx.load_doc()?;
    let section =
        tomlutil::layer_table_ref(&doc, layer).and_then(|t| tomlutil::nested_ref(t, &["headless"]));
    let repo = kept
        .entry(REPO)
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(by_layer) = repo.as_object_mut() else {
        return Ok(());
    };
    let known = by_layer.contains_key(&layer.label());
    let mut values = by_layer
        .get(&layer.label())
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in if known { new } else { keys } {
        let v = section
            .and_then(|t| t.get(key))
            .and_then(toml_edit::Item::as_value);
        let json = match v {
            Some(toml_edit::Value::Integer(i)) => serde_json::Value::from(*i.value()),
            Some(toml_edit::Value::Boolean(b)) => serde_json::Value::from(*b.value()),
            Some(toml_edit::Value::String(s)) => serde_json::Value::from(s.value().as_str()),
            _ => continue,
        };
        values.insert(key.clone(), json);
    }
    by_layer.insert(layer.label(), serde_json::Value::Object(values));
    Ok(())
}

fn repo_values(ctx: &Ctx, layer: &Layer) -> Result<BTreeMap<String, toml::Value>> {
    Ok(saved(ctx)?
        .get(REPO)
        .and_then(|r| r.get(layer.label()))
        .and_then(serde_json::Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), toml_of(v)?)))
                .collect()
        })
        .unwrap_or_default())
}

fn saved_layers(ctx: &Ctx) -> Result<Vec<Layer>> {
    let kept = saved(ctx)?;
    let layers: Vec<Layer> = kept
        .get(LAYERS)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().and_then(|l| Layer::parse(l).ok()))
        .collect();
    if layers.is_empty() {
        return Ok(vec![ctx.capture_layer("here")?]);
    }
    Ok(layers)
}

fn json_of(v: toml::Value) -> serde_json::Value {
    match v {
        toml::Value::Integer(i) => serde_json::Value::from(i),
        toml::Value::Boolean(b) => serde_json::Value::from(b),
        toml::Value::String(s) => serde_json::Value::from(s),
        other => serde_json::Value::from(other.to_string()),
    }
}

fn toml_of(v: &serde_json::Value) -> Option<toml::Value> {
    match v {
        serde_json::Value::Bool(b) => Some(toml::Value::Boolean(*b)),
        serde_json::Value::Number(n) => n.as_i64().map(toml::Value::Integer),
        serde_json::Value::String(s) => Some(toml::Value::String(s.clone())),
        _ => None,
    }
}

fn write_section(ctx: &Ctx, layer: &Layer, values: &BTreeMap<String, toml::Value>) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    let lt = tomlutil::layer_table_mut(&mut doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let at = tomlutil::nested_mut(lt, &["headless"], true)
        .ok_or_else(|| anyhow!("[headless] in {} is not a table", layer.label()))?;
    for (k, v) in values {
        let item = toml_edit::value(edit_value(v));
        tomlutil::put(at, k, item);
    }
    ctx.save_doc(&doc)
}

fn edit_value(v: &toml::Value) -> toml_edit::Value {
    match v {
        toml::Value::Integer(i) => toml_edit::Value::from(*i),
        toml::Value::Boolean(b) => toml_edit::Value::from(*b),
        other => toml_edit::Value::from(other.as_str().unwrap_or_default()),
    }
}

fn reloaded<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    let mut fresh = Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(ctx.machine.clone()),
        Some(ctx.state_path.clone()),
    )?;
    fresh.terminal = ctx.terminal;
    fresh.interactive = ctx.interactive;
    Ok(fresh)
}

pub fn headless_on(
    ctx: &Ctx,
    state: &mut State,
    to: Option<&str>,
    auto_login: Option<&str>,
) -> Result<i32> {
    let layer = ctx.capture_layer(to.unwrap_or("here"))?;
    let values = wanted(auto_login)?;
    let keys: Vec<String> = values.keys().cloned().collect();
    if remember(ctx, &keys, &layer)? {
        ui::mark(
            Mark::Ok,
            &format!(
                "Saved this Mac's current values to {}",
                ui::tilde(&ctx.home, &before_path(ctx))
            ),
        );
    }
    write_section(ctx, &layer, &values)?;
    ui::mark(
        Mark::Ok,
        &format!("[headless] in {} for {}", CONFIG_FILE, layer.label()),
    );
    let fresh = reloaded(ctx)?;
    if !fresh.terminal {
        ui::done(
            Mark::Step,
            &format!("Wrote {CONFIG_FILE}; to apply it with administrator rights, run heimr apply headless in a terminal."),
        );
        return Ok(0);
    }
    apply(
        &fresh,
        state,
        Some("headless"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
}

fn take_out(ctx: &Ctx, layer: &Layer, keys: &[String]) -> Result<usize> {
    let earlier = repo_values(ctx, layer)?;
    let mut doc = ctx.load_doc()?;
    let Some(lt) = tomlutil::layer_table_mut(&mut doc, layer, false) else {
        return Ok(0);
    };
    let gone = keys
        .iter()
        .filter(|k| !earlier.contains_key(*k))
        .filter(|k| tomlutil::remove_key(lt, &["headless"], k))
        .count();
    ctx.save_doc(&doc)?;
    if !earlier.is_empty() {
        write_section(ctx, layer, &earlier)?;
    }
    Ok(gone)
}

fn remembered(ctx: &Ctx) -> Result<BTreeMap<String, Option<toml::Value>>> {
    let path = before_path(ctx);
    let bytes = ctx.sys.read(&path)?.with_context(|| {
        format!("this Mac has no values saved by heimr headless on, so there is nothing to restore; remove [headless] from {CONFIG_FILE} by hand")
    })?;
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes)
        .with_context(|| format!("cannot read {}", path.display()))?;
    Ok(map
        .into_iter()
        .filter(|(k, _)| KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k, toml_of(&v)))
        .collect())
}

pub fn headless_off(ctx: &Ctx, to: Option<&str>) -> Result<i32> {
    let before = remembered(ctx)?;
    let layers = match to {
        Some(t) => vec![ctx.capture_layer(t)?],
        None => saved_layers(ctx)?,
    };
    if !ctx.terminal {
        bail!("heimr headless off restores this Mac's previous settings with administrator rights and needs a terminal");
    }
    let keys: Vec<String> = before.keys().cloned().collect();
    for layer in &layers {
        let gone = take_out(ctx, layer, &keys)?;
        ui::mark(
            Mark::Ok,
            &format!(
                "{} removed from [headless] in {}",
                crate::output::n(gone, "setting", "settings"),
                layer.label()
            ),
        );
    }
    let known: BTreeMap<String, toml::Value> = before
        .iter()
        .filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v)))
        .collect();
    for (k, _) in before.iter().filter(|(_, v)| v.is_none()) {
        ui::note(&format!(
            "headless {k}: no previous value was recorded on this Mac, so it stays as it is"
        ));
    }
    restore(ctx, &known)
}

fn restore(ctx: &Ctx, known: &BTreeMap<String, toml::Value>) -> Result<i32> {
    let entries = entries_for(ctx.sys, known)?;
    let differing: Vec<&crate::model::Entry> = entries
        .iter()
        .filter(|e| e.unreadable.is_none() && e.repo_canon() != e.mac_canon())
        .collect();
    let unread: Vec<String> = entries
        .iter()
        .filter(|e| e.unreadable.is_some())
        .map(|e| e.id.to_string())
        .collect();
    let done = headless::apply_entries(ctx, &differing)?;
    for note in &done.notes {
        ui::warn(note);
    }
    for id in &unread {
        ui::warn(&format!(
            "{id} could not be read on this Mac, so heimr cannot tell whether it is back"
        ));
    }
    if done.keys.len() == differing.len() && unread.is_empty() {
        let _ = ctx.sys.remove(&before_path(ctx));
        ui::done(
            Mark::Ok,
            &format!(
                "This Mac is back to its previous values; {} restored.",
                crate::output::n(done.keys.len(), "setting", "settings")
            ),
        );
        return Ok(0);
    }
    ui::done(
        Mark::Fail,
        &format!(
            "Restored {} of {}; the previous values stay in {}.",
            done.keys.len(),
            crate::output::n(differing.len() + unread.len(), "setting", "settings"),
            ui::tilde(&ctx.home, &before_path(ctx))
        ),
    );
    Ok(1)
}
