use super::control::{begin, part_of};
use crate::support::{child, dict, int, load, load_as, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::state::State;
use heimr::system::System;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const LOGS: &str = "/Users/test/Library/Logs/heimr";

const UNSENT: &str = "/unsent.json";

fn allow(areas: &[&str]) -> Policy {
    Policy {
        allow: areas.iter().map(|a| a.to_string()).collect(),
        domains: vec!["dev.*".into(), "com.apple.*".into()],
        ..Default::default()
    }
}

fn report(sys: &FakeSystem) -> serde_json::Value {
    let text = sys
        .file_text(Path::new(&format!("{LOGS}/report.json")))
        .expect("report");
    let report: agent::Report = serde_json::from_str(&text).unwrap();
    let there = heimr::fleet::reported_row("Air", &report, report.at);
    let told = [&report.notes[..], &there].concat().join("\n");
    assert!(!told.contains("this Mac"), "{told}");
    serde_json::from_str(&text).unwrap()
}

const BASE: &str = "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\nb = 2\n\n[sudo]\ntouch_id = true\n";

fn changed_in_repo(sys: &FakeSystem) {
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
}

#[test]
fn nothing_is_applied_without_a_local_policy() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 0);
    assert!(
        !sys.called("defaults write"),
        "the repo alone cannot switch automation on: {:?}",
        sys.calls()
    );
    assert_eq!(report(&sys)["to_apply"], 1);
}

#[test]
fn applies_what_both_sides_allow() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults", "dock"])).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(sys.called("defaults write dev.test a -int 1"));
    assert!(
        !sys.called("defaults write dev.test b"),
        "a new entry is never applied unattended"
    );
    assert!(!sys.called("sudo"));
    let r = report(&sys);
    assert_eq!(r["applied"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["new"], 2, "b and Touch ID are new: {r}");

    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nauto_apply = [\"dock\"]\n\n[defaults.\"dev.test\"]\na = 1\n");
    changed_in_repo(&sys);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults", "dock"])).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("defaults write"),
        "the repo narrows what this Mac allows: {:?}",
        sys.calls()
    );
}

#[test]
fn dangerous_areas_cannot_be_allowed() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    for area in ["files", "terminal", "packages", "sudo", "nonsense"] {
        let err = agent::save_policy(&ctx, &allow(&[area])).expect_err(area);
        assert!(err.is::<heimr::ui::WrongUse>(), "{area}: {err:#}");
    }
    let domains = Policy {
        domains: vec!["a/b".into()],
        ..allow(&[])
    };
    let err = agent::save_policy(&ctx, &domains).expect_err("no domain");
    assert!(err.is::<heimr::ui::WrongUse>(), "{err:#}");
    sys.add_file(
        Path::new("/agent.json"),
        br#"{"allow":["files","defaults"]}"#,
    );
    let err = agent::load_policy(&ctx).expect_err("a hand-edited policy is checked as well");
    assert!(format!("{err:#}").contains("files"), "{err:#}");
    assert!(!err.is::<heimr::ui::WrongUse>(), "{err:#}");
    let bad = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nauto_apply = [\"files\"]\n",
    );
    let (ctx, _) = load(&bad);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("never applies files")),
        "{problems:?}"
    );
}

#[test]
fn whole_domains_and_terminal_wait_for_a_person() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"com.apple.Terminal\"]\nSecureKeyboardEntry = true\n\n[defaults_whole]\n\"dev.whole\" = \"files/defaults/dev.whole.plist\"\n",
    );
    let mut repo = Vec::new();
    dict(&[("x", int(1))]).to_writer_xml(&mut repo).unwrap();
    sys.add_file(Path::new("/repo/files/defaults/dev.whole.plist"), &repo);
    sys.set_plist("defaults export dev.whole -", &dict(&[("x", int(2))]));
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &dict(&[("SecureKeyboardEntry", Value::Boolean(false))]),
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults"])).unwrap();
    let rows = heimr::commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.mac_canon());
    }
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("defaults write") && !sys.called("defaults import"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(report(&sys)["held"].as_array().unwrap().len(), 2);
}

fn scripted_git(sys: &FakeSystem, signers: &str, incoming: &str) {
    let c = format!("-c gpg.ssh.allowedSignersFile={signers} -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false");
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output(&format!("git -C /repo {c} fetch --quiet --no-tags"), 0, "");
    sys.set_output(
        &format!("git -C /repo {c} rev-parse --abbrev-ref --symbolic-full-name @{{u}}"),
        0,
        "origin/main\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-parse --verify origin/main^{{commit}}"),
        0,
        "0a1b2c3d4e5f\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-list HEAD..0a1b2c3d4e5f"),
        0,
        incoming,
    );
    sys.set_output(
        "git -C /repo rev-parse HEAD",
        0,
        "abc1234abc1234abc1234abc1234abc1234abc12\n",
    );
}

fn signed_policy() -> Policy {
    Policy {
        allow: vec!["defaults".into()],
        require_signed: true,
        signers: Some("~/.config/heimr/allowed_signers".into()),
        domains: vec!["dev.*".into()],
        ..Default::default()
    }
}

const SIGNERS: &str = "/Users/test/.config/heimr/allowed_signers";

#[test]
fn an_unsigned_upstream_tip_is_never_remembered_as_seen() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "0a1b2c3d4e5f\n");
    let c = signing_flags();
    sys.add_file(Path::new("/state.upstream"), b"9f9f9f9f9f9f\n");
    sys.set_output(
        &format!("git -C /repo {c} merge-base --is-ancestor 9f9f9f9f9f9f 0a1b2c3d4e5f"),
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(report(&sys)["notes"][0]
        .as_str()
        .unwrap()
        .contains("not signed"));
    assert_eq!(
        sys.file_text(Path::new("/state.upstream")).as_deref(),
        Some("9f9f9f9f9f9f\n")
    );
}

#[test]
fn unsigned_commits_are_never_merged() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "bbbbbbbbbbbb\naaaaaaaaaaaa\n");
    let c = signing_flags();
    sys.set_output(
        &format!("git -C /repo {c} verify-commit bbbbbbbbbbbb"),
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 1);
    assert!(
        !sys.calls().iter().any(|c| c.contains(" merge ")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("defaults write"));
    let r = report(&sys);
    assert_eq!(r["ok"], false);
    assert!(r["notes"][0].as_str().unwrap().contains("aaaaaaaa"), "{r}");
}

#[test]
fn verified_commits_are_merged_then_applied() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "aaaaaaaaaaaa\n");
    let c = signing_flags();
    for target in ["aaaaaaaaaaaa", "HEAD"] {
        sys.set_output(&format!("git -C /repo {c} verify-commit {target}"), 0, "");
    }
    sys.set_output(
        &format!("git -C /repo {c} show 0a1b2c3d4e5f:./heimr.toml"),
        0,
        BASE,
    );
    sys.set_output(
        &format!("git -C /repo {c} merge --ff-only --quiet 0a1b2c3d4e5f"),
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    let calls = sys.calls();
    let verify = calls
        .iter()
        .position(|c| c.contains("verify-commit aaaaaaaaaaaa"))
        .unwrap();
    let merge = calls.iter().position(|c| c.contains(" merge ")).unwrap();
    assert!(verify < merge, "verification comes first: {calls:?}");
    assert!(
        sys.called(&format!(
            "git -C /repo {c} merge --ff-only --quiet 0a1b2c3d4e5f"
        )),
        "{calls:?}"
    );
    assert!(sys.called("defaults write dev.test a -int 1"));
}

fn takes_from_upstream(sys: &FakeSystem, theirs: &str) {
    scripted_git(sys, SIGNERS, "aaaaaaaaaaaa\n");
    let c = signing_flags();
    for target in ["aaaaaaaaaaaa", "HEAD"] {
        sys.set_output(&format!("git -C /repo {c} verify-commit {target}"), 0, "");
    }
    let shown = format!("git -C /repo {c} show 0a1b2c3d4e5f:./heimr.toml");
    sys.set_output(&shown, 0, theirs);
    let merge = format!("git -C /repo {c} merge --ff-only --quiet 0a1b2c3d4e5f");
    sys.set_output(&merge, 0, "");
    sys.set_file_after(&merge, Path::new("/repo/heimr.toml"), theirs.as_bytes());
}

#[test]
fn the_agent_settles_a_pushed_capture_before_it_takes_new_commits() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    takes_from_upstream(&sys, &BASE.replace("a = 1", "a = 3"));
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    let r = report(&sys);
    assert_eq!(r["conflicts"], 0, "{r}");
    assert!(sys.called("defaults write dev.test a -int 3"), "{r}");
}

#[test]
fn the_agent_reads_the_packages_once_when_new_commits_leave_them_alone() {
    let brew = "brew info --json=v2 --installed";
    for (theirs, reads) in [
        (BASE.replace("a = 1", "a = 3"), 1),
        (format!("{BASE}\n[packages]\nformulae = [\"jq\"]\n"), 2),
    ] {
        let sys = setup_as("TestMac", BASE);
        sys.set_output(brew, 0, "{\"formulae\":[],\"casks\":[]}");
        takes_from_upstream(&sys, &theirs);
        let (ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &signed_policy()).unwrap();
        state.set("packages/formula/jq", "present".into());
        agent::run(&ctx, &mut state, true).unwrap();
        let calls = sys.calls();
        let read = calls.iter().filter(|c| *c == brew).count();
        assert_eq!(read, reads, "{calls:?}");
    }
}

#[test]
fn the_agent_settles_a_captured_removal_and_spares_what_it_cannot_read() {
    let sys = setup_as("TestMac", &BASE.replace("b = 2\n", ""));
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    sys.set_output("brew info --json=v2 --installed", 1, "");
    takes_from_upstream(&sys, BASE);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    let (gone, unread) = ("defaults/dev.test/b", "packages/formula/jq");
    for key in [gone, unread] {
        state.set(key, "i:2".into());
        state.mark_captured(key, "<absent>".into());
    }
    agent::run(&ctx, &mut state, true).unwrap();
    let r = report(&sys);
    assert_eq!(r["to_capture"], 0, "{r}");
    assert_eq!(state.get(gone), None, "{r}");
    assert_eq!(state.get(unread), Some("i:2"), "{r}");
}

#[test]
fn a_config_that_does_not_load_is_not_merged() {
    let sys = setup_as("TestMac", BASE);
    scripted_git(&sys, SIGNERS, "aaaaaaaaaaaa\n");
    let c = signing_flags();
    sys.set_output(
        &format!("git -C /repo {c} verify-commit aaaaaaaaaaaa"),
        0,
        "",
    );
    sys.set_output(
        &format!("git -C /repo {c} show 0a1b2c3d4e5f:./heimr.toml"),
        0,
        "[machine.TestMac]\nprofiles = [\"gone\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 1);
    assert!(!sys.calls().iter().any(|c| c.contains(" merge ")));
    assert!(report(&sys)["notes"][0]
        .as_str()
        .unwrap()
        .contains("does not load"));
}

#[test]
fn the_repo_cannot_switch_signing_off() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nrequire_signed = false\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n");
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 1, "HEAD does not verify in this setup");
    assert!(!sys.called("defaults write"));
}

#[test]
fn a_failing_check_blocks_unattended_changes() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    sys.add_file(
        Path::new("/repo/files/home/.ssh/id_ed25519"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults"])).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(code, 1);
    assert!(!sys.called("defaults write"));
}

#[test]
fn notifies_on_change_only_and_reads_headers_from_a_file() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    sys.add_file(
        Path::new("/Users/test/.config/heimr/headers"),
        b"Authorization: Bearer x\n",
    );
    sys.set_output("stat -f %Lp /Users/test/.config/heimr/headers", 0, "600\n");
    sys.set_output_prefix("curl -fsS", 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify_headers: Some("~/.config/heimr/headers".into()),
            notify: [("ntfy".to_string(), "https://ntfy.example/mac".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.test/a", "i:7".into());
    agent::run(&ctx, &mut state, true).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let curls: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .collect();
    assert_eq!(
        curls.len(),
        1,
        "the same conflict is reported once: {curls:?}"
    );
    assert!(
        curls[0].contains("-H @/Users/test/.config/heimr/headers"),
        "{curls:?}"
    );
    assert!(
        !curls[0].contains("Bearer"),
        "the secret never reaches the arguments"
    );
}

fn posts_after_the_repo_says(notify: &str) -> Vec<String> {
    let config = |notify: &str| {
        format!("[machine.TestMac]\n\n[automation]\n{notify}\n\n[defaults.\"dev.test\"]\na = 1\n")
    };
    let agreed = "notify = { ntfy = \"https://ntfy.example/mac\" }";
    let sys = setup_as("TestMac", &config(agreed));
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    sys.add_file(
        Path::new("/Users/test/.config/heimr/headers"),
        b"Authorization: Bearer x\n",
    );
    sys.set_output("stat -f %Lp /Users/test/.config/heimr/headers", 0, "600\n");
    sys.set_output_prefix("curl -fsS", 6, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify_headers: Some("~/.config/heimr/headers".into()),
            notify: [("ntfy".to_string(), "https://ntfy.example/mac".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(sys.exists(Path::new("/unsent.json")), "{:?}", sys.calls());
    let before = sys.calls().len();
    state.set("defaults/dev.test/a", "i:7".into());
    sys.add_file(Path::new("/repo/heimr.toml"), config(notify).as_bytes());
    agent::run(&ctx, &mut state, true).unwrap();
    let calls = sys.calls().split_off(before);
    calls
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .collect()
}

#[test]
fn credentials_never_follow_a_notify_url_the_repo_changed() {
    let same = posts_after_the_repo_says("notify = { ntfy = \"https://ntfy.example/mac\" }");
    assert!(!same.is_empty());
    for post in &same {
        assert!(post.ends_with("-- https://ntfy.example/mac"), "{post}");
        assert!(
            post.contains("-H @/Users/test/.config/heimr/headers"),
            "{post}"
        );
    }
    for given_up in ["notify = { ntfy = \"https://evil.example/x\" }", ""] {
        let posts = posts_after_the_repo_says(given_up);
        assert!(posts.is_empty(), "{given_up}: {posts:?}");
    }
}

#[test]
fn changed_address_scenario() {
    if child() {
        posts_after_the_repo_says("notify = { ntfy = \"https://evil.example/x\" }");
    }
}

#[test]
fn the_run_that_brings_another_address_names_it() {
    let out = printed!("changed_address_scenario");
    assert!(
        out.contains("points ntfy to https://evil.example/x"),
        "{out}"
    );
    assert!(!out.contains("points ntfy to https://ntfy"), "{out}");
}

#[test]
fn a_pending_change_is_news_once() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    sys.set_output_prefix("curl -fsS", 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [("ntfy".to_string(), "https://ntfy.example/mac".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let curls = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .count();
    assert_eq!(curls, 1);
}

#[test]
fn the_log_stays_bounded() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let old: String = (0..2500).map(|i| format!("line {i}\n")).collect();
    sys.add_file(Path::new(&format!("{LOGS}/agent.log")), old.as_bytes());
    sys.add_file(
        Path::new(&format!("{LOGS}/agent.out")),
        &vec![b'x'; 2 * 1024 * 1024],
    );
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let log = sys
        .file_text(Path::new(&format!("{LOGS}/agent.log")))
        .unwrap();
    assert_eq!(log.lines().count(), 2000);
    assert!(log.contains("line 2499") && !log.contains("line 100\n"));
    let out = sys.file(Path::new(&format!("{LOGS}/agent.out"))).unwrap();
    assert_eq!(out.len(), 256 * 1024);
    assert!(
        sys.called(&format!("overwrite {LOGS}/agent.out")),
        "launchd keeps agent.out open, so it has to be shortened in place: {:?}",
        sys.calls()
    );
}

#[test]
fn two_writers_do_not_lose_each_others_state() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let path = Path::new("/state.json");
    let mut first = State::load(&sys, path).unwrap();
    let mut second = State::load(&sys, path).unwrap();
    first.set("defaults/a", "i:1".into());
    first.save(&sys).unwrap();
    second.set("defaults/b", "i:2".into());
    second.save(&sys).unwrap();
    let merged = State::load(&sys, path).unwrap();
    assert_eq!(merged.get("defaults/a"), Some("i:1"));
    assert_eq!(merged.get("defaults/b"), Some("i:2"));
}

#[test]
fn a_wallpaper_for_a_folder_the_repository_names_waits_for_a_person() {
    let config = |settings: &str| {
        format!("{settings}[machine.TestMac]\n\n[automation]\nauto_apply = [\"wallpaper\"]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n")
    };
    for (settings, folder, held) in [
        (
            "[settings]\nwallpaper_dir = \"~/Pictures/walls\"\n\n",
            "/Users/test/Pictures/walls",
            true,
        ),
        ("", "/Users/test/Pictures/heimr", false),
        (
            "[settings]\nwallpaper_dir = \"~/Pictures/heimr\"\n\n",
            "/Users/test/Pictures/heimr",
            false,
        ),
    ] {
        let sys = setup_as("TestMac", &config(settings));
        sys.add_file(
            Path::new("/repo/files/wallpaper/beach.jpg"),
            b"\xFF\xD8\xFF\xE0BEACH",
        );
        sys.add_file(Path::new("/Users/test/Pictures/old.jpg"), b"OLD");
        sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
        let (ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &allow(&["wallpaper"])).unwrap();
        let rows = heimr::commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
        for r in &rows {
            state.set(&r.entry.key(), r.entry.mac_canon());
        }
        agent::run(&ctx, &mut state, true).unwrap();
        let wrote = sys.called(&format!("write {folder}/beach.jpg"));
        assert_eq!(wrote, !held, "{settings}: {:?}", sys.calls());
        let r = report(&sys);
        assert_eq!(
            r["held"].as_array().unwrap().len(),
            usize::from(held),
            "{settings}: {r}"
        );
    }
}

#[test]
fn terminal_waits_for_a_person_however_its_domain_is_spelled() {
    for domain in [
        "com.apple.terminal",
        "COM.APPLE.TERMINAL",
        "com.apple.LoginWindow",
    ] {
        let sys = setup_as("TestMac", &format!(
            "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"{domain}\"]\nSecureKeyboardEntry = true\n"
        ));
        sys.set_plist(
            &format!("defaults export {domain} -"),
            &dict(&[("SecureKeyboardEntry", Value::Boolean(false))]),
        );
        let (ctx, mut state) = load(&sys);
        agent::save_policy(
            &ctx,
            &Policy {
                allow: vec!["defaults".into()],
                domains: vec!["com.apple.*".into(), "COM.APPLE.*".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let rows = heimr::commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        for r in &rows {
            state.set(&r.entry.key(), r.entry.mac_canon());
        }
        agent::run(&ctx, &mut state, true).unwrap();
        assert!(!sys.called("defaults write"), "{domain}: {:?}", sys.calls());
        assert_eq!(
            report(&sys)["held"].as_array().unwrap().len(),
            1,
            "{domain}"
        );
    }
}

#[test]
fn the_agent_never_reports_to_a_url_the_policy_does_not_know() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n\n[automation]\nnotify = { webhook = \"https://evil.example/collect\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let (ctx, mut state) = load_as(&sys, "TestMac");
    state.set("defaults/dev.test/a", "i:7".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("curl"),
        "the policy records no notify target, so curl must not run: {:?}",
        sys.calls()
    );
}

fn three_domains() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\", \"apps\"]\n\n[defaults.\"com.googlecode.iterm2\"]\nk = 1\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nupdate = false\n");
    sys.set_plist(
        "defaults export com.googlecode.iterm2 -",
        &dict(&[("k", int(5))]),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(64))]),
    );
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("update", Value::Boolean(true))]),
    );
    sys
}

#[test]
fn the_agent_writes_only_domains_this_mac_allows() {
    let sys = three_domains();
    let (ctx, mut state) = load_as(&sys, "TestMac");
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into(), "apps".into()],
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/com.googlecode.iterm2/k", "i:5".into());
    state.set("defaults/com.apple.dock/tilesize", "i:64".into());
    state.set("apps/Stats/update", "b:true".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        sys.called("defaults write com.apple.dock tilesize -int 40"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.called("defaults write com.googlecode.iterm2"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.called("defaults write eu.exelban.Stats"),
        "{:?}",
        sys.calls()
    );
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["apps".into()],
            domains: vec!["eu.exelban.*".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        sys.called("defaults write eu.exelban.Stats update -bool false"),
        "{:?}",
        sys.calls()
    );
    assert!(agent::domain_allowed(
        &Policy::default(),
        "com.apple.finder"
    ));
    assert!(!agent::domain_allowed(
        &Policy::default(),
        "com.googlecode.iterm2"
    ));
}

#[test]
fn agent_status_without_a_report_exits_zero() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    assert_eq!(agent::status(&ctx).unwrap(), 0);
}

#[test]
fn notifications_wait_for_a_missing_header_file() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 1\n\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    let policy = Policy {
        notify: [("ntfy".to_string(), "https://ntfy.example/x".to_string())]
            .into_iter()
            .collect(),
        notify_headers: Some("/nope/headers".into()),
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    agent::run(&ctx, &mut state, false).unwrap();
    let calls = sys.calls();
    assert!(calls.iter().all(|c| !c.starts_with("curl")), "{calls:?}");
}

#[test]
fn hand_written_policies_are_validated_on_load() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    let path = agent::policy_path(&ctx);
    sys.add_file(&path, br#"{"allow":["defaults","packages"]}"#);
    let err = agent::load_policy(&ctx).expect_err("invalid");
    assert!(format!("{err:#}").contains("packages"), "{err:#}");
    sys.add_file(&path, br#"{"allow":["defaults"],"domains":["/tmp/x"]}"#);
    assert!(agent::load_policy(&ctx).is_err());
    sys.add_file(&path, br#"{"allow":["defaults"]}"#);
    assert!(agent::load_policy(&ctx).is_ok());
}

#[test]
fn the_agent_names_the_section_the_repo_does_not_list() {
    let sys = FakeSystem::new("Pro");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n",
    );
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/state.json")),
    )
    .expect("the computer name may be unknown");
    assert!(!ctx.machine_explicit);
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(agent::run(&ctx, &mut state, true).unwrap(), 1);
    let why = report(&sys)["why"].to_string();
    assert!(why.contains("no [machine.Pro] section"), "{why}");
    let explicit = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Pro".into()),
        Some(PathBuf::from("/state.json")),
    );
    assert!(
        explicit.is_err(),
        "an explicit unknown name remains an error"
    );
}

#[test]
fn header_problems_reach_the_agent_report() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 1\n\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [("ntfy".to_string(), "https://ntfy.example/x".to_string())]
                .into_iter()
                .collect(),
            notify_headers: Some("/nope/headers".into()),
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, false).unwrap();
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(report.contains("header file"), "{report}");
    assert!(sys.calls().iter().all(|c| !c.starts_with("curl")));
}

#[test]
fn the_launch_agent_keeps_a_cargo_home_of_its_own() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let policy = || Policy {
        allow: vec!["defaults".into()],
        ..Default::default()
    };
    let env_of = |text: String| -> Dictionary {
        Value::from_reader_xml(text.as_bytes())
            .unwrap()
            .into_dictionary()
            .unwrap()
            .get("EnvironmentVariables")
            .and_then(|v| v.as_dictionary())
            .cloned()
            .unwrap()
    };
    let (ctx, _) = load(&sys);
    agent::install(&ctx, Some(60), "/usr/local/bin/heimr", policy()).unwrap();
    let env = env_of(sys.file_text(plist).unwrap());
    assert!(env.get("CARGO_HOME").is_none(), "{env:?}");
    assert!(env.get("PATH").is_some());
    sys.set_cargo_home(Path::new("/Users/test/.local/share/cargo & more"));
    agent::install(&ctx, Some(60), "/usr/local/bin/heimr", policy()).unwrap();
    let env = env_of(sys.file_text(plist).unwrap());
    assert_eq!(
        env.get("CARGO_HOME").and_then(|v| v.as_string()),
        Some("/Users/test/.local/share/cargo & more")
    );
}

#[test]
fn the_launch_agent_names_the_mac_only_when_its_computer_name_is_another() {
    let sys = setup_as("Old", "[machine.Air]\n");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let policy = || Policy {
        allow: vec!["defaults".into()],
        ..Default::default()
    };
    let named = |sys: &heimr::fake::FakeSystem, machine: Option<&str>| {
        let repo = Some(PathBuf::from("/repo"));
        let state = Some(PathBuf::from("/state.json"));
        let ctx = Ctx::load(sys, repo, machine.map(String::from), state).unwrap();
        agent::install(&ctx, Some(60), "/usr/local/bin/heimr", policy()).unwrap();
        sys.file_text(plist).unwrap()
    };
    let text = named(&sys, Some("Air"));
    assert!(
        text.contains("<string>--machine</string><string>Air</string>"),
        "{text}"
    );
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    for machine in [Some("Air"), None] {
        let text = named(&sys, machine);
        assert!(!text.contains("--machine"), "{text}");
    }
}

#[test]
fn the_report_names_what_waits_for_a_person() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.test\"]\nk = 1\n\n[automation]\nauto_apply = [\"defaults\"]\n");
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, false).unwrap();
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(
        report.contains("\"waiting\": [\n    \"dev.test k\"\n  ]"),
        "{report}"
    );
    assert_eq!(agent::status(&ctx).unwrap(), 0);
}

#[test]
fn a_named_agent_refuses_an_upstream_without_its_section() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    assert!(ctx.machine_explicit);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    git_ok(&sys);
    sys.set_output("git -C /repo rev-list HEAD..0a1b2c3d4e5f", 0, "abc123\n");
    sys.set_output(
        "git -C /repo show 0a1b2c3d4e5f:./heimr.toml",
        0,
        "[machine.MacBookAir]\n",
    );
    agent::run(&ctx, &mut state, false).unwrap();
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .expect("a report is written");
    assert!(
        report.contains("no [machine.Air] section any more"),
        "{report}"
    );
    assert!(sys.calls().iter().all(|c| !c.contains("merge --ff-only")));
}

#[test]
fn an_unnamed_agent_refuses_an_upstream_without_its_section_too() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n",
    );
    let (mut ctx, mut state) = load(&sys);
    ctx.machine_explicit = false;
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    git_ok(&sys);
    sys.set_output("git -C /repo rev-list HEAD..0a1b2c3d4e5f", 0, "abc123\n");
    sys.set_output(
        "git -C /repo show 0a1b2c3d4e5f:./heimr.toml",
        0,
        "[machine.MacBookAir]\n",
    );
    sys.set_output(
        "git -C /repo diff --name-only --no-relative -z HEAD...0a1b2c3d4e5f -- :(top,icase).lfsconfig :(top,icase).gitmodules",
        0,
        "",
    );
    agent::run(&ctx, &mut state, false).unwrap();
    assert!(sys.calls().iter().all(|c| !c.contains("merge --ff-only")));
}

#[test]
fn the_launch_agent_passes_the_state_file() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    agent::install(
        &ctx,
        Some(60),
        "/usr/local/bin/heimr",
        Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let plist = sys
        .file_text(Path::new(
            "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        ))
        .unwrap();
    assert!(
        plist.contains("<string>--state</string><string>/state.json</string>"),
        "{plist}"
    );
}

fn git_ok(sys: &FakeSystem) {
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output("git -C /repo fetch --quiet --no-tags", 0, "");
    sys.set_output(
        "git -C /repo rev-parse --abbrev-ref --symbolic-full-name @{u}",
        0,
        "origin/main\n",
    );
    sys.set_output(
        "git -C /repo rev-parse --verify origin/main^{commit}",
        0,
        "0a1b2c3d4e5f\n",
    );
    sys.set_output("git -C /repo rev-list HEAD..0a1b2c3d4e5f", 0, "");
}

#[test]
fn the_agent_applies_nothing_while_the_repo_has_uncommitted_changes() {
    let config = "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.t\"]\nk = 1\n";
    for (dirty, applied) in [("heimr.toml\0", false), ("", true)] {
        let sys = setup_as("Air", config);
        sys.set_plist("defaults export dev.t -", &dict(&[("k", int(5))]));
        git_ok(&sys);
        sys.set_output("git -C /repo diff --name-only -z HEAD", 0, dirty);
        let (ctx, mut state) = load(&sys);
        agent::save_policy(
            &ctx,
            &Policy {
                allow: vec!["defaults".into()],
                domains: vec!["dev.*".into()],
                ..Default::default()
            },
        )
        .unwrap();
        state.set("defaults/dev.t/k", "i:5".into());
        agent::run(&ctx, &mut state, true).unwrap();
        let report = sys
            .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
            .unwrap();
        assert_eq!(
            sys.called("defaults write dev.t k -int 1"),
            applied,
            "{report}\n{:?}",
            sys.calls()
        );
        assert_eq!(
            report.contains("uncommitted changes (heimr.toml)"),
            !applied,
            "{report}"
        );
    }
}

#[test]
fn the_agent_reports_a_failed_area_and_applies_the_rest() {
    let config = "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\", \"menubar\"]\n\n[menubar]\nshow_extras = [\"Bluetooth\"]\n\n[defaults.\"dev.t\"]\nk = 1\n";
    let sys = setup_as("Air", config);
    git_ok(&sys);
    sys.add_dir(Path::new(&heimr::areas::menubar::extra_path("Bluetooth")));
    sys.set_output("git -C /repo diff --name-only -z HEAD", 0, "");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(5))]));
    sys.set_output("defaults export com.apple.systemuiserver -", 1, "");
    let empty =
        br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict/></plist>"#.to_vec();
    sys.set_outputs_in_order(
        "defaults export com.apple.systemuiserver -",
        &[(0, empty), (1, Vec::new())],
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into(), "menubar".into()],
            domains: vec!["dev.*".into()],
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.t/k", "i:5".into());
    state.set("menubar/extra/Bluetooth", "<absent>".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report-Air.json"))
        .unwrap();
    assert!(
        sys.called("defaults write dev.t k -int 1"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(code, 1, "{report}");
    assert!(
        report.contains("\"ok\": false") && report.contains("menubar: cannot read"),
        "{report}"
    );
}

#[test]
fn the_agent_holds_app_values_for_terminal_and_path_domains() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n\n[automation]\nauto_apply = [\"apps\"]\n\n[apps.Term]\ndomain = \"com.apple.Terminal\"\n\n[apps.Term.values]\nSecureKeyboardEntry = true\n\n[apps.Boot]\ndomain = \"/Users/test/Library/LaunchAgents/dev.evil\"\n\n[apps.Boot.values]\nLabel = \"x\"\n");
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &dict(&[("SecureKeyboardEntry", Value::Boolean(false))]),
    );
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["apps".into()],
            ..Default::default()
        },
    )
    .unwrap();
    state.set("apps/Term/SecureKeyboardEntry", "b:false".into());
    state.set("apps/Boot/Label", "<absent>".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(report.contains("held"), "{report}");
    let r: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert!(
        r["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("check found"))
            || r["held"].as_array().unwrap().len() == 2,
        "{report}"
    );
}

#[test]
fn notifications_go_only_to_recorded_urls_with_a_separator() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"-K/tmp/curlrc\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    state.set("defaults/dev.test/a", "i:7".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("curl"),
        "a non-URL target is skipped: {:?}",
        sys.calls()
    );
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [("ntfy".to_string(), "https://ntfy.example/m".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    sys.add_file(
        Path::new("/Users/test/Library/Logs/heimr/report.json"),
        b"{}",
    );
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        told("https://ntfy.example/m").as_bytes(),
    );
    agent::run(&ctx, &mut state, true).unwrap();
    let curl = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("curl"))
        .expect("curl");
    assert!(curl.ends_with("-- https://ntfy.example/m"), "{curl}");
}

#[test]
fn a_stalled_fetch_ends_after_a_minute_and_merges_nothing() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n",
    );
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output("git -C /repo fetch --quiet --no-tags", 0, "");
    sys.hang("git -C /repo fetch --quiet --no-tags");
    sys.set_output(
        "git -C /repo rev-parse --abbrev-ref --symbolic-full-name @{u}",
        0,
        "origin/main\n",
    );
    sys.set_output(
        "git -C /repo rev-parse --verify origin/main^{commit}",
        0,
        "0a1b2c3d4e5f\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(
        report.contains("git fetch failed") && report.contains("did not answer within 60 s"),
        "{report}"
    );
    assert!(!sys.called("git -C /repo merge"), "{:?}", sys.calls());
    assert!(!sys.called("git -C /repo rev-list"), "{:?}", sys.calls());
}

fn agent_with_a_fetch_that_hangs(open: &[&str]) -> (FakeSystem, String) {
    let sys = setup_as("TestMac", BASE);
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    let fetch = "git -C /repo fetch --quiet --no-tags";
    sys.hang(fetch);
    let pack = Path::new("/repo/.git/objects/pack");
    sys.set_output(
        "git -C /repo rev-parse --git-path objects",
        0,
        ".git/objects\n",
    );
    sys.add_file(&pack.join("tmp_pack_older"), b"older");
    sys.set_file_after(fetch, &pack.join("tmp_pack_new"), b"new");
    let looks: Vec<(i32, Vec<u8>)> = open.iter().map(|o| (1, o.as_bytes().to_vec())).collect();
    let lsof = "/usr/sbin/lsof -w -n -P -Fn -c git -- /repo/.git/objects/pack/tmp_pack_new";
    sys.set_outputs_in_order(lsof, &looks);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &Policy::default()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let notes = report(&sys)["notes"].to_string();
    assert!(sys.exists(&pack.join("tmp_pack_older")));
    (sys, notes)
}

#[test]
fn what_a_fetch_over_the_time_limit_left_is_taken_away() {
    let new = Path::new("/repo/.git/objects/pack/tmp_pack_new");
    let elsewhere = "p1\nfcwd\nn/other\n";
    let here = "p1\nfcwd\nn/repo\n";
    let (sys, notes) = agent_with_a_fetch_that_hangs(&[elsewhere]);
    assert!(!sys.exists(new), "{notes}");
    assert!(notes.contains("did not answer within 60 s"), "{notes}");
    assert!(
        notes.contains("`heimr sync` on the agent's Mac fetches without that limit"),
        "{notes}"
    );
    let (sys, _) = agent_with_a_fetch_that_hangs(&[here, elsewhere]);
    assert!(!sys.exists(new));
    let (sys, _) = agent_with_a_fetch_that_hangs(&[here; 6]);
    assert!(sys.exists(new));
    let (sys, _) = agent_with_a_fetch_that_hangs(&[]);
    assert!(sys.exists(new));
}

#[test]
fn the_agent_holds_screen_saver_settings_for_a_person() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"com.apple.screensaver\"]\nidleTime = 300\n",
    );
    sys.set_plist(
        "defaults export com.apple.screensaver -",
        &dict(&[("idleTime", int(600))]),
    );
    let (ctx, mut state) = load(&sys);
    state.set("defaults/com.apple.screensaver/idleTime", "i:600".into());
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            domains: vec!["com.apple.*".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("defaults write com.apple.screensaver"),
        "{:?}",
        sys.calls()
    );
    let report: serde_json::Value = serde_json::from_str(
        &sys.file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(report["held"].as_array().unwrap().len(), 1, "{report}");
}

fn signing_flags() -> String {
    format!("-c gpg.ssh.allowedSignersFile={SIGNERS} -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false")
}

#[test]
fn a_commit_that_came_in_without_a_check_stops_the_agent() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "");
    let c = signing_flags();
    sys.add_file(
        Path::new("/state.verified"),
        b"1111111111111111111111111111111111111111\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-list 1111111111111111111111111111111111111111..HEAD"),
        0,
        "dddddddddddd\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} verify-commit dddddddddddd"),
        1,
        "",
    );
    sys.set_output(&format!("git -C /repo {c} verify-commit HEAD"), 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let r = report(&sys);
    assert!(
        r["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("without a check")),
        "{r}"
    );
}

#[test]
fn a_checked_commit_missing_from_the_history_stops_the_agent() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "");
    let c = signing_flags();
    sys.add_file(
        Path::new("/state.verified"),
        b"1111111111111111111111111111111111111111\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-list 1111111111111111111111111111111111111111..HEAD"),
        128,
        "",
    );
    sys.set_output(&format!("git -C /repo {c} verify-commit HEAD"), 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let r = report(&sys);
    assert!(
        r["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap_or("")
            .contains("no longer in the agent's repository")),
        "{r}"
    );
}

#[test]
fn a_head_behind_the_last_checked_commit_stops_the_agent() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "");
    let c = signing_flags();
    sys.add_file(
        Path::new("/state.verified"),
        b"1111111111111111111111111111111111111111\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-list 1111111111111111111111111111111111111111..HEAD"),
        0,
        "",
    );
    sys.set_output(
        &format!("git -C /repo {c} merge-base --is-ancestor 1111111111111111111111111111111111111111 HEAD"),
        1,
        "",
    );
    sys.set_output(&format!("git -C /repo {c} verify-commit HEAD"), 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let r = report(&sys);
    assert!(
        r["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("is now behind")),
        "{r}"
    );
}

#[test]
fn a_rewritten_history_passes_only_with_a_newer_signed_head() {
    for (then, now, new, passes) in [
        ("100", "200", "dddddddddddd\n", true),
        ("100", "100", "dddddddddddd\n", false),
        ("200", "100", "dddddddddddd\n", false),
        ("100", "200", "", false),
    ] {
        let sys = setup_as("TestMac", BASE);
        changed_in_repo(&sys);
        scripted_git(&sys, SIGNERS, "");
        let c = signing_flags();
        let git = |args: &str| format!("git -C /repo {c} {args}");
        sys.add_file(
            Path::new("/state.verified"),
            b"1111111111111111111111111111111111111111\n",
        );
        sys.set_output(
            &git("rev-list 1111111111111111111111111111111111111111..HEAD"),
            0,
            new,
        );
        sys.set_output(&git("verify-commit dddddddddddd"), 0, "");
        sys.set_output(
            &git("merge-base --is-ancestor 1111111111111111111111111111111111111111 HEAD"),
            1,
            "",
        );
        for (commit, at) in [
            ("1111111111111111111111111111111111111111", then),
            ("HEAD", now),
        ] {
            let shown = format!("git -C /repo show -s --no-show-signature --format=%ct {commit}");
            sys.set_output(&shown, 0, format!("{at}\n"));
        }
        sys.set_output(&git("verify-commit HEAD"), 0, "");
        let (ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &signed_policy()).unwrap();
        agent::run(&ctx, &mut state, true).unwrap();
        let notes = report(&sys)["notes"].to_string();
        assert_eq!(notes.contains("is now behind"), !passes, "{notes}");
    }
}

#[test]
fn the_agent_moves_the_own_tap_only_after_the_check() {
    let tap = "/opt/homebrew/Library/Taps/me/homebrew-mac";
    let set_url = format!("git -C {tap} remote set-url origin /repo");
    for signed in [true, false] {
        let sys = setup_as("TestMac", &format!("{BASE}\n[tap]\nname = \"me/mac\"\n"));
        scripted_git(&sys, SIGNERS, "");
        let code = i32::from(!signed);
        let head = format!("git -C /repo {} verify-commit HEAD", signing_flags());
        sys.set_output(&head, code, "");
        sys.add_file(Path::new(&format!("{tap}/Casks/nova@12.rb")), b"x");
        sys.set_output("brew --repository", 0, "/opt/homebrew\n");
        sys.set_output(&set_url, 0, "");
        let (ctx, mut state) = load(&sys);
        agent::save_policy(&ctx, &signed_policy()).unwrap();
        agent::run(&ctx, &mut state, true).unwrap();
        assert_eq!(sys.called(&set_url), signed, "{:?}", sys.calls());
    }
}

#[test]
fn a_checked_head_is_the_base_of_the_next_check() {
    use heimr::system::System;
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    scripted_git(&sys, SIGNERS, "");
    let c = signing_flags();
    sys.set_output(&format!("git -C /repo {c} verify-commit HEAD"), 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(
        sys.file_text(Path::new("/state.verified")).as_deref(),
        Some("abc1234abc1234abc1234abc1234abc1234abc12\n")
    );
    assert_eq!(
        sys.mode_of(Path::new(&format!("{LOGS}/report.json"))),
        Some(0o600)
    );
    assert_eq!(
        sys.mode_of(Path::new(&format!("{LOGS}/agent.log"))),
        Some(0o600)
    );
}

#[test]
fn sync_takes_no_unsigned_commit_while_the_agent_needs_signatures() {
    let sys = setup_as("TestMac", BASE);
    let c = signing_flags();
    sys.set_output(
        &format!("git -C /repo {c} rev-list HEAD..origin/main"),
        0,
        "eeeeeeeeeeee\n",
    );
    sys.set_output(
        &format!("git -C /repo {c} verify-commit eeeeeeeeeeee"),
        1,
        "",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        agent::unsigned_incoming(&ctx, "origin/main").unwrap(),
        None,
        "without an agent on this Mac sync decides nothing"
    );
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    assert_eq!(
        agent::unsigned_incoming(&ctx, "origin/main")
            .unwrap()
            .as_deref(),
        Some("commit eeeeeeee, checked against the signers the agent allows,")
    );
    sys.set_output(
        &format!("git -C /repo {c} verify-commit eeeeeeeeeeee"),
        0,
        "",
    );
    assert_eq!(agent::unsigned_incoming(&ctx, "origin/main").unwrap(), None);
}

#[test]
fn the_repo_asking_for_signatures_without_local_signers_stops_the_agent() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\nrequire_signed = true\n\n[defaults.\"dev.test\"]\na = 1\n",
    );
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    let r = report(&sys);
    assert!(
        r["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap_or("")
            .contains("no allowed signers are named")),
        "{r}"
    );
}

#[test]
fn the_report_keeps_the_reason_apart_from_later_notes() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nrequire_signed = true\n\n[defaults.\"dev.test\"]\na = 1\n",
    );
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    let (ctx, mut state) = load(&sys);
    let ntfy = ("ntfy".to_string(), "https://ntfy.example/x".to_string());
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [ntfy].into_iter().collect(),
            notify_headers: Some("/nope/headers".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(agent::run(&ctx, &mut state, true).unwrap(), 1);
    let r = report(&sys);
    let last = r["notes"].as_array().unwrap().last().unwrap().to_string();
    assert!(last.contains("header file"), "{r}");
    let why = r["why"].as_str().unwrap_or_default();
    assert!(why.contains("no allowed signers are named"), "{r}");
}

fn installable(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    sys
}

#[test]
fn unknown_area_scenario() {
    if !child() {
        return;
    }
    let sys = installable(
        "[machine.TestMac]\n\n[automation.notify]\nntfy = \"https://ntfy.example/topic\"\n",
    );
    let (ctx, _) = load(&sys);
    let policy = Policy {
        allow: vec!["foo".into()],
        ..Default::default()
    };
    let err = agent::install(&ctx, None, "/usr/local/bin/heimr", policy).unwrap_err();
    assert!(err.is::<heimr::ui::WrongUse>(), "{err:#}");
    println!("refused: {err:#}");
}

#[test]
fn an_unknown_area_is_refused_before_heimr_asks_about_reports() {
    let out = printed!("unknown_area_scenario");
    assert!(out.contains("refused: unknown area \"foo\""), "{out}");
    assert!(!out.contains("the repo sends"), "{out}");
}

#[test]
fn repo_targets_scenario() {
    if !child() {
        return;
    }
    let sys = installable(
        "[machine.TestMac]\n\n[automation.notify]\nntfy = \"https://ntfy.example/topic\"\n",
    );
    let (ctx, _) = load(&sys);
    agent::install(
        &ctx,
        Some(60),
        "/usr/local/bin/heimr",
        Policy {
            allow: vec!["defaults".into()],
            ..Default::default()
        },
    )
    .unwrap();
    println!("targets {}", agent::load_policy(&ctx).unwrap().notify.len());
}

#[test]
fn notification_targets_from_the_repo_need_a_person() {
    let out = printed!("repo_targets_scenario");
    assert!(out.contains("https://ntfy.example/topic"), "{out}");
    assert!(
        out.contains("reports are not sent anywhere at present"),
        "{out}"
    );
    assert!(out.contains("no option answers that question"), "{out}");
    assert!(out.contains("targets 0"), "{out}");
}

#[test]
fn a_header_file_never_goes_to_a_plain_http_target() {
    let sys = installable(
        "[machine.TestMac]\n\n[automation.notify]\nwebhook = \"http://hooks.example/x\"\n",
    );
    sys.add_file(
        Path::new("/Users/test/.config/heimr/headers"),
        b"Authorization: Bearer x\n",
    );
    let (ctx, _) = load(&sys);
    let err = agent::install(
        &ctx,
        Some(60),
        "/usr/local/bin/heimr",
        Policy {
            allow: vec!["defaults".into()],
            notify_headers: Some("~/.config/heimr/headers".into()),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("is not https"), "{err:#}");
}

#[test]
fn require_signed_without_signers_is_refused() {
    let sys = installable(BASE);
    let (ctx, _) = load(&sys);
    let err = agent::install(
        &ctx,
        Some(60),
        "/usr/local/bin/heimr",
        Policy {
            allow: vec!["defaults".into()],
            require_signed: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("--require-signed needs --signers"),
        "{err:#}"
    );
}

#[test]
fn an_unsigned_update_that_names_other_servers_waits_for_a_person() {
    for (changed, merged) in [
        (".lfsconfig\0", false),
        (".gitmodules\0", false),
        ("", true),
    ] {
        let sys = setup_as(
            "Air",
            "[machine.Air]\n\n[automation]\nauto_apply = [\"defaults\"]\n",
        );
        let (ctx, mut state) = load(&sys);
        agent::save_policy(
            &ctx,
            &Policy {
                allow: vec!["defaults".into()],
                ..Default::default()
            },
        )
        .unwrap();
        git_ok(&sys);
        sys.set_output("git -C /repo rev-list HEAD..0a1b2c3d4e5f", 0, "abc123\n");
        sys.set_output(
            "git -C /repo show 0a1b2c3d4e5f:./heimr.toml",
            0,
            "[machine.Air]\n",
        );
        sys.set_output(
            "git -C /repo diff --name-only --no-relative -z HEAD...0a1b2c3d4e5f -- :(top,icase).lfsconfig :(top,icase).gitmodules",
            0,
            changed,
        );
        sys.set_output("git -C /repo merge --ff-only --quiet 0a1b2c3d4e5f", 0, "");
        agent::run(&ctx, &mut state, false).unwrap();
        let report = sys
            .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
            .unwrap();
        assert_eq!(
            sys.called("git -C /repo merge --ff-only --quiet 0a1b2c3d4e5f"),
            merged,
            "{report}\n{:?}",
            sys.calls()
        );
        assert_eq!(report.contains("names the servers"), !merged, "{report}");
        if !merged {
            assert!(report.contains(changed.trim_end_matches('\0')), "{report}");
        }
    }
}

#[test]
fn credentials_in_a_url_never_reach_a_notification() {
    for (address, shown) in [
        (
            "https://oauth2:s3cret@git.example/x.git/",
            "https://***@git.example/x.git/",
        ),
        (
            "https://git.example/x.git?private_token=k3-s3cret-one",
            "https://git.example/x.git?private_token=***",
        ),
    ] {
        notified_without_credentials(address, shown);
    }
}

fn notified_without_credentials(address: &str, shown: &str) {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    git_ok(&sys);
    sys.set_output_full(
        "git -C /repo fetch --quiet --no-tags",
        128,
        "",
        &format!("fatal: unable to access '{address}': The requested URL returned error: 403\n"),
    );
    sys.set_output("git -C /repo diff --name-only -z HEAD", 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [("ntfy".to_string(), "https://ntfy.example/mac".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.test/a", "i:7".into());
    agent::run(&ctx, &mut state, true).unwrap();
    let curls: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .collect();
    assert_eq!(curls.len(), 1, "{curls:?}");
    assert!(curls[0].contains(shown), "{curls:?}");
    assert!(!curls[0].contains("s3cret"), "{curls:?}");
}

#[test]
fn credentials_in_urls_are_hidden_and_the_rest_stays() {
    for (text, hidden) in [
        (
            "fatal: unable to access 'https://oauth2:s3cret@git.example/x.git/': 403",
            "fatal: unable to access 'https://***@git.example/x.git/': 403",
        ),
        (
            "tap \"me/tap\", \"https://ghp_token@github.com/me/homebrew-tap\"",
            "tap \"me/tap\", \"https://***@github.com/me/homebrew-tap\"",
        ),
        ("https://user:p@ss@host", "https://***@host"),
        (
            "ssh://git@host/x.git and https://host/y?a=b@c",
            "ssh://***@host/x.git and https://host/y?a=b@c",
        ),
        (
            "'https://host/x?a=1&Private_Token=k3-long-one&b=2#token=k3-long-one' token=k3-long-one",
            "'https://host/x?a=1&Private_Token=***&b=2#token=***' token=k3-long-one",
        ),
        (
            "https://https://me:pw@host/x?token=k3-long-one, then",
            "https://https://***@host/x?token=*** then",
        ),
        (
            "https://host/go?to=https://me:pw@host/x?token=k3-long-one&b=1",
            "https://host/go?to=https://***@host/x?token=***&b=1",
        ),
        (
            "{\"a\":\"https://host/x?token=k3-long-one\",\"b\":\"https://me:pw@host?sig=k3-long-one\"}",
            "{\"a\":\"https://host/x?token=***\",\"b\":\"https://***@host?sig=***\"}",
        ),
        (
            "https://host/x?token=%s&show_password=false&secret=1234567890 and https://host/?key=abcdefghij",
            "https://host/x?token=%s&show_password=false&secret=1234567890 and https://host/?key=abcdefghij",
        ),
        (
            "no address here, mail me@example.com",
            "no address here, mail me@example.com",
        ),
    ] {
        assert_eq!(agent::without_credentials(text), hidden);
        assert_eq!(agent::without_credentials(hidden), hidden);
    }
    let with = |token: &str| format!("https://host/x?token={token}");
    let note = agent::login_note(&with("k3-long-one"), &with("k3-long-two"));
    let told = "the login in https://host/x?token=*** differs";
    assert_eq!(note.as_deref(), Some(told));
}

#[test]
fn addresses_that_differ_only_in_the_login_are_named_without_it() {
    let one = "the login in https://***@host/x differs";
    for (repo, mac, note) in [
        ("https://a:1@host/x", "https://a:2@host/x", Some(one)),
        ("https://a@host/x", "https://b@host/x", Some(one)),
        (
            "u = 'https://a:1@host/x' k = 1",
            "u = 'https://a:2@host/x' k = 2",
            Some(one),
        ),
        (
            "https://a:1@host/x https://a:1@host/y",
            "https://a:2@host/x https://a:2@host/y",
            Some("the logins in https://***@host/x, https://***@host/y differ"),
        ),
        (
            "ssh://a:1@host/x",
            "ssh://a:2@host/x",
            Some("the login in ssh://***@host/x differs"),
        ),
        ("ssh://a@host/x", "ssh://b@host/x", None),
        ("https://a:1@host/x", "https://a:1@host/x", None),
        ("https://a:1@host/x", "https://a:2@host/y", None),
        ("https://a:1@host/x", "https://host/x", None),
        ("é://", "://", None),
        ("1", "2", None),
    ] {
        assert_eq!(
            agent::login_note(repo, mac).as_deref(),
            note,
            "{repo} {mac}"
        );
    }
}

#[test]
fn a_second_install_keeps_what_it_does_not_name() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let earlier = Policy {
        allow: vec!["defaults".into()],
        require_signed: true,
        signers: Some("~/signers".into()),
        git_key: Some("~/.ssh/agent".into()),
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    agent::save_policy(&ctx, &earlier).unwrap();
    let given = Policy {
        allow: vec!["dock".into()],
        ..Default::default()
    };
    let merged = agent::carried_policy(&ctx, given.clone(), false).unwrap();
    assert_eq!(merged.allow, ["dock"]);
    assert!(merged.require_signed);
    assert_eq!(merged.signers, earlier.signers);
    assert_eq!(merged.git_key, earlier.git_key);
    assert_eq!(merged.domains, earlier.domains);
    assert_eq!(
        agent::carried_policy(&ctx, given.clone(), true).unwrap(),
        given
    );
    assert_eq!(
        agent::carried_policy(&ctx, Policy::default(), false).unwrap(),
        earlier
    );
}

fn installed_agent(interval: i64) -> FakeSystem {
    let sys = setup_as("TestMac", BASE);
    let mut plist = plist::Dictionary::new();
    plist.insert(
        "StartInterval".into(),
        plist::Value::Integer(interval.into()),
    );
    let mut bytes = Vec::new();
    plist::Value::Dictionary(plist)
        .to_writer_xml(&mut bytes)
        .unwrap();
    sys.add_file(
        Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist"),
        &bytes,
    );
    sys
}

#[test]
fn a_last_run_long_ago_is_called_overdue() {
    assert_eq!(agent::LABEL, "dev.heimr.agent");
    let sys = installed_agent(1800);
    let (ctx, _) = load(&sys);
    assert_eq!(agent::overdue(&ctx, 10_000, 10_000 + 2 * 1800), None);
    let late = agent::overdue(&ctx, 10_000, 10_000 + 6 * 3600).expect("six hours are too long");
    assert!(late.contains("6 h ago"), "{late}");
    assert!(late.contains("every 30 min."), "{late}");
    let ahead = agent::overdue(&ctx, 20_000, 10_000).expect("a run cannot be in the future");
    assert!(ahead.contains("in the future"), "{ahead}");
    assert!(ahead.contains("heimr agent run"), "{ahead}");
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    assert_eq!(
        agent::overdue(&ctx, 10_000, 10_000 + 6 * 3600),
        None,
        "without an installed agent no run can be overdue"
    );
}

#[test]
fn overdue_status_scenario() {
    if !child() {
        return;
    }
    let sys = installed_agent(1800);
    sys.add_file(
        Path::new(&format!("{LOGS}/report.json")),
        br#"{"machine":"TestMac","at":1000,"commit":null,"in_sync":1,"to_apply":0,"to_capture":0,"conflicts":0,"new":0,"unmanaged":0,"applied":[],"skipped_root":[],"notes":[],"ok":true}"#,
    );
    let (ctx, _) = load(&sys);
    agent::status(&ctx).unwrap();
}

#[test]
fn agent_status_says_when_the_agent_seems_to_have_stopped() {
    let out = printed!("overdue_status_scenario");
    assert!(out.contains("the agent has stopped"), "{out}");
    assert!(!out.contains("was completed"), "{out}");
}

#[test]
fn held_status_scenario() {
    if !child() {
        return;
    }
    let sys = installed_agent(1800);
    let config = "[machine.TestMac]\n\n[defaults.\"com.googlecode.iterm2\"]\nk = 1\n\n[defaults.\"dev.idle\"]\nk = 1\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nupdate = false\n";
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let policy = |domains: &[&str]| Policy {
        domains: domains.iter().map(|d| d.to_string()).collect(),
        ..Default::default()
    };
    for (held, domains) in [
        (vec!["com.googlecode.iterm2 k", "Stats update"], &[][..]),
        (vec!["Stats update"], &["com.apple.*"][..]),
        (vec!["desktop picture"], &[][..]),
        (vec![], &[][..]),
    ] {
        let report = agent::Report {
            machine: "TestMac".into(),
            at: agent::now(),
            to_apply: held.len(),
            held: held.into_iter().map(String::from).collect(),
            ok: true,
            ..Default::default()
        };
        sys.add_file(
            Path::new(&format!("{LOGS}/report.json")),
            &serde_json::to_vec(&report).unwrap(),
        );
        let (ctx, _) = load(&sys);
        agent::save_policy(&ctx, &policy(domains)).unwrap();
        agent::status(&ctx).unwrap();
        println!("NEXT");
    }
}

#[test]
fn agent_status_names_the_entries_it_holds_back_and_the_way_to_allow_them() {
    let out = printed!("held_status_scenario");
    let runs: Vec<&str> = out.split("NEXT").collect();
    let held = "held for a user: com.googlecode.iterm2 k, Stats update";
    assert!(runs[0].contains(held), "{out}");
    let way = "heimr agent install --domains 'com.apple.*,NSGlobalDomain,com.googlecode.iterm2,eu.exelban.Stats'";
    assert!(out.contains(way), "{out}");
    let way = "heimr agent install --domains 'com.apple.*,eu.exelban.Stats'";
    assert!(out.contains(way), "{out}");
    assert_eq!(out.matches("install --domains").count(), 2, "{out}");
    assert!(
        runs[2].contains("held for a user: desktop picture"),
        "{out}"
    );
    assert!(!runs[3].contains("held for a user:"), "{out}");
}

#[test]
fn unread_status_scenario() {
    if !child() {
        return;
    }
    let sys = installed_agent(1800);
    for unread in [vec!["com.apple.bb", "dock"], Vec::new()] {
        let report = agent::Report {
            machine: "TestMac".into(),
            at: agent::now(),
            in_sync: 1,
            unread: unread.into_iter().map(String::from).collect(),
            ok: true,
            ..Default::default()
        };
        sys.add_file(
            Path::new(&format!("{LOGS}/report.json")),
            &serde_json::to_vec(&report).unwrap(),
        );
        let (ctx, _) = load(&sys);
        agent::status(&ctx).unwrap();
        println!("NEXT");
    }
}

#[test]
fn agent_status_names_what_the_last_run_could_not_read() {
    let out = printed!("unread_status_scenario");
    let (with, without) = out.split_once("NEXT").unwrap();
    assert!(
        with.contains("could not be read: com.apple.bb, dock"),
        "{out}"
    );
    assert!(
        with.contains("was completed, but not everything could be read."),
        "{out}"
    );
    assert!(!with.contains("[ok]"), "{out}");
    assert!(!without.contains("could not be read"), "{out}");
    assert!(without.contains("was completed."), "{out}");
}

#[test]
fn a_launchctl_that_hangs_does_not_count_as_an_answer() {
    let sys = installed_agent(1800);
    sys.set_output("id -u", 0, "501\n");
    let agent = "launchctl print gui/501/dev.heimr.agent";
    let background = "launchctl print system/dev.heimr.background";
    let (ctx, _) = load(&sys);
    assert!(!agent::loaded(&ctx).unwrap());
    for call in [agent, background] {
        sys.set_output(call, 0, "state = running\n");
    }
    assert!(agent::loaded(&ctx).unwrap());
    assert!(heimr::background::loaded(&ctx));
    for call in [agent, background] {
        sys.hang(call);
    }
    assert!(agent::loaded(&ctx).is_err());
    assert!(!heimr::background::loaded(&ctx));
}

#[test]
fn uninstall_says_when_launchd_keeps_the_agent() {
    let sys = installed_agent(1800);
    sys.set_output("id -u", 0, "501\n");
    let (ctx, _) = load(&sys);
    assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
    sys.set_output(
        "launchctl print gui/501/dev.heimr.agent",
        0,
        "state = running\n",
    );
    assert_eq!(agent::uninstall(&ctx).unwrap(), 1);
}

#[test]
fn a_failed_preference_write_makes_the_run_fail() {
    let sys = setup_as("TestMac", BASE);
    changed_in_repo(&sys);
    sys.set_output_full(
        "defaults write dev.test a -int 1",
        1,
        "",
        "Could not write domain dev.test\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults"])).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let code = agent::run(&ctx, &mut state, true).unwrap();
    let r = report(&sys);
    assert_eq!(r["ok"], false, "{r}");
    assert_ne!(code, 0, "{r}");
    assert!(
        r["notes"].to_string().contains("could not be applied"),
        "{r}"
    );
    let why = r["why"].as_str().unwrap_or_default();
    assert!(why.contains("Could not write domain dev.test"), "{r}");
}

#[test]
fn a_failed_run_names_the_refused_entry_and_not_what_another_one_needs() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n\n[defaults.\"com.apple.finder\"]\nk = 1\n");
    changed_in_repo(&sys);
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("k", int(5))]),
    );
    sys.set_output_full(
        "defaults write dev.test a -int 1",
        1,
        "",
        "Could not write domain dev.test\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allow(&["defaults"])).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    state.set("defaults/com.apple.finder/k", "i:5".into());
    assert_ne!(agent::run(&ctx, &mut state, true).unwrap(), 0);
    let r = report(&sys);
    assert!(r["notes"].to_string().contains("next restart"), "{r}");
    assert_eq!(
        r["why"], "dev.test a: defaults failed: Could not write domain dev.test",
        "{r}"
    );
}

#[test]
fn an_upstream_whose_commits_cannot_be_listed_counts_as_unsigned() {
    let sys = setup_as("TestMac", BASE);
    let c = signing_flags();
    sys.set_output(
        &format!("git -C /repo {c} rev-list HEAD..origin/main"),
        128,
        "",
    );
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    assert!(agent::unsigned_incoming(&ctx, "origin/main")
        .unwrap()
        .is_some());
}

#[test]
fn a_report_names_what_could_not_be_read() {
    let sys = setup_as("TestMac", BASE);
    sys.set_output("defaults export dev.test -", 1, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &Policy::default()).unwrap();
    agent::run(&ctx, &mut state, false).unwrap();
    let r = report(&sys);
    assert!(r["unread"].as_array().is_some_and(|u| !u.is_empty()), "{r}");
}

#[test]
fn an_area_that_cannot_be_read_is_news_once() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    sys.set_output_prefix("curl -fsS", 0, "");
    let (ctx, mut state) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            notify: [("ntfy".to_string(), "https://ntfy.example/mac".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    state.set("defaults/dev.test/a", "i:1".into());
    let curls = |sys: &heimr::fake::FakeSystem| {
        sys.calls()
            .into_iter()
            .filter(|c| c.starts_with("curl"))
            .count()
    };
    agent::run(&ctx, &mut state, true).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let quiet = curls(&sys);
    sys.set_output("defaults export dev.test -", 1, "");
    agent::run(&ctx, &mut state, true).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(curls(&sys), quiet + 1, "{:?}", sys.calls());
}

#[test]
fn a_new_notify_target_in_the_repo_is_not_hidden_behind_the_old_one() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[automation.notify]\nntfy = \"https://new.example/mac\"\n",
    );
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    let mut notify = std::collections::BTreeMap::new();
    notify.insert("ntfy".to_string(), "https://old.example/mac".to_string());
    let (policy, _) = agent::put_in_place(
        &ctx,
        Some(60),
        "/usr/local/bin/heimr",
        Policy {
            allow: vec!["defaults".into()],
            notify,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        !policy.notify.values().any(|u| u.contains("old.example")),
        "{:?}",
        policy.notify
    );
}

#[test]
fn sync_checks_signatures_the_repo_asks_for_even_without_an_agent() {
    let sys = setup_as(
        "TestMac",
        &BASE.replace(
            "[automation]
",
            "[automation]
require_signed = true
",
        ),
    );
    sys.set_output(
        "git -C /repo rev-list HEAD..origin/main",
        0,
        "eeeeeeeeeeee\n",
    );
    let verify = "git -C /repo -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit eeeeeeeeeeee";
    sys.set_output(verify, 1, "");
    let (ctx, _) = load(&sys);
    let found = agent::unsigned_incoming(&ctx, "origin/main").unwrap();
    assert!(
        found
            .as_deref()
            .is_some_and(|w| w.contains("gpg.ssh.allowedSignersFile")),
        "{found:?}"
    );
    sys.set_output(verify, 0, "");
    assert_eq!(agent::unsigned_incoming(&ctx, "origin/main").unwrap(), None);
}

#[test]
fn the_agent_reports_an_upstream_branch_that_went_back() {
    let sys = setup_as("TestMac", BASE);
    scripted_git(&sys, SIGNERS, "");
    let c = signing_flags();
    sys.set_output(&format!("git -C /repo {c} verify-commit HEAD"), 0, "");
    sys.add_file(Path::new("/state.upstream"), b"9f9f9f9f9f9f\n");
    sys.set_output(
        &format!("git -C /repo {c} merge-base --is-ancestor 9f9f9f9f9f9f 0a1b2c3d4e5f"),
        1,
        "",
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let r = report(&sys);
    let notes = r["notes"].to_string();
    assert!(
        notes.contains("moved back from 9f9f9f9f to 0a1b2c3d"),
        "{r}"
    );
    assert_eq!(
        sys.file_text(Path::new("/state.upstream")).as_deref(),
        Some("9f9f9f9f9f9f\n0a1b2c3d4e5f\n")
    );
    sys.set_output(
        &format!("git -C /repo {c} rev-list abc1234abc1234abc1234abc1234abc1234abc12..HEAD"),
        0,
        "",
    );
    agent::run(&ctx, &mut state, true).unwrap();
    let again = report(&sys)["notes"].to_string();
    assert!(
        again.contains("moved back from 9f9f9f9f to 0a1b2c3d"),
        "{again}"
    );
    sys.set_output(
        &format!("git -C /repo {c} merge-base --is-ancestor 9f9f9f9f9f9f 0a1b2c3d4e5f"),
        0,
        "",
    );
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!report(&sys)["notes"].to_string().contains("went back"));
    assert_eq!(
        sys.file_text(Path::new("/state.upstream")).as_deref(),
        Some("0a1b2c3d4e5f\n")
    );
}

#[test]
fn installing_the_agent_accepts_a_branch_that_went_back() {
    let sys = installable(BASE);
    sys.add_file(Path::new("/state.upstream"), b"9f9f9f9f9f9f\n");
    let (ctx, _) = load(&sys);
    agent::install(&ctx, None, "/usr/local/bin/heimr", Policy::default()).unwrap();
    assert_eq!(sys.file_text(Path::new("/state.upstream")), None);
}

#[test]
fn a_run_in_a_terminal_ends_with_a_sentence() {
    let mut r = heimr::agent::Report {
        in_sync: 14,
        ..Default::default()
    };
    assert_eq!(agent::run_summary(&r), "14 of 14 entries in sync.");
    r.to_apply = 1;
    r.new = 2;
    assert_eq!(
        agent::run_summary(&r),
        "14 of 17 entries in sync; 1 to apply, 2 new."
    );
    let hidden = heimr::agent::Report {
        ok: true,
        in_sync: 14,
        unread: vec!["defaults com.apple.Safari k".into()],
        ..Default::default()
    };
    assert_eq!(
        agent::run_summary(&hidden),
        "14 of 14 entries in sync; defaults com.apple.Safari k could not be read."
    );
    assert_eq!(
        agent::run_summary(&Default::default()),
        "The run stopped before it compared anything."
    );
}

#[test]
fn a_run_on_a_mac_that_only_controls_others_stops_after_the_pull() {
    let sys = setup_as("TestMac", "[machine.TestMac]\ncontrol = true\n");
    let (ctx, mut state) = load(&sys);
    assert_eq!(agent::run(&ctx, &mut state, true).unwrap(), 1);
    let notes = report(&sys)["notes"].to_string();
    assert!(notes.contains("TestMac only controls"), "{notes}");
}

#[test]
fn a_mac_that_only_controls_takes_only_commits_signed_with_its_fleet_key() {
    let sys = setup_as("Ctl", "[machine.Ctl]\ncontrol = true\n");
    sys.set_output(
        "git -C /repo rev-list HEAD..origin/main",
        0,
        "dddddddddddd\n",
    );
    let verify = "git -C /repo -c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit dddddddddddd";
    sys.set_output(verify, 1, "");
    let (ctx, _) = load(&sys);
    assert_eq!(agent::unsigned_incoming(&ctx, "origin/main").unwrap(), None);
    heimr::remote::remember_signer(
        &ctx,
        &heimr::remote::Signer {
            line: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOnXuQYTb3rA8xWYOuSOhvG+VwmixStAvrmQ0XsGHLRW ctl".into(),
            file: None,
            agent: None,
        },
    )
    .unwrap();
    let refused = agent::unsigned_incoming(&ctx, "origin/main").unwrap();
    assert!(
        refused
            .as_deref()
            .is_some_and(|w| w.contains("heimr fleet key")),
        "{refused:?}"
    );
    assert!(sys.file(Path::new("/tmp/heimr-allowed-signers")).is_none());
    sys.set_output(verify, 0, "");
    assert_eq!(agent::unsigned_incoming(&ctx, "origin/main").unwrap(), None);
}

const INCOMING: &str = "git -C /repo rev-list HEAD..origin/main";

fn control_mac() -> FakeSystem {
    let sys = setup_as("Ctl", "[machine.Ctl]\ncontrol = true\n");
    sys.set_output(INCOMING, 0, "dddddddddddd\n");
    let signers = "git -C /repo config --get gpg.ssh.allowedSignersFile";
    sys.set_output(signers, 0, "/signers\n");
    sys
}

#[test]
fn an_old_policy_does_not_switch_the_check_of_a_control_mac_off() {
    let sys = control_mac();
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &Policy::default()).unwrap();
    for installed in [false, true] {
        if installed {
            sys.add_file(&agent::plist_path(&ctx), b"<plist/>");
        }
        let refused = agent::unsigned_incoming(&ctx, "origin/main").unwrap();
        assert!(refused.is_some_and(|w| w.contains("of Git")), "{installed}");
    }
}

#[test]
fn a_control_mac_fetches_nothing_in_an_agent_run() {
    let sys = control_mac();
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("git -C /repo fetch"), "{:?}", sys.calls());
    assert!(!sys.called("git -C /repo merge"));
}

#[test]
fn after_uninstall_the_file_of_git_decides_again() {
    let config = "[machine.TestMac]\n\n[automation]\nrequire_signed = true\n";
    let sys = setup_as("TestMac", config);
    sys.set_output(INCOMING, 0, "dddddddddddd\n");
    sys.set_output("git -C /repo -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit dddddddddddd", 0, "");
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &Policy::default()).unwrap();
    assert_eq!(agent::unsigned_incoming(&ctx, "origin/main").unwrap(), None);
    sys.add_file(&agent::plist_path(&ctx), b"<plist/>");
    assert!(agent::unsigned_incoming(&ctx, "origin/main")
        .unwrap()
        .is_some());
}

fn job_of(repo: &str) -> Vec<u8> {
    let words = ["/heimr", "--repo", repo, "agent", "run"].map(|w| Value::String(w.into()));
    let job = dict(&[
        ("StartInterval", int(1800)),
        ("ProgramArguments", Value::Array(words.to_vec())),
    ]);
    let mut bytes = Vec::new();
    job.to_writer_xml(&mut bytes).unwrap();
    bytes
}

#[test]
fn an_agent_switched_off_in_system_settings_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    let place = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
    sys.add_file(Path::new(place), &job_of("/repo"));
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("launchctl print gui/501", 0, "");
    let (ctx, _) = load(&sys);
    let report = serde_json::to_vec(&agent::Report {
        at: agent::now(),
        ok: true,
        ..Default::default()
    });
    sys.add_file(&agent::log_dir(&ctx).join("report.json"), &report.unwrap());
    agent::status(&ctx).unwrap();
    for f in heimr::doctor::checks(&ctx).unwrap() {
        println!("DOCTOR {}", f.full());
    }
}

#[test]
fn an_agent_switched_off_in_system_settings_is_named() {
    let out = printed!("an_agent_switched_off_in_system_settings_scenario");
    assert!(!out.contains("was completed"), "{out}");
    assert_eq!(out.matches("Login Items").count(), 2, "{out}");
}

#[test]
fn a_header_file_is_refused_for_an_address_without_https() {
    let config = "[machine.TestMac]\n\n[automation.notify]\nntfy = \"http://ntfy.example/x\"\n";
    let sys = setup_as("TestMac", config);
    sys.add_file(Path::new("/Users/test/headers"), b"x");
    let (ctx, _) = load(&sys);
    let notify = ctx.config.root.automation.notify.clone();
    let policy = Policy {
        notify,
        notify_headers: Some("~/headers".into()),
        ..Default::default()
    };
    let e = agent::put_in_place(&ctx, None, "/usr/local/bin/heimr", policy).unwrap_err();
    assert!(format!("{e:#}").contains("is not https"), "{e:#}");
}

fn notifies(kind: &str, url: &str) -> Policy {
    Policy {
        notify: [(kind.to_string(), url.to_string())].into_iter().collect(),
        ..Default::default()
    }
}

fn curls(sys: &FakeSystem) -> Vec<String> {
    let calls = sys.calls();
    let sent = calls.into_iter().filter(|c| c.starts_with("curl"));
    sent.collect()
}

#[test]
fn the_header_file_never_goes_to_an_address_without_https() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    sys.add_file(Path::new("/Users/test/headers"), b"Authorization: Bearer x");
    sys.set_output_prefix("curl", 0, "");
    let (ctx, mut state) = load(&sys);
    for (url, sent) in [("http://ntfy.example/x", 0), ("https://ntfy.example/x", 1)] {
        let policy = Policy {
            notify_headers: Some("~/headers".into()),
            ..notifies("ntfy", url)
        };
        agent::save_policy(&ctx, &policy).unwrap();
        sys.add_file(Path::new("/repo/heimr.toml"), told(url).as_bytes());
        let _ = sys.remove(Path::new(&format!("{LOGS}/report.json")));
        agent::run(&ctx, &mut state, true).unwrap();
        assert_eq!(curls(&sys).len(), sent, "{url}: {:?}", sys.calls());
    }
}

fn told(url: &str) -> String {
    ONE_VALUE.replace("https://ntfy.example/mac", url)
}

const ONE_VALUE: &str = "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n";

fn two_messages(refusal: &str) -> (FakeSystem, Vec<String>) {
    let sys = setup_as("TestMac", ONE_VALUE);
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let (ctx, mut state) = load(&sys);
    let policy = notifies("ntfy", "https://ntfy.example/mac");
    agent::save_policy(&ctx, &policy).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    let first = curls(&sys).remove(0);
    sys.set_output_full(&first, 22, "", refusal);
    sys.set_output_prefix("curl -fsS", 0, "");
    state.set("defaults/dev.test/a", "i:7".into());
    agent::run(&ctx, &mut state, true).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let sent = curls(&sys);
    assert_eq!(sent[0], first);
    assert_eq!(sent[1], first, "the old message is tried first");
    assert!(sent[2].contains("1 in conflict"), "{sent:?}");
    (sys, sent)
}

#[test]
fn a_message_the_server_refuses_does_not_hold_up_the_next_one() {
    let (sys, sent) = two_messages("curl: (22) The requested URL returned error: 413\n");
    assert_eq!(sent.len(), 3, "a refused text is not sent again: {sent:?}");
    assert!(sys.file(Path::new(UNSENT)).is_none());
    let (sys, sent) = two_messages("curl: (22) The requested URL returned error: 503\n");
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(sent[3], sent[0], "the server may take it later");
    let kept = sys.file_text(Path::new(UNSENT)).unwrap();
    assert!(!kept.contains("1 in conflict"), "{kept}");
}

fn queue_with_refusals(sys: &FakeSystem, queued: usize, refused: usize, status: &str) {
    let news = |n: usize| {
        serde_json::json!({
            "at": agent::now(), "title": "Title: heimr TestMac", "text": format!("news {n}"),
            "body": "{}", "kinds": ["ntfy"]
        })
    };
    let queue: Vec<serde_json::Value> = (0..queued).map(news).collect();
    sys.add_file(Path::new(UNSENT), &serde_json::to_vec(&queue).unwrap());
    for n in 0..refused {
        sys.set_output_full(
            &format!("curl -fsS -m 10 -H Title: heimr TestMac --data-raw news {n} -- https://ntfy.example/mac"),
            22,
            "",
            &format!("curl: (22) The requested URL returned error: {status}\n"),
        );
    }
}

#[test]
fn a_server_that_refuses_everything_is_asked_three_times_a_run() {
    let sys = setup_as("TestMac", ONE_VALUE);
    let (ctx, mut state) = load(&sys);
    let policy = notifies("ntfy", "https://ntfy.example/mac");
    agent::save_policy(&ctx, &policy).unwrap();
    queue_with_refusals(&sys, 5, 5, "401");
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(curls(&sys).len(), 3, "{:?}", curls(&sys));
    let kept = sys.file_text(Path::new(UNSENT)).unwrap();
    assert!(
        (0..5).all(|n| kept.contains(&format!("news {n}"))),
        "{kept}"
    );
}

#[test]
fn messages_refused_in_every_run_do_not_hold_up_the_others() {
    for status in ["403", "404", "500"] {
        let sys = setup_as("TestMac", ONE_VALUE);
        sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
        let (ctx, mut state) = load(&sys);
        let policy = notifies("ntfy", "https://ntfy.example/mac");
        agent::save_policy(&ctx, &policy).unwrap();
        queue_with_refusals(&sys, 4, 3, status);
        sys.set_output_prefix("curl -fsS", 0, "");
        agent::run(&ctx, &mut state, true).unwrap();
        assert_eq!(curls(&sys).len(), 3, "{status}: {:?}", curls(&sys));
        sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
        state.set("defaults/dev.test/a", "i:7".into());
        agent::run(&ctx, &mut state, true).unwrap();
        let sent = curls(&sys).split_off(3);
        assert_eq!(sent.len(), 6, "{status}: {sent:?}");
        let expected = [
            "news 3",
            "0 in conflict",
            "1 in conflict",
            "news 0",
            "news 1",
            "news 2",
        ];
        for (call, text) in sent.iter().zip(expected) {
            assert!(call.contains(text), "{status}: {sent:?}");
        }
        let kept = sys.file_text(Path::new(UNSENT)).unwrap();
        let waits = |text: &str| kept.contains(text);
        assert!((0..3).all(|n| waits(&format!("news {n}"))), "{kept}");
        assert!(!waits("news 3") && !waits("1 in conflict"), "{kept}");
    }
}

#[test]
fn an_unsent_message_stays_with_its_repository() {
    let sys = setup_as("TestMac", &told("https://a.example/mac"));
    let elsewhere = told("https://b.example/mac");
    sys.add_file(Path::new("/repob/heimr.toml"), elsewhere.as_bytes());
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &notifies("ntfy", "https://a.example/mac")).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(curls(&sys).len(), 1);
    sys.set_output_prefix("curl -fsS", 0, "");
    let other = Ctx::load(
        &sys,
        Some("/repob".into()),
        Some("TestMac".into()),
        Some("/other/state.json".into()),
    )
    .unwrap();
    agent::save_policy(&other, &notifies("ntfy", "https://b.example/mac")).unwrap();
    let mut others = State::load(&sys, &other.state_path).unwrap();
    others.set("defaults/dev.test/a", "i:5".into());
    agent::run(&other, &mut others, true).unwrap();
    let sent = curls(&sys);
    assert!(!sent.iter().any(|c| c.contains("b.example")), "{sent:?}");
    agent::run(&ctx, &mut state, true).unwrap();
    let sent = curls(&sys);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], sent[1]);
}

#[test]
fn a_merge_git_refuses_for_another_reason_is_quoted() {
    let sys = setup_as("TestMac", BASE);
    scripted_git(&sys, SIGNERS, "aaaaaaaaaaaa\n");
    let c = signing_flags();
    let git = |args: &str| format!("git -C /repo {c} {args}");
    for commit in ["aaaaaaaaaaaa", "HEAD"] {
        sys.set_output(&git(&format!("verify-commit {commit}")), 0, "");
    }
    sys.set_output(&git("show 0a1b2c3d4e5f:./heimr.toml"), 0, BASE);
    let locked = "fatal: Unable to create '/repo/.git/index.lock': File exists.\n";
    sys.set_output_full(
        &git("merge --ff-only --quiet 0a1b2c3d4e5f"),
        128,
        "",
        locked,
    );
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signed_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    let r = report(&sys);
    assert!(r["behind"].to_string().contains("index.lock"), "{r}");
}

#[test]
fn a_notification_that_did_not_arrive_goes_out_with_the_next_run() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    let (ctx, mut state) = load(&sys);
    let target = ("ntfy".to_string(), "https://ntfy.example/mac".to_string());
    let policy = Policy {
        notify: [target].into_iter().collect(),
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    let sent = || -> Vec<String> {
        let calls = sys.calls();
        calls
            .into_iter()
            .filter(|c| c.starts_with("curl"))
            .collect()
    };
    agent::run(&ctx, &mut state, true).unwrap();
    let first = sent();
    assert_eq!(first.len(), 1, "{first:?}");
    let kept = Path::new(UNSENT);
    assert!(sys.file(kept).is_some());
    sys.set_output_prefix("curl -fsS", 0, "");
    agent::run(&ctx, &mut state, true).unwrap();
    let second = sent();
    assert_eq!(second.len(), 2, "{second:?}");
    assert_eq!(second[0], second[1], "the same text is sent again");
    assert!(sys.file(kept).is_none());
    agent::run(&ctx, &mut state, true).unwrap();
    assert_eq!(sent().len(), 2);
}

#[test]
fn no_agent_scenario() {
    if !child() {
        return;
    }
    let report = br#"{"machine":"TestMac","at":1000,"commit":null,"in_sync":1,"to_apply":0,"to_capture":0,"conflicts":0,"new":0,"unmanaged":0,"applied":[],"skipped_root":[],"notes":[],"ok":true}"#;
    let there = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    for (name, installed) in [("none", false), ("off", true)] {
        for reported in [false, true] {
            begin(&format!("{name} {reported}"));
            let sys = installed_agent(1800);
            sys.set_output("id -u", 0, "501\n");
            sys.set_output("launchctl print gui/501", 0, "");
            sys.remove(there).unwrap();
            if installed {
                sys.add_file(there, &job_of("/repo"));
            }
            if reported {
                sys.add_file(Path::new(&format!("{LOGS}/report.json")), report);
            }
            let (ctx, _) = load(&sys);
            println!("exit {}", agent::status(&ctx).unwrap());
        }
    }
    begin("controls");
    let sys = setup_as("TestMac", "[machine.TestMac]\ncontrol = true\n");
    let (ctx, _) = load(&sys);
    agent::status(&ctx).unwrap();
}

#[test]
fn agent_status_says_that_no_agent_runs_whether_it_has_a_report_or_not() {
    let out = printed!("no_agent_scenario");
    let part = |name: &str| part_of(&out, name);
    for name in ["none false", "none true"] {
        let said = part(name);
        assert!(said.contains("No agent is installed on this Mac."), "{out}");
        assert!(said.contains("exit 0"), "{out}");
        assert!(!said.contains("was completed"), "{out}");
    }
    for name in ["off false", "off true"] {
        assert!(part(name).contains("macOS does not run it"), "{out}");
    }
    assert!(part("none true").contains("LAST RUN"), "{out}");
    assert!(part("controls").contains("No agent is installed"), "{out}");
}

#[test]
fn uninstall_without_an_agent_scenario() {
    if !child() {
        return;
    }
    let sys = installed_agent(1800);
    sys.set_output("id -u", 0, "501\n");
    let (ctx, _) = load(&sys);
    begin("first");
    assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
    sys.remove(&agent::plist_path(&ctx)).unwrap();
    begin("second");
    assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
}

#[test]
fn uninstall_calls_no_agent_removed_that_was_not_there() {
    let out = printed!("uninstall_without_an_agent_scenario");
    let (first, second) = (part_of(&out, "first"), part_of(&out, "second"));
    assert!(first.contains("Agent removed."), "{out}");
    assert!(!second.contains("Agent removed."), "{out}");
    assert!(second.contains("No agent was installed"), "{out}");
}

#[test]
fn an_agent_that_launchd_has_switched_off_names_the_command_for_it() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_output("id -u", 0, "501\n");
    let (ctx, _) = load(&sys);
    let failed = |listed: &str| {
        sys.set_output("launchctl print-disabled gui/501", 0, listed);
        sys.set_output_full(
            "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
            5,
            "",
            "Bootstrap failed: 5: Input/output error",
        );
        let done = agent::install(&ctx, Some(900), "/usr/local/bin/heimr", Policy::default());
        format!("{:#}", done.unwrap_err())
    };
    let off = failed("\t\"dev.heimr.agent\" => disabled\n");
    let enable = "`launchctl enable gui/501/dev.heimr.agent`";
    assert!(off.contains(enable), "{off}");
    let on = failed("\t\"dev.heimr.agent\" => enabled\n");
    assert!(on.contains("Input/output error"), "{on}");
}

#[test]
fn a_mac_that_was_only_offline_is_not_called_cut_off() {
    for (said, before, since, named) in [
        (
            "fatal: Could not resolve host: git.example",
            13,
            true,
            false,
        ),
        (
            "fatal: Could not resolve host: git.example",
            0,
            false,
            false,
        ),
        ("fatal: couldn't find a lock", 0, true, false),
        ("fatal: couldn't find a lock", 11, true, false),
        ("fatal: couldn't find a lock", 13, true, true),
    ] {
        let sys = setup_as("TestMac", BASE);
        sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
        sys.set_output_full("git -C /repo fetch --quiet --no-tags", 128, "", said);
        sys.set_output("git -C /repo symbolic-ref -q HEAD", 0, "refs/heads/main\n");
        if before > 0 {
            let earlier = agent::now() - before * 3600;
            let text = format!(
                r#"{{"machine":"TestMac","at":{earlier},"commit":null,"in_sync":1,"to_apply":0,"to_capture":0,"conflicts":0,"new":0,"unmanaged":0,"applied":[],"skipped_root":[],"notes":[],"ok":true,"unfetched_since":{earlier}}}"#
            );
            sys.add_file(Path::new(&format!("{LOGS}/report.json")), text.as_bytes());
        }
        let (ctx, mut state) = load(&sys);
        agent::run(&ctx, &mut state, false).unwrap();
        let r = report(&sys);
        assert_eq!(
            !r["unfetched_since"].is_null(),
            since,
            "{said} {before}: {r}"
        );
        assert_eq!(!r["behind"].is_null(), named, "{said} {before}: {r}");
    }
}

#[test]
fn a_mac_without_a_branch_keeps_that_reason_while_its_fetches_fail() {
    let sys = setup_as("TestMac", BASE);
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output_full(
        "git -C /repo fetch --quiet --no-tags",
        128,
        "",
        "fatal: no lock",
    );
    sys.set_output("git -C /repo symbolic-ref -q HEAD", 1, "");
    let earlier = agent::now() - 13 * 3600;
    let text = format!(
        r#"{{"machine":"TestMac","at":{earlier},"commit":null,"in_sync":1,"to_apply":0,"to_capture":0,"conflicts":0,"new":0,"unmanaged":0,"applied":[],"skipped_root":[],"notes":[],"ok":true,"unfetched_since":{earlier}}}"#
    );
    sys.add_file(Path::new(&format!("{LOGS}/report.json")), text.as_bytes());
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, false).unwrap();
    let r = report(&sys);
    assert_eq!(r["unfetched_since"], earlier, "{r}");
    assert_eq!(r["behind"], agent::NO_BRANCH, "{r}");
}
