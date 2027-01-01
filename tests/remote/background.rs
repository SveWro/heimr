use crate::support::{child, dict, int, load, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::background;
use heimr::commands;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::power;
use heimr::remote;
use heimr::system::System;
use std::path::{Path, PathBuf};

const LOGS: &str = "/Users/test/Library/Logs/heimr";
const BASE: &str = "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n\n[headless]\nsleep = 0\n";

fn at_the_screen(sys: &FakeSystem, who: &str) {
    sys.set_output("stat -f %Su /dev/console", 0, format!("{who}\n"));
    sys.set_output("id -un", 0, "test\n");
}

fn policy() -> Policy {
    Policy {
        allow: vec!["defaults".into()],
        domains: vec!["dev.*".into()],
        ..Default::default()
    }
}

#[test]
fn a_session_is_there_when_this_account_owns_the_console() {
    let sys = FakeSystem::new("TestMac");
    assert_eq!(background::session_here(&sys), None);
    at_the_screen(&sys, "test");
    assert_eq!(background::session_here(&sys), Some(true));
    at_the_screen(&sys, "root");
    assert_eq!(background::session_here(&sys), Some(false));
    at_the_screen(&sys, "someone");
    assert_eq!(background::session_here(&sys), Some(false));
}

#[test]
fn without_a_session_heimr_does_not_read_what_needs_one() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    sys.set_output("pmset -g custom", 0, " sleep 1\n");
    let (mut ctx, state) = load(&sys);
    let areas = |ctx: &heimr::ctx::Ctx| -> Vec<String> {
        commands::collect(ctx, &state, None, None)
            .unwrap()
            .iter()
            .map(|r| r.entry.area().name().to_string())
            .collect()
    };
    assert!(areas(&ctx).contains(&"defaults".to_string()));
    ctx.no_session = true;
    let calls_before = sys.calls().len();
    let seen = areas(&ctx);
    assert!(!seen.contains(&"defaults".to_string()), "{seen:?}");
    assert!(seen.contains(&"headless".to_string()), "{seen:?}");
    assert!(
        !sys.calls()[calls_before..]
            .iter()
            .any(|c| c.starts_with("defaults")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn the_tick_leaves_a_mac_with_a_session_to_the_login_agent() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "test");
    let (mut ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &policy()).unwrap();
    assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
    assert!(!ctx.no_session);
    assert!(sys
        .file(Path::new(&format!("{LOGS}/report.json")))
        .is_none());
}

#[test]
fn the_tick_stays_idle_while_another_account_is_at_the_screen() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "someone");
    let (mut ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &policy()).unwrap();
    assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
    assert!(sys
        .file(Path::new(&format!("{LOGS}/report.json")))
        .is_none());
}

#[test]
fn the_tick_runs_the_agent_while_nobody_is_logged_in() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "root");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let (mut ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &policy()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
    let text = sys
        .file_text(Path::new(&format!("{LOGS}/report.json")))
        .expect("the agent ran");
    assert!(text.contains(agent::NO_SESSION), "{text}");
    assert!(
        !sys.called("defaults write dev.test a -int 1"),
        "{:?}",
        sys.calls()
    );

    let before = sys.calls().len();
    assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
    assert!(
        !sys.calls()[before..].iter().any(|c| c.starts_with("git")),
        "a fresh report waits for the interval: {:?}",
        &sys.calls()[before..]
    );
}

#[test]
fn a_last_run_in_the_future_is_due_again() {
    let hour = 3600;
    for (at, runs) in [
        (agent::now() + 400 * 24 * hour, true),
        (agent::now() + hour, true),
        (agent::now() - 60, false),
    ] {
        let sys = setup_as("TestMac", BASE);
        at_the_screen(&sys, "root");
        let report = Path::new("/Users/test/Library/Logs/heimr/report.json");
        sys.add_file(report, format!("{{\"at\": {at}}}").as_bytes());
        let (mut ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &policy()).unwrap();
        background::tick(&mut ctx, &mut state).unwrap();
        let text = sys.file_text(report).unwrap();
        assert_eq!(!text.contains(&at.to_string()), runs, "{text}");
    }
}

#[test]
fn a_direct_request_wakes_the_tick_only_while_remote_control_is_on() {
    for allowed in [true, false] {
        let sys = setup_as("TestMac", BASE);
        at_the_screen(&sys, "root");
        let (mut ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &policy()).unwrap();
        assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
        if allowed {
            sys.add_file(
                Path::new("/remote.json"),
                br#"{"mode":"read","keys":["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota probe@test"],"areas":[],"until":null,"poll":0,"granted":0}"#,
            );
        }
        let waiting = format!(
            r#"{{"received":{},"request":"{{}}","signature":""}}"#,
            agent::now()
        );
        sys.add_file(Path::new("/direct-request.json"), waiting.as_bytes());
        let before = sys.calls().len();
        assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
        let ran = sys.calls()[before..].iter().any(|c| c.starts_with("git"));
        assert_eq!(ran, allowed);
        let left = sys.exists(Path::new("/direct-request.json"));
        assert_eq!(left, !allowed, "a request that was taken has been removed");
    }
}

#[test]
fn the_tick_mentions_the_login_only_where_a_setting_waits_for_it() {
    let noted = |sections: &str| {
        let sys = setup_as("TestMac", &format!("[machine.TestMac]\n\n{sections}"));
        at_the_screen(&sys, "root");
        let (mut ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &policy()).unwrap();
        assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
        sys.file_text(Path::new(&format!("{LOGS}/report.json")))
            .expect("the agent ran")
            .contains(agent::NO_SESSION)
    };
    for nothing_waits in [
        "",
        "[headless]\nsleep = 0\n",
        "[packages]\nformulae = [\"jq\"]\n",
        "[defaults.\"dev.test\"]\n",
        "[apps.Test]\ndomain = \"dev.test\"\n",
        "[manage]\ndefaults = false\n\n[defaults.\"dev.test\"]\na = 1\n",
    ] {
        assert!(!noted(nothing_waits), "{nothing_waits}");
    }
    for waits in [
        "[defaults.\"dev.test\"]\na = 1\n",
        "[defaults_reset]\n\"dev.test\" = [\"a\"]\n",
        "[defaults_whole]\n\"dev.test\" = \"test.plist\"\n",
        "[apps.Test]\ndomain = \"dev.test\"\n\n[apps.Test.values]\na = 1\n",
        "[appearance]\ndark = true\n",
        "[menubar]\nhide_extras = [\"Volume\"]\n",
        "[terminal]\nplist = \"terminal.plist\"\n",
        "[dock]\nleft = []\n",
        "[wallpaper]\nsource = \"path\"\npath = \"/System/a.heic\"\n",
    ] {
        assert!(noted(waits), "{waits}");
    }
}

#[test]
fn the_background_agent_runs_as_this_account_with_its_own_home() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "root");
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &policy()).unwrap();
    sys.set_cargo_home(Path::new("/opt/cargo"));
    let moved = background::daemon_plist(&ctx, "/Users/test/.local/bin/heimr", "test").unwrap();
    assert!(moved.contains("<key>CARGO_HOME</key><string>/opt/cargo</string>"));
    sys.set_cargo_home(Path::new("/Users/test/.cargo"));
    let plist = background::daemon_plist(&ctx, "/Users/test/.local/bin/heimr", "test").unwrap();
    for part in [
        "<key>Label</key><string>dev.heimr.background</string>",
        "<key>UserName</key><string>test</string>",
        "<string>agent</string><string>tick</string>",
        "<key>StartInterval</key><integer>60</integer>",
        "<key>HOME</key><string>/Users/test</string>",
    ] {
        assert!(plist.contains(part), "{part} in\n{plist}");
    }
    let value: plist::Value = plist::from_bytes(plist.as_bytes()).expect("a valid plist");
    assert!(value.as_dictionary().is_some());
}

fn root_ok(sys: &FakeSystem) {
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    for step in [
        "/usr/bin/sudo -n /usr/bin/tee /Library/LaunchDaemons/dev.heimr.background.plist",
        "/usr/bin/sudo -n /usr/sbin/chown root:wheel /Library/LaunchDaemons/dev.heimr.background.plist",
        "/usr/bin/sudo -n /bin/chmod 644 /Library/LaunchDaemons/dev.heimr.background.plist",
        "/usr/bin/sudo -n /bin/launchctl bootstrap system /Library/LaunchDaemons/dev.heimr.background.plist",
        "/usr/bin/sudo -n /bin/launchctl bootout system/dev.heimr.background",
        "/usr/bin/sudo -n /bin/rm -f /Library/LaunchDaemons/dev.heimr.background.plist",
    ] {
        sys.set_output(step, 0, "");
    }
}

#[test]
fn installing_the_background_agent_needs_the_agent_a_terminal_and_root() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "test");
    root_ok(&sys);
    let (mut ctx, _) = load(&sys);
    let err = background::install(&ctx, "/bin/heimr").unwrap_err();
    assert!(
        format!("{err:#}").contains("heimr agent install"),
        "{err:#}"
    );
    agent::save_policy(&ctx, &policy()).unwrap();
    let err = background::install(&ctx, "/bin/heimr").unwrap_err();
    assert!(format!("{err:#}").contains("terminal"), "{err:#}");
    assert!(!sys.calls().iter().any(|c| c.contains("/usr/bin/tee")));
    ctx.terminal = true;
    assert_eq!(background::install(&ctx, "/bin/heimr").unwrap(), 0);
    let tee = "/usr/bin/sudo -n /usr/bin/tee /Library/LaunchDaemons/dev.heimr.background.plist";
    let written = String::from_utf8(sys.input_of(tee).expect("written as root")).unwrap();
    assert!(
        written.contains("<key>UserName</key><string>test</string>"),
        "{written}"
    );
    let calls = sys.calls();
    let at = |c: &str| {
        calls
            .iter()
            .position(|x| x == c)
            .unwrap_or_else(|| panic!("{c}: {calls:?}"))
    };
    assert!(at(tee) < at("/usr/bin/sudo -n /bin/launchctl bootstrap system /Library/LaunchDaemons/dev.heimr.background.plist"));
    assert!(calls.iter().rposition(|c| c == "/usr/bin/sudo -k").unwrap() > at(tee));
}

#[test]
fn uninstall_takes_the_background_agent_away_too() {
    let sys = setup_as("TestMac", BASE);
    root_ok(&sys);
    sys.add_file(&background::plist_path(), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    agent::uninstall(&ctx).unwrap();
    assert!(sys.called("/usr/bin/sudo -n /bin/launchctl bootout system/dev.heimr.background"));
    assert!(
        sys.called("/usr/bin/sudo -n /bin/rm -f /Library/LaunchDaemons/dev.heimr.background.plist")
    );
}

#[test]
fn stuck_background_agent_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    root_ok(&sys);
    let print = "launchctl print system/dev.heimr.background";
    sys.set_output(print, 0, "state = running\n");
    sys.add_file(&background::plist_path(), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    println!("exit {}", agent::uninstall(&ctx).unwrap());
    sys.remove(&background::plist_path()).unwrap();
    println!("exit {}", agent::uninstall(&ctx).unwrap());
    sys.set_outputs_in_order(
        print,
        &[(0, Vec::new()), (0, Vec::new()), (113, Vec::new())],
    );
    sys.add_file(&background::plist_path(), b"<plist/>");
    println!("exit {}", agent::uninstall(&ctx).unwrap());
}

#[test]
fn a_background_agent_that_launchd_keeps_is_not_called_removed() {
    let out = printed!("stuck_background_agent_scenario");
    let tries: Vec<&str> = out.split("exit ").collect();
    let by_hand = "sudo launchctl bootout system/dev.heimr.background unloads it by hand";
    for stuck in &tries[..2] {
        assert!(stuck.contains(by_hand), "{out}");
        assert!(!stuck.contains("Background agent removed"), "{out}");
    }
    assert!(
        tries[1].starts_with('1') && tries[2].starts_with('1'),
        "{out}"
    );
    assert!(tries[2].contains("Background agent removed"), "{out}");
    assert!(tries[3].starts_with('0'), "{out}");
}

fn background_agent_of(sys: &FakeSystem, user: &str, repo: &str) {
    let other = heimr::ctx::Ctx::load(
        sys,
        Some(repo.into()),
        None,
        Some("/elsewhere/state.json".into()),
    )
    .unwrap();
    let plist = background::daemon_plist(&other, "/bin/heimr", user).unwrap();
    sys.add_file(&background::plist_path(), plist.as_bytes());
}

#[test]
fn the_background_agent_of_another_account_or_repository_stays() {
    for (user, known, repo, stays) in [
        ("anna", true, "/other", true),
        ("anna", true, "/repo", true),
        ("anna", false, "/repo", false),
        ("test", true, "/other", true),
        ("test", true, "/repo", false),
    ] {
        let sys = setup_as("TestMac", BASE);
        sys.add_file(Path::new("/other/heimr.toml"), BASE.as_bytes());
        root_ok(&sys);
        at_the_screen(&sys, "test");
        sys.set_output("id -u", 0, "501\n");
        sys.set_output(&format!("id -u {user}"), i32::from(!known), "502\n");
        background_agent_of(&sys, user, repo);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
        assert_eq!(
            sys.calls().iter().any(|c| c.starts_with("/usr/bin/sudo")),
            !stays,
            "{user} {repo}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn installing_does_not_replace_the_background_agent_of_another_account() {
    let sys = setup_as("TestMac", BASE);
    root_ok(&sys);
    at_the_screen(&sys, "test");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("id -u anna", 0, "502\n");
    background_agent_of(&sys, "anna", "/repo");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let _ = agent::install(&ctx, None, "/bin/heimr", policy());
    assert!(sys.exists(&agent::plist_path(&ctx)));
    assert!(!background::outdated(&ctx));
    let err = background::install(&ctx, "/bin/heimr").unwrap_err();
    assert!(format!("{err:#}").contains("account anna"), "{err:#}");
    assert!(!sys.calls().iter().any(|c| c.contains("/usr/bin/tee")));
}

#[test]
fn uninstall_without_a_terminal_says_the_background_agent_stays() {
    let sys = setup_as("TestMac", BASE);
    sys.add_file(&background::plist_path(), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = false;
    assert_eq!(agent::uninstall(&ctx).unwrap(), 1);
    assert!(sys.file(&background::plist_path()).is_some());
}

#[test]
fn the_login_agent_waits_for_a_login_instead_of_failing_without_one() {
    for (who, fails) in [("root", false), ("test", true)] {
        let sys = setup_as("TestMac", BASE);
        at_the_screen(&sys, who);
        sys.set_output("id -u", 0, "501\n");
        sys.set_output_full(
            "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
            125,
            "",
            "Bootstrap failed: 125: Domain does not support specified action\n",
        );
        sys.add_file(&agent::plist_path(&load(&sys).0), b"<plist/>");
        let (ctx, _) = load(&sys);
        assert_eq!(agent::restart(&ctx).is_err(), fails, "console {who}");
    }
}

const TWO: &str = "[machine.TestMac]\n\n[machine.node-01]\nssh = \"admin@node-01\"\n\n[machine.node-02]\nssh = \"admin@node-02\"\n";

fn look(target: &str) -> String {
    format!(
        "ssh -o LogLevel=INFO -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {target} -- {}",
        power::LOOK
    )
}

fn unlock_call(ctx: &heimr::ctx::Ctx, target: &str) -> String {
    let name = target.trim_start_matches("admin@");
    format!("ssh {}", power::unlock_args(ctx, name, target).join(" "))
}

#[test]
fn unlock_opens_filevault_only_where_the_mac_does_not_answer() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output(&look("admin@node-01"), 0, "test\n");
    let unlock = unlock_call(&ctx, "admin@node-02");
    sys.set_output(&unlock, 255, "");
    sys.set_output_after(&unlock, &look("admin@node-02"), 0, "root\nbackground\n");
    assert_eq!(
        power::unlock(&ctx, None, 30).unwrap(),
        0,
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(&unlock_call(&ctx, "admin@node-01")));
    assert!(sys.called(&unlock));
    assert!(unlock.contains("PubkeyAuthentication=no"));
    assert!(unlock.contains("UserKnownHostsFile=/Users/test/.ssh/known_hosts.heimr-unlock"));
    assert!(unlock.contains("StrictHostKeyChecking=ask"));
    assert!(unlock.contains(&format!("HostKeyAlias={}", power::unlock_alias("node-02"))));
}

#[test]
fn the_unlock_key_belongs_to_the_machine_not_to_its_address() {
    let sys = setup_as("TestMac", TWO);
    let (ctx, _) = load(&sys);
    let before = power::unlock_args(&ctx, "node-02", "admin@node-02");
    let moved = power::unlock_args(&ctx, "node-02", "admin@elsewhere.example");
    let alias = |args: &[String]| {
        args.iter()
            .find(|a| a.starts_with("HostKeyAlias="))
            .cloned()
    };
    assert!(alias(&before).is_some());
    assert_eq!(alias(&before), alias(&moved));
    assert_ne!(
        power::unlock_alias("node-02"),
        power::unlock_alias("node-01")
    );
    assert_ne!(
        power::unlock_alias("Mac mini"),
        power::unlock_alias("Mac-mini")
    );
    assert!(power::unlock_alias("Mac mini")
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-'));
}

#[test]
fn unlock_says_so_when_a_mac_does_not_come_up() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output(&look("admin@node-01"), 0, "test\n");
    sys.set_output(&unlock_call(&ctx, "admin@node-02"), 255, "");
    assert_eq!(power::unlock(&ctx, None, 10).unwrap(), 1);
    let (ctx, _) = load(&sys);
    let calls = sys.calls().len();
    assert_eq!(power::unlock(&ctx, None, 10).unwrap(), 2);
    assert_eq!(power::restart(&ctx, None, true, 10).unwrap(), 2);
    assert_eq!(
        sys.calls().len(),
        calls,
        "no Mac is reached without a terminal"
    );
}

#[test]
fn a_mac_with_a_bad_ssh_address_counts_as_failed() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.node-01]\nssh = \"-oProxyCommand=x\"\n",
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(power::unlock(&ctx, None, 10).unwrap(), 1);
    assert_eq!(power::restart(&ctx, None, true, 10).unwrap(), 1);
}

#[test]
fn restart_asks_first_and_waits_for_the_mac_to_go_and_come_back() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(power::restart(&ctx, Some("node-01"), false, 60).unwrap(), 2);
    assert!(sys.calls().is_empty() || !sys.calls().iter().any(|c| c.starts_with("ssh")));
    let restart = format!(
        "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes admin@node-01 -- sh -c {}",
        heimr::output::shell_quote(power::RESTART)
    );
    sys.set_output(&restart, 255, "");
    sys.set_outputs_in_order(
        &look("admin@node-01"),
        &[
            (0, b"admin\n".to_vec()),
            (255, Vec::new()),
            (0, b"root\nbackground\n".to_vec()),
        ],
    );
    assert_eq!(
        power::restart(&ctx, Some("node-01"), true, 60).unwrap(),
        0,
        "{:?}",
        sys.calls()
    );
    assert!(sys.called(&restart));
    assert!(power::RESTART.contains("fdesetup authrestart"));
}

#[test]
fn a_broken_connection_without_waiting_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let goes = format!("Password:\r\n{}\r\n", power::GOES);
    for (code, only, said) in [
        (255, Some("node-01"), "Password:"),
        (0, Some("node-01"), ""),
        (255, None, ""),
        (255, Some("node-01"), &*goes),
        (1, Some("node-01"), &*goes),
    ] {
        let restart = format!(
            "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes admin@node-01 -- sh -c {}",
            heimr::output::shell_quote(power::RESTART)
        );
        sys.set_output(&restart, code, said);
        sys.set_output(&look("admin@node-01"), 0, "admin\n");
        sys.set_output(&look("admin@node-02"), 255, "");
        println!("====");
        println!("exit {}", power::restart(&ctx, only, true, 0).unwrap());
    }
}

#[test]
fn a_connection_that_broke_is_not_called_a_restart() {
    let out = printed!("a_broken_connection_without_waiting_scenario");
    let parts: Vec<&str> = out.split("====").collect();
    assert!(
        parts[1].contains("node-01  the connection ended before the restart was confirmed; `heimr fleet unlock --machines node-01` shows whether the Mac is up"),
        "{out}"
    );
    assert!(!out.contains("without --wait 0"), "{out}");
    assert!(!parts[1].contains("node-01  restarting"), "{out}");
    assert!(
        parts[1].contains("heimr cannot determine whether 1 of 1 machine restarts.\nexit 1"),
        "{out}"
    );
    assert!(
        parts[2].contains("node-01  restarting") && parts[2].contains("exit 0"),
        "{out}"
    );
    assert!(
        parts[3].contains(
            "heimr cannot determine whether 1 of 2 machines restarts; 1 not restarted.\nexit 1"
        ),
        "{out}"
    );
    assert!(
        parts[4].contains("node-01  restarting") && parts[4].contains("exit 0"),
        "{out}"
    );
    assert!(
        parts[5].contains("node-01  no restart (exit 1)") && parts[5].contains("exit 1"),
        "{out}"
    );
}

fn restart_there(name: &str, vault: bool, refuse: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("heimr-restart-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let answer = if vault { "echo true" } else { "exit 1" };
    let calls = dir.join("calls");
    let sudo = format!(
        "echo \"$*\" >> '{}'\n[ \"$*\" != '{refuse}' ] || exit 1\n[ \"$1\" = fdesetup ] || echo 'Shutdown NOW!'",
        calls.display()
    );
    for (tool, does) in [("fdesetup", answer), ("sudo", &*sudo)] {
        let path = dir.join(tool);
        std::fs::write(&path, format!("#!/bin/sh\n{does}\n")).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, mode).unwrap();
    }
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", power::RESTART])
        .env("PATH", &dir)
        .output()
        .unwrap();
    let calls = std::fs::read_to_string(calls).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (String::from_utf8(out.stdout).unwrap(), calls)
}

#[test]
fn the_other_mac_says_that_it_restarts_only_once_sudo_or_file_vault_agreed() {
    let goes = format!("{}\n", power::GOES);
    let plain = "shutdown -r now";
    let (said, calls) = restart_there("plain", false, "");
    assert_eq!((said, calls), (goes.clone(), format!("{plain}\n")));
    let (said, calls) = restart_there("plain-refused", false, plain);
    assert_eq!((&*said, calls), ("", format!("{plain}\n")));
    let vault = "fdesetup authrestart";
    let (said, calls) = restart_there("vault", true, "");
    assert_eq!((said, calls), (goes, format!("{vault}\n")));
    let (said, calls) = restart_there("vault-refused", true, vault);
    assert_eq!((&*said, calls), ("", format!("{vault}\n")));
}

#[test]
fn a_mac_that_stays_away_after_the_restart_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let restart = format!(
        "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes admin@node-01 -- sh -c {}",
        heimr::output::shell_quote(power::RESTART)
    );
    sys.set_output(&restart, 255, "");
    sys.set_output(&look("admin@node-02"), 255, "");
    for only in [Some("node-01"), None] {
        sys.set_outputs_in_order(
            &look("admin@node-01"),
            &[(0, b"admin\n".to_vec()), (255, Vec::new())],
        );
        let code = power::restart(&ctx, only, true, 10).unwrap();
        println!("exit {code}");
    }
}

#[test]
fn a_mac_that_stays_away_is_not_called_not_restarted() {
    let out = printed!("a_mac_that_stays_away_after_the_restart_scenario");
    assert!(
        out.contains("1 of 1 machine restarted but is not back yet.\nexit 1"),
        "{out}"
    );
    assert!(
        out.contains("1 of 2 machines restarted but is not back yet; 1 not restarted.\nexit 1"),
        "{out}"
    );
}

#[test]
fn restart_leaves_a_mac_alone_that_does_not_answer() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let restart = format!(
        "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes admin@node-01 -- sh -c {}",
        heimr::output::shell_quote(power::RESTART)
    );
    sys.set_output(&restart, 255, "");
    sys.set_output(&look("admin@node-01"), 255, "");
    assert_eq!(
        power::restart(&ctx, Some("node-01"), true, 0).unwrap(),
        1,
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(&restart), "{:?}", sys.calls());
}

#[test]
fn the_look_over_ssh_answers_without_a_background_agent() {
    assert!(!Path::new("/Library/LaunchDaemons/dev.heimr.background.plist").exists());
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", power::LOOK])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("background"));
    let tcsh = std::process::Command::new("/bin/tcsh")
        .args(["-c", power::LOOK])
        .output()
        .unwrap();
    assert!(
        tcsh.status.success(),
        "a login shell of another kind: {tcsh:?}"
    );
}

#[test]
fn another_account_at_the_screen_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "someone");
    let (ctx, _) = load(&sys);
    let failed = heimr::system::Output {
        code: 5,
        stdout: Vec::new(),
        stderr: "Bootstrap failed: 5: Input/output error\n".into(),
    };
    agent::loads_at_login(&ctx, "dev.heimr.agent", &failed).unwrap();
}

#[test]
fn another_account_at_the_screen_is_not_called_nobody() {
    let out = printed!("another_account_at_the_screen_scenario");
    assert!(out.contains("someone is logged in at the screen"), "{out}");
    assert!(!out.contains("--background"), "{out}");
}

#[test]
fn the_tick_takes_the_git_key_from_the_policy() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "root");
    sys.set_variable("GIT_SSH_COMMAND", "ssh -i /old-key");
    let (mut ctx, mut state) = load(&sys);
    let with_key = agent::Policy {
        git_key: Some("~/new-key".into()),
        ..policy()
    };
    agent::save_policy(&ctx, &with_key).unwrap();
    assert_eq!(background::tick(&mut ctx, &mut state).unwrap(), 0);
    let ssh = sys.env_var("GIT_SSH_COMMAND").unwrap();
    assert!(ssh.starts_with("ssh -i /Users/test/new-key "), "{ssh}");
}

#[test]
fn a_run_by_hand_takes_the_git_key_of_the_agent_unless_you_set_a_command() {
    let agent_key =
        "ssh -i /Users/test/agent-key -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes";
    for (keyed, yours, used) in [
        (true, None, Some(agent_key)),
        (true, Some("ssh -i /mine"), Some("ssh -i /mine")),
        (false, None, None),
    ] {
        let sys = setup_as("TestMac", BASE);
        if let Some(command) = yours {
            sys.set_variable("GIT_SSH_COMMAND", command);
        }
        let (ctx, mut state) = load(&sys);
        let chosen = agent::Policy {
            git_key: keyed.then(|| "~/agent-key".into()),
            ..policy()
        };
        agent::save_policy(&ctx, &chosen).unwrap();
        assert_eq!(agent::run(&ctx, &mut state, true).unwrap(), 0);
        assert_eq!(sys.env_var("GIT_SSH_COMMAND").as_deref(), used);
    }
}

const AWAY: &str = "ssh: connect to host node-02 port 22: Operation timed out\n";

#[test]
fn unlock_asks_for_no_password_where_nothing_answers() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output(&look("admin@node-01"), 0, "test\n");
    sys.set_output_full(&look("admin@node-02"), 255, "", AWAY);
    assert_eq!(power::unlock(&ctx, None, 300).unwrap(), 1);
    assert!(
        !sys.called(&unlock_call(&ctx, "admin@node-02")),
        "{:?}",
        sys.calls()
    );
    let looked = |t: &str| sys.calls().iter().filter(|c| **c == look(t)).count();
    assert_eq!(looked("admin@node-02"), 1, "nothing is waited for");
}

const NO_KEY: &str =
    "admin@node-02: Permission denied (publickey,password,keyboard-interactive).\n";

const LOCKED: &str = "This system is locked. To unlock it, use a local\naccount name and password. Once successfully\nunlocked, you will be able to connect normally.\n";

#[test]
fn a_mac_that_refuses_the_key_counts_as_up_only_once_its_login_answers() {
    for said in [NO_KEY, TOO_MANY] {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        sys.set_output(&look("admin@node-01"), 0, "test\n");
        sys.set_output_full(&look("admin@node-02"), 255, "", said);
        let unlock = unlock_call(&ctx, "admin@node-02");
        assert!(unlock.ends_with("admin@node-02 -- echo 'The Mac is running.'"));
        sys.set_output(&unlock, 0, "The Mac is running.\n");
        assert_eq!(power::unlock(&ctx, None, 300).unwrap(), 0, "{said}");
        let calls = sys.calls();
        assert!(calls.contains(&unlock), "{calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("pause")), "{calls:?}");
    }
}

#[test]
fn a_locked_mac_that_only_refuses_the_key_is_asked_for_its_password() {
    for said in [NO_KEY, TOO_MANY] {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        sys.set_output_full(&look("admin@node-02"), 255, "", said);
        let unlock = unlock_call(&ctx, "admin@node-02");
        sys.set_output(&unlock, 255, "");
        sys.set_output_after(&unlock, &look("admin@node-02"), 0, "root\n");
        assert_eq!(power::unlock(&ctx, Some("node-02"), 300).unwrap(), 0);
        assert!(sys.called(&unlock), "{:?}", sys.calls());
    }
}

#[test]
fn a_mac_that_goes_on_refusing_the_key_after_the_password_is_not_up() {
    for said in [NO_KEY, TOO_MANY] {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        sys.set_output_full(&look("admin@node-02"), 255, "", LOCKED);
        let unlock = unlock_call(&ctx, "admin@node-02");
        sys.set_output(&unlock, 255, "");
        let refused = heimr::system::Output {
            code: 255,
            stdout: Vec::new(),
            stderr: said.into(),
        };
        sys.set_output_after_full(&unlock, &look("admin@node-02"), refused);
        assert_eq!(power::unlock(&ctx, Some("node-02"), 10).unwrap(), 1);
        let pauses = sys.calls().iter().filter(|c| *c == "pause 5000").count();
        assert_eq!(pauses, 1, "{:?}", sys.calls());
    }
}

#[test]
fn a_locked_mac_is_opened_although_it_refuses_the_key_as_well() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output(&look("admin@node-01"), 0, "test\n");
    let locked = format!("{LOCKED}{NO_KEY}");
    sys.set_output_full(&look("admin@node-02"), 255, "", &locked);
    let unlock = unlock_call(&ctx, "admin@node-02");
    sys.set_output(&unlock, 255, "");
    sys.set_output_after(&unlock, &look("admin@node-02"), 0, "root\n");
    assert_eq!(power::unlock(&ctx, None, 300).unwrap(), 0);
    assert!(sys.called(&unlock), "{:?}", sys.calls());
}

const TOO_MANY: &str =
    "Received disconnect from 10.0.0.2 port 22:2: Too many authentication failures\r\nDisconnected from 10.0.0.2 port 22\r\n";

const DROPPED: [&str; 4] = [
    "kex_exchange_identification: read: Connection reset by peer\r\nConnection reset by 10.0.0.2 port 22\r\n",
    "kex_exchange_identification: Connection closed by remote host\r\nConnection closed by 10.0.0.2 port 22\r\n",
    "Connection closed by 10.0.0.2 port 22\r\n",
    "kex_exchange_identification: write: Broken pipe\r\nbanner exchange: Connection to 10.0.0.2 port 22: Broken pipe\r\n",
];

#[test]
fn a_mac_that_drops_the_connection_is_not_asked_for_a_password() {
    for said in DROPPED {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        sys.set_output_full(&look("admin@node-02"), 255, "", said);
        let unlock = unlock_call(&ctx, "admin@node-02");
        sys.set_output(&unlock, 255, "");
        assert_eq!(power::unlock(&ctx, Some("node-02"), 10).unwrap(), 1);
        let calls = sys.calls();
        assert!(!calls.contains(&unlock), "{said}: {calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("pause")), "{calls:?}");
    }
}

#[test]
fn a_locked_mac_that_ends_the_connection_is_still_asked_for_its_password() {
    let changed = "Host key verification failed.\r\n";
    for before in [LOCKED, changed] {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        let said = format!("{before}{}", DROPPED[2]);
        sys.set_output_full(&look("admin@node-02"), 255, "", &said);
        let unlock = unlock_call(&ctx, "admin@node-02");
        sys.set_output(&unlock, 255, "");
        sys.set_output_after(&unlock, &look("admin@node-02"), 0, "root\n");
        assert_eq!(power::unlock(&ctx, Some("node-02"), 10).unwrap(), 0);
        assert!(sys.called(&unlock), "{:?}", sys.calls());
    }
}

#[test]
fn a_mac_that_drops_connections_while_it_starts_is_waited_for() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output_full(&look("admin@node-02"), 255, "", LOCKED);
    let unlock = unlock_call(&ctx, "admin@node-02");
    sys.set_output(&unlock, 255, "");
    let dropped = heimr::system::Output {
        code: 255,
        stdout: Vec::new(),
        stderr: DROPPED[0].into(),
    };
    sys.set_output_after_full(&unlock, &look("admin@node-02"), dropped);
    assert_eq!(power::unlock(&ctx, Some("node-02"), 30).unwrap(), 1);
    let pauses = sys.calls().iter().filter(|c| *c == "pause 5000").count();
    assert_eq!(pauses, 5, "{:?}", sys.calls());
}

#[test]
fn unlock_reasons_scenario() {
    if !child() {
        return;
    }
    let locked = format!("{LOCKED}{NO_KEY}");
    for said in [
        "Host key verification failed.\n",
        &locked,
        NO_KEY,
        TOO_MANY,
        DROPPED[2],
        "",
    ] {
        println!("--- {}", said.lines().next().unwrap_or("silent"));
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        sys.set_output_full(&look("admin@node-02"), 255, "", said);
        sys.set_output(&unlock_call(&ctx, "admin@node-02"), 255, "");
        let code = power::unlock(&ctx, Some("node-02"), 10).unwrap();
        println!("exit {code}");
        let code = power::restart(&ctx, Some("node-02"), true, 10).unwrap();
        println!("exit {code}");
    }
}

#[test]
fn unlock_and_restart_say_why_a_mac_that_answers_lets_nobody_in() {
    let out = printed!("unlock_reasons_scenario");
    let part = |head: &str| {
        let from = out.find(head).unwrap_or_else(|| panic!("{head}: {out}"));
        let rest = &out[from + 4..];
        rest[..rest.find("--- ").unwrap_or(rest.len())].to_string()
    };
    let host = part("--- Host key");
    assert!(
        host.contains("node-02  answers, but the host key of admin@node-02 is not known here"),
        "{host}"
    );
    assert!(!host.contains("did not answer"), "{host}");
    let locked = part("--- This system");
    assert!(
        locked.contains("still waits for its FileVault password after 10 s"),
        "{locked}"
    );
    assert!(
        locked.contains("nothing was restarted, because it waits for its FileVault password; `heimr fleet unlock --machines node-02` opens it"),
        "{locked}"
    );
    assert!(!locked.contains("does not answer"), "{locked}");
    let too_many = part("--- Received");
    let one_key = "ends the login after too many SSH keys from this Mac";
    let no_key = part("--- admin@node-02");
    let refused = "does not accept this Mac's SSH key";
    let vault = "if it waits for its FileVault password, `heimr fleet unlock --machines node-02` asks for it, and if it is running, ";
    for (said, what, way) in [
        (&too_many, one_key, "IdentityFile and IdentitiesOnly for admin@node-02 in ~/.ssh/config name the one key to offer"),
        (&no_key, refused, "`ssh-copy-id admin@node-02` puts the key there"),
    ] {
        for text in [
            format!("waits for its FileVault password, or is running and {what}; ssh connects to admin@node-02 and asks for the password of that account"),
            format!("still {what} after 10 s; {vault}{way}"),
            format!("nothing was restarted, because it {what}; {vault}{way}"),
        ] {
            assert!(said.contains(&text), "{text}: {said}");
        }
        assert!(!said.contains("exit 0"), "{said}");
        assert!(!said.contains("does not answer"), "{said}");
    }
    let dropped = part("--- Connection closed");
    let advice = "ends the connection before the login: Connection closed by 10.0.0.2 port 22; a Mac does that for a while after several refused logins, so try again in a minute";
    assert!(dropped.contains(&format!("node-02  {advice}")), "{dropped}");
    assert!(
        dropped.contains(&format!("nothing was restarted, because it {advice}")),
        "{dropped}"
    );
    assert!(!dropped.contains("asks for the password"), "{dropped}");
    let silent = part("--- silent");
    assert!(
        silent.contains("did not answer within 10 s after the unlock"),
        "{silent}"
    );
    assert!(silent.contains("it does not answer over SSH"), "{silent}");
}

const KEYS_ONLY: &str = "admin@node-02: Permission denied (publickey).\n";
const OTHER_HOST_KEY: &str =
    "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.\n";

fn unlocked(said: &str, after: Option<(i32, &str, &str)>, secs: u64) -> (i32, FakeSystem) {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.set_output_full(&look("admin@node-02"), 255, "", said);
    let unlock = unlock_call(&ctx, "admin@node-02");
    if let Some((code, heard, then)) = after {
        sys.set_output(&unlock, code, heard);
        let then = heimr::system::Output {
            code: 255,
            stdout: Vec::new(),
            stderr: then.into(),
        };
        sys.set_output_after_full(&unlock, &look("admin@node-02"), then);
    }
    (power::unlock(&ctx, Some("node-02"), secs).unwrap(), sys)
}

fn waits(sys: &FakeSystem) -> usize {
    sys.calls().iter().filter(|c| *c == "pause 5000").count()
}

#[test]
fn no_password_can_be_asked_scenario() {
    if !child() {
        return;
    }
    println!("--- running");
    let (code, sys) = unlocked(KEYS_ONLY, None, 300);
    println!("exit {code} waits {}", waits(&sys));
    assert!(!sys
        .calls()
        .iter()
        .any(|c| c.contains("PubkeyAuthentication=no")));
    println!("--- three wrong passwords");
    let (code, sys) = unlocked(NO_KEY, Some((255, "", KEYS_ONLY)), 10);
    println!("exit {code} waits {}", waits(&sys));
}

#[test]
fn a_mac_that_takes_no_password_is_not_waited_for() {
    let out = printed!("no_password_can_be_asked_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let what = "node-02 takes neither this Mac's SSH key nor a password over SSH; if it is running, a line with this Mac's public key in ~/.ssh/authorized_keys there lets it in; if it waits for its FileVault password, it takes none for a while after several wrong ones, and `heimr fleet unlock --machines node-02` asks again in a few minutes";
    assert_eq!(flat.matches(what).count(), 2, "{out}");
    assert!(!flat.contains("ssh-copy-id"), "{out}");
    assert!(!flat.contains("is running, but"), "{out}");
    assert!(flat.contains("exit 1 waits 0"), "{out}");
    assert!(flat.contains("exit 1 waits 1"), "{out}");
}

#[test]
fn unlocked_without_the_key_scenario() {
    if !child() {
        return;
    }
    const OPENED: &str =
        "System successfully unlocked.\nYou may now use SSH to authenticate normally.\n";
    for said in [LOCKED, NO_KEY] {
        for refused in [NO_KEY, KEYS_ONLY] {
            let (code, sys) = unlocked(said, Some((255, OPENED, refused)), 10);
            println!("exit {code} waits {}", waits(&sys));
        }
    }
    println!("another host key");
    let (code, _) = unlocked(NO_KEY, Some((255, OPENED, OTHER_HOST_KEY)), 10);
    println!("up {code}");
    println!("still locked");
    let (code, _) = unlocked(LOCKED, Some((255, OPENED, LOCKED)), 10);
    println!("ends {code}");
}

#[test]
fn a_mac_that_was_unlocked_is_not_said_to_wait_for_its_password() {
    let out = printed!("unlocked_without_the_key_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = "node-02 is unlocked, but does not accept this Mac's SSH key, so heimr cannot see who is logged in; `ssh-copy-id admin@node-02` puts the key there";
    assert_eq!(flat.matches(one).count(), 2, "{out}");
    let other = "node-02 is unlocked, but takes neither this Mac's SSH key nor a password over SSH, so heimr cannot see who is logged in; a line with this Mac's public key";
    assert_eq!(flat.matches(other).count(), 2, "{out}");
    assert_eq!(flat.matches("exit 0 waits 1").count(), 4, "{out}");
    assert!(!flat.contains("if it waits for its"), "{out}");
    let key = "node-02 is unlocked, but heimr cannot see who is logged in, because the host key of admin@node-02 is not known here or has changed; ssh admin@node-02 once in a terminal shows which";
    assert_eq!(flat.matches(key).count(), 1, "{out}");
    assert!(flat.contains("up 0"), "{out}");
    let locked = "still waits for its FileVault password after 10 s";
    assert_eq!(flat.matches(locked).count(), 1, "{out}");
    assert!(flat.contains("ends 1"), "{out}");
}

const WRONG_PASSWORDS: &str = "Permission denied, please try again.\nAccount admin is temporarily unavailable.\nadmin@node-02: Permission denied (publickey).\n";
const TOO_MANY_PASSWORDS: &str = "Permission denied, please try again.\nReceived disconnect from 10.0.0.2 port 22:2: Too many authentication failures\n";
const NOT_CONFIRMED: &str = "Host key verification failed.\n";

fn asks_for_passwords(sys: &FakeSystem) -> usize {
    let calls = sys.calls().into_iter();
    calls
        .filter(|c| c.contains("PubkeyAuthentication=no"))
        .count()
}

#[test]
fn ssh_gave_up_scenario() {
    if !child() {
        return;
    }
    for (first, said, later) in [
        (LOCKED, WRONG_PASSWORDS, LOCKED),
        (LOCKED, WRONG_PASSWORDS, KEYS_ONLY),
        (NO_KEY, TOO_MANY_PASSWORDS, NO_KEY),
        (LOCKED, OTHER_HOST_KEY, LOCKED),
        (NO_KEY, NOT_CONFIRMED, NO_KEY),
        (LOCKED, "Permission denied, please try again.\n", LOCKED),
        (LOCKED, WRONG_PASSWORDS, AWAY),
    ] {
        let (code, sys) = unlocked(first, Some((255, said, later)), 300);
        println!(
            "exit {code} waits {} asks {}",
            waits(&sys),
            asks_for_passwords(&sys)
        );
    }
}

#[test]
fn a_login_ssh_gave_up_is_not_waited_out_and_names_its_reason() {
    let out = printed!("ssh_gave_up_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches("exit 1 waits 12 asks 1").count(), 5, "{out}");
    assert_eq!(flat.matches("exit 1 waits 59 asks 1").count(), 2, "{out}");
    let wrong = "node-02 accepted no password; after several wrong ones a Mac accepts none for a while, so wait a few minutes before `heimr fleet unlock --machines node-02` asks again";
    assert_eq!(flat.matches(wrong).count(), 3, "{out}");
    let other = "node-02 shows another host key than the one in ~/.ssh/known_hosts.heimr-unlock, so ssh asked for no password; only if the reason for the change is known, `ssh-keygen -R heimr-unlock-node-02-";
    assert_eq!(flat.matches(other).count(), 1, "{out}");
    let new = "node-02 has a host key that was not confirmed, so ssh asked for no password";
    assert_eq!(flat.matches(new).count(), 1, "{out}");
    let locked = "still waits for its FileVault password after 300 s";
    assert_eq!(flat.matches(locked).count(), 1, "{out}");
    let away = "did not answer within 300 s after the unlock";
    assert_eq!(flat.matches(away).count(), 1, "{out}");
    assert!(!flat.contains("ssh-copy-id"), "{out}");
}

#[test]
fn a_mac_somebody_else_unlocks_meanwhile_still_counts_as_up() {
    for (refusals, code) in [(13, 0), (14, 1)] {
        let sys = setup_as("TestMac", TWO);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        let mut looks = vec![(255, Vec::new()); refusals];
        looks.push((0, b"root\n".to_vec()));
        sys.set_outputs_in_order(&look("admin@node-02"), &looks);
        let unlock = unlock_call(&ctx, "admin@node-02");
        sys.set_output_full(&unlock, 255, "", WRONG_PASSWORDS);
        let ended = power::unlock(&ctx, Some("node-02"), 300).unwrap();
        assert_eq!((ended, waits(&sys)), (code, 12), "{refusals}");
        assert_eq!(asks_for_passwords(&sys), 1);
    }
}

#[test]
fn a_mac_that_was_away_meanwhile_gets_the_whole_time_again() {
    for gap in [AWAY, "Connection closed by 10.0.0.2 port 22\n"] {
        for (refusals, code) in [(12, 0), (13, 1)] {
            let sys = setup_as("TestMac", TWO);
            let (mut ctx, _) = load(&sys);
            ctx.terminal = true;
            let says = |stderr: &str| heimr::system::Output {
                code: 255,
                stdout: Vec::new(),
                stderr: stderr.into(),
            };
            let mut looks = vec![says(LOCKED); 10];
            looks.push(says(gap));
            looks.extend(vec![says(OTHER_HOST_KEY); refusals]);
            looks.push(heimr::system::Output {
                code: 0,
                stdout: b"root\n".to_vec(),
                stderr: String::new(),
            });
            sys.set_full_outputs_in_order(&look("admin@node-02"), looks);
            let unlock = unlock_call(&ctx, "admin@node-02");
            sys.set_output_full(&unlock, 255, "", WRONG_PASSWORDS);
            let ended = power::unlock(&ctx, Some("node-02"), 300).unwrap();
            assert_eq!((ended, waits(&sys)), (code, 22), "{refusals} {gap}");
        }
    }
}

#[test]
fn another_host_key_scenario() {
    if !child() {
        return;
    }
    let runs = "The Mac is running.\n";
    let (code, sys) = unlocked(OTHER_HOST_KEY, Some((0, runs, OTHER_HOST_KEY)), 300);
    println!("exit {code} waits {}", waits(&sys));
}

#[test]
fn a_running_mac_with_another_host_key_is_not_called_down() {
    let out = printed!("another_host_key_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "the host key of admin@node-02 is not known here or has changed; ssh admin@node-02 once in a terminal shows which";
    let asks = "waits for its FileVault password, or is running with a host key that is not known here or has changed; ssh connects to admin@node-02 and asks for the password of that account, which unlocks FileVault or shows that the Mac is running";
    let runs = format!("node-02 is running, but heimr cannot see who is logged in, because {why}");
    assert!(flat.contains(asks), "{out}");
    assert!(flat.contains(&runs), "{out}");
    assert!(flat.contains("exit 0 waits 0"), "{out}");
    assert!(!flat.contains("not up"), "{out}");
}

#[test]
fn a_locked_mac_that_gets_too_many_keys_is_still_asked_for_its_password() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let said = format!("{LOCKED}{TOO_MANY}");
    sys.set_output_full(&look("admin@node-02"), 255, "", &said);
    let unlock = unlock_call(&ctx, "admin@node-02");
    sys.set_output(&unlock, 255, "");
    sys.set_output_after(&unlock, &look("admin@node-02"), 0, "root\n");
    assert_eq!(power::unlock(&ctx, Some("node-02"), 10).unwrap(), 0);
    assert!(sys.called(&unlock), "{:?}", sys.calls());
}

#[test]
fn unlock_asks_every_mac_first_and_then_waits_for_all_of_them() {
    let sys = setup_as("TestMac", TWO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let first = unlock_call(&ctx, "admin@node-01");
    let second = unlock_call(&ctx, "admin@node-02");
    sys.set_output(&first, 255, "");
    sys.set_output(&second, 255, "");
    sys.set_output_after(&second, &look("admin@node-01"), 0, "root\n");
    sys.set_output_after(&second, &look("admin@node-02"), 0, "root\n");
    assert_eq!(
        power::unlock(&ctx, None, 30).unwrap(),
        0,
        "{:?}",
        sys.calls()
    );
    let calls = sys.calls();
    let at = |what: &str| calls.iter().position(|c| c == what).unwrap();
    let between = &calls[at(&first)..at(&second)];
    assert!(
        !between.iter().any(|c| *c == look("admin@node-01")),
        "{between:?}"
    );
}

fn renamed_with_a_background_agent(terminal: bool, root: bool) -> (i32, FakeSystem) {
    let sys = setup_as("TestMac", BASE);
    if root {
        root_ok(&sys);
    }
    at_the_screen(&sys, "test");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output_prefix("launchctl ", 0, "");
    background_agent_of(&sys, "test", "/repo");
    let repo = Some(PathBuf::from("/repo"));
    let mut ctx = Ctx::load(&sys, repo, None, Some(PathBuf::from("/state.json"))).unwrap();
    ctx.terminal = terminal;
    let poll = remote::poll_plist(&ctx);
    let words = "<string>/bin/heimr</string><string>--repo</string><string>/repo</string><string>--state</string><string>/state.json</string><string>agent</string><string>poll</string>";
    let plist = format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>ProgramArguments</key><array>{words}</array></dict></plist>");
    sys.add_file(&poll, plist.as_bytes());
    let rename = heimr::machines::Rename {
        old: "TestMac",
        new: "Studio",
        yes: true,
        follow: false,
    };
    let code = heimr::machines::rename(&ctx, &rename).unwrap();
    let text = sys.file_text(&poll).unwrap();
    assert!(
        text.replace(char::is_whitespace, "")
            .contains("<string>--machine</string><string>Studio</string><string>--state</string>"),
        "{text}"
    );
    drop(ctx);
    (code, sys)
}

#[test]
fn a_new_name_reaches_the_background_agent_only_in_a_terminal_with_root() {
    let tee = "/usr/bin/sudo -n /usr/bin/tee /Library/LaunchDaemons/dev.heimr.background.plist";
    let (code, sys) = renamed_with_a_background_agent(true, true);
    assert_eq!(code, 0);
    let plist = String::from_utf8(sys.input_of(tee).unwrap()).unwrap();
    assert!(
        plist.contains("<string>--machine</string><string>Studio</string>"),
        "{plist}"
    );
    assert!(sys.called("/usr/bin/sudo -k"));
    for (terminal, root) in [(false, true), (true, false)] {
        let (code, sys) = renamed_with_a_background_agent(terminal, root);
        assert_eq!(code, 1, "{terminal} {root}");
        assert!(!sys.called(tee), "{terminal} {root}");
        assert_eq!(sys.called("/usr/bin/sudo"), terminal, "{terminal} {root}");
    }
}
