use crate::support::{dict, int, load, setup_as};
use heimr::commands;
use heimr::commands::{ApplyOptions, Side, StatusOptions};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::state::State;
use heimr::system::System;
use plist::Value;
use std::path::Path;

fn dock_export(sys: &FakeSystem, apps: &[&str]) {
    use heimr::areas::dock::build_tile;
    let tiles: Vec<Value> = apps
        .iter()
        .map(|a| build_tile(a, false, sys, Path::new("/Users/test")).unwrap())
        .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(tiles)),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
}

fn status_of(sys: &FakeSystem, area: &str, key: &str) -> (Status, String) {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    let r = rows
        .iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"));
    (
        r.status,
        format!(
            "repo {:?} mac {:?} last {:?}",
            r.entry.repo,
            r.entry.mac,
            state.get(key)
        ),
    )
}

const TOOL_PLIST: &str = "/repo/files/home/Applications/Tool.app/Contents/Info.plist";

#[test]
fn dock_applied_together_with_the_app_it_lists() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[manage]\npackages = false\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n",
    );
    for a in ["/Applications/Safari.app", "/Applications/Mail.app"] {
        sys.add_dir(Path::new(a));
    }
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("dock"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[machine.Mini]\n\n[manage]\npackages = false\n\n[dock]\nleft = [\"/Applications/Mail.app\", \"/Applications/Safari.app\", \"~/Applications/Tool.app\"]\n",
    );
    sys.add_file(Path::new(TOOL_PLIST), b"<plist/>\n");
    let (before, _) = status_of(&sys, "dock", "dock/left");
    assert_eq!(before, Status::Apply);
    {
        let (ctx, mut state) = load(&sys);
        commands::apply(
            &ctx,
            &mut state,
            None,
            None,
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
    }
    assert!(sys.exists(Path::new("/Users/test/Applications/Tool.app")));
    let (after, detail) = status_of(&sys, "dock", "dock/left");
    assert_eq!(
        after,
        Status::InSync,
        "the app arrives before the Dock is rebuilt: {detail}"
    );
}

#[test]
fn first_apply_all_with_the_app_it_lists() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[manage]\npackages = false\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"~/Applications/Tool.app\"]\n",
    );
    for a in ["/Applications/Safari.app", "/Applications/Mail.app"] {
        sys.add_dir(Path::new(a));
    }
    dock_export(&sys, &["/Applications/Mail.app"]);
    sys.add_file(Path::new(TOOL_PLIST), b"<plist/>\n");
    {
        let (ctx, mut state) = load(&sys);
        commands::apply(
            &ctx,
            &mut state,
            None,
            None,
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
    }
    let (after, detail) = status_of(&sys, "dock", "dock/left");
    assert_eq!(after, Status::InSync, "{detail}");
}

#[test]
fn a_named_entry_is_decided_whichever_side_moved() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/k", "i:1".into());
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let sel = commands::selection(&rows, Side::Repo, false, None);
    assert!(
        sel.is_empty(),
        "plain apply leaves the Mac's change unchanged"
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.test"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        rows[0].status,
        Status::Capture,
        "a domain is not a named entry"
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.test/k"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry.mac);
}

#[test]
fn one_failing_area_does_not_stop_the_others() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as("Air", "[machine.Air]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_output("defaults export com.apple.systemuiserver -", 1, "");
    let empty =
        br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict/></plist>"#.to_vec();
    sys.set_outputs_in_order(
        "defaults export com.apple.systemuiserver -",
        &[(0, empty), (1, Vec::new())],
    );
    sys.add_file(
        Path::new(&format!("{}/Contents/Info.plist", extra_path("Bluetooth"))),
        br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.apple.menuextra.bluetooth</string></dict></plist>"#,
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(5))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.t/k", "i:5".into());
    let err = commands::apply(
        &ctx,
        &mut state,
        None,
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .expect_err("menubar fails");
    assert!(err.to_string().contains("menubar"), "{err:#}");
    assert!(
        err.to_string().contains("The other areas were applied"),
        "{err:#}"
    );
    assert!(
        sys.called("defaults write dev.t k -int 1"),
        "{:?}",
        sys.calls()
    );
    let state = State::load(&sys, Path::new("/state.json")).unwrap();
    assert_eq!(state.get("defaults/dev.t/k"), Some("i:1"));
}

#[test]
fn a_conflict_can_be_decided_per_entry() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 40\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("k", int(64))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/k", "i:30".into());
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, heimr::model::Status::Conflict);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.test/k"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(
        sys.called("defaults write dev.test k -int 40"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn naming_an_entry_still_decides_it() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"dev.t\"]\nsize = 36\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("size", Value::Integer(64.into()))]),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/size")).unwrap();
    assert_eq!(
        commands::selection(&rows, Side::Repo, false, Some("dev.t/size")).len(),
        1
    );
    assert_eq!(
        commands::selection(&rows, Side::Mac, false, Some("dev.t/size")).len(),
        1
    );
}

#[test]
fn a_file_saved_after_the_question_stays() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let file = Path::new("/Users/test/.zshrc");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo\n");
    sys.add_file(file, b"old\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    sys.add_file(file, b"saved in the meantime\n");
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert_eq!(
        sys.file(file).as_deref(),
        Some(&b"saved in the meantime\n"[..])
    );
    assert!(applied.keys.is_empty());
    assert!(
        applied
            .notes
            .iter()
            .any(|n| n.contains("~/.zshrc: changed")),
        "{:?}",
        applied.notes
    );
    sys.add_file(file, b"old\n");
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert_eq!(applied.keys.len(), 1, "{:?}", applied.notes);
    assert_eq!(sys.file(file).as_deref(), Some(&b"repo\n"[..]));
}

#[test]
fn a_file_nobody_can_read_after_the_question_stays() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let file = Path::new("/Users/test/.zshrc");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo\n");
    sys.add_file(file, b"old\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    sys.set_unreadable(file);
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(applied.keys.is_empty(), "{:?}", applied.keys);
    assert_eq!(sys.file(file).as_deref(), Some(&b"old\n"[..]));
    let missed = applied.missed.unwrap_or_default();
    assert!(missed.contains("~/.zshrc"), "{missed}");
}

#[test]
fn a_setting_changed_after_the_question_stays() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    let export = "defaults export dev.t -";
    sys.set_plist(export, &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    sys.set_plist(export, &dict(&[("k", int(3))]));
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(applied.keys.is_empty());
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}
