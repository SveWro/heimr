use crate::support::{child, dict, int, load, rerun, setup_as};
use heimr::agent::{self, Policy};
use heimr::commands::UpgradeOptions;
use heimr::commands::{ApplyOptions, PlanOptions, StatusOptions};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::rollout::Rollout;
use heimr::state::State;
use heimr::{commands, fleet};
use plist::Value;
use std::path::Path;

const ONLY_DEFAULTS: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n";

const FLEET: &str =
    "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n\n";

fn fleet_in_sync_here() -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("{FLEET}{ONLY_DEFAULTS}[defaults.\"dev.test\"]\na = 1\n"),
    );
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    sys
}

fn ssh(ctx: &Ctx, machine: &str, target: &str, args: &str) -> String {
    format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {target} -- {}",
        fleet::remote_command(ctx, machine, args)
    )
}

fn printed_ok(name: &str) -> String {
    let out = rerun!(name);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    text
}

#[test]
fn fleet_refuses_machine_names_that_heimr_toml_does_not_know() {
    let sys = fleet_in_sync_here();
    let (ctx, mut state) = load(&sys);
    for only in ["Mini", "B,Mini", "TestMac,Nope", "b"] {
        assert_eq!(
            fleet::status_ssh(&ctx, &mut state, Some(only), false, Rollout::default()).unwrap(),
            2,
            "{only}"
        );
        assert_eq!(
            fleet::status_ssh(&ctx, &mut state, Some(only), true, Rollout::default()).unwrap(),
            2,
            "{only}"
        );
        assert_eq!(
            fleet::apply_with(
                &ctx,
                Some(only),
                true,
                Rollout::default(),
                &fleet::Root::Plain
            )
            .unwrap(),
            2,
            "{only}"
        );
        assert_eq!(
            fleet::upgrade_ssh(
                &ctx,
                Some(only),
                UpgradeOptions::default().yes(true),
                Rollout::default()
            )
            .unwrap(),
            2,
            "{only}"
        );
    }
    assert!(sys.calls().is_empty(), "{:?}", sys.calls());
    assert!(sys.file(Path::new("/state.json")).is_none());
}

#[test]
fn unknown_machine_names_child() {
    if !child() {
        return;
    }
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    assert_eq!(
        fleet::apply_with(
            &ctx,
            Some("B,Mini,Air"),
            true,
            Rollout::default(),
            &fleet::Root::Plain
        )
        .unwrap(),
        2
    );
}

#[test]
fn the_refusal_names_the_unknown_machines_and_the_known_ones() {
    let text = printed_ok("unknown_machine_names_child");
    assert!(
        text.contains("heimr.toml has no machines Mini, Air"),
        "{text}"
    );
    assert!(text.contains("it knows B, C, TestMac"), "{text}");
    assert!(!text.contains("me@b"), "{text}");
}

#[test]
fn without_yes_child() {
    if !child() {
        return;
    }
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    let apply = fleet::apply_with(
        &ctx,
        Some("B"),
        false,
        Rollout::default(),
        &fleet::Root::Plain,
    )
    .unwrap();
    let upgrade = fleet::upgrade_ssh(
        &ctx,
        None,
        UpgradeOptions::default().no_quit(true),
        Rollout {
            parallel: 2,
            canary: 1,
            max_failures: Some(1),
        },
    )
    .unwrap();
    println!("exit {apply} {upgrade}");
}

#[test]
fn fleet_apply_and_upgrade_without_yes_name_the_command_that_runs_them() {
    let text = printed_ok("without_yes_child");
    assert!(text.contains("exit 2 2"), "{text}");
    let mut rest = text.as_str();
    for line in [
        "Nothing applied\n",
        "\n  Runs heimr apply --yes on every reachable machine; needs --yes.\n",
        "\n    heimr fleet apply --machines B --yes --ssh\n",
        "Nothing upgraded\n",
        "\n  Runs heimr upgrade --yes on every reachable machine; needs --yes.\n",
        "\n    heimr fleet upgrade --yes --ssh --no-quit --parallel 2 --canary 1 --max-failures 1\n",
    ] {
        let at = rest
            .find(line)
            .unwrap_or_else(|| panic!("{line:?} missing in order: {text}"));
        rest = &rest[at + line.len() - 1..];
    }
}

#[test]
fn failing_remotes_child() {
    if !child() {
        return;
    }
    let sys = fleet_in_sync_here();
    let (ctx, mut state) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "status --json"),
        1,
        "Welcome to B\n",
        "FAIL  no [machine.B] section in heimr.toml (known: Air)\n",
    );
    sys.set_output_full(
        &ssh(&ctx, "C", "me@c", "status --json"),
        127,
        "Welcome to C\n",
        "sh: heimr: command not found\n",
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default()).unwrap(),
        1,
        "no other Mac answered"
    );
}

#[test]
fn a_failing_remote_shows_its_exit_code_and_error_instead_of_a_bad_answer() {
    let text = printed_ok("failing_remotes_child");
    assert!(
        text.contains(
            "reached, heimr failed (exit 1): no [machine.B] section in heimr.toml (known: Air)"
        ),
        "{text}"
    );
    assert!(
        text.contains("reached, but heimr is not installed there"),
        "{text}"
    );
    assert!(!text.contains("bad answer"), "{text}");
    assert!(text.contains("2 of 3 machines did not answer."), "{text}");
}

#[test]
fn a_remote_status_that_left_an_area_out_still_counts() {
    let sys = conflict_and_new_here();
    let (ctx, mut state) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "status --json"),
        1,
        r#"[{"status":"in_sync"},{"status":"apply"}]"#,
        "WARN  packages: brew info failed (area skipped)\n",
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("B"), true, Rollout::default()).unwrap(),
        1,
        "B left an area out, which ends the run with 1 like a local plan"
    );
}

#[test]
fn a_remote_status_that_left_an_area_out_is_not_in_sync() {
    let sys = conflict_and_new_here();
    let (ctx, mut state) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "status --json"),
        1,
        r#"[{"status":"in_sync"}]"#,
        "WARN  packages: brew info failed (area skipped)\n",
    );
    for plan in [true, false] {
        assert_eq!(
            fleet::status_ssh(&ctx, &mut state, Some("B"), plan, Rollout::default()).unwrap(),
            1,
            "plan {plan}"
        );
    }
    let c = fleet::summarize_json(r#"[{"status":"in_sync"},{"unreadable":true}]"#).unwrap();
    assert!(c.unread);
}

fn conflict_and_new_here() -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("{FLEET}{ONLY_DEFAULTS}[defaults.\"dev.test\"]\na = 1\nb = 2\n"),
    );
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(7))]));
    sys
}

#[test]
fn fleet_plan_counts_conflicts_and_new_entries_here_and_over_ssh() {
    let sys = conflict_and_new_here();
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("TestMac"), true, Rollout::default()).unwrap(),
        2,
        "a conflict and a new entry wait here"
    );
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "status --json"),
        0,
        r#"[{"status":"in_sync"},{"status":"new"}]"#,
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("B"), true, Rollout::default()).unwrap(),
        2,
        "a new entry waits on B"
    );
    sys.set_output(
        &ssh(&ctx, "C", "me@c", "status --json"),
        0,
        r#"[{"status":"in_sync"},{"status":"capture"},{"status":"unmanaged"}]"#,
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("C"), true, Rollout::default()).unwrap(),
        0,
        "a change made on C is nothing to apply"
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("plan --json")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn fleet_plan_conflicts_child() {
    if !child() {
        return;
    }
    let sys = conflict_and_new_here();
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "status --json"),
        0,
        r#"[{"status":"in_sync"},{"status":"new"}]"#,
    );
    sys.set_output(
        &ssh(&ctx, "C", "me@c", "status --json"),
        0,
        r#"[{"status":"conflict"},{"status":"apply"}]"#,
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, None, true, Rollout::default()).unwrap(),
        2
    );
}

#[test]
fn fleet_plan_shows_the_conflicts_and_new_entries_it_finds() {
    let text = printed_ok("fleet_plan_conflicts_child");
    let row = |name: &str| -> Vec<String> {
        text.lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("no row for {name}: {text}"))
            .split_whitespace()
            .map(String::from)
            .collect()
    };
    assert_eq!(
        row("TestMac (here)")[2..],
        ["0", "0", "0", "1", "1", "0"],
        "{text}"
    );
    assert_eq!(row("B ")[1..], ["1", "0", "0", "0", "1", "0"], "{text}");
    assert_eq!(row("C ")[1..], ["0", "1", "0", "1", "0", "0"], "{text}");
    assert!(text.contains("2 conflicts on 2 machines."), "{text}");
}

#[test]
fn upgrade_with_nothing_behind_child() {
    if !child() {
        return;
    }
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    let b = ssh(&ctx, "B", "me@b", "upgrade --yes");
    let c = ssh(&ctx, "C", "me@c", "upgrade --yes");
    sys.set_output(&b, 0, "OK    Nothing to upgrade on B.\n");
    sys.set_output(&c, 0, "OK    Upgraded 2 packages.\n");
    assert_eq!(
        fleet::upgrade_ssh(
            &ctx,
            Some("B,C"),
            UpgradeOptions::default().yes(true),
            Rollout::default()
        )
        .unwrap(),
        0
    );
    assert_eq!(
        fleet::upgrade_ssh(
            &ctx,
            Some("B"),
            UpgradeOptions::default().yes(true),
            Rollout::default()
        )
        .unwrap(),
        0
    );
    sys.set_output(
        &c,
        2,
        "SKIP  Nothing upgraded; 3 packages need a password, which heimr upgrade asks for in a terminal.\n",
    );
    assert_eq!(
        fleet::upgrade_ssh(
            &ctx,
            Some("B,C"),
            UpgradeOptions::default().yes(true),
            Rollout::default()
        )
        .unwrap(),
        0
    );
}

#[test]
fn a_remote_with_nothing_to_upgrade_counts_as_current_not_upgraded() {
    let text = printed_ok("upgrade_with_nothing_behind_child");
    assert!(text.contains("Upgraded on 1 machine; 1 current."), "{text}");
    assert!(
        text.contains("Nothing upgraded; 1 machine current."),
        "{text}"
    );
    assert!(
        text.contains("Nothing upgraded; 1 machine current, 1 skipped."),
        "{text}"
    );
    assert!(!text.contains("Upgraded on 2 machines"), "{text}");
    assert!(!text.contains("Upgraded on 1 machine."), "{text}");
}

#[test]
fn read_only_commands_leave_the_state_to_the_run_that_holds_the_lock() {
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    let lock = Path::new("/state.lock");
    sys.hold_lock(lock);
    let mut state = State::load_unlocked(&sys, &ctx.state_path).unwrap();
    assert_eq!(
        commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap(),
        0
    );
    assert_eq!(
        commands::status(
            &ctx,
            &mut state,
            None,
            None,
            StatusOptions::default().json(true)
        )
        .unwrap(),
        0
    );
    assert_eq!(commands::diff(&ctx, &mut state, None, None).unwrap(), 0);
    assert_eq!(
        commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap(),
        0
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("TestMac"), false, Rollout::default()).unwrap(),
        0
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("TestMac"), true, Rollout::default()).unwrap(),
        0
    );
    assert!(
        sys.file(Path::new("/state.json")).is_none(),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called("lock /state.lock"), "{:?}", sys.calls());
    let mut own = State::load(&sys, &ctx.state_path).unwrap();
    own.set("defaults/dev.test/z", "i:9".into());
    own.save(&sys).unwrap();
    let saved = sys
        .file_text(Path::new("/state.json"))
        .expect("the run holding the lock saves");
    assert!(!saved.contains("defaults/dev.test/a"), "{saved}");
    sys.release_lock(lock);
    assert_eq!(
        commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap(),
        0
    );
    let saved = sys.file_text(Path::new("/state.json")).unwrap();
    assert!(
        saved.contains("defaults/dev.test/a") && saved.contains("defaults/dev.test/z"),
        "{saved}"
    );
}

const ACTIVATE: &str =
    "/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings -u";

#[test]
fn the_agent_restarts_the_dock_but_never_finder_or_the_menu_bar() {
    let sys = setup_as("TestMac", &format!(
        "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n{ONLY_DEFAULTS}[defaults.\"com.apple.finder\"]\nAppleShowAllFiles = true\n\n[defaults.\"com.apple.dock\"]\nautohide = true\n"
    ));
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("AppleShowAllFiles", Value::Boolean(false))]),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("autohide", Value::Boolean(false))]),
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    state.set(
        "defaults/com.apple.finder/AppleShowAllFiles",
        "b:false".into(),
    );
    state.set("defaults/com.apple.dock/autohide", "b:false".into());
    assert_eq!(agent::run(&ctx, &mut state, true).unwrap(), 0);
    assert!(
        sys.called("defaults write com.apple.finder AppleShowAllFiles -bool true"),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.called("defaults write com.apple.dock autohide -bool true"),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called(ACTIVATE), "{:?}", sys.calls());
    assert!(sys.called("killall Dock"), "{:?}", sys.calls());
    for p in ["Finder", "SystemUIServer", "ControlCenter"] {
        assert!(!sys.called(&format!("killall {p}")), "{:?}", sys.calls());
    }
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(
        report.contains(
            "Finder and the menu bar show the change after their next restart, at the latest after the next login"
        ),
        "{report}"
    );
}

#[test]
fn unattended_runs_leave_the_menu_bar_running() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[menubar]\nhide_extras = [\"TimeMachine\"]\n",
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![
                Value::String(extra_path("VPN")),
                Value::String(extra_path("TimeMachine")),
            ]),
        )]),
    );
    let mut info = Vec::new();
    dict(&[(
        "CFBundleIdentifier",
        Value::String("com.apple.menuextra.TimeMachine".into()),
    )])
    .to_writer_xml(&mut info)
    .unwrap();
    sys.add_file(
        Path::new("/System/Library/CoreServices/Menu Extras/TimeMachine.menu/Contents/Info.plist"),
        &info,
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    assert_eq!(sel.len(), 1);
    let applied = commands::apply_selected(&ctx, &mut state, &sel, false).unwrap();
    assert!(
        sys.called("defaults write com.apple.systemuiserver menuExtras -array"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("killall"), "{:?}", sys.calls());
    assert!(
        applied
            .notes
            .iter()
            .any(|n| n
                == "the menu bar shows the change after its next restart, at the latest after the next login"),
        "{:?}",
        applied.notes
    );
    commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(sys.called("killall SystemUIServer"), "{:?}", sys.calls());
}

const ONLY_APPS: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\n\n";

fn restart_case(app: &str, executable: &str, ps: bool) -> FakeSystem {
    let sys = setup_as("TestMac", &format!(
        "[machine.TestMac]\n\n{ONLY_APPS}[apps.{app}]\ndomain = \"dev.test.term\"\n\n[apps.{app}.values]\nk = 1\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nupdate = false\n"
    ));
    sys.set_plist("defaults export dev.test.term -", &dict(&[("k", int(0))]));
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("update", Value::Boolean(true))]),
    );
    sys.set_output(&format!("pgrep -x {app}"), 0, "123\n");
    sys.set_output("pgrep -x Stats", 0, "456\n");
    if ps {
        let me = std::process::id();
        sys.set_output(
            "ps -A -o pid=,ppid=,comm=",
            0,
            format!(
                "    1     0 /sbin/launchd\n  800     1 {executable}\n 9000   800 /usr/bin/login\n 9001  9000 -zsh\n{me:>5}  9001 /tmp/heimr\n 9100     1 /Applications/Stats.app/Contents/MacOS/Stats\n"
            ),
        );
    }
    {
        let (ctx, mut state) = load(&sys);
        assert_eq!(
            commands::apply(
                &ctx,
                &mut state,
                Some("apps"),
                None,
                ApplyOptions::default().all(true).yes(true)
            )
            .unwrap(),
            0
        );
    }
    sys
}

#[test]
fn heimr_never_restarts_the_terminal_it_runs_in() {
    for (app, executable) in [
        ("iTerm2", "/Applications/iTerm.app/Contents/MacOS/iTerm2"),
        (
            "Ghostty",
            "/Applications/Ghostty.app/Contents/MacOS/ghostty",
        ),
    ] {
        let sys = restart_case(app, executable, true);
        assert!(
            sys.called("defaults write dev.test.term k -int 1"),
            "{:?}",
            sys.calls()
        );
        assert!(!sys.called(&format!("killall {app}")), "{:?}", sys.calls());
        assert!(!sys.called(&format!("open -a {app}")), "{:?}", sys.calls());
        assert!(
            sys.called("killall Stats") && sys.called("open -a Stats"),
            "{:?}",
            sys.calls()
        );
        assert_eq!(
            sys.calls().iter().filter(|c| c.starts_with("ps ")).count(),
            1,
            "{:?}",
            sys.calls()
        );
    }
    let sys = restart_case("iTerm2", "", false);
    assert!(
        !sys.called("killall iTerm2"),
        "without ps a terminal app stays open too: {:?}",
        sys.calls()
    );
}

#[test]
fn terminal_restart_child() {
    if !child() {
        return;
    }
    restart_case(
        "iTerm2",
        "/Applications/iTerm.app/Contents/MacOS/iTerm2",
        true,
    );
}

#[test]
fn the_terminal_heimr_runs_in_gets_a_note_instead_of_a_restart() {
    let text = printed_ok("terminal_restart_child");
    assert!(
        text.contains(
            "iTerm2 runs this heimr, so it is not restarted; quit and reopen it to see the change"
        ),
        "{text}"
    );
    assert!(!text.contains("restarting iTerm2"), "{text}");
    assert!(text.contains("restarting Stats"), "{text}");
}

#[test]
fn fleet_plan_exits_1_when_a_machine_does_not_answer() {
    let sys = fleet_in_sync_here();
    let (ctx, mut state) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "status --json"),
        255,
        "",
        "ssh: connect to host b port 22: Operation timed out\n",
    );
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("B"), true, Rollout::default()).unwrap(),
        1
    );
}

#[test]
fn fleet_counts_over_ssh() {
    use heimr::fleet::{summarize_json, Counts};
    let c = summarize_json(
        r#"[{"status":"in_sync"},{"status":"apply"},{"status":"apply"},{"status":"unmanaged"}]"#,
    )
    .unwrap();
    assert_eq!(
        c,
        Counts {
            in_sync: 1,
            apply: 2,
            capture: 0,
            conflict: 0,
            new: 0,
            unmanaged: 1,
            unread: false,
        }
    );
    let sys = setup_as(
        "TestMac",
        &format!(
            "{ONLY_DEFAULTS}[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\n"
        ),
    );
    sys.set_output(
        &format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes me@b -- {}",
            heimr::fleet::remote_command(&load(&sys).0, "B", "status --json")
        ),
        0,
        r#"[{"status":"in_sync"},{"status":"conflict"}]"#,
    );
    sys.set_output(
        &format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes me@b -- {}",
            heimr::fleet::remote_command(&load(&sys).0, "B", "plan --json")
        ),
        0,
        r#"[{"status":"apply"}]"#,
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        heimr::fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default()).unwrap(),
        0
    );
    assert!(
        sys.called(&format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes me@b -- {}",
            heimr::fleet::remote_command(&load(&sys).0, "B", "status --json")
        )),
        "{:?}",
        sys.calls()
    );
    let code =
        heimr::fleet::status_ssh(&ctx, &mut state, Some("B"), true, Rollout::default()).unwrap();
    assert_eq!(code, 2, "B has something to apply");
    let code =
        heimr::fleet::status_ssh(&ctx, &mut state, Some("C"), true, Rollout::default()).unwrap();
    assert_eq!(code, 1, "C has no SSH address, so nothing could be planned");
    assert_eq!(
        heimr::fleet::apply_with(&ctx, None, false, Rollout::default(), &fleet::Root::Plain)
            .unwrap(),
        2,
        "apply needs --yes"
    );
}

#[test]
fn fleet_apply_does_not_call_a_mac_failed_where_entries_wait_for_a_person() {
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "apply --yes"),
        2,
        "SKIP  Nothing applied; 2 entries are new or in conflict and wait for a decision.\n",
    );
    sys.set_output(
        &ssh(&ctx, "C", "me@c", "apply --yes"),
        2,
        "FAIL  unexpected argument\n",
    );
    assert_eq!(
        fleet::apply_with(
            &ctx,
            Some("B"),
            true,
            Rollout::default(),
            &fleet::Root::Plain
        )
        .unwrap(),
        0
    );
    assert_eq!(
        fleet::apply_with(
            &ctx,
            Some("C"),
            true,
            Rollout::default(),
            &fleet::Root::Plain
        )
        .unwrap(),
        1,
        "any other exit 2 stays a failure"
    );
    sys.set_output_full(
        &ssh(&ctx, "C", "me@c", "apply --yes"),
        2,
        "",
        "error: unexpected argument '--password-stdin' found\n",
    );
    assert_eq!(
        fleet::apply_with(
            &ctx,
            Some("C"),
            true,
            Rollout::default(),
            &fleet::Root::Plain
        )
        .unwrap(),
        1,
        "a usage error with nothing on stdout is a failure, not a wait"
    );
}

#[test]
fn fleet_and_setup_look_for_the_repository_where_init_puts_it() {
    let sys = fleet_in_sync_here();
    let (ctx, _) = load(&sys);
    let command = fleet::remote_command(&ctx, "B", "status --json");
    assert!(
        command.contains("[ -e \"$repo/heimr.toml\" ] || repo=\"$HOME/.config/heimr/repo\""),
        "{command}"
    );
    assert_eq!(heimr::setup::there(&ctx, "B", "status --json"), command);
}

#[test]
fn host_key_scenario() {
    if !child() {
        return;
    }
    let sys = fleet_in_sync_here();
    let (ctx, mut state) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "status --json"),
        255,
        "",
        "Host key verification failed.\n",
    );
    sys.set_output(&ssh(&ctx, "C", "me@c", "status --json"), 0, "[]");
    let code = fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn a_refused_host_key_is_named_and_one_answer_is_enough() {
    let out = rerun!("host_key_scenario");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("the host key of me@b is not known here or has changed"),
        "{text}"
    );
    assert!(text.contains("exit 0"), "C answered: {text}");
}

#[test]
fn a_report_of_a_failed_run_is_not_shown_as_a_clean_mac() {
    let failed = heimr::agent::Report {
        machine: "Mini".into(),
        at: 100,
        ok: false,
        notes: vec!["heimr.toml does not load".into()],
        ..Default::default()
    };
    let row = heimr::fleet::reported_row("Mini", &failed, 160);
    assert_eq!(row[3..8], ["", "", "", "", ""], "{row:?}");
    assert_eq!(row[8], "failed: heimr.toml does not load", "{row:?}");
    let fine = heimr::agent::Report {
        ok: true,
        in_sync: 4,
        ..failed.clone()
    };
    assert_eq!(heimr::fleet::reported_row("Mini", &fine, 160)[3], "4");
    assert_eq!(heimr::fleet::pull_summary(3, 0, 0, 1), 1);
    assert_eq!(heimr::fleet::pull_summary(3, 0, 0, 0), 0);
}

#[test]
fn unasked_summary_child() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\n\n{ONLY_DEFAULTS}[defaults.\"dev.test\"]\na = 1\n"),
    );
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    let (ctx, mut state) = load(&sys);
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "status --json"),
        0,
        r#"[{"status":"in_sync"}]"#,
    );
    fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default()).unwrap();
    fleet::status_ssh(&ctx, &mut state, Some("B,C"), false, Rollout::default()).unwrap();
}

#[test]
fn a_mac_without_an_ssh_address_is_not_counted_as_in_sync() {
    let text = printed_ok("unasked_summary_child");
    assert!(!text.contains("3 machines in sync."), "{text}");
    assert!(
        text.contains("2 machines in sync. 1 machine without an SSH address was not asked."),
        "{text}"
    );
    assert!(
        text.contains("1 machine in sync. 1 machine without an SSH address was not asked."),
        "{text}"
    );
    assert!(!text.contains("only this Mac was asked"), "{text}");
}

#[test]
fn this_mac_with_an_unreadable_entry_is_not_in_sync_either() {
    let sys = setup_as(
        "TestMac",
        &format!("{FLEET}{ONLY_DEFAULTS}[defaults.\"dev.test\"]\na = 1\n"),
    );
    sys.set_output("defaults export dev.test -", 1, "");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("TestMac"), false, Rollout::default()).unwrap(),
        1
    );
}
