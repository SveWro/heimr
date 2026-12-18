use crate::support::{dict, load, row_status, s, setup_as, text};
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::edit::Setting;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::{commands, edit};
use plist::Value;
use std::path::{Path, PathBuf};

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
