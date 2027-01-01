use super::values;
use super::zones::{self, Zone};
use super::{label, to_val, OF_ONE_MAC, SECTION};
use crate::commands::machines_or_this;
use crate::config::{Config, Desired, RawLayer};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::names::Group;
use crate::output::quoted_names;
use crate::tomlutil::Layer;
use crate::ui;
use anyhow::Result;
use std::collections::BTreeMap;

const BOTH_OWN: [(&str, &str); 2] = [
    ("battery_sleep", "sleep"),
    ("battery_display_sleep", "display_sleep"),
];

pub fn problems(ctx: &Ctx) -> Vec<String> {
    let cfg = &ctx.config;
    let mut out = Vec::new();
    for (layer, raw) in cfg.all_layers() {
        out.extend(layer_problems(&layer, raw));
    }
    out.extend(zones::problems(ctx));
    for (name, raw) in &cfg.root.machine {
        out.extend(name_problem(name, &raw.layer));
    }
    out.extend(shared_hostnames(cfg));
    for machine in machines_or_this(cfg, ctx) {
        out.extend(clashes(cfg, &machine));
    }
    out
}

pub fn unused(cfg: &Config) -> bool {
    cfg.all_layers().iter().all(|(_, l)| l.system.is_empty())
}

fn layer_problems(layer: &str, raw: &RawLayer) -> Vec<String> {
    let mut out = Vec::new();
    let of_one_mac = layer.starts_with("machine:");
    for (key, value) in &raw.system {
        if OF_ONE_MAC.contains(&key.as_str()) && !of_one_mac {
            out.push(format!(
                "{layer}: {} belongs in the section of one Mac, such as [machine.Mini.{SECTION}], because every Mac needs a name of its own",
                label(key)
            ));
            continue;
        }
        if let Err(e) = to_val(key, value) {
            out.push(format!("{layer}: {e}"));
        }
    }
    out
}

fn name_problem(machine: &str, raw: &RawLayer) -> Option<String> {
    let wanted = raw.system.get("computer_name")?.as_str()?;
    (wanted != machine).then(|| {
        format!(
            "machine:{machine}: {} has to be {machine:?} like the section, because heimr finds the section of a Mac by its computer name; `heimr machine rename {}` changes both",
            label("computer_name"),
            quoted_names(&[machine, wanted])
        )
    })
}

fn shared_hostnames(cfg: &Config) -> Vec<String> {
    let mut users: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    for (machine, raw) in &cfg.root.machine {
        let name = raw.layer.system.get("local_hostname");
        if let Some(name) = name.and_then(toml::Value::as_str) {
            let same = users.entry(name.to_lowercase()).or_default();
            same.push((machine, name));
        }
    }
    users
        .into_values()
        .filter(|macs| macs.len() > 1)
        .map(|macs| {
            format!(
                "{}; macOS gives one of them another name when both are on the same network",
                shared_name(&macs)
            )
        })
        .collect()
}

fn shared_name(macs: &[(&str, &str)]) -> String {
    let what = label("local_hostname");
    let first = macs.first().map_or("", |(_, name)| name);
    if macs.iter().all(|(_, name)| *name == first) {
        let machines: Vec<&str> = macs.iter().map(|(machine, _)| *machine).collect();
        return format!("{what} is {first:?} for {}", machines.join(" and "));
    }
    let each: Vec<String> = macs
        .iter()
        .map(|(machine, name)| format!("{machine} ({name:?})"))
        .collect();
    format!(
        "{what} is the same for {}, because upper and lower case does not count",
        each.join(" and ")
    )
}

pub fn give_way(cfg: &Config, layers: &[Layer], d: &mut Desired) {
    if d.manage.get("headless") == Some(&false) {
        return;
    }
    let last = |sets: &dyn Fn(&RawLayer) -> bool| {
        layers
            .iter()
            .rposition(|l| cfg.raw_layer(l).is_some_and(sets))
    };
    for (mine, theirs) in BOTH_OWN {
        let of_headless = last(&|raw| raw.headless.contains_key(theirs));
        if of_headless > last(&|raw| raw.system.contains_key(mine)) {
            d.system.remove(mine);
        }
    }
}

pub fn decided_by_headless(d: &Desired, key: &str) -> Option<&'static str> {
    let (_, theirs) = BOTH_OWN.iter().find(|(mine, _)| *mine == key)?;
    let there = !d.system.contains_key(key) && d.headless.contains_key(*theirs);
    there.then_some(theirs)
}

pub fn note_given_way(before: &Desired, after: &Desired) {
    for (mine, theirs) in BOTH_OWN {
        if before.system.contains_key(mine) && decided_by_headless(after, mine).is_some() {
            ui::note(&format!(
                "headless {theirs} also sets the value for the battery, so {} no longer counts for this Mac",
                label(mine)
            ));
        }
    }
}

pub(crate) fn both_set(d: &Desired) -> Vec<(&'static str, &'static str)> {
    let on = |area: &str| d.manage.get(area) != Some(&false);
    let mut both = BOTH_OWN.to_vec();
    both.retain(|(mine, theirs)| d.system.contains_key(*mine) && d.headless.contains_key(*theirs));
    both.retain(|_| on(SECTION) && on("headless"));
    both
}

pub(crate) fn clash(machine: &str, (mine, theirs): (&str, &str)) -> String {
    format!(
        "machine {machine}: headless {theirs} also sets the value for the battery, so {} cannot stand next to it; take one of the two out",
        label(mine)
    )
}

fn clashes(cfg: &Config, machine: &str) -> Vec<String> {
    let desired = cfg.desired_for(machine).ok();
    let both = desired.filter(|_| !cfg.controls(machine));
    let both = both.as_ref().map(both_set).unwrap_or_default();
    both.into_iter().map(|keys| clash(machine, keys)).collect()
}

fn before_zone(ctx: &Ctx, zone: &str, to: Option<&Layer>) -> Result<(), String> {
    if zone == "auto" {
        return Err(values::NO_AUTO.into());
    }
    if !values::zone_name(zone) {
        return Ok(());
    }
    let here = to.is_none_or(|l| ctx.rank(l).is_some());
    match zones::one(ctx.sys, zone) {
        Zone::Taken => {}
        Zone::Refused(why) => return Err(why),
        Zone::Unknown(why) if here => return Err(why),
        Zone::Unknown(why) | Zone::Unsure(why) => {
            ui::note(&format!("{}: {why}", label("timezone")))
        }
    }
    Ok(())
}

pub fn before_set(
    ctx: &Ctx,
    (key, text): (&str, &str),
    to: Option<Layer>,
) -> Result<Option<Layer>> {
    if key == "timezone" {
        before_zone(ctx, text, to.as_ref())
            .map_err(|why| ui::wrong_use(format!("{}: {why}", label(key))))?;
    }
    if !OF_ONE_MAC.contains(&key) {
        return Ok(to);
    }
    let layer = to.unwrap_or_else(|| Layer::Machine(ctx.machine.clone()));
    let Layer::Machine(machine) = &layer else {
        return Err(ui::wrong_use(format!(
            "{}: every Mac needs a name of its own, so it is written only to the section of one Mac; without --to heimr writes it into that of this Mac",
            label(key)
        )));
    };
    if key == "computer_name" && text != machine {
        return Err(ui::wrong_use(format!(
            "heimr finds {} by the computer name, so {} can only be {machine:?} there; `heimr machine rename {}` gives the section and the key the new name",
            Group::Machine.header(machine),
            label(key),
            quoted_names(&[machine, text])
        )));
    }
    Ok(Some(layer))
}

pub fn rename_in(doc: &mut toml_edit::DocumentMut, old: &str, new: &str) -> bool {
    let section = doc
        .get_mut(Group::Machine.key())
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|t| t.get_mut(new)?.as_table_like_mut())
        .and_then(|t| t.get_mut(SECTION)?.as_table_like_mut());
    let Some(value) = section
        .and_then(|t| t.get_mut("computer_name"))
        .and_then(toml_edit::Item::as_value_mut)
        .filter(|v| v.as_str() == Some(old))
    else {
        return false;
    };
    let decor = value.decor().clone();
    *value = toml_edit::Value::from(new);
    *value.decor_mut() = decor;
    true
}

pub fn gives_the_name(cfg: &Config, machine: &str) -> bool {
    let wanted = |d: crate::config::Desired| {
        d.manage.get(SECTION) != Some(&false) && d.system.contains_key("computer_name")
    };
    !cfg.controls(machine) && cfg.desired_for(machine).is_ok_and(wanted)
}

pub fn name_refusal(ctx: &Ctx, wanted: &str, now: Option<&str>) -> Option<String> {
    let machines = &ctx.config.root.machine;
    let own = Group::Machine.header(&ctx.machine);
    if wanted != ctx.machine || !machines.contains_key(wanted) {
        return Some(format!(
            "heimr finds {own} by the computer name, and under the name {wanted:?} this Mac would lose it"
        ));
    }
    let now = now.filter(|now| *now != wanted)?;
    if machines.contains_key(now) {
        return Some(format!(
            "this Mac is called {now:?}, and {} is in {CONFIG_FILE} too, so heimr does not turn it into {wanted}; if this really is {wanted}, change the name in System Settings, General, About",
            Group::Machine.header(now)
        ));
    }
    let knows = |name: &str| crate::projects::naming(ctx.sys, name, &ctx.repo);
    let new = knows(wanted);
    let other = knows(now).into_iter().find(|p| !new.contains(p))?;
    Some(format!(
        "{} knows this Mac as {now:?} and would lose it; `{} machine rename {}` gives it the new name first",
        other.name,
        other.command,
        quoted_names(&[now, wanted])
    ))
}
