use crate::support::{child, load, printed, setup_as, text};
use heimr::areas::headless::{
    commands_for, on_mac, parse_disabled, parse_pmset, to_val, update_flags, updates_of, Seen,
    UPDATE_KEYS,
};
use heimr::areas::Area;
use heimr::commands::{self, ApplyOptions, CaptureOptions, StatusOptions};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::machines::{self, Rename};
use heimr::model::{Status, Val};
use heimr::state::{Claim, Reader, State};
use std::path::{Path, PathBuf};

const PMSET: &str = "Battery Power:\n lidwake              1\n sleep                1\n displaysleep         2\nAC Power:\n Sleep On Power Button 1\n hibernatefile        /var/vm/sleepimage\n displaysleep         10\n womp                 0\n sleep                1\n disksleep            10\n autorestart          0\n";

const SERVING: &str = "Battery Power:\n sleep 0\n displaysleep 2\nAC Power:\n displaysleep 10\n womp 1\n sleep 0\n disksleep 0\n autorestart 1\n";

const DISABLED: &str = "disabled services = {\n\t\"com.openssh.sshd\" => disabled\n\t\"com.apple.screensharing\" => enabled\n\t\"com.apple.ftp-proxy\" => true\n}\n";

const WANTED: &str = "[machine.TestMac]\n\n[headless]\nsleep = 0\ndisk_sleep = 0\nwake_on_network = true\nrestart_after_power_loss = true\nremote_login = true\nscreen_sharing = true\nbluetooth_assistant = false\nupdates = \"download\"\n";

fn bool_plist(pairs: &[(&str, bool)]) -> Vec<u8> {
    let mut d = plist::Dictionary::new();
    for (k, v) in pairs {
        d.insert((*k).into(), plist::Value::Boolean(*v));
    }
    let mut out = Vec::new();
    plist::Value::Dictionary(d).to_writer_xml(&mut out).unwrap();
    out
}

fn mac_today(sys: &FakeSystem) {
    sys.set_output("pmset -g custom", 0, PMSET);
    sys.set_output("launchctl print-disabled system", 0, DISABLED);
    sys.set_output("fdesetup isactive", 1, "false\n");
    sys.add_file(
        Path::new("/Library/Preferences/com.apple.SoftwareUpdate.plist"),
        &bool_plist(&[
            ("AutomaticCheckEnabled", true),
            ("AutomaticDownload", true),
            ("AutomaticallyInstallMacOSUpdates", true),
        ]),
    );
}

fn rows_of(sys: &FakeSystem) -> Vec<(String, Status)> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("headless"), None)
        .unwrap()
        .into_iter()
        .map(|r| (r.entry.key(), r.status))
        .collect()
}

#[test]
fn pmset_is_read_from_the_power_adapter_section() {
    let ac = parse_pmset(PMSET);
    assert_eq!(ac.get("sleep"), Some(&1));
    assert_eq!(ac.get("displaysleep"), Some(&10));
    assert_eq!(ac.get("womp"), Some(&0));
    assert_eq!(
        ac.get("lidwake"),
        None,
        "a battery setting is not the AC one"
    );
    assert_eq!(ac.get("Sleep"), None);
    let only = parse_pmset("System-wide power settings:\nCurrently in use:\n sleep 0\n womp 1\n");
    assert_eq!(only.get("sleep"), Some(&0));
    assert_eq!(only.get("womp"), Some(&1));
}

#[test]
fn services_are_on_when_launchd_has_them_enabled() {
    let seen = parse_disabled(DISABLED);
    assert_eq!(seen.get("com.openssh.sshd"), Some(&false));
    assert_eq!(seen.get("com.apple.screensharing"), Some(&true));
    assert_eq!(seen.get("com.apple.ftp-proxy"), Some(&false));
    let old = parse_disabled("\t\"com.openssh.sshd\" => false\n");
    assert_eq!(old.get("com.openssh.sshd"), Some(&true));
}

#[test]
fn settings_take_only_the_values_they_can_have() {
    let int = |i: i64| toml::Value::Integer(i);
    let string = |s: &str| toml::Value::String(s.into());
    assert!(to_val("sleep", &int(0)).is_ok());
    assert!(to_val("display_sleep", &int(1440)).is_ok());
    assert!(to_val("sleep", &int(-1)).is_err());
    assert!(to_val("disk_sleep", &int(1441)).is_err());
    assert!(to_val("sleep", &toml::Value::Boolean(false)).is_err());
    assert!(to_val("remote_login", &int(1)).is_err());
    assert!(to_val("updates", &string("weekly")).is_err());
    assert!(to_val("auto_login", &toml::Value::Boolean(true)).is_err());
    assert!(to_val("auto_login", &string("-oops")).is_err());
    assert!(to_val("auto_login", &string("a b")).is_err());
    assert_eq!(
        to_val("auto_login", &toml::Value::Boolean(false)).unwrap(),
        Val::Absent
    );
    assert!(to_val("auto_login", &string("admin")).is_ok());
    let e = to_val("autologin", &toml::Value::Boolean(true)).unwrap_err();
    assert!(format!("{e:#}").contains("unknown setting"), "{e:#}");
}

#[test]
fn updates_are_named_after_the_three_switches() {
    for mode in ["install", "download", "notify", "off"] {
        let mut d = plist::Dictionary::new();
        for (k, on) in UPDATE_KEYS.iter().zip(update_flags(mode)) {
            d.insert((*k).into(), plist::Value::Boolean(on));
        }
        assert_eq!(updates_of(&d), Some(mode));
    }
    let mut mixed = plist::Dictionary::new();
    for (k, on) in UPDATE_KEYS.iter().zip([false, true, true]) {
        mixed.insert((*k).into(), plist::Value::Boolean(on));
    }
    assert_eq!(updates_of(&mixed), None);
    assert_eq!(updates_of(&plist::Dictionary::new()), None);
}

#[test]
fn macos_checks_for_updates_when_the_file_does_not_say() {
    let seen = |pairs: &[(&str, bool)]| {
        let d = plist::Value::from_reader_xml(&bool_plist(pairs)[..]).unwrap();
        updates_of(d.as_dictionary().unwrap())
    };
    for mode in ["install", "download", "notify"] {
        let [_, download, install] = update_flags(mode);
        let rest = [(UPDATE_KEYS[1], download), (UPDATE_KEYS[2], install)];
        assert_eq!(seen(&rest), Some(mode));
    }
    assert_eq!(seen(&[(UPDATE_KEYS[1], true)]), None);
    assert_eq!(seen(&[(UPDATE_KEYS[2], false)]), None);
    let mut odd = plist::Dictionary::new();
    odd.insert(UPDATE_KEYS[0].into(), plist::Value::String("on".into()));
    odd.insert(UPDATE_KEYS[1].into(), plist::Value::Boolean(false));
    odd.insert(UPDATE_KEYS[2].into(), plist::Value::Boolean(false));
    assert_eq!(updates_of(&odd), None);
}

#[test]
fn updates_stay_in_sync_after_macos_drops_the_check_from_its_file() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nupdates = \"download\"\n",
    );
    mac_today(&sys);
    let place = Path::new("/Library/Preferences/com.apple.SoftwareUpdate.plist");
    sys.add_file(
        place,
        &bool_plist(&[
            ("AutomaticDownload", true),
            ("AutomaticallyInstallMacOSUpdates", false),
        ]),
    );
    assert_eq!(rows_of(&sys)[0].1, Status::InSync);
    sys.add_file(place, &bool_plist(&[]));
    assert_eq!(rows_of(&sys)[0].1, Status::New);
}

#[test]
fn every_setting_becomes_commands_for_root() {
    let on = Val::Plist(plist::Value::Boolean(true));
    let zero = Val::Plist(plist::Value::Integer(0.into()));
    assert_eq!(
        commands_for("sleep", &zero),
        [["/usr/bin/pmset", "-a", "sleep", "0"]]
    );
    assert_eq!(
        commands_for("wake_on_network", &on),
        [["/usr/bin/pmset", "-a", "womp", "1"]]
    );
    assert_eq!(commands_for("screen_sharing", &on).len(), 2);
    assert_eq!(
        commands_for("auto_login", &Val::Absent),
        [["/usr/sbin/sysadminctl", "-autologin", "off"]]
    );
    let user = Val::Plist(plist::Value::String("admin".into()));
    assert!(commands_for("auto_login", &user)[0].contains(&"-password".to_string()));
    assert!(!commands_for("auto_login", &user)[0]
        .iter()
        .any(|w| w == "admin1"));
}

#[test]
fn status_compares_each_setting_with_what_the_mac_has() {
    let sys = setup_as("TestMac", WANTED);
    mac_today(&sys);
    let rows = rows_of(&sys);
    let status = |key: &str| {
        rows.iter()
            .find(|(k, _)| k == &format!("headless/{key}"))
            .map(|(_, s)| *s)
            .unwrap_or_else(|| panic!("no {key} in {rows:?}"))
    };
    for key in [
        "sleep",
        "disk_sleep",
        "wake_on_network",
        "restart_after_power_loss",
        "remote_login",
        "bluetooth_assistant",
        "updates",
    ] {
        assert_eq!(status(key), Status::New, "{key}");
    }
    assert_eq!(status("screen_sharing"), Status::InSync);

    let laptop = setup_as("TestMac", WANTED);
    mac_today(&laptop);
    laptop.set_output("pmset -g custom", 0, " sleep 0\n disksleep 0\n womp 1\n");
    let rows = rows_of(&laptop);
    assert!(
        rows.contains(&(
            "headless/restart_after_power_loss".into(),
            Status::Unreadable
        )),
        "{rows:?}"
    );
    assert!(
        rows.contains(&("headless/sleep".into(), Status::InSync)),
        "{rows:?}"
    );
}

#[test]
fn nothing_is_read_while_heimr_toml_has_no_headless_section() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    assert!(rows_of(&sys).is_empty());
    assert!(!sys.called("pmset -g custom"));
    assert!(!sys.called("launchctl print-disabled system"));
}

fn apply_here(sys: &FakeSystem, terminal: bool) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    commands::apply(
        &ctx,
        &mut state,
        Some("headless"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap()
}

fn sudo_ok(sys: &FakeSystem, steps: &[&str]) {
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    for step in steps {
        sys.set_output(&format!("/usr/bin/sudo -n {step}"), 0, "");
    }
}

#[test]
fn apply_runs_each_setting_as_root_then_drops_sudo_credentials() {
    let sys = setup_as("TestMac", WANTED);
    mac_today(&sys);
    let steps = [
        "/usr/bin/pmset -a sleep 0",
        "/usr/bin/pmset -a disksleep 0",
        "/usr/bin/pmset -a womp 1",
        "/usr/bin/pmset -a autorestart 1",
        "/usr/sbin/systemsetup -f -setremotelogin on",
        "/usr/bin/defaults write /Library/Preferences/com.apple.Bluetooth BluetoothAutoSeekKeyboard -bool false",
        "/usr/bin/defaults write /Library/Preferences/com.apple.Bluetooth BluetoothAutoSeekPointingDevice -bool false",
        "/usr/bin/defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticallyInstallMacOSUpdates -bool false",
    ];
    sudo_ok(&sys, &steps);
    sys.set_output("/usr/bin/sudo -n /usr/bin/defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticCheckEnabled -bool true", 0, "");
    sys.set_output("/usr/bin/sudo -n /usr/bin/defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticDownload -bool true", 0, "");
    assert_eq!(
        apply_here(&sys, true),
        1,
        "the fake keeps its old values, so the check after apply still reports them as different"
    );
    let calls = sys.calls();
    for step in steps {
        assert!(
            sys.called(&format!("/usr/bin/sudo -n {step}")),
            "{step}\n{calls:?}"
        );
    }
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("/usr/bin/sudo") && c.contains("screensharing")),
        "already on: {calls:?}"
    );
    let last_root = calls
        .iter()
        .rposition(|c| c.starts_with("/usr/bin/sudo -n /usr"))
        .unwrap();
    let dropped = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(last_root < dropped);
}

#[test]
fn without_a_terminal_nothing_runs_as_root() {
    let sys = setup_as("TestMac", WANTED);
    mac_today(&sys);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    assert_eq!(apply_here(&sys, false), 1);
    assert!(
        !sys.calls()
            .iter()
            .any(|c| c.starts_with("/usr/bin/sudo -n /usr")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn only_an_automatic_login_left_asks_for_the_screen_and_not_for_root() {
    let screen = "headless auto_login asks for the password of that account; run heimr apply headless --all in a terminal at the screen of that Mac, outside tmux";
    let root = "headless settings need root; run `heimr apply headless --all` in a terminal";
    for (more, said) in [("", vec![screen]), ("disk_sleep = 0\n", vec![screen, root])] {
        let config = format!("[machine.TestMac]\n\n[headless]\nauto_login = \"admin\"\n{more}");
        let sys = setup_as("TestMac", &config);
        mac_today(&sys);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
        let entries: Vec<_> = rows.iter().map(|r| &r.entry).collect();
        let done = heimr::areas::headless::apply_entries(&ctx, &entries).unwrap();
        assert_eq!(done.notes, said);
        assert!(done.keys.is_empty(), "{:?}", done.keys);
        assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
    }
}

#[test]
fn over_ssh_the_command_for_the_screen_is_named() {
    let sys = login_mac(None, (0, "right\n"));
    sys.set_output("launchctl managername", 0, "Background\n");
    sys.set_variable("SSH_CONNECTION", "100.64.0.1 50000 100.64.0.2 22");
    assert_eq!(
        login_done(&sys).notes,
        ["headless auto_login is left out here, because heimr needs a terminal at the screen of this Mac for it, outside tmux; run heimr apply headless --all there"]
    );
    let (mut ctx, state) = load(&sys);
    ctx.terminal = true;
    let mut entry = commands::collect(&ctx, &state, Some("headless"), None)
        .unwrap()
        .remove(0)
        .entry;
    entry.repo = Some(Val::Plist("kiosk".into()));
    let notes = heimr::areas::headless::apply_entries(&ctx, &[&entry])
        .unwrap()
        .notes;
    assert!(
        notes[0].ends_with("; run the same command there"),
        "{notes:?}"
    );
}

#[test]
fn file_vault_scenario() {
    if !child() {
        return;
    }
    for vault in ["true\n", "false\n"] {
        let sys = login_mac(None, (0, "right\n"));
        logged_in_before(&sys, "admin");
        sys.set_output("fdesetup isactive", 0, vault);
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("headless"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
        let options = CaptureOptions::default().all(true).yes(true);
        let to = options.to(Some("here")).move_in_sync(true);
        commands::capture_to(&ctx, &mut state, Some("headless"), None, to).unwrap();
        println!("{}", text(&sys).replace('\n', " "));
        println!("====");
    }
}

#[test]
fn status_says_that_file_vault_stops_the_automatic_login() {
    let out = printed!("file_vault_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (on, off) = flat.split_once("====").unwrap();
    let why = "macOS does not log anyone in automatically while FileVault is on";
    assert!(on.contains(why), "{out}");
    assert!(!off.contains(why), "{out}");
    for part in [on, off] {
        let own = "[machine.TestMac.headless] auto_login = \"admin\"";
        assert!(part.contains(own), "{out}");
    }
}

#[test]
fn headless_on_stops_before_it_replaces_an_account_other_macs_get() {
    let start = TWO_WITH_SERVER.replace(
        "[profile.server]",
        "[profile.server.headless]\nauto_login = \"kiosk\"",
    );
    let sys = setup_as("TestMac", &start);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let to = Some("profile:server");
    let err = commands::headless_on(&ctx, &mut state, to, Some("admin")).unwrap_err();
    let err = err.to_string();
    assert!(err.contains("profile:server"), "{err}");
    assert!(err.contains("kiosk") && err.contains("admin"), "{err}");
    assert_eq!(text(&sys), start);
    assert!(sys.file(&commands::before_path(&ctx)).is_none());
    commands::headless_on(&ctx, &mut state, to, Some("Kiosk")).unwrap();
    commands::headless_on(&ctx, &mut state, None, Some("admin")).unwrap();
    assert!(
        text(&sys).contains("auto_login = \"admin\""),
        "{}",
        text(&sys)
    );
}

#[test]
fn headless_on_replaces_an_account_in_a_layer_no_other_mac_has() {
    let profile = "[machine.TestMac]\nprofiles = [\"server\"]\n\n[machine.Other]\n\n[profile.server.headless]\nauto_login = \"kiosk\"\n";
    let shared = "[headless]\nauto_login = \"kiosk\"\n\n[machine.TestMac]\n";
    let both = format!("{shared}\n[machine.Other]\n");
    for (config, to, free) in [
        (profile, "profile:server", true),
        (shared, "shared", true),
        (&*both, "shared", false),
    ] {
        let sys = setup_as("TestMac", config);
        mac_today(&sys);
        let (ctx, mut state) = load(&sys);
        let done = commands::headless_on(&ctx, &mut state, Some(to), Some("admin"));
        assert_eq!(done.is_ok(), free, "{config}: {done:?}");
        let written = text(&sys).contains("auto_login = \"admin\"");
        assert_eq!(written, free, "{config}");
    }
}

#[test]
fn remote_login_stays_on_while_heimr_runs_over_ssh() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nremote_login = false\n",
    );
    sys.set_output("pmset -g custom", 0, PMSET);
    sys.set_output(
        "launchctl print-disabled system",
        0,
        "\t\"com.openssh.sshd\" => enabled\n",
    );
    sys.set_variable("SSH_CONNECTION", "100.64.0.1 50000 100.64.0.2 22");
    sudo_ok(&sys, &["/usr/sbin/systemsetup -f -setremotelogin off"]);
    apply_here(&sys, true);
    assert!(!sys.called("/usr/bin/sudo -n /usr/sbin/systemsetup -f -setremotelogin off"));
}

#[test]
fn auto_login_waits_while_file_vault_is_on() {
    for (vault, runs) in [("true\n", false), ("false\n", true), ("", false)] {
        let sys = setup_as(
            "TestMac",
            "[machine.TestMac]\n\n[headless]\nauto_login = \"admin\"\n",
        );
        sys.set_output("fdesetup isactive", 0, vault);
        sys.set_output("/usr/bin/sudo -n true", 0, "");
        let set = "/usr/bin/sudo /usr/sbin/sysadminctl -autologin set -userName admin -password -";
        sys.set_output(set, 0, "");
        apply_here(&sys, true);
        assert_eq!(
            sys.called(set),
            runs,
            "FileVault {vault:?}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn capture_keeps_what_the_mac_has() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nsleep = 0\nwake_on_network = true\nupdates = \"off\"\nauto_login = \"admin\"\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("headless"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let toml = text(&sys);
    for line in [
        "sleep = 1",
        "wake_on_network = false",
        "updates = \"install\"",
        "auto_login = false",
    ] {
        assert!(toml.contains(line), "{line} in\n{toml}");
    }
}

#[test]
fn check_names_invalid_headless_values() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nsleep = \"never\"\nbluetooth = false\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("headless sleep")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("headless bluetooth")),
        "{problems:?}"
    );
}

#[test]
fn headless_on_writes_the_preset_and_keeps_what_the_mac_had() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::headless_on(&ctx, &mut state, None, None).unwrap(),
        0
    );
    let toml = text(&sys);
    for line in [
        "[machine.TestMac.headless]",
        "sleep = 0",
        "disk_sleep = 0",
        "wake_on_network = true",
        "restart_after_power_loss = true",
        "remote_login = true",
        "screen_sharing = true",
        "bluetooth_assistant = false",
        "updates = \"download\"",
    ] {
        assert!(toml.contains(line), "{line} in\n{toml}");
    }
    assert!(!toml.contains("auto_login"), "{toml}");
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("/usr/bin/sudo")),
        "without a terminal nothing runs as root: {:?}",
        sys.calls()
    );
    let before: serde_json::Value =
        serde_json::from_slice(&sys.file(&commands::before_path(&ctx)).unwrap()).unwrap();
    assert_eq!(before["sleep"], 1);
    assert_eq!(before["disk_sleep"], 10);
    assert_eq!(before["wake_on_network"], false);
    assert_eq!(before["remote_login"], false);
    assert_eq!(before["screen_sharing"], true);
    assert_eq!(before["bluetooth_assistant"], true);
    assert_eq!(before["updates"], "install");

    sys.set_output(
        "pmset -g custom",
        0,
        " sleep 0\n disksleep 0\n womp 1\n autorestart 1\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    let again: serde_json::Value =
        serde_json::from_slice(&sys.file(&commands::before_path(&ctx)).unwrap()).unwrap();
    assert_eq!(
        again["sleep"], 1,
        "a second headless on keeps the values saved by the first"
    );
}

#[test]
fn headless_on_takes_a_layer_and_an_account_to_log_in() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("shared"), Some("admin")).unwrap();
    let toml = text(&sys);
    assert!(toml.contains("\n[headless]\n"), "{toml}");
    assert!(toml.contains("auto_login = \"admin\""), "{toml}");
    assert!(!toml.contains("[machine.TestMac.headless]"), "{toml}");
    let err = commands::headless_on(&ctx, &mut state, None, Some("-x")).unwrap_err();
    assert!(format!("{err:#}").contains("auto_login"), "{err:#}");
}

#[test]
fn a_layer_of_other_macs_is_refused_without_talk_of_another_command() {
    let toml = "[machine.TestMac]\n\n[profile.build]\n";
    let sys = setup_as("TestMac", toml);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let err = commands::headless_on(&ctx, &mut state, Some("profile:build"), None);
    let err = format!("{:#}", err.unwrap_err());
    let said = "profile:build does not apply to this Mac (TestMac), and the values of this Mac only fit into ";
    assert!(err.contains(said), "{err}");
    assert!(!err.contains("capture"), "{err}");
    assert_eq!(text(&sys), toml);
}

#[test]
fn headless_off_restores_the_mac_and_removes_the_section() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    sys.set_output(
        "pmset -g custom",
        0,
        PMSET.replacen("sleep                1", "sleep                5", 1),
    );
    let (ctx, mut state) = load(&sys);
    let err = commands::headless_off(&ctx, None).unwrap_err();
    assert!(
        format!("{err:#}").contains("no values saved by heimr headless on"),
        "{err:#}"
    );
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output("pmset -g custom", 0, SERVING);
    let back = [
        "/usr/bin/pmset -b sleep 5",
        "/usr/bin/pmset -c sleep 1",
        "/usr/bin/pmset -c disksleep 10",
        "/usr/bin/pmset -c womp 0",
        "/usr/bin/pmset -c autorestart 0",
    ];
    sudo_ok(&sys, &back);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(
        commands::headless_off(&ctx, None).unwrap(),
        0,
        "{:?}",
        sys.calls()
    );
    for step in back {
        assert!(
            sys.called(&format!("/usr/bin/sudo -n {step}")),
            "{step}: {:?}",
            sys.calls()
        );
    }
    assert!(
        !sys.calls().iter().any(|c| c.contains("setremotelogin")),
        "{:?}",
        sys.calls()
    );
    assert!(!text(&sys).contains("headless"), "{}", text(&sys));
    assert!(sys.file(&commands::before_path(&ctx)).is_none());
}

#[test]
fn headless_off_keeps_the_old_values_when_a_step_fails() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output(
        "pmset -g custom",
        0,
        "Battery Power:\n sleep 1\nAC Power:\n sleep 0\n disksleep 10\n womp 0\n autorestart 0\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_full(
        "/usr/bin/sudo -n /usr/bin/pmset -c sleep 1",
        1,
        "",
        "pmset: no permission\n",
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 1);
    assert!(sys.file(&commands::before_path(&ctx)).is_some());
}

const UNREAD: &str = "heimr could not read disk_sleep, restart_after_power_loss, sleep, wake_on_network on this Mac, so heimr headless off cannot restore the old values; note them by hand if needed later";

#[test]
fn unread_values_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    sys.set_output("pmset -g custom", 1, "");
    let (ctx, mut state) = load(&sys);
    for name in ["first", "again"] {
        println!("== {name}");
        commands::headless_on(&ctx, &mut state, None, None).unwrap();
    }
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let back = "/usr/bin/sudo -n /usr/bin/defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticallyInstallMacOSUpdates -bool true";
    sys.set_output(back, 0, "");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    println!("== off");
    println!("exit {}", commands::headless_off(&ctx, None).unwrap());
    println!("== absent");
    sys.set_output(
        "pmset -g custom",
        0,
        "AC Power:\n sleep 1\n disksleep 10\n womp 0\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    println!("== end");
}

#[test]
fn one_unread_value_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    sys.set_unreadable(Path::new(
        "/Library/Preferences/com.apple.SoftwareUpdate.plist",
    ));
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
}

#[test]
fn headless_on_names_the_one_value_it_could_not_read() {
    let out = printed!("one_unread_value_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "heimr could not read updates on this Mac, so heimr headless off cannot restore the old value; note it by hand if needed later";
    assert!(flat.contains(why), "{out}");
}

#[test]
fn headless_on_names_the_values_it_could_not_read() {
    let out = printed!("unread_values_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches(UNREAD).count(), 1, "{out}");
    assert_eq!(flat.matches("could not read").count(), 1 + 4, "{out}");
    let why = "headless sleep: heimr could not read the previous value when heimr headless on ran, so it remains unchanged";
    assert!(flat.contains(why), "{out}");
    let end = "0 settings restored; headless disk_sleep, headless restart_after_power_loss, headless sleep, headless wake_on_network had no saved value and remain unchanged.";
    assert!(flat.contains(end) && flat.contains("exit 1"), "{out}");
    assert!(!flat.contains("no previous value was recorded"), "{out}");
}

#[test]
fn values_saved_for_a_run_that_wrote_nothing_do_not_stay() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let place = commands::before_path(&ctx);
    let refused = "write /repo/heimr.toml.tmp";
    sys.fail_once(refused);
    commands::headless_on(&ctx, &mut state, None, None).unwrap_err();
    assert!(sys.called("write /headless-before.json"));
    assert!(sys.file(&place).is_none());

    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    let before = sys.file_text(&place);
    assert!(before.is_some());
    let (ctx, mut state) = load(&sys);
    sys.fail_once(refused);
    commands::headless_on(&ctx, &mut state, Some("shared"), Some("admin")).unwrap_err();
    assert_eq!(sys.file_text(&place), before);
}

#[test]
fn headless_off_fails_when_the_saved_values_cannot_go() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    sys.fail_once("remove /headless-before.json");
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 1);
    assert!(sys.file(&commands::before_path(&ctx)).is_some());
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 0);
    assert!(sys.file(&commands::before_path(&ctx)).is_none());
}

#[test]
fn headless_off_keeps_the_old_values_when_one_cannot_be_read() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output("pmset -g custom", 1, "");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 1);
    assert!(sys.file(&commands::before_path(&ctx)).is_some());
}

#[test]
fn a_password_on_stdin_gets_root_without_a_terminal() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nsleep = 0\nauto_login = \"admin\"\n",
    );
    mac_today(&sys);
    sys.set_output("/usr/bin/sudo -S -v -p ", 0, "");
    sys.set_output("/usr/bin/sudo -n /usr/bin/pmset -a sleep 0", 0, "");
    let (mut ctx, mut state) = load(&sys);
    ctx.password = Some("pw".into());
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("headless"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert_eq!(
        sys.input_of("/usr/bin/sudo -S -v -p ").as_deref(),
        Some(&b"pw\n"[..])
    );
    assert!(
        sys.called("/usr/bin/sudo -n /usr/bin/pmset -a sleep 0"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("sysadminctl")),
        "the account password for auto_login needs a terminal: {:?}",
        sys.calls()
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("pw")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn apply_takes_a_password_on_stdin_from_the_command_line() {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("heimr-password-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    let off: String = heimr::areas::AreaKind::ALL
        .iter()
        .map(|a| format!("{} = false\n", a.name()))
        .collect();
    std::fs::write(
        dir.join("repo/heimr.toml"),
        format!("[machine.T]\n\n[manage]\n{off}"),
    )
    .unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .arg("--repo")
        .arg(dir.join("repo"))
        .args(["--machine", "T", "--state"])
        .arg(dir.join("state.json"))
        .args(["apply", "--yes", "--password-stdin"])
        .env("HEIMR_HOME", &dir)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("HEIMR_REPO")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"not used\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(!said.contains("not used"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pmset_without_an_answer_is_reported_as_unread() {
    let unread = on_mac(&Seen::default(), "sleep").unwrap_err();
    assert!(
        unread.contains("pmset -g custom could not be read"),
        "{unread}"
    );
    let seen = Seen {
        pmset: Some(Default::default()),
        ..Default::default()
    };
    let missing = on_mac(&seen, "sleep").unwrap_err();
    assert!(missing.contains("has no sleep setting"), "{missing}");
}

#[test]
fn headless_off_also_takes_back_a_key_a_later_headless_on_added() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    commands::headless_on(&ctx, &mut state, None, Some("admin")).unwrap();
    let before: serde_json::Value =
        serde_json::from_slice(&sys.file(&commands::before_path(&ctx)).unwrap()).unwrap();
    assert!(before.get("auto_login").is_some(), "{before}");
    assert!(
        text(&sys).contains("auto_login = \"admin\""),
        "{}",
        text(&sys)
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    commands::headless_off(&ctx, None).unwrap();
    assert!(!text(&sys).contains("auto_login"), "{}", text(&sys));
}

#[test]
fn headless_off_finds_the_layer_headless_on_wrote_to() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("shared"), None).unwrap();
    assert!(text(&sys).contains("\n[headless]\n"), "{}", text(&sys));
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    commands::headless_off(&ctx, None).unwrap();
    assert!(!text(&sys).contains("sleep = 0"), "{}", text(&sys));
}

#[test]
fn headless_off_puts_back_a_value_the_layer_had_before() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.TestMac.headless]\nsleep = 10\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    assert!(text(&sys).contains("sleep = 0"), "{}", text(&sys));
    sys.set_output(
        "pmset -g custom",
        0,
        " sleep 0\n disksleep 0\n womp 1\n autorestart 1\n",
    );
    sudo_ok(
        &sys,
        &[
            "/usr/bin/pmset -a sleep 1",
            "/usr/bin/pmset -a disksleep 10",
            "/usr/bin/pmset -a womp 0",
            "/usr/bin/pmset -a autorestart 0",
        ],
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let _ = commands::headless_off(&ctx, None);
    assert!(text(&sys).contains("sleep = 10"), "{}", text(&sys));
}

fn headless_until_off(config: &str, change: &dyn Fn(&FakeSystem)) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output("pmset -g custom", 0, SERVING);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
    commands::remember_in_sync(&rows, &mut state);
    state.save(&sys).unwrap();
    change(&sys);
    let back = [
        "/usr/bin/pmset -b sleep 1",
        "/usr/bin/pmset -c sleep 1",
        "/usr/bin/pmset -c disksleep 10",
        "/usr/bin/pmset -c womp 0",
        "/usr/bin/pmset -c autorestart 0",
    ];
    sudo_ok(&sys, &back);
    for step in back {
        sys.set_output_after(
            &format!("/usr/bin/sudo -n {step}"),
            "pmset -g custom",
            0,
            PMSET,
        );
    }
    sys
}

#[test]
fn headless_off_remembers_the_values_both_sides_have_again() {
    let shared = "[machine.TestMac]\n\n[headless]\ndisk_sleep = 10\n";
    let sys = headless_until_off(shared, &|_| {});
    let last = |sys: &FakeSystem, key: &str| {
        let (_, state) = load(sys);
        state.get(&format!("headless/{key}")).map(String::from)
    };
    assert_eq!(last(&sys, "disk_sleep").as_deref(), Some("i:0"));
    assert_eq!(terminal_off(&sys, None), 0, "{:?}", sys.calls());
    assert_eq!(text(&sys), shared);
    assert_eq!(last(&sys, "disk_sleep").as_deref(), Some("i:10"));
    assert_eq!(last(&sys, "sleep"), None, "no layer sets it any more");
}

fn rename_in_config(sys: &FakeSystem, from: &str, to: &str) {
    let renamed = text(sys).replace(from, to);
    sys.add_file(Path::new("/repo/heimr.toml"), renamed.as_bytes());
}

fn loaded_as<'a>(sys: &'a FakeSystem, machine: &str) -> Ctx<'a> {
    Ctx::load(
        sys,
        Some("/repo".into()),
        Some(machine.into()),
        Some("/state.json".into()),
    )
    .unwrap()
}

fn off_as(sys: &FakeSystem, machine: &str, to: Option<&str>) -> anyhow::Result<i32> {
    let mut ctx = loaded_as(sys, machine);
    ctx.terminal = true;
    commands::headless_off(&ctx, to)
}

#[test]
fn headless_off_finds_its_section_after_the_mac_was_renamed() {
    let config = "[machine.TestMac]\n\n[machine.TestMac.headless]\nsleep = 10\n";
    let sys = headless_until_off(config, &|sys| {
        rename_in_config(sys, "machine.TestMac", "machine.Studio");
    });
    assert_eq!(off_as(&sys, "Studio", None).unwrap(), 0);
    assert_eq!(text(&sys), config.replace("TestMac", "Studio"));
}

#[test]
fn headless_off_stops_before_it_restores_when_a_renamed_profile_still_sets_the_values() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nprofiles = [\"server\"]\n\n[profile.server]\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), None).unwrap();
    rename_in_config(&sys, "server", "rack");
    let err = off_as(&sys, "TestMac", None).unwrap_err().to_string();
    assert!(
        err.contains("heimr headless off --to profile:rack"),
        "{err}"
    );
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
    let before = commands::before_path(&ctx);
    assert!(sys.file(&before).is_some());
    let _ = off_as(&sys, "TestMac", Some("profile:rack"));
    assert!(!text(&sys).contains("headless"), "{}", text(&sys));
    assert!(sys.file(&before).is_none());
}

fn on_for_a_deleted_profile(section: &str) -> FakeSystem {
    let config = format!(
        "[machine.TestMac]\nprofiles = [\"rack\", \"server\"]\n\n[profile.rack]\n\n[profile.server.headless]\nsleep = 5\n\n{section}"
    );
    let sys = setup_as("TestMac", &config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), None).unwrap();
    let left = config
        .replace(", \"server\"", "")
        .replace("[profile.server.headless]\nsleep = 5\n\n", "");
    sys.add_file(Path::new("/repo/heimr.toml"), left.as_bytes());
    sys
}

#[test]
fn headless_off_leaves_sections_alone_that_cannot_be_the_deleted_profile() {
    for section in [
        "[headless]\ndisk_sleep = 30\n",
        "[machine.TestMac.headless]\ndisk_sleep = 30\n",
    ] {
        let sys = on_for_a_deleted_profile(section);
        let before = text(&sys);
        off_as(&sys, "TestMac", None).unwrap();
        assert_eq!(text(&sys), before);
        assert!(sys.called("remove /headless-before.json"));
    }
}

#[test]
fn headless_off_names_a_way_that_leaves_another_profile_alone() {
    let sys = on_for_a_deleted_profile("[profile.rack.headless]\ndisk_sleep = 30\n");
    let before = text(&sys);
    let err = off_as(&sys, "TestMac", None).unwrap_err().to_string();
    assert!(err.contains("headless off --to profile:rack`"), "{err}");
    assert!(err.contains("headless off --to here`"), "{err}");
    off_as(&sys, "TestMac", Some("here")).unwrap();
    assert_eq!(text(&sys), before);
    assert!(sys.called("remove /headless-before.json"));

    let own = "[profile.rack.headless]\ndisk_sleep = 30\n\n[machine.TestMac.headless]\nsleep = 7\n";
    let sys = on_for_a_deleted_profile(own);
    let err = off_as(&sys, "TestMac", None).unwrap_err().to_string();
    assert!(!err.contains("--to here"), "{err}");
}

#[test]
fn headless_off_puts_back_an_auto_login_a_later_headless_on_replaced() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.TestMac.headless]\nauto_login = \"kiosk\"\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, Some("admin")).unwrap();
    assert!(
        text(&sys).contains("auto_login = \"admin\""),
        "{}",
        text(&sys)
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let _ = commands::headless_off(&ctx, None);
    assert!(
        text(&sys).contains("auto_login = \"kiosk\""),
        "{}",
        text(&sys)
    );
}

fn terminal_off(sys: &FakeSystem, to: Option<&str>) -> i32 {
    let (mut ctx, _) = load(sys);
    ctx.terminal = true;
    commands::headless_off(&ctx, to).unwrap()
}

#[test]
fn headless_off_for_one_of_two_layers_keeps_the_saved_values() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    commands::headless_on(&ctx, &mut state, Some("shared"), None).unwrap();
    assert_eq!(terminal_off(&sys, Some("shared")), 0);
    assert!(!text(&sys).contains("\n[headless]\n"), "{}", text(&sys));
    assert!(
        text(&sys).contains("[machine.TestMac.headless]"),
        "{}",
        text(&sys)
    );
    assert!(
        sys.file(&commands::before_path(&ctx)).is_some(),
        "the other layer still needs the saved values"
    );
    assert_eq!(terminal_off(&sys, None), 0);
    assert!(!text(&sys).contains("headless"), "{}", text(&sys));
    assert!(sys.file(&commands::before_path(&ctx)).is_none());
}

#[test]
fn headless_off_refuses_a_layer_headless_on_never_wrote_to() {
    let shared = "[machine.TestMac]\n\n[headless]\ndisk_sleep = 10\nsleep = 0\n";
    let sys = headless_until_off(shared, &|_| {});
    let before = text(&sys);
    let err = off_as(&sys, "TestMac", Some("shared")).unwrap_err();
    let err = err.to_string();
    assert!(err.contains("wrote to machine:TestMac"), "{err}");
    assert!(err.contains("not to shared"), "{err}");
    assert_eq!(text(&sys), before);
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());

    let sys = on_for_a_deleted_profile("[headless]\ndisk_sleep = 30\n");
    let (before, saved) = (text(&sys), sys.file(Path::new("/headless-before.json")));
    let err = off_as(&sys, "TestMac", Some("shared")).unwrap_err();
    assert!(err.to_string().contains("not to shared"), "{err}");
    assert_eq!(text(&sys), before);
    assert_eq!(sys.file(Path::new("/headless-before.json")), saved);
}

#[test]
fn headless_off_restores_each_update_key_and_deletes_the_ones_that_were_absent() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let place = Path::new("/Library/Preferences/com.apple.SoftwareUpdate.plist");
    sys.add_file(place, &bool_plist(&[("AutomaticCheckEnabled", false)]));
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.add_file(
        place,
        &bool_plist(&[
            ("AutomaticCheckEnabled", true),
            ("AutomaticDownload", true),
            ("AutomaticallyInstallMacOSUpdates", false),
        ]),
    );
    let domain = "/Library/Preferences/com.apple.SoftwareUpdate";
    let back = [
        format!("/usr/bin/defaults write {domain} AutomaticCheckEnabled -bool false"),
        format!("/usr/bin/defaults delete {domain} AutomaticDownload"),
        format!("/usr/bin/defaults delete {domain} AutomaticallyInstallMacOSUpdates"),
    ];
    let steps: Vec<&str> = back.iter().map(String::as_str).collect();
    sudo_ok(&sys, &steps);
    assert_eq!(terminal_off(&sys, None), 0, "{:?}", sys.calls());
    for step in steps {
        assert!(
            sys.called(&format!("/usr/bin/sudo -n {step}")),
            "{step}: {:?}",
            sys.calls()
        );
    }
    assert!(sys.file(&commands::before_path(&ctx)).is_none());
}

const BLUETOOTH: &str = "/Library/Preferences/com.apple.Bluetooth";
const SEEK: [&str; 2] = [
    "BluetoothAutoSeekKeyboard",
    "BluetoothAutoSeekPointingDevice",
];

fn bluetooth_off(
    before: &[(&str, bool)],
    now: &[(&str, bool)],
    saved_by_older: bool,
) -> Vec<String> {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let place = PathBuf::from(format!("{BLUETOOTH}.plist"));
    sys.add_file(&place, &bool_plist(before));
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    let kept = commands::before_path(&ctx);
    if saved_by_older {
        let saved = sys.file(&kept).unwrap();
        let mut saved: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        let gone = saved.as_object_mut().unwrap().remove("bluetooth_values");
        assert!(gone.is_some());
        sys.add_file(&kept, &serde_json::to_vec(&saved).unwrap());
    }
    sys.add_file(&place, &bool_plist(now));
    sudo_ok(&sys, &[]);
    for key in SEEK {
        for step in [
            format!("delete {BLUETOOTH} {key}"),
            format!("write {BLUETOOTH} {key} -bool true"),
        ] {
            sys.set_output(&format!("/usr/bin/sudo -n /usr/bin/defaults {step}"), 0, "");
        }
    }
    assert_eq!(terminal_off(&sys, None), 0, "{:?}", sys.calls());
    let start = "/usr/bin/sudo -n /usr/bin/defaults ";
    let calls = sys.calls().into_iter();
    calls
        .filter_map(|c| Some(c.strip_prefix(start)?.replace(&format!("{BLUETOOTH} "), "")))
        .collect()
}

#[test]
fn headless_off_puts_each_bluetooth_key_back_as_it_was() {
    let [keyboard, mouse] = SEEK;
    let off = [(keyboard, false), (mouse, false)];
    let gone = |key: &str| format!("delete {key}");
    let on = |key: &str| format!("write {key} -bool true");
    assert_eq!(
        bluetooth_off(&[], &off, false),
        [gone(keyboard), gone(mouse)]
    );
    assert_eq!(
        bluetooth_off(&[(mouse, true)], &off, false),
        [gone(keyboard), on(mouse)]
    );
    let since = [(keyboard, true), (mouse, false)];
    assert_eq!(bluetooth_off(&[], &since, false), [gone(mouse)]);
    assert!(bluetooth_off(&[], &[], false).is_empty());
    assert_eq!(bluetooth_off(&[], &off, true), [on(keyboard), on(mouse)]);
}

fn bluetooth_back(before: [plist::Value; 2]) -> (i32, Vec<String>) {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let place = PathBuf::from(format!("{BLUETOOTH}.plist"));
    let had: plist::Dictionary = SEEK.map(String::from).into_iter().zip(before).collect();
    let mut file = Vec::new();
    plist::Value::Dictionary(had)
        .to_writer_xml(&mut file)
        .unwrap();
    sys.add_file(&place, &file);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.add_file(&place, &bool_plist(&SEEK.map(|key| (key, false))));
    sudo_ok(&sys, &[]);
    sys.set_output_prefix("/usr/bin/sudo -n /usr/bin/defaults", 0, "");
    let code = terminal_off(&sys, None);
    let mut calls = sys.calls();
    calls.retain(|c| c.starts_with("/usr/bin/sudo -n /usr/bin/defaults"));
    (code, calls)
}

#[test]
fn headless_off_puts_bluetooth_keys_stored_as_text_back_as_text() {
    let text = |t: &str| plist::Value::String(t.into());
    let (code, calls) = bluetooth_back([text("1"), text("0")]);
    let write = |key: &str, t: &str| {
        format!("/usr/bin/sudo -n /usr/bin/defaults write {BLUETOOTH} {key} -string {t}")
    };
    assert_eq!(calls, [write(SEEK[0], "1"), write(SEEK[1], "0")]);
    assert_eq!(code, 0);
}

#[test]
fn headless_off_does_not_claim_to_restore_a_bluetooth_key_it_could_not_save() {
    let (code, calls) = bluetooth_back([plist::Value::Real(1.0), plist::Value::Boolean(true)]);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].contains(SEEK[1]), "{calls:?}");
    assert_eq!(code, 1);
}

#[test]
fn headless_off_reads_a_file_an_older_version_saved() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.TestMac.headless]\nsleep = 0\n",
    );
    mac_today(&sys);
    sys.set_output("pmset -g custom", 0, SERVING);
    let (ctx, _) = load(&sys);
    sys.add_file(
        &commands::before_path(&ctx),
        br#"{"sleep": 1, "layers": ["machine:TestMac"], "repo": {"machine:TestMac": {}}}"#,
    );
    sudo_ok(&sys, &["/usr/bin/pmset -a sleep 1"]);
    assert_eq!(terminal_off(&sys, None), 0, "{:?}", sys.calls());
    assert!(
        sys.called("/usr/bin/sudo -n /usr/bin/pmset -a sleep 1"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn headless_off_without_a_saved_value_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, _) = load(&sys);
    sys.add_file(
        &commands::before_path(&ctx),
        br#"{"updates": null, "layers": ["machine:TestMac"], "repo": {}}"#,
    );
    println!("off {}", terminal_off(&sys, None));
}

#[test]
fn headless_off_says_which_setting_it_could_not_restore() {
    let out = printed!("headless_off_without_a_saved_value_scenario");
    assert!(
        out.contains("headless updates had no saved value and remains unchanged."),
        "{out}"
    );
    assert!(!out.contains("back to its previous values"), "{out}");
    assert!(out.contains("off 1"), "{out}");
}

#[test]
fn full_disk_access_is_named_when_systemsetup_says_so_on_stdout() {
    for code in [0, 1] {
        let sys = setup_as(
            "TestMac",
            "[machine.TestMac]\n\n[headless]\nremote_login = true\n",
        );
        mac_today(&sys);
        sys.set_output("/usr/bin/sudo -n true", 0, "");
        let step = "/usr/bin/sudo -n /usr/sbin/systemsetup -f -setremotelogin on";
        sys.set_output(
            step,
            code,
            "setremotelogin: Turning Remote Login on or off requires Full Disk Access privileges.\n",
        );
        let (mut ctx, state) = load(&sys);
        ctx.terminal = true;
        let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
        let sel: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
        let done = heimr::areas::headless::apply_entries(&ctx, &sel).unwrap();
        assert!(done.keys.is_empty(), "exit {code}: {:?}", done.keys);
        let said = done.notes.join("\n");
        assert!(said.contains("requires Full Disk Access"), "{said}");
        assert!(
            said.contains("give the terminal Full Disk Access"),
            "{said}"
        );
    }
}

fn screen_sharing_after(on: bool, refusal: (i32, &str), state: (i32, &str)) -> (bool, String) {
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[headless]\nscreen_sharing = {on}\n"),
    );
    mac_today(&sys);
    let service = "system/com.apple.screensharing";
    let (first, second) = if on {
        let plist = "/System/Library/LaunchDaemons/com.apple.screensharing.plist";
        ("enable", format!("bootstrap system {plist}"))
    } else {
        ("disable", format!("bootout {service}"))
    };
    sudo_ok(&sys, &[&format!("/bin/launchctl {first} {service}")]);
    let step = format!("/usr/bin/sudo -n /bin/launchctl {second}");
    sys.set_output_full(&step, refusal.0, "", refusal.1);
    sys.set_output_full(&format!("launchctl print {service}"), state.0, "", state.1);
    let (mut ctx, state) = load(&sys);
    ctx.terminal = true;
    let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
    let sel: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
    let done = heimr::areas::headless::apply_entries(&ctx, &sel).unwrap();
    (!done.keys.is_empty(), done.notes.join("\n"))
}

#[test]
fn screen_sharing_that_does_not_follow_is_reported() {
    const GONE: (i32, &str) = (113, "Could not find service in domain for system");
    const LOADED: (i32, &str) = (0, "");
    const SILENT: (i32, &str) = (1, "Input/output error");
    let refused = (
        150,
        "Operation not permitted while System Integrity Protection is engaged",
    );
    for (on, state) in [
        (false, LOADED),
        (true, GONE),
        (false, SILENT),
        (true, SILENT),
    ] {
        let (done, notes) = screen_sharing_after(on, refused, state);
        assert!(!done, "{on} {state:?}");
        assert!(notes.contains("Operation not permitted"), "{notes}");
        assert!(notes.contains("exit 150"), "{notes}");
    }
    for (on, answer, state) in [
        (false, refused, GONE),
        (true, refused, LOADED),
        (true, (5, "Bootstrap failed: 5: Input/output error"), LOADED),
        (false, (3, "Boot-out failed: 3: No such process"), SILENT),
        (
            false,
            (36, "Boot-out failed: 36: Operation now in progress"),
            LOADED,
        ),
        (
            true,
            (37, "Bootstrap failed: 37: Operation already in progress"),
            SILENT,
        ),
    ] {
        let (done, notes) = screen_sharing_after(on, answer, state);
        assert!(done, "{on} {answer:?} {state:?}: {notes}");
    }
}

const PRINT_SCREEN: &str = "launchctl print system/com.apple.screensharing";

fn screen_sharing_mac(wanted: bool, enabled: bool, loaded: bool) -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[headless]\nscreen_sharing = {wanted}\n"),
    );
    mac_today(&sys);
    sys.set_output(
        "launchctl print-disabled system",
        0,
        screen_service(enabled),
    );
    sys.set_output(PRINT_SCREEN, if loaded { 0 } else { 113 }, "");
    sys
}

fn screen_service(enabled: bool) -> String {
    let word = if enabled { "enabled" } else { "disabled" };
    format!("disabled services = {{\n\t\"com.apple.screensharing\" => {word}\n}}\n")
}

#[test]
fn a_refused_screen_sharing_step_stays_a_difference_in_the_next_run() {
    for on in [false, true] {
        let sys = screen_sharing_mac(on, !on, !on);
        let service = "system/com.apple.screensharing";
        let (first, second) = if on {
            let plist = "/System/Library/LaunchDaemons/com.apple.screensharing.plist";
            ("enable", format!("bootstrap system {plist}"))
        } else {
            ("disable", format!("bootout {service}"))
        };
        let first = format!("/bin/launchctl {first} {service}");
        sudo_ok(&sys, &[&first]);
        sys.set_output_after(
            &format!("/usr/bin/sudo -n {first}"),
            "launchctl print-disabled system",
            0,
            screen_service(on),
        );
        let second = format!("/usr/bin/sudo -n /bin/launchctl {second}");
        sys.set_output_full(&second, 150, "", "Operation not permitted");
        for run in 1..=2 {
            assert_eq!(apply_here(&sys, true), 1, "{on} run {run}");
            let tried = sys.calls().iter().filter(|c| **c == second).count();
            assert_eq!(tried, run, "{on}: {:?}", sys.calls());
            let rows = rows_of(&sys);
            assert_eq!(rows[0].1, Status::New, "{on} run {run}");
        }
        sys.set_output(PRINT_SCREEN, if on { 0 } else { 113 }, "");
        assert_eq!(rows_of(&sys)[0].1, Status::InSync, "{on}");
    }
}

#[test]
fn switching_screen_sharing_on_scenario() {
    if !child() {
        return;
    }
    for on in [true, false] {
        println!("--- {on}");
        let sys = screen_sharing_mac(on, !on, !on);
        let steps = match on {
            true => [
                "enable system/com.apple.screensharing",
                "bootstrap system /System/Library/LaunchDaemons/com.apple.screensharing.plist",
            ],
            false => [
                "disable system/com.apple.screensharing",
                "bootout system/com.apple.screensharing",
            ],
        }
        .map(|step| format!("/bin/launchctl {step}"));
        sudo_ok(&sys, &[&steps[0], &steps[1]]);
        apply_here(&sys, true);
    }
}

#[test]
fn switching_screen_sharing_on_says_that_macos_may_still_refuse_it() {
    let out = printed!("switching_screen_sharing_on_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (on, off) = flat.split_once("--- false").unwrap();
    let hint = "macOS refuses every connection with \"Screen Sharing is not permitted\"; switch it off and on once in System Settings, General, Sharing.";
    assert_eq!(on.matches(hint).count(), 1, "{out}");
    assert!(!off.contains("not permitted"), "{out}");
}

#[test]
fn capture_leaves_screen_sharing_that_is_only_half_switched() {
    for (wanted, enabled, said) in [
        (false, false, "switched off, but still running"),
        (true, false, "switched off, but still running"),
        (true, true, "switched on, but not running"),
        (false, true, "switched on, but not running"),
    ] {
        let sys = screen_sharing_mac(wanted, enabled, !enabled);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
        let e = &rows[0].entry;
        assert_eq!(rows[0].status, Status::New, "{wanted} {enabled}");
        assert_eq!(e.note.as_deref(), Some(said));
        let mut doc = ctx.load_doc().unwrap();
        let before = doc.to_string();
        let done = heimr::areas::headless::Headless
            .capture(&ctx, &mut doc, &[e], None)
            .unwrap();
        assert!(done.keys.is_empty(), "{:?}", done.keys);
        let notes = done.notes.join("\n");
        assert!(notes.contains(said), "{notes}");
        assert!(notes.contains("heimr apply headless --all"), "{notes}");
        assert_eq!(doc.to_string(), before);
    }
}

#[test]
fn a_service_that_is_still_stopping_gets_a_moment_to_end() {
    let sys = screen_sharing_mac(false, true, true);
    let service = "system/com.apple.screensharing";
    let disable = format!("/bin/launchctl disable {service}");
    sudo_ok(&sys, &[&disable]);
    sys.set_output_after(
        &format!("/usr/bin/sudo -n {disable}"),
        "launchctl print-disabled system",
        0,
        screen_service(false),
    );
    let bootout = format!("/usr/bin/sudo -n /bin/launchctl bootout {service}");
    sys.set_output_full(&bootout, 36, "", "Operation now in progress");
    let mut answers = vec![(0, Vec::new()); 6];
    answers.push((113, Vec::new()));
    sys.set_outputs_in_order(PRINT_SCREEN, &answers);
    assert_eq!(apply_here(&sys, true), 0, "{:?}", sys.calls());
}

#[test]
fn a_refused_login_password_points_to_what_sysadminctl_said() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nauto_login = \"admin\"\n",
    );
    mac_today(&sys);
    sudo_ok(&sys, &[]);
    let (mut ctx, state) = load(&sys);
    ctx.terminal = true;
    let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
    let done = heimr::areas::headless::apply_entries(&ctx, &[&rows[0].entry]).unwrap();
    let said = done.notes.join("\n");
    assert!(
        sys.called("/usr/bin/sudo /usr/sbin/sysadminctl"),
        "{:?}",
        sys.calls()
    );
    assert!(
        said.contains("(exit 1); the reason is in the output above"),
        "{said}"
    );
    assert!(!said.contains("no reason given"), "{said}");
}

const SET_LOGIN: &str =
    "/usr/bin/sudo /usr/sbin/sysadminctl -autologin set -userName admin -password -";
const NO_LOGIN: &str = "/usr/bin/sudo -n /usr/sbin/sysadminctl -autologin off";
const STORED_LOGIN: &str = "/usr/bin/sudo -n /bin/cat /etc/kcpassword";
const LOGIN_NOW: &str = "defaults export /Library/Preferences/com.apple.loginwindow -";
const CHECK_LOGIN: &str = "osascript -l JavaScript -";

fn masked(password: &str) -> Vec<u8> {
    let mask = [
        0x7D, 0x89, 0x52, 0x23, 0xD2, 0xBC, 0xDD, 0xEA, 0xA3, 0xB9, 0x1F,
    ];
    let mut plain = password.as_bytes().to_vec();
    plain.resize(plain.len().max(1).div_ceil(12) * 12, 0);
    let pairs = plain.iter().zip(mask.iter().cycle());
    pairs.map(|(a, b)| a ^ b).collect()
}

fn login_mac(stored: Option<Vec<u8>>, answer: (i32, &str)) -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[headless]\nauto_login = \"admin\"\n",
    );
    mac_today(&sys);
    sudo_ok(&sys, &["/usr/sbin/sysadminctl -autologin off"]);
    sys.set_output(SET_LOGIN, 0, "");
    sys.add_file(Path::new("/etc/kcpassword"), b"only root reads it");
    if let Some(stored) = stored {
        sys.set_outputs_in_order(STORED_LOGIN, &[(1, Vec::new()), (0, stored)]);
    }
    sys.set_output(CHECK_LOGIN, answer.0, answer.1);
    sys
}

fn login_window(user: &str) -> plist::Value {
    let mut held = plist::Dictionary::new();
    held.insert("autoLoginUser".into(), user.into());
    plist::Value::Dictionary(held)
}

fn logged_in_before(sys: &FakeSystem, user: &str) {
    let mut bytes = Vec::new();
    login_window(user).to_writer_xml(&mut bytes).unwrap();
    sys.add_file(
        Path::new("/Library/Preferences/com.apple.loginwindow.plist"),
        &bytes,
    );
}

fn login_done(sys: &FakeSystem) -> heimr::areas::Done {
    let (mut ctx, state) = load(sys);
    ctx.terminal = true;
    let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
    heimr::areas::headless::apply_entries(&ctx, &[&rows[0].entry]).unwrap()
}

#[test]
fn a_wrong_password_for_auto_login_is_not_applied_and_is_taken_back() {
    let sys = login_mac(Some(masked("wrong-one")), (0, "wrong\n"));
    let done = login_done(&sys);
    assert!(done.keys.is_empty(), "{:?}", done.keys);
    assert_eq!(
        done.notes,
        ["headless auto_login: that was not the password of admin, so automatic login is off again; the same command asks again"]
    );
    assert!(sys.called(NO_LOGIN), "{:?}", sys.calls());
    assert_eq!(apply_here(&sys, true), 1);

    let sys = login_mac(Some(masked("wrong-one")), (0, "wrong\n"));
    sys.set_output(NO_LOGIN, 1, "");
    let done = login_done(&sys);
    assert!(done.keys.is_empty(), "{:?}", done.keys);
    assert!(
        done.notes[0].contains("could not be switched off again"),
        "{:?}",
        done.notes
    );
}

#[test]
fn a_wrong_password_names_the_account_that_was_logged_in_automatically_before() {
    let sys = login_mac(Some(masked("wrong-one")), (0, "wrong\n"));
    logged_in_before(&sys, "kiosk");
    let done = login_done(&sys);
    assert!(done.keys.is_empty(), "{:?}", done.keys);
    assert_eq!(
        done.notes,
        ["headless auto_login: that was not the password of admin, so automatic login is off now, also for kiosk, who was logged in automatically until now; the same command asks again"]
    );
}

#[test]
fn a_login_password_is_checked_without_showing_it() {
    for password in ["it's \"me\"\\", "exactly12abc", "pässwörd", ""] {
        let sys = login_mac(Some(masked(password)), (0, "right\n"));
        let done = login_done(&sys);
        assert_eq!(done.keys, ["headless/auto_login"]);
        assert!(done.notes.is_empty(), "{:?}", done.notes);
        assert!(!sys.called(NO_LOGIN), "{:?}", sys.calls());
        let script = String::from_utf8(sys.input_of(CHECK_LOGIN).unwrap()).unwrap();
        let first = script.lines().next().unwrap();
        let typed = first.trim_start_matches("const typed = ");
        let typed: Vec<String> = serde_json::from_str(typed.trim_end_matches(';')).unwrap();
        assert_eq!(typed, ["admin", password]);
        let shown = |c: &String| !password.is_empty() && c.contains(password);
        assert!(!sys.calls().iter().any(shown), "{:?}", sys.calls());
    }
}

#[test]
fn a_password_macos_did_not_store_is_not_called_wrong() {
    for answer in ["wrong\n", "unknown\n"] {
        let sys = login_mac(None, (0, answer));
        logged_in_before(&sys, "kiosk");
        sys.set_output(STORED_LOGIN, 0, masked("of-kiosk"));
        sys.set_plist(LOGIN_NOW, &login_window("admin"));
        let done = login_done(&sys);
        assert!(done.keys.is_empty(), "{answer} {:?}", done.keys);
        assert_eq!(
            done.notes,
            ["headless auto_login: macOS did not store the password, so automatic login is off now, also for kiosk, who was logged in automatically until now; run the same command in a terminal at the screen of this Mac, outside tmux"]
        );
        assert!(sys.called(NO_LOGIN), "{:?}", sys.calls());
    }

    let sys = login_mac(None, (0, "unknown\n"));
    heimr::system::System::remove(&sys, Path::new("/etc/kcpassword")).unwrap();
    let done = login_done(&sys);
    assert!(done.keys.is_empty(), "{:?}", done.keys);
    assert_eq!(
        done.notes,
        ["headless auto_login: macOS did not store the password, so automatic login is off again; run the same command in a terminal at the screen of this Mac, outside tmux"]
    );
    assert!(sys.called(NO_LOGIN), "{:?}", sys.calls());
    assert_eq!(apply_here(&sys, true), 1);
}

#[test]
fn an_automatic_login_macos_left_as_it_was_stays_on() {
    let kept = "headless auto_login: macOS did not store the password, so nothing changed, and kiosk is still logged in automatically; run the same command in a terminal at the screen of this Mac, outside tmux";
    let unread = "headless auto_login: macOS did not store the password, and heimr could not read which account it logs in now, so automatic login remains on; check it in System Settings, Users & Groups, before the next restart, and run the same command in a terminal at the screen of this Mac, outside tmux";
    for answer in ["wrong\n", "unknown\n"] {
        for (now, said) in [(Some(login_window("kiosk")), kept), (None, unread)] {
            let sys = login_mac(None, (0, answer));
            logged_in_before(&sys, "kiosk");
            sys.set_output(STORED_LOGIN, 0, masked("of-kiosk"));
            if let Some(now) = now {
                sys.set_plist(LOGIN_NOW, &now);
            }
            let done = login_done(&sys);
            assert!(!sys.called(NO_LOGIN), "{:?}", sys.calls());
            assert!(done.keys.is_empty(), "{:?}", done.keys);
            assert_eq!(done.notes, [said]);
            assert_eq!(apply_here(&sys, true), 1);
        }
    }
}

#[test]
fn an_account_without_a_stored_password_before_and_after_stays_as_it_was() {
    let said = "headless auto_login: macOS did not store the password of admin, so nothing changed; kiosk is still the account for automatic login, without a stored password as before; run the same command in a terminal at the screen of this Mac, outside tmux";
    for (now, off) in [("kiosk", false), ("admin", true)] {
        let sys = login_mac(None, (0, "unknown\n"));
        heimr::system::System::remove(&sys, Path::new("/etc/kcpassword")).unwrap();
        logged_in_before(&sys, "kiosk");
        sys.set_plist(LOGIN_NOW, &login_window(now));
        let done = login_done(&sys);
        assert_eq!(sys.called(NO_LOGIN), off, "{now}: {:?}", sys.calls());
        assert!(done.keys.is_empty(), "{:?}", done.keys);
        assert_eq!(done.notes == [said], !off, "{:?}", done.notes);
    }
}

#[test]
fn a_stored_password_that_is_gone_afterwards_is_not_as_it_was() {
    use heimr::login_password::{held, judge, Verdict};
    let sys = login_mac(None, (0, "unknown\n"));
    let place = Path::new("/etc/kcpassword");
    let before = held(&sys);
    heimr::system::System::remove(&sys, place).unwrap();
    assert_eq!(judge(&sys, "admin", &before), Verdict::NotStored);
    let before = held(&sys);
    assert_eq!(judge(&sys, "admin", &before), Verdict::Untouched);
}

#[test]
fn a_login_window_heimr_could_not_read_before_is_judged_by_the_account_it_has_now() {
    for (now, off) in [("kiosk", false), ("admin", true)] {
        let sys = login_mac(None, (0, "wrong\n"));
        sys.add_file(
            Path::new("/Library/Preferences/com.apple.loginwindow.plist"),
            b"damaged",
        );
        sys.set_output(STORED_LOGIN, 0, masked("of-kiosk"));
        sys.set_plist(LOGIN_NOW, &login_window(now));
        login_done(&sys);
        assert_eq!(sys.called(NO_LOGIN), off, "{now}");
    }
}

#[test]
fn a_mac_nobody_was_logged_in_to_keeps_no_half_of_an_automatic_login() {
    let sys = login_mac(None, (0, "wrong\n"));
    sys.set_output(STORED_LOGIN, 0, masked("left-over"));
    let done = login_done(&sys);
    assert!(sys.called(NO_LOGIN), "{:?}", sys.calls());
    assert!(done.keys.is_empty(), "{:?}", done.keys);
}

#[test]
fn the_same_password_stored_once_more_counts_when_it_is_right() {
    let sys = login_mac(None, (0, "right\n"));
    sys.set_output(STORED_LOGIN, 0, masked("abcdefghijk"));
    let done = login_done(&sys);
    assert_eq!(done.keys, ["headless/auto_login"]);
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    assert!(!sys.called(NO_LOGIN), "{:?}", sys.calls());
}

#[test]
fn auto_login_changes_nothing_away_from_the_screen() {
    for session in ["Background\n", "LoginWindow\n"] {
        let sys = login_mac(Some(masked("fine")), (0, "right\n"));
        logged_in_before(&sys, "kiosk");
        sys.set_output("launchctl managername", 0, session);
        let done = login_done(&sys);
        assert!(done.keys.is_empty(), "{:?}", done.keys);
        assert_eq!(
            done.notes,
            ["headless auto_login is left out here, because heimr needs a terminal at the screen of this Mac for it, outside tmux; run the same command there"]
        );
        let touched = |c: &String| c.contains("sysadminctl") || c.contains("sudo");
        assert!(!sys.calls().iter().any(touched), "{:?}", sys.calls());
        assert_eq!(apply_here(&sys, true), 1);
    }
    for (code, session) in [(0, "Aqua\n"), (0, ""), (1, "")] {
        let sys = login_mac(Some(masked("fine")), (0, "right\n"));
        sys.set_output("launchctl managername", code, session);
        assert_eq!(login_done(&sys).keys, ["headless/auto_login"]);
    }
}

const JSC: &str =
    "/System/Library/Frameworks/JavaScriptCore.framework/Versions/Current/Helpers/jsc";
const OPEN_DIRECTORY: &str = r#"
const ObjC = { import() {} };
const Ref = () => new Proxy({}, { get() { throw new Error('osascript crashes here'); } });
const user = {
  isNil: () => false,
  verifyPasswordError(password, error) {
    if (password === 'fine') return true;
    error.code = { locked: '5301', expired: '5401' }[password] || '5000';
    return false;
  },
};
const node = {
  isNil: () => false,
  recordWithRecordTypeNameAttributesError: (kind, name) =>
    name === 'admin' ? user : { isNil: () => true },
};
const $ = () => ({});
$.ODSession = { defaultSession: {} };
$.ODNode = { nodeWithSessionTypeError: () => node };
"#;

fn answer_of_the_script(user: &str, password: &str) -> String {
    let script = heimr::login_password::script(user, password);
    let whole = format!("{OPEN_DIRECTORY}\n{script}\nprint(run());\n");
    let file = std::env::temp_dir().join(format!("heimr-login-{}.js", std::process::id()));
    std::fs::write(&file, whole).unwrap();
    let out = std::process::Command::new(JSC).arg(&file).output().unwrap();
    std::fs::remove_file(&file).unwrap();
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(out.status.success(), "{said}");
    said
}

#[test]
fn the_script_reads_the_answer_of_open_directory_without_a_crash() {
    for (user, password, answer) in [
        ("admin", "fine", "right"),
        ("admin", "wrong-one", "wrong"),
        ("admin", "", "wrong"),
        ("admin", "locked", "unknown"),
        ("admin", "expired", "unknown"),
        ("nobody", "fine", "unknown"),
    ] {
        assert_eq!(
            answer_of_the_script(user, password),
            answer,
            "{user} {password}"
        );
    }
}

#[test]
fn a_login_password_that_cannot_be_checked_counts_and_is_named() {
    let good = || Some(masked("fine"));
    for (stored, answer) in [
        (None, (0, "right\n")),
        (Some(vec![0xFF, 0xFE, 0x01]), (0, "wrong\n")),
        (good(), (0, "unknown\n")),
        (good(), (1, "")),
    ] {
        let sys = login_mac(stored, answer);
        let done = login_done(&sys);
        assert_eq!(done.keys, ["headless/auto_login"]);
        assert_eq!(done.notes.len(), 1);
        assert!(
            done.notes[0].contains(
                "automatic login for admin is on, but heimr could not check the password that was entered"
            ),
            "{:?}",
            done.notes
        );
        assert!(!sys.called(NO_LOGIN), "{:?}", sys.calls());
    }
}

#[test]
fn headless_above_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n\n[machine.TestMac.headless]\nsleep = 5\nremote_login = true\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), None).unwrap();
}

#[test]
fn headless_on_names_a_value_of_this_mac_that_still_wins() {
    let out = printed!("headless_above_scenario");
    assert!(
        out.contains("machine:TestMac has its own sleep, so this Mac keeps"),
        "{out}"
    );
    assert!(out.contains("heimr apply headless --all"), "{out}");
}

const BY_HAND: &str = "[headless]\nsleep = 0\n\n[machine.TestMac]\n\n[machine.TestMac.headless]\n# rack 3\nremote_login = true\ndisplay_sleep = 5\n";

fn forget(sys: &FakeSystem, to: Option<&str>, yes: bool) -> i32 {
    let (ctx, _) = load(sys);
    commands::headless_forget(&ctx, to, yes).unwrap()
}

#[test]
fn forgetting_takes_only_the_section_of_this_mac() {
    let sys = setup_as("TestMac", BY_HAND);
    mac_today(&sys);
    let (_, mut state) = load(&sys);
    state.set("headless/remote_login", "true".into());
    state.set("headless/sleep", "0".into());
    state.save(&sys).unwrap();
    assert_eq!(forget(&sys, None, true), 0);
    let left = text(&sys);
    assert!(left.starts_with("[headless]\nsleep = 0\n"), "{left}");
    assert!(!left.contains("remote_login"), "{left}");
    assert!(!left.contains("display_sleep"), "{left}");
    assert!(left.contains("[machine.TestMac]"), "{left}");
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
    let (ctx, state) = load(&sys);
    assert!(state.get("headless/remote_login").is_none());
    assert!(state.get("headless/sleep").is_some());
    assert_eq!(ctx.desired.headless.len(), 1);
}

#[test]
fn forgetting_after_headless_on_drops_the_saved_values() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nprofiles = [\"rack\"]\n\n[profile.rack]\n",
    );
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:rack"), None).unwrap();
    let kept = commands::before_path(&ctx);
    assert!(sys.file_text(&kept).is_some());
    assert_eq!(forget(&sys, None, true), 0);
    assert!(sys.file_text(&kept).is_none());
    assert!(!text(&sys).contains("sleep"), "{}", text(&sys));
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
}

#[test]
fn forget_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", BY_HAND);
    mac_today(&sys);
    assert_eq!(forget(&sys, None, false), 2);
    assert_eq!(text(&sys), BY_HAND);
    sys.set_answers(&["n"]);
    assert_eq!(forget(&sys, None, false), 2);
    assert_eq!(text(&sys), BY_HAND);
    let (ctx, _) = load(&sys);
    sys.add_file(&commands::before_path(&ctx), b"{broken");
    sys.set_answers(&["y"]);
    assert_eq!(forget(&sys, None, false), 0);
    assert!(sys.file_text(&commands::before_path(&ctx)).is_none());
    println!("again");
    assert_eq!(forget(&sys, None, true), 0);
}

#[test]
fn forgetting_shows_the_values_and_names_the_other_layer() {
    let out = printed!("forget_scenario");
    assert!(out.contains("heimr headless off --forget --yes"), "{out}");
    assert!(out.contains("remote_login"), "{out}");
    assert!(out.contains("are damaged"), "{out}");
    assert!(
        out.contains(
            "shared still sets sleep for this Mac; heimr headless off --forget --to shared"
        ),
        "{out}"
    );
    assert!(out.contains("no [headless] to forget"), "{out}");
}

#[test]
fn forget_updates_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let place = Path::new("/Library/Preferences/com.apple.SoftwareUpdate.plist");
    sys.add_file(place, &bool_plist(&[("AutomaticCheckEnabled", false)]));
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    println!("====");
    forget(&sys, None, false);
    println!("====");
    let kept = commands::before_path(&ctx);
    let saved = sys.file_text(&kept).unwrap();
    assert!(saved.contains("update_values"));
    sys.add_file(
        &kept,
        saved.replace("update_values", "other_values").as_bytes(),
    );
    forget(&sys, None, false);
}

#[test]
fn forgetting_shows_that_the_update_settings_are_saved() {
    let out = printed!("forget_updates_scenario");
    let parts: Vec<&str> = out.split("====").collect();
    for (part, word) in [(parts[1], "saved"), (parts[2], "-")] {
        let row = part.lines().find(|l| l.trim_start().starts_with("updates"));
        assert_eq!(row.unwrap().split_whitespace().last(), Some(word), "{out}");
    }
}

#[test]
fn a_launchctl_that_hangs_holds_nothing_up() {
    let sys = screen_sharing_mac(true, true, true);
    assert_eq!(rows_of(&sys)[0].1, Status::InSync);
    sys.hang("launchctl print-disabled system");
    assert_eq!(rows_of(&sys)[0].1, Status::Unreadable);
}

fn switched_on(config: &str) -> (FakeSystem, PathBuf) {
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    let kept = commands::before_path(&ctx);
    assert!(sys.file_text(&kept).is_some());
    (sys, kept)
}

#[test]
fn forgetting_another_layer_keeps_the_saved_values() {
    for shared in ["", "[headless]\ndisplay_sleep = 5\n\n"] {
        let (sys, kept) = switched_on(&format!("{shared}[machine.TestMac]\n"));
        let before = sys.file_text(&kept);
        assert_eq!(forget(&sys, Some("shared"), true), 0);
        assert_eq!(sys.file_text(&kept), before);
        assert!(!text(&sys).contains("display_sleep"), "{}", text(&sys));
        assert!(text(&sys).contains("remote_login"), "{}", text(&sys));
        assert_eq!(forget(&sys, Some("here"), true), 0);
        assert!(sys.file_text(&kept).is_none());
    }
}

#[test]
fn forgetting_one_of_two_layers_leaves_the_other_with_the_saved_values() {
    let (sys, kept) = switched_on("[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("shared"), None).unwrap();
    assert_eq!(forget(&sys, Some("shared"), true), 0);
    let left = sys.file_text(&kept).unwrap();
    assert!(left.contains("machine:TestMac"), "{left}");
    assert!(!left.contains("shared"), "{left}");
    assert_eq!(forget(&sys, Some("here"), true), 0);
    assert!(sys.file_text(&kept).is_none());
}

#[test]
fn forget_elsewhere_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = switched_on("[machine.TestMac]\n");
    println!("== nothing");
    forget(&sys, Some("shared"), true);
    let more = format!("[headless]\nsleep = 0\ndisplay_sleep = 5\n\n{}", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), more.as_bytes());
    println!("== one");
    forget(&sys, Some("shared"), true);
}

#[test]
fn forgetting_counts_only_what_nothing_sets_any_more() {
    let out = printed!("forget_elsewhere_scenario");
    let (_, out) = out.split_once("== nothing").unwrap();
    let (nothing, one) = out.split_once("== one").unwrap();
    assert!(nothing.contains("There is no [headless]"), "{nothing}");
    assert!(!nothing.contains("no longer manages"), "{nothing}");
    assert!(
        one.contains("no longer manages 1 headless setting;"),
        "{one}"
    );
}

#[test]
fn headless_on_wins_over_a_battery_value_all_macs_share() {
    let config = "[system]\nbattery_sleep = 10\n\n[machine.TestMac]\n\n[machine.Air]\n";
    let (sys, _) = switched_on(config);
    let (ctx, _) = load(&sys);
    assert!(!ctx.desired.system.contains_key("battery_sleep"));
    let air = ctx.config.desired_for("Air").unwrap();
    assert!(air.system.contains_key("battery_sleep"));
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
}

#[test]
fn headless_on_beside_a_battery_value_of_the_same_section_changes_nothing() {
    let config = "[machine.TestMac.system]\nbattery_sleep = 10\n";
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let refused = commands::headless_on(&ctx, &mut state, None, None).unwrap_err();
    let refused = format!("{refused:#}");
    assert!(refused.contains("system battery_sleep"), "{refused}");
    assert!(refused.contains("nothing was changed"), "{refused}");
    assert_eq!(text(&sys), config);
    assert!(sys.file_text(&commands::before_path(&ctx)).is_none());
}

#[test]
fn a_captured_value_beside_a_battery_value_of_the_same_section_changes_nothing() {
    let config =
        "[system]\nbattery_sleep = 10\n\n[machine.TestMac.headless]\nsleep = 0\n\n[machine.Air]\n";
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let mut capture = |to| {
        let options = CaptureOptions::default().yes(true).to(Some(to));
        commands::capture_to(&ctx, &mut state, Some("headless"), Some("sleep"), options)
    };
    let refused = format!("{:#}", capture("shared").unwrap_err());
    let first = "machine Air: headless sleep also sets the value for the battery";
    assert!(refused.starts_with(first), "{refused}");
    assert!(refused.ends_with("nothing was changed"), "{refused}");
    assert_eq!(text(&sys), config);
    assert_eq!(capture("here").unwrap(), 0);
    assert_eq!(text(&sys), config.replace("sleep = 0", "sleep = 1"));
}

#[test]
fn headless_off_takes_two_sections_out_at_once_beside_a_battery_value_between_them() {
    let config = "[profile.work.system]\nbattery_sleep = 10\n\n[machine.TestMac]\nprofiles = [\"work\"]\n\n[machine.Air]\n";
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    for to in [None, Some("shared")] {
        let (ctx, mut state) = load(&sys);
        commands::headless_on(&ctx, &mut state, to, None).unwrap();
    }
    assert_eq!(text(&sys).matches("headless]").count(), 2);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 0);
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    assert_eq!(value(&text(&sys)), value(config), "{}", text(&sys));
}

#[test]
fn a_refused_capture_leaves_the_copies_in_the_repository_alone() {
    let config = "[system]\nbattery_sleep = 10\n\n[machine.TestMac.headless]\nsleep = 0\n\n[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n";
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let copy = Path::new("/repo/defaults/dev.w.plist");
    let before = bool_plist(&[("on", false)]);
    sys.add_file(copy, &before);
    let mut now = plist::Dictionary::new();
    now.insert("on".into(), plist::Value::Boolean(true));
    sys.set_plist("defaults export dev.w -", &plist::Value::Dictionary(now));
    let (ctx, mut state) = load(&sys);
    let mut capture = |area, entry, to| {
        let options = CaptureOptions::default().yes(true).all(true).to(Some(to));
        commands::capture_to(&ctx, &mut state, area, entry, options)
    };
    let refused = format!("{:#}", capture(None, None, "shared").unwrap_err());
    assert!(refused.contains("machine Air: headless sleep"), "{refused}");
    let way = "`heimr capture <area> <entry>` captures the other entries one by one";
    assert!(refused.ends_with(way), "{refused}");
    assert_eq!(sys.file(copy).unwrap(), before);
    assert_eq!(text(&sys), config);
    assert_eq!(
        capture(Some("defaults"), Some("dev.w"), "shared").unwrap(),
        0
    );
    assert_ne!(sys.file(copy).unwrap(), before);
}

#[test]
fn given_way_scenario() {
    if !child() {
        return;
    }
    switched_on("[system]\nbattery_sleep = 10\n\n[machine.TestMac]\n");
}

#[test]
fn headless_on_says_which_battery_value_it_replaces() {
    let out = printed!("given_way_scenario");
    assert!(
        out.contains("battery_sleep no longer counts for this Mac"),
        "{out}"
    );
}

const RENAMED_ELSEWHERE: &str = "[profile.server]\n\n[profile.laptop.headless]\ndisplay_sleep = 5\nsleep = 0\n\n[machine.TestMac]\nprofiles = [\"server\"]\n\n[machine.Air]\nprofiles = [\"laptop\"]\n";

fn renamed_elsewhere() -> (FakeSystem, PathBuf) {
    let sys = setup_as("TestMac", RENAMED_ELSEWHERE);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), None).unwrap();
    rename_in(&sys, "profile.server", "profile.srv");
    rename_in(&sys, "\"server\"", "\"srv\"");
    let kept = commands::before_path(&ctx);
    (sys, kept)
}

fn rename_in(sys: &FakeSystem, from: &str, to: &str) {
    let renamed = text(sys).replace(from, to);
    sys.add_file(Path::new("/repo/heimr.toml"), renamed.as_bytes());
}

#[test]
fn forgetting_an_unrelated_layer_keeps_the_saved_values_after_a_rename_elsewhere() {
    let (sys, kept) = renamed_elsewhere();
    let before = sys.file_text(&kept);
    assert!(before.is_some());
    for unrelated in ["profile:laptop", "machine:Air", "here", "shared"] {
        assert_eq!(forget(&sys, Some(unrelated), true), 0);
        assert_eq!(sys.file_text(&kept), before, "{unrelated}");
    }
    assert!(!text(&sys).contains("display_sleep"), "{}", text(&sys));
    assert_eq!(forget(&sys, Some("profile:srv"), true), 0);
    assert!(sys.file_text(&kept).is_none());
    assert!(!text(&sys).contains("remote_login"), "{}", text(&sys));
}

#[test]
fn forgetting_keeps_the_saved_values_while_a_renamed_profile_may_still_hold_them() {
    let (sys, kept) = renamed_elsewhere();
    let before = sys.file_text(&kept);
    assert_eq!(forget(&sys, None, true), 0);
    assert_eq!(sys.file_text(&kept), before);
    assert!(text(&sys).contains("remote_login"), "{}", text(&sys));
}

#[test]
fn forgetting_a_layer_that_lacks_a_saved_setting_keeps_the_saved_values() {
    let (sys, kept) = renamed_elsewhere();
    rename_in(&sys, "remote_login = true\n", "");
    assert_eq!(forget(&sys, Some("profile:srv"), true), 0);
    assert!(sys.file_text(&kept).is_some());
    assert_eq!(forget(&sys, None, true), 0);
    assert!(sys.file_text(&kept).is_none());
}

#[test]
fn forgetting_a_layer_this_mac_does_not_follow_keeps_the_saved_values() {
    let (sys, kept) = renamed_elsewhere();
    rename_in(&sys, "profiles = [\"srv\"]", "profiles = []");
    assert_eq!(forget(&sys, Some("profile:srv"), true), 0);
    assert!(sys.file_text(&kept).is_some());
    assert!(!text(&sys).contains("remote_login"), "{}", text(&sys));
}

#[test]
fn forgetting_this_mac_keeps_the_saved_values_of_a_profile_renamed_elsewhere() {
    let (sys, kept) = switched_on("[profile.a]\n\n[machine.TestMac]\nprofiles = [\"a\"]\n");
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:a"), None).unwrap();
    rename_in(&sys, "profile.a", "profile.b");
    rename_in(&sys, "\"a\"", "\"b\"");
    assert_eq!(forget(&sys, Some("here"), true), 0);
    let left = sys.file_text(&kept).unwrap();
    assert!(!left.contains("machine:TestMac"), "{left}");
    assert_eq!(forget(&sys, Some("profile:b"), true), 0);
    assert!(sys.file_text(&kept).is_none());
}

#[test]
fn forget_renamed_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = renamed_elsewhere();
    println!("== other");
    forget(&sys, Some("profile:laptop"), true);
    println!("== gone");
    let own = "[machine.TestMac]\n[machine.Air.headless]\nsleep = 0\n";
    sys.add_file(Path::new("/repo/heimr.toml"), own.as_bytes());
    forget(&sys, Some("machine:Air"), true);
}

#[test]
fn forgetting_says_why_the_saved_values_stay() {
    let out = printed!("forget_renamed_scenario");
    let (_, out) = out.split_once("== other").unwrap();
    let (other, gone) = out.split_once("== gone").unwrap();
    assert!(
        other.contains("wrote to profile:server, which has no [headless] in heimr.toml any more, and profile:srv may hold that section now; if it is another section, delete "),
        "{other}"
    );
    assert!(
        gone.contains("cannot determine whether machine:Air replaced it"),
        "{gone}"
    );
}

fn on_for_server(config: &str) -> (FakeSystem, PathBuf) {
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), None).unwrap();
    let kept = commands::before_path(&ctx);
    assert!(sys.file_text(&kept).is_some());
    (sys, kept)
}

#[test]
fn forgetting_drops_the_saved_values_when_other_layers_set_only_some_of_them() {
    let own = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n\n[machine.TestMac.headless]\nsleep = 5\n";
    let base = "[profile.base.headless]\nsleep = 0\n\n[profile.server]\n\n[machine.TestMac]\nprofiles = [\"base\", \"server\"]\n";
    for (config, stays) in [(own, "sleep = 5"), (base, "sleep = 0")] {
        let (sys, kept) = on_for_server(config);
        sys.add_file(
            Path::new("/repo/heimr.toml"),
            config
                .replace("[profile.server]\n", "")
                .replace("\"server\"", "")
                .as_bytes(),
        );
        assert_eq!(forget(&sys, None, true), 0);
        assert!(sys.file_text(&kept).is_none(), "{config}");
        assert!(text(&sys).contains(stays), "{}", text(&sys));

        let (sys, kept) = on_for_server(config);
        rename_in(&sys, "profile.server", "profile.srv");
        rename_in(&sys, "\"server\"", "\"srv\"");
        assert_eq!(forget(&sys, Some("profile:srv"), true), 0);
        assert!(sys.file_text(&kept).is_none(), "{config}");
        assert!(text(&sys).contains(stays), "{}", text(&sys));
    }
}

#[test]
fn forgetting_keeps_the_saved_values_when_the_section_moved_to_another_layer() {
    let config = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    for (to, header) in [
        ("shared", "[headless]"),
        ("here", "[machine.TestMac.headless]"),
    ] {
        for profile_stays in [false, true] {
            let (sys, kept) = on_for_server(config);
            let before = sys.file_text(&kept);
            rename_in(&sys, "[profile.server.headless]", header);
            if !profile_stays {
                rename_in(&sys, "[profile.server]\n", "");
                rename_in(&sys, "\"server\"", "");
            }
            assert_eq!(forget(&sys, None, true), 0);
            assert_eq!(sys.file_text(&kept), before, "{to} {profile_stays}");
            assert!(text(&sys).contains("remote_login"), "{}", text(&sys));
            assert_eq!(forget(&sys, Some(to), true), 0);
            assert!(!text(&sys).contains("remote_login"), "{}", text(&sys));
            assert_eq!(forget(&sys, None, true), 0);
            assert!(sys.file_text(&kept).is_none(), "{to} {profile_stays}");
        }
    }
}

#[test]
fn forgetting_finds_the_renamed_profile_when_only_this_mac_logs_in_by_itself() {
    let (sys, kept) = renamed_elsewhere();
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("here"), Some("admin")).unwrap();
    assert_eq!(forget(&sys, None, true), 0);
    let left = sys
        .file_text(&kept)
        .expect("the saved values have been removed");
    assert!(!left.contains("machine:TestMac"), "{left}");
    assert!(!text(&sys).contains("auto_login"), "{}", text(&sys));
    assert_eq!(forget(&sys, Some("profile:srv"), true), 0);
    assert!(sys.file_text(&kept).is_none());
}

#[derive(Clone, Copy, Debug)]
enum Renamed {
    Here,
    Elsewhere,
    ByHand,
}

const NEW_MAC: &str =
    "\n[machine.TestMac]\n\n[machine.TestMac.headless]\nsleep = 7\nremote_login = true\n";

fn rename_to_atelier(sys: &FakeSystem, me: &str, follow: bool) {
    let ctx = loaded_as(sys, me);
    let rename = Rename {
        old: "TestMac",
        new: "Atelier",
        yes: true,
        follow,
    };
    assert_eq!(machines::rename(&ctx, &rename).unwrap(), 0);
}

fn old_name_on_a_new_mac(sys: &FakeSystem, how: Renamed) {
    let add = |sys: &FakeSystem| {
        let more = format!("{}{NEW_MAC}", text(sys));
        sys.add_file(Path::new("/repo/heimr.toml"), more.as_bytes());
    };
    match how {
        Renamed::Here => {
            rename_to_atelier(sys, "TestMac", false);
            add(sys);
        }
        Renamed::Elsewhere => {
            rename_in_config(sys, "machine.TestMac", "machine.Atelier");
            add(sys);
            rename_to_atelier(sys, "TestMac", true);
        }
        Renamed::ByHand => {
            rename_in_config(sys, "machine.TestMac", "machine.Atelier");
            add(sys);
            let path = Path::new("/state.json");
            let reader = Reader {
                machine: "Atelier".into(),
                earlier: None,
                set_up: None,
                only_reads: false,
                claim: Claim::Always,
            };
            let mut state = State::load_as_owner(sys, path, reader).unwrap();
            state.set("dock/size", "i:40".into());
            state.save(sys).unwrap();
            rename_to_atelier(sys, "Atelier", true);
        }
    }
}

const EVERY_WAY: [Renamed; 3] = [Renamed::Here, Renamed::Elsewhere, Renamed::ByHand];

#[test]
fn forgetting_after_a_rename_leaves_the_new_mac_with_the_old_name_alone() {
    for how in EVERY_WAY {
        for to in [None, Some("here")] {
            let (sys, kept) = switched_on("[machine.TestMac]\n");
            old_name_on_a_new_mac(&sys, how);
            let ctx = loaded_as(&sys, "Atelier");
            assert_eq!(commands::headless_forget(&ctx, to, true).unwrap(), 0);
            assert_eq!(
                text(&sys),
                format!("[machine.Atelier]\n{NEW_MAC}"),
                "{how:?}"
            );
            assert!(sys.file_text(&kept).is_none(), "{how:?} {to:?}");
        }
    }
}

#[test]
fn headless_off_after_a_rename_leaves_the_new_mac_with_the_old_name_alone() {
    let config = "[machine.TestMac]\n\n[machine.TestMac.headless]\nsleep = 10\n";
    for how in EVERY_WAY {
        let sys = headless_until_off(config, &|sys| old_name_on_a_new_mac(sys, how));
        assert_eq!(off_as(&sys, "Atelier", None).unwrap(), 0, "{how:?}");
        let own = config.replace("TestMac", "Atelier");
        assert_eq!(text(&sys), format!("{own}{NEW_MAC}"), "{how:?}");
        assert!(
            sys.called("/usr/bin/sudo -n /usr/bin/pmset -c sleep 1"),
            "{how:?}"
        );
    }
}

fn has_commits(sys: &FakeSystem, newest_first: &[String]) {
    let list: Vec<String> = (1..=newest_first.len()).map(|n| format!("c{n}")).collect();
    let log = "git -C /repo log --format=%H --max-count=30 -- heimr.toml";
    sys.set_output(log, 0, list.join("\n"));
    for (commit, config) in list.iter().zip(newest_first) {
        let show = format!("git -C /repo show {commit}:./heimr.toml");
        sys.set_output(&show, 0, config.as_bytes());
    }
}

fn old_layer_in_use_again(to: &str, (old, new): (&str, &str)) -> (FakeSystem, String) {
    let start = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    let sys = setup_as("TestMac", start);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some(to), None).unwrap();
    let switched = text(&sys);
    let renamed = switched.replace(old, new);
    has_commits(&sys, &[renamed.clone(), switched, start.into()]);
    let again = format!("\n[{to}.headless]\nsleep = 7\n").replace(':', ".");
    let now = format!("{renamed}{again}");
    sys.add_file(Path::new("/repo/heimr.toml"), now.as_bytes());
    (sys, start.replace(old, new) + &again)
}

#[test]
fn a_layer_renamed_on_another_mac_is_found_although_its_old_name_is_in_use_again() {
    for (to, names, me) in [
        ("profile:server", ("server", "rack"), "TestMac"),
        ("machine:TestMac", ("TestMac", "Atelier"), "Atelier"),
    ] {
        let (sys, left) = old_layer_in_use_again(to, names);
        let ctx = loaded_as(&sys, me);
        assert_eq!(commands::headless_forget(&ctx, None, true).unwrap(), 0);
        assert_eq!(text(&sys), left, "{to}");
        assert!(sys.file(&commands::before_path(&ctx)).is_none(), "{to}");

        let (sys, left) = old_layer_in_use_again(to, names);
        off_as(&sys, me, None).unwrap();
        assert_eq!(text(&sys), left, "{to}");
        assert!(sys.called("remove /headless-before.json"), "{to}");
    }
}

#[test]
fn headless_off_finds_a_profile_the_history_shows_as_renamed() {
    let start =
        "[profile.server.headless]\nsleep = 5\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    for (taken_out, found) in [("", true), ("remote_login = true\n", false)] {
        let (sys, kept) = on_for_server(start);
        let switched = text(&sys).replace(taken_out, "");
        let renamed = switched.replace("server", "srv");
        has_commits(&sys, &[renamed.clone(), switched]);
        sys.add_file(Path::new("/repo/heimr.toml"), renamed.as_bytes());
        let off = off_as(&sys, "TestMac", None);
        if found {
            assert_eq!(off.unwrap(), 0);
            assert_eq!(text(&sys), start.replace("server", "srv"));
        } else {
            let asked = off.unwrap_err().to_string();
            assert!(asked.contains("headless off --to profile:srv`"), "{asked}");
            assert_eq!(text(&sys), renamed);
        }
        assert_eq!(sys.file(&kept).is_none(), found);
    }
}

const TWO_WITH_SERVER: &str =
    "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n\n[machine.Air]\nprofiles = [\"server\"]\n";

fn on_after_another_mac() -> (FakeSystem, String) {
    let (first, _) = on_for_server(TWO_WITH_SERVER);
    let switched = text(&first);
    let (sys, _) = on_for_server(&switched);
    assert_eq!(text(&sys), switched);
    (sys, switched)
}

#[test]
fn headless_off_leaves_out_a_section_another_mac_took_out() {
    let (sys, _) = on_after_another_mac();
    sys.add_file(Path::new("/repo/heimr.toml"), TWO_WITH_SERVER.as_bytes());
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
    assert_eq!(text(&sys), TWO_WITH_SERVER);
    assert!(sys.called("remove /headless-before.json"));

    let (sys, switched) = on_after_another_mac();
    let left = TWO_WITH_SERVER.replace("server", "rack");
    let renamed = switched.replace("server", "rack");
    has_commits(&sys, &[left.clone(), renamed, switched]);
    sys.add_file(Path::new("/repo/heimr.toml"), left.as_bytes());
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
    assert_eq!(text(&sys), left);
    assert!(sys.called("remove /headless-before.json"));
}

#[test]
fn headless_off_leaves_out_an_earlier_value_that_was_taken_out_since() {
    let start = "[profile.server.headless]\ndisk_sleep = 30\nsleep = 5\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    let (sys, _) = on_for_server(start);
    rename_in(&sys, "disk_sleep = 0\n", "");
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
    assert_eq!(text(&sys), start.replace("disk_sleep = 30\n", ""));
}

#[test]
fn earlier_values_scenario() {
    if !child() {
        return;
    }
    let config =
        "[profile.server.headless]\nsleep = 5\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    let (sys, _) = on_for_server(config);
    off_as(&sys, "TestMac", None).unwrap();
}

#[test]
fn headless_off_names_the_values_that_stay_in_the_section() {
    let out = printed!("earlier_values_scenario");
    assert!(
        out.contains("7 settings removed from [headless] in profile:server"),
        "{out}"
    );
    assert!(
        out.contains(
            "profile:server still sets sleep, with the value it had before heimr headless on"
        ),
        "{out}"
    );
}

fn renamed_but_not_committed(start: &str) -> (FakeSystem, PathBuf) {
    let (sys, kept) = on_for_server(start);
    has_commits(&sys, &[text(&sys), start.into()]);
    rename_in(&sys, "server", "rack");
    (sys, kept)
}

#[test]
fn headless_off_finishes_in_one_run_after_a_rename_nobody_committed() {
    let had = TWO_WITH_SERVER.replace("[profile.server]", "[profile.server.headless]\nsleep = 5");
    for start in [TWO_WITH_SERVER, &had] {
        for to in [None, Some("profile:rack")] {
            let (sys, kept) = renamed_but_not_committed(start);
            assert_eq!(off_as(&sys, "TestMac", to).unwrap(), 0);
            assert_eq!(text(&sys), start.replace("server", "rack"), "{to:?}");
            assert!(sys.file(&kept).is_none(), "{to:?}");
        }
    }
}

#[test]
fn clearing_one_of_two_layers_after_a_rename_nobody_committed_leaves_only_the_other() {
    for forgetting in [false, true] {
        let (sys, kept) = on_for_server(TWO_WITH_SERVER);
        let (ctx, mut state) = load(&sys);
        commands::headless_on(&ctx, &mut state, Some("here"), None).unwrap();
        has_commits(&sys, &[text(&sys)]);
        rename_in(&sys, "server", "rack");
        let to = Some("profile:rack");
        let code = match forgetting {
            true => forget(&sys, to, true),
            false => off_as(&sys, "TestMac", to).unwrap(),
        };
        assert_eq!(code, 0);
        let left = sys.file_text(&kept).unwrap();
        assert!(left.contains("machine:TestMac"), "{left}");
        assert!(!left.contains("profile:"), "{left}");
    }
}

#[test]
fn a_rename_from_before_headless_on_is_not_taken_for_a_later_one() {
    for earlier in ["", "\n[profile.server.headless]\nsleep = 3\n"] {
        let first =
            format!("[machine.TestMac]\nprofiles = [\"server\"]\n\n[profile.server]\n{earlier}");
        let renamed = first.replace("server", "rack");
        let both = renamed.replace("\"rack\"", "\"rack\", \"server\"") + "\n[profile.server]\n";
        let (sys, kept) = on_for_server(&both);
        let switched = text(&sys);
        has_commits(&sys, &[switched.clone(), both.clone(), renamed, first]);
        let left = |config: &str| {
            let own_sleep = if earlier.is_empty() {
                "\n[profile.rack.headless]\nsleep = 0\n"
            } else {
                ""
            };
            config.replace("\"rack\", \"server\"", "\"rack\"") + own_sleep
        };
        sys.add_file(Path::new("/repo/heimr.toml"), left(&switched).as_bytes());
        assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
        assert_eq!(text(&sys), left(&both));
        assert!(sys.file(&kept).is_none());
    }
}

#[test]
fn headless_off_finds_the_renamed_profile_although_the_mac_has_a_new_one_of_the_old_name() {
    let start = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    let (sys, kept) = on_for_server(start);
    let switched = text(&sys);
    let renamed = switched.replace("server", "rack");
    has_commits(&sys, &[renamed.clone(), switched, start.into()]);
    let another = |config: &str| {
        config.replace("\"rack\"", "\"rack\", \"server\"")
            + "\n[profile.server.headless]\nsleep = 7\n"
    };
    sys.add_file(Path::new("/repo/heimr.toml"), another(&renamed).as_bytes());
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
    assert_eq!(text(&sys), another(&start.replace("server", "rack")));
    assert!(sys.file(&kept).is_none());
}

#[test]
fn headless_off_leaves_a_value_alone_that_was_set_since() {
    for (start, now) in [
        (
            TWO_WITH_SERVER.replace("[profile.server]", "[profile.server.headless]\nsleep = 5"),
            "sleep = 5",
        ),
        (TWO_WITH_SERVER.into(), "sleep = 20"),
    ] {
        let (first, _) = on_for_server(&start);
        let (sys, kept) = on_for_server(&text(&first));
        let set = format!("[profile.server.headless]\n{now} # quiet\n");
        let left = TWO_WITH_SERVER.replace("[profile.server]\n", &set);
        sys.add_file(Path::new("/repo/heimr.toml"), left.as_bytes());
        assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
        assert_eq!(text(&sys), left);
        assert!(sys.file(&kept).is_none());
    }
}

#[test]
fn headless_off_takes_out_what_it_wrote_beside_a_value_set_since() {
    let had = TWO_WITH_SERVER.replace("[profile.server]", "[profile.server.headless]\nsleep = 5");
    for start in [TWO_WITH_SERVER, &had] {
        let (sys, _) = on_for_server(start);
        rename_in(&sys, "\nsleep = 0", "\nsleep = 20");
        assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
        let config = text(&sys);
        assert!(config.contains("\nsleep = 20\n"), "{config}");
        assert_eq!(config.matches(" = ").count(), 3, "{config}");
    }
}

fn set_text(sys: &FakeSystem, config: &str) {
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

fn on_with_account(config: &str, account: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let to = Some("profile:server");
    commands::headless_on(&ctx, &mut state, to, Some(account)).unwrap();
    sys
}

#[test]
fn headless_off_leaves_an_account_alone_that_another_mac_put_back() {
    let start = TWO_WITH_SERVER.replace(
        "[profile.server]",
        "[profile.server.headless]\nauto_login = \"kiosk\"",
    );
    let first = on_with_account(&start, "kiosk");
    let other = text(&first).replace("\"kiosk\"", "\"admin\"");
    set_text(&first, &other);
    let (ctx, mut state) = load(&first);
    commands::headless_on(&ctx, &mut state, Some("profile:server"), Some("admin")).unwrap();
    let sys = on_with_account(&text(&first), "admin");
    sys.add_file(Path::new("/repo/heimr.toml"), start.as_bytes());
    off_as(&sys, "TestMac", None).unwrap();
    assert_eq!(text(&sys), start);

    off_as(&first, "TestMac", None).unwrap();
    assert_eq!(text(&first), start);
}

#[test]
fn value_set_since_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = on_for_server(TWO_WITH_SERVER);
    rename_in(&sys, "\nsleep = 0", "\nsleep = 20");
    off_as(&sys, "TestMac", None).unwrap();
}

#[test]
fn earlier_value_back_scenario() {
    if !child() {
        return;
    }
    let had = TWO_WITH_SERVER.replace("[profile.server]", "[profile.server.headless]\nsleep = 5");
    let (sys, _) = on_for_server(&had);
    sys.add_file(Path::new("/repo/heimr.toml"), had.as_bytes());
    off_as(&sys, "TestMac", None).unwrap();
}

#[test]
fn headless_off_knows_the_earlier_value_when_it_is_back_already() {
    let out = printed!("earlier_value_back_scenario");
    assert!(
        out.contains("sets sleep, with the value it had before heimr headless on"),
        "{out}"
    );
    assert!(!out.contains("changed since"), "{out}");
}

#[test]
fn headless_off_names_a_value_that_was_set_since() {
    let out = printed!("value_set_since_scenario");
    assert!(
        out.contains("7 settings removed from [headless] in profile:server"),
        "{out}"
    );
    assert!(
        out.contains("profile:server still sets sleep, changed since heimr headless on; `heimr unset headless sleep --to profile:server` removes it"),
        "{out}"
    );
}

const EARLIER_SLEEP: &str =
    "[profile.server.headless]\nsleep = 5\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";

fn off_without_rights() -> (FakeSystem, PathBuf) {
    let (sys, kept) = on_for_server(EARLIER_SLEEP);
    rename_in(&sys, "disk_sleep = 0", "disk_sleep = 9");
    rename_in(&sys, "\"download\"", "\"install\"");
    sys.set_output("pmset -g custom", 0, SERVING);
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 1);
    assert!(sys.file(&kept).is_some());
    (sys, kept)
}

#[test]
fn off_without_rights_scenario() {
    if child() {
        off_without_rights();
    }
}

#[test]
fn the_commands_headless_off_names_take_out_only_the_values_set_since() {
    let out = printed!("off_without_rights_scenario");
    assert!(!out.contains("--forget"), "{out}");
    let named = out.split('`').filter(|part| part.starts_with("heimr "));
    let named: Vec<Vec<&str>> = named.map(|c| c.split(' ').collect()).collect();
    assert_eq!(named.len(), 2, "{out}");
    let (sys, kept) = off_without_rights();
    for words in named {
        let ["heimr", "unset", domain, key, "--to", to] = words[..] else {
            panic!("{words:?}");
        };
        let what = heimr::edit::Unsetting {
            domain,
            key,
            host: false,
            app: None,
        };
        let (ctx, mut state) = load(&sys);
        let done = heimr::edit::unset_in(&ctx, &mut state, what, Some(to));
        assert_eq!(done.unwrap(), 0);
    }
    assert_eq!(text(&sys), EARLIER_SLEEP);
    assert!(sys.file(&kept).is_some());
}

#[test]
fn headless_off_stays_with_the_profile_it_wrote_to_when_a_copy_has_more_of_it() {
    let start = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    for committed in [true, false] {
        let (sys, kept) = on_for_server(start);
        let switched = text(&sys);
        let from = switched.find("[profile.server.headless]").unwrap();
        let to = switched.find("[machine.TestMac]").unwrap();
        let copy = switched[from..to].replace("server", "lab");
        let split = switched
            .replace("screen_sharing = true\n", "")
            .replace("\"server\"", "\"server\", \"lab\"")
            + "\n"
            + &copy;
        sys.add_file(Path::new("/repo/heimr.toml"), split.as_bytes());
        let mut commits = vec![switched, start.into()];
        if committed {
            commits.insert(0, split);
        }
        has_commits(&sys, &commits);
        assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
        let left = start.replace("\"server\"", "\"server\", \"lab\"");
        assert_eq!(text(&sys), format!("{left}\n{copy}"), "{committed}");
        assert!(sys.file(&kept).is_none());
    }
}

#[test]
fn headless_off_finds_the_renamed_profile_when_the_same_commit_brought_a_new_one_of_the_old_name() {
    let start = "[profile.server]\n\n[machine.TestMac]\nprofiles = [\"server\"]\n";
    let (sys, kept) = on_for_server(start);
    let switched = text(&sys);
    let another = |config: &str| {
        config
            .replace("\"server\"", "\"rack\", \"server\"")
            .replace("profile.server", "profile.rack")
            + "\n[profile.server.headless]\nremote_login = true\nsleep = 7\n"
    };
    let both = another(&switched);
    has_commits(&sys, &[both.clone(), switched, start.into()]);
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    assert_eq!(off_as(&sys, "TestMac", None).unwrap(), 0);
    assert_eq!(text(&sys), another(start));
    assert!(sys.file(&kept).is_none());
}

#[test]
fn headless_off_leaves_the_new_mac_of_the_old_name_alone_when_it_has_the_same_settings() {
    let start = "[machine.TestMac]\n";
    let sys = setup_as("TestMac", start);
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    commands::headless_on(&ctx, &mut state, Some("here"), None).unwrap();
    let switched = text(&sys);
    let new = format!("\n[profile.server]\n\n{switched}").replace(
        "[machine.TestMac]\n",
        "[machine.TestMac]\nprofiles = [\"server\"]\n",
    );
    let both = switched.replace("TestMac", "Atelier") + &new;
    has_commits(&sys, &[both.clone(), switched, start.into()]);
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    assert_eq!(off_as(&sys, "Atelier", None).unwrap(), 0);
    assert_eq!(text(&sys), format!("[machine.Atelier]\n{new}"));
}
