use crate::support::{child, dict, int, load, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::background;
use heimr::commands;
use heimr::fake::FakeSystem;
use heimr::power;
use std::path::Path;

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
fn the_background_agent_runs_as_this_account_with_its_own_home() {
    let sys = setup_as("TestMac", BASE);
    at_the_screen(&sys, "root");
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &policy()).unwrap();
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
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {target} -- {}",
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
    assert!(
        power::unlock(&ctx, None, 10).is_err(),
        "heimr fleet unlock needs a terminal to ask for the FileVault password"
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
