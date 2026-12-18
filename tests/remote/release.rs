use crate::support::{load, ONLY_PACKAGES};
use heimr::commands;
use heimr::commands::UpgradeOptions;
use heimr::doctor::{interfaces, Level};
use heimr::fake::FakeSystem;
use std::path::Path;

const OLD: &str = "aaaaaaa1111111111111111111111111111111111";

const NEW: &str = "bbbbbbb2222222222222222222222222222222222";

const URL: &str = "ssh://git.example.com/me/heimr.git";

const TAGS: &str = "git ls-remote --tags --refs ssh://git.example.com/me/heimr.git";

const CHECKED: &str = "/tmp/heimr-release.abcdefgh";

const MKTEMP: &str = "/usr/bin/mktemp -d /tmp/heimr-release.XXXXXXXX";

const RELEASE_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota release@test";

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA7n3Al4O8+8NcJ9qO0JxC8cS1b8W0kq7Bv7m1jzX1y0 other@test";

fn mac_with(installed: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\n").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        serde_json::json!({ "installs": { installed: {} } })
            .to_string()
            .as_bytes(),
    );
    sys
}

fn trusted(sys: &FakeSystem) {
    let (ctx, _) = load(sys);
    heimr::release::trust(&ctx, &[RELEASE_KEY.to_string()]).unwrap();
}

fn verify(verb: &str, local: &str) -> String {
    format!("git --git-dir={CHECKED} -c gpg.ssh.allowedSignersFile=/release-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false {verb} {local}")
}

fn checkable(sys: &FakeSystem, spec: &str) {
    sys.set_output(
        &format!("git ls-remote --get-url -- {URL}"),
        0,
        format!("file://{CHECKED}\n"),
    );
    sys.set_output(MKTEMP, 0, format!("{CHECKED}\n"));
    sys.set_output(&format!("git init --quiet --bare {CHECKED}"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} fetch --quiet --no-tags -- {URL} {spec}"),
        0,
        "",
    );
    sys.set_output(&format!("/bin/rm -rf {CHECKED}"), 0, "");
}

fn release_mac() -> FakeSystem {
    let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}?tag=v0.2.0#{OLD})"));
    sys.set_output(
        TAGS,
        0,
        format!("{OLD}\trefs/tags/v0.2.0\n{NEW}\trefs/tags/v0.2.1\n"),
    );
    sys.set_output(
        &format!("cargo install --git {URL} --tag v0.2.1 --locked heimr"),
        0,
        "",
    );
    sys
}

fn upgrade(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let _ = commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true));
}

fn cleaned(sys: &FakeSystem) -> bool {
    sys.called(&format!("/bin/rm -rf {CHECKED}"))
}

#[test]
fn without_a_trusted_release_key_heimr_does_not_update_itself() {
    let sys = release_mac();
    upgrade(&sys);
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(!sys.called(MKTEMP), "{:?}", sys.calls());
}

#[test]
fn a_release_that_fails_its_signature_check_is_not_built() {
    let sys = release_mac();
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(
        &format!("git --git-dir={CHECKED} cat-file tag refs/tags/v0.2.1"),
        0,
        format!("object {NEW}\ntype commit\ntag v0.2.1\ntagger R <r@test> 0 +0000\n\nv0.2.1\n"),
    );
    upgrade(&sys);
    assert!(
        sys.called(&verify("verify-tag", "refs/tags/v0.2.1")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(cleaned(&sys), "{:?}", sys.calls());
}

#[test]
fn a_release_that_cannot_be_fetched_is_not_built() {
    let sys = release_mac();
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(
        &format!(
            "git --git-dir={CHECKED} fetch --quiet --no-tags -- {URL} +refs/tags/v0.2.1:refs/tags/v0.2.1"
        ),
        128,
        "",
    );
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.1"), 0, "");
    upgrade(&sys);
    assert!(!sys.called("git --git-dir=/tmp/heimr-release.abcdefgh -c"));
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(cleaned(&sys));
}

#[test]
fn an_older_signed_tag_under_a_new_name_is_not_built() {
    let sys = release_mac();
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.1"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} cat-file tag refs/tags/v0.2.1"),
        0,
        format!("object {OLD}\ntype commit\ntag v0.1.0\ntagger R <r@test> 0 +0000\n\ntag v0.2.1\n"),
    );
    upgrade(&sys);
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(cleaned(&sys));

    let sys = release_mac();
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.1"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} cat-file tag refs/tags/v0.2.1"),
        0,
        format!("object {NEW}\ntype commit\ntag v0.2.1\ntagger R <r@test> 0 +0000\n\nv0.2.1\n"),
    );
    sys.set_output(
        &format!(
            "git --git-dir={CHECKED} merge-base --is-ancestor {OLD} refs/tags/v0.2.1^{{commit}}"
        ),
        0,
        "",
    );
    upgrade(&sys);
    assert!(
        sys.called(&format!(
            "cargo install --git {URL} --tag v0.2.1 --locked heimr"
        )),
        "{:?}",
        sys.calls()
    );
}

fn tag_mac(builds_on: bool, lands: &str) -> FakeSystem {
    let sys = release_mac();
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.1"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} cat-file tag refs/tags/v0.2.1"),
        0,
        format!("object {NEW}\ntype commit\ntag v0.2.1\ntagger R <r@test> 0 +0000\n\nv0.2.1\n"),
    );
    sys.set_output(
        &format!(
            "git --git-dir={CHECKED} merge-base --is-ancestor {OLD} refs/tags/v0.2.1^{{commit}}"
        ),
        if builds_on { 0 } else { 1 },
        "",
    );
    sys.set_output(
        &format!("git ls-remote --get-url -- {URL}"),
        0,
        format!("{lands}\n"),
    );
    sys
}

#[test]
fn a_signed_tag_that_does_not_build_on_the_installed_commit_is_not_built() {
    let sys = tag_mac(false, &format!("file://{CHECKED}"));
    upgrade(&sys);
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(cleaned(&sys));
}

#[test]
fn a_git_rule_that_sends_the_address_elsewhere_stops_the_build() {
    let sys = tag_mac(true, "file:///Users/test/mirror");
    upgrade(&sys);
    assert!(
        sys.called(&format!("git ls-remote --get-url -- {URL}")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("cargo install"), "{:?}", sys.calls());
    assert!(cleaned(&sys));
    let env = sys
        .environment_of(&format!("git ls-remote --get-url -- {URL}"))
        .unwrap();
    assert!(
        env.iter()
            .any(|(k, v)| k == "GIT_CONFIG_VALUE_0" && v == URL),
        "{env:?}"
    );
    let sys = tag_mac(true, &format!("file://{CHECKED}"));
    upgrade(&sys);
    assert!(sys.called("cargo install"), "{:?}", sys.calls());
}

#[test]
fn a_branch_that_no_longer_holds_the_installed_commit_is_not_built() {
    let head = format!("git ls-remote {URL} refs/heads/main");
    let install = format!("cargo install --git {URL} --branch main --locked heimr");
    for builds_on in [false, true] {
        let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}?branch=main#{OLD})"));
        sys.set_output(&head, 0, format!("{NEW}\trefs/heads/main\n"));
        sys.set_output(&install, 0, "");
        trusted(&sys);
        checkable(&sys, "+refs/heads/main:refs/heads/main");
        sys.set_output(&verify("verify-commit", "refs/heads/main"), 0, "");
        sys.set_output(
            &format!("git --git-dir={CHECKED} merge-base --is-ancestor {OLD} refs/heads/main"),
            if builds_on { 0 } else { 1 },
            "",
        );
        sys.set_output(
            &format!("git --git-dir={CHECKED} symbolic-ref HEAD refs/heads/main"),
            0,
            "",
        );
        upgrade(&sys);
        assert_eq!(sys.called(&install), builds_on, "{:?}", sys.calls());
        assert!(cleaned(&sys));
    }
}

#[test]
fn the_default_branch_is_built_only_from_a_signed_commit_that_builds_on_the_installed_one() {
    let head = format!("git ls-remote {URL} HEAD");
    let install = format!("cargo install --git {URL} --locked heimr");
    for (signed, readied) in [(false, true), (true, false), (true, true)] {
        let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}#{OLD})"));
        sys.set_output(TAGS, 0, "");
        sys.set_output(&head, 0, format!("{NEW}\tHEAD\n"));
        sys.set_output(&install, 0, "");
        trusted(&sys);
        checkable(&sys, "+HEAD:refs/heads/heimr");
        sys.set_output(
            &verify("verify-commit", "refs/heads/heimr"),
            if signed { 0 } else { 1 },
            "",
        );
        sys.set_output(
            &format!("git --git-dir={CHECKED} merge-base --is-ancestor {OLD} refs/heads/heimr"),
            0,
            "",
        );
        sys.set_output(
            &format!("git --git-dir={CHECKED} symbolic-ref HEAD refs/heads/heimr"),
            if readied { 0 } else { 1 },
            "",
        );
        upgrade(&sys);
        assert_eq!(
            sys.called(&install),
            signed && readied,
            "{signed} {readied}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn a_folder_outside_the_temporary_folder_is_neither_used_nor_removed() {
    for made in ["/Users/test", "/Users/test/heimr-release.abcdefgh"] {
        let sys = release_mac();
        trusted(&sys);
        checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
        sys.set_output(MKTEMP, 0, format!("{made}\n"));
        sys.set_output(&format!("git init --quiet --bare {made}"), 0, "");
        upgrade(&sys);
        assert!(!sys.called("git init"), "{made}: {:?}", sys.calls());
        assert!(!sys.called("/bin/rm"), "{made}: {:?}", sys.calls());
        assert!(!sys.called("cargo install"));
    }
}

#[test]
fn release_trust_keeps_only_public_keys_and_replaces_the_list() {
    let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}?tag=v0.2.0#{OLD})"));
    let (ctx, _) = load(&sys);
    sys.add_file(
        Path::new("/Users/test/release"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    let err = heimr::release::trust(&ctx, &["~/release".to_string()]).unwrap_err();
    assert!(format!("{err:#}").contains("private key"), "{err:#}");
    assert!(sys.file(Path::new("/release-signers")).is_none());
    assert!(heimr::release::trust(&ctx, &["not a key".to_string()]).is_err());

    sys.add_file(
        Path::new("/Users/test/release.pub"),
        format!("{RELEASE_KEY}\n").as_bytes(),
    );
    heimr::release::trust(
        &ctx,
        &[
            "~/release.pub".to_string(),
            RELEASE_KEY.to_string(),
            OTHER_KEY.to_string(),
        ],
    )
    .unwrap();
    assert_eq!(
        heimr::system::System::mode_of(&sys, Path::new("/release-signers")),
        Some(0o600)
    );
    let text = sys.file_text(Path::new("/release-signers")).unwrap();
    assert_eq!(text.matches("namespaces=\"git\"").count(), 2, "{text}");
    let keys = heimr::release::signers(&ctx);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].comment, "release@test");
    assert_eq!(keys[1].comment, "other@test");

    heimr::release::trust(&ctx, &[OTHER_KEY.to_string()]).unwrap();
    let keys = heimr::release::signers(&ctx);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].comment, "other@test");
}

#[test]
fn doctor_names_the_missing_release_key_for_an_install_from_git() {
    let sys = release_mac();
    let (ctx, _) = load(&sys);
    let problem = interfaces(&ctx)
        .into_iter()
        .find(|x| x.level == Level::Problem && x.text.contains("no key is trusted"))
        .expect("a problem");
    assert!(
        problem
            .commands
            .iter()
            .any(|(c, _)| c.starts_with("heimr release trust")),
        "{:?}",
        problem.commands
    );
    trusted(&sys);
    let (ctx, _) = load(&sys);
    let found = interfaces(&ctx);
    assert!(!found.iter().any(|x| x.text.contains("no key is trusted")));
    let ok = found
        .iter()
        .find(|x| x.level == Level::Ok && x.text.contains("only when it is signed"))
        .expect("the trusted keys are shown");
    assert!(
        ok.list.iter().any(|k| k.contains("release@test")),
        "{:?}",
        ok.list
    );

    let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}?rev=aaaaaaa#{OLD})"));
    let (ctx, _) = load(&sys);
    assert!(!interfaces(&ctx)
        .iter()
        .any(|x| x.text.contains("no key is trusted")));
}

fn remote_upgrade(sys: &FakeSystem) -> heimr::agent::Answer {
    let at = "2222222222222222222222222222222222222222";
    sys.set_output("git -C /repo rev-parse HEAD", 0, format!("{at}\n"));
    let (ctx, mut state) = load(sys);
    let now = heimr::agent::now();
    let request = heimr::remote::Incoming::Accepted {
        req: heimr::remote::Request {
            heimr: 1,
            machines: vec!["TestMac".into()],
            command: "upgrade".into(),
            seq: 20,
            issued: now,
            expires: now + 3600,
            at: Some(at.into()),
            new: false,
            areas: Vec::new(),
            no_quit: false,
            by: "Ctrl".into(),
        },
        signer: "probe@test".into(),
        digest: "d".into(),
    };
    let policy = heimr::agent::Policy::default();
    let ground = heimr::remote::Ground {
        policy: &policy,
        trusted: true,
        signed: true,
        uncommitted: &[],
        may_apply: true,
    };
    let grant = heimr::remote::Grant {
        mode: "manage".into(),
        keys: vec![RELEASE_KEY.into()],
        areas: Vec::new(),
        until: None,
        poll: 0,
        granted: 0,
    };
    heimr::remote::answer(
        &ctx,
        &mut state,
        request,
        heimr::remote::Terms::new(heimr::remote::Mode::Manage, &grant, &ground),
    )
}

#[test]
fn a_remote_upgrade_says_why_heimr_itself_stayed() {
    for (trust, answers) in [(false, true), (true, true), (true, false)] {
        let sys = release_mac();
        if trust {
            trusted(&sys);
            checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
        }
        if !answers {
            let tags = format!("{OLD}\trefs/tags/v0.2.0\n{NEW}\trefs/tags/v0.2.1\n").into_bytes();
            sys.set_outputs_in_order(TAGS, &[(0, tags.clone()), (0, tags), (128, Vec::new())]);
        }
        let a = remote_upgrade(&sys);
        let expected = match (trust, answers) {
            (_, false) => "did not answer",
            (true, true) => "is not signed by a key",
            (false, true) => "no key is trusted to sign",
        };
        assert!(
            a.lines
                .iter()
                .any(|l| l.starts_with("heimr itself was not updated") && l.contains(expected)),
            "{trust} {answers}: {a:?}"
        );
        assert!(
            !a.lines.iter().any(|l| l.contains("administrator rights")),
            "{trust} {answers}: {a:?}"
        );
    }
}

#[test]
fn a_remote_upgrade_names_what_waits_for_a_password() {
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
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    let a = remote_upgrade(&sys);
    assert!(
        a.lines
            .iter()
            .any(|l| l.starts_with("1 package needs administrator rights")),
        "{a:?}"
    );
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas update"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_remote_upgrade_says_which_rust_a_waiting_tool_needs() {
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
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    sys.set_output_full(
        "curl -q -sL --max-time 5 -w %{stderr}%{http_code} https://index.crates.io/tr/un/trunk",
        0,
        "{\"vers\":\"0.21.14\",\"yanked\":false}\n{\"vers\":\"0.22.1\",\"yanked\":false,\"rust_version\":\"1.96.1\"}\n",
        "200",
    );
    sys.set_output(
        "rustc --version",
        0,
        "rustc 1.90.0 (1159e78c4 2025-09-14)\n",
    );
    sys.set_output("/usr/bin/which rustc", 0, "/usr/local/bin/rustc\n");
    let a = remote_upgrade(&sys);
    assert!(
        a.lines
            .iter()
            .any(|l| l == "trunk 0.22.1 needs Rust 1.96.1, and cargo uses 1.90.0 here"),
        "{a:?}"
    );
    assert!(
        !sys.called("cargo install --locked trunk"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_newer_tag_that_fails_the_check_leaves_the_newest_signed_release() {
    let newest = "cccccccccccccccccccccccccccccccccccccccc";
    let sys = mac_with(&format!("heimr 0.2.0 (git+{URL}?tag=v0.2.0#{OLD})"));
    sys.set_output(
        TAGS,
        0,
        format!("{OLD}\trefs/tags/v0.2.0\n{NEW}\trefs/tags/v0.2.1\n{newest}\trefs/tags/v0.2.2\n"),
    );
    let older = format!("cargo install --git {URL} --tag v0.2.1 --locked heimr");
    sys.set_output(&older, 0, "");
    trusted(&sys);
    checkable(&sys, "+refs/tags/v0.2.2:refs/tags/v0.2.2");
    checkable(&sys, "+refs/tags/v0.2.1:refs/tags/v0.2.1");
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.2"), 1, "");
    sys.set_output(&verify("verify-tag", "refs/tags/v0.2.1"), 0, "");
    sys.set_output(
        &format!("git --git-dir={CHECKED} cat-file tag refs/tags/v0.2.1"),
        0,
        format!("object {NEW}\ntype commit\ntag v0.2.1\ntagger R <r@test> 0 +0000\n\nv0.2.1\n"),
    );
    sys.set_output(
        &format!(
            "git --git-dir={CHECKED} merge-base --is-ancestor {OLD} refs/tags/v0.2.1^{{commit}}"
        ),
        0,
        "",
    );
    sys.set_file_after(
        &older,
        Path::new("/Users/test/.cargo/.crates2.json"),
        format!(r#"{{"installs":{{"heimr 0.2.1 (git+{URL}?tag=v0.2.1#{NEW})":{{}}}}}}"#).as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true));
    assert_eq!(code.unwrap(), 0, "the older release that passed counts");
    assert!(
        sys.called(&verify("verify-tag", "refs/tags/v0.2.2")),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called(&older), "{:?}", sys.calls());
    assert!(
        !sys.called(&format!("cargo install --git {URL} --tag v0.2.2")),
        "{:?}",
        sys.calls()
    );
}
