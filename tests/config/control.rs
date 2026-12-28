use crate::support::{child, load, load_as, printed, setup_as, text};
use heimr::commands::{self, StatusOptions};
use heimr::config::Config;
use heimr::edit;
use heimr::fleet;
use heimr::select::resolve;

const OFFICE: &str = "[packages]\nformulae = [\"jq\"]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 48\n\n[profile.desk]\n\n[machine.Boss]\ncontrol = true\nprofiles = [\"desk\"]\n\n[machine.Air]\nprofiles = [\"desk\"]\nssh = \"me@air\"\n\n[machine.Mini]\nprofiles = [\"desk\"]\nssh = \"me@mini\"\n";

fn names(targets: Vec<(String, Option<String>)>) -> Vec<String> {
    targets.into_iter().map(|(m, _)| m).collect()
}

#[test]
fn a_controlling_mac_has_every_area_switched_off() {
    let sys = setup_as("Boss", OFFICE);
    let (ctx, _) = load(&sys);
    for area in heimr::areas::AreaKind::ALL {
        assert!(!ctx.is_managed(area), "{area} is still managed on Boss");
    }
    let (air, _) = load_as(&sys, "Air");
    for area in heimr::areas::AreaKind::ALL {
        assert!(air.is_managed(area), "{area} is off on Air");
    }
}

#[test]
fn an_area_switched_on_by_hand_stays_off_on_a_controlling_mac() {
    let sys = setup_as(
        "Boss",
        "[machine.Boss]\ncontrol = true\nmanage = { dock = true }\n",
    );
    let (ctx, _) = load(&sys);
    assert!(!ctx.is_managed(heimr::areas::AreaKind::Dock));
}

#[test]
fn status_on_a_controlling_mac_reads_nothing_and_says_why() {
    let sys = setup_as("Boss", OFFICE);
    let (ctx, mut state) = load(&sys);
    let options = StatusOptions {
        show_all: true,
        json: false,
    };
    assert_eq!(
        commands::status(&ctx, &mut state, None, None, options).unwrap(),
        0
    );
    assert!(commands::collect(&ctx, &state, None, None)
        .unwrap()
        .is_empty());
}

#[test]
fn doctor_on_a_controlling_mac_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Boss", OFFICE);
    sys.set_output("brew --version", 127, "");
    let tools = "/Library/Developer/CommandLineTools\n";
    sys.set_output("xcode-select -p", 0, tools);
    let (ctx, mut state) = load(&sys);
    let _ = heimr::doctor::doctor(&ctx, heimr::doctor::Checks::All);
    let _ = heimr::doctor::doctor(&ctx, heimr::doctor::Checks::Interfaces);
    println!("====");
    let names = ["jq".to_string()];
    let options = commands::UpgradeOptions::default().yes(true);
    let done = commands::upgrade_report(&ctx, &mut state, &names, &[], options).unwrap();
    println!("exit {}", done.code);
}

#[test]
fn doctor_and_upgrade_name_control_as_the_reason() {
    let out = printed!("doctor_on_a_controlling_mac_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(!flat.contains("[manage]"), "{out}");
    assert!(!flat.contains("ready for heimr apply"), "{out}");
    assert_eq!(flat.matches("control = true").count(), 4, "{out}");
}

#[test]
fn edits_on_a_controlling_mac_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Boss", OFFICE);
    let (ctx, mut state) = load(&sys);
    let options = heimr::search::AddOptions {
        kind: Some("formula"),
        ..Default::default()
    };
    heimr::search::add(&ctx, &mut state, "tree", options, "shared").unwrap();
    sys.set_plist(
        "defaults export com.apple.finder -",
        &crate::support::dict(&[]),
    );
    let setting = edit::Setting::new("com.apple.finder", "ShowPathbar", "true");
    edit::set(&ctx, &mut state, setting, Some("shared")).unwrap();
}

#[test]
fn edits_on_a_controlling_mac_name_control_as_the_reason() {
    let out = printed!("edits_on_a_controlling_mac_scenario");
    let why = "Boss only controls the other Macs of this repository";
    assert_eq!(out.matches(why).count(), 2, "{out}");
    assert!(!out.contains("[manage]"), "{out}");
}

#[test]
fn the_controlling_mac_is_known_by_its_name_even_when_another_machine_is_named() {
    let sys = setup_as("Boss", OFFICE);
    let (ctx, _) = load_as(&sys, "Air");
    assert!(!ctx.only_controls());
    assert_eq!(ctx.controller().as_deref(), Some("Boss"));
    let sys = setup_as("Air", OFFICE);
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.controller(), None);
}

#[test]
fn fleet_never_picks_a_controlling_mac() {
    let sys = setup_as("Boss", OFFICE);
    let (ctx, _) = load(&sys);
    assert_eq!(names(fleet::targets(&ctx, None)), ["Air", "Mini"]);
    assert_eq!(fleet::refuse_unknown(&ctx, None), None);
    assert_eq!(fleet::refuse_unknown(&ctx, Some("Air")), None);
    assert_eq!(fleet::refuse_unknown(&ctx, Some("Air,Boss")), Some(2));
    assert_eq!(ctx.other_machines(), ["Air", "Mini"]);
    let (air, _) = load_as(&sys, "Air");
    assert_eq!(air.other_machines(), ["Mini"]);
    assert_eq!(names(fleet::targets(&air, None)), ["Air", "Mini"]);
}

#[test]
fn patterns_and_profiles_leave_a_controlling_mac_out() {
    let cfg = Config::parse(OFFICE).unwrap();
    for machines in ["*", "@desk"] {
        let found = resolve(&cfg, Some(machines), None).unwrap().unwrap();
        assert_eq!(found, ["Air", "Mini"], "{machines}");
    }
    assert_eq!(
        resolve(&cfg, None, Some("Boss")).unwrap().unwrap(),
        ["Air", "Mini"]
    );
}

#[test]
fn a_repository_with_only_a_controlling_mac_has_nobody_to_ask() {
    let sys = setup_as("Boss", "[machine.Boss]\ncontrol = true\n");
    let (ctx, mut state) = load(&sys);
    assert!(fleet::targets(&ctx, None).is_empty());
    assert_eq!(fleet::refuse_unknown(&ctx, None), Some(0));
    assert_eq!(fleet::status_pull(&ctx, &mut state, None).unwrap(), 0);
}

#[test]
fn edits_from_a_controlling_mac_reach_the_others_and_never_its_own_section() {
    let sys = setup_as("Boss", OFFICE);
    let (ctx, mut state) = load(&sys);
    let e = ctx.layer_from("here").unwrap_err();
    assert!(e.is::<heimr::ui::WrongUse>(), "{e:#}");
    edit::reset(
        &ctx,
        &mut state,
        "com.apple.finder",
        "ShowPathbar",
        Some("shared"),
    )
    .unwrap();
    let written = text(&sys);
    assert!(written.contains("ShowPathbar"), "{written}");
    let (air, _) = load_as(&sys, "Air");
    assert!(air.desired.defaults_reset["com.apple.finder"].contains(&"ShowPathbar".to_string()));
}

#[test]
fn control_is_a_known_key_of_a_machine_and_of_nothing_else() {
    let unknown = |config: &str| {
        commands::unknown_config_keys(&config.parse::<toml_edit::DocumentMut>().unwrap())
    };
    assert!(unknown("[machine.Boss]\ncontrol = true\n").is_empty());
    for (config, at) in [
        ("[profile.desk]\ncontrol = true\n", "profile.desk.control: "),
        ("control = true\n", "control: "),
    ] {
        let found = unknown(config);
        assert!(found.len() == 1 && found[0].starts_with(at), "{found:?}");
    }
    assert!(Config::parse("[machine.Boss]\ncontrol = \"yes\"\n").is_err());
}
