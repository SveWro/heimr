use super::{apply, read_rows, remember_in_sync, ApplyOptions};
use crate::areas::headless::{
    self, entries_for, flag, on_mac, to_toml_value, to_val, Job, Seen, BLUETOOTH, KEYS, PMSET,
    SEEK, SOFTWARE_UPDATE, UPDATE_KEYS,
};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::machines::section_went_on_as;
use crate::model::EntryId;
use crate::names::Group;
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

fn stored(ctx: &Ctx) -> Result<Kept> {
    let path = before_path(ctx);
    let Some(bytes) = ctx.sys.read(&path)? else {
        return Ok(Kept::new());
    };
    serde_json::from_slice(&bytes).with_context(|| format!("cannot read {}", path.display()))
}

fn store(ctx: &Ctx, kept: Kept) -> Result<()> {
    let body = serde_json::to_vec_pretty(&serde_json::Value::Object(kept))?;
    ctx.sys.write(&before_path(ctx), &body, Some(0o600))
}

pub(super) fn settle_names(ctx: &Ctx) -> Result<()> {
    let kept = saved(ctx)?;
    if kept == stored(ctx)? {
        return Ok(());
    }
    store(ctx, kept)
}

pub(super) fn saved(ctx: &Ctx) -> Result<Kept> {
    let mut kept = stored(ctx)?;
    let earlier_name = |l: &Layer| matches!(l, Layer::Machine(_)) && is_gone(ctx, l);
    relabel(
        &mut kept,
        &earlier_name,
        &Layer::Machine(ctx.machine.clone()),
    );
    for (old, new) in renamed_since(ctx, &kept) {
        relabel(&mut kept, &|l| *l == old, &new);
    }
    Ok(kept)
}

fn labelled(kept: &Kept) -> Vec<Layer> {
    kept.get(LAYERS)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().and_then(|l| Layer::parse(l).ok()))
        .collect()
}

pub(super) fn written_keys(kept: &Kept) -> Vec<&str> {
    let keys = kept.keys().map(String::as_str);
    keys.filter(|k| KEYS.contains(k) && *k != "auto_login")
        .collect()
}

fn renamed_since(ctx: &Ctx, kept: &Kept) -> Vec<(Layer, Layer)> {
    let own = ctx.own_chain();
    let written = written_keys(kept);
    let holds = |l: &Layer| {
        let raw = ctx.config.raw_layer(l);
        raw.is_some_and(|raw| written.iter().all(|k| raw.headless.contains_key(*k)))
    };
    let held = |was: &toml::Value| {
        let set = was.get("headless");
        set.is_some_and(|set| written.iter().all(|k| set.get(k).is_some()))
    };
    let keeps_most = |was: &toml::Value, is: Option<&toml::Value>| {
        let Some((was, is)) = was
            .get("headless")
            .zip(is.and_then(|is| is.get("headless")))
        else {
            return false;
        };
        let same = written.iter().filter(|k| was.get(k) == is.get(k)).count();
        2 * same > written.len()
    };
    let mut labels = labelled(kept);
    labels.retain(|l| !own.contains(l) || !holds(l));
    let renamed = labels.into_iter().filter_map(|old| {
        let (group, name) = match &old {
            Layer::Profile(name) => (Group::Profile, name),
            Layer::Machine(name) => (Group::Machine, name),
            Layer::Base | Layer::Shared => return None,
        };
        let followed = own.contains(&old);
        let meant = |was: &toml::Value, is: Option<&toml::Value>| {
            held(was) && !(followed && keeps_most(was, is))
        };
        let new = group.layer(&section_went_on_as(ctx, group, name, &meant)?);
        own.contains(&new).then_some((old, new))
    });
    renamed.collect()
}

pub(super) fn is_gone(ctx: &Ctx, layer: &Layer) -> bool {
    *layer != Layer::Machine(ctx.machine.clone()) && !ctx.every_layer().contains(layer)
}

fn relabel(kept: &mut Kept, old: &dyn Fn(&Layer) -> bool, new: &Layer) {
    let is_old = |label: &str| Layer::parse(label).is_ok_and(|l| old(&l));
    let new = new.label();
    if let Some(list) = kept.get_mut(LAYERS).and_then(|l| l.as_array_mut()) {
        let before = list.len();
        list.retain(|l| !l.as_str().is_some_and(is_old));
        if list.len() < before && !list.iter().any(|l| *l == new) {
            list.push(new.clone().into());
        }
    }
    if let Some(repo) = kept.get_mut(REPO).and_then(|r| r.as_object_mut()) {
        let labels: Vec<String> = repo.keys().filter(|l| is_old(l)).cloned().collect();
        for label in labels {
            if let Some(values) = repo.remove(&label) {
                repo.insert(new.clone(), values);
            }
        }
    }
}

fn with_label(ctx: &Ctx, old: &Layer, new: &Layer) -> Result<Option<Kept>> {
    let path = before_path(ctx);
    let Some(bytes) = ctx.sys.read(&path)? else {
        return Ok(None);
    };
    let Ok(before) = serde_json::from_slice::<Kept>(&bytes) else {
        return Ok(None);
    };
    let mut kept = before.clone();
    relabel(&mut kept, &|l| l == old, new);
    Ok(Some(kept).filter(|kept| *kept != before))
}

pub fn labels_layer(ctx: &Ctx, old: &Layer, new: &Layer) -> Result<bool> {
    Ok(with_label(ctx, old, new)?.is_some())
}

pub fn relabel_layer(ctx: &Ctx, old: &Layer, new: &Layer) -> Result<()> {
    let Some(kept) = with_label(ctx, old, new)? else {
        return Ok(());
    };
    store(ctx, kept)
}

fn add_to_list(kept: &mut Kept, name: &str, new: &[String]) {
    if new.is_empty() {
        return;
    }
    let list = kept
        .entry(name)
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else {
        return;
    };
    for value in new.iter().cloned().map(serde_json::Value::from) {
        if !list.contains(&value) {
            list.push(value);
        }
    }
}

struct Remembered {
    saved: bool,
    unread: Vec<String>,
}

fn wrote(kept: &Kept, key: &str, now: &serde_json::Value) -> bool {
    if let Some((_, preset)) = PRESET.iter().find(|(k, _)| *k == key) {
        return json_of(preset.toml()) == *now;
    }
    let accounts = kept.get(ACCOUNTS).and_then(serde_json::Value::as_array);
    accounts.is_none_or(|list| list.contains(now))
}

fn remember(
    ctx: &Ctx,
    values: &BTreeMap<String, toml::Value>,
    layer: &Layer,
) -> Result<Remembered> {
    let keys: Vec<String> = values.keys().cloned().collect();
    let mut kept = saved(ctx)?;
    let fresh = kept.is_empty();
    let seen = headless::read(ctx.sys);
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
    }
    let unread: Vec<String> = missing
        .iter()
        .filter(|key| headless::could_not_read(&seen, key))
        .cloned()
        .collect();
    add_to_list(&mut kept, UNREAD, &unread);
    keep_exact_values(&mut kept, &seen, &missing);
    keep_repo_values(ctx, &mut kept, &keys, &missing, layer)?;
    let account = values.get("auto_login").and_then(toml::Value::as_str);
    let account: Vec<String> = account.into_iter().map(String::from).collect();
    add_to_list(&mut kept, ACCOUNTS, &account);
    add_to_list(&mut kept, LAYERS, &[layer.label()]);
    store(ctx, kept)?;
    Ok(Remembered {
        saved: fresh || !missing.is_empty(),
        unread,
    })
}

fn warn_of_unread(unread: &[String]) {
    if unread.is_empty() {
        return;
    }
    let (values, them) = if unread.len() == 1 {
        ("value", "it")
    } else {
        ("values", "them")
    };
    ui::warn(&format!(
        "heimr could not read {} on this Mac, so heimr headless off cannot bring the old {values} back; note {them} yourself if you need {them} later",
        unread.join(", ")
    ));
}

const REPO: &str = "repo";
const ACCOUNTS: &str = "auto_login_accounts";
const UNREAD: &str = "unread";
const POWER: &str = "power";
pub(super) const UPDATE_VALUES: &str = "update_values";
const BLUETOOTH_VALUES: &str = "bluetooth_values";

fn keep_exact_values(kept: &mut Kept, seen: &Seen, new: &[String]) {
    let mut power = kept
        .get(POWER)
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, name) in PMSET.iter().filter(|(k, _)| new.iter().any(|n| n == k)) {
        let had: Kept = seen
            .power
            .iter()
            .filter_map(|(source, m)| Some((source.clone(), (*m.get(*name)?).into())))
            .collect();
        if !had.is_empty() {
            power.insert(key.to_string(), serde_json::Value::Object(had));
        }
    }
    if !power.is_empty() {
        kept.insert(POWER.into(), serde_json::Value::Object(power));
    }
    for (key, place, domain, keys) in [
        (
            "updates",
            UPDATE_VALUES,
            &seen.software_update,
            &UPDATE_KEYS[..],
        ),
        (
            "bluetooth_assistant",
            BLUETOOTH_VALUES,
            &seen.bluetooth,
            &SEEK[..],
        ),
    ] {
        let Some(d) = domain.as_ref().filter(|_| new.iter().any(|k| k == key)) else {
            continue;
        };
        let had: Kept = keys
            .iter()
            .filter_map(|k| Some((k.to_string(), raw_value(d.get(k))?)))
            .collect();
        kept.insert(place.into(), serde_json::Value::Object(had));
    }
}

fn raw_value(v: Option<&plist::Value>) -> Option<serde_json::Value> {
    match v {
        None => Some(serde_json::Value::Null),
        Some(plist::Value::Boolean(b)) => Some((*b).into()),
        Some(plist::Value::Integer(i)) => i.as_signed().map(Into::into),
        Some(plist::Value::String(s)) => Some(s.as_str().into()),
        Some(_) => None,
    }
}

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
        if let Some(json) = v.and_then(json_in_doc) {
            values.insert(key.clone(), json);
        }
    }
    by_layer.insert(layer.label(), serde_json::Value::Object(values));
    Ok(())
}

fn repo_values(ctx: &Ctx, layer: &Layer) -> Result<BTreeMap<String, toml::Value>> {
    Ok(stored(ctx)?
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

pub(super) fn saved_layers(ctx: &Ctx) -> Result<Vec<Layer>> {
    let kept = saved(ctx)?;
    let layers = labelled(&kept);
    if layers.is_empty() {
        return Ok(vec![ctx.capture_layer("here")?]);
    }
    Ok(layers)
}

fn json_in_doc(v: &toml_edit::Value) -> Option<serde_json::Value> {
    match v {
        toml_edit::Value::Integer(i) => Some((*i.value()).into()),
        toml_edit::Value::Boolean(b) => Some((*b.value()).into()),
        toml_edit::Value::String(s) => Some(s.value().as_str().into()),
        _ => None,
    }
}

fn json_of(v: toml::Value) -> serde_json::Value {
    match v {
        toml::Value::Integer(i) => serde_json::Value::from(i),
        toml::Value::Boolean(b) => serde_json::Value::from(b),
        toml::Value::String(s) => serde_json::Value::from(s),
        other => serde_json::Value::from(other.to_string()),
    }
}

pub(super) fn toml_of(v: &serde_json::Value) -> Option<toml::Value> {
    match v {
        serde_json::Value::Bool(b) => Some(toml::Value::Boolean(*b)),
        serde_json::Value::Number(n) => n.as_i64().map(toml::Value::Integer),
        serde_json::Value::String(s) => Some(toml::Value::String(s.clone())),
        _ => None,
    }
}

fn with_section(
    ctx: &Ctx,
    layer: &Layer,
    values: &BTreeMap<String, toml::Value>,
) -> Result<toml_edit::DocumentMut> {
    let mut doc = ctx.load_doc()?;
    put_section(&mut doc, layer, values)?;
    Ok(doc)
}

fn put_section(
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    values: &BTreeMap<String, toml::Value>,
) -> Result<()> {
    let lt = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let at = tomlutil::nested_mut(lt, &["headless"], true)
        .ok_or_else(|| anyhow!("[headless] in {} is not a table", layer.label()))?;
    for (k, v) in values {
        let item = toml_edit::value(edit_value(v));
        tomlutil::put(at, k, item);
    }
    Ok(())
}

fn write_section(ctx: &Ctx, layer: &Layer, values: &BTreeMap<String, toml::Value>) -> Result<()> {
    ctx.save_doc(&with_section(ctx, layer, values)?)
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

fn note_values_above(
    ctx: &Ctx,
    layer: &Layer,
    values: &BTreeMap<String, toml::Value>,
) -> Result<()> {
    if ctx.rank(layer).is_none() {
        return Ok(());
    }
    let doc = ctx.load_doc()?;
    let mut above = ctx.above(layer);
    above.reverse();
    for l in above {
        let kept: Vec<&str> = values
            .iter()
            .filter(|(k, v)| ctx.desired.headless.get(*k) != Some(*v))
            .map(|(k, _)| k.as_str())
            .filter(|k| {
                tomlutil::layer_table_ref(&doc, &l)
                    .and_then(|t| tomlutil::nested_ref(t, &["headless"]))
                    .is_some_and(|t| t.contains_key(k))
            })
            .collect();
        if !kept.is_empty() {
            ui::note(&format!(
                "{} has its own {}, so this Mac keeps what is written there",
                l.label(),
                kept.join(", ")
            ));
        }
    }
    Ok(())
}

fn refuse_other_account(ctx: &Ctx, layer: &Layer, account: Option<&str>) -> Result<()> {
    let set = ctx.config.raw_layer(layer);
    let set = set.and_then(|raw| raw.headless.get("auto_login")?.as_str());
    let (Some(set), Some(account)) = (set, account) else {
        return Ok(());
    };
    let has_it = |m: &String| ctx.config.chain_for(m).contains(layer);
    if set.eq_ignore_ascii_case(account) || !ctx.other_machines().iter().any(has_it) {
        return Ok(());
    }
    let label = layer.label();
    let quoted = crate::output::shell_quote;
    bail!(
        "{label} already names {set} for automatic login, and {account} would replace it for {}, so nothing was changed; `heimr headless on --auto-login {}` without --to sets it for this Mac only, and `heimr unset headless auto_login --to {}` takes {set} out first",
        ctx.scope(layer),
        quoted(account),
        quoted(&label)
    )
}

fn put_saved_back(ctx: &Ctx, earlier: Option<Vec<u8>>) {
    let path = before_path(ctx);
    let back = match earlier {
        Some(bytes) => ctx.sys.write(&path, &bytes, Some(0o600)),
        None => ctx.sys.remove(&path).map(|_| ()),
    };
    if back.is_err() {
        warn_of_old_values(ctx);
    }
}

fn warn_of_old_values(ctx: &Ctx) {
    ui::warn(&format!(
        "{} could not be put away, and the next heimr headless on would take the values in it for the ones this Mac has then; delete that file first",
        ui::tilde(&ctx.home, &before_path(ctx))
    ));
}

pub fn headless_on(
    ctx: &Ctx,
    state: &mut State,
    to: Option<&str>,
    auto_login: Option<&str>,
) -> Result<i32> {
    let layer = ctx.capture_layer(to.unwrap_or("here"))?;
    let values = wanted(auto_login)?;
    refuse_other_account(ctx, &layer, auto_login)?;
    crate::clashes::refuse_new(ctx, &with_section(ctx, &layer, &values)?)?;
    let earlier = ctx.sys.read(&before_path(ctx))?;
    let remembered = remember(ctx, &values, &layer)?;
    if let Err(e) = write_section(ctx, &layer, &values) {
        put_saved_back(ctx, earlier);
        return Err(e);
    }
    if remembered.saved {
        ui::mark(
            Mark::Ok,
            &format!(
                "Saved this Mac's current values to {}",
                ui::tilde(&ctx.home, &before_path(ctx))
            ),
        );
    }
    warn_of_unread(&remembered.unread);
    ui::mark(
        Mark::Ok,
        &format!("[headless] in {} for {}", CONFIG_FILE, layer.label()),
    );
    let fresh = reloaded(ctx)?;
    note_values_above(&fresh, &layer, &values)?;
    crate::areas::system::check::note_given_way(&ctx.desired, &fresh.desired);
    if !fresh.terminal {
        ui::done(
            Mark::Step,
            &match crate::commands::switched_off(&fresh, crate::areas::AreaKind::Headless) {
                Some(off) => format!("Wrote {CONFIG_FILE}; {off}"),
                None => format!("Wrote {CONFIG_FILE}; to apply it with administrator rights, run heimr apply headless --all in a terminal."),
            },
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

struct TakenOut {
    gone: usize,
    earlier: Vec<String>,
    since: Vec<String>,
}

fn take_out(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    keys: &[String],
) -> Result<TakenOut> {
    let kept = stored(ctx)?;
    let mut earlier = repo_values(ctx, layer)?;
    let lt = tomlutil::layer_table_mut(doc, layer, false);
    let set = |key: &str| {
        let at = lt.as_deref()?.get("headless")?.as_table_like()?;
        at.get(key)
    };
    earlier.retain(|key, _| set(key).is_some());
    let changed = |key: &str| {
        let now = set(key)?.as_value().and_then(json_in_doc);
        let had = earlier.get(key).cloned().map(json_of);
        let known = now.is_some_and(|now| wrote(&kept, key, &now) || had == Some(now));
        (!known).then(|| key.to_string())
    };
    let since: Vec<String> = keys.iter().filter_map(|k| changed(k)).collect();
    earlier.retain(|key, _| !since.contains(key));
    let mut taken = TakenOut {
        gone: 0,
        earlier: earlier.keys().cloned().collect(),
        since,
    };
    let Some(lt) = lt else {
        return Ok(taken);
    };
    let others = keys.iter().filter(|k| !earlier.contains_key(*k));
    taken.gone = others
        .filter(|k| !taken.since.contains(k))
        .filter(|k| tomlutil::remove_key(lt, &["headless"], k))
        .count();
    if !earlier.is_empty() {
        put_section(doc, layer, &earlier)?;
    }
    Ok(taken)
}

fn tell_taken_out(taken: &TakenOut, layer: &Layer) {
    let layer = layer.label();
    ui::mark(
        Mark::Ok,
        &format!(
            "{} removed from [headless] in {layer}",
            crate::output::n(taken.gone, "setting", "settings"),
        ),
    );
    if !taken.earlier.is_empty() {
        let keys = taken.earlier.join(", ");
        let had = if taken.earlier.len() == 1 {
            "the value it"
        } else {
            "the values they"
        };
        ui::note(&format!(
            "{layer} still sets {keys}, with {had} had before heimr headless on"
        ));
    }
    for key in &taken.since {
        ui::note(&format!(
            "{layer} still sets {key}, changed since heimr headless on; `heimr unset headless {key} --to {}` takes it out",
            crate::output::shell_quote(&layer)
        ));
    }
}

fn remembered(ctx: &Ctx) -> Result<BTreeMap<String, Option<toml::Value>>> {
    let path = before_path(ctx);
    let bytes = ctx.sys.read(&path)?.with_context(|| {
        format!("this Mac has no values saved by heimr headless on, so there is nothing to restore; heimr headless off --forget takes [headless] out of {CONFIG_FILE} and leaves this Mac as it is")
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
    if to.is_some() {
        refuse_unwritten(ctx, &layers[0])?;
        settle_names(ctx)?;
        take_over_saved(ctx, &layers[0])?;
    } else {
        refuse_under_another_name(ctx, &layers, &before)?;
        settle_names(ctx)?;
    }
    let keys: Vec<String> = before.keys().cloned().collect();
    let mut doc = ctx.load_doc()?;
    let mut taken = Vec::new();
    for layer in layers.iter().filter(|l| !is_gone(ctx, l)) {
        taken.push((take_out(ctx, &mut doc, layer, &keys)?, layer));
    }
    if doc.to_string() != ctx.load_doc()?.to_string() {
        ctx.save_doc(&doc)?;
    }
    for (taken, layer) in &taken {
        tell_taken_out(taken, layer);
    }
    let rest = other_layers(ctx, &layers)?;
    if !rest.is_empty() {
        forget_layers(ctx, &layers)?;
        ui::done(
            Mark::Ok,
            &format!(
                "heimr headless on also wrote to {}, so this Mac keeps its settings; heimr headless off without --to takes that back and restores the previous values.",
                rest.join(", ")
            ),
        );
        return Ok(0);
    }
    let code = restore(ctx, &before)?;
    remember_restored(ctx, &keys)?;
    Ok(code)
}

fn refuse_unwritten(ctx: &Ctx, layer: &Layer) -> Result<()> {
    let known = saved_layers(ctx)?;
    let here = *layer == Layer::Machine(ctx.machine.clone());
    let stands_in = here || matches!(layer, Layer::Profile(_));
    if known.contains(layer) || (stands_in && known.iter().any(|l| is_gone(ctx, l))) {
        return Ok(());
    }
    let labels: Vec<String> = known.iter().map(Layer::label).collect();
    bail!(
        "heimr headless on wrote to {} and not to {}, so nothing was changed; `heimr headless off` without --to takes back what it wrote and restores this Mac",
        labels.join(", "),
        layer.label()
    )
}

fn take_over_saved(ctx: &Ctx, layer: &Layer) -> Result<()> {
    let mut kept = stored(ctx)?;
    let known = labelled(&kept);
    if known.contains(layer) || !known.iter().any(|l| is_gone(ctx, l)) {
        return Ok(());
    }
    if !matches!(layer, Layer::Profile(_)) {
        let gone: Vec<Layer> = known.into_iter().filter(|l| is_gone(ctx, l)).collect();
        return forget_layers(ctx, &gone);
    }
    relabel(&mut kept, &|l| is_gone(ctx, l), layer);
    store(ctx, kept)
}

fn refuse_under_another_name(
    ctx: &Ctx,
    layers: &[Layer],
    before: &BTreeMap<String, Option<toml::Value>>,
) -> Result<()> {
    let Some(gone) = layers.iter().find(|l| is_gone(ctx, l)) else {
        return Ok(());
    };
    let still_sets = |l: &&Layer| {
        ctx.config.raw_layer(l).is_some_and(|raw| {
            raw.headless
                .iter()
                .any(|(k, v)| before.get(k).is_some_and(|had| had.as_ref() != Some(v)))
        })
    };
    let chain = ctx.chain();
    let Some(holder) = chain
        .iter()
        .filter(|l| matches!(l, Layer::Profile(_)) && !layers.contains(l))
        .find(still_sets)
    else {
        return Ok(());
    };
    let own = ctx.config.raw_layer(&Layer::Machine(ctx.machine.clone()));
    let free = own.is_none_or(|raw| !raw.headless.keys().any(|k| before.contains_key(k)));
    let other = if free {
        "; if it is another section, `heimr headless off --to here` leaves it alone and restores this Mac"
    } else {
        ""
    };
    bail!(
        "heimr headless on wrote to {}, which is no longer in {CONFIG_FILE}, and {} still has [headless] settings, so nothing was changed; if it is the same section under a new name, `heimr headless off --to {}` takes them out and restores this Mac{other}",
        gone.label(),
        holder.label(),
        crate::output::shell_quote(&holder.label())
    )
}

pub(super) fn remember_restored(ctx: &Ctx, keys: &[String]) -> Result<()> {
    let fresh = reloaded(ctx)?;
    let mut state = State::load_as_owner(ctx.sys, &ctx.state_path, ctx.reader(false))?;
    let rows = read_rows(&fresh, &state, Some("headless"), &mut |_, _| {});
    remember_in_sync(&rows, &mut state);
    for key in keys {
        if !fresh.desired.headless.contains_key(key) {
            state.forget(&EntryId::Headless(key.clone()).key());
        }
    }
    state.save(ctx.sys)
}

fn other_layers(ctx: &Ctx, gone: &[Layer]) -> Result<Vec<String>> {
    Ok(stored(ctx)?
        .get(LAYERS)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .filter(|l| !gone.iter().any(|g| g.label() == *l))
        .collect())
}

pub(super) fn forget_layers(ctx: &Ctx, gone: &[Layer]) -> Result<()> {
    let mut kept = stored(ctx)?;
    let left: Vec<serde_json::Value> = other_layers(ctx, gone)?
        .into_iter()
        .map(serde_json::Value::from)
        .collect();
    kept.insert(LAYERS.into(), serde_json::Value::Array(left));
    if let Some(repo) = kept.get_mut(REPO).and_then(|r| r.as_object_mut()) {
        for layer in gone {
            repo.remove(&layer.label());
        }
    }
    store(ctx, kept)
}

#[derive(Default)]
struct Plan {
    jobs: Vec<Job>,
    known: BTreeMap<String, toml::Value>,
    unread: Vec<String>,
    lost: Vec<String>,
}

fn planned(ctx: &Ctx, before: &BTreeMap<String, Option<toml::Value>>) -> Result<Plan> {
    let kept = stored(ctx)?;
    let seen = headless::read(ctx.sys);
    let mut plan = Plan::default();
    for (key, value) in before {
        let exact = match key.as_str() {
            "updates" => update_steps(&kept, &seen, &mut plan.lost),
            "bluetooth_assistant" => bluetooth_steps(&kept, &seen, &mut plan.lost),
            _ => power_steps(&kept, &seen, key),
        };
        match (exact, value) {
            (Some(Some(steps)), _) if steps.is_empty() => {}
            (Some(Some(steps)), _) => plan.jobs.push(Job {
                key: key.clone(),
                steps,
            }),
            (Some(None), _) => plan.unread.push(format!("headless/{key}")),
            (None, Some(v)) => {
                plan.known.insert(key.clone(), v.clone());
            }
            (None, None) if was_unread(&kept, key) => {
                ui::note(&format!(
                    "headless {key}: heimr could not read the previous value when heimr headless on ran, so it stays as it is"
                ));
                plan.lost.push(format!("headless {key}"));
            }
            (None, None) => {
                ui::note(&format!(
                    "headless {key}: no previous value was recorded on this Mac, so it stays as it is"
                ));
                if on_mac(&seen, key).is_ok() {
                    plan.lost.push(format!("headless {key}"));
                }
            }
        }
    }
    Ok(plan)
}

fn was_unread(kept: &Kept, key: &str) -> bool {
    let unread = kept.get(UNREAD).and_then(serde_json::Value::as_array);
    unread.is_some_and(|keys| keys.iter().any(|k| k.as_str() == Some(key)))
}

type Kept = serde_json::Map<String, serde_json::Value>;
type Steps = Option<Vec<Vec<String>>>;

fn power_steps(kept: &Kept, seen: &Seen, key: &str) -> Option<Steps> {
    let had = kept.get(POWER)?.get(key)?.as_object()?;
    let (_, name) = PMSET.iter().find(|(k, _)| *k == key)?;
    if seen.pmset.is_none() {
        return Some(None);
    }
    let steps = had
        .iter()
        .filter_map(|(source, n)| Some((source, n.as_i64()?)))
        .filter(|(source, n)| {
            let now = seen.power.iter().find(|(s, _)| s == *source);
            now.and_then(|(_, m)| m.get(*name)) != Some(n)
        })
        .map(|(source, n)| headless::power_command(source, name, n))
        .collect();
    Some(Some(steps))
}

fn update_steps(kept: &Kept, seen: &Seen, lost: &mut Vec<String>) -> Option<Steps> {
    let had = kept.get(UPDATE_VALUES)?.as_object()?;
    let Some(now) = seen.software_update.as_ref() else {
        return Some(None);
    };
    let mut steps = Vec::new();
    for key in UPDATE_KEYS {
        match had.get(key) {
            Some(v) if raw_value(now.get(key)).as_ref() != Some(v) => {
                steps.push(headless::value_command(SOFTWARE_UPDATE, key, v));
            }
            Some(_) => {}
            None => lost.push(format!("{SOFTWARE_UPDATE} {key}")),
        }
    }
    Some(Some(steps))
}

fn bluetooth_steps(kept: &Kept, seen: &Seen, lost: &mut Vec<String>) -> Option<Steps> {
    let had = kept.get(BLUETOOTH_VALUES)?.as_object()?;
    let Some(now) = seen.bluetooth.as_ref() else {
        return Some(None);
    };
    let mut steps = Vec::new();
    for key in SEEK.iter().filter(|k| flag(now.get(k)) == Some(false)) {
        match had.get(*key) {
            Some(v) if raw_value(now.get(key)).as_ref() != Some(v) => {
                steps.push(headless::value_command(BLUETOOTH, key, v));
            }
            Some(_) => {}
            None => lost.push(format!("{BLUETOOTH} {key}")),
        }
    }
    Some(Some(steps))
}

fn restore(ctx: &Ctx, before: &BTreeMap<String, Option<toml::Value>>) -> Result<i32> {
    let plan = planned(ctx, before)?;
    let entries = entries_for(ctx.sys, &plan.known)?;
    let differing: Vec<&crate::model::Entry> = entries
        .iter()
        .filter(|e| e.unreadable.is_none() && e.repo_canon() != e.mac_canon())
        .collect();
    let mut unread = plan.unread;
    unread.extend(
        entries
            .iter()
            .filter(|e| e.unreadable.is_some())
            .map(|e| e.id.to_string()),
    );
    let wanted = differing.len() + plan.jobs.len();
    let done = headless::apply_with(ctx, &differing, plan.jobs)?;
    for note in &done.notes {
        ui::warn(note);
    }
    for id in &unread {
        ui::warn(&format!(
            "{id} could not be read on this Mac, so heimr cannot tell whether it is back"
        ));
    }
    if done.keys.len() == wanted && unread.is_empty() {
        let code = restored(done.keys.len(), &plan.lost);
        if ctx.sys.remove(&before_path(ctx)).is_err() {
            warn_of_old_values(ctx);
            return Ok(1);
        }
        return Ok(code);
    }
    ui::done(
        Mark::Fail,
        &format!(
            "Restored {} of {}; the previous values stay in {}.",
            done.keys.len(),
            crate::output::n(wanted + unread.len(), "setting", "settings"),
            ui::tilde(&ctx.home, &before_path(ctx))
        ),
    );
    Ok(1)
}

fn restored(count: usize, lost: &[String]) -> i32 {
    let settings = crate::output::n(count, "setting", "settings");
    if lost.is_empty() {
        ui::done(
            Mark::Ok,
            &format!("This Mac is back to its previous values; {settings} restored."),
        );
        return 0;
    }
    ui::done(
        Mark::Warn,
        &format!(
            "{settings} restored; {} had no saved value and {}.",
            lost.join(", "),
            if lost.len() == 1 {
                "stays as it is"
            } else {
                "stay as they are"
            }
        ),
    );
    1
}
