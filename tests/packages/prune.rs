use crate::support::{child, load, printed, setup_as, ONLY_PACKAGES};
use heimr::areas::packages::PackageKind;
use heimr::commands::StatusOptions;
use heimr::fake::FakeSystem;
use heimr::prune::PruneOptions;
use heimr::{commands, prune};
use std::path::{Path, PathBuf};

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

const APP: &str = "/Applications/LM Studio.app";

const ZAP_CALL: &str = "brew info --cask --json=v2 lm-studio";

const PLIST: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>ai.elementlabs.lmstudio</string></dict></plist>";

const SUPPORT: &str = "/Users/test/Library/Application Support/LM Studio/config.json";

const CACHE: &str = "/Users/test/Library/Caches/ai.elementlabs.lmstudio/cache.db";

const SHIPIT: &str = "/Users/test/Library/Caches/ai.elementlabs.lmstudio.ShipIt/update";

const OTHER_CACHE: &str = "/Users/test/Library/Caches/ai.elementlabs.other/keep";

const FOREIGN_CACHE: &str = "/Users/test/Library/Caches/com.example.editor/keep";

const ABOVE: &str = "/Users/test/../Shared/LM Studio/shared.txt";

const OUTSIDE: &str = "/Library/Application Support/LM Studio/shared.json";

const MODELS: &str = "/Users/test/.lmstudio/models/model.gguf";

const ZED: &str = r#"{"token":"zed","full_token":"zed","installed":"1.0","version":"1.0","outdated":false,"pinned":false,"auto_updates":true,"bundle_short_version":"1.0"}"#;

const JQ: &str = r#"{"name":"jq","full_name":"jq","installed":[{"version":"1.8.1","installed_on_request":true}],"linked_keg":"1.8.1","versions":{"stable":"1.8.1"},"revision":0,"outdated":false,"pinned":false}"#;

fn zap_info() -> String {
    serde_json::json!({
        "formulae": [],
        "casks": [{
            "token": "lm-studio",
            "artifacts": [
                {"uninstall": [{"quit": ["ai.elementlabs.lmstudio"]}]},
                {"app": ["LM Studio.app"]},
                {"zap": [{
                    "trash": [
                        "~/Library/Application Support/LM Studio",
                        "~/Library/Caches/ai.elementlabs.lmstudio*",
                        "~/Library/Preferences/ai.elementlabs.lmstudio.plist",
                        "~/Library/Caches",
                        "~/../Shared/LM Studio",
                        "~/*lmstudio",
                        "/Library/Application Support/LM Studio"
                    ],
                    "rmdir": "~/.lmstudio"
                }]}
            ]
        }]
    })
    .to_string()
}

fn setup(packages: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\n{packages}").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys
}

fn by_hand(packages: &str) -> FakeSystem {
    let sys = setup(packages);
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"lm-studio": {"desc": "Run local LLMs", "names": ["LM Studio"], "version": "0.4.27,2", "auto_updates": true, "raw_artifacts": [[":app", ["LM Studio.app"]]]}}
    });
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.add_file(&Path::new(APP).join("Contents/Info.plist"), PLIST);
    for f in [
        SUPPORT,
        CACHE,
        SHIPIT,
        OTHER_CACHE,
        FOREIGN_CACHE,
        OUTSIDE,
        MODELS,
        ABOVE,
    ] {
        sys.add_file(Path::new(f), b"data");
    }
    sys.set_output(&format!("test -w {APP}"), 0, "");
    sys.set_output(ZAP_CALL, 0, zap_info());
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn run(sys: &FakeSystem, list: &[&str], options: PruneOptions) -> i32 {
    let (ctx, _) = load(sys);
    prune::named(&ctx, &names(list), options).unwrap()
}

fn exists(sys: &FakeSystem, path: &str) -> bool {
    sys.file_text(Path::new(path)).is_some()
}

fn trashed(sys: &FakeSystem) -> Vec<String> {
    sys.calls()
        .into_iter()
        .filter(|c| c.starts_with("/usr/bin/trash"))
        .collect()
}

fn removals(sys: &FakeSystem) -> Vec<String> {
    sys.calls()
        .into_iter()
        .filter(|c| {
            c.contains(" uninstall")
                || c.contains(" --uninstall-extension")
                || c.starts_with("/usr/bin/trash")
                || c.starts_with("brew untap")
        })
        .collect()
}

#[test]
fn an_app_installed_by_hand_is_only_previewed_without_yes() {
    let sys = by_hand("");
    assert_eq!(run(&sys, &["lm-studio"], PruneOptions::default()), 2);
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
    assert!(exists(&sys, &format!("{APP}/Contents/Info.plist")));
}

#[test]
fn an_app_installed_by_hand_goes_to_the_trash_and_its_leftovers_stay() {
    let sys = by_hand("");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        0
    );
    assert_eq!(trashed(&sys), [format!("/usr/bin/trash -s {APP}")]);
    assert!(!exists(&sys, &format!("{APP}/Contents/Info.plist")));
    for f in [SUPPORT, CACHE, SHIPIT, MODELS] {
        assert!(exists(&sys, f), "{f} went without --zap");
    }
}

#[test]
fn zap_moves_the_leftovers_in_the_home_folder_and_nothing_else() {
    let sys = by_hand("");
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        0
    );
    for f in [SUPPORT, CACHE, SHIPIT] {
        assert!(!exists(&sys, f), "{f} is a leftover the cask names");
    }
    for f in [OTHER_CACHE, FOREIGN_CACHE, OUTSIDE, MODELS, ABOVE] {
        assert!(exists(&sys, f), "{f} must stay");
    }
    let calls = trashed(&sys);
    assert!(
        !calls
            .iter()
            .any(|c| c.split(" /").any(|p| p == "Users/test/Library/Caches")),
        "the whole Caches folder must never go: {calls:?}"
    );
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("/usr/bin/trash -s "), "{calls:?}");
    assert!(
        !calls[1].starts_with("/usr/bin/trash -s"),
        "one leftover that cannot move must not hold back the others: {calls:?}"
    );
}

#[test]
fn the_app_name_and_the_id_both_name_an_app_installed_by_hand() {
    for name in ["LM Studio", "cask/lm-studio", "lm-studio"] {
        let sys = by_hand("");
        assert_eq!(run(&sys, &[name], PruneOptions::default()), 2, "{name}");
    }
}

#[test]
fn a_running_app_is_not_moved() {
    let sys = by_hand("");
    sys.set_output(
        "ps -A -o comm=",
        0,
        format!("/sbin/launchd\n{APP}/Contents/MacOS/LM Studio\n"),
    );
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        1
    );
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
    assert!(exists(&sys, &format!("{APP}/Contents/Info.plist")));
}

#[test]
fn another_app_with_a_longer_name_does_not_count_as_running() {
    let sys = by_hand("");
    sys.set_output(
        "ps -A -o comm=",
        0,
        "/Applications/LM Studio.app Beta.app/Contents/MacOS/LM Studio\n",
    );
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        0
    );
}

#[test]
fn an_app_the_terminal_may_not_change_is_not_moved() {
    let sys = by_hand("");
    sys.set_output(&format!("test -w {APP}"), 1, "");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        1
    );
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn an_app_that_came_with_an_installer_is_refused() {
    let sys = by_hand("");
    sys.set_output(
        &format!("pkgutil --file-info {APP}"),
        0,
        "volume: /\npath: /Applications/LM Studio.app\n\npkgid: com.example.lmstudio\n",
    );
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_package_in_the_repo_is_refused() {
    let sys = setup("formulae = [\"jq\"]\n");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    assert_eq!(run(&sys, &["jq"], PruneOptions::default().yes(true)), 2);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn an_app_by_hand_that_the_repo_lists_is_refused() {
    let sys = by_hand("casks = [\"lm-studio\"]\n");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn an_ignored_package_is_refused() {
    let sys = by_hand("ignore = [\"lm-studio\"]\n");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn an_ignored_app_store_app_is_refused_by_its_name() {
    let sys = setup("ignore = [\"424389933\"]\n");
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    assert_eq!(
        run(&sys, &["Final Cut Pro"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn an_unknown_name_is_not_found() {
    let sys = by_hand("");
    assert_eq!(
        run(&sys, &["nothing-here"], PruneOptions::default().yes(true)),
        4
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn one_refused_name_stops_the_others_too() {
    let sys = by_hand("");
    assert_eq!(
        run(
            &sys,
            &["lm-studio", "nothing-here"],
            PruneOptions::default().yes(true)
        ),
        4
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_dependency_is_left_to_homebrew() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[{"name":"libyaml","full_name":"libyaml","installed":[{"version":"0.2.5","installed_on_request":false}],"versions":{"stable":"0.2.5"},"revision":0,"outdated":false,"pinned":false}],"casks":[]}"#,
    );
    assert_eq!(
        run(&sys, &["libyaml"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_cargo_crate_is_left_to_cargo() {
    let sys = setup("");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"trunk 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    assert_eq!(run(&sys, &["trunk"], PruneOptions::default().yes(true)), 2);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_name_for_two_packages_is_refused() {
    let sys = setup("");
    let foo = r#"{"name":"foo","full_name":"foo","installed":[{"version":"1.0","installed_on_request":true}],"versions":{"stable":"1.0"},"revision":0,"outdated":false,"pinned":false}"#;
    let foo_cask = r#"{"token":"foo","full_token":"foo","installed":"1.0","version":"1.0","outdated":false,"pinned":false,"auto_updates":false,"bundle_short_version":null}"#;
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{foo}],"casks":[{foo_cask}]}}"#),
    );
    assert_eq!(run(&sys, &["foo"], PruneOptions::default().yes(true)), 2);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{foo}],"casks":[{foo_cask}]}}"#),
    );
    sys.set_output("brew uninstall --cask --force foo", 0, "");
    sys.set_output_after(
        "brew uninstall --cask --force foo",
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{foo}],"casks":[]}}"#),
    );
    assert_eq!(
        run(&sys, &["cask/foo"], PruneOptions::default().yes(true)),
        0,
        "the id with its kind is unambiguous"
    );
}

#[test]
fn an_unmanaged_cask_from_homebrew_is_uninstalled_by_homebrew() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    let call = "brew uninstall --cask --force zed";
    sys.set_output(
        call,
        0,
        "==> Uninstalling Cask zed\n==> Purging files for version 1.0 of Cask zed\n",
    );
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 0);
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn zap_reaches_homebrew_for_a_cask() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    let call = "brew uninstall --cask --force --zap zed";
    sys.set_output(call, 0, "==> Uninstalling Cask zed\n");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(
        run(&sys, &["zed"], PruneOptions::default().zap(true).yes(true)),
        0
    );
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn zap_is_left_out_for_a_formula() {
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    let call = "brew uninstall --formula --force jq";
    sys.set_output(call, 0, "");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(
        run(&sys, &["jq"], PruneOptions::default().zap(true).yes(true)),
        0
    );
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn homebrew_asking_for_a_password_is_retried_once() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    let call = "brew uninstall --cask --force zed";
    sys.set_outputs_in_order("/usr/bin/sudo -n true", &[(1, Vec::new()), (0, Vec::new())]);
    sys.set_outputs_in_order(
        call,
        &[
            (1, b"sudo: a password is required\n".to_vec()),
            (0, b"==> Uninstalling Cask zed\n".to_vec()),
        ],
    );
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 0);
    assert_eq!(removals(&sys), [call, call]);
}

#[test]
fn a_mix_of_refusals_is_wrong_usage() {
    let sys = setup("formulae = [\"jq\"]\n");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    assert_eq!(
        run(
            &sys,
            &["jq", "nothing-here"],
            PruneOptions::default().yes(true)
        ),
        2
    );
}

#[test]
fn an_unmanaged_formula_is_uninstalled_by_homebrew() {
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    let call = "brew uninstall --formula --force jq";
    sys.set_output(
        call,
        0,
        "Uninstalling /opt/homebrew/Cellar/jq/1.8.1... (20 files, 1MB)\n",
    );
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(run(&sys, &["jq"], PruneOptions::default().yes(true)), 0);
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn a_package_homebrew_could_not_remove_is_reported() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    sys.set_output_full(
        "brew uninstall --cask --force zed",
        1,
        "",
        "Error: zed: it is busy\n",
    );
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 1);
}

#[test]
fn an_app_store_app_waits_for_the_password() {
    let sys = setup("");
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    assert_eq!(
        run(&sys, &["Final Cut Pro"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn app_store_password_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    run(&sys, &["Final Cut Pro"], PruneOptions::default().yes(true));
}

#[test]
fn an_app_store_app_that_needs_a_password_says_how_to_enter_it() {
    let out = printed!("app_store_password_scenario");
    assert!(
        out.contains("left out because it needs a password: Final Cut Pro"),
        "{out}"
    );
    assert!(
        out.contains("; run heimr prune in a terminal to enter it"),
        "{out}"
    );
    assert!(
        out.contains("Nothing removed; 1 App Store app was left out."),
        "{out}"
    );
}

#[test]
fn app_store_preview_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    run(&sys, &["Final Cut Pro"], PruneOptions::default());
}

#[test]
fn an_app_store_app_is_shown_with_its_name_and_its_id() {
    let out = printed!("app_store_preview_scenario");
    assert!(out.contains("Final Cut Pro (424389933)"), "{out}");
}

#[test]
fn an_app_store_app_is_removed_through_sudo() {
    let sys = setup("");
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let call = "/usr/bin/sudo -n /opt/homebrew/bin/mas uninstall 424389933";
    sys.set_output(call, 0, "==> Uninstalled Final Cut Pro\n");
    sys.set_output_after(call, "mas list", 0, "");
    assert_eq!(
        run(&sys, &["Final Cut Pro"], PruneOptions::default().yes(true)),
        0
    );
    assert_eq!(removals(&sys), [call]);
    let calls = sys.calls();
    let store = calls.iter().position(|c| c == call).expect("mas ran");
    let given_up = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k ran");
    assert!(store < given_up, "{calls:?}");
}

fn tools_mac() -> FakeSystem {
    let sys = setup("");
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"typescript":{"version":"5.9.2"}}}"#,
    );
    sys.set_output("uv tool list", 0, "black v24.2.0\n- black\n- blackd\n");
    sys.set_output("code --list-extensions", 0, "editorconfig.editorconfig\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    for (tool, module) in [
        ("gopls", "golang.org/x/tools/gopls"),
        ("htmltest", "github.com/wjdp/htmltest"),
    ] {
        let path = format!("/Users/test/go/bin/{tool}");
        sys.add_file(Path::new(&path), b"binary");
        sys.set_output(
            &format!("go version -m {path}"),
            0,
            format!("{path}: go1.26.0\n\tpath\t{module}\n"),
        );
    }
    sys
}

#[test]
fn npm_uv_vscode_and_go_tools_go_with_their_own_commands() {
    let sys = tools_mac();
    for (call, list, empty) in [
        (
            "npm uninstall -g typescript",
            "npm ls -g --json --depth=0",
            r#"{"dependencies":{}}"#,
        ),
        ("uv tool uninstall black", "uv tool list", ""),
        (
            "code --uninstall-extension editorconfig.editorconfig",
            "code --list-extensions",
            "",
        ),
    ] {
        sys.set_output(call, 0, "");
        sys.set_output_after(call, list, 0, empty);
    }
    assert_eq!(
        run(
            &sys,
            &[
                "typescript",
                "black",
                "EditorConfig.EditorConfig",
                "golang.org/x/tools/gopls"
            ],
            PruneOptions::default().yes(true)
        ),
        0
    );
    let calls = removals(&sys);
    for call in [
        "npm uninstall -g typescript",
        "uv tool uninstall black",
        "code --uninstall-extension editorconfig.editorconfig",
        "/usr/bin/trash -s /Users/test/go/bin/gopls",
    ] {
        assert!(calls.iter().any(|c| c == call), "{call} missing: {calls:?}");
    }
    assert!(!exists(&sys, "/Users/test/go/bin/gopls"));
    assert!(exists(&sys, "/Users/test/go/bin/htmltest"));
}

#[test]
fn a_tool_that_refuses_is_still_there() {
    let sys = tools_mac();
    sys.set_output_full(
        "npm uninstall -g typescript",
        1,
        "",
        "npm error code EACCES\n",
    );
    assert_eq!(
        run(&sys, &["typescript"], PruneOptions::default().yes(true)),
        1
    );
}

#[test]
fn prune_without_names_still_hands_everything_to_brew_bundle() {
    let sys = by_hand("");
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn homebrew_removes_nothing_but_what_is_named() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{JQ}],"casks":[{ZED}]}}"#),
    );
    for call in [
        "brew uninstall --cask --force zed",
        "brew uninstall --formula --force jq",
    ] {
        sys.set_output(call, 0, "");
    }
    sys.set_output_after(
        "brew uninstall --formula --force jq",
        INFO_CALL,
        0,
        EMPTY_INFO,
    );
    assert_eq!(
        run(&sys, &["zed", "jq"], PruneOptions::default().yes(true)),
        0
    );
    for call in [
        "brew uninstall --cask --force zed",
        "brew uninstall --formula --force jq",
    ] {
        let env = sys.environment_of(call).expect("brew ran");
        assert!(
            env.iter()
                .any(|(k, v)| k == "HOMEBREW_NO_AUTOREMOVE" && v == "1"),
            "{call} may let Homebrew remove other formulae: {env:?}"
        );
    }
}

#[test]
fn an_ignored_extension_in_another_case_is_refused_and_hidden() {
    let sys = setup("ignore = [\"editorconfig.editorconfig\"]\n");
    sys.set_output("code --list-extensions", 0, "EditorConfig.EditorConfig\n");
    assert_eq!(
        run(
            &sys,
            &["EditorConfig.EditorConfig"],
            PruneOptions::default().yes(true)
        ),
        2
    );
    assert_eq!(
        run(
            &sys,
            &["editorconfig.editorconfig"],
            PruneOptions::default().yes(true)
        ),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows
            .iter()
            .any(|r| r.entry.id.package_of(PackageKind::Vscode).is_some()),
        "status still shows the ignored extension"
    );
}

const TAP_FOO: &str = r#"{"name":"foo","full_name":"user/tap/foo","installed":[{"version":"1.0","installed_on_request":true}],"versions":{"stable":"1.0"},"revision":0,"outdated":false,"pinned":false}"#;

#[test]
fn a_formula_from_a_tap_ignored_by_its_short_name_is_refused() {
    let sys = setup("ignore = [\"foo\"]\n");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{TAP_FOO}],"casks":[]}}"#),
    );
    assert_eq!(run(&sys, &["foo"], PruneOptions::default().yes(true)), 2);
    assert_eq!(
        run(&sys, &["user/tap/foo"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn ignore_scenario() {
    if !child() {
        return;
    }
    let sys = setup("ignore = [\"user/tap/foo\"]\n");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{TAP_FOO}],"casks":[]}}"#),
    );
    let _ = run(&sys, &["foo"], PruneOptions::default().yes(true));
}

#[test]
fn a_formula_ignored_by_its_full_name_is_not_called_a_dependency() {
    let out = printed!("ignore_scenario");
    assert!(
        out.contains("foo is listed under [packages] ignore"),
        "{out}"
    );
    assert!(!out.contains("dependency"), "{out}");
}

#[test]
fn an_app_that_a_cask_from_another_tap_installed_is_left_alone() {
    let sys = by_hand("");
    let nightly = r#"{"token":"lm-studio-nightly","full_token":"someone/tap/lm-studio-nightly","installed":"0.5","version":"0.5","outdated":false,"pinned":false,"auto_updates":false,"bundle_short_version":null,"artifacts":[{"app":["LM Studio.app"]}]}"#;
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{nightly}]}}"#),
    );
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        4
    );
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows.iter().any(|r| r.entry.id == "cask/lm-studio"),
        "status calls the app installed by hand"
    );
}

#[test]
fn an_app_renamed_by_its_cask_counts_as_installed_by_homebrew() {
    let sys = by_hand("");
    let renamed = r#"{"token":"lms","full_token":"someone/tap/lms","installed":"0.5","version":"0.5","outdated":false,"pinned":false,"auto_updates":false,"bundle_short_version":null,"artifacts":[{"app":["LMS.app",{"target":"LM Studio.app"}]}]}"#;
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{renamed}]}}"#),
    );
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        4
    );
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn every_copy_of_an_app_installed_by_hand_goes() {
    let sys = by_hand("");
    let second = "/Users/test/Applications/LM Studio.app";
    sys.add_file(&Path::new(second).join("Contents/Info.plist"), PLIST);
    sys.set_output(&format!("test -w {second}"), 0, "");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        0
    );
    assert_eq!(trashed(&sys), [format!("/usr/bin/trash -s {APP} {second}")]);
    assert!(!exists(&sys, &format!("{second}/Contents/Info.plist")));
}

#[test]
fn leftovers_stay_when_the_app_could_not_go() {
    let sys = by_hand("");
    sys.set_output_full(
        &format!("/usr/bin/trash -s {APP}"),
        1,
        "",
        "trash: permission denied\n",
    );
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        1
    );
    for f in [SUPPORT, CACHE, SHIPIT] {
        assert!(exists(&sys, f), "{f} went although the app stayed");
    }
    assert_eq!(trashed(&sys).len(), 1, "{:?}", sys.calls());
}

#[test]
fn leftovers_stay_when_trash_reports_success_but_the_app_is_still_there() {
    let sys = by_hand("");
    sys.set_output(&format!("/usr/bin/trash -s {APP}"), 0, "");
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        1
    );
    assert!(exists(&sys, &format!("{APP}/Contents/Info.plist")));
    for f in [SUPPORT, CACHE, SHIPIT] {
        assert!(exists(&sys, f), "{f} went although the app stayed");
    }
}

#[test]
fn an_app_store_app_left_out_without_a_password_still_exits_2() {
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let call = "brew uninstall --formula --force jq";
    sys.set_output(call, 0, "");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(
        run(
            &sys,
            &["jq", "Final Cut Pro"],
            PruneOptions::default().yes(true)
        ),
        2
    );
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_tool_whose_list_cannot_be_read_afterwards_is_not_counted_as_removed() {
    let sys = setup("");
    sys.set_output("code --list-extensions", 0, "editorconfig.editorconfig\n");
    let call = "code --uninstall-extension editorconfig.editorconfig";
    sys.set_output_full(call, 1, "", "Error: extension is in use\n");
    sys.set_output_after(call, "code --list-extensions", 1, "");
    assert_eq!(
        run(
            &sys,
            &["editorconfig.editorconfig"],
            PruneOptions::default().yes(true)
        ),
        1
    );
}

fn homeless_mac() -> FakeSystem {
    let mut sys = FakeSystem::new("TestMac");
    sys.home_dir = PathBuf::from("/");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\n").as_bytes(),
    );
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"lm-studio": {"desc": "", "names": ["LM Studio"], "version": "1", "auto_updates": true, "raw_artifacts": [[":app", ["LM Studio.app"]]]}}
    });
    sys.add_file(
        Path::new("/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.add_file(&Path::new(APP).join("Contents/Info.plist"), PLIST);
    sys.add_file(Path::new(OUTSIDE), b"data");
    sys.set_output(&format!("test -w {APP}"), 0, "");
    sys.set_output("ps -A -o comm=", 0, "");
    sys.set_output(
        ZAP_CALL,
        0,
        serde_json::json!({"casks": [{"artifacts": [{"zap": [{"trash": ["/Library/Application Support/LM Studio"]}]}]}]}).to_string(),
    );
    sys
}

#[test]
fn without_a_proper_home_folder_no_leftover_moves() {
    let sys = homeless_mac();
    let (ctx, _) = load(&sys);
    let _ = prune::named(
        &ctx,
        &names(&["lm-studio"]),
        PruneOptions::default().zap(true).yes(true),
    )
    .unwrap();
    assert!(exists(&sys, OUTSIDE), "{:?}", sys.calls());
    assert_eq!(
        trashed(&sys),
        [format!("/usr/bin/trash -s {APP}")],
        "the app is found once even when the home folder is /"
    );
}

fn leftover_mac(pattern: &str, files: &[String]) -> FakeSystem {
    let sys = by_hand("");
    for f in files {
        sys.add_file(Path::new(f), b"data");
    }
    sys.set_output(
        ZAP_CALL,
        0,
        serde_json::json!({"casks": [{"artifacts": [{"zap": [{"trash": [pattern]}]}]}]})
            .to_string(),
    );
    sys
}

#[test]
fn a_standard_folder_in_another_spelling_stays() {
    let keep = "/Users/test/library/caches/other/keep".to_string();
    let sys = leftover_mac("~/library/caches", std::slice::from_ref(&keep));
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        0
    );
    assert!(exists(&sys, &keep), "{:?}", sys.calls());
}

#[test]
fn a_pattern_that_matches_much_of_a_standard_folder_is_left_alone() {
    let plists: Vec<String> = (0..12)
        .map(|i| format!("/Users/test/Library/Preferences/com.example.app{i}.plist"))
        .collect();
    let sys = leftover_mac("~/Library/Preferences/*.plist", &plists);
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        0
    );
    for f in &plists {
        assert!(exists(&sys, f), "{f} went: {:?}", sys.calls());
    }
    let few: Vec<String> = (0..3)
        .map(|i| format!("/Users/test/Library/Preferences/ai.elementlabs.lmstudio{i}.plist"))
        .collect();
    let sys = leftover_mac("~/Library/Preferences/ai.elementlabs.lmstudio*.plist", &few);
    assert_eq!(
        run(
            &sys,
            &["lm-studio"],
            PruneOptions::default().zap(true).yes(true)
        ),
        0
    );
    for f in &few {
        assert!(!exists(&sys, f), "{f} is a leftover the cask names");
    }
}

#[test]
fn an_app_is_not_moved_when_ps_does_not_answer() {
    let sys = by_hand("");
    sys.set_output("ps -A -o comm=", 1, "");
    assert_eq!(
        run(&sys, &["lm-studio"], PruneOptions::default().yes(true)),
        1
    );
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn owner_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand("");
    sys.set_output(&format!("test -w {APP}"), 1, "");
    sys.set_output(&format!("stat -f %u {APP}"), 0, "0\n");
    sys.set_output("id -u", 0, "501\n");
    let _ = run(&sys, &["lm-studio"], PruneOptions::default().yes(true));
}

#[test]
fn an_app_of_another_user_is_named_as_such() {
    let out = printed!("owner_scenario");
    assert!(
        out.contains("/Applications/LM Studio.app belongs to another user"),
        "{out}"
    );
    assert!(!out.contains("App Management"), "{out}");
}

#[test]
fn only_crates_get_no_prune_hint_in_status() {
    if child() {
        let sys = setup("");
        sys.add_file(
            Path::new("/Users/test/.cargo/.crates2.json"),
            br#"{"installs":{"trunk 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
        );
        let (ctx, mut state) = load(&sys);
        let _ = commands::status(
            &ctx,
            &mut state,
            Some("packages"),
            None,
            StatusOptions::default(),
        );
        return;
    }
    let out = printed!("only_crates_get_no_prune_hint_in_status");
    assert!(out.contains("cargo trunk"), "{out}");
    assert!(!out.contains("heimr prune <name>"), "{out}");
}

fn perforce_mac() -> FakeSystem {
    let sys = setup("");
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"p4v": {"desc": "Perforce tools", "names": ["P4V"], "version": "1", "auto_updates": false, "raw_artifacts": [[":app", ["p4v.app", "p4merge.app"]]]}}
    });
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    for app in ["/Applications/p4v.app", "/Applications/p4merge.app"] {
        sys.add_file(&Path::new(app).join("Contents/Info.plist"), PLIST);
        sys.set_output(&format!("test -w {app}"), 0, "");
    }
    sys.set_output(
        "brew info --cask --json=v2 p4v",
        0,
        r#"{"casks":[{"artifacts":[]}]}"#,
    );
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys
}

#[test]
fn naming_one_app_of_a_cask_with_several_is_refused() {
    let sys = perforce_mac();
    assert_eq!(
        run(
            &sys,
            &["p4merge"],
            PruneOptions::default().zap(true).yes(true)
        ),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    assert_eq!(
        run(&sys, &["p4merge", "p4v"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn part_scenario() {
    if !child() {
        return;
    }
    let sys = perforce_mac();
    let _ = run(&sys, &["p4merge"], PruneOptions::default().yes(true));
}

#[test]
fn the_refusal_names_the_cask_and_all_its_apps() {
    let out = printed!("part_scenario");
    assert!(
        out.contains("p4merge is one of several apps of the cask p4v"),
        "{out}"
    );
    assert!(
        out.contains("heimr removes only whole casks, and this one includes p4merge and p4v"),
        "{out}"
    );
    assert!(out.contains("heimr prune p4v"), "{out}");
}

#[test]
fn the_token_of_a_cask_with_several_apps_takes_all_of_them() {
    let sys = perforce_mac();
    assert_eq!(run(&sys, &["p4v"], PruneOptions::default().yes(true)), 0);
    assert_eq!(
        trashed(&sys),
        ["/usr/bin/trash -s /Applications/p4merge.app /Applications/p4v.app"]
    );
}

#[test]
fn copies_scenario() {
    if !child() {
        return;
    }
    let sys = perforce_mac();
    let second = "/Users/test/Applications/p4merge.app";
    sys.add_file(&Path::new(second).join("Contents/Info.plist"), PLIST);
    sys.set_output(&format!("test -w {second}"), 0, "");
    let _ = run(&sys, &["cask/p4v"], PruneOptions::default());
    let _ = run(&sys, &["cask/p4v"], PruneOptions::default().yes(true));
}

#[test]
fn every_app_gets_one_line() {
    let out = printed!("copies_scenario");
    assert!(
        out.contains("/Applications/p4merge.app, /Applications/p4v.app, ~/Applications/p4merge.app go to the Trash"),
        "{out}"
    );
    assert_eq!(out.matches("p4merge is in the Trash").count(), 1, "{out}");
    assert_eq!(out.matches("p4v is in the Trash").count(), 1, "{out}");
    let merge = out.find("p4merge is in the Trash").unwrap();
    let v = out.find("p4v is in the Trash").unwrap();
    assert!(merge < v, "{out}");
}

#[test]
fn stuck_scenario() {
    if !child() {
        return;
    }
    let sys = perforce_mac();
    sys.set_output(
        "/usr/bin/trash -s /Applications/p4merge.app /Applications/p4v.app",
        0,
        "",
    );
    let code = run(&sys, &["cask/p4v"], PruneOptions::default().yes(true));
    println!("exit {code}");
}

#[test]
fn every_app_that_stayed_is_named() {
    let out = printed!("stuck_scenario");
    assert!(out.contains("still there: p4merge"), "{out}");
    assert!(out.contains("still there: p4v"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn an_ignored_formula_named_with_its_kind_is_called_ignored() {
    let sys = setup("ignore = [\"user/tap/foo\"]\n");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{TAP_FOO}],"casks":[]}}"#),
    );
    assert_eq!(
        run(
            &sys,
            &["formula/user/tap/foo"],
            PruneOptions::default().yes(true)
        ),
        2
    );
    assert_eq!(
        run(
            &sys,
            &["formula user/tap/foo"],
            PruneOptions::default().yes(true)
        ),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn naming_the_cask_takes_all_of_its_apps() {
    let sys = perforce_mac();
    assert_eq!(
        run(&sys, &["cask/p4v"], PruneOptions::default().yes(true)),
        0
    );
    assert_eq!(
        trashed(&sys),
        ["/usr/bin/trash -s /Applications/p4merge.app /Applications/p4v.app"]
    );
}

#[test]
fn running_scenario() {
    if !child() {
        return;
    }
    let sys = perforce_mac();
    sys.set_output(
        "ps -A -o comm=",
        0,
        "/Applications/p4merge.app/Contents/MacOS/p4merge\n",
    );
    let _ = run(&sys, &["cask/p4v"], PruneOptions::default().yes(true));
}

#[test]
fn the_app_that_runs_is_the_one_named() {
    let out = printed!("running_scenario");
    assert!(out.contains("p4merge is running"), "{out}");
    assert!(!out.contains("p4v is running"), "{out}");
}

#[test]
fn a_tap_name_that_only_shares_the_short_name_is_not_ignored() {
    let sys = setup("ignore = [\"user/tap/foo\"]\n");
    assert_eq!(
        run(&sys, &["other/tap/foo"], PruneOptions::default().yes(true)),
        4
    );
}

#[test]
fn an_ignored_app_named_by_its_app_name_is_refused() {
    let sys = by_hand("ignore = [\"lm-studio\"]\n");
    assert_eq!(
        run(&sys, &["LM Studio"], PruneOptions::default().yes(true)),
        2
    );
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn no_home_scenario() {
    if !child() {
        return;
    }
    let sys = homeless_mac();
    let (ctx, _) = load(&sys);
    let _ = prune::named(
        &ctx,
        &names(&["lm-studio"]),
        PruneOptions::default().zap(true),
    );
}

#[test]
fn without_a_home_folder_the_preview_says_so() {
    let out = printed!("no_home_scenario");
    assert!(
        out.contains("left in place, because heimr cannot tell which folder is your home: /Library/Application Support/LM Studio"),
        "{out}"
    );
    assert!(!out.contains("outside your home folder"), "{out}");
}

fn cask_index(sys: &FakeSystem, token: &str, names: &[&str], apps: &[&str]) {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {token: {"desc": "", "names": names, "version": "1", "auto_updates": false, "raw_artifacts": [[":app", apps]]}}
    });
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
}

fn utilities_mac() -> FakeSystem {
    let sys = setup("");
    cask_index(&sys, "p4v", &["P4V"], &["p4v.app", "p4merge.app"]);
    sys.add_file(
        Path::new("/Applications/p4v.app/Contents/Info.plist"),
        PLIST,
    );
    sys.add_file(
        Path::new("/Applications/Utilities/p4merge.app/Contents/Info.plist"),
        PLIST,
    );
    sys.set_output("test -w /Applications/p4v.app", 0, "");
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys.add_file(Path::new("/Users/test/.p4qt/settings"), b"data");
    sys.set_output(
        "brew info --cask --json=v2 p4v",
        0,
        serde_json::json!({"casks": [{"artifacts": [
            {"app": ["p4v.app", "p4merge.app"]},
            {"zap": [{"trash": ["~/.p4qt"]}]}
        ]}]})
        .to_string(),
    );
    sys
}

#[test]
fn leftovers_stay_while_another_app_of_the_cask_stays() {
    let sys = utilities_mac();
    assert_eq!(
        run(&sys, &["p4v"], PruneOptions::default().zap(true).yes(true)),
        0
    );
    assert_eq!(trashed(&sys), ["/usr/bin/trash -s /Applications/p4v.app"]);
    assert!(exists(&sys, "/Users/test/.p4qt/settings"));
    assert!(exists(
        &sys,
        "/Applications/Utilities/p4merge.app/Contents/Info.plist"
    ));
}

#[test]
fn stays_scenario() {
    if !child() {
        return;
    }
    let sys = utilities_mac();
    let _ = run(&sys, &["p4v"], PruneOptions::default().zap(true));
}

#[test]
fn the_preview_says_why_the_leftovers_stay() {
    let out = printed!("stays_scenario");
    assert!(
        out.contains("left in place, because /Applications/Utilities/p4merge.app of the same cask stays on this Mac: ~/.p4qt"),
        "{out}"
    );
    assert!(!out.contains("--zap moves these leftovers"), "{out}");
}

#[test]
fn a_formula_named_with_the_wrong_kind_is_not_found() {
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    assert_eq!(
        run(&sys, &["cask/jq"], PruneOptions::default().yes(true)),
        4
    );
    assert_eq!(run(&sys, &["npm/jq"], PruneOptions::default().yes(true)), 4);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn copies_that_differ_only_in_case_are_one_app() {
    let sys = setup("");
    cask_index(&sys, "p4v", &["P4V"], &["p4v.app"]);
    for app in ["/Applications/p4v.app", "/Users/test/Applications/P4V.app"] {
        sys.add_file(&Path::new(app).join("Contents/Info.plist"), PLIST);
        sys.set_output(&format!("test -w {app}"), 0, "");
    }
    sys.set_output("ps -A -o comm=", 0, "");
    sys.set_output(
        "brew info --cask --json=v2 p4v",
        0,
        r#"{"casks":[{"artifacts":[]}]}"#,
    );
    assert_eq!(run(&sys, &["P4V"], PruneOptions::default().yes(true)), 0);
    assert_eq!(
        trashed(&sys),
        ["/usr/bin/trash -s /Applications/p4v.app /Users/test/Applications/P4V.app"]
    );
}

#[test]
fn three_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    cask_index(
        &sys,
        "p4v",
        &["P4V"],
        &["p4v.app", "p4merge.app", "p4admin.app"],
    );
    for app in ["p4v", "p4merge", "p4admin"] {
        sys.add_file(
            &Path::new(&format!("/Applications/{app}.app")).join("Contents/Info.plist"),
            PLIST,
        );
    }
    let _ = run(
        &sys,
        &["p4admin"],
        PruneOptions::default().zap(true).yes(true),
    );
}

#[test]
fn the_refusal_lists_every_app_and_keeps_zap() {
    let out = printed!("three_scenario");
    assert!(
        out.contains(
            "heimr removes only whole casks, and this one includes p4admin, p4merge and p4v"
        ),
        "{out}"
    );
    assert!(out.contains("heimr prune p4v --zap"), "{out}");
}

#[test]
fn installer_scenario() {
    if !child() {
        return;
    }
    let sys = perforce_mac();
    sys.set_output(
        "pkgutil --file-info /Applications/p4merge.app",
        0,
        "pkgid: com.perforce.p4merge\n",
    );
    let code = run(&sys, &["p4merge"], PruneOptions::default().yes(true));
    println!("exit {code}");
}

#[test]
fn an_installer_is_named_before_the_cask_rule() {
    let out = printed!("installer_scenario");
    assert!(
        out.contains("/Applications/p4merge.app came with an installer"),
        "{out}"
    );
    assert!(!out.contains("one of several apps"), "{out}");
    assert!(out.contains("exit 2"), "{out}");
}

#[test]
fn preview_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand("");
    let _ = run(&sys, &["LM Studio"], PruneOptions::default());
}

#[test]
fn the_preview_names_the_app_its_leftovers_and_the_command() {
    let out = printed!("preview_scenario");
    assert!(
        out.contains("apps installed by hand  LM Studio (/Applications/LM Studio.app)"),
        "{out}"
    );
    assert!(
        out.contains(
            "LM Studio has 3 leftovers in your home folder; --zap moves them to the Trash as well"
        ),
        "{out}"
    );
    assert!(out.contains("heimr prune 'LM Studio' --yes"), "{out}");
    assert!(out.contains("Preview only; nothing was removed."), "{out}");
}

#[test]
fn zap_preview_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand("");
    let _ = run(&sys, &["lm-studio"], PruneOptions::default().zap(true));
}

#[test]
fn the_zap_preview_lists_what_goes_and_what_stays() {
    let out = printed!("zap_preview_scenario");
    assert!(
        out.contains("~/Library/Application Support/LM Studio, ~/Library/Caches/ai.elementlabs.lmstudio, ~/Library/Caches/ai.elementlabs.lmstudio.ShipIt"),
        "{out}"
    );
    assert!(
        out.contains(
            "left in place, outside your home folder: /Library/Application Support/LM Studio"
        ),
        "{out}"
    );
    assert!(
        out.contains("left in place, standard folders: ~/Library/Caches\n"),
        "{out}"
    );
    assert!(
        out.contains("left in place, patterns heimr does not follow: ~/../Shared/LM Studio"),
        "{out}"
    );
    assert!(!out.contains("as well: ~/../Shared"), "{out}");
    assert!(!out.contains("~/.lmstudio"), "{out}");
    assert!(out.contains("heimr prune lm-studio --zap --yes"), "{out}");
}

#[test]
fn refusal_scenario() {
    if !child() {
        return;
    }
    let sys = setup("formulae = [\"jq\"]\n");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    let _ = run(
        &sys,
        &["jq", "nothing-here"],
        PruneOptions::default().yes(true),
    );
}

#[test]
fn refusals_say_why_for_each_name() {
    let out = printed!("refusal_scenario");
    assert!(out.contains("formula/jq is in the repo"), "{out}");
    assert!(
        out.contains("No unmanaged package is named \"nothing-here\""),
        "{out}"
    );
}

#[test]
fn removal_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand("");
    let _ = run(
        &sys,
        &["lm-studio"],
        PruneOptions::default().zap(true).yes(true),
    );
}

#[test]
fn a_removal_says_where_the_app_went() {
    let out = printed!("removal_scenario");
    assert!(out.contains("LM Studio is in the Trash"), "{out}");
    assert!(
        out.contains("moved 3 leftovers of LM Studio to the Trash"),
        "{out}"
    );
    assert!(out.contains("Removed 1 package."), "{out}");
}

#[test]
fn status_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand("");
    let (ctx, mut state) = load(&sys);
    let _ = commands::status(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        StatusOptions::default(),
    );
}

#[test]
fn status_offers_prune_for_an_unmanaged_package() {
    let out = printed!("status_scenario");
    assert!(out.contains("heimr prune <name>"), "{out}");
}

fn brew(sys: &FakeSystem, formulae: &[&str], casks: &[&str]) {
    let f: Vec<String> = formulae
        .iter()
        .map(|f| format!("{{\"name\":\"{f}\",\"full_name\":\"{f}\",\"installed\":[{{\"installed_on_request\":true}}]}}"))
        .collect();
    let c: Vec<String> = casks
        .iter()
        .map(|c| format!("{{\"token\":\"{c}\",\"full_token\":\"{c}\"}}"))
        .collect();
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        format!(
            "{{\"formulae\":[{}],\"casks\":[{}]}}",
            f.join(","),
            c.join(",")
        ),
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
}

#[test]
fn prune_respects_manage_and_protects_ignored_packages() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nmanage = { packages = false }\n\n[packages]\nformulae = [\"jq\"]\n",
    );
    let (ctx, _) = load(&sys);
    assert!(commands::prune(&ctx, PruneOptions::default().yes(true)).is_err());
    assert!(!sys.called("brew bundle cleanup"));
    let sys = setup_as("Air", "[machine.Air]\n\n[packages]\nformulae = [\"jq\"]\nignore = [\"3dxware\", \"ghost-cask\", \"999\"]\n");
    brew(&sys, &["jq", "3dxware"], &["other"]);
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    commands::prune(&ctx, PruneOptions::default()).unwrap();
    let bf = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert!(bf.contains("brew \"3dxware\""), "{bf}");
    assert!(
        !bf.contains("ghost-cask"),
        "ignored names that are not installed stay out of the Brewfile: {bf}"
    );
    assert!(!bf.contains("999"), "{bf}");
}

#[test]
fn the_second_password_prompt_names_what_homebrew_removes() {
    crate::support::apart!("the_second_password_prompt_names_what_homebrew_removes");
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    let call = "brew uninstall --cask --force zed";
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys.set_outputs_in_order("/usr/bin/sudo -v", &[(1, Vec::new()), (0, Vec::new())]);
    sys.set_outputs_in_order(
        call,
        &[
            (1, b"sudo: a password is required\n".to_vec()),
            (0, b"==> Uninstalling Cask zed\n".to_vec()),
        ],
    );
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    assert_eq!(
        prune::named(&ctx, &names(&["zed"]), PruneOptions::default().yes(true)).unwrap(),
        0
    );
    let prompts: Vec<String> = sys
        .environments_of("/usr/bin/sudo -v")
        .into_iter()
        .flatten()
        .filter(|(k, _)| k == "SUDO_PROMPT")
        .map(|(_, v)| v)
        .collect();
    assert_eq!(
        prompts.last().map(String::as_str),
        Some("heimr: Homebrew asked for administrator rights to remove zed. Password for %p: "),
        "{prompts:?}"
    );
    assert_eq!(removals(&sys), [call, call]);
}

fn zed_facts() -> String {
    serde_json::json!({
        "formulae": [],
        "casks": [{
            "token": "zed",
            "artifacts": [
                {"app": ["Zed.app"]},
                {"zap": [{"trash": ["~/Library/Application Support/Zed"], "delete": "/Library/Zed"}]}
            ]
        }]
    })
    .to_string()
}

fn zed_mac() -> FakeSystem {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    sys.set_output("brew info --cask --json=v2 zed", 0, zed_facts());
    sys.add_file(
        Path::new("/Applications/Zed.app/Contents/Info.plist"),
        PLIST,
    );
    sys
}

#[test]
fn cask_zap_scenario() {
    if !child() {
        return;
    }
    let sys = zed_mac();
    let _ = run(&sys, &["zed"], PruneOptions::default().zap(true));
}

#[test]
fn the_preview_names_what_zap_deletes_for_a_homebrew_cask() {
    let out = printed!("cask_zap_scenario");
    assert!(
        out.contains("--zap lets Homebrew delete the leftovers zed names"),
        "{out}"
    );
    assert!(
        out.contains("~/Library/Application Support/Zed, /Library/Zed"),
        "{out}"
    );
}

#[test]
fn a_running_cask_app_is_not_uninstalled() {
    let sys = zed_mac();
    sys.set_output(
        "ps -A -o comm=",
        0,
        "/sbin/launchd\n/Applications/Zed.app/Contents/MacOS/zed\n",
    );
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 2);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    let sys = zed_mac();
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    let call = "brew uninstall --cask --force zed";
    sys.set_output(call, 0, "==> Uninstalling Cask zed\n");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 0);
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn a_cask_stays_when_ps_cannot_say_whether_its_app_runs() {
    let sys = setup("");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    sys.set_output(
        "brew info --cask --json=v2 zed",
        0,
        r#"{"formulae":[],"casks":[{"token":"zed","artifacts":[{"app":["Zed.app"]}]}]}"#,
    );
    sys.add_file(
        Path::new("/Applications/Zed.app/Contents/Info.plist"),
        PLIST,
    );
    sys.set_output("ps -A -o comm=", 1, "");
    let call = "brew uninstall --cask --force zed";
    sys.set_output(call, 0, "");
    assert_eq!(run(&sys, &["zed"], PruneOptions::default().yes(true)), 2);
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
    assert!(sys.called("ps -A -o comm="), "{:?}", sys.calls());
}
