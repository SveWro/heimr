use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::{Status, Val};
use heimr::state::State;
use std::path::{Path, PathBuf};

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn index() -> String {
    let casks = serde_json::json!({
        "onedrive": {"desc": "Cloud storage", "names": ["OneDrive"], "version": "25.1",
                     "raw_artifacts": [[":uninstall", {":pkgutil": "com.microsoft.OneDrive", ":delete": ["/Applications/OneDrive.app"]}], [":pkg", ["OneDrive.pkg"]]]},
        "telegram": {"desc": "Messaging app", "names": ["Telegram for macOS"], "version": "13.1.0,283357",
                     "conflicts_with_args": {":cask": ["telegram@beta"]},
                     "raw_artifacts": [[":app", ["Telegram.app"]]]},
        "telegram-desktop": {"desc": "Desktop client for Telegram", "names": ["Telegram Desktop"], "version": "7.3.3",
                     "conflicts_with_args": {":cask": ["telegram-desktop@beta"]},
                     "raw_artifacts": [[":app", ["Telegram.app"], {":target": "Telegram Desktop.app"}]]},
        "eclipse-ide": {"desc": "Eclipse IDE", "names": ["Eclipse IDE for Eclipse Committers"], "version": "4.41,2026-09",
                     "raw_artifacts": [[":app", ["Eclipse.app"]]]},
        "eclipse-cpp": {"desc": "Eclipse for C/C++", "names": ["Eclipse IDE for C/C++ Developers"], "version": "4.41,2026-09",
                     "raw_artifacts": [[":app", ["Eclipse.app"], {":target": "Eclipse CPP.app"}]]},
        "eclipse-java": {"desc": "Eclipse for Java", "names": ["Eclipse IDE for Java Developers"], "version": "4.41,2026-09",
                     "raw_artifacts": [[":app", ["Eclipse.app"], {":target": "Eclipse Java.app"}]]}
    });
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": casks
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn mac(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.add_file(Path::new(INDEX), index().as_bytes());
    sys
}

fn rows_of(sys: &FakeSystem) -> Vec<(String, String, Option<Val>)> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("packages"), None)
        .unwrap()
        .into_iter()
        .map(|r| {
            (
                r.entry.id.to_string(),
                format!("{:?}", r.status),
                r.entry.mac.clone(),
            )
        })
        .collect()
}

#[test]
fn eclipse_by_hand_is_offered_as_the_cask_that_installs_eclipse_app() {
    let sys = mac(ONLY_PACKAGES);
    sys.add_dir(Path::new("/Applications/Eclipse.app"));
    let rows = rows_of(&sys);
    let offered: Vec<&String> = rows.iter().map(|(id, _, _)| id).collect();
    assert!(
        offered.contains(&&"cask/eclipse-ide".to_string()),
        "Eclipse.app by hand is offered as {offered:?}"
    );
}

#[test]
fn listed_telegram_desktop_does_not_claim_telegram_app() {
    let sys = mac(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"telegram-desktop\"]\n"
    ));
    sys.add_dir(Path::new("/Applications/Telegram.app"));
    let rows = rows_of(&sys);
    let td = rows
        .iter()
        .find(|(id, _, _)| id == "cask/telegram-desktop")
        .unwrap();
    assert!(
        !matches!(td.2, Some(Val::Manual(_))),
        "Telegram.app (another app) counts as telegram-desktop installed by hand: {td:?}"
    );
}

#[test]
fn takeover_scenario() {
    if !child() {
        return;
    }
    let sys = mac(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"telegram-desktop\"]\n"
    ));
    sys.add_dir(Path::new("/Applications/Telegram.app"));
    sys.set_output("test -w /Applications/Telegram.app", 0, "");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/telegram-desktop"),
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    println!("bundle called: {}", sys.called(BUNDLE));
}

#[test]
fn apply_does_not_claim_a_takeover_of_another_app() {
    let out = printed!("takeover_scenario");
    assert!(
        !out.contains("took over /Applications/Telegram.app"),
        "{out}"
    );
}

#[test]
fn guard_scenario() {
    if !child() {
        return;
    }
    let sys = mac(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"telegram-desktop\"]\n"
    ));
    sys.add_dir(Path::new("/Applications/Telegram.app/Contents/_MASReceipt"));
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/telegram-desktop"),
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    println!("bundle called: {}", sys.called(BUNDLE));
}

#[test]
fn telegram_desktop_installs_next_to_the_app_store_telegram() {
    let out = printed!("guard_scenario");
    assert!(out.contains("bundle called: true"), "{out}");
}

#[test]
fn telegram_by_hand_next_to_brew_telegram_desktop_stays_visible() {
    let sys = mac(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"telegram-desktop\"]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[],"casks":[{"token":"telegram-desktop","full_token":"telegram-desktop","installed":"7.3.3","version":"7.3.3","outdated":false,"pinned":false,"auto_updates":true,"artifacts":[{"app":["Telegram.app",{"target":"Telegram Desktop.app"}]}]}]}"#,
    );
    sys.add_dir(Path::new("/Applications/Telegram Desktop.app"));
    sys.add_dir(Path::new("/Applications/Telegram.app"));
    let rows = rows_of(&sys);
    assert!(
        rows.iter().any(|(id, _, _)| id == "cask/telegram"),
        "Telegram.app by hand is hidden: {rows:?}"
    );
}

#[test]
fn bitcoin_scenario() {
    if !child() {
        return;
    }
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"bitcoin-core": {"desc": "Bitcoin client", "names": ["Bitcoin Core"], "version": "32.1",
                   "raw_artifacts": [[":app", ["Bitcoin-Qt.app"], {":target": "Bitcoin Core.app"}]]}}
    });
    let sys = mac(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"bitcoin-core\"]\n"
    ));
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.add_dir(Path::new("/Applications/Bitcoin-Qt.app"));
    sys.set_output("test -w /Applications/Bitcoin-Qt.app", 0, "");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/bitcoin-core"),
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    println!(
        "brewfile: {:?}",
        sys.removed_text(Path::new("/tmp/heimr-Brewfile"))
    );
}

#[test]
fn bitcoin_qt_by_hand_is_not_said_to_be_taken_over() {
    let out = printed!("bitcoin_scenario");
    assert!(
        !out.contains("took over /Applications/Bitcoin-Qt.app"),
        "{out}"
    );
}

#[test]
fn search_shows_the_app_name_homebrew_installs() {
    let idx = heimr::search::parse_index(index().as_bytes()).unwrap();
    let p = idx
        .get(heimr::search::Kind::Cask, "telegram-desktop")
        .unwrap();
    assert_eq!(p.apps, ["Telegram Desktop.app"]);
    assert!(
        p.names.iter().all(|n| !n.ends_with(".app")),
        "{:?}",
        p.names
    );
}

#[test]
fn capture_adopts_the_cask_that_installs_eclipse_app() {
    let sys = mac(ONLY_PACKAGES);
    sys.add_dir(Path::new("/Applications/Eclipse.app"));
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("\"eclipse-ide\""), "{text}");
}

fn font_index() -> String {
    let casks = serde_json::json!({
        "font-input": {"desc": "Input font", "names": ["Input"], "version": "1.2",
                       "raw_artifacts": [[":font", ["Input_Fonts/InputMono/InputMono/InputMono-Regular.ttf"]]]},
        "work-louder-input": {"desc": "Work Louder Input", "names": ["Input"], "version": "1.0",
                       "raw_artifacts": [[":app", ["input.app"]]]},
        "font-lemon": {"desc": "Lemon font", "names": ["Lemon"], "version": "latest",
                       "raw_artifacts": [[":font", ["Lemon-Regular.ttf"]]]},
        "lemonlime": {"desc": "Lemon LIME", "names": ["lemonlime"], "version": "0.3.6",
                       "raw_artifacts": [[":app", ["lemon.app"]]]}
    });
    let payload =
        serde_json::json!({"metadata": {"generated_at": 1}, "formulae": {}, "casks": casks});
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

#[test]
fn an_app_by_hand_is_offered_as_a_font_cask() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), ONLY_PACKAGES.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew tap", 0, "");
    sys.add_file(Path::new(INDEX), font_index().as_bytes());
    sys.add_dir(Path::new("/Applications/lemon.app"));
    sys.add_dir(Path::new("/Applications/input.app"));
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let state = State::load(&sys, &ctx.state_path).unwrap();
    let offered: Vec<String> = commands::collect(&ctx, &state, Some("packages"), None)
        .unwrap()
        .into_iter()
        .map(|r| r.entry.id.to_string())
        .collect();
    assert!(
        !offered.iter().any(|id| id.starts_with("cask/font-")),
        "apps installed by hand are offered as font casks: {offered:?}"
    );
}

fn index_json() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {
            "handbrake": {"desc": "Open-source video transcoder available for Linux, Mac, and Windows", "executables": ["HandBrakeCLI"]},
            "wget": {"desc": "Internet file retriever", "executables": ["wget"]}
        },
        "casks": {
            "handbrake-app": {"desc": "Open-source video transcoder", "names": ["HandBrake"], "version": "1.11.2", "auto_updates": true, "raw_artifacts": [[":app", ["HandBrake.app"]]]},
            "mullvad-vpn": {"desc": "VPN client", "names": ["Mullvad VPN"], "version": "2026.5", "raw_artifacts": [[":pkg", ["x.pkg"]]]},
            "stats": {"desc": "System monitor for the menu bar", "names": ["Stats"], "version": "3.0.16", "auto_updates": true, "raw_artifacts": [[":app", ["Stats.app"]]]}
        },
        "cask_renames": {"handbrake": "handbrake-app"}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

#[test]
fn search_ranking() {
    use heimr::search::{parse_index, rank, Kind};
    let idx = parse_index(index_json().as_bytes()).unwrap();
    let hits = rank(&idx, "handbrake", &[Kind::Formula, Kind::Cask]);
    assert_eq!(hits[0].0.name, "handbrake");
    assert_eq!(hits[1].0.name, "handbrake-app");
    assert_eq!(hits.len(), 2);
    let vpn = rank(&idx, "vpn", &[Kind::Cask]);
    assert_eq!(vpn[0].0.name, "mullvad-vpn");
    assert!(vpn[0].0.pkg);
    assert_eq!(
        idx.cask_renames.get("handbrake").map(String::as_str),
        Some("handbrake-app")
    );
    let cli = rank(&idx, "HandBrakeCLI", &[Kind::Formula, Kind::Cask]);
    assert_eq!(cli[0].0.name, "handbrake");
    let app = rank(&idx, "Stats", &[Kind::Formula, Kind::Cask]);
    assert_eq!(app[0].0.name, "stats");
}

#[test]
fn capitals_in_a_tap_and_an_alias_still_match_what_homebrew_reports() {
    let sys = mac(
        "[machine.TestMac]\n\n[packages]\ntaps = [\"FelixKratz/formulae\"]\nformulae = [\"FelixKratz/formulae/sketchybar\", \"python\"]\n",
    );
    sys.set_output("brew tap", 0, "felixkratz/formulae\n");
    let info = serde_json::json!({
        "formulae": [
            {"name": "sketchybar", "full_name": "felixkratz/formulae/sketchybar",
             "versions": {"stable": "2.22.1"},
             "installed": [{"version": "2.22.1", "installed_on_request": true}]},
            {"name": "python@3.13", "full_name": "python@3.13", "aliases": ["python", "python3"],
             "versions": {"stable": "3.13.1"},
             "installed": [{"version": "3.13.1", "installed_on_request": true}]}
        ],
        "casks": []
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    let rows = rows_of(&sys);
    for (id, status, _) in &rows {
        assert_eq!(status, "InSync", "{id}: {rows:?}");
    }
    assert_eq!(rows.len(), 3, "{rows:?}");
}

#[test]
fn capitals_in_a_listed_formula_or_cask_do_not_list_it_a_second_time() {
    let sys = mac("[machine.TestMac]\n\n[packages]\nformulae = [\"Wget\"]\ncasks = [\"Stats\"]\n");
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[{"name":"wget","full_name":"wget","installed":[{"installed_on_request":true}]}],"casks":[{"token":"stats","full_token":"stats"}]}"#,
    );
    let rows = rows_of(&sys);
    for (id, status, _) in &rows {
        assert_eq!(status, "InSync", "{id}: {rows:?}");
    }
    assert_eq!(rows.len(), 2, "{rows:?}");
}

#[test]
fn a_listed_formula_or_cask_in_another_spelling_still_shows_its_update() {
    let sys = mac("[machine.TestMac]\n\n[packages]\nformulae = [\"Wget\"]\ncasks = [\"Stats\"]\n");
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[{"name":"wget","full_name":"wget","linked_keg":"1.24","installed":[{"version":"1.24","installed_on_request":true}],"versions":{"stable":"1.25"},"revision":0,"outdated":true,"pinned":false}],"casks":[{"token":"stats","full_token":"stats","installed":"2.0","version":"2.1","outdated":true,"pinned":false,"auto_updates":null,"bundle_short_version":null}]}"#,
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    for id in ["formula/Wget", "cask/Stats"] {
        let row = rows.iter().find(|r| r.entry.id == id).unwrap();
        let newer = row.entry.versions.as_ref().and_then(|v| v.newer());
        assert!(newer.is_some(), "{id}: {:?}", row.entry.versions);
    }
}

#[test]
fn an_added_cask_is_applied_next_to_an_app_store_copy_or_a_leftover_folder() {
    let listed = r#"[\"/Applications/OneDrive.app\"]"#;
    let with_suite = index().replace(
        listed,
        r#"[\"/Applications/OneDrive.app\",\"/Applications/Suite\"]"#,
    );
    assert!(with_suite.contains("/Applications/Suite"), "{with_suite}");
    for (path, first) in [
        (
            "/Applications/OneDrive.app/Contents/_MASReceipt",
            "<absent>",
        ),
        ("/Applications/Suite/Fonts", "<absent>"),
        ("/Applications/OneDrive.app/Contents/MacOS", "by-hand"),
        ("/Applications/Suite/Helper.app", "by-hand"),
    ] {
        let sys = mac("[machine.TestMac]\n");
        sys.add_file(Path::new(INDEX), with_suite.as_bytes());
        sys.add_dir(Path::new(path));
        let (ctx, mut state) = load(&sys);
        heimr::search::add(&ctx, &mut state, "onedrive", Default::default(), "shared").unwrap();
        assert_eq!(state.get("packages/cask/onedrive"), Some(first), "{path}");
        let (ctx, state) = load(&sys);
        let rows =
            commands::collect(&ctx, &state, Some("packages"), Some("cask/onedrive")).unwrap();
        assert_eq!(rows[0].status, Status::Apply, "{path}: {:?}", rows[0].entry);
    }
}

#[test]
fn an_app_store_copy_is_not_taken_for_a_listed_installer_cask() {
    let sys = mac("[machine.TestMac]\n\n[packages]\ncasks = [\"onedrive\"]\n");
    sys.add_dir(Path::new("/Applications/OneDrive.app/Contents/_MASReceipt"));
    let rows = rows_of(&sys);
    let onedrive = rows.iter().find(|(id, _, _)| id == "cask/onedrive");
    assert!(
        !matches!(onedrive, Some((_, _, Some(Val::Manual(_))))),
        "{rows:?}"
    );
}
