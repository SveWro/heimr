use crate::support::{child, copy_base, load, printed, setup_as, ONLY_PACKAGES};
use heimr::areas::packages::PackageKind;
use heimr::commands::{ApplyOptions, StatusOptions};
use heimr::fake::FakeSystem;
use heimr::model::Val;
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
    sys.set_output("mas list", 0, "");
    sys.set_output("code --list-extensions", 0, "");
    sys.set_output("npm ls -g --json --depth=0", 0, r#"{"dependencies":{}}"#);
    sys.set_output("go env GOBIN", 0, "\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.set_output("uv tool list", 0, "");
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

const EDITOR_DATA: [&str; 3] = [
    "/Users/test/.config/zed/settings.json",
    "/Users/test/Library/Application Support/Zed/db",
    "/Users/test/Library/Caches/dev.zed.Zed/cache",
];

fn zap_of_editor(cache: &str) -> [String; 3] {
    [
        "~/.config/zed".to_string(),
        "~/Library/Application Support/Zed".to_string(),
        format!("~/Library/Caches/{cache}"),
    ]
}

fn editors_mac(config: &str, installed: &[&str]) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    let cask = |app: &str, cache: &str| {
        serde_json::json!({"names": [app], "version": "1.0", "raw_artifacts": [
            [":app", [format!("{app}.app")]],
            [":zap", {":trash": zap_of_editor(cache)}]
        ]})
    };
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {
            "zed": cask("Zed", "dev.zed.Zed"),
            "zed@preview": cask("Zed Preview", "dev.zed.Zed-Preview")
        }
    });
    let index = serde_json::json!({"payload": payload.to_string(), "signatures": []});
    sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
    let casks: Vec<_> = installed
        .iter()
        .map(|token| {
            serde_json::json!({"token": token, "full_token": token, "artifacts": [
                {"zap": [{"trash": zap_of_editor("elsewhere")}]}
            ]})
        })
        .collect();
    let info = serde_json::json!({"formulae": [], "casks": casks});
    sys.set_output(INFO_CALL, 0, info.to_string());
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys.set_output("test -w /Applications/Zed.app", 0, "");
    if !installed.contains(&"zed") {
        sys.add_dir(Path::new("/Applications/Zed.app"));
    }
    let artifacts = serde_json::json!({"casks": [{"artifacts": [
        {"app": ["Zed.app"]},
        {"zap": [{"trash": zap_of_editor("dev.zed.Zed")}]}
    ]}]});
    sys.set_output("brew info --cask --json=v2 zed", 0, artifacts.to_string());
    for file in EDITOR_DATA {
        sys.add_file(Path::new(file), b"local edit");
    }
    sys
}

fn left_after_zap(sys: &FakeSystem) -> [bool; 3] {
    let zap = PruneOptions::default().zap(true).yes(true);
    assert_eq!(run(sys, &["zed"], zap), 0);
    assert!(sys.called("/usr/bin/trash -s /Applications/Zed.app"));
    EDITOR_DATA.map(|file| exists(sys, file))
}

fn with_managed_settings(files: bool) -> FakeSystem {
    let config = ONLY_PACKAGES.replace("files = false", &format!("files = {files}"));
    let sys = editors_mac(&config, &[]);
    sys.add_file(
        Path::new("/repo/files/home/.config/Zed/settings.json"),
        b"from the repo",
    );
    sys
}

#[test]
fn zap_leaves_files_that_heimr_manages() {
    assert_eq!(
        left_after_zap(&with_managed_settings(true)),
        [true, false, false]
    );
    assert_eq!(
        left_after_zap(&with_managed_settings(false)),
        [false, false, false],
        "files are not managed on this Mac"
    );
}

#[test]
fn nothing_goes_with_zap_while_the_managed_files_cannot_be_told() {
    let config = ONLY_PACKAGES.replace("files = false\n", "");
    let sys = editors_mac(&format!("{config}[files]\ndir = \"../dots\"\n"), &[]);
    let (ctx, _) = load(&sys);
    let zap = PruneOptions::default().zap(true).yes(true);
    assert!(prune::named(&ctx, &names(&["zed"]), zap).is_err());
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn zap_leaves_what_another_cask_uses_too() {
    let listed = format!("{ONLY_PACKAGES}[packages]\ncasks = [\"zed@preview\"]\n");
    let elsewhere = format!("{ONLY_PACKAGES}[machine.Other.packages]\ncasks = [\"zed@preview\"]\n");
    let by_hand = editors_mac(ONLY_PACKAGES, &[]);
    by_hand.add_dir(Path::new("/Users/test/Applications/Zed Preview.app"));
    for (why, sys) in [
        ("listed", editors_mac(&listed, &[])),
        ("installed", editors_mac(ONLY_PACKAGES, &["zed@preview"])),
        ("by hand", by_hand),
    ] {
        assert_eq!(left_after_zap(&sys), [true, true, false], "{why}");
    }
    for (why, sys) in [
        ("nobody", editors_mac(ONLY_PACKAGES, &[])),
        ("another Mac", editors_mac(&elsewhere, &[])),
    ] {
        assert_eq!(left_after_zap(&sys), [false, false, false], "{why}");
    }
}

#[test]
fn zap_leaves_managed_files_and_shared_folders_in_either_unicode_form() {
    let forms = ["\u{dc}bersicht", "U\u{308}bersicht"];
    let folder = "/Users/test/Library/Application Support";
    for (named, on_disk) in [(forms[0], forms[1]), (forms[1], forms[0])] {
        let managed = setup("");
        managed.add_file(
            Path::new("/repo/heimr.toml"),
            ONLY_PACKAGES
                .replace("files = false", "files = true")
                .as_bytes(),
        );
        let copy = format!("/repo/files/home/Library/Application Support/{on_disk}/a.json");
        managed.add_file(Path::new(&copy), b"from the repo");
        let shared = setup("casks = [\"other\"]\n");
        for (why, sys) in [("managed", managed), ("shared", shared)] {
            let zap = |name: &str| format!("~/Library/Application Support/{name}");
            let payload = serde_json::json!({
                "metadata": {"generated_at": 1},
                "formulae": {},
                "casks": {
                    "ubersicht": {"names": [], "version": "1", "raw_artifacts": [[":app", ["U.app"]]]},
                    "other": {"names": [], "version": "1", "raw_artifacts": [[":zap", {":trash": zap(on_disk)}]]}
                }
            });
            let index = serde_json::json!({"payload": payload.to_string(), "signatures": []});
            sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
            sys.add_dir(Path::new("/Applications/U.app"));
            sys.set_output("test -w /Applications/U.app", 0, "");
            sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
            let artifacts = serde_json::json!({"casks": [{"artifacts": [
                {"app": ["U.app"]}, {"zap": [{"trash": zap(named)}]}
            ]}]});
            sys.set_output(
                "brew info --cask --json=v2 ubersicht",
                0,
                artifacts.to_string(),
            );
            let kept = format!("{folder}/{on_disk}/a.json");
            sys.add_file(Path::new(&kept), b"local edit");
            let zap = PruneOptions::default().zap(true).yes(true);
            assert_eq!(run(&sys, &["ubersicht"], zap), 0, "{why} {named:?}");
            assert_eq!(trashed(&sys), ["/usr/bin/trash -s /Applications/U.app"]);
            assert!(exists(&sys, &kept), "{why} {named:?}");
        }
    }
}

#[test]
fn a_zap_pattern_finds_a_decomposed_name() {
    let sys = leftover_mac(
        "~/Library/Caches/\u{dc}bersicht*",
        &["/Users/test/Library/Caches/U\u{308}bersicht.old/data".to_string()],
    );
    let zap = PruneOptions::default().zap(true).yes(true);
    assert_eq!(run(&sys, &["lm-studio"], zap), 0);
    assert!(!exists(
        &sys,
        "/Users/test/Library/Caches/U\u{308}bersicht.old/data"
    ));
}

#[test]
fn zap_takes_shared_leftovers_when_both_apps_go() {
    let sys = editors_mac(ONLY_PACKAGES, &["zed@preview"]);
    sys.set_output("brew uninstall --cask --force --zap zed@preview", 0, "");
    sys.set_output_after(
        "brew uninstall --cask --force --zap zed@preview",
        INFO_CALL,
        0,
        EMPTY_INFO,
    );
    let zap = PruneOptions::default().zap(true).yes(true);
    assert_eq!(run(&sys, &["zed", "zed@preview"], zap), 0);
    assert_eq!(
        EDITOR_DATA.map(|file| exists(&sys, file)),
        [false, false, false]
    );
}

#[test]
fn spared_leftovers_scenario() {
    if !child() {
        return;
    }
    let sys = with_managed_settings(true);
    sys.add_dir(Path::new("/Applications/Zed Preview.app"));
    run(&sys, &["zed"], PruneOptions::default().zap(true));
    println!("== removal");
    run(&sys, &["zed"], PruneOptions::default().zap(true).yes(true));
    println!("== from Homebrew");
    let config = ONLY_PACKAGES.replace("files = false", "files = true");
    let sys = editors_mac(&config, &["zed", "zed@preview"]);
    sys.add_file(
        Path::new("/repo/files/home/.config/zed/settings.json"),
        b"from the repo",
    );
    run(&sys, &["zed"], PruneOptions::default().zap(true));
}

#[test]
fn zap_says_why_a_leftover_stays_and_warns_when_homebrew_takes_it() {
    let out = printed!("spared_leftovers_scenario");
    let (hand, brewed) = out.split_once("== from Homebrew").expect(&out);
    let (preview, removal) = hand.split_once("== removal").expect(&out);
    for part in [preview, removal] {
        assert!(
            part.contains("left in place, because heimr manages files there: ~/.config/zed\n"),
            "{out}"
        );
        assert!(
            part.contains("left in place, because zed@preview uses it too: ~/Library/Application Support/Zed\n"),
            "{out}"
        );
    }
    assert!(
        preview.contains(
            "--zap moves these leftovers to the Trash as well: ~/Library/Caches/dev.zed.Zed\n"
        ),
        "{out}"
    );
    assert!(
        brewed
            .contains("heimr manages files in ~/.config/zed, and Homebrew deletes them with --zap"),
        "{out}"
    );
    assert!(
        brewed.contains("zed@preview uses ~/Library/Application Support/Zed too, and Homebrew deletes it with --zap"),
        "{out}"
    );
}

const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";

fn zap_all(listed: &str, going: &str, yes: bool) {
    let config = ONLY_PACKAGES.replace("files = false", "files = true");
    let sys = editors_mac(
        &format!("{config}[packages]\nformulae = [\"gh\"]\n{listed}"),
        &["zed", "zed@preview"],
    );
    sys.add_file(
        Path::new("/repo/files/home/.config/zed/settings.json"),
        b"from the repo",
    );
    sys.set_output(
        CLEANUP,
        1,
        format!("Would uninstall casks:\n{going}\nRun `brew bundle cleanup --force` to make these changes.\n"),
    );
    let (ctx, _) = load(&sys);
    commands::prune(&ctx, PruneOptions::default().zap(true).yes(yes)).unwrap();
}

#[test]
fn zap_of_everything_unlisted_scenario() {
    if !child() {
        return;
    }
    let listed = "casks = [\"zed@preview\"]\n";
    zap_all(listed, "zed", false);
    eprintln!("== removal");
    zap_all(listed, "zed", true);
    eprintln!("== both");
    zap_all("", "zed zed@preview", false);
}

#[test]
fn zap_without_a_name_warns_about_managed_and_shared_files() {
    let out = printed!("zap_of_everything_unlisted_scenario");
    let (one, both) = out.split_once("== both").expect(&out);
    let (preview, removal) = one.split_once("== removal").expect(&out);
    let managed = "heimr manages files in ~/.config/zed, and Homebrew deletes them with --zap";
    let shared = "zed@preview uses ~/Library/Application Support/Zed too, and Homebrew deletes it with --zap";
    for part in [preview, removal] {
        assert!(part.contains(managed), "{out}");
        assert!(part.contains(shared), "{out}");
    }
    assert_eq!(both.matches(managed).count(), 1, "{out}");
    assert!(!both.contains(" too, and Homebrew deletes"), "{out}");
}

#[test]
fn unknown_leftovers_scenario() {
    if !child() {
        return;
    }
    let sys = editors_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"me/mac/tool\"]\n"),
        &[],
    );
    run(&sys, &["zed"], PruneOptions::default().zap(true));
    println!("== removal");
    run(&sys, &["zed"], PruneOptions::default().zap(true).yes(true));
    println!("== from Homebrew");
    let sys = editors_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"me/mac/tool\"]\n"),
        &["zed"],
    );
    run(&sys, &["zed"], PruneOptions::default().zap(true));
}

#[test]
fn zap_names_a_listed_cask_whose_leftovers_it_does_not_know() {
    let out = printed!("unknown_leftovers_scenario");
    let (hand, brewed) = out.split_once("== from Homebrew").expect(&out);
    let (preview, removal) = hand.split_once("== removal").expect(&out);
    let unknown = "heimr does not know which leftovers me/mac/tool may have, so";
    for (part, then) in [
        (preview, "check that nothing above belongs to it"),
        (removal, "look in the Trash if something of it is missing"),
        (
            brewed,
            "it cannot tell whether Homebrew deletes any of them",
        ),
    ] {
        assert!(part.contains(&format!("{unknown} {then}")), "{out}");
    }
}

#[test]
fn stuck_leftovers_scenario() {
    if !child() {
        return;
    }
    let sys = editors_mac(ONLY_PACKAGES, &[]);
    sys.set_output_full(
        "/usr/bin/trash /Users/test/.config/zed /Users/test/Library/Application Support/Zed /Users/test/Library/Caches/dev.zed.Zed",
        1,
        "",
        "trash: Zed could not be moved because you don't have permission to access it\n",
    );
    let zap = PruneOptions::default().zap(true).yes(true);
    println!("exit {}", run(&sys, &["zed"], zap));
}

#[test]
fn a_leftover_that_could_not_move_is_a_failure_with_its_reason() {
    let out = printed!("stuck_leftovers_scenario");
    assert!(out.contains("Zed is in the Trash"), "{out}");
    assert!(
        out.contains("dev.zed.Zed (trash: Zed could not be moved because you don't have permission to access it)"),
        "{out}"
    );
    assert!(
        out.contains("Removed 1 package; 3 leftovers could not be moved."),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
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

const PYTHON: &str = r#"{"name":"python@3.15","full_name":"python@3.15","aliases":["python","python3"],"installed":[{"version":"3.15.1","installed_on_request":REQUESTED}],"versions":{"stable":"3.15.1"},"revision":0,"outdated":false,"pinned":false}"#;

const DOCKER: &str = r#"{"token":"docker-desktop","full_token":"docker-desktop","old_tokens":["docker"],"installed":"4.50","version":"4.50","outdated":false,"pinned":false}"#;

fn renamed_mac(packages: &str, requested: bool) -> FakeSystem {
    let sys = setup(packages);
    let python = PYTHON.replace("REQUESTED", &requested.to_string());
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{python}],"casks":[{DOCKER}]}}"#),
    );
    for call in [
        "brew uninstall --formula --force python@3.15",
        "brew uninstall --cask --force docker-desktop",
    ] {
        sys.set_output(call, 0, "");
    }
    sys
}

#[test]
fn another_name_of_a_package_names_it_too() {
    for (typed, real) in [
        ("python", "python@3.15"),
        ("formula/python3", "python@3.15"),
        ("docker", "docker-desktop"),
        ("cask/docker", "docker-desktop"),
    ] {
        let sys = renamed_mac("", true);
        run(&sys, &[typed], PruneOptions::default().yes(true));
        let calls = removals(&sys);
        assert_eq!(calls.len(), 1, "{typed}: {calls:?}");
        assert!(
            calls[0].ends_with(&format!(" {real}")),
            "{typed}: {calls:?}"
        );
    }
}

#[test]
fn other_names_scenario() {
    if !child() {
        return;
    }
    for (packages, requested, typed) in [
        ("formulae = [\"python@3.15\"]\n", true, "python"),
        ("formulae = [\"python\"]\n", true, "python@3.15"),
        ("casks = [\"docker\"]\n", true, "docker-desktop"),
        ("ignore = [\"python@3.15\"]\n", true, "python3"),
        ("", false, "python"),
    ] {
        let sys = renamed_mac(packages, requested);
        let code = run(&sys, &[typed], PruneOptions::default().yes(true));
        println!("{typed} exit {code}, {} removals", removals(&sys).len());
    }
}

#[test]
fn names_of_a_base_scenario() {
    if !child() {
        return;
    }
    for (packages, typed) in [
        ("formulae = [\"python@3.15\"]\n", "python"),
        ("ignore = [\"python@3.15\"]\n", "python3"),
    ] {
        let sys = renamed_mac("", true);
        copy_base(&sys, &format!("[packages]\n{packages}"));
        let code = run(&sys, &[typed], PruneOptions::default().yes(true));
        println!("{typed} exit {code}, {} removals", removals(&sys).len());
    }
}

#[test]
fn prune_names_the_base_and_the_way_that_works_there() {
    let out = printed!("names_of_a_base_scenario");
    for said in [
        "formula/python@3.15 is in the repo",
        "it comes from base.toml",
        "heimr remove python@3.15 --type formula",
        "python3 is listed under [packages] ignore",
        "the entry comes from base.toml",
        "a - in front, under [packages] ignore in heimr.toml",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
    assert!(!out.contains("take it out of heimr.toml"), "{out}");
    assert_eq!(out.matches("exit 2, 0 removals").count(), 2, "{out}");
}

#[test]
fn only_what_came_along_is_called_a_dependency() {
    let out = printed!("other_names_scenario");
    for said in [
        "formula/python@3.15 is in the repo",
        "formula/python is in the repo",
        "cask/docker is in the repo",
        "python3 is listed under [packages] ignore",
        "python@3.15 was installed as a dependency",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
    assert_eq!(out.matches("as a dependency").count(), 1, "{out}");
    assert_eq!(out.matches("exit 2, 0 removals").count(), 5, "{out}");
}

#[test]
fn unread_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    sys.set_output("mas list", 1, "");
    for name in ["409203825", "npm/typescript"] {
        println!(
            "{name} exit {}",
            run(&sys, &[name], PruneOptions::default())
        );
    }
}

#[test]
fn a_source_that_cannot_be_read_is_named_instead_of_calling_the_package_unknown() {
    let out = printed!("unread_scenario");
    assert!(
        out.contains("heimr could not read what is installed from the App Store"),
        "{out}"
    );
    assert!(out.contains("    mas list"), "{out}");
    assert!(out.contains("409203825 exit 1"), "{out}");
    assert!(
        out.contains("No unmanaged package is named \"npm/typescript\""),
        "{out}"
    );
    assert!(out.contains("npm/typescript exit 4"), "{out}");
}

#[test]
fn tool_spelling_scenario() {
    if !child() {
        return;
    }
    let sys = setup("uv = [\"ruff\"]\nignore = [\"my-pkg\"]\n");
    sys.set_output(
        "uv tool list",
        0,
        "black v1\n- black\nruff v1\n- ruff\nmy-pkg v1\n- my-pkg\n",
    );
    sys.set_output("code --list-extensions", 0, "ms.python\n");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"cargo-edit 0.12.0 (registry+https://github.com/rust-lang/crates.io-index)":{"bins":["cargo-add"]}}}"#,
    );
    for name in [
        "Black",
        "uv/BLACK",
        "Ruff",
        "My_Pkg",
        "Cargo_Edit",
        "cargo/cargo_edit",
        "vscode/Ms.Python",
    ] {
        println!("{name}: {}", run(&sys, &[name], PruneOptions::default()));
    }
}

#[test]
fn a_tool_is_found_in_any_spelling() {
    let out = printed!("tool_spelling_scenario");
    for name in [
        "Black",
        "uv/BLACK",
        "vscode/Ms.Python",
        "Cargo_Edit",
        "cargo/cargo_edit",
    ] {
        assert!(out.contains(&format!("{name}: 2")), "{name}: {out}");
    }
    for (said, times) in [
        ("uv/ruff is in the repo", 1),
        ("My_Pkg is listed under [packages] ignore", 1),
        ("cargo-edit", 2),
        ("No unmanaged package", 0),
    ] {
        assert_eq!(out.matches(said).count(), times, "{said}: {out}");
    }
}

#[test]
fn a_formula_and_a_tool_of_one_name_are_told_apart_in_any_spelling() {
    let sys = setup("");
    sys.set_output("uv tool list", 0, "jq v1\n- jq\n");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    for name in ["jq", "JQ"] {
        let code = run(&sys, &[name], PruneOptions::default().yes(true));
        assert_eq!(code, 2, "{name}");
        assert!(removals(&sys).is_empty(), "{name}: {:?}", sys.calls());
    }
}

#[test]
fn tap_scenario() {
    if !child() {
        return;
    }
    let sys = setup("taps = [\"me/a\"]\n");
    sys.set_output("brew tap", 0, "me/a\nsomeone/tap\n");
    println!(
        "preview {}",
        run(&sys, &["someone/tap"], PruneOptions::default())
    );
    assert!(!sys.called("brew untap"), "{:?}", sys.calls());
    sys.set_output("brew untap someone/tap", 0, "");
    sys.set_output_after("brew untap someone/tap", "brew tap", 0, "me/a\n");
    for name in ["someone/tap", "tap/Someone/Tap", "me/a", "no/such"] {
        println!("== {name}");
        println!(
            "exit {}",
            run(&sys, &[name], PruneOptions::default().yes(true))
        );
    }
    assert_eq!(removals(&sys), ["brew untap someone/tap"]);
}

#[test]
fn a_tap_nothing_comes_from_goes_and_a_listed_one_stays() {
    let out = printed!("tap_scenario");
    assert!(out.contains("preview 2"), "{out}");
    assert_eq!(out.matches("exit 0").count(), 1, "{out}");
    assert!(out.contains("tap/me/a is in the repo"), "{out}");
    assert_eq!(out.matches("exit 4").count(), 2, "{out}");
    assert_eq!(out.matches("exit 2").count(), 1, "{out}");
    assert!(
        out.contains("No unmanaged package is named \"no/such\""),
        "{out}"
    );
}

fn from_tap(name: &str, requested: bool) -> serde_json::Value {
    serde_json::json!({
        "name": name.rsplit('/').next(),
        "full_name": name,
        "installed": [{"version": "1.0", "installed_on_request": requested}],
        "versions": {"stable": "1.0"}
    })
}

#[test]
fn used_tap_scenario() {
    if !child() {
        return;
    }
    let sys = setup(
        "formulae = [\"Me/Tap/wget\", \"short\"]\ncasks = [\"apps/tap/later\"]\nignore = [\"kept\"]\n",
    );
    let taps = [
        "me/tap",
        "me/tap-two",
        "apps/tap",
        "by/short",
        "by/ignore",
        "loose/tap",
        "dep/tap",
        "svewro/tap",
    ];
    sys.set_output("brew tap", 0, taps.join("\n"));
    let info = serde_json::json!({
        "formulae": [
            from_tap("me/tap/wget", true),
            from_tap("me/tap/other", true),
            from_tap("by/short/short", true),
            from_tap("by/ignore/kept", true),
            from_tap("loose/tap/one", true),
            from_tap("dep/tap/lib", false),
            from_tap("svewro/tap/heimr", true),
        ],
        "casks": [{"token": "two", "full_token": "loose/tap/two", "installed": "1.0", "artifacts": []}]
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    for name in taps.iter().chain(&["tap/Me/Tap"]) {
        eprintln!("== {name}");
        eprintln!("exit {}", run(&sys, &[name], PruneOptions::default()));
    }
    eprintln!("== suggested");
    let both = [
        "cask/loose/tap/two",
        "formula/loose/tap/one",
        "tap/loose/tap",
    ];
    eprintln!("exit {}", run(&sys, &both, PruneOptions::default()));
    assert!(removals(&sys).is_empty(), "{:?}", sys.calls());
}

#[test]
fn a_tap_that_packages_come_from_stays() {
    let out = printed!("used_tap_scenario");
    let told = |name: &str| {
        out.split("== ")
            .find_map(|part| part.strip_prefix(&format!("{name}\n")))
            .unwrap_or_else(|| panic!("{name}: {out}"))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (tap, package) in [
        ("me/tap", "formula/Me/Tap/wget"),
        ("tap/Me/Tap", "formula/Me/Tap/wget"),
        ("apps/tap", "cask/apps/tap/later"),
        ("by/short", "formula/short"),
        ("by/ignore", "formula/by/ignore/kept"),
        ("svewro/tap", "formula/svewro/tap/heimr"),
        ("dep/tap", "formula/dep/tap/lib"),
        ("loose/tap", "formula/loose/tap/one"),
    ] {
        let said = told(tap);
        assert!(said.contains(package), "{tap}: {said}");
        assert!(said.contains("is still in use"), "{tap}: {said}");
        assert!(said.contains("exit 2"), "{tap}: {said}");
        assert_eq!(said.contains("heimr prune "), tap == "loose/tap", "{said}");
    }
    let together = "heimr prune cask/loose/tap/two formula/loose/tap/one tap/loose/tap";
    assert!(told("loose/tap").contains(together), "{out}");
    for goes in ["me/tap-two", "suggested"] {
        assert!(
            told(goes).contains("removes what is listed above"),
            "{goes}: {out}"
        );
        assert!(told(goes).contains("exit 2"), "{goes}: {out}");
    }
}

fn formula_needing(name: &str, needs: &[&str]) -> serde_json::Value {
    let needs: Vec<_> = needs
        .iter()
        .map(|n| serde_json::json!({"full_name": n, "version": "1.0"}))
        .collect();
    serde_json::json!({
        "name": name,
        "full_name": name,
        "aliases": if name == "xz" { vec!["lzma"] } else { vec![] },
        "installed": [{"version": "1.0", "installed_on_request": true, "runtime_dependencies": needs}]
    })
}

fn needed_mac() -> FakeSystem {
    let sys = setup("");
    let info = serde_json::json!({
        "formulae": [
            formula_needing("python@3.15", &["xz"]),
            formula_needing("xz", &[]),
            formula_needing("zstd", &["lzma"]),
        ],
        "casks": [{"token": "gimp", "full_token": "gimp", "depends_on": {"formula": ["zstd"]}}]
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    sys
}

#[test]
fn needed_scenario() {
    if !child() {
        return;
    }
    let sys = needed_mac();
    for options in [PruneOptions::default(), PruneOptions::default().yes(true)] {
        println!("exit {}", run(&sys, &["xz"], options));
    }
    let _ = run(&sys, &["zstd"], PruneOptions::default());
    println!("{} removals", removals(&sys).len());
}

#[test]
fn a_formula_that_others_need_is_refused_with_their_names() {
    let out = printed!("needed_scenario");
    assert_eq!(
        out.matches("xz is needed by python@3.15 and zstd").count(),
        2,
        "{out}"
    );
    assert_eq!(out.matches("exit 2").count(), 2, "{out}");
    assert!(out.contains("zstd is needed by gimp"), "{out}");
    assert_eq!(
        out.matches("Name what needs it as well").count(),
        3,
        "{out}"
    );
    assert!(
        out.contains("brew tab --no-installed-on-request --formula xz"),
        "{out}"
    );
    assert!(!out.contains("removes what is listed above"), "{out}");
    assert!(out.contains("0 removals"), "{out}");
}

fn advice_scenario_mac(packages: &str) -> FakeSystem {
    let sys = setup(packages);
    let mut orphan = formula_needing("orphan", &["user"]);
    orphan["installed"][0]["installed_on_request"] = false.into();
    let info = serde_json::json!({
        "formulae": [
            orphan,
            formula_needing("user", &[]),
            formula_needing("base", &[]),
            formula_needing("middle", &["base"]),
            formula_needing("top", &["middle"]),
        ],
        "casks": []
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    sys
}

#[test]
fn advice_scenario() {
    if !child() {
        return;
    }
    for (listed, names) in [
        ("", vec!["user"]),
        ("", vec!["user", "orphan"]),
        ("formulae = [\"middle\"]\n", vec!["base"]),
        ("formulae = [\"top\"]\n", vec!["base"]),
        ("ignore = [\"top\"]\n", vec!["base"]),
    ] {
        let sys = advice_scenario_mac(listed);
        println!("exit {}", run(&sys, &names, PruneOptions::default()));
    }
}

#[test]
fn a_refusal_suggests_naming_the_users_only_when_prune_takes_them() {
    let out = printed!("advice_scenario");
    assert_eq!(out.matches("exit 2").count(), 5, "{out}");
    assert!(!out.contains("Name what needs it"), "{out}");
    assert_eq!(out.matches("others need. Mark ").count(), 5, "{out}");
    assert!(
        out.contains("brew tab --no-installed-on-request --formula base"),
        "{out}"
    );
}

#[test]
fn a_needed_formula_goes_together_with_what_needs_it() {
    let sys = needed_mac();
    let call = "brew uninstall --formula --force xz python@3.15 zstd";
    sys.set_output(call, 0, "");
    sys.set_output("brew uninstall --cask --force gimp", 0, "");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    assert_eq!(
        run(
            &sys,
            &["xz", "python@3.15", "zstd", "gimp"],
            PruneOptions::default().yes(true)
        ),
        0
    );
    assert!(sys.called(call), "{:?}", sys.calls());
}

fn cask_needing(token: &str, needs: &[&str]) -> serde_json::Value {
    let full = if token == "fuse-t" {
        "me/tap/fuse-t"
    } else {
        token
    };
    serde_json::json!({
        "token": token,
        "full_token": full,
        "installed": "1.0",
        "old_tokens": if token == "macfuse" { vec!["osxfuse"] } else { vec![] },
        "depends_on": {"cask": needs},
        "artifacts": []
    })
}

fn casks_mac(packages: &str) -> FakeSystem {
    let sys = setup(packages);
    let info = serde_json::json!({
        "formulae": [formula_needing("other", &["macfuse"]), formula_needing("macfuse", &[])],
        "casks": [
            cask_needing("macfuse", &[]),
            cask_needing("fuse-t", &[]),
            cask_needing("mounty", &["osxfuse"]),
            cask_needing("vera", &["homebrew/cask/macfuse"]),
            cask_needing("sshfs", &["fuse-t"]),
            cask_needing("other-app", &[]),
            cask_needing("base-app", &[]),
            cask_needing("middle-app", &["base-app"]),
            cask_needing("top-app", &["middle-app"]),
        ]
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    sys
}

#[test]
fn needed_cask_scenario() {
    if !child() {
        return;
    }
    for (listed, names) in [
        ("", vec!["cask/macfuse", "other-app"]),
        ("", vec!["me/tap/fuse-t"]),
        ("casks = [\"vera\"]\n", vec!["cask/macfuse", "mounty"]),
        ("casks = [\"top-app\"]\n", vec!["base-app"]),
    ] {
        for options in [PruneOptions::default(), PruneOptions::default().yes(true)] {
            let sys = casks_mac(listed);
            println!("== {names:?} exit {}", run(&sys, &names, options));
            println!("{} removals", removals(&sys).len());
        }
    }
}

#[test]
fn a_cask_that_other_casks_need_is_refused_with_their_names() {
    let out = printed!("needed_cask_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (said, times) in [
        ("exit 2", 8),
        ("0 removals", 8),
        ("macfuse is needed by mounty and vera", 2),
        ("me/tap/fuse-t is needed by sshfs", 2),
        ("macfuse is needed by vera", 2),
        ("Homebrew does not remove a cask that others need.", 8),
        ("Name what needs it as well, or let heimr status leave", 4),
        ("Let heimr status leave macfuse out", 2),
        ("Let heimr status leave base-app out", 2),
        ("heimr ignore macfuse", 4),
        ("heimr ignore me/tap/fuse-t", 2),
        ("brew tab", 0),
        ("removes what is listed above", 0),
    ] {
        assert_eq!(flat.matches(said).count(), times, "{said}: {out}");
    }
}

#[test]
fn a_needed_cask_goes_together_with_what_needs_it() {
    let sys = casks_mac("");
    let call = "brew uninstall --cask --force macfuse mounty vera";
    sys.set_output(call, 0, "");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    let names = ["cask/macfuse", "mounty", "vera"];
    let code = run(&sys, &names, PruneOptions::default().yes(true));
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(sys.called(call), "{:?}", sys.calls());
}

#[test]
fn heimr_itself_scenario() {
    if !child() {
        return;
    }
    for listed in ["", "formulae = [\"svewro/tap/heimr\"]\n"] {
        for names in [
            vec!["svewro/tap/heimr"],
            vec!["heimr"],
            vec!["short", "heimr"],
        ] {
            let sys = setup(listed);
            let info = serde_json::json!({
                "formulae": [from_tap("svewro/tap/heimr", true), from_tap("me/tap/short", true)],
                "casks": []
            });
            sys.set_output(INFO_CALL, 0, info.to_string());
            for options in [PruneOptions::default(), PruneOptions::default().yes(true)] {
                println!("exit {}", run(&sys, &names, options));
            }
            println!("{} removals", removals(&sys).len());
        }
    }
}

#[test]
fn heimr_does_not_prune_itself() {
    let out = printed!("heimr_itself_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (said, times) in [
        ("exit 2", 12),
        ("0 removals", 6),
        ("svewro/tap/heimr is heimr itself", 12),
        (
            "takes that out first, and with --program the program as well heimr uninstall",
            12,
        ),
        ("removes what is listed above", 0),
    ] {
        assert_eq!(flat.matches(said).count(), times, "{said}: {out}");
    }
}

#[test]
fn absent_heimr_scenario() {
    if !child() {
        return;
    }
    let sys = setup("formulae = [\"svewro/tap/heimr\"]\n");
    println!("exit {}", run(&sys, &["heimr"], PruneOptions::default()));
}

#[test]
fn a_listed_heimr_that_is_not_installed_is_only_listed() {
    let out = printed!("absent_heimr_scenario");
    assert!(out.contains("exit 2"), "{out}");
    assert!(
        out.contains("formula/svewro/tap/heimr is in the repo"),
        "{out}"
    );
}

#[test]
fn still_needed_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    sys.set_output_full(
        "brew uninstall --formula --force jq",
        1,
        "",
        "Error: Refusing to uninstall /opt/homebrew/Cellar/jq/1.8.1\nbecause it is required by yq and zstd, which are currently installed.\nYou can override this and force removal with:\n  brew uninstall --ignore-dependencies jq\n",
    );
    let _ = run(&sys, &["jq"], PruneOptions::default().yes(true));
}

#[test]
fn a_refusal_of_homebrew_keeps_its_reason() {
    let out = printed!("still_needed_scenario");
    assert!(
        out.contains("Refusing to uninstall /opt/homebrew/Cellar/jq/1.8.1 because it is required by yq and zstd, which are currently installed"),
        "{out}"
    );
}

const CRATES: &str = "/Users/test/.cargo/.crates2.json";

const TRUNK: &[u8] =
    br#"{"installs":{"trunk 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#;

fn with_trunk(packages: &str) -> FakeSystem {
    let sys = setup(packages);
    sys.add_file(Path::new(CRATES), TRUNK);
    sys
}

#[test]
fn cargo_removes_a_crate_only_after_yes() {
    let sys = with_trunk("");
    let removal = "cargo uninstall trunk";
    sys.set_output(removal, 0, "");
    sys.set_file_after(removal, Path::new(CRATES), br#"{"installs":{}}"#);
    assert_eq!(run(&sys, &["trunk"], PruneOptions::default()), 2);
    assert!(!sys.called(removal), "{:?}", sys.calls());
    assert_eq!(run(&sys, &["trunk"], PruneOptions::default().yes(true)), 0);
    assert!(sys.called(removal), "{:?}", sys.calls());
}

#[test]
fn a_crate_that_stays_is_reported() {
    let sys = with_trunk("");
    sys.set_output("cargo uninstall trunk", 0, "");
    assert_eq!(run(&sys, &["trunk"], PruneOptions::default().yes(true)), 1);
    let sys = with_trunk("");
    sys.set_output("cargo uninstall trunk", 101, "");
    assert_eq!(run(&sys, &["trunk"], PruneOptions::default().yes(true)), 1);
}

#[test]
fn a_crate_the_repo_lists_or_ignores_stays() {
    for list in ["cargo = [\"trunk\"]\n", "ignore = [\"trunk\"]\n"] {
        let sys = with_trunk(list);
        sys.set_output("cargo uninstall trunk", 0, "");
        assert_eq!(run(&sys, &["trunk"], PruneOptions::default().yes(true)), 2);
        assert!(!sys.called("cargo uninstall"), "{list}");
    }
}

fn with_loose_tap() -> FakeSystem {
    let sys = setup("");
    sys.set_output("brew tap", 0, "loose/tap\n");
    let info = serde_json::json!({
        "formulae": [from_tap("loose/tap/one", true)],
        "casks": []
    });
    sys.set_output(INFO_CALL, 0, info.to_string());
    sys
}

const ONE: &str = "brew uninstall --formula --force loose/tap/one";

const UNTAP: &str = "brew untap loose/tap";

#[test]
fn a_tap_goes_after_its_last_package() {
    let sys = with_loose_tap();
    sys.set_output(ONE, 0, "");
    sys.set_output_after(ONE, INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(UNTAP, 0, "");
    sys.set_output_after(UNTAP, "brew tap", 0, "");
    let both = ["tap/loose/tap", "loose/tap/one"];
    assert_eq!(run(&sys, &both, PruneOptions::default().yes(true)), 0);
    let mut calls = sys.calls();
    calls.retain(|c| c == ONE || c == UNTAP);
    assert_eq!(calls, [ONE, UNTAP]);
}

#[test]
fn a_tap_stays_when_its_package_does() {
    let sys = with_loose_tap();
    sys.set_output(ONE, 1, "");
    sys.set_output(UNTAP, 0, "");
    let both = ["loose/tap", "loose/tap/one"];
    assert_eq!(run(&sys, &both, PruneOptions::default().yes(true)), 1);
    assert!(sys.called(ONE), "{:?}", sys.calls());
    assert!(!sys.called(UNTAP), "{:?}", sys.calls());
}

#[test]
fn unread_taps_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    sys.set_output("brew tap", 1, "");
    for name in ["loose/tap", "tap/loose/tap"] {
        println!("exit {}", run(&sys, &[name], PruneOptions::default()));
    }
}

#[test]
fn a_tap_homebrew_does_not_list_is_not_called_unknown() {
    let out = printed!("unread_taps_scenario");
    let said = "could not read what is installed from your taps";
    assert_eq!(out.matches(said).count(), 2, "{out}");
    assert_eq!(out.matches("exit 1").count(), 2, "{out}");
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
fn quiet_app_store_scenario() {
    if child() {
        crate::support::quiet();
        app_store_password_scenario();
    }
}

#[test]
fn a_quiet_prune_says_that_an_app_was_left_out() {
    let out = printed!("quiet_app_store_scenario");
    assert!(
        out.contains("Nothing removed; 1 App Store app was left out."),
        "{out}"
    );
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
fn a_go_program_whose_module_only_begins_alike_stays() {
    let sys = tools_mac();
    let path = "/Users/test/go/bin/goplsd";
    sys.add_file(Path::new(path), b"binary");
    let module = format!("{path}: go1.26.0\n\tpath\tgolang.org/x/tools/goplsd\n");
    sys.set_output(&format!("go version -m {path}"), 0, module);
    let name = ["golang.org/x/tools/gopls"];
    assert_eq!(run(&sys, &name, PruneOptions::default().yes(true)), 0);
    assert!(!exists(&sys, "/Users/test/go/bin/gopls"));
    assert!(exists(&sys, path), "{:?}", removals(&sys));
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

const FROM_HOMEBREW: [(&str, &str, &str, &str, &str); 2] = [
    (
        "node",
        "npm",
        "typescript",
        "npm uninstall -g typescript",
        "npm ls -g --json --depth=0",
    ),
    (
        "uv",
        "uv",
        "black",
        "uv tool uninstall black",
        "uv tool list",
    ),
];

#[test]
fn tool_from_homebrew_scenario() {
    if !child() {
        return;
    }
    for (formula, cmd, package, call, list) in FROM_HOMEBREW {
        for refused in [false, true] {
            let sys = tools_mac();
            let there = JQ.replace("jq", formula);
            let info = format!(r#"{{"formulae":[{there}],"casks":[]}}"#);
            sys.set_output(INFO_CALL, 0, info);
            let removal = format!("brew uninstall --formula --force {formula}");
            sys.set_output(&removal, 0, "");
            sys.set_output_after(&removal, INFO_CALL, 0, EMPTY_INFO);
            sys.without_tool_after(&removal, cmd);
            sys.set_output_full(call, i32::from(refused), "", "EACCES\n");
            if !refused {
                let empty = if cmd == "npm" {
                    r#"{"dependencies":{}}"#
                } else {
                    ""
                };
                sys.set_output_after(call, list, 0, empty);
            }
            let names = [&format!("formula/{formula}"), package];
            let code = run(&sys, &names, PruneOptions::default().yes(true));
            let calls = removals(&sys);
            println!("{package} {refused}: exit {code}, {}", calls.join(" then "));
        }
    }
}

#[test]
fn a_package_goes_before_the_formula_that_brought_its_tool() {
    let out = printed!("tool_from_homebrew_scenario");
    for (formula, _, package, call, _) in FROM_HOMEBREW {
        let calls = format!("{call} then brew uninstall --formula --force {formula}");
        for told in [
            format!("{package} removed"),
            format!("{package} false: exit 0, {calls}"),
            format!("still there: {package} (EACCES)"),
            format!("{package} true: exit 1, {calls}"),
        ] {
            assert_eq!(out.matches(&told).count(), 1, "{told}: {out}");
        }
    }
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

const DECOMPOSED: &str = "/Applications/U\u{308}bersicht.app";

fn umlaut_mac(packages: &str) -> FakeSystem {
    let sys = setup(packages);
    let app = "\u{dc}bersicht.app";
    cask_index(&sys, "ubersicht", &["\u{dc}bersicht"], &[app]);
    sys.add_file(&Path::new(DECOMPOSED).join("Contents/Info.plist"), PLIST);
    sys.set_output(&format!("test -w {DECOMPOSED}"), 0, "");
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys.set_output(
        "brew info --cask --json=v2 ubersicht",
        0,
        serde_json::json!({"casks": [{"artifacts": [{"app": [app]}]}]}).to_string(),
    );
    sys
}

#[test]
fn an_app_with_a_decomposed_umlaut_is_found_by_its_typed_name() {
    for name in ["\u{dc}bersicht", "U\u{308}bersicht", "ubersicht"] {
        let sys = umlaut_mac("");
        assert_eq!(run(&sys, &[name], PruneOptions::default()), 2, "{name}");
        assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
        let yes = PruneOptions::default().yes(true);
        assert_eq!(run(&sys, &[name], yes), 0, "{name}");
        assert_eq!(trashed(&sys), [format!("/usr/bin/trash -s {DECOMPOSED}")]);
    }
}

#[test]
fn a_listed_cask_whose_app_has_a_decomposed_umlaut_is_taken_over() {
    let sys = umlaut_mac("casks = [\"ubersicht\"]\n");
    let (ctx, mut state) = load(&sys);
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 0, "");
    sys.set_output("test -w /Applications/\u{dc}bersicht.app", 0, "");
    let options = ApplyOptions::default().all(true).yes(true);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        matches!(rows[0].entry.mac, Some(Val::Manual(_))),
        "{:?}",
        rows[0].entry
    );
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert!(sys.called(bundle), "{:?}", sys.calls());
}

#[test]
fn a_cask_with_two_decomposed_apps_is_taken_over() {
    let sys = setup("casks = [\"ubersicht\"]\n");
    let apps = ["\u{dc}bersicht.app", "\u{dc}bersicht Helfer.app"];
    cask_index(&sys, "ubersicht", &["\u{dc}bersicht"], &apps);
    for app in apps {
        let on_disk = heimr::unicode::decomposed(app);
        sys.add_dir(&Path::new("/Applications").join(on_disk));
        sys.set_output(&format!("test -w /Applications/{app}"), 0, "");
    }
    let (ctx, mut state) = load(&sys);
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 0, "");
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    assert!(sys.called(bundle), "{:?}", sys.calls());
}

#[test]
fn an_app_in_a_decomposed_folder_of_a_listed_cask_belongs_to_that_cask() {
    let sys = setup("casks = [\"buero\"]\n");
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"buero": {"names": ["B\u{fc}ro"], "version": "1", "raw_artifacts": [
            [":uninstall", {":delete": "/Applications/B\u{fc}ro"}],
            [":pkg", ["buero.pkg"]]
        ]}}
    });
    let index = serde_json::json!({"payload": payload.to_string(), "signatures": []});
    sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
    sys.add_dir(Path::new("/Applications/Bu\u{308}ro/Rechnung.app"));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(rows[0].entry.mac, Some(Val::Manual(None)));
}

#[test]
fn a_running_app_with_an_umlaut_stays() {
    let sys = umlaut_mac("");
    sys.set_output(
        "ps -A -o comm=",
        0,
        "/Applications/\u{dc}bersicht.app/Contents/MacOS/x\n",
    );
    let yes = PruneOptions::default().yes(true);
    assert_eq!(run(&sys, &["ubersicht"], yes), 1);
    assert!(trashed(&sys).is_empty(), "{:?}", sys.calls());
    let utf8 = ("LC_ALL".to_string(), "en_US.UTF-8".to_string());
    assert_eq!(
        sys.environment_of("ps -A -o comm="),
        Some(vec![utf8]),
        "ps escapes the name without a UTF-8 locale"
    );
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

#[test]
fn an_app_left_out_beside_a_removed_package_is_no_full_success() {
    let sys = setup("");
    sys.set_output(INFO_CALL, 0, format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#));
    let call = "brew uninstall --formula --force jq";
    sys.set_output(call, 0, "Uninstalling jq\n");
    sys.set_output_after(call, INFO_CALL, 0, EMPTY_INFO);
    sys.set_output("mas list", 0, "424389933  Final Cut Pro  (10.6.1)\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let names = ["jq", "Final Cut Pro"];
    assert_eq!(run(&sys, &names, PruneOptions::default().yes(true)), 2);
    assert_eq!(removals(&sys), [call]);
}

#[test]
fn prune_unread_scenario() {
    if !child() {
        return;
    }
    let sys = setup("");
    let first = format!(r#"{{"formulae":[{JQ}],"casks":[]}}"#);
    sys.set_outputs_in_order(INFO_CALL, &[(0, first.into_bytes()), (1, Vec::new())]);
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    commands::prune(&ctx, PruneOptions::default()).unwrap();
}

#[test]
fn prune_says_so_when_it_could_not_read_what_it_leaves_alone() {
    let out = printed!("prune_unread_scenario");
    assert!(
        out.contains("could not read what else is installed"),
        "{out}"
    );
}
