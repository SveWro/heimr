use crate::support::{
    child, committed, copy_base, dict, dock_export, int, load, printed, row_status, s, setup_as,
    text, xml,
};
use heimr::agent::{self, Policy};
use heimr::areas::menubar::extra_path;
use heimr::areas::PutBack;
use heimr::commands::{self, ApplyOptions, CaptureOptions, PlanOptions, UndoOptions};
use heimr::ctx::Ctx;
use heimr::edit::{self, FileOptions};
use heimr::fake::FakeSystem;
use heimr::journal;
use heimr::model::{Entry, Status};
use heimr::precedence::other_names_known;
use heimr::state::State;
use heimr::system::{Output, System};
use heimr::ui::NotFound;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const FOLDER: &str = "/state.undo";

const EXPORT: &str = "defaults export dev.t -";

const VALUES: &str = "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\nnew = \"x\"\n";

fn mac(me: &str, config: &str) -> FakeSystem {
    let sys = setup_as(me, config);
    let none = r#"{"formulae":[],"casks":[]}"#;
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew info --json=v2 --installed", 0, none);
    sys
}

fn record(at: u32) -> PathBuf {
    Path::new(FOLDER).join(format!("{at:08}.json"))
}

fn records(sys: &FakeSystem) -> Vec<PathBuf> {
    sys.list_files(Path::new(FOLDER)).unwrap_or_default()
}

fn yes() -> UndoOptions {
    UndoOptions::default().yes(true)
}

fn apply(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap()
}

fn undo(sys: &FakeSystem, area: Option<&str>, filter: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    commands::undo(&ctx, &mut state, area, filter, yes()).unwrap()
}

fn status(sys: &FakeSystem, area: &str, key: &str) -> Status {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    row_status(&rows, key)
}

fn exported(sys: &FakeSystem, domain: &str) -> Dictionary {
    let out = sys
        .run("defaults", &["export", domain, "-"])
        .unwrap()
        .stdout;
    heimr::plistutil::parse_dict(&out)
}

fn values() -> FakeSystem {
    let sys = mac("Air", VALUES);
    sys.set_plist(EXPORT, &dict(&[("k", int(7)), ("other", int(3))]));
    sys
}

fn only(area: &str) -> String {
    let off: String = heimr::areas::AreaKind::ALL
        .iter()
        .filter(|a| a.name() != area)
        .map(|a| format!("{a} = false\n"))
        .collect();
    format!("[machine.Air]\n\n[manage]\n{off}\n")
}

#[test]
fn an_undone_setting_has_its_old_value_and_counts_as_changed_on_this_mac() {
    let sys = values();
    let before = exported(&sys, "dev.t");
    assert_eq!(apply(&sys), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t"), before);
    for key in ["defaults/dev.t/k", "defaults/dev.t/new"] {
        assert_eq!(status(&sys, "defaults", key), Status::Capture, "{key}");
    }
    assert!(
        journal::runs(&load(&sys).0).0.is_empty(),
        "{:?}",
        records(&sys)
    );
}

#[test]
fn neither_a_plain_apply_nor_the_agent_undoes_the_undo() {
    let sys = values();
    let config = format!("{VALUES}\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let before = exported(&sys, "dev.t");
    apply(&sys);
    undo(&sys, None, None);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        None,
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(exported(&sys, "dev.t"), before);
    let policy = Policy {
        allow: vec!["defaults".into()],
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(exported(&sys, "dev.t"), before);
}

#[test]
fn a_run_of_the_agent_can_be_undone_too() {
    let sys = values();
    let config = format!("{VALUES}\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let (ctx, mut state) = load(&sys);
    let policy = Policy {
        allow: vec!["defaults".into()],
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    state.set("defaults/dev.t/k", "i:7".into());
    state.save(&sys).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    let (runs, _) = journal::runs(&ctx);
    assert_eq!(runs[0].run.by, journal::Origin::Agent);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
}

#[test]
fn undoing_twice_goes_back_two_runs() {
    let sys = values();
    apply(&sys);
    let next = VALUES.replace("k = 1", "k = 2");
    sys.add_file(Path::new("/repo/heimr.toml"), next.as_bytes());
    apply(&sys);
    assert_eq!(records(&sys).len(), 2);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    assert_eq!(exported(&sys, "dev.t").get("new"), Some(&s("x")));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
    assert_eq!(exported(&sys, "dev.t").get("new"), None);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
}

fn set_k(sys: &FakeSystem, k: i64) {
    let config = VALUES.replace("k = 1", &format!("k = {k}"));
    let config = format!("{config}\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

fn agent_leaves(sys: &FakeSystem, k: i64) {
    let (ctx, mut state) = load(sys);
    let policy = Policy {
        allow: vec!["defaults".into()],
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(exported(sys, "dev.t").get("k"), Some(&int(k)));
}

fn cut_off(sys: &FakeSystem, at: u32) {
    let (ctx, _) = load(sys);
    let mut recorded = journal::runs(&ctx).0.remove(0);
    assert_eq!(recorded.path, record(at));
    recorded.run.ended = false;
    for change in &mut recorded.run.changes {
        change.after = None;
    }
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
}

const K: &str = "defaults/dev.t/k";

#[test]
fn an_entry_taken_back_twice_still_counts_as_changed_on_this_mac() {
    let sys = values();
    for k in [1, 2, 3] {
        set_k(&sys, k);
        apply(&sys);
    }
    for back in [2, 1, 7] {
        assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
        assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(back)));
        assert_eq!(status(&sys, "defaults", K), Status::Capture, "{back}");
        agent_leaves(&sys, back);
    }
}

#[test]
fn a_second_undo_that_fails_leaves_the_agent_nothing_to_write() {
    let sys = values();
    for k in [1, 2] {
        set_k(&sys, k);
        apply(&sys);
    }
    assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
    sys.set_output("defaults write dev.t k -int 7", 1, "");
    assert_eq!(undo(&sys, None, Some("dev.t/k")), 1);
    assert_eq!(status(&sys, "defaults", K), Status::Capture);
    agent_leaves(&sys, 1);
}

#[test]
fn undo_after_the_value_of_an_older_run_was_set_by_hand_counts_as_changed() {
    let sys = values();
    for k in [1, 2] {
        set_k(&sys, k);
        apply(&sys);
    }
    let mut now = exported(&sys, "dev.t");
    now.insert("k".into(), int(1));
    sys.set_plist(EXPORT, &Value::Dictionary(now));
    for back in [1, 7] {
        assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
        assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(back)));
    }
    assert_eq!(status(&sys, "defaults", K), Status::Capture);
}

#[test]
fn a_run_killed_before_its_state_was_saved_is_not_applied_again_after_undo() {
    for ended in [false, true] {
        let sys = values();
        let (_, mut state) = load(&sys);
        state.set(K, "i:7".into());
        state.save(&sys).unwrap();
        for (at, k) in [(1, 1), (2, 2)] {
            let state = sys.file_text(Path::new("/state.json")).unwrap();
            set_k(&sys, k);
            apply(&sys);
            if !ended {
                cut_off(&sys, at);
            }
            sys.add_file(Path::new("/state.json"), state.as_bytes());
        }
        for back in [1, 7] {
            assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
            assert_eq!(status(&sys, "defaults", K), Status::Capture, "{back}");
            agent_leaves(&sys, back);
        }
    }
}

#[test]
fn a_run_killed_while_it_wrote_an_entry_again_counts_as_changed_after_undo() {
    let sys = values();
    let (ctx, _) = load(&sys);
    let recording = journal::begin(&ctx, journal::Origin::Terminal);
    set_k(&sys, 1);
    apply(&sys);
    let state = sys.file_text(Path::new("/state.json")).unwrap();
    set_k(&sys, 2);
    apply(&sys);
    drop(recording);
    cut_off(&sys, 1);
    sys.add_file(Path::new("/state.json"), state.as_bytes());
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Capture);
    agent_leaves(&sys, 7);
}

#[test]
fn an_entry_written_twice_in_one_run_goes_back_to_the_value_before_it() {
    let sys = values();
    let (ctx, _) = load(&sys);
    let recording = journal::begin(&ctx, journal::Origin::Terminal);
    for k in [1, 2] {
        set_k(&sys, k);
        apply(&sys);
    }
    drop(recording);
    assert_eq!(records(&sys).len(), 1);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
}

#[test]
fn a_value_macos_did_not_take_back_is_still_there_to_undo() {
    let sys = values();
    apply(&sys);
    let stuck = sys.run("defaults", &["export", "dev.t", "-"]).unwrap();
    sys.set_program("defaults", move |args| match args {
        ["export", "dev.t", "-"] => stuck.clone(),
        _ => Output::default(),
    });
    assert_eq!(undo(&sys, None, Some("dev.t/k")), 1);
    let (runs, _) = journal::runs(&load(&sys).0);
    let left: Vec<&str> = runs[0].run.changes.iter().map(|c| c.key.as_str()).collect();
    assert!(left.contains(&K), "{left:?}");
}

#[test]
fn undo_after_the_state_file_was_deleted_counts_as_changed() {
    let sys = values();
    set_k(&sys, 1);
    apply(&sys);
    sys.remove(Path::new("/state.json")).unwrap();
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Capture);
}

#[test]
fn undo_after_the_repository_moved_on_is_left_to_the_user() {
    let sys = values();
    set_k(&sys, 1);
    apply(&sys);
    set_k(&sys, 2);
    assert_eq!(status(&sys, "defaults", K), Status::Apply);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    agent_leaves(&sys, 7);
}

fn moving(sys: &FakeSystem, rest: &str) {
    let config = format!(
        "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\", \"apps\", \"appearance\"]\n\n{rest}"
    );
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

fn agent_runs(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let policy = Policy {
        allow: vec!["defaults".into(), "apps".into(), "appearance".into()],
        domains: vec!["dev.*".into(), "NSGlobalDomain".into()],
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
}

fn standing_in(sys: &FakeSystem, section: &str, k: i64) {
    let rest = match section {
        "single" => format!("[defaults.\"dev.t\"]\nk = {k}\n"),
        "whole" => "[defaults_whole]\n\"dev.t\" = \"files/t.plist\"\n".into(),
        app => format!("[apps.{app}]\ndomain = \"dev.t\"\n\n[apps.{app}.values]\nk = {k}\n"),
    };
    sys.add_file(
        Path::new("/repo/files/t.plist"),
        &xml(&dict(&[("k", int(k))])),
    );
    moving(sys, &rest);
}

fn undo_without_config(sys: &FakeSystem) -> i32 {
    let (repo, state) = (PathBuf::from("/repo"), PathBuf::from("/state.json"));
    let ctx = Ctx::without_config(sys, Some(repo), Some("Air".into()), Some(state)).unwrap();
    let mut state = State::load(sys, &ctx.state_path).unwrap();
    commands::undo(&ctx, &mut state, None, None, yes()).unwrap()
}

fn capture(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    commands::capture(&ctx, &mut state, None, None, false).unwrap();
}

#[test]
fn undo_counts_for_the_section_the_setting_moved_to() {
    let moves = [
        ("T", "single", "apps/T/k"),
        ("T", "U", "apps/T/k"),
        ("single", "whole", K),
        ("whole", "single", "defaults/whole:dev.t"),
    ];
    let orders = [
        ("undone first", Status::New),
        ("pulled first", Status::Conflict),
        ("damaged", Status::Conflict),
    ];
    for (from, to, key) in moves {
        for (order, expected) in orders {
            let sys = mac("Air", VALUES);
            sys.set_plist(EXPORT, &dict(&[("k", int(1))]));
            standing_in(&sys, from, 1);
            agent_runs(&sys);
            standing_in(&sys, to, 2);
            apply(&sys);
            match order {
                "pulled first" => standing_in(&sys, from, 0),
                "damaged" => sys.add_file(Path::new("/repo/heimr.toml"), b"[machine"),
                _ => {}
            }
            let done = if order == "damaged" {
                undo_without_config(&sys)
            } else {
                undo(&sys, None, None)
            };
            assert_eq!(done, 0);
            standing_in(&sys, from, 0);
            let area = key.split('/').next().unwrap();
            assert_eq!(status(&sys, area, key), expected, "{from} {to} {order}");
            agent_runs(&sys);
            let now = exported(&sys, "dev.t");
            assert_eq!(now.get("k"), Some(&int(1)), "{from} {to} {order}");
        }
    }
}

#[test]
fn undo_of_a_whole_domain_counts_only_for_the_keys_it_changed() {
    let single = |k: i64, other: i64| format!("[defaults.\"dev.t\"]\nk = {k}\nother = {other}\n");
    let sys = mac("Air", VALUES);
    sys.set_plist(EXPORT, &dict(&[("k", int(1)), ("other", int(1))]));
    moving(&sys, &single(1, 1));
    agent_runs(&sys);
    let file = xml(&dict(&[("k", int(2)), ("other", int(1))]));
    sys.add_file(Path::new("/repo/files/t.plist"), &file);
    moving(&sys, "[defaults_whole]\n\"dev.t\" = \"files/t.plist\"\n");
    apply(&sys);
    moving(&sys, &single(0, 5));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    assert_eq!(
        status(&sys, "defaults", "defaults/dev.t/other"),
        Status::Apply
    );
}

#[test]
fn undo_counts_for_a_dock_side_and_a_menu_extra_moved_to_defaults() {
    let clock = s(&extra_path("Clock"));
    let folder = "[dock]\nright = [\"~/Downloads\"]\n";
    let cases = [
        (
            "com.apple.dock",
            "persistent-others",
            "[dock]\nright = []\n",
            folder,
            "dock/right",
        ),
        (
            "com.apple.systemuiserver",
            "menuExtras",
            "[menubar]\nshow_extras = [\"Clock\"]\n",
            "[menubar]\nhide_extras = [\"Clock\"]\n",
            "menubar/extra/Clock",
        ),
    ];
    for (domain, list, first, back, key) in cases {
        for pulled_first in [false, true] {
            let sys = mac("Air", VALUES);
            sys.add_dir(Path::new("/Users/test/Downloads"));
            let had = match list {
                "menuExtras" => vec![clock.clone()],
                _ => Vec::new(),
            };
            let export = format!("defaults export {domain} -");
            sys.set_plist(&export, &dict(&[(list, Value::Array(had))]));
            moving(&sys, first);
            apply(&sys);
            moving(
                &sys,
                &format!("[defaults.\"{domain}\"]\n{list} = [\"x\"]\n"),
            );
            apply(&sys);
            if pulled_first {
                moving(&sys, back);
            }
            assert_eq!(undo(&sys, None, None), 0);
            moving(&sys, back);
            let area = key.split('/').next().unwrap();
            let expected = if pulled_first {
                Status::Conflict
            } else {
                Status::New
            };
            assert_eq!(status(&sys, area, key), expected, "{key} {pulled_first}");
        }
    }
}

#[test]
fn undo_of_one_menu_extra_leaves_the_others_alone() {
    let sys = mac("Air", VALUES);
    sys.add_dir(Path::new(&extra_path("Clock")));
    let both = Value::Array(vec![s(&extra_path("Clock")), s(&extra_path("Volume"))]);
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", both)]),
    );
    moving(&sys, "[menubar]\nshow_extras = [\"Clock\", \"Volume\"]\n");
    agent_runs(&sys);
    moving(
        &sys,
        "[menubar]\nshow_extras = [\"Volume\"]\nhide_extras = [\"Clock\"]\n",
    );
    apply(&sys);
    moving(&sys, "[menubar]\nhide_extras = [\"Clock\", \"Volume\"]\n");
    assert_eq!(undo(&sys, None, None), 0);
    let extra = |name: &str| status(&sys, "menubar", &format!("menubar/extra/{name}"));
    assert_eq!(extra("Clock"), Status::Capture);
    assert_eq!(extra("Volume"), Status::Apply);
}

#[test]
fn undo_of_the_list_of_terminal_profiles_counts_for_each_of_them() {
    let sys = mac("Air", VALUES);
    let (ctx, mut state) = load(&sys);
    let profiles = ["terminal/profile/Day", "terminal/profile/Night"];
    let list = "defaults/com.apple.Terminal/Window Settings";
    for key in profiles.iter().chain(&[list]) {
        state.set(key, "x".into());
    }
    let others = |key: &str| {
        let id = journal::id_of(key).unwrap();
        let put = PutBack {
            entry: Entry {
                id,
                label: String::new(),
                display: None,
                repo: None,
                mac: None,
                needs_root: false,
                note: None,
                unreadable: None,
                versions: None,
            },
            old: None,
            keys: Vec::new(),
            app: None,
        };
        other_names_known(&ctx.desired, &state, &put)
    };
    assert_eq!(others(list), profiles);
    assert_eq!(others(profiles[0]), [list]);
}

#[test]
fn undo_forgets_only_unlisted_settings_it_can_judge() {
    let (package, dock, look) = ("packages/brew/jq", "dock/left", "appearance/scrollbars");
    let config = format!("{VALUES}\n[manage]\ndock = false\n");
    for owner in [None, Some("Mini")] {
        let sys = mac("Air", &config);
        sys.set_plist(EXPORT, &dict(&[("k", int(7)), ("new", s("x"))]));
        apply(&sys);
        let path = Path::new("/state.json");
        let mut saved: serde_json::Value =
            serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
        for key in [package, dock, look] {
            saved["entries"][key] = serde_json::json!({ "value": "x", "at": 1 });
        }
        saved["machine"] = owner.into();
        sys.add_file(path, saved.to_string().as_bytes());
        assert_eq!(undo(&sys, None, None), 0);
        let (_, state) = load(&sys);
        assert!(state.knows(package) && state.knows(dock), "{owner:?}");
        assert_eq!(state.knows(look), owner.is_some());
    }
}

#[test]
fn a_settled_undo_leaves_no_mark_on_a_section_the_setting_left() {
    for based in [false, true] {
        let sys = mac("Air", VALUES);
        sys.set_plist(EXPORT, &dict(&[("k", int(1))]));
        if based {
            copy_base(&sys, "[appearance]\nscrollbars = \"Always\"\n");
        }
        standing_in(&sys, "T", 1);
        agent_runs(&sys);
        standing_in(&sys, "single", 2);
        apply(&sys);
        assert_eq!(undo(&sys, None, None), 0);
        capture(&sys);
        agent_runs(&sys);
        assert_eq!(status(&sys, "defaults", K), Status::InSync);
        let (_, state) = load(&sys);
        assert_eq!(state.taken_back("apps/T/k"), None);
        standing_in(&sys, "T", 3);
        let (expected, k) = if based {
            (Status::Apply, 3)
        } else {
            (Status::New, 1)
        };
        assert_eq!(status(&sys, "apps", "apps/T/k"), expected);
        agent_runs(&sys);
        assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(k)));
    }
}

#[test]
fn undo_of_a_program_value_counts_after_the_program_left_the_repository() {
    let sys = mac("Air", VALUES);
    sys.set_plist(EXPORT, &dict(&[("k", int(1))]));
    sys.set_plist("defaults export dev.o -", &dict(&[("k", int(1))]));
    moving(
        &sys,
        "[defaults.\"dev.t\"]\nk = 1\n\n[defaults.\"dev.o\"]\nk = 1\n",
    );
    agent_runs(&sys);
    let app =
        "[apps.T]\ndomain = \"dev.t\"\n\n[apps.T.values]\nk = 2\n\n[defaults.\"dev.o\"]\nk = 1\n";
    moving(&sys, app);
    apply(&sys);
    moving(
        &sys,
        "[defaults.\"dev.t\"]\nk = 0\n\n[defaults.\"dev.o\"]\nk = 0\n",
    );
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    assert_eq!(status(&sys, "defaults", "defaults/dev.o/k"), Status::Apply);
    agent_runs(&sys);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
}

#[test]
fn an_undone_look_stays_when_the_setting_moves_back_to_appearance() {
    let sys = mac("Air", VALUES);
    let export = "defaults export NSGlobalDomain -";
    sys.set_plist(export, &dict(&[("AppleShowScrollBars", s("Always"))]));
    moving(&sys, "[appearance]\nscrollbars = \"Always\"\n");
    agent_runs(&sys);
    moving(
        &sys,
        "[defaults.NSGlobalDomain]\nAppleShowScrollBars = \"WhenScrolling\"\n",
    );
    apply(&sys);
    assert_eq!(undo(&sys, None, None), 0);
    let (ctx, mut state) = load(&sys);
    commands::settle(&ctx, &mut state, None).unwrap();
    moving(&sys, "[appearance]\nscrollbars = \"Automatic\"\n");
    assert_eq!(
        status(&sys, "appearance", "appearance/scrollbars"),
        Status::New
    );
    agent_runs(&sys);
    let now = exported(&sys, "NSGlobalDomain");
    assert_eq!(now.get("AppleShowScrollBars"), Some(&s("Always")));
}

fn set_mac_k(sys: &FakeSystem, k: i64) {
    let mut now = exported(sys, "dev.t");
    now.insert("k".into(), int(k));
    sys.set_plist(EXPORT, &Value::Dictionary(now));
}

fn plain_apply_leaves(sys: &FakeSystem, k: i64) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(exported(sys, "dev.t").get("k"), Some(&int(k)));
}

fn undone_to_the_value_the_state_holds() -> FakeSystem {
    let sys = values();
    for k in [1, 7] {
        set_k(&sys, k);
        apply(&sys);
    }
    set_k(&sys, 9);
    for back in [1, 7] {
        assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
        assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(back)));
        assert_eq!(status(&sys, "defaults", K), Status::Conflict, "{back}");
        plain_apply_leaves(&sys, back);
        agent_leaves(&sys, back);
    }
    sys
}

#[test]
fn a_value_the_state_holds_already_waits_for_the_user_after_undo() {
    let sys = undone_to_the_value_the_state_holds();
    let (ctx, state) = load(&sys);
    let log = agent::log_dir(&ctx).join("agent.log");
    let log = sys.file_text(&log).unwrap();
    let line = log.lines().last().unwrap();
    assert!(line.contains(" apply 0 capture 0 conflict 1 "), "{line}");
    assert_eq!(state.get(K), Some("i:7"));
    assert_eq!(state.taken_back(K), Some("i:1"));
    set_k(&sys, 1);
    assert_eq!(status(&sys, "defaults", K), Status::Capture);
    agent_leaves(&sys, 7);
}

#[test]
fn a_single_undo_to_the_value_the_state_holds_waits_for_the_user() {
    let sys = values();
    set_k(&sys, 1);
    apply(&sys);
    set_k(&sys, 7);
    set_mac_k(&sys, 7);
    agent_leaves(&sys, 7);
    set_mac_k(&sys, 1);
    set_k(&sys, 9);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    plain_apply_leaves(&sys, 7);
    agent_leaves(&sys, 7);
}

#[test]
fn an_earlier_value_that_was_set_by_hand_waits_too_once_undo_saw_it() {
    let sys = values();
    set_k(&sys, 1);
    apply(&sys);
    set_k(&sys, 7);
    set_mac_k(&sys, 7);
    agent_leaves(&sys, 7);
    set_k(&sys, 9);
    assert_eq!(status(&sys, "defaults", K), Status::Apply);
    assert_eq!(undo(&sys, None, Some("dev.t/k")), 0);
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    agent_leaves(&sys, 7);
}

#[test]
fn an_entry_taken_back_follows_the_repository_again_once_it_is_settled() {
    for settle in ["apply", "capture", "by hand", "repo"] {
        let sys = undone_to_the_value_the_state_holds();
        let (ctx, mut state) = load(&sys);
        let name = Some("dev.t/k");
        let options = ApplyOptions::default().yes(true);
        match settle {
            "apply" => {
                commands::apply(&ctx, &mut state, Some("defaults"), name, options).unwrap();
                assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(9)));
            }
            "capture" => {
                commands::capture(&ctx, &mut state, Some("defaults"), name, true).unwrap();
                assert!(text(&sys).contains("k = 7"), "{}", text(&sys));
            }
            "by hand" => set_mac_k(&sys, 9),
            _ => set_k(&sys, 7),
        }
        let (ctx, mut state) = load(&sys);
        commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
        assert_eq!(status(&sys, "defaults", K), Status::InSync, "{settle}");
        assert_eq!(load(&sys).1.taken_back(K), None, "{settle}");
        let saved = sys.file_text(Path::new("/state.json")).unwrap();
        assert!(!saved.contains("taken_back"), "{settle}: {saved}");
        set_k(&sys, 5);
        assert_eq!(status(&sys, "defaults", K), Status::Apply, "{settle}");
        agent_leaves(&sys, 5);
    }
}

#[test]
fn a_dotfile_the_state_holds_already_waits_for_the_user_after_undo() {
    let sys = mac("Air", &only("files"));
    let (repo, file) = ("/repo/files/home/.rc", Path::new("/Users/test/.rc"));
    sys.add_file_mode(file, b"zero\n", 0o600);
    for text in ["one\n", "zero\n"] {
        sys.add_file(Path::new(repo), text.as_bytes());
        assert_eq!(apply(&sys), 0);
    }
    sys.add_file(Path::new(repo), b"two\n");
    for back in ["one\n", "zero\n"] {
        assert_eq!(undo(&sys, None, None), 0);
        assert_eq!(sys.file_text(file).unwrap(), back);
        assert_eq!(status(&sys, "files", "files/.rc"), Status::Conflict);
    }
}

#[test]
fn an_undo_that_was_interrupted_does_not_go_on_to_the_older_run() {
    let sys = values();
    for k in [1, 2] {
        set_k(&sys, k);
        apply(&sys);
    }
    set_mac_k(&sys, 1);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    assert_eq!(records(&sys), [PathBuf::from("00000001.json")]);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
}

fn back_by_hand() -> FakeSystem {
    let sys = values();
    for k in [1, 2] {
        set_k(&sys, k);
        apply(&sys);
    }
    set_mac_k(&sys, 1);
    sys
}

#[test]
fn already_back_scenario() {
    if !child() {
        return;
    }
    undo(&back_by_hand(), None, Some("dev.t/k"));
    println!("-- asks");
    let sys = back_by_hand();
    let (ctx, mut state) = load(&sys);
    sys.set_answers(&["n"]);
    commands::undo(&ctx, &mut state, None, None, UndoOptions::default()).unwrap();
}

#[test]
fn undo_says_that_a_newer_run_is_back_already() {
    let out = printed!("already_back_scenario");
    let said = |what: &str| assert!(out.contains(what), "{what}: {out}");
    said("because this Mac has its earlier values already");
    said("heimr undo dev.t/k");
    said("Nothing to undo; this Mac already has the earlier values.");
    assert_eq!(
        out.matches("back to").count() + out.matches("BACK TO").count(),
        1
    );
    said("is already taken back");
    said("Nothing done.");
}

#[test]
fn a_partly_undone_run_keeps_the_rest() {
    let sys = values();
    apply(&sys);
    assert_eq!(undo(&sys, Some("defaults"), Some("dev.t/k")), 0);
    let now = exported(&sys, "dev.t");
    assert_eq!(
        (now.get("k"), now.get("new")),
        (Some(&int(7)), Some(&s("x")))
    );
    let (ctx, _) = load(&sys);
    let (runs, _) = journal::runs(&ctx);
    assert_eq!((runs[0].run.changes.len(), runs[0].run.undone), (1, 1));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("new"), None);
}

#[test]
fn a_value_changed_after_the_run_stays() {
    let sys = values();
    apply(&sys);
    let mut now = exported(&sys, "dev.t");
    now.insert("k".into(), int(99));
    sys.set_plist(EXPORT, &Value::Dictionary(now));
    assert_eq!(undo(&sys, None, None), 0);
    let now = exported(&sys, "dev.t");
    assert_eq!((now.get("k"), now.get("new")), (Some(&int(99)), None));
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(99)));
}

#[test]
fn a_value_changed_while_the_question_waits_stays() {
    let sys = values();
    apply(&sys);
    let reads = sys.calls().iter().filter(|c| *c == EXPORT).count();
    assert!(reads > 0);
    let written = xml(&dict(&[("k", int(1)), ("new", s("x"))]));
    let moved = xml(&dict(&[("k", int(50)), ("new", s("x"))]));
    sys.set_outputs_in_order(EXPORT, &[(0, written), (0, moved)]);
    let (ctx, mut state) = load(&sys);
    let code = commands::undo(&ctx, &mut state, None, Some("dev.t/k"), yes()).unwrap();
    assert_eq!(code, 1);
    assert!(
        !sys.called("defaults write dev.t k -int 7"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_run_that_was_killed_halfway_can_be_undone() {
    let sys = values();
    apply(&sys);
    let (ctx, _) = load(&sys);
    let (mut runs, _) = journal::runs(&ctx);
    let mut run = runs.remove(0).run;
    run.ended = false;
    for change in &mut run.changes {
        change.after = None;
    }
    let mut now = exported(&sys, "dev.t");
    now.remove("new");
    sys.set_plist(EXPORT, &Value::Dictionary(now));
    journal::save(&ctx, &record(1), &run).unwrap();
    sys.remove(Path::new("/state.json")).unwrap();
    assert_eq!(undo(&sys, None, None), 0);
    let now = exported(&sys, "dev.t");
    assert_eq!((now.get("k"), now.get("new")), (Some(&int(7)), None));
    assert_eq!(
        status(&sys, "defaults", "defaults/dev.t/k"),
        Status::Capture
    );
}

#[test]
fn the_old_value_is_on_disk_before_the_new_one_is_written() {
    let sys = values();
    apply(&sys);
    let calls = sys.calls();
    let at = |start: &str| calls.iter().position(|c| c.starts_with(start)).unwrap();
    let saved = format!("write {}", record(1).display());
    assert!(at(&saved) < at("defaults write dev.t"), "{calls:?}");
    assert_eq!(sys.mode_of(&record(1)), Some(0o600));
    assert!(sys.called("mkdir -p -m 700 /state.undo"), "{calls:?}");
}

#[test]
fn an_open_folder_of_records_is_closed_to_others() {
    let sys = values();
    sys.set_attributes(Path::new(FOLDER), 0o755, 20);
    sys.add_dir(Path::new(FOLDER));
    apply(&sys);
    assert!(sys.called("chmod 700 /state.undo"), "{:?}", sys.calls());
}

#[test]
fn a_run_that_changes_nothing_leaves_no_record() {
    let sys = values();
    apply(&sys);
    apply(&sys);
    assert_eq!(records(&sys).len(), 1);
}

#[test]
fn only_the_newest_ten_runs_are_kept() {
    let sys = values();
    for k in 10..23 {
        let next = VALUES.replace("k = 1", &format!("k = {k}"));
        sys.add_file(Path::new("/repo/heimr.toml"), next.as_bytes());
        apply(&sys);
    }
    let kept = records(&sys);
    assert_eq!(kept.len(), journal::RUNS);
    assert_eq!(kept[0], Path::new("00000004.json"));
    assert_eq!(kept[9], Path::new("00000013.json"));
}

#[test]
fn a_linked_folder_of_records_is_never_written_or_followed() {
    let sys = values();
    sys.add_dir(Path::new("/elsewhere"));
    sys.add_dir_link(Path::new(FOLDER), Path::new("/elsewhere"));
    assert_eq!(apply(&sys), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    assert!(sys.list_files(Path::new("/elsewhere")).unwrap().is_empty());
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
}

#[test]
fn damaged_records_stop_neither_apply_nor_status_nor_an_older_undo() {
    let sys = values();
    apply(&sys);
    sys.add_file(&record(2), b"{\"heimr\":1,\"changes\":");
    let good = sys.file_text(&record(1)).unwrap();
    let newer = good.replacen("\"heimr\":1", "\"heimr\":99", 1);
    assert_ne!(newer, good);
    sys.add_file(&record(3), newer.as_bytes());
    sys.add_symlink(&record(4), good.as_bytes());
    let padded = good.clone() + &" ".repeat(16 * 1024 * 1024);
    sys.add_file(&record(5), padded.as_bytes());
    sys.add_file(&Path::new(FOLDER).join("../state.json.bak"), b"x");
    let (ctx, _) = load(&sys);
    let (good, bad) = journal::runs(&ctx);
    assert_eq!((good.len(), bad.len()), (1, 4));
    let next = VALUES.replace("k = 1", "k = 2");
    sys.add_file(Path::new("/repo/heimr.toml"), next.as_bytes());
    assert_eq!(apply(&sys), 0);
    assert!(sys.file(&record(6)).is_some());
    assert_eq!(status(&sys, "defaults", "defaults/dev.t/k"), Status::InSync);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
}

#[test]
fn a_record_that_names_paths_outside_home_changes_nothing() {
    let sys = mac("Air", "[machine.Air]\n");
    let file = heimr::plistutil::to_xml(&dict(&[
        ("data", Value::Data(b"evil".to_vec())),
        ("mode", int(0o644)),
    ]))
    .unwrap();
    let file = String::from_utf8(file).unwrap();
    let keys = [
        "files/../../etc/hosts",
        "files//etc/hosts",
        "files/.git/config",
        "defaults/-currentHost/k",
        "defaults/~/Library/x",
        "menubar/extra/../x",
        "nothing/here",
        "files",
    ];
    let honest = "/Users/test/.honest";
    sys.add_file_mode(Path::new(honest), b"now\n", 0o644);
    sys.add_file(Path::new("/repo/files/home/.honest"), b"now\n");
    let (ctx, _) = load(&sys);
    let id = heimr::model::EntryId::File(".honest".into());
    let there = journal::Look::new(&ctx).at(&id, None).unwrap();
    let after = journal::mark(&ctx, &id, there.as_ref(), &[]);
    let mut changes: Vec<serde_json::Value> = keys
        .iter()
        .map(|key| {
            serde_json::json!({
                "key": key, "label": key, "wanted": "<absent>", "expected": "absent",
                "before": {"value": file}, "after": "absent"
            })
        })
        .collect();
    changes.push(serde_json::json!({
        "key": "files/.honest", "label": "~/.honest", "wanted": "x", "expected": "x",
        "before": {"value": file}, "after": after
    }));
    let run = serde_json::json!({"heimr": 1, "at": 1, "by": "terminal", "changes": changes});
    sys.add_file(&record(1), run.to_string().as_bytes());
    undo(&sys, Some("files"), None);
    assert_eq!(sys.file(Path::new(honest)).unwrap(), b"evil");
    undo(&sys, None, None);
    assert_eq!(sys.file(Path::new("/etc/hosts")), None);
    assert_eq!(sys.file(Path::new("/Users/test/.git/config")), None);
    for call in sys.calls() {
        assert!(!call.starts_with("remove "), "{call}");
        assert!(!call.starts_with("defaults write"), "{call}");
        assert!(!call.starts_with("defaults import"), "{call}");
        assert!(!call.contains("etc/hosts"), "{call}");
    }
}

#[test]
fn a_dotfile_comes_back_with_its_bytes_and_mode_and_a_new_one_goes() {
    let sys = mac(
        "Air",
        &format!(
            "{}[files]\nmode = {{ \".tool\" = \"644\" }}\n",
            only("files")
        ),
    );
    let at = |rel: &str| Path::new("/Users/test").join(rel);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo\n");
    sys.add_file(Path::new("/repo/files/home/.tool"), b"repo\n");
    sys.add_file(Path::new("/repo/files/home/.new"), b"repo\n");
    sys.add_file_mode(&at(".zshrc"), b"m\xff\0ine\n", 0o640);
    sys.add_file_mode(&at(".tool"), b"tool\n", 0o600);
    assert_eq!(apply(&sys), 0);
    assert_eq!(sys.mode_of(&at(".tool")), Some(0o644));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(sys.file(&at(".zshrc")).unwrap(), b"m\xff\0ine\n");
    assert_eq!(sys.mode_of(&at(".zshrc")), Some(0o640));
    assert_eq!(sys.file(&at(".tool")).unwrap(), b"tool\n");
    assert_eq!(sys.mode_of(&at(".tool")), Some(0o600));
    assert_eq!(sys.file(&at(".new")), None);
    for rel in [".zshrc", ".tool", ".new"] {
        let key = format!("files/{rel}");
        assert_eq!(status(&sys, "files", &key), Status::Capture, "{rel}");
    }
}

const RC: &str = "/Users/test/.rc";
const RC_COPY: &str = "/repo/files/home/.rc";

fn applied_rc(mine: Option<&[u8]>) -> FakeSystem {
    let sys = mac("Air", &only("files"));
    if let Some(mine) = mine {
        sys.add_file(Path::new(RC), mine);
    }
    sys.add_file(Path::new(RC_COPY), b"repo\n");
    assert_eq!(apply(&sys), 0);
    sys
}

const OF_THE_COPY: &str = "/usr/bin/trash -s /tmp/heimr-undo/.rc";

fn in_the_trash(sys: &FakeSystem, mine: Option<&[u8]>) -> bool {
    let moved = sys.called(&format!("/usr/bin/trash -s {RC}"));
    let copied = sys.called(OF_THE_COPY);
    assert!(!(if mine.is_some() { moved } else { copied }), "{mine:?}");
    assert!(!sys.exists(Path::new("/tmp/heimr-undo")));
    moved || copied
}

#[test]
fn a_file_the_repository_no_longer_has_goes_to_the_trash_when_undone() {
    for mine in [None, Some(&b"mine\n"[..])] {
        let sys = applied_rc(mine);
        let (ctx, mut state) = load(&sys);
        assert_eq!(
            edit::files_remove(&ctx, &mut state, "~/.rc", None).unwrap(),
            0
        );
        assert!(!sys.exists(Path::new(RC_COPY)));
        assert_eq!(undo(&sys, None, None), 0);
        assert!(in_the_trash(&sys, mine), "{mine:?}");
        assert_eq!(sys.file(Path::new(RC)).as_deref(), mine);

        let sys = applied_rc(mine);
        sys.add_file(Path::new(RC_COPY), b"newer\n");
        assert_eq!(undo(&sys, None, None), 0);
        assert!(in_the_trash(&sys, mine), "{mine:?}");
        assert_eq!(sys.file(Path::new(RC)).as_deref(), mine);

        let sys = applied_rc(mine);
        assert_eq!(undo(&sys, None, None), 0);
        assert!(!in_the_trash(&sys, mine), "{mine:?}");
        assert_eq!(sys.file(Path::new(RC)).as_deref(), mine);
    }
}

#[test]
fn a_file_stays_in_place_until_its_earlier_version_is_written() {
    let sys = applied_rc(Some(b"mine\n"));
    sys.add_file(Path::new(RC_COPY), b"newer\n");
    sys.fail_once(&format!("write {RC}"));
    assert_eq!(undo(&sys, None, None), 1);
    assert!(sys.called(OF_THE_COPY));
    assert_eq!(sys.file_text(Path::new(RC)).as_deref(), Some("repo\n"));
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(sys.file_text(Path::new(RC)).as_deref(), Some("mine\n"));
}

#[test]
fn a_copy_in_any_layer_or_in_the_last_commit_is_enough_to_undo_without_the_trash() {
    for place in ["home", "machines/Air", "machines/Mini", "profiles/work"] {
        let sys = applied_rc(None);
        sys.add_file(Path::new(RC_COPY), b"newer\n");
        sys.add_file(&Path::new("/repo/files").join(place).join(".rc"), b"repo\n");
        assert_eq!(undo_without_config(&sys), 0);
        assert!(!in_the_trash(&sys, None), "{place}");
        assert_eq!(sys.file(Path::new(RC)), None);
    }
    for (then, kept) in [("repo\n", true), ("older\n", false)] {
        let sys = applied_rc(None);
        sys.add_file(Path::new(RC_COPY), b"newer\n");
        sys.set_program("git", move |args| match args.get(2) {
            Some(&"rev-parse") => Output::text(0, "true\n", ""),
            Some(&"ls-tree") => Output::text(0, "100644 blob aa\tmac/files/home/.rc\0", ""),
            Some(&"cat-file") => Output::text(0, then, ""),
            _ => Output::text(1, "", ""),
        });
        assert_eq!(undo(&sys, None, None), 0);
        assert_eq!(in_the_trash(&sys, None), !kept, "{then}");
        assert_eq!(sys.file(Path::new(RC)), None);
    }
}

#[test]
fn a_repository_copy_that_only_leads_to_the_file_is_no_second_one() {
    let sys = applied_rc(None);
    sys.add_link(Path::new(RC_COPY), Path::new(RC));
    assert_eq!(undo(&sys, None, None), 0);
    assert!(in_the_trash(&sys, None));

    let sys = applied_rc(None);
    sys.add_symlink(Path::new(RC_COPY), b"repo\n");
    sys.add_link(Path::new(RC_COPY), Path::new("/elsewhere/.rc"));
    assert_eq!(undo(&sys, None, None), 0);
    assert!(in_the_trash(&sys, None));
}

#[test]
fn a_link_to_the_file_in_a_repository_that_is_the_home_folder_is_no_second_copy() {
    let home = Path::new("/Users/test");
    let copy = home.join("files/home/.rc");
    for linked in [true, false] {
        let sys = mac("Air", &only("files"));
        sys.add_file(&home.join("heimr.toml"), only("files").as_bytes());
        sys.add_file(&copy, b"repo\n");
        let state = || Some(PathBuf::from("/state.json"));
        let ctx = Ctx::load(&sys, Some(home.into()), Some("Air".into()), state()).unwrap();
        let mut state = State::load(&sys, &ctx.state_path).unwrap();
        let options = ApplyOptions::default().all(true).yes(true);
        assert_eq!(
            commands::apply(&ctx, &mut state, None, None, options).unwrap(),
            0
        );
        if linked {
            sys.add_symlink(&copy, b"repo\n");
            sys.add_link(&copy, Path::new(RC));
        }
        assert_eq!(
            commands::undo(&ctx, &mut state, None, None, yes()).unwrap(),
            0
        );
        assert_eq!(in_the_trash(&sys, None), linked);
        assert_eq!(sys.file(Path::new(RC)), None);
    }
}

#[test]
fn a_file_that_only_gets_its_mode_back_needs_no_trash() {
    let sys = mac("Air", &only("files"));
    sys.add_file_mode(Path::new(RC), b"same\n", 0o644);
    sys.add_file_mode(Path::new(RC_COPY), b"same\n", 0o755);
    assert_eq!(apply(&sys), 0);
    assert_eq!(sys.mode_of(Path::new(RC)), Some(0o755));
    sys.remove(Path::new(RC_COPY)).unwrap();
    assert_eq!(undo(&sys, None, None), 0);
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
    assert_eq!(sys.mode_of(Path::new(RC)), Some(0o644));
}

#[test]
fn a_file_that_does_not_reach_the_trash_is_not_undone() {
    for mine in [None, Some(&b"mine\n"[..])] {
        let sys = applied_rc(mine);
        sys.remove(Path::new(RC_COPY)).unwrap();
        sys.set_output(&format!("/usr/bin/trash -s {RC}"), 1, "");
        sys.set_output(OF_THE_COPY, 1, "");
        assert_eq!(undo(&sys, None, None), 1);
        assert!(in_the_trash(&sys, mine));
        assert_eq!(sys.file_text(Path::new(RC)).as_deref(), Some("repo\n"));
    }
}

#[test]
fn a_file_that_could_not_be_undone_still_follows_the_repository() {
    let sys = applied_rc(Some(b"mine\n"));
    sys.add_file(Path::new(RC_COPY), b"newer\n");
    assert_eq!(status(&sys, "files", "files/.rc"), Status::Apply);
    sys.set_output(OF_THE_COPY, 1, "");
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(status(&sys, "files", "files/.rc"), Status::Apply);
    assert_eq!(load(&sys).1.taken_back("files/.rc"), None);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(sys.file_text(Path::new(RC)).as_deref(), Some("newer\n"));
}

#[test]
fn a_captured_copy_still_counts_after_an_undo_that_wrote_nothing() {
    let sys = applied_rc(Some(b"mine\n"));
    sys.add_file(Path::new(RC), b"captured\n");
    capture(&sys);
    sys.add_file(Path::new(RC), b"repo\n");
    assert_eq!(status(&sys, "files", "files/.rc"), Status::Capture);
    sys.set_output(OF_THE_COPY, 1, "");
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(status(&sys, "files", "files/.rc"), Status::Capture);
    add_rc(&sys).unwrap();
    let copy = sys.file_text(Path::new(RC_COPY));
    assert_eq!(copy.as_deref(), Some("repo\n"));
}

#[test]
fn a_file_that_could_not_be_undone_again_keeps_the_mark_of_the_first_undo() {
    let sys = applied_rc(Some(b"mine\n"));
    sys.add_file(Path::new(RC_COPY), b"newer\n");
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, None), 0);
    let mark = load(&sys).1.taken_back("files/.rc").map(String::from);
    assert!(mark.is_some());
    sys.set_output(OF_THE_COPY, 1, "");
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(load(&sys).1.taken_back("files/.rc"), mark.as_deref());
    assert_eq!(status(&sys, "files", "files/.rc"), Status::Capture);
}

#[test]
fn a_setting_written_before_its_undo_broke_off_waits_for_the_user() {
    let sys = values();
    set_k(&sys, 1);
    apply(&sys);
    set_k(&sys, 7);
    set_mac_k(&sys, 7);
    agent_leaves(&sys, 7);
    set_mac_k(&sys, 1);
    set_k(&sys, 9);
    sys.fail_once("defaults delete dev.t new");
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
    assert_eq!(status(&sys, "defaults", K), Status::Conflict);
    agent_leaves(&sys, 7);
}

fn add_rc(sys: &FakeSystem) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    edit::files_add(&ctx, &mut state, "~/.rc", FileOptions::default(), None)
}

#[test]
fn a_copy_that_undo_took_off_this_mac_did_not_come_from_here() {
    for runs in [1, 2] {
        let sys = applied_rc(Some(b"mine\n"));
        if runs == 2 {
            sys.add_file(Path::new(RC_COPY), b"newer\n");
            assert_eq!(apply(&sys), 0);
        }
        let copy = sys.file(Path::new(RC_COPY));
        for _ in 0..runs {
            assert_eq!(undo(&sys, None, None), 0);
            let err = add_rc(&sys).expect_err("a copy nobody else has");
            assert!(err.to_string().contains("nothing was changed"), "{err}");
            assert_eq!(sys.file(Path::new(RC_COPY)), copy);
        }
    }
}

#[test]
fn capture_leaves_a_copy_that_undo_took_off_this_mac() {
    let sys = applied_rc(Some(b"mine\n"));
    assert_eq!(undo(&sys, None, None), 0);
    let captured = |filter| {
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().yes(true);
        commands::capture_to(&ctx, &mut state, None, filter, options)
    };
    for filter in [None, Some("~/.rc")] {
        let err = captured(filter).expect_err("a copy nobody else has");
        let err = err.to_string();
        assert!(
            err.contains("has, in files/home/.rc; nothing was saved"),
            "{err}"
        );
        let copy = sys.file_text(Path::new(RC_COPY));
        assert_eq!(copy.as_deref(), Some("repo\n"));
    }
    committed(&sys, &["files/home/.rc"]);
    assert_eq!(captured(None).unwrap(), 0);
    let copy = sys.file_text(Path::new(RC_COPY));
    assert_eq!(copy.as_deref(), Some("mine\n"));
}

#[test]
fn undo_and_files_add_name_the_way_for_a_copy_that_is_not_committed() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        for (mine, tree) in [
            (Some(&b"mine\n"[..]), &[""][..]),
            (Some(&b"mine\n"[..]), &["files/home/.rc"][..]),
            (None, &[""][..]),
        ] {
            let sys = applied_rc(mine);
            committed(&sys, tree);
            assert_eq!(undo(&sys, None, None), 0);
            println!("next");
        }
        return;
    }
    let out = printed!("undo_and_files_add_name_the_way_for_a_copy_that_is_not_committed");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "heimr capture does not replace what only the repository folder has, in files/home/.rc; commit it with `heimr commit` or move it away first";
    assert!(out.contains(why), "{out}");
    let parts = out.split("next");
    let told: Vec<bool> = parts.map(|p| p.contains("does not replace")).collect();
    assert_eq!(told, [true, false, false, false], "{out}");

    let sys = applied_rc(Some(b"mine\n"));
    committed(&sys, &[""; 0]);
    assert_eq!(undo(&sys, None, None), 0);
    let err = add_rc(&sys)
        .expect_err("a copy nobody else has")
        .to_string();
    let way = "commit it with `heimr commit` or move it away, then add the file again";
    assert!(err.contains(way), "{err}");
    committed(&sys, &["files/home/.rc"]);
    assert_eq!(add_rc(&sys).unwrap(), 0);
}

#[test]
fn a_file_captured_after_an_undo_came_from_here() {
    let sys = applied_rc(Some(b"mine\n"));
    assert_eq!(undo(&sys, None, None), 0);
    committed(&sys, &["files/home/.rc"]);
    capture(&sys);
    committed(&sys, &[""; 0]);
    sys.add_file(Path::new(RC), b"mine, newer\n");
    add_rc(&sys).unwrap();
    assert_eq!(
        sys.file_text(Path::new(RC_COPY)).as_deref(),
        Some("mine, newer\n")
    );
}

#[test]
fn a_file_put_back_by_hand_and_captured_before_an_undo_came_from_here() {
    let other = Path::new("/Users/test/.other");
    for others in [false, true] {
        let sys = mac("Air", &only("files"));
        sys.add_file(Path::new(RC), b"mine\n");
        sys.add_file(Path::new(RC_COPY), b"repo\n");
        if others {
            sys.add_file(Path::new("/repo/files/home/.other"), b"repo\n");
        }
        assert_eq!(apply(&sys), 0);
        sys.add_file(Path::new(RC), b"mine\n");
        capture(&sys);
        assert_eq!(undo(&sys, None, None), 0);
        assert!(!sys.exists(other));
        let (_, state) = load(&sys);
        assert_eq!(state.taken_back("files/.rc"), None);
        assert_eq!(state.taken_back("files/.other").is_some(), others);
        sys.add_file(Path::new(RC), b"mine, newer\n");
        add_rc(&sys).unwrap();
        let copy = sys.file_text(Path::new(RC_COPY));
        assert_eq!(copy.as_deref(), Some("mine, newer\n"));
    }
}

#[test]
fn a_copy_captured_again_before_its_undo_did_not_come_from_here() {
    for settled in [false, true] {
        let sys = applied_rc(Some(b"mine\n"));
        for text in [&b"mine\n"[..], b"repo\n"] {
            sys.add_file(Path::new(RC), text);
            capture(&sys);
        }
        assert!(load(&sys).1.captured("files/.rc").is_some());
        assert_eq!(undo(&sys, None, None), 0);
        assert_eq!(sys.file_text(Path::new(RC)).as_deref(), Some("mine\n"));
        if settled {
            let (ctx, mut state) = load(&sys);
            commands::settle(&ctx, &mut state, None).unwrap();
        }
        assert!(load(&sys).1.taken_back("files/.rc").is_some());
        add_rc(&sys).expect_err("a copy nobody else has");
        let copy = sys.file_text(Path::new(RC_COPY));
        assert_eq!(copy.as_deref(), Some("repo\n"));
    }
}

#[test]
fn a_copy_that_changes_after_a_settled_undo_did_not_come_from_here() {
    let sys = applied_rc(Some(b"mine\n"));
    for path in [RC, RC_COPY] {
        sys.add_file(Path::new(path), b"mine\n");
    }
    assert_eq!(undo(&sys, None, None), 0);
    sys.add_file(Path::new(RC_COPY), b"repo\n");
    sys.add_file(Path::new(RC), b"mine, newer\n");
    add_rc(&sys).expect_err("a copy nobody else has");
    let copy = sys.file_text(Path::new(RC_COPY));
    assert_eq!(copy.as_deref(), Some("repo\n"));
}

#[test]
fn a_dotfile_behind_a_link_or_with_another_mode_stays() {
    let sys = mac("Air", &only("files"));
    let file = Path::new("/Users/test/.config/a");
    sys.add_file(Path::new("/repo/files/home/.config/a"), b"repo\n");
    sys.add_file_mode(file, b"mine\n", 0o644);
    apply(&sys);
    sys.add_file_mode(file, b"repo\n", 0o600);
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(sys.file(file).unwrap(), b"repo\n");
    sys.add_file_mode(file, b"repo\n", 0o644);
    sys.add_dir(Path::new("/shared"));
    sys.add_dir_link(Path::new("/Users/test/.config"), Path::new("/shared"));
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(sys.file(Path::new("/shared/a")).unwrap(), b"repo\n");
}

#[test]
fn contents_that_look_like_a_secret_stay_out_of_the_record() {
    let token = format!("token = ghp_{}\n", "a1".repeat(20));
    let sys = mac("Air", &only("files"));
    sys.add_file(Path::new("/repo/files/home/.tool"), b"clean\n");
    sys.add_file(Path::new("/repo/files/home/.big"), b"small\n");
    sys.add_file(Path::new("/Users/test/.tool"), token.as_bytes());
    sys.add_file(Path::new("/Users/test/.big"), &vec![b'a'; 1024 * 1024 + 1]);
    assert_eq!(apply(&sys), 0);
    let (ctx, _) = load(&sys);
    assert!(!journal::may_keep(&ctx, ".tool", token.as_bytes()));
    assert!(journal::may_keep(&ctx, ".tool", b"plain\n"));
    let (runs, _) = journal::runs(&ctx);
    assert_eq!(runs[0].run.changes.len(), 2);
    for change in &runs[0].run.changes {
        let withheld = matches!(change.before, journal::Before::Withheld(_));
        assert!(withheld, "{change:?}");
    }
    assert!(sys.file(&record(1)).unwrap().len() < 4096);
    assert_eq!(undo(&sys, None, None), 1);
    let now = sys.file(Path::new("/Users/test/.tool"));
    assert_eq!(now.unwrap(), b"clean\n");
}

#[test]
fn a_whole_domain_gets_back_only_the_keys_that_run_changed() {
    let config = "[machine.Air]\n\n[defaults_whole]\n\"dev.t\" = \"w.plist\"\n";
    let sys = mac("Air", config);
    let repo = dict(&[("a", int(1)), ("same", int(5)), ("added", s("n"))]);
    sys.add_file(Path::new("/repo/w.plist"), &xml(&repo));
    let when = Value::Date(std::time::UNIX_EPOCH.into());
    let mine = [
        ("a", when.clone()),
        ("same", int(5)),
        ("surplus", Value::Data(vec![1, 2])),
    ];
    sys.set_plist(EXPORT, &dict(&mine));
    assert_eq!(apply(&sys), 0);
    let mut now = exported(&sys, "dev.t");
    assert!(!now.contains_key("surplus"));
    now.insert("later".into(), int(8));
    sys.set_plist(EXPORT, &Value::Dictionary(now));
    assert_eq!(undo(&sys, None, None), 0);
    let now = exported(&sys, "dev.t");
    assert_eq!(now.get("a"), Some(&when));
    assert_eq!(now.get("surplus"), Some(&Value::Data(vec![1, 2])));
    assert_eq!(now.get("later"), Some(&int(8)));
    assert_eq!(now.get("added"), None);
    let key = "defaults/whole:dev.t";
    assert_ne!(status(&sys, "defaults", key), Status::Apply);
}

#[test]
fn a_whole_domain_that_came_back_halfway_goes_back_unless_a_key_changed_since() {
    let config = "[machine.Air]\n\n[defaults_whole]\n\"dev.t\" = \"w.plist\"\n";
    for changed in [false, true] {
        let sys = mac("Air", config);
        let repo = dict(&[("a", int(1)), ("x", int(2)), ("y", int(3))]);
        sys.add_file(Path::new("/repo/w.plist"), &xml(&repo));
        sys.set_plist(EXPORT, &dict(&[("a", int(7))]));
        assert_eq!(apply(&sys), 0);
        sys.fail_once("defaults delete dev.t y");
        assert_eq!(undo(&sys, None, None), 1);
        let mut now = exported(&sys, "dev.t");
        assert_eq!((now.len(), now.get("y")), (2, Some(&int(3))));
        assert_eq!(
            status(&sys, "defaults", "defaults/whole:dev.t"),
            Status::Capture
        );
        if changed {
            now.insert("y".into(), int(9));
            sys.set_plist(EXPORT, &Value::Dictionary(now));
        }
        assert_eq!(undo(&sys, None, None), i32::from(changed));
        let left = exported(&sys, "dev.t");
        assert_eq!(left.get("a"), Some(&int(7)));
        assert_eq!(left.get("y"), changed.then_some(&int(9)));
        let (runs, _) = journal::runs(&load(&sys).0);
        assert_eq!(runs.len(), usize::from(changed));
    }
}

#[test]
fn a_whole_domain_stays_when_its_earlier_values_cannot_be_imported() {
    let config = "[machine.Air]\n\n[defaults_whole]\n\"dev.t\" = \"w.plist\"\n";
    let sys = mac("Air", config);
    let repo = dict(&[("a", int(1)), ("added", s("n"))]);
    sys.add_file(Path::new("/repo/w.plist"), &xml(&repo));
    sys.set_plist(EXPORT, &dict(&[("a", int(7))]));
    assert_eq!(apply(&sys), 0);
    let import = "defaults import dev.t /tmp/heimr-t.plist";
    sys.set_output(import, 1, "");
    assert_eq!(undo(&sys, None, None), 1);
    assert!(sys.called(import), "{:?}", sys.calls());
    assert_eq!(Some(&exported(&sys, "dev.t")), repo.as_dictionary());
    let (runs, _) = journal::runs(&load(&sys).0);
    assert_eq!(runs.len(), 1, "undo can try again");
    assert_eq!(runs[0].run.changes[0].begun, None);
}

#[test]
fn a_date_or_data_value_comes_back_through_an_import() {
    let sys = mac("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    let old = Value::Data(vec![0, 159, 146, 150]);
    sys.set_plist(EXPORT, &dict(&[("k", old.clone())]));
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&old));
}

#[test]
fn an_app_value_comes_back_and_the_app_restarts() {
    let config = "[machine.Air]\n\n[apps.Stats]\ndomain = \"dev.stats\"\nprocess = \"Stats\"\n\n[apps.Stats.values]\nw = 1\ngone = true\n";
    let sys = mac("Air", config);
    sys.set_plist("defaults export dev.stats -", &dict(&[("w", int(4))]));
    assert_eq!(apply(&sys), 0);
    sys.set_output("pgrep -x Stats", 0, "77\n");
    let seen = sys.calls().len();
    assert_eq!(undo(&sys, Some("apps"), None), 0);
    let now = exported(&sys, "dev.stats");
    assert_eq!((now.get("w"), now.get("gone")), (Some(&int(4)), None));
    let calls = sys.calls()[seen..].to_vec();
    let written: Vec<usize> = (0..calls.len())
        .filter(|i| calls[*i] == "defaults write dev.stats w -int 4")
        .collect();
    let quit = calls.iter().position(|c| c.starts_with("killall Stats"));
    assert_eq!(written.len(), 2, "{calls:?}");
    assert!(quit.is_some_and(|q| written[0] < q && q < written[1]));
    assert_eq!(status(&sys, "apps", "apps/Stats/w"), Status::Capture);
}

#[test]
fn a_very_long_app_value_comes_back_through_an_import_also_after_the_restart() {
    let config = "[machine.Air]\n\n[apps.Stats]\ndomain = \"dev.stats\"\nprocess = \"Stats\"\n\n[apps.Stats.values]\nw = 1\n";
    let sys = mac("Air", config);
    let long = s(&"x".repeat(300_000));
    sys.set_plist("defaults export dev.stats -", &dict(&[("w", long.clone())]));
    assert_eq!(apply(&sys), 0);
    sys.set_output("pgrep -x Stats", 0, "77\n");
    let seen = sys.calls().len();
    assert_eq!(undo(&sys, Some("apps"), None), 0);
    assert_eq!(exported(&sys, "dev.stats").get("w"), Some(&long));
    let calls = sys.calls()[seen..].to_vec();
    let quit = calls.iter().position(|c| c.starts_with("killall Stats"));
    let import = "defaults import dev.stats /tmp/heimr-stats.plist";
    let imported: Vec<bool> = (0..calls.len())
        .filter(|i| calls[*i] == import)
        .map(|i| Some(i) < quit)
        .collect();
    assert_eq!(imported, [true, false]);
    assert!(!calls.iter().any(|c| c.starts_with("defaults write")));
}

fn stopped_after_writing(sys: &FakeSystem) {
    let (ctx, _) = load(sys);
    let (mut runs, _) = journal::runs(&ctx);
    let mut run = runs.remove(0);
    for change in &mut run.run.changes {
        change.begun = Some(journal::Begun::default());
    }
    journal::save(&ctx, &run.path, &run.run).unwrap();
}

#[test]
fn an_undo_that_was_stopped_after_writing_still_restarts_what_shows_the_values() {
    let config = "[machine.Air]\n\n[defaults.\"com.apple.finder\"]\nk = 1\n\n[apps.Stats]\ndomain = \"dev.stats\"\nprocess = \"Stats\"\n\n[apps.Stats.values]\nw = 1\n";
    for begun in [true, false] {
        let sys = mac("Air", config);
        let finder = dict(&[("k", int(7))]);
        let stats = dict(&[("w", int(4))]);
        sys.set_plist("defaults export com.apple.finder -", &finder);
        sys.set_plist("defaults export dev.stats -", &stats);
        assert_eq!(apply(&sys), 0);
        sys.set_plist("defaults export com.apple.finder -", &finder);
        sys.set_plist("defaults export dev.stats -", &stats);
        if begun {
            stopped_after_writing(&sys);
        }
        sys.set_output("pgrep -x Stats", 0, "77\n");
        let seen = sys.calls().len();
        assert_eq!(undo(&sys, None, None), 0);
        let calls = sys.calls()[seen..].to_vec();
        for call in [
            "killall Finder",
            "killall Stats",
            "defaults write dev.stats w -int 4",
        ] {
            assert_eq!(calls.iter().any(|c| c == call), begun, "{call}: {calls:?}");
        }
        assert!(journal::runs(&load(&sys).0).0.is_empty());
    }
}

#[test]
fn a_program_with_a_slash_in_its_name_gets_its_own_values_back() {
    let config = "[machine.Air]\n\n[apps.\"Foo/Bar\"]\ndomain = \"dev.fb\"\nprocess = \"Foo\"\n\n[apps.\"Foo/Bar\".values]\nv = 2\nn = 3\n";
    let sys = mac("Air", config);
    let before = dict(&[("v", int(1))]);
    sys.set_plist("defaults export dev.fb -", &before);
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(Value::Dictionary(exported(&sys, "dev.fb")), before);
    assert_eq!(status(&sys, "apps", "apps/Foo/Bar/v"), Status::Capture);
}

fn slash_run_of_an_earlier_build(label: &str) -> FakeSystem {
    let config = "[machine.Air]\n\n[apps.\"Foo/Bar\"]\ndomain = \"dev.fb\"\nprocess = \"Foo\"\n\n[apps.\"Foo/Bar\".values]\nv = 2\n";
    let sys = mac("Air", config);
    sys.set_plist("defaults export dev.fb -", &dict(&[("v", int(1))]));
    assert_eq!(apply(&sys), 0);
    let path = record(1);
    let text = sys.file_text(&path).unwrap();
    let mut run: serde_json::Value = serde_json::from_str(&text).unwrap();
    let change = &mut run["changes"][0];
    let named = change["app"].as_object_mut().unwrap().remove("name");
    assert_eq!(named.unwrap(), "Foo/Bar");
    change["after"] = "absent".into();
    change["label"] = label.into();
    sys.add_file(&path, run.to_string().as_bytes());
    sys
}

#[test]
fn a_record_without_the_name_of_the_program_still_finds_its_value() {
    let sys = slash_run_of_an_earlier_build("Foo/Bar v");
    assert_eq!(undo(&sys, None, None), 0);
    let now = Value::Dictionary(exported(&sys, "dev.fb"));
    assert_eq!(now, dict(&[("v", int(1))]));
}

#[test]
fn a_value_changed_since_an_earlier_build_wrote_it_stays() {
    let sys = slash_run_of_an_earlier_build("Foo/Bar v");
    sys.set_plist("defaults export dev.fb -", &dict(&[("v", int(7))]));
    undo(&sys, None, None);
    let now = Value::Dictionary(exported(&sys, "dev.fb"));
    assert_eq!(now, dict(&[("v", int(7))]));
}

#[test]
fn untold_scenario() {
    if !child() {
        return;
    }
    let sys = slash_run_of_an_earlier_build("something else");
    undo(&sys, None, None);
    let now = Value::Dictionary(exported(&sys, "dev.fb"));
    assert_eq!(now, dict(&[("v", int(2))]));
    println!("untouched");
}

#[test]
fn a_change_whose_program_cannot_be_told_is_left_out() {
    let out = printed!("untold_scenario");
    assert!(
        out.contains("left out: something else: the record"),
        "{out}"
    );
    assert!(out.contains("untouched"), "{out}");
}

#[test]
fn a_menu_extra_macos_no_longer_has_does_not_hold_up_the_older_run() {
    let sys = values();
    let gone = Value::Array(vec![s(&extra_path("Clock"))]);
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", gone)]),
    );
    assert_eq!(apply(&sys), 0);
    let hidden = format!("{VALUES}\n[menubar]\nhide_extras = [\"Clock\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), hidden.as_bytes());
    assert_eq!(apply(&sys), 0);
    assert_eq!(records(&sys).len(), 2);
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
    let extras = exported(&sys, "com.apple.systemuiserver");
    assert_eq!(extras.get("menuExtras"), Some(&Value::Array(Vec::new())));
}

#[test]
fn an_exact_name_takes_back_nothing_that_only_mentions_it() {
    let config =
        "[machine.Air]\n\n[appearance]\naccent = \"red\"\n\n[defaults.\"dev.t\"]\naccent = 1\n";
    let sys = mac("Air", config);
    let global = "defaults export NSGlobalDomain -";
    sys.set_plist(global, &dict(&[("AppleAccentColor", int(4))]));
    sys.set_plist(EXPORT, &dict(&[("accent", int(7))]));
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, Some("accent")), 0);
    let color = exported(&sys, "NSGlobalDomain");
    assert_eq!(color.get("AppleAccentColor"), Some(&int(4)));
    assert_eq!(exported(&sys, "dev.t").get("accent"), Some(&int(1)));
}

#[test]
fn appearance_and_menu_extras_come_back() {
    let config = "[machine.Air]\n\n[appearance]\naccent = \"red\"\nscrollbars = \"Always\"\n\n[menubar]\nhide_extras = [\"Clock\"]\n";
    let sys = mac("Air", config);
    let global = "defaults export NSGlobalDomain -";
    sys.set_plist(global, &dict(&[("AppleAccentColor", int(4))]));
    let extra = "/System/Library/CoreServices/Menu Extras/Clock.menu";
    sys.add_dir(Path::new(extra));
    let shown = Value::Array(vec![s(extra)]);
    let extras = "defaults export com.apple.systemuiserver -";
    sys.set_plist(extras, &dict(&[("menuExtras", shown.clone())]));
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, None), 0);
    let now = exported(&sys, "NSGlobalDomain");
    assert_eq!(now.get("AppleAccentColor"), Some(&int(4)));
    assert_eq!(now.get("AppleShowScrollBars"), None);
    let now = exported(&sys, "com.apple.systemuiserver");
    assert_eq!(now.get("menuExtras"), Some(&shown));
    let status = |area: &str, key: &str| status(&sys, area, key);
    assert_eq!(status("menubar", "menubar/extra/Clock"), Status::Capture);
    assert_eq!(status("appearance", "appearance/accent"), Status::Capture);
}

fn terminal(profiles: &[(&str, i64)], keys: &[(&str, &str)]) -> Value {
    let mut all = Dictionary::new();
    for (name, size) in profiles {
        all.insert(name.to_string(), dict(&[("FontSize", int(*size))]));
    }
    let mut out = Dictionary::new();
    out.insert("Window Settings".into(), Value::Dictionary(all));
    for (key, value) in keys {
        out.insert(key.to_string(), s(value));
    }
    Value::Dictionary(out)
}

#[test]
fn terminal_loses_the_profile_and_key_that_run_added() {
    let config = "[machine.Air]\n\n[terminal]\nplist = \"t.plist\"\n";
    let sys = mac("Air", config);
    let startup = "Startup Window Settings";
    let repo = terminal(&[("Pro", 14), ("Mine", 9)], &[(startup, "Mine")]);
    sys.add_file(Path::new("/repo/t.plist"), &xml(&repo));
    let export = "defaults export com.apple.Terminal -";
    let mine = terminal(&[("Pro", 11), ("Basic", 10)], &[("Shell", "x")]);
    sys.set_plist(export, &mine);
    assert_eq!(apply(&sys), 0);
    assert!(exported(&sys, "com.apple.Terminal").contains_key(startup));
    assert_eq!(undo(&sys, None, None), 0);
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&mine)
    );
}

#[test]
fn a_profile_that_came_along_with_a_key_goes_too() {
    let config = "[machine.Air]\n\n[terminal]\nplist = \"t.plist\"\n";
    let sys = mac("Air", config);
    let startup = "Startup Window Settings";
    let repo = terminal(&[("Mine", 9)], &[(startup, "Mine")]);
    sys.add_file(Path::new("/repo/t.plist"), &xml(&repo));
    let export = "defaults export com.apple.Terminal -";
    let mine = terminal(&[("Basic", 10)], &[(startup, "Basic")]);
    sys.set_plist(export, &mine);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, Some("terminal"), Some(startup), options).unwrap();
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    let along = terminal(&[("Basic", 10), ("Mine", 9)], &[(startup, "Mine")]);
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&along)
    );
    assert_eq!(undo(&sys, None, None), 0);
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&mine)
    );
}

#[test]
fn a_profile_terminal_uses_by_now_stays() {
    let config = "[machine.Air]\n\n[terminal]\nplist = \"t.plist\"\n";
    let export = "defaults export com.apple.Terminal -";
    let (default, startup) = ("Default Window Settings", "Startup Window Settings");
    let sizes = [("Basic", 11), ("Mine", 9)];
    let sys = mac("Air", config);
    let repo = terminal(&sizes, &[(default, "Mine")]);
    sys.add_file(Path::new("/repo/t.plist"), &xml(&repo));
    sys.set_plist(export, &terminal(&[("Basic", 10)], &[(default, "Basic")]));
    assert_eq!(apply(&sys), 0);
    sys.set_plist(
        export,
        &terminal(&sizes, &[(default, "Mine"), (startup, "Mine")]),
    );
    assert_eq!(undo(&sys, None, None), 0);
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    let left = terminal(
        &[("Basic", 10), ("Mine", 9)],
        &[(default, "Basic"), (startup, "Mine")],
    );
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&left)
    );
    assert_eq!(undo(&sys, None, None), 1);
    let both = [(default, "Basic"), (startup, "Basic")];
    sys.set_plist(export, &terminal(&[("Basic", 10), ("Mine", 9)], &both));
    assert_eq!(undo(&sys, None, None), 0);
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    let left = terminal(&[("Basic", 10)], &both);
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&left)
    );
}

#[test]
fn a_profile_stays_when_only_the_key_that_names_it_is_not_picked() {
    let config = "[machine.Air]\n\n[terminal]\nplist = \"t.plist\"\n";
    let sys = mac("Air", config);
    let default = "Default Window Settings";
    let repo = terminal(&[("Mine", 9)], &[(default, "Mine")]);
    sys.add_file(Path::new("/repo/t.plist"), &xml(&repo));
    let export = "defaults export com.apple.Terminal -";
    sys.set_plist(export, &terminal(&[("Basic", 10)], &[(default, "Basic")]));
    assert_eq!(apply(&sys), 0);
    let before = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    let (ctx, mut state) = load(&sys);
    sys.set_answers(&["p", "terminal Terminal profile Mine"]);
    let code = commands::undo(&ctx, &mut state, None, None, UndoOptions::default()).unwrap();
    assert_eq!(code, 1, "{:?}", sys.questions());
    let now = Value::Dictionary(exported(&sys, "com.apple.Terminal"));
    assert_eq!(
        heimr::plistutil::canon(&now),
        heimr::plistutil::canon(&before)
    );
}

fn deleted_profile(old: &str, keep: bool) -> (i32, Value) {
    let config = "[machine.Air]\n\n[terminal]\nplist = \"t.plist\"\n";
    let sys = mac("Air", config);
    let shipped = "/System/Applications/Utilities/Terminal.app/Contents/Resources/Initial Settings/Pro.terminal";
    sys.add_file(Path::new(shipped), b"x");
    let default = "Default Window Settings";
    let repo = terminal(&[("Mine", 9)], &[(default, "Mine")]);
    sys.add_file(Path::new("/repo/t.plist"), &xml(&repo));
    let export = "defaults export com.apple.Terminal -";
    let mine = terminal(&[("Basic", 10), (old, 8)], &[(default, old)]);
    sys.set_plist(export, &mine);
    assert_eq!(apply(&sys), 0);
    if !keep {
        let now = terminal(&[("Basic", 10), ("Mine", 9)], &[(default, "Mine")]);
        sys.set_plist(export, &now);
    }
    let code = undo(&sys, None, None);
    (
        code,
        Value::Dictionary(exported(&sys, "com.apple.Terminal")),
    )
}

#[test]
fn terminal_is_not_sent_to_a_profile_that_was_deleted_since() {
    let default = "Default Window Settings";
    let same = |a: &Value, b: &Value| {
        assert_eq!(heimr::plistutil::canon(a), heimr::plistutil::canon(b));
    };
    let (code, now) = deleted_profile("Old", false);
    assert_eq!(code, 1);
    let left = terminal(&[("Basic", 10), ("Mine", 9)], &[(default, "Mine")]);
    same(&now, &left);
    let (code, now) = deleted_profile("Old", true);
    assert_eq!(code, 0);
    let back = terminal(&[("Basic", 10), ("Old", 8)], &[(default, "Old")]);
    same(&now, &back);
    let (code, now) = deleted_profile("Pro", false);
    assert_eq!(code, 0);
    same(&now, &terminal(&[("Basic", 10)], &[(default, "Pro")]));
}

const DOCK: &str = "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n";

fn dock_mac() -> FakeSystem {
    let sys = mac("Air", DOCK);
    for app in ["Safari", "Mail", "Notes"] {
        sys.add_dir(&PathBuf::from(format!("/Applications/{app}.app")));
    }
    dock_export(&sys, &["/Applications/Mail.app", "/Applications/Notes.app"]);
    sys
}

fn left(sys: &FakeSystem) -> Vec<String> {
    let now = exported(sys, "com.apple.dock");
    heimr::areas::dock::parse_tiles(now.get("persistent-apps"), Path::new("/Users/test"))
}

#[test]
fn a_dock_that_keeps_the_list_is_not_taken_back() {
    let sys = dock_mac();
    assert_eq!(apply(&sys), 0);
    let kept = sys
        .run("defaults", &["export", "com.apple.dock", "-"])
        .unwrap();
    sys.set_program("defaults", move |args| match args {
        ["export", ..] => kept.clone(),
        _ => heimr::system::Output::text(0, "", ""),
    });
    assert_eq!(undo(&sys, None, None), 1);
    let (ctx, state) = load(&sys);
    assert_eq!(state.taken_back("dock/left"), None);
    let (runs, _) = journal::runs(&ctx);
    assert_eq!(runs[0].run.changes[0].begun, None);
    assert_eq!(status(&sys, "dock", "dock/left"), Status::InSync);
    let config = DOCK.replace("Safari", "Notes");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert_eq!(status(&sys, "dock", "dock/left"), Status::Apply);
}

#[test]
fn the_dock_gets_its_earlier_list_back() {
    let sys = dock_mac();
    assert_eq!(apply(&sys), 0);
    assert_eq!(left(&sys), ["/Applications/Safari.app"]);
    assert_eq!(undo(&sys, None, None), 0);
    let both = ["/Applications/Mail.app", "/Applications/Notes.app"];
    assert_eq!(left(&sys), both);
    assert_eq!(status(&sys, "dock", "dock/left"), Status::Capture);
}

#[test]
fn a_dock_taken_back_still_waits_after_its_list_was_edited() {
    let sys = dock_mac();
    let list = |apps: &str| {
        let config = DOCK.replace("\"/Applications/Safari.app\"", apps);
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    };
    assert_eq!(apply(&sys), 0);
    list("\"/Applications/Mail.app\", \"/Applications/Notes.app\"");
    assert_eq!(apply(&sys), 0);
    list("\"/Applications/Safari.app\"");
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(undo(&sys, None, None), 0);
    let both = ["/Applications/Mail.app", "/Applications/Notes.app"];
    assert_eq!(left(&sys), both);
    let (ctx, mut state) = load(&sys);
    let place = heimr::edit::DockPlace::default();
    heimr::edit::dock_add(&ctx, &mut state, both[0], place, None).unwrap();
    assert_eq!(status(&sys, "dock", "dock/left"), Status::Conflict);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&load(&sys).0, &mut state, None, None, options).unwrap();
    assert_eq!(left(&sys), both);
}

#[test]
fn a_dock_entry_that_stayed_keeps_the_view_the_user_chose_since() {
    let config = "[machine.Air]\n\n[dock]\nright = [\"~/Downloads\", \"~/Documents\"]\n";
    let sys = mac("Air", config);
    let folder = |name: &str| {
        let spec = format!("/Users/test/{name}");
        sys.add_dir(Path::new(&spec));
        heimr::areas::dock::build_tile(&spec, true, &sys, Path::new("/Users/test")).unwrap()
    };
    let (downloads, movies) = (folder("Downloads"), folder("Movies"));
    folder("Documents");
    let right = Value::Array(vec![movies.clone(), downloads]);
    let export = "defaults export com.apple.dock -";
    sys.set_plist(
        export,
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            ("persistent-others", right),
        ]),
    );
    assert_eq!(apply(&sys), 0);
    let mut now = exported(&sys, "com.apple.dock");
    let tiles = now.get_mut("persistent-others").unwrap();
    let tile = tiles.as_array_mut().unwrap()[0].as_dictionary_mut();
    let data = tile.unwrap().get_mut("tile-data").unwrap();
    data.as_dictionary_mut()
        .unwrap()
        .insert("showas".into(), int(3));
    let changed = now["persistent-others"].as_array().unwrap()[0].clone();
    sys.set_plist(export, &Value::Dictionary(now));
    assert_eq!(undo(&sys, None, None), 0);
    let now = exported(&sys, "com.apple.dock");
    assert_eq!(
        now["persistent-others"],
        Value::Array(vec![movies, changed])
    );
}

#[test]
fn an_app_that_is_gone_stays_out_of_the_dock() {
    let sys = dock_mac();
    assert_eq!(apply(&sys), 0);
    sys.run("/usr/bin/trash", &["/Applications/Notes.app"])
        .unwrap();
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(left(&sys), ["/Applications/Mail.app"]);
}

const PICTURE: &str =
    "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/new.png\" }\n";

fn picture_mac(shown: &str) -> FakeSystem {
    let sys = mac("Air", PICTURE);
    sys.add_file(Path::new("/Users/test/Pictures/new.png"), b"n");
    sys.add_file(Path::new("/Users/test/Pictures/old.png"), b"o");
    sys.set_output("wallpaper get", 0, shown);
    sys
}

#[test]
fn the_earlier_picture_comes_back_while_it_still_exists() {
    let old = "/Users/test/Pictures/old.png";
    let sys = picture_mac(&format!("{old}\n"));
    assert_eq!(apply(&sys), 0);
    assert_eq!(undo(&sys, None, None), 0);
    let shown = heimr::areas::wallpaper::current(&sys).unwrap();
    assert_eq!(shown, [old]);
    assert_eq!(
        status(&sys, "wallpaper", "wallpaper/desktop"),
        Status::Capture
    );
    let sys = picture_mac(&format!("{old}\n"));
    apply(&sys);
    sys.remove(Path::new(old)).unwrap();
    assert_eq!(undo(&sys, None, None), 1);
    let sys = picture_mac(&format!("{old}\n/Users/test/Pictures/new.png\n"));
    apply(&sys);
    assert_eq!(undo(&sys, None, None), 1);
}

#[test]
fn heimrs_own_copies_come_back_run_by_run() {
    let source = "wallpaper = { source = \"file\", path = \"files/wallpaper/beach.png\" }";
    let sys = mac("Air", &format!("[machine.Air]\n{source}\n"));
    let store = "Library/Application Support/com.apple.wallpaper/Store/Index.plist";
    sys.add_file(&Path::new("/Users/test").join(store), b"bplist00 nothing");
    sys.set_output("wallpaper get", 0, "/System/Library/Sonoma.heic\n");
    let shown = |sys: &FakeSystem| heimr::areas::wallpaper::current(sys).unwrap();
    let mut before = Vec::new();
    for version in ["one", "two", "three", "four"] {
        let bytes = format!("\u{89}PNG\r\n\u{1a}\n{version}");
        let bytes: Vec<u8> = bytes.chars().map(|c| c as u8).collect();
        sys.add_file(Path::new("/repo/files/wallpaper/beach.png"), &bytes);
        before.push(shown(&sys));
        assert_eq!(apply(&sys), 0);
    }
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
    for earlier in before.iter().skip(1).rev() {
        assert_eq!(undo(&sys, None, None), 0);
        assert_eq!(shown(&sys), *earlier);
        let key = "wallpaper/desktop";
        assert_eq!(status(&sys, "wallpaper", key), Status::Capture);
    }
}

#[test]
fn a_record_that_cannot_be_written_does_not_stop_apply() {
    if !child() {
        return;
    }
    let sys = values();
    sys.add_dir(Path::new("/elsewhere"));
    sys.add_dir_link(Path::new(FOLDER), Path::new("/elsewhere"));
    println!("apply {}", apply(&sys));
    println!("k {:?}", exported(&sys, "dev.t").get("k"));
}

#[test]
fn a_record_that_cannot_be_written_is_said_once() {
    let out = printed!("a_record_that_cannot_be_written_does_not_stop_apply");
    assert_eq!(out.matches("could not record").count(), 1, "{out}");
    assert!(out.contains("apply 0"), "{out}");
}

#[test]
fn undo_in_an_area_switched_off_since() {
    if !child() {
        return;
    }
    let sys = values();
    apply(&sys);
    let off = VALUES.replace(
        "[machine.Air]\n",
        "[machine.Air]\n\n[manage]\ndefaults = false\n",
    );
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    println!("undone {}", undo(&sys, None, None));
}

#[test]
fn undo_names_the_switch_that_keeps_an_entry() {
    let out = printed!("undo_in_an_area_switched_off_since");
    let why = "left out: dev.t k: defaults is switched off for Air with [manage] defaults = false, so heimr leaves it alone";
    assert!(out.contains(why), "{out}");
    assert!(out.contains("undone 1"), "{out}");
    assert!(!out.contains("shows these entries"), "{out}");
}

#[test]
fn undo_of_entries_the_repository_dropped_since() {
    if !child() {
        return;
    }
    let sys = values();
    apply(&sys);
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    println!("undone {}", undo(&sys, None, Some("dev.t/k")));
    println!("-- one is listed again");
    let one = VALUES.replace("k = 1\n", "");
    sys.add_file(Path::new("/repo/heimr.toml"), one.as_bytes());
    println!("undone {}", undo(&sys, None, None));
}

#[test]
fn undo_names_the_status_only_for_entries_the_repository_lists() {
    let out = printed!("undo_of_entries_the_repository_dropped_since");
    let (none, one) = out.split_once("-- one is listed again").unwrap();
    assert!(none.contains("undone 0"), "{out}");
    assert!(!none.contains("shows these entries"), "{out}");
    assert!(one.contains("shows these entries"), "{out}");
}

#[test]
fn words_scenario() {
    if !child() {
        return;
    }
    let sys = values();
    apply(&sys);
    let (ctx, mut state) = load(&sys);
    println!("list {}", commands::undo_list(&ctx).unwrap());
    let options = UndoOptions::default();
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    println!("asked {code} {:?}", exported(&sys, "dev.t").get("k"));
    let missing = commands::undo(&ctx, &mut state, None, Some("nope"), yes()).unwrap_err();
    println!("missing {} {missing}", missing.is::<NotFound>());
    println!("undone {}", undo(&sys, None, None));
    println!("again {}", undo(&sys, None, None));
}

#[test]
fn undo_says_what_it_takes_back_and_asks_first() {
    let out = printed!("words_scenario");
    for said in [
        "terminal          2           0",
        "1 run recorded; heimr keeps the newest 10.",
        "dev.t k",
        "asked 2 Some(Integer(1))",
        "Nothing undone",
        "heimr undo --yes",
        "missing true no recorded run of heimr apply changed nope",
        "Took back 2 of 2 changes.",
        "undone 0",
        "No run of heimr apply with changes to take back is recorded on this Mac.",
        "again 0",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
}

#[test]
fn an_answer_can_pick_single_changes() {
    let sys = values();
    apply(&sys);
    let (ctx, mut state) = load(&sys);
    sys.set_answers(&["n"]);
    let options = UndoOptions::default();
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(code, 2);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    sys.set_answers(&["p", "defaults dev.t k"]);
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(code, 0, "{:?}", sys.questions());
    let now = exported(&sys, "dev.t");
    assert_eq!(
        (now.get("k"), now.get("new")),
        (Some(&int(7)), Some(&s("x")))
    );
}

#[test]
fn undo_leaves_the_repository_alone() {
    let sys = values();
    apply(&sys);
    undo(&sys, None, None);
    assert_eq!(text(&sys), VALUES);
}

#[test]
fn hostile_words_scenario() {
    if !child() {
        return;
    }
    let sys = mac("Air", "[machine.Air]\n");
    let bad = "a\u{1b}[31mred\u{202e}\r\nNothing";
    let changes = serde_json::json!([
        {"key": "defaults/dev.t/k", "label": bad, "wanted": "i:1", "expected": "x",
         "before": {"withheld": bad}, "after": "x"},
        {"key": "defaults/dev.t/m", "label": bad, "wanted": "i:1", "expected": "x",
         "before": "absent", "after": "x"},
    ]);
    let by = serde_json::json!({"remote": bad});
    let run = serde_json::json!({"heimr": 1, "at": u64::MAX, "by": by, "undone": usize::MAX, "changes": changes});
    sys.add_file(&record(1), run.to_string().as_bytes());
    let (ctx, _) = load(&sys);
    assert_eq!(journal::runs(&ctx).0.len(), 1);
    commands::undo_list(&ctx).unwrap();
    println!("code {}", undo(&sys, None, None));
}

#[test]
fn a_record_cannot_steer_the_terminal() {
    let out = printed!("hostile_words_scenario");
    assert!(out.contains("code 1"), "{out}");
    assert!(out.contains("another Mac"), "{out}");
    assert!(!out.contains('\u{1b}'), "{out:?}");
    assert!(!out.contains('\u{202e}'), "{out:?}");
    assert!(!out.lines().any(|l| l.starts_with("Nothing (")), "{out}");
}

#[test]
fn an_entry_that_could_not_be_written_is_not_recorded() {
    let sys = values();
    sys.set_output("defaults write dev.t k -int 1", 1, "");
    assert_eq!(apply(&sys), 1);
    let (ctx, _) = load(&sys);
    let runs = journal::runs(&ctx).0;
    let keys: Vec<&str> = runs[0].run.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["defaults/dev.t/new"]);
}

fn with_a_file(manage: &str) -> String {
    format!("{VALUES}\n[manage]\npackages = false\n{manage}")
}

fn switched_off_after_the_run() -> FakeSystem {
    let sys = values();
    sys.add_file(Path::new("/repo/heimr.toml"), with_a_file("").as_bytes());
    sys.add_file(Path::new("/repo/files/home/.toolrc"), b"a");
    assert_eq!(apply(&sys), 0);
    let off = with_a_file("defaults = false\n");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    sys
}

#[test]
fn undo_leaves_an_area_alone_that_is_switched_off_by_now() {
    let sys = switched_off_after_the_run();
    let left = |sys: &FakeSystem| {
        let runs = journal::runs(&load(sys).0).0;
        let kept: Vec<Vec<String>> = runs
            .iter()
            .map(|r| r.run.changes.iter().map(|c| c.key.clone()).collect())
            .collect();
        kept
    };
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(sys.file(Path::new("/Users/test/.toolrc")), None);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
    assert_eq!(left(&sys), [["defaults/dev.t/k", "defaults/dev.t/new"]]);
    assert_eq!(undo(&sys, None, None), 1);
    assert_eq!(undo(&sys, Some("defaults"), None), 1);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));

    let on = with_a_file("");
    sys.add_file(Path::new("/repo/heimr.toml"), on.as_bytes());
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(7)));
    assert!(left(&sys).is_empty());
}

#[test]
fn a_run_in_an_area_that_is_off_does_not_block_the_one_before_it() {
    let sys = mac("Air", &format!("{VALUES}\n[manage]\npackages = false\n"));
    sys.set_plist(EXPORT, &dict(&[("k", int(7))]));
    sys.add_file(Path::new("/repo/files/home/.toolrc"), b"a");
    for area in ["files", "defaults"] {
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(true).yes(true);
        commands::apply(&ctx, &mut state, Some(area), None, options).unwrap();
    }
    let off = with_a_file("defaults = false\n");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    assert_eq!(undo(&sys, None, None), 0);
    assert_eq!(sys.file(Path::new("/Users/test/.toolrc")), None);
    assert_eq!(exported(&sys, "dev.t").get("k"), Some(&int(1)));
}
