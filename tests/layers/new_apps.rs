use crate::support::{child, copy_base, dict, load, printed, s, setup_as, text, xml};
use heimr::commands;
use heimr::edit::{self, Setting};
use heimr::fake::FakeSystem;
use heimr::ui::{NotFound, WrongUse};
use std::path::PathBuf;

const ID: &str = "eu.exelban.Stats";

fn put_app(sys: &FakeSystem, path: &str, id: Option<&str>, process: &str) {
    let mut info = vec![("CFBundleExecutable", s(process))];
    info.extend(id.map(|id| ("CFBundleIdentifier", s(id))));
    let plist = PathBuf::from(path).join("Contents/Info.plist");
    sys.add_file(&plist, &xml(&dict(&info)));
}

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    for domain in [ID, "dev.two", "dev.t"] {
        sys.set_plist(&format!("defaults export {domain} -"), &dict(&[]));
    }
    sys
}

fn set(sys: &FakeSystem, setting: Setting, to: Option<&str>) -> anyhow::Result<()> {
    let (ctx, mut state) = load(sys);
    edit::set(&ctx, &mut state, setting, to).map(|code| assert_eq!(code, 0))
}

fn stats() -> Setting<'static> {
    Setting::new("Stats", "CPU_state", "true").app(Some("Stats"))
}

#[test]
fn a_new_app_gets_its_section_from_the_installed_one() {
    let config = "# mine\n[machine.TestMac] # here\n";
    let sys = mac(config);
    put_app(&sys, "/Applications/Stats.app", Some(ID), "Stats");
    set(&sys, stats(), None).unwrap();
    assert_eq!(
        text(&sys),
        "# mine\n[machine.TestMac] # here\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nCPU_state = true\n"
    );
    let (ctx, _) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
    let again = Setting::new("-", "GPU_state", "true").app(Some("Stats"));
    set(&sys, again, None).unwrap();
    assert_eq!(text(&sys).matches("domain =").count(), 1);
}

#[test]
fn the_app_is_found_in_every_folder_and_spelling() {
    for folder in [
        "/Applications",
        "/Applications/Tools",
        "/Users/test/Applications",
        "/System/Applications",
        "/System/Applications/Utilities",
    ] {
        let sys = mac("[machine.TestMac]\n");
        put_app(
            &sys,
            &format!("{folder}/My Stats.app"),
            Some(ID),
            "stats-bin",
        );
        let typed = Setting::new("my stats", "k", "1").app(Some("my stats"));
        set(&sys, typed, Some("here")).unwrap();
        let app = load(&sys).0.desired.apps["My Stats"].clone();
        assert_eq!(
            (app.domain.as_str(), app.process.as_str()),
            (ID, "stats-bin"),
            "{folder}"
        );
        assert!(
            text(&sys).contains("[machine.TestMac.apps.\"My Stats\"]\n"),
            "{}",
            text(&sys)
        );
    }
}

#[test]
fn a_domain_given_by_hand_wins_over_the_installed_app() {
    let sys = mac("[machine.TestMac]\n");
    put_app(&sys, "/Applications/Stats.app", Some(ID), "StatsApp");
    set(&sys, stats().app_domain(Some("dev.two")), None).unwrap();
    let app = load(&sys).0.desired.apps["Stats"].clone();
    assert_eq!(
        (app.domain.as_str(), app.process.as_str()),
        ("dev.two", "StatsApp")
    );
    set(&sys, stats().app_domain(Some("dev.two")), None).unwrap();
    let why = set(&sys, stats().app_domain(Some(ID)), None).unwrap_err();
    assert!(
        why.to_string().contains("names the domain dev.two"),
        "{why}"
    );
    let sys = mac("[machine.TestMac]\n");
    set(&sys, stats().app_domain(Some(ID)), None).unwrap();
    assert_eq!(load(&sys).0.desired.apps["Stats"].domain, ID);
}

#[test]
fn several_apps_of_one_name_are_asked_about_or_refused() {
    let both = |second: &str| {
        let sys = mac("[machine.TestMac]\n");
        put_app(&sys, "/Applications/Stats.app", Some(ID), "Stats");
        put_app(
            &sys,
            "/Users/test/Applications/Stats.app",
            Some(second),
            "Stats",
        );
        sys
    };
    let sys = both("dev.two");
    let why = set(&sys, stats(), None).unwrap_err();
    assert!(why.downcast_ref::<WrongUse>().is_some(), "{why}");
    for needle in [
        "--domain eu.exelban.Stats for /Applications/Stats.app",
        "--domain dev.two for ~/Applications/Stats.app",
    ] {
        assert!(why.to_string().contains(needle), "{why}");
    }
    assert_eq!(text(&sys), "[machine.TestMac]\n");
    sys.set_answers(&["~/Applications"]);
    set(&sys, stats(), None).unwrap();
    assert_eq!(load(&sys).0.desired.apps["Stats"].domain, "dev.two");
    let sys = both(ID);
    set(&sys, stats(), None).unwrap();
    assert_eq!(load(&sys).0.desired.apps["Stats"].domain, ID);
}

#[test]
fn an_app_that_is_missing_or_does_not_say_its_name_is_refused() {
    let config = "[machine.TestMac]\n";
    let sys = mac(config);
    let why = set(&sys, stats(), None).unwrap_err();
    assert!(why.downcast_ref::<NotFound>().is_some(), "{why}");
    assert!(why.to_string().contains("--domain"), "{why}");
    put_app(&sys, "/Applications/Stats.app", None, "Stats");
    let why = set(&sys, stats(), None).unwrap_err();
    assert!(
        why.to_string().contains("cannot read the identifier"),
        "{why}"
    );
    put_app(&sys, "/Applications/Stats.app", Some("../evil"), "Stats");
    let why = set(&sys, stats(), None).unwrap_err();
    assert!(why.to_string().contains("not a preference domain"), "{why}");
    let why = set(&sys, stats().app_domain(Some("-x")), None).unwrap_err();
    assert!(why.to_string().contains("not a preference domain"), "{why}");
    for name in ["", "a/b", "a\nb"] {
        let why = set(&sys, stats().app(Some(name)), None).unwrap_err();
        assert!(why.to_string().contains("not the name of an app"), "{why}");
    }
    let why = set(
        &sys,
        Setting::new("dev.t", "k", "1").app_domain(Some(ID)),
        None,
    )
    .unwrap_err();
    assert!(why.to_string().contains("--domain specifies"), "{why}");
    let why = set(
        &sys,
        Setting::new("dev.t", "k", "1")
            .app(Some("Stats"))
            .app_domain(Some(ID)),
        None,
    )
    .unwrap_err();
    assert!(why.to_string().contains("is neither"), "{why}");
    assert_eq!(text(&sys), config);
}

#[test]
fn a_second_section_for_the_same_app_is_refused() {
    let config = "[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[machine.TestMac]\n";
    let sys = mac(config);
    let why = set(&sys, stats().app(Some("stats")), None).unwrap_err();
    assert!(why.to_string().contains("pass --app Stats"), "{why}");
    put_app(&sys, "/Applications/Stats.app", Some(ID), "Stats");
    put_app(&sys, "/Applications/Stats Beta.app", Some(ID), "Stats");
    for name in ["stats", "Stats Beta"] {
        let why = set(&sys, stats().app(Some(name)), None).unwrap_err();
        assert!(
            why.to_string().contains("pass --app Stats"),
            "{name}: {why}"
        );
        assert_eq!(text(&sys), config);
    }
}

#[test]
fn a_section_of_another_mac_is_completed_for_this_one() {
    let sys = mac("[machine.Mini.apps.Stats]\ndomain = \"eu.exelban.Stats\"\nprocess = \"StatsX\"\n\n[machine.TestMac]\n");
    set(&sys, stats(), None).unwrap();
    let app = load(&sys).0.desired.apps["Stats"].clone();
    assert_eq!((app.domain.as_str(), app.process.as_str()), (ID, "StatsX"));
    let sys = mac("[machine.TestMac]\n");
    copy_base(&sys, "[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n");
    set(&sys, stats(), None).unwrap();
    assert!(!text(&sys).contains("domain"), "{}", text(&sys));
}

#[test]
fn a_reset_ends_when_a_new_app_sets_the_key() {
    let sys =
        mac("[machine.TestMac]\n\n[defaults_reset]\n\"eu.exelban.Stats\" = [\"CPU_state\"]\n");
    put_app(&sys, "/Applications/Stats.app", Some(ID), "Stats");
    set(&sys, stats(), None).unwrap();
    assert!(!text(&sys).contains("defaults_reset"), "{}", text(&sys));
}

#[test]
fn created_child() {
    if child() {
        let sys = mac("[machine.TestMac]\n");
        put_app(&sys, "/Applications/Stats.app", Some(ID), "StatsApp");
        set(&sys, stats(), Some("here")).unwrap();
    }
}

#[test]
fn what_was_created_is_said() {
    let out = printed!("created_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let said = "machine:TestMac now has [apps.Stats] with domain = \"eu.exelban.Stats\" and process = \"StatsApp\", read from /Applications/Stats.app";
    assert!(flat.contains(said), "{out}");
}
