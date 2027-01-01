use crate::support::{capture_notes, copy_base, dict, load, s, setup_as, text};
use heimr::commands::{self, CaptureOptions};
use heimr::edit::{self, Setting, Unsetting};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::profiles;
use heimr::ui::WrongUse;

const KEY: &str = "AppleShowScrollBars";
const BARS: &str = "[appearance]\nscrollbars = \"Always\"\n";
const RESET: &str = "[defaults_reset]\nNSGlobalDomain = [\"AppleShowScrollBars\"]\n";
const TWO: &str = "[machine.TestMac]\n\n[machine.Other]\n";

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    let export = "defaults export NSGlobalDomain -";
    sys.set_plist(export, &dict(&[(KEY, s("Always"))]));
    sys
}

fn reset(sys: &FakeSystem, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    edit::reset(&ctx, &mut state, "NSGlobalDomain", KEY, to)
}

fn set(sys: &FakeSystem, value: &str, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let setting = Setting::new("appearance", "scrollbars", value);
    edit::set(&ctx, &mut state, setting, to)
}

fn notes(sys: &FakeSystem) -> Vec<String> {
    let mut all = commands::config_notes(&load(sys).0);
    all.retain(|n| n.contains("and writes it again in turn"));
    all
}

fn refused(sys: &FakeSystem, done: anyhow::Result<i32>, before: &str) -> String {
    let err = done.expect_err("refused");
    assert!(err.is::<WrongUse>(), "{err:#}");
    assert_eq!(text(sys), before);
    err.to_string()
}

#[test]
fn a_reset_takes_the_look_out_of_its_layer() {
    for (to, section) in [
        (None, ""),
        (Some("shared"), ""),
        (None, "machine.TestMac."),
        (Some("here"), "machine.TestMac."),
    ] {
        let look = BARS.replace("[", &format!("[{section}"));
        let sys = mac(&format!("{TWO}\n{look}accent = \"red\"\n"));
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, None, None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
        assert!(load(&sys).1.get("appearance/scrollbars").is_some());
        reset(&sys, to).unwrap();
        let now = text(&sys);
        assert!(!now.contains("scrollbars"), "{now}");
        assert!(now.contains("accent = \"red\""), "{now}");
        assert!(now.contains(&format!("[{section}defaults_reset]")), "{now}");
        let (ctx, state) = load(&sys);
        assert_eq!(state.get("appearance/scrollbars"), None);
        let rows = commands::collect(&ctx, &state, None, None).unwrap();
        let id = format!("defaults/NSGlobalDomain/{KEY}");
        let row = rows.iter().find(|r| r.entry.key() == id).unwrap();
        assert_eq!(row.status, Status::Apply);
        assert_eq!(notes(&sys), Vec::<String>::new());
    }
}

#[test]
fn a_reset_another_layer_would_undo_names_a_way_that_works() {
    for (at, to, label) in [
        ("[", "here", "machine:TestMac"),
        ("[machine.Other.", "shared", "shared"),
    ] {
        let sys = mac(&format!("{TWO}\n{}", BARS.replace('[', at)));
        let before = text(&sys);
        let said = refused(&sys, reset(&sys, Some(to)), &before);
        let way = format!("`heimr set appearance scrollbars default --to {label}`");
        assert!(said.contains(&way), "{said}");
        set(&sys, "default", Some(to)).unwrap();
        assert!(text(&sys).contains("scrollbars = \"default\""));
        assert!(text(&sys).contains("scrollbars = \"Always\""));
        reset(&sys, Some("here")).unwrap();
        assert!(text(&sys).contains("scrollbars = \"default\""));
    }
}

#[test]
fn a_reset_of_dark_mode_names_false() {
    let sys = mac(&format!("{TWO}\n[appearance]\ndark = true\n"));
    let (ctx, mut state) = load(&sys);
    let key = "AppleInterfaceStyle";
    let said = edit::reset(&ctx, &mut state, "NSGlobalDomain", key, Some("here"))
        .unwrap_err()
        .to_string();
    let way = "`heimr set appearance dark false --to machine:TestMac`";
    assert!(said.contains(way), "{said}");
}

#[test]
fn a_reset_per_computer_leaves_the_look_alone() {
    let sys = mac(&format!("{TWO}\n{BARS}"));
    let (ctx, mut state) = load(&sys);
    let what = Unsetting {
        domain: "NSGlobalDomain",
        key: KEY,
        host: true,
        app: None,
    };
    edit::reset_key(&ctx, &mut state, &what, Some("shared")).unwrap();
    assert!(text(&sys).contains(BARS), "{}", text(&sys));
    assert_eq!(notes(&sys), Vec::<String>::new());
}

#[test]
fn setting_the_look_ends_the_reset_of_its_key() {
    let more = RESET.replace("\"]", "\", \"other\"]");
    let sys = mac(&format!("{TWO}\n{more}"));
    let before = text(&sys);
    let said = refused(&sys, set(&sys, "Always", Some("here")), &before);
    let way = format!("`heimr unset NSGlobalDomain {KEY} --to shared`");
    assert!(said.contains(&way), "{said}");
    set(&sys, "default", None).unwrap();
    assert!(text(&sys).contains(KEY), "{}", text(&sys));
    set(&sys, "Always", None).unwrap();
    let now = text(&sys);
    assert!(now.contains("NSGlobalDomain = [\"other\"]"), "{now}");
    assert!(now.contains("scrollbars = \"Always\""), "{now}");
}

#[test]
fn a_mac_that_does_not_take_the_reset_can_set_the_look() {
    let own = "[machine.TestMac.defaults_reset]\nNSGlobalDomain = [\"-AppleShowScrollBars\"]\n";
    let sys = mac(&format!("[machine.Other]\n\n{RESET}\n{own}"));
    set(&sys, "Always", Some("here")).unwrap();
    assert!(text(&sys).contains(own), "{}", text(&sys));
    assert_eq!(notes(&sys), Vec::<String>::new());
}

#[test]
fn check_names_the_reset_the_look_undoes() {
    let sys = mac(&format!("{TWO}\n{BARS}\n{RESET}"));
    let line = format!("shared: defaults_reset NSGlobalDomain {KEY} is the key behind [appearance] scrollbars; keep it in one of the two places, or heimr apply deletes the key and writes it again in turn");
    assert_eq!(notes(&sys), [line]);
    let single = mac(&format!("{BARS}\n{RESET}"));
    assert_eq!(notes(&single).len(), 1);
    let factory = BARS.replace("Always", "default");
    assert!(notes(&mac(&format!("{TWO}\n{factory}\n{RESET}"))).is_empty());
    let other = RESET.replacen('[', "[machine.Other.", 1);
    let here = BARS.replace('[', "[machine.TestMac.");
    assert!(notes(&mac(&format!("{TWO}\n{here}\n{other}"))).is_empty());
    let both = format!("{TWO}\n{here}\n{RESET}\n{other}");
    let found = notes(&mac(&both));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("shared: "), "{found:?}");
}

#[test]
fn the_look_of_a_base_gives_way_to_a_reset_of_the_project() {
    let sys = mac(TWO);
    copy_base(&sys, BARS);
    assert!(!load(&sys).0.desired.appearance.is_empty());
    reset(&sys, None).unwrap();
    assert!(text(&sys).contains("[defaults_reset]"), "{}", text(&sys));
    assert_eq!(notes(&sys), Vec::<String>::new());
}

fn capture(sys: &FakeSystem, area: &str, entry: &str, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().yes(true).to(to);
    commands::capture_to(&ctx, &mut state, Some(area), Some(entry), options)
}

#[test]
fn a_captured_look_ends_the_reset_of_its_key() {
    let more = RESET.replace("\"]", "\", \"other\"]");
    let sys = mac(&format!("{TWO}\n{more}"));
    capture(&sys, "appearance", "scrollbars", None).unwrap();
    let now = text(&sys);
    assert!(now.contains("NSGlobalDomain = [\"other\"]"), "{now}");
    assert!(now.contains(BARS), "{now}");
    assert_eq!(notes(&sys), Vec::<String>::new());
    let row = Some("scrollbars");
    let sys = mac(&format!("{TWO}\n{BARS}\n{RESET}"));
    let said = capture_notes(&sys, "TestMac", "appearance", row, None);
    assert!(
        said.contains("the reset in shared has been removed"),
        "{said}"
    );
}

#[test]
fn a_captured_factory_look_keeps_the_reset() {
    let sys = mac(&format!("{TWO}\n{RESET}"));
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    capture(&sys, "appearance", "scrollbars", None).unwrap();
    let now = text(&sys);
    assert!(now.contains("scrollbars = \"default\""), "{now}");
    assert!(now.contains(RESET), "{now}");
}

#[test]
fn a_captured_look_that_another_layer_resets_changes_nothing() {
    for (at, to, label) in [
        ("[", "here", "shared"),
        ("[machine.Other.", "shared", "machine:Other"),
    ] {
        let sys = mac(&format!(
            "{TWO}\n{}",
            RESET.replace('[', at).replace("= [machine.Other.", "= [")
        ));
        let before = text(&sys);
        let done = capture(&sys, "appearance", "scrollbars", Some(to));
        let said = refused(&sys, done, &before);
        let way = format!("`heimr unset NSGlobalDomain {KEY} --to {label}`");
        assert!(said.contains(&way), "{said}");
        assert!(said.ends_with("nothing was changed"), "{said}");
    }
}

#[test]
fn a_captured_reset_does_not_undo_the_look() {
    let value = format!("[defaults.NSGlobalDomain]\n{KEY} = \"Always\"\n");
    let own = value.replace('[', "[machine.TestMac.");
    let sys = mac(&format!("{TWO}\n{BARS}\n{value}\n{own}"));
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    let before = text(&sys);
    let entry = format!("NSGlobalDomain {KEY}");
    let done = capture(&sys, "defaults", &entry, Some("here"));
    let said = refused(&sys, done, &before);
    assert!(said.contains("[appearance] scrollbars in shared"), "{said}");
}

#[test]
fn a_captured_app_value_ends_the_reset_in_its_layer() {
    let app = "[machine.TestMac.apps.Foo]\ndomain = \"dev.foo\"\n\n[machine.TestMac.apps.Foo.values]\nk = \"a\"\n";
    let reset = "[profile.work.defaults_reset]\n\"dev.foo\" = [\"k\"]\n";
    let config =
        format!("[machine.TestMac]\n\n[machine.Other]\nprofiles = [\"work\"]\n\n{app}\n{reset}");
    let sys = setup_as("TestMac", &config);
    sys.set_plist("defaults export dev.foo -", &dict(&[("k", s("b"))]));
    let said = refused(
        &sys,
        capture(&sys, "apps", "Foo k", Some("shared")),
        &config,
    );
    assert!(said.contains("machine Other: dev.foo k is reset"), "{said}");
    let shared = config.replace("[profile.work.defaults", "[defaults");
    let shared = shared.replace("profiles = [\"work\"]", "");
    let sys = setup_as("TestMac", &shared);
    sys.set_plist("defaults export dev.foo -", &dict(&[("k", s("b"))]));
    capture(&sys, "apps", "Foo k", Some("shared")).unwrap();
    assert!(!text(&sys).contains("defaults_reset"), "{}", text(&sys));
}

#[test]
fn a_pair_that_was_there_before_stops_no_other_change() {
    let sys = mac(&format!("{TWO}\n{BARS}\n{RESET}"));
    let (ctx, mut state) = load(&sys);
    edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "1"), None).unwrap();
    let mut doc = load(&sys).0.load_doc().unwrap();
    doc["machine"]["Third"] = toml_edit::table();
    load(&sys).0.save_doc(&doc).unwrap();
    assert!(text(&sys).contains("[machine.Third]"));
    let own = BARS.replace('[', "[machine.TestMac.");
    let sys = mac(&format!("{TWO}\n{BARS}\n{RESET}\n{own}"));
    let (ctx, mut state) = load(&sys);
    let what = Unsetting {
        domain: "appearance",
        key: "scrollbars",
        host: false,
        app: None,
    };
    edit::unset_in(&ctx, &mut state, what, Some("here")).unwrap();
    assert!(!text(&sys).contains(&own), "{}", text(&sys));
}

#[test]
fn no_way_of_writing_brings_the_look_and_its_reset_together() {
    let own = "[machine.TestMac.defaults_reset]\nNSGlobalDomain = [\"-AppleShowScrollBars\"]\n";
    let here = BARS.replace('[', "[machine.TestMac.");
    let sys = mac(&format!("[machine.Other]\n\n{RESET}\n{own}\n{here}"));
    assert_eq!(notes(&sys), Vec::<String>::new());
    let before = text(&sys);
    let (ctx, mut state) = load(&sys);
    let what = Unsetting {
        domain: "NSGlobalDomain",
        key: KEY,
        host: false,
        app: None,
    };
    let done = edit::unset_in(&ctx, &mut state, what, Some("here"));
    refused(&sys, done, &before);

    let off = "[manage]\nappearance = false\n";
    let sys = mac(&format!("{off}\n{TWO}\n{BARS}\n{RESET}"));
    let before = text(&sys);
    let (ctx, mut state) = load(&sys);
    let on = Setting::new("manage", "appearance", "true");
    refused(&sys, edit::set(&ctx, &mut state, on, None), &before);

    let work = RESET
        .replace('[', "[profile.work.")
        .replace("= [profile.work.", "= [");
    let sys = mac(&format!("{TWO}\n{BARS}\n{work}"));
    let before = text(&sys);
    let machines = ["Other".to_string()];
    let given = profiles::Assign {
        profile: "work",
        machines: &machines,
    };
    refused(&sys, profiles::assign(&load(&sys).0, &given), &before);
}
