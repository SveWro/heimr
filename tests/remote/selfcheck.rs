use crate::support::{load, setup_as, ONLY_PACKAGES};
use heimr::areas::packages::{latest_stable_needs, parse_cargo_key, CargoSource};
use heimr::commands;
use heimr::commands::UpgradeOptions;
use heimr::doctor::{interfaces, Level};
use heimr::fake::FakeSystem;
use heimr::runner::{cargo_events, Event, Item};
use std::path::Path;

const OLD: &str = "aaaaaaa1111111111111111111111111111111111";

const NEW: &str = "bbbbbbb2222222222222222222222222222222222";

#[test]
fn cargo_records_where_each_tool_came_from() {
    let registry =
        parse_cargo_key("trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)")
            .unwrap();
    assert_eq!(registry.name, "trunk");
    assert_eq!(registry.version, "0.21.14");
    assert_eq!(registry.source, CargoSource::Registry);
    let git = parse_cargo_key(&format!(
        "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?branch=main#{OLD})"
    ))
    .unwrap();
    assert_eq!(
        git.source,
        CargoSource::Git {
            url: "ssh://git.example.com/me/heimr.git".into(),
            reference: Some(("branch".into(), "main".into())),
            rev: OLD.into(),
        }
    );
    let path = parse_cargo_key("heimr 0.1.0 (path+file:///Users/me/heimr)").unwrap();
    assert_eq!(path.source, CargoSource::Path("/Users/me/heimr".into()));
}

#[test]
fn the_newest_stable_version_leaves_out_betas_and_yanked_ones() {
    let index = [
        r#"{"name":"trunk","vers":"0.21.14","yanked":false}"#,
        r#"{"name":"trunk","vers":"0.21.15","yanked":true}"#,
        r#"{"name":"trunk","vers":"0.21.9","yanked":false}"#,
        r#"{"name":"trunk","vers":"0.22.0-beta.5","yanked":false}"#,
    ]
    .join("\n");
    assert_eq!(
        latest_stable_needs(&index).map(|(v, _)| v).as_deref(),
        Some("0.21.14")
    );
}

#[test]
fn cargo_lines_become_steps_and_results() {
    let items = vec![Item::new("heimr", "heimr", "")];
    let ev = |l: &str| cargo_events(l, &items);
    assert_eq!(
        ev("  Installing heimr v0.2.0 (ssh://git.example.com/me/heimr.git#bbbbbbb)"),
        [Event::Working(0, "building")]
    );
    assert_eq!(
        ev("   Compiling serde v1.0.219"),
        [Event::Detail("compiling serde".into())]
    );
    assert_eq!(
        ev("   Replaced package `heimr v0.1.0 (ssh://x#a)` with `heimr v0.2.0 (ssh://x#b)` (executable `heimr`)"),
        [Event::Done(0)]
    );
    assert_eq!(
        ev("error: failed to compile `heimr v0.2.0`"),
        [
            Event::Failed(0),
            Event::Error("failed to compile `heimr v0.2.0`".into())
        ]
    );
}

fn crates(sys: &FakeSystem, keys: &[String]) {
    let installs: serde_json::Map<String, serde_json::Value> = keys
        .iter()
        .map(|k| (k.clone(), serde_json::json!({})))
        .collect();
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        serde_json::json!({ "installs": installs })
            .to_string()
            .as_bytes(),
    );
}

fn cargo_mac(extra: &str) -> FakeSystem {
    let sys = setup_as("TestMac", &format!("{ONLY_PACKAGES}[packages]\n{extra}"));
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys
}

const TRUNK_INDEX: &str = "https://index.crates.io/tr/un/trunk";

#[test]
fn upgrade_updates_a_crate_from_crates_io_and_checks_it_again() {
    let sys = cargo_mac("cargo = [\"trunk\"]\n");
    crates(
        &sys,
        &["trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)".into()],
    );
    let curl = format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {TRUNK_INDEX}");
    sys.set_output_full(
        &curl,
        0,
        "{\"vers\":\"0.21.14\",\"yanked\":false}\n{\"vers\":\"0.21.20\",\"yanked\":false}\n",
        "200",
    );
    let install = "cargo install --locked trunk@0.21.20";
    sys.set_output(
        install,
        0,
        "   Replaced package `trunk v0.21.14` with `trunk v0.21.20` (executable `trunk`)\n",
    );
    sys.set_file_after(
        install,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file(&[
            "trunk 0.21.20 (registry+https://github.com/rust-lang/crates.io-index)".into(),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(install), "{:?}", sys.calls());
}

const HEIMR_ON_CRATES_IO: &str =
    "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/he/im/heimr";

fn heimr_from_crates_io(index: &str, status: &str) -> FakeSystem {
    let sys = cargo_mac("");
    crates(
        &sys,
        &["heimr 0.3.2 (registry+https://github.com/rust-lang/crates.io-index)".into()],
    );
    sys.set_output_full(HEIMR_ON_CRATES_IO, 0, index, status);
    sys.set_output_prefix(
        "cargo install",
        0,
        "   Replaced package `heimr v0.3.2` with `heimr v0.4.0` (executable `heimr`)\n",
    );
    sys
}

#[test]
fn a_heimr_from_crates_io_takes_exactly_the_release_that_was_shown() {
    let sys = heimr_from_crates_io(
        "{\"vers\":\"0.3.2\",\"yanked\":false}\n{\"vers\":\"0.4.0\",\"yanked\":false}\n{\"vers\":\"0.4.1\",\"yanked\":true}\n",
        "200",
    );
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(
        sys.called("cargo install --locked heimr@0.4.0"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("--git")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_heimr_from_crates_io_stays_without_a_newer_release_or_an_answer() {
    let newest = "{\"vers\":\"0.3.2\",\"yanked\":false}\n";
    for (index, status) in [(newest, "200"), ("", "404"), ("", "503")] {
        let sys = heimr_from_crates_io(index, status);
        let (ctx, mut state) = load(&sys);
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
        assert!(sys.called(HEIMR_ON_CRATES_IO), "{:?}", sys.calls());
        assert!(!sys.called("cargo install"), "{status}: {:?}", sys.calls());
        let named = ["heimr".to_string()];
        let options = UpgradeOptions::default().yes(true);
        let code = commands::upgrade_named(&ctx, &mut state, &named, &[], options).unwrap();
        assert_eq!(code, i32::from(status == "503"), "{status}");
    }
}

fn crates_file(keys: &[String]) -> Vec<u8> {
    let installs: serde_json::Map<String, serde_json::Value> = keys
        .iter()
        .map(|k| (k.clone(), serde_json::json!({})))
        .collect();
    serde_json::json!({ "installs": installs })
        .to_string()
        .into_bytes()
}

const TAGS: &str = "git ls-remote --tags --refs ssh://git.example.com/me/heimr.git";

const URL: &str = "ssh://git.example.com/me/heimr.git";

const CHECKED: &str = "/tmp/heimr-release.abcdefgh";

const RELEASE_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota release@test";

fn signed_release(sys: &FakeSystem, local: &str, spec: &str, verb: &str) {
    let (ctx, _) = load(sys);
    heimr::release::trust(&ctx, &[RELEASE_KEY.to_string()]).unwrap();
    sys.set_output(
        "/usr/bin/mktemp -d /tmp/heimr-release.XXXXXXXX",
        0,
        format!("{CHECKED}\n"),
    );
    sys.set_output(&format!("git init --quiet --bare {CHECKED}"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} fetch --quiet --no-tags -- {URL} {spec}"),
        0,
        "",
    );
    sys.set_output(
        &format!("git --git-dir={CHECKED} -c gpg.ssh.allowedSignersFile=/release-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false {verb} {local}"),
        0,
        "",
    );
    sys.set_output(
        &format!("git ls-remote --get-url -- {URL}"),
        0,
        format!("file://{CHECKED}\n"),
    );
    if let Some(tag) = local.strip_prefix("refs/tags/") {
        sys.set_output(
            &format!("git --git-dir={CHECKED} cat-file tag {local}"),
            0,
            format!("object {NEW}\ntype commit\ntag {tag}\ntagger R <r@test> 0 +0000\n\n{tag}\n"),
        );
        sys.set_output(
            &format!("git --git-dir={CHECKED} merge-base --is-ancestor {OLD} {local}^{{commit}}"),
            0,
            "",
        );
    } else {
        sys.set_output(
            &format!("git --git-dir={CHECKED} merge-base --is-ancestor {OLD} {local}"),
            0,
            "",
        );
        sys.set_output(
            &format!("git --git-dir={CHECKED} symbolic-ref HEAD {local}"),
            0,
            "",
        );
    }
    sys.set_output(&format!("/bin/rm -rf {CHECKED}"), 0, "");
}

fn built_from_the_checked_copy(sys: &FakeSystem, install: &str) {
    let env = sys.environment_of(install).expect("cargo ran");
    let has = |k: &str, v: &str| env.iter().any(|(a, b)| a == k && b == v);
    assert!(has("GIT_CONFIG_COUNT", "1"), "{env:?}");
    assert!(has("GIT_CONFIG_GLOBAL", "/dev/null"), "{env:?}");
    assert!(has("GIT_CONFIG_NOSYSTEM", "1"), "{env:?}");
    assert!(has("GIT_CONFIG_PARAMETERS", ""), "{env:?}");
    assert!(
        has(
            "GIT_CONFIG_KEY_0",
            &format!("url.file://{CHECKED}.insteadOf")
        ),
        "{env:?}"
    );
    assert!(has("GIT_CONFIG_VALUE_0", URL), "{env:?}");
    let calls = sys.calls();
    let built = calls.iter().position(|c| c == install).unwrap();
    let removed = calls
        .iter()
        .position(|c| *c == format!("/bin/rm -rf {CHECKED}"))
        .expect("the checked copy is removed");
    assert!(built < removed, "{calls:?}");
}

#[test]
fn heimr_installed_from_git_follows_its_releases() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"
        )],
    );
    sys.set_output(
        TAGS,
        0,
        format!(
            "{OLD}\trefs/tags/v0.2.0\n{NEW}\trefs/tags/v0.2.1\n{NEW}\trefs/tags/v0.3.0-beta.1\n"
        ),
    );
    let install =
        "cargo install --git ssh://git.example.com/me/heimr.git --tag v0.2.1 --locked heimr";
    sys.set_output(
        install,
        0,
        "   Replaced package `heimr v0.2.0` with `heimr v0.2.1` (executable `heimr`)\n",
    );
    sys.set_file_after(
        install,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file(&[format!(
            "heimr 0.2.1 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.1#{NEW})"
        )]),
    );
    signed_release(
        &sys,
        "refs/tags/v0.2.1",
        "+refs/tags/v0.2.1:refs/tags/v0.2.1",
        "verify-tag",
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(install), "{:?}", sys.calls());
    built_from_the_checked_copy(&sys, install);
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.1 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.1#{NEW})"
        )],
    );
    sys.set_output(TAGS, 0, format!("{NEW}\trefs/tags/v0.2.1\n"));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(
        !sys.called("cargo install"),
        "already on the newest release"
    );
}

#[test]
fn a_missing_cargo_leaves_heimr_behind_and_the_app_store_still_runs() {
    let sys = cargo_mac("appstore = [{ name = \"Keynote\", id = 361285480 }]\n");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"
        )],
    );
    sys.set_output(TAGS, 0, format!("{NEW}\trefs/tags/v0.2.1\n"));
    signed_release(
        &sys,
        "refs/tags/v0.2.1",
        "+refs/tags/v0.2.1:refs/tags/v0.2.1",
        "verify-tag",
    );
    sys.without_tool("cargo");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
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
    assert_eq!(done.done, ["mas/361285480"], "{done:?}");
    assert_eq!(done.code, 1, "{done:?}");
    assert!(sys.called(&format!("/bin/rm -rf {CHECKED}")));
}

#[test]
fn a_heimr_installed_from_a_branch_follows_that_branch() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?branch=main#{OLD})"
        )],
    );
    let head = "git ls-remote ssh://git.example.com/me/heimr.git refs/heads/main";
    sys.set_output(head, 0, format!("{NEW}\trefs/heads/main\n"));
    let install =
        "cargo install --git ssh://git.example.com/me/heimr.git --branch main --locked heimr";
    sys.set_output(install, 0, "");
    sys.set_output_after(install, head, 0, format!("{OLD}\trefs/heads/main\n"));
    signed_release(
        &sys,
        "refs/heads/main",
        "+refs/heads/main:refs/heads/main",
        "verify-commit",
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(install), "{:?}", sys.calls());
    built_from_the_checked_copy(&sys, install);
    assert!(
        !sys.called(TAGS),
        "a branch install does not look at releases"
    );
}

#[test]
fn the_newest_release_is_the_highest_stable_version() {
    let sys = cargo_mac("");
    sys.set_output(
        TAGS,
        0,
        format!(
            "{OLD}\trefs/tags/v0.9.0\n{OLD}\trefs/tags/v0.10.0\n{OLD}\trefs/tags/v1.0.0-rc.1\n{OLD}\trefs/tags/nightly\n{OLD}\trefs/tags/nightly2026\n{OLD}\trefs/tags/old1\n{OLD}\trefs/tags/v3\n{OLD}\trefs/tags/v2.0\n{OLD}\trefs/tags/v1.2.3.4\n{OLD}\trefs/tags/v1..2\n"
        ),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        heimr::areas::packages::latest_release(ctx.sys, "ssh://git.example.com/me/heimr.git"),
        heimr::areas::packages::Release::Found {
            version: "0.10.0".into(),
            tag: "v0.10.0".into()
        }
    );
}

#[test]
fn without_releases_heimr_follows_the_default_branch() {
    let head = "git ls-remote ssh://git.example.com/me/heimr.git HEAD";
    let install = "cargo install --git ssh://git.example.com/me/heimr.git --locked heimr";
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"
        )],
    );
    sys.set_output(TAGS, 0, "");
    sys.set_output(head, 0, format!("{NEW}\tHEAD\n"));
    sys.set_output(install, 0, "");
    sys.set_file_after(
        install,
        Path::new("/Users/test/.cargo/.crates2.json"),
        &crates_file(&[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{NEW})"
        )]),
    );
    signed_release(
        &sys,
        "refs/heads/heimr",
        "+HEAD:refs/heads/heimr",
        "verify-commit",
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(install), "{:?}", sys.calls());
    built_from_the_checked_copy(&sys, install);
    assert!(!sys.called("cargo install --git ssh://git.example.com/me/heimr.git --tag"));

    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{NEW})"
        )],
    );
    sys.set_output(TAGS, 0, "");
    sys.set_output(head, 0, format!("{NEW}\tHEAD\n"));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(!sys.called("cargo install"), "already on the newest commit");

    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=nightly#{OLD})"
        )],
    );
    sys.set_output(TAGS, 0, format!("{NEW}\trefs/tags/nightly\n"));
    sys.set_output(head, 0, format!("{NEW}\tHEAD\n"));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(
        !sys.called(head),
        "an install from a tag does not wander off to the default branch"
    );
    assert!(!sys.called("cargo install"));
}

#[test]
fn a_release_tagged_between_the_plan_and_the_install_causes_no_downgrade() {
    let head = "git ls-remote ssh://git.example.com/me/heimr.git HEAD";
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"
        )],
    );
    sys.set_output(TAGS, 0, "");
    sys.set_output(head, 0, format!("{NEW}\tHEAD\n"));
    sys.set_output_after(head, TAGS, 0, format!("{OLD}\trefs/tags/v0.1.0\n"));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        2,
        "heimr was left out, so nothing was upgraded"
    );
    assert!(sys.called(head), "{:?}", sys.calls());
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
}

#[test]
fn a_heimr_left_out_is_not_counted_as_behind_as_well() {
    let head = "git ls-remote ssh://git.example.com/me/heimr.git HEAD";
    for trunk_works in [true, false] {
        let sys = cargo_mac("cargo = [\"trunk\"]\n");
        crates(
            &sys,
            &[
                "trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)".into(),
                format!("heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"),
            ],
        );
        let curl = format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {TRUNK_INDEX}");
        sys.set_output_full(
            &curl,
            0,
            "{\"vers\":\"0.21.14\",\"yanked\":false}\n{\"vers\":\"0.21.20\",\"yanked\":false}\n",
            "200",
        );
        let install = "cargo install --locked trunk@0.21.20";
        if trunk_works {
            sys.set_output(install, 0, "");
            sys.set_file_after(
                install,
                Path::new("/Users/test/.cargo/.crates2.json"),
                &crates_file(&[
                    "trunk 0.21.20 (registry+https://github.com/rust-lang/crates.io-index)".into(),
                    format!("heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"),
                ]),
            );
        } else {
            sys.set_output(install, 101, "error: failed to compile `trunk v0.21.20`\n");
        }
        sys.set_output_sequence(TAGS, &[0, 128, 0]);
        sys.set_output(head, 0, format!("{NEW}\tHEAD\n"));
        let (ctx, mut state) = load(&sys);
        assert_eq!(
            commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
            if trunk_works { 0 } else { 1 },
            "heimr was left out once and is not also behind"
        );
        assert!(sys.called(install), "{:?}", sys.calls());
        assert!(!sys.called("cargo install --git"), "{:?}", sys.calls());
        assert_eq!(
            sys.calls().iter().filter(|c| c.as_str() == head).count(),
            2,
            "heimr was behind in the plan and again afterwards: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn a_heimr_without_a_cargo_record_is_one_that_upgrade_cannot_update() {
    let sys = cargo_mac("");
    let copy = Path::new("/Users/test/.cargo/bin/heimr");
    assert!(heimr::areas::packages::untracked_copy(&sys, copy));
    assert!(!heimr::areas::packages::untracked_copy(
        &sys,
        Path::new("/Users/test/Developer/heimr/target/release/heimr")
    ));
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"
        )],
    );
    assert!(!heimr::areas::packages::untracked_copy(&sys, copy));
}

#[test]
fn a_repository_can_ask_for_a_newer_heimr() {
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[heimr]\nrequires = \"99.0.0\"\n"),
    );
    let (ctx, _) = load(&sys);
    let text = commands::too_old(&ctx).expect("too old");
    assert!(text.contains("needs heimr 99.0.0 or newer"), "{text}");
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[heimr]\nrequires = \"0.1.0\"\n"),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(commands::too_old(&ctx), None);
    assert!(commands::problems(&ctx).unwrap().is_empty());
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[heimr]\nrequires = \"soon\"\n"),
    );
    let (ctx, _) = load(&sys);
    assert!(
        commands::problems(&ctx)
            .unwrap()
            .iter()
            .any(|p| p.contains("is not a version")),
        "a typo in requires is a problem"
    );
}

#[test]
fn doctor_says_when_homebrew_changed_its_answers() {
    let sys = cargo_mac("");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","installed":[{"version":"1.8.1","installed_on_request":true}],"versions":{"stable":"1.8.1"},"revision":0,"outdated":false,"pinned":false}],"casks":[]}"#,
    );
    sys.set_output(
        "brew bundle install --help",
        0,
        "--no-upgrade --verbose --file",
    );
    sys.set_output(
        "brew bundle cleanup --help",
        0,
        "--force --zap --file --no-cargo",
    );
    sys.set_output("brew upgrade --help", 0, "--formula --cask");
    sys.set_output("brew update --help", 0, "--quiet");
    let (ctx, _) = load(&sys);
    let problems: Vec<String> = interfaces(&ctx)
        .into_iter()
        .filter(|x| x.level == Level::Problem)
        .map(|x| x.text)
        .collect();
    assert!(
        problems.iter().any(|p| p.contains("formulae[].linked_keg")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("--no-quit")),
        "{problems:?}"
    );
}

#[test]
fn a_heimr_pinned_to_one_commit_is_left_alone() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?rev=aaaaaaa#{OLD})"
        )],
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(!sys.called("git ls-remote"), "{:?}", sys.calls());
    assert!(!sys.called("cargo install"));
}

#[test]
fn a_crate_keeps_the_features_it_was_built_with() {
    let sys = cargo_mac("cargo = [\"trunk\"]\n");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        serde_json::json!({"installs": {
            "trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)": {
                "features": ["rustls"], "all_features": false, "no_default_features": true, "profile": "release"
            }
        }})
        .to_string()
        .as_bytes(),
    );
    let curl = format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {TRUNK_INDEX}");
    sys.set_output_full(&curl, 0, "{\"vers\":\"0.21.20\",\"yanked\":false}\n", "200");
    let install = "cargo install --locked --features rustls --no-default-features trunk@0.21.20";
    sys.set_output(install, 0, "");
    sys.set_output_after_full(
        install,
        &curl,
        heimr::system::Output::text(0, "{\"vers\":\"0.21.14\",\"yanked\":false}\n", "200"),
    );
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(sys.called(install), "{:?}", sys.calls());
}

#[test]
fn without_crates_io_the_lookups_stop_after_the_first() {
    let sys = cargo_mac("cargo = [\"trunk\", \"cargo-audit\"]\n");
    crates(
        &sys,
        &[
            "trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)".into(),
            "cargo-audit 0.22.2 (registry+https://github.com/rust-lang/crates.io-index)".into(),
        ],
    );
    sys.set_output_prefix("curl ", 28, "");
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    let lookups = sys
        .calls()
        .iter()
        .filter(|c| c.starts_with("curl "))
        .count();
    assert_eq!(lookups, 1, "{:?}", sys.calls());
}

#[test]
fn a_too_old_heimr_writes_nothing_but_lets_the_repository_be_fixed() {
    let dir = std::env::temp_dir().join(format!("heimr-requires-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[heimr]\nrequires = \"99.0.0\"\n\n[machine.T]\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(args)
            .args([
                "--repo",
                dir.to_str().unwrap(),
                "--machine",
                "T",
                "--state",
                dir.join("state.json").to_str().unwrap(),
            ])
            .env("NO_COLOR", "1")
            .env("HEIMR_HOME", &dir)
            .output()
            .unwrap()
    };
    let apply = run(&["apply", "--yes"]);
    assert_eq!(apply.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&apply.stderr).contains("needs heimr 99.0.0 or newer"),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let check = run(&["check"]);
    assert_eq!(
        check.status.code(),
        Some(0),
        "check remains open so the pre-commit hook can pass the fix: {}",
        String::from_utf8_lossy(&check.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_with_a_space_reads_as_it_is_on_disk() {
    let path = parse_cargo_key("heimr 0.1.0 (path+file:///Users/x/My%20Dir/heimr)").unwrap();
    assert_eq!(
        path.source,
        CargoSource::Path("/Users/x/My Dir/heimr".into())
    );
}

#[test]
fn heimr_itself_is_still_asked_for_when_crates_io_is_offline() {
    let sys = cargo_mac("cargo = [\"trunk\"]\n");
    crates(
        &sys,
        &[
            "trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)".into(),
            format!("heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git#{OLD})"),
        ],
    );
    sys.set_output_prefix("curl ", 28, "");
    sys.set_output(TAGS, 0, format!("{OLD}\trefs/tags/v0.2.0\n"));
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(sys.called(TAGS), "{:?}", sys.calls());
}

#[test]
fn the_way_out_fits_how_heimr_was_installed() {
    let pinned = cargo_mac("");
    crates(
        &pinned,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?rev=aaaaaaa#{OLD})"
        )],
    );
    let (ctx, _) = load(&pinned);
    let way = commands::self_update_commands(&ctx);
    assert!(
        way.is_empty(),
        "a pinned heimr is not handed a build nobody checked: {way:?}"
    );
    let following = cargo_mac("");
    crates(
        &following,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.0#{OLD})"
        )],
    );
    let (ctx, _) = load(&following);
    assert_eq!(
        commands::self_update_commands(&ctx),
        vec!["heimr upgrade heimr".to_string()]
    );
    let registry = cargo_mac("");
    crates(
        &registry,
        &["heimr 0.2.0 (registry+https://github.com/rust-lang/crates.io-index)".into()],
    );
    let (ctx, _) = load(&registry);
    assert_eq!(
        commands::self_update_commands(&ctx),
        vec!["heimr upgrade heimr".to_string()]
    );
    let unknown = cargo_mac("");
    let (ctx, _) = load(&unknown);
    assert!(
        commands::self_update_commands(&ctx).is_empty(),
        "nothing points back at doctor"
    );
}

#[test]
fn a_heimr_from_an_unpacked_archive_is_not_told_to_pull() {
    let sys = cargo_mac("");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[heimr]\nrequires = \"99.0.0\"\n").as_bytes(),
    );
    crates(
        &sys,
        &["heimr 0.3.0 (path+file:///Users/test/src/heimr)".into()],
    );
    sys.add_dir(Path::new("/Users/test/src/heimr"));
    let (ctx, _) = load(&sys);
    assert!(
        commands::self_update_commands(&ctx).is_empty(),
        "{:?}",
        commands::self_update_commands(&ctx)
    );
    let doctor: Vec<String> = interfaces(&ctx).iter().map(|f| f.full()).collect();
    assert!(
        doctor.iter().any(|t| t.contains("needs heimr 99.0.0")
            && t.contains("unpack a newer release and build it")),
        "{doctor:?}"
    );
    assert!(!doctor.iter().any(|t| t.contains(" pull")), "{doctor:?}");
    sys.add_dir(Path::new("/Users/test/src/heimr/.git"));
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::self_update_commands(&ctx),
        [
            "git -C /Users/test/src/heimr pull",
            "cargo install --path /Users/test/src/heimr --locked"
        ]
    );
}

#[test]
fn doctor_says_a_heimr_from_crates_io_comes_without_a_signature() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &["heimr 0.2.0 (registry+https://github.com/rust-lang/crates.io-index)".into()],
    );
    let (ctx, _) = load(&sys);
    let found: Vec<(Level, String)> = interfaces(&ctx)
        .into_iter()
        .map(|x| (x.level, x.text))
        .collect();
    assert!(
        found.iter().any(|(level, text)| *level == Level::Ok
            && text.contains("crates.io, which carry no signature")),
        "{found:?}"
    );
    assert!(!sys.calls().iter().any(|c| c.ends_with("/he/im/heimr")));
}

#[test]
fn a_heimr_from_a_release_tag_stays_while_that_is_the_newest() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &[format!(
            "heimr 0.2.0 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.0#{OLD})"
        )],
    );
    sys.set_output(TAGS, 0, format!("{NEW}\trefs/tags/v0.2.0\n"));
    let (ctx, mut state) = load(&sys);
    commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap();
    assert!(sys.called(TAGS), "{:?}", sys.calls());
    assert!(!sys.called("cargo install"));
}

#[test]
fn a_heimr_built_from_a_folder_points_to_its_repository_the_way_forges_read_it() {
    let sys = cargo_mac("");
    crates(
        &sys,
        &["heimr 0.3.0 (path+file:///Users/test/src/heimr)".into()],
    );
    sys.add_file(Path::new("/Users/test/src/heimr/.git/HEAD"), b"");
    sys.set_output(
        "git -C /Users/test/src/heimr remote get-url origin",
        0,
        "git.example.com:me/heimr.git\n",
    );
    let (ctx, _) = load(&sys);
    let found: Vec<String> = interfaces(&ctx).iter().map(|f| f.full()).collect();
    assert!(
        found
            .iter()
            .any(|t| t.contains("--git ssh://git.example.com/me/heimr.git")),
        "{found:?}"
    );
}

#[test]
fn the_address_to_install_heimr_from_carries_no_login_and_is_quoted() {
    for (origin, shown) in [
        (
            "https://me:tok@git.example/heimr.git",
            "--git https://git.example/heimr.git --locked",
        ),
        (
            "http://tok@git.example/my heimr.git",
            "--git 'http://git.example/my heimr.git' --locked",
        ),
        (
            "ssh://git:tok@git.example/heimr.git",
            "--git ssh://git@git.example/heimr.git --locked",
        ),
        (
            "ssh://git@git.example/heimr.git",
            "--git ssh://git@git.example/heimr.git --locked",
        ),
    ] {
        let sys = cargo_mac("");
        crates(
            &sys,
            &["heimr 0.3.0 (path+file:///Users/test/src/heimr)".into()],
        );
        sys.add_file(Path::new("/Users/test/src/heimr/.git/HEAD"), b"");
        sys.set_output(
            "git -C /Users/test/src/heimr remote get-url origin",
            0,
            format!("{origin}\n"),
        );
        let (ctx, _) = load(&sys);
        let found: Vec<String> = interfaces(&ctx).iter().map(|f| f.full()).collect();
        assert!(found.iter().any(|t| t.contains(shown)), "{found:?}");
    }
}

#[test]
fn a_missing_cargo_does_not_stop_the_other_upgrades() {
    let sys = cargo_mac("cargo = [\"trunk\"]\n");
    crates(
        &sys,
        &["trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)".into()],
    );
    let curl = format!("curl -q -sL --max-time 5 -w %{{stderr}}%{{http_code}} {TRUNK_INDEX}");
    let listed =
        "{\"vers\":\"0.21.14\",\"yanked\":false}\n{\"vers\":\"0.21.20\",\"yanked\":false}\n";
    sys.set_output_full(&curl, 0, listed, "200");
    sys.without_tool("cargo");
    let (ctx, mut state) = load(&sys);
    let code = commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true));
    assert_eq!(code.unwrap(), 1);
}
