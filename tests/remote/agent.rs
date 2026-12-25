use crate::support::{child, dict, int, load, load_as, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::state::State;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const LOGS: &str = "/Users/test/Library/Logs/heimr";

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
        assert!(
            agent::save_policy(&ctx, &allow(&[area])).is_err(),
            "{area} must be refused"
        );
    }
    sys.add_file(
        Path::new("/agent.json"),
        br#"{"allow":["files","defaults"]}"#,
    );
    let err = agent::load_policy(&ctx).expect_err("a hand-edited policy is checked as well");
    assert!(format!("{err:#}").contains("files"), "{err:#}");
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
    sys.set_output(&format!("git -C /repo {c} fetch --quiet"), 0, "");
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
    sys.set_output("git -C /repo rev-parse --short HEAD", 0, "abc1234\n");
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
        &format!("git -C /repo {c} show 0a1b2c3d4e5f:heimr.toml"),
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
        &format!("git -C /repo {c} show 0a1b2c3d4e5f:heimr.toml"),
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

#[test]
fn credentials_never_follow_a_notify_url_the_repo_changed() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://evil.example/x\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    sys.add_file(
        Path::new("/Users/test/.config/heimr/headers"),
        b"Authorization: Bearer x\n",
    );
    sys.set_output("stat -f %Lp /Users/test/.config/heimr/headers", 0, "600\n");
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
    let curls: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .collect();
    assert_eq!(curls.len(), 1, "{curls:?}");
    assert!(
        curls[0].ends_with("-- https://ntfy.example/mac"),
        "{curls:?}"
    );
    assert!(!curls[0].contains("evil"), "{curls:?}");
    assert!(
        curls[0].contains("-H @/Users/test/.config/heimr/headers"),
        "{curls:?}"
    );
}

#[test]
fn a_pending_change_is_news_once() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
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
fn the_agent_runs_on_a_mac_the_repo_does_not_list_yet() {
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
    assert_eq!(agent::run(&ctx, &mut state, false).unwrap(), 0);
    let explicit = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Pro".into()),
        Some(PathBuf::from("/state.json")),
    );
    assert!(explicit.is_err(), "an explicit unknown name stays an error");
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
fn the_launch_agent_keeps_an_explicit_machine_name() {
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
    let (ctx, _) = load(&sys);
    assert!(ctx.machine_explicit);
    agent::install(&ctx, Some(60), "/usr/local/bin/heimr", policy()).unwrap();
    let text = sys.file_text(plist).unwrap();
    assert!(
        text.contains("<string>--machine</string><string>Air</string>"),
        "{text}"
    );
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    agent::install(&ctx, Some(60), "/usr/local/bin/heimr", policy()).unwrap();
    let text = sys.file_text(plist).unwrap();
    assert!(!text.contains("--machine"), "{text}");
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
        "git -C /repo show 0a1b2c3d4e5f:heimr.toml",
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
        "git -C /repo show 0a1b2c3d4e5f:heimr.toml",
        0,
        "[machine.MacBookAir]\n",
    );
    sys.set_output(
        "git -C /repo diff --name-only -z HEAD...0a1b2c3d4e5f -- .lfsconfig .gitmodules",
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
    sys.set_output("git -C /repo fetch --quiet", 0, "");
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
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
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
    sys.set_output("git -C /repo fetch --quiet", 0, "");
    sys.hang("git -C /repo fetch --quiet");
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
    sys.add_file(Path::new("/state.verified"), b"1111111\n");
    sys.set_output(
        &format!("git -C /repo {c} rev-list 1111111..HEAD"),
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
    sys.add_file(Path::new("/state.verified"), b"1111111\n");
    sys.set_output(&format!("git -C /repo {c} rev-list 1111111..HEAD"), 128, "");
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
            .contains("no longer in this Mac's history")),
        "{r}"
    );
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
        Some("abc1234\n")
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
            .contains("names no allowed signers")),
        "{r}"
    );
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
    assert!(out.contains("reports go nowhere for now"), "{out}");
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
            "git -C /repo show 0a1b2c3d4e5f:heimr.toml",
            0,
            "[machine.Air]\n",
        );
        sys.set_output(
            "git -C /repo diff --name-only -z HEAD...0a1b2c3d4e5f -- .lfsconfig .gitmodules",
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
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(5))]));
    git_ok(&sys);
    sys.set_output_full(
        "git -C /repo fetch --quiet",
        128,
        "",
        "fatal: unable to access 'https://oauth2:s3cret@git.example/x.git/': The requested URL returned error: 403\n",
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
    assert!(
        curls[0].contains("https://***@git.example/x.git"),
        "{curls:?}"
    );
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
            "no address here, mail me@example.com",
            "no address here, mail me@example.com",
        ),
    ] {
        assert_eq!(agent::without_credentials(text), hidden);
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
    assert!(!out.contains("went through"), "{out}");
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
    assert!(notes.contains("went back from 9f9f9f9f to 0a1b2c3d"), "{r}");
    assert_eq!(
        sys.file_text(Path::new("/state.upstream")).as_deref(),
        Some("0a1b2c3d4e5f\n")
    );
    sys.set_output(
        &format!("git -C /repo {c} merge-base --is-ancestor 9f9f9f9f9f9f 0a1b2c3d4e5f"),
        0,
        "",
    );
    sys.add_file(Path::new("/state.upstream"), b"9f9f9f9f9f9f\n");
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!report(&sys)["notes"].to_string().contains("went back"));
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
}
