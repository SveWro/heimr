use crate::support::{
    child, dict, int, load, printed, row_status, s, scenario, setup_as, text, xml, CHILD,
};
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

#[test]
fn record_writes_to_the_layer_that_defines_the_key_and_keeps_home_paths_short() {
    use std::io::Write;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            scenario!("record_scenario").as_str(),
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
    child.stdin.take().unwrap().write_all(b"all\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("OTHER-MODE None"), "{text}");
    assert!(text.contains("~/Work"), "{text}");
    assert!(!text.contains("/Users/test/Work\\\""), "{text}");
    assert!(text.contains("MODE InSync"), "{text}");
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
    let after = xml(&dict(&[("blob", Value::Data(vec![1, 2, 3]))]));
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
    let short = ctx.contract_value(url.clone());
    assert_eq!(short, Value::String("file://~/Documents/".into()));
    assert_eq!(ctx.expand_value(short), url);
    let other = Value::String("file:///Users/tester/x".into());
    assert_eq!(ctx.contract_value(other.clone()), other);
}

#[test]
fn capture_of_a_value_without_a_toml_form_is_not_a_success() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Data(vec![1, 2, 3]))]),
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
