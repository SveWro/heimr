use crate::ctx::Ctx;
use crate::fleet::{check_target, host_key_why, refuse_unknown, remote_error, ssh_args, targets};
use crate::output::{n, shell_quote};
use crate::ui::{self, Mark};
use anyhow::Result;

pub const UNLOCK_HOSTS: &str = ".ssh/known_hosts.heimr-unlock";
pub const LOOK: &str = "/bin/sh -c 'stat -f %Su /dev/console; if test -f /Library/LaunchDaemons/dev.heimr.background.plist; then echo background; fi'";
pub const GOES: &str = "Shutdown NOW!";
pub const RESTART: &str = "if fdesetup isactive > /dev/null 2>&1 && [ \"$(fdesetup supportsauthrestart)\" = true ]; then sudo fdesetup authrestart && echo 'Shutdown NOW!'; else sudo shutdown -r now; fi";
pub const RUNS: &str = "The Mac is running.";
const OPENED: &str = "System successfully unlocked";
const CHANGED_KEY: &str = "REMOTE HOST IDENTIFICATION HAS CHANGED";
const NO_HOST_KEY: &str = "Host key verification failed";
const REFUSED: &str = "Permission denied (";
pub const RESTART_WAIT: u64 = 600;
const STEP_MS: u64 = 5000;
const SETTLED_AFTER: u64 = 60;

struct Mac {
    name: String,
    target: String,
}

fn macs(ctx: &Ctx, only: Option<&str>) -> (Vec<Mac>, usize) {
    let mut out = Vec::new();
    let mut bad = 0;
    for (name, ssh) in targets(ctx, only) {
        if name == ctx.machine {
            ui::mark(
                Mark::Skip,
                &format!("{name}  {}", ui::out().dim("this Mac")),
            );
            continue;
        }
        let Some(target) = ssh else {
            ui::mark(
                Mark::Warn,
                &format!("{name}  {}", ui::out().dim("no SSH address, left out")),
            );
            continue;
        };
        if let Err(e) = check_target(&target) {
            ui::mark(Mark::Fail, &format!("{name}  {e}"));
            bad += 1;
            continue;
        }
        out.push(Mac { name, target });
    }
    (out, bad)
}

pub fn unlock_alias(machine: &str) -> String {
    let readable: String = machine
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let sum = crate::areas::files::sha256(machine.as_bytes());
    format!("heimr-unlock-{readable}-{}", &sum[..8])
}

fn renamed_hosts(ctx: &Ctx, old: &str, new: &str) -> Result<Option<String>> {
    let Some(bytes) = ctx.sys.read(&ctx.home.join(UNLOCK_HOSTS))? else {
        return Ok(None);
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    let (before, after) = (unlock_alias(old), unlock_alias(new));
    let named = |line: &str| line.split(' ').next() == Some(before.as_str());
    if before == after || !text.lines().any(named) {
        return Ok(None);
    }
    let lines = text.lines().map(|line| match line.strip_prefix(&before) {
        Some(rest) if named(line) => format!("{after}{rest}\n"),
        _ => format!("{line}\n"),
    });
    Ok(Some(lines.collect()))
}

pub fn unlocks(ctx: &Ctx, old: &str, new: &str) -> Result<bool> {
    Ok(renamed_hosts(ctx, old, new)?.is_some())
}

pub fn rename_unlock_host(ctx: &Ctx, old: &str, new: &str) -> Result<()> {
    match renamed_hosts(ctx, old, new)? {
        Some(text) => {
            let path = ctx.home.join(UNLOCK_HOSTS);
            ctx.sys.write(&path, text.as_bytes(), None)
        }
        None => Ok(()),
    }
}

fn hosts_without(ctx: &Ctx, machine: &str) -> Result<Option<String>> {
    let bytes = ctx.sys.read(&ctx.home.join(UNLOCK_HOSTS))?;
    let Some(text) = bytes.and_then(|b| String::from_utf8(b).ok()) else {
        return Ok(None);
    };
    let alias = unlock_alias(machine);
    let other = |line: &&str| line.split(' ').next() != Some(alias.as_str());
    let kept: String = text.split_inclusive('\n').filter(other).collect();
    Ok((kept != text).then_some(kept))
}

pub fn knows_unlock_host(ctx: &Ctx, machine: &str) -> Result<bool> {
    Ok(hosts_without(ctx, machine)?.is_some())
}

pub fn forget_unlock_host(ctx: &Ctx, machine: &str) -> Result<bool> {
    let Some(kept) = hosts_without(ctx, machine)? else {
        return Ok(false);
    };
    let path = ctx.home.join(UNLOCK_HOSTS);
    ctx.sys.write(&path, kept.as_bytes(), None)?;
    Ok(true)
}

pub fn unlock_args(ctx: &Ctx, machine: &str, target: &str) -> Vec<String> {
    let hosts = ctx.home.join(UNLOCK_HOSTS);
    [
        "-o",
        "PubkeyAuthentication=no",
        "-o",
        "PreferredAuthentications=keyboard-interactive,password",
        "-o",
        &format!("UserKnownHostsFile={}", hosts.display()),
        "-o",
        &format!("HostKeyAlias={}", unlock_alias(machine)),
        "-o",
        "StrictHostKeyChecking=ask",
        "-o",
        "ConnectTimeout=10",
        target,
        "--",
        &format!("echo {}", shell_quote(RUNS)),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

enum Look {
    Up(String),
    Refused(Refusal),
    Dropped(String),
    Closed(String),
    Away(String),
}

#[derive(Clone, Copy)]
enum Refusal {
    NoKey,
    NoPassword,
    TooManyKeys,
}

impl Refusal {
    fn what(self) -> &'static str {
        match self {
            Refusal::NoKey => "does not accept this Mac's SSH key",
            Refusal::NoPassword => "takes neither this Mac's SSH key nor a password over SSH",
            Refusal::TooManyKeys => "ends the login after too many SSH keys from this Mac",
        }
    }

    fn way(self, target: &str) -> String {
        match self {
            Refusal::NoKey => format!("`ssh-copy-id {}` puts the key there", shell_quote(target)),
            Refusal::NoPassword => {
                "a line with this Mac's public key in ~/.ssh/authorized_keys there lets it in"
                    .into()
            }
            Refusal::TooManyKeys => format!(
                "IdentityFile and IdentitiesOnly for {target} in ~/.ssh/config name the one key to offer"
            ),
        }
    }

    fn either(self, mac: &Mac) -> String {
        let unlock = format!("`heimr fleet unlock --machines {}`", shell_quote(&mac.name));
        let way = self.way(&mac.target);
        match self {
            Refusal::NoPassword => format!("if it is running, {way}; if it waits for its FileVault password, it takes none for a while after several wrong ones, and {unlock} asks again in a few minutes"),
            _ => format!("if it waits for its FileVault password, {unlock} asks for it, and if it is running, {way}"),
        }
    }

    fn in_answer(said: &str) -> Option<Refusal> {
        if is_locked(said) {
            return None;
        }
        let refused = |l: &&str| l.contains("Permission denied (") && l.contains("publickey");
        match said.lines().find(refused) {
            Some(l) if l.contains("password") || l.contains("keyboard-interactive") => {
                Some(Refusal::NoKey)
            }
            Some(_) => Some(Refusal::NoPassword),
            None => said.contains(TOO_MANY).then_some(Refusal::TooManyKeys),
        }
    }
}

const LOCKED: &str = "This system is locked";
const TOO_MANY: &str = "Too many authentication failures";

const DROPPED: [&str; 3] = ["Connection reset by", "Connection closed by", "Broken pipe"];

const NO_ANSWER: [&str; 7] = [
    "Could not resolve hostname",
    "timed out",
    "No route to host",
    "Connection refused",
    "Network is unreachable",
    "Host is down",
    "did not answer within",
];

fn look(ctx: &Ctx, target: &str) -> Look {
    let mut args = vec!["-o", "LogLevel=INFO"];
    args.extend(ssh_args(target, LOOK));
    let said = match ctx.sys.run_timeout("ssh", &args, 20) {
        Ok(o) if o.ok() => return Look::Up(o.stdout_str()),
        Ok(o) => o.stderr,
        Err(e) => format!("{e:#}"),
    };
    if NO_ANSWER.iter().any(|w| said.contains(w)) {
        Look::Away(remote_error(&said))
    } else if let Some(refusal) = Refusal::in_answer(&said) {
        Look::Refused(refusal)
    } else if drops_the_connection(target, &said) {
        Look::Dropped(said)
    } else {
        Look::Closed(said)
    }
}

pub fn is_locked(said: &str) -> bool {
    said.contains(LOCKED)
}

pub fn refuses_the_key(said: &str) -> bool {
    matches!(
        Refusal::in_answer(said),
        Some(Refusal::NoKey | Refusal::NoPassword)
    )
}

pub fn too_many_keys(target: &str, said: &str) -> Option<String> {
    let refusal = Refusal::in_answer(said)?;
    matches!(refusal, Refusal::TooManyKeys)
        .then(|| format!("it {}; {}", refusal.what(), refusal.way(target)))
}

fn drops_the_connection(target: &str, said: &str) -> bool {
    !is_locked(said)
        && host_key_why(target, said).is_none()
        && DROPPED.iter().any(|w| said.contains(w))
}

fn dropped_why(said: &str) -> String {
    format!(
        "ends the connection before the login: {}; a Mac does that for a while after several refused logins, so try again in a minute",
        remote_error(said)
    )
}

fn tell_refusing(mac: &Mac, state: &str, refusal: Refusal) {
    ui::mark(
        Mark::Warn,
        &format!(
            "{}  is {state}, but {}, so heimr cannot see who is logged in; {}",
            mac.name,
            refusal.what(),
            refusal.way(&mac.target)
        ),
    );
}

fn tell_unseen(mac: &Mac, state: &str, why: &str) {
    ui::mark(
        Mark::Warn,
        &format!(
            "{}  is {state}, but heimr cannot see who is logged in, because {why}",
            mac.name
        ),
    );
}

fn tell_who_runs(ctx: &Ctx, mac: &Mac) {
    let said = match look(ctx, &mac.target) {
        Look::Up(seen) => return tell(mac, &seen),
        Look::Refused(refusal) => return tell_refusing(mac, "running", refusal),
        Look::Closed(said) | Look::Dropped(said) | Look::Away(said) => said,
    };
    let why = host_key_why(&mac.target, &said)
        .unwrap_or_else(|| format!("it refuses the login of heimr: {}", remote_error(&said)));
    tell_unseen(mac, "running", &why);
}

fn told_as_unlocked(mac: &Mac, look: &Look) -> bool {
    match look {
        Look::Refused(refusal) => tell_refusing(mac, "unlocked", *refusal),
        Look::Closed(said) => match host_key_why(&mac.target, said) {
            Some(why) => tell_unseen(mac, "unlocked", &why),
            None => return false,
        },
        _ => return false,
    }
    true
}

fn still_closed(mac: &Mac, look: &Look, secs: u64) -> String {
    let said = match look {
        Look::Refused(Refusal::NoPassword) => {
            return format!(
                "{}; {}",
                Refusal::NoPassword.what(),
                Refusal::NoPassword.either(mac)
            )
        }
        Look::Refused(refusal) => {
            return format!(
                "still {} after {secs} s; {}",
                refusal.what(),
                refusal.either(mac)
            )
        }
        Look::Closed(said) | Look::Dropped(said) => said.as_str(),
        Look::Up(_) | Look::Away(_) => "",
    };
    if said.trim().is_empty() {
        return format!("did not answer within {secs} s after the unlock");
    }
    if is_locked(said) {
        return format!("still waits for its FileVault password after {secs} s");
    }
    match host_key_why(&mac.target, said) {
        Some(why) => format!("answers, but {why}"),
        None => format!(
            "still refuses the login after {secs} s: {}",
            remote_error(said)
        ),
    }
}

fn looks(ctx: &Ctx, list: &[&Mac]) -> Vec<Look> {
    std::thread::scope(|s| {
        let running: Vec<_> = list
            .iter()
            .map(|mac| s.spawn(|| look(ctx, &mac.target)))
            .collect();
        running
            .into_iter()
            .map(|r| r.join().unwrap_or(Look::Closed(String::new())))
            .collect()
    })
}

fn rounds(secs: u64) -> u64 {
    (secs * 1000).div_ceil(STEP_MS).max(1)
}

fn wait_for(ctx: &Ctx, target: &str, up: bool, secs: u64) -> Option<String> {
    let rounds = rounds(secs);
    for round in 0..rounds {
        let seen = match look(ctx, target) {
            Look::Up(seen) => Some(seen),
            _ => None,
        };
        if seen.is_some() == up {
            return Some(seen.unwrap_or_default());
        }
        if round + 1 < rounds {
            ctx.sys.pause(STEP_MS);
        }
    }
    None
}

fn tell(mac: &Mac, seen: &str) {
    let mut lines = seen.lines().map(str::trim);
    let console = lines.next().unwrap_or_default();
    let background = lines.any(|l| l == "background");
    let o = ui::out();
    let text = match (console, background) {
        ("root" | "", true) => "up at the login window; the background agent runs there".to_string(),
        ("root" | "", false) => "up at the login window; no heimr agent runs there until a user logs in or heimr agent install --background sets one up".to_string(),
        (user, _) => format!("up, {user} is logged in at the screen"),
    };
    ui::mark(Mark::Ok, &format!("{}  {}", mac.name, o.dim(&text)));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Runs,
    Opened,
    OtherHostKey,
    NoHostKey,
    NoPassword,
    Unclear,
}

impl Asked {
    const HEARD: [(&'static str, Asked); 6] = [
        (RUNS, Asked::Runs),
        (OPENED, Asked::Opened),
        (CHANGED_KEY, Asked::OtherHostKey),
        (NO_HOST_KEY, Asked::NoHostKey),
        (REFUSED, Asked::NoPassword),
        (TOO_MANY, Asked::NoPassword),
    ];

    fn given_up(self, mac: &Mac) -> Option<String> {
        let again = format!("`heimr fleet unlock --machines {}`", shell_quote(&mac.name));
        Some(match self {
            Asked::NoPassword => format!(
                "accepted no password; after several wrong ones a Mac accepts none for a while, so wait a few minutes before {again} asks again"
            ),
            Asked::OtherHostKey => format!(
                "shows another host key than the one in ~/{UNLOCK_HOSTS}, so ssh asked for no password; only if the reason for the change is known, `ssh-keygen -R {} -f ~/{UNLOCK_HOSTS}` drops the old one, and {again} asks about the new one",
                unlock_alias(&mac.name)
            ),
            Asked::NoHostKey => format!(
                "has a host key that was not confirmed, so ssh asked for no password; {again} shows it again"
            ),
            Asked::Runs | Asked::Opened | Asked::Unclear => return None,
        })
    }
}

struct Waiting<'a> {
    mac: &'a Mac,
    asked: Asked,
    refuses_since: Option<u64>,
}

impl Waiting<'_> {
    fn is_settled(&mut self, look: &Look, now: u64) -> bool {
        if !matches!(look, Look::Refused(_) | Look::Closed(_)) {
            self.refuses_since = None;
            return false;
        }
        let since = *self.refuses_since.get_or_insert(now);
        self.asked.given_up(self.mac).is_some() && now - since >= SETTLED_AFTER
    }
}

fn ask_password(ctx: &Ctx, mac: &Mac, seen: &Look) -> Result<Asked> {
    let target = &mac.target;
    let why = match seen {
        Look::Refused(refusal) => Some(format!(
            "waits for its FileVault password, or is running and {}",
            refusal.what()
        )),
        Look::Closed(said) if host_key_why(target, said).is_some() => Some(
            "waits for its FileVault password, or is running with a host key that is not known here or has changed".into(),
        ),
        _ => None,
    };
    let text = match why {
        None => format!(
            "ssh connects to {target} and asks for the password that unlocks FileVault there"
        ),
        Some(why) => format!(
            "{why}; ssh connects to {target} and asks for the password of that account, which unlocks FileVault or shows that the Mac is running"
        ),
    };
    ui::mark(
        Mark::Step,
        &format!("{}  {}", mac.name, ui::out().dim(&text)),
    );
    let args = unlock_args(ctx, &mac.name, target);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let listen = Asked::HEARD.map(|(said, _)| said);
    let (_, heard) = ctx.sys.run_heard("ssh", &words, &listen)?;
    Ok(heard.map_or(Asked::Unclear, |at| Asked::HEARD[at].1))
}

fn tell_closed(waiting: &Waiting, look: &Look, secs: u64) -> bool {
    let (mac, asked) = (waiting.mac, waiting.asked);
    if asked == Asked::Opened && told_as_unlocked(mac, look) {
        return false;
    }
    let why = match look {
        Look::Refused(_) | Look::Closed(_) | Look::Dropped(_) => asked.given_up(mac),
        Look::Up(_) | Look::Away(_) => None,
    };
    let why = why.unwrap_or_else(|| still_closed(mac, look, secs));
    ui::mark(Mark::Fail, &format!("{}  {why}", mac.name));
    true
}

fn wait_for_all(ctx: &Ctx, mut open: Vec<Waiting>, secs: u64) -> usize {
    let rounds = rounds(secs);
    let mut closed = 0;
    for round in 0..rounds {
        let last = round + 1 == rounds;
        let macs: Vec<&Mac> = open.iter().map(|waiting| waiting.mac).collect();
        let mut still = Vec::new();
        for (mut waiting, look) in open.into_iter().zip(looks(ctx, &macs)) {
            if let Look::Up(seen) = &look {
                tell(waiting.mac, seen);
            } else if waiting.is_settled(&look, round * STEP_MS / 1000) || last {
                closed += usize::from(tell_closed(&waiting, &look, secs));
            } else {
                still.push(waiting);
            }
        }
        open = still;
        if open.is_empty() {
            break;
        }
        ctx.sys.pause(STEP_MS);
    }
    closed
}

fn no_terminal(what: &str, command: &str) -> i32 {
    ui::failure(&ui::Failure {
        what: what.into(),
        why: vec![format!(
            "heimr fleet {command} asks for passwords over SSH and needs a terminal"
        )],
        commands: Vec::new(),
    });
    2
}

pub fn unlock(ctx: &Ctx, only: Option<&str>, wait: u64) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    if !ctx.terminal {
        return Ok(no_terminal("Nothing unlocked", "unlock"));
    }
    let (list, mut failed) = macs(ctx, only);
    let total = list.len() + failed;
    let all: Vec<&Mac> = list.iter().collect();
    let mut asked = Vec::new();
    for (mac, look) in list.iter().zip(looks(ctx, &all)) {
        match look {
            Look::Up(seen) => tell(mac, &seen),
            Look::Refused(Refusal::NoPassword) => {
                let why = still_closed(mac, &look, 0);
                ui::mark(Mark::Fail, &format!("{}  {why}", mac.name));
                failed += 1;
            }
            Look::Refused(_) | Look::Closed(_) => match (ask_password(ctx, mac, &look)?, look) {
                (Asked::Runs, Look::Refused(refusal)) => tell_refusing(mac, "running", refusal),
                (Asked::Runs, _) => tell_who_runs(ctx, mac),
                (said, _) => asked.push(Waiting {
                    mac,
                    asked: said,
                    refuses_since: None,
                }),
            },
            Look::Dropped(said) => {
                ui::mark(Mark::Fail, &format!("{}  {}", mac.name, dropped_why(&said)));
                failed += 1;
            }
            Look::Away(why) => {
                ui::mark(
                    Mark::Fail,
                    &format!("{}  does not answer at {}: {why}", mac.name, mac.target),
                );
                failed += 1;
            }
        }
    }
    if !asked.is_empty() {
        failed += wait_for_all(ctx, asked, wait);
    }
    Ok(conclude(total, failed, "up"))
}

fn conclude(total: usize, failed: usize, word: &str) -> i32 {
    let machines = |k: usize| n(k, "machine", "machines");
    if failed > 0 {
        ui::done(
            Mark::Fail,
            &format!("{} of {} not {word}.", failed, machines(total)),
        );
        1
    } else if total == 0 {
        ui::done(Mark::Skip, "No other machine to reach over SSH.");
        0
    } else {
        ui::done(Mark::Ok, &format!("{} {word}.", machines(total)));
        0
    }
}

fn no_login(mac: &Mac, look: Look) -> Option<String> {
    let said = match look {
        Look::Up(_) => return None,
        Look::Refused(refusal) => {
            return Some(format!("it {}; {}", refusal.what(), refusal.either(mac)))
        }
        Look::Dropped(said) => return Some(format!("it {}", dropped_why(&said))),
        Look::Closed(said) => said,
        Look::Away(_) => String::new(),
    };
    if said.trim().is_empty() {
        return Some("it does not answer over SSH".into());
    }
    if is_locked(&said) {
        return Some(format!(
            "it waits for its FileVault password; `heimr fleet unlock --machines {}` opens it",
            shell_quote(&mac.name)
        ));
    }
    Some(
        host_key_why(&mac.target, &said)
            .unwrap_or_else(|| format!("it refuses the login: {}", remote_error(&said))),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Restarted {
    Back,
    Away,
    Unclear,
    Not,
}

fn restart_one(ctx: &Ctx, mac: &Mac, wait: u64) -> Result<Restarted> {
    if let Some(why) = no_login(mac, look(ctx, &mac.target)) {
        ui::mark(
            Mark::Fail,
            &format!("{}  nothing was restarted, because {why}", mac.name),
        );
        return Ok(Restarted::Not);
    }
    ui::mark(
        Mark::Step,
        &format!(
            "{}  {}",
            mac.name,
            ui::out().dim("sudo needs a password there; if FileVault is on and the Mac supports fdesetup authrestart, that command also asks for a FileVault password and restarts the Mac without stopping at the unlock screen")
        ),
    );
    let (code, goes) = ctx.sys.run_heard(
        "ssh",
        &[
            "-t",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "StrictHostKeyChecking=yes",
            &mac.target,
            "--",
            &format!("sh -c {}", shell_quote(RESTART)),
        ],
        &[GOES],
    )?;
    if code != 0 && code != 255 {
        ui::mark(
            Mark::Fail,
            &format!("{}  no restart (exit {code})", mac.name),
        );
        return Ok(Restarted::Not);
    }
    if wait == 0 && code == 255 && goes.is_none() {
        ui::mark(
            Mark::Warn,
            &format!(
                "{}  the connection ended before the restart was confirmed; `heimr fleet unlock --machines {}` shows whether the Mac is up, and opens it if it waits for FileVault",
                mac.name,
                shell_quote(&mac.name)
            ),
        );
        return Ok(Restarted::Unclear);
    }
    if wait == 0 {
        ui::mark(Mark::Ok, &format!("{}  restarting", mac.name));
        return Ok(Restarted::Back);
    }
    Ok(came_back(ctx, mac, wait))
}

fn came_back(ctx: &Ctx, mac: &Mac, wait: u64) -> Restarted {
    if wait_for(ctx, &mac.target, false, 120).is_none() {
        ui::mark(
            Mark::Fail,
            &format!("{}  still answers; it did not restart", mac.name),
        );
        return Restarted::Not;
    }
    match wait_for(ctx, &mac.target, true, wait) {
        Some(seen) => {
            tell(mac, &seen);
            Restarted::Back
        }
        None => {
            ui::mark(
                Mark::Warn,
                &format!(
                    "{}  not back within {wait} s; when it waits for FileVault, `heimr fleet unlock --machines {}` opens it",
                    mac.name,
                    shell_quote(&mac.name)
                ),
            );
            Restarted::Away
        }
    }
}

pub fn restart(ctx: &Ctx, only: Option<&str>, yes: bool, wait: u64) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    if !yes {
        let machines = only
            .map(|m| format!(" --machines {}", shell_quote(m)))
            .unwrap_or_default();
        let wait = if wait == RESTART_WAIT {
            String::new()
        } else {
            format!(" --wait {wait}")
        };
        ui::failure(&ui::Failure {
            what: "Nothing restarted".into(),
            why: vec!["Restarts every machine named, one after the other; needs --yes.".into()],
            commands: vec![format!("heimr fleet restart{machines}{wait} --yes")],
        });
        return Ok(2);
    }
    if !ctx.terminal {
        return Ok(no_terminal("Nothing restarted", "restart"));
    }
    let (list, mut failed) = macs(ctx, only);
    let total = list.len() + failed;
    let (mut away, mut unclear) = (0, 0);
    for mac in &list {
        match restart_one(ctx, mac, wait)? {
            Restarted::Back => {}
            Restarted::Away => away += 1,
            Restarted::Unclear => unclear += 1,
            Restarted::Not => failed += 1,
        }
    }
    if away + unclear == 0 {
        return Ok(conclude(total, failed, "restarted"));
    }
    let of = format!("of {}", n(total, "machine", "machines"));
    let one = away + unclear == 1;
    let what = match (unclear, one) {
        (0, true) => format!("{away} {of} restarted but is not back yet"),
        (0, false) => format!("{away} {of} restarted but are not back yet"),
        (_, true) => format!("heimr cannot determine whether {unclear} {of} restarts"),
        (_, false) => format!("heimr cannot determine whether {unclear} {of} restart"),
    };
    let not = if failed > 0 {
        format!("; {failed} not restarted")
    } else {
        String::new()
    };
    ui::done(Mark::Fail, &format!("{what}{not}."));
    Ok(1)
}
