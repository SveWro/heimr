use crate::support::{
    child, dict, int, load, printed, row_status, s, scenario, setup_as, text, xml, CHILD,
};
use heimr::areas::Area;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::edit::Setting;
use heimr::model::Status;
use heimr::system::System;
use heimr::tomlutil::Layer;
use plist::Value;
use std::path::{Path, PathBuf};

#[test]
fn an_unreadable_domain_is_quiet_but_visible() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"com.example.locked\"]\nk = 1\n\n[apps.Locked]\ndomain = \"com.example.locked2\"\n\n[apps.Locked.values]\nx = 1\n");
    sys.set_output("defaults export com.example.locked -", 1, "");
    sys.set_output("defaults export com.example.locked2 -", 1, "");
    let (ctx, mut state) = load(&sys);
    for area in ["defaults", "apps"] {
        let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
        assert_eq!(rows[0].status, heimr::model::Status::Unreadable, "{area}");
        assert!(rows[0]
            .entry
            .note
            .as_deref()
            .unwrap_or("")
            .contains("not readable"));
        commands::capture_to(
            &ctx,
            &mut state,
            Some(area),
            None,
            CaptureOptions::default().all(true).yes(true),
        )
        .unwrap();
    }
    assert!(text(&sys).contains("k = 1") && text(&sys).contains("x = 1"));
}

#[test]
fn only_apple_domains_reload_finder_and_friends() {
    use heimr::areas::defaults::followup_for;
    use heimr::areas::FollowUp;
    assert!(followup_for("dev.test").is_none());
    assert!(followup_for("eu.exelban.Stats").is_none());
    assert!(matches!(
        followup_for("com.apple.finder"),
        Some(FollowUp::ActivateSettings)
    ));
    assert!(matches!(
        followup_for("NSGlobalDomain"),
        Some(FollowUp::ActivateSettings)
    ));
    assert!(matches!(
        followup_for("com.apple.dock"),
        Some(FollowUp::KillDock)
    ));
}

#[test]
fn floats_are_written_as_plist_reals() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nf = 0.1\n");
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called("defaults write dev.t f <real>0.1</real>"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn plist_xml_ends_with_a_newline() {
    let xml = heimr::plistutil::to_xml(&dict(&[("a", int(1))])).unwrap();
    assert_eq!(xml.last(), Some(&b'\n'));
}

#[test]
fn an_integer_beyond_i64_is_out_of_range() {
    let err = heimr::edit::parse_value("9223372036854775808", None, None).expect_err("range");
    assert!(err.to_string().contains("out of range"), "{err}");
}

#[test]
fn differences_name_each_changed_key() {
    let lines = heimr::plistutil::differences(
        &dict(&[("a", int(1)), ("b", Value::Array(vec![int(1), int(2)]))]),
        &dict(&[("a", int(2)), ("b", Value::Array(vec![int(1)]))]),
        20,
    );
    assert_eq!(lines, vec!["a: repo 1, mac 2", "b[1]: repo 2, mac absent"]);
}

#[test]
fn a_layer_never_shares_its_plist_file_with_another() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n\n[machine.Mini.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n");
    sys.add_file(Path::new("/repo/defaults/dev.w.plist"), b"shared");
    let (ctx, _) = load(&sys);
    let mut doc = ctx.load_doc().unwrap();
    let p = heimr::areas::pointer_file(
        &ctx,
        &mut doc,
        Some(&Layer::Machine("Air".into())),
        heimr::areas::PointerAt {
            table: &["defaults_whole"],
            key: "dev.w",
        },
        "defaults/dev.w.plist",
    )
    .unwrap();
    assert_eq!(p.rel, "defaults/dev.w.Air.plist");
    let t = doc.to_string();
    assert!(
        t.contains("[machine.Air.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.Air.plist\""),
        "{t}"
    );

    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n\n[machine.Air.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n");
    let (ctx, _) = load(&sys);
    let mut doc = ctx.load_doc().unwrap();
    let p = heimr::areas::pointer_file(
        &ctx,
        &mut doc,
        Some(&Layer::Machine("Air".into())),
        heimr::areas::PointerAt {
            table: &["defaults_whole"],
            key: "dev.w",
        },
        "defaults/dev.w.plist",
    )
    .unwrap();
    assert_ne!(
        p.rel, "defaults/dev.w.plist",
        "writing the Air copy must not overwrite the shared file"
    );
}

#[test]
fn a_replaced_plist_file_is_removed_only_when_nothing_points_to_it() {
    let config = |mini: &str| {
        format!("[machine.Air]\n\n[machine.Mini]\n{mini}\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n\n[machine.Air.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.Air.plist\"\n")
    };
    for (mini, removed) in [
        ("", true),
        (
            "\n[machine.Mini.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.Air.plist\"\n",
            false,
        ),
    ] {
        let sys = setup_as("Air", &config(mini));
        let mac = dict(&[("k", int(9))]);
        sys.add_file(
            Path::new("/repo/defaults/dev.w.plist"),
            &heimr::plistutil::to_xml(&dict(&[("k", int(1))])).unwrap(),
        );
        sys.add_file(
            Path::new("/repo/defaults/dev.w.Air.plist"),
            &heimr::plistutil::to_xml(&dict(&[("k", int(2))])).unwrap(),
        );
        sys.set_plist("defaults export dev.w -", &mac);
        let (ctx, mut state) = load(&sys);
        commands::capture_to(
            &ctx,
            &mut state,
            Some("defaults"),
            Some("dev.w"),
            CaptureOptions::default().to(Some("shared")).yes(true),
        )
        .unwrap();
        let t = text(&sys);
        assert!(!t.contains("[machine.Air.defaults_whole]"), "{t}");
        assert_eq!(
            !sys.exists(Path::new("/repo/defaults/dev.w.Air.plist")),
            removed,
            "{t}"
        );
        let shared = sys.file(Path::new("/repo/defaults/dev.w.plist")).unwrap();
        assert_eq!(heimr::plistutil::parse(&shared).unwrap(), mac);
    }
}

#[test]
fn domains_that_are_paths_are_refused_everywhere() {
    use heimr::areas::defaults::valid_domain;
    assert!(valid_domain("com.apple.dock"));
    assert!(valid_domain("NSGlobalDomain"));
    assert!(!valid_domain("/Users/x/Library/LaunchAgents/evil"));
    assert!(!valid_domain("~/Library/Preferences/x"));
    assert!(!valid_domain("-g"));
    assert!(!valid_domain("./x"));
    let sys = setup_as("Air", "[machine.Air]\n\n[apps.Boot]\ndomain = \"/Users/test/Library/LaunchAgents/dev.evil\"\n\n[apps.Boot.values]\nLabel = \"x\"\n\n[defaults.\"/tmp/x\"]\nk = 1\n");
    let (ctx, mut state) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert_eq!(
        problems
            .iter()
            .filter(|p| p.contains("not a preference domain"))
            .count(),
        2,
        "{problems:?}"
    );
    assert!(heimr::edit::set(&ctx, &mut state, Setting::new("/tmp/x", "k", "2"), None).is_err());
    assert!(!sys.called("defaults write /tmp/x"), "{:?}", sys.calls());
}

#[test]
fn an_unreadable_domain_is_never_captured_as_empty() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults_whole]\n\"dev.whole\" = \"files/defaults/dev.whole.plist\"\n\n[defaults.\"dev.test\"]\nk = 1\n");
    let mut repo = Vec::new();
    dict(&[("x", int(1))]).to_writer_xml(&mut repo).unwrap();
    sys.add_file(Path::new("/repo/files/defaults/dev.whole.plist"), &repo);
    sys.set_output("defaults export dev.whole -", 1, "");
    sys.set_output("defaults export dev.test -", 1, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert_eq!(
        sys.file(Path::new("/repo/files/defaults/dev.whole.plist"))
            .unwrap(),
        repo
    );
    assert!(text(&sys).contains("k = 1"), "{}", text(&sys));
}

fn three_settings(b: &str) -> heimr::fake::FakeSystem {
    let config = format!("[machine.Air]\n\n[defaults.\"dev.test\"]\na = 1\nb = {b}\nc = 3\n");
    let sys = setup_as("Air", &config);
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("z", Value::Boolean(true))]),
    );
    sys
}

fn apply_defaults(sys: &heimr::fake::FakeSystem) -> heimr::areas::Done {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let entries: Vec<_> = rows.iter().map(|r| &r.entry).collect();
    heimr::areas::defaults::Defaults
        .apply(&ctx, &entries)
        .unwrap()
}

#[test]
fn a_setting_that_cannot_be_written_leaves_the_others_to_be_written() {
    let sys = three_settings("2");
    sys.fail_once("defaults write dev.test b -int 2");
    let done = apply_defaults(&sys);
    assert_eq!(done.keys, ["defaults/dev.test/a", "defaults/dev.test/c"]);
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    assert!(
        done.notes[0].starts_with("dev.test b: defaults failed: "),
        "{:?}",
        done.notes
    );
}

#[test]
fn undo_goes_on_after_a_setting_that_cannot_be_put_back() {
    let sys = three_settings("2");
    sys.fail_once("defaults write dev.test b -int 7");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let put: Vec<_> = rows
        .into_iter()
        .map(|r| heimr::areas::PutBack {
            entry: r.entry,
            old: Some(int(7)),
            keys: Vec::new(),
            app: None,
        })
        .collect();
    let all: Vec<_> = put.iter().collect();
    let done = heimr::areas::defaults::put_back(&ctx, &all).unwrap();
    assert_eq!(done.keys, ["defaults/dev.test/a", "defaults/dev.test/c"]);
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
}

#[test]
fn a_very_long_value_is_imported_and_a_short_one_is_written() {
    for (length, imported) in [(1000, false), (1_100_000, true)] {
        let long = "x".repeat(length);
        let sys = three_settings(&format!("\"{long}\""));
        let done = apply_defaults(&sys);
        assert_eq!(done.keys.len(), 3, "{length}: {:?}", done.notes);
        let calls = sys.calls();
        let import = "defaults import dev.test /tmp/heimr-test.plist";
        assert_eq!(calls.iter().any(|c| c == import), imported, "{length}");
        let written = format!("defaults write dev.test b -string {long}");
        assert_eq!(calls.contains(&written), !imported, "{length}");
        assert!(calls.contains(&"defaults write dev.test c -int 3".to_string()));
        if imported {
            let file = sys
                .removed_file(Path::new("/tmp/heimr-test.plist"))
                .unwrap();
            let held = Value::from_reader(std::io::Cursor::new(file)).unwrap();
            let held = held.as_dictionary().unwrap();
            assert_eq!(held.len(), 1);
            assert_eq!(held.get("b").and_then(Value::as_string), Some(&*long));
        }
    }
}

#[test]
fn a_safari_preference_leaves_finder_and_control_center_running() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"com.apple.Safari\"]\nShowFullURLInSmartSearchField = true\n",
    );
    sys.set_plist(
        "defaults export com.apple.Safari -",
        &dict(&[("ShowFullURLInSmartSearchField", Value::Boolean(false))]),
    );
    let (ctx, mut state) = load(&sys);
    state.set(
        "defaults/com.apple.Safari/ShowFullURLInSmartSearchField",
        "b:false".into(),
    );
    assert_eq!(
        commands::apply(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            ApplyOptions::default().yes(true)
        )
        .unwrap(),
        0
    );
    assert!(sys.called(
        "/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings -u"
    ));
    for app in ["Finder", "ControlCenter", "SystemUIServer", "Dock"] {
        assert!(
            !sys.called(&format!("killall {app}")),
            "{app}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn a_finder_preference_restarts_finder() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"com.apple.finder\"]\nShowPathbar = true\n",
    );
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("ShowPathbar", Value::Boolean(false))]),
    );
    sys.set_output("pgrep -x Finder", 0, "400\n");
    let (ctx, mut state) = load(&sys);
    state.set("defaults/com.apple.finder/ShowPathbar", "b:false".into());
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called("killall Finder"), "{:?}", sys.calls());
}

#[test]
fn nested_defaults_roundtrip() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[defaults.\"dev.test\"]\nlist = [1, 2]\ndict = { a = 1, b = \"x\" }\n");
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("list", Value::Array(vec![int(1)]))]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/dev.test/list"), Status::New);
    assert_eq!(row_status(&rows, "defaults/dev.test/dict"), Status::New);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(
        sys.called("defaults write dev.test list <array>"),
        "nested values go as XML fragments: {:?}",
        sys.calls()
    );
    assert!(
        sys.called("defaults write dev.test dict <dict>"),
        "{:?}",
        sys.calls()
    );
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[
            ("list", Value::Array(vec![int(1), int(2)])),
            (
                "dict",
                dict(&[("a", int(2)), ("b", Value::String("x".into()))]),
            ),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/dev.test/dict"), Status::Capture);
    commands::capture(&ctx, &mut state, Some("defaults"), None, false).unwrap();
    assert!(
        text(&sys).contains("dict = { a = 2, b = \"x\" }"),
        "{}",
        text(&sys)
    );
}

#[test]
fn a_screencapture_change_restarts_systemuiserver() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[defaults.\"com.apple.screencapture\"]\nlocation = \"/Users/test/Desktop/Shots\"\n",
    );
    sys.set_plist(
        "defaults export com.apple.screencapture -",
        &dict(&[("location", Value::String("/Users/test/Desktop".into()))]),
    );
    let (ctx, mut state) = load(&sys);
    state.set(
        "defaults/com.apple.screencapture/location",
        "s:\"/Users/test/Desktop\"".into(),
    );
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    let calls: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("killall") || c.contains("activateSettings"))
        .collect();
    assert!(
        sys.called("killall SystemUIServer"),
        "SystemUIServer was not restarted: {calls:?}"
    );
}

#[test]
fn defaults_whole_domain() {
    let mut repo = Vec::new();
    dict(&[(
        "AppleSymbolicHotKeys",
        dict(&[("64", dict(&[("enabled", Value::Boolean(true))]))]),
    )])
    .to_writer_xml(&mut repo)
    .unwrap();
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[defaults_whole]\n\"com.apple.symbolichotkeys\" = \"files/defaults/hotkeys.plist\"\n");
    sys.add_file(Path::new("/repo/files/defaults/hotkeys.plist"), &repo);
    sys.set_plist(
        "defaults export com.apple.symbolichotkeys -",
        &dict(&[(
            "AppleSymbolicHotKeys",
            dict(&[("64", dict(&[("enabled", Value::Boolean(false))]))]),
        )]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        row_status(&rows, "defaults/whole:com.apple.symbolichotkeys"),
        Status::New
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(
        sys.called("defaults import com.apple.symbolichotkeys /repo/files/defaults/hotkeys.plist")
    );
    assert!(sys.called("/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings -u"));
    sys.set_plist(
        "defaults export com.apple.symbolichotkeys -",
        &dict(&[(
            "AppleSymbolicHotKeys",
            dict(&[("64", dict(&[("enabled", Value::Boolean(false))]))]),
        )]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        row_status(&rows, "defaults/whole:com.apple.symbolichotkeys"),
        Status::Capture
    );
    commands::capture(&ctx, &mut state, Some("defaults"), None, false).unwrap();
    let text = sys
        .file_text(Path::new("/repo/files/defaults/hotkeys.plist"))
        .unwrap();
    assert!(text.contains("<false/>"), "{text}");
}

const WHOLE: &str =
    "[machine.TestMac]\n\n[machine.Other]\n\n[defaults_whole]\n\"dev.w\" = \"files/w.plist\"\n";
const WHOLE_FILE: &str = "/repo/files/w.plist";
const WHOLE_EXPORT: &str = "defaults export dev.w -";

fn whole_domain(repo: &[(&str, Value)], mac: &[(&str, Value)]) -> heimr::fake::FakeSystem {
    let sys = setup_as("TestMac", WHOLE);
    sys.add_file(Path::new(WHOLE_FILE), &xml(&dict(repo)));
    sys.set_plist(WHOLE_EXPORT, &dict(mac));
    sys
}

fn apply_whole_domain(sys: &heimr::fake::FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap()
}

fn whole_status(sys: &heimr::fake::FakeSystem) -> Status {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    row_status(&rows, "defaults/whole:dev.w")
}

fn planned(sys: &heimr::fake::FakeSystem) -> String {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    crate::support::area("defaults").describe(&ctx, &rows[0].entry)
}

#[test]
fn keys_missing_from_a_whole_domain_file_are_deleted_after_the_import() {
    let sys = whole_domain(
        &[("a", int(1))],
        &[("a", int(2)), ("b", int(1)), ("c d", int(1))],
    );
    assert_eq!(
        planned(&sys),
        "delete 2 keys after defaults import dev.w /repo/files/w.plist"
    );
    assert_eq!(apply_whole_domain(&sys), 0, "{:?}", sys.calls());
    let writes: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("defaults import") || c.starts_with("defaults delete"))
        .collect();
    assert_eq!(
        writes,
        [
            "defaults import dev.w /repo/files/w.plist",
            "defaults delete dev.w b",
            "defaults delete dev.w c d"
        ]
    );
    assert_eq!(whole_status(&sys), Status::InSync);
}

#[test]
fn a_whole_domain_without_extra_keys_is_only_imported() {
    let sys = whole_domain(&[("a", int(1)), ("b", int(1))], &[("a", int(2))]);
    assert_eq!(planned(&sys), "defaults import dev.w /repo/files/w.plist");
    assert_eq!(apply_whole_domain(&sys), 0);
    assert!(!sys.called("defaults delete"), "{:?}", sys.calls());
}

#[test]
fn a_failed_import_of_a_whole_domain_deletes_nothing() {
    let sys = whole_domain(&[("a", int(1))], &[("a", int(2)), ("b", int(1))]);
    let import = "defaults import dev.w /repo/files/w.plist";
    sys.set_output_full(import, 1, "", "no room");
    assert_eq!(apply_whole_domain(&sys), 1);
    assert!(!sys.called("defaults delete"), "{:?}", sys.calls());
}

fn apply_after_an_edit(sys: &heimr::fake::FakeSystem, file: &[u8]) -> heimr::areas::Done {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    sys.add_file(Path::new(WHOLE_FILE), file);
    crate::support::area("defaults")
        .apply(&ctx, &[&rows[0].entry])
        .unwrap()
}

#[test]
fn a_whole_domain_file_edited_after_the_plan_deletes_only_named_keys() {
    let start = || {
        whole_domain(
            &[("a", int(1)), ("d", int(1))],
            &[("b", int(1)), ("c", int(1)), ("d", int(1))],
        )
    };
    let sys = start();
    let done = apply_after_an_edit(&sys, &xml(&dict(&[("a", int(1)), ("b", int(1))])));
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    assert!(sys.called("defaults import"));
    assert!(sys.called("defaults delete dev.w c"));
    assert!(!sys.called("defaults delete dev.w b"), "{:?}", sys.calls());
    assert!(!sys.called("defaults delete dev.w d"), "{:?}", sys.calls());

    for (file, why) in [
        (xml(&dict(&[])), "is empty"),
        (b"broken".to_vec(), "is not a readable plist"),
    ] {
        let sys = start();
        let done = apply_after_an_edit(&sys, &file);
        assert!(done.keys.is_empty());
        assert!(done.notes[0].contains(why), "{:?}", done.notes);
        assert!(!sys.called("defaults import"), "{:?}", sys.calls());
        assert!(!sys.called("defaults delete"), "{:?}", sys.calls());
    }
}

#[test]
fn a_whole_domain_file_filled_after_the_plan_deletes_nothing() {
    let sys = whole_domain(&[], &[("b", int(1))]);
    apply_after_an_edit(&sys, &xml(&dict(&[("a", int(1))])));
    assert!(!sys.called("defaults delete"), "{:?}", sys.calls());
}

#[test]
fn a_key_of_a_whole_domain_that_cannot_be_deleted_scenario() {
    if !child() {
        return;
    }
    let sys = whole_domain(&[("a", int(1))], &[("b", int(1)), ("c", int(1))]);
    sys.set_output_full("defaults delete dev.w b", 1, "", "locked");
    println!("apply {}", apply_whole_domain(&sys));
    println!("c deleted {}", sys.called("defaults delete dev.w c"));
}

#[test]
fn a_key_of_a_whole_domain_that_cannot_be_deleted_is_named() {
    let out = printed!("a_key_of_a_whole_domain_that_cannot_be_deleted_scenario");
    assert!(out.contains("apply 1"), "{out}");
    assert!(out.contains("c deleted true"), "{out}");
    assert!(out.contains("1 skipped or failed"), "{out}");
    assert!(out.contains("b could not be deleted: locked"), "{out}");
}

#[test]
fn an_empty_whole_domain_file_scenario() {
    if !child() {
        return;
    }
    let sys = whole_domain(&[], &[("a", int(1))]);
    println!("plan {}", planned(&sys));
    println!("apply {}", apply_whole_domain(&sys));
    println!("written {}", sys.called("defaults import"));
    println!("deleted {}", sys.called("defaults delete"));
}

#[test]
fn an_empty_whole_domain_file_never_clears_the_domain() {
    let out = printed!("an_empty_whole_domain_file_scenario");
    assert!(
        out.contains("plan nothing, because files/w.plist is empty"),
        "{out}"
    );
    assert!(out.contains("apply 1"), "{out}");
    assert!(out.contains("written false"), "{out}");
    assert!(out.contains("deleted false"), "{out}");
    assert!(out.contains("heimr capture defaults dev.w"), "{out}");
}

fn capture_whole_domain(sys: &heimr::fake::FakeSystem, to: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().all(true).yes(true).to(to);
    commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap()
}

#[test]
fn a_mac_without_the_domain_never_empties_its_shared_file() {
    let sys = whole_domain(&[("a", int(1))], &[]);
    let before = sys.file(Path::new(WHOLE_FILE)).unwrap();
    assert_eq!(whole_status(&sys), Status::New);
    assert_eq!(capture_whole_domain(&sys, None), 0);
    assert_eq!(sys.file(Path::new(WHOLE_FILE)).unwrap(), before);
    assert_eq!(text(&sys), WHOLE);

    assert_eq!(apply_whole_domain(&sys), 0);
    sys.set_plist(WHOLE_EXPORT, &dict(&[]));
    assert_eq!(whole_status(&sys), Status::Capture);
    assert_eq!(capture_whole_domain(&sys, None), 0);
    assert_eq!(sys.file(Path::new(WHOLE_FILE)).unwrap(), before);
}

#[test]
fn a_file_another_entry_still_uses_stays_when_a_layer_lets_go_of_it() {
    let shared = "[defaults_whole]\n\"dev.w\" = \"files/w.plist\"\n";
    let other = "\"dev.z\" = \"files/common.plist\"\n";
    for (more, used, mac) in [
        (other, "files/common.plist", ""),
        ("", "files/home/w.plist", "/Users/test/w.plist"),
        ("", "files/alone.plist", ""),
    ] {
        let own = format!("\n[machine.TestMac.defaults_whole]\n\"dev.w\" = \"{used}\"\n");
        let sys = setup_as("TestMac", &format!("{shared}{more}{own}"));
        let held = xml(&dict(&[("a", int(1))]));
        sys.add_file(Path::new(WHOLE_FILE), &held);
        sys.add_file(&Path::new("/repo").join(used), &held);
        sys.set_plist(WHOLE_EXPORT, &dict(&[("a", int(2))]));
        sys.set_plist("defaults export dev.z -", &dict(&[("a", int(1))]));
        if !mac.is_empty() {
            sys.add_file(Path::new(mac), &xml(&dict(&[("a", int(3))])));
        }
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().all(true).yes(true);
        let options = options.to(Some("shared"));
        let sum = heimr::model::Val::Hash(heimr::areas::files::sha256(&held));
        state.mark_copied("files/w.plist", sum.canon());
        commands::capture_to(&ctx, &mut state, None, None, options).unwrap();
        assert!(!text(&sys).contains("machine.TestMac.defaults"), "{used}");
        let stays = sys.exists(&Path::new("/repo").join(used));
        assert_eq!(stays, used != "files/alone.plist", "{used}");
    }
}

#[test]
fn an_emptied_domain_is_recorded_only_with_a_named_target() {
    let sys = whole_domain(&[("a", int(1))], &[]);
    let before = sys.file(Path::new(WHOLE_FILE)).unwrap();
    assert_eq!(capture_whole_domain(&sys, Some("here")), 0);
    assert_eq!(sys.file(Path::new(WHOLE_FILE)).unwrap(), before);
    let own = sys.file(Path::new("/repo/files/w.TestMac.plist")).unwrap();
    assert_eq!(own, xml_of(&dict(&[])));

    let sys = whole_domain(&[("a", int(1))], &[]);
    assert_eq!(capture_whole_domain(&sys, Some("shared")), 0);
    let shared = sys.file(Path::new(WHOLE_FILE)).unwrap();
    assert_eq!(shared, xml_of(&dict(&[])));
}

fn xml_of(v: &Value) -> Vec<u8> {
    heimr::plistutil::to_xml(v).unwrap()
}

#[test]
fn an_empty_domain_scenario() {
    if !child() {
        return;
    }
    let sys = whole_domain(&[("a", int(1))], &[]);
    println!("capture {}", capture_whole_domain(&sys, None));
}

#[test]
fn quiet_empty_domain_scenario() {
    if !child() {
        return;
    }
    crate::support::quiet();
    let left = whole_domain(&[("a", int(1))], &[]);
    let missing = setup_as("TestMac", WHOLE);
    missing.set_plist(WHOLE_EXPORT, &dict(&[]));
    for sys in [left, missing] {
        println!("capture {}", capture_whole_domain(&sys, None));
    }
}

#[test]
fn a_quiet_capture_names_an_empty_domain_too() {
    let out = printed!("quiet_empty_domain_scenario");
    assert!(
        out.contains("warning: dev.w has no settings on this Mac"),
        "{out}"
    );
    assert!(out.contains("files/w.plist is still missing"), "{out}");
}

#[test]
fn a_domain_left_out_of_capture_is_named_once_with_both_ways_on() {
    let out = printed!("an_empty_domain_scenario");
    assert_eq!(
        out.matches("dev.w has no settings on this Mac").count(),
        1,
        "{out}"
    );
    assert!(out.contains("heimr apply defaults dev.w"), "{out}");
    assert!(out.contains("--to here"), "{out}");
}

#[test]
fn an_unwritten_whole_domain_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", WHOLE);
    sys.set_plist(WHOLE_EXPORT, &dict(&[]));
    println!("capture {}", capture_whole_domain(&sys, None));
    println!("written {}", sys.exists(Path::new(WHOLE_FILE)));
}

#[test]
fn capture_says_why_the_file_of_an_empty_domain_is_not_written() {
    let out = printed!("an_unwritten_whole_domain_scenario");
    assert!(
        out.contains("stores nothing under the domain dev.w"),
        "{out}"
    );
    assert!(out.contains("files/w.plist is still missing"), "{out}");
    assert!(out.contains("[defaults_whole]"), "{out}");
    assert!(out.contains("written false"), "{out}");
}

fn row<'a>(rows: &'a [commands::Row], key: &str) -> &'a commands::Row {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

#[test]
fn defaults_export_output_that_does_not_parse_is_unreadable_not_empty() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.t\"]\nk = 1\n",
    );
    sys.set_output("defaults export dev.t -", 0, "not a property list");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let r = row(&rows, "defaults/dev.t/k");
    assert!(commands::unreadable(r), "{:?}", r.entry);
    assert_eq!(r.status, Status::Unreadable);
}

#[test]
fn a_captured_literal_tilde_value_is_in_sync_and_never_rewritten() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[defaults.\"com.googlecode.iterm2\"]\nPrefsCustomFolder = \"/old\"\nHome = \"/old\"\n",
    );
    sys.set_plist(
        "defaults export com.googlecode.iterm2 -",
        &dict(&[
            ("PrefsCustomFolder", s("~/dotfiles/iterm2")),
            ("Home", s("~")),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("defaults"), None, true).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("PrefsCustomFolder = \"~/dotfiles/iterm2\""),
        "{text}"
    );
    assert!(text.contains("Home = \"~\""), "{text}");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    for key in ["PrefsCustomFolder", "Home"] {
        let r = row(&rows, &format!("defaults/com.googlecode.iterm2/{key}"));
        assert_eq!(r.status, Status::InSync, "{:?}", r.entry);
    }
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn setting_a_tilde_path_the_app_stores_literally_leaves_the_key_in_sync() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("folder", s("~/dotfiles"))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "folder", "~/dotfiles"),
        None,
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let r = row(&rows, "defaults/dev.t/folder");
    assert_eq!(r.status, Status::InSync, "{:?}", r.entry);
}

#[test]
fn record_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac.defaults.\"dev.rec\"]\nmode = 1\n\n[machine.Other]\n",
    );
    let before = xml(&dict(&[("mode", Value::Integer(1.into()))]));
    let after = xml(&dict(&[
        ("mode", Value::Integer(2.into())),
        ("folder", s("/Users/test/Work")),
    ]));
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    sys.set_output("defaults -currentHost export dev.rec -", 0, xml(&dict(&[])));
    let mut ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    ctx.interactive = true;
    heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let config = heimr::config::Config::parse(&text).unwrap();
    let other = config.desired_for("Other").unwrap();
    println!(
        "OTHER-MODE {:?}",
        other
            .defaults
            .get(&("dev.rec".to_string(), false))
            .and_then(|m| m.get("mode"))
    );
    println!("TOML {text:?}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    println!("MODE {:?}", row(&rows, "defaults/dev.rec/mode").status);
}

fn answered(scenario: &str, answers: &[u8]) -> String {
    use std::io::Write;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            scenario!(scenario).as_str(),
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(answers).unwrap();
    let out = child.wait_with_output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn record_writes_to_the_layer_that_defines_the_key_and_keeps_home_paths_short() {
    let text = answered("record_scenario", b"all\n");
    assert!(text.contains("OTHER-MODE None"), "{text}");
    assert!(text.contains("~/Work"), "{text}");
    assert!(!text.contains("/Users/test/Work\\\""), "{text}");
    assert!(text.contains("MODE InSync"), "{text}");
}

fn recorded(config: &str, to: Option<&str>, after: Value) {
    let before = dict(&[("mode", int(1))]);
    let sys = setup_as("TestMac", config);
    let before = xml(&before);
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, before.clone()), (0, before), (0, xml(&after))],
    );
    sys.set_output("defaults -currentHost export dev.rec -", 0, xml(&dict(&[])));
    let (mut ctx, mut state) = load(&sys);
    state.set("defaults/dev.rec/mode", "i:1".into());
    state.save(&sys).unwrap();
    ctx.interactive = true;
    heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), to).unwrap();
    let (_, state) = load(&sys);
    for key in ["mode", "folder"] {
        println!(
            "LAST {key} {:?}",
            state.get(&format!("defaults/dev.rec/{key}"))
        );
    }
}

#[test]
fn record_remembers_scenario() {
    if !child() {
        return;
    }
    recorded(
        "[machine.TestMac]\n\n[defaults.\"dev.rec\"]\nmode = 1\n",
        None,
        dict(&[("mode", int(2)), ("folder", s("/Users/test/Work"))]),
    );
}

#[test]
fn record_remembers_a_deleted_key_scenario() {
    if !child() {
        return;
    }
    recorded(
        "[machine.TestMac]\n\n[defaults.\"dev.rec\"]\nmode = 1\n",
        None,
        dict(&[]),
    );
}

#[test]
fn record_binary_data_scenario() {
    if child() {
        recorded(
            "[machine.TestMac]\n",
            None,
            dict(&[("mode", int(1)), ("color", Value::Data(vec![0, 255]))]),
        );
    }
}

#[test]
fn record_raises_the_required_version_for_binary_data() {
    let scenario = |name: &str| record_with_answer(name, b"all\n");
    let said = "requires = \"0.4.0\", because an older heimr cannot read dates and binary data";
    let out = scenario(&scenario!("record_binary_data_scenario"));
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(said), "{out}");
    let out = scenario(&scenario!("record_remembers_scenario"));
    assert!(!out.contains("requires"), "{out}");
}

#[test]
fn record_below_a_deciding_layer_scenario() {
    if !child() {
        return;
    }
    recorded(
        "[machine.TestMac.defaults.\"dev.rec\"]\nmode = 1\n",
        Some("shared"),
        dict(&[("mode", int(2))]),
    );
}

#[test]
fn record_remembers_what_it_tracked() {
    let run = |scenario: String| record_with_answer(&scenario, b"all\n");
    let out = run(scenario!("record_remembers_scenario"));
    assert!(out.contains("LAST mode Some(\"i:2\")"), "{out}");
    assert!(
        out.contains("LAST folder Some(\"s:\\\"/Users/test/Work\\\"\")"),
        "{out}"
    );
    let out = run(scenario!("record_remembers_a_deleted_key_scenario"));
    assert!(out.contains("LAST mode Some(\"<absent>\")"), "{out}");
    let out = run(scenario!("record_below_a_deciding_layer_scenario"));
    assert!(out.contains("LAST mode Some(\"i:1\")"), "{out}");
}

#[test]
fn record_new_domain_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_outputs_in_order(
        "defaults domains",
        &[(0, b"dev.a\n".to_vec()), (0, b"dev.a, dev.new\n".to_vec())],
    );
    sys.set_output("defaults export dev.a -", 0, xml(&dict(&[("k", int(1))])));
    sys.set_output("defaults export dev.new -", 0, xml(&dict(&[("k", int(2))])));
    let (ctx, _) = load(&sys);
    let code = heimr::record::record(&ctx, Some(0), true, None, None).unwrap();
    println!("record {code}");
}

#[test]
fn a_domain_that_appears_while_recording_is_read_too() {
    let out = printed!("record_new_domain_scenario");
    assert!(out.contains("dev.new"), "{out}");
    assert!(out.contains("1 change found"), "{out}");
}

#[test]
fn record_another_login_scenario() {
    if child() {
        let url = |login: &str| s(&format!("https://{login}@reg.example/x"));
        record_beside(
            "[machine.TestMac]\n",
            "dev.rec",
            dict(&[("mode", int(1)), ("url", url("me:old"))]),
            dict(&[("mode", int(2)), ("url", url("me:new"))]),
        );
    }
}

#[test]
fn record_names_a_login_that_changed_without_showing_it() {
    let out = printed!("record_another_login_scenario");
    let note = "dev.rec url: the login in https://***@reg.example/x differs\n";
    assert!(out.contains(note), "{out}");
    assert_eq!(out.matches("differs").count(), 1, "{out}");
    assert!(!out.contains("me:"), "{out}");
}

fn record_with_answer(scenario: &str, answer: &[u8]) -> String {
    use std::io::Write;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([scenario, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(answer).unwrap();
    let out = child.wait_with_output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn record_untrackable_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let before = xml(&dict(&[("blob", int(1))]));
    let after = xml(&dict(&[("blob", Value::Integer(u64::MAX.into()))]));
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    sys.set_output("defaults -currentHost export dev.rec -", 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let code = heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    println!("record {code}");
}

#[test]
fn recording_only_values_without_a_toml_form_is_no_success() {
    let text = record_with_answer(scenario!("record_untrackable_scenario").as_str(), b"all\n");
    assert!(text.contains("record 1"), "{text}");
    assert!(!text.contains("Tracked 0 keys"), "{text}");
}

#[test]
fn record_unreadable_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_output("defaults export com.apple.Safari -", 1, "");
    sys.set_output(
        "defaults -currentHost export com.apple.Safari -",
        0,
        xml(&dict(&[])),
    );
    sys.set_output("defaults domains", 0, "com.apple.Safari\n");
    let (ctx, _) = load(&sys);
    let code = heimr::record::record(&ctx, Some(0), true, Some("com.apple.Safari"), None);
    println!("record {}", code.unwrap());
    for name in ["/tmp/x", "-g", "a b"] {
        let refused = heimr::record::record(&ctx, Some(0), true, Some(name), None);
        println!("refused {:#}", refused.unwrap_err());
    }
}

#[test]
fn record_says_that_a_domain_cannot_be_read_before_it_waits() {
    let out = printed!("record_unreadable_scenario");
    assert!(out.contains("com.apple.Safari could not be read"), "{out}");
    assert!(out.contains("Full Disk Access"), "{out}");
    assert!(out.contains("record 1"), "{out}");
    assert!(!out.contains("stores nothing"), "{out}");
    assert!(!out.contains("No changes found"), "{out}");
    assert!(!out.contains("change the setting now"), "{out}");
    assert_eq!(
        out.matches("is not a preference domain").count(),
        3,
        "{out}"
    );
}

#[test]
fn record_unreadable_afterwards_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let seen = xml(&dict(&[("a", int(1))]));
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, seen.clone()), (0, seen), (1, Vec::new())],
    );
    let (ctx, _) = load(&sys);
    let code = heimr::record::record(&ctx, Some(0), true, Some("dev.rec"), None);
    println!("record {}", code.unwrap());
}

#[test]
fn record_says_when_the_second_look_at_a_domain_fails() {
    let out = printed!("record_unreadable_afterwards_scenario");
    assert!(out.contains("dev.rec could not be read"), "{out}");
    assert!(out.contains("record 1"), "{out}");
    assert!(!out.contains("No changes found"), "{out}");
}

#[test]
fn record_two_layers_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.rec\"]\nn = 1\n\n[machine.TestMac.defaults.\"dev.rec\"]\nblob = 1\n",
    );
    let before = xml(&dict(&[("blob", int(1)), ("n", int(1))]));
    let after = xml(&dict(&[
        ("blob", Value::Integer(u64::MAX.into())),
        ("n", int(2)),
    ]));
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let code = heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    println!("record {code}");
}

#[test]
fn record_names_only_the_layers_it_wrote_to() {
    let text = record_with_answer(scenario!("record_two_layers_scenario").as_str(), b"all\n");
    assert!(text.contains("Tracked 1 key in shared"), "{text}");
    assert!(!text.contains("machine:TestMac, shared"), "{text}");
    assert!(text.contains("record 1"), "{text}");
}

#[test]
fn record_host_large_number_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let before = xml(&dict(&[("blob", int(1))]));
    let after = xml(&dict(&[("blob", Value::Integer(u64::MAX.into()))]));
    sys.set_outputs_in_order(
        "defaults -currentHost export dev.rec -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    sys.set_output("defaults export dev.rec -", 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
}

#[test]
fn a_large_number_per_computer_gets_no_advice_that_cannot_reach_it() {
    let text = record_with_answer(
        scenario!("record_host_large_number_scenario").as_str(),
        b"all\n",
    );
    assert!(
        text.contains("dev.rec (host) blob is an integer above"),
        "{text}"
    );
    assert!(!text.contains("defaults_whole"), "{text}");

    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults_host.\"dev.h\"]\nk = 1\n\n[defaults.\"dev.p\"]\nk = 1\n",
    );
    let blob = dict(&[("k", Value::Integer(u64::MAX.into()))]);
    sys.set_plist("defaults -currentHost export dev.h -", &blob);
    sys.set_plist("defaults export dev.p -", &blob);
    let notes = |domain: &str| {
        crate::support::capture_notes(&sys, "TestMac", "defaults", Some(domain), None)
    };
    assert!(
        notes("dev.h").contains("an integer above"),
        "{}",
        notes("dev.h")
    );
    assert!(
        !notes("dev.h").contains("defaults_whole"),
        "{}",
        notes("dev.h")
    );
    assert!(
        notes("dev.p").contains("defaults_whole"),
        "{}",
        notes("dev.p")
    );
}

fn real(f: f64) -> Value {
    Value::Real(f)
}

#[test]
fn defaults_three_way() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 33.0\nshowhidden = true\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("tilesize", real(33.0)),
            ("showhidden", Value::Boolean(true)),
        ]),
    );
    {
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.status == Status::InSync));
    }
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40.0\nshowhidden = true\n",
    );
    {
        let (ctx, mut state) = load(&sys);
        state.set("defaults/com.apple.dock/tilesize", "f:33".into());
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(
            row_status(&rows, "defaults/com.apple.dock/tilesize"),
            Status::Apply
        );
        let code = commands::apply(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            ApplyOptions::default().yes(true),
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(
            sys.called("defaults write com.apple.dock tilesize <real>40</real>"),
            "calls: {:?}",
            sys.calls()
        );
        assert_eq!(state.get("defaults/com.apple.dock/tilesize"), Some("f:40"));
        assert_eq!(
            state.get("defaults/com.apple.dock/showhidden"),
            Some("b:true"),
            "in-sync entries are remembered too"
        );
    }
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("tilesize", real(45.0)),
            ("showhidden", Value::Boolean(true)),
        ]),
    );
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(
            row_status(&rows, "defaults/com.apple.dock/tilesize"),
            Status::Capture
        );
        let code = commands::capture(&ctx, &mut state, Some("defaults"), None, false).unwrap();
        assert_eq!(code, 0);
        let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
        assert!(text.contains("tilesize = 45.0"), "{text}");
        assert!(text.contains("showhidden = true"), "{text}");
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
        assert_eq!(state.get("defaults/com.apple.dock/tilesize"), Some("f:45"));
    }
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 50.0\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", real(55.0))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(
            row_status(&rows, "defaults/com.apple.dock/tilesize"),
            Status::Conflict
        );
        let before = sys.calls().len();
        let code = commands::apply(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            ApplyOptions::default().yes(true),
        )
        .unwrap();
        assert_eq!(code, 2, "the conflict waits for a decision");
        assert!(
            !sys.calls()[before..]
                .iter()
                .any(|c| c.starts_with("defaults write")),
            "conflicts are not applied silently"
        );
    }
}

#[test]
fn defaults_reset_and_host() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[defaults_host.\"NSGlobalDomain\"]\n\"com.apple.trackpad.scrollBehavior\" = 2\n\n[defaults_reset]\n\"com.apple.finder\" = [\"FXPreferredViewStyle\"]\n",
    );
    sys.set_plist(
        "defaults -currentHost export NSGlobalDomain -",
        &dict(&[(
            "com.apple.trackpad.scrollBehavior",
            Value::Integer(1.into()),
        )]),
    );
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("FXPreferredViewStyle", Value::String("Nlsv".into()))]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        row_status(
            &rows,
            "defaults/host:NSGlobalDomain/com.apple.trackpad.scrollBehavior"
        ),
        Status::New
    );
    assert_eq!(
        row_status(&rows, "defaults/com.apple.finder/FXPreferredViewStyle"),
        Status::New
    );
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called(
            "defaults -currentHost write NSGlobalDomain com.apple.trackpad.scrollBehavior -int 2"
        ),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.called("defaults delete com.apple.finder FXPreferredViewStyle"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn naming_a_key_leaves_the_host_key_of_the_same_name_alone() {
    let twins = "[machine.TestMac]\n\n[defaults.NSGlobalDomain]\n\"com.t.tap\" = 1\n\n[defaults_host.NSGlobalDomain]\n\"com.t.tap\" = 1\n";
    let nine = dict(&[("com.t.tap", int(9))]);
    let here = |config: &str| {
        let sys = setup_as("TestMac", config);
        sys.set_plist("defaults export NSGlobalDomain -", &nine);
        sys.set_plist("defaults -currentHost export NSGlobalDomain -", &nine);
        sys
    };
    let plain = "defaults write NSGlobalDomain com.t.tap -int 1";
    let host = "defaults -currentHost write NSGlobalDomain com.t.tap -int 1";
    let host_only = twins.replacen("[defaults.NSGlobalDomain]", "[defaults.\"dev.t\"]", 1);
    for (config, filter, written) in [
        (twins, "NSGlobalDomain/com.t.tap", [true, false]),
        (twins, "NSGlobalDomain com.t.tap", [true, false]),
        (twins, "host:NSGlobalDomain/com.t.tap", [false, true]),
        (
            host_only.as_str(),
            "NSGlobalDomain/com.t.tap",
            [false, true],
        ),
    ] {
        let sys = here(config);
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().yes(true);
        commands::apply(&ctx, &mut state, Some("defaults"), Some(filter), options).unwrap();
        assert_eq!([sys.called(plain), sys.called(host)], written, "{filter}");
    }
    let sys = here(twins);
    let (ctx, mut state) = load(&sys);
    let filter = Some("NSGlobalDomain/com.t.tap");
    commands::capture(&ctx, &mut state, Some("defaults"), filter, false).unwrap();
    assert_eq!(
        text(&sys),
        twins.replacen("\"com.t.tap\" = 1", "\"com.t.tap\" = 9", 1)
    );
}

#[test]
fn a_changed_host_key_waits_when_the_plain_key_is_named() {
    let twins = |value: i64| {
        format!("[machine.TestMac]\n\n[defaults.NSGlobalDomain]\n\"com.t.tap\" = {value}\n\n[defaults_host.NSGlobalDomain]\n\"com.t.tap\" = {value}\n")
    };
    let here = |repo: i64, plain: i64, host: i64| {
        let sys = setup_as("TestMac", &twins(repo));
        let now = |value: i64| dict(&[("com.t.tap", int(value))]);
        sys.set_plist("defaults export NSGlobalDomain -", &now(plain));
        sys.set_plist("defaults -currentHost export NSGlobalDomain -", &now(host));
        let (_, mut state) = load(&sys);
        for key in [
            "defaults/NSGlobalDomain/com.t.tap",
            "defaults/host:NSGlobalDomain/com.t.tap",
        ] {
            state.set(key, "i:1".into());
        }
        state.save(&sys).unwrap();
        sys
    };
    let filter = Some("NSGlobalDomain/com.t.tap");
    for all in [false, true] {
        let sys = here(1, 1, 9);
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().all(all).yes(true);
        commands::capture_to(&ctx, &mut state, Some("defaults"), filter, options).unwrap();
        assert_eq!(text(&sys), twins(1), "--all {all}");

        let sys = here(5, 1, 1);
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(all).yes(true);
        commands::apply(&ctx, &mut state, Some("defaults"), filter, options).unwrap();
        assert!(sys.called("defaults write NSGlobalDomain com.t.tap -int 5"));
        assert!(
            !sys.called("defaults -currentHost write"),
            "{:?}",
            sys.calls()
        );
    }
    let sys = here(1, 1, 9);
    let (ctx, state) = load(&sys);
    for (name, found) in [
        ("NSGlobalDomain/com.t.tap", 1),
        ("host:NSGlobalDomain/com.t.tap", 1),
        ("com.t.tap", 2),
        ("NSGlobalDomain", 2),
    ] {
        let rows = commands::collect(&ctx, &state, Some("defaults"), Some(name)).unwrap();
        assert_eq!(rows.len(), found, "{name}");
        let (rows, _) = commands::search(&ctx, &state, Some("defaults"), Some(name)).unwrap();
        assert_eq!(rows.len(), found, "{name}");
    }
}

#[test]
fn record_diff_and_noise() {
    use heimr::record::{diff_snapshots, filter_changes, glob_match, Snapshot};
    assert!(glob_match(
        "com.apple.spotlight*",
        "com.apple.spotlight.foo"
    ));
    assert!(glob_match("*Date*", "LastCheckDate"));
    assert!(glob_match("*Date", "LastCheckDate"));
    assert!(!glob_match("*Date", "Dates"));
    assert!(glob_match("mod-count", "mod-count"));
    let d = |pairs: &[(&str, Value)]| dict(pairs).into_dictionary().unwrap();
    let mut before = Snapshot::new();
    let mut after = Snapshot::new();
    before.insert(
        ("com.apple.dock".into(), false),
        d(&[
            ("tilesize", real(33.0)),
            ("mod-count", Value::Integer(5.into())),
        ]),
    );
    after.insert(
        ("com.apple.dock".into(), false),
        d(&[
            ("tilesize", real(40.0)),
            ("mod-count", Value::Integer(6.into())),
            ("autohide", Value::Boolean(true)),
        ]),
    );
    before.insert(
        ("com.apple.knowledge-agent".into(), false),
        d(&[("x", real(1.0))]),
    );
    after.insert(
        ("com.apple.knowledge-agent".into(), false),
        d(&[("x", real(2.0))]),
    );
    let all = diff_snapshots(&before, &after);
    assert_eq!(all.len(), 4);
    let (changes, filtered) = filter_changes(all, &std::collections::HashSet::new(), &[]);
    let keys: Vec<String> = changes
        .iter()
        .map(|c| format!("{}/{}", c.domain, c.key))
        .collect();
    assert_eq!(
        keys,
        vec!["com.apple.dock/autohide", "com.apple.dock/tilesize"]
    );
    assert_eq!(filtered, 2);
    assert!(changes[0].old.is_none() && changes[0].new == Some(Value::Boolean(true)));
}

#[test]
fn record_names_the_keys_it_takes_for_noise() {
    use heimr::record::{noise_names, Change};
    let change = |domain: &str, key: &str| Change {
        domain: domain.into(),
        host: false,
        key: key.into(),
        old: None,
        new: Some(plist::Value::Integer(1.into())),
    };
    let changes = vec![
        change("dev.mine", "Setting"),
        change("dev.mine", "Noisy"),
        change("dev.other", "Kept"),
    ];
    let mut baseline = std::collections::HashSet::new();
    baseline.insert(("dev.other".to_string(), false, "Kept".to_string()));
    let extra = vec!["dev.mine/Noisy".to_string(), "dev.other".to_string()];
    assert_eq!(noise_names(&changes, &baseline, &extra), ["dev.mine Noisy"]);
    let many: Vec<Change> = (0..10)
        .map(|i| change("dev.mine", &format!("K{i}")))
        .collect();
    let names = noise_names(
        &many,
        &std::collections::HashSet::new(),
        &["dev.mine".to_string()],
    );
    assert_eq!(names.len(), 9);
    assert_eq!(names[8], "and 2 more");
}

#[test]
fn record_noise_scenario() {
    if !child() {
        return;
    }
    for (domain, noise) in [
        ("com.apple.spotlight", "[]"),
        ("dev.loud", "[\"dev.loud\"]"),
        ("dev.loud", "[]"),
    ] {
        let sys = setup_as(
            "TestMac",
            &format!("[settings]\nnoise = {noise}\n\n[machine.TestMac]\n"),
        );
        let order = |n: i64| xml(&dict(&[("Order", Value::Integer(n.into()))]));
        sys.set_outputs_in_order(
            &format!("defaults export {domain} -"),
            &[(0, order(3)), (0, order(3)), (0, order(9))],
        );
        let host = format!("defaults -currentHost export {domain} -");
        sys.set_output(&host, 0, xml(&dict(&[])));
        let (ctx, _) = load(&sys);
        heimr::record::record(&ctx, Some(0), true, Some(domain), None).unwrap();
        println!("====");
    }
}

#[test]
fn record_names_the_noise_setting_only_for_what_it_hides() {
    let out = printed!("record_noise_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let always = "keys that usually change on their own are left out: com.apple.spotlight Order; heimr set tracks one anyway";
    assert!(parts[0].contains(always), "{out}");
    assert!(!parts[0].contains("noise in"), "{out}");
    let own = "[settings] noise in heimr.toml leaves out: dev.loud Order";
    assert!(parts[1].contains(own), "{out}");
    assert!(!parts[1].contains("on their own"), "{out}");
    for part in &parts[..2] {
        assert!(part.contains("1 noisy key ignored"), "{out}");
    }
    assert!(!parts[2].contains("left out"), "{out}");
    assert!(!parts[2].contains("leaves out"), "{out}");
}

#[test]
fn a_leading_plus_sign_keeps_the_value_as_text() {
    for text in ["+0100", "+49", "+1.5"] {
        assert_eq!(
            heimr::edit::parse_value(text, None, None).unwrap(),
            Value::String(text.into()),
            "{text}"
        );
    }
    assert_eq!(
        heimr::edit::parse_value("-3", None, None).unwrap(),
        Value::Integer((-3).into())
    );
}

#[test]
fn home_paths_inside_arrays_and_dictionaries_are_stored_with_a_tilde() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"com.googlecode.iterm2\"]\n\"New Bookmarks\" = []\n",
    );
    let profiles = Value::Array(vec![dict(&[
        ("Name", s("Work")),
        ("Working Directory", s("/Users/test/Developer")),
    ])]);
    sys.set_plist(
        "defaults export com.googlecode.iterm2 -",
        &dict(&[("New Bookmarks", profiles)]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("defaults"), None, true).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("\"~/Developer\""), "{text}");
    assert!(!text.contains("/Users/test"), "{text}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let r = row(&rows, "defaults/com.googlecode.iterm2/New Bookmarks");
    assert_eq!(r.status, Status::InSync, "{:?}", r.entry);
}

#[test]
fn a_tilde_inside_an_array_is_written_as_the_home_folder() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.t\"]\nDirs = [\"~/Work\", \"/opt\"]\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let calls = sys.calls();
    let write = calls
        .iter()
        .find(|c| c.starts_with("defaults write dev.t Dirs"))
        .unwrap_or_else(|| panic!("{calls:?}"));
    assert!(write.contains("/Users/test/Work"), "{write}");
    assert!(!write.contains("~/Work"), "{write}");
}

#[test]
fn a_domain_that_could_not_be_read_records_no_deletions() {
    use heimr::record::{diff_snapshots, snapshot};
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_plist(
        "defaults export dev.rec -",
        &dict(&[("Theme", s("dark")), ("Size", int(3))]),
    );
    let keys = vec![("dev.rec".to_string(), false)];
    let before = snapshot(&sys, &keys);
    assert_eq!(before.len(), 1);
    sys.set_output("defaults export dev.rec -", 1, "");
    let after = snapshot(&sys, &keys);
    assert!(after.is_empty(), "{after:?}");
    assert!(diff_snapshots(&before, &after).is_empty());
    assert!(diff_snapshots(&after, &before).is_empty());
}

#[test]
fn status_keeps_what_it_remembers_for_an_area_that_is_switched_off() {
    const OFF: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n";
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n{OFF}\n[defaults.\"dev.t\"]\nk = 1\n"),
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(1))]));
    let status = |sys: &heimr::fake::FakeSystem| {
        let (ctx, mut state) = load(sys);
        commands::status(
            &ctx,
            &mut state,
            None,
            None,
            heimr::commands::StatusOptions::default(),
        )
        .unwrap();
        let (_, state) = load(sys);
        state.get("defaults/dev.t/k").map(str::to_string)
    };
    assert!(status(&sys).is_some(), "the first status remembers k");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("[machine.TestMac]\n\n{OFF}defaults = false\n\n[defaults.\"dev.t\"]\nk = 1\n")
            .as_bytes(),
    );
    assert!(
        status(&sys).is_some(),
        "switching defaults off must not forget k"
    );
}

#[test]
fn a_file_url_into_the_home_folder_is_kept_without_the_account_name() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    let url = Value::String("file:///Users/test/Documents/".into());
    let short = ctx.contract_value("k", url.clone());
    assert_eq!(short, Value::String("file://~/Documents/".into()));
    assert_eq!(ctx.expand_value("k", short), url);
    let other = Value::String("file:///Users/tester/x".into());
    assert_eq!(ctx.contract_value("k", other.clone()), other);
}

#[test]
fn a_second_slash_behind_the_home_folder_stays_inside_it() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    for path in ["/Users/test//Shots", "file:///Users/test//Shots"] {
        let kept = ctx.contract_value("k", s(path));
        assert_eq!(ctx.expand_value("k", kept), s(path));
    }
    assert_eq!(ctx.expand_value("k", s("~")), s("/Users/test"));
    assert_eq!(
        ctx.expand_home("~//Shots"),
        PathBuf::from("/Users/test/Shots")
    );
}

#[test]
fn values_without_a_toml_form_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"dev.t\"]\nnested = 1\nlist = 1\nbig = 1\nplain = 1\n\n[apps.Foo]\ndomain = \"dev.t\"\n\n[apps.Foo.values]\nnested = 1\n",
    );
    let large = Value::Integer(u64::MAX.into());
    let lookalike = dict(&[("base64", s("AP8Q"))]);
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[
            ("nested", dict(&[("a", int(1)), ("q", large.clone())])),
            ("list", Value::Array(vec![int(1), lookalike])),
            ("big", large),
            ("plain", Value::Data(vec![1; 70_000])),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, None, None, options).unwrap();
}

#[test]
fn a_value_that_cannot_be_stored_names_the_part_at_fault() {
    let out = printed!("values_without_a_toml_form_scenario");
    for line in [
        "dev.t nested holds an integer above 9223372036854775807, which heimr.toml cannot store",
        "dev.t list holds a dictionary whose only key is base64, which heimr.toml cannot store",
        "dev.t big is an integer above 9223372036854775807, which heimr.toml cannot store",
        "dev.t plain is more than 64 KiB of binary data, which heimr.toml cannot store",
        "Foo nested holds an integer above 9223372036854775807, which heimr.toml cannot store",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
}

#[test]
fn capture_of_a_value_without_a_toml_form_is_not_a_success() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(u64::MAX.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.t/k", "i:1".into());
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 1);
}

#[test]
fn an_app_container_macos_keeps_closed_is_unreadable_and_not_empty() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"com.apple.Safari\"]\nShowFullURLInSmartSearchField = true\n",
    );
    sys.set_plist("defaults export com.apple.Safari -", &dict(&[]));
    let container = Path::new("/Users/test/Library/Containers/com.apple.Safari");
    sys.add_dir(container);
    let status = || {
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        (
            commands::unreadable(&rows[0]),
            format!("{:?}", rows[0].status),
        )
    };
    assert!(!status().0, "an open container without settings is empty");
    sys.set_unreadable(&container.join("Data"));
    assert!(status().0);
}

#[test]
fn a_damaged_whole_domain_file_is_reported_and_never_overwritten() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"files/defaults/dev.w.plist\"\n",
    );
    let file = Path::new("/repo/files/defaults/dev.w.plist");
    let damaged = b"<<<<<<< HEAD\n<plist version=\"1.0\"><dict/></plist>\n";
    sys.add_file(file, damaged);
    sys.set_plist("defaults export dev.w -", &dict(&[("a", int(1))]));
    let (ctx, mut state) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.ends_with("files/defaults/dev.w.plist is not a readable plist")),
        "{problems:?}"
    );
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(sys.read(file).unwrap().as_deref(), Some(&damaged[..]));
}

#[test]
fn record_managed_elsewhere_scenario() {
    if !child() {
        return;
    }
    let config = "[machine.TestMac]\n\n[apps.Foo]\ndomain = \"dev.rec\"\nprocess = \"Foo\"\n\n[apps.Foo.values]\nsize = 1\n";
    let sys = setup_as("TestMac", config);
    let before = xml(&dict(&[("size", int(1))]));
    let after = xml(&dict(&[("size", int(2))]));
    sys.set_outputs_in_order(
        "defaults export dev.rec -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    sys.set_output("defaults -currentHost export dev.rec -", 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let code = heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    println!("record {code}");
    let same = sys.file_text(Path::new("/repo/heimr.toml")).unwrap() == config;
    println!("unchanged {same}");
}

#[test]
fn record_managed_appearance_scenario() {
    if !child() {
        return;
    }
    let config = "[machine.TestMac]\n\n[appearance]\naccent = \"blue\"\n";
    let sys = setup_as("TestMac", config);
    let before = xml(&dict(&[("AppleAccentColor", int(4))]));
    let after = xml(&dict(&[("AppleAccentColor", int(5))]));
    sys.set_outputs_in_order(
        "defaults export NSGlobalDomain -",
        &[(0, before.clone()), (0, before), (0, after)],
    );
    let host = "defaults -currentHost export NSGlobalDomain -";
    sys.set_output(host, 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let domain = Some("NSGlobalDomain");
    heimr::record::record(&ctx, Some(0), false, domain, None).unwrap();
    let same = sys.file_text(Path::new("/repo/heimr.toml")).unwrap() == config;
    println!("unchanged {same}");
}

fn record_beside(config: &str, domain: &str, old: Value, new: Value) {
    let sys = setup_as("TestMac", config);
    sys.add_file(Path::new("/repo/files/t.plist"), &xml(&old));
    let (before, after) = (xml(&old), xml(&new));
    sys.set_outputs_in_order(
        &format!("defaults export {domain} -"),
        &[(0, before.clone()), (0, before), (0, after)],
    );
    let host = format!("defaults -currentHost export {domain} -");
    sys.set_output(&host, 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let code = heimr::record::record(&ctx, Some(0), false, Some(domain), None).unwrap();
    println!("record {code}");
    println!("unchanged {}", text(&sys) == config);
}

#[test]
fn record_in_a_whole_domain_scenario() {
    if child() {
        let (old, new) = (dict(&[("a", int(1))]), dict(&[("a", int(7))]));
        record_beside(WHOLE, "dev.w", old, new);
    }
}

#[test]
fn record_beside_the_dock_scenario() {
    if child() {
        let spacer = dict(&[("tile-type", s("spacer-tile"))]);
        record_beside(
            "[machine.TestMac]\n\n[dock]\nleft = []\n",
            "com.apple.dock",
            dict(&[("persistent-apps", Value::Array(vec![]))]),
            dict(&[("persistent-apps", Value::Array(vec![spacer]))]),
        );
    }
}

#[test]
fn record_beside_the_menu_bar_scenario() {
    if child() {
        record_beside(
            "[machine.TestMac]\n\n[menubar]\nhide_extras = [\"Clock\"]\n",
            "com.apple.systemuiserver",
            dict(&[("menuExtras", Value::Array(vec![]))]),
            dict(&[("menuExtras", Value::Array(vec![s("x")]))]),
        );
    }
}

#[test]
fn record_beside_terminal_scenario() {
    if child() {
        record_beside(
            "[machine.TestMac]\n\n[terminal]\nplist = \"files/t.plist\"\n",
            "com.apple.Terminal",
            dict(&[("Default Window Settings", s("Basic"))]),
            dict(&[("Default Window Settings", s("Pro"))]),
        );
    }
}

#[test]
fn recording_a_key_of_a_whole_domain_or_an_area_adds_no_second_entry() {
    for (scenario, command) in [
        (
            scenario!("record_in_a_whole_domain_scenario"),
            "heimr capture defaults dev.w",
        ),
        (
            scenario!("record_beside_the_dock_scenario"),
            "heimr capture dock",
        ),
        (
            scenario!("record_beside_the_menu_bar_scenario"),
            "heimr capture menubar",
        ),
        (
            scenario!("record_beside_terminal_scenario"),
            "heimr capture terminal",
        ),
    ] {
        let out = record_with_answer(scenario.as_str(), b"all\n");
        assert!(out.contains("record 1"), "{out}");
        assert!(out.contains("unchanged true"), "{out}");
        assert!(out.contains(command), "{out}");
    }
}

#[test]
fn recording_a_key_another_section_manages_adds_no_second_entry() {
    let app = record_with_answer(
        scenario!("record_managed_elsewhere_scenario").as_str(),
        b"all\n",
    );
    assert!(app.contains("record 1"), "{app}");
    assert!(app.contains("unchanged true"), "{app}");
    assert!(app.contains("heimr capture apps Foo/size"), "{app}");
    let accent = record_with_answer(
        scenario!("record_managed_appearance_scenario").as_str(),
        b"all\n",
    );
    assert!(accent.contains("unchanged true"), "{accent}");
    assert!(
        accent.contains("heimr capture appearance accent"),
        "{accent}"
    );
}

#[test]
fn a_dictionary_in_a_domain_without_dots_is_captured_and_still_loads() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.kitty]\nfont = []\n\n[defaults.\"c.d\"]\nk = 1\n",
    );
    sys.set_plist(
        "defaults export kitty -",
        &dict(&[("font", dict(&[("family", s("Iosevka"))]))]),
    );
    sys.set_plist("defaults export c.d -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("defaults"), None, true).unwrap();
    assert!(text(&sys).contains("k = 2"), "{}", text(&sys));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/kitty/font"), Status::InSync);
}

#[test]
fn a_configuration_changed_by_someone_else_is_not_overwritten() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let path = Path::new("/repo/heimr.toml");
    let (ctx, _) = load(&sys);
    let mut doc = ctx.load_doc().unwrap();
    doc["dock"]["left"] = toml_edit::value(toml_edit::Array::new());
    let edited = "[machine.Air]\n\n[machine.Mini]\n";
    sys.add_file(path, edited.as_bytes());
    let error = ctx.save_doc(&doc).unwrap_err().to_string();
    assert!(error.contains("run the command again"), "{error}");
    assert_eq!(text(&sys), edited);

    let mut doc = ctx.load_doc().unwrap();
    for name in ["one", "two"] {
        doc["packages"]["formulae"] = toml_edit::value(toml_edit::Array::from_iter([name]));
        ctx.save_doc(&doc).unwrap();
    }
    assert!(text(&sys).contains("[machine.Mini]") && text(&sys).contains("two"));
}

#[test]
fn a_configuration_that_would_not_load_is_never_saved() {
    let before = "[machine.Air]\n\n[defaults.mytool]\ntheme = \"dark\"\n";
    let sys = setup_as("Air", before);
    let (ctx, _) = load(&sys);
    let broken = format!("{before}\n[defaults.mytool.options]\nsize = 1\n");
    let error = ctx.save_doc(&broken.parse().unwrap()).unwrap_err();
    assert!(
        error.to_string().contains("nothing was written"),
        "{error:#}"
    );
    assert_eq!(text(&sys), before);
}

#[test]
fn a_date_or_recent_setting_someone_chose_is_no_noise() {
    use heimr::record::{filter_changes, Change};
    let change = |key: &str, new: Value| Change {
        domain: "com.apple.menuextra.clock".into(),
        host: false,
        key: key.into(),
        old: None,
        new: Some(new),
    };
    let changes = vec![
        change("ShowDate", int(1)),
        change("show-recents-Recent", Value::Boolean(false)),
        change("DateFormat", s("EEE d MMM")),
        change("LastCheckDate", int(1_766_000_000)),
        change("RecentItems", s("a.txt")),
    ];
    let (kept, filtered) = filter_changes(changes, &std::collections::HashSet::new(), &[]);
    let keys: Vec<&str> = kept.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["ShowDate", "show-recents-Recent", "DateFormat"]);
    assert_eq!(filtered, 2);
}

#[test]
fn record_host_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_output("defaults domains", 0, "dev.a\n");
    sys.set_output("defaults -currentHost domains", 0, "dev.perhost\n");
    sys.set_output("defaults export dev.a -", 0, xml(&dict(&[("k", int(1))])));
    sys.set_outputs_in_order(
        "defaults -currentHost export dev.perhost -",
        &[
            (0, xml(&dict(&[("k", int(1))]))),
            (0, xml(&dict(&[("k", int(1))]))),
            (0, xml(&dict(&[("k", int(2))]))),
        ],
    );
    let (ctx, _) = load(&sys);
    heimr::record::record(&ctx, Some(0), true, None, None).unwrap();
}

#[test]
fn record_reads_every_domain_kept_per_computer() {
    let out = printed!("record_host_scenario");
    assert!(out.contains("dev.perhost"), "{out}");
}

#[test]
fn damaged_whole_domain_scenario() {
    if !child() {
        return;
    }
    let sys = whole_domain(&[("a", int(1))], &[("a", int(1))]);
    sys.add_file(Path::new(WHOLE_FILE), b"<<<<<<< HEAD\n");
    let (ctx, mut state) = load(&sys);
    state.set("defaults/whole:dev.w", "kept".into());
    let state = &mut state;
    let (area, name) = (Some("defaults"), Some("dev.w"));
    let code = commands::capture(&ctx, state, area, name, true).unwrap();
    println!("capture {code}");
    let code = commands::status(&ctx, state, area, None, Default::default()).unwrap();
    println!("status {code} {:?}", state.get("defaults/whole:dev.w"));
    commands::diff(&ctx, state, area, None).unwrap();
}

#[test]
fn a_damaged_whole_domain_file_stays_an_entry_that_is_not_readable() {
    let out = printed!("damaged_whole_domain_scenario");
    assert!(!out.contains("Nothing matches"), "{out}");
    assert!(!out.contains("in the home folder"), "{out}");
    assert!(!out.contains("read on this Mac"), "{out}");
    assert!(out.contains("Nothing to capture."), "{out}");
    assert!(out.contains("capture 1"), "{out}");
    assert!(
        out.contains("a file in the repository could not be read"),
        "{out}"
    );
    assert!(
        out.contains("0 of 1 entry in sync; 1 not readable."),
        "{out}"
    );
    assert!(out.contains("status 0 Some(\"kept\")"), "{out}");
}

#[test]
fn a_reset_in_a_domain_kept_as_a_whole_is_refused() {
    let sys = whole_domain(&[("a", int(1))], &[("a", int(1))]);
    let (ctx, mut state) = load(&sys);
    for to in [None, Some("here"), Some("machine:Other")] {
        let said = heimr::edit::reset(&ctx, &mut state, "dev.w", "a", to);
        let said = format!("{:#}", said.unwrap_err());
        assert!(said.contains("is kept as a whole in"), "{said}");
    }
    assert_eq!(text(&sys), WHOLE);
}

#[test]
fn a_domain_whole_for_another_mac_takes_no_value_for_it() {
    let toml = "[machine.TestMac]\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\n\n[profile.dev]\n\n[profile.work.defaults_whole]\n\"dev.work\" = \"work.plist\"\n\n[defaults_whole]\n\"dev.whole\" = \"whole.plist\"\n";
    let sys = setup_as("TestMac", toml);
    let (ctx, mut state) = load(&sys);
    let mut set = |domain: &str, to: &str| {
        let setting = heimr::edit::Setting::new(domain, "k", "1");
        heimr::edit::set(&ctx, &mut state, setting, Some(to))
    };
    for to in ["machine:Air", "machine:Mini", "profile:dev", "machine:New"] {
        assert!(set("dev.whole", to).is_err(), "{to}");
    }
    assert!(set("dev.work", "machine:Air").is_err());
    assert!(set("dev.work", "profile:work").is_err());
    assert_eq!(text(&sys), toml);
    assert!(set("dev.work", "machine:Mini").is_ok());
}

#[test]
fn a_single_value_in_a_domain_kept_as_a_whole_is_refused() {
    let toml = "[defaults_whole]\n\"dev.whole\" = \"defaults/whole.plist\"\n\n[machine.TestMac]\n";
    let sys = setup_as("TestMac", toml);
    let (ctx, mut state) = load(&sys);
    let setting = heimr::edit::Setting::new("dev.whole", "k", "1");
    let said = format!(
        "{:#}",
        heimr::edit::set(&ctx, &mut state, setting, None).unwrap_err()
    );
    assert!(said.contains("is kept as a whole in"), "{said}");
    assert!(said.contains("heimr capture defaults dev.whole"), "{said}");
    assert_eq!(text(&sys), toml);
}

#[test]
fn record_while_off_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[manage]\ndefaults = false\n\n[machine.TestMac]\n",
    );
    let (before, after) = (dict(&[("mode", int(1))]), dict(&[("mode", int(2))]));
    let outputs = [(0, xml(&before)), (0, xml(&before)), (0, xml(&after))];
    sys.set_outputs_in_order("defaults export dev.rec -", &outputs);
    sys.set_output("defaults -currentHost export dev.rec -", 0, xml(&dict(&[])));
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    heimr::ui::finish();
}

#[test]
fn record_says_that_defaults_is_switched_off() {
    use std::io::Write;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            scenario!("record_while_off_scenario").as_str(),
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"all\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    assert!(
        out.contains("defaults is switched off for TestMac"),
        "{out}"
    );
    assert!(!out.contains("should now show them"), "{out}");
}

#[test]
fn a_host_key_of_a_closed_container_is_unreadable_too() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults_host.\"com.ex.box\"]\na = 1\n",
    );
    let empty = xml(&dict(&[]));
    sys.set_output("defaults -currentHost export com.ex.box -", 0, empty);
    let container = Path::new("/Users/test/Library/Containers/com.ex.box");
    let look = || {
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        commands::unreadable(&rows[0])
    };
    assert!(!look());
    sys.add_dir(container);
    sys.set_unreadable(&container.join("Data"));
    assert!(look());
}

#[test]
fn record_a_host_removal_scenario() {
    if !child() {
        return;
    }
    let config = "[machine.TestMac]\n\n[defaults_host.\"dev.rec\"]\nmode = 1\n";
    let sys = setup_as("TestMac", config);
    let before = xml(&dict(&[("mode", int(1))]));
    sys.set_output("defaults export dev.rec -", 0, xml(&dict(&[])));
    sys.set_outputs_in_order(
        "defaults -currentHost export dev.rec -",
        &[(0, before.clone()), (0, before), (0, xml(&dict(&[])))],
    );
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let code = heimr::record::record(&ctx, Some(0), false, Some("dev.rec"), None).unwrap();
    println!("exit {code}\n{}", text(&sys));
}

#[test]
fn a_host_key_that_went_away_is_recorded_as_a_reset() {
    let out = answered("record_a_host_removal_scenario", b"all\n");
    assert!(out.contains("exit 0"), "{out}");
    assert!(out.contains("[defaults_host_reset]"), "{out}");
    assert!(out.contains("\"dev.rec\" = [\"mode\"]"), "{out}");
    assert!(out.contains("requires = \"0.4.0\""), "{out}");
    assert!(!out.contains("mode = 1"), "{out}");
}

const SHORTCUTS: &str = "defaults export com.example.writer -";

fn writer(sys: &heimr::fake::FakeSystem, shortcut: &str) {
    let menu = dict(&[("Clear", s(shortcut))]);
    sys.set_plist(SHORTCUTS, &dict(&[("NSUserKeyEquivalents", menu)]));
}

const WRITER: &str = "[machine.TestMac]\n\n[defaults.\"com.example.writer\"]\nNSUserKeyEquivalents = { Clear = \"~/\" }\n";

#[test]
fn a_shortcut_with_option_and_slash_is_no_home_folder() {
    let sys = setup_as("TestMac", WRITER);
    sys.set_plist(SHORTCUTS, &dict(&[]));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    let calls = sys.calls();
    let write = calls.iter().find(|c| c.starts_with("defaults write"));
    let write = write.unwrap_or_else(|| panic!("{calls:?}"));
    assert!(write.contains("<string>~/</string>"), "{write}");
}

#[test]
fn a_home_folder_written_for_that_shortcut_shows_as_a_difference() {
    for (there, known, status) in [
        ("~/", false, Status::InSync),
        ("/Users/test/", false, Status::New),
        ("/Users/test/", true, Status::Apply),
    ] {
        let sys = setup_as("TestMac", WRITER);
        writer(&sys, there);
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        let entry = &rows[0].entry;
        if known {
            state.set(&entry.key(), entry.mac_canon());
        }
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(rows[0].status, status, "{there}");
    }
}

#[test]
fn a_captured_shortcut_and_a_captured_home_folder_stay_apart() {
    for there in ["~/", "/Users/test/"] {
        let sys = setup_as("TestMac", &WRITER.replace("~/", "@k"));
        writer(&sys, there);
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().all(true).yes(true);
        commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap();
        let text = text(&sys);
        assert!(text.contains(&format!("\"{there}\"")), "{text}");
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(rows[0].status, Status::InSync, "{there}");
    }
}

const FOLDERS: &str = "[machine.TestMac]\n\n[defaults.\"com.example.writer\"]\nlocation = \"~/\"\ndirs = [\"~/\", { p = \"~/\" }]\n\n[apps.Paint]\ndomain = \"com.example.paint\"\n\n[apps.Paint.values]\nfolder = \"~/\"\nNSUserKeyEquivalents = { Clear = \"~/\" }\n";

fn folders(sys: &heimr::fake::FakeSystem, home: &str, shortcut: &str) {
    let list = Value::Array(vec![s(home), dict(&[("p", s(home))])]);
    let writer = dict(&[("location", s(home)), ("dirs", list)]);
    sys.set_plist(SHORTCUTS, &writer);
    let menu = dict(&[("Clear", s(shortcut))]);
    let paint = dict(&[("folder", s(home)), ("NSUserKeyEquivalents", menu)]);
    sys.set_plist("defaults export com.example.paint -", &paint);
}

fn standings(sys: &heimr::fake::FakeSystem) -> Vec<(String, Status)> {
    let (ctx, state) = load(sys);
    let rows = ["defaults", "apps"].map(|area| {
        let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
        rows.into_iter().map(|row| (row.entry.label, row.status))
    });
    rows.into_iter().flatten().collect()
}

#[test]
fn a_home_folder_with_a_slash_is_the_home_folder_outside_the_menu_shortcuts() {
    let sys = setup_as("TestMac", FOLDERS);
    folders(&sys, "/Users/test/", "~/");
    let rows = standings(&sys);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows.iter().all(|(_, s)| *s == Status::InSync), "{rows:?}");

    folders(&sys, "/Users/test/", "/Users/test/");
    let mut rows = standings(&sys);
    rows.retain(|(_, status)| *status != Status::InSync);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].0.contains("NSUserKeyEquivalents"), "{rows:?}");
}

#[test]
fn a_captured_home_folder_with_a_slash_is_written_as_older_versions_do() {
    let sys = setup_as("TestMac", &FOLDERS.replace("~/", "@k"));
    folders(&sys, "/Users/test/", "/Users/test/");
    let (ctx, mut state) = load(&sys);
    let options = || CaptureOptions::default().all(true).yes(true);
    for area in ["defaults", "apps"] {
        commands::capture_to(&ctx, &mut state, Some(area), None, options()).unwrap();
    }
    let text = text(&sys);
    assert_eq!(text.matches("\"~/\"").count(), 4, "{text}");
    assert_eq!(text.matches("\"/Users/test/\"").count(), 1, "{text}");
}

#[test]
fn a_set_home_folder_with_a_slash_is_in_step_with_the_mac() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    folders(&sys, "/Users/test/", "~/");
    let (ctx, mut state) = load(&sys);
    let setting = Setting {
        domain: "com.example.writer",
        key: "location",
        value: "/Users/test/",
        ty: None,
        host: false,
        app: None,
        app_domain: None,
        sha256: None,
    };
    heimr::edit::set(&ctx, &mut state, setting, None).unwrap();
    assert!(text(&sys).contains("location = \"~/\""), "{}", text(&sys));
    let rows = standings(&sys);
    assert!(rows.iter().all(|(_, s)| *s == Status::InSync), "{rows:?}");
}
