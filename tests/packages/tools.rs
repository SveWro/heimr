use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::casks::Pin;
use heimr::commands;
use heimr::commands::{ApplyOptions, PlanOptions, StatusOptions};
use heimr::fake::FakeSystem;
use heimr::model::{Status, Val};
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn setup(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys
}

fn status_of(rows: &[commands::Row], id: &str) -> (Status, bool) {
    let r = rows
        .iter()
        .find(|r| r.entry.id == id)
        .unwrap_or_else(|| panic!("no row {id}"));
    (r.status, commands::unreadable(r))
}

fn brewfile(sys: &FakeSystem) -> String {
    sys.removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("brewfile")
}

#[test]
fn a_cargo_package_on_a_mac_without_cargo_installs_is_new() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"ripgrep\"]\n"
    ));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(status_of(&rows, "cargo/ripgrep"), (Status::New, false));
}

#[test]
fn a_cargo_list_that_does_not_parse_is_unreadable() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"ripgrep\"]\n"
    ));
    sys.add_file(Path::new("/Users/test/.cargo/.crates2.json"), b"{ not json");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(
        status_of(&rows, "cargo/ripgrep"),
        (Status::Unreadable, true)
    );
    let note = rows[0].entry.note.clone().unwrap_or_default();
    assert!(note.contains(".crates2.json cannot be read"), "{note}");
}

#[test]
fn a_cargo_list_that_cannot_be_read_leaves_the_other_packages_readable() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncargo = [\"ripgrep\"]\nformulae = [\"wget\"]\n"
    ));
    sys.add_file(Path::new("/Users/test/.cargo/.crates2.json"), b"{}");
    sys.set_unreadable(Path::new("/Users/test/.cargo/.crates2.json"));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(
        status_of(&rows, "cargo/ripgrep"),
        (Status::Unreadable, true)
    );
    assert_eq!(status_of(&rows, "formula/wget"), (Status::New, false));
}

#[test]
fn extensions_come_along_when_the_editor_arrives_in_the_same_run() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"visual-studio-code\"]\nvscode = [\"ms-python.python\"]\n"
    ));
    sys.without_tool("code");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(
        status_of(&rows, "vscode/ms-python.python"),
        (Status::New, false)
    );
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let text = brewfile(&sys);
    assert!(text.contains("cask \"visual-studio-code\""), "{text}");
    assert!(text.contains("vscode \"ms-python.python\""), "{text}");
}

#[test]
fn every_missing_tool_counts_as_an_empty_list() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\ngo = [\"golang.org/x/tools/gopls\"]\nnpm = [\"typescript\"]\nuv = [\"ruff\"]\n"
    ));
    for tool in ["mas", "go", "npm", "uv"] {
        sys.without_tool(tool);
    }
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    for id in [
        "mas/937984704",
        "go/golang.org/x/tools/gopls",
        "npm/typescript",
        "uv/ruff",
    ] {
        assert_eq!(status_of(&rows, id), (Status::New, false), "{id}");
    }
}

#[test]
fn a_tool_that_is_there_but_fails_stays_unreadable() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\nnpm = [\"typescript\"]\nuv = [\"ruff\"]\n"
    ));
    sys.set_output("mas list", 1, "");
    sys.set_output("npm ls -g --json --depth=0", 1, "");
    sys.set_output("uv tool list", 2, "");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    for id in ["mas/937984704", "npm/typescript", "uv/ruff"] {
        assert!(status_of(&rows, id).1, "{id}");
    }
}

#[test]
fn capture_all_on_a_mac_without_the_editor_keeps_the_extension_for_the_others() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nvscode = [\"ms-python.python\"]\n"
    ));
    sys.without_tool("code");
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("packages"), None, true).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("vscode = [\"ms-python.python\"]"), "{text}");
    assert!(text.contains("\"-ms-python.python\""), "{text}");
}

fn unreadable_mac(formulae: &str, extensions: &str) -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [{formulae}]\nvscode = [{extensions}]\n"
    ));
    let installed: Vec<String> = formulae
        .split(", ")
        .filter(|f| !f.is_empty())
        .map(|f| {
            format!(
                r#"{{"name":{f},"full_name":{f},"installed":[{{"installed_on_request":true}}]}}"#
            )
        })
        .collect();
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[{}],"casks":[]}}"#, installed.join(",")),
    );
    sys.set_output("code --list-extensions", 1, "");
    sys
}

#[test]
fn status_counts_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_mac(
        "\"gh\", \"jq\", \"wget\"",
        "\"ms-python.python\", \"rust-lang.rust-analyzer\"",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn status_counts_an_unreadable_package_once() {
    let out = printed!("status_counts_scenario");
    assert!(
        out.contains("3 of 5 entries in sync; 2 not readable."),
        "{out}"
    );
    assert!(
        out.contains("a package tool is installed but gave no list"),
        "{out}"
    );
    assert!(!out.contains("defaults export"), "{out}");
    assert!(!out.contains("heimr apply --all"), "{out}");
    assert!(!out.contains("mac absent"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn status_overflow_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_mac("", "\"ms-python.python\"");
    let (ctx, mut state) = load(&sys);
    let code = commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn status_with_nothing_in_sync_and_one_unreadable_entry() {
    let out = printed!("status_overflow_scenario");
    assert!(
        out.contains("0 of 1 entry in sync; 1 not readable."),
        "{out}"
    );
    assert!(!out.contains("panicked"), "{out}");
}

#[test]
fn plan_unreadable_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_mac("\"gh\"", "\"ms-python.python\"");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    let (ctx, mut state) = load(&sys);
    let code = commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn plan_does_not_offer_an_unreadable_entry_as_left_out() {
    let out = printed!("plan_unreadable_scenario");
    assert!(
        out.contains("new in the repo  packages: formula gh"),
        "{out}"
    );
    assert!(!out.contains("vscode ms-python.python"), "{out}");
}

#[test]
fn diff_unreadable_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_mac("", "\"ms-python.python\"");
    let (ctx, mut state) = load(&sys);
    let code = commands::diff(&ctx, &mut state, Some("packages"), None).unwrap();
    println!("exit {code}");
}

#[test]
fn diff_names_the_package_tool_for_an_unreadable_entry() {
    let out = printed!("diff_unreadable_scenario");
    assert!(
        out.contains("the package tool gave no list on this Mac"),
        "{out}"
    );
    assert!(!out.contains("the domain could not be read"), "{out}");
    assert!(
        out.contains("1 entry not readable, nothing compared."),
        "{out}"
    );
}

fn index_with(casks: serde_json::Value) -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": casks
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn renamed_mac(app: &str) -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"qbittorrent\", \"bitcoin-core\", \"toolbox\"]\n"
    ));
    sys.add_file(
        Path::new(INDEX),
        index_with(serde_json::json!({
            "qbittorrent": {"desc": "Torrent client", "names": ["qBittorrent"], "version": "5.1",
                            "raw_artifacts": [[":app", ["qbittorrent.app"], {":target": "qBittorrent.app"}]]},
            "bitcoin-core": {"desc": "Bitcoin client", "names": ["Bitcoin Core"], "version": "29.0",
                             "raw_artifacts": [[":app", ["Bitcoin-Qt.app"], {":target": "Bitcoin Core.app"}]]},
            "toolbox": {"desc": "Tools", "names": ["Toolbox"], "version": "1.2",
                        "raw_artifacts": [[":app", ["tool-1.2.app"], {":target": "Tool Pro.app"}]]}
        }))
        .as_bytes(),
    );
    sys.add_dir(Path::new(app));
    sys
}

#[test]
fn a_copy_under_the_name_homebrew_installs_counts_as_installed_by_hand() {
    for (app, id) in [
        ("/Applications/qbittorrent.app", "cask/qbittorrent"),
        ("/Applications/qBittorrent.app", "cask/qbittorrent"),
        ("/Applications/Bitcoin Core.app", "cask/bitcoin-core"),
        ("/Applications/Tool Pro.app", "cask/toolbox"),
    ] {
        let sys = renamed_mac(app);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        let row = rows.iter().find(|r| r.entry.id == id).unwrap();
        assert!(
            matches!(row.entry.mac, Some(Val::Manual(_))),
            "{app}: {:?}",
            row.entry
        );
    }
}

#[test]
fn a_copy_under_the_download_name_of_a_renamed_app_is_not_claimed() {
    for app in ["/Applications/Bitcoin-Qt.app", "/Applications/tool-1.2.app"] {
        let sys = renamed_mac(app);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        for id in ["cask/bitcoin-core", "cask/toolbox"] {
            let row = rows.iter().find(|r| r.entry.id == id).unwrap();
            assert!(row.entry.mac.is_none(), "{app}: {:?}", row.entry);
        }
    }
}

#[test]
fn a_renamed_cask_installs_next_to_an_app_store_app_of_the_download_name() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ncasks = [\"telegram-desktop\"]\n"
    ));
    sys.add_file(
        Path::new(INDEX),
        index_with(serde_json::json!({
            "telegram-desktop": {"desc": "Messenger", "names": ["Telegram Desktop"], "version": "6.2",
                                 "raw_artifacts": [[":app", ["Telegram.app"], {":target": "Telegram Desktop.app"}]]}
        }))
        .as_bytes(),
    );
    sys.add_dir(Path::new("/Applications/Telegram.app"));
    sys.add_file(
        Path::new("/Applications/Telegram.app/Contents/_MASReceipt"),
        b"",
    );
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(rows[0].entry.mac.is_none(), "{:?}", rows[0].entry);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/telegram-desktop"),
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.called(BUNDLE), "{:?}", sys.calls());
    assert!(brewfile(&sys).contains("cask \"telegram-desktop\""));
}

#[test]
fn own_casks_name_their_apps_as_homebrew_installs_them() {
    let cask = heimr::casks::parse_cask(
        "cask \"tool\" do\n  app \"chrome-mac/Chromium.app\"\n  app \"Bitcoin-Qt.app\", target: \"Bitcoin Core.app\"  # renamed\n  app \"Tool.app\"\nend\n",
    );
    assert_eq!(cask.apps, ["Chromium.app", "Bitcoin Core.app", "Tool.app"]);
}

#[test]
fn the_brew_info_fallback_names_apps_as_homebrew_installs_them() {
    let sys = setup(ONLY_PACKAGES);
    sys.set_output(
        "brew info --json=v2 --cask me/tap/tool",
        0,
        r#"{"casks":[{"token":"tool","artifacts":[{"app":["chrome-mac/Chromium.app"]},{"app":["Bitcoin-Qt.app",{"target":"Bitcoin Core.app"}]},{"app":["One.app","Two.app"]}]}]}"#,
    );
    let (ctx, _) = load(&sys);
    let apps = heimr::areas::packages::cask_apps(&ctx, None, &[], "me/tap/tool");
    assert_eq!(
        apps,
        ["Chromium.app", "Bitcoin Core.app", "One.app", "Two.app"]
    );
}

#[test]
fn without_an_index_an_unqualified_cask_brings_the_repo_taps() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"nikitabobko/tap\"]\ncasks = [\"aerospace\"]\n"
    ));
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/aerospace"),
        ApplyOptions::default().all(true).yes(true),
    );
    let text = brewfile(&sys);
    assert!(text.contains("tap \"nikitabobko/tap\""), "{text}");
    assert!(text.contains("cask \"aerospace\""), "{text}");
}

#[test]
fn with_an_index_a_core_formula_leaves_new_taps_out() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\ntaps = [\"nikitabobko/tap\"]\nformulae = [\"jq\"]\n"
    ));
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {"jq": {"desc": "JSON processor", "version": "1.8"}},
        "casks": {}
    });
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("formula/jq"),
        ApplyOptions::default().all(true).yes(true),
    );
    let text = brewfile(&sys);
    assert!(!text.contains("nikitabobko/tap"), "{text}");
}

fn store_mac(get: (i32, &str), list_after: &str) -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Amphetamine\", id = 937984704 }}]\n"
    ));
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
        get.0,
        get.1,
    );
    sys.set_output_after(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas get 937984704",
        "mas list",
        0,
        list_after,
    );
    sys
}

#[test]
fn lagging_list_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac((0, "==> Installed Amphetamine (5.3)\n"), "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn a_successful_mas_get_is_not_called_a_failure() {
    let out = printed!("lagging_list_scenario");
    assert!(!out.contains("did not install it"), "{out}");
}

#[test]
fn wrong_id_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac(
        (0, "==> Installed Some Other App (1.0)\n"),
        "937984704  Some Other App  (1.0)\n",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn mas_get_reports_an_id_that_belongs_to_another_app() {
    let out = printed!("wrong_id_scenario");
    assert!(
        out.contains(
            "the App Store gave id 937984704 as Some Other App; check the id in heimr.toml"
        ),
        "{out}"
    );
}

#[test]
fn right_id_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac(
        (0, "==> Installed Amphetamine (5.3)\n"),
        "937984704  Amphetamine  (5.3)\n",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn mas_get_says_nothing_more_when_the_name_matches() {
    let out = printed!("right_id_scenario");
    assert!(!out.contains("check the id"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn mas_get_is_not_tried_when_nobody_is_signed_in() {
    let sys = store_mac((1, ""), "");
    sys.set_output_full(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
        1,
        "",
        "Error: Not signed in to the App Store\n",
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704"));
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas get"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_macos_block_with_a_comment_after_do_is_still_seen() {
    let source = "cask \"tool\" do\n  on_ventura :or_newer do # newer systems\n    version \"2.0\"\n    sha256 \"bbb\"\n  end\n\n  url \"https://x/tool-#{version}.dmg\"\n  app \"Tool.app\"\nend\n";
    let err = heimr::casks::check_source(source, "tool").unwrap_err();
    assert!(
        err.to_string().contains("particular macOS versions"),
        "{err}"
    );
}

#[test]
fn a_macos_block_without_version_checksum_or_url_can_be_pinned() {
    let source = "cask \"tool\" do\n  version \"2.0\"\n  sha256 \"bbb\"\n\n  url \"https://x/tool-#{version}.dmg\"\n\n  on_monterey :or_older do\n    depends_on macos: \">= :big_sur\"\n    caveats do\n      requires_rosetta\n    end\n  end\n\n  app \"Tool.app\"\nend\n";
    heimr::casks::check_source(source, "tool").unwrap();
    let pinned = heimr::casks::pin_text(source, "tool", "tool@2", "2.5", Some("SHA")).unwrap();
    assert!(pinned.contains("version \"2.5\""), "{pinned}");
    assert!(pinned.contains("sha256 \"SHA\""), "{pinned}");
}

#[test]
fn cask_pin_refuses_macos_blocks_before_it_downloads() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n"
    ));
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/t/tool.rb",
        b"cask \"tool\" do\n  on_ventura :or_newer do\n    version \"2.0\"\n    sha256 \"bbb\"\n    url \"https://x/tool-#{version}.dmg\"\n  end\n  app \"Tool.app\"\nend\n",
    );
    let (ctx, mut state) = load(&sys);
    let err = heimr::casks::pin(&ctx, &mut state, Pin::new("tool", "2.5"), "shared").unwrap_err();
    assert!(
        err.to_string().contains("particular macOS versions"),
        "{err}"
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("--max-time 600")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn signed_out_scenario() {
    if !child() {
        return;
    }
    let sys = store_mac((1, ""), "");
    sys.set_output_full(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas install 937984704",
        1,
        "",
        "Error: Not signed in to the App Store\n",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn a_refused_install_is_shown_once_when_nothing_else_helps() {
    let out = printed!("signed_out_scenario");
    assert_eq!(
        out.matches("App Store: Not signed in to the App Store")
            .count(),
        1,
        "{out}"
    );
    assert!(out.contains("did not install it (exit 1)"), "{out}");
}

const NPM: &str = "npm ls -g --json --depth=0";

#[test]
fn capture_keeps_an_npm_package_when_npm_fails_with_a_json_error() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nnpm = [\"typescript\"]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(
        NPM,
        0,
        r#"{"dependencies":{"npm":{"version":"11.0.0"},"typescript":{"version":"5.9.0"}}}"#,
    );
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert!(rows.iter().all(|r| r.status == Status::InSync));
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
    }
    sys.set_output(
        NPM,
        1,
        "{\n  \"error\": {\n    \"code\": \"EACCES\",\n    \"summary\": \"permission denied, scandir '/opt/homebrew/lib/node_modules'\"\n  }\n}\n",
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.entry.id.to_string(),
                r.status,
                commands::unreadable(r),
                r.entry.note.clone(),
            )
        })
        .collect();
    commands::capture(&ctx, &mut state, Some("packages"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("typescript"),
        "capture removed typescript: {seen:?}\n{text}"
    );
}

#[test]
fn a_uv_tool_listed_with_extras_counts_as_installed() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nuv = [\"black[jupyter]\", \"ruff\", \"mypy[reports]\"]\n"
    ));
    sys.set_output(
        "uv tool list",
        0,
        "black v24.2.0\n- black\n- blackd\nruff v0.6.9\n- ruff\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let row = |id: &str| {
        rows.iter()
            .find(|r| r.entry.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    };
    assert_eq!(row("uv/black[jupyter]").entry.mac, Some(Val::Present));
    assert_eq!(row("uv/ruff").entry.mac, Some(Val::Present));
    assert_eq!(row("uv/mypy[reports]").entry.mac, None);
    assert!(
        !rows.iter().any(|r| r.entry.id == "uv/black"),
        "{:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn uv_and_cargo_names_match_in_any_spelling_their_tools_accept() {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[packages]\nuv = [\"Ruff\", \"Py_Yaml.Tool\"]\ncargo = [\"cargo_edit\"]\n"
    ));
    sys.set_output(
        "uv tool list",
        0,
        "ruff v0.5.0\n- ruff\npy-yaml-tool v1.0\n- pyy\n",
    );
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"cargo-edit 0.13.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    for id in ["uv/Ruff", "uv/Py_Yaml.Tool", "cargo/cargo_edit"] {
        assert_eq!(status_of(&rows, id), (Status::InSync, false), "{id}");
    }
    let ids: Vec<String> = rows.iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
}

fn pinned_mac(in_tap: &str) -> FakeSystem {
    let sys = setup(&format!(
        "{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\nurl = \"ssh://git.example/me/mac\"\n\n[packages]\ncasks = [\"me/mac/nova@12\"]\n"
    ));
    let tap = "/opt/homebrew/Library/Taps/me/homebrew-mac";
    sys.add_file(Path::new("/repo/Casks/nova@12.rb"), b"new");
    sys.add_file(
        Path::new(&format!("{tap}/Casks/nova@12.rb")),
        in_tap.as_bytes(),
    );
    sys.set_output("brew --repository", 0, "/opt/homebrew\n");
    sys.set_output("brew tap", 0, "me/mac\n");
    sys.set_output(BUNDLE, 0, "");
    sys.set_output(&format!("git -C {tap} pull --ff-only --quiet"), 0, "");
    sys
}

fn apply_pinned(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let _ = commands::apply(&ctx, &mut state, Some("packages"), Some("nova@12"), options).unwrap();
}

#[test]
fn a_cask_of_your_own_waits_until_homebrew_has_the_pushed_file() {
    let pull = "git -C /opt/homebrew/Library/Taps/me/homebrew-mac pull";
    let sys = pinned_mac("old");
    apply_pinned(&sys);
    assert!(sys.called(pull), "{:?}", sys.calls());
    assert!(!sys.called(BUNDLE), "{:?}", sys.calls());
    let sys = pinned_mac("old");
    sys.set_file_after(
        "git -C /opt/homebrew/Library/Taps/me/homebrew-mac pull --ff-only --quiet",
        Path::new("/opt/homebrew/Library/Taps/me/homebrew-mac/Casks/nova@12.rb"),
        b"new",
    );
    apply_pinned(&sys);
    assert!(sys.called(BUNDLE), "{:?}", sys.calls());
    let sys = pinned_mac("new");
    apply_pinned(&sys);
    assert!(!sys.called(pull), "{:?}", sys.calls());
    assert!(sys.called(BUNDLE), "{:?}", sys.calls());
}
