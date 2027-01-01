use crate::support::{area, child, dict, int, load, printed, row_status, s, setup_as, text, xml};
use heimr::areas::Area;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::edit::Setting;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::{commands, edit};
use plist::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[test]
fn heimr_never_kills_the_session() {
    use heimr::commands::safe_process;
    assert!(safe_process("Stats") && safe_process("AlDente") && safe_process("Finder"));
    assert!(
        !safe_process("loginwindow")
            && !safe_process("WindowServer")
            && !safe_process("/Users/x/Evil.app")
            && !safe_process("-9")
            && !safe_process("a\tb")
    );
    let sys = setup_as("Air", "[machine.Air]\n\n[apps.Bad]\ndomain = \"dev.bad\"\nprocess = \"loginwindow\"\n\n[apps.Bad.values]\nk = 1\n");
    sys.set_plist("defaults export dev.bad -", &dict(&[]));
    sys.set_output("pgrep -x loginwindow", 0, "1\n");
    let (ctx, mut state) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("process")),
        "{problems:?}"
    );
    assert!(commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        ApplyOptions::default().all(true).yes(true)
    )
    .is_err());
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(!sys.called("killall loginwindow"), "{:?}", sys.calls());
    assert!(sys.called("defaults write dev.bad k -int 1"));
}

#[test]
fn process_names_with_spaces_are_allowed() {
    use heimr::commands::safe_process;
    assert!(safe_process("Google Chrome") && safe_process("Microsoft Word"));
    assert!(!safe_process("a\nb") && !safe_process("-x") && !safe_process("Terminal"));
}

#[test]
fn app_values_in_an_upper_layer_need_no_domain() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[machine.Mini]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nupdate = false\n",
    );
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("update", Value::Boolean(true))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        let code = commands::capture_to(
            &ctx,
            &mut state,
            Some("apps"),
            None,
            CaptureOptions::default()
                .all(true)
                .to(Some("here"))
                .yes(true),
        )
        .unwrap();
        assert_eq!(code, 0);
    }
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.apps.Stats.values]\nupdate = true"),
        "{t}"
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().all(|p| !p.contains("has no domain")),
        "a value-only layer is fine: {problems:?}"
    );
    let bad = setup_as("Air", "[machine.Air]\n\n[apps.Nope.values]\nx = 1\n");
    assert!(
        Ctx::load(&bad, Some(PathBuf::from("/repo")), Some("Air".into()), None).is_err(),
        "an app without any domain is refused"
    );
}

#[test]
fn an_app_value_is_found_by_the_domain_that_holds_it() {
    let config = "[machine.TestMac]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\nvalues = { w = 1 }\n\n[apps.Other]\ndomain = \"dev.other\"\nvalues = { w = 1 }\n";
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export eu.exelban.Stats -", &dict(&[]));
    sys.set_plist("defaults export dev.other -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    let labels = |rows: &[commands::Row]| -> Vec<String> {
        rows.iter().map(|r| r.entry.label.clone()).collect()
    };
    let domain = Some("eu.exelban.Stats");
    for area in [None, Some("apps")] {
        let rows = commands::collect(&ctx, &state, area, domain).unwrap();
        assert_eq!(labels(&rows), ["Stats w"]);
        let (rows, loose) = commands::search(&ctx, &state, area, domain).unwrap();
        assert_eq!((labels(&rows), loose), (vec!["Stats w".to_string()], false));
    }
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("apps"), domain, options).unwrap();
    assert!(
        sys.called("defaults write eu.exelban.Stats w"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("defaults write dev.other"), "{:?}", sys.calls());
}

#[test]
fn a_plan_quotes_a_domain_for_the_shell() {
    let config = "[machine.TestMac]\n\n[apps.Odd]\ndomain = \"dev.foo;bar\"\nvalues = { w = \"speed\" }\n\n[defaults_whole]\n\"dev.a;b\" = \"w.plist\"\n";
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export dev.foo;bar -", &dict(&[]));
    sys.set_plist("defaults export dev.a;b -", &dict(&[]));
    sys.add_file(Path::new("/repo/w.plist"), &xml(&dict(&[("k", int(1))])));
    let (ctx, state) = load(&sys);
    let described = |name: &str| {
        let rows = commands::collect(&ctx, &state, Some(name), None).unwrap();
        area(name).describe(&ctx, &rows[0].entry)
    };
    let said = described("apps");
    assert!(said.contains("defaults write 'dev.foo;bar' w"), "{said}");
    let said = described("defaults");
    assert!(said.contains("defaults import 'dev.a;b' "), "{said}");
}

fn capture_or_move(sys: &FakeSystem, area: &str, to: Option<&str>, move_in_sync: bool) {
    let (ctx, mut state) = load(sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some(area),
        None,
        CaptureOptions::default()
            .all(true)
            .to(to)
            .move_in_sync(move_in_sync)
            .yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
}

#[test]
fn set_for_an_app_follows_the_key_not_the_table() {
    let sys = setup_as("Air", "[machine.Air.apps.Stats.values]\nother = 1\n\n[machine.Mini]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nupdate = false\n");
    sys.set_plist("defaults export eu.exelban.Stats -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("", "update", "true").app(Some("Stats")),
        None,
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("[apps.Stats.values]\nupdate = true"), "{t}");
    assert!(!t.contains("other = 1\nupdate"), "{t}");
}

#[test]
fn capturing_an_app_value_to_shared_carries_the_domain() {
    let sys = setup_as("Air", "[machine.Air.apps.Nova]\ndomain = \"com.panic.Nova\"\n\n[machine.Air.apps.Nova.values]\ntheme = \"dark\"\n\n[machine.Mini]\n");
    sys.set_plist(
        "defaults export com.panic.Nova -",
        &dict(&[("theme", Value::String("light".into()))]),
    );
    {
        let (_ctx, mut state) = load(&sys);
        state.set("apps/Nova/theme", "s:\"dark\"".into());
        state.save(&sys).unwrap();
    }
    capture_or_move(&sys, "apps", Some("shared"), false);
    let t = text(&sys);
    assert!(
        t.contains("[apps.Nova]\ndomain = \"com.panic.Nova\""),
        "{t}"
    );
    let cfg = heimr::config::Config::parse(&t).unwrap();
    assert!(cfg.desired_for("Mini").is_ok(), "{t}");
    let sys2 = setup_as("Air", "[machine.Air.apps.Nova.values]\ntheme = \"dark\"\n\n[machine.Mini]\n\n[apps.Nova]\ndomain = \"com.panic.Nova\"\n");
    sys2.set_plist(
        "defaults export com.panic.Nova -",
        &dict(&[("theme", Value::String("light".into()))]),
    );
    capture_or_move(&sys2, "apps", Some("here"), true);
    assert!(
        text(&sys2).contains("[machine.Air.apps.Nova.values]\ntheme = \"light\""),
        "{}",
        text(&sys2)
    );
}

#[test]
fn a_terminal_is_never_restarted_even_when_tmux_hides_it_from_the_ancestors() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[apps.iTerm2]\ndomain = \"com.googlecode.iterm2\"\n\n[apps.iTerm2.values]\nHideScrollbar = true\n",
    );
    sys.set_plist(
        "defaults export com.googlecode.iterm2 -",
        &dict(&[("HideScrollbar", Value::Boolean(false))]),
    );
    let me = std::process::id();
    sys.set_output(
        "ps -A -o pid=,ppid=,comm=",
        0,
        format!(
            "    1     0 /sbin/launchd\n  700     1 /Applications/iTerm.app/Contents/MacOS/iTerm2\n  800     1 tmux\n  801   800 -zsh\n {me}   801 /usr/local/bin/heimr\n"
        ),
    );
    sys.set_output("pgrep -x iTerm2", 0, "700\n");
    let (ctx, mut state) = load(&sys);
    state.set("apps/iTerm2/HideScrollbar", "b:false".into());
    commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called("defaults write com.googlecode.iterm2 HideScrollbar"));
    assert!(!sys.called("killall iTerm2"), "{:?}", sys.calls());
    assert!(!sys.called("open -a iTerm2"), "{:?}", sys.calls());
}

#[test]
fn set_app_value() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n",
    );
    let (ctx, mut state) = load(&sys);
    edit::set(
        &ctx,
        &mut state,
        Setting::new("-", "Network_widget", "speed").app(Some("Stats")),
        None,
    )
    .unwrap();
    assert!(
        text(&sys).contains("[apps.Stats.values]\nNetwork_widget = \"speed\""),
        "{}",
        text(&sys)
    );
    assert!(edit::set(
        &ctx,
        &mut state,
        Setting::new("-", "x", "1").app(Some("Nope")),
        None
    )
    .is_err());
}

#[test]
fn apps_restart_and_launch() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\nlaunch = true\n\n[apps.Stats.values]\nNetwork_widget = \"speed\"\nCPU_state = false\n");
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[
            ("Network_widget", s("list")),
            ("CPU_state", Value::Boolean(false)),
        ]),
    );
    sys.add_dir(Path::new("/Applications/Stats.app"));
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    assert_eq!(row_status(&rows, "apps/Stats/Network_widget"), Status::New);
    assert_eq!(row_status(&rows, "apps/Stats/CPU_state"), Status::InSync);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(
        sys.called("defaults write eu.exelban.Stats Network_widget -string speed"),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called("pgrep -x Stats"));
    assert!(
        sys.called("open -a Stats"),
        "not running, so it is launched: {:?}",
        sys.calls()
    );
    sys.set_output("pgrep -x Stats", 0, "123\n");
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[
            ("Network_widget", s("list")),
            ("CPU_state", Value::Boolean(false)),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    assert_eq!(
        row_status(&rows, "apps/Stats/Network_widget"),
        Status::Capture,
        "the last synced value was speed"
    );
    commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        "Network_widget".into(),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(sys.called("killall Stats"), "{:?}", sys.calls());
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[
            ("Network_widget", s("list")),
            ("CPU_state", Value::Boolean(true)),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("apps"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("CPU_state = true"), "{text}");
    assert!(text.contains("Network_widget = \"list\""), "{text}");
}

fn quiet_app(name: &str, process: &str) -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[apps.\"{name}\"]\ndomain = \"dev.test.app\"\nprocess = \"{process}\"\nlaunch = true\n\n[apps.\"{name}\".values]\nk = 1\n"),
    );
    sys.set_plist("defaults export dev.test.app -", &dict(&[]));
    sys
}

fn apply_apps(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("apps"), None, options).unwrap();
}

#[test]
fn a_process_name_with_brackets_or_plus_signs_is_restarted() {
    for (name, pattern) in [
        ("Foo (Beta)", r"pgrep -x Foo \(Beta\)"),
        ("Foo++", r"pgrep -x Foo\+\+"),
        ("zoom.us", r"pgrep -x zoom\.us"),
    ] {
        let sys = quiet_app("Foo", name);
        sys.set_output(pattern, 0, "123\n");
        apply_apps(&sys);
        assert!(sys.called(&format!("killall {name}")), "{:?}", sys.calls());
        assert!(sys.called(&format!("open -a {name}")), "{:?}", sys.calls());
    }
}

#[test]
fn an_app_with_an_umlaut_is_restarted_in_either_unicode_form() {
    let (one, two) = ("\u{dc}bersicht", "U\u{308}bersicht");
    for (listed, runs) in [(one, two), (one, one), (two, one)] {
        let sys = quiet_app("Foo", listed);
        sys.set_output(&format!("pgrep -x {runs}"), 0, "123\n");
        apply_apps(&sys);
        assert!(sys.called(&format!("killall {runs}")), "{:?}", sys.calls());
        let opened = sys
            .calls()
            .iter()
            .filter(|c| c.starts_with("open "))
            .count();
        assert!(opened > 0, "{:?}", sys.calls());
    }
    let sys = quiet_app("Foo", one);
    sys.set_output(&format!("pgrep -x {two}"), 3, "");
    apply_apps(&sys);
    assert!(!sys.called("open "), "{:?}", sys.calls());
}

#[test]
fn an_app_that_saves_its_old_values_on_quitting_gets_the_new_ones() {
    let write = "defaults write dev.test.app k -int 1";
    let saving = || {
        let sys = quiet_app("Foo", "Foo");
        sys.set_output("pgrep -x Foo", 0, "123\n");
        let old = xml(&dict(&[("k", s("old")), ("other", s("kept"))]));
        sys.set_output_after("killall Foo", "defaults export dev.test.app -", 0, old);
        sys
    };
    let sys = saving();
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("apps"), None, options).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    let steps: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c == write || c.starts_with("killall") || c.starts_with("open"))
        .collect();
    assert_eq!(steps[..4], [write, "killall Foo", write, "open -a Foo"]);

    let sys = saving();
    let (mut ctx, mut state) = load(&sys);
    ctx.no_quit = true;
    commands::apply(&ctx, &mut state, Some("apps"), None, options).unwrap();
    assert_eq!(sys.calls().iter().filter(|c| *c == write).count(), 1);
    assert!(!sys.called("killall"), "{:?}", sys.calls());
}

fn since_quitting(sys: &FakeSystem, app: &str) -> Vec<String> {
    let quit = format!("killall {app}");
    let calls = sys.calls();
    calls
        .into_iter()
        .skip_while(|c| *c != quit)
        .filter(|c| !c.starts_with("pgrep") && !c.starts_with("defaults export"))
        .collect()
}

const ONE_VALUE: &str = "[apps.Keeper.values]\nmode = \"new\"\n";

fn keeper(config: &str, now: &[(&str, Value)]) -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[apps.Keeper]\ndomain = \"dev.keeper\"\n\n{config}"),
    );
    sys.set_plist("defaults export dev.keeper -", &dict(now));
    sys.set_output("pgrep -x Keeper", 0, "123\n");
    sys.set_output_after("killall Keeper", "pgrep -x Keeper", 1, "");
    sys
}

#[test]
fn an_app_value_that_cannot_be_written_leaves_the_others_to_be_written() {
    let sys = keeper("[apps.Keeper.values]\na = 1\nb = 2\nc = 3\n", &[]);
    sys.fail_once("defaults write dev.keeper b -int 2");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    let entries: Vec<_> = rows.iter().map(|r| &r.entry).collect();
    let done = heimr::areas::apps::Apps.apply(&ctx, &entries).unwrap();
    assert_eq!(done.keys, ["apps/Keeper/a", "apps/Keeper/c"]);
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    let why = &done.notes[0];
    assert!(why.starts_with("Keeper b: defaults failed: "), "{why}");
}

#[test]
fn a_very_long_app_value_is_imported_before_and_after_the_app_quits() {
    let long = "x".repeat(1_100_000);
    let config = format!("[apps.Keeper.values]\nlong = \"{long}\"\nsize = 3\n");
    let import = "defaults import dev.keeper /tmp/heimr-keeper.plist";
    let options = ApplyOptions::default().yes(true);
    for (only, held, before) in [("long", "old", 1), ("size", &*long, 0)] {
        let sys = keeper(&config, &[("long", s(held)), ("size", int(1))]);
        let (ctx, mut state) = load(&sys);
        let only = format!("Keeper/{only}");
        commands::apply(&ctx, &mut state, Some("apps"), Some(&only), options).unwrap();
        let count = |calls: Vec<String>| calls.iter().filter(|c| *c == import).count();
        assert_eq!(count(since_quitting(&sys, "Keeper")), 1, "{only}");
        assert_eq!(count(sys.calls()), before + 1, "{only}");
        let written = |c: &String| c.starts_with("defaults write dev.keeper long");
        assert!(!sys.calls().iter().any(written), "{only}");
    }
}

#[test]
fn a_restart_keeps_every_value_that_already_matched_the_repo() {
    let config = "[apps.Keeper.values]\nmode = \"new\"\nsize = 3\ndrift = 4\n\n[defaults.\"dev.keeper\"]\nzoom = 2\nwidth = 8\n\n[defaults_reset]\n\"dev.keeper\" = [\"legacy\", \"extra\"]\n";
    let now = [
        ("mode", s("new")),
        ("size", int(1)),
        ("drift", int(5)),
        ("zoom", int(2)),
        ("width", int(9)),
        ("extra", int(1)),
    ];
    let options = ApplyOptions::default().yes(true);
    for (manage, more) in [
        (
            "",
            &[
                "defaults write dev.keeper zoom -int 2",
                "defaults delete dev.keeper legacy",
            ][..],
        ),
        ("[manage]\ndefaults = false\n\n", &[][..]),
    ] {
        let sys = keeper(&format!("{config}\n{manage}"), &now);
        let (ctx, mut state) = load(&sys);
        commands::apply(&ctx, &mut state, Some("apps"), Some("Keeper/size"), options).unwrap();
        let mut steps = vec![
            "killall Keeper",
            "defaults write dev.keeper size -int 3",
            "defaults write dev.keeper mode -string new",
        ];
        steps.extend(more);
        steps.push("open -a Keeper");
        let seen = since_quitting(&sys, "Keeper");
        assert_eq!(seen[..steps.len()], steps, "{seen:?}");
    }
    let sys = keeper(config, &now);
    let (mut ctx, mut state) = load(&sys);
    ctx.no_quit = true;
    commands::apply(&ctx, &mut state, Some("apps"), Some("Keeper/size"), options).unwrap();
    assert!(
        !sys.called("defaults write dev.keeper mode"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_reset_in_the_domain_of_an_app_restarts_it_and_holds() {
    let config = "[defaults_reset]\n\"dev.keeper\" = [\"size\"]\n";
    let delete = "defaults delete dev.keeper size";
    let running = |config: &str| keeper(config, &[("size", int(7))]);
    let options = ApplyOptions::default().all(true).yes(true);
    let sys = running(config);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        area("defaults").describe(&ctx, &rows[0].entry),
        format!("{delete} (reset), then restart Keeper")
    );
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    assert_eq!(
        since_quitting(&sys, "Keeper")[..3],
        ["killall Keeper", delete, "open -a Keeper"]
    );

    for (config, no_quit) in [
        (config.to_string(), true),
        (format!("{config}\n[manage]\napps = false\n"), false),
        ("[defaults.\"dev.keeper\"]\nsize = 8\n".to_string(), false),
    ] {
        let sys = running(&config);
        let (mut ctx, mut state) = load(&sys);
        ctx.no_quit = no_quit;
        commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
        assert!(!sys.called("killall"), "{config}\n{:?}", sys.calls());
    }
}

#[test]
fn slow_to_quit_scenario() {
    if !child() {
        return;
    }
    let (runs, gone) = ((0, b"123\n".to_vec()), (1, Vec::new()));
    let late = [runs.clone(), runs.clone(), runs.clone(), gone];
    for answers in [&late[..], &[runs]] {
        let sys = quiet_app("Foo", "Foo");
        sys.set_outputs_in_order("pgrep -x Foo", answers);
        sys.set_slow("pgrep -x Foo", 250);
        let start = Instant::now();
        apply_apps(&sys);
        println!(
            "quit {} opened {} in time {}",
            sys.called("killall Foo"),
            sys.called("open "),
            start.elapsed() < Duration::from_secs(14)
        );
    }
}

#[test]
fn an_app_that_has_not_quit_yet_is_not_opened_and_named() {
    let out = printed!("slow_to_quit_scenario");
    let (late, never) = out.split_once("quit true opened true").unwrap();
    assert!(!late.contains("has not quit"), "{out}");
    assert!(never.contains("quit true opened false"), "{out}");
    assert!(out.contains("Foo has not quit"), "{out}");
    assert!(!out.contains("in time false"), "{out}");
}

#[test]
fn quit_and_running_again_scenario() {
    if !child() {
        return;
    }
    let again = keeper(ONE_VALUE, &[]);
    let answers = ["123\n", "123\n", "456\n"].map(|pid| (0, pid.into()));
    again.set_outputs_in_order("pgrep -x Keeper", &answers);
    let shared = keeper(ONE_VALUE, &[]);
    shared.set_output("id -u", 0, "501\n");
    shared.set_outputs_in_order("pgrep -x Keeper", &[(0, b"77\n123\n".to_vec())]);
    shared.set_output("pgrep -U 501 -x Keeper", 0, "123\n");
    shared.set_output_after("killall Keeper", "pgrep -U 501 -x Keeper", 1, "");
    for sys in [again, shared] {
        sys.set_output("open -a Keeper", 0, "");
        apply_apps(&sys);
        assert_eq!(
            since_quitting(&sys, "Keeper")[..3],
            [
                "killall Keeper",
                "defaults write dev.keeper mode -string new",
                "open -a Keeper"
            ]
        );
        println!("finished");
    }
}

#[test]
fn an_app_has_quit_when_its_own_processes_are_gone() {
    let out = printed!("quit_and_running_again_scenario");
    assert_eq!(out.matches("finished\n").count(), 2, "{out}");
    assert!(!out.contains("WARN"), "{out}");
}

#[test]
fn an_app_that_only_another_user_runs_is_not_restarted() {
    let sys = keeper(ONE_VALUE, &[]);
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("pgrep -U 501 -x Keeper", 1, "");
    apply_apps(&sys);
    assert!(sys.called("defaults write dev.keeper mode"));
    assert!(!sys.called("killall"), "{:?}", sys.calls());
    assert!(!sys.called("open "), "{:?}", sys.calls());
}

#[test]
fn unclear_process_scenario() {
    if !child() {
        return;
    }
    let sys = quiet_app("Foo", "Foo");
    sys.set_output("pgrep -x Foo", 3, "");
    apply_apps(&sys);
    println!("opened {}", sys.called("open "));
}

#[test]
fn an_app_pgrep_cannot_look_up_is_named() {
    let out = printed!("unclear_process_scenario");
    assert!(
        out.contains("could not determine whether Foo is running"),
        "{out}"
    );
    assert!(out.contains("opened false"), "{out}");
}

#[test]
fn launch_finds_an_app_whose_process_has_another_name() {
    let id = xml(&dict(&[("CFBundleIdentifier", s("dev.test.app"))]));
    for (app, info) in [
        ("/Applications/Weird Name.app", id.as_slice()),
        ("/Applications/Sub/wn-bin.app", b"".as_slice()),
        ("/Users/test/Applications/wn-bin.app", b"".as_slice()),
    ] {
        let sys = quiet_app("Weird", "wn-bin");
        sys.add_file(&Path::new(app).join("Contents/Info.plist"), info);
        apply_apps(&sys);
        assert!(sys.called(&format!("open {app}")), "{:?}", sys.calls());
    }
}

#[test]
fn launch_without_an_app_scenario() {
    if !child() {
        return;
    }
    let sys = quiet_app("Weird", "wn-bin");
    apply_apps(&sys);
    println!("asked {}", sys.called("open -b dev.test.app"));
}

#[test]
fn launch_says_when_it_finds_no_app() {
    let out = printed!("launch_without_an_app_scenario");
    assert!(out.contains("asked true"), "{out}");
    assert!(out.contains("found no app named wn-bin"), "{out}");
}

#[test]
fn unattended_runs_restart_no_apps() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\nlaunch = true\n\n[apps.Stats.values]\nNetwork_widget = \"speed\"\n");
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("Network_widget", s("list"))]),
    );
    sys.add_dir(Path::new("/Applications/Stats.app"));
    sys.set_output("pgrep -x Stats", 0, "123\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    let applied = commands::apply_selected(&ctx, &mut state, &sel, false).unwrap();
    assert!(
        sys.called("defaults write eu.exelban.Stats Network_widget -string speed"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("killall Stats"), "{:?}", sys.calls());
    assert!(!sys.called("open -a Stats"), "{:?}", sys.calls());
    assert!(
        applied
            .notes
            .iter()
            .any(|n| n.contains("Stats keeps its old values")),
        "{:?}",
        applied.notes
    );
}

#[test]
fn an_unattended_run_names_an_app_once() {
    let sys = keeper(
        "launch = true\n\n[apps.Keeper.values]\nmode = 1\nsize = 2\n\n[defaults_reset]\n\"dev.keeper\" = [\"extra\"]\n",
        &[("extra", int(1))],
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, None, None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().filter(|r| r.entry.repo.is_some()).collect();
    let applied = commands::apply_selected(&ctx, &mut state, &sel, false).unwrap();
    assert_eq!(applied.keys.len(), 3, "{:?}", applied.keys);
    assert_eq!(
        applied.notes,
        ["Keeper keeps its old values until it is restarted; unattended runs restart no apps"]
    );
    assert!(!sys.called("killall"), "{:?}", sys.calls());
}

fn row<'a>(rows: &'a [commands::Row], key: &str) -> &'a commands::Row {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

#[test]
fn an_app_value_holding_a_literal_tilde_path_is_in_sync_with_the_repo() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[apps.iTerm2]\ndomain = \"com.googlecode.iterm2\"\n\n[apps.iTerm2.values]\nPrefsCustomFolder = \"~/dotfiles/iterm2\"\n",
    );
    sys.set_plist(
        "defaults export com.googlecode.iterm2 -",
        &dict(&[("PrefsCustomFolder", s("~/dotfiles/iterm2"))]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    let r = row(&rows, "apps/iTerm2/PrefsCustomFolder");
    assert_eq!(r.status, Status::InSync, "{:?}", r.entry);
    commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn no_quit_leaves_a_running_app_alone() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nNetwork_widget = \"speed\"\n");
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("Network_widget", s("list"))]),
    );
    sys.add_dir(Path::new("/Applications/Stats.app"));
    sys.set_output("pgrep -x Stats", 0, "123\n");
    let (mut ctx, mut state) = load(&sys);
    ctx.no_quit = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called("defaults write eu.exelban.Stats Network_widget -string speed"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("killall Stats"), "{:?}", sys.calls());
    assert!(!sys.called("open -a Stats"), "{:?}", sys.calls());
}
