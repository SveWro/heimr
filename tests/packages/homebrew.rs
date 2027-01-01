use crate::support::{
    area, child, load, load_as, printed, rerun, row_status, setup_as, text, ONLY_PACKAGES,
};
use heimr::areas::packages::PackageKind;
use heimr::bootstrap::BootstrapOptions;
use heimr::commands::UpgradeOptions;
use heimr::commands::{self, Row};
use heimr::commands::{ApplyOptions, CaptureOptions, PlanOptions};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::prune::PruneOptions;
use heimr::search::AddOptions;
use heimr::system::System;
use heimr::tomlutil::Layer;
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";

fn setup(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys
}

fn upgrades(sys: &FakeSystem) -> Vec<String> {
    sys.calls()
        .into_iter()
        .filter(|c| c.starts_with("brew upgrade") || c.starts_with("cargo install"))
        .collect()
}

fn behind(rows: &[Row]) -> Vec<&Row> {
    rows.iter()
        .filter(|r| r.entry.versions.as_ref().and_then(|v| v.newer()).is_some())
        .collect()
}

fn brewfile(sys: &FakeSystem) -> String {
    sys.removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("the Brewfile heimr handed to brew bundle")
}

fn streams(scenario: &str) -> (String, String) {
    let out = rerun!(scenario);
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn prune_keeps_an_ignored_npm_package() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nnpm = [\"prettier\"]\nignore = [\"typescript\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"prettier":{"version":"3.6.2"},"typescript":{"version":"5.9.2"}}}"#,
    );
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall npm packages:\ntypescript\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows.iter().any(|r| r.entry.id == "npm/typescript"),
        "status hides the ignored npm package"
    );
    let _ = commands::prune(&ctx, PruneOptions::default()).unwrap();
    let text = brewfile(&sys);
    assert!(
        text.contains("npm \"typescript\"\n"),
        "the ignored npm package is missing from the Brewfile, so --force removes it:\n{text}"
    );
}

#[test]
fn prune_keeps_an_ignored_package_spelled_differently() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nuv = [\"ruff\"]\nignore = [\"Stats\", \"Black\"]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[],"casks":[{"token":"stats","full_token":"stats","installed":"2.11","version":"2.11","outdated":false,"pinned":false,"auto_updates":true,"bundle_short_version":null}]}"#,
    );
    sys.set_output(
        "uv tool list",
        0,
        "black v24.2.0\n- black\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(
        "uv tool list --show-with --show-extras --show-version-specifiers",
        0,
        "black v24.2.0\n- black\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default()).unwrap();
    let text = brewfile(&sys);
    for line in ["cask \"stats\"\n", "uv \"black\"\n"] {
        assert!(
            text.contains(line),
            "status hides {line:?} as ignored, so prune must keep it:\n{text}"
        );
    }
}

fn ignoring_mac() -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"ms-python.python\"]\ngo = [\"github.com/wjdp/htmltest\"]\nuv = [\"ruff\"]\nignore = [\"EditorConfig.EditorConfig\", \"golang.org/x/tools/gopls\", \"black\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "code --list-extensions",
        0,
        "editorconfig.editorconfig\nms-python.python\n",
    );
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
    sys.set_output(
        "uv tool list",
        0,
        "black v24.2.0\n- black\n- blackd\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(
        "uv tool list --show-with --show-extras --show-version-specifiers",
        0,
        "black v24.2.0 [extras: jupyter, d]\n- black\n- blackd\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(CLEANUP, 0, "");
    sys
}

#[test]
fn prune_keeps_ignored_vscode_go_and_uv_packages_as_brew_bundle_spells_them() {
    let sys = ignoring_mac();
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    for line in [
        "vscode \"editorconfig.editorconfig\"\n",
        "go \"golang.org/x/tools/gopls\"\n",
        "uv \"black[d,jupyter]\"\n",
    ] {
        assert!(text.contains(line), "{line:?} is missing:\n{text}");
    }
}

#[test]
fn prune_keeps_an_ignored_package_only_where_cleanup_looks_at_its_kind() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"jq\"]\nignore = [\"424389933\", \"typescript\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (11.1)\n");
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"typescript":{"version":"5.9.2"}}}"#,
    );
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    assert!(
        !text.contains("mas ") && !text.contains("npm "),
        "one entry of a kind makes brew bundle cleanup remove every other package of that kind:\n{text}"
    );
}

#[test]
fn ignored_packages_kept_by_prune_scenario() {
    if !child() {
        return;
    }
    let sys = ignoring_mac();
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default());
}

#[test]
fn prune_names_the_ignored_packages_it_keeps() {
    let text = printed!("ignored_packages_kept_by_prune_scenario");
    assert!(
        text.contains(
            "kept because they are listed under ignore: EditorConfig.EditorConfig, golang.org/x/tools/gopls, black"
        ),
        "{text}"
    );
}

const PINNED_ZED: &str = r#"{"token":"zed","full_token":"zed","installed":"1.0","version":"2.0","outdated":true,"pinned":true,"pinned_version":"1.0","auto_updates":null,"bundle_short_version":null}"#;

const NOVA_AT_12: &str = r#"{"token":"nova@12","full_token":"me/mac/nova@12","installed":"12.4","version":"12.4","outdated":false,"pinned":false,"auto_updates":true,"bundle_short_version":"12.4"}"#;

fn cask_mac(casks: &str, info: &[&str]) -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[packages]\ncasks = [{casks}]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{}]}}"#, info.join(",")),
    );
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"nova": {"desc": "Editor", "names": ["Nova"], "version": "14.1", "auto_updates": true, "raw_artifacts": [[":app", ["Nova.app"]]]}}
    });
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.set_output_full(
        "brew upgrade --cask zed",
        1,
        "",
        "Error: Not upgrading 1 pinned package:\nzed 1.0\n",
    );
    sys
}

#[test]
fn a_cask_pinned_with_brew_pin_is_left_alone() {
    let sys = cask_mac("\"zed\"", &[PINNED_ZED]);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/zed")).unwrap();
    let v = rows[0].entry.versions.clone().expect("versions");
    let code =
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(
        v.held,
        "brew info shows pinned, heimr shows not held: {v:?}"
    );
    assert_eq!(
        upgrades(&sys),
        Vec::<String>::new(),
        "a pinned cask must remain"
    );
    assert_eq!(code, 0, "nothing heimr should upgrade is behind");
}

#[test]
fn a_cask_pinned_with_brew_pin_gets_an_unpin_hint_that_works_for_casks() {
    let hints = |sys: &FakeSystem| -> Vec<String> {
        let (ctx, state) = load(sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        commands::version_hints(&ctx, &rows, &behind(&rows), None, false)
            .into_iter()
            .map(|(c, t)| format!("{c} | {t}"))
            .collect()
    };
    assert_eq!(
        hints(&cask_mac("\"zed\"", &[PINNED_ZED])),
        ["brew unpin --cask <cask> | lets heimr upgrade update a pinned cask"]
    );
    assert_eq!(
        hints(&cask_mac("\"me/mac/nova@12\"", &[NOVA_AT_12])),
        Vec::<String>::new(),
        "a cask pinned in the repo is not a brew pin"
    );
}

#[test]
fn pinned_casks_upgrade_scenario() {
    if !child() {
        return;
    }
    let sys = cask_mac("\"zed\", \"me/mac/nova@12\"", &[PINNED_ZED, NOVA_AT_12]);
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true));
}

#[test]
fn upgrade_names_a_cask_pinned_with_brew_pin_like_a_pinned_formula() {
    let text = printed!("pinned_casks_upgrade_scenario");
    assert!(
        text.contains("left unchanged: nova@12 pinned in the repo; zed pinned with brew pin"),
        "{text}"
    );
    assert!(text.contains("brew unpin --cask <cask>"), "{text}");
}

const NODE_AND_C_ARES: &str = r#"{"formulae":[
  {"name":"node","full_name":"node","linked_keg":"25.6.1","installed":[{"version":"25.6.1","installed_on_request":true}],"versions":{"stable":"26.10.0"},"revision":0,"outdated":true,"pinned":false},
  {"name":"c-ares","full_name":"c-ares","linked_keg":"1.34.6","installed":[{"version":"1.34.6","installed_on_request":false}],"versions":{"stable":"1.34.8"},"revision":0,"outdated":true,"pinned":false}
],"casks":[]}"#;

fn node_mac() -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, NODE_AND_C_ARES);
    sys.set_output("brew upgrade --formula node", 0, "");
    sys.set_output("brew upgrade --formula c-ares", 0, "");
    sys.set_output("brew upgrade --formula node c-ares", 0, "");
    sys
}

const NO_DEPENDENTS: (&str, &str) = ("HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK", "1");

fn sets(sys: &FakeSystem, cmdline: &str, var: (&str, &str)) -> bool {
    sys.environment_of(cmdline)
        .unwrap_or_else(|| panic!("{cmdline} did not run: {:?}", sys.calls()))
        .iter()
        .any(|(k, v)| k == var.0 && v == var.1)
}

#[test]
fn except_also_leaves_out_a_dependency() {
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["c-ares".into()],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        upgrades(&sys),
        ["brew upgrade --formula node"],
        "--except c-ares, yet heimr asked brew to upgrade c-ares (exit {code})"
    );
}

#[test]
fn except_node_keeps_homebrew_from_upgrading_node_as_a_dependent() {
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["node".into()],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(upgrades(&sys), ["brew upgrade --formula c-ares"]);
    assert!(
        sets(&sys, "brew upgrade --formula c-ares", NO_DEPENDENTS),
        "without it Homebrew upgrades node as an outdated dependent of c-ares"
    );
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        !sets(&sys, "brew upgrade --formula node c-ares", NO_DEPENDENTS),
        "without --except Homebrew still looks after the dependents"
    );
}

#[test]
fn upgrade_except_node_scenario() {
    if !child() {
        return;
    }
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["node".into()],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn the_plan_says_homebrew_leaves_the_dependents_alone_with_except() {
    let text = printed!("upgrade_except_node_scenario");
    assert!(
        text.contains("Homebrew does not upgrade what depends on them this time"),
        "{text}"
    );
    assert!(!text.contains("and what depends on them"), "{text}");
}

#[test]
fn prune_reports_a_crashed_cleanup_instead_of_nothing_to_remove() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"gone\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output_full(
        CLEANUP,
        1,
        "",
        "Error: No available formula with the name \"gone\".\n",
    );
    let (ctx, _) = load(&sys);
    let err = commands::prune(&ctx, PruneOptions::default()).unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains("No available formula with the name \"gone\""),
        "{text}"
    );
}

const APP_STORE_CLEANUP: &str = "Would uninstall formulae:\njq\nWould uninstall Mac App Store apps:\nFinal Cut Pro (424389933)\nRun `brew bundle cleanup --force` to make these changes.\n";

fn app_store_mac() -> FakeSystem {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(CLEANUP, 1, APP_STORE_CLEANUP);
    sys
}

#[test]
fn app_store_preview_scenario() {
    if !child() {
        return;
    }
    let sys = app_store_mac();
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default());
}

#[test]
fn prune_shows_an_app_store_app_with_spaces_as_one_name() {
    let out = printed!("app_store_preview_scenario");
    assert!(out.contains("Final Cut Pro (424389933)"), "{out}");
    assert!(!out.contains("Final, Cut"), "{out}");
}

#[test]
fn prune_removes_app_store_apps_itself_through_sudo() {
    let sys = app_store_mac();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let force = format!("{CLEANUP} --force --no-mas");
    sys.set_output(
        &force,
        0,
        "Uninstalling /opt/homebrew/Cellar/jq/1.8.1... (20 files, 1MB)\n",
    );
    let mas = "/usr/bin/sudo -n /opt/homebrew/bin/mas uninstall 424389933";
    sys.set_output(mas, 0, "==> Uninstalled Final Cut Pro\n");
    sys.set_output_after(mas, CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(&force), "{:?}", sys.calls());
    assert!(sys.called(mas), "{:?}", sys.calls());
    let calls = sys.calls();
    let store = calls.iter().position(|c| c == mas).expect("mas ran");
    let dropped = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(store < dropped, "{calls:?}");
}

#[test]
fn an_installer_cask_installs_in_a_separate_run_as_root() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"mullvad-vpn\", \"stats\"]\n"
    ));
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 0, "");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let calls = sys.calls();
    let runs: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| *c == bundle)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        runs.len(),
        2,
        "one run without root and one as root: {calls:?}"
    );
    let asked = calls
        .iter()
        .position(|c| c == "/usr/bin/sudo -n true")
        .expect("asked for root access");
    let dropped = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(
        runs[0] < asked && asked < runs[1] && runs[1] < dropped,
        "{calls:?}"
    );
    let checked: Vec<bool> = sys
        .environments_of(bundle)
        .iter()
        .map(|env| {
            env.iter()
                .any(|(k, v)| k == "HOMEBREW_SUDO_CHECKED" && v == "1")
        })
        .collect();
    assert_eq!(checked, [false, true], "{calls:?}");
    let brewfiles = sys.removed_texts(Path::new("/tmp/heimr-Brewfile"));
    assert_eq!(brewfiles.len(), 2, "{brewfiles:?}");
    assert!(
        brewfiles[0].contains("cask \"stats\"") && !brewfiles[0].contains("mullvad-vpn"),
        "the run without root leaves the installer out: {brewfiles:?}"
    );
    assert!(
        brewfiles[1].contains("cask \"mullvad-vpn\"") && !brewfiles[1].contains("stats"),
        "the run as root holds only the installer: {brewfiles:?}"
    );
}

fn app_store_without_password_mac() -> FakeSystem {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall Mac App Store apps:\nFinal Cut Pro (424389933)\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys
}

#[test]
fn app_store_password_scenario() {
    if !child() {
        return;
    }
    let sys = app_store_without_password_mac();
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true));
}

#[test]
fn quiet_app_store_scenario() {
    if child() {
        crate::support::quiet();
        app_store_password_scenario();
    }
}

#[test]
fn a_quiet_prune_of_everything_says_that_an_app_was_left_out() {
    let out = printed!("quiet_app_store_scenario");
    assert!(
        out.contains("Nothing removed; 1 App Store app was left out."),
        "{out}"
    );
}

#[test]
fn prune_says_how_to_enter_the_password_for_app_store_apps() {
    let out = printed!("app_store_password_scenario");
    assert!(
        out.contains(
            "left out because it needs a password: Final Cut Pro (424389933); run heimr prune in a terminal to enter it"
        ),
        "{out}"
    );
    assert!(
        out.contains("Nothing removed; 1 App Store app was left out."),
        "{out}"
    );
}

#[test]
fn prune_leaves_app_store_apps_out_without_a_password() {
    let sys = app_store_without_password_mac();
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap(),
        2,
        "nothing was removed"
    );
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas uninstall"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.called(&format!("{CLEANUP} --force")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn prune_keeps_the_trust_homebrew_cleanup_resets() {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let force = format!("{CLEANUP} --force");
    sys.set_output(
        &force,
        0,
        "Uninstalling /opt/homebrew/Cellar/jq/1.8.1... (20 files, 1MB)\n",
    );
    sys.set_output_after(&force, CLEANUP, 0, "");
    let trust = "brew trust --json=v1";
    sys.set_output(
        trust,
        0,
        r#"{"taps":["hashicorp/tap"],"formulae":["hashicorp/tap/terraform"],"casks":[],"commands":[]}"#,
    );
    sys.set_output_after(
        &force,
        trust,
        0,
        r#"{"taps":[],"formulae":[],"casks":[],"commands":[]}"#,
    );
    sys.set_output("brew trust --tap hashicorp/tap", 0, "");
    sys.set_output("brew trust --formula hashicorp/tap/terraform", 0, "");
    sys.set_output(
        "brew tap-info --json --installed",
        0,
        r#"[{"name":"hashicorp/tap","remote":"https://github.com/hashicorp/homebrew-tap"}]"#,
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(
        sys.called("brew trust --tap hashicorp/tap"),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.called("brew trust --formula hashicorp/tap/terraform"),
        "{:?}",
        sys.calls()
    );
}

fn statuses(sys: &FakeSystem) -> Vec<(String, String)> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("packages"), None)
        .unwrap()
        .iter()
        .map(|r| (r.entry.id.to_string(), format!("{:?}", r.status)))
        .collect()
}

#[test]
fn a_vscode_id_in_other_case_is_the_same_extension() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"EditorConfig.EditorConfig\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("code --list-extensions", 0, "editorconfig.editorconfig\n");
    assert_eq!(
        statuses(&sys),
        [(
            "vscode/EditorConfig.EditorConfig".to_string(),
            "InSync".to_string()
        )]
    );
}

#[test]
fn go_tools_in_gobin_are_seen() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ngo = [\"golang.org/x/tools/gopls\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.set_output("go env GOBIN", 0, "/Users/test/bin\n");
    sys.add_file(Path::new("/Users/test/bin/gopls"), b"binary");
    sys.add_file(Path::new("/Users/test/bin/scratch"), b"binary");
    sys.set_output(
        "go version -m /Users/test/bin/gopls",
        0,
        "/Users/test/bin/gopls: go1.25.1\n\tpath\tgolang.org/x/tools/gopls\n",
    );
    sys.set_output(
        "go version -m /Users/test/bin/scratch",
        0,
        "/Users/test/bin/scratch: go1.25.1\n\tpath\tcommand-line-arguments\n",
    );
    assert_eq!(
        statuses(&sys),
        [(
            "go/golang.org/x/tools/gopls".to_string(),
            "InSync".to_string()
        )]
    );
}

#[test]
fn heimr_and_a_path_install_listed_in_the_repo_count_as_installed() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"heimr\", \"sometool\", \"trunk\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.0#0123456789abcdef)":{},"sometool 0.1.0 (path+file:///Users/test/src/sometool)":{},"trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    assert_eq!(
        statuses(&sys),
        [
            ("cargo/heimr".to_string(), "InSync".to_string()),
            ("cargo/sometool".to_string(), "InSync".to_string()),
            ("cargo/trunk".to_string(), "InSync".to_string())
        ]
    );
}

#[test]
fn a_crate_installed_from_git_is_never_captured_as_a_bare_name() {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = []\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"foo 0.1.0 (git+https://github.com/me/foo?branch=main#0123456789abcdef)":{}}}"#,
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let foo = rows
        .iter()
        .find(|r| r.entry.id == "cargo/foo")
        .expect("foo is shown");
    assert!(
        foo.entry
            .note
            .as_deref()
            .is_some_and(|n| n.contains("installed from https://github.com/me/foo")),
        "{:?}",
        foo.entry.note
    );
    let code = commands::capture(&ctx, &mut state, Some("packages"), None, true).unwrap();
    let toml = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(!toml.contains("foo"), "{toml}");
    assert_eq!(
        code, 0,
        "a crate left out intentionally is no failed capture"
    );
}

#[test]
fn a_crate_from_another_registry_is_not_replaced_from_crates_io() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"mytool\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"mytool 1.0.0 (sparse+https://cargo.example.com/index/)":{}}}"#,
    );
    sys.set_output_full(
        "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/my/to/mytool",
        0,
        "{\"vers\":\"2.0.0\",\"yanked\":false}\n",
        "200",
    );
    sys.set_output("cargo install --locked mytool@2.0.0", 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert_eq!(upgrades(&sys), Vec::<String>::new());
    assert!(!sys.called("curl"), "{:?}", sys.calls());
}

#[test]
fn the_same_short_version_with_another_build_is_not_behind_as_homebrew_decides() {
    use heimr::areas::packages::behind;
    assert_eq!(
        behind("17.2", Some("556"), "17.2,557,af9bb6c5"),
        Some(false)
    );
    assert_eq!(behind("4.2.1", Some("4210"), "4.2.1,20240115"), Some(false));
    assert_eq!(
        behind("17.2", Some("557"), "17.2,557,af9bb6c5"),
        Some(false)
    );
    assert_eq!(behind("17.1", Some("556"), "17.2,557"), Some(true));
}

#[test]
fn a_crate_listed_in_another_spelling_is_still_offered_its_update() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"cargo_edit\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"cargo-edit 0.13.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    let curl = "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/ca/rg/cargo-edit";
    sys.set_output_full(curl, 0, "{\"vers\":\"0.13.1\",\"yanked\":false}\n", "200");
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(
        upgrades(&sys)
            .iter()
            .any(|c| c == "cargo install --locked cargo-edit@0.13.1"),
        "{:?}",
        sys.calls()
    );
}

fn failed_trunk_mac() -> FakeSystem {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\ncargo = [\"trunk\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    let curl =
        "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/tr/un/trunk";
    sys.set_output_full(curl, 0, "{\"vers\":\"0.21.20\",\"yanked\":false}\n", "200");
    let install = "cargo install --locked trunk@0.21.20";
    sys.set_output_full(
        install,
        101,
        "",
        "error: failed to compile `trunk v0.21.20`\n",
    );
    sys.set_output_after_full(install, curl, heimr::system::Output::text(6, "", ""));
    sys
}

#[test]
fn failed_cargo_install_scenario() {
    if !child() {
        return;
    }
    let sys = failed_trunk_mac();
    let (ctx, mut state) = load(&sys);
    let code =
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn a_failed_cargo_install_is_not_reported_as_upgraded() {
    let out = printed!("failed_cargo_install_scenario");
    assert!(
        out.contains("still behind: trunk (0.21.14 installed, 0.21.20 available)"),
        "{out}"
    );
    assert!(!out.lines().any(|l| l.starts_with("trunk")), "{out}");
    assert!(!out.contains("although every package is current"), "{out}");
    assert!(!out.contains("Upgraded 1 package."), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn failed_app_store_upgrade_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_output(update, 1, "Error: the download failed\n");
    sys.set_output_after(update, "mas list", 1, "");
    sys.set_output_after(update, "mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let code =
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn a_failed_app_store_upgrade_without_an_answer_afterwards_is_not_checked() {
    let out = printed!("failed_app_store_upgrade_scenario");
    assert!(out.contains("not checked: Keynote"), "{out}");
    assert!(!out.lines().any(|l| l.starts_with("Keynote")), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn app_store_retry_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    let unindexed = "Warning: Found a likely App Store app that is not indexed in Spotlight in";
    sys.set_outputs_in_order(
        update,
        &[
            (
                1,
                format!(
                    "{unindexed} /Applications/Keynote.app\n{unindexed} /Applications/Pages.app\n==> Downloading Keynote (14.2)\nError: Failed to update app for ADAM ID 361285480\n"
                )
                .into_bytes(),
            ),
            (0, b"==> Installed Keynote (14.2)\n".to_vec()),
        ],
    );
    sys.set_output_after(update, "mas list", 0, "361285480  Keynote  (14.2)\n");
    sys.set_output_after(update, "mas outdated --json", 0, "");
    let (ctx, mut state) = load(&sys);
    let code =
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn an_app_store_update_that_fails_gets_one_more_try() {
    let out = printed!("app_store_retry_scenario");
    assert!(
        out.contains("Keynote did not update; heimr tries again"),
        "{out}"
    );
    assert_eq!(
        out.matches("Spotlight had not indexed 2 apps").count(),
        1,
        "{out}"
    );
    assert!(!out.contains("not indexed in Spotlight in"), "{out}");
    assert!(!out.contains("Failed to update app"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn prune_does_not_trust_again_what_it_just_removed() {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall formulae:\nfoo/bar/baz\nWould untap:\nfoo/bar\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let force = format!("{CLEANUP} --force");
    sys.set_output(&force, 0, "Untapping foo/bar...\n");
    sys.set_output_after(&force, CLEANUP, 0, "");
    let trust = "brew trust --json=v1";
    sys.set_output(
        trust,
        0,
        r#"{"taps":["foo/bar"],"formulae":["foo/bar/baz"],"casks":[],"commands":[]}"#,
    );
    sys.set_output_after(
        &force,
        trust,
        0,
        r#"{"taps":[],"formulae":[],"casks":[],"commands":[]}"#,
    );
    sys.set_output("brew tap-info --json --installed", 0, "[]");
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert!(!sys.called("brew trust --tap"), "{:?}", sys.calls());
    assert!(!sys.called("brew trust --formula"), "{:?}", sys.calls());
}

#[test]
fn a_removed_package_stays_untrusted_while_its_tap_stays() {
    let sys = trust_mac(
        r#"{"taps":[],"formulae":["me/mac/jq","me/mac/tool"],"casks":[],"commands":[]}"#,
        Some(r#"[{"name":"me/mac","remote":"/mac"}]"#),
    );
    for name in ["jq", "tool"] {
        sys.set_output(&format!("brew trust --formula me/mac/{name}"), 0, "");
    }
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    let trusted = |name: &str| sys.called(&format!("brew trust --formula me/mac/{name}"));
    assert!(trusted("tool"), "{:?}", sys.calls());
    assert!(!trusted("jq"), "{:?}", sys.calls());
}

fn interrupted_mac(kept: &str) -> FakeSystem {
    let sys = setup(ONLY_PACKAGES);
    sys.add_file(Path::new("/state.trust"), kept.as_bytes());
    sys.set_output("brew trust --json=v1", 0, "{}");
    sys.set_output(
        "brew tap-info --json --installed",
        0,
        r#"[{"name":"foo/bar","remote":""}]"#,
    );
    for name in ["baz", "qux"] {
        sys.set_output(&format!("brew trust --cask foo/bar/{name}"), 0, "");
    }
    sys
}

#[test]
fn trust_kept_before_a_prune_comes_back_without_what_is_gone() {
    let casks = r#"[["--cask","foo/bar/baz"],["--cask","foo/bar/qux"]]"#;
    let removing = format!(r#"{{"trusted":{casks},"removing":["baz"]}}"#);
    for (kept, list, gone, file) in [
        (casks, None, false, false),
        (removing.as_str(), Some("baz\nother\n"), false, false),
        (removing.as_str(), Some("other\n"), true, false),
        (removing.as_str(), None, true, true),
    ] {
        let sys = interrupted_mac(kept);
        if let Some(list) = list {
            sys.set_output("brew list --cask", 0, list);
        }
        let (ctx, _) = load(&sys);
        commands::recover_trust(&ctx);
        let baz = sys.called("brew trust --cask foo/bar/baz");
        assert_eq!(baz, !gone, "{kept} {list:?}");
        let qux = sys.called("brew trust --cask foo/bar/qux");
        assert_eq!(qux, !file, "{kept} {list:?}");
        let left = sys.file_text(Path::new("/state.trust")).is_some();
        assert_eq!(left, file, "{kept} {list:?}");
    }
}

#[test]
fn except_curl_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"curl\", \"openssl@3\"]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[
      {"name":"curl","full_name":"curl","linked_keg":"8.9.0","installed":[{"version":"8.9.0","installed_on_request":true}],"versions":{"stable":"8.10.0"},"revision":0,"outdated":true,"pinned":false},
      {"name":"openssl@3","full_name":"openssl@3","linked_keg":"3.3.1","installed":[{"version":"3.3.1","installed_on_request":true}],"versions":{"stable":"3.3.2"},"revision":0,"outdated":true,"pinned":false}
    ],"casks":[]}"#,
    );
    sys.set_output(
        "brew deps --for-each curl",
        0,
        "curl: brotli libnghttp2 openssl@3\n",
    );
    sys.set_output(
        "brew deps --installed --for-each curl",
        0,
        "curl: brotli libnghttp2\n",
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["openssl@3".into()],
        UpgradeOptions::default(),
    );
}

#[test]
fn except_warns_when_an_upgraded_formula_needs_what_it_leaves_out() {
    let text = printed!("except_curl_scenario");
    assert!(
        text.contains("openssl@3 is left out, but curl needs it"),
        "{text}"
    );
}

const NOVA_AT_12_BREW_PINNED: &str = r#"{"token":"nova@12","full_token":"me/mac/nova@12","installed":"12.4","version":"12.5","outdated":true,"pinned":true,"pinned_version":"12.4","auto_updates":true,"bundle_short_version":"12.4"}"#;

#[test]
fn a_cask_pinned_in_the_repo_and_with_brew_pin_gets_the_unpin_hint() {
    let sys = cask_mac("\"me/mac/nova@12\"", &[NOVA_AT_12_BREW_PINNED]);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let hints: Vec<String> = commands::version_hints(&ctx, &rows, &behind(&rows), None, false)
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert!(
        hints.iter().any(|h| h == "brew unpin --cask <cask>"),
        "{hints:?}"
    );
}

#[test]
fn prune_check_fails_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let force = format!("{CLEANUP} --force");
    sys.set_output(&force, 0, "");
    sys.set_output_after_full(
        &force,
        CLEANUP,
        heimr::system::Output::text(1, "", "Error: something broke\n"),
    );
    let (ctx, _) = load(&sys);
    let code = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn prune_says_not_checked_when_the_check_afterwards_fails() {
    let out = printed!("prune_check_fails_scenario");
    assert!(out.contains("not checked: jq"), "{out}");
    assert!(!out.contains("still there: jq"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn outdated_no_answer_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output("mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    println!("exit {code}");
}

#[test]
fn status_outdated_names_what_it_could_not_check() {
    let out = printed!("outdated_no_answer_scenario");
    assert!(!out.contains("Every package is up to date"), "{out}");
    assert!(out.contains("not checked: Keynote"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn heimr_no_answer_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = []\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#aaaaaaa)":{}}}"#,
    );
    let (ctx, mut state) = load(&sys);
    for json in [false, true] {
        let code = commands::outdated(&ctx, &mut state, None, None, json).unwrap();
        println!("exit {code}");
    }
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    println!("survey {:?} {:?}", survey.unchecked, survey.behind);
}

#[test]
fn a_heimr_whose_repository_does_not_answer_is_named() {
    let out = printed!("heimr_no_answer_scenario");
    assert!(out.contains("not checked: heimr."), "{out}");
    assert!(out.contains("could not be checked: heimr\n"), "{out}");
    assert!(out.contains("survey [\"heimr\"] []"), "{out}");
    assert_eq!(out.matches("exit 1").count(), 2, "{out}");
}

#[test]
fn outdated_partly_answered_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"jq\"]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","linked_keg":"1.7","installed":[{"version":"1.7","installed_on_request":true}],"versions":{"stable":"1.8"},"revision":0,"outdated":true,"pinned":false}],"casks":[]}"#,
    );
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output("mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    println!("exit {code}");
}

#[test]
fn status_outdated_names_what_it_could_not_check_next_to_what_is_newer() {
    let out = printed!("outdated_partly_answered_scenario");
    assert!(out.contains("could not be checked: Keynote"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn outdated_json_partly_answered_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"jq\"]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
    ));
    sys.set_output(
        INFO_CALL,
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","linked_keg":"1.7","installed":[{"version":"1.7","installed_on_request":true}],"versions":{"stable":"1.8"},"revision":0,"outdated":true,"pinned":false}],"casks":[]}"#,
    );
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output("mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, true).unwrap();
    println!("exit {code}");
}

#[test]
fn status_outdated_json_names_what_it_could_not_check_on_stderr() {
    let (out, err) = streams("outdated_json_partly_answered_scenario");
    assert!(out.contains("\"versions\""), "{out}");
    assert!(!out.contains("could not be checked"), "{out}");
    assert!(err.contains("could not be checked: Keynote"), "{err}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn prune_keeps_a_listed_uv_tool_that_was_installed_with_extras() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nuv = [\"black\", \"ruff\"]\nignore = [\"mypy[reports]\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "uv tool list",
        0,
        "black v24.2.0\n- black\nmypy v1.11.0\n- mypy\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(
        "uv tool list --show-with --show-extras --show-version-specifiers",
        0,
        "black v24.2.0 [extras: jupyter]\n- black\nmypy v1.11.0 [extras: reports]\n- mypy\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    assert!(text.contains("uv \"black[jupyter]\"\n"), "{text}");
    assert!(text.contains("uv \"ruff\"\n"), "{text}");
    assert!(text.contains("uv \"mypy[reports]\"\n"), "{text}");
}

#[test]
fn prune_keeps_a_uv_tool_listed_in_another_spelling() {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nuv = [\"Ruff\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("uv tool list", 0, "ruff v0.6.9\n- ruff\n");
    sys.set_output(
        "uv tool list --show-with --show-extras --show-version-specifiers",
        0,
        "ruff v0.6.9\n- ruff\n",
    );
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    assert!(text.contains("uv \"ruff\"\n"), "{text}");
    assert!(!text.contains("uv \"Ruff\""), "{text}");
}

#[test]
fn a_combined_version_above_every_candidate_is_current() {
    use heimr::areas::packages::behind;
    assert_eq!(behind("2.61", Some("2058"), "2.61-2057"), Some(false));
    assert_eq!(behind("2.61", Some("2056"), "2.61-2057"), Some(true));
}

const NOVA_AT_12_BREW_PINNED_CURRENT: &str = r#"{"token":"nova@12","full_token":"me/mac/nova@12","installed":"12.4","version":"12.4","outdated":false,"pinned":true,"pinned_version":"12.4","auto_updates":true,"bundle_short_version":"12.4"}"#;

#[test]
fn a_cask_held_by_its_repo_pin_is_not_sent_to_brew_unpin() {
    let sys = cask_mac("\"me/mac/nova@12\"", &[NOVA_AT_12_BREW_PINNED_CURRENT]);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let hints: Vec<String> = commands::version_hints(&ctx, &rows, &behind(&rows), None, false)
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert!(
        !hints.iter().any(|h| h == "brew unpin --cask <cask>"),
        "{hints:?}"
    );
}

const TREE_GOES: &str = "Would uninstall formulae:\ntree\n";

const UNTRUSTS: &str = "Would untrust taps:\nother/tools\nWould untrust formulae:\nheimr/tap/heimr\nWould untrust casks:\nother/tools/fine\nWould mend links:\nsome\nWould reset nothing\nsome\n";

const CLEANS: &str =
    "Would `brew cleanup`:\nWould remove: /opt/homebrew/Cellar/gh/2.0 (10 files, 1MB)\n";

const RUN_IT: &str = "Run `brew bundle cleanup --force` to make these changes.\n";

#[test]
fn prune_reads_no_names_below_a_heading_it_does_not_know() {
    for (before, after) in [("", ""), ("", CLEANS), (CLEANS, "")] {
        let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
        sys.set_output(INFO_CALL, 0, EMPTY_INFO);
        let first = format!("{before}{TREE_GOES}{UNTRUSTS}{after}{RUN_IT}");
        sys.set_output(CLEANUP, 1, first);
        let force = format!("{CLEANUP} --force");
        sys.set_output(&force, 0, "");
        let then = format!("{UNTRUSTS}{RUN_IT}");
        sys.set_output_after(&force, CLEANUP, 0, then);
        let trust = "brew trust --json=v1";
        let trusted = r#"{"formulae":["heimr/tap/heimr"],"casks":["other/tools/fine"]}"#;
        sys.set_output(trust, 0, trusted);
        sys.set_output_after(&force, trust, 0, "{}");
        sys.set_output("brew trust --formula heimr/tap/heimr", 0, "");
        sys.set_output("brew trust --cask other/tools/fine", 0, "");
        let (ctx, _) = load(&sys);
        let kept = ctx.state_path.with_extension("trust");
        let code = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
        assert_eq!(code, 0);
        let removing = &sys.removed_texts(&kept)[0];
        assert!(removing.contains(r#""removing":["tree"]"#), "{removing}");
        assert!(sys.called("brew trust --cask other/tools/fine"));
        assert!(sys.called("brew trust --formula heimr/tap/heimr"));
    }
}

#[test]
fn untrusted_cleanup_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output_full(
        CLEANUP,
        1,
        "",
        "Error: Refusing to load formula me/tap/foo from untrusted tap me/tap.\nRun `brew trust --formula me/tap/foo` or `brew trust me/tap` to trust it.\n",
    );
    let (ctx, _) = load(&sys);
    println!(
        "{:#}",
        commands::prune(&ctx, PruneOptions::default()).unwrap_err()
    );
}

#[test]
fn a_cleanup_that_fails_for_missing_trust_names_the_command() {
    let out = printed!("untrusted_cleanup_scenario");
    assert!(
        out.contains("from untrusted tap me/tap. Run `brew trust --formula me/tap/foo`"),
        "{out}"
    );
}

fn trust_mac(trusted: &str, tap_info: Option<&str>) -> FakeSystem {
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let force = format!("{CLEANUP} --force");
    sys.set_output(&force, 0, "");
    sys.set_output_after(&force, CLEANUP, 0, "");
    let trust = "brew trust --json=v1";
    sys.set_output(trust, 0, trusted);
    sys.set_output_after(
        &force,
        trust,
        0,
        r#"{"taps":[],"formulae":[],"casks":[],"commands":[]}"#,
    );
    match tap_info {
        Some(info) => sys.set_output("brew tap-info --json --installed", 0, info),
        None => sys.set_output("brew tap-info --json --installed", 1, ""),
    }
    sys
}

fn trust_taps() -> FakeSystem {
    trust_mac(
        r#"{"taps":["hashicorp/tap"],"formulae":["me/mac/tool"],"casks":[],"commands":[]}"#,
        Some(
            r#"[{"name":"hashicorp/tap","remote":"https://github.com/hashicorp/homebrew-tap"},{"name":"me/mac","remote":"/mac"}]"#,
        ),
    )
}

fn interrupted_prune(sys: &FakeSystem) {
    let (ctx, _) = load(sys);
    let force = format!("{CLEANUP} --force");
    let trust = "brew trust --json=v1";
    sys.set_output_after(&force, trust, 1, "");
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert!(!sys.called("brew trust --tap hashicorp/tap"));
}

#[test]
fn the_trust_list_waits_on_disk_until_it_is_back() {
    let sys = trust_taps();
    interrupted_prune(&sys);
    let (ctx, _) = load(&sys);
    let kept = ctx.state_path.with_extension("trust");
    assert!(sys.exists(&kept), "{:?}", sys.calls());
    commands::recover_trust(&ctx);
    assert!(sys.exists(&kept), "Homebrew has not answered yet");
    sys.set_output(
        "brew trust --json=v1",
        0,
        r#"{"taps":[],"formulae":[],"casks":[],"commands":[]}"#,
    );
    sys.set_output("brew trust --tap hashicorp/tap", 0, "");
    sys.set_output("brew trust --formula me/mac/tool", 0, "");
    commands::recover_trust(&ctx);
    assert!(sys.called("brew trust --tap hashicorp/tap"));
    assert!(sys.called("brew trust --formula me/mac/tool"));
    assert!(!sys.exists(&kept));
    let calls = sys.calls().len();
    commands::recover_trust(&ctx);
    assert_eq!(sys.calls().len(), calls);
}

#[test]
fn a_finished_prune_leaves_no_trust_list_behind() {
    let sys = trust_taps();
    sys.set_output("brew trust --tap hashicorp/tap", 0, "");
    sys.set_output("brew trust --formula me/mac/tool", 0, "");
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert!(sys.called("brew trust --tap hashicorp/tap"));
    assert!(!sys.exists(&ctx.state_path.with_extension("trust")));
}

#[test]
fn prune_keeps_trust_in_a_tap_with_its_own_remote() {
    let sys = trust_mac(
        r#"{"taps":["git@git.example:me/homebrew-mac.git","ssh://Forge/me/tools.git"],"formulae":[],"casks":[],"commands":[]}"#,
        Some(
            r#"[{"name":"me/mac","remote":"git@git.example:me/homebrew-mac.git"},{"name":"me/tools","remote":"ssh://forge/me/tools.git"}]"#,
        ),
    );
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert!(
        sys.called("brew trust --tap git@git.example:me/homebrew-mac.git"),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.called("brew trust --tap ssh://Forge/me/tools.git"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn prune_restores_all_trust_when_it_cannot_list_the_taps() {
    let sys = trust_mac(
        r#"{"taps":["hashicorp/tap"],"formulae":["hashicorp/tap/terraform"],"casks":[],"commands":[]}"#,
        None,
    );
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert!(
        sys.called("brew trust --tap hashicorp/tap"),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.called("brew trust --formula hashicorp/tap/terraform"),
        "{:?}",
        sys.calls()
    );
}

const BY_ADDRESS: &str = r#"{"taps":[],"formulae":["git@git.example:me/homebrew-mac.git/tool"],"casks":["https://git.example/third/x/fine","https://git.example/third/y/fine"],"commands":[]}"#;

const ADDRESS_TAPS: &str = r#"[{"name":"me/mac","remote":"git@git.example:me/homebrew-mac.git"},{"name":"third/x","remote":"https://git.example/Third/x"},{"name":"third/y","remote":"git@git.example:third/y"}]"#;

#[test]
fn prune_trusts_a_package_again_that_homebrew_kept_under_the_address_of_its_tap() {
    let sys = trust_mac(BY_ADDRESS, Some(ADDRESS_TAPS));
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    let calls = sys.calls();
    assert!(sys.called("brew trust --formula me/mac/tool"), "{calls:?}");
    assert!(sys.called("brew trust --cask third/x/fine"), "{calls:?}");
    assert!(!sys.called("brew trust --cask third/y"), "{calls:?}");
}

#[test]
fn a_package_under_the_address_of_its_tap_stays_untrusted_once_it_is_gone() {
    for (removing, list, back) in [
        ("third/x/fine", "other\n", false),
        ("fine", "other\n", false),
        ("third/x/fine", "fine\n", true),
        ("other", "fine\n", true),
    ] {
        let kept = format!(
            r#"{{"trusted":[["--cask","https://git.example/third/x/fine"]],"removing":["{removing}"]}}"#
        );
        let sys = interrupted_mac(&kept);
        sys.set_output("brew tap-info --json --installed", 0, ADDRESS_TAPS);
        sys.set_output("brew list --cask", 0, list);
        sys.set_output("brew trust --cask third/x/fine", 0, "");
        let (ctx, _) = load(&sys);
        commands::recover_trust(&ctx);
        let ran = sys.called("brew trust --cask third/x/fine");
        assert_eq!(ran, back, "{removing} {list}");
    }
}

#[test]
fn trust_unnamed_without_tap_list_scenario() {
    if !child() {
        return;
    }
    let sys = trust_mac(
        r#"{"taps":[],"formulae":["git@git.example:me/homebrew-mac.git/tool"],"casks":[],"commands":[]}"#,
        None,
    );
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
}

#[test]
fn prune_without_a_tap_list_explains_a_trust_it_cannot_restore() {
    let out = printed!("trust_unnamed_without_tap_list_scenario");
    assert!(
        out.contains("brew trust does not take names that contain a tap URL or path"),
        "{out}"
    );
    assert!(
        out.contains("brew trust --formula <user>/<tap>/tool trusts it again"),
        "{out}"
    );
    assert!(!out.contains("what prune removed"), "{out}");
}

#[test]
fn cask_left_uninstalled_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\ncasks = [\"zed\"]\n"));
    let behind = r#"{"formulae":[],"casks":[{"token":"zed","full_token":"zed","installed":"1.0","version":"2.0","outdated":true,"pinned":false,"auto_updates":null,"bundle_short_version":null}]}"#;
    sys.set_output(INFO_CALL, 0, behind);
    let upgrade = "brew upgrade --cask zed";
    sys.set_output_full(upgrade, 1, "", "Error: the rollback failed\n");
    sys.set_output_after(upgrade, INFO_CALL, 0, EMPTY_INFO);
    let (ctx, mut state) = load(&sys);
    let code =
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn a_cask_the_failed_upgrade_left_uninstalled_is_reported_as_gone() {
    let out = printed!("cask_left_uninstalled_scenario");
    assert!(out.contains("no longer installed: zed"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

fn core_index(sys: &FakeSystem) {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {"jq": {"desc": "JSON processor", "version": "1.8"}},
        "casks": {}
    });
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
}

#[test]
fn capture_keeps_synced_entries_of_a_tool_that_does_not_answer() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"ms-python.python\", \"rust-lang.rust-analyzer\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "code --list-extensions",
        0,
        "ms-python.python\nrust-lang.rust-analyzer\n",
    );
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert!(rows.iter().all(|r| r.status == Status::InSync));
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
    }
    sys.set_output("code --list-extensions", 127, "");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let statuses: Vec<(String, Status, Option<String>)> = rows
        .iter()
        .map(|r| (r.entry.id.to_string(), r.status, r.entry.note.clone()))
        .collect();
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("ms-python.python"),
        "capture removed the extensions only because `code` did not answer:\n{text}\nstatuses {statuses:?}"
    );
}

const INSTALLER: &str = "script=\"$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\" || exit; NONINTERACTIVE=1 /bin/bash -c \"$script\"";

#[test]
fn bootstrap_asks_for_the_password_before_the_noninteractive_installer() {
    let sys = FakeSystem::new("TestMac");
    sys.set_output(
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.set_output("uname -m", 0, "arm64\n");
    let script = INSTALLER;
    sys.set_output(&format!("/bin/bash -c {script}"), 0, "");
    sys.set_file_after(
        &format!("/bin/bash -c {script}"),
        Path::new("/opt/homebrew/bin/brew"),
        b"#!/bin/bash\n",
    );
    sys.set_output("/usr/bin/sudo -v", 0, "");
    let options = BootstrapOptions::default().interactive(true).yes(true);
    let _ = heimr::bootstrap::run(&sys, None, options);
    let calls = sys.calls();
    let installer = calls
        .iter()
        .position(|c| c.contains("NONINTERACTIVE=1"))
        .expect("installer ran");
    let sudo_before = calls[..installer]
        .iter()
        .any(|c| c.contains("sudo -v") || c.contains("sudo -n true"));
    assert!(
        sudo_before,
        "the installer runs with NONINTERACTIVE=1 (sudo -n) but nothing asked for the password first: {calls:?}"
    );
}

fn bootstrap_over_ssh(tools_after: bool) -> (FakeSystem, anyhow::Result<i32>) {
    let sys = FakeSystem::new("TestMac");
    sys.set_variable("SSH_CONNECTION", "100.64.0.1 50000 100.64.0.2 22");
    sys.set_output("xcode-select -p", 2, "");
    sys.set_output("uname -m", 0, "arm64\n");
    let script = INSTALLER;
    let installer = format!("/bin/bash -c {script}");
    sys.set_output(&installer, 0, "");
    sys.set_file_after(
        &installer,
        Path::new("/opt/homebrew/bin/brew"),
        b"#!/bin/bash\n",
    );
    if tools_after {
        sys.set_output_after(
            &installer,
            "xcode-select -p",
            0,
            "/Library/Developer/CommandLineTools\n",
        );
    }
    sys.set_output("/usr/bin/sudo -v", 0, "");
    let options = BootstrapOptions::default().interactive(true).yes(true);
    let result = heimr::bootstrap::run(&sys, None, options);
    (sys, result)
}

#[test]
fn bootstrap_over_ssh_leaves_the_command_line_tools_to_the_homebrew_installer() {
    let (sys, result) = bootstrap_over_ssh(true);
    assert_eq!(result.unwrap(), 0);
    assert!(!sys.called("xcode-select --install"), "{:?}", sys.calls());
    assert!(sys.calls().iter().any(|c| c.contains("NONINTERACTIVE=1")));

    let (sys, result) = bootstrap_over_ssh(false);
    let err = result.unwrap_err();
    assert!(format!("{err:#}").contains("still missing"), "{err:#}");
    assert!(!sys.called("xcode-select --install"));
}

#[test]
fn bootstrap_over_ssh_runs_the_installer_for_the_tools_although_homebrew_is_there() {
    let sys = FakeSystem::new("TestMac");
    sys.set_variable("SSH_CONNECTION", "100.64.0.1 50000 100.64.0.2 22");
    sys.set_output("xcode-select -p", 2, "");
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"#!/bin/bash\n");
    let installer = format!("/bin/bash -c {INSTALLER}");
    sys.set_output(&installer, 0, "");
    sys.set_output_after(
        &installer,
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.set_output("/usr/bin/sudo -v", 0, "");
    let options = BootstrapOptions::default().interactive(true).yes(true);
    assert_eq!(heimr::bootstrap::run(&sys, None, options).unwrap(), 0);
    assert!(sys.called(&installer), "{:?}", sys.calls());
}

#[test]
fn applying_one_formula_leaves_unrelated_taps_out_of_the_brewfile() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"hashicorp/tap\"]\nformulae = [\"jq\"]\n"
    ));
    core_index(&sys);
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "Installing jq\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("formula/jq"),
        ApplyOptions::default().yes(true),
    );
    let brewfile = sys
        .removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("brewfile");
    assert!(
        !brewfile.contains("tap \"hashicorp/tap\""),
        "only jq was selected, but the Brewfile also taps hashicorp/tap:\n{brewfile}"
    );
}

#[test]
fn cask_pin_takes_the_first_macos_block_and_writes_its_checksum_everywhere() {
    use heimr::casks::{parse_cask, pin_text};
    let source = "cask \"tool\" do\n  on_monterey :or_older do\n    version \"1.0\"\n    sha256 \"aaa\"\n\n    url \"https://x/tool-1.0-legacy.dmg\"\n  end\n  on_ventura :or_newer do\n    version \"2.0\"\n    sha256 \"bbb\"\n\n    url \"https://x/tool-#{version}.dmg\"\n  end\n\n  name \"Tool\"\n  homepage \"https://x/\"\n\n  app \"Tool.app\"\nend\n";
    let parsed = parse_cask(source);
    assert_eq!(parsed.url.as_deref(), Some("https://x/tool-1.0-legacy.dmg"));
    let pinned = pin_text(source, "tool", "tool@2", "2.5", Some("SHA_OF_LEGACY"));
    let err = pinned.expect_err("a cask with macOS blocks is refused");
    assert!(
        err.to_string().contains("particular macOS versions"),
        "{err}"
    );
}

#[test]
fn an_app_store_app_never_gotten_falls_back_to_mas_get() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "");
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
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let calls = sys.calls();
    assert!(
        calls.iter().any(|c| c.contains("mas get")),
        "only `mas install` was tried: {calls:?}"
    );
}

#[test]
fn applying_a_formula_leaves_a_locally_removed_tap_alone() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"hashicorp/tap\"]\nformulae = [\"jq\"]\n"
    ));
    core_index(&sys);
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "hashicorp/tap\n");
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.set("packages/formula/jq", "<absent>".into());
        state.save(&sys).unwrap();
    }
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "Tapping hashicorp/tap\nInstalling jq\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let st: Vec<(String, Status)> = rows
        .iter()
        .map(|r| (r.entry.id.to_string(), r.status))
        .collect();
    assert!(st.contains(&("tap/hashicorp/tap".to_string(), Status::Capture)));
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().yes(true),
    );
    let brewfile = sys
        .removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("brewfile");
    assert!(
        !brewfile.contains("tap \"hashicorp/tap\""),
        "a plain apply (only formula/jq pending) re-taps the tap removed on this Mac:\n{brewfile}"
    );
}

fn nested_index() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {
            "chromium": {"desc": "Browser", "names": ["Chromium"], "version": "140.0", "auto_updates": false,
                         "raw_artifacts": [[":app", ["chrome-mac/Chromium.app"]]]},
            "bitcoin-core": {"desc": "Bitcoin client", "names": ["Bitcoin Core"], "version": "29.0",
                         "raw_artifacts": [[":app", ["Bitcoin-Qt.app"], {":target": "Bitcoin Core.app"}]]},
            "pinta": {"desc": "Image editor", "names": ["Pinta"], "version": "3.1.2", "raw_artifacts": [[":app", ["Pinta.app"]]]}
        }
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn by_hand(config: &str, apps: &[&str]) -> FakeSystem {
    let sys = setup(config);
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        nested_index().as_bytes(),
    );
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    for a in apps {
        sys.add_dir(Path::new(a));
        sys.set_output(&format!("test -w {a}"), 1, "");
    }
    sys
}

#[test]
fn a_plain_cask_installed_by_hand_is_skipped_without_app_management() {
    let sys = by_hand(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"pinta\"]\n"),
        &["/Applications/Pinta.app"],
    );
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(!sys.called(BUNDLE), "{:?}", sys.calls());
}

#[test]
fn the_app_management_guard_also_catches_renamed_and_nested_apps() {
    for (cask, app) in [
        ("chromium", "/Applications/Chromium.app"),
        ("bitcoin-core", "/Applications/Bitcoin Core.app"),
    ] {
        let sys = by_hand(
            &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"{cask}\"]\n"),
            &[app],
        );
        sys.set_output(BUNDLE, 0, "");
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        let seen: Vec<_> = rows
            .iter()
            .map(|r| (r.entry.id.to_string(), r.status, r.entry.mac.clone()))
            .collect();
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            Some(&format!("cask/{cask}")),
            ApplyOptions::default().all(true).yes(true),
        );
        assert!(
            !sys.called(BUNDLE),
            "{cask}: the copy by hand at {app} is not writable, yet brew bundle ran (rows {seen:?}): {:?}",
            sys.calls()
        );
    }
}

#[test]
fn adding_a_nested_app_cask_installed_by_hand_is_not_a_conflict() {
    let sys = by_hand(ONLY_PACKAGES, &["/Applications/Chromium.app"]);
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "chromium",
        AddOptions::default(),
        "shared",
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/chromium")).unwrap();
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.entry.id.to_string(),
                r.status,
                r.entry.mac.clone(),
                state.get(&r.entry.key()).map(String::from),
            )
        })
        .collect();
    assert!(
        rows.iter().all(|r| r.status != Status::Conflict),
        "{seen:?}"
    );
}

fn intel_without_homebrew() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.set_output(
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.set_output("uname -m", 0, "x86_64\n");
    sys.set_output(
        "ssh-keygen -t ed25519 -f /Users/test/.ssh/forge -N  -C TestMac",
        0,
        "",
    );
    sys
}

#[test]
fn intel_bootstrap_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = intel_without_homebrew();
    let options = BootstrapOptions::default().interactive(true).yes(true);
    let code = heimr::bootstrap::run(&sys, Some("forge"), options).unwrap();
    assert_eq!(code, 0);
    let calls = sys.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("sudo") || c.contains("/bin/bash")),
        "{calls:?}"
    );
    assert!(sys.called("ssh-keygen -t ed25519"), "{calls:?}");
    assert_eq!(sys.file_text(Path::new("/Users/test/.zprofile")), None);
}

#[test]
fn bootstrap_on_an_intel_mac_leaves_out_homebrew_and_does_the_rest() {
    let out = crate::support::printed!("intel_bootstrap_scenario");
    assert!(
        out.contains("its installer no longer runs on Intel Macs"),
        "{out}"
    );
    assert!(out.contains("manage = { packages = false }"), "{out}");
    assert!(out.contains("except for packages"), "{out}");
    assert!(out.contains("heimr init --new"), "{out}");
    assert!(!out.contains("shellenv"), "{out}");
}

#[test]
fn bootstrap_on_an_intel_mac_keeps_a_homebrew_that_is_there() {
    let sys = intel_without_homebrew();
    sys.add_file(Path::new("/usr/local/bin/brew"), b"#!/bin/bash\n");
    let options = BootstrapOptions::default().interactive(true).yes(true);
    assert_eq!(heimr::bootstrap::run(&sys, None, options).unwrap(), 0);
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zprofile")).unwrap(),
        "eval \"$(/usr/local/bin/brew shellenv)\"\n"
    );
}

#[test]
fn bootstrap_over_ssh_on_an_intel_mac_does_not_wait_for_homebrew_to_bring_the_tools() {
    let sys = intel_without_homebrew();
    sys.set_output("xcode-select -p", 2, "");
    sys.set_variable("SSH_CONNECTION", "100.64.0.1 50000 100.64.0.2 22");
    let options = BootstrapOptions::default().interactive(true);
    let err = heimr::bootstrap::run(&sys, None, options).unwrap_err();
    assert!(err.to_string().contains("would wait unseen"), "{err}");
    assert!(!sys.called("xcode-select --install"), "{:?}", sys.calls());

    sys.add_file(Path::new("/usr/local/bin/brew"), b"#!/bin/bash\n");
    let err = heimr::bootstrap::run(&sys, None, options).unwrap_err();
    assert!(err.to_string().contains("would wait unseen"), "{err}");
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("/bin/bash")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn doctor_does_not_send_an_intel_mac_to_an_installer_that_refuses_it() {
    let found = |config: &str, machine: &str| {
        let sys = setup(config);
        sys.set_output("uname -m", 0, machine);
        sys.set_output("brew --version", 127, "");
        let (ctx, _) = load(&sys);
        let missing = heimr::doctor::checks(&ctx)
            .unwrap()
            .into_iter()
            .find(|f| f.text.starts_with("Homebrew is missing"))
            .unwrap();
        let silent = heimr::doctor::interfaces(&ctx).remove(0);
        assert_eq!(silent.level, missing.level);
        assert_eq!(silent.commands, missing.commands);
        missing
    };
    let intel = found(ONLY_PACKAGES, "x86_64\n");
    assert_eq!(intel.level, heimr::doctor::Level::Problem);
    assert!(intel.commands.is_empty(), "{intel:?}");
    assert!(intel.full().contains("Intel"), "{intel:?}");

    let arm = found(ONLY_PACKAGES, "arm64\n");
    assert_eq!(arm.level, heimr::doctor::Level::Problem);
    assert!(arm.full().contains("heimr bootstrap"), "{arm:?}");

    for machine in ["x86_64\n", "arm64\n"] {
        let off = found("[manage]\npackages = false\n", machine);
        assert_eq!(off.level, heimr::doctor::Level::Note);
        assert!(off.commands.is_empty(), "{off:?}");
    }
}

#[test]
fn bootstrap_stops_before_the_installer_without_a_password() {
    let sys = FakeSystem::new("TestMac");
    sys.set_output(
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.set_output("uname -m", 0, "arm64\n");
    sys.set_output("/usr/bin/sudo -v", 1, "");
    let err = heimr::bootstrap::run(&sys, None, BootstrapOptions::default().interactive(true))
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("did not grant administrator rights"),
        "{err}"
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("NONINTERACTIVE=1")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_tap_that_a_selected_formula_needs_still_comes_along() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"hashicorp/tap\", \"other/tap\"]\nformulae = [\"hashicorp/tap/terraform\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "Installing hashicorp/tap/terraform\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("formula/hashicorp/tap/terraform"),
        ApplyOptions::default().yes(true),
    );
    let brewfile = sys
        .removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("brewfile");
    assert!(brewfile.contains("tap \"hashicorp/tap\""), "{brewfile}");
    assert!(!brewfile.contains("tap \"other/tap\""), "{brewfile}");
}

fn own_cask_mac() -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"me/mac\", \"other/tap\"]\ncasks = [\"me/mac/nova\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"packages/cask/me/mac/nova":{"value":"<absent>","at":1}}}"#,
    );
    sys
}

#[test]
fn own_cask_scenario() {
    if !child() {
        return;
    }
    let sys = own_cask_mac();
    let (ctx, mut state) = load(&sys);
    commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
}

#[test]
fn a_tap_that_comes_along_is_not_called_left_out() {
    let out = printed!("own_cask_scenario");
    assert!(out.contains("1 change to apply"), "{out}");
    assert!(
        out.contains("1 more entry differs and is left out"),
        "{out}"
    );
    assert!(out.contains("packages: tap other/tap\n"), "{out}");
    assert!(!out.contains("tap me/mac,"), "{out}");
}

#[test]
fn rolled_back_install_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"blender\", \"iina\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(
        BUNDLE,
        1,
        "Installing blender\n==> Installing Cask blender\n==> Purging files for version 5.3.1 of Cask blender\nError: blender: It seems there is already an App at '/Applications/Blender.app'.\nInstalling blender has failed!\nInstalling iina\n==> Installing Cask iina\niina was successfully installed!\n",
    );
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let _ = commands::apply(&ctx, &mut state, Some("packages"), None, options);
}

#[test]
fn a_cask_homebrew_rolls_back_while_installing_gets_no_tick() {
    let out = printed!("rolled_back_install_scenario");
    assert!(out.contains("[x] blender: failed"), "{out}");
    assert!(!out.lines().any(|l| l.trim() == "blender"), "{out}");
    assert!(out.lines().any(|l| l.trim() == "iina"), "{out}");
}

#[test]
fn a_hanging_mas_makes_app_store_entries_unreadable_instead_of_blocking() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "937984704  Amphetamine  (5.3)\n");
    sys.hang("mas list");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let row = rows
        .iter()
        .find(|r| r.entry.id == "mas/937984704")
        .expect("row");
    assert!(commands::unreadable(row), "{:?}", row.entry.note);
}

#[test]
fn zap_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        1,
        "Would uninstall casks:\nzed\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default().zap(true));
}

#[test]
fn the_zap_preview_says_what_zap_does_and_keeps_the_flag() {
    let out = printed!("zap_scenario");
    assert!(out.contains("outside the home folder as well"), "{out}");
    assert!(out.contains("heimr prune --zap --yes"), "{out}");
}

#[test]
fn apply_all_leaves_entries_of_a_silent_tool_alone() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"ms-python.python\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("code --list-extensions", 0, "ms-python.python\n");
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
    }
    sys.set_output("code --list-extensions", 127, "");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(!sys.called("brew bundle install"), "{:?}", sys.calls());
}

#[test]
fn taps_are_unreadable_when_brew_tap_does_not_answer() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"hashicorp/tap\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 1, "");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let row = rows
        .iter()
        .find(|r| r.entry.id == "tap/hashicorp/tap")
        .expect("row");
    assert!(commands::unreadable(row), "{:?}", row.entry.note);
}

#[test]
fn brewfile_strings_cannot_break_out_of_ruby() {
    use heimr::areas::packages::{brewfile_line, safe_text, safe_token, PackageKind};
    let cfg = heimr::config::Config::parse("[packages]\nformulae = [\"x#{`id`}\"]\nappstore = [{ name = \"Weird \\\"App\\\" #{1}\", id = 5 }]\n").unwrap();
    let d = cfg.desired_for("Air").unwrap();
    let line = brewfile_line(
        &d,
        std::path::Path::new("/Users/test"),
        PackageKind::Formula,
        "x#{`id`}",
    )
    .unwrap();
    assert_eq!(line, "brew \"x\\#{`id`}\"");
    let mas = brewfile_line(
        &d,
        std::path::Path::new("/Users/test"),
        PackageKind::Mas,
        "5",
    )
    .unwrap();
    assert!(mas.starts_with("mas \"Weird \\\"App\\\" \\#{1}\""), "{mas}");
    assert!(
        safe_token("hashicorp/tap/terraform")
            && safe_token("font-fira-code")
            && safe_token("-wget")
            && safe_token("openssl@3")
    );
    assert!(!safe_token("x#{`id`}") && !safe_token("a b") && !safe_token("\"x\""));
    assert!(
        safe_text("github.com/wjdp/htmltest")
            && safe_text("@scope/pkg")
            && safe_text("1Password 7 - Password Manager")
    );
    assert!(safe_text("x#{1}") && safe_text("a\"b") && !safe_text("a\nb"));
    let sys = setup_as("Air", "[machine.Air]\n\n[packages]\nformulae = [\"x#{`id`}\"]\ncasks = [{ name = \"y\", appdir = \"/Applications/\\\"z\" }]\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert_eq!(
        problems.iter().filter(|p| p.contains("package")).count(),
        1,
        "{problems:?}"
    );
}

#[test]
fn moving_a_package_here_says_the_others_lose_it() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[packages]\nformulae = [\"gh\", \"rust\"]\n",
    );
    sys.set_output("brew info --json=v2 --installed", 0, r#"{"formulae":[{"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]},{"name":"rust","full_name":"rust","installed":[{"installed_on_request":true}]}],"casks":[]}"#);
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
    let (ctx, state) = load(&sys);
    let areas = heimr::areas::all();
    let packages = areas
        .iter()
        .find(|a| a.kind() == heimr::areas::AreaKind::Packages)
        .unwrap();
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("formula/rust")).unwrap();
    let entries: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
    let mut doc = ctx.load_doc().unwrap();
    let done = packages
        .capture(
            &ctx,
            &mut doc,
            &entries,
            Some(&heimr::tomlutil::Layer::Machine("Air".into())),
        )
        .unwrap();
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("the other Macs no longer receive it")),
        "{:?}",
        done.notes
    );
}

#[test]
fn the_brewfile_escapes_what_check_allows() {
    use heimr::areas::packages::{brewfile_line, safe_text};
    assert!(safe_text("C# Kit") && safe_text("a\"b") && !safe_text("a\nb"));
    let sys = setup_as(
        "Air",
        "[packages]\nappstore = [{ name = \"C# \\\"Kit\\\"\", id = 7 }]\n\n[machine.Air]\n",
    );
    let (ctx, _) = load(&sys);
    let line = brewfile_line(
        &ctx.desired,
        &ctx.home,
        heimr::areas::packages::PackageKind::Mas,
        "7",
    )
    .unwrap();
    assert_eq!(line, "mas \"C\\# \\\"Kit\\\"\", id: 7");
    assert!(commands::problems(&ctx)
        .unwrap()
        .iter()
        .all(|p| !p.contains("package entry")));
}

#[test]
fn add_keeps_hand_made_order_and_sorts_by_short_name() {
    use heimr::tomlutil::insert_sorted;
    use toml_edit::{DocumentMut, Value};
    let mut doc: DocumentMut = "x = [\"zsh\", \"bat\"]\n".parse().unwrap();
    insert_sorted(doc["x"].as_array_mut().unwrap(), Value::from("curl"));
    assert_eq!(doc.to_string(), "x = [\"zsh\", \"bat\", \"curl\"]\n");
    let mut doc: DocumentMut = "x = [\"me/mac/maxqda@24\", \"nova\"]\n".parse().unwrap();
    insert_sorted(doc["x"].as_array_mut().unwrap(), Value::from("orion"));
    assert_eq!(
        doc.to_string(),
        "x = [\"me/mac/maxqda@24\", \"nova\", \"orion\"]\n"
    );
    insert_sorted(doc["x"].as_array_mut().unwrap(), Value::from("aldente"));
    assert_eq!(
        doc.to_string(),
        "x = [\n  \"aldente\",\n  \"me/mac/maxqda@24\",\n  \"nova\",\n  \"orion\",\n]\n"
    );
}

fn index_with_alias() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {
            "python@3.13": {"desc": "Python", "stable_version": "3.13.1"},
            "neovim": {"desc": "Editor", "stable_version": "0.11"}
        },
        "casks": {
            "nvim": {"desc": "A cask that shares the alias", "names": ["Nvim"], "version": "1", "raw_artifacts": []}
        },
        "formula_aliases": {"python": "python@3.13", "python3": "python@3.13", "nvim": "neovim"},
        "formula_renames": {},
        "cask_renames": {}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

#[test]
fn a_formula_alias_is_stored_under_its_real_name() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_with_alias().as_bytes(),
    );
    sys.set_output("brew list --formula -1 --full-name", 0, "");
    let (ctx, mut state) = load(&sys);
    heimr::search::add(&ctx, &mut state, "python", AddOptions::default(), "shared").unwrap();
    assert!(
        text(&sys).contains("formulae = [\"python@3.13\"]"),
        "{}",
        text(&sys)
    );
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "python3",
        AddOptions::default().kind(Some("formula")),
        "shared",
    )
    .unwrap();
    assert!(
        text(&sys).contains("formulae = [\"python@3.13\"]"),
        "the alias of a listed formula adds nothing: {}",
        text(&sys)
    );
    let (ctx, mut state) = load(&sys);
    let err = heimr::search::add(&ctx, &mut state, "nvim", AddOptions::default(), "shared")
        .expect_err("cask and alias");
    assert!(err.to_string().contains("pass --type"), "{err}");
}

#[test]
fn homebrew_dates_decide_when_a_formula_is_disabled() {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {
            "later": {"desc": "", "stable_version": "1", "deprecate_args": {":date": "2030-01-01", ":because": ":x"}, "disable_args": {":date": "2031-01-01", ":because": ":x"}},
            "gone": {"desc": "", "stable_version": "1", "disable_args": {":date": "2020-01-01", ":because": ":x"}},
            "now": {"desc": "", "stable_version": "1", "deprecate_args": {":because": ":x"}},
            "plain": {"desc": "", "stable_version": "1"}
        },
        "casks": {}
    });
    let json = serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string();
    let idx = heimr::search::parse_index_on(json.as_bytes(), "2026-09-24").unwrap();
    let get = |n: &str| idx.get(heimr::search::Kind::Formula, n).unwrap();
    assert!(!get("later").disabled && !get("later").deprecated);
    assert_eq!(get("later").disabled_on.as_deref(), Some("2031-01-01"));
    assert!(get("gone").disabled);
    assert!(get("now").deprecated && !get("now").disabled);
    assert!(!get("plain").disabled && !get("plain").deprecated);
    let today = heimr::search::today();
    assert_eq!(today.len(), 10, "{today}");
    assert!(today.as_str() > "2026-01-01", "{today}");
}

fn brew(sys: &FakeSystem, formulae: &[&str]) {
    let f: Vec<String> = formulae
        .iter()
        .map(|n| format!("{{\"name\":\"{}\",\"full_name\":\"{n}\",\"installed\":[{{\"installed_on_request\":true}}]}}", n.rsplit('/').next().unwrap()))
        .collect();
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        format!("{{\"formulae\":[{}],\"casks\":[]}}", f.join(",")),
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
}

#[test]
fn a_package_moved_below_an_exclusion_stays_on_this_mac() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\", \"work\"]\n\n[profile.dev]\n\n[profile.work.packages]\nformulae = [\"-jq\"]\n\n[machine.Mini.packages]\nformulae = [\"jq\"]\n";
    let sys = setup_as("Mini", config);
    brew(&sys, &["jq"]);
    let (ctx, mut state) = load_as(&sys, "Mini");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    assert_eq!(rows[0].status, Status::InSync);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("packages")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("dev".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    assert!(
        notes.contains("profile:work also excludes it for other Macs and remains, and machine:Mini continues listing it"),
        "{notes}"
    );
    let options = CaptureOptions::default()
        .to(Some("profile:dev"))
        .move_in_sync(true)
        .yes(true);
    let code = commands::capture_to(&ctx, &mut state, Some("packages"), None, options);
    assert_eq!(code.unwrap(), 0);
    assert!(
        text(&sys).contains("[machine.Mini.packages]\nformulae = [\"jq\"]"),
        "{}",
        text(&sys)
    );
    let (ctx, state) = load_as(&sys, "Mini");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    let st = rows.first().map(|r| r.status);
    assert_eq!(st, Some(Status::InSync), "{}", text(&sys));
}

#[test]
fn packages_capture_removes_uninstalled() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[packages]\ncasks = [\"stats\", \"zed\"]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"stats","full_token":"stats"}]}"#,
    );
    let (ctx, mut state) = load(&sys);
    state.set("packages/cask/zed", "present".into());
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/cask/zed"), Status::Capture);
    commands::capture(&ctx, &mut state, Some("packages"), None, false).unwrap();
    assert!(text(&sys).contains("casks = [\"stats\"]"), "{}", text(&sys));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        rows.iter()
            .all(|r| r.entry.id != "cask/zed" || r.status == Status::InSync),
        "zed has been removed from the repo and from the Mac"
    );
}

#[test]
fn packages_all_kinds_and_brewfile() {
    use heimr::areas::packages::{brewfile, parse_crates2, parse_go_version, parse_npm_ls};
    assert_eq!(parse_crates2(br#"{"installs":{"cargo-audit 0.21.0 (registry+https://x)":{},"sometool 0.1.0 (path+file:///Users/x/sometool)":{}}}"#), vec!["cargo-audit"]);
    assert_eq!(
        parse_npm_ls(br#"{"dependencies":{"npm":{},"yarn":{}}}"#),
        vec!["yarn"]
    );
    assert_eq!(parse_go_version("/Users/x/go/bin/htmltest: go1.26.0\n\tpath\tgithub.com/wjdp/htmltest\n\tmod\tgithub.com/wjdp/htmltest\tv0.17.0\n").as_deref(), Some("github.com/wjdp/htmltest"));

    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[packages]\ntaps = [{ name = \"me/mac\", url = \"ssh://git/me/mac.git\", trusted = true }]\nformulae = [\"gh\"]\ncasks = [{ name = \"element\", appdir = \"/Applications/Messenger\" }]\nappstore = [{ name = \"Keynote\", id = 361285480 }]\nvscode = [\"ocamllabs.ocaml-platform\"]\ncargo = [\"cargo-audit\"]\ngo = [\"github.com/wjdp/htmltest\"]\nnpm = [\"yarn\"]\n",
    );
    sys.set_output("brew info --json=v2 --installed", 0, r#"{"formulae":[{"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]}],"casks":[]}"#);
    sys.set_output("brew tap", 0, "me/mac\n");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.1)\n");
    sys.set_output(
        "code --list-extensions",
        0,
        "ocamllabs.ocaml-platform\nrust-lang.rust-analyzer\n",
    );
    sys.add_file(Path::new("/Users/test/.cargo/.crates2.json"), br#"{"installs":{"trunk 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{},"sometool 0.1.0 (path+file:///x)":{}}}"#);
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.add_file(Path::new("/Users/test/go/bin/htmltest"), b"bin");
    sys.set_output(
        "go version -m /Users/test/go/bin/htmltest",
        0,
        "x: go1.26\n\tpath\tgithub.com/wjdp/htmltest\n",
    );
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"npm":{},"yarn":{}}}"#,
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/tap/me/mac"), Status::InSync);
    assert_eq!(
        row_status(&rows, "packages/vscode/ocamllabs.ocaml-platform"),
        Status::InSync
    );
    assert_eq!(
        row_status(&rows, "packages/vscode/rust-lang.rust-analyzer"),
        Status::Unmanaged
    );
    assert_eq!(row_status(&rows, "packages/cargo/cargo-audit"), Status::New);
    assert_eq!(row_status(&rows, "packages/cargo/trunk"), Status::Unmanaged);
    assert!(
        rows.iter().all(|r| r.entry.id != "cargo/sometool"),
        "locally built crates are not unmanaged"
    );
    assert_eq!(
        row_status(&rows, "packages/go/github.com/wjdp/htmltest"),
        Status::InSync
    );
    assert_eq!(row_status(&rows, "packages/npm/yarn"), Status::InSync);
    assert_eq!(row_status(&rows, "packages/cask/element"), Status::New);
    commands::capture(&ctx, &mut state, Some("packages"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("vscode = [\"ocamllabs.ocaml-platform\", \"rust-lang.rust-analyzer\"]"),
        "{text}"
    );
    assert!(
        text.contains("cargo = [\"cargo-audit\", \"trunk\"]"),
        "{text}"
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile"),
        "{:?}",
        sys.calls()
    );
    let bf = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert!(
        bf.contains("tap \"me/mac\", \"ssh://git/me/mac.git\"\n") && !bf.contains("trusted"),
        "{bf}"
    );
    assert!(
        bf.contains("cask \"element\", args: { appdir: \"/Applications/Messenger\" }\n"),
        "{bf}"
    );
    assert!(bf.contains("cargo \"cargo-audit\"\n"), "{bf}");
    assert!(
        !bf.contains("brew \"gh\""),
        "installed formulae are not in the install Brewfile: {bf}"
    );
    assert!(
        !bf.contains("mas "),
        "App Store apps go through sudo mas, not the Brewfile: {bf}"
    );
    let full = brewfile(&ctx.desired, &ctx.home, None);
    assert!(
        full.contains("mas \"Keynote\", id: 361285480\n")
            && full.contains("brew \"gh\"\n")
            && full.contains("go \"github.com/wjdp/htmltest\"\n"),
        "{full}"
    );
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    let code = commands::prune(&ctx, PruneOptions::default()).unwrap();
    assert_eq!(code, 0);
    assert!(
        sys.called("brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile --force"));
}

#[test]
fn add_other_kinds() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "ms-python.python",
        AddOptions::default().kind(Some("vscode")),
        "shared",
    )
    .unwrap();
    heimr::search::add(
        &ctx,
        &mut state,
        "github.com/wjdp/htmltest",
        AddOptions::default().kind(Some("go")),
        "profile:dev",
    )
    .unwrap();
    assert!(heimr::search::add(
        &ctx,
        &mut state,
        "x",
        AddOptions::default().kind(Some("mas")),
        "shared"
    )
    .is_err());
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("vscode = [\"ms-python.python\"]"), "{text}");
    assert!(
        text.contains("[profile.dev.packages]\ngo = [\"github.com/wjdp/htmltest\"]"),
        "{text}"
    );
    assert_eq!(
        state.get("packages/vscode/ms-python.python"),
        Some("<absent>")
    );
}

#[test]
fn add_remembers_that_a_package_is_installed_already() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","tap":"homebrew/core","aliases":["jayq"],"versions":{"stable":"1.7"},"installed":[{"version":"1.7","installed_on_request":true}]}],"casks":[{"token":"stats","full_token":"stats","tap":"homebrew/cask","version":"2.0","installed":"2.0"}]}"#,
    );
    sys.set_output("brew tap", 0, "you/tools\n");
    sys.set_output("code --list-extensions", 0, "MS-Python.python\n");
    sys.set_output("mas list", 0, "361285480 Keynote (14.0)\n");
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"name":"lib","dependencies":{"typescript":{"version":"5.0.0"}}}"#,
    );
    sys.set_output("uv tool list", 0, "ruff v0.5.0\n- ruff\n");
    sys.add_file(
        &heimr::system::System::cargo_home(&sys).join(".crates2.json"),
        br#"{"installs":{"cargo-edit 0.12.0 (registry+https://github.com/rust-lang/crates.io-index)":{"bins":["cargo-add"]}}}"#,
    );
    for (name, kind, expected) in [
        ("jq", "formula", "present"),
        ("jayq", "formula", "present"),
        ("wget", "formula", "<absent>"),
        ("stats", "cask", "present"),
        ("you/tools", "tap", "present"),
        ("me/other", "tap", "<absent>"),
        ("ms-python.python", "vscode", "present"),
        ("typescript", "npm", "present"),
        ("eslint", "npm", "<absent>"),
        ("Ruff", "uv", "present"),
        ("cargo_edit", "cargo", "present"),
    ] {
        let (ctx, mut state) = load(&sys);
        let options = AddOptions::default().kind(Some(kind));
        heimr::search::add(&ctx, &mut state, name, options, "shared").unwrap();
        let key = format!("packages/{kind}/{name}");
        assert_eq!(state.get(&key), Some(expected), "{key}");
    }
    let (ctx, mut state) = load(&sys);
    let keynote = AddOptions::default().mas_id(Some(361285480));
    heimr::search::add(&ctx, &mut state, "Keynote", keynote, "shared").unwrap();
    assert_eq!(state.get("packages/mas/361285480"), Some("present"));
}

#[test]
fn add_lifts_an_exclusion_instead_of_saying_the_package_is_already_there() {
    let sys = setup_as("TestMac", 
        "[packages]\nformulae = [\"foo\"]\n\n[machine.TestMac]\n\n[machine.TestMac.packages]\nformulae = [\"-foo\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    assert!(!ctx.desired.formulae.contains(&"foo".to_string()));
    heimr::search::add(
        &ctx,
        &mut state,
        "foo",
        AddOptions::default().kind(Some("formula")),
        "here",
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(!text.contains("\"-foo\""), "{text}");
    let (ctx, _) = load(&sys);
    assert!(ctx.desired.formulae.contains(&"foo".to_string()), "{text}");
}

#[test]
fn packages_unmanaged_apply_capture() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\nprofiles = [\"dev\"]\n\n[packages]\nformulae = [\"gh\"]\ncasks = [\"stats\", { name = \"element\", appdir = \"/Applications/Messenger\" }]\nappstore = [{ name = \"Keynote\", id = 361285480 }]\n\n[profile.dev.packages]\ncasks = [\"zed\"]\n",
    );
    let brew = r#"{"formulae":[
        {"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]},
        {"name":"openssl@3","full_name":"openssl@3","installed":[{"installed_on_request":false}]},
        {"name":"wget","full_name":"wget","installed":[{"installed_on_request":true}]}],
      "casks":[{"token":"stats","full_token":"stats"},{"token":"nova@12","full_token":"me/mac/nova@12"}]}"#;
    sys.set_output("brew info --json=v2 --installed", 0, brew);
    sys.set_output("brew tap", 0, "homebrew/services\n");
    sys.set_output(
        "mas list",
        0,
        "361285480  Keynote  (14.1)\n409183694  Some Other App  (1.0)\n",
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(row_status(&rows, "packages/formula/gh"), Status::InSync);
    assert_eq!(row_status(&rows, "packages/cask/stats"), Status::InSync);
    assert_eq!(row_status(&rows, "packages/cask/element"), Status::New);
    assert_eq!(row_status(&rows, "packages/cask/zed"), Status::New);
    assert_eq!(row_status(&rows, "packages/mas/361285480"), Status::InSync);
    assert_eq!(
        row_status(&rows, "packages/formula/wget"),
        Status::Unmanaged
    );
    assert!(
        rows.iter().all(|r| r.entry.id != "formula/openssl@3"),
        "dependencies are not unmanaged"
    );
    assert_eq!(
        row_status(&rows, "packages/cask/me/mac/nova@12"),
        Status::Unmanaged
    );
    assert_eq!(
        row_status(&rows, "packages/mas/409183694"),
        Status::Unmanaged
    );

    sys.set_output(
        "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile"),
        "{:?}",
        sys.calls()
    );
    let bf = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert!(bf.contains("cask \"zed\"\n"), "{bf}");
    assert!(
        bf.contains("cask \"element\", args: { appdir: \"/Applications/Messenger\" }\n"),
        "{bf}"
    );
    assert!(
        !bf.contains("cask \"stats\""),
        "installed casks are not reinstalled: {bf}"
    );
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas install"),
        "root work is not run without a terminal"
    );

    let code = commands::capture(&ctx, &mut state, Some("packages"), None, false).unwrap();
    assert_eq!(code, 0);
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("\"wget\""), "{text}");
    assert!(text.contains("\"me/mac/nova@12\""), "{text}");
    assert!(text.contains("id = 409183694"), "{text}");
    assert!(text.contains("name = \"Some Other App\""), "{text}");
    assert!(
        text.contains("[profile.dev.packages]\ncasks = [\"zed\"]"),
        "zed never received installed here, so capture leaves it in the profile: {text}"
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
fn add_inserts_sorted_and_layered() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[packages]\ncasks = [\"stats\", \"zed\"]\n",
    );
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "handbrake-app",
        AddOptions::default(),
        "shared",
    )
    .unwrap();
    assert_eq!(
        state.get("packages/cask/handbrake-app"),
        Some("<absent>"),
        "add remembers that it was not installed"
    );
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("casks = [\"handbrake-app\", \"stats\", \"zed\"]"),
        "{text}"
    );
    heimr::search::add(
        &ctx,
        &mut state,
        "handbrake",
        AddOptions::default(),
        "machine:TestMac",
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("[machine.TestMac.packages]"), "{text}");
    assert!(text.contains("formulae = [\"handbrake\"]"), "{text}");
    assert!(heimr::search::add(&ctx, &mut state, "nope", AddOptions::default(), "shared").is_err());
    heimr::search::add(
        &ctx,
        &mut state,
        "Keynote",
        AddOptions::default().mas_id(Some(361285480)),
        "profile:office",
    )
    .unwrap();
    assert_eq!(
        state.get("packages/mas/361285480"),
        None,
        "a layer this Mac does not use leaves its state unchanged"
    );
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("[profile.office.packages]"), "{text}");
    assert!(
        text.contains("appstore = [{ name = \"Keynote\", id = 361285480 }]"),
        "{text}"
    );
    let cfg = heimr::config::Config::parse(&text).unwrap();
    assert_eq!(
        cfg.layers_with_package(PackageKind::Mas, "361285480"),
        vec!["profile:office"]
    );
}

#[test]
fn cache_only_prune_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n"));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would `brew cleanup`:\nWould remove: /opt/homebrew/Cellar/gh/2.0 (10 files, 1MB)\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let force = format!("{CLEANUP} --force");
    sys.set_output(
        &force,
        0,
        "Removing: /opt/homebrew/Cellar/gh/2.0... (10 files, 1MB)\n",
    );
    sys.set_output_after(&force, CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    let code = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    println!("exit {code}");
}

#[test]
fn a_prune_that_only_clears_old_versions_says_so() {
    let out = printed!("cache_only_prune_scenario");
    assert!(
        out.contains(
            "No package removed; brew cleanup cleared old versions and the download cache."
        ),
        "{out}"
    );
    assert!(!out.contains("Removed 0"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn cache_only_preview_scenario() {
    if !child() {
        return;
    }
    for ignore in ["", "vscode = []\n"] {
        let sys = setup(&format!(
            "{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n{ignore}"
        ));
        sys.set_output(INFO_CALL, 0, EMPTY_INFO);
        if !ignore.is_empty() {
            sys.set_output("code --list-extensions", 0, "ms.python\n");
        }
        sys.set_output(
            CLEANUP,
            1,
            "Would `brew cleanup`:\nWould remove: /opt/homebrew/Cellar/gh/2.0 (10 files, 1MB)\nRun `brew bundle cleanup --force` to make these changes.\n",
        );
        let (ctx, _) = load(&sys);
        println!("== next");
        let code = commands::prune(&ctx, PruneOptions::default()).unwrap();
        heimr::ui::flush_hints();
        println!("exit {code}");
    }
}

#[test]
fn a_preview_with_only_old_versions_does_not_speak_of_a_list() {
    let out = printed!("cache_only_preview_scenario");
    let parts: Vec<&str> = out.split("== next").skip(1).collect();
    for part in &parts {
        assert!(
            part.contains("only brew cleanup runs, which deletes old versions"),
            "{part}"
        );
        assert!(!part.contains("listed above"), "{part}");
        assert!(!part.contains("also runs"), "{part}");
        assert!(part.contains("exit 2"), "{part}");
    }
    assert!(parts[0].contains("every package is in the repo"), "{out}");
    assert!(!parts[1].contains("every package is in the repo"), "{out}");
}

const JQ_AND_OWN: &str = r#"{"formulae":[
  {"name":"jq","full_name":"jq","installed":[{"version":"1.8.1","installed_on_request":true}],"versions":{"stable":"1.8.1"},"revision":0,"outdated":false,"pinned":false},
  {"name":"heimr","full_name":"me/tap/heimr","installed":[{"version":"0.2.9","installed_on_request":true}],"versions":{"stable":"0.2.9"},"revision":0,"outdated":false,"pinned":false},
  {"name":"mas","full_name":"mas","installed":[{"version":"7.0.0","installed_on_request":true}],"versions":{"stable":"7.0.0"},"revision":0,"outdated":false,"pinned":false}
],"casks":[]}"#;

#[test]
fn the_full_prune_keeps_heimr_mas_and_an_ignored_tap() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\nignore = [\"acme/tools\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, JQ_AND_OWN);
    sys.set_output("brew tap", 0, "acme/tools\nme/tap\n");
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    for line in [
        "brew \"me/tap/heimr\"",
        "brew \"mas\"",
        "tap \"acme/tools\"",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}:\n{text}");
    }
    assert!(!text.contains("jq"), "{text}");
}

#[test]
fn prune_yes_stops_when_the_repo_lists_no_formula_and_no_cask() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nnpm = [\"prettier\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, JQ_AND_OWN);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap(),
        2
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("--force")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn an_except_that_names_no_package_stops_the_upgrade() {
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["nod-typo".into()],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 2);
    assert!(upgrades(&sys).is_empty(), "{:?}", upgrades(&sys));
}

fn indexed(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys
}

fn add_one(sys: &FakeSystem, name: &str, kind: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let options = heimr::search::AddOptions::default().kind(kind);
    heimr::search::add(&ctx, &mut state, name, options, "shared")
}

#[test]
fn add_takes_no_version_for_a_tool_and_names_a_package_as_typed() {
    let sys = indexed("[machine.TestMac]\n");
    let err = add_one(&sys, "typescript@5.4", Some("npm")).unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::WrongUse>().is_some(), "{err}");
    assert!(
        err.to_string().contains("heimr add typescript --type npm"),
        "{err}"
    );
    assert_eq!(add_one(&sys, "@angular/cli", Some("npm")).unwrap(), 0);
    let now = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(now.contains("npm = [\"@angular/cli\"]"), "{now}");
    let err = add_one(&sys, "Final Cut Prx", None).unwrap_err();
    assert!(err.to_string().contains("\"Final Cut Prx\""), "{err}");
    assert!(!err.to_string().contains("final cut prx"), "{err}");
}

#[test]
fn add_lists_the_tap_a_package_comes_from() {
    let sys = indexed("[machine.TestMac]\n");
    assert_eq!(add_one(&sys, "acme/tools/foo", Some("formula")).unwrap(), 0);
    assert_eq!(add_one(&sys, "Acme/Tools/bar", Some("formula")).unwrap(), 0);
    let now = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(now.contains("taps = [\"acme/tools\"]"), "{now}");
    assert_eq!(now.matches("acme/tools\"").count(), 1, "{now}");
    assert!(now.contains("\"acme/tools/bar\""), "{now}");
    assert_eq!(add_one(&sys, "wget", None).unwrap(), 0);
    let now = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert_eq!(now.matches("taps").count(), 1, "{now}");
}

#[test]
fn add_renamed_scenario() {
    if !child() {
        return;
    }
    let sys = indexed("[machine.TestMac]\n");
    add_one(&sys, "handbrake", None).unwrap();
}

#[test]
fn add_says_when_a_cask_once_had_the_name_of_the_formula() {
    let text = printed!("add_renamed_scenario");
    assert!(
        text.contains("the cask that used to be called handbrake is now handbrake-app"),
        "{text}"
    );
}

const TOOLS_AND_JQ: &str = r#"{"formulae":[
  {"name":"jq","full_name":"jq","installed":[{"version":"1.8.1","installed_on_request":true}],"versions":{"stable":"1.8.1"},"revision":0,"outdated":false,"pinned":false},
  {"name":"rust","full_name":"rust","installed":[{"version":"1.90.0","installed_on_request":true}],"versions":{"stable":"1.90.0"},"revision":0,"outdated":false,"pinned":false},
  {"name":"node","full_name":"node","installed":[{"version":"24.0.0","installed_on_request":true}],"versions":{"stable":"24.0.0"},"revision":0,"outdated":false,"pinned":false},
  {"name":"go","full_name":"go","installed":[{"version":"1.25.0","installed_on_request":true}],"versions":{"stable":"1.25.0"},"revision":0,"outdated":false,"pinned":false}
],"casks":[]}"#;

#[test]
fn the_full_prune_keeps_the_tools_that_listed_packages_need() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\ncargo = [\"bat\"]\nnpm = [\"prettier\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, TOOLS_AND_JQ);
    sys.set_output(CLEANUP, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = brewfile(&sys);
    for line in ["brew \"rust\"", "brew \"node\""] {
        assert!(text.lines().any(|l| l == line), "{line}:\n{text}");
    }
    assert!(
        !text.contains("brew \"go\""),
        "no go tool is listed:\n{text}"
    );
    assert!(!text.contains("jq"), "{text}");
}

#[test]
fn a_tool_that_does_not_answer_is_not_waited_for_forever() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nnpm = [\"prettier\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, r#"{"formulae":[],"casks":[]}"#);
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"prettier":{}}}"#,
    );
    sys.hang("npm ls -g --json --depth=0");
    sys.set_output("uv tool list", 0, "ruff v0.4\n");
    sys.hang("uv tool list");
    sys.set_output("code --list-extensions", 0, "a.b\n");
    sys.hang("code --list-extensions");
    let inst = heimr::areas::packages::read_installed(&sys).unwrap();
    assert!(inst.npm.is_none(), "{:?}", inst.npm);
    assert!(inst.uv.is_none(), "{:?}", inst.uv);
    assert!(inst.vscode.is_none(), "{:?}", inst.vscode);
}

#[test]
fn appdir_belongs_to_a_cask() {
    let sys = indexed("[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    let options = heimr::search::AddOptions::default()
        .kind(Some("formula"))
        .appdir(Some("/Applications/Tools"));
    let err = heimr::search::add(&ctx, &mut state, "wget", options, "shared").unwrap_err();
    assert!(err.downcast_ref::<heimr::ui::WrongUse>().is_some(), "{err}");
    assert!(err.to_string().contains("wget is a formula"), "{err}");
}

fn place_element(sys: &FakeSystem, dir: &str, to: &str) {
    let (ctx, mut state) = load(sys);
    let options = heimr::search::AddOptions::default()
        .kind(Some("cask"))
        .appdir(Some(dir));
    heimr::search::add(&ctx, &mut state, "element", options, to).unwrap();
    heimr::ui::flush_hints();
}

fn add_element(config: &str, dir: &str, to: &str) -> (String, Option<String>) {
    let sys = setup(config);
    place_element(&sys, dir, to);
    let now = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let folder = heimr::config::Config::parse(&now)
        .unwrap()
        .desired_for("TestMac")
        .unwrap()
        .casks
        .into_iter()
        .find(|c| c.name == "element")
        .and_then(|c| c.appdir);
    (now, folder)
}

#[test]
fn adding_a_listed_cask_with_another_folder_writes_the_folder() {
    let plain = "[packages]\ncasks = [\"element\"]\n\n[machine.TestMac]\n";
    let (now, folder) = add_element(plain, "/Applications/Chat", "shared");
    assert_eq!(folder.as_deref(), Some("/Applications/Chat"), "{now}");
    assert_eq!(now.matches("element").count(), 1, "{now}");

    let (now, folder) = add_element(plain, "/Applications/Chat", "here");
    assert_eq!(folder.as_deref(), Some("/Applications/Chat"), "{now}");
    assert!(
        now.starts_with("[packages]\ncasks = [\"element\"]\n"),
        "{now}"
    );

    let placed = "[packages]\ncasks = [{ name = \"element\", appdir = \"/Applications/A\" }]\n\n[machine.TestMac]\n";
    for to in ["shared", "here"] {
        let (now, folder) = add_element(placed, "/Applications/B", to);
        assert_eq!(folder.as_deref(), Some("/Applications/B"), "{now}");
        let (now, folder) = add_element(placed, "/Applications", to);
        assert_eq!(folder.as_deref(), Some("/Applications"), "{now}");
        let (now, _) = add_element(placed, "/Applications/A/", to);
        assert_eq!(now, placed);
    }
    let (now, _) = add_element(plain, "/Applications", "here");
    assert_eq!(now, plain);

    let profiled = format!("{placed}profiles = [\"work\"]\n\n[profile.work]\n");
    let (now, folder) = add_element(&profiled, "/Applications/B", "profile:work");
    assert_eq!(folder.as_deref(), Some("/Applications/B"), "{now}");
    assert!(now.contains("appdir = \"/Applications/A\""), "{now}");

    let excluded = format!("{plain}\n[machine.TestMac.packages]\ncasks = [\"-element\"]\n");
    let (now, folder) = add_element(&excluded, "/Applications/B", "here");
    assert_eq!(folder.as_deref(), Some("/Applications/B"), "{now}");
    assert!(!now.contains("-element"), "{now}");
}

#[test]
fn add_folder_scenario() {
    if !crate::support::child() {
        return;
    }
    let config = "[packages]\ncasks = [\"element\"]\n\n[machine.TestMac]\n\n[machine.TestMac.packages]\ncasks = [{ name = \"element\", appdir = \"/Applications/A\" }]\n";
    for to in ["here", "shared"] {
        add_element(config, "/Applications/B", to);
    }
    let sys = setup(config);
    let element = r#"{"formulae":[],"casks":[{"token":"element","full_token":"element","installed":"1","version":"1"}]}"#;
    sys.set_output(INFO_CALL, 0, element);
    place_element(&sys, "/Applications/C", "here");
}

#[test]
fn a_new_folder_of_a_listed_cask_is_reported_with_the_layer_that_decides() {
    let out = printed!("add_folder_scenario");
    for said in [
        "Homebrew app element now has /Applications/B as its install folder for machine:TestMac",
        "this Mac still uses the folder /Applications/A for it, which another layer sets",
        "Homebrew app element now has /Applications/B as its install folder for shared",
        "that copy remains where it is",
        "heimr apply packages",
    ] {
        assert_eq!(out.matches(said).count(), 1, "{said}: {out}");
    }
    assert!(!out.contains("already in the repo"), "{out}");
}

#[test]
fn an_add_without_the_type_it_needs_is_written_wrong() {
    let both = |sys: &FakeSystem| {
        let payload = serde_json::json!({
            "metadata": {"generated_at": 1},
            "formulae": {"twin": {"desc": "x"}, "real": {"desc": "x"}},
            "formula_aliases": {"mixed": "real"},
            "casks": {"twin": {"desc": "x", "version": "1"}, "mixed": {"desc": "x", "version": "1"}}
        });
        sys.add_file(
            Path::new(
                "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json",
            ),
            serde_json::json!({"payload": payload.to_string(), "signatures": []})
                .to_string()
                .as_bytes(),
        );
    };
    let fails = |sys: &FakeSystem, name: &str, kind: Option<&str>| {
        let (ctx, mut state) = load(sys);
        let options = heimr::search::AddOptions::default().kind(kind);
        let err = heimr::search::add(&ctx, &mut state, name, options, "shared").unwrap_err();
        (
            err.downcast_ref::<heimr::ui::WrongUse>().is_some(),
            err.to_string(),
        )
    };
    let sys = setup("[machine.TestMac]\n");
    both(&sys);
    for (name, kind, said) in [
        ("Twin", None, "Twin is both a formula and a cask"),
        (
            "mixed",
            None,
            "mixed is a cask and another name for the formula real",
        ),
        ("foo", Some("mas"), "--type must be formula"),
        (
            "someone/tap/foo",
            None,
            "pass --type formula or --type cask",
        ),
    ] {
        let (wrong, text) = fails(&sys, name, kind);
        assert!(wrong && text.contains(said), "{name}: {wrong} {text}");
    }
    let (wrong, text) = fails(&sys, "nothing", None);
    assert!(
        !wrong && text.contains("no formula or cask named"),
        "{text}"
    );
    let (wrong, text) = fails(&setup("[machine.TestMac]\n"), "foo", None);
    assert!(wrong && text.contains("no Homebrew index"), "{text}");
}

#[test]
fn bundle_password_declined_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup(&format!("{ONLY_PACKAGES}[packages]\nformulae = [\"jq\"]\n"));
    core_index(&sys);
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 1, "Installing jq\nsudo: a password is required\n");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("formula/jq"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    println!("apply {code}");
}

#[test]
fn bundle_password_and_checksum_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"jq\", \"wget\"]\n"
    ));
    core_index(&sys);
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        serde_json::json!({"payload": serde_json::json!({
            "metadata": {"generated_at": 1},
            "formulae": {"jq": {"desc": "JSON processor", "version": "1.8"}, "wget": {"desc": "Downloader", "version": "1.25"}},
            "casks": {}
        }).to_string(), "signatures": []})
        .to_string()
        .as_bytes(),
    );
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(
        BUNDLE,
        1,
        "Installing jq\nsudo: a password is required\nInstalling wget\nError: wget: SHA256 mismatch\n",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().yes(true).all(true),
    )
    .unwrap();
    println!("apply {code}");
}

#[test]
fn only_the_package_that_asked_for_a_password_waits_for_one() {
    let out = printed!("bundle_password_and_checksum_scenario");
    assert!(
        out.contains("jq: its installer needs administrator rights"),
        "{out}"
    );
    assert!(
        !out.contains("wget: its installer needs administrator rights"),
        "{out}"
    );
    assert!(
        out.contains("brew bundle install failed (exit 1) for formula/wget"),
        "{out}"
    );
}

#[test]
fn a_declined_password_in_brew_bundle_is_not_a_failed_install() {
    let out = printed!("bundle_password_declined_scenario");
    assert!(
        out.contains("needs administrator rights; heimr apply in a terminal asks for them"),
        "{out}"
    );
    assert!(!out.contains("brew bundle install failed"), "{out}");
}

#[test]
fn untrusted_tap_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"me/tools/one\", \"wget\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("brew tap", 0, "");
    sys.set_output(
        BUNDLE,
        1,
        "Failed to install me/tools/one: Refusing to load formula me/tools/one from untrusted tap me/tools.\nError: wget: SHA256 mismatch\n",
    );
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true).all(true);
    let _ = commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
}

#[test]
fn a_package_from_a_tap_homebrew_does_not_trust_names_the_command() {
    let out = printed!("untrusted_tap_scenario");
    assert!(out.contains("brew trust --tap me/tools"), "{out}");
    assert!(!out.contains("taps are not trusted"), "{out}");
    assert!(
        out.contains("brew bundle install failed (exit 1) for formula/wget;"),
        "{out}"
    );
}

#[test]
fn prune_gives_the_trust_back_before_it_checks_what_is_left() {
    let sys = trust_mac(
        r#"{"taps":["me/tools"],"formulae":[],"casks":[],"commands":[]}"#,
        Some(r#"[{"name":"me/tools","remote":"https://github.com/me/homebrew-tools"}]"#),
    );
    sys.set_output("brew trust --tap me/tools", 0, "");
    let (ctx, _) = load(&sys);
    let code = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    assert_eq!(code, 0);
    let calls = sys.calls();
    let trusted = calls.iter().position(|c| c == "brew trust --tap me/tools");
    let checked = calls.iter().rposition(|c| c.starts_with(CLEANUP));
    assert!(trusted.is_some() && trusted < checked, "{calls:?}");
}

#[test]
fn left_alone_scenario() {
    if !child() {
        return;
    }
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\nuv = [\"ruff\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"cowsay":{"version":"1.6.0"}}}"#,
    );
    sys.set_output(
        "uv tool list",
        0,
        "ruff v0.14.0\n- ruff\nblack v25.1.0\n- black\n",
    );
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall uv tools:\nblack\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default()).unwrap();
}

#[test]
fn the_prune_preview_names_what_homebrew_leaves_alone() {
    let out = printed!("left_alone_scenario");
    assert!(out.contains("left unchanged: npm cowsay;"), "{out}");
    assert!(out.contains("heimr prune <name>"), "{out}");
    assert!(out.contains("uv tools  black"), "{out}");
}

#[test]
fn prune_keeps_the_editor_that_holds_the_listed_extensions() {
    let casks = |missing: &[&str], installed: &[&str], packages: &str| {
        let sys = setup(&format!("{ONLY_PACKAGES}[packages]\n{packages}"));
        for tool in missing {
            sys.without_tool(tool);
        }
        let casks: Vec<String> = installed
            .iter()
            .map(|c| format!(r#"{{"token":"{c}","full_token":"{c}"}}"#))
            .collect();
        sys.set_output(
            INFO_CALL,
            0,
            format!(r#"{{"formulae":[],"casks":[{}]}}"#, casks.join(",")),
        );
        for tool in ["code", "codium", "cursor", "code-insiders"] {
            sys.set_output(&format!("{tool} --list-extensions"), 0, "");
        }
        sys.set_output(CLEANUP, 0, "");
        let (ctx, _) = load(&sys);
        commands::prune(&ctx, PruneOptions::default()).unwrap();
        brewfile(&sys)
            .lines()
            .filter_map(|l| l.strip_prefix("cask "))
            .map(|c| c.trim_matches('"').to_string())
            .collect::<Vec<_>>()
    };
    let all = [
        "visual-studio-code",
        "vscodium",
        "cursor",
        "visual-studio-code@insiders",
    ];
    let extension = "vscode = [\"ms-python.python\"]\n";
    assert_eq!(casks(&[], &all, extension), ["visual-studio-code"]);
    assert_eq!(casks(&["code"], &all, extension), ["vscodium"]);
    assert_eq!(casks(&["code", "codium"], &all, extension), ["cursor"]);
    assert_eq!(
        casks(&["code", "codium", "cursor"], &all, extension),
        ["visual-studio-code@insiders"]
    );
    assert_eq!(
        casks(&[], &["cursor"], extension),
        ["cursor"],
        "Cursor can install the command code as well"
    );
    assert!(casks(&["code"], &all, "").is_empty());
}

#[test]
fn prune_never_removes_corepack_which_heimr_does_not_show() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nnpm = [\"prettier\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("npm ls -g --json --depth=0", 0, r#"{"dependencies":{}}"#);
    sys.set_output(CLEANUP, 1, "Would uninstall npm packages:\nx\n");
    let (ctx, _) = load(&sys);
    let _ = commands::prune(&ctx, PruneOptions::default()).unwrap();
    assert!(brewfile(&sys).contains("npm \"corepack\"\n"));
}

#[test]
fn prune_stops_when_a_tool_with_ignored_packages_does_not_answer() {
    for (ignore, stops) in [("ignore = [\"typescript\"]\n", true), ("", false)] {
        let sys = setup(&format!(
            "{ONLY_PACKAGES}[packages]\nnpm = [\"prettier\"]\n{ignore}"
        ));
        sys.set_output(INFO_CALL, 0, EMPTY_INFO);
        sys.set_output(CLEANUP, 1, "Would uninstall npm packages:\ntypescript\n");
        sys.set_output("npm ls -g --json --depth=0", 1, "");
        let (ctx, _) = load(&sys);
        let done = commands::prune(&ctx, PruneOptions::default());
        assert_eq!(done.is_err(), stops, "{done:?}");
        if let Err(e) = done {
            assert!(e.to_string().contains("npm"), "{e}");
        }
    }
}

#[test]
fn extensions_are_read_from_the_editor_homebrew_would_ask() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"a.one\"]\n"
    ));
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    for missing in ["code", "codium"] {
        sys.without_tool(missing);
    }
    sys.set_output("cursor --list-extensions", 0, "a.one\nb.two\n");
    let (ctx, _) = load(&sys);
    let found = heimr::areas::packages::read_installed(ctx.sys).unwrap();
    assert_eq!(
        found.vscode,
        Some(vec!["a.one".to_string(), "b.two".to_string()])
    );
    assert_eq!(heimr::areas::packages::editor(ctx.sys), "cursor");
}

#[test]
fn prune_that_left_an_app_out_beside_a_removed_package_is_no_full_success() {
    let sys = app_store_mac();
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let force = format!("{CLEANUP} --force --no-mas");
    sys.set_output(&force, 0, "Uninstalling /opt/homebrew/Cellar/jq/1.8.1...\n");
    let rest = "Would uninstall Mac App Store apps:\nFinal Cut Pro (424389933)\n";
    sys.set_output_after(&force, CLEANUP, 1, rest);
    let (ctx, _) = load(&sys);
    let options = PruneOptions::default().yes(true);
    assert_eq!(commands::prune(&ctx, options).unwrap(), 2);
    assert!(sys.called(&force), "{:?}", sys.calls());
}

const LOCKED: &str = "Error: The following directories are not writable by your user:
  /usr/local/share/man/man8
  /usr/local/var/my log

You should change the ownership of these directories to your user,
and make sure that you have write permission.
  sudo chown -R me /usr/local/share/man/man8
  chmod u+w /usr/local/share/man/man8
";

#[test]
fn doctor_names_folders_homebrew_cannot_write_to() {
    let found = |config: &str, code: i32, said: &str| {
        let sys = setup(config);
        sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
        sys.set_output_full("brew doctor check_access_directories", code, "", said);
        let (ctx, _) = load(&sys);
        heimr::doctor::checks(&ctx)
            .unwrap()
            .into_iter()
            .find(|f| f.text.starts_with("Homebrew cannot write"))
    };
    let locked = found(ONLY_PACKAGES, 1, LOCKED).unwrap();
    assert_eq!(locked.level, heimr::doctor::Level::Problem);
    assert_eq!(
        locked.list,
        ["/usr/local/share/man/man8", "/usr/local/var/my log"]
    );
    let commands: Vec<&str> = locked.commands.iter().map(|(c, _)| c.as_str()).collect();
    assert_eq!(
        commands,
        [
            "sudo chown -R \"$(id -un)\" /usr/local/share/man/man8 '/usr/local/var/my log'",
            "chmod u+w /usr/local/share/man/man8 '/usr/local/var/my log'",
        ]
    );
    assert!(found(ONLY_PACKAGES, 0, "Your system is ready to brew.\n").is_none());
    let unknown = "Error: No check available by the name: check_access_directories\n";
    assert!(found(ONLY_PACKAGES, 1, unknown).is_none());
    assert!(found("[manage]\npackages = false\n", 1, LOCKED).is_none());
}

#[test]
fn a_homebrew_outside_the_path_is_a_problem_only_where_packages_are_on() {
    use heimr::doctor::Level;
    for (config, level) in [
        (ONLY_PACKAGES, Level::Problem),
        ("[manage]\npackages = false\n", Level::Note),
    ] {
        let sys = setup(config);
        sys.set_output("brew --version", 127, "");
        sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"#!/bin/bash\n");
        let (ctx, _) = load(&sys);
        let found = heimr::doctor::checks(&ctx).unwrap();
        let named = found.iter().find(|f| f.text.contains("is not on the PATH"));
        assert_eq!(named.map(|f| &f.level), Some(&level), "{config}");
    }
}
