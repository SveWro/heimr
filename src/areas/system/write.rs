use super::check::name_refusal;
use super::shells::{self, NewShell, Place, SHELLS};
use super::values::{is_off, is_on, text, Power, HIGH, LOW};
use super::{
    account, managed, managed_by, zone_is_automatic, zone_refusal, Cannot, Reader, AUTOMATIC,
    FIREWALL, SECTION,
};
use crate::areas::{Done, PutBack};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::names::Group;
use crate::output::shell_quote;
use crate::runner::{Rights, SUDO};
use anyhow::Result;
use plist::Value;

const QUICK: (u32, u64) = (8, 250);
const SLOW: (u32, u64) = (30, 500);

struct Step {
    args: Vec<String>,
    input: Option<Vec<u8>>,
}

struct Job<'e> {
    entry: &'e Entry,
    key: &'e str,
    wanted: &'e Val,
    steps: Vec<Step>,
}

fn step(args: &[&str]) -> Step {
    Step {
        args: args.iter().map(|a| a.to_string()).collect(),
        input: None,
    }
}

fn on_or_off(v: &Val) -> &'static str {
    match is_on(Some(v)) {
        true => "on",
        false => "off",
    }
}

fn power_modes(ctx: &Ctx) -> Vec<(&'static str, i64)> {
    let reader = Reader::new(ctx.sys);
    reader.power().map(Power::modes).unwrap_or_default()
}

fn low_power_steps(mode: &str, now: &[(&str, i64)]) -> Vec<Step> {
    let set = |source: &str, on: &str| step(&["/usr/bin/pmset", source, "lowpowermode", on]);
    let only = |on: &str, off: &str| {
        let mut steps = Vec::new();
        if !now.contains(&(off, HIGH)) {
            steps.push(set(off, "0"));
        }
        steps.push(set(on, "1"));
        steps
    };
    match mode {
        "always" => vec![set("-a", "1")],
        "battery" => only("-b", "-c"),
        "adapter" => only("-c", "-b"),
        _ if now.iter().any(|(_, mode)| *mode == HIGH) => {
            let low = now.iter().filter(|(_, mode)| *mode == LOW);
            low.map(|(source, _)| set(source, "0")).collect()
        }
        _ => vec![set("-a", "0")],
    }
}

fn high_power_note(mode: &str, now: &[(&str, i64)]) -> Option<String> {
    let ends = |source: &str| match mode {
        "always" => true,
        "battery" => source == "-b",
        "adapter" => source == "-c",
        _ => false,
    };
    let places: Vec<&str> = now
        .iter()
        .filter(|(source, mode)| *mode == HIGH && ends(source))
        .map(|(source, _)| match *source {
            "-b" => "on battery",
            _ => "on the power adapter",
        })
        .collect();
    (!places.is_empty()).then(|| {
        format!(
            "High Power Mode is switched off {}, and heimr cannot switch it on again; System Settings does that",
            places.join(" and ")
        )
    })
}

fn steps(ctx: &Ctx, key: &str, wanted: &Val) -> Vec<Step> {
    let word = text(Some(wanted)).unwrap_or_default();
    let minutes = || match wanted {
        Val::Plist(Value::Integer(n)) => n.to_string(),
        _ => String::new(),
    };
    match key {
        "computer_name" => vec![step(&["/usr/sbin/scutil", "--set", "ComputerName", word])],
        "local_hostname" => vec![step(&["/usr/sbin/scutil", "--set", "LocalHostName", word])],
        "firewall" => vec![step(&[FIREWALL, "--setglobalstate", on_or_off(wanted)])],
        "firewall_stealth" => vec![step(&[FIREWALL, "--setstealthmode", on_or_off(wanted)])],
        "shell" => {
            let me = account(ctx.sys);
            me.map(|me| step(&["/usr/bin/chsh", "-s", word, &me]))
                .into_iter()
                .collect()
        }
        "timezone" => vec![step(&["/usr/sbin/systemsetup", "-settimezone", word])],
        "battery_sleep" => vec![step(&["/usr/bin/pmset", "-b", "sleep", &minutes()])],
        "battery_display_sleep" => {
            vec![step(&["/usr/bin/pmset", "-b", "displaysleep", &minutes()])]
        }
        "low_power" => low_power_steps(word, &power_modes(ctx)),
        _ => Vec::new(),
    }
}

fn shown_step(step: &Step) -> String {
    let words: Vec<String> = step.args.iter().map(|w| shell_quote(w)).collect();
    words.join(" ")
}

fn in_words(key: &str, wanted: &Val) -> String {
    let switch = on_or_off(wanted);
    match key {
        "firewall" => format!("switch the firewall {switch}; "),
        "firewall_stealth" => format!("switch stealth mode {switch}; "),
        "shell" => "change the login shell; ".into(),
        _ => String::new(),
    }
}

pub fn describe(ctx: &Ctx, e: &Entry) -> String {
    let (EntryId::System(key), Some(wanted)) = (&e.id, &e.repo) else {
        return "?".into();
    };
    let commands: Vec<String> = steps(ctx, key, wanted)
        .iter()
        .map(|s| format!("sudo {}", shown_step(s)))
        .collect();
    let by_location = match key.as_str() {
        "timezone" if e.note.as_deref() == Some(AUTOMATIC) => format!("; {AUTOMATIC}"),
        _ => String::new(),
    };
    format!(
        "{}{}{by_location}",
        in_words(key, wanted),
        commands.join("; ")
    )
}

pub fn notes<'e>(ctx: &Ctx, entries: impl Iterator<Item = &'e Entry>) -> Vec<String> {
    entries.filter_map(|e| note_for(ctx, e)).collect()
}

fn note_for(ctx: &Ctx, e: &Entry) -> Option<String> {
    let EntryId::System(key) = &e.id else {
        return None;
    };
    let wanted = e.repo.as_ref();
    match key.as_str() {
        "firewall" if is_off(wanted) => {
            Some("the firewall is switched off, and this Mac then takes every connection from the network that a program on it waits for".into())
        }
        "firewall_stealth" if is_off(wanted) => {
            Some("stealth mode is switched off, and this Mac then answers a ping again".into())
        }
        "timezone" if e.note.as_deref() == Some(AUTOMATIC) => Some(format!(
            "{AUTOMATIC} and can change it again; System Settings, General, Date & Time switches that off"
        )),
        "low_power" => high_power_note(text(wanted)?, &power_modes(ctx)),
        "shell" => {
            let shell = text(wanted)?;
            let from = match text(e.mac.as_ref()) {
                Some(now) => format!(" and no longer {now}"),
                None => String::new(),
            };
            let list = match shells::place(ctx.sys, shell) {
                Place::Listed => String::new(),
                Place::Refused(why) => {
                    return Some(format!(
                        "the login shell changes only if this run brings the shell; {why}"
                    ))
                }
                Place::Homebrew => format!(
                    "; {shell} has to be added to {SHELLS} for that, and {}",
                    match ctx.new_shell {
                        NewShell::Ask => "heimr apply asks before it adds the line",
                        NewShell::Add => "heimr adds the line",
                        NewShell::Leave => "without --add-shell heimr leaves both unchanged",
                    }
                ),
            };
            Some(format!(
                "every new terminal window and SSH session of this account starts {shell}{from}{list}"
            ))
        }
        _ => None,
    }
}

fn job<'e>(ctx: &Ctx, e: &'e Entry) -> Result<std::result::Result<Job<'e>, String>> {
    let (EntryId::System(key), Some(wanted)) = (&e.id, &e.repo) else {
        return Ok(Err(format!("{}: nothing to write", e.label)));
    };
    let change = steps(ctx, key, wanted);
    if change.is_empty() && key == "shell" {
        return Ok(Err(format!(
            "{}: the name of this account (id -un) could not be read",
            e.label
        )));
    }
    let mut todo = Vec::new();
    let word = text(Some(wanted)).unwrap_or_default();
    match key.as_str() {
        "computer_name" => {
            let now = super::computer_name(ctx.sys);
            if let Some(why) = name_refusal(ctx, word, now.as_deref()) {
                return Ok(Err(format!("{}: {why}", e.label)));
            }
        }
        "shell" => match shells::place(ctx.sys, word) {
            Place::Listed => {}
            Place::Refused(why) => return Ok(Err(format!("{}: {why}", e.label))),
            Place::Homebrew if shells::may_add(ctx, word)? => {
                let mut add = step(&["/usr/bin/tee", "-a", SHELLS]);
                add.input = Some(shells::line_for(ctx.sys, word)?);
                todo.push(add);
            }
            Place::Homebrew => {
                return Ok(Err(format!(
                    "{}: {word} is not in {SHELLS}, so the login shell remains unchanged; `heimr apply {SECTION} shell --add-shell` in a terminal adds the line and changes the shell",
                    e.label
                )))
            }
        },
        _ => {}
    }
    todo.extend(change);
    Ok(Ok(Job {
        entry: e,
        key,
        wanted,
        steps: todo,
    }))
}

fn run_step(ctx: &Ctx, step: &Step) -> Result<crate::system::Output> {
    let mut args = vec!["-n"];
    args.extend(step.args.iter().map(String::as_str));
    match &step.input {
        Some(input) => ctx.sys.run_input(SUDO, &args, input),
        None => ctx.sys.run(SUDO, &args),
    }
}

fn first_line(said: &str) -> Option<&str> {
    said.lines().map(str::trim).find(|l| !l.is_empty())
}

fn run_steps(ctx: &Ctx, job: &Job) -> Result<(Vec<String>, Option<String>)> {
    let mut said = Vec::new();
    for step in &job.steps {
        let answer = run_step(ctx, step)?;
        if step.input.is_none() {
            let text = format!("{}\n{}", answer.stderr, answer.stdout_str());
            said.extend(first_line(&text).map(String::from));
        }
        if !answer.ok() {
            let why = first_line(&answer.stderr).or(said.last().map(String::as_str));
            return Ok((
                Vec::new(),
                Some(format!(
                    "{} failed (exit {}): {}",
                    shown_step(step),
                    answer.code,
                    why.unwrap_or("no reason given")
                )),
            ));
        }
        let shell = text(Some(job.wanted)).unwrap_or_default();
        if step.input.is_some() && !shells::listed(ctx.sys, shell) {
            let why = format!(
                "{SHELLS} still does not list {shell}, so the login shell remains unchanged"
            );
            return Ok((Vec::new(), Some(why)));
        }
    }
    Ok((said, None))
}

fn read_back(ctx: &Ctx, job: &Job, failed: bool) -> std::result::Result<Value, Cannot> {
    let (times, millis) = match (failed, job.key) {
        (true, _) => (1, 0),
        (false, "timezone") => SLOW,
        (false, _) => QUICK,
    };
    let mut now = Reader::new(ctx.sys).value(job.key);
    for _ in 1..times {
        if now.as_ref().is_ok_and(|v| is(v, job.wanted)) {
            break;
        }
        ctx.sys.pause(millis);
        now = Reader::new(ctx.sys).value(job.key);
    }
    now
}

fn is(now: &Value, wanted: &Val) -> bool {
    Val::Plist(now.clone()) == *wanted
}

fn run_job(ctx: &Ctx, job: &Job) -> Result<Option<String>> {
    let (said, failed) = run_steps(ctx, job)?;
    let now = read_back(ctx, job, failed.is_some());
    if now.as_ref().is_ok_and(|v| is(v, job.wanted)) {
        return Ok(None);
    }
    let mut why = failed.unwrap_or_else(|| {
        let has = match &now {
            Ok(v) => format!("still has {}", crate::secrets::veil::short(ctx, v)),
            Err(gone) => format!("does not report what it has now: {}", gone.why()),
        };
        let said = said.last().map(|s| format!(" ({s})")).unwrap_or_default();
        format!("the command ran, but this Mac {has}{said}")
    });
    if job.key == "timezone" && zone_is_automatic(ctx.sys) {
        why.push_str(&format!("; {AUTOMATIC} and may have changed it back"));
    }
    Ok(Some(format!("{}: {why}", job.entry.label)))
}

fn address_note(ctx: &Ctx, job: &Job) -> Option<String> {
    let was = text(job.entry.mac.as_ref()).filter(|_| job.key == "local_hostname")?;
    let address = ctx.config.ssh_for(&ctx.machine)?;
    let host = address
        .rsplit_once('@')
        .map_or(address.as_str(), |(_, h)| h);
    let old = format!("{was}.local");
    host.trim_end_matches('.')
        .eq_ignore_ascii_case(&old)
        .then(|| {
            format!(
                "{}: other Macs reach this one at {address}, the name it had until now; change ssh in {} to {}.local",
                job.entry.label,
                crate::ctx::CONFIG_FILE,
                text(Some(job.wanted)).unwrap_or_default()
            )
        })
}

pub fn apply_entries(ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
    let mut done = Done::default();
    if sel.is_empty() {
        return Ok(done);
    }
    if !ctx.terminal && ctx.password.is_none() {
        done.notes.push(format!(
            "{SECTION} settings need root; run `heimr apply {SECTION} --all` in a terminal"
        ));
        return Ok(done);
    }
    let mut jobs = Vec::new();
    for e in sel {
        match job(ctx, e)? {
            Ok(job) => jobs.push(job),
            Err(why) => done.notes.push(why),
        }
    }
    if jobs.is_empty() {
        return Ok(done);
    }
    let names: Vec<&str> = jobs.iter().map(|j| j.key).collect();
    let rights = Rights::ask(
        ctx,
        &format!(
            "changing {} of this Mac needs administrator rights",
            names.join(", ")
        ),
    );
    if !rights.held() {
        done.notes.push(format!(
            "{SECTION} settings need administrator rights, and none were given"
        ));
        return Ok(done);
    }
    for job in &jobs {
        let label = &job.entry.label;
        match run_job(ctx, job).unwrap_or_else(|e| Some(format!("{label}: {e:#}"))) {
            None => {
                done.keys.push(job.entry.key());
                done.notes.extend(address_note(ctx, job));
            }
            Some(why) => done.notes.push(why),
        }
    }
    Ok(done)
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let reader = Reader::new(ctx.sys);
    let with_the_name = |p: &&PutBack| {
        let mut entry = p.entry.clone();
        if entry.id == EntryId::System("local_hostname".into()) {
            entry.mac = reader.value("local_hostname").ok().map(Val::Plist);
        }
        entry
    };
    let entries: Vec<Entry> = sel.iter().map(with_the_name).collect();
    apply_entries(ctx, &entries.iter().collect::<Vec<_>>())
}

fn fits_back(key: &str, old: &Value) -> bool {
    let value = match old {
        Value::Boolean(on) => toml::Value::Boolean(*on),
        Value::Integer(n) => match n.as_signed() {
            Some(n) => toml::Value::Integer(n),
            None => return false,
        },
        Value::String(s) => toml::Value::String(s.clone()),
        _ => return false,
    };
    super::to_val(key, &value).is_ok()
}

pub fn undo_refusal(ctx: &Ctx, key: &str, old: Option<&Value>) -> Option<String> {
    let old = match old {
        Some(old) => old,
        None => return Some("this Mac had no value heimr could write back".into()),
    };
    if !fits_back(key, old) {
        return Some("the recorded value is not one heimr would write".into());
    }
    let word = old.as_string().unwrap_or_default();
    let refused = match key {
        "computer_name" => Some(format!(
            "heimr finds {} by the computer name, and under the name {word:?} this Mac would lose it; `heimr machine rename` changes the name in both places",
            Group::Machine.header(&ctx.machine)
        )),
        "shell" => match shells::place(ctx.sys, word) {
            Place::Listed => None,
            Place::Refused(why) => Some(why),
            Place::Homebrew => Some(format!("{word} is not in {SHELLS} any longer")),
        },
        _ => managed(ctx.sys, key)
            .map(managed_by)
            .or_else(|| zone_refusal(ctx.sys, key, &Val::Plist(old.clone()))),
    };
    let rights = ctx.terminal || ctx.password.is_some();
    refused.or_else(|| {
        (!rights).then(|| "changing it back needs administrator rights and a terminal".into())
    })
}
