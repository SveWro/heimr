use crate::support::{
    area, capture_notes, child, dict, int, load, load_as, rerun, resolved, row_status, setup_as,
    text, TRIO,
};
use heimr::commands::{CaptureOptions, StatusOptions};
use heimr::ctx::Ctx;
use heimr::edit::DockPlace;
use heimr::edit::Setting;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::tomlutil::Layer;
use heimr::{commands, edit};
use plist::Value;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

fn set_two_agree_scenario() {
    let config = "[machine.Air]\nprofiles = [\"work\", \"dev\", \"home\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.work]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 3\n\n[profile.home.defaults.\"dev.t\"]\nk = 3\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "5"),
        Some("profile:work"),
    )
    .unwrap();
}

#[test]
fn set_two_agree_child() {
    if child() {
        set_two_agree_scenario();
    }
}

#[test]
fn set_note_names_a_layer_when_two_layers_agree() {
    let out = rerun!("set_two_agree_child");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("this key for this Mac"), "{text}");
    assert!(
        text.contains("profile:home"),
        "profile:home (the top layer, 3) decides; the note should name it:\n{text}"
    );
}

fn set_marker_scenario() {
    let config = "[machine.Air]\nprofiles = [\"work\", \"dev\", \"home\"]\n\n[machine.Air.defaults_reset]\n\"dev.t\" = [\"-k\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"home\"]\n\n[profile.work]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 3\n\n[profile.home.defaults.\"dev.t\"]\nk = 3\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "5"),
        Some("profile:work"),
    )
    .unwrap();
}

#[test]
fn set_marker_child() {
    if child() {
        set_marker_scenario();
    }
}

#[test]
fn set_note_does_not_name_a_cancel_marker_as_deciding() {
    let out = rerun!("set_marker_child");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let note = text
        .lines()
        .find(|l| l.contains("this key for this Mac"))
        .unwrap_or("")
        .to_string();
    assert!(
        !note.contains("machine:Air") && note.contains("profile:home"),
        "machine:Air only holds \"-k\", which changes nothing; profile:home (k = 3) decides. The note says:\n{note}"
    );
}

#[test]
fn set_explains_values_it_cannot_write() {
    use heimr::edit::parse_value;
    let arr = Value::Array(vec![int(1)]);
    let err = parse_value("x", None, Some(&arr)).expect_err("array");
    let msg = err.to_string();
    assert!(
        msg.contains("holds an array") && !msg.contains("--type"),
        "{msg}"
    );
    let err = parse_value("x", Some("strng"), None).expect_err("typo");
    assert!(err.to_string().contains("--type"), "{err}");
    assert_eq!(parse_value("-5", Some("int"), None).unwrap(), int(-5));
}

#[test]
fn a_decimal_comma_is_refused_and_leading_zeros_keep_a_decimal_as_text() {
    use heimr::edit::parse_value;
    let err = parse_value("-0,5", None, None).expect_err("comma");
    assert!(
        err.to_string().contains("write -0.5 for the number"),
        "{err}"
    );
    assert_eq!(
        parse_value("0,5", Some("string"), None).unwrap(),
        Value::String("0,5".into())
    );
    assert_eq!(
        parse_value("1,2,3", None, None).unwrap(),
        Value::String("1,2,3".into())
    );
    let err = parse_value("1,000", None, None).expect_err("thousands");
    assert!(
        err.to_string()
            .contains("1.000 for a decimal number or 1000 for a whole number"),
        "{err}"
    );
    let err = parse_value("1,000,000", None, None).expect_err("thousands");
    assert!(
        err.to_string().contains("write 1000000 for the number"),
        "{err}"
    );
    assert_eq!(
        parse_value("01.5", None, None).unwrap(),
        Value::String("01.5".into())
    );
    assert_eq!(parse_value("0.5", None, None).unwrap(), Value::Real(0.5));
    assert_eq!(
        parse_value("01.5", Some("float"), None).unwrap(),
        Value::Real(1.5)
    );
}

#[test]
fn negative_values_parse_and_json_is_refused_elsewhere() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .args([
            "--repo",
            "/nonexistent-heimr-repo",
            "--json",
            "set",
            "dev.heimr.test",
            "k",
            "-5",
            "--type",
            "int",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("--json is available for status and plan only"),
        "{err}"
    );
    assert!(!err.contains("unexpected argument"), "{err}");
}

#[test]
fn unset_removes_a_key_that_is_only_reset() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults_reset]\n\"dev.t\" = [\"k\"]\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        heimr::edit::unset(&ctx, "dev.t", "k", false, None).unwrap(),
        0
    );
    assert!(!text(&sys).contains("\"k\""), "{}", text(&sys));
}

#[test]
fn set_and_reset_edit_the_layer_that_wins() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"base\", \"work\"]\n\n[profile.base.defaults.\"dev.t\"]\nk = 1\n\n[profile.work.defaults.\"dev.t\"]\nk = 2\n");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "7"), None).unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[profile.work.defaults.\"dev.t\"]\nk = 7"),
        "{t}"
    );
    assert!(
        t.contains("[profile.base.defaults.\"dev.t\"]\nk = 1"),
        "{t}"
    );

    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Air.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "4"), None).unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.defaults.\"dev.t\"]\nk = 4"),
        "the reset in the machine layer decides, so the value goes there: {t}"
    );
    assert!(t.contains("[defaults.\"dev.t\"]\nk = 1"), "{t}");
}

#[test]
fn a_reset_replaces_an_unreset_marker() {
    use heimr::tomlutil::push_reset;
    let mut doc: DocumentMut =
        "[defaults_reset]\n\"dev.t\" = [\n  \"-k\",\n  \"j\", # keep this\n]\n"
            .parse()
            .unwrap();
    push_reset(&mut doc, &Layer::Shared, "dev.t", "k").unwrap();
    let t = doc.to_string();
    let list: Vec<&str> = doc["defaults_reset"]["dev.t"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(list, vec!["j", "k"], "{t}");
    assert!(t.contains("# keep this"), "{t}");
}

const DOMAIN: &str = "dev.heimr.test.absent";

fn cli(config: &str, args: &[&str]) -> (String, String) {
    let dir = std::env::temp_dir().join(format!(
        "heimr-cli-{}-{}",
        std::process::id(),
        args.join("-").replace(['/', ':', ' '], "_")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("heimr.toml"), config.replace("dev.t", DOMAIN)).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .args(["--repo", dir.to_str().unwrap(), "--machine", "Air"])
        .arg("--state")
        .arg(dir.join("state.json"))
        .args(args)
        .output()
        .unwrap();
    let text = std::fs::read_to_string(dir.join("heimr.toml")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        text,
    )
}

const UNRESET: &str = "\n[defaults.\"dev.t\"]\nk = 1\n\n[profile.work.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[profile.dev.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";

#[test]
fn an_absent_key_under_an_unreset_marker_is_reset_where_it_counts() {
    let config = format!("{TRIO}{UNRESET}");
    let sys = setup_as("Air", &config);
    assert_eq!(
        resolved(&sys, "Air", "dev.t", "k"),
        Some(toml::Value::Integer(1))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:1".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("defaults")
        .capture(&ctx, &mut doc, &[&rows[0].entry], None)
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    assert_eq!(
        rows[0].status,
        Status::InSync,
        "notes: {notes}\nconfig:\n{}",
        text(&sys)
    );
    assert_eq!(resolved(&sys, "Air", "dev.t", "k"), None, "{}", text(&sys));
}

#[test]
fn a_reset_that_does_not_reach_this_mac_says_so() {
    let (out, text) = cli(
        &format!("{TRIO}{UNRESET}"),
        &["reset", DOMAIN, "k", "--to", "profile:work"],
    );
    assert!(
        out.contains("so the reset does not reach it and it keeps 1"),
        "{out}"
    );
    assert!(!out.contains("deletes it"), "{out}");
    let c = heimr::config::Config::parse(&text).unwrap();
    let d = c.desired_for("Air").unwrap();
    assert_eq!(
        d.defaults
            .get(&(DOMAIN.to_string(), false))
            .and_then(|m| m.get("k")),
        Some(&toml::Value::Integer(1))
    );
}

#[test]
fn set_under_a_canceled_reset_needs_no_note() {
    let (out, text) = cli(
        &format!("{TRIO}{UNRESET}"),
        &["set", DOMAIN, "k", "5", "--to", "shared"],
    );
    assert!(!out.contains("this key for this Mac"), "{out}");
    let c = heimr::config::Config::parse(&text).unwrap();
    let d = c.desired_for("Air").unwrap();
    assert_eq!(
        d.defaults
            .get(&(DOMAIN.to_string(), false))
            .and_then(|m| m.get("k")),
        Some(&toml::Value::Integer(5))
    );
    let (out, _) = cli(
        &format!("{TRIO}\n[profile.dev.defaults.\"{DOMAIN}\"]\nk = 2\n"),
        &["set", DOMAIN, "k", "5", "--to", "profile:work"],
    );
    assert!(
        out.contains("profile:dev decides this key for this Mac, so it keeps 2"),
        "{out}"
    );
}

#[test]
fn a_reset_below_a_value_does_not_promise_a_deletion() {
    let (out, _) = cli(
        &format!("{TRIO}\n[profile.work.defaults.\"{DOMAIN}\"]\nk = 3\n"),
        &["reset", DOMAIN, "k", "--to", "shared"],
    );
    assert!(
        out.contains("profile:work decides this key for this Mac"),
        "{out}"
    );
    assert!(out.contains("keeps 3"), "{out}");
    assert!(!out.contains("deletes it"), "{out}");
}

#[test]
fn unset_with_app_names_the_app_in_its_conclusion() {
    let (out, text) = cli(
        "[machine.Air]\n\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\nk = 3\n",
        &["unset", "-", "k", "--app", "Foo"],
    );
    assert!(out.contains("Removed Foo k from shared."), "{out}");
    assert!(!text.contains("k = 3"), "{text}");
}

#[test]
fn a_dock_edit_below_a_deciding_layer_says_so_once() {
    let (out, text) = cli(
        "[machine.Air]\n\n[machine.Air.dock]\nleft = [\"/Applications/Safari.app\"]\n\n[dock]\nleft = [\"/Applications/Mail.app\"]\n",
        &["dock", "spacer", "--to", "shared"],
    );
    assert!(
        out.contains("machine:Air decides the left side of the Dock for this Mac"),
        "{out}"
    );
    assert_eq!(out.matches("machine:Air").count(), 1, "{out}");
    assert!(text.contains("\"spacer\""), "{text}");
}

#[test]
fn a_transparent_unreset_marker_never_hands_out_a_third_value() {
    let config = "[machine.Air]\nprofiles = [\"x\", \"work\"]\n\n[machine.Pro]\nprofiles = [\"base\", \"work\", \"home\"]\n\n[profile.x]\n\n[profile.base.defaults.\"dev.t\"]\nk = 3\n\n[profile.work.defaults.\"dev.t\"]\nk = 2\n\n[profile.home.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(2))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("x".into())),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:x"))
            .yes(true),
    )
    .unwrap();
    let pro = resolved(&sys, "Pro", "dev.t", "k");
    assert_eq!(
        pro,
        Some(toml::Value::Integer(2)),
        "Pro does not use profile:x; it had 2 from profile:work and now resolves {pro:?} (profile:base)\nnotes: {notes}\n{}",
        text(&sys)
    );
}

fn set_scenario() {
    let config = "[machine.Air]\nprofiles = [\"work\", \"dev\", \"home\"]\n\n[profile.work]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 3\n\n[profile.home.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "5"),
        Some("profile:work"),
    )
    .unwrap();
}

#[test]
fn set_scenario_child() {
    if child() {
        set_scenario();
    }
}

#[test]
fn set_note_names_only_the_deciding_layer() {
    let out = rerun!("set_scenario_child");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("this key for this Mac"), "{text}");
    assert!(
        !text.contains("profile:home"),
        "profile:home only cancels a reset that no layer below makes; profile:dev alone decides:\n{text}"
    );
}

#[test]
fn a_reset_that_another_mac_would_undo_is_refused() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\", \"work\"]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 2\n\n[profile.work.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(2))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:2".into());
    state.save(&sys).unwrap();
    let before = text(&sys);
    let err = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:dev"))
            .yes(true),
    )
    .expect_err("Pro would get a third value");
    assert!(err.to_string().contains("Pro would get 1"), "{err:#}");
    assert_eq!(text(&sys), before, "nothing was saved");
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(2))
    );
}

#[test]
fn a_transparent_unreset_marker_is_not_claimed_to_win() {
    let config = "[machine.Air]\nprofiles = [\"x\", \"dev\", \"home\"]\n\n[machine.Mini]\nprofiles = [\"home\"]\n\n[profile.x]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 2\n\n[profile.home.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("x".into())),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:x"))
            .yes(true),
    )
    .unwrap();
    let air = resolved(&sys, "Air", "dev.t", "k");
    assert!(
        !(air == Some(toml::Value::Integer(9)) && notes.contains("still wins on this Mac")),
        "Air resolves {air:?} (the captured value) but the notes say:\n{notes}\n{}",
        text(&sys)
    );
}

#[test]
fn unset_keeps_a_machine_known_by_its_subtable_only() {
    let sys = FakeSystem::new("Mini");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[machine.Mini.defaults.\"dev.test\"]\nk = 1\n",
    );
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Mini".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    heimr::edit::unset(&ctx, "dev.test", "k", false, None).unwrap();
    let t = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(t.contains("[machine.Mini]"), "{t}");
    assert!(Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Mini".into()),
        None
    )
    .is_ok());
}

#[test]
fn the_config_is_replaced_atomically() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.test", "k", "2"), None).unwrap();
    assert!(sys.file(Path::new("/repo/heimr.toml.tmp")).is_none());
    assert!(sys.file(Path::new("/state.json.tmp")).is_none());
    assert!(text(&sys).contains("k = 2"));
    assert!(sys
        .calls()
        .iter()
        .any(|c| c == "rename /repo/heimr.toml.tmp /repo/heimr.toml"));
}

#[test]
fn editing_another_macs_layer_leaves_this_macs_state_alone() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"dev.test\"]\nk = 40\n",
    );
    sys.set_plist("defaults export dev.test -", &dict(&[("k", int(64))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/k", "i:30".into());
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.test", "k", "128"),
        Some("machine:Mini"),
    )
    .unwrap();
    assert_eq!(state.get("defaults/dev.test/k"), Some("i:30"));
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        rows[0].status,
        heimr::model::Status::Conflict,
        "the conflict is still visible"
    );
    assert!(text(&sys).contains("[machine.Mini.defaults.\"dev.test\"]\nk = 128"));
}

#[test]
fn un_resetting_a_key_restores_the_shadowed_value() {
    let cfg = heimr::config::Config::parse("[machine.Air]\nprofiles = [\"dev\"]\n\n[profile.dev.defaults_reset]\n\"com.apple.dock\" = [\"tilesize\"]\n\n[machine.Air.defaults_reset]\n\"com.apple.dock\" = [\"-tilesize\"]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n").unwrap();
    let d = cfg.desired_for("Air").unwrap();
    assert_eq!(
        d.defaults[&("com.apple.dock".to_string(), false)]["tilesize"].as_integer(),
        Some(40)
    );
    assert!(d.defaults_reset.is_empty());
}

#[test]
fn set_unset_reset() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 33.0\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", Value::Real(33.0))]),
    );
    {
        sys.set_plist("defaults export dev.test -", &dict(&[]));
        sys.set_plist("defaults export com.apple.finder -", &dict(&[]));
        let (ctx, mut state) = load(&sys);
        edit::set(
            &ctx,
            &mut state,
            Setting::new("com.apple.dock", "tilesize", "40"),
            None,
        )
        .unwrap();
        assert!(
            text(&sys).contains("tilesize = 40.0"),
            "the Mac's float type wins: {}",
            text(&sys)
        );
        edit::set(
            &ctx,
            &mut state,
            Setting::new("dev.test", "answer", "42"),
            None,
        )
        .unwrap();
        edit::set(
            &ctx,
            &mut state,
            Setting::new("dev.test", "greeting", "hello").ty(Some("string")),
            None,
        )
        .unwrap();
        assert!(edit::set(
            &ctx,
            &mut state,
            Setting::new("dev.test", "bad", "x").ty(Some("int")),
            None
        )
        .is_err());
        edit::set(
            &ctx,
            &mut state,
            Setting::new("NSGlobalDomain", "com.apple.trackpad.scrollBehavior", "2").host(true),
            None,
        )
        .unwrap();
        edit::reset(
            &ctx,
            &mut state,
            "com.apple.finder",
            "FXPreferredViewStyle",
            None,
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(
        t.contains("[defaults.\"dev.test\"]\nanswer = 42\ngreeting = \"hello\""),
        "{t}"
    );
    assert!(
        t.contains("[defaults_host.NSGlobalDomain]\n\"com.apple.trackpad.scrollBehavior\" = 2"),
        "{t}"
    );
    assert!(
        t.contains("[defaults_reset]\n\"com.apple.finder\" = [\"FXPreferredViewStyle\"]"),
        "{t}"
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        row_status(&rows, "defaults/com.apple.dock/tilesize"),
        Status::Apply,
        "set remembers the Mac's old value"
    );
    assert_eq!(row_status(&rows, "defaults/dev.test/answer"), Status::Apply);
    assert_eq!(
        row_status(&rows, "defaults/com.apple.finder/FXPreferredViewStyle"),
        Status::InSync,
        "absent on the Mac already"
    );
    edit::unset(&ctx, "com.apple.dock", "tilesize", false, None).unwrap();
    assert!(!text(&sys).contains("tilesize"), "{}", text(&sys));
    assert_eq!(
        edit::unset(&ctx, "com.apple.dock", "nothing", false, None).unwrap(),
        4,
        "not found"
    );
}

fn row<'a>(rows: &'a [commands::Row], key: &str) -> &'a commands::Row {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

fn changed_key_mac() -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac.defaults.\"dev.t\"]\nk = 3\n\n[machine.Other]\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(3.into()))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(4.into()))]),
    );
    sys
}

#[test]
fn set_into_a_layer_that_does_not_decide_keeps_a_local_change() {
    let sys = changed_key_mac();
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "5"),
        Some("shared"),
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_ne!(row(&rows, "defaults/dev.t/k").status, Status::Apply);
}

#[test]
fn reset_into_a_layer_that_does_not_decide_keeps_a_local_change() {
    let sys = changed_key_mac();
    let (ctx, mut state) = load(&sys);
    heimr::edit::reset(&ctx, &mut state, "dev.t", "k", Some("shared")).unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_ne!(row(&rows, "defaults/dev.t/k").status, Status::Apply);
}

#[test]
fn set_app_value_into_a_layer_that_does_not_decide_keeps_a_local_change() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[machine.TestMac.apps.Foo.values]\nk = 3\n\n[machine.Other]\n\n[apps.Foo]\ndomain = \"dev.foo\"\n",
    );
    sys.set_plist(
        "defaults export dev.foo -",
        &dict(&[("k", Value::Integer(3.into()))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("apps"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist(
        "defaults export dev.foo -",
        &dict(&[("k", Value::Integer(4.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("Foo", "k", "5").app(Some("Foo")),
        Some("shared"),
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    assert_ne!(row(&rows, "apps/Foo/k").status, Status::Apply);
}

#[test]
fn dock_add_into_a_layer_that_does_not_decide_keeps_a_local_change() {
    use heimr::areas::dock::build_tile;
    let sys = setup_as("TestMac", 
        "[machine.TestMac.dock]\nleft = [\"/Applications/Safari.app\"]\n\n[machine.Other]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n",
    );
    for a in [
        "/Applications/Safari.app",
        "/Applications/Mail.app",
        "/Applications/Notes.app",
    ] {
        sys.add_dir(Path::new(a));
    }
    let tiles = |apps: &[&str]| {
        Value::Array(
            apps.iter()
                .map(|a| build_tile(a, false, &sys, Path::new("/Users/test")).unwrap())
                .collect(),
        )
    };
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", tiles(&["/Applications/Safari.app"])),
            ("persistent-others", Value::Array(vec![])),
        ]),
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
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            (
                "persistent-apps",
                tiles(&["/Applications/Safari.app", "/Applications/Mail.app"]),
            ),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Notes.app",
        DockPlace::default(),
        Some("shared"),
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_ne!(row(&rows, "dock/left").status, Status::Apply);
}

#[test]
fn set_refuses_a_change_another_mac_could_not_load() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac.apps.Foo]\ndomain = \"com.example.foo\"\n\n[machine.Other]\n",
    );
    sys.set_plist("defaults export com.example.foo -", &dict(&[]));
    let before = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let (ctx, mut state) = load(&sys);
    let err = heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("-", "level", "3").app(Some("Foo")),
        Some("shared"),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("Other"), "{err:#}");
    assert_eq!(
        sys.file_text(Path::new("/repo/heimr.toml")).unwrap(),
        before
    );
}

#[test]
fn set_keeps_the_type_already_in_the_repo() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.t\"]\nk = true\nr = 0.5\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "0"), None).unwrap();
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "r", "1"), None).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("k = false"), "{text}");
    assert!(text.contains("r = 1.0"), "{text}");
}

#[test]
fn set_with_the_same_value_as_the_deciding_layer_keeps_a_local_change() {
    let sys = changed_key_mac();
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "3"),
        Some("shared"),
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_ne!(row(&rows, "defaults/dev.t/k").status, Status::Apply);
}

#[test]
fn reset_under_a_layer_that_resets_too_keeps_a_local_change() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\ndefaults_reset = { \"dev.t\" = [\"k\"] }\n\n[machine.Other]\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(4.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::reset(&ctx, &mut state, "dev.t", "k", Some("shared")).unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_ne!(row(&rows, "defaults/dev.t/k").status, Status::Apply);
}

#[test]
fn set_app_value_equal_to_the_deciding_layer_keeps_a_local_change() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[machine.TestMac.apps.Foo.values]\nk = 3\n\n[machine.Other]\n\n[apps.Foo]\ndomain = \"dev.foo\"\n",
    );
    sys.set_plist(
        "defaults export dev.foo -",
        &dict(&[("k", Value::Integer(3.into()))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("apps"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist(
        "defaults export dev.foo -",
        &dict(&[("k", Value::Integer(4.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("Foo", "k", "3").app(Some("Foo")),
        Some("shared"),
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    assert_ne!(row(&rows, "apps/Foo/k").status, Status::Apply);
}

#[test]
fn set_still_works_when_another_mac_was_already_broken() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[machine.Other]\nprofiles = [\"gone\"]\n\n[defaults.\"dev.t\"]\nk = 1\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(1.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "2"), None).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("k = 2"), "{text}");
}

#[test]
fn set_for_another_mac_does_not_borrow_this_macs_type() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac.defaults.\"dev.t\"]\nk = true\n\n[machine.Other]\n\n[defaults.\"dev.t\"]\nk = 0.5\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "7"),
        Some("machine:Other"),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("k = 7"), "{text}");
}

#[test]
fn a_reset_canceled_on_this_mac_does_not_count_as_reaching_it() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\ndefaults_reset = { \"dev.t\" = [\"-k\"] }\n\n[machine.Other]\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(4.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::reset(&ctx, &mut state, "dev.t", "k", Some("shared")).unwrap();
    let (_, state) = load(&sys);
    assert_eq!(state.get("defaults/dev.t/k"), None);
}

#[test]
fn set_for_another_mac_does_not_borrow_the_type_this_mac_holds() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Other]\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Boolean(true))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "7"),
        Some("machine:Other"),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("k = 7"), "{text}");
}

#[test]
fn set_and_unset_find_an_app_that_only_another_mac_has() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[machine.Mini.apps.tool]\ndomain = \"dev.tool\"\n",
    );
    sys.set_plist("defaults export dev.tool -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    edit::set(
        &ctx,
        &mut state,
        Setting::new("tool", "size", "3")
            .ty(Some("int"))
            .app(Some("tool")),
        Some("machine:Mini"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("size = 3"), "{t}");
    let (ctx, _) = load(&sys);
    let err = edit::unset(&ctx, "dev.other", "size", false, Some("tool")).expect_err("domain");
    assert!(err.to_string().contains("is neither"), "{err}");
    let err = edit::set(
        &ctx,
        &mut state,
        Setting::new("nothing", "size", "3").app(Some("nothing")),
        None,
    )
    .expect_err("no such app");
    assert!(err.to_string().contains("no [apps.nothing]"), "{err}");
}

#[test]
fn unset_names_the_layer_that_holds_the_key_and_takes_one_layer() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"dev.t\"]\nboth = 1\n\n[machine.Air.defaults.\"dev.t\"]\nboth = 2\n\n[machine.Mini.defaults.\"dev.t\"]\nthere = 3\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(edit::unset(&ctx, "dev.t", "there", false, None).unwrap(), 4);
    assert!(text(&sys).contains("there = 3"));
    let what = |key| edit::Unsetting {
        domain: "dev.t",
        key,
        host: false,
        app: None,
    };
    assert_eq!(
        edit::unset_in(&ctx, what("there"), Some("machine:Mini")).unwrap(),
        0
    );
    assert!(!text(&sys).contains("there = 3"), "{}", text(&sys));
    let (ctx, _) = load(&sys);
    assert_eq!(edit::unset_in(&ctx, what("both"), Some("here")).unwrap(), 0);
    let t = text(&sys);
    assert!(t.contains("both = 1") && !t.contains("both = 2"), "{t}");
    let (ctx, _) = load(&sys);
    let err = edit::unset_in(&ctx, what("both"), Some("profile:nope")).expect_err("unknown");
    assert!(
        err.downcast_ref::<heimr::ui::WrongUse>().is_some(),
        "{err:?}"
    );
    assert_eq!(
        edit::unset_in(&ctx, what("both"), Some("machine:Mini")).unwrap(),
        4
    );
    assert!(text(&sys).contains("both = 1"));
}

#[test]
fn a_layer_name_close_to_a_known_one_is_refused() {
    let config = "[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\n\n[profile.dev]\n";
    let sys = setup_as("Air", config);
    let (ctx, mut state) = load_as(&sys, "Air");
    for to in ["machine:mini", "machine:Miin", "profile:dve", "profile:Dev"] {
        let err = edit::set(
            &ctx,
            &mut state,
            Setting::new("dev.t", "k", "5").ty(Some("int")),
            Some(to),
        )
        .unwrap_err();
        assert!(
            err.downcast_ref::<heimr::ui::WrongUse>().is_some(),
            "{to}: {err}"
        );
        assert!(err.to_string().contains("write the name as"), "{err}");
    }
    assert_eq!(text(&sys), config);
    edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "5").ty(Some("int")),
        Some("profile:work"),
    )
    .unwrap();
    assert!(text(&sys).contains("[profile.work"), "{}", text(&sys));
    assert_eq!(heimr::ctx::typo_distance("dve", "dev"), 1);
    assert_eq!(heimr::ctx::typo_distance("web", "dev"), 2);
}

#[test]
fn set_notes_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist("defaults export dock -", &dict(&[]));
    sys.set_output(
        "defaults domains",
        0,
        "com.apple.Terminal, com.apple.dock, com.apple.finder\n",
    );
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[("AppleInterfaceStyle", Value::String("Dark".into()))]),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    edit::set(
        &ctx,
        &mut state,
        Setting::new("dock", "autohide", "true"),
        None,
    )
    .unwrap();
    let style = Setting::new("NSGlobalDomain", "AppleInterfaceStyle", "Dark");
    edit::set(&ctx, &mut state, style, None).unwrap();
}

#[test]
fn set_says_when_the_mac_does_not_know_the_domain_or_another_area_has_the_key() {
    let out = rerun!("set_notes_scenario");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.contains("this Mac stores nothing under the domain dock; this Mac has com.apple.dock"),
        "{said}"
    );
    assert!(
        said.contains("AppleInterfaceStyle is the key behind [appearance] dark"),
        "{said}"
    );
    assert_eq!(
        said.matches("stores nothing under the domain").count(),
        1,
        "{said}"
    );
}

#[test]
fn a_number_with_leading_zeros_stays_text() {
    assert_eq!(
        edit::parse_value("007", None, None).unwrap(),
        Value::String("007".into())
    );
    assert_eq!(
        edit::parse_value("-07", None, None).unwrap(),
        Value::String("-07".into())
    );
    assert_eq!(
        edit::parse_value("42", None, None).unwrap(),
        Value::Integer(42.into())
    );
    assert_eq!(
        edit::parse_value("0", None, None).unwrap(),
        Value::Integer(0.into())
    );
    assert_eq!(
        edit::parse_value("007", Some("int"), None).unwrap(),
        Value::Integer(7.into())
    );
    assert_eq!(
        edit::parse_value("1.10", None, None).unwrap(),
        Value::Real(1.1)
    );
}

#[test]
fn a_missing_dock_anchor_is_not_found_and_a_bad_mode_or_duration_is_wrong_use() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n",
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    let place = DockPlace::default().after(Some("Missing"));
    let err = edit::dock_add(&ctx, &mut state, "/Applications/Mail.app", place, None).unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::NotFound>().is_some(), "{err}");
    let err = heimr::remote::parse_duration("8x").unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::WrongUse>().is_some(), "{err}");
    let err = heimr::remote::parse_duration("0h").unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::WrongUse>().is_some(), "{err}");
    let args = heimr::remote::AllowArgs {
        mode: "bogus".into(),
        keys: vec!["x".into()],
        areas: Vec::new(),
        until: None,
        poll: None,
    };
    let err = heimr::remote::allow(&ctx, args, "/bin/heimr").unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::WrongUse>().is_some(), "{err}");
}

#[test]
fn set_names_a_way_for_lists_and_tables_that_works() {
    let list = Value::Array(vec![int(1), int(2)]);
    let mut inner = plist::Dictionary::new();
    inner.insert("a".into(), int(1));
    for (held, empty) in [(list, "[]"), (Value::Dictionary(inner), "{}")] {
        let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\n");
        sys.set_plist("defaults export dev.t -", &dict(&[("k", held.clone())]));
        let (ctx, mut state) = load_as(&sys, "Air");
        let err = heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "7"), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(&format!("`k = {empty}`")), "{err}");
        assert!(err.contains("`heimr capture defaults dev.t/k`"), "{err}");
        assert!(!err.contains("`heimr set`"), "{err}");
        let config = format!("[machine.Air]\n\n[defaults.\"dev.t\"]\nk = {empty}\n");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        let (ctx, mut state) = load_as(&sys, "Air");
        let options = heimr::commands::CaptureOptions::default().yes(true);
        let (area, filter) = (Some("defaults"), Some("dev.t/k"));
        heimr::commands::capture_to(&ctx, &mut state, area, filter, options).unwrap();
        let (ctx, state) = load_as(&sys, "Air");
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        assert_eq!(row_status(&rows, "defaults/dev.t/k"), Status::InSync);
        assert!(!text(&sys).contains(&format!("k = {empty}")));
    }
}

#[test]
fn set_says_that_dates_need_the_whole_domain() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let date = Value::Date(std::time::SystemTime::UNIX_EPOCH.into());
    sys.set_plist("defaults export dev.t -", &dict(&[("k", date)]));
    let (ctx, mut state) = load_as(&sys, "Air");
    let err = heimr::edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "7"), None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("[defaults_whole]"), "{err}");
    assert!(!err.contains("heimr capture"), "{err}");
}
