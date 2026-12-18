use crate::ctx::Ctx;
use crate::fleet::{check_target, refuse_unknown, ssh_args, targets};
use crate::output::{n, shell_quote};
use crate::ui::{self, Mark};
use anyhow::{bail, Result};

pub const UNLOCK_HOSTS: &str = ".ssh/known_hosts.heimr-unlock";
pub const LOOK: &str = "/bin/sh -c 'stat -f %Su /dev/console; if test -f /Library/LaunchDaemons/dev.heimr.background.plist; then echo background; fi'";
pub const RESTART: &str = "if fdesetup isactive > /dev/null 2>&1 && [ \"$(fdesetup supportsauthrestart)\" = true ]; then sudo fdesetup authrestart; else sudo shutdown -r now; fi";
const STEP_MS: u64 = 5000;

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
                Mark::Skip,
                &format!("{name}  {}", ui::out().dim("no SSH address")),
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
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn look(ctx: &Ctx, target: &str) -> Option<String> {
    ctx.sys
        .run_timeout("ssh", &ssh_args(target, LOOK), 20)
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str())
}

fn wait_for(ctx: &Ctx, target: &str, up: bool, secs: u64) -> Option<String> {
    let rounds = (secs * 1000).div_ceil(STEP_MS).max(1);
    for round in 0..rounds {
        let seen = look(ctx, target);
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
        ("root" | "", false) => "up at the login window; no heimr agent runs there until someone logs in or heimr agent install --background sets one up".to_string(),
        (user, _) => format!("up, {user} is logged in at the screen"),
    };
    ui::mark(Mark::Ok, &format!("{}  {}", mac.name, o.dim(&text)));
}

fn unlock_one(ctx: &Ctx, mac: &Mac, wait: u64) -> Result<bool> {
    if let Some(seen) = look(ctx, &mac.target) {
        tell(mac, &seen);
        return Ok(true);
    }
    ui::mark(
        Mark::Step,
        &format!(
            "{}  {}",
            mac.name,
            ui::out().dim(&format!(
                "ssh connects to {} and asks for the password that unlocks FileVault there",
                mac.target
            ))
        ),
    );
    let args = unlock_args(ctx, &mac.name, &mac.target);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let _ = ctx.sys.run_inherit("ssh", &words)?;
    match wait_for(ctx, &mac.target, true, wait) {
        Some(seen) => {
            tell(mac, &seen);
            Ok(true)
        }
        None => {
            ui::mark(
                Mark::Fail,
                &format!(
                    "{}  did not answer within {wait} s after the unlock",
                    mac.name
                ),
            );
            Ok(false)
        }
    }
}

fn needs_terminal(ctx: &Ctx, what: &str) -> Result<()> {
    if !ctx.terminal {
        bail!("{what} asks for passwords over SSH and needs a terminal");
    }
    Ok(())
}

pub fn unlock(ctx: &Ctx, only: Option<&str>, wait: u64) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    needs_terminal(ctx, "heimr fleet unlock")?;
    let (list, mut failed) = macs(ctx, only);
    let total = list.len() + failed;
    for mac in &list {
        if !unlock_one(ctx, mac, wait)? {
            failed += 1;
        }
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

fn restart_one(ctx: &Ctx, mac: &Mac, wait: u64) -> Result<bool> {
    if look(ctx, &mac.target).is_none() {
        ui::mark(
            Mark::Fail,
            &format!(
                "{}  does not answer over SSH, so nothing was restarted",
                mac.name
            ),
        );
        return Ok(false);
    }
    ui::mark(
        Mark::Step,
        &format!(
            "{}  {}",
            mac.name,
            ui::out().dim("sudo needs a password there; if FileVault is on and the Mac supports fdesetup authrestart, that command also asks for a FileVault password and restarts the Mac without stopping at the unlock screen")
        ),
    );
    let code = ctx.sys.run_inherit(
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
    )?;
    if code != 0 && code != 255 {
        ui::mark(
            Mark::Fail,
            &format!("{}  no restart (exit {code})", mac.name),
        );
        return Ok(false);
    }
    if wait == 0 {
        ui::mark(Mark::Ok, &format!("{}  restarting", mac.name));
        return Ok(true);
    }
    Ok(came_back(ctx, mac, wait))
}

fn came_back(ctx: &Ctx, mac: &Mac, wait: u64) -> bool {
    if wait_for(ctx, &mac.target, false, 120).is_none() {
        ui::mark(
            Mark::Fail,
            &format!("{}  still answers; it did not restart", mac.name),
        );
        return false;
    }
    match wait_for(ctx, &mac.target, true, wait) {
        Some(seen) => {
            tell(mac, &seen);
            true
        }
        None => {
            ui::mark(
                Mark::Warn,
                &format!(
                    "{}  not back within {wait} s; when it waits for FileVault, heimr fleet unlock --machines {} opens it",
                    mac.name,
                    shell_quote(&mac.name)
                ),
            );
            false
        }
    }
}

pub fn restart(ctx: &Ctx, only: Option<&str>, yes: bool, wait: u64) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    if !yes {
        ui::failure(&ui::Failure {
            what: "Nothing restarted".into(),
            why: vec!["Restarts every machine named, one after the other; needs --yes.".into()],
            commands: vec![match only {
                Some(m) => format!("heimr fleet restart --machines {} --yes", shell_quote(m)),
                None => "heimr fleet restart --yes".into(),
            }],
        });
        return Ok(2);
    }
    needs_terminal(ctx, "heimr fleet restart")?;
    let (list, mut failed) = macs(ctx, only);
    let total = list.len() + failed;
    for mac in &list {
        if !restart_one(ctx, mac, wait)? {
            failed += 1;
        }
    }
    Ok(conclude(total, failed, "restarted"))
}
