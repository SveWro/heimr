use super::{Cannot, KEYS};
use crate::areas::headless::power_sources;
use crate::model::Val;
use crate::plistutil;
use anyhow::{bail, Result};
use plist::Value;

pub const LOW_POWER: [&str; 4] = ["never", "always", "battery", "adapter"];
pub const NO_AUTO: &str = "heimr cannot switch the automatic time zone on, because a Mac does not always report whether it is; System Settings, General, Date & Time does it, and the key is then left out of heimr.toml";

pub const LOW: i64 = 1;
pub const HIGH: i64 = 2;
const MODE_LINES: [&str; 2] = ["lowpowermode", "powermode"];

const LONGEST_MINUTES: i64 = 1440;
const LONGEST_HOSTNAME: usize = 63;

pub fn takes(key: &str) -> &'static str {
    match key {
        "computer_name" => "the name of the [machine] section it is in",
        "local_hostname" => "a name of letters, digits and hyphens, without .local",
        "shell" => "the path of a shell, such as /bin/zsh",
        "timezone" => "a time zone, such as Europe/Berlin",
        "battery_sleep" | "battery_display_sleep" => "minutes from 0 (never) to 1440",
        "low_power" => "never, always, battery or adapter",
        _ => "true or false",
    }
}

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.starts_with('-') && !s.chars().any(crate::ui::unprintable)
}

fn bonjour_name(s: &str) -> bool {
    s.len() <= LONGEST_HOSTNAME
        && !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn plain_path(s: &str) -> bool {
    let of_a_path = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+');
    s.strip_prefix('/')
        .is_some_and(|rest| rest.split('/').all(|p| !matches!(p, "" | "." | "..")))
        && s.chars().all(of_a_path)
}

pub fn zone_name(s: &str) -> bool {
    let of_a_zone = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+');
    s.split('/')
        .all(|p| p.starts_with(|c: char| c.is_ascii_alphabetic()) && p.chars().all(of_a_zone))
}

fn fits(key: &str, s: &str) -> bool {
    match key {
        "computer_name" => plain_name(s),
        "local_hostname" => bonjour_name(s),
        "shell" => plain_path(s),
        "timezone" => s != "auto" && zone_name(s),
        "low_power" => LOW_POWER.contains(&s),
        _ => false,
    }
}

pub fn to_val(key: &str, v: &toml::Value) -> Result<Val> {
    match (key, v) {
        ("firewall" | "firewall_stealth", toml::Value::Boolean(on)) => {
            Ok(Val::Plist(Value::Boolean(*on)))
        }
        ("battery_sleep" | "battery_display_sleep", toml::Value::Integer(n))
            if (0..=LONGEST_MINUTES).contains(n) =>
        {
            Ok(Val::Plist(Value::Integer((*n).into())))
        }
        (k, toml::Value::String(s)) if fits(k, s) => Ok(Val::Plist(Value::String(s.clone()))),
        ("timezone", toml::Value::String(s)) if s == "auto" => {
            bail!("system timezone = \"auto\": {NO_AUTO}")
        }
        (k, other) if KEYS.contains(&k) => bail!(
            "system {k} = {}: use {}",
            plistutil::shown_toml(other),
            takes(k)
        ),
        (k, _) => bail!(
            "system {k}: unknown setting; the known ones are {}",
            KEYS.join(", ")
        ),
    }
}

pub fn text(v: Option<&Val>) -> Option<&str> {
    match v? {
        Val::Plist(Value::String(s)) => Some(s),
        _ => None,
    }
}

pub fn is_off(v: Option<&Val>) -> bool {
    matches!(v, Some(Val::Plist(Value::Boolean(false))))
}

pub fn is_on(v: Option<&Val>) -> bool {
    matches!(v, Some(Val::Plist(Value::Boolean(true))))
}

pub fn firewall_on(said: &str) -> Option<bool> {
    let state = said.split("State = ").nth(1)?;
    let digits: String = state.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok().map(|n| n != 0)
}

pub fn stealth_on(said: &str) -> Option<bool> {
    let line = said
        .lines()
        .find(|l| l.to_lowercase().contains("stealth"))?;
    let last = line.split_whitespace().last()?.trim_end_matches('.');
    match last.to_lowercase().as_str() {
        "on" | "enabled" => Some(true),
        "off" | "disabled" => Some(false),
        _ => None,
    }
}

pub fn shell_in(said: &str) -> Option<String> {
    let shell = said.trim().strip_prefix("UserShell:")?.trim();
    (!shell.is_empty() && !shell.contains('\n')).then(|| shell.to_string())
}

pub fn zone_in(link: &str) -> Option<String> {
    let (_, zone) = link.trim().rsplit_once("zoneinfo/")?;
    (!zone.is_empty()).then(|| zone.to_string())
}

pub struct Power {
    battery: Option<Source>,
    adapter: Option<Source>,
}

type Source = std::collections::BTreeMap<String, i64>;

fn mode_of(source: &Option<Source>) -> Option<i64> {
    let held = source.as_ref()?;
    MODE_LINES
        .iter()
        .filter_map(|l| held.get(*l))
        .max()
        .copied()
}

impl Power {
    pub fn parse(said: &str) -> Power {
        let sections = power_sources(said);
        let named = |name: &str| {
            let found = sections.iter().find(|(n, _)| n == name);
            found.map(|(_, values)| values.clone())
        };
        Power {
            battery: named("Battery Power"),
            adapter: named("AC Power"),
        }
    }

    pub fn has_battery(&self) -> bool {
        self.battery.is_some()
    }

    pub fn on_battery(&self, name: &str) -> Result<Value, Cannot> {
        let battery = self
            .battery
            .as_ref()
            .ok_or_else(|| Cannot::Do("this Mac has no battery".into()))?;
        let minutes = battery.get(name).ok_or_else(|| {
            Cannot::Do(format!(
                "pmset has no {name} setting for the battery of this Mac"
            ))
        })?;
        Ok(Value::Integer((*minutes).into()))
    }

    pub fn modes(&self) -> Vec<(&'static str, i64)> {
        [("-b", &self.battery), ("-c", &self.adapter)]
            .into_iter()
            .filter_map(|(flag, source)| Some((flag, mode_of(source)?)))
            .collect()
    }

    pub fn low(&self) -> Result<Value, Cannot> {
        let missing = || Cannot::Do("pmset has no lowpowermode setting on this Mac".into());
        let of = |source: &Option<Source>| mode_of(source).map(|mode| mode == LOW);
        let (battery, adapter) = match (of(&self.battery), of(&self.adapter)) {
            (None, None) => return Err(missing()),
            (battery, adapter) if self.has_battery() => {
                (battery.unwrap_or(false), adapter.unwrap_or(false))
            }
            (_, adapter) => (adapter.unwrap_or(false), adapter.unwrap_or(false)),
        };
        let mode = match (battery, adapter) {
            (false, false) => "never",
            (true, true) => "always",
            (true, false) => "battery",
            (false, true) => "adapter",
        };
        Ok(Value::String(mode.into()))
    }

    pub fn meant(&self, mode: &str) -> String {
        match mode {
            "battery" if !self.has_battery() => "never",
            "adapter" if !self.has_battery() => "always",
            other => other,
        }
        .to_string()
    }
}
