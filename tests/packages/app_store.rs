use crate::support::{child, load, printed, setup_as, text, ONLY_PACKAGES};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::system::System;
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

fn store_mac(list: &[&str]) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    let lists: Vec<(i32, Vec<u8>)> = list.iter().map(|l| (0, l.as_bytes().to_vec())).collect();
    sys.set_outputs_in_order("mas list", &lists);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_full(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
        1,
        "",
        "Error: App 937984704 has not been gotten; use mas get\n",
    );
    sys.set_output(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas get 937984704",
        0,
        "==> Installed Amphetamine (5.3)\n",
    );
    sys
}

#[test]
fn lagging_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac(&["", "", "", "", "937984704  Amphetamine  (5.3)\n"]);
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    println!(
        "state: {:?}",
        state.get("packages/mas/937984704").map(String::from)
    );
    println!(
        "pauses: {}",
        sys.calls()
            .iter()
            .filter(|c| c.starts_with("pause"))
            .count()
    );
}

#[test]
fn a_successful_get_waits_for_mas_list_and_is_reported_as_done() {
    let out = printed!("lagging_scenario");
    assert!(!out.contains("× "), "{out}");
    assert!(out.contains("exit Ok(0)"), "{out}");
    assert!(out.contains("state: Some(\"present\")"), "{out}");
    assert!(out.contains("pauses: 1"), "{out}");
}

#[test]
fn silent_list_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac(&[""]);
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    println!(
        "state: {:?}",
        state.get("packages/mas/937984704").map(String::from)
    );
    println!(
        "pauses: {}",
        sys.calls()
            .iter()
            .filter(|c| c.starts_with("pause"))
            .count()
    );
}

#[test]
fn an_app_mas_list_never_shows_is_not_remembered() {
    let out = printed!("silent_list_scenario");
    assert!(out.contains("still differs"), "{out}");
    assert!(out.contains("state: None"), "{out}");
    assert!(out.contains("pauses: 9"), "{out}");
    assert!(!out.contains("has not been gotten"), "{out}");
}

#[test]
fn a_hanging_mas_list_runs_at_most_three_times_after_an_install() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("mas list", 0, "");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
        0,
        "==> Installed Amphetamine (5.3)\n",
    );
    let (ctx, mut state) = load(&sys);
    sys.set_output_after(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
        "mas list",
        1,
        "",
    );
    let before = sys.calls().len();
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let calls: Vec<String> = sys.calls()[before..].to_vec();
    let install_at = calls
        .iter()
        .position(|c| c.contains("mas install"))
        .unwrap();
    let after_install = calls[install_at..]
        .iter()
        .filter(|c| *c == "mas list")
        .count();
    assert!(
        after_install <= 3,
        "{after_install} calls of `mas list` (60 s timeout each) after a successful install"
    );
}

#[test]
fn app_store_entries_with_a_new_id_are_added_next_to_the_old_one() {
    let sys = setup_as(
        "Air",
        "[packages]\nappstore = [{ name = \"Keynote\", id = 1 }]\n\n[machine.Air]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "1  Keynote  (14.0)\n2  Keynote  (14.1)\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("id = 1") && t.contains("id = 2"), "{t}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let left: Vec<(String, Status)> = rows
        .iter()
        .filter(|r| r.status != Status::InSync)
        .map(|r| (r.entry.label.clone(), r.status))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn mas_parsers() {
    use heimr::areas::packages::parse_mas_list;
    use heimr::search::parse_mas_search;
    let list = parse_mas_list("361285480  Keynote  (14.1)\n497799835  Xcode  (26.0)\n");
    assert_eq!(list.get(&361285480).map(String::as_str), Some("Keynote"));
    let hits = parse_mas_search("6447080018  Activity Bar - Menu Bar Stats   (4.2.3)\n1528819846  Stats Panel - Systemmonitor     (4.2.1)\n");
    assert_eq!(hits[1].id, 1528819846);
    assert_eq!(hits[1].name, "Stats Panel - Systemmonitor");
    assert_eq!(hits[1].version, "4.2.1");
}

#[test]
fn ignore_takes_an_app_store_app_by_its_name() {
    let list = "497799835 Xcode (16.0)\n937984704 Amphetamine (5.3)\n";
    let sys = store_mac(&[list]);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        rows.iter().any(|r| r.entry.id == "mas/497799835"),
        "{:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
    let sys = store_mac(&[list]);
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nignore = [\"xcode\"]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n").as_bytes(),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows.iter().any(|r| r.entry.id == "mas/497799835"),
        "{:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn app_store_apps_still_come_when_brew_info_fails_after_a_failed_bundle() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nformulae = [\"wget\"]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew tap", 0, "");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let install = "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704";
    sys.set_output(install, 0, "==> Installed Amphetamine (5.3)\n");
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 1, "");
    sys.set_output_after(bundle, INFO_CALL, 1, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.called(bundle), "{:?}", sys.calls());
    assert!(sys.called(install), "{code:?} {:?}", sys.calls());
}

#[test]
fn only_a_sign_in_error_skips_mas_get() {
    for (error, gets) in [
        ("Error: Not signed in to the App Store\n", false),
        (
            "Error: Failed to install app for ADAM ID 937984704\nError Domain=ISErrorDomain Code=-128 \"Unknown Error.\"\n",
            false,
        ),
        ("Error: Affinity Designer could not be installed\n", true),
    ] {
        let sys = store_mac(&[""]);
        sys.set_output_full(
            "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
            1,
            "",
            error,
        );
        let (ctx, mut state) = load(&sys);
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            None,
            ApplyOptions::default().all(true).yes(true),
        );
        assert_eq!(
            sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas get 937984704"),
            gets,
            "{error}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn a_mac_without_mas_gets_it_before_the_first_app_store_app() {
    let sys = store_mac(&["", "", "", "937984704  Amphetamine  (5.3)\n"]);
    let mas = Path::new("/opt/homebrew/bin/mas");
    let binary = sys.file(mas).unwrap();
    sys.remove(mas).unwrap();
    sys.set_output("brew install mas", 0, "");
    sys.set_file_after("brew install mas", mas, &binary);
    sys.set_attributes(mas, 0o755, 80);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    let at = |call: &str| sys.calls().iter().position(|c| c.starts_with(call));
    assert!(
        at("brew install mas") < at("/usr/bin/sudo -n /opt/homebrew/bin/mas install"),
        "{:?}",
        sys.calls()
    );
}
