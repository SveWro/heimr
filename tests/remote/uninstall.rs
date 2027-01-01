use super::control::{git, PROBE, PROBE_PRINT};
use crate::support::{child, printed};
use heimr::agent;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::remote;
use heimr::system::System;
use heimr::uninstall::{program, run_as, Steps, Wanted};
use std::path::{Path, PathBuf};

const HOME: &str = "/Users/test";
const REPO: &str = "/Users/test/.config/heimr/repo";
const SECOND: &str = "/Users/test/work";
const SHARED: &str = "/Users/test/Library/Application Support/heimr";
const LOGS: &str = "/Users/test/Library/Logs/heimr";
const EXE: &str = "/opt/homebrew/Cellar/heimr/0.4.0/bin/heimr";
const CONFIG: &str = "[machine.TestMac]\n";
const PLIST: &str = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
const KEYS: &str = "/Users/test/.ssh/authorized_keys";

const YES: Steps = Steps {
    dry_run: false,
    yes: true,
    keys: false,
    program: false,
};

const STATE: &[u8] = b"{\"entries\": {}}";
const SIGNERS: &[u8] = b"release0 namespaces=\"git\" ssh-ed25519 AAAA\n";

fn permission() -> String {
    serde_json::json!({"mode": "read", "keys": [PROBE]}).to_string()
}

fn at(path: &str) -> &Path {
    Path::new(path)
}

fn state_of(sys: &FakeSystem, repo: &str) -> PathBuf {
    Ctx::with_default_state(sys, repo.into(), "TestMac")
        .unwrap()
        .state_path
}

fn beside(sys: &FakeSystem, repo: &str, name: &str) -> PathBuf {
    let state = state_of(sys, repo);
    let stem = state.file_stem().unwrap().to_string_lossy().into_owned();
    let mark = stem.strip_prefix("state").unwrap().to_string();
    let (stem, rest) = name.split_once('.').unwrap_or((name, ""));
    let dot = if rest.is_empty() { "" } else { "." };
    state.with_file_name(format!("{stem}{mark}{dot}{rest}"))
}

fn own_key(sys: &FakeSystem, path: &Path, comment: &str) {
    let blob = PROBE.rsplit_once(' ').unwrap().0;
    sys.add_file(path, b"private");
    let public = PathBuf::from(format!("{}.pub", path.display()));
    sys.add_file(&public, format!("{blob} {comment}\n").as_bytes());
}

const REPORTS: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g heimr report TestMac\n";

fn another_report_key(sys: &FakeSystem) {
    sys.add_file(&beside(sys, REPO, "remote-key.pub"), REPORTS.as_bytes());
}

fn job(repo: &str, state: &Path) -> Vec<u8> {
    let state = state.to_string_lossy();
    let words = [EXE, "--repo", repo, "--state", &state, "agent", "run"];
    let array: String = words.map(|w| format!("<string>{w}</string>")).concat();
    format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>dev.heimr.agent</string><key>ProgramArguments</key><array>{array}</array></dict></plist>").into_bytes()
}

fn door(repo: &str, state: &Path) -> String {
    let blob = PROBE.rsplit_once(' ').unwrap().0;
    format!(
        "restrict,command=\"{EXE} --repo {repo} --state '{}' remote serve\" {blob} air",
        state.display()
    )
}

fn with_notes(sys: &FakeSystem, repo: &str) {
    sys.add_file(&at(repo).join("heimr.toml"), CONFIG.as_bytes());
    for (name, text) in [
        ("state.json", "{}"),
        ("state.lock", ""),
        ("state.secrets", "sealed"),
        ("state.undo/1/run.json", "{}"),
        ("agent.json", "{}"),
        ("fleet.json", "{}"),
        ("direct-door.lock", ""),
    ] {
        sys.add_file(&beside(sys, repo, name), text.as_bytes());
    }
}

fn git_in(repo: &str, args: &str) -> String {
    git(args).replace("/repo", repo)
}

fn mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.set_output("id -u", 0, "501\n");
    with_notes(&sys, REPO);
    sys.add_file(
        &at(SHARED).join("release-signers"),
        b"heimr ssh-ed25519 AAAA\n",
    );
    sys.add_file(&at(LOGS).join("agent.log"), b"hello\n");
    own_key(
        &sys,
        &beside(&sys, REPO, "remote-key"),
        "heimr report TestMac",
    );
    own_key(
        &sys,
        &beside(&sys, REPO, "agent-git-key"),
        "heimr agent TestMac",
    );
    sys
}

fn wanted() -> Wanted {
    Wanted {
        machine: Some("TestMac".into()),
        ..Wanted::default()
    }
}

fn for_repo(repo: &str) -> Wanted {
    Wanted {
        repo: Some(repo.into()),
        ..wanted()
    }
}

fn everything() -> Wanted {
    Wanted {
        all: true,
        ..wanted()
    }
}

fn go(sys: &FakeSystem, wanted: &Wanted, steps: Steps) -> i32 {
    run_as(sys, wanted, steps, at(EXE)).unwrap()
}

fn left(sys: &FakeSystem) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for folder in [SHARED, LOGS] {
        let files = sys.list_files(at(folder)).unwrap_or_default();
        all.extend(files.iter().map(|p| p.to_string_lossy().into_owned()));
    }
    all
}

fn trashed(sys: &FakeSystem) -> String {
    let calls = sys.calls();
    let to_trash = calls.iter().filter(|c| c.starts_with("/usr/bin/trash"));
    to_trash.cloned().collect::<Vec<_>>().join("\n")
}

#[test]
fn everything_heimr_noted_goes_and_the_repository_and_the_keys_stay() {
    let sys = mac();
    assert_eq!(go(&sys, &wanted(), YES), 0);
    let left = left(&sys);
    assert_eq!(left.len(), 4, "{left:?}");
    assert!(left.iter().all(|f| f.contains("-key-")), "{left:?}");
    assert!(sys.exists(&at(REPO).join("heimr.toml")));
    let trash = trashed(&sys);
    for gone in ["state-", ".undo", "agent-", "release-signers", "agent.log"] {
        assert!(trash.contains(gone), "{gone}: {trash}");
    }
}

#[test]
fn what_heimr_noted_about_secrets_is_deleted_and_never_reaches_the_trash() {
    let sys = mac();
    let secrets = beside(&sys, REPO, "state.secrets");
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &wanted(), keys), 0);
    assert_eq!(left(&sys), Vec::<String>::new());
    assert!(sys.called(&format!("remove {}", secrets.display())));
    let trash = trashed(&sys);
    assert!(!trash.contains(".secrets"), "{trash}");
    assert!(!trash.contains("-key-"), "{trash}");
}

#[test]
fn a_look_and_a_missing_yes_change_nothing() {
    let look = Steps {
        dry_run: true,
        ..Steps::default()
    };
    for (steps, code) in [(look, 0), (Steps::default(), 2)] {
        let sys = mac();
        let before = left(&sys);
        assert_eq!(go(&sys, &wanted(), steps), code);
        assert_eq!(left(&sys), before);
        let calls = sys.calls();
        let changes = |c: &&String| {
            c.starts_with("remove ") || c.starts_with("/usr/bin/trash") || c.contains("bootout")
        };
        assert_eq!(calls.iter().find(changes), None);
    }
}

#[test]
fn the_keys_get_a_question_of_their_own() {
    for (answer, there) in [("n", true), ("y", false)] {
        let sys = mac();
        sys.set_answers(&["y", answer]);
        let here = Wanted {
            interactive: true,
            ..wanted()
        };
        assert_eq!(go(&sys, &here, Steps::default()), 0);
        assert_eq!(sys.questions().len(), 2, "{:?}", sys.questions());
        for name in ["remote-key", "agent-git-key", "agent-git-key.pub"] {
            assert_eq!(sys.exists(&beside(&sys, REPO, name)), there, "{name}");
        }
    }
}

#[test]
fn a_key_heimr_cannot_prove_and_one_that_signs_commits_stay() {
    let sys = mac();
    another_report_key(&sys);
    let own = beside(&sys, REPO, "agent-git-key");
    own_key(&sys, &own, "me@mac");
    let fleet = at(HOME).join(".ssh/heimr-fleet");
    own_key(&sys, &fleet, "heimr fleet TestMac");
    sys.set_output(
        &git_in(REPO, "config --get-all user.signingkey"),
        0,
        "~/.ssh/heimr-fleet.pub\n",
    );
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &wanted(), keys), 0);
    assert!(sys.exists(&own) && sys.exists(&fleet));
    assert!(!sys.exists(&beside(&sys, REPO, "remote-key")));
    assert!(!trashed(&sys).contains("agent-git-key"));
}

#[test]
fn a_key_that_signs_in_another_repository_or_for_all_of_them_stays() {
    for command in [
        git_in(SECOND, "config --get-all user.signingkey"),
        "git config --global --get-all user.signingkey".to_string(),
    ] {
        let sys = two();
        another_report_key(&sys);
        let own = beside(&sys, REPO, "agent-git-key");
        sys.set_output(&command, 0, format!("/other\n{}\n", own.display()));
        let keys = Steps { keys: true, ..YES };
        assert_eq!(go(&sys, &for_repo(REPO), keys), 0);
        assert!(sys.exists(&own), "{command}");
        assert!(!sys.exists(&beside(&sys, REPO, "remote-key")));
    }
}

#[test]
fn the_fleet_key_goes_when_no_commit_is_signed_with_it() {
    let sys = mac();
    let fleet = at(HOME).join(".ssh/heimr-fleet");
    own_key(&sys, &fleet, "heimr fleet TestMac");
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &wanted(), keys), 0);
    assert!(!sys.exists(&fleet));
}

fn with_a_door(sys: &FakeSystem, repo: &str) -> String {
    let line = door(repo, &state_of(sys, repo));
    let record = serde_json::json!({"lines": [{"line": line}]});
    let path = beside(sys, repo, "remote-direct.json");
    sys.add_file(&path, record.to_string().as_bytes());
    line
}

fn controlled_mac() -> FakeSystem {
    let sys = mac();
    let state = state_of(&sys, REPO);
    sys.add_file(at(PLIST), &job(REPO, &state));
    let grant = serde_json::json!({"mode": "manage", "keys": [PROBE], "poll": 0, "granted": 0});
    let path = beside(&sys, REPO, "remote.json");
    sys.add_file(&path, grant.to_string().as_bytes());
    let line = with_a_door(&sys, REPO);
    sys.add_file(
        at(KEYS),
        format!("# mine\n{line}\nssh-ed25519 AAAA me\n").as_bytes(),
    );
    sys
}

#[test]
fn the_agent_the_permission_and_the_line_for_ssh_go_first() {
    let sys = controlled_mac();
    let grant = beside(&sys, REPO, "remote.json");
    let hook = at(REPO).join(".git/hooks/pre-commit");
    sys.add_file(&hook, b"#!/bin/sh\nHEIMR_HOOK=1\n");
    assert_eq!(go(&sys, &wanted(), YES), 0);
    assert!(!sys.exists(&grant) && !sys.exists(&hook));
    assert_eq!(
        sys.file_text(at(KEYS)).unwrap(),
        "# mine\nssh-ed25519 AAAA me\n"
    );
    let calls = sys.calls();
    let place = |start: &str| calls.iter().position(|c| c.starts_with(start));
    let grant = place(&format!("remove {}", grant.display())).unwrap();
    let bootout = place("launchctl bootout gui/501/dev.heimr.agent").unwrap();
    assert!(grant < bootout);
    assert!(bootout < place("/usr/bin/trash").unwrap());
}

#[test]
fn while_the_agent_stays_its_notes_stay_and_the_second_run_finishes() {
    let sys = controlled_mac();
    let print = "launchctl print gui/501/dev.heimr.agent";
    sys.set_output(print, 0, "state = running\n");
    assert_eq!(go(&sys, &wanted(), YES), 1);
    assert_eq!(trashed(&sys), "");
    assert!(sys.exists(&state_of(&sys, REPO)));
    sys.set_output(print, 113, "");
    assert_eq!(go(&sys, &wanted(), YES), 0);
    assert!(!sys.exists(&state_of(&sys, REPO)));
}

#[test]
fn a_line_heimr_cannot_take_out_stops_it_before_the_record_goes() {
    let sys = controlled_mac();
    let record = beside(&sys, REPO, "remote-direct.json");
    let text = sys.file_text(at(KEYS)).unwrap();
    sys.add_symlink(at(KEYS), text.as_bytes());
    assert_eq!(go(&sys, &wanted(), YES), 1);
    assert!(sys.exists(&record));
    assert_eq!(trashed(&sys), "");
}

#[test]
fn a_run_that_broke_off_is_finished_by_the_next_one() {
    for steps in [YES, Steps { keys: true, ..YES }] {
        let sys = two();
        sys.set_output_prefix("/usr/bin/trash", 1, "");
        assert!(run_as(&sys, &everything(), steps, at(EXE)).is_err());
        assert!(sys.exists(&at(SHARED).join("projects.json")));
        sys.set_output_prefix("/usr/bin/trash", 0, "");
        assert!(run_as(&sys, &everything(), steps, at(EXE)).is_err());
        let sys = copied(&sys);
        assert_eq!(go(&sys, &everything(), steps), 0);
        let left = left(&sys);
        assert!(left.iter().all(|f| f.contains("-key-")), "{left:?}");
        assert_eq!(left.is_empty(), steps.keys);
    }
}

fn copied(sys: &FakeSystem) -> FakeSystem {
    let new = FakeSystem::new("TestMac");
    new.set_output("id -u", 0, "501\n");
    for file in sys.list_files(at(HOME)).unwrap() {
        let path = at(HOME).join(file);
        new.add_file(&path, &sys.read(&path).unwrap().unwrap());
    }
    new
}

fn two() -> FakeSystem {
    let sys = mac();
    with_notes(&sys, SECOND);
    own_key(
        &sys,
        &beside(&sys, SECOND, "remote-key"),
        "heimr report TestMac",
    );
    let logs = beside(&sys, SECOND, "agent.log");
    sys.add_file(&at(LOGS).join(logs.file_name().unwrap()), b"second\n");
    let list = serde_json::json!({"projects": {"home": REPO, "work": SECOND}});
    let path = at(SHARED).join("projects.json");
    sys.add_file(&path, list.to_string().as_bytes());
    sys
}

#[test]
fn one_of_several_goes_alone_and_the_shared_files_stay() {
    let sys = two();
    let err = run_as(&sys, &wanted(), YES, at(EXE)).unwrap_err();
    let err = format!("{err:#}");
    assert!(
        err.contains("--all-projects") && err.contains("work in ~/work"),
        "{err}"
    );
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &for_repo(SECOND), keys), 0);
    for name in [
        "state.json",
        "state.secrets",
        "remote-key",
        "direct-door.lock",
    ] {
        assert!(!sys.exists(&beside(&sys, SECOND, name)), "{name}");
        assert!(sys.exists(&beside(&sys, REPO, name)), "{name}");
    }
    assert!(sys.exists(&at(SHARED).join("release-signers")));
    assert_eq!(
        sys.file_text(&at(LOGS).join("agent.log")).unwrap(),
        "hello\n"
    );
    let list = sys.file_text(&at(SHARED).join("projects.json")).unwrap();
    assert!(list.contains("home") && !list.contains("work"), "{list}");
    assert_eq!(go(&sys, &wanted(), keys), 0);
    assert_eq!(left(&sys), Vec::<String>::new());
}

#[test]
fn a_state_file_of_ones_own_takes_only_its_neighbours_along() {
    for (state, grant) in [
        ("/own/state.db", "/own/remote.db"),
        ("/own/mine.json", "/own/remote.json"),
    ] {
        let sys = mac();
        for path in [
            state,
            grant,
            "/own/release-signers",
            "/own/fleet.lock",
            "/own/letter.json",
            "/own/state.json.old",
        ] {
            sys.add_file(at(path), b"{}");
        }
        sys.add_file(at(state), STATE);
        sys.add_file(at(grant), permission().as_bytes());
        sys.add_file(at("/own/release-signers"), SIGNERS);
        let own = Wanted {
            state: Some(state.into()),
            ..wanted()
        };
        assert_eq!(go(&sys, &own, YES), 0);
        for gone in [state, grant, "/own/release-signers", "/own/fleet.lock"] {
            assert!(!sys.exists(at(gone)), "{state}: {gone}");
        }
        assert!(sys.exists(at("/own/letter.json")) && sys.exists(at("/own/state.json.old")));
    }
}

fn with_state(repo: &str, state: &Path) -> Wanted {
    Wanted {
        state: Some(state.into()),
        ..for_repo(repo)
    }
}

#[test]
fn a_repository_with_a_state_file_of_its_own_leaves_the_logs_of_the_others() {
    let sys = mac();
    sys.add_file(&at(SECOND).join("heimr.toml"), CONFIG.as_bytes());
    sys.add_file(at("/own/state.json"), STATE);
    let own = with_state(SECOND, at("/own/state.json"));
    assert_eq!(go(&sys, &own, YES), 0);
    assert!(!sys.exists(at("/own/state.json")));
    assert_eq!(
        sys.file_text(&at(LOGS).join("agent.log")).as_deref(),
        Some("hello\n")
    );
}

#[test]
fn the_notes_of_another_repository_are_never_taken() {
    let listed = two();
    let agent = known_only_by("agent");
    let door = known_only_by("door");
    for (sys, state) in [
        (&listed, state_of(&listed, REPO)),
        (&agent, "/own/state.json".into()),
        (&door, "/own/state.json".into()),
    ] {
        let before = left(sys);
        for steps in [
            YES,
            Steps {
                dry_run: true,
                ..Steps::default()
            },
        ] {
            let err = run_as(sys, &with_state(SECOND, &state), steps, at(EXE)).unwrap_err();
            let err = format!("{err:#}");
            assert!(err.contains("in ~/.config/heimr/repo, so nothing"), "{err}");
        }
        assert_eq!(left(sys), before);
        assert_eq!(trashed(sys), "");
        assert_eq!(go(sys, &with_state(REPO, &state), YES), 0);
        assert!(!sys.exists(&state));
    }
    assert!(listed.exists(&state_of(&listed, SECOND)));
}

fn known_only_by(kind: &str) -> FakeSystem {
    let sys = mac();
    with_notes(&sys, SECOND);
    let state = at("/own/state.json");
    sys.add_file(state, STATE);
    if kind == "agent" {
        sys.add_file(at(PLIST), &job(REPO, state));
        return sys;
    }
    let record = serde_json::json!({"lines": [{"line": door(REPO, state)}]});
    let path = beside(&sys, REPO, "remote-direct.json");
    sys.add_file(&path, record.to_string().as_bytes());
    sys
}

#[test]
fn doubt_scenario() {
    if !child() {
        return;
    }
    let look = Steps {
        dry_run: true,
        ..Steps::default()
    };
    let odd = at(SHARED).join("state-0a1b2c3d.json");
    let sys = two();
    sys.add_file(&odd, b"{}");
    sys.add_file(at("/own/state.json"), STATE);
    for (state, state_by_the_shell) in [
        (odd.clone(), false),
        ("/own/state.json".into(), true),
        ("/own/state.json".into(), false),
        (state_of(&sys, SECOND), true),
    ] {
        let wanted = Wanted {
            state_by_the_shell,
            ..with_state(SECOND, &state)
        };
        println!("== exit {}", go(&sys, &wanted, look));
    }
}

#[test]
fn notes_heimr_cannot_place_are_pointed_out() {
    let out = printed!("doubt_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let doubt = "cannot determine which repository";
    assert_eq!(out.matches(doubt).count(), 2, "{out}");
    assert!(out.contains("state-0a1b2c3d.json belongs to"), "{out}");
    assert!(out.contains("/own/state.json belongs to"), "{out}");
}

#[test]
fn missing_yes_scenario() {
    if child() {
        let keys = Steps {
            keys: true,
            ..Steps::default()
        };
        assert_eq!(go(&two(), &everything(), keys), 2);
    }
}

#[test]
fn the_command_uninstall_suggests_has_each_flag_once() {
    let out = printed!("missing_yes_scenario");
    assert!(
        out.contains("heimr uninstall --all-projects --keys --yes"),
        "{out}"
    );
    assert!(!out.contains("--yes --yes"), "{out}");
}

#[test]
fn all_projects_go_together() {
    let sys = two();
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &everything(), keys), 0);
    assert_eq!(left(&sys), Vec::<String>::new());
}

#[test]
fn a_repository_known_only_by_its_line_for_ssh_is_not_forgotten() {
    let sys = mac();
    with_notes(&sys, SECOND);
    let line = with_a_door(&sys, SECOND);
    sys.add_file(at(KEYS), format!("{line}\n").as_bytes());
    assert!(run_as(&sys, &wanted(), YES, at(EXE)).is_err());
    assert_eq!(go(&sys, &everything(), YES), 0);
    assert_eq!(sys.file_text(at(KEYS)).unwrap(), "");
}

#[test]
fn from_inside_another_repository_the_usual_one_still_counts() {
    let sys = mac();
    with_notes(&sys, SECOND);
    assert_eq!(go(&sys, &for_repo(SECOND), YES), 0);
    assert!(sys.exists(&state_of(&sys, REPO)));
    assert!(!sys.exists(&state_of(&sys, SECOND)));
}

#[test]
fn another_heimr_at_work_is_waited_for_and_nothing_goes() {
    let sys = mac();
    let before = left(&sys);
    sys.hold_lock(&beside(&sys, REPO, "state.lock"));
    assert!(run_as(&sys, &wanted(), YES, at(EXE)).is_err());
    assert_eq!(left(&sys), before);
}

#[test]
fn a_repository_nobody_knows_is_an_error() {
    let sys = mac();
    let err = run_as(&sys, &for_repo("/nowhere"), YES, at(EXE)).unwrap_err();
    assert!(format!("{err:#}").contains("/nowhere"), "{err:#}");
    assert_eq!(trashed(&sys), "");
}

#[test]
fn the_program_goes_the_way_it_came() {
    let sys = FakeSystem::new("TestMac");
    let cargo = sys.cargo_home().join("bin/heimr");
    sys.add_file(&cargo, b"heimr");
    let copy = at(HOME).join(".local/bin/heimr");
    sys.add_file(&copy, b"heimr");
    let find = |exe: &Path| program::installed(&sys, exe).command(at(HOME));
    assert_eq!(find(at(EXE)).unwrap(), "brew uninstall heimr");
    assert_eq!(find(&cargo).unwrap(), "rm ~/.cargo/bin/heimr");
    assert_eq!(find(&copy), None);
    assert_eq!(find(at("/tmp/heimr")), None);
    sys.add_file(&copy.with_file_name(".heimr-copied"), b"copied");
    assert_eq!(
        find(&copy).unwrap(),
        "rm ~/.local/bin/heimr ~/.local/bin/.heimr-copied"
    );
    let listed = r#"{"installs": {"heimr 9.9.9 (registry+https://github.com/rust-lang/crates.io-index)": {"bins": ["heimr"]}}}"#;
    sys.add_file(&sys.cargo_home().join(".crates2.json"), listed.as_bytes());
    assert_eq!(find(&cargo).unwrap(), "cargo uninstall heimr");
}

#[test]
fn the_program_goes_last_and_only_when_asked_for() {
    let brew = "brew uninstall heimr";
    let sys = mac();
    sys.set_output(brew, 0, "");
    assert_eq!(go(&sys, &wanted(), YES), 0);
    assert!(!sys.called(brew));
    let sys = mac();
    sys.set_output(brew, 0, "");
    let program = Steps {
        program: true,
        ..YES
    };
    assert_eq!(go(&sys, &wanted(), program), 0);
    let calls = sys.calls();
    let trash = calls.iter().rposition(|c| c.starts_with("/usr/bin/trash"));
    assert!(trash.unwrap() < calls.iter().position(|c| c.contains(brew)).unwrap());
    assert_eq!(go(&sys, &wanted(), program), 0);
}

#[test]
fn a_program_that_could_not_be_removed_is_no_success() {
    let sys = mac();
    let refusal = "Error: Refusing to uninstall heimr\n";
    sys.set_output_full("brew uninstall heimr", 1, "", refusal);
    let program = Steps {
        program: true,
        ..YES
    };
    let err = run_as(&sys, &wanted(), program, at(EXE)).unwrap_err();
    let err = format!("{err:#}");
    assert!(err.contains("Refusing to uninstall heimr"), "{err}");
}

#[test]
fn the_program_stays_while_another_repository_needs_it() {
    let sys = two();
    let before = left(&sys);
    let program = Steps {
        program: true,
        ..YES
    };
    assert_eq!(go(&sys, &for_repo(SECOND), program), 2);
    let odd = run_as(&mac(), &wanted(), program, at("/tmp/heimr")).unwrap();
    assert_eq!(odd, 2);
    assert_eq!(left(&sys), before);
}

#[test]
fn shown_scenario() {
    if !child() {
        return;
    }
    let sys = controlled_mac();
    let repo = |args: &str| git_in(REPO, args);
    sys.set_output(&repo("rev-parse --is-inside-work-tree"), 0, "true\n");
    sys.add_dir(&at(REPO).join(".git"));
    sys.set_output(&repo("remote"), 0, "origin\n");
    let status = repo("status --porcelain --untracked-files=all");
    sys.set_output(&status, 0, " M heimr.toml\n?? new\n");
    let ahead = repo("rev-list --branches HEAD --not --remotes");
    sys.set_output(&ahead, 0, "aaaa\n");
    let hook = at(REPO).join(".git/hooks/pre-commit");
    sys.add_file(&hook, b"#!/bin/sh\nheimr check --staged\n");
    let fleet = serde_json::json!({"trusted": {"Air": "x"}});
    let path = beside(&sys, REPO, "fleet.json");
    sys.add_file(&path, fleet.to_string().as_bytes());
    let look = Steps {
        dry_run: true,
        ..Steps::default()
    };
    println!("exit {}", go(&sys, &wanted(), look));
    sys.add_file(at("/own/state.json"), STATE);
    let policy = b"{\"allow\": [], \"require_signed\": false}";
    sys.add_file(at("/own/agent.json"), policy);
    sys.add_file(at("/own/letter.json"), b"{}");
    sys.add_file(&at(SHARED).join("state-0a1b2c3d.json"), b"{}");
    let own = Wanted {
        state: Some("/own/state.json".into()),
        ..wanted()
    };
    println!("exit {}", go(&sys, &own, look));
    let link = "/Users/test/link";
    sys.add_link(at(link), at(REPO));
    sys.add_file(&at(link).join("heimr.toml"), CONFIG.as_bytes());
    let linked = Wanted {
        repo: Some(link.into()),
        ..own
    };
    println!("exit {}", go(&sys, &linked, look));
}

#[test]
fn an_offer_and_an_uninstall_scenario() {
    if !child() {
        return;
    }
    for dry_run in [true, false] {
        let sys = controlled_mac();
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g heimr agent Air";
        let fleet = serde_json::json!({"offered_keys": {"Air": [key]}});
        let path = beside(&sys, REPO, "fleet.json");
        sys.add_file(&path, fleet.to_string().as_bytes());
        let steps = Steps {
            dry_run,
            yes: true,
            ..Steps::default()
        };
        println!("exit {}", go(&sys, &wanted(), steps));
    }
}

#[test]
fn an_uninstall_names_a_mac_with_an_offered_key() {
    let out = printed!("an_offer_and_an_uninstall_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "heimr notes a deploy key for Air, and it may still be on the Git host; `heimr fleet remove Air` removes it";
    assert_eq!(flat.matches(way).count(), 2, "{out}");
}

#[test]
fn a_repository_with_two_state_files_is_named_once() {
    let out = printed!("shown_scenario");
    let runs = out.matches("exit 0").count();
    assert_eq!(runs, 3, "{out}");
    for once in [
        "the repository remains in",
        "a pre-commit hook heimr did not install that calls heimr",
    ] {
        assert_eq!(out.matches(once).count(), runs, "{once}: {out}");
    }
}

#[test]
fn the_list_names_what_goes_what_stays_and_the_work_nobody_else_has() {
    let out = printed!("shown_scenario");
    for part in [
        "the agent, ~/Library/LaunchAgents/dev.heimr.agent.plist",
        "the permission for other Macs, mode manage",
        "1 line for direct requests in ~/.ssh/authorized_keys",
        "to the Trash",
        "opens the repository for the agent",
        "heimr fleet remove Air",
        "2 files not committed, 1 commit not pushed",
        "~/.config/heimr/repo",
        "brew uninstall heimr",
        "a pre-commit hook heimr did not install that calls heimr",
        "Nothing was changed",
        "agent.json, state.json in /own",
        "the notes include those of 1 repository whose folder heimr does not know",
        "exit 0",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    assert!(!out.contains("cannot confirm that it made"), "{out}");
}

#[test]
fn the_job_of_the_agent_is_recognised() {
    let sys = controlled_mac();
    let ctx = Ctx::with_default_state(&sys, REPO.into(), "TestMac").unwrap();
    assert!(matches!(
        agent::owner(&ctx, at(PLIST)),
        Some(agent::Owner::Here)
    ));
    assert!(remote::load_grant(&ctx).unwrap().is_some());
}

#[test]
fn stray_key_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let stray = at(SHARED).join("agent-git-key-0a1b2c3d");
    own_key(&sys, &stray, "heimr agent Elsewhere");
    let report = at(SHARED).join("remote-key-0a1b2c3d");
    own_key(&sys, &report, "heimr report Elsewhere");
    let keys = Steps { keys: true, ..YES };
    println!("exit {}", go(&sys, &wanted(), keys));
    println!("there {}", sys.exists(&stray) || sys.exists(&report));
}

#[test]
fn the_deploy_key_of_an_unknown_repository_is_named_too() {
    let out = printed!("stray_key_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains("exit 0 there false"), "{out}");
    let half =
        "its public half may still be a deploy key on the Git host; if it is and no other Mac uses the key as well, delete";
    assert_eq!(out.matches(half).count(), 2, "{out}");
    assert!(out.contains("delete \"heimr agent TestMac\""), "{out}");
    assert!(
        out.contains(&format!(
            "delete \"heimr agent Elsewhere\" with the fingerprint {PROBE_PRINT} in the settings of its repository, which heimr does not know on this Mac"
        )),
        "{out}"
    );
}

#[test]
fn a_damaged_list_of_projects_stops_it_with_the_way_out() {
    let sys = mac();
    let list = at(SHARED).join("projects.json");
    sys.add_file(&list, b"{\"projects\": {");
    let before = left(&sys);
    let e = run_as(&sys, &wanted(), YES, at(EXE)).unwrap_err();
    assert!(format!("{e:#}").contains("move this file to the Trash"));
    assert_eq!(left(&sys), before);
    sys.remove(&list).unwrap();
    assert_eq!(go(&sys, &wanted(), YES), 0);
}

#[test]
fn removed_section_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let other = b"[machine.Other]\n";
    sys.add_file(&at(REPO).join("heimr.toml"), other);
    let look = Steps {
        dry_run: true,
        ..Steps::default()
    };
    println!("exit {}", go(&sys, &Wanted::default(), look));
}

#[test]
fn a_mac_whose_section_is_gone_already_is_not_told_to_add_one() {
    let out = printed!("removed_section_scenario");
    assert!(out.contains("exit 0"), "{out}");
    assert!(out.contains("to the Trash"), "{out}");
    assert!(!out.contains("section in heimr.toml"), "{out}");
}

const POLL: &str = "/Users/test/Library/LaunchAgents/dev.heimr.poll.plist";

#[test]
fn the_agent_of_another_repository_stays_when_one_goes() {
    let sys = two();
    sys.add_file(at(PLIST), &job(SECOND, &state_of(&sys, SECOND)));
    sys.add_file(at(POLL), &job(REPO, &state_of(&sys, REPO)));
    sys.set_output("launchctl print gui/501/dev.heimr.agent", 0, "running\n");
    assert_eq!(go(&sys, &for_repo(REPO), YES), 0);
    assert!(sys.exists(at(PLIST)));
    assert!(!sys.exists(at(POLL)));
    assert!(!sys.called("launchctl bootout gui/501/dev.heimr.agent"));
    assert!(sys.called("launchctl bootout gui/501/dev.heimr.poll"));
}

fn two_strangers() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.set_output("id -u", 0, "501\n");
    for repo in [SECOND, "/Users/test/third"] {
        with_notes(&sys, repo);
        own_key(
            &sys,
            &beside(&sys, repo, "agent-git-key"),
            "heimr agent TestMac",
        );
    }
    sys
}

#[test]
fn a_named_repository_leaves_the_notes_of_one_heimr_does_not_know() {
    let keys = Steps { keys: true, ..YES };
    for (gone, stays) in [(SECOND, "/Users/test/third"), ("/Users/test/third", SECOND)] {
        let sys = two_strangers();
        assert_eq!(go(&sys, &for_repo(gone), keys), 0);
        for name in ["state.json", "state.secrets", "fleet.json", "agent-git-key"] {
            assert!(!sys.exists(&beside(&sys, gone, name)), "{name}");
            assert!(sys.exists(&beside(&sys, stays, name)), "{name}");
        }
        assert_eq!(go(&sys, &for_repo(stays), keys), 0);
        assert_eq!(left(&sys), Vec::<String>::new());
    }
}

#[test]
fn all_projects_wait_for_the_lock_of_an_unknown_repository() {
    let sys = mac();
    with_notes(&sys, SECOND);
    let before = left(&sys);
    sys.hold_lock(&beside(&sys, SECOND, "state.lock"));
    assert!(run_as(&sys, &everything(), YES, at(EXE)).is_err());
    assert_eq!(left(&sys), before);
}

#[test]
fn named_by_the_shell_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.set_output("id -u", 0, "501\n");
    sys.add_file(&at(REPO).join("heimr.toml"), CONFIG.as_bytes());
    with_notes(&sys, SECOND);
    sys.add_file(at(PLIST), &job(SECOND, &state_of(&sys, SECOND)));
    std::env::set_var("HEIMR_REPO", REPO);
    let code = heimr::uninstall::run(&sys, &wanted(), YES).unwrap();
    println!("exit {code} there {}", sys.exists(at(PLIST)));
}

#[test]
fn a_repository_named_by_the_shell_is_the_only_one_that_goes() {
    let out = printed!("named_by_the_shell_scenario");
    assert!(out.contains("exit 0 there true"), "{out}");
    assert!(
        out.contains("left on this Mac for this repository"),
        "{out}"
    );
}

fn contents(sys: &FakeSystem, repo: &str) -> Vec<PathBuf> {
    sys.list_files(at(repo)).unwrap_or_default()
}

#[test]
fn a_repository_among_the_notes_or_the_logs_stays() {
    for place in ["config", "mine/config", "state-0a1b2c3d.undo", "my.lock"] {
        for folder in [SHARED, LOGS] {
            let repo = format!("{folder}/{place}");
            let sys = mac();
            with_notes(&sys, &repo);
            sys.add_file(&at(&repo).join("files/home/.x"), b"x\n");
            let before = contents(&sys, &repo);
            assert_eq!(before.len(), 2, "{before:?}");
            for wanted in [for_repo(&repo), everything()] {
                assert_eq!(go(&sys, &wanted, YES), 0);
                assert_eq!(contents(&sys, &repo), before, "{repo}");
            }
            assert!(!sys.exists(&state_of(&sys, &repo)));
        }
    }
}

#[test]
fn a_repository_without_its_config_stays_among_the_logs() {
    let sys = mac();
    let repo = format!("{LOGS}/fleet/config");
    with_notes(&sys, &repo);
    sys.remove(&at(&repo).join("heimr.toml")).unwrap();
    let kept = at(&repo).join("files/home/.x");
    sys.add_file(&kept, b"x\n");
    let wanted = Wanted {
        all: true,
        ..for_repo(&repo)
    };
    assert_eq!(go(&sys, &wanted, YES), 0);
    assert!(sys.exists(&kept));
    assert!(!sys.exists(&state_of(&sys, &repo)));
}

#[test]
fn a_repository_heimr_does_not_know_stays_too() {
    for (folder, place) in [
        (SHARED, "config"),
        (SHARED, "fleet"),
        (LOGS, "config"),
        (LOGS, "fleet/config"),
    ] {
        let sys = mac();
        let kept = at(folder).join(place).join("heimr.toml");
        sys.add_file(&kept, CONFIG.as_bytes());
        sys.add_dir_link(&at(folder).join("linked"), at("/elsewhere"));
        sys.add_file(at("/elsewhere/heimr.toml"), CONFIG.as_bytes());
        assert_eq!(go(&sys, &everything(), YES), 0);
        assert!(sys.exists(&kept));
        assert!(!trashed(&sys).contains("linked"), "{}", trashed(&sys));
        assert!(!sys.exists(&state_of(&sys, REPO)));
    }
}

#[test]
fn a_repository_that_is_the_folder_of_the_notes_loses_only_the_notes() {
    let sys = FakeSystem::new("TestMac");
    sys.set_output("id -u", 0, "501\n");
    let own = [
        "heimr.toml",
        "flake.lock",
        "notes.json",
        "notes-20261226.md",
        "fleet-20261226.md",
        "files/home/.x",
    ];
    for name in own {
        sys.add_file(&at(SHARED).join(name), CONFIG.as_bytes());
    }
    with_notes(&sys, SHARED);
    sys.add_file(&at(SHARED).join("release-signers"), SIGNERS);
    assert_eq!(go(&sys, &for_repo(SHARED), YES), 0);
    let mut left = contents(&sys, SHARED);
    left.sort();
    let mut own = own.map(PathBuf::from);
    own.sort();
    assert_eq!(left, own);
    assert!(!sys.calls().iter().any(|c| c.contains("20261226.lock")));
}

#[test]
fn a_record_beside_a_state_file_of_another_name_goes_too() {
    let sys = mac();
    let record = at(SHARED).join("work.undo");
    for name in [
        "00000001.json",
        "taken.json",
        "taken-commits.json",
        "steps.json",
    ] {
        sys.add_file(&record.join(name), b"{}");
    }
    let mine = at(SHARED).join("drafts.undo/letter.txt");
    sys.add_file(&mine, b"x\n");
    sys.add_file(&at(SHARED).join("drafts.undo/00000001.json"), b"{}");
    assert_eq!(go(&sys, &everything(), YES), 0);
    assert!(!sys.exists(&record));
    assert!(sys.exists(&mine));
}

const APART: &str = "/Users/test/Library/Application Support/heimr/air";

fn with_a_state_apart() -> FakeSystem {
    let sys = mac();
    sys.add_file(&at(APART).join("state.json"), STATE);
    for name in [
        "state.lock",
        "state.secrets",
        "state.undo/00000001.json",
        "agent.json",
        ".state.json.heimr-1-1",
    ] {
        sys.add_file(&at(APART).join(name), b"{}");
    }
    own_key(&sys, &at(APART).join("remote-key"), "heimr report TestMac");
    sys
}

#[test]
fn a_state_in_a_folder_of_its_own_among_the_notes_goes_too() {
    for wanted in [
        with_state(REPO, &at(APART).join("state.json")),
        everything(),
        wanted(),
    ] {
        let sys = with_a_state_apart();
        assert_eq!(go(&sys, &wanted, YES), 0);
        let left = contents(&sys, APART);
        assert_eq!(left, ["remote-key", "remote-key.pub"].map(PathBuf::from));
        let trash = trashed(&sys);
        assert!(trash.contains("air/state.undo"), "{trash}");
        assert!(!trash.contains(".secrets"), "{trash}");
        assert!(sys.called(&format!("/bin/rmdir {APART}")));

        let sys = with_a_state_apart();
        assert_eq!(go(&sys, &wanted, Steps { keys: true, ..YES }), 0);
        assert_eq!(contents(&sys, APART), Vec::<PathBuf>::new());
    }
}

#[test]
fn a_named_repository_leaves_a_state_apart_that_may_be_of_another() {
    let sys = with_a_state_apart();
    let before = contents(&sys, APART);
    assert_eq!(go(&sys, &for_repo(REPO), YES), 0);
    assert_eq!(contents(&sys, APART), before);
}

#[test]
fn a_heimr_at_work_on_a_state_apart_is_waited_for() {
    let sys = with_a_state_apart();
    sys.hold_lock(&at(APART).join("state.lock"));
    let before = left(&sys);
    run_as(&sys, &everything(), YES, at(EXE)).unwrap_err();
    assert_eq!(left(&sys), before);
}

#[test]
fn a_folder_with_more_than_a_state_stays_whole() {
    for more in ["letter.txt", "heimr.toml", "state.undo/heimr.toml"] {
        let sys = with_a_state_apart();
        sys.add_file(&at(APART).join(more), b"x\n");
        let before = contents(&sys, APART);
        assert_eq!(go(&sys, &everything(), YES), 0);
        assert_eq!(contents(&sys, APART), before, "{more}");
    }
    let sys = mac();
    sys.add_file(at("/elsewhere/state.json"), STATE);
    sys.add_dir_link(at(APART), at("/elsewhere"));
    assert_eq!(go(&sys, &everything(), YES), 0);
    assert!(sys.exists(at("/elsewhere/state.json")));
}

#[test]
fn state_apart_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    sys.set_output("id -u", 0, "501\n");
    sys.add_file(&at(REPO).join("heimr.toml"), CONFIG.as_bytes());
    sys.add_file(&at(APART).join("state.json"), STATE);
    go(&sys, &wanted(), YES);
}

#[test]
fn a_state_apart_is_named_and_never_said_to_be_nothing() {
    let out = printed!("state_apart_scenario");
    assert!(!out.contains("nothing of heimr is left"), "{out}");
    assert!(!out.contains("cannot confirm that it made"), "{out}");
    assert!(out.contains("state.json in ~/Library/Application Support/heimr/air"));
    assert!(
        out.contains("the notes include those of 1 repository"),
        "{out}"
    );
}

#[test]
fn unknown_folder_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.add_file(&at(SHARED).join("config/heimr.toml"), CONFIG.as_bytes());
    go(&sys, &wanted(), YES);
}

#[test]
fn a_folder_heimr_did_not_make_is_named() {
    let out = printed!("unknown_folder_scenario");
    let said = "the folder ~/Library/Application Support/heimr/config remains";
    assert!(out.contains(said), "{out}");
}

#[test]
fn files_of_ones_own_beside_a_state_file_stay() {
    for state in ["/own/state.json", "/own/mine.json"] {
        for there in [true, false] {
            let sys = mac();
            let names = [
                "remote.json",
                "remote-direct.json",
                "agent.json",
                "fleet.json",
                "rollout.json",
                "unsent.json",
                "agent.tmp",
                "fleet.tmp",
                "allowed-signers",
                "release-signers",
                "release-signers.tmp",
            ];
            for name in names {
                sys.add_file(&at("/own").join(name), b"{\"mine\": 1}");
            }
            if there {
                sys.add_file(at(state), STATE);
            }
            let own = with_state(REPO, at(state));
            assert_eq!(go(&sys, &own, YES), 0);
            assert!(!sys.exists(at(state)));
            for name in names {
                assert!(sys.exists(&at("/own").join(name)), "{state} {name}");
            }
        }
    }
}

#[test]
fn foreign_files_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.add_file(at("/own/state.json"), STATE);
    sys.add_file(at("/own/remote.json"), b"{\"mine\": 1}");
    go(&sys, &with_state(REPO, at("/own/state.json")), YES);
}

#[test]
fn files_heimr_does_not_recognise_are_named() {
    let out = printed!("foreign_files_scenario");
    assert!(
        out.contains("remote.json in /own remains, because heimr cannot confirm"),
        "{out}"
    );
    assert!(!out.contains("permission for other Macs"), "{out}");
}

#[test]
fn a_permission_beside_a_missing_state_file_still_ends() {
    let sys = mac();
    let grant = at("/own/remote.json");
    sys.add_file(grant, permission().as_bytes());
    let own = with_state(REPO, at("/own/state.json"));
    assert_eq!(go(&sys, &own, YES), 0);
    assert!(!sys.exists(grant));
}

#[test]
fn suggested_commands_scenario() {
    if !child() {
        return;
    }
    let sys = two();
    go(&sys, &for_repo(SECOND), YES);
    let program = Steps {
        program: true,
        ..YES
    };
    run_as(&two(), &everything(), program, at("/tmp/heimr")).unwrap();
}

#[test]
fn the_commands_uninstall_suggests_work_afterwards() {
    let out = printed!("suggested_commands_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let keys = "heimr --repo /Users/test/work uninstall --keys";
    assert!(out.contains(keys), "{out}");
    assert!(
        out.contains("heimr cannot remove its program")
            && out.contains("heimr uninstall --all-projects"),
        "{out}"
    );
    let sys = two();
    assert_eq!(go(&sys, &for_repo(SECOND), YES), 0);
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &for_repo(SECOND), keys), 0);
    assert!(!sys.exists(&beside(&sys, SECOND, "remote-key")));
}

#[test]
fn lock_files_alone_go_too() {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(&at(REPO).join("heimr.toml"), CONFIG.as_bytes());
    for lock in [
        beside(&sys, REPO, "state.lock"),
        at(SHARED).join("state-0a1b2c3d.lock"),
    ] {
        sys.add_file(&lock, b"");
    }
    let look = Steps {
        dry_run: true,
        ..YES
    };
    assert_eq!(go(&sys, &wanted(), look), 0);
    assert_eq!(left(&sys).len(), 2);
    assert_eq!(go(&sys, &wanted(), YES), 0);
    assert_eq!(left(&sys), Vec::<String>::new());
}

#[test]
fn a_named_repository_leaves_a_key_that_stands_alone() {
    let sys = mac();
    let stray = at(SHARED).join("agent-git-key-0a1b2c3d");
    own_key(&sys, &stray, "heimr agent TestMac");
    let keys = Steps { keys: true, ..YES };
    assert_eq!(go(&sys, &for_repo(REPO), keys), 0);
    assert!(sys.exists(&stray));
    assert_eq!(go(&sys, &everything(), keys), 0);
    assert!(!sys.exists(&stray));
}

#[test]
fn jobs_of_two_repositories_scenario() {
    if !child() {
        return;
    }
    for (agent, poll) in [(SECOND, REPO), (REPO, SECOND)] {
        for wanted in [everything(), for_repo(poll)] {
            let sys = two();
            sys.add_file(at(PLIST), &job(agent, &state_of(&sys, agent)));
            sys.add_file(at(POLL), &job(poll, &state_of(&sys, poll)));
            let grant = beside(&sys, poll, "remote.json");
            sys.add_file(&grant, permission().as_bytes());
            println!("==");
            assert_eq!(go(&sys, &wanted, YES), 0);
            let ended = sys.called("launchctl bootout gui/501/dev.heimr.agent");
            assert_eq!(ended, wanted.all);
            assert!(!sys.exists(at(POLL)) && !sys.exists(&grant));
        }
    }
}

#[test]
fn background_agent_of_the_second_scenario() {
    if !child() {
        return;
    }
    let sys = two();
    sys.add_file(at(PLIST), &job(REPO, &state_of(&sys, REPO)));
    let daemon = "/Library/LaunchDaemons/dev.heimr.background.plist";
    sys.add_file(at(daemon), &job(SECOND, &state_of(&sys, SECOND)));
    assert_eq!(go(&sys, &everything(), YES), 1);
    println!("== one");
    go(&sys, &for_repo(REPO), YES);
}

#[test]
fn the_background_agent_that_goes_too_is_not_said_to_belong_elsewhere() {
    let out = printed!("background_agent_of_the_second_scenario");
    let (all, one) = out.split_once("== one").unwrap();
    assert!(all.contains("needs administrator rights"), "{all}");
    assert!(!all.contains("belongs to"), "{all}");
    assert!(
        one.contains("the background agent on this Mac belongs to"),
        "{one}"
    );
}

#[test]
fn no_job_that_goes_in_the_same_run_is_said_to_stay() {
    let out = printed!("jobs_of_two_repositories_scenario");
    let runs: Vec<&str> = out.split("==").skip(1).collect();
    assert_eq!(runs.len(), 4, "{out}");
    for all in [runs[0], runs[2]] {
        assert!(!all.contains("and remains"), "{all}");
        assert!(!all.contains("still allows requests"), "{all}");
    }
    for one in [runs[1], runs[3]] {
        assert!(one.contains("the agent on this Mac belongs to"), "{one}");
    }
}

#[test]
fn own_lock_scenario() {
    if !child() {
        return;
    }
    let lock = at("/own/desk.lock");
    let own = with_state(REPO, at("/own/desk.json"));
    for (text, goes) in [
        ("49367 heimr --state /own/desk.json agent install\n", true),
        ("49367 heimr\n", true),
        ("49367 other tool\n", false),
        ("heimr\n", false),
        ("mine\n", false),
    ] {
        let sys = mac();
        sys.add_file(lock, text.as_bytes());
        sys.add_file(at("/own/fleet.json"), b"{\"mine\": 1}");
        println!("== {goes}");
        assert_eq!(go(&sys, &own, YES), 0);
        assert_eq!(sys.exists(lock), !goes, "{text}");
        assert!(sys.exists(at("/own/fleet.json")));
    }
}

#[test]
fn the_lock_file_in_a_folder_of_ones_own_goes_without_a_state_file() {
    let out = printed!("own_lock_scenario");
    let runs: Vec<&str> = out.split("== ").skip(1).collect();
    assert_eq!(runs.len(), 5, "{out}");
    for run in runs {
        let said = run.contains("desk.lock, fleet.json in /own remain");
        assert_eq!(said, run.starts_with("false"), "{run}");
    }
}

#[test]
fn a_heimr_at_work_without_a_state_file_is_waited_for() {
    let sys = mac();
    let lock = at("/own/desk.lock");
    sys.add_file(lock, b"49367 heimr agent run\n");
    sys.add_file(at("/own/remote.json"), permission().as_bytes());
    sys.hold_lock(lock);
    let own = with_state(REPO, at("/own/desk.json"));
    let err = run_as(&sys, &own, YES, at(EXE)).unwrap_err();
    assert!(format!("{err:#}").contains("another heimr is at work"));
    assert!(sys.exists(at("/own/remote.json")) && sys.exists(lock));
}

fn at_a_forge(noted: bool) -> FakeSystem {
    let sys = mac();
    let url = "ssh://git@forge.example:2222/me/mac.git\n";
    sys.set_output(&git_in(REPO, "remote get-url origin"), 0, url);
    let shown = "hostname forge.example\nport 2222\n";
    sys.set_output_prefix("ssh -G ", 0, shown);
    if noted {
        let fleet = serde_json::json!({
            "web": "https://git.example",
            "web_host": "forge.example:2222",
            "web_confirmed": true,
        });
        let path = beside(&sys, REPO, "fleet.json");
        sys.add_file(&path, fleet.to_string().as_bytes());
    }
    sys
}

#[test]
fn deploy_key_page_scenario() {
    if !child() {
        return;
    }
    let sys = at_a_forge(true);
    go(&sys, &wanted(), YES);
    println!("====");
    let keys = Steps { keys: true, ..YES };
    go(&sys, &wanted(), keys);
    println!("====");
    go(&at_a_forge(true), &wanted(), keys);
}

#[test]
fn the_page_of_the_deploy_key_is_named_before_its_note_goes() {
    let out = printed!("deploy_key_page_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let page = "at https://git.example/me/mac/settings/keys";
    assert!(parts[0].contains("\"heimr agent TestMac\""), "{out}");
    assert!(parts[0].contains(page) && parts[2].contains(page), "{out}");
    assert!(!flat.contains("https://forge.example"), "{out}");
    let server = "in the settings of the repository on forge.example:2222";
    assert!(parts[1].contains(server), "{out}");
}

#[test]
fn unreachable_server_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let memo = serde_json::json!({"seq": 1, "published": "x", "published_as": "TestMac"});
    let path = beside(&sys, REPO, "remote-state.json");
    sys.add_file(&path, memo.to_string().as_bytes());
    heimr::ui::set_prefix(format!("heimr --repo {REPO} --machine TestMac"));
    go(&sys, &wanted(), YES);
}

#[test]
fn the_command_for_the_controlling_mac_has_no_options_of_this_one() {
    let out = printed!("unreachable_server_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "the last report of TestMac remains in the repository; heimr fleet remove TestMac on the Mac that controls this one removes it";
    assert!(flat.contains(way), "{out}");
}

#[test]
fn mixed_folder_scenario() {
    if !child() {
        return;
    }
    let other = at(SHARED).join("other");
    let look = Steps {
        dry_run: true,
        ..YES
    };
    for (steps, name) in [(YES, "state.json"), (look, "state.json"), (YES, "x.json")] {
        let sys = FakeSystem::new("TestMac");
        sys.set_output("id -u", 0, "501\n");
        sys.add_file(&at(REPO).join("heimr.toml"), CONFIG.as_bytes());
        let text = if name == "x.json" { b"{}" } else { STATE };
        sys.add_file(&other.join(name), text);
        sys.add_file(&other.join("notes.txt"), b"mine\n");
        println!("exit {}", go(&sys, &wanted(), steps));
        println!("there {}", contents(&sys, &other.to_string_lossy()).len());
        println!("====");
    }
}

#[test]
fn a_state_beside_a_file_of_ones_own_is_not_said_to_be_nothing() {
    let out = printed!("mixed_folder_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let folder = "the folder ~/Library/Application Support/heimr/other remains";
    let held = format!("{folder} with the notes of heimr in it");
    let last = "heimr is off this Mac, except for the program and its notes in ~/Library/Application Support/heimr/other.";
    assert!(parts[0].contains(last), "{out}");
    for part in &parts[..2] {
        assert!(part.contains(&held), "{out}");
        assert!(!part.contains("nothing of heimr is left"), "{out}");
        assert!(part.contains("exit 0 there 2"), "{out}");
    }
    assert!(parts[2].contains("nothing of heimr is left"), "{out}");
    assert!(parts[2].contains(&format!("{folder}, because")), "{out}");
}

#[test]
fn own_file_among_the_notes_scenario() {
    if !child() {
        return;
    }
    let look = Steps {
        dry_run: true,
        ..YES
    };
    let sys = with_a_state_apart();
    for name in [
        "todo.txt",
        "state-0a1b2c3d.undo/1.json",
        "projects.json",
        ".state-0a1b2c3d.json.heimr-1-1",
    ] {
        sys.add_file(&at(SHARED).join(name), b"{}");
    }
    let state = state_of(&sys, REPO);
    let mark = state.file_stem().unwrap().to_string_lossy()[5..].to_string();
    for name in [
        "draft.md".to_string(),
        "apply-2026-12-27-010203.log".to_string(),
        format!("agent{mark}.log"),
        "fleet/Air.log".to_string(),
        "agent.out".to_string(),
        "poll.err".to_string(),
    ] {
        sys.add_file(&at(LOGS).join(name), b"x\n");
    }
    println!("exit {}", go(&sys, &wanted(), look));
    println!("====");
    let sys = mac();
    sys.add_file(at("/own/mine.json"), STATE);
    let own = with_state(REPO, at("/own/mine.json"));
    println!("exit {}", go(&sys, &own, look));
}

#[test]
fn a_file_of_ones_own_among_the_notes_is_named_before_it_goes() {
    let out = printed!("own_file_among_the_notes_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (some, none) = flat.split_once("====").unwrap();
    let notes = "todo.txt in ~/Library/Application Support/heimr, not from heimr";
    assert!(some.contains(notes), "{out}");
    let logs = "draft.md in ~/Library/Logs/heimr, not from heimr";
    assert!(some.contains(logs), "{out}");
    assert_eq!(some.matches("not from heimr").count(), 2, "{out}");
    assert!(none.contains("mine.json in /own, with"), "{out}");
    assert!(!none.contains("not from heimr"), "{out}");
}

const REPORT: &[u8] = b"{\"machine\": \"TestMac\", \"in_sync\": 1}";

fn every_note(mark: &str, state: &str) -> Vec<String> {
    let json = [
        "agent",
        "direct-answer",
        "direct-request",
        "fleet",
        "headless-before",
        "remote",
        "remote-direct",
        "remote-poll",
        "remote-state",
        "rollout",
        "unsent",
    ];
    let mut names: Vec<String> = Vec::new();
    for stem in json {
        names.push(format!("{stem}{mark}.json"));
        names.push(format!("{stem}{mark}.tmp"));
    }
    for kind in [
        "json.tmp",
        "verified",
        "upstream",
        "secrets",
        "secrets.damaged",
        "trust",
        "interfaces",
        "undo/00000001.json",
    ] {
        names.push(format!("{state}.{kind}"));
    }
    names.push(format!("allowed-signers{mark}"));
    names
}

#[test]
fn every_note_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let state = state_of(&sys, REPO);
    let mark = state.file_stem().unwrap().to_string_lossy()[5..].to_string();
    let mut names = every_note(&mark, &format!("state{mark}"));
    names.extend(every_note("-0a1b2c3d", "state-0a1b2c3d"));
    names.extend(every_note("", "work"));
    for name in ["release-signers.tmp", "projects.json.tmp"] {
        names.push(name.into());
    }
    for name in &names {
        let direct = name.starts_with("remote-direct");
        let text = if direct { "{\"lines\": []}" } else { "{}" };
        sys.add_file(&at(SHARED).join(name), text.as_bytes());
    }
    sys.add_file(&at(SHARED).join("work.json"), STATE);
    for name in [
        format!("report{mark}.json"),
        "report.json".to_string(),
        "report-work.json".to_string(),
        ".report.json.heimr-1-1".to_string(),
    ] {
        sys.add_file(&at(LOGS).join(name), REPORT);
    }
    sys.add_file(&at(LOGS).join("report-2026.json"), b"{}");
    println!("exit {}", go(&sys, &everything(), YES));
    let ours = ["agent-git-key", "remote-key"];
    let mut stays = contents(&sys, SHARED);
    stays.retain(|p| !ours.iter().any(|key| p.to_string_lossy().starts_with(key)));
    println!("still there {stays:?}");
}

#[test]
fn every_note_heimr_writes_is_known_as_its_own() {
    let out = printed!("every_note_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let foreign = "report-2026.json in ~/Library/Logs/heimr, not from heimr";
    assert!(flat.contains(foreign), "{out}");
    assert_eq!(flat.matches("not from heimr").count(), 1, "{out}");
    assert!(!flat.contains("cannot determine"), "{out}");
    assert!(!flat.contains(".undo remains"), "{out}");
    assert!(flat.contains("exit 0 still there []"), "{out}");
    assert!(
        flat.contains("secrets 6 items in ~/Library/Application Support/heimr"),
        "{out}"
    );
}

#[test]
fn journal_of_a_named_state_scenario() {
    if !child() {
        return;
    }
    let work = at(SHARED).join("work.json");
    for held in ["00000001.json", "own.txt", "heimr.toml"] {
        let sys = mac();
        sys.add_file(&work, STATE);
        sys.add_file(&at(SHARED).join("work.undo").join(held), b"{}");
        let wanted = Wanted {
            all: true,
            ..with_state(REPO, &work)
        };
        println!("exit {}", go(&sys, &wanted, YES));
        let stays = sys.exists(&at(SHARED).join("work.undo").join(held));
        println!("there {stays}\n====");
    }
    let sys = mac();
    sys.add_file(at("/own/work.json"), STATE);
    sys.add_file(at("/own/work.undo/heimr.toml"), b"{}");
    println!(
        "exit {}",
        go(&sys, &with_state(REPO, at("/own/work.json")), YES)
    );
    println!(
        "there {}\n====",
        sys.exists(at("/own/work.undo/heimr.toml"))
    );
    let sys = mac();
    sys.add_file(&at(SHARED).join("work.verified"), b"abcdef0");
    println!("exit {}", go(&sys, &with_state(REPO, &work), YES));
    println!("there {}", sys.exists(&at(SHARED).join("work.verified")));
}

#[test]
fn the_journal_of_a_named_state_is_said_to_go_or_to_stay_and_never_both() {
    let out = printed!("journal_of_a_named_state_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    for (part, stays) in parts.iter().zip([false, false, true]) {
        let folder = "the folder ~/Library/Application Support/heimr/work.undo remains";
        assert_eq!(part.contains(folder), stays, "{out}");
        assert!(part.contains(&format!("there {stays}")), "{out}");
        assert!(!part.contains("not from heimr"), "{out}");
    }
    assert!(
        parts[3].contains("the folder /own/work.undo remains"),
        "{out}"
    );
    assert!(parts[3].contains("there true"), "{out}");
    assert!(parts[4].contains("there false"), "{out}");
    assert!(!parts[4].contains("not from heimr"), "{out}");
}

#[test]
fn last_line_scenario() {
    if !child() {
        return;
    }
    let keys = Steps { keys: true, ..YES };
    let program = Steps {
        program: true,
        ..YES
    };
    for (wanted, steps) in [
        (everything(), YES),
        (everything(), keys),
        (everything(), program),
    ] {
        let sys = mac();
        sys.set_output("brew uninstall heimr", 0, "");
        go(&sys, &wanted, steps);
        println!("====");
    }
    go(&two(), &for_repo(REPO), YES);
}

#[test]
fn the_last_line_names_what_is_left() {
    let out = printed!("last_line_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    for (part, last) in parts.iter().zip([
        "heimr is off this Mac, except for the program and its keys.",
        "heimr is off this Mac, except for the program.",
        "heimr and its program are off this Mac, except for its keys.",
        "heimr no longer manages this repository here; still there: its keys.",
    ]) {
        assert!(part.contains(last), "{last}\n{out}");
    }
}
