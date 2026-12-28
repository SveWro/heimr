use crate::support::{area, dict, load, load_as, row_status, s, setup_as, text};
use heimr::areas::menubar::Menubar;
use heimr::areas::Area;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::model::{Entry, Status, Val};
use heimr::tomlutil::Layer;
use plist::{Dictionary, Value};
use std::path::Path;

fn capture_notes(
    sys: &FakeSystem,
    me: &str,
    area_name: &str,
    filter: Option<&str>,
    to: Option<Layer>,
) -> String {
    let (ctx, state) = load_as(sys, me);
    let rows = commands::collect(&ctx, &state, Some(area_name), filter).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let sel: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
    let done = area(area_name)
        .capture(&ctx, &mut doc, &sel, to.as_ref())
        .unwrap();
    done.notes.join("\n")
}

fn extras_of(sys: &FakeSystem, m: &str) -> (Vec<String>, Vec<String>) {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap();
    (d.hide_extras.clone(), d.show_extras.clone())
}

#[test]
fn menubar_minus_markers_are_resolved_per_mac() {
    let config = "[machine.Air]\nprofiles = [\"x\", \"l\"]\n\n[machine.Pro]\nprofiles = [\"m\", \"k\", \"l\"]\n\n[profile.x]\n\n[profile.m.menubar]\nhide_extras = [\"Bluetooth\"]\n\n[profile.k.menubar]\nhide_extras = [\"-Bluetooth\"]\n\n[profile.l.menubar]\nhide_extras = [\"Bluetooth\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(extras_of(&sys, "Pro").0, vec!["Bluetooth".to_string()]);
    let mut d = Dictionary::new();
    d.insert(
        "menuExtras".into(),
        Value::Array(vec![Value::String(
            "/System/Library/CoreServices/Menu Extras/Bluetooth.menu".into(),
        )]),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &Value::Dictionary(d),
    );
    let notes = capture_notes(
        &sys,
        "Air",
        "menubar",
        None,
        Some(Layer::Profile("x".into())),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:x"))
            .yes(true),
    )
    .unwrap();
    let pro = extras_of(&sys, "Pro");
    assert_eq!(
        pro.0,
        vec!["Bluetooth".to_string()],
        "Pro does not use profile:x; it had Bluetooth hidden and now hides {:?}, shows {:?}\nnotes: {notes}\n{}",
        pro.0,
        pro.1,
        text(&sys)
    );
}

#[test]
fn showing_a_menu_extra_again_turns_it_visible() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n",
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![]))]),
    );
    sys.set_plist(
        "defaults export /System/Library/CoreServices/Menu Extras/Bluetooth.menu/Contents/Info -",
        &dict(&[]),
    );
    sys.add_file(
        Path::new(&format!("{}/Contents/Info.plist", extra_path("Bluetooth"))),
        br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.apple.menuextra.bluetooth</string></dict></plist>"#,
    );
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(sys.called("defaults write com.apple.systemuiserver NSStatusItem VisibleCC com.apple.menuextra.bluetooth -bool true"), "{:?}", sys.calls());
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n",
    );
    sys.set_output("defaults export com.apple.systemuiserver -", 1, "");
    let (ctx, mut state) = load(&sys);
    let result = commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let _ = result;
    let seen: Vec<heimr::model::Status> = commands::collect(&ctx, &state, Some("menubar"), None)
        .unwrap()
        .iter()
        .map(|r| r.status)
        .collect();
    assert!(
        !seen.is_empty() && seen.iter().all(|s| *s == heimr::model::Status::Unreadable),
        "{seen:?}"
    );
    assert!(
        !sys.called("defaults write"),
        "an unreadable domain is never rewritten: {:?}",
        sys.calls()
    );
}

#[test]
fn a_menu_extra_name_with_a_path_is_skipped_and_stops_apply() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[menubar]\nshow_extras = [\"Bluetooth\", \"../../../../Users/test/evil\", \".hidden\"]\nhide_extras = [\"-sub/dir\"]\n",
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![]))]),
    );
    sys.add_dir(Path::new(&heimr::areas::menubar::extra_path("Bluetooth")));
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    let ids: Vec<String> = rows.iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(ids, ["extra/Bluetooth"]);
    let refused = commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(refused.is_err());
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let problems = commands::problems(&ctx).unwrap().join("\n");
    for bad in ["../../../../Users/test/evil", ".hidden", "-sub/dir"] {
        assert!(problems.contains(&format!("menubar {bad:?}")), "{problems}");
    }
    assert!(!problems.contains("\"Bluetooth\""), "{problems}");
}

#[test]
fn menubar_apply_refuses_a_path_before_writing_anything() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![]))]),
    );
    let (ctx, _) = load(&sys);
    let entry = |id: &str| Entry {
        id: heimr::model::EntryId::parse(heimr::areas::AreaKind::Menubar, id).unwrap(),
        label: format!("menu extra {id}"),
        display: None,
        repo: Some(Val::Present),
        mac: None,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    };
    let good = entry("extra/Bluetooth");
    let bad = entry("extra/../../tmp/evil");
    let Err(err) = Menubar.apply(&ctx, &[&good, &bad]) else {
        panic!("applied a path: {:?}", sys.calls());
    };
    assert!(
        format!("{err:#}").contains("not the name of a menu extra"),
        "{err:#}"
    );
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn a_menu_extra_with_a_path_on_this_mac_is_not_listed() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![
                s("/System/Library/CoreServices/Menu Extras/Volume.menu"),
                s("/System/Library/CoreServices/Menu Extras/../../../../tmp/evil.menu"),
            ]),
        )]),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    let ids: Vec<String> = rows.iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(ids, ["extra/Volume"]);
}

#[test]
fn menubar_hide_extra() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[menubar]\nhide_extras = [\"TimeMachine\"]\n",
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![s(&extra_path("VPN")), s(&extra_path("TimeMachine"))]),
        )]),
    );
    sys.set_plist(
        "defaults export /System/Library/CoreServices/Menu Extras/TimeMachine.menu/Contents/Info -",
        &dict(&[]),
    );
    let mut info = Vec::new();
    dict(&[("CFBundleIdentifier", s("com.apple.menuextra.TimeMachine"))])
        .to_writer_xml(&mut info)
        .unwrap();
    sys.add_file(
        Path::new("/System/Library/CoreServices/Menu Extras/TimeMachine.menu/Contents/Info.plist"),
        &info,
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    assert_eq!(row_status(&rows, "menubar/extra/TimeMachine"), Status::New);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(
        sys.called("defaults write com.apple.systemuiserver menuExtras -array /System/Library/CoreServices/Menu Extras/VPN.menu"),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called("defaults write com.apple.systemuiserver NSStatusItem VisibleCC com.apple.menuextra.TimeMachine -bool false"), "{:?}", sys.calls());
    assert!(sys.called("killall SystemUIServer"));
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![s(&extra_path("VPN")), s(&extra_path("TimeMachine"))]),
        )]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    assert_eq!(
        row_status(&rows, "menubar/extra/TimeMachine"),
        Status::Capture
    );
    commands::capture(&ctx, &mut state, Some("menubar"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(!text.contains("hide_extras"), "{text}");
    assert!(text.contains("show_extras = [\"TimeMachine\"]"), "{text}");
}

#[test]
fn a_shown_extra_can_still_be_captured_after_another_one() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as("Air", "[machine.Air]\n");
    let shown = Value::Array(vec![
        s(&extra_path("TimeMachine")),
        s(&extra_path("VPN")),
        s(&extra_path("Volume")),
    ]);
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", shown)]),
    );
    for name in ["TimeMachine", "VPN"] {
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().yes(true);
        let area = Some("menubar");
        commands::capture_to(&ctx, &mut state, area, Some(name), options).unwrap();
    }
    let (_, shown) = extras_of(&sys, "Air");
    assert_eq!(shown, ["TimeMachine", "VPN"]);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("menubar"), None).unwrap();
    assert!(rows.iter().all(|r| r.status == Status::InSync));
    let offered = commands::undeclared(&ctx, &rows, Some("menubar"), None);
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].entry.key(), "menubar/extra/Volume");
}

#[test]
fn menubar_apply_refuses_a_domain_whose_export_does_not_parse() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n",
    );
    sys.set_output("defaults export com.apple.systemuiserver -", 0, "garbage");
    let (ctx, mut state) = load(&sys);
    let result = commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let _ = result;
    let seen: Vec<heimr::model::Status> = commands::collect(&ctx, &state, Some("menubar"), None)
        .unwrap()
        .iter()
        .map(|r| r.status)
        .collect();
    assert!(
        !seen.is_empty() && seen.iter().all(|s| *s == heimr::model::Status::Unreadable),
        "{seen:?}"
    );
    assert!(
        !sys.called("defaults write com.apple.systemuiserver"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn capture_keeps_the_menubar_table_where_it_is() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[menubar]\nhide_extras = [\"Bluetooth\"]\n\n[dock]\nleft = []\n",
    );
    let mut d = Dictionary::new();
    d.insert(
        "menuExtras".into(),
        Value::Array(vec![Value::String(
            "/System/Library/CoreServices/Menu Extras/Bluetooth.menu".into(),
        )]),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &Value::Dictionary(d),
    );
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("menubar"), Some("Bluetooth")).unwrap();
    assert_eq!(rows.len(), 1);
    let mut doc = ctx.load_doc().unwrap();
    let sel: Vec<&Entry> = rows.iter().map(|r| &r.entry).collect();
    area("menubar").capture(&ctx, &mut doc, &sel, None).unwrap();
    let written = doc.to_string();
    assert!(
        written.contains("show_extras = [\"Bluetooth\"]"),
        "{written}"
    );
    assert!(!written.contains("hide_extras"), "{written}");
    let at = |part: &str| {
        written
            .find(part)
            .unwrap_or_else(|| panic!("{part}: {written}"))
    };
    assert!(at("[menubar]") < at("[dock]"), "{written}");
}

#[test]
fn a_menu_extra_this_mac_does_not_have_is_skipped() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n",
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![]))]),
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("menubar"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        !sys.calls().iter().any(|c| c.contains("Bluetooth.menu")),
        "{:?}",
        sys.calls()
    );
    assert_eq!(code, 0);
    assert!(!sys.called("killall SystemUIServer"), "{:?}", sys.calls());
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}
