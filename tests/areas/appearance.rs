use crate::support::{dict, load, row_status, s, setup_as, text};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::model::Status;
use plist::Value;
use std::path::Path;

#[test]
fn an_appearance_key_unset_on_the_mac_is_stored_as_default() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[appearance]\nscrollbars = \"Always\"\n",
    );
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("appearance"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.appearance]\nscrollbars = \"default\""),
        "first contact remains on this Mac: {t}"
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("appearance"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync);
    assert!(
        heimr::config::Config::parse(&t)
            .unwrap()
            .desired_for("Mini")
            .unwrap()
            .appearance["scrollbars"]
            .as_str()
            == Some("Always")
    );
}

#[test]
fn automatic_dark_mode_switched_off_matches_false() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[appearance]\nauto_switch = false\n",
    );
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[(
            "AppleInterfaceStyleSwitchesAutomatically",
            Value::Boolean(false),
        )]),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("appearance"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn automatic_dark_mode_written_as_a_number_counts_as_a_switch() {
    let config = "[machine.Air]\n\n[appearance]\nauto_switch = true\n";
    let status_with = |value: Value| {
        let sys = setup_as("Air", config);
        let key = "AppleInterfaceStyleSwitchesAutomatically";
        sys.set_plist("defaults export NSGlobalDomain -", &dict(&[(key, value)]));
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("appearance"), None).unwrap();
        let status = row_status(&rows, "appearance/auto_switch");
        commands::capture(&ctx, &mut state, Some("appearance"), None, true).unwrap();
        (status, text(&sys))
    };
    let (status, after) = status_with(Value::Integer(1.into()));
    assert_eq!((status, after.as_str()), (Status::InSync, config));
    let (status, after) = status_with(Value::Integer(0.into()));
    assert_eq!(status, Status::New);
    assert!(after.contains("auto_switch = false"), "{after}");
    let (_, after) = status_with(s("sometimes"));
    assert_eq!(after, config);
}

#[test]
fn appearance_friendly_keys() {
    use heimr::areas::appearance::{to_friendly, to_plist};
    use heimr::model::Val;
    assert_eq!(
        to_plist("dark", &toml::Value::Boolean(false)).unwrap(),
        Val::Absent
    );
    assert_eq!(
        to_plist("accent", &toml::Value::String("purple".into())).unwrap(),
        Val::Plist(Value::Integer(5.into()))
    );
    assert!(to_plist("accent", &toml::Value::String("mauve".into())).is_err());
    assert_eq!(
        to_friendly("accent", Some(&Value::Integer(6.into())))
            .unwrap()
            .as_str(),
        Some("pink")
    );
    assert_eq!(
        to_friendly("highlight", Some(&s("0.1 0.2 0.3 Purple")))
            .unwrap()
            .as_str(),
        Some("0.1 0.2 0.3 Purple"),
        "colors that differ from the table remain unchanged"
    );
    assert_eq!(
        to_friendly("highlight", Some(&s("1.000000 0.733333 0.721569 Red")))
            .unwrap()
            .as_str(),
        Some("red")
    );
    assert_eq!(to_friendly("dark", None).unwrap().as_bool(), Some(false));

    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[appearance]\ndark = true\naccent = \"purple\"\nscrollbars = \"WhenScrolling\"\n");
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[
            ("AppleAccentColor", Value::Integer(4.into())),
            ("AppleShowScrollBars", s("WhenScrolling")),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("appearance"), None).unwrap();
    assert_eq!(row_status(&rows, "appearance/dark"), Status::New);
    assert_eq!(row_status(&rows, "appearance/accent"), Status::New);
    assert_eq!(row_status(&rows, "appearance/scrollbars"), Status::InSync);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("appearance"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(sys.called("osascript -e tell application \"System Events\" to tell appearance preferences to set dark mode to true"), "{:?}", sys.calls());
    assert!(
        sys.called("defaults write NSGlobalDomain AppleInterfaceStyle -string Dark"),
        "System Events is not scripted, so the fallback runs"
    );
    assert!(sys.called("defaults write NSGlobalDomain AppleAccentColor -int 5"));
    assert!(sys.called("killall Finder"), "activateSettings follow-up");
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[
            ("AppleInterfaceStyle", s("Dark")),
            ("AppleAccentColor", Value::Integer(6.into())),
            ("AppleShowScrollBars", s("WhenScrolling")),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("appearance"), None).unwrap();
    assert_eq!(row_status(&rows, "appearance/accent"), Status::Capture);
    commands::capture(&ctx, &mut state, Some("appearance"), None, false).unwrap();
    assert!(sys
        .file_text(Path::new("/repo/heimr.toml"))
        .unwrap()
        .contains("accent = \"pink\""));
}

#[test]
fn a_domain_that_cannot_be_read_is_unreadable_and_never_empty() {
    let sys = crate::support::setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[appearance]\ndark = true\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[menubar]\nshow_extras = [\"Clock\"]\n",
    );
    for domain in [
        "NSGlobalDomain",
        "com.apple.dock",
        "com.apple.systemuiserver",
    ] {
        sys.set_output(&format!("defaults export {domain} -"), 1, "");
    }
    let (ctx, state) = crate::support::load(&sys);
    for area in ["appearance", "dock", "menubar"] {
        let rows = heimr::commands::collect(&ctx, &state, Some(area), None).unwrap();
        assert!(!rows.is_empty(), "{area}");
        for r in &rows {
            assert_eq!(
                r.status,
                heimr::model::Status::Unreadable,
                "{area}: {:?}",
                r.entry
            );
        }
    }
}
