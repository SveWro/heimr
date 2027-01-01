use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::login_password::{self, Verdict};
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::plistutil;
use crate::runner::SUDO;
use crate::system::{Output, System};
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, bail, Result};
use plist::{Dictionary, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};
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

const NO_SUCH_PROCESS: i32 = 3;
const STILL_STOPPING: i32 = 36;
const ALREADY_RUNNING: i32 = 37;
const NO_SUCH_SERVICE: i32 = 113;
const STOP_WAIT: Duration = Duration::from_secs(3);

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

pub(super) fn valid_user(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub fn takes(key: &str) -> &'static str {
    match key {
        "updates" => "install, download, notify or off",
        "auto_login" => "the short name of an account, or false",
        k if MINUTES.contains(&k) => "minutes from 0 (never) to 1440",
        _ => "true or false",
    }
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
            bail!(
                "headless updates = {}: use install, download, notify or off",
                plistutil::shown_toml(other)
            )
        }
        ("auto_login", toml::Value::Boolean(false)) => Ok(Val::Absent),
        ("auto_login", toml::Value::String(s)) if valid_user(s) => {
            Ok(Val::Plist(Value::String(s.clone())))
        }
        ("auto_login", other) => {
            bail!(
                "headless auto_login = {}: the short name of an account, or false",
                plistutil::shown_toml(other)
            )
        }
        (k, other) if KEYS.contains(&k) => bail!(
            "headless {k}: unexpected value {}",
            plistutil::shown_toml(other)
        ),
        (k, _) => bail!(
            "headless {k}: unknown setting; the known ones are {}",
            KEYS.join(", ")
        ),
    }
}

#[derive(Debug, Default, Clone)]
pub struct Seen {
    pub pmset: Option<BTreeMap<String, i64>>,
    pub power: Vec<(String, BTreeMap<String, i64>)>,
    pub services: Option<BTreeMap<String, bool>>,
    pub screen_loaded: Option<bool>,
    pub bluetooth: Option<Dictionary>,
    pub software_update: Option<Dictionary>,
    pub login: Option<Dictionary>,
    pub filevault: Option<bool>,
}

pub fn power_sources(text: &str) -> Vec<(String, BTreeMap<String, i64>)> {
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
    sections.retain(|(_, m)| !m.is_empty());
    sections
}

pub fn parse_pmset(text: &str) -> BTreeMap<String, i64> {
    let sections = power_sources(text);
    sections
        .iter()
        .find(|(name, _)| name == "AC Power")
        .or_else(|| sections.last())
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

pub(super) fn prefs(sys: &dyn System, domain: &str) -> Option<Dictionary> {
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
    let pmset = answered(sys, "pmset", &["-g", "custom"]);
    Seen {
        pmset: pmset.as_deref().map(parse_pmset),
        power: pmset.as_deref().map(power_sources).unwrap_or_default(),
        services: crate::launchd::ask(sys, &["print-disabled", "system"])
            .ok()
            .filter(Output::ok)
            .map(|o| parse_disabled(&o.stdout_str())),
        screen_loaded: is_loaded(sys, SCREEN),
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

pub fn flag(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Boolean(b) => Some(*b),
        Value::Integer(i) => i.as_signed().map(|n| n != 0),
        _ => None,
    }
}

const CHECKS_BY_DEFAULT: bool = true;

pub fn updates_of(d: &Dictionary) -> Option<&'static str> {
    let [check, download, install] = UPDATE_KEYS.map(|k| flag(d.get(k)));
    let check = if d.contains_key(UPDATE_KEYS[0]) {
        check?
    } else {
        CHECKS_BY_DEFAULT
    };
    match (check, download?, install?) {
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
            Ok(logged_in(d).map(|u| Val::Plist(Value::String(u.into()))))
        }
        other => Err(format!("unknown setting {other}")),
    }
}

pub fn could_not_read(seen: &Seen, key: &str) -> bool {
    let absent = seen.pmset.is_some() && PMSET.iter().any(|(k, _)| *k == key);
    !absent && on_mac(seen, key).is_err()
}

fn logged_in(login_window: &Dictionary) -> Option<&str> {
    let user = login_window.get("autoLoginUser")?.as_string()?;
    (!user.is_empty()).then_some(user)
}

fn half_switched(seen: &Seen) -> Option<&'static str> {
    let enabled = seen.services.as_ref()?.get(SCREEN).copied();
    match (enabled.unwrap_or(false), seen.screen_loaded?) {
        (false, true) => Some("switched off, but still running"),
        (true, false) => Some("switched on, but not running"),
        _ => None,
    }
}

pub const VAULT_ON: &str = "macOS does not log anyone in automatically while FileVault is on";

fn locked_by_vault(seen: &Seen, key: &str, repo: Option<&Val>) -> Option<String> {
    let user = repo.filter(|_| key == "auto_login").and_then(text_of);
    let locked = user.is_some() && seen.filevault == Some(true);
    locked.then(|| VAULT_ON.to_string())
}

fn entry(seen: &Seen, key: &str, repo: Option<Val>) -> Entry {
    let half = half_switched(seen).filter(|_| key == "screen_sharing");
    let (mac, why) = match (on_mac(seen, key), half) {
        (Ok(_), Some(_)) => (repo.as_ref().map(opposite), None),
        (Ok(mac), None) => (mac, None),
        (Err(why), _) => (None, Some(why)),
    };
    let vault = locked_by_vault(seen, key, repo.as_ref());
    Entry {
        id: EntryId::Headless(key.to_string()),
        label: format!("headless {key}"),
        display: None,
        repo,
        mac,
        needs_root: true,
        unreadable: why.as_ref().map(|_| Unreadable::Setting),
        note: why.or(half.map(String::from)).or(vault),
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

fn opposite(v: &Val) -> Val {
    Val::Plist(Value::Boolean(bool_word(v) == "off"))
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

const ALLOW_SCREEN: &str = "If Screen Sharing was never allowed on this Mac, macOS refuses every connection with \"Screen Sharing is not permitted\"; switch it off and on once in System Settings, General, Sharing.";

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

pub fn power_command(source: &str, name: &str, n: i64) -> Vec<String> {
    let flag = match source {
        "AC Power" => "-c",
        "Battery Power" => "-b",
        "UPS Power" => "-u",
        _ => "-a",
    };
    owned(&["/usr/bin/pmset", flag, name, &n.to_string()])
}

pub fn value_command(domain: &str, key: &str, had: &serde_json::Value) -> Vec<String> {
    let mut step = owned(&["/usr/bin/defaults", "write", domain, key]);
    match had {
        serde_json::Value::Bool(b) => step.extend(owned(&["-bool", word(*b)])),
        serde_json::Value::Number(n) => step.extend(owned(&["-int", &n.to_string()])),
        serde_json::Value::String(s) => step.extend(owned(&["-string", s])),
        _ => step[1] = "delete".into(),
    }
    step
}

fn follows(ctx: &Ctx, step: &[String], answer: &Output) -> bool {
    let wanted = match step.get(1).map(String::as_str) {
        Some("bootstrap") => true,
        Some("bootout") => false,
        _ => return false,
    };
    let harmless = if wanted {
        answer.code == ALREADY_RUNNING
    } else {
        matches!(answer.code, NO_SUCH_PROCESS | STILL_STOPPING)
    };
    if answer.code == STILL_STOPPING && !wanted {
        wait_until_stopped(ctx.sys);
    }
    harmless || is_loaded(ctx.sys, SCREEN) == Some(wanted)
}

fn wait_until_stopped(sys: &dyn System) {
    let start = Instant::now();
    while is_loaded(sys, SCREEN) == Some(true) && start.elapsed() < STOP_WAIT {
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn is_loaded(sys: &dyn System, service: &str) -> Option<bool> {
    let answer = crate::launchd::ask(sys, &["print", &format!("system/{service}")]).ok()?;
    match answer.code {
        0 => Some(true),
        NO_SUCH_SERVICE => Some(false),
        _ => None,
    }
}

pub const ASKS_FOR_A_PASSWORD: &str = "headless auto_login asks for the password of that account; run heimr apply headless --all in a terminal at the screen of that Mac, outside tmux";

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
        return Some(ASKS_FOR_A_PASSWORD.into());
    }
    if key == "auto_login" && text_of(repo).is_some() && seen.filevault != Some(false) {
        return Some(match seen.filevault {
            Some(true) => format!("headless auto_login is left out because {VAULT_ON}"),
            _ => "headless auto_login is left out because fdesetup isactive gave no answer, so heimr cannot determine whether FileVault is off".into(),
        });
    }
    if key == "auto_login" && text_of(repo).is_some() && login_password::is_refused_here(ctx.sys) {
        let far = ctx.sys.env_var("SSH_CONNECTION").is_some();
        let listed = ctx.desired.headless.get(key).and_then(toml::Value::as_str);
        let command = if far && listed == text_of(repo) {
            "heimr apply headless --all"
        } else {
            "the same command"
        };
        return Some(format!("headless auto_login is left out here, because heimr needs a terminal at the screen of this Mac for it, outside tmux; run {command} there"));
    }
    None
}

fn asks_itself(key: &str, step: &[String]) -> bool {
    key == "auto_login" && step.iter().any(|s| s == "set")
}

fn run_step(ctx: &Ctx, key: &str, step: &[String]) -> Result<Output> {
    let mut args: Vec<&str> = Vec::new();
    let interactive = asks_itself(key, step);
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

pub struct Job {
    pub key: String,
    pub steps: Vec<Vec<String>>,
}

const FULL_DISK_ACCESS: &str = "Full Disk Access";

fn run_job(ctx: &Ctx, job: &Job) -> Result<Option<String>> {
    let key = job.key.as_str();
    for step in &job.steps {
        let answer = run_step(ctx, key, step)?;
        let said = format!("{}\n{}", answer.stderr, answer.stdout_str());
        let locked_out = said.contains(FULL_DISK_ACCESS);
        if !locked_out && (answer.ok() || follows(ctx, step, &answer)) {
            continue;
        }
        if asks_itself(key, step) {
            return Ok(Some(format!(
                "headless {key}: {} failed (exit {}); the reason is in the output above",
                step.join(" "),
                answer.code
            )));
        }
        let mut lines = said.lines().map(str::trim).filter(|l| !l.is_empty());
        let why = if locked_out {
            lines.find(|l| l.contains(FULL_DISK_ACCESS))
        } else {
            lines.next()
        }
        .unwrap_or("no reason given");
        let hint = if locked_out {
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

fn account(job: &Job) -> Option<&str> {
    let set = job.steps.iter().find(|step| asks_itself(&job.key, step))?;
    let at = set.iter().position(|word| word == "-userName")?;
    set.get(at + 1).map(String::as_str)
}

fn forget_login(ctx: &Ctx, seen: &Seen, why: &str, next: &str) -> Result<String> {
    let mut off = true;
    for step in auto_login_steps(None) {
        off &= run_step(ctx, "auto_login", &step)?.ok();
    }
    let before = on_mac(seen, "auto_login").ok().flatten();
    let now = match before.as_ref().and_then(text_of) {
        _ if !off => "and automatic login could not be switched off again; `sudo sysadminctl -autologin off` does that".to_string(),
        Some(earlier) => format!("so automatic login is off now, also for {earlier}, who was logged in automatically until now; {next}"),
        None => format!("so automatic login is off again; {next}"),
    };
    Ok(format!("headless auto_login: {why}, {now}"))
}

fn login_window_now(sys: &dyn System) -> Option<Dictionary> {
    let text = answered(sys, "defaults", &["export", LOGIN_WINDOW, "-"])?;
    plistutil::try_parse_dict(text.as_bytes()).filter(|d| !d.is_empty())
}

fn login_as_it_was(ctx: &Ctx, seen: &Seen, user: &str) -> Option<String> {
    let earlier = seen.login.as_ref().map(logged_in);
    if earlier == Some(None) {
        return None;
    }
    let Some(now) = login_window_now(ctx.sys) else {
        return Some(format!("headless auto_login: macOS did not store the password, and heimr could not read which account it logs in now, so automatic login remains on; check it in System Settings, Users & Groups, before the next restart, and {AT_THE_SCREEN}"));
    };
    let now = logged_in(&now)?;
    let same = now != user && earlier.is_none_or(|earlier| earlier == Some(now));
    let kept = if login_password::is_there(ctx.sys) {
        format!("macOS did not store the password, so nothing changed, and {now} is still logged in automatically")
    } else {
        format!("macOS did not store the password of {user}, so nothing changed; {now} is still the account for automatic login, without a stored password as before")
    };
    same.then(|| format!("headless auto_login: {kept}; {AT_THE_SCREEN}"))
}

const AT_THE_SCREEN: &str =
    "run the same command in a terminal at the screen of this Mac, outside tmux";

fn run_checked(ctx: &Ctx, seen: &Seen, job: &Job, done: &mut Done) -> Result<Option<String>> {
    let Some(user) = account(job) else {
        return run_job(ctx, job);
    };
    let before = login_password::held(ctx.sys);
    if let Some(failed) = run_job(ctx, job)? {
        return Ok(Some(failed));
    }
    let verdict = login_password::judge(ctx.sys, user, &before);
    if verdict == Verdict::Untouched {
        if let Some(kept) = login_as_it_was(ctx, seen, user) {
            return Ok(Some(kept));
        }
    }
    let (why, next) = match verdict {
        Verdict::Right => return Ok(None),
        Verdict::Unknown => {
            done.notes.push(unchecked_login(user));
            return Ok(None);
        }
        Verdict::Wrong => (
            format!("that was not the password of {user}"),
            "the same command asks again",
        ),
        Verdict::NotStored | Verdict::Untouched => (
            "macOS did not store the password".to_string(),
            AT_THE_SCREEN,
        ),
    };
    forget_login(ctx, seen, &why, next).map(Some)
}

fn unchecked_login(user: &str) -> String {
    format!("headless auto_login: automatic login for {user} is on, but heimr could not check the password that was entered; if it was wrong, the Mac stops at the login window after a restart")
}

pub fn apply_entries(ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
    apply_with(ctx, sel, Vec::new())
}

pub fn apply_with(ctx: &Ctx, sel: &[&Entry], more: Vec<Job>) -> Result<Done> {
    let mut done = Done::default();
    if sel.is_empty() && more.is_empty() {
        return Ok(done);
    }
    let seen = read(ctx.sys);
    let mut jobs: Vec<Job> = Vec::new();
    for e in sel {
        if let Some(why) = refusal(ctx, &seen, e) {
            done.notes.push(why);
            continue;
        }
        if let (EntryId::Headless(key), Some(repo)) = (&e.id, &e.repo) {
            jobs.push(Job {
                key: key.clone(),
                steps: commands_for(key, repo),
            });
        }
    }
    jobs.extend(more);
    if jobs.is_empty() {
        return Ok(done);
    }
    if !ctx.terminal && ctx.password.is_none() {
        done.notes.push(
            "headless settings need root; run `heimr apply headless --all` in a terminal".into(),
        );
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
    for job in &jobs {
        match run_checked(ctx, &seen, job, &mut done)? {
            None => {
                done.keys.push(EntryId::Headless(job.key.clone()).key());
                if job.steps == screen_steps(true) {
                    done.followups.push(FollowUp::Note(ALLOW_SCREEN.into()));
                }
            }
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
            if let Some(note) = e.note.as_ref().filter(|n| *n != VAULT_ON) {
                done.notes.push(format!(
                    "{}: {note}; left as is, `heimr apply headless --all` applies what the repository specifies",
                    e.label
                ));
                continue;
            }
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
