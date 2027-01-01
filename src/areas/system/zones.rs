use super::label;
use crate::ctx::Ctx;
use crate::system::System;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;

pub const ZONES: &str = "/usr/share/zoneinfo";
pub const SCRIPT: &str = r#"ObjC.import('Foundation');
function zone(name) { return $.NSTimeZone.timeZoneWithName(name); }
function same(name, known) {
  const own = zone(name);
  if (own.isNil()) return [];
  const twins = known.filter(function (k) { return zone(k).data.isEqualToData(own.data); });
  const plain = Number(own.secondsFromGMT) === 0 && own.nextDaylightSavingTimeTransition.isNil();
  return twins.length || !plain ? twins : ['GMT'];
}
function run(argv) {
  const known = ObjC.deepUnwrap($.NSTimeZone.knownTimeZoneNames);
  return JSON.stringify(argv.map(function (name) {
    if (known.includes(name)) return { known: true };
    const spelled = known.find(function (k) { return k.toLowerCase() === name.toLowerCase(); });
    return spelled ? { spelled: spelled } : { same: same(name, known) };
  }));
}
"#;

const WAIT: u64 = 20;
const LISTED: usize = 3;
const WITHOUT_A_PLACE: &str = "GMT";
const REGIONS: [&str; 10] = [
    "Africa",
    "America",
    "Antarctica",
    "Arctic",
    "Asia",
    "Atlantic",
    "Australia",
    "Europe",
    "Indian",
    "Pacific",
];

#[derive(Debug, Clone, Default, Deserialize)]
struct Answer {
    #[serde(default)]
    known: bool,
    #[serde(default)]
    spelled: Option<String>,
    #[serde(default)]
    same: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Zone {
    Taken,
    Refused(String),
    Unknown(String),
    Unsure(String),
}

impl Zone {
    pub fn refusal(&self) -> Option<&str> {
        match self {
            Zone::Refused(why) | Zone::Unknown(why) => Some(why),
            Zone::Taken | Zone::Unsure(_) => None,
        }
    }
}

fn ask(sys: &dyn System, zones: &[&str]) -> Option<Vec<Answer>> {
    let mut args = vec!["-l", "JavaScript", "-"];
    args.extend(zones);
    let out = sys
        .run_input_timeout("osascript", &args, SCRIPT.as_bytes(), WAIT)
        .ok()
        .filter(crate::system::Output::ok)?;
    let said: Vec<Answer> = serde_json::from_slice(&out.stdout).ok()?;
    (said.len() == zones.len()).then_some(said)
}

fn no_place(zone: &str) -> Zone {
    Zone::Refused(format!(
        "macOS does not take {zone:?} as a time zone; it takes the name of a place, such as Europe/Berlin, or {WITHOUT_A_PLACE}"
    ))
}

fn has_a_place(zone: &str) -> bool {
    let region = zone.split_once('/').map(|(region, _)| region);
    zone == WITHOUT_A_PLACE || region.is_some_and(|r| REGIONS.contains(&r))
}

fn told(zone: &str, answer: &Answer) -> Zone {
    if answer.known {
        return Zone::Taken;
    }
    if let Some(right) = &answer.spelled {
        return Zone::Refused(format!(
            "{zone:?} is not a time zone macOS takes; it is spelled {right:?}"
        ));
    }
    let same: Vec<&str> = answer
        .same
        .iter()
        .take(LISTED)
        .map(String::as_str)
        .collect();
    match same.as_slice() {
        [] if !has_a_place(zone) => no_place(zone),
        [] => Zone::Unknown(format!(
            "{zone:?} is not a time zone this Mac knows; it takes the name of a place, such as Europe/Berlin, or {WITHOUT_A_PLACE}"
        )),
        [one] => Zone::Refused(format!(
            "macOS does not take {zone:?} as a time zone; the same one is called {one} there"
        )),
        some => Zone::Refused(format!(
            "macOS does not take {zone:?} as a time zone; {} have the same times",
            some.join(", ")
        )),
    }
}

fn guessed(sys: &dyn System, zone: &str) -> Zone {
    if !has_a_place(zone) {
        return no_place(zone);
    }
    let zones = Path::new(ZONES);
    let file = zones.join(zone);
    if !sys.is_dir(zones) || (sys.exists(&file) && !sys.is_dir(&file)) {
        return Zone::Taken;
    }
    Zone::Unsure(format!(
        "{zone:?} is not among the time zones here; `heimr check` on a Mac shows whether macOS takes it"
    ))
}

pub fn judge(sys: &dyn System, zones: &[&str]) -> Vec<Zone> {
    if zones.is_empty() {
        return Vec::new();
    }
    match ask(sys, zones) {
        Some(said) => zones.iter().zip(&said).map(|(z, a)| told(z, a)).collect(),
        None => zones.iter().map(|z| guessed(sys, z)).collect(),
    }
}

pub fn one(sys: &dyn System, zone: &str) -> Zone {
    let mut said = judge(sys, &[zone]);
    said.pop().unwrap_or(Zone::Taken)
}

pub fn taken_name(sys: &dyn System, zone: String) -> String {
    if !super::values::zone_name(&zone) {
        return zone;
    }
    let answer = ask(sys, &[&zone]).and_then(|mut said| said.pop());
    let named = answer.and_then(|mut a| match a.same.len() {
        1 => a.same.pop(),
        _ => a.spelled,
    });
    named.unwrap_or(zone)
}

fn in_the_config(ctx: &Ctx) -> Vec<(String, String, Zone)> {
    let layers = ctx.config.all_layers();
    let named: Vec<(&String, &str)> = layers
        .iter()
        .filter_map(|(layer, raw)| Some((layer, raw.system.get("timezone")?)))
        .filter(|(_, value)| super::to_val("timezone", value).is_ok())
        .filter_map(|(layer, value)| Some((layer, value.as_str()?)))
        .collect();
    let zones: Vec<&str> = named.iter().map(|(_, zone)| *zone).collect();
    let said = judge(ctx.sys, &zones);
    let named = named.into_iter().zip(said);
    named
        .map(|((layer, zone), said)| (layer.clone(), zone.to_string(), said))
        .collect()
}

fn used_here(ctx: &Ctx, layer: &str) -> bool {
    ctx.chain().iter().any(|l| l.label() == layer)
}

pub fn problems(ctx: &Ctx) -> Vec<String> {
    let of = |(layer, _, said): (String, String, Zone)| match said {
        Zone::Unknown(why) if used_here(ctx, &layer) => {
            Some(format!("{layer}: {}: {why}", label("timezone")))
        }
        Zone::Refused(why) => Some(format!("{layer}: {}: {why}", label("timezone"))),
        _ => None,
    };
    in_the_config(ctx).into_iter().filter_map(of).collect()
}

pub fn notes(ctx: &Ctx) -> Vec<String> {
    let of = |(layer, _, said): (String, String, Zone)| match said {
        Zone::Unknown(why) if !used_here(ctx, &layer) => {
            Some(format!("{layer}: {}: {why}", label("timezone")))
        }
        Zone::Unsure(why) => Some(format!("{layer}: {}: {why}", label("timezone"))),
        _ => None,
    };
    let notes: BTreeSet<String> = in_the_config(ctx).into_iter().filter_map(of).collect();
    notes.into_iter().collect()
}
