use crate::support::{load, setup_as, text};
use heimr::areas::headless::{
    commands_for, on_mac, parse_disabled, parse_pmset, to_val, update_flags, updates_of, Seen,
    UPDATE_KEYS,
};
use heimr::commands::{self, ApplyOptions, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::model::{Status, Val};
use std::path::Path;

const PMSET: &str = "Battery Power:\n lidwake              1\n sleep                1\n displaysleep         2\nAC Power:\n Sleep On Power Button 1\n hibernatefile        /var/vm/sleepimage\n displaysleep         10\n womp                 0\n sleep                1\n disksleep            10\n autorestart          0\n";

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
        !calls.iter().any(|c| c.contains("screensharing")),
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
fn headless_off_restores_the_mac_and_removes_the_section() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    mac_today(&sys);
    let (ctx, mut state) = load(&sys);
    let err = commands::headless_off(&ctx, None).unwrap_err();
    assert!(
        format!("{err:#}").contains("no values saved by heimr headless on"),
        "{err:#}"
    );
    commands::headless_on(&ctx, &mut state, None, None).unwrap();
    sys.set_output(
        "pmset -g custom",
        0,
        " sleep 0\n disksleep 0\n womp 1\n autorestart 1\n",
    );
    let back = [
        "/usr/bin/pmset -a sleep 1",
        "/usr/bin/pmset -a disksleep 10",
        "/usr/bin/pmset -a womp 0",
        "/usr/bin/pmset -a autorestart 0",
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
        " sleep 0\n disksleep 10\n womp 0\n autorestart 0\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_full(
        "/usr/bin/sudo -n /usr/bin/pmset -a sleep 1",
        1,
        "",
        "pmset: no permission\n",
    );
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(commands::headless_off(&ctx, None).unwrap(), 1);
    assert!(sys.file(&commands::before_path(&ctx)).is_some());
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
