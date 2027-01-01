use crate::support::{child, load, load_as, printed, setup_as, text};
use heimr::areas::system::values::{self, Power};
use heimr::areas::system::{to_val, NewShell, KEYS};
use heimr::commands::{self, ApplyOptions, CaptureOptions, PlanOptions, UndoOptions};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use std::path::Path;

const FIREWALL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
const ASK_FIREWALL: &str =
    "/usr/libexec/ApplicationFirewall/socketfilterfw --getglobalstate --getstealthmode";
const ALL_OFF: &str = "Firewall is disabled. (State = 0)\nFirewall stealth mode is off\n";
const FILTERS: &str = "Firewall is enabled. (State = 1)\nFirewall stealth mode is off\n";
const HIDDEN: &str = "Firewall is enabled. (State = 1)\nFirewall stealth mode is on\n";
const ASK_POWER: &str = "pmset -g custom";
const LAPTOP: &str = "Battery Power:\n sleep                1\n displaysleep         2\n lowpowermode         1\nAC Power:\n sleep                0\n displaysleep         10\n lowpowermode         0\n";
const DESKTOP: &str =
    "AC Power:\n sleep                0\n displaysleep         10\n lowpowermode         0\n";
const ASK_NAME: &str = "scutil --get ComputerName";
const ASK_HOST: &str = "scutil --get LocalHostName";
const ASK_SHELL: &str = "dscl . -read /Users/me UserShell";
const ASK_ZONE: &str = "readlink /etc/localtime";
const FISH: &str = "/opt/homebrew/bin/fish";
const SHELLS: &str = "# List of acceptable shells\n/bin/bash\n/bin/zsh\n";

fn mac(section: &str) -> FakeSystem {
    let sys = setup_as("Mini", &format!("[machine.Mini]\n\n{section}"));
    sys.set_output(ASK_NAME, 0, "Mini\n");
    sys.set_output(ASK_HOST, 0, "Minis-Mac\n");
    sys.set_output(ASK_FIREWALL, 0, ALL_OFF);
    sys.set_output(ASK_POWER, 0, LAPTOP);
    sys.set_output("id -un", 0, "me\n");
    sys.set_output(ASK_SHELL, 0, "UserShell: /bin/bash\n");
    sys.set_output(ASK_ZONE, 0, "/var/db/timezone/zoneinfo/Europe/Rome\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.add_file(Path::new("/etc/shells"), SHELLS.as_bytes());
    for shell in ["/bin/bash", "/bin/zsh"] {
        sys.add_file_mode(Path::new(shell), b"shell", 0o755);
    }
    for zone in ["Europe/Berlin", "Europe/Rome"] {
        let at = format!("/usr/share/zoneinfo/{zone}");
        sys.add_file(Path::new(&at), b"TZif2");
    }
    sys
}

fn root(step: &str) -> String {
    format!("/usr/bin/sudo -n {step}")
}

fn works(sys: &FakeSystem, step: &str, ask: &str, then: &str) {
    sys.set_output(&root(step), 0, "");
    sys.set_output_after(&root(step), ask, 0, then);
}

fn rows(sys: &FakeSystem) -> Vec<(String, Status, String)> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("system"), None)
        .unwrap()
        .into_iter()
        .map(|r| {
            let note = r.entry.note.clone().unwrap_or_default();
            (r.entry.id.to_string(), r.status, note)
        })
        .collect()
}

fn note_of(sys: &FakeSystem, key: &str) -> (Status, String) {
    let found = rows(sys).into_iter().find(|(k, _, _)| k == key).unwrap();
    (found.1, found.2)
}

fn apply_with(sys: &FakeSystem, terminal: bool, new_shell: NewShell) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    ctx.interactive = terminal;
    ctx.new_shell = new_shell;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("system"), None, options).unwrap()
}

fn apply(sys: &FakeSystem) -> i32 {
    apply_with(sys, true, NewShell::Ask)
}

fn undo(sys: &FakeSystem, terminal: bool) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    let options = UndoOptions::default().yes(true);
    commands::undo(&ctx, &mut state, Some("system"), None, options).unwrap()
}

fn problems(sys: &FakeSystem) -> Vec<String> {
    let (ctx, _) = load(sys);
    commands::problems(&ctx).unwrap()
}

fn has(list: &[String], words: &[&str]) -> bool {
    list.iter().any(|l| words.iter().all(|w| l.contains(w)))
}

fn as_root(sys: &FakeSystem) -> Vec<String> {
    let calls = sys.calls().into_iter();
    calls
        .filter(|c| c.starts_with("/usr/bin/sudo -n /"))
        .collect()
}

#[test]
fn values_have_the_form_macos_takes() {
    let int = |i: i64| toml::Value::Integer(i);
    let string = |s: &str| toml::Value::String(s.into());
    let yes = toml::Value::Boolean(true);
    for (key, v) in [
        ("computer_name", string("Svens Büro-Mac")),
        ("local_hostname", string("mac-mini")),
        ("firewall", yes.clone()),
        ("firewall_stealth", yes.clone()),
        ("shell", string("/opt/homebrew/bin/fish")),
        ("timezone", string("America/Argentina/Buenos_Aires")),
        ("timezone", string("Etc/GMT+5")),
        ("battery_sleep", int(0)),
        ("battery_display_sleep", int(1440)),
        ("low_power", string("adapter")),
    ] {
        assert!(to_val(key, &v).is_ok(), "{key} = {v}");
    }
    for (key, v) in [
        ("computer_name", string("")),
        ("computer_name", string("-Mini")),
        ("computer_name", string(" Mini")),
        ("computer_name", string("Mi\u{1b}ni")),
        ("local_hostname", string("mac mini")),
        ("local_hostname", string("mac.local")),
        ("local_hostname", string("-mac")),
        ("local_hostname", string("mac-")),
        ("local_hostname", string(&"a".repeat(64))),
        ("firewall", string("on")),
        ("firewall_stealth", int(1)),
        ("shell", string("zsh")),
        ("shell", string("/bin/../tmp/sh")),
        ("shell", string("/bin//zsh")),
        ("shell", string("/bin/zsh -x")),
        ("shell", string("/bin/zsh\n/tmp/x")),
        ("timezone", string("/etc/passwd")),
        ("timezone", string("../Europe/Berlin")),
        ("timezone", string("-Europe")),
        ("timezone", string("")),
        ("battery_sleep", int(-1)),
        ("battery_sleep", int(1441)),
        ("battery_display_sleep", yes.clone()),
        ("low_power", string("sometimes")),
    ] {
        let e = to_val(key, &v).expect_err(&format!("{key} = {v}"));
        assert!(format!("{e:#}").contains(values::takes(key)), "{e:#}");
    }
    let e = to_val("timezone", &string("auto")).unwrap_err();
    assert!(format!("{e:#}").contains("System Settings"), "{e:#}");
    let e = to_val("hostname", &yes).unwrap_err();
    assert!(format!("{e:#}").contains("unknown setting"), "{e:#}");
}

#[test]
fn the_answers_of_macos_are_read() {
    assert_eq!(values::firewall_on(ALL_OFF), Some(false));
    assert_eq!(values::firewall_on(HIDDEN), Some(true));
    assert_eq!(
        values::firewall_on(
            "Firewall is blocking all non-essential incoming connections. (State = 2)"
        ),
        Some(true)
    );
    assert_eq!(values::firewall_on("no idea"), None);
    assert_eq!(values::stealth_on(HIDDEN), Some(true));
    assert_eq!(values::stealth_on(FILTERS), Some(false));
    assert_eq!(values::stealth_on("Stealth mode enabled"), Some(true));
    assert_eq!(values::stealth_on("Firewall is enabled. (State = 1)"), None);
    assert_eq!(
        values::shell_in("UserShell: /bin/zsh\n").as_deref(),
        Some("/bin/zsh")
    );
    assert_eq!(values::shell_in("No such key: UserShell\n"), None);
    assert_eq!(
        values::zone_in("/var/db/timezone/zoneinfo/Europe/Berlin\n").as_deref(),
        Some("Europe/Berlin")
    );
    assert_eq!(values::zone_in("/etc/somewhere\n"), None);
}

#[test]
fn low_power_names_the_sources_it_is_on_for() {
    let both = |battery: u8, adapter: u8| {
        format!("Battery Power:\n lowpowermode {battery}\nAC Power:\n lowpowermode {adapter}\n")
    };
    for (battery, adapter, mode) in [
        (0, 0, "never"),
        (1, 1, "always"),
        (1, 0, "battery"),
        (0, 1, "adapter"),
    ] {
        let power = Power::parse(&both(battery, adapter));
        assert_eq!(power.low().unwrap().as_string(), Some(mode));
        assert_eq!(power.meant(mode), mode);
    }
    let desktop = Power::parse(DESKTOP);
    assert_eq!(desktop.low().unwrap().as_string(), Some("never"));
    assert_eq!(desktop.meant("battery"), "never");
    assert_eq!(desktop.meant("adapter"), "always");
    assert!(Power::parse("AC Power:\n sleep 0\n").low().is_err());
}

fn three_modes(battery: u8, adapter: u8) -> String {
    format!(
        "Battery Power:\n powermode            {battery}\n sleep                1\nAC Power:\n powermode            {adapter}\n sleep                0\n"
    )
}

#[test]
fn low_power_is_read_on_a_mac_with_three_power_modes() {
    for (battery, adapter, mode) in [
        (0, 0, "never"),
        (1, 1, "always"),
        (1, 0, "battery"),
        (0, 1, "adapter"),
        (2, 2, "never"),
        (1, 2, "battery"),
        (2, 1, "adapter"),
    ] {
        let power = Power::parse(&three_modes(battery, adapter));
        let low = power.low().unwrap();
        assert_eq!(low.as_string(), Some(mode), "{battery} {adapter}");
    }
    let sys = mac("[system]\nlow_power = \"battery\"\n");
    sys.set_output(ASK_POWER, 0, three_modes(1, 2));
    assert_eq!(note_of(&sys, "low_power").0, Status::InSync);
}

#[test]
fn high_power_mode_stays_where_low_power_mode_is_not_wanted() {
    for (mode, before, after, steps) in [
        ("battery", (0, 2), (1, 2), &["-b lowpowermode 1"][..]),
        ("adapter", (2, 0), (2, 1), &["-c lowpowermode 1"]),
        ("never", (1, 2), (0, 2), &["-b lowpowermode 0"]),
        ("never", (2, 1), (2, 0), &["-c lowpowermode 0"]),
        ("never", (1, 0), (0, 0), &["-a lowpowermode 0"]),
        (
            "battery",
            (0, 1),
            (1, 0),
            &["-c lowpowermode 0", "-b lowpowermode 1"],
        ),
    ] {
        let sys = mac(&format!("[system]\nlow_power = \"{mode}\"\n"));
        sys.set_output(ASK_POWER, 0, three_modes(before.0, before.1));
        let steps: Vec<String> = steps
            .iter()
            .map(|s| format!("/usr/bin/pmset {s}"))
            .collect();
        for step in &steps {
            sys.set_output(&root(step), 0, "");
        }
        let then = three_modes(after.0, after.1);
        works(&sys, steps.last().unwrap(), ASK_POWER, &then);
        assert_eq!(apply(&sys), 0, "{mode} {before:?}: {:?}", sys.calls());
        let ran: Vec<String> = steps.iter().map(|s| root(s)).collect();
        assert_eq!(as_root(&sys), ran, "{mode} {before:?}");
    }
}

#[test]
fn high_power_scenario() {
    if !child() {
        return;
    }
    for (mode, battery, adapter) in [
        ("always", 0, 2),
        ("always", 2, 2),
        ("battery", 2, 0),
        ("battery", 0, 2),
    ] {
        let sys = mac(&format!("[system]\nlow_power = \"{mode}\"\n"));
        sys.set_output(ASK_POWER, 0, three_modes(battery, adapter));
        let (ctx, mut state) = load(&sys);
        let options = PlanOptions::default().all(true);
        commands::plan(&ctx, &mut state, Some("system"), None, options).unwrap();
        println!("====");
    }
}

#[test]
fn a_plan_says_where_low_power_mode_replaces_high_power_mode() {
    let out = printed!("high_power_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let ends = "High Power Mode is switched off";
    for (at, place) in [
        (0, "on the power adapter"),
        (1, "on battery and on the power adapter"),
        (2, "on battery"),
    ] {
        let said = format!("{ends} {place}, and heimr cannot switch it on again");
        assert!(parts[at].contains(&said), "{said}\n{out}");
    }
    assert!(parts[3].contains("pmset -b lowpowermode 1"), "{out}");
    assert!(!parts[3].contains(ends), "{out}");
}

#[test]
fn only_the_tools_a_written_key_needs_are_asked() {
    let sys = mac("");
    assert!(rows(&sys).is_empty());
    for ask in [ASK_FIREWALL, ASK_POWER, ASK_SHELL, ASK_ZONE, ASK_HOST] {
        assert!(!sys.called(ask), "{ask}");
    }
    let sys = mac("[system]\nfirewall = true\nfirewall_stealth = true\n");
    assert_eq!(rows(&sys).len(), 2);
    let asked = sys.calls().iter().filter(|c| *c == ASK_FIREWALL).count();
    assert_eq!(asked, 1, "one answer holds both");
    assert!(!sys.called(ASK_POWER));
    assert!(!sys.called(ASK_SHELL));
}

#[test]
fn every_setting_is_written_as_root_and_read_back() {
    let sys = mac("[system]\nfirewall = true\nfirewall_stealth = true\nshell = \"/bin/zsh\"\ntimezone = \"Europe/Berlin\"\nbattery_sleep = 10\n\n[machine.Mini.system]\nlocal_hostname = \"mac-mini\"\n");
    let firewall = format!("{FIREWALL} --setglobalstate on");
    let stealth = format!("{FIREWALL} --setstealthmode on");
    works(&sys, &firewall, ASK_FIREWALL, FILTERS);
    works(&sys, &stealth, ASK_FIREWALL, HIDDEN);
    works(
        &sys,
        "/usr/bin/chsh -s /bin/zsh me",
        ASK_SHELL,
        "UserShell: /bin/zsh\n",
    );
    let zone = "/usr/sbin/systemsetup -settimezone Europe/Berlin";
    works(
        &sys,
        zone,
        ASK_ZONE,
        "/var/db/timezone/zoneinfo/Europe/Berlin\n",
    );
    let sleep = "/usr/bin/pmset -b sleep 10";
    works(
        &sys,
        sleep,
        ASK_POWER,
        &LAPTOP.replacen("  1\n", "  10\n", 1),
    );
    let host = "/usr/sbin/scutil --set LocalHostName mac-mini";
    works(&sys, host, ASK_HOST, "mac-mini\n");
    assert_eq!(apply(&sys), 0, "{:#?}", sys.calls());
    let calls = as_root(&sys);
    let wanted = [
        sleep,
        &firewall,
        &stealth,
        host,
        "/usr/bin/chsh -s /bin/zsh me",
        zone,
    ];
    assert_eq!(calls, wanted.map(root));
    assert!(sys.called("/usr/bin/sudo -k"));
    assert!(rows(&sys).iter().all(|(_, s, _)| *s == Status::InSync));
}

#[test]
fn a_command_that_changes_nothing_does_not_count_as_applied() {
    if child() {
        let sys = mac("[system]\nbattery_sleep = 10\n");
        sys.set_output(&root("/usr/bin/pmset -b sleep 10"), 0, "");
        assert_eq!(apply(&sys), 1);
        assert_eq!(note_of(&sys, "battery_sleep").0, Status::New);
        return;
    }
    let said = printed!("a_command_that_changes_nothing_does_not_count_as_applied");
    assert!(
        said.contains("the command ran, but this Mac still has 1"),
        "{said}"
    );
}

#[test]
fn a_command_that_fails_is_named_with_its_reason() {
    if child() {
        let sys = mac("[system]\nshell = \"/bin/zsh\"\nbattery_sleep = 10\n");
        let chsh = root("/usr/bin/chsh -s /bin/zsh me");
        sys.set_output_full(&chsh, 1, "", "chsh: no changes made\n");
        let sleep = "/usr/bin/pmset -b sleep 10";
        works(
            &sys,
            sleep,
            ASK_POWER,
            &LAPTOP.replacen("  1\n", "  10\n", 1),
        );
        assert_eq!(apply(&sys), 1);
        assert_eq!(note_of(&sys, "battery_sleep").0, Status::InSync);
        assert_eq!(note_of(&sys, "shell").0, Status::New);
        return;
    }
    let said = printed!("a_command_that_fails_is_named_with_its_reason");
    assert!(
        said.contains("/usr/bin/chsh -s /bin/zsh me failed (exit 1): chsh: no changes made"),
        "{said}"
    );
}

#[test]
fn without_a_terminal_nothing_is_written() {
    let sys = mac("[system]\nfirewall = true\n");
    assert_eq!(apply_with(&sys, false, NewShell::Add), 1);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_password_that_was_not_given_leaves_everything() {
    let sys = mac("[system]\nfirewall = true\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    assert_eq!(apply(&sys), 1);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn the_time_zone_may_take_seconds_and_vanish_for_a_moment() {
    let sys = mac("[system]\ntimezone = \"Europe/Berlin\"\n");
    let set = "/usr/sbin/systemsetup -settimezone Europe/Berlin";
    sys.set_output_full(&root(set), 0, "", "### Error:-99 File:InternetServices.m\n");
    let rome = b"/var/db/timezone/zoneinfo/Europe/Rome\n".to_vec();
    let berlin = b"/var/db/timezone/zoneinfo/Europe/Berlin\n".to_vec();
    let mut answers = vec![(0, rome.clone()); 5];
    answers.extend([(1, Vec::new()), (1, Vec::new()), (0, berlin)]);
    sys.set_outputs_in_order(ASK_ZONE, &answers);
    sys.set_output(ASK_ZONE, 0, "/var/db/timezone/zoneinfo/Europe/Berlin\n");
    assert_eq!(apply(&sys), 0);
    let waits = sys
        .calls()
        .iter()
        .filter(|c| c.starts_with("pause"))
        .count();
    assert!(waits >= 3, "{waits}");
}

#[test]
fn a_time_zone_that_macos_picks_by_location_says_so() {
    let sys = mac("[system]\ntimezone = \"Europe/Berlin\"\n");
    let domain = Path::new("/Library/Preferences/com.apple.timezone.auto.plist");
    assert_eq!(note_of(&sys, "timezone"), (Status::New, String::new()));
    let mut on = plist::Dictionary::new();
    on.insert("Active".into(), plist::Value::Boolean(true));
    let on = plist::Value::Dictionary(on);
    sys.add_file(domain, &heimr::plistutil::to_xml(&on).unwrap());
    assert!(note_of(&sys, "timezone").1.contains("by location"));
}

#[test]
fn a_mac_without_a_battery_leaves_the_battery_values_out() {
    let sys =
        mac("[system]\nbattery_sleep = 10\nbattery_display_sleep = 5\nlow_power = \"battery\"\n");
    sys.set_output(ASK_POWER, 0, DESKTOP);
    for key in ["battery_sleep", "battery_display_sleep"] {
        let (status, note) = note_of(&sys, key);
        assert_eq!(status, Status::Unreadable);
        assert_eq!(note, "this Mac has no battery");
    }
    assert_eq!(
        note_of(&sys, "low_power").0,
        Status::InSync,
        "on for the battery is never on a Mac without one"
    );
    apply(&sys);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn low_power_mode_is_written_for_each_source() {
    let sys = mac("[system]\nlow_power = \"adapter\"\n");
    let off = "/usr/bin/pmset -b lowpowermode 0";
    let on = "/usr/bin/pmset -c lowpowermode 1";
    sys.set_output(&root(off), 0, "");
    let after = "Battery Power:\n lowpowermode 0\nAC Power:\n lowpowermode 1\n";
    works(&sys, on, ASK_POWER, after);
    assert_eq!(apply(&sys), 0);
    assert_eq!(as_root(&sys), [root(off), root(on)]);
}

#[test]
fn a_refusal_that_exits_with_zero_is_shown() {
    if child() {
        let sys = mac("[system]\nlow_power = \"always\"\n");
        let set = root("/usr/bin/pmset -a lowpowermode 1");
        sys.set_output(&set, 0, "LowPowerMode not supported on AC Power\n");
        assert_eq!(apply(&sys), 1);
        return;
    }
    let said = printed!("a_refusal_that_exits_with_zero_is_shown");
    assert!(
        said.contains("still has \"battery\" (LowPowerMode not supported on AC Power)"),
        "{said}"
    );
}

#[test]
fn a_mac_without_low_power_mode_leaves_it_out() {
    let sys = mac("[system]\nlow_power = \"never\"\n");
    sys.set_output(ASK_POWER, 0, "AC Power:\n sleep 0\n");
    let (status, note) = note_of(&sys, "low_power");
    assert_eq!(status, Status::Unreadable);
    assert!(note.contains("no lowpowermode"), "{note}");
}

#[test]
fn a_tool_that_does_not_answer_is_named() {
    let sys = mac("[system]\nfirewall = true\nshell = \"/bin/zsh\"\nbattery_sleep = 1\n");
    sys.set_output(ASK_FIREWALL, 1, "");
    sys.set_output(ASK_SHELL, 0, "No such key: UserShell\n");
    sys.set_output(ASK_POWER, 1, "");
    for (key, words) in [
        ("firewall", "socketfilterfw"),
        ("shell", "dscl"),
        ("battery_sleep", "pmset"),
    ] {
        let (status, note) = note_of(&sys, key);
        assert_eq!(status, Status::Unreadable, "{key}");
        assert!(note.contains(words), "{note}");
    }
    apply(&sys);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn what_a_profile_manages_is_left_alone() {
    let sys = firewall_from_a_profile("[system]\nfirewall = true\nfirewall_stealth = true\n");
    let (status, note) = note_of(&sys, "firewall");
    assert_eq!(status, Status::Unreadable);
    assert!(note.contains("configuration profile"), "{note}");
    assert_eq!(note_of(&sys, "firewall_stealth").0, Status::New);
    apply(&sys);
    assert_eq!(
        as_root(&sys),
        [root(&format!("{FIREWALL} --setstealthmode on"))]
    );
}

fn firewall_from_a_profile(section: &str) -> FakeSystem {
    let sys = mac(section);
    let mut managed = plist::Dictionary::new();
    managed.insert("EnableFirewall".into(), plist::Value::Boolean(false));
    let managed = heimr::plistutil::to_xml(&plist::Value::Dictionary(managed)).unwrap();
    let at = Path::new("/Library/Managed Preferences/com.apple.security.firewall.plist");
    sys.add_file(at, &managed);
    sys
}

#[test]
fn what_is_left_alone_is_not_called_unreadable() {
    if child() {
        let sys = firewall_from_a_profile("[system]\nfirewall = true\nfirewall_stealth = true\n");
        let stealth = format!("{FIREWALL} --setstealthmode on");
        let hidden = "Firewall is disabled. (State = 0)\nFirewall stealth mode is on\n";
        works(&sys, &stealth, ASK_FIREWALL, hidden);
        apply(&sys);
        apply(&sys);
        let (ctx, mut state) = load(&sys);
        let area = Some("system");
        commands::status(&ctx, &mut state, area, None, Default::default()).unwrap();
        commands::diff(&ctx, &mut state, area, None).unwrap();
        return;
    }
    let said = printed!("what_is_left_alone_is_not_called_unreadable");
    for line in [
        "Applied 1 of 1.\n",
        "\n1 entry was left out, and the reason is above.\n",
        "\nNothing to apply; 1 entry was left out, and the reason is above.\n",
        "1 of 2 entries in sync; 1 left unchanged.\n",
        "\n1 entry left out, nothing compared.\n",
    ] {
        assert!(said.contains(line), "{line} in\n{said}");
    }
    assert!(!said.contains("not readable"), "{said}");
}

#[test]
fn a_run_counts_what_it_cannot_read_apart_from_what_it_leaves_alone() {
    if child() {
        let keys = "[system]\nfirewall = true\nbattery_sleep = 10\n";
        for section in [keys.to_string(), format!("{keys}firewall_stealth = true\n")] {
            let sys = firewall_from_a_profile(&section);
            let stealth = format!("{FIREWALL} --setstealthmode on");
            let hidden = "Firewall is disabled. (State = 0)\nFirewall stealth mode is on\n";
            works(&sys, &stealth, ASK_FIREWALL, hidden);
            sys.set_output(ASK_POWER, 1, "");
            apply(&sys);
        }
        return;
    }
    let said = printed!("a_run_counts_what_it_cannot_read_apart_from_what_it_leaves_alone");
    let both = "1 entry is not readable and 1 more was left out, and the reasons are above.\n";
    for line in [format!("\nNothing to apply; {both}"), format!("\n{both}")] {
        assert!(said.contains(&line), "{line} in\n{said}");
    }
}

#[test]
fn without_all_a_run_takes_the_values_it_knows_and_leaves_new_ones() {
    let sys = mac("[system]\nbattery_sleep = 10\n");
    let sleep = |n: u32| format!("/usr/bin/pmset -b sleep {n}");
    let power = |n: u32| LAPTOP.replacen("sleep                1", &format!("sleep {n}"), 1);
    works(&sys, &sleep(10), ASK_POWER, &power(10));
    assert_eq!(apply(&sys), 0);
    let toml = text(&sys).replace("battery_sleep = 10", "battery_sleep = 20\nfirewall = true");
    sys.add_file(Path::new("/repo/heimr.toml"), toml.as_bytes());
    works(&sys, &sleep(20), ASK_POWER, &power(20));
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(as_root(&sys), [root(&sleep(10)), root(&sleep(20))]);
}

#[test]
fn a_shell_nobody_can_start_never_becomes_the_login_shell() {
    let not_a_program = |sys: &FakeSystem| {
        sys.add_file_mode(Path::new("/opt/tools/sh"), b"text", 0o644);
        sys.add_file(Path::new("/etc/shells"), b"/bin/bash\n/opt/tools/sh\n");
    };
    let elsewhere = |sys: &FakeSystem| {
        sys.add_file_mode(Path::new("/opt/tools/sh"), b"shell", 0o755);
    };
    let missing = |_: &FakeSystem| {};
    let cases: [&dyn Fn(&FakeSystem); 3] = [&not_a_program, &elsewhere, &missing];
    for (n, prepare) in cases.iter().enumerate() {
        let sys = mac("[system]\nshell = \"/opt/tools/sh\"\n");
        prepare(&sys);
        assert_eq!(apply_with(&sys, true, NewShell::Add), 1);
        assert!(as_root(&sys).is_empty(), "case {n}: {:?}", sys.calls());
    }
}

fn with_fish() -> FakeSystem {
    let sys = mac(&format!("[system]\nshell = \"{FISH}\"\n"));
    sys.add_file_mode(Path::new("/opt/homebrew/bin/brew"), b"brew", 0o755);
    sys.add_file_mode(Path::new(FISH), b"fish", 0o755);
    let add = root("/usr/bin/tee -a /etc/shells");
    sys.set_output(&add, 0, "");
    let now = format!("{SHELLS}{FISH}\n");
    sys.set_file_after(&add, Path::new("/etc/shells"), now.as_bytes());
    let chsh = format!("/usr/bin/chsh -s {FISH} me");
    works(&sys, &chsh, ASK_SHELL, &format!("UserShell: {FISH}\n"));
    sys
}

const ADD: &str = "/usr/bin/tee -a /etc/shells";

#[test]
fn a_shell_from_homebrew_is_added_only_after_a_yes() {
    for (answer, code, steps) in [("y", 0, 2), ("n", 1, 0), ("", 1, 0)] {
        let sys = with_fish();
        sys.set_answers(&[answer]);
        assert_eq!(apply(&sys), code, "{answer:?}: {:#?}", sys.calls());
        assert!(sys.questions()[0].contains("/etc/shells"));
        assert_eq!(as_root(&sys).len(), steps, "{answer:?}");
    }
}

#[test]
fn a_shell_is_added_without_a_question_only_with_the_flag() {
    let sys = with_fish();
    assert_eq!(apply_with(&sys, true, NewShell::Add), 0);
    assert_eq!(
        sys.input_of(&root(ADD)).unwrap(),
        format!("{FISH}\n").as_bytes()
    );
    for way in [NewShell::Leave, NewShell::Ask] {
        let sys = with_fish();
        assert_eq!(apply_with(&sys, true, way), 1);
        assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
    }
}

#[test]
fn a_list_of_shells_without_a_last_line_break_gets_one() {
    let sys = with_fish();
    sys.add_file(Path::new("/etc/shells"), b"/bin/bash\n/bin/zsh");
    assert_eq!(apply_with(&sys, true, NewShell::Add), 0);
    assert_eq!(
        sys.input_of(&root(ADD)).unwrap(),
        format!("\n{FISH}\n").as_bytes()
    );
}

#[test]
fn the_login_shell_stays_when_the_list_did_not_take_the_new_one() {
    let sys = with_fish();
    let same = SHELLS.as_bytes();
    sys.set_file_after(&root(ADD), Path::new("/etc/shells"), same);
    assert_eq!(apply_with(&sys, true, NewShell::Add), 1);
    assert_eq!(as_root(&sys), [root(ADD)]);
}

#[test]
fn a_link_in_the_homebrew_folder_to_another_place_is_not_added() {
    let sys = with_fish();
    sys.add_file_mode(Path::new("/Users/me/evil"), b"evil", 0o755);
    sys.add_link(Path::new(FISH), Path::new("/Users/me/evil"));
    assert_eq!(apply_with(&sys, true, NewShell::Add), 1);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn the_plan_says_what_makes_the_mac_less_safe() {
    if child() {
        let sys =
            mac("[system]\nfirewall = false\nfirewall_stealth = false\nshell = \"/bin/zsh\"\n");
        sys.set_output(ASK_FIREWALL, 0, HIDDEN);
        let (ctx, mut state) = load(&sys);
        let options = PlanOptions::default().all(true);
        commands::plan(&ctx, &mut state, Some("system"), None, options).unwrap();
        return;
    }
    let said = printed!("the_plan_says_what_makes_the_mac_less_safe");
    for words in [
        "switch the firewall off; sudo",
        "switch stealth mode off; sudo",
        "change the login shell; sudo",
        "the firewall is switched off, and this Mac then takes every connection",
        "stealth mode is switched off",
        "starts /bin/zsh and no longer /bin/bash",
    ] {
        assert!(said.contains(words), "{words} in\n{said}");
    }
}

#[test]
fn undo_puts_the_values_back_as_root() {
    let sys = mac("[system]\nfirewall = true\nbattery_sleep = 10\n");
    let on = format!("{FIREWALL} --setglobalstate on");
    let off = format!("{FIREWALL} --setglobalstate off");
    works(&sys, &on, ASK_FIREWALL, FILTERS);
    let sleep = "/usr/bin/pmset -b sleep 10";
    works(
        &sys,
        sleep,
        ASK_POWER,
        &LAPTOP.replacen("  1\n", "  10\n", 1),
    );
    assert_eq!(apply(&sys), 0);
    works(&sys, &off, ASK_FIREWALL, ALL_OFF);
    works(&sys, "/usr/bin/pmset -b sleep 1", ASK_POWER, LAPTOP);
    let before = as_root(&sys).len();
    assert_eq!(undo(&sys, false), 1, "without a terminal it remains");
    assert_eq!(as_root(&sys).len(), before);
    assert_eq!(undo(&sys, true), 0);
    let after = as_root(&sys)[before..].to_vec();
    assert_eq!(after, [root("/usr/bin/pmset -b sleep 1"), root(&off)]);
    let (_, status, _) = &rows(&sys)[1];
    assert_ne!(*status, Status::New, "the next apply does not redo it");
}

#[test]
fn undo_shows_that_the_firewall_goes_off() {
    if child() {
        let sys = mac("[system]\nfirewall = true\n");
        let on = format!("{FIREWALL} --setglobalstate on");
        works(&sys, &on, ASK_FIREWALL, FILTERS);
        assert_eq!(apply(&sys), 0);
        undo(&sys, true);
        return;
    }
    let said = printed!("undo_shows_that_the_firewall_goes_off");
    assert!(said.contains("the firewall is switched off"), "{said}");
}

#[test]
fn undo_leaves_a_login_shell_that_is_gone() {
    let sys = mac("[system]\nshell = \"/bin/zsh\"\n");
    works(
        &sys,
        "/usr/bin/chsh -s /bin/zsh me",
        ASK_SHELL,
        "UserShell: /bin/zsh\n",
    );
    sys.set_output(ASK_SHELL, 0, "UserShell: /opt/homebrew/bin/fish\n");
    assert_eq!(apply(&sys), 0);
    let before = as_root(&sys).len();
    assert_eq!(undo(&sys, true), 1);
    assert_eq!(as_root(&sys).len(), before, "{:?}", sys.calls());
}

#[test]
fn capture_takes_what_the_mac_has() {
    let sys = mac("[system]\nfirewall = true\nshell = \"/bin/zsh\" # everywhere\ntimezone = \"Europe/Berlin\"\nbattery_sleep = 10\nlow_power = \"never\"\n\n[machine.Mini.system]\nlocal_hostname = \"mac-mini\"\n");
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("system"), None, options).unwrap();
    let toml = text(&sys);
    for line in [
        "firewall = false",
        "shell = \"/bin/bash\" # everywhere",
        "timezone = \"Europe/Rome\"",
        "battery_sleep = 1\n",
        "low_power = \"battery\"",
        "[machine.Mini.system]\nlocal_hostname = \"Minis-Mac\"",
    ] {
        assert!(toml.contains(line), "{line} in\n{toml}");
    }
}

#[test]
fn capture_writes_a_host_name_only_for_this_mac() {
    let sys = mac("[machine.Mini.system]\nlocal_hostname = \"mac-mini\"\n");
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default()
        .all(true)
        .yes(true)
        .to(Some("shared"));
    commands::capture_to(&ctx, &mut state, Some("system"), None, options).unwrap();
    assert!(!text(&sys).contains("Minis-Mac"), "{}", text(&sys));
}

const RENAMED: &str = "[machine.\"Mac mini\".system]\ncomputer_name = \"Mac mini\"\n";
const NAME: &str = "/usr/sbin/scutil --set ComputerName Mac mini";

fn named(old: &str, more: &str) -> FakeSystem {
    let sys = setup_as(old, &format!("{RENAMED}{more}"));
    sys.set_output(ASK_NAME, 0, format!("{old}\n"));
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    works(&sys, NAME, ASK_NAME, "Mac mini\n");
    sys
}

fn apply_name(sys: &FakeSystem) -> i32 {
    let (mut ctx, mut state) = load_as(sys, "Mac mini");
    ctx.terminal = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("system"), None, options).unwrap()
}

#[test]
fn the_computer_name_follows_the_section() {
    let sys = named("MacBook", "");
    assert_eq!(apply_name(&sys), 0, "{:#?}", sys.calls());
    assert_eq!(as_root(&sys), [root(NAME)]);
}

#[test]
fn a_mac_with_a_section_of_its_own_keeps_its_name() {
    let sys = named("MacBook", "\n[machine.MacBook]\n");
    assert_ne!(apply_name(&sys), 0);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn undo_never_takes_the_name_a_section_goes_by() {
    let sys = named("MacBook", "");
    assert_eq!(apply_name(&sys), 0);
    let (mut ctx, mut state) = load_as(&sys, "Mac mini");
    ctx.terminal = true;
    let options = UndoOptions::default().yes(true);
    assert_eq!(
        commands::undo(&ctx, &mut state, Some("system"), None, options).unwrap(),
        1
    );
    assert_eq!(as_root(&sys), [root(NAME)]);
}

#[test]
fn check_refuses_names_that_do_not_belong_to_one_mac() {
    let sys = mac(
        "[system]\ncomputer_name = \"Mini\"\n\n[profile.desk.system]\nlocal_hostname = \"mini\"\n",
    );
    let found = problems(&sys);
    assert!(
        has(&found, &["shared", "computer_name", "[machine."]),
        "{found:?}"
    );
    assert!(
        has(&found, &["profile:desk", "local_hostname"]),
        "{found:?}"
    );
    let sys = mac("[machine.Mini.system]\ncomputer_name = \"Mini\"\nlocal_hostname = \"mini\"\n");
    assert!(problems(&sys).is_empty(), "{:?}", problems(&sys));
}

#[test]
fn check_wants_the_computer_name_to_be_that_of_the_section() {
    let sys = mac("[machine.Mini.system]\ncomputer_name = \"Mac mini\"\n");
    let found = problems(&sys);
    assert!(
        has(
            &found,
            &["computer_name", "heimr machine rename Mini 'Mac mini'"]
        ),
        "{found:?}"
    );
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let e = commands::apply(&ctx, &mut state, Some("system"), None, options).unwrap_err();
    assert!(e.to_string().contains("nothing was applied"), "{e:#}");
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
    let sys = mac("[machine.Mini.system]\ncomputer_name = \"--follow\"\n");
    let found = problems(&sys);
    assert!(
        has(&found, &["`heimr machine rename -- Mini --follow`"]),
        "{found:?}"
    );
}

#[test]
fn check_names_two_macs_with_one_host_name() {
    let sys = mac("[machine.Mini.system]\nlocal_hostname = \"Mac\"\n\n[machine.Air.system]\nlocal_hostname = \"mac\"\n");
    assert!(
        has(
            &problems(&sys),
            &["Air (\"mac\")", "Mini (\"Mac\")", "case does not count"]
        ),
        "{:?}",
        problems(&sys)
    );
    let sys = mac("[machine.Mini.system]\nlocal_hostname = \"Mac\"\n\n[machine.Air.system]\nlocal_hostname = \"Mac\"\n");
    assert!(
        has(&problems(&sys), &["is \"Mac\" for Air and Mini"]),
        "{:?}",
        problems(&sys)
    );
}

#[test]
fn check_names_values_headless_writes_too() {
    let both = "[headless]\nsleep = 0\n\n[profile.desk.system]\nbattery_sleep = 10\nbattery_display_sleep = 5\n\n[machine.Air]\nprofiles = [\"desk\"]\n";
    let found = problems(&mac(both));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        has(&found, &["machine Air", "headless sleep", "battery_sleep"]),
        "{found:?}"
    );
    let off = format!("{both}\n[machine.Air.manage]\nheadless = false\n");
    assert!(
        problems(&mac(&off)).is_empty(),
        "{:?}",
        problems(&mac(&off))
    );
}

const KOLKATA: &str = r#"{"same":["Asia/Calcutta"]}"#;

fn zones_of_macos(sys: &FakeSystem) {
    sys.set_program("osascript", |args| {
        let said: Vec<&str> = args[3..]
            .iter()
            .map(|zone| match *zone {
                "Europe/Berlin" | "Europe/Rome" | "Asia/Calcutta" | "GMT" => r#"{"known":true}"#,
                "UTC" => r#"{"same":["GMT"]}"#,
                "Asia/Kolkata" => KOLKATA,
                "europe/berlin" => r#"{"spelled":"Europe/Berlin"}"#,
                "Asia/Kuwait" => r#"{"same":["A/A","B/B","C/C","D/D"]}"#,
                _ => r#"{"same":[]}"#,
            })
            .collect();
        heimr::system::Output {
            code: 0,
            stdout: format!("[{}]", said.join(",")).into_bytes(),
            stderr: String::new(),
        }
    });
}

#[test]
fn check_takes_the_time_zones_macos_takes() {
    for (zone, words) in [
        ("Europe/Berlin", None),
        ("GMT", None),
        ("Asia/Calcutta", None),
        ("UTC", Some("called GMT")),
        ("Asia/Kolkata", Some("called Asia/Calcutta")),
        ("Asia/Kuwait", Some("; A/A, B/B, C/C have the same times")),
        ("PST8PDT", Some("the name of a place")),
        ("Etc/GMT+5", Some("the name of a place")),
        ("Europe/Belin", Some("not a time zone")),
        ("europe/berlin", Some("spelled \"Europe/Berlin\"")),
        ("Europe", Some("the name of a place")),
        ("auto", Some("System Settings")),
    ] {
        let sys = mac(&format!("[system]\ntimezone = \"{zone}\"\n"));
        zones_of_macos(&sys);
        let found = problems(&sys);
        match words {
            None => assert!(found.is_empty(), "{zone}: {found:?}"),
            Some(words) => assert!(has(&found, &["timezone", words]), "{zone}: {found:?}"),
        }
    }
}

#[test]
fn check_without_an_answer_from_macos_refuses_only_what_no_mac_takes() {
    let notes = |sys: &FakeSystem| heimr::areas::system::zones::notes(&load(sys).0);
    for (zone, refused, noted) in [
        ("Europe/Berlin", false, false),
        ("GMT", false, false),
        ("Asia/Calcutta", false, true),
        ("UTC", true, false),
        ("US/Pacific", true, false),
        ("europe/berlin", true, false),
    ] {
        let sys = mac(&format!("[system]\ntimezone = \"{zone}\"\n"));
        if zone == "GMT" {
            sys.add_file(Path::new("/usr/share/zoneinfo/GMT"), b"TZif2");
        }
        assert_eq!(!problems(&sys).is_empty(), refused, "{zone}");
        assert_eq!(!notes(&sys).is_empty(), noted, "{zone}");
    }
    let sys = setup_as("Mini", "[system]\ntimezone = \"Asia/Calcutta\"\n");
    assert!(problems(&sys).is_empty() && notes(&sys).is_empty());
}

#[test]
fn a_time_zone_only_another_mac_may_know_does_not_hold_this_one_up() {
    let sys = mac("[machine.Air.system]\ntimezone = \"Asia/Newtown\"\n");
    zones_of_macos(&sys);
    assert!(problems(&sys).is_empty(), "{:?}", problems(&sys));
    let notes = heimr::areas::system::zones::notes(&load(&sys).0);
    assert!(
        has(&notes, &["machine:Air", "Asia/Newtown", "this Mac knows"]),
        "{notes:?}"
    );
}

#[test]
fn a_time_zone_under_its_other_name_is_the_one_macos_takes() {
    let sys = mac("[system]\ntimezone = \"Asia/Calcutta\"\n");
    zones_of_macos(&sys);
    sys.set_output(ASK_ZONE, 0, "/var/db/timezone/zoneinfo/Asia/Kolkata\n");
    assert_eq!(note_of(&sys, "timezone").0, Status::InSync);
    let sys = mac("[system]\ntimezone = \"Asia/Kolkata\"\n");
    zones_of_macos(&sys);
    sys.set_output(ASK_ZONE, 0, "/var/db/timezone/zoneinfo/UTC\n");
    assert!(note_of(&sys, "timezone").1.contains("called Asia/Calcutta"));
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("system"), None, options).unwrap();
    assert!(text(&sys).contains("timezone = \"GMT\""), "{}", text(&sys));
}

#[test]
fn a_time_zone_macos_would_refuse_is_neither_stored_nor_put_back() {
    let sys = mac("[system]\ntimezone = \"Europe/Berlin\"\n");
    zones_of_macos(&sys);
    sys.set_output(ASK_ZONE, 0, "/var/db/timezone/zoneinfo/Etc/GMT+5\n");
    let before = text(&sys);
    {
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().all(true).yes(true);
        commands::capture_to(&ctx, &mut state, Some("system"), None, options).unwrap();
    }
    assert_eq!(text(&sys), before);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let old = plist::Value::String("Etc/GMT+5".into());
    let why = heimr::areas::system::undo_refusal(&ctx, "timezone", Some(&old));
    assert!(why.is_some_and(|w| w.contains("does not take \"Etc/GMT+5\"")));
    let old = plist::Value::String("Europe/Rome".into());
    assert!(heimr::areas::system::undo_refusal(&ctx, "timezone", Some(&old)).is_none());
}

#[test]
fn doctor_names_a_login_shell_that_is_gone() {
    let named = |sys: &FakeSystem| {
        let (ctx, _) = load(sys);
        let found = heimr::doctor::checks(&ctx).unwrap();
        found.iter().any(|f| f.text.contains("login shell"))
    };
    let sys = mac("[system]\nshell = \"/bin/bash\"\n");
    assert!(!named(&sys));
    sys.set_output(ASK_SHELL, 0, "UserShell: /opt/homebrew/bin/fish\n");
    assert!(named(&sys));
    let sys = mac("");
    sys.set_output(ASK_SHELL, 0, "UserShell: /opt/homebrew/bin/fish\n");
    assert!(!named(&sys), "nobody asked heimr to look after it");
}

#[test]
fn a_new_host_name_points_at_the_address_other_macs_use() {
    if child() {
        let sys = mac("[machine.Mini.system]\nlocal_hostname = \"mac-mini\"\n");
        let with_ssh = text(&sys).replacen(
            "[machine.Mini]\n",
            "[machine.Mini]\nssh = \"me@minis-mac.local\"\n",
            1,
        );
        sys.add_file(Path::new("/repo/heimr.toml"), with_ssh.as_bytes());
        let host = "/usr/sbin/scutil --set LocalHostName mac-mini";
        works(&sys, host, ASK_HOST, "mac-mini\n");
        assert_eq!(apply(&sys), 0);
        return;
    }
    let said = printed!("a_new_host_name_points_at_the_address_other_macs_use");
    assert!(
        said.contains("change ssh in heimr.toml to mac-mini.local"),
        "{said}"
    );
}

#[test]
fn taking_a_host_name_back_points_at_the_address_too() {
    if child() {
        let sys = mac("[machine.Mini.system]\nlocal_hostname = \"mac-mini\"\n");
        let to = |name: &str| format!("/usr/sbin/scutil --set LocalHostName {name}");
        works(&sys, &to("mac-mini"), ASK_HOST, "mac-mini\n");
        assert_eq!(apply(&sys), 0);
        let with_ssh = text(&sys).replacen(
            "[machine.Mini]\n",
            "[machine.Mini]\nssh = \"me@mac-mini.local\"\n",
            1,
        );
        sys.add_file(Path::new("/repo/heimr.toml"), with_ssh.as_bytes());
        works(&sys, &to("Minis-Mac"), ASK_HOST, "Minis-Mac\n");
        assert_eq!(undo(&sys, true), 0);
        return;
    }
    let said = printed!("taking_a_host_name_back_points_at_the_address_too");
    assert!(
        said.contains("change ssh in heimr.toml to Minis-Mac.local"),
        "{said}"
    );
}

#[test]
fn a_shell_is_not_listed_for_an_account_nobody_can_name() {
    if child() {
        let sys = with_fish();
        sys.set_output_after(ASK_SHELL, "id -un", 1, "");
        apply_with(&sys, true, NewShell::Add);
        assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
        return;
    }
    let said = printed!("a_shell_is_not_listed_for_an_account_nobody_can_name");
    assert!(
        said.contains("the name of this account (id -un) could not be read"),
        "{said}"
    );
}

#[test]
fn every_key_has_a_word_for_what_it_takes() {
    for key in KEYS {
        assert!(!values::takes(key).is_empty());
    }
}

#[test]
fn a_clash_is_found_without_any_section_for_a_mac() {
    let sys = setup_as(
        "Mini",
        "[headless]\ndisplay_sleep = 0\n\n[system]\nbattery_display_sleep = 5\n",
    );
    let found = problems(&sys);
    assert!(
        has(&found, &["headless display_sleep", "battery_display_sleep"]),
        "{found:?}"
    );
}

#[test]
fn the_name_of_one_setting_means_only_that_one() {
    let sys = mac("[system]\nfirewall = true\nfirewall_stealth = true\n");
    let on = format!("{FIREWALL} --setglobalstate on");
    works(&sys, &on, ASK_FIREWALL, FILTERS);
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let options = ApplyOptions::default().yes(true);
    let filter = Some("firewall");
    commands::apply(&ctx, &mut state, Some("system"), filter, options).unwrap();
    assert_eq!(as_root(&sys), [root(&on)]);
}

#[test]
fn one_command_that_cannot_start_leaves_the_others_their_result() {
    let sys = mac("[system]\nbattery_sleep = 10\nfirewall = true\n");
    let sleep = "/usr/bin/pmset -b sleep 10";
    works(
        &sys,
        sleep,
        ASK_POWER,
        &LAPTOP.replacen("  1\n", "  10\n", 1),
    );
    sys.fail_once(&root(&format!("{FIREWALL} --setglobalstate on")));
    assert_eq!(apply(&sys), 1);
    assert_eq!(note_of(&sys, "battery_sleep").0, Status::InSync);
    let (_, state) = load(&sys);
    assert!(state.get("system/battery_sleep").is_some());
}

#[test]
fn the_first_setting_names_the_heimr_it_needs() {
    if child() {
        let sys = setup_as("Mini", "[machine.Mini]\n");
        let setting = heimr::edit::Setting::new("system", "firewall", "true");
        let (ctx, mut state) = load(&sys);
        heimr::edit::set(&ctx, &mut state, setting, None).unwrap();
        return;
    }
    let said = printed!("the_first_setting_names_the_heimr_it_needs");
    assert!(
        said.contains("a heimr older than 0.4.0 does not support [system]"),
        "{said}"
    );
}

fn undone_by_nobody(case: &str) -> FakeSystem {
    let sys = mac("[system]\nfirewall = true\n");
    let on = format!("{FIREWALL} --setglobalstate on");
    works(&sys, &on, ASK_FIREWALL, FILTERS);
    assert_eq!(apply(&sys), 0);
    if case == "managed" {
        let mut managed = plist::Dictionary::new();
        managed.insert("EnableFirewall".into(), plist::Value::Boolean(true));
        let managed = heimr::plistutil::to_xml(&plist::Value::Dictionary(managed)).unwrap();
        let at = Path::new("/Library/Managed Preferences/com.apple.security.firewall.plist");
        sys.add_file(at, &managed);
    }
    sys
}

#[test]
fn undo_leaves_what_a_profile_manages_by_now() {
    if child() {
        let sys = undone_by_nobody("managed");
        assert_eq!(undo(&sys, true), 1);
        assert_eq!(as_root(&sys).len(), 1, "{:?}", sys.calls());
        return;
    }
    let said = printed!("undo_leaves_what_a_profile_manages_by_now");
    assert!(
        said.contains("left out: system firewall: a configuration profile"),
        "{said}"
    );
}

#[test]
fn undo_without_a_terminal_says_what_it_needs() {
    if child() {
        let sys = undone_by_nobody("no terminal");
        assert_eq!(undo(&sys, false), 1);
        return;
    }
    let said = printed!("undo_without_a_terminal_says_what_it_needs");
    assert!(
        said.contains("left out: system firewall: changing it back needs administrator rights"),
        "{said}"
    );
}

#[test]
fn undo_says_why_a_name_or_a_shell_stays() {
    if child() {
        undo_leaves_a_login_shell_that_is_gone();
        undo_never_takes_the_name_a_section_goes_by();
        return;
    }
    let said = printed!("undo_says_why_a_name_or_a_shell_stays");
    for words in [
        "left out: system shell: /opt/homebrew/bin/fish is not a program on this Mac",
        "left out: system computer_name: heimr finds [machine.\"Mac mini\"] by the computer name",
    ] {
        assert!(said.contains(words), "{words} in\n{said}");
    }
}

fn name_row(sys: &FakeSystem) -> (Status, String) {
    let (ctx, state) = load_as(sys, "Mac mini");
    let rows = commands::collect(&ctx, &state, Some("system"), None).unwrap();
    let note = rows[0].entry.note.clone().unwrap_or_default();
    (rows[0].status, note)
}

#[test]
fn status_says_why_a_mac_keeps_its_name() {
    let sys = named("MacBook", "");
    assert_eq!(name_row(&sys), (Status::New, String::new()));
    let sys = named("MacBook", "\n[machine.MacBook]\n");
    let (status, note) = name_row(&sys);
    assert_eq!(status, Status::Unreadable);
    assert!(
        note.contains("[machine.MacBook] is in heimr.toml too"),
        "{note}"
    );
}

#[test]
fn a_name_another_project_goes_by_stays_until_it_is_renamed_there() {
    let sys = named("MacBook", "");
    let list = "{\"projects\": {\"film crew\": \"/film\"}}";
    let at = heimr::projects::list_path(&heimr::system::System::home(&sys));
    sys.add_file(&at, list.as_bytes());
    let theirs = Path::new("/film/heimr.toml");
    sys.add_file(theirs, b"[machine.MacBook]\n");
    let (status, note) = name_row(&sys);
    assert_eq!(status, Status::Unreadable);
    let way = "`heimr --project 'film crew' machine rename MacBook 'Mac mini'`";
    assert!(note.contains(way), "{note}");
    assert_ne!(apply_name(&sys), 0);
    assert!(as_root(&sys).is_empty(), "{:?}", sys.calls());
    sys.add_file(theirs, b"[machine.\"Mac mini\"]\n");
    assert_eq!(apply_name(&sys), 0);
}

#[test]
fn a_profile_can_hold_the_time_zone_and_the_battery_times() {
    let config =
        "[system]\ntimezone = \"Europe/Berlin\"\nbattery_sleep = 10\nbattery_display_sleep = 5\n";
    let sys = mac(config);
    let mut battery = plist::Dictionary::new();
    battery.insert("System Sleep Timer".into(), plist::Value::Integer(1.into()));
    let mut held = plist::Dictionary::new();
    let zone = plist::Value::String("Europe/Rome".into());
    held.insert("timeZone".into(), zone);
    held.insert(
        "com.apple.EnergySaver.portable.BatteryPower".into(),
        plist::Value::Dictionary(battery),
    );
    let held = heimr::plistutil::to_xml(&plist::Value::Dictionary(held)).unwrap();
    let at = Path::new("/Library/Managed Preferences/com.apple.MCX.plist");
    sys.add_file(at, &held);
    for key in ["timezone", "battery_sleep"] {
        let (status, note) = note_of(&sys, key);
        assert_eq!(status, Status::Unreadable, "{key}");
        assert!(note.contains("com.apple.MCX"), "{note}");
    }
    assert_eq!(note_of(&sys, "battery_display_sleep").0, Status::New);
}

#[test]
fn a_name_the_default_repository_goes_by_stays_until_it_is_renamed_there() {
    let sys = named("MacBook", "");
    let usual = heimr::system::System::home(&sys).join(".config/heimr/repo");
    sys.add_file(&usual.join("heimr.toml"), b"[machine.MacBook]\n");
    let (status, note) = name_row(&sys);
    assert_eq!(status, Status::Unreadable);
    let command = format!("`heimr --repo {} machine rename", usual.display());
    assert!(note.contains(&command), "{note}");
    assert!(note.contains("~/.config/heimr/repo knows"), "{note}");
}

#[test]
fn a_value_headless_writes_too_is_not_set_beside_it() {
    let config = "[machine.Mini.headless]\nsleep = 0\n";
    let sys = setup_as("Mini", config);
    let (ctx, mut state) = load(&sys);
    let setting = heimr::edit::Setting::new("system", "battery_sleep", "10");
    let here = heimr::edit::set(&ctx, &mut state, setting, Some("here"));
    let here = format!("{:#}", here.unwrap_err());
    assert!(here.contains("nothing was changed"), "{here}");
    assert_eq!(text(&sys), config);
    let setting = heimr::edit::Setting::new("system", "battery_sleep", "10");
    heimr::edit::set(&ctx, &mut state, setting, Some("shared")).unwrap();
    assert!(problems(&sys).is_empty(), "{:?}", problems(&sys));
    assert!(rows(&sys)
        .iter()
        .all(|(key, _, _)| !key.contains("battery")));
}
