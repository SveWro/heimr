use crate::support::{child, load, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::commands::{self, Row};
use heimr::commands::{CaptureOptions, Side, StatusOptions};
use heimr::fake::FakeSystem;
use heimr::model::{classify, Entry, Status, Unreadable, Val};
use heimr::rollout::Rollout;
use plist::{Dictionary, Value};
use std::path::Path;

const CONFIG: &str = "[machine.TestMac]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[packages]\nvscode = [\"ms-python.python\"]\n\n[defaults.\"dev.test\"]\na = 1\n";

fn row(status: Status, unreadable: Option<Unreadable>) -> Row {
    Row {
        entry: Entry {
            id: heimr::model::EntryId::Default {
                host: false,
                domain: "dev.test".into(),
                key: "a".into(),
            },
            label: "dev.test a".into(),
            display: None,
            repo: Some(Val::Present),
            mac: None,
            needs_root: false,
            note: None,
            unreadable,
            versions: None,
        },
        status,
    }
}

fn mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("code --list-extensions", 1, "");
    let mut d = Dictionary::new();
    d.insert("a".into(), Value::Integer(1.into()));
    sys.set_plist("defaults export dev.test -", &Value::Dictionary(d));
    sys
}

#[test]
fn an_unreadable_entry_is_unreadable_whatever_its_values_say() {
    for kind in [Unreadable::Domain, Unreadable::File, Unreadable::List] {
        let mut e = row(Status::InSync, Some(kind)).entry;
        for last in [None, Some("<absent>"), Some("present")] {
            assert_eq!(classify(&e, last), Status::Unreadable, "{kind:?} {last:?}");
        }
        e.mac = Some(Val::Present);
        assert_eq!(classify(&e, Some("present")), Status::Unreadable);
        e.repo = None;
        assert_eq!(classify(&e, None), Status::Unreadable);
    }
    assert_eq!(
        classify(&row(Status::InSync, None).entry, None),
        Status::New
    );
}

#[test]
fn takes_is_the_rule_for_apply_and_capture() {
    let cases = [
        (Status::Apply, true, false, false, true),
        (Status::Apply, false, false, false, false),
        (Status::Apply, false, true, false, true),
        (Status::Apply, false, false, true, true),
        (Status::Capture, false, false, false, true),
        (Status::Capture, true, false, false, false),
        (Status::Capture, true, true, false, true),
        (Status::Capture, true, false, true, true),
        (Status::New, true, false, false, false),
        (Status::New, false, false, false, false),
        (Status::New, true, true, false, true),
        (Status::New, false, false, true, true),
        (Status::Conflict, true, false, false, false),
        (Status::Conflict, false, false, false, false),
        (Status::Conflict, false, true, false, true),
        (Status::Conflict, true, false, true, true),
        (Status::InSync, true, true, true, false),
        (Status::Unmanaged, false, true, true, false),
    ];
    for (s, repo, all, named, want) in cases {
        let side = if repo { Side::Repo } else { Side::Mac };
        assert_eq!(
            commands::takes(&row(s, None), side, all || named),
            want,
            "{s:?} repo {repo} all {all} named {named}"
        );
        assert!(
            !commands::takes(
                &row(Status::Unreadable, Some(Unreadable::List)),
                side,
                all || named
            ),
            "repo {repo} all {all} named {named} unreadable"
        );
    }
}

#[test]
fn another_macs_unreadable_rows_are_not_counted() {
    let c = heimr::fleet::summarize_json(
        r#"[{"status":"new","unreadable":true},{"status":"in_sync","unreadable":false},{"status":"apply"}]"#,
    )
    .unwrap();
    assert_eq!((c.new, c.in_sync, c.apply), (0, 1, 1));
}

#[test]
fn the_agent_report_leaves_unreadable_entries_out_of_its_counts() {
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let report: serde_json::Value = serde_json::from_str(
        &sys.file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(report["in_sync"], 1, "{report}");
    assert_eq!(report["new"], 0, "{report}");
    assert_eq!(
        report["waiting"].as_array().map(Vec::len),
        Some(0),
        "{report}"
    );
}

#[test]
fn fleet_here_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code = heimr::fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn fleet_status_counts_this_mac_without_unreadable_entries() {
    let out = printed!("fleet_here_scenario");
    let line = out
        .lines()
        .find(|l| l.contains("TestMac (here)"))
        .unwrap_or_else(|| panic!("{out}"));
    let numbers: Vec<&str> = line
        .split_whitespace()
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    assert_eq!(numbers, ["1", "0", "0", "0", "0", "0"], "{out}");
}

fn unreadable_domain_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[defaults.\"dev.test\"]\na = 1\n",
    );
    sys.set_output("defaults export dev.test -", 0, "garbage");
    sys
}

#[test]
fn an_unreadable_entry_is_never_remembered_as_in_sync() {
    let sys = unreadable_domain_mac();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry.unreadable, Some(Unreadable::Domain));
    assert_eq!(rows[0].status, Status::Unreadable);
    commands::remember_in_sync(&rows, &mut state);
    assert_eq!(state.get("defaults/dev.test/a"), None);
}

#[test]
fn an_unreadable_entry_claims_no_value_on_the_mac() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[defaults.\"dev.test\"]\na = 1\n\n[defaults_reset]\n\"dev.test\" = [\"b\"]\n\n[defaults_whole]\n\"dev.whole\" = \"files/defaults/dev.whole.plist\"\n\n[apps.Stats]\ndomain = \"dev.test\"\nvalues = { c = 1 }\n",
    );
    sys.set_output("defaults export dev.test -", 0, "garbage");
    sys.set_output("defaults export dev.whole -", 1, "");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac\n");
    sys.set_unreadable(Path::new("/Users/test/.zshrc"));
    let (ctx, state) = load(&sys);
    let mut seen = Vec::new();
    for area in ["defaults", "apps", "files"] {
        for r in commands::collect(&ctx, &state, Some(area), None).unwrap() {
            assert_eq!(r.status, Status::Unreadable, "{}", r.entry.label);
            assert!(r.entry.mac.is_none(), "{} {:?}", r.entry.label, r.entry.mac);
            seen.push(r.entry.label);
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            "Stats c",
            "dev.test a",
            "dev.test b",
            "dev.whole (whole domain)",
            "~/.zshrc"
        ]
    );
}

#[test]
fn apply_remembers_nothing_it_could_not_read_back() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[defaults_reset]\n\"dev.test\" = [\"k\"]\n",
    );
    let mut d = Dictionary::new();
    d.insert("k".into(), Value::Integer(1.into()));
    let mut before = Vec::new();
    Value::Dictionary(d).to_writer_xml(&mut before).unwrap();
    sys.set_outputs_in_order(
        "defaults export dev.test -",
        &[(0, before), (0, b"garbage".to_vec())],
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, Status::New);
    let sel: Vec<&Row> = rows.iter().collect();
    let applied = commands::apply_selected(&ctx, &mut state, &sel, false).unwrap();
    assert!(
        applied.keys.contains("defaults/dev.test/k"),
        "{:?}",
        applied.notes
    );
    assert!(sys.called("defaults delete dev.test k"));
    assert_eq!(state.get("defaults/dev.test/k"), None);
}

#[test]
fn status_json_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_domain_mac();
    let (ctx, mut state) = load(&sys);
    commands::status(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        StatusOptions::default().json(true),
    )
    .unwrap();
}

#[test]
fn status_json_calls_an_unreadable_entry_unreadable() {
    let out = printed!("status_json_scenario");
    let start = out.find('[').unwrap_or_else(|| panic!("{out}"));
    let end = out.rfind(']').unwrap_or_else(|| panic!("{out}"));
    let rows: serde_json::Value = serde_json::from_str(&out[start..=end]).unwrap();
    assert_eq!(rows[0]["status"], "unreadable", "{out}");
    assert_eq!(rows[0]["unreadable"], true, "{out}");
    assert!(rows[0]["mac"].is_null(), "{out}");
}

#[test]
fn status_text_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_domain_mac();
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

#[test]
fn status_marks_an_unreadable_entry_as_unreadable() {
    let out = printed!("status_text_scenario");
    let line = out
        .lines()
        .find(|l| l.contains("dev.test a"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("unreadable"), "{out}");
    assert!(!line.contains("in sync"), "{out}");
}

#[test]
fn capture_move_leaves_an_unreadable_entry_where_it_is() {
    let sys = unreadable_domain_mac();
    let (ctx, mut state) = load(&sys);
    let before = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let _ = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default()
            .to(Some("machine:TestMac"))
            .move_in_sync(true)
            .yes(true),
    );
    let after = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(!after.contains("[machine.TestMac.defaults"), "{after}");
    assert_eq!(
        after.matches("a = 1").count(),
        before.matches("a = 1").count(),
        "{after}"
    );
}

#[test]
fn collect_marks_a_domain_that_cannot_be_exported_as_unreadable() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.locked\"]\nk = 1\n");
    sys.set_output("defaults export dev.locked -", 1, "");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert!(commands::unreadable(&rows[0]));
}

fn real(f: f64) -> Value {
    Value::Real(f)
}

#[test]
fn classify_matrix() {
    let e = |repo: Option<Val>, mac: Option<Val>| Entry {
        id: heimr::model::EntryId::Default {
            host: false,
            domain: "d".into(),
            key: "k".into(),
        },
        label: "d k".into(),
        display: None,
        repo,
        mac,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    };
    let a = Some(Val::Plist(real(1.0)));
    let b = Some(Val::Plist(real(2.0)));
    let c = Some(Val::Plist(real(3.0)));
    assert_eq!(classify(&e(a.clone(), a.clone()), None), Status::InSync);
    assert_eq!(classify(&e(a.clone(), b.clone()), None), Status::New);
    assert_eq!(
        classify(&e(a.clone(), a.clone()), Some("f:1")),
        Status::InSync
    );
    assert_eq!(
        classify(&e(b.clone(), a.clone()), Some("f:1")),
        Status::Apply
    );
    assert_eq!(
        classify(&e(a.clone(), b.clone()), Some("f:1")),
        Status::Capture
    );
    assert_eq!(
        classify(&e(b.clone(), c.clone()), Some("f:1")),
        Status::Conflict
    );
    assert_eq!(
        classify(&e(b.clone(), b.clone()), Some("f:1")),
        Status::InSync
    );
    assert_eq!(
        classify(&e(None, a.clone()), Some("present")),
        Status::Unmanaged
    );
    assert_eq!(classify(&e(Some(Val::Absent), None), None), Status::InSync);
    assert_eq!(
        classify(&e(Some(Val::Absent), a.clone()), None),
        Status::New
    );
}

#[test]
fn scoped_hints_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let mut d = Dictionary::new();
    d.insert("a".into(), Value::Integer(2.into()));
    sys.set_plist("defaults export dev.test -", &Value::Dictionary(d));
    let (ctx, mut state) = load(&sys);
    commands::status(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        StatusOptions::default(),
    )
    .unwrap();
    eprintln!("PLAN");
    commands::plan(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.test"),
        commands::PlanOptions::default(),
    )
    .unwrap();
    eprintln!("CAPTURE");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default(),
    )
    .unwrap();
    eprintln!("WIDE");
    commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
}

#[test]
fn suggested_commands_keep_the_area_and_filter_of_the_run() {
    let out = printed!("scoped_hints_scenario");
    let (narrow, rest) = out.split_once("PLAN").expect("plan");
    let (plan, rest) = rest.split_once("CAPTURE").expect("capture");
    let (capture, wide) = rest.split_once("WIDE").expect("wide");
    assert!(narrow.contains("heimr apply defaults --all"), "{out}");
    assert!(narrow.contains("heimr capture defaults --all"), "{out}");
    assert!(
        plan.contains("heimr apply defaults dev.test --all"),
        "{out}"
    );
    assert!(capture.contains("heimr capture defaults --all"), "{out}");
    assert!(wide.contains("heimr apply --all"), "{out}");
    assert!(!wide.contains("heimr apply defaults"), "{out}");
}

#[test]
fn capture_to_foreign_profile_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let err = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().to(Some("profile:nope")),
    )
    .expect_err("a profile this Mac does not have");
    println!("ERR {err:#}");
}

#[test]
fn a_layer_this_mac_does_not_have_is_refused_before_it_is_announced() {
    let out = printed!("capture_to_foreign_profile_scenario");
    assert!(
        out.contains("ERR profile:nope does not apply to this Mac"),
        "{out}"
    );
    assert!(!out.contains("will be created"), "{out}");
}

#[test]
fn unread_area_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    let mut d = Dictionary::new();
    d.insert("a".into(), Value::Integer(1.into()));
    sys.set_plist("defaults export dev.test -", &Value::Dictionary(d));
    let (ctx, mut state) = load(&sys);
    let code = commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
    println!("status {code}");
    let code = commands::plan(
        &ctx,
        &mut state,
        None,
        None,
        commands::PlanOptions::default(),
    )
    .unwrap();
    println!("plan {code}");
    println!("unread {:?}", commands::unread_areas());
}

#[test]
fn unread_area_diff_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    let mut d = Dictionary::new();
    d.insert("a".into(), Value::Integer(1.into()));
    sys.set_plist("defaults export dev.test -", &Value::Dictionary(d));
    let (ctx, mut state) = load(&sys);
    let code = commands::diff(&ctx, &mut state, None, None).unwrap();
    println!("diff {code}");
}

#[test]
fn diff_does_not_call_an_unread_area_free_of_differences() {
    let out = printed!("unread_area_diff_scenario");
    assert!(out.contains("diff 1"), "{out}");
    assert!(!out.contains("No differences."), "{out}");
    assert!(
        out.contains("packages could not be read and is left out"),
        "{out}"
    );
}

#[test]
fn only_an_unread_area_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    let config = CONFIG.replace("[defaults.\"dev.test\"]\na = 1\n", "");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let (ctx, mut state) = load(&sys);
    let code = commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
    println!("status {code}");
}

#[test]
fn status_does_not_call_a_mac_in_sync_while_an_area_is_unread() {
    let both = printed!("unread_area_scenario");
    assert!(!both.contains("Everything in sync"), "{both}");
    let alone = printed!("only_an_unread_area_scenario");
    assert!(!alone.contains("Nothing is managed"), "{alone}");
    for out in [both, alone] {
        assert!(
            out.contains("packages could not be read and is left out"),
            "{out}"
        );
        assert!(out.contains("status 1"), "{out}");
    }
}

#[test]
fn unread_area_capture_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    let mut d = Dictionary::new();
    d.insert("a".into(), Value::Integer(1.into()));
    sys.set_plist("defaults export dev.test -", &Value::Dictionary(d));
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        None,
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("capture {code}");
}

#[test]
fn capture_with_an_unread_area_does_not_end_with_0() {
    let out = printed!("unread_area_capture_scenario");
    assert!(out.contains("capture 1"), "{out}");
    assert!(
        out.contains("packages could not be read and is left out"),
        "{out}"
    );
}

#[test]
fn an_area_that_cannot_be_read_is_a_failure_and_not_in_sync() {
    let out = printed!("unread_area_scenario");
    assert!(out.contains("status 1"), "{out}");
    assert!(out.contains("plan 1"), "{out}");
    assert!(
        out.contains("packages could not be read and is left out"),
        "{out}"
    );
    assert!(out.contains("unread [Packages]"), "{out}");
}

#[test]
fn many_hints_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let plist = |pairs: &[(&str, i64)]| {
        let mut d = Dictionary::new();
        for (k, v) in pairs {
            d.insert((*k).into(), Value::Integer((*v).into()));
        }
        Value::Dictionary(d)
    };
    let config = |values: &str| CONFIG.replace("a = 1\n", values);
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        config("a = 1\nb = 1\nc = 1\n").as_bytes(),
    );
    sys.set_plist(
        "defaults export dev.test -",
        &plist(&[("a", 1), ("b", 1), ("c", 1)]),
    );
    let (ctx, mut state) = load(&sys);
    commands::status(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        StatusOptions::default(),
    )
    .unwrap();
    eprintln!("SECOND");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        config("a = 5\nb = 1\nc = 5\nd = 1\n").as_bytes(),
    );
    sys.set_plist(
        "defaults export dev.test -",
        &plist(&[("a", 1), ("b", 7), ("c", 8), ("d", 2)]),
    );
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

#[test]
fn status_gives_at_most_two_hints_and_the_most_useful_first() {
    let out = printed!("many_hints_scenario");
    let (_, second) = out.split_once("SECOND").expect("second run");
    for word in ["to apply", "to capture", "in conflict", "new"] {
        assert!(out.contains(word), "{word}: {out}");
    }
    let hints: Vec<&str> = second.lines().filter(|l| l.starts_with("  (\"")).collect();
    assert_eq!(hints.len(), heimr::ui::MOST_HINTS, "{out}");
    assert!(
        hints[0].contains("\"heimr apply defaults\" takes the repo's side"),
        "{out}"
    );
    assert!(
        hints[1].contains("\"heimr capture defaults\" takes this Mac's side"),
        "{out}"
    );
}

#[test]
fn config_info_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[packages]\ntaps = [\"acme/tools\"]\nformulae = [\"gh\"]\ncasks = [\"stats\"]\n\n[appearance]\ndark = true\n\n[headless]\nsleep = 0\n\n[system]\nfirewall = true\ntimezone = \"UTC\"\n");
    let (ctx, state) = load(&sys);
    commands::config_info(&ctx, &state).unwrap();
}

#[test]
fn config_info_counts_one_of_a_kind_in_the_singular() {
    let out = printed!("config_info_scenario");
    let fact = |key: &str| {
        out.lines()
            .find(|l| l.split_whitespace().next() == Some(key))
            .map(|l| l[key.len()..].trim().to_string())
            .unwrap_or_else(|| panic!("{out}"))
    };
    assert!(
        fact("packages").starts_with("1 tap, 1 formula, 1 cask, 0 App Store"),
        "{out}"
    );
    assert_eq!(fact("appearance"), "1 setting", "{out}");
    assert_eq!(fact("headless"), "1 setting", "{out}");
    assert_eq!(fact("system"), "2 settings", "{out}");
}

#[test]
fn a_command_named_in_a_line_of_its_own_scenario() {
    if !child() {
        return;
    }
    use heimr::ui;
    ui::set_prefix("heimr --project film".into());
    ui::done(ui::Mark::Skip, "one: `heimr first` helps.");
    ui::facts(&[("two".into(), "`heimr second` helps".into())]);
    ui::next_steps(&[("heimr plan".into(), "three, after `heimr third`".into())]);
    ui::hint("heimr plan", "four, after `heimr fourth`");
    ui::flush_hints();
}

#[test]
fn a_command_named_in_a_line_of_its_own_carries_the_project() {
    let out = printed!("a_command_named_in_a_line_of_its_own_scenario");
    for command in ["first", "second", "third", "fourth"] {
        let whole = format!("`heimr --project film {command}`");
        assert!(out.contains(&whole), "{whole}: {out}");
    }
}

#[test]
fn two_lines_printed_as_one_keep_the_break_between_them() {
    if crate::support::child() {
        heimr::ui::mark(
            heimr::ui::Mark::Warn,
            "known: Mini\nthis Mac uses the shared layer only",
        );
        heimr::ui::note("line 1, column 5\n  |\n1 | x");
        return;
    }
    let said = crate::support::printed!("two_lines_printed_as_one_keep_the_break_between_them");
    assert!(
        said.contains("warning: known: Mini; this Mac uses the shared layer only\n"),
        "{said}"
    );
    assert!(said.contains("line 1, column 5   | 1 | x\n"), "{said}");
}
