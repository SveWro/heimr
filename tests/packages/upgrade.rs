use crate::support::{child, copy_base, load, printed, ONLY_PACKAGES};
use heimr::areas::packages::{
    latest_stable_needs, parse_active_toolchain, parse_rustup_check, Active, Toolchain,
};
use heimr::commands;
use heimr::commands::UpgradeOptions;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::runner::{self, brew_events, cargo_events, rustup_events, Event, Item, Tool};
use std::path::Path;

const TRUNK_INDEX: &str = "https://index.crates.io/tr/un/trunk";

const STABLE: &str = "stable-aarch64-apple-darwin";

const UPDATE: &str = "rustup update --no-self-update stable-aarch64-apple-darwin";

const INSTALL: &str = "cargo install --locked trunk@0.22.1";

const RUST_FORMULA: &str = r#"{"formulae":[{"name":"rust","full_name":"rust","installed":[{"version":"1.90.0","installed_on_request":true}],"versions":{"stable":"1.99.1"},"revision":0,"outdated":true,"pinned":false}],"casks":[]}"#;

fn crates_file(version: &str) -> Vec<u8> {
    serde_json::json!({ "installs": {
        format!("trunk {version} (registry+https://github.com/rust-lang/crates.io-index)"): {}
    }})
    .to_string()
    .into_bytes()
}

fn rust_mac(rustc: &str, needs: &str) -> FakeSystem {
    rust_mac_at(rustc, needs, "/Users/test/.cargo/bin/rustc")
}

fn rust_mac_at(rustc: &str, needs: &str, path: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"trunk\"]\n").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.21.14"),
    );
    let curl = format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {TRUNK_INDEX}");
    sys.set_output_full(
        &curl,
        0,
        &format!("{{\"vers\":\"0.21.14\",\"yanked\":false,\"rust_version\":\"1.80\"}}\n{{\"vers\":\"0.22.1\",\"yanked\":false,\"rust_version\":\"{needs}\"}}\n"),
        "200",
    );
    sys.set_output("rustup --version", 0, "rustup 1.29.0 (2026-09-01)\n");
    sys.set_output(
        "rustup toolchain list",
        0,
        format!("{STABLE} (active, default)\n1.85.0-aarch64-apple-darwin\n"),
    );
    sys.set_output("/usr/bin/which rustc", 0, format!("{path}\n"));
    sys.set_output(
        "rustup check",
        100,
        format!("{STABLE} - update available: 1.90.0 (1159e78c4 2025-09-14) -> 1.99.1 (58cf8f9c3 2026-10-13)\nrustup - update available : 1.29.0 -> 1.29.2\n"),
    );
    sys.set_output(
        "rustc --version",
        0,
        format!("rustc {rustc} (1159e78c4 2025-09-14)\n"),
    );
    sys.set_output(
        "rustup show active-toolchain",
        0,
        format!("{STABLE} (default)\n"),
    );
    sys.set_output(
        UPDATE,
        0,
        format!("info: syncing channel updates for '{STABLE}'\n  {STABLE} updated - rustc 1.99.1 (58cf8f9c3 2026-10-13) (from rustc 1.90.0 (1159e78c4 2025-09-14))\n"),
    );
    sys.set_output_after(
        UPDATE,
        "rustup check",
        100,
        format!("{STABLE} - up to date: 1.99.1 (58cf8f9c3 2026-10-13)\nrustup - update available : 1.29.0 -> 1.29.2\n"),
    );
    sys.set_output_after(
        UPDATE,
        "rustc --version",
        0,
        "rustc 1.99.1 (58cf8f9c3 2026-10-13)\n",
    );
    sys.set_output(
        "rustup self update",
        0,
        "info: checking for self-update\ninfo: rustup updated - 1.29.2 (from 1.29.0)\n",
    );
    sys.set_output_after(
        "rustup self update",
        "rustup check",
        0,
        format!(
            "{STABLE} - up to date: 1.99.1 (58cf8f9c3 2026-10-13)\nrustup - up to date : 1.29.2\n"
        ),
    );
    sys.set_output(
        INSTALL,
        0,
        "   Replaced package `trunk v0.21.14` with `trunk v0.22.1` (executable `trunk`)\n",
    );
    sys.set_file_after(
        INSTALL,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.22.1"),
    );
    sys
}

fn at(sys: &FakeSystem, call: &str) -> Option<usize> {
    sys.calls().iter().position(|c| c == call)
}

#[test]
fn an_old_rust_toolchain_is_offered_and_brought_up_before_the_crates_that_need_it() {
    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert!(
        survey.behind.iter().any(|b| b == "Rust stable"),
        "{:?}",
        survey.behind
    );
    assert!(
        survey.behind.iter().any(|b| b == "rustup"),
        "{:?}",
        survey.behind
    );
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0,
        "{:?}",
        sys.calls()
    );
    let update = at(&sys, UPDATE).expect("the toolchain is updated");
    let install = at(&sys, INSTALL).expect("the crate is installed");
    assert!(update < install, "{:?}", sys.calls());
    assert!(sys.called("rustup self update"), "{:?}", sys.calls());
}

#[test]
fn a_crate_waits_when_the_rust_it_needs_is_left_out() {
    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    );
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());
    assert!(!sys.called("rustup update"), "{:?}", sys.calls());
}

#[test]
fn a_rust_from_elsewhere_that_is_new_enough_lets_the_crate_through() {
    let sys = rust_mac_at("1.96.0", "1.95", "/opt/homebrew/bin/rustc");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    );
    assert!(sys.called(INSTALL), "{:?}", sys.calls());

    let sys = rust_mac_at("1.96.0", "1.96.1", "/opt/homebrew/bin/rustc");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    );
    assert!(
        !sys.called(INSTALL),
        "a rustup update does not help a cargo that rustup does not provide: {:?}",
        sys.calls()
    );

    let sys = rust_mac_at("1.96.0-beta.3", "1.96", "/opt/homebrew/bin/rustc");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    );
    assert!(
        sys.called(INSTALL),
        "a beta of 1.96 builds what needs 1.96: {:?}",
        sys.calls()
    );
}

#[test]
fn a_homebrew_rust_does_not_help_a_cargo_from_rustup() {
    let sys = rust_mac("1.90.0", "1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"rust","full_name":"rust","installed":[{"version":"1.90.0","installed_on_request":true}],"versions":{"stable":"1.99.1"},"revision":0,"outdated":true,"pinned":false}],"casks":[]}"#,
    );
    sys.set_output("brew upgrade --formula rust", 0, "");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    );
    assert!(
        sys.called("brew upgrade --formula rust"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());
}

#[test]
fn an_upgrade_of_one_tool_asks_rustup_only_when_that_tool_needs_it() {
    let sys = rust_mac("1.90.0", "1.80");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
    assert!(sys.called(INSTALL), "{:?}", sys.calls());
    assert!(!sys.called("rustup check"), "{:?}", sys.calls());

    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());
    assert!(
        sys.called("rustup check"),
        "the note names the toolchain that would help: {:?}",
        sys.calls()
    );
}

#[test]
fn without_rustup_nothing_is_asked() {
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output("rustup --version", 1, "");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert!(!survey.behind.iter().any(|b| b.starts_with("Rust")));
    assert!(!sys.called("rustup check"), "{:?}", sys.calls());
}

#[test]
fn rustup_offline_names_its_channels_as_not_checked() {
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output("rustup check", 1, "error: could not download file\n");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert_eq!(survey.unchecked, vec!["Rust stable".to_string()]);
}

#[test]
fn rustup_answering_with_updates_is_not_an_error() {
    let sys = rust_mac("1.90.0", "1.80");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert!(survey.unchecked.is_empty(), "{:?}", survey.unchecked);
    assert!(
        survey.behind.iter().any(|b| b == "Rust stable"),
        "{:?}",
        survey.behind
    );
}

#[test]
fn rustup_check_reads_updates_and_current_toolchains() {
    let found = parse_rustup_check(
        "stable-aarch64-apple-darwin - update available: 1.90.0 (1159e78c4 2025-09-14) -> 1.99.1 (58cf8f9c3 2026-10-13)\nnightly-aarch64-apple-darwin - up to date: 1.101.0-nightly (abc 2026-10-29)\nrustup - update available : 1.29.0 -> 1.29.2\ninfo: some note\n",
    );
    assert_eq!(
        found,
        vec![
            Toolchain {
                name: "stable-aarch64-apple-darwin".into(),
                installed: "1.90.0".into(),
                available: Some("1.99.1".into()),
            },
            Toolchain {
                name: "nightly-aarch64-apple-darwin".into(),
                installed: "1.101.0-nightly".into(),
                available: None,
            },
            Toolchain {
                name: "rustup".into(),
                installed: "1.29.0".into(),
                available: Some("1.29.2".into()),
            },
        ]
    );
}

#[test]
fn builds_of_the_same_nightly_version_are_told_apart() {
    let versions = |line: &str| {
        let found = parse_rustup_check(line).remove(0);
        (found.installed, found.available.unwrap())
    };
    assert_eq!(
        versions("nightly-aarch64-apple-darwin - Update available : 1.101.0-nightly (ccc 2026-01-01) -> 1.101.0-nightly (ddd 2026-01-05)"),
        (
            "1.101.0-nightly 2026-01-01".into(),
            "1.101.0-nightly 2026-01-05".into()
        )
    );
    assert_eq!(
        versions("nightly-aarch64-apple-darwin - Update available : 1.101.0-nightly (ccc 2026-01-01) -> 1.101.0-nightly (ddd 2026-01-01)"),
        ("1.101.0-nightly ccc".into(), "1.101.0-nightly ddd".into())
    );
    assert_eq!(
        versions("nightly-aarch64-apple-darwin - Update available : 1.100.0-nightly (ccc 2026-01-01) -> 1.101.0-nightly (ddd 2026-01-05)"),
        ("1.100.0-nightly".into(), "1.101.0-nightly".into())
    );
}

#[test]
fn the_index_tells_which_rust_the_newest_version_needs() {
    let index = "{\"vers\":\"0.21.14\",\"yanked\":false,\"rust_version\":\"1.80\"}\n{\"vers\":\"0.22.1\",\"yanked\":false,\"rust_version\":\"1.96.1\"}\n{\"vers\":\"0.23.0\",\"yanked\":true,\"rust_version\":\"1.99\"}\n";
    assert_eq!(
        latest_stable_needs(index),
        Some(("0.22.1".into(), Some("1.96.1".into())))
    );
    assert_eq!(
        latest_stable_needs("{\"vers\":\"1.0.0\",\"yanked\":false}\n"),
        Some(("1.0.0".into(), None))
    );
}

#[test]
fn rustup_lines_become_steps_and_results() {
    let items = vec![
        Item::new(STABLE, "Rust stable", "1.99.1"),
        Item::new("rustup", "rustup", "1.29.2"),
    ];
    let ev = |l: &str| rustup_events(l, &items);
    assert_eq!(
        ev(&format!("info: syncing channel updates for '{STABLE}'")),
        [Event::Working(0, "updating")]
    );
    assert_eq!(
        ev("info: downloading 6 components"),
        [Event::Phase("downloading")]
    );
    assert_eq!(
        ev(&format!(
            "  {STABLE} updated - rustc 1.99.1 (58cf8f9c3 2026-10-13) (from rustc 1.90.0)"
        )),
        [Event::Done(0)]
    );
    assert_eq!(
        ev("info: rustup updated - 1.29.2 (from 1.29.0)"),
        [Event::Done(1)]
    );
    assert_eq!(
        ev(&format!(
            "  {STABLE} unchanged - rustc 1.90.0 (1159e78c4 2025-09-14)"
        )),
        []
    );
    assert_eq!(
        ev("error: toolchain 'x' is not installed"),
        [Event::Error("toolchain 'x' is not installed".into())]
    );
}

#[test]
fn a_cask_homebrew_rolls_back_is_not_counted_as_upgraded() {
    let mut docker = Item::new("docker-desktop", "docker-desktop", "4.97.0");
    docker.target = "4.97.0,244584".into();
    let items = vec![docker];
    let ev = |l: &str| brew_events(l, &items);
    assert_eq!(
        ev("==> Purging files for version 4.97.0,244584 of Cask docker-desktop"),
        [Event::Failed(0)]
    );
    assert_eq!(
        ev("==> Purging files for version 4.61.0,219004 of Cask docker-desktop"),
        [Event::Done(0)]
    );
    let mut studio = Item::new("bambu-studio", "bambu-studio", "02.08.02.61");
    studio.target = "02.08.02.61,20261001000000".into();
    let studio = vec![studio];
    assert_eq!(
        brew_events(
            "==> Purging files for version 02.08.02.61,20260820225108 of Cask bambu-studio",
            &studio
        ),
        [Event::Done(0)]
    );
    assert_eq!(
        brew_events(
            "==> Purging files for version 02.08.02.61,20261001000000 of Cask bambu-studio",
            &studio
        ),
        [Event::Failed(0)]
    );
    assert_eq!(
        ev("Error: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1."),
        [
            Event::Failed(0),
            Event::Error(
                "docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1."
                    .into()
            )
        ]
    );
}

#[test]
fn a_crate_cargo_did_not_move_is_not_counted_as_upgraded() {
    let items = vec![
        Item::new("trunk", "trunk", "0.22.1"),
        Item::new("cargo-binstall", "cargo-binstall", "1.26.1"),
        Item::new("cargo-leptos", "cargo-leptos", "0.3.11"),
    ];
    let ev = |l: &str| cargo_events(l, &items);
    assert_eq!(
        ev("     Ignored package `trunk v0.21.14` is already installed, use --force to override"),
        [Event::Failed(0)]
    );
    assert_eq!(
        ev("     Ignored package `trunk v0.22.1` is already installed, use --force to override"),
        [Event::Done(0)]
    );
    assert_eq!(
        ev("error: cannot install package `cargo-binstall 1.26.1`, it requires rustc 1.96.1 or newer, while the currently active rustc version is 1.90.0"),
        [
            Event::Failed(1),
            Event::NeedsRust("1.96.1".into()),
            Event::Error("cannot install package `cargo-binstall 1.26.1`, it requires rustc 1.96.1 or newer, while the currently active rustc version is 1.90.0".into())
        ]
    );
    assert_eq!(
        ev("error: failed to compile `cargo-leptos v0.3.11`, intermediate artifacts can be found at `/tmp/x`."),
        [
            Event::Failed(2),
            Event::Error("failed to compile `cargo-leptos v0.3.11`, intermediate artifacts can be found at `/tmp/x`.".into())
        ]
    );
}

#[test]
fn a_version_cargo_cannot_find_fails_that_crate_and_the_summary_stays_out() {
    let items = vec![
        Item::new("cargo-leptos", "cargo-leptos", "0.3.12"),
        Item::new("trunk", "trunk", "0.22.2"),
    ];
    let ev = |l: &str| cargo_events(l, &items);
    assert_eq!(
        ev("error: could not find `trunk` in registry `crates-io` with version `=0.22.2`"),
        [
            Event::Failed(1),
            Event::Error(
                "could not find `trunk` in registry `crates-io` with version `=0.22.2`".into()
            )
        ]
    );
    assert_eq!(ev("error: some crates failed to install"), []);
}

#[test]
fn homebrew_keeps_the_root_access_heimr_asked_for() {
    for keep in [true, false] {
        let sys = FakeSystem::new("TestMac");
        sys.add_file(
            Path::new("/repo/heimr.toml"),
            format!("{ONLY_PACKAGES}[packages]\n").as_bytes(),
        );
        let cmd = "brew upgrade --cask docker-desktop";
        sys.set_output(cmd, 0, "");
        let (ctx, _) = load(&sys);
        let items = vec![Item::new("docker-desktop", "docker-desktop", "4.97.0")];
        runner::run(
            &ctx,
            &runner::Job {
                tag: "upgrade",
                title: "Casks",
                tool: Tool::Brew,
                cmd: "brew",
                args: &["upgrade", "--cask", "docker-desktop"],
                env: &runner::BREW_ENV,
                items: &items,
                keep_root: keep,
            },
        )
        .unwrap();
        let env = sys.environment_of(cmd).expect("brew ran");
        let has = |k: &str, v: &str| env.iter().any(|(a, b)| a == k && b == v);
        assert_eq!(has("HOMEBREW_SUDO_CHECKED", "1"), keep, "{env:?}");
        assert!(has("SUDO_ASKPASS", "/usr/bin/false"), "{env:?}");
    }
}

#[test]
fn the_app_store_waits_without_sudo() {
    let sys = keynote_mac();
    sys.set_output("/usr/bin/sudo -n true", 1, "sudo: a password is required\n");
    let (ctx, mut state) = load(&sys);
    let done = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas update"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(done.password, 1, "{done:?}");
    assert_eq!(done.code, 2, "{done:?}");
    assert_eq!(
        sys.calls()
            .iter()
            .filter(|c| *c == "/usr/bin/sudo -n true")
            .count(),
        1,
        "heimr asks right before the App Store step and nowhere else: {:?}",
        sys.calls()
    );
    assert!(
        !sys.called("/usr/bin/sudo -k"),
        "sudo was never granted, so nothing is dropped: {:?}",
        sys.calls()
    );
}

fn keynote_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!(
            "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
        )
        .as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    sys
}

#[test]
fn sudo_credentials_are_dropped_right_after_the_app_store_update() {
    let sys = keynote_mac();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_output(update, 0, "==> Installed Keynote (14.2)\n");
    sys.set_output_after(update, "mas outdated --json", 0, "");
    let (ctx, mut state) = load(&sys);
    let done = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let calls = sys.calls();
    let asked = calls
        .iter()
        .position(|c| c == "/usr/bin/sudo -n true")
        .expect("asked for root access");
    let store = calls
        .iter()
        .position(|c| c == update)
        .expect("the App Store ran");
    let dropped = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(asked < store && store < dropped, "{calls:?}");
    assert_eq!(done.code, 0, "{done:?}");
}

#[test]
fn a_mas_binary_writable_by_others_never_runs_as_root() {
    let sys = keynote_mac();
    sys.add_file_mode(Path::new("/opt/homebrew/bin/mas"), b"", 0o777);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (ctx, mut state) = load(&sys);
    let done = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.called("/usr/bin/sudo -n true"),
        "heimr does not even ask: {:?}",
        sys.calls()
    );
    assert_eq!(done.password, 0, "a password would not help: {done:?}");
}

#[test]
fn a_left_out_app_is_not_counted_as_unchecked_when_the_check_fails() {
    let sys = keynote_waits_mac();
    sys.add_file_mode(Path::new("/opt/homebrew/bin/mas"), b"", 0o777);
    sys.set_output_after("brew upgrade --formula node", "mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let done = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew upgrade --formula node"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(done.code, 0, "{done:?}");
}

fn installer_index() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {
            "mullvad-vpn": {"desc": "VPN client", "names": ["Mullvad VPN"], "version": "2026.5", "raw_artifacts": [[":pkg", ["x.pkg"]]]},
            "stats": {"desc": "System monitor for the menu bar", "names": ["Stats"], "version": "3.0.16", "raw_artifacts": [[":app", ["Stats.app"]]]}
        }
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

#[test]
fn a_cask_with_an_installer_upgrades_in_a_separate_run_as_root() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"mullvad-vpn\", \"stats\"]\n").as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        installer_index().as_bytes(),
    );
    let casks = |mullvad: &str, stats: &str| {
        format!(
            r#"{{"formulae":[],"casks":[{{"token":"mullvad-vpn","full_token":"mullvad-vpn","installed":"{mullvad}","version":"2026.5","outdated":{},"auto_updates":null,"bundle_short_version":null}},{{"token":"stats","full_token":"stats","installed":"{stats}","version":"3.0.16","outdated":{},"auto_updates":null,"bundle_short_version":null}}]}}"#,
            mullvad != "2026.5",
            stats != "3.0.16"
        )
    };
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        casks("2026.4", "3.0.15"),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew upgrade --cask stats", 0, "");
    let installer = "brew upgrade --cask mullvad-vpn";
    sys.set_output(installer, 0, "");
    sys.set_output_after(
        installer,
        "brew info --json=v2 --installed",
        0,
        casks("2026.5", "3.0.16"),
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let calls = sys.calls();
    let at = |c: &str| calls.iter().position(|x| x == c);
    let plain = at("brew upgrade --cask stats").expect("stats ran on its own");
    let asked = at("/usr/bin/sudo -n true").expect("asked for root access");
    let rooted = at(installer).expect("the installer cask ran");
    let dropped = calls
        .iter()
        .rposition(|x| x == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(
        plain < asked && asked < rooted && rooted < dropped,
        "{calls:?}"
    );
    let checked = |c: &str| {
        sys.environment_of(c)
            .unwrap_or_default()
            .iter()
            .any(|(k, v)| k == "HOMEBREW_SUDO_CHECKED" && v == "1")
    };
    assert!(!checked("brew upgrade --cask stats"), "{calls:?}");
    assert!(checked(installer), "{calls:?}");
    assert_eq!(up.code, 0, "{up:?}");
}

fn installer_mac(mullvad: &str, stats: &str) -> String {
    format!(
        r#"{{"formulae":[],"casks":[{{"token":"mullvad-vpn","full_token":"mullvad-vpn","installed":"{mullvad}","version":"2026.5","outdated":{},"auto_updates":null,"bundle_short_version":null}},{{"token":"stats","full_token":"stats","installed":"{stats}","version":"3.0.16","outdated":{},"auto_updates":null,"bundle_short_version":null}}]}}"#,
        mullvad != "2026.5",
        stats != "3.0.16"
    )
}

fn installer_retry_run(installer_code: i32) -> (FakeSystem, commands::Upgraded) {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"mullvad-vpn\", \"stats\"]\n").as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        installer_index().as_bytes(),
    );
    let info = "brew info --json=v2 --installed";
    sys.set_output(info, 0, installer_mac("2026.4", "3.0.15"));
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(
        "brew upgrade --cask stats",
        1,
        "sudo: a password is required\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys.set_outputs_in_order("/usr/bin/sudo -v", &[(1, Vec::new()), (0, Vec::new())]);
    for cmd in [
        "brew upgrade --cask mullvad-vpn stats",
        "brew upgrade --cask stats mullvad-vpn",
        "brew upgrade --cask mullvad-vpn",
    ] {
        sys.set_output(cmd, installer_code, "");
        let after = if installer_code == 0 {
            installer_mac("2026.5", "3.0.16")
        } else {
            installer_mac("2026.4", "3.0.16")
        };
        sys.set_output_after(cmd, info, 0, after);
    }
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    (sys, up)
}

#[test]
fn an_installer_cask_that_ran_on_the_second_password_counts_as_upgraded() {
    let (sys, up) = installer_retry_run(0);
    assert!(
        sys.calls()
            .iter()
            .any(|c| c.starts_with("brew upgrade --cask") && c.contains("mullvad-vpn")),
        "{:?}",
        sys.calls()
    );
    assert_eq!(up.password, 0, "{up:?}");
    assert!(up.done.iter().any(|d| d.contains("mullvad-vpn")), "{up:?}");
    assert_eq!(up.code, 0, "{up:?}");
}

#[test]
fn an_installer_cask_that_failed_on_the_second_password_fails_the_run() {
    let (_, up) = installer_retry_run(1);
    assert_eq!(up.password, 0, "{up:?}");
    assert_eq!(up.code, 1, "{up:?}");
}

#[test]
fn doctor_notices_when_homebrew_stops_honoring_the_sudo_check() {
    let askpass = "SUDO_ASKPASS\n";
    let checked = "return true if ENV[\"HOMEBREW_SUDO_CHECKED\"] == \"1\"\n";
    let together = format!("{askpass}{checked}");
    let main = "system_command.rb";
    let arguments = "system_command/arguments.rb";
    let execution = "system_command/execution.rb";
    for (files, lost) in [
        (vec![(main, together.as_str())], vec![]),
        (vec![(main, askpass)], vec!["HOMEBREW_SUDO_CHECKED"]),
        (
            vec![
                (main, "class SystemCommand\n"),
                (arguments, askpass),
                (execution, checked),
            ],
            vec![],
        ),
        (
            vec![(main, "class SystemCommand\n"), (execution, checked)],
            vec!["SUDO_ASKPASS"],
        ),
        (
            vec![(main, "class SystemCommand\n"), (arguments, askpass)],
            vec!["HOMEBREW_SUDO_CHECKED"],
        ),
    ] {
        let sys = FakeSystem::new("TestMac");
        sys.add_file(
            Path::new("/repo/heimr.toml"),
            format!("{ONLY_PACKAGES}[packages]\n").as_bytes(),
        );
        sys.set_output("brew --version", 0, "Homebrew 7.0.23\n");
        sys.set_output("brew --repository", 0, "/opt/homebrew\n");
        let lib = Path::new("/opt/homebrew/Library/Homebrew");
        sys.add_file(
            &lib.join("utils/sudo.sh"),
            b"elif ! SUDO_OUTPUT=\"$(LC_ALL=C \"${SUDO}\" --reset-timestamp 2>&1)\"\n",
        );
        for (name, text) in &files {
            sys.add_file(&lib.join(name), text.as_bytes());
        }
        let (ctx, _) = load(&sys);
        let found: Vec<&str> = heimr::doctor::interfaces(&ctx)
            .into_iter()
            .filter(|x| x.level == heimr::doctor::Level::Problem)
            .filter_map(|x| {
                ["HOMEBREW_SUDO_CHECKED", "SUDO_ASKPASS"]
                    .into_iter()
                    .find(|name| x.text.contains(name))
            })
            .collect();
        assert_eq!(found, lost, "{files:?}");
    }
}

#[test]
fn a_rustup_from_homebrew_is_brought_up_like_any_rustup() {
    let sys = rust_mac_at("1.90.0", "1.96.1", "/opt/homebrew/opt/rustup/bin/rustc");
    sys.add_link(
        Path::new("/opt/homebrew/opt/rustup/bin/rustc"),
        Path::new("/opt/homebrew/Cellar/rustup/1.29.0/bin/rustup-init"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    );
    let update = at(&sys, UPDATE).expect("the toolchain is updated");
    let install = at(&sys, INSTALL).expect("the crate is installed");
    assert!(update < install, "{:?}", sys.calls());
}

fn brew_rust_mac(needs: &str) -> FakeSystem {
    let sys = rust_mac_at("1.90.0", needs, "/opt/homebrew/bin/rustc");
    sys.add_link(
        Path::new("/opt/homebrew/bin/rustc"),
        Path::new("/opt/homebrew/Cellar/rust/1.90.0/bin/rustc"),
    );
    sys.set_output("brew info --json=v2 --installed", 0, RUST_FORMULA);
    sys.set_output("brew upgrade --formula rust", 0, "");
    sys
}

#[test]
fn a_homebrew_rust_is_brought_up_before_the_crates_that_need_it() {
    let sys = brew_rust_mac("1.96.1");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    );
    let brew = at(&sys, "brew upgrade --formula rust").expect("Homebrew's Rust is upgraded");
    let install = at(&sys, INSTALL).expect("the crate is installed");
    assert!(brew < install, "{:?}", sys.calls());
}

#[test]
fn the_hint_names_only_a_rust_that_lets_the_tools_through() {
    let trunk = ["trunk".to_string()];

    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &trunk,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        up.rust,
        [format!("heimr upgrade rustup/{STABLE} cargo/trunk")]
    );
    assert_eq!(up.code, 2, "{up:?}");
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());

    let sys = rust_mac("1.90.0", "1.99.5");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(up.rust.is_empty(), "stable reaches 1.99.1 only: {up:?}");
    assert!(sys.called(UPDATE), "{:?}", sys.calls());
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());

    let sys = rust_mac("1.90.0", "1.96.1");
    sys.set_output(
        "rustup check",
        100,
        format!("{STABLE} - up to date: 1.90.0 (1159e78c4 2025-09-14)\nrustup - update available : 1.29.0 -> 1.29.2\n"),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        up.rust.is_empty(),
        "a newer rustup brings no newer Rust: {up:?}"
    );
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());

    let sys = brew_rust_mac("1.96.1");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &trunk,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(up.rust, ["heimr upgrade formula/rust cargo/trunk"]);

    let sys = rust_mac_at("1.90.0", "1.96.1", "/usr/local/bin/rustc");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(up.rust.is_empty(), "{up:?}");
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());
}

#[test]
fn an_override_decides_which_rust_counts() {
    let sys = rust_mac("1.85.0", "1.96.1");
    sys.set_output(
        "rustup show active-toolchain",
        0,
        "1.85.0-aarch64-apple-darwin (overridden by '/Users/test/work/rust-toolchain.toml')\n",
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(UPDATE), "{:?}", sys.calls());
    assert!(
        !sys.called(INSTALL),
        "a newer stable does not help a pinned toolchain: {:?}",
        sys.calls()
    );
    assert!(up.rust.is_empty(), "{up:?}");

    let sys = rust_mac("1.90.0", "1.96.1");
    sys.set_output(
        "rustup show active-toolchain",
        0,
        format!("{STABLE} (environment override by RUSTUP_TOOLCHAIN)\n"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let update = at(&sys, UPDATE).expect("the toolchain is updated");
    let install = at(&sys, INSTALL).expect("an override that names stable gains from it");
    assert!(update < install, "{:?}", sys.calls());
}

#[test]
fn the_active_toolchain_says_whether_it_is_overridden() {
    let active = |name: &str, why: Option<&str>| Active {
        name: name.into(),
        overridden: why.map(String::from),
    };
    assert_eq!(
        parse_active_toolchain(&format!("{STABLE} (default)\n")),
        Some(active(STABLE, None))
    );
    assert_eq!(
        parse_active_toolchain(&format!("{STABLE}\n")),
        Some(active(STABLE, None))
    );
    assert_eq!(
        parse_active_toolchain(
            "1.85.0-aarch64-apple-darwin (overridden by '/w/rust-toolchain.toml')\n"
        ),
        Some(active(
            "1.85.0-aarch64-apple-darwin",
            Some("overridden by '/w/rust-toolchain.toml'")
        ))
    );
    assert_eq!(parse_active_toolchain("\n"), None);
}

#[test]
fn rustup_that_hangs_is_named_instead_of_skipped() {
    let sys = rust_mac("1.90.0", "1.96.1");
    sys.hang("rustup check");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert_eq!(survey.unchecked, vec!["Rust stable".to_string()]);

    let sys = rust_mac("1.90.0", "1.96.1");
    sys.hang("rustup check");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(up.rust.is_empty(), "{up:?}");
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());
}

#[test]
fn rust_and_minor_channels_reach_the_toolchains() {
    let sys = rust_mac("1.90.0", "1.80");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_named(
        &ctx,
        &mut state,
        &["rust".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
    assert!(sys.called(UPDATE), "{:?}", sys.calls());
    assert!(!sys.called(INSTALL), "{:?}", sys.calls());

    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(
        "rustup toolchain list",
        0,
        format!(
            "{STABLE} (active, default)\n1.85-aarch64-apple-darwin\n1.85.0-aarch64-apple-darwin\n"
        ),
    );
    sys.set_output("rustup check", 1, "error: could not download file\n");
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert_eq!(
        survey.unchecked,
        vec!["Rust 1.85".to_string(), "Rust stable".to_string()]
    );
}

const DOCKER: &str = r#"{"formulae":[],"casks":[{"token":"docker-desktop","full_token":"docker-desktop","installed":"4.61.0,219004","version":"4.97.0,244584","outdated":true,"pinned":false,"auto_updates":null,"bundle_short_version":null}]}"#;

#[test]
fn a_cask_homebrew_rolled_back_gets_no_tick() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(
        "brew upgrade --cask docker-desktop",
        1,
        "==> Upgrading docker-desktop\n==> Purging files for version 4.97.0,244584 of Cask docker-desktop\n",
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew upgrade --cask docker-desktop"),
        "{:?}",
        sys.calls()
    );
    assert!(up.done.is_empty(), "{up:?}");
    assert_eq!(up.code, 1, "{up:?}");
}

fn keynote_waits_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!(
            "{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
        )
        .as_bytes(),
    );
    let node = |version: &str, outdated: bool| {
        format!(
            r#"{{"formulae":[{{"name":"node","full_name":"node","linked_keg":"{version}","installed":[{{"version":"{version}","installed_on_request":true}}],"versions":{{"stable":"26.10.0"}},"revision":0,"outdated":{outdated},"pinned":false}}],"casks":[]}}"#
        )
    };
    sys.set_output("brew info --json=v2 --installed", 0, node("25.6.1", true));
    sys.set_output("brew upgrade --formula node", 0, "");
    sys.set_output_after(
        "brew upgrade --formula node",
        "brew info --json=v2 --installed",
        0,
        node("26.10.0", false),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "sudo: a password is required\n");
    sys
}

#[test]
fn what_ran_before_the_app_store_waited_still_counts() {
    let sys = keynote_waits_mac();
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew upgrade --formula node"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(up.done, ["formula/node"], "{up:?}");
    assert_eq!(up.password, 1, "{up:?}");
    assert_eq!(up.code, 0, "{up:?}");
    let env = sys
        .environment_of("brew upgrade --formula node")
        .unwrap_or_default();
    assert!(
        !env.iter().any(|(k, _)| k == "HOMEBREW_SUDO_CHECKED"),
        "formulae run without root: {env:?}"
    );
}

#[test]
fn keynote_waits_scenario() {
    if !child() {
        return;
    }
    let sys = keynote_waits_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn quiet_upgrades_scenario() {
    if child() {
        crate::support::quiet();
        keynote_waits_scenario();
        rust_waits_scenario();
    }
}

#[test]
fn a_quiet_upgrade_says_what_was_left_out() {
    let text = printed!("quiet_upgrades_scenario");
    for line in [
        "1 package left out because no password was given",
        "Nothing upgraded on TestMac; 1 package waits for a newer Rust.",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[test]
fn an_app_store_app_left_out_for_the_password_says_how_to_enter_it() {
    let text = printed!("keynote_waits_scenario");
    assert!(
        text.contains(
            "left out because it needs a password: Keynote; run heimr upgrade in a terminal to enter it"
        ),
        "{text}"
    );
}

#[test]
fn rust_waits_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    println!("exit {}", up.code);
}

#[test]
fn the_waiting_tools_are_named_with_the_rust_that_helps() {
    let text = printed!("rust_waits_scenario");
    for line in [
        "left unchanged: trunk 0.22.1 needs Rust 1.96.1, and cargo uses 1.90.0 here",
        "heimr upgrade rustup/stable-aarch64-apple-darwin cargo/trunk",
        "upgrades Rust stable to 1.99.1 first, then the tool",
        "Nothing upgraded on TestMac; 1 package waits for a newer Rust.",
        "exit 2",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[test]
fn rust_override_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.85.0", "1.96.1");
    sys.set_output(
        "rustup show active-toolchain",
        0,
        "1.85.0-aarch64-apple-darwin (overridden by '/Users/test/work/rust-toolchain.toml')\n",
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_pinned_toolchain_is_named_as_the_reason() {
    let text = printed!("rust_override_scenario");
    assert!(
        text.contains("cargo uses 1.85.0-aarch64-apple-darwin here (overridden by '/Users/test/work/rust-toolchain.toml'); for this tool, that setting has to name Rust 1.96.1 or newer"),
        "{text}"
    );
    assert!(!text.contains("heimr upgrade rustup/"), "{text}");
}

#[test]
fn rust_hangs_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.96.1");
    sys.hang("rustup check");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_rustup_that_hangs_is_reported_with_the_reason() {
    let text = printed!("rust_hangs_scenario");
    assert!(
        text.contains("heimr cannot determine whether rustup offers Rust 1.96.1: rustup check did not answer within 60 s"),
        "{text}"
    );
}

#[test]
fn rust_falls_short_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.99.5");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    println!("exit {}", up.code);
}

#[test]
fn the_last_line_counts_the_tools_that_still_wait() {
    let text = printed!("rust_falls_short_scenario");
    for line in [
        "rustup has no Rust 1.99.5 or newer for stable-aarch64-apple-darwin, which cargo uses here",
        "Upgraded 2 packages; 1 package waits for a newer Rust.",
        "exit 0",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert!(!text.contains("✓ Upgraded"), "{text}");
}

struct RustFormula {
    on_request: bool,
    outdated: bool,
    pinned: bool,
}

fn rust_formula(rust: RustFormula) -> String {
    let RustFormula {
        on_request,
        outdated,
        pinned,
    } = rust;
    let stable = if outdated { "1.99.1" } else { "1.90.0" };
    format!(
        r#"{{"formulae":[{{"name":"rust","full_name":"rust","installed":[{{"version":"1.90.0","installed_on_request":{on_request}}}],"versions":{{"stable":"{stable}"}},"revision":0,"outdated":{outdated},"pinned":{pinned}}}],"casks":[]}}"#
    )
}

#[test]
fn a_pinned_or_current_homebrew_rust_gets_no_hint() {
    let trunk = ["trunk".to_string()];
    for (on_request, outdated, pinned) in [
        (true, true, true),
        (false, true, true),
        (true, false, false),
    ] {
        let sys = brew_rust_mac("1.96.1");
        sys.set_output(
            "brew info --json=v2 --installed",
            0,
            rust_formula(RustFormula {
                on_request,
                outdated,
                pinned,
            }),
        );
        let (ctx, mut state) = load(&sys);
        let up = commands::upgrade_report(
            &ctx,
            &mut state,
            &trunk,
            &[],
            UpgradeOptions::default().yes(true),
        )
        .unwrap();
        assert!(
            up.rust.is_empty(),
            "{on_request} {outdated} {pinned}: {up:?}"
        );
        assert_eq!(up.code, 2, "{up:?}");
        assert!(!sys.called(INSTALL), "{:?}", sys.calls());
    }
}

#[test]
fn rust_pinned_scenario() {
    if !child() {
        return;
    }
    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: false,
            outdated: true,
            pinned: true,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_pinned_homebrew_rust_is_named_as_the_reason() {
    let text = printed!("rust_pinned_scenario");
    assert!(
        text.contains("cargo uses Homebrew's Rust here, but brew pin holds it at 1.90.0; after brew unpin rust, heimr can upgrade it to 1.99.1 for trunk"),
        "{text}"
    );
    assert!(!text.contains("heimr upgrade formula/rust"), "{text}");
}

#[test]
fn a_homebrew_rust_installed_for_something_else_counts_too() {
    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: false,
            outdated: true,
            pinned: false,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &["rustup".into()],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let brew = at(&sys, "brew upgrade --formula rust").expect("the dependency is upgraded");
    let install = at(&sys, INSTALL).expect("the crate is installed");
    assert!(brew < install, "{:?}", sys.calls());

    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: false,
            outdated: true,
            pinned: false,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(up.rust, ["heimr upgrade formula/rust cargo/trunk"]);

    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: false,
            outdated: true,
            pinned: false,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let named = ["formula/rust".to_string(), "cargo/trunk".to_string()];
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &named,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let brew = at(&sys, "brew upgrade --formula rust").expect("the hint upgrades the dependency");
    let install = at(&sys, INSTALL).expect("and then the crate");
    assert!(brew < install, "{:?}", sys.calls());
}

fn two_crates_mac(bar_needs: &str) -> FakeSystem {
    let sys = rust_mac("1.90.0", "1.96.1");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"bar\", \"trunk\"]\n").as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        serde_json::json!({ "installs": {
            "trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)": {},
            "bar 1.0.0 (registry+https://github.com/rust-lang/crates.io-index)": {}
        }})
        .to_string()
        .as_bytes(),
    );
    sys.set_output_full(
        "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/3/b/bar",
        0,
        &format!("{{\"vers\":\"1.0.0\",\"yanked\":false,\"rust_version\":\"1.80\"}}\n{{\"vers\":\"2.0.0\",\"yanked\":false,\"rust_version\":\"{bar_needs}\"}}\n"),
        "200",
    );
    sys
}

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

const HOST: &str = "rustc 1.100.0\nhost: aarch64-apple-darwin\nrelease: 1.100.0\n";

fn trunk_record(version: &str, programs: &[&str], target: &str) -> Vec<u8> {
    serde_json::json!({ "installs": {
        format!("trunk {version} ({CRATES_IO})"): {
            "bins": programs,
            "features": [],
            "profile": "release",
            "target": target,
            "rustc": HOST,
        }
    }})
    .to_string()
    .into_bytes()
}

fn trunk_mac(before: &[&str], target: &str) -> FakeSystem {
    let sys = rust_mac("1.99.1", "1.80");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        &trunk_record("0.21.14", before, target),
    );
    sys
}

fn trunk_source(sys: &FakeSystem) {
    sys.add_file(
        Path::new("/Users/test/.cargo/registry/src/index.crates.io-1949/trunk-0.21.14/Cargo.toml"),
        b"[package]\nname = \"trunk\"\nversion = \"0.21.14\"\n\n[[bin]]\nname = \"trunk\"\n\n[[bin]]\nname = \"twig\"\n\n[[bin]]\nname = \"leaf\"\nrequired-features = [\"leaf\"]\n",
    );
}

fn installs_of(sys: &FakeSystem) -> Vec<String> {
    let (ctx, mut state) = load(sys);
    let names = ["trunk".to_string()];
    let options = UpgradeOptions::default().yes(true);
    let done = commands::upgrade_report(&ctx, &mut state, &names, &[], options).unwrap();
    println!("exit {}", done.code);
    let mut calls = sys.calls();
    calls.retain(|c| c.starts_with("cargo install"));
    calls
}

#[test]
fn a_crate_keeps_the_target_it_was_built_for() {
    let host = "aarch64-apple-darwin";
    let sys = trunk_mac(&["trunk"], "x86_64-apple-darwin");
    assert_eq!(
        installs_of(&sys),
        ["cargo install --locked --target x86_64-apple-darwin trunk@0.22.1"]
    );
    assert_eq!(installs_of(&trunk_mac(&["trunk"], host)), [INSTALL]);
}

#[test]
fn a_program_that_was_left_out_stays_out() {
    let host = "aarch64-apple-darwin";
    let sys = trunk_mac(&["trunk"], host);
    trunk_source(&sys);
    assert_eq!(
        installs_of(&sys),
        ["cargo install --locked --bin trunk trunk@0.22.1"]
    );
    let sys = trunk_mac(&["trunk", "twig"], host);
    trunk_source(&sys);
    assert_eq!(installs_of(&sys), [INSTALL], "nothing was left out");
    let sys = trunk_mac(&["an-example"], host);
    trunk_source(&sys);
    assert_eq!(installs_of(&sys), [INSTALL], "--bin takes no example");
}

#[test]
fn programs_scenario() {
    if !child() {
        return;
    }
    let host = "aarch64-apple-darwin";
    let record = Path::new("/Users/test/.cargo/.crates2.json");
    let sys = trunk_mac(&["trunk"], host);
    sys.set_file_after(
        INSTALL,
        record,
        &trunk_record("0.22.1", &["trunk", "twig"], host),
    );
    installs_of(&sys);
    println!("== renamed");
    let sys = trunk_mac(&["trunk"], host);
    trunk_source(&sys);
    sys.set_output(
        "cargo install --locked --bin trunk trunk@0.22.1",
        101,
        "error: failed to compile `trunk v0.22.1`, intermediate artifacts can be found at `/tmp/x`.\n\nCaused by:\n  no bin target named `trunk` in `registry+https://github.com/rust-lang/crates.io-index#trunk@0.22.1` package\n",
    );
    let kept = |version: &str, programs: &[&str]| {
        (
            format!("trunk {version} ({CRATES_IO})"),
            serde_json::json!({ "bins": programs }),
        )
    };
    let both: serde_json::Map<String, serde_json::Value> = [
        kept("0.21.14", &["trunk"]),
        kept("0.22.1", &["stem", "twig"]),
    ]
    .into_iter()
    .collect();
    sys.set_file_after(
        INSTALL,
        record,
        serde_json::json!({ "installs": both })
            .to_string()
            .as_bytes(),
    );
    installs_of(&sys);
}

#[test]
fn new_and_renamed_programs_of_a_crate_are_named() {
    let out = printed!("programs_scenario");
    let (added, renamed) = out.split_once("== renamed").unwrap();
    assert!(
        added.contains("cargo also installed twig, which trunk did not have here before; cargo uninstall trunk@0.22.1 --bin twig removes it"),
        "{out}"
    );
    assert!(added.contains("exit 0"), "{out}");
    assert!(
        renamed.contains("trunk no longer has a program that was chosen here, so heimr installs all of its programs"),
        "{out}"
    );
    assert!(
        renamed.contains("--bin stem --bin twig removes them"),
        "{out}"
    );
    assert!(renamed.contains("exit 0"), "{out}");
}

fn needs_features(program: &str, features: &str) -> String {
    format!(
        "  Installing trunk v0.22.1\nerror: failed to compile `trunk v0.22.1`, intermediate artifacts can be found at `/tmp/x`.\n\nCaused by:\n  target `{program}` in package `trunk` requires the features: {features}\n  Consider enabling them by passing, e.g., `--features=\"x\"`\n"
    )
}

fn gated_mac() -> FakeSystem {
    let sys = trunk_mac(&["trunk", "twig"], "aarch64-apple-darwin");
    sys.add_file(
        Path::new("/Users/test/.cargo/registry/src/index.crates.io-1949/trunk-0.21.14/Cargo.toml"),
        b"[package]\nname = \"trunk\"\nversion = \"0.21.14\"\n\n[[bin]]\nname = \"trunk\"\n\n[[bin]]\nname = \"twig\"\n\n[[bin]]\nname = \"stem\"\n",
    );
    sys.set_output(
        "cargo install --locked --bin trunk --bin twig trunk@0.22.1",
        101,
        needs_features("trunk", "`cli`, `net`"),
    );
    sys.set_output(
        "cargo install --locked --features cli,net --bin trunk --bin twig trunk@0.22.1",
        101,
        needs_features("twig", "`web`"),
    );
    sys
}

const GATED: &str =
    "cargo install --locked --features cli,net --features web --bin trunk --bin twig trunk@0.22.1";

#[test]
fn a_chosen_program_gets_the_features_it_needs_now() {
    let sys = gated_mac();
    sys.set_output(GATED, 0, "");
    sys.set_file_after(
        GATED,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &trunk_record("0.22.1", &["trunk", "twig"], "aarch64-apple-darwin"),
    );
    let (ctx, mut state) = load(&sys);
    let names = ["trunk".to_string()];
    let options = UpgradeOptions::default().yes(true);
    let done = commands::upgrade_report(&ctx, &mut state, &names, &[], options).unwrap();
    assert!(sys.called(GATED), "{:?}", sys.calls());
    assert_eq!(done.code, 0, "{done:?}");
}

#[test]
fn needed_features_scenario() {
    if !child() {
        return;
    }
    let sys = gated_mac();
    sys.set_output(GATED, 101, needs_features("twig", "`web`"));
    assert_eq!(installs_of(&sys).len(), 3);
}

#[test]
fn features_a_program_needs_are_named() {
    let out = printed!("needed_features_scenario");
    assert!(
        out.contains(
            "trunk now needs the features cli, net, so heimr installs trunk 0.22.1 with them"
        ),
        "{out}"
    );
    assert!(
        out.contains("twig now needs the feature web, so heimr installs trunk 0.22.1 with it"),
        "{out}"
    );
    assert!(
        out.contains("cargo: target `twig` in package `trunk` requires the features: `web`"),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
}

fn mixed_sources_mac() -> FakeSystem {
    let sys = two_crates_mac("1.80");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"alt\", \"bar\", \"gitty\", \"trunk\"]\n")
            .as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        serde_json::json!({ "installs": {
            format!("trunk 0.21.14 ({CRATES_IO})"): {},
            format!("bar 1.0.0 ({CRATES_IO})"): {},
            "alt 1.0.0 (sparse+https://cargo.example.com/index/)": {},
            "gitty 1.0.0 (git+https://git.example.com/gitty#aaaaaaa)": {},
        }})
        .to_string()
        .as_bytes(),
    );
    sys
}

#[test]
fn only_crates_from_crates_io_count_as_not_checked() {
    let sys = mixed_sources_mac();
    for index in [
        TRUNK_INDEX.to_string(),
        "https://index.crates.io/3/b/bar".into(),
    ] {
        sys.set_output(
            &format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {index}"),
            28,
            "",
        );
    }
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert_eq!(survey.unchecked, ["bar", "trunk"]);
}

#[test]
fn an_upgrade_asks_crates_io_once_for_each_crate() {
    let sys = two_crates_mac("1.80");
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true);
    commands::upgrade_report(&ctx, &mut state, &[], &[], options).unwrap();
    assert!(sys.called("cargo install"), "{:?}", sys.calls());
    let mut asked = sys.calls();
    asked.retain(|c| c.starts_with("curl") && c.contains("index.crates.io"));
    assert_eq!(asked.len(), 2, "{asked:?}");
}

#[test]
fn pinned_next_to_toolchains_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","installed":[{"version":"1.8.1","installed_on_request":true}],"versions":{"stable":"1.8.2"},"revision":0,"outdated":true,"pinned":true}],"casks":[]}"#,
    );
    let (ctx, mut state) = load(&sys);
    commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.22.1"),
    );
    commands::outdated(&ctx, &mut state, None, None, false).unwrap();
}

#[test]
fn the_upgrade_hint_names_rustup_as_a_source() {
    let out = printed!("pinned_next_to_toolchains_scenario");
    assert!(out.contains("updates the 3 from rustup and cargo"), "{out}");
    assert!(out.contains("updates the 2 from rustup)"), "{out}");
}

#[test]
fn a_crate_that_needs_too_much_does_not_hide_the_hint_for_the_others() {
    let sys = two_crates_mac("1.99.5");
    let (ctx, mut state) = load(&sys);
    let named = ["trunk".to_string(), "bar".to_string()];
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &named,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        up.rust,
        [format!("heimr upgrade rustup/{STABLE} cargo/trunk")]
    );
    assert_eq!(up.waiting.len(), 2, "{up:?}");
}

fn late_mac() -> FakeSystem {
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(
        INSTALL,
        101,
        "  Installing trunk v0.22.1\nerror: failed to compile `trunk v0.22.1`, intermediate artifacts can be found at `/tmp/x`.\nCaused by:\n  rustc 1.90.0 is not supported by the following package:\n    cargo-util-schemas@0.14.2 requires rustc 1.96\n",
    );
    sys.set_file_after(
        INSTALL,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.21.14"),
    );
    sys
}

#[test]
fn a_crate_whose_dependency_needs_a_newer_rust_gets_the_rust_hint() {
    let sys = late_mac();
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(INSTALL), "{:?}", sys.calls());
    assert_eq!(
        up.rust,
        [format!("heimr upgrade rustup/{STABLE} cargo/trunk")]
    );
    assert_eq!(
        up.waiting,
        ["trunk 0.22.1 needs Rust 1.96 to build, and cargo uses 1.90.0 here"]
    );
    assert_eq!(up.code, 1, "{up:?}");
}

#[test]
fn a_crate_listed_in_another_spelling_still_gets_the_rust_hint() {
    let sys = rust_mac("1.90.0", "1.80");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"cargo_edit\"]\n").as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"cargo-edit 0.13.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    sys.set_output_full(
        "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/ca/rg/cargo-edit",
        0,
        "{\"vers\":\"0.13.0\",\"yanked\":false,\"rust_version\":\"1.80\"}\n{\"vers\":\"0.14.0\",\"yanked\":false,\"rust_version\":\"1.80\"}\n",
        "200",
    );
    let install = "cargo install --locked cargo-edit@0.14.0";
    sys.set_output(
        install,
        101,
        "  Installing cargo-edit v0.14.0\nerror: failed to compile `cargo-edit v0.14.0`, intermediate artifacts can be found at `/tmp/x`.\nCaused by:\n  rustc 1.90.0 is not supported by the following package:\n    cargo-util-schemas@0.14.2 requires rustc 1.96\n",
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["cargo_edit".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(install), "{:?}", sys.calls());
    assert!(
        up.waiting
            .iter()
            .any(|w| w.contains("needs Rust 1.96 to build")),
        "{up:?}"
    );
}

#[test]
fn rust_late_scenario() {
    if !child() {
        return;
    }
    let sys = late_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_crate_that_failed_for_rust_is_not_offered_a_plain_retry() {
    let text = printed!("rust_late_scenario");
    assert!(
        text.contains("trunk 0.22.1 needs Rust 1.96 to build, and cargo uses 1.90.0 here"),
        "{text}"
    );
    assert!(
        text.contains("heimr upgrade rustup/stable-aarch64-apple-darwin cargo/trunk"),
        "{text}"
    );
    assert!(!text.contains("tries it again"), "{text}");
    assert!(!text.contains("for a newer Rust"), "{text}");
}

#[test]
fn cargo_says_which_rust_a_dependency_needs() {
    let items = vec![Item::new("trunk", "trunk", "0.22.1")];
    let ev = |l: &str| cargo_events(l, &items);
    assert_eq!(
        ev("    cargo-util-schemas@0.14.2 requires rustc 1.96"),
        [Event::NeedsRust("1.96".into())]
    );
    assert_eq!(
        ev("  rustc 1.90.0 is not supported by the following package:"),
        []
    );
}

#[test]
fn a_toolchain_rustup_left_unchanged_gets_no_tick() {
    let sys = rust_mac("1.90.0", "1.80");
    let behind = format!("{STABLE} - update available: 1.90.0 (1159e78c4 2025-09-14) -> 1.99.1 (58cf8f9c3 2026-10-13)\n");
    sys.set_output(
        UPDATE,
        0,
        format!("info: syncing channel updates for '{STABLE}'\n  {STABLE} unchanged - rustc 1.90.0 (1159e78c4 2025-09-14)\n"),
    );
    sys.set_output_after(
        UPDATE,
        "rustup check",
        100,
        format!("{behind}rustup - update available : 1.29.0 -> 1.29.2\n"),
    );
    sys.set_output_after(
        UPDATE,
        "rustc --version",
        0,
        "rustc 1.90.0 (1159e78c4 2025-09-14)\n",
    );
    sys.set_output_after(
        "rustup self update",
        "rustup check",
        100,
        format!("{behind}rustup - up to date : 1.29.2\n"),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(UPDATE), "{:?}", sys.calls());
    assert!(
        !up.done.iter().any(|d| d == &format!("rustup/{STABLE}")),
        "{up:?}"
    );
    assert!(up.done.iter().any(|d| d == "cargo/trunk"), "{up:?}");
    assert_eq!(up.code, 1, "{up:?}");
}

#[test]
fn without_yes_nothing_is_upgraded_but_the_hint_still_appears() {
    let sys = rust_mac("1.90.0", "1.96.1");
    let (ctx, mut state) = load(&sys);
    let named = ["trunk".to_string(), "rustup/rustup".to_string()];
    let up =
        commands::upgrade_report(&ctx, &mut state, &named, &[], UpgradeOptions::default()).unwrap();
    assert_eq!(up.code, 2, "{up:?}");
    assert_eq!(
        up.rust,
        [format!("heimr upgrade rustup/{STABLE} cargo/trunk")]
    );
    assert!(!sys.called("rustup self update"), "{:?}", sys.calls());
}

#[test]
fn a_package_with_an_error_after_its_tick_is_not_counted_as_done() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    let cmd = "brew upgrade --cask docker-desktop";
    sys.set_output(
        cmd,
        1,
        "==> Purging files for version 4.61.0,219004 of Cask docker-desktop\nError: docker-desktop: the post-install step failed\n",
    );
    sys.set_output_after(
        cmd,
        "brew info --json=v2 --installed",
        0,
        DOCKER
            .replace(
                "\"installed\":\"4.61.0,219004\"",
                "\"installed\":\"4.97.0,244584\"",
            )
            .replace("\"outdated\":true", "\"outdated\":false"),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(cmd), "{:?}", sys.calls());
    assert!(up.done.is_empty(), "{up:?}");
}

#[test]
fn rolled_back_cask_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(
        "brew upgrade --cask docker-desktop",
        1,
        "==> Upgrading docker-desktop\n==> Purging files for version 4.97.0,244584 of Cask docker-desktop\n",
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_rolled_back_cask_never_shows_a_tick_on_the_way() {
    let text = printed!("rolled_back_cask_scenario");
    assert!(text.contains("still behind: docker-desktop"), "{text}");
    assert!(
        !text.lines().any(|l| l.starts_with("docker-desktop")),
        "{text}"
    );
}

fn ignoring_rust_mac(on_request: bool) -> FakeSystem {
    let sys = brew_rust_mac("1.96.1");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"trunk\"]\nignore = [\"rust\"]\n").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request,
            outdated: true,
            pinned: false,
        }),
    );
    sys
}

#[test]
fn an_ignored_homebrew_rust_gets_no_hint() {
    for on_request in [true, false] {
        let sys = ignoring_rust_mac(on_request);
        let (ctx, mut state) = load(&sys);
        let up = commands::upgrade_report(
            &ctx,
            &mut state,
            &["trunk".into()],
            &[],
            UpgradeOptions::default().yes(true),
        )
        .unwrap();
        assert!(up.rust.is_empty(), "{on_request}: {up:?}");

        let sys = ignoring_rust_mac(on_request);
        let (ctx, mut state) = load(&sys);
        let up = commands::upgrade_report(
            &ctx,
            &mut state,
            &[],
            &["rustup".into()],
            UpgradeOptions::default().yes(true),
        )
        .unwrap();
        assert!(up.rust.is_empty(), "{on_request}: {up:?}");
        assert!(
            !sys.called("brew upgrade --formula rust"),
            "{on_request}: {:?}",
            sys.calls()
        );
        assert!(!sys.called(INSTALL), "{on_request}: {:?}", sys.calls());
    }
}

#[test]
fn rust_pinned_current_scenario() {
    if !child() {
        return;
    }
    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: true,
            outdated: false,
            pinned: true,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn rust_pinned_short_scenario() {
    if !child() {
        return;
    }
    let sys = brew_rust_mac("1.96.1");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: true,
            outdated: true,
            pinned: true,
        })
        .replace("1.99.1", "1.95.0"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn a_pinned_homebrew_rust_without_a_newer_one_promises_nothing() {
    for scenario in ["rust_pinned_current_scenario", "rust_pinned_short_scenario"] {
        let text = printed!(scenario);
        assert!(
            text.contains(
                "cargo uses Homebrew's Rust here, and Homebrew has no Rust 1.96.1 or newer yet"
            ),
            "{scenario}: {text}"
        );
        assert!(!text.contains("brew unpin rust"), "{scenario}: {text}");
    }
}

#[test]
fn a_package_that_went_through_on_the_second_try_is_done() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    let cmd = "brew upgrade --cask docker-desktop";
    sys.set_outputs_in_order(
        cmd,
        &[
            (
                1,
                b"Error: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1. Here's the output:\nsudo: a password is required\n".to_vec(),
            ),
            (
                0,
                b"==> Purging files for version 4.61.0,219004 of Cask docker-desktop\n".to_vec(),
            ),
        ],
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_after(
        "/usr/bin/sudo -n true",
        "brew info --json=v2 --installed",
        0,
        DOCKER
            .replace(
                "\"installed\":\"4.61.0,219004\"",
                "\"installed\":\"4.97.0,244584\"",
            )
            .replace("\"outdated\":true", "\"outdated\":false"),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.calls().iter().filter(|c| *c == cmd).count(),
        2,
        "{:?}",
        sys.calls()
    );
    assert_eq!(up.done, ["cask/docker-desktop"], "{up:?}");
    assert_eq!(up.code, 0, "{up:?}");
}

const NODE_AND_C_ARES: &str = r#"{"formulae":[
  {"name":"node","full_name":"node","linked_keg":"25.6.1","installed":[{"version":"25.6.1","installed_on_request":true}],"versions":{"stable":"26.10.0"},"revision":0,"outdated":true,"pinned":false},
  {"name":"c-ares","full_name":"c-ares","linked_keg":"1.34.6","installed":[{"version":"1.34.6","installed_on_request":false}],"versions":{"stable":"1.34.8"},"revision":0,"outdated":true,"pinned":false}
],"casks":[]}"#;

fn node_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, NODE_AND_C_ARES);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew upgrade --formula node", 0, "");
    sys.set_output("brew upgrade --formula node c-ares", 0, "");
    sys.set_output("brew upgrade --formula c-ares", 0, "");
    sys
}

#[test]
fn an_upgrade_reads_the_installed_packages_once_before_and_once_after() {
    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true);
    commands::upgrade_report(&ctx, &mut state, &[], &[], options).unwrap();
    assert!(
        sys.called("brew upgrade --formula node c-ares"),
        "{:?}",
        sys.calls()
    );
    let reads = |c: &&String| c.as_str() == "brew info --json=v2 --installed";
    assert_eq!(sys.calls().iter().filter(reads).count(), 2);
}

#[test]
fn a_name_that_matches_packages_does_not_pull_in_dependencies() {
    let sys = node_mac();
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.0#aaaaaaa)":{}}}"#,
    );
    sys.set_output(
        "git ls-remote --tags --refs ssh://git.example.com/me/heimr.git",
        0,
        "aaaaaaa\trefs/tags/v0.2.0\n",
    );
    let (ctx, mut state) = load(&sys);
    let named = ["formula".to_string(), "heimr".to_string()];
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &named,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew upgrade --formula node"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("c-ares")),
        "{:?}",
        sys.calls()
    );

    let sys = node_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["c-ares".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("brew upgrade --formula c-ares"),
        "a dependency named on its own is upgraded: {:?}",
        sys.calls()
    );
}

#[test]
fn rust_ignored_current_scenario() {
    if !child() {
        return;
    }
    let sys = ignoring_rust_mac(true);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: true,
            outdated: false,
            pinned: false,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn rust_ignored_scenario() {
    if !child() {
        return;
    }
    let sys = ignoring_rust_mac(true);
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn rust_ignored_by_the_base_scenario() {
    if !child() {
        return;
    }
    let sys = ignoring_rust_mac(true);
    let own = format!("{ONLY_PACKAGES}[packages]\ncargo = [\"trunk\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), own.as_bytes());
    copy_base(&sys, "[packages]\nignore = [\"rust\"]\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn rust_ignored_short_scenario() {
    if !child() {
        return;
    }
    let sys = ignoring_rust_mac(true);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: true,
            outdated: true,
            pinned: false,
        })
        .replace("1.99.1", "1.95.0"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn the_ignore_list_is_named_only_when_it_is_what_holds_rust_back() {
    let text = printed!("rust_ignored_short_scenario");
    assert!(
        text.contains(
            "cargo uses Homebrew's Rust here, and Homebrew has no Rust 1.96.1 or newer yet"
        ),
        "{text}"
    );
    assert!(!text.contains("ignore list"), "{text}");
    let text = printed!("rust_ignored_scenario");
    assert!(
        text.contains("cargo uses Homebrew's Rust here, but rust is on the ignore list in heimr.toml; with rust taken off the ignore list, heimr can upgrade it to 1.99.1 for trunk"),
        "{text}"
    );
    let text = printed!("rust_ignored_by_the_base_scenario");
    assert!(
        text.contains("but rust is on the ignore list in base.toml; with rust taken off"),
        "{text}"
    );
    let text = printed!("rust_ignored_current_scenario");
    assert!(
        text.contains(
            "cargo uses Homebrew's Rust here, and Homebrew has no Rust 1.96.1 or newer yet"
        ),
        "{text}"
    );
    assert!(!text.contains("ignore list"), "{text}");
}

#[test]
fn a_listed_rust_counts_although_the_ignore_list_names_it() {
    let sys = brew_rust_mac("1.96.1");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nformulae = [\"rust\"]\ncargo = [\"trunk\"]\nignore = [\"rust\"]\n")
            .as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(up.rust, ["heimr upgrade formula/rust cargo/trunk"]);
}

#[test]
fn a_crate_that_failed_for_rust_is_not_built_again_on_the_password_retry() {
    let sys = late_mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\ncargo = [\"trunk\"]\n")
            .as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    let cmd = "brew upgrade --cask docker-desktop";
    sys.set_outputs_in_order(
        cmd,
        &[
            (
                1,
                b"Error: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1. Here's the output:\nsudo: a password is required\n".to_vec(),
            ),
            (
                0,
                b"==> Purging files for version 4.61.0,219004 of Cask docker-desktop\n".to_vec(),
            ),
        ],
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output_after(
        "/usr/bin/sudo -n true",
        "brew info --json=v2 --installed",
        0,
        DOCKER
            .replace(
                "\"installed\":\"4.61.0,219004\"",
                "\"installed\":\"4.97.0,244584\"",
            )
            .replace("\"outdated\":true", "\"outdated\":false"),
    );
    let (ctx, mut state) = load(&sys);
    let named = ["cargo/trunk".to_string(), "cask/docker-desktop".to_string()];
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &named,
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.calls().iter().filter(|c| *c == cmd).count(),
        2,
        "{:?}",
        sys.calls()
    );
    assert_eq!(
        sys.calls().iter().filter(|c| *c == INSTALL).count(),
        1,
        "{:?}",
        sys.calls()
    );
    assert_eq!(up.waiting.len(), 1, "{up:?}");
    assert_eq!(
        up.rust,
        [format!("heimr upgrade rustup/{STABLE} cargo/trunk")]
    );
    assert_eq!(up.done, ["cask/docker-desktop"], "{up:?}");
}

fn brew_two_crates_mac(config_tail: &str, formula: String) -> FakeSystem {
    let sys = two_crates_mac("2.0");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"bar\", \"trunk\"]\n{config_tail}")
            .as_bytes(),
    );
    sys.set_output("/usr/bin/which rustc", 0, "/opt/homebrew/bin/rustc\n");
    sys.add_link(
        Path::new("/opt/homebrew/bin/rustc"),
        Path::new("/opt/homebrew/Cellar/rust/1.90.0/bin/rustc"),
    );
    sys.set_output("brew info --json=v2 --installed", 0, formula);
    sys
}

#[test]
fn rust_ignored_mixed_scenario() {
    if !child() {
        return;
    }
    let sys = brew_two_crates_mac(
        "ignore = [\"rust\"]\n",
        rust_formula(RustFormula {
            on_request: true,
            outdated: true,
            pinned: false,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let named = ["trunk".to_string(), "bar".to_string()];
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &named,
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn rust_pinned_and_ignored_scenario() {
    if !child() {
        return;
    }
    let sys = brew_two_crates_mac(
        "ignore = [\"rust\"]\n",
        rust_formula(RustFormula {
            on_request: true,
            outdated: true,
            pinned: true,
        }),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    );
}

#[test]
fn every_reason_that_keeps_rust_back_is_named_for_the_tools_it_concerns() {
    let text = printed!("rust_ignored_mixed_scenario");
    for line in [
        "cargo uses Homebrew's Rust here, but rust is on the ignore list in heimr.toml; with rust taken off the ignore list, heimr can upgrade it to 1.99.1 for trunk",
        "cargo uses Homebrew's Rust here, and Homebrew has no Rust 2.0 or newer yet",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    let text = printed!("rust_pinned_and_ignored_scenario");
    assert!(
        text.contains("cargo uses Homebrew's Rust here, but brew pin holds it at 1.90.0 and rust is on the ignore list in heimr.toml; after brew unpin rust and with rust taken off the ignore list, heimr can upgrade it to 1.99.1 for trunk"),
        "{text}"
    );
}

#[test]
fn a_rust_from_a_tap_ignored_by_its_full_name_gets_no_hint() {
    let sys = brew_rust_mac("1.96.1");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncargo = [\"trunk\"]\nignore = [\"foo/tap/rust\"]\n")
            .as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        rust_formula(RustFormula {
            on_request: false,
            outdated: true,
            pinned: false,
        })
        .replace("\"full_name\":\"rust\"", "\"full_name\":\"foo/tap/rust\""),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &["trunk".into()],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert!(up.rust.is_empty(), "{up:?}");
}

#[test]
fn a_mas_in_a_folder_writable_by_others_never_runs_as_root() {
    let keg = "/opt/homebrew/Cellar/mas/7.0.0";
    for (folder, mode, group, runs) in [
        ("/opt/homebrew/Cellar", 0o775, 80, true),
        (
            "/opt/homebrew/Cellar/mas/7.0.0/libexec/bin",
            0o775,
            20,
            false,
        ),
        ("/opt/homebrew/Cellar/mas", 0o757, 80, false),
    ] {
        let sys = keynote_mac();
        sys.add_link(
            Path::new("/opt/homebrew/bin/mas"),
            Path::new(&format!("{keg}/bin/mas")),
        );
        sys.add_file_mode(Path::new(&format!("{keg}/bin/mas")), b"", 0o555);
        sys.add_file_mode(Path::new(&format!("{keg}/libexec/bin/mas")), b"", 0o755);
        sys.set_attributes(Path::new(folder), mode, group);
        sys.set_output("/usr/bin/sudo -n true", 0, "");
        let update = format!("/usr/bin/sudo -n {keg}/bin/mas update 361285480");
        sys.set_output(&update, 0, "==> Installed Keynote (14.2)\n");
        sys.set_output_after(&update, "mas outdated --json", 0, "");
        let (ctx, mut state) = load(&sys);
        let done = commands::upgrade_report(
            &ctx,
            &mut state,
            &[],
            &[],
            UpgradeOptions::default().yes(true),
        )
        .unwrap();
        assert_eq!(sys.called(&update), runs, "{folder}: {:?}", sys.calls());
        assert_eq!(
            done.password, 0,
            "a password would not help: {folder}: {done:?}"
        );
    }
}

#[test]
fn the_password_prompt_names_the_app_store_apps() {
    crate::support::apart!("the_password_prompt_names_the_app_store_apps");
    let sys = keynote_mac();
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys.set_output("/usr/bin/sudo -v", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_output(update, 0, "==> Installed Keynote (14.2)\n");
    sys.set_output_after(update, "mas outdated --json", 0, "");
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let env = sys.environment_of("/usr/bin/sudo -v").expect("asked once");
    assert!(
        env.contains(&(
            "SUDO_PROMPT".to_string(),
            "heimr: updating Keynote from the App Store needs administrator rights. Password for %p: "
                .to_string()
        )),
        "{env:?}"
    );
    assert!(sys.called(update), "{:?}", sys.calls());
}

#[test]
fn a_mac_that_does_not_manage_packages_keeps_its_dependencies() {
    let sys = node_mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\n")
            .replace("apps = false\n", "apps = false\npackages = false\n")
            .as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(up.code, 0, "{up:?}");
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("brew upgrade")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("brew update --quiet"), "{:?}", sys.calls());
}

const NIGHTLY: &str = "nightly-aarch64-apple-darwin";

fn unmanaged_mac() -> FakeSystem {
    let sys = node_mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        ONLY_PACKAGES
            .replace("apps = false\n", "apps = false\npackages = false\n")
            .as_bytes(),
    );
    sys.set_output("rustup --version", 0, "rustup 1.29.0 (2026-09-01)\n");
    sys.set_output("rustup toolchain list", 0, format!("{NIGHTLY}\n"));
    sys.set_output(
        "rustup check",
        100,
        format!("{NIGHTLY} - update available: 1.90.0-nightly (aaaaaaaaa 2026-01-01) -> 1.91.0-nightly (bbbbbbbbb 2026-02-01)\n"),
    );
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"cowsay":{"version":"1.0.0"}}}"#,
    );
    sys
}

#[test]
fn mistyped_except_without_packages_scenario() {
    if !child() {
        return;
    }
    let update = format!("rustup update --no-self-update {NIGHTLY}");
    let run = |except: &str| {
        let sys = unmanaged_mac();
        let (ctx, mut state) = load(&sys);
        let options = UpgradeOptions::default().yes(true);
        let done = commands::upgrade_report(&ctx, &mut state, &[], &[except.to_string()], options);
        (done.unwrap().code, sys.called(&update))
    };
    for name in ["nighly", "hiemr", "npm/cowsy", "cask/node", "cargo/cowsay"] {
        assert_eq!(run(name), (2, false), "{name}");
    }
    for name in ["node", "formula/node", "cowsay", "npm/cowsay"] {
        assert!(run(name).1, "{name}");
    }
    assert_eq!(run("nightly"), (0, false));
}

#[test]
fn a_mistyped_except_stops_the_upgrade_where_packages_are_off() {
    let out = printed!("mistyped_except_without_packages_scenario");
    let count = |line: &str| out.matches(line).count();
    assert_eq!(count("names no package on this Mac"), 5, "{out}");
    let covers = "packages are off under [manage] on this Mac, so this run covers only heimr and the Rust toolchains";
    assert_eq!(count(covers), 5, "{out}");
    assert_eq!(count("heimr status"), 0, "{out}");
    let note = "packages are off under [manage] on this Mac, so --except changes nothing";
    assert_eq!(count(note), 4, "{out}");
}

fn docker_mac(first: (i32, &str), after: Option<String>) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\"]\n").as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, DOCKER);
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    let cmd = "brew upgrade --cask docker-desktop";
    sys.set_output(cmd, first.0, first.1);
    if let Some(after) = after {
        sys.set_output_after(cmd, "brew info --json=v2 --installed", 0, after);
    }
    sys
}

fn upgrade_and_print(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    println!("done {:?} exit {}", up.done, up.code);
}

#[test]
fn failed_but_current_scenario() {
    if !child() {
        return;
    }
    let current = DOCKER
        .replace(
            "\"installed\":\"4.61.0,219004\"",
            "\"installed\":\"4.97.0,244584\"",
        )
        .replace("\"outdated\":true", "\"outdated\":false");
    upgrade_and_print(&docker_mac(
        (1, "Error: docker-desktop: the post-install step failed\n"),
        Some(current),
    ));
}

#[test]
fn failed_and_gone_scenario() {
    if !child() {
        return;
    }
    upgrade_and_print(&docker_mac(
        (
            1,
            "==> Purging files for version 4.61.0,219004 of Cask docker-desktop\nError: docker-desktop: the installer failed\n",
        ),
        Some(r#"{"formulae":[],"casks":[]}"#.to_string()),
    ));
}

#[test]
fn unlisted_and_gone_scenario() {
    if !child() {
        return;
    }
    let sys = docker_mac(
        (1, "Error: docker-desktop: the installer failed\n"),
        Some(r#"{"formulae":[],"casks":[]}"#.to_string()),
    );
    sys.add_file(Path::new("/repo/heimr.toml"), ONLY_PACKAGES.as_bytes());
    upgrade_and_print(&sys);
}

const NOVA_INFO: &str = r#"{"formulae":[],"casks":[{"token":"nova@12","full_token":"me/mac/nova@12","installed":"12.3","version":"12.4","outdated":true,"pinned":false,"auto_updates":true}]}"#;

fn nova_mac(after: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let nova = "taps = [\"me/mac\"]\ncasks = [\"me/mac/nova@12\"]\n";
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\n\n[packages]\n{nova}").as_bytes(),
    );
    sys.add_file(
        Path::new("/repo/Casks/nova@12.rb"),
        b"cask \"nova@12\" do\n  version \"12.4\"\n  app \"Nova.app\"\nend\n",
    );
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        serde_json::json!({
            "payload": r#"{"metadata":{"generated_at":1},"formulae":{},"casks":{"nova":{"version":"14.1"}}}"#,
            "signatures": []
        })
        .to_string()
        .as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, NOVA_INFO);
    sys.set_output("brew --version", 0, "Homebrew 7.0.21\n");
    sys.set_output("brew tap", 0, "me/mac\n");
    sys.set_output("brew update --quiet", 0, "");
    let cmd = "brew upgrade --cask me/mac/nova@12";
    sys.set_output(cmd, 0, "");
    sys.set_output_after(cmd, "brew info --json=v2 --installed", 0, after);
    sys
}

#[test]
fn a_cask_that_reached_its_pin_is_upgraded() {
    let run = |after: &str| {
        let sys = nova_mac(after);
        let (ctx, mut state) = load(&sys);
        let options = UpgradeOptions::default().yes(true);
        let up = commands::upgrade_report(&ctx, &mut state, &[], &[], options).unwrap();
        assert!(sys.called("brew upgrade --cask me/mac/nova@12"));
        let rows = commands::outdated(&ctx, &mut state, None, None, true);
        assert_eq!(rows.unwrap(), 0);
        (up.code, up.done)
    };
    let current = NOVA_INFO
        .replace("\"installed\":\"12.3\"", "\"installed\":\"12.4\"")
        .replace("\"outdated\":true", "\"outdated\":false");
    assert_eq!(run(&current), (0, vec!["cask/me/mac/nova@12".to_string()]));
    assert_eq!(run(NOVA_INFO), (1, vec![]));
}

#[test]
fn declined_password_scenario() {
    if !child() {
        return;
    }
    let sys = docker_mac(
        (
            1,
            "Error: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1. Here's the output:\nsudo: a password is required\n",
        ),
        None,
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "sudo: a password is required\n");
    upgrade_and_print(&sys);
}

#[test]
fn a_reported_failure_always_gets_a_line_of_its_own() {
    let out = printed!("failed_but_current_scenario");
    assert!(
        out.contains("docker-desktop: the upgrade reported an error, and the check afterwards shows it current"),
        "{out}"
    );
    assert!(out.contains("done [] exit 1"), "{out}");

    let out = printed!("failed_and_gone_scenario");
    assert!(
        out.contains("no longer installed: docker-desktop; the upgrade reported an error"),
        "{out}"
    );
    assert!(out.contains("still behind or not checked"), "{out}");
    assert!(out.contains("done [] exit 1"), "{out}");
    assert!(
        out.contains("\"heimr apply packages cask/docker-desktop\" installs it again"),
        "{out}"
    );
    assert!(!out.contains("tries it again"), "{out}");

    let out = printed!("unlisted_and_gone_scenario");
    assert!(out.contains("no longer installed: docker-desktop"), "{out}");
    assert!(
        out.contains("\"brew install --cask docker-desktop\" installs it again"),
        "{out}"
    );
    assert!(!out.contains("tries it again"), "{out}");
}

#[test]
fn an_app_lost_in_an_upgrade_does_not_count_as_removed_by_hand() {
    let gone = r#"{"formulae":[],"casks":[]}"#;
    let info = "brew info --json=v2 --installed";
    let cmd = "brew upgrade --cask docker-desktop";
    for cut_off in [false, true] {
        let sys = docker_mac((1, "Error: docker-desktop: failed\n"), None);
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        assert!(state.get("packages/cask/docker-desktop").is_some());
        let answer = if cut_off { (1, "") } else { (0, gone) };
        sys.set_output_after(cmd, info, answer.0, answer.1);
        let options = UpgradeOptions::default().yes(true);
        let _ = commands::upgrade(&ctx, &mut state, None, options);
        let written = sys.file_text(Path::new("/state.json")).unwrap();
        assert!(!written.contains("docker-desktop"), "{written}");
        sys.set_output(info, 0, gone);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert!(rows.iter().all(|r| r.status == Status::New));
    }
    let sys = docker_mac((1, "Error: docker-desktop: failed\n"), None);
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true);
    let _ = commands::upgrade(&ctx, &mut state, None, options);
    assert!(state.get("packages/cask/docker-desktop").is_some());
}

#[test]
fn a_declined_password_leaves_the_package_out_instead_of_behind() {
    let out = printed!("declined_password_scenario");
    assert!(
        out.contains("left out without administrator rights: docker-desktop"),
        "{out}"
    );
    assert!(!out.contains("still behind: docker-desktop"), "{out}");
    assert!(!out.contains("although every package is current"), "{out}");
    assert!(out.contains("done [] exit 2"), "{out}");
}

#[test]
fn silent_app_store_scenario() {
    if !child() {
        return;
    }
    let sys = keynote_mac();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_output(update, 0, "");
    sys.set_output_after(update, "mas outdated --json", 1, "");
    upgrade_and_print(&sys);
}

#[test]
fn an_app_the_app_store_said_nothing_about_and_could_not_check_is_not_upgraded() {
    let out = printed!("silent_app_store_scenario");
    assert!(
        out.contains("not checked: Keynote; the run reported nothing about it and the check afterwards received no answer"),
        "{out}"
    );
    assert!(out.contains("done [] exit 1"), "{out}");
}

#[test]
fn a_first_app_store_error_survives_a_good_retry_and_designer_is_no_sign_in() {
    let sys = keynote_mac();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_outputs_in_order(
        update,
        &[
            (1, b"Error: the Designer service did not respond\n".to_vec()),
            (0, b"==> Installed Keynote (14.2)\n".to_vec()),
        ],
    );
    sys.set_output_after(update, "mas outdated --json", 0, "");
    let (ctx, mut state) = load(&sys);
    let up = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.calls().iter().filter(|c| *c == update).count(),
        2,
        "{:?}",
        sys.calls()
    );
    assert_eq!(up.code, 1, "{up:?}");
}

#[test]
fn declined_password_next_to_another_failure_scenario() {
    if !child() {
        return;
    }
    let node = r#"{"name":"node","full_name":"node","linked_keg":"25.6.1","installed":[{"version":"25.6.1","installed_on_request":true}],"versions":{"stable":"26.10.0"},"revision":0,"outdated":true,"pinned":false}"#;
    let sys = docker_mac(
        (
            1,
            "Error: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1. Here's the output:\nsudo: a password is required\n",
        ),
        None,
    );
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\nformulae = [\"node\"]\ncasks = [\"docker-desktop\"]\n")
            .as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        DOCKER.replace("\"formulae\":[]", &format!("\"formulae\":[{node}]")),
    );
    sys.set_output(
        "brew upgrade --formula node",
        1,
        "Error: node: SHA256 mismatch\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "sudo: a password is required\n");
    upgrade_and_print(&sys);
}

#[test]
fn a_declined_password_leaves_only_the_packages_that_asked_for_it_out() {
    let out = printed!("declined_password_next_to_another_failure_scenario");
    assert!(out.contains("still behind: node"), "{out}");
    assert!(
        out.contains("left out without administrator rights: docker-desktop"),
        "{out}"
    );
    assert!(
        !out.contains("left out without administrator rights: node"),
        "{out}"
    );
}

#[test]
fn declined_password_next_to_a_checksum_in_one_run_scenario() {
    if !child() {
        return;
    }
    let zed = r#"{"token":"zed","full_token":"zed","installed":"0.190.0","version":"0.200.0","outdated":true,"pinned":false,"auto_updates":null,"bundle_short_version":null}"#;
    let output = "Error: zed: SHA256 mismatch\nError: docker-desktop: Failure while executing; `/usr/bin/sudo -A -E -- /bin/rm` exited with 1. Here's the output:\nsudo: a password is required\n";
    let sys = docker_mac((1, output), None);
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"docker-desktop\", \"zed\"]\n").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        DOCKER.replace("}]}", &format!("}},{zed}]}}")),
    );
    for cmd in [
        "brew upgrade --cask docker-desktop zed",
        "brew upgrade --cask zed docker-desktop",
    ] {
        sys.set_output(cmd, 1, output);
    }
    sys.set_output("/usr/bin/sudo -n true", 1, "sudo: a password is required\n");
    upgrade_and_print(&sys);
}

#[test]
fn a_checksum_failure_in_a_run_that_asked_for_a_password_is_still_behind() {
    let out = printed!("declined_password_next_to_a_checksum_in_one_run_scenario");
    assert!(out.contains("still behind: zed"), "{out}");
    assert!(
        out.contains("left out without administrator rights: docker-desktop"),
        "{out}"
    );
    assert!(
        !out.contains("administrator rights: docker-desktop, zed")
            && !out.contains("administrator rights: zed"),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn an_upgrade_that_could_not_check_everything_is_not_a_success() {
    let sys = keynote_mac();
    sys.set_output("mas outdated --json", 1, "");
    let (ctx, mut state) = load(&sys);
    let done = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(done.code, 1, "{done:?}");
}

#[test]
fn a_request_from_another_mac_never_lets_homebrew_reach_root_through_sudo() {
    let sys = docker_mac((0, ""), None);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (mut ctx, mut state) = load(&sys);
    ctx.no_root = true;
    let _ = commands::upgrade_report(
        &ctx,
        &mut state,
        &[],
        &[],
        UpgradeOptions::default().yes(true),
    );
    assert!(
        !sys.called("brew upgrade --cask docker-desktop"),
        "{:?}",
        sys.calls()
    );
}

fn tool_info(installed: &str, outdated: bool) -> String {
    format!(
        r#"{{"formulae":[],"casks":[{{"token":"tool","full_token":"tool","installed":"{installed}","version":"4.0,101","outdated":{outdated},"pinned":false,"auto_updates":null,"bundle_short_version":null}}]}}"#
    )
}

fn tool_mac(installed: &str, outdated: bool, update: i32) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"tool\"]\n").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        tool_info(installed, outdated),
    );
    sys.set_output("brew update --quiet", update, "");
    let upgrade = "brew upgrade --cask tool";
    sys.set_output(upgrade, 0, "");
    sys.set_output_after(
        upgrade,
        "brew info --json=v2 --installed",
        0,
        tool_info("4.0,101", false),
    );
    sys
}

#[test]
fn only_the_build_changed_scenario() {
    if !child() {
        return;
    }
    let sys = tool_mac("4.0,100", true, 0);
    let (ctx, mut state) = load(&sys);
    commands::outdated(&ctx, &mut state, None, None, false).unwrap();
}

#[test]
fn versions_that_differ_only_behind_the_comma_are_shown_in_full() {
    let out = printed!("only_the_build_changed_scenario");
    let row = out
        .lines()
        .find(|l| l.contains("Homebrew app tool"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(row.contains("4.0,100") && row.contains("4.0,101"), "{out}");
    let versions = |installed: &str, available: &str| heimr::model::Versions {
        installed: installed.into(),
        available: available.into(),
        outdated: true,
        ..Default::default()
    };
    assert_eq!(
        versions("4.0,100", "4.0,101").newer().as_deref(),
        Some("4.0,100 installed, 4.0,101 available")
    );
    assert_eq!(
        versions("4.0,100", "4.1,101").newer().as_deref(),
        Some("4.0 installed, 4.1 available")
    );
}

#[test]
fn partial_names_scenario() {
    if !child() {
        return;
    }
    for name in [
        "trun",
        "TRUN",
        "Trunk",
        "cargo/trun",
        "stable-aarch64",
        "RUST",
        "nothing",
    ] {
        let sys = rust_mac("1.90.0", "1.80");
        let (ctx, mut state) = load(&sys);
        println!("name {name}");
        let code = commands::outdated(&ctx, &mut state, None, Some(name), false).unwrap();
        println!("exit {code}");
    }
}

#[test]
fn part_of_a_name_finds_the_update_in_any_spelling() {
    let out = printed!("partial_names_scenario");
    let of = |name: &str| {
        let (_, rest) = out.split_once(&format!("name {name}\n")).unwrap();
        rest.split("exit ").next().unwrap().to_string()
    };
    for name in ["trun", "TRUN", "Trunk", "cargo/trun"] {
        let said = of(name);
        assert!(said.contains("0.22.1"), "{name}: {out}");
        assert!(!said.contains("1.99.1"), "{name}: {out}");
    }
    for name in ["stable-aarch64", "RUST"] {
        assert!(of(name).contains("1.99.1"), "{name}: {out}");
        assert!(!of(name).contains("0.22.1"), "{name}: {out}");
        assert!(
            out.contains(&format!(
                "No entry is named {name:?}; showing the entries that contain it"
            )),
            "{name}: {out}"
        );
    }
    assert!(
        of("nothing").contains("Nothing matches \"nothing\" on TestMac."),
        "{out}"
    );
}

#[test]
fn a_name_is_looked_up_at_each_source_once() {
    let url = "https://git.example.com/me/heimr.git";
    let commit = "aaaaaaa1111111111111111111111111111111111";
    let tags = format!("git ls-remote --tags --refs {url}");
    for (name, asks) in [("cargo/heimr", 1), ("HEIMR", 1), ("stable-aarch64", 0)] {
        let sys = rust_mac("1.90.0", "1.80");
        let installed = format!("heimr 0.2.0 (git+{url}?tag=v0.2.0#{commit})");
        sys.add_file(
            Path::new("/Users/test/.cargo/.crates2.json"),
            serde_json::json!({ "installs": { installed: {} } })
                .to_string()
                .as_bytes(),
        );
        sys.set_output(&tags, 0, format!("{commit}\trefs/tags/v0.2.0\n"));
        let (ctx, mut state) = load(&sys);
        commands::outdated(&ctx, &mut state, None, Some(name), false).unwrap();
        let ran = |call: &str| sys.calls().iter().filter(|c| *c == call).count();
        assert_eq!(ran(&tags), asks, "{name}: {:?}", sys.calls());
        for call in ["rustup --version", "rustup toolchain list"] {
            assert_eq!(ran(call), 1, "{name}: {:?}", sys.calls());
        }
        assert_eq!(ran("rustup check"), 1 - asks, "{name}: {:?}", sys.calls());
    }
}

#[test]
fn stale_homebrew_nothing_behind_scenario() {
    if !child() {
        return;
    }
    upgrade_and_print(&tool_mac("4.0,101", false, 1));
}

#[test]
fn stale_homebrew_one_behind_scenario() {
    if !child() {
        return;
    }
    upgrade_and_print(&tool_mac("4.0,100", true, 1));
}

#[test]
fn an_upgrade_after_a_failed_brew_update_is_not_a_success() {
    let out = printed!("stale_homebrew_nothing_behind_scenario");
    assert!(
        out.contains("Nothing to upgrade on TestMac among what could be checked; brew update failed, so Homebrew may have newer versions."),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
    let out = printed!("stale_homebrew_one_behind_scenario");
    assert!(
        out.contains(
            "Upgraded 1 package; brew update failed, so Homebrew may have newer versions."
        ),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn failed_brew_update_scenario() {
    if !child() {
        return;
    }
    let sys = tool_mac("4.0,101", false, 0);
    sys.set_output_full(
        "brew update --quiet",
        1,
        "Updated 1 tap\n",
        "Warning: something unrelated first\nError: fetching https://me:s3cret@git.example.com/me/tap failed: the real reason\nNote: https://git.example.com/me/tap?token=k3-s3cret-one\n",
    );
    upgrade_and_print(&sys);
    let dir = Path::new("/Users/test/Library/Logs/heimr");
    let logs = heimr::system::System::list_dir(&sys, dir).unwrap();
    println!("logs {}", logs.len());
    println!("{}", sys.file_text(&logs[0]).unwrap());
}

#[test]
fn a_failed_brew_update_names_the_error_and_the_log() {
    let out = printed!("failed_brew_update_scenario");
    assert!(
        out.contains("brew update failed, so the versions are as of the last update: fetching https://***@git.example.com/me/tap failed: the real reason"),
        "{out}"
    );
    assert!(
        out.contains("the full output is in ~/Library/Logs/heimr/upgrade-"),
        "{out}"
    );
    let (said, log) = out.split_once("logs 1\n").unwrap();
    assert!(!said.contains("something unrelated"), "{out}");
    for line in [
        "$ brew update --quiet",
        "Updated 1 tap",
        "Warning: something unrelated first",
        "Error: fetching",
    ] {
        assert!(log.contains(line), "{line}: {out}");
    }
    assert!(!out.contains("s3cret"), "{out}");
}

#[test]
fn a_failed_brew_update_does_not_count_for_a_crate_named_alone() {
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output("brew update --quiet", 1, "");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("99.0.0"),
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::upgrade(
        &ctx,
        &mut state,
        Some("trunk"),
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
}

#[test]
fn retry_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(INSTALL, 101, "error: linker failed\n");
    sys.set_file_after(
        INSTALL,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.21.14"),
    );
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true).no_quit(true);
    let _ = commands::upgrade_report(&ctx, &mut state, &["trunk".into()], &[], options);
}

#[test]
fn the_retry_hint_keeps_no_quit() {
    let text = printed!("retry_scenario");
    assert!(
        text.contains("\"heimr upgrade cargo/trunk --no-quit\" tries it again"),
        "{text}"
    );
}

#[test]
fn dependency_retry_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"libx","full_name":"libx","installed":[{"version":"1.0","installed_on_request":false,"installed_as_dependency":true}],"versions":{"stable":"2.0"},"revision":0,"outdated":true,"pinned":false}],"casks":[]}"#,
    );
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true).no_quit(true);
    let _ = commands::upgrade_report(&ctx, &mut state, &[], &["trunk".into()], options);
}

#[test]
fn the_retry_hint_for_dependencies_keeps_except() {
    let text = printed!("dependency_retry_scenario");
    assert!(
        text.contains("\"heimr upgrade --except trunk --no-quit\" tries again"),
        "{text}"
    );
}

#[test]
fn package_retry_with_except_scenario() {
    if !child() {
        return;
    }
    let sys = rust_mac("1.90.0", "1.80");
    sys.set_output(INSTALL, 101, "error: linker failed\n");
    sys.set_file_after(
        INSTALL,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file("0.21.14"),
    );
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default().yes(true);
    let _ = commands::upgrade_report(&ctx, &mut state, &[], &["heimr".into()], options);
}

#[test]
fn the_retry_hint_for_a_package_keeps_except() {
    let text = printed!("package_retry_with_except_scenario");
    assert!(
        text.contains("\"heimr upgrade cargo/trunk --except heimr\" tries it again"),
        "{text}"
    );
}

#[test]
fn doctor_checks_heimr_itself_without_homebrew() {
    let sys = rust_mac("1.90.0", "1.80");
    let text = |sys: &FakeSystem| -> Vec<String> {
        let (ctx, _) = load(sys);
        heimr::doctor::interfaces(&ctx)
            .into_iter()
            .map(|f| f.text)
            .collect()
    };
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.0#aaaaaaa)":{}}}"#,
    );
    sys.without_tool("brew");
    let found = text(&sys);
    assert!(
        found.iter().any(|t| t == "Homebrew does not answer"),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|t| t.contains("heimr follows the releases")),
        "{found:?}"
    );
}
