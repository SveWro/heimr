pub mod check;
mod shells;
pub mod values;
mod write;
pub mod zones;

pub use check::{before_set, problems, unused};
pub use shells::{login_shell_from, NewShell, OTHER_SHELL};
pub use values::{takes, to_val};
pub use write::{notes, put_back, undo_refusal};

use crate::areas::headless::{flag, prefs, valid_user};
use crate::areas::{self, Area, AreaKind, Done};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::quoted_names;
use crate::system::{Output, System};
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use plist::Value;
use std::cell::OnceCell;
use toml_edit::{DocumentMut, TableLike};
use values::Power;

pub struct SystemArea;

pub const SECTION: &str = "system";
pub const KEYS: [&str; 9] = [
    "computer_name",
    "local_hostname",
    "firewall",
    "firewall_stealth",
    "shell",
    "timezone",
    "battery_sleep",
    "battery_display_sleep",
    "low_power",
];
pub const OF_ONE_MAC: [&str; 2] = ["computer_name", "local_hostname"];
pub const FIREWALL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
pub const AUTO_ZONE: &str = "/Library/Preferences/com.apple.timezone.auto";
const MANAGED_FIREWALL: &str = "com.apple.security.firewall";
const MANAGED_MCX: &str = "com.apple.MCX";
const ON_BATTERY: &str = "com.apple.EnergySaver.portable.BatteryPower";

#[derive(Debug, Clone, PartialEq)]
pub enum Cannot {
    Read(String),
    Do(String),
}

impl Cannot {
    pub fn why(&self) -> &str {
        match self {
            Cannot::Read(why) | Cannot::Do(why) => why,
        }
    }
}

pub struct Reader<'a> {
    sys: &'a dyn System,
    firewall: OnceCell<Option<String>>,
    power: OnceCell<Option<Power>>,
}

fn answered(sys: &dyn System, cmd: &str, args: &[&str]) -> Option<String> {
    let answer = sys.run(cmd, args).ok().filter(Output::ok)?;
    Some(answer.stdout_str())
}

pub fn account(sys: &dyn System) -> Option<String> {
    let name = answered(sys, "id", &["-un"])?.trim().to_string();
    valid_user(&name).then_some(name)
}

pub fn login_shell(sys: &dyn System) -> Option<String> {
    let user = format!("/Users/{}", account(sys)?);
    values::shell_in(&answered(sys, "dscl", &[".", "-read", &user, "UserShell"])?)
}

pub fn computer_name(sys: &dyn System) -> Option<String> {
    let name = answered(sys, "scutil", &["--get", "ComputerName"])?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

pub fn zone_is_automatic(sys: &dyn System) -> bool {
    prefs(sys, AUTO_ZONE).is_some_and(|d| flag(d.get("Active")) == Some(true))
}

fn managed(sys: &dyn System, key: &str) -> Option<&'static str> {
    let holds = |domain: &str, name: &str| {
        let held = prefs(sys, &format!("/Library/Managed Preferences/{domain}"));
        held.is_some_and(|d| d.contains_key(name))
    };
    let timer = |name: &str| {
        let held = prefs(sys, &format!("/Library/Managed Preferences/{MANAGED_MCX}"));
        let power = held.and_then(|d| d.get(ON_BATTERY)?.as_dictionary().cloned());
        power.is_some_and(|d| d.contains_key(name))
    };
    match key {
        "firewall" => holds(MANAGED_FIREWALL, "EnableFirewall").then_some(MANAGED_FIREWALL),
        "firewall_stealth" => {
            holds(MANAGED_FIREWALL, "EnableStealthMode").then_some(MANAGED_FIREWALL)
        }
        "timezone" => holds(MANAGED_MCX, "timeZone").then_some(MANAGED_MCX),
        "battery_sleep" => timer("System Sleep Timer").then_some(MANAGED_MCX),
        "battery_display_sleep" => timer("Display Sleep Timer").then_some(MANAGED_MCX),
        _ => None,
    }
}

fn managed_by(domain: &str) -> String {
    format!("a configuration profile sets it on this Mac ({domain}), and heimr does not write against that")
}

impl<'a> Reader<'a> {
    pub fn new(sys: &'a dyn System) -> Reader<'a> {
        Reader {
            sys,
            firewall: OnceCell::new(),
            power: OnceCell::new(),
        }
    }

    fn power(&self) -> Result<&Power, Cannot> {
        self.power
            .get_or_init(|| {
                let said = answered(self.sys, "pmset", &["-g", "custom"])?;
                Some(Power::parse(&said))
            })
            .as_ref()
            .ok_or_else(|| Cannot::Read("pmset -g custom could not be read".into()))
    }

    fn firewall(&self, of: fn(&str) -> Option<bool>) -> Result<Value, Cannot> {
        self.firewall
            .get_or_init(|| {
                answered(
                    self.sys,
                    FIREWALL,
                    &["--getglobalstate", "--getstealthmode"],
                )
            })
            .as_deref()
            .and_then(of)
            .map(Value::Boolean)
            .ok_or_else(|| Cannot::Read("socketfilterfw did not report what is set".into()))
    }

    pub fn value(&self, key: &str) -> Result<Value, Cannot> {
        let found = |v: Option<String>, what: &str| {
            v.map(Value::String)
                .ok_or_else(|| Cannot::Read(format!("{what} could not be read")))
        };
        match key {
            "computer_name" => found(
                computer_name(self.sys),
                "the computer name (scutil --get ComputerName)",
            ),
            "local_hostname" => {
                let name = answered(self.sys, "scutil", &["--get", "LocalHostName"]);
                let name = name.map(|n| n.trim().to_string());
                found(
                    name.filter(|n| !n.is_empty()),
                    "the Bonjour name (scutil --get LocalHostName)",
                )
            }
            "firewall" => self.firewall(values::firewall_on),
            "firewall_stealth" => self.firewall(values::stealth_on),
            "shell" => found(login_shell(self.sys), "the login shell (dscl)"),
            "timezone" => {
                let link = answered(self.sys, "readlink", &["/etc/localtime"]);
                found(
                    link.and_then(|l| values::zone_in(&l))
                        .map(|zone| zones::taken_name(self.sys, zone)),
                    "the time zone (/etc/localtime)",
                )
            }
            "battery_sleep" => self.power()?.on_battery("sleep"),
            "battery_display_sleep" => self.power()?.on_battery("displaysleep"),
            "low_power" => self.power()?.low(),
            other => Err(Cannot::Read(format!("unknown setting {other}"))),
        }
    }

    fn meant(&self, repo: Val) -> Val {
        match (values::text(Some(&repo)), self.power()) {
            (Some(mode), Ok(power)) => Val::Plist(Value::String(power.meant(mode))),
            _ => repo,
        }
    }

    pub fn recorded(&self, key: &str) -> crate::journal::Seen {
        self.value(key).ok().map(Some)
    }
}

pub fn label(key: &str) -> String {
    format!("{SECTION} {key}")
}

fn zone_refusal(sys: &dyn System, key: &str, wanted: &Val) -> Option<String> {
    let zone = values::text(Some(wanted)).filter(|_| key == "timezone")?;
    zones::one(sys, zone).refusal().map(String::from)
}

fn entry(reader: &Reader, key: &str, repo: Val) -> Entry {
    let repo = match key {
        "low_power" => reader.meant(repo),
        _ => repo,
    };
    let sys = reader.sys;
    let mac = reader.value(key).map(Val::Plist);
    let mac = match (mac, managed(sys, key)) {
        (Ok(mac), Some(domain)) if mac != repo => Err(Cannot::Do(managed_by(domain))),
        (mac, _) => mac,
    };
    let automatic = key == "timezone" && zone_is_automatic(sys);
    let (mac, unreadable, note) = match mac {
        Ok(mac) => {
            let wrong = (mac != repo).then(|| zone_refusal(sys, key, &repo));
            let by_location = automatic.then(|| AUTOMATIC.to_string());
            (Some(mac), None, wrong.flatten().or(by_location))
        }
        Err(Cannot::Read(why)) => (None, Some(Unreadable::Setting), Some(why)),
        Err(Cannot::Do(why)) => (None, Some(Unreadable::LeftAlone), Some(why)),
    };
    Entry {
        id: EntryId::System(key.to_string()),
        label: label(key),
        display: None,
        repo: Some(repo),
        mac,
        needs_root: true,
        note,
        unreadable,
        versions: None,
    }
}

fn own_name(ctx: &Ctx, mut e: Entry) -> Entry {
    let wanted = match (&e.id, &e.repo, &e.mac) {
        (EntryId::System(key), Some(repo), Some(mac)) if key == "computer_name" && repo != mac => {
            values::text(Some(repo)).unwrap_or_default()
        }
        _ => return e,
    };
    if let Some(why) = check::name_refusal(ctx, wanted, values::text(e.mac.as_ref())) {
        e.mac = None;
        e.unreadable = Some(Unreadable::LeftAlone);
        e.note = Some(why);
    }
    e
}

pub const AUTOMATIC: &str = "macOS sets the time zone by location on this Mac";

pub fn shell_trouble(ctx: &Ctx) -> Option<String> {
    let wanted = ctx.desired.system.contains_key("shell") && ctx.is_managed(AreaKind::System);
    let shell = wanted.then(|| login_shell(ctx.sys)).flatten()?;
    (!shells::starts(ctx.sys, &shell)).then(|| {
        format!("The login shell of this account is {shell}, which is not a program on this Mac")
    })
}

fn has_key(t: &dyn TableLike, key: &str) -> bool {
    tomlutil::nested_ref(t, &[SECTION]).is_some_and(|s| s.contains_key(key))
}

fn to_toml(key: &str, v: &Val) -> Option<toml_edit::Value> {
    let value = match v {
        Val::Plist(Value::Integer(i)) => toml::Value::Integer(i.as_signed()?),
        Val::Plist(Value::Boolean(b)) => toml::Value::Boolean(*b),
        Val::Plist(Value::String(s)) => toml::Value::String(s.clone()),
        _ => return None,
    };
    to_val(key, &value).ok()?;
    Some(match value {
        toml::Value::Integer(i) => i.into(),
        toml::Value::Boolean(b) => b.into(),
        toml::Value::String(s) => s.into(),
        _ => return None,
    })
}

fn capture_layer(
    ctx: &Ctx,
    doc: &DocumentMut,
    key: &str,
    to: Option<&Layer>,
) -> Result<Layer, String> {
    if !OF_ONE_MAC.contains(&key) {
        return Ok(areas::place(ctx, doc, to, &|t| has_key(t, key)));
    }
    let own = Layer::Machine(ctx.machine.clone());
    match to {
        Some(layer) if *layer != own => Err(format!(
            "{}: every Mac needs a name of its own, so it is written only to the section of this Mac; `--to here` writes it there",
            label(key)
        )),
        _ => Ok(own),
    }
}

fn stored(ctx: &Ctx, doc: &mut DocumentMut, e: &Entry, to: Option<&Layer>) -> Result<Done> {
    let mut done = Done::default();
    let (EntryId::System(key), Some(mac)) = (&e.id, &e.mac) else {
        return Ok(done);
    };
    let left = match values::text(Some(mac)) {
        Some(name) if key == "computer_name" && name != ctx.machine => Some(format!(
            "{}: this Mac has the name {name:?}, and heimr finds its section by that name, so the key alone cannot change; `heimr machine rename {}` changes both",
            e.label,
            quoted_names(&[&ctx.machine, name])
        )),
        _ => zone_refusal(ctx.sys, key, mac).map(|why| format!("{}: {why}; left as is", e.label)),
    };
    let (layer, value) = match (left, capture_layer(ctx, doc, key, to), to_toml(key, mac)) {
        (Some(why), _, _) | (None, Err(why), _) => {
            done.notes.push(why);
            return Ok(done);
        }
        (None, Ok(_), None) => {
            done.notes.push(format!(
                "{}: the Mac's value has no form heimr can store; left as is",
                e.label
            ));
            return Ok(done);
        }
        (None, Ok(layer), Some(value)) => (layer, value),
    };
    let table = tomlutil::layer_table_mut(doc, &layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let section = tomlutil::nested_mut(table, &[SECTION], true)
        .ok_or_else(|| anyhow!("[{SECTION}] is not a table"))?;
    tomlutil::put(section, key, toml_edit::Item::Value(value));
    let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
        tomlutil::remove_key(t, &[SECTION], key)
    });
    let others = match OF_ONE_MAC.contains(&key.as_str()) {
        true => Vec::new(),
        false => areas::elsewhere(ctx, doc, &|t| has_key(t, key)),
    };
    done.notes = areas::layering_notes(ctx, &e.label, &layer, &cleared, &others);
    done.keys.push(e.key());
    Ok(done)
}

impl Area for SystemArea {
    fn kind(&self) -> AreaKind {
        AreaKind::System
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let reader = Reader::new(ctx.sys);
        let mut out = Vec::new();
        for (key, value) in &ctx.desired.system {
            if !KEYS.contains(&key.as_str()) {
                crate::ui::warn(&format!("system: unknown setting {key:?}, skipped"));
                continue;
            }
            out.push(own_name(ctx, entry(&reader, key, to_val(key, value)?)));
        }
        Ok(out)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        write::describe(ctx, e)
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        write::apply_entries(ctx, sel)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::System(key) = &e.id else {
            return None;
        };
        capture_layer(ctx, doc, key, to).ok()
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let one = stored(ctx, doc, e, to)?;
            done.keys.extend(one.keys);
            done.notes.extend(one.notes);
        }
        Ok(done)
    }
}
