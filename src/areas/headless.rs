use crate::areas::{self, Area, AreaKind, Done};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::runner::SUDO;
use crate::system::{Output, System};
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, bail, Result};
use plist::{Dictionary, Value};
use std::collections::BTreeMap;
use std::path::Path;
use toml_edit::{DocumentMut, TableLike};

pub struct Headless;

pub const KEYS: [&str; 10] = [
    "sleep",
    "display_sleep",
    "disk_sleep",
    "wake_on_network",
    "restart_after_power_loss",
    "remote_login",
    "screen_sharing",
    "bluetooth_assistant",
    "updates",
    "auto_login",
];

pub const PMSET: [(&str, &str); 5] = [
    ("sleep", "sleep"),
    ("display_sleep", "displaysleep"),
    ("disk_sleep", "disksleep"),
    ("wake_on_network", "womp"),
    ("restart_after_power_loss", "autorestart"),
];

const MINUTES: [&str; 3] = ["sleep", "display_sleep", "disk_sleep"];
const SWITCHES: [&str; 5] = [
    "wake_on_network",
    "restart_after_power_loss",
    "remote_login",
    "screen_sharing",
    "bluetooth_assistant",
];
pub const UPDATES: [&str; 4] = ["install", "download", "notify", "off"];
pub const SSHD: &str = "com.openssh.sshd";
pub const SCREEN: &str = "com.apple.screensharing";
pub const SCREEN_PLIST: &str = "/System/Library/LaunchDaemons/com.apple.screensharing.plist";
pub const BLUETOOTH: &str = "/Library/Preferences/com.apple.Bluetooth";
pub const SOFTWARE_UPDATE: &str = "/Library/Preferences/com.apple.SoftwareUpdate";
pub const LOGIN_WINDOW: &str = "/Library/Preferences/com.apple.loginwindow";
pub const SEEK: [&str; 2] = [
    "BluetoothAutoSeekKeyboard",
    "BluetoothAutoSeekPointingDevice",
];
pub const UPDATE_KEYS: [&str; 3] = [
    "AutomaticCheckEnabled",
    "AutomaticDownload",
    "AutomaticallyInstallMacOSUpdates",
];

fn valid_user(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub fn to_val(key: &str, v: &toml::Value) -> Result<Val> {
    match (key, v) {
        (k, toml::Value::Integer(i)) if MINUTES.contains(&k) => {
            if !(0..=1440).contains(i) {
                bail!("headless {k} = {i}: minutes from 0 (never) to 1440");
            }
            Ok(Val::Plist(Value::Integer((*i).into())))
        }
        (k, toml::Value::Boolean(b)) if SWITCHES.contains(&k) => Ok(Val::Plist(Value::Boolean(*b))),
        ("updates", toml::Value::String(s)) if UPDATES.contains(&s.as_str()) => {
            Ok(Val::Plist(Value::String(s.clone())))
        }
        ("updates", other) => {
            bail!("headless updates = {other}: use install, download, notify or off")
        }
        ("auto_login", toml::Value::Boolean(false)) => Ok(Val::Absent),
        ("auto_login", toml::Value::String(s)) if valid_user(s) => {
            Ok(Val::Plist(Value::String(s.clone())))
        }
        ("auto_login", other) => {
            bail!("headless auto_login = {other}: the short name of an account, or false")
        }
        (k, other) if KEYS.contains(&k) => bail!("headless {k}: unexpected value {other}"),
        (k, _) => bail!(
            "headless {k}: unknown setting; heimr knows {}",
            KEYS.join(", ")
        ),
    }
}

#[derive(Debug, Default, Clone)]
pub struct Seen {
    pub pmset: Option<BTreeMap<String, i64>>,
    pub services: Option<BTreeMap<String, bool>>,
    pub bluetooth: Option<Dictionary>,
    pub software_update: Option<Dictionary>,
    pub login: Option<Dictionary>,
    pub filevault: Option<bool>,
}

pub fn parse_pmset(text: &str) -> BTreeMap<String, i64> {
    let mut sections: Vec<(String, BTreeMap<String, i64>)> = vec![(String::new(), BTreeMap::new())];
    for line in text.lines() {
        if !line.starts_with([' ', '\t']) && line.trim_end().ends_with(':') {
            let name = line.trim().trim_end_matches(':').to_string();
            sections.push((name, BTreeMap::new()));
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(key), Some(value)) = (words.next(), words.next()) else {
            continue;
        };
        if let (Ok(n), Some(last)) = (value.parse::<i64>(), sections.last_mut()) {
            last.1.insert(key.to_string(), n);
        }
    }
    sections
        .iter()
        .find(|(name, _)| name == "AC Power")
        .or_else(|| sections.iter().rev().find(|(_, m)| !m.is_empty()))
        .map(|(_, m)| m.clone())
        .unwrap_or_default()
}

pub fn parse_disabled(text: &str) -> BTreeMap<String, bool> {
    text.lines()
        .filter_map(|l| {
            let (name, state) = l.trim().split_once("=>")?;
            let on = match state.trim() {
                "enabled" | "false" => true,
                "disabled" | "true" => false,
                _ => return None,
            };
            Some((name.trim().trim_matches('"').to_string(), on))
        })
        .collect()
}

fn prefs(sys: &dyn System, domain: &str) -> Option<Dictionary> {
    match sys.read(Path::new(&format!("{domain}.plist"))) {
        Ok(Some(bytes)) => crate::plistutil::try_parse_dict(&bytes),
        Ok(None) => Some(Dictionary::new()),
        Err(_) => None,
    }
}

fn answered(sys: &dyn System, cmd: &str, args: &[&str]) -> Option<String> {
    sys.run(cmd, args)
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str())
}

pub fn read(sys: &dyn System) -> Seen {
    Seen {
        pmset: answered(sys, "pmset", &["-g", "custom"]).map(|t| parse_pmset(&t)),
        services: answered(sys, "launchctl", &["print-disabled", "system"])
            .map(|t| parse_disabled(&t)),
        bluetooth: prefs(sys, BLUETOOTH),
        software_update: prefs(sys, SOFTWARE_UPDATE),
        login: prefs(sys, LOGIN_WINDOW),
        filevault: sys.run("fdesetup", &["isactive"]).ok().and_then(|o| {
            match o.stdout_str().trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }
        }),
    }
}

fn flag(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Boolean(b) => Some(*b),
        Value::Integer(i) => i.as_signed().map(|n| n != 0),
        _ => None,
    }
}

pub fn updates_of(d: &Dictionary) -> Option<&'static str> {
    let [check, download, install] = UPDATE_KEYS.map(|k| flag(d.get(k)));
    match (check?, download?, install?) {
        (true, true, true) => Some("install"),
        (true, true, false) => Some("download"),
        (true, false, false) => Some("notify"),
        (false, false, false) => Some("off"),
        _ => None,
    }
}

fn pmset_value(seen: &Seen, key: &str, name: &str) -> Result<Option<Val>, String> {
    let n = seen
        .pmset
        .as_ref()
        .ok_or_else(|| "pmset -g custom could not be read".to_string())?
        .get(name)
        .ok_or_else(|| format!("pmset on this Mac has no {name} setting"))?;
    Ok(Some(Val::Plist(if MINUTES.contains(&key) {
        Value::Integer((*n).into())
    } else {
        Value::Boolean(*n != 0)
    })))
}

pub fn on_mac(seen: &Seen, key: &str) -> Result<Option<Val>, String> {
    if let Some((_, name)) = PMSET.iter().find(|(k, _)| *k == key) {
        return pmset_value(seen, key, name);
    }
    let unread = |what: &str| format!("{what} could not be read");
    match key {
        "remote_login" | "screen_sharing" => {
            let services = seen
                .services
                .as_ref()
                .ok_or_else(|| unread("launchctl print-disabled system"))?;
            let name = if key == "remote_login" { SSHD } else { SCREEN };
            let on = services.get(name).copied().unwrap_or(false);
            Ok(Some(Val::Plist(Value::Boolean(on))))
        }
        "bluetooth_assistant" => {
            let d = seen.bluetooth.as_ref().ok_or_else(|| unread(BLUETOOTH))?;
            let off = SEEK.iter().all(|k| flag(d.get(k)) == Some(false));
            Ok(Some(Val::Plist(Value::Boolean(!off))))
        }
        "updates" => {
            let d = seen
                .software_update
                .as_ref()
                .ok_or_else(|| unread(SOFTWARE_UPDATE))?;
            Ok(updates_of(d).map(|u| Val::Plist(Value::String(u.into()))))
        }
        "auto_login" => {
            let d = seen.login.as_ref().ok_or_else(|| unread(LOGIN_WINDOW))?;
            Ok(match d.get("autoLoginUser") {
                Some(Value::String(u)) if !u.is_empty() => {
                    Some(Val::Plist(Value::String(u.clone())))
                }
                _ => None,
            })
        }
        other => Err(format!("unknown setting {other}")),
    }
}

fn entry(seen: &Seen, key: &str, repo: Option<Val>) -> Entry {
    let (mac, why) = match on_mac(seen, key) {
        Ok(mac) => (mac, None),
        Err(why) => (None, Some(why)),
    };
    Entry {
        id: EntryId::Headless(key.to_string()),
        label: format!("headless {key}"),
        display: None,
        repo,
        mac,
        needs_root: true,
        unreadable: why.as_ref().map(|_| Unreadable::Setting),
        note: why,
        versions: None,
    }
}

pub fn entries_for(sys: &dyn System, wanted: &BTreeMap<String, toml::Value>) -> Result<Vec<Entry>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let seen = read(sys);
    let mut out = Vec::new();
    for (key, tv) in wanted {
        if !KEYS.contains(&key.as_str()) {
            crate::ui::warn(&format!("headless: unknown setting {key:?}, skipped"));
            continue;
        }
        out.push(entry(&seen, key, Some(to_val(key, tv)?)));
    }
    Ok(out)
}

fn has_key(t: &dyn TableLike, key: &str) -> bool {
    tomlutil::nested_ref(t, &["headless"])
        .map(|a| a.contains_key(key))
        .unwrap_or(false)
}

fn bool_word(v: &Val) -> &'static str {
    match v {
        Val::Plist(Value::Boolean(true)) => "on",
        _ => "off",
    }
}

fn number(v: &Val) -> i64 {
    match v {
        Val::Plist(Value::Integer(i)) => i.as_signed().unwrap_or(0),
        Val::Plist(Value::Boolean(b)) => i64::from(*b),
        _ => 0,
    }
}

fn text_of(v: &Val) -> Option<&str> {
    match v {
        Val::Plist(Value::String(s)) => Some(s),
        _ => None,
    }
}

pub fn update_flags(mode: &str) -> [bool; 3] {
    match mode {
        "install" => [true, true, true],
        "download" => [true, true, false],
        "notify" => [true, false, false],
        _ => [false, false, false],
    }
}

fn owned(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn word(on: bool) -> &'static str {
    if on {
        "true"
    } else {
        "false"
    }
}

fn writes(domain: &str, keys: &[&str], values: &[bool]) -> Vec<Vec<String>> {
    keys.iter()
        .zip(values)
        .map(|(k, on)| owned(&["/usr/bin/defaults", "write", domain, k, "-bool", word(*on)]))
        .collect()
}

fn screen_steps(on: bool) -> Vec<Vec<String>> {
    let target = format!("system/{SCREEN}");
    if on {
        vec![
            owned(&["/bin/launchctl", "enable", &target]),
            owned(&["/bin/launchctl", "bootstrap", "system", SCREEN_PLIST]),
        ]
    } else {
        vec![
            owned(&["/bin/launchctl", "disable", &target]),
            owned(&["/bin/launchctl", "bootout", &target]),
        ]
    }
}

fn auto_login_steps(user: Option<&str>) -> Vec<Vec<String>> {
    match user {
        Some(user) => vec![owned(&[
            "/usr/sbin/sysadminctl",
            "-autologin",
            "set",
            "-userName",
            user,
            "-password",
            "-",
        ])],
        None => vec![owned(&["/usr/sbin/sysadminctl", "-autologin", "off"])],
    }
}

pub fn commands_for(key: &str, repo: &Val) -> Vec<Vec<String>> {
    if let Some((_, name)) = PMSET.iter().find(|(k, _)| *k == key) {
        let value = number(repo).to_string();
        return vec![owned(&["/usr/bin/pmset", "-a", name, &value])];
    }
    let on = bool_word(repo) == "on";
    match key {
        "remote_login" => vec![owned(&[
            "/usr/sbin/systemsetup",
            "-f",
            "-setremotelogin",
            bool_word(repo),
        ])],
        "screen_sharing" => screen_steps(on),
        "bluetooth_assistant" => writes(BLUETOOTH, &SEEK, &[on, on]),
        "updates" => writes(
            SOFTWARE_UPDATE,
            &UPDATE_KEYS,
            &update_flags(text_of(repo).unwrap_or("off")),
        ),
        "auto_login" => auto_login_steps(text_of(repo)),
        _ => Vec::new(),
    }
}

fn tolerated(key: &str, step: &[String], answer: &Output) -> bool {
    key == "screen_sharing"
        && matches!(
            step.get(1).map(String::as_str),
            Some("bootstrap" | "bootout")
        )
        && answer.code != 0
}

fn refusal(ctx: &Ctx, seen: &Seen, e: &Entry) -> Option<String> {
    let EntryId::Headless(key) = &e.id else {
        return Some("not a headless setting".into());
    };
    let repo = e.repo.as_ref()?;
    if key == "remote_login"
        && bool_word(repo) == "off"
        && ctx.sys.env_var("SSH_CONNECTION").is_some()
    {
        return Some("headless remote_login = false is left out over SSH, because it would end the connection it runs in; switch it off at the Mac".into());
    }
    if key == "auto_login" && text_of(repo).is_some() && !ctx.terminal {
        return Some("headless auto_login asks for the password of that account and needs a terminal; run heimr apply headless in one, or heimr fleet apply --ssh --sudo each --yes, which opens a terminal session on every Mac".into());
    }
    if key == "auto_login" && text_of(repo).is_some() && seen.filevault != Some(false) {
        return Some(match seen.filevault {
            Some(true) => "headless auto_login is left out because macOS does not log anyone in automatically while FileVault is on".into(),
            _ => "headless auto_login is left out because fdesetup isactive gave no answer, so heimr cannot tell whether FileVault is off".into(),
        });
    }
    None
}

fn run_step(ctx: &Ctx, key: &str, step: &[String]) -> Result<Output> {
    let mut args: Vec<&str> = Vec::new();
    let interactive = key == "auto_login" && step.iter().any(|s| s == "set");
    if !interactive {
        args.push("-n");
    }
    args.extend(step.iter().map(String::as_str));
    if interactive {
        let code = ctx.sys.run_inherit(SUDO, &args)?;
        return Ok(Output {
            code,
            stdout: Vec::new(),
            stderr: String::new(),
        });
    }
    ctx.sys.run(SUDO, &args)
}

fn apply_one(ctx: &Ctx, key: &str, repo: &Val) -> Result<Option<String>> {
    for step in commands_for(key, repo) {
        let answer = run_step(ctx, key, &step)?;
        if answer.ok() || tolerated(key, &step, &answer) {
            continue;
        }
        let why = answer
            .stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("no reason given")
            .to_string();
        let hint = if why.contains("Full Disk Access") {
            "; give the terminal Full Disk Access in System Settings, Privacy & Security, or switch it in System Settings, General, Sharing"
        } else {
            ""
        };
        return Ok(Some(format!(
            "headless {key}: {} failed (exit {}): {why}{hint}",
            step.join(" "),
            answer.code
        )));
    }
    Ok(None)
}

pub fn apply_entries(ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
    let mut done = Done::default();
    if sel.is_empty() {
        return Ok(done);
    }
    if !ctx.terminal && ctx.password.is_none() {
        done.notes
            .push("headless settings need root; run `heimr apply headless` in a terminal".into());
        return Ok(done);
    }
    let seen = read(ctx.sys);
    let doable: Vec<&&Entry> = sel
        .iter()
        .filter(|e| match refusal(ctx, &seen, e) {
            Some(why) => {
                done.notes.push(why);
                false
            }
            None => true,
        })
        .collect();
    if doable.is_empty() {
        return Ok(done);
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "settings for a Mac without a display need administrator rights",
    );
    if !rights.held() {
        done.notes
            .push("headless settings need administrator rights, and none were given".into());
        return Ok(done);
    }
    for e in doable {
        let (EntryId::Headless(key), Some(repo)) = (&e.id, &e.repo) else {
            continue;
        };
        match apply_one(ctx, key, repo)? {
            None => done.keys.push(e.key()),
            Some(note) => done.notes.push(note),
        }
    }
    Ok(done)
}

pub fn to_toml_value(key: &str, mac: Option<&Val>) -> Option<toml::Value> {
    match (key, mac) {
        ("auto_login", None) => Some(toml::Value::Boolean(false)),
        (_, Some(Val::Plist(Value::Integer(i)))) => i.as_signed().map(toml::Value::Integer),
        (_, Some(Val::Plist(Value::Boolean(b)))) => Some(toml::Value::Boolean(*b)),
        (_, Some(Val::Plist(Value::String(s)))) => Some(toml::Value::String(s.clone())),
        _ => None,
    }
}

fn to_toml(key: &str, mac: Option<&Val>) -> Option<toml_edit::Value> {
    Some(match to_toml_value(key, mac)? {
        toml::Value::Integer(i) => toml_edit::Value::from(i),
        toml::Value::Boolean(b) => toml_edit::Value::from(b),
        toml::Value::String(s) => toml_edit::Value::from(s),
        _ => return None,
    })
}

impl Area for Headless {
    fn kind(&self) -> AreaKind {
        AreaKind::Headless
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        entries_for(ctx.sys, &ctx.desired.headless)
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        let (EntryId::Headless(key), Some(repo)) = (&e.id, &e.repo) else {
            return "?".into();
        };
        commands_for(key, repo)
            .iter()
            .map(|step| {
                let words: Vec<String> = step.iter().map(|w| shell_quote(w)).collect();
                format!("sudo {}", words.join(" "))
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        apply_entries(ctx, sel)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::Headless(key) = &e.id else {
            return None;
        };
        Some(areas::place(ctx, doc, to, &|t| has_key(t, key)))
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
            let EntryId::Headless(key) = &e.id else {
                continue;
            };
            let Some(v) = to_toml(key, e.mac.as_ref()) else {
                done.notes.push(format!(
                    "{}: the Mac's value has no form heimr can store; left as is",
                    e.label
                ));
                continue;
            };
            let layer = areas::place(ctx, doc, to, &|t| has_key(t, key));
            let lt = tomlutil::layer_table_mut(doc, &layer, true)
                .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
            let at = tomlutil::nested_mut(lt, &["headless"], true)
                .ok_or_else(|| anyhow!("[headless] is not a table"))?;
            tomlutil::put(at, key, toml_edit::Item::Value(v));
            let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
                tomlutil::remove_key(t, &["headless"], key)
            });
            let others = areas::elsewhere(ctx, doc, &|t| has_key(t, key));
            done.notes.extend(areas::layering_notes(
                ctx, &e.label, &layer, &cleared, &others,
            ));
            done.keys.push(e.key());
        }
        Ok(done)
    }
}
