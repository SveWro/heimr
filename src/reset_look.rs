use crate::areas::appearance::{self, DOMAIN};
use crate::commands::same_domain;
use crate::config::{Config, Desired};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::edit::{desired_here, parsed, Unsetting};
use crate::model::{EntryId, Val};
use crate::output::shell_quote;
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui;
use anyhow::Result;
use toml_edit::{DocumentMut, TableLike};

const AREA: &str = "appearance";
const RESETS: &str = "defaults_reset";

fn name_of(domain: &str, key: &str) -> Option<&'static str> {
    appearance::KEYS
        .iter()
        .find(|(_, k)| *k == key && same_domain(DOMAIN, domain))
        .map(|(friendly, _)| *friendly)
}

fn writes(friendly: &str, value: Option<&toml::Value>) -> bool {
    value
        .and_then(|v| appearance::to_plist(friendly, v).ok())
        .is_some_and(|v| v != Val::Absent)
}

pub(crate) fn undone_by(d: &Desired, domain: &str, key: &str) -> Option<&'static str> {
    let friendly = name_of(domain, key)?;
    let reset = d
        .defaults_reset
        .iter()
        .any(|(dm, keys)| same_domain(dm, domain) && keys.iter().any(|k| k == key));
    (reset && writes(friendly, d.appearance.get(friendly))).then_some(friendly)
}

fn name_behind(what: &Unsetting) -> Option<&'static str> {
    name_of(what.domain, what.key).filter(|_| !what.host)
}

pub(crate) fn held_by(t: &dyn TableLike, what: &Unsetting) -> bool {
    name_behind(what).is_some_and(|friendly| {
        tomlutil::nested_ref(t, &[AREA]).is_some_and(|a| a.contains_key(friendly))
    })
}

fn writes_in(config: &Config, layer: &Layer, friendly: &str) -> bool {
    let raw = config.raw_layer(layer);
    writes(friendly, raw.and_then(|l| l.appearance.get(friendly)))
}

fn macs_in_turn(ctx: &Ctx, config: &Config, domain: &str, key: &str) -> Vec<String> {
    let mut machines = config.managed_machines();
    if !machines.contains(&ctx.machine) {
        machines.push(ctx.machine.clone());
    }
    machines.retain(|m| {
        config
            .desired_for(m)
            .is_ok_and(|d| undone_by(&d, domain, key).is_some())
    });
    machines
}

fn refusal((domain, key, friendly): (&str, &str, &str), mac: &str, way: &str) -> anyhow::Error {
    ui::wrong_use(format!(
        "nothing was changed: {domain} {key} is the key behind [{AREA}] {friendly}, and {CONFIG_FILE} would reset it and set it for {mac}, so heimr apply would delete the key and write it again in turn; {way}"
    ))
}

fn factory(friendly: &str) -> String {
    let value = appearance::to_friendly(friendly, None);
    value.map_or_else(String::new, |v| match v.as_str() {
        Some(text) => text.to_string(),
        None => v.to_string().trim().to_string(),
    })
}

pub(crate) fn before_reset(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    what: &Unsetting,
) -> Result<Option<&'static str>> {
    let Some(friendly) = name_behind(what) else {
        return Ok(None);
    };
    let (domain, key) = (what.domain, what.key);
    let gone = writes_in(&parsed(ctx, doc)?, layer, friendly)
        && tomlutil::layer_table_mut(doc, layer, false)
            .is_some_and(|t| tomlutil::remove_key(t, &[AREA], friendly));
    if let Some(mac) = macs_in_turn(ctx, &parsed(ctx, doc)?, domain, key).first() {
        let way = format!(
            "`heimr set {AREA} {friendly} {} --to {}` records the factory setting instead",
            factory(friendly),
            shell_quote(&layer.label())
        );
        return Err(refusal((domain, key, friendly), mac, &way));
    }
    Ok(gone.then_some(friendly))
}

pub(crate) fn tell_gone(
    ctx: &Ctx,
    state: &mut State,
    doc: &DocumentMut,
    (layer, gone): (&Layer, Option<&str>),
) -> Result<()> {
    let Some(friendly) = gone else {
        return Ok(());
    };
    ui::note(&format!(
        "{friendly} under [{AREA}] in {} has been removed, because it would undo the reset",
        layer.label()
    ));
    if !desired_here(ctx, doc)?.appearance.contains_key(friendly) {
        state.forget(&EntryId::Appearance(friendly.to_string()).key());
        state.save(ctx.sys)?;
    }
    Ok(())
}

pub(crate) fn after_set(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    (area, friendly): (&str, &str),
) -> Result<()> {
    let config = parsed(ctx, doc)?;
    let named = appearance::domain_key(friendly).filter(|_| area == AREA);
    let Some(key) = named.filter(|_| writes_in(&config, layer, friendly)) else {
        return Ok(());
    };
    if let Some(t) = tomlutil::layer_table_mut(doc, layer, false) {
        tomlutil::remove_from_array(t, &[RESETS], DOMAIN, key);
    }
    let config = parsed(ctx, doc)?;
    let macs = macs_in_turn(ctx, &config, DOMAIN, key);
    let Some(mac) = macs.first() else {
        return Ok(());
    };
    let reset = Unsetting {
        domain: DOMAIN,
        key,
        host: false,
        app: None,
    };
    let holds = |l: &Layer| {
        tomlutil::layer_table_ref(doc, l)
            .is_some_and(|t| tomlutil::array_has(t, &[RESETS], DOMAIN, key))
    };
    let commands: Vec<String> = config
        .chain_for(mac)
        .iter()
        .filter(|l| holds(l))
        .map(|l| format!("`{}`", reset.command(l)))
        .collect();
    let way = format!("take the reset out first with {}", commands.join(" and "));
    Err(refusal((DOMAIN, key, friendly), mac, &way))
}
