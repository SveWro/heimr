use crate::support::{child, load, printed, row_status, ONLY_PACKAGES};
use heimr::commands::{self, ApplyOptions, UndoOptions};
use heimr::fake::FakeSystem;
use heimr::journal;
use heimr::model::Status;
use heimr::system::System;
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const REMOVE: &str = "brew uninstall --formula --force jq";

fn formula(name: &str, needs: &[&str]) -> serde_json::Value {
    let needs: Vec<_> = needs
        .iter()
        .map(|n| serde_json::json!({"full_name": n, "version": "1.0"}))
        .collect();
    serde_json::json!({
        "name": name,
        "full_name": name,
        "versions": {"stable": "1.0"},
        "revision": 0,
        "outdated": false,
        "pinned": false,
        "linked_keg": "1.0",
        "installed": [{"version": "1.0", "installed_on_request": true, "runtime_dependencies": needs}]
    })
}

fn info(formulae: &[serde_json::Value], casks: &[&str]) -> String {
    let casks: Vec<_> = casks
        .iter()
        .map(|c| {
            serde_json::json!({
                "token": c, "full_token": c, "installed": "1.0", "version": "1.0",
                "outdated": false, "pinned": false, "auto_updates": true,
                "bundle_short_version": "1.0"
            })
        })
        .collect();
    serde_json::json!({"formulae": formulae, "casks": casks}).to_string()
}

fn mac(packages: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let config = format!("{ONLY_PACKAGES}[packages]\n{packages}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
    sys.set_output("code --list-extensions", 0, "");
    sys.set_output("npm ls -g --json --depth=0", 0, r#"{"dependencies":{}}"#);
    sys.set_output("go env GOBIN", 0, "\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.set_output("uv tool list", 0, "");
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys.set_output(BUNDLE, 0, "");
    sys
}

fn installed(packages: &str, before: &str, then: &str) -> FakeSystem {
    let sys = mac(packages);
    sys.set_output(INFO_CALL, 0, before);
    sys.set_output_after(BUNDLE, INFO_CALL, 0, then);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert!(sys.called(BUNDLE), "{:?}", sys.calls());
    sys
}

fn with_jq() -> FakeSystem {
    let then = info(&[formula("wget", &[]), formula("jq", &[])], &[]);
    let before = info(&[formula("wget", &[])], &[]);
    installed("formulae = [\"jq\", \"wget\"]\n", &before, &then)
}

fn undo(sys: &FakeSystem, packages: bool, filter: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = UndoOptions::default().packages(packages).yes(true);
    commands::undo(&ctx, &mut state, None, filter, options).unwrap()
}

fn removals(sys: &FakeSystem) -> Vec<String> {
    let mut calls = sys.calls();
    calls.retain(|c| c.contains(" uninstall") || c.starts_with("/usr/bin/trash"));
    calls
}

#[test]
fn only_a_package_that_run_installed_is_recorded() {
    let sys = with_jq();
    let (ctx, _) = load(&sys);
    let (runs, _) = journal::runs(&ctx);
    let keys: Vec<&str> = runs[0].run.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["packages/formula/jq"]);
}

#[test]
fn a_package_goes_only_when_asked_for_and_stays_gone() {
    let sys = with_jq();
    assert_eq!(undo(&sys, false, None), 0);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    sys.set_output(REMOVE, 0, "Uninstalling jq\n");
    let rest = info(&[formula("wget", &[])], &[]);
    sys.set_output_after(REMOVE, INFO_CALL, 0, rest);
    assert_eq!(undo(&sys, true, None), 0);
    assert_eq!(removals(&sys), [REMOVE]);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/formula/jq"), Status::Capture);
    let bundles = |sys: &FakeSystem| sys.calls().iter().filter(|c| *c == BUNDLE).count();
    let before = bundles(&sys);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(bundles(&sys), before);
    assert!(journal::runs(&ctx).0.is_empty());
}

#[test]
fn a_service_of_an_installed_package_stops_first() {
    const LIST: &str = "brew services list --json";
    const STOP: &str = "brew services stop jq";
    let sys = with_jq();
    sys.set_output(LIST, 0, r#"[{"name":"jq","status":"started","user":"test","file":"/Users/test/Library/LaunchAgents/homebrew.mxcl.jq.plist"}]"#);
    sys.set_output(STOP, 0, "");
    sys.set_output_after(STOP, LIST, 0, "[]");
    sys.set_output(REMOVE, 0, "Uninstalling jq\n");
    sys.set_output_after(REMOVE, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(undo(&sys, true, None), 0);
    let mut calls = sys.calls();
    calls.retain(|c| c == STOP || c == REMOVE);
    assert_eq!(calls, [STOP, REMOVE]);
}

#[test]
fn a_package_named_on_its_own_needs_no_flag() {
    let sys = with_jq();
    sys.set_output(REMOVE, 0, "Uninstalling jq\n");
    sys.set_output_after(REMOVE, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(undo(&sys, false, Some("jq")), 0);
    assert_eq!(removals(&sys), [REMOVE]);
}

#[test]
fn a_package_something_else_needs_by_now_stays() {
    let sys = with_jq();
    let now = info(&[formula("jq", &[]), formula("yq", &["jq"])], &[]);
    sys.set_output(INFO_CALL, 0, now);
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_package_that_is_gone_already_is_not_removed_again() {
    let sys = with_jq();
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_package_seen_missing_is_the_users_when_it_comes_back() {
    let sys = with_jq();
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(undo(&sys, true, None), 1);
    sys.set_output(INFO_CALL, 0, info(&[formula("jq", &[])], &[]));
    assert_eq!(undo(&sys, true, None), 0);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_missing_package_is_noted_even_when_the_rest_is_declined() {
    let then = info(&[formula("jq", &[]), formula("wget", &[])], &[]);
    let sys = installed("formulae = [\"jq\", \"wget\"]\n", EMPTY_INFO, &then);
    sys.set_output(INFO_CALL, 0, info(&[formula("wget", &[])], &[]));
    let (ctx, mut state) = load(&sys);
    let options = UndoOptions::default().packages(true);
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(code, 2);
    let runs = journal::runs(&ctx).0;
    let keys: Vec<&str> = runs[0].run.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["packages/formula/wget"]);
}

#[test]
fn a_package_whose_installation_failed_is_the_users_once_it_is_there() {
    let sys = mac("formulae = [\"jq\", \"wget\"]\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(BUNDLE, 1, "Installing jq has failed!\n");
    let wget = info(&[formula("wget", &[])], &[]);
    sys.set_output_after(BUNDLE, INFO_CALL, 0, wget);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let _ = commands::apply(&ctx, &mut state, Some("packages"), None, options);
    let both = [formula("jq", &[]), formula("wget", &[])];
    sys.set_output(INFO_CALL, 0, info(&both, &[]));
    undo(&sys, true, None);
    let gone = removals(&sys);
    assert!(!gone.iter().any(|c| c.contains("jq")), "{gone:?}");
}

#[test]
fn a_package_of_a_run_that_was_cut_off_stays() {
    let sys = with_jq();
    let (ctx, _) = load(&sys);
    let mut recorded = journal::runs(&ctx).0.remove(0);
    recorded.run.changes[0].after = None;
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn packages_off_scenario() {
    if !child() {
        return;
    }
    let sys = with_jq();
    let config = String::from_utf8(sys.file(Path::new("/repo/heimr.toml")).unwrap()).unwrap();
    let off = config.replace("[manage]\n", "[manage]\npackages = false\n");
    assert_ne!(off, config);
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    println!("code {}", undo(&sys, true, None));
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    println!("kept {}", journal::runs(&load(&sys).0).0.len());
}

#[test]
fn no_package_goes_while_packages_are_switched_off() {
    let out = printed!("packages_off_scenario");
    let why =
        "left out: formula jq: packages is switched off for TestMac with [manage] packages = false";
    for said in [why, "code 1", "kept 1"] {
        assert!(out.contains(said), "{said}\n{out}");
    }
}

#[test]
fn no_package_goes_while_the_config_does_not_load() {
    let sys = with_jq();
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine\n");
    let ctx = heimr::ctx::Ctx::without_config(
        &sys,
        Some("/repo".into()),
        Some("TestMac".into()),
        Some("/state.json".into()),
    );
    let mut state = heimr::state::State::load(&sys, Path::new("/state.json")).unwrap();
    let options = UndoOptions::default().packages(true).yes(true);
    let code = commands::undo(&ctx.unwrap(), &mut state, None, None, options).unwrap();
    assert_eq!(code, 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn no_section_scenario() {
    if !child() {
        return;
    }
    let sys = with_jq();
    let config = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let gone = config.replace("[machine.TestMac]", "[machine.Other]");
    let gone = format!("{gone}\n[machine.Another]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), gone.as_bytes());
    let ctx = heimr::ctx::Ctx::load_with(
        &sys,
        Some("/repo".into()),
        Some("TestMac".into()),
        Some("/state.json".into()),
        true,
    )
    .unwrap();
    assert!(ctx.has_no_section());
    let mut state = heimr::state::State::load(&sys, Path::new("/state.json")).unwrap();
    let options = UndoOptions::default().packages(true).yes(true);
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    println!("code {code}, removals {}", removals(&sys).len());
}

#[test]
fn no_package_goes_while_this_mac_has_no_section() {
    let out = printed!("no_section_scenario");
    for said in [
        "heimr.toml has no [machine.TestMac] section",
        "code 1, removals 0",
    ] {
        assert!(out.contains(said), "{said}\n{out}");
    }
}

#[test]
fn no_package_goes_while_the_base_does_not_load() {
    let sys = with_jq();
    sys.add_file(Path::new("/repo/base.toml"), b"[packages\n");
    let ctx = heimr::ctx::Ctx::without_config(
        &sys,
        Some("/repo".into()),
        Some("TestMac".into()),
        Some("/state.json".into()),
    );
    let mut state = heimr::state::State::load(&sys, Path::new("/state.json")).unwrap();
    let options = UndoOptions::default().packages(true).yes(true);
    let code = commands::undo(&ctx.unwrap(), &mut state, None, None, options).unwrap();
    assert_eq!(code, 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

fn with_zed(formulae: &str, more: &[serde_json::Value]) -> FakeSystem {
    let packages = format!("casks = [\"zed\"]\n{formulae}");
    let sys = installed(&packages, EMPTY_INFO, &info(more, &["zed"]));
    sys.set_output(
        "brew info --cask --json=v2 zed",
        0,
        r#"{"formulae":[],"casks":[{"token":"zed","artifacts":[{"app":["Zed.app"]}]}]}"#,
    );
    sys.add_file(Path::new("/Applications/Zed.app/Contents/Info.plist"), b"x");
    sys
}

#[test]
fn an_app_that_is_there_by_hand_now_does_not_go_with_the_run() {
    const INDEX: &str =
        "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";
    let sys = with_zed("", &[]);
    let casks = serde_json::json!({"zed": {"names": ["Zed"], "version": "1.0", "raw_artifacts": [[":app", ["Zed.app"]]]}});
    let payload =
        serde_json::json!({"metadata": {"generated_at": 1}, "formulae": {}, "casks": casks});
    let index = serde_json::json!({"payload": payload.to_string(), "signatures": []});
    sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
    sys.set_output("test -w /Applications/Zed.app", 0, "");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    assert!(sys.exists(Path::new("/Applications/Zed.app")));
}

#[test]
fn running_scenario() {
    if !child() {
        return;
    }
    let sys = with_zed("", &[]);
    let quiet = b"/sbin/launchd\n".to_vec();
    sys.set_outputs_in_order("ps -A -o comm=", &[(0, quiet), (0, ZED_RUNS.into())]);
    println!("exit {}", undo(&sys, true, None));
    println!("removals {}", removals(&sys).len());
    let (ctx, _) = load(&sys);
    println!("left {}", journal::runs(&ctx).0[0].run.changes.len());
}

const ZED_RUNS: &str = "/sbin/launchd\n/Applications/Zed.app/Contents/MacOS/zed\n";

#[test]
fn open_app_scenario() {
    if !child() {
        return;
    }
    let (jq, node) = (formula("jq", &[]), formula("node", &[]));
    let sys = with_zed("formulae = [\"jq\", \"node\"]\n", &[jq, node]);
    sys.set_output("ps -A -o comm=", 0, ZED_RUNS);
    let now = info(&[formula("jq", &[]), formula("node", &[])], &["zed"]);
    let mut now: serde_json::Value = serde_json::from_str(&now).unwrap();
    now["casks"][0]["depends_on"] = serde_json::json!({"formula": ["node"]});
    sys.set_output(INFO_CALL, 0, now.to_string());
    now["formulae"].as_array_mut().unwrap().remove(0);
    sys.set_output(REMOVE, 0, "Uninstalling jq\n");
    sys.set_output_after(REMOVE, INFO_CALL, 0, now.to_string());
    println!("exit {}", undo(&sys, true, None));
    println!("removals {:?}", removals(&sys));
    println!("again {}", undo(&sys, true, None));
}

#[test]
fn an_open_app_holds_back_only_itself_and_what_it_needs() {
    let out = printed!("open_app_scenario");
    for said in [
        "Zed is running; quit it, then run the command again",
        "node is needed by zed",
        "Took back 1 of 1 change.",
        "exit 0",
        "removals [\"brew uninstall --formula --force jq\"]",
        "again 1",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
}

#[test]
fn passed_over_scenario() {
    if !child() {
        return;
    }
    let sys = with_jq();
    let config = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let config = config.replace("defaults = false\n", "");
    let config = config + "\n[defaults.\"dev.t\"]\nk = 1\n";
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let mine = crate::support::dict(&[("k", crate::support::int(7))]);
    sys.set_plist("defaults export dev.t -", &mine);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    let (ctx, _) = load(&sys);
    let runs = journal::runs(&ctx).0;
    assert_eq!(runs.len(), 2);
    journal::save(&ctx, &runs[0].path, &runs[1].run).unwrap();
    journal::save(&ctx, &runs[1].path, &runs[0].run).unwrap();
    println!("undone {}", undo(&sys, false, None));
}

#[test]
fn a_newer_run_that_only_installed_packages_is_named() {
    let out = printed!("passed_over_scenario");
    assert!(out.contains("Took back 1 of 1 change."), "{out}");
    let said = "installed 1 package, which stays; heimr undo --packages offers it";
    assert!(out.contains(said), "{out}");
    assert!(out.contains("the newer run of 20"), "{out}");
}

#[test]
fn a_running_app_stays_and_undo_names_itself_as_the_next_step() {
    let out = printed!("running_scenario");
    for said in ["exit 1", "removals 0", "left 1", "heimr undo --packages"] {
        assert!(out.contains(said), "{said}: {out}");
    }
    assert!(!out.contains("heimr prune"), "{out}");
    assert!(
        out.contains("does not take back its settings and data"),
        "{out}"
    );
}

const STORE_GO: &str = "/usr/bin/sudo -n /opt/homebrew/bin/mas uninstall 937984704";

fn with_store_app(listed: &str, app: &str) -> FakeSystem {
    let sys = mac("appstore = [{ name = \"Amphetamine\", id = 937984704 }]\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let get = "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704";
    sys.set_output(get, 0, "==> Installed Amphetamine (5.3)\n");
    sys.set_output_after(get, "mas list", 0, format!("937984704  {listed}  (5.3)\n"));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    sys.add_file(&Path::new(app).join("Contents/_MASReceipt/receipt"), b"x");
    sys.set_output(STORE_GO, 0, "==> Uninstalled Amphetamine\n");
    sys.set_output_after(STORE_GO, "mas list", 0, "");
    sys
}

const STORE_APP: &str = "/Applications/Amphetamine.app";

#[test]
fn an_open_app_from_the_app_store_stays() {
    let runs = format!("/sbin/launchd\n{STORE_APP}/Contents/MacOS/Amphetamine\n");
    let sys = with_store_app("Amphetamine", STORE_APP);
    sys.set_output("ps -A -o comm=", 0, runs.as_str());
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    let quiet = b"/sbin/launchd\n".to_vec();
    let answers = [(0, quiet.clone()), (0, runs.clone().into_bytes())];
    sys.set_outputs_in_order("ps -A -o comm=", &answers);
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    sys.set_outputs_in_order("ps -A -o comm=", &[(0, quiet)]);
    assert_eq!(undo(&sys, true, None), 0);
    assert_eq!(removals(&sys), [STORE_GO]);
}

#[test]
fn an_open_app_whose_name_the_app_store_translates_stays() {
    let sys = with_store_app("Wachhalter", STORE_APP);
    let ask = "mdfind kMDItemAppStoreAdamID == 937984704";
    sys.set_output(ask, 0, format!("{STORE_APP}\n"));
    let runs = format!("{STORE_APP}/Contents/MacOS/Amphetamine\n");
    sys.set_output("ps -A -o comm=", 0, runs);
    assert_eq!(undo(&sys, true, None), 1);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_package_the_state_held_as_missing_waits_for_the_user_after_undo() {
    let sys = with_jq();
    let (_, mut state) = load(&sys);
    state.set("packages/formula/jq", heimr::model::Val::Absent.canon());
    state.save(&sys).unwrap();
    sys.set_output(REMOVE, 0, "Uninstalling jq\n");
    let rest = info(&[formula("wget", &[])], &[]);
    sys.set_output_after(REMOVE, INFO_CALL, 0, rest);
    assert_eq!(undo(&sys, true, None), 0);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/formula/jq"), Status::Capture);
}

#[test]
fn a_dock_written_after_an_install_can_be_undone_when_the_run_was_cut_off() {
    let sys = mac("casks = [\"zed\"]\n");
    let config = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let config = config.replace("dock = false\n", "")
        + "\n[dock]\nleft = [\"/Applications/Zed.app\", \"/Applications/Safari.app\"]\n";
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output_after(BUNDLE, INFO_CALL, 0, info(&[], &["zed"]));
    for app in ["Safari", "Mail"] {
        sys.add_dir(&Path::new("/Applications").join(format!("{app}.app")));
    }
    sys.set_file_after(BUNDLE, Path::new("/Applications/Zed.app/Contents/x"), b"x");
    crate::support::dock_export(&sys, &["/Applications/Mail.app"]);
    let left = |sys: &FakeSystem| {
        let out = sys.run("defaults", &["export", "com.apple.dock", "-"]);
        let now = heimr::plistutil::parse_dict(&out.unwrap().stdout);
        heimr::areas::dock::parse_tiles(now.get("persistent-apps"), Path::new("/Users/test"))
    };
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(
        left(&sys),
        ["/Applications/Zed.app", "/Applications/Safari.app"]
    );
    let mut recorded = journal::runs(&ctx).0.remove(0);
    recorded.run.ended = false;
    for change in &mut recorded.run.changes {
        change.after = None;
    }
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
    assert_eq!(undo(&sys, false, None), 0);
    assert_eq!(left(&sys), ["/Applications/Mail.app"]);
}

#[test]
fn a_needed_package_does_not_hold_back_the_others() {
    let then = info(&[formula("jq", &[]), formula("wget", &[])], &[]);
    let sys = installed("formulae = [\"jq\", \"wget\"]\n", EMPTY_INFO, &then);
    let needed = [formula("jq", &[]), formula("yq", &["jq"])];
    let now = [&needed[..], &[formula("wget", &[])]].concat();
    sys.set_output(INFO_CALL, 0, info(&now, &[]));
    let remove = "brew uninstall --formula --force wget";
    sys.set_output(remove, 0, "Uninstalling wget\n");
    sys.set_output_after(remove, INFO_CALL, 0, info(&needed, &[]));
    assert_eq!(undo(&sys, true, None), 0);
    assert_eq!(removals(&sys), [remove]);
    let (ctx, _) = load(&sys);
    assert_eq!(journal::runs(&ctx).0[0].run.changes.len(), 1);
}

#[test]
fn a_package_that_was_there_before_the_run_is_not_recorded() {
    let sys = mac("formulae = [\"jq\"]\n");
    sys.set_output(INFO_CALL, 0, info(&[formula("jq", &[])], &[]));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let jq = rows.iter().find(|r| r.entry.key() == "packages/formula/jq");
    let entry = &jq.unwrap().entry;
    assert!(entry.mac.is_some());
    let recording = journal::begin(&ctx, journal::Origin::Terminal);
    journal::before(&ctx, &[entry], &[]);
    let mut moved = entry.clone();
    moved.mac = None;
    journal::before(&ctx, &[&moved], &[]);
    drop(recording);
    assert!(journal::runs(&ctx).0.is_empty());
}

fn with_versions(npm: &str, go_there: bool) -> FakeSystem {
    const GO: &str = "go install -C / example.com/hey@v0.1.4";
    const BUILT: &str = "go version -m /Users/test/go/bin/hey";
    let sys = mac("npm = [\"typescript@5.8\"]\ngo = [\"example.com/hey@v0.1.4\"]\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(NPM_LS, 0, npm);
    let there = r#"{"dependencies":{"typescript":{"version":"5.8.3"}}}"#;
    sys.set_output_after(BUNDLE, NPM_LS, 0, there);
    sys.add_file(Path::new("/Users/test/go/bin/hey"), b"binary");
    let built = "hey: go1.27.4\n\tpath\texample.com/hey\n\tmod\texample.com/hey\tv0.1.4\th1:a=\n";
    sys.set_output(
        BUILT,
        i32::from(!go_there),
        if go_there { built } else { "" },
    );
    sys.set_output(GO, 0, "");
    sys.set_output_after(GO, BUILT, 0, built);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert_eq!(code, 0);
    sys
}

const NPM_LS: &str = "npm ls -g --json --depth=0";
const NPM_REMOVE: &str = "npm uninstall -g typescript";

#[test]
fn a_tool_listed_with_a_version_goes_with_the_run_that_brought_it() {
    let sys = with_versions("{\"dependencies\":{}}", false);
    sys.set_output(NPM_REMOVE, 0, "removed 1 package\n");
    sys.set_output_after(NPM_REMOVE, NPM_LS, 0, r#"{"dependencies":{}}"#);
    assert_eq!(undo(&sys, true, None), 0);
    let hey = Path::new("/Users/test/go/bin/hey");
    assert!(!sys.exists(hey), "{:?}", sys.calls());
    assert!(sys.called(NPM_REMOVE), "{:?}", sys.calls());
    let (ctx, _) = load(&sys);
    assert!(journal::runs(&ctx).0.is_empty());
}

#[test]
fn a_tool_that_stays_behind_its_formula_is_not_taken_back() {
    const UNINSTALL: &str = "brew uninstall --formula --force node";
    let sys = mac("formulae = [\"node\"]\nnpm = [\"typescript\"]\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output_after(BUNDLE, INFO_CALL, 0, info(&[formula("node", &[])], &[]));
    let there = r#"{"dependencies":{"typescript":{"version":"5.8.3"}}}"#;
    sys.set_output_after(BUNDLE, NPM_LS, 0, there);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    sys.set_output(NPM_REMOVE, 1, "EACCES\n");
    sys.set_output(UNINSTALL, 0, "");
    sys.set_output_after(UNINSTALL, INFO_CALL, 0, EMPTY_INFO);
    sys.without_tool_after(UNINSTALL, "npm");
    assert_eq!(undo(&sys, true, None), 1);
    let (runs, _) = journal::runs(&ctx);
    let left: Vec<&str> = runs[0].run.changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(left, ["packages/npm/typescript"]);
}

#[test]
fn a_tool_that_was_there_in_another_version_is_not_recorded() {
    let older = r#"{"dependencies":{"typescript":{"version":"5.7.0"}}}"#;
    for (go_there, runs) in [(true, 0), (false, 1)] {
        let sys = with_versions(older, go_there);
        let (ctx, _) = load(&sys);
        let (found, _) = journal::runs(&ctx);
        assert_eq!(found.len(), runs);
        let changes = found.iter().flat_map(|r| &r.run.changes);
        for change in changes {
            assert_eq!(change.key, "packages/go/example.com/hey@v0.1.4");
        }
    }
}

const CRATES: &str = "/Users/test/.cargo/.crates2.json";

const TRUNK: &[u8] =
    br#"{"installs":{"trunk 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#;

fn from_tap(full: &str) -> serde_json::Value {
    let mut formula = formula(full.rsplit('/').next().unwrap_or(full), &[]);
    formula["full_name"] = full.into();
    formula
}

#[test]
fn a_tap_and_its_formula_go_together() {
    const ONE: &str = "brew uninstall --formula --force me/tap/one";
    const UNTAP: &str = "brew untap me/tap";
    let packages = "taps = [\"me/tap\"]\nformulae = [\"me/tap/one\"]\n";
    let sys = mac(packages);
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    let then = info(&[from_tap("me/tap/one")], &[]);
    sys.set_output_after(BUNDLE, INFO_CALL, 0, then);
    sys.set_output_after(BUNDLE, "brew tap", 0, "me/tap\n");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    sys.set_output(ONE, 0, "");
    sys.set_output_after(ONE, INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(UNTAP, 0, "");
    sys.set_output_after(UNTAP, "brew tap", 0, "");
    assert_eq!(undo(&sys, true, None), 0);
    let mut calls = sys.calls();
    calls.retain(|c| c == ONE || c == UNTAP);
    assert_eq!(calls, [ONE, UNTAP]);
    assert!(journal::runs(&ctx).0.is_empty());
    let (_, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/tap/me/tap"), Status::Capture);
}

#[test]
fn a_crate_goes_with_the_run_that_installed_it() {
    const REMOVAL: &str = "cargo uninstall trunk";
    let sys = mac("cargo = [\"trunk\"]\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_file_after(BUNDLE, Path::new(CRATES), TRUNK);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert!(sys.file(Path::new(CRATES)).is_some(), "{:?}", sys.calls());
    sys.set_output(REMOVAL, 0, "");
    sys.set_file_after(REMOVAL, Path::new(CRATES), br#"{"installs":{}}"#);
    assert_eq!(undo(&sys, true, None), 0);
    assert!(sys.called(REMOVAL), "{:?}", sys.calls());
    assert!(journal::runs(&ctx).0.is_empty());
}
