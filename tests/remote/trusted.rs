use super::control::{
    git, grant, report_key_files, withdrawable, write_grant, BASE, PROBE, PROBE_PRINT,
};
use crate::support::{child, load, printed, setup_as};
use heimr::agent::{self, Policy};
use heimr::fake::FakeSystem;
use heimr::remote::{self, Forget};
use heimr::system::System;
use heimr::trusted_keys::{self, Remove};
use std::path::Path;

const OTHER: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g other@test";
const RELEASE: &str = "/release-signers";
const SIGNERS: &str = "/allowed-signers";
const FORGET: Forget = Forget {
    keys: true,
    yes: true,
    without_report: false,
};

fn blob(line: &str) -> &str {
    line.rsplit_once(' ').unwrap().0
}

fn file(sys: &FakeSystem, path: &str) -> String {
    sys.file_text(Path::new(path)).unwrap_or_default()
}

fn take_off(sys: &FakeSystem, keys: &[&str], yes: bool, release: bool) -> anyhow::Result<i32> {
    let (ctx, _) = load(sys);
    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    let remove = Remove { keys: &keys, yes };
    match release {
        true => trusted_keys::remove_release(&ctx, &remove),
        false => trusted_keys::remove_commits(&ctx, &remove),
    }
}

fn two_releases() -> FakeSystem {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    heimr::release::trust(&ctx, &[PROBE.into(), OTHER.into()]).unwrap();
    sys
}

#[test]
fn one_release_key_goes_and_the_other_stays() {
    for given in [PROBE_PRINT, PROBE, "probe@test"] {
        let sys = two_releases();
        assert_eq!(take_off(&sys, &[given], true, true).unwrap(), 0, "{given}");
        let (ctx, _) = load(&sys);
        let left = heimr::release::signers(&ctx);
        assert_eq!(left.len(), 1, "{given}");
        assert_eq!(remote::key_line(&left[0]), OTHER);
        assert!(!file(&sys, RELEASE).contains("probe@test"));
    }
}

#[test]
fn the_last_release_key_takes_the_file_along() {
    let sys = two_releases();
    let both = ["probe@test", "other@test"];
    assert_eq!(take_off(&sys, &both, true, true).unwrap(), 0);
    assert!(!sys.exists(Path::new(RELEASE)));
}

#[test]
fn a_key_nobody_trusts_and_a_missing_yes_change_nothing() {
    let sys = two_releases();
    let before = file(&sys, RELEASE);
    let err = take_off(&sys, &["probe@test", "nobody"], true, true).unwrap_err();
    assert!(
        format!("{err:#}").contains("heimr release trust --list"),
        "{err:#}"
    );
    assert_eq!(take_off(&sys, &["probe@test"], false, true).unwrap(), 2);
    assert_eq!(file(&sys, RELEASE), before);
}

#[test]
fn a_name_two_keys_share_is_not_enough() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let twin = format!("{} probe@test", blob(OTHER));
    heimr::release::trust(&ctx, &[PROBE.into(), twin]).unwrap();
    let before = file(&sys, RELEASE);
    let err = take_off(&sys, &["probe@test"], true, true).unwrap_err();
    assert!(format!("{err:#}").contains("several keys"), "{err:#}");
    assert_eq!(file(&sys, RELEASE), before);
}

fn with_signers(text: &str) -> FakeSystem {
    let sys = setup_as("TestMac", BASE);
    sys.add_file(Path::new(SIGNERS), text.as_bytes());
    let (ctx, _) = load(&sys);
    let policy = Policy {
        signers: Some(SIGNERS.into()),
        require_signed: true,
        ..Default::default()
    };
    agent::save_policy(&ctx, &policy).unwrap();
    sys
}

fn ours(key: &str) -> String {
    format!("heimr namespaces=\"git\" {}\n", blob(key))
}

#[test]
fn a_commit_signer_goes_from_every_line_and_the_rest_stays_as_it_was() {
    let kept = format!("# mine\nme@x {}\n\n", blob(OTHER));
    let text = format!("{}{kept}me@x namespaces=\"git\" {PROBE}\n", ours(PROBE));
    let sys = with_signers(&text);
    assert_eq!(take_off(&sys, &[PROBE_PRINT], false, false).unwrap(), 2);
    assert_eq!(file(&sys, SIGNERS), text);
    assert_eq!(take_off(&sys, &[PROBE_PRINT], true, false).unwrap(), 0);
    assert_eq!(file(&sys, SIGNERS), kept);
}

#[test]
fn without_a_signer_the_list_stays_and_takes_nothing() {
    let sys = with_signers(&ours(PROBE));
    write_grant(&sys, &grant("manage"));
    assert_eq!(take_off(&sys, &["probe@test"], true, false).unwrap(), 0);
    assert!(sys.exists(Path::new(SIGNERS)));
    assert_eq!(file(&sys, SIGNERS), "");
    let (ctx, _) = load(&sys);
    assert!(agent::signatures_required(&ctx).unwrap());
    assert_eq!(trusted_keys::list_commits(&ctx).unwrap(), 1);
}

fn list_scenario_mac() -> FakeSystem {
    with_signers(&format!(
        "{}*@x cert-authority {OTHER}\n#gone {}\n",
        ours(PROBE),
        blob(PROBE)
    ))
}

#[test]
fn list_scenario() {
    if !child() {
        return;
    }
    let sys = list_scenario_mac();
    write_grant(&sys, &grant("manage"));
    let (ctx, _) = load(&sys);
    assert_eq!(trusted_keys::list_commits(&ctx).unwrap(), 0);
}

#[test]
fn the_list_names_each_key_once() {
    let out = printed!("list_scenario");
    assert_eq!(out.matches("SHA256:").count(), 2, "{out}");
    assert!(out.contains("probe@test"), "{out}");
    assert!(out.contains("other@test, signs certificates"), "{out}");
}

fn own_key(sys: &FakeSystem, path: &str, comment: &str) {
    sys.add_file(Path::new(path), b"private");
    let line = format!("{} {comment}\n", blob(PROBE));
    sys.add_file(Path::new(&format!("{path}.pub")), line.as_bytes());
}

fn remote_mac(text: &str) -> (FakeSystem, String) {
    let sys = with_signers(text);
    write_grant(&sys, &grant("manage"));
    let push = withdrawable(&sys);
    own_key(&sys, "/remote-key", "heimr report TestMac");
    own_key(&sys, "/agent-git-key", "heimr agent TestMac");
    (sys, push)
}

fn gone(sys: &FakeSystem, path: &str) -> bool {
    !sys.exists(Path::new(path)) && !sys.exists(Path::new(&format!("{path}.pub")))
}

#[test]
fn off_forgets_only_what_heimr_wrote() {
    let mine = format!("me@x {}\n", blob(OTHER));
    let (sys, push) = remote_mac(&format!("{}{mine}", ours(PROBE)));
    let (ctx, _) = load(&sys);
    let mut policy = agent::load_policy(&ctx).unwrap();
    policy.git_key = Some("/agent-git-key".into());
    agent::save_policy(&ctx, &policy).unwrap();
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert!(sys.called(&push));
    assert_eq!(file(&sys, SIGNERS), mine);
    assert!(gone(&sys, "/remote-key") && gone(&sys, "/agent-git-key"));
    assert_eq!(agent::load_policy(&ctx).unwrap().git_key, None);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
}

#[test]
fn off_without_a_word_keeps_the_keys_and_is_off_all_the_same() {
    let text = ours(PROBE);
    let (sys, _) = remote_mac(&text);
    let (ctx, _) = load(&sys);
    let asked = Forget {
        yes: false,
        ..FORGET
    };
    assert_eq!(remote::off_with(&ctx, asked).unwrap(), 2);
    assert!(remote::load_grant(&ctx).unwrap().is_none());
    assert_eq!(file(&sys, SIGNERS), text);
    assert!(!gone(&sys, "/remote-key") && !gone(&sys, "/agent-git-key"));
}

#[test]
fn the_keys_stay_until_the_last_report_is_out() {
    let (sys, push) = remote_mac(&ours(PROBE));
    sys.set_output_full(&push, 1, "", "no route\n");
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 1);
    assert!(!gone(&sys, "/remote-key") && !gone(&sys, "/agent-git-key"));
    sys.set_output(&push, 0, "");
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert!(gone(&sys, "/remote-key") && gone(&sys, "/agent-git-key"));
}

#[test]
fn a_key_of_someone_else_in_the_same_place_stays() {
    let sys = setup_as("TestMac", BASE);
    report_key_files(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert!(!gone(&sys, "/remote-key"));
}

const AGENT_PLIST: &str = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";

fn with_an_agent() -> FakeSystem {
    let (sys, _) = remote_mac("");
    let job = "<plist version=\"1.0\"><dict><key>ProgramArguments</key><array><string>/usr/local/bin/heimr</string><string>--repo</string><string>/repo</string></array></dict></plist>";
    sys.add_file(Path::new(AGENT_PLIST), job.as_bytes());
    sys
}

#[test]
fn an_agent_that_stays_keeps_its_key() {
    let sys = with_an_agent();
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert!(gone(&sys, "/remote-key"));
    assert!(!gone(&sys, "/agent-git-key"));
}

#[test]
fn a_new_deploy_key_comes_once_the_agent_and_its_key_are_gone() {
    let sys = with_an_agent();
    let (ctx, _) = load(&sys);
    sys.set_output("id -u", 0, "501\n");
    let makes = "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr agent TestMac -f /agent-git-key";
    assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
    assert!(
        sys.called(&format!("rm -f {AGENT_PLIST}")),
        "{:?}",
        sys.calls()
    );
    sys.remove(Path::new(AGENT_PLIST)).unwrap();
    assert!(!gone(&sys, "/agent-git-key"));
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert!(gone(&sys, "/agent-git-key"));
    own_key(&sys, "/remote-key", "heimr report TestMac");
    let _ = heimr::setup::prepare(&ctx, None);
    assert!(sys.called(makes), "{:?}", sys.calls());
}

const SHUT_OUT: &str = "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n";

pub(super) fn shut_out_mac() -> FakeSystem {
    let sys = with_an_agent();
    sys.set_output("id -u", 0, "501\n");
    sys.set_output_full(&remote_mac("").1, 128, "", SHUT_OUT);
    sys
}

pub(super) fn gets_a_new_key(sys: &FakeSystem) {
    let (ctx, _) = load(sys);
    assert_eq!(agent::uninstall(&ctx).unwrap(), 0);
    sys.remove(Path::new(AGENT_PLIST)).unwrap();
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 1);
    assert!(!gone(sys, "/remote-key") && !gone(sys, "/agent-git-key"));
    let asked = Forget {
        without_report: true,
        ..FORGET
    };
    assert_eq!(remote::off_with(&ctx, asked).unwrap(), 0);
    assert!(gone(sys, "/remote-key") && gone(sys, "/agent-git-key"));
    assert_eq!(remote::load_memo(&ctx).published, None);
    own_key(sys, "/remote-key", "heimr report TestMac");
    let _ = heimr::setup::prepare(&ctx, None);
    let makes = "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr agent TestMac -f /agent-git-key";
    assert!(sys.called(makes), "{:?}", sys.calls());
}

const REASONS: [&str; 8] = [
    SHUT_OUT,
    "me@jump.example: Permission denied (publickey).\nkex_exchange_identification: Connection closed by remote host\n",
    "Load key \"/agent-git-key\": Permission denied\ngit@github.com: Permission denied (publickey).\n",
    "ERROR: Permission to me/cfg.git denied to deploy key\n",
    "ssh: connect to host github.com port 22: Operation timed out\n",
    "Host key verification failed.\n",
    "ERROR: Repository not found.\n",
    "",
];

fn forgets(said: &str, asked: Forget, answers: &[&str]) -> (i32, FakeSystem) {
    let (sys, push) = remote_mac("");
    sys.set_output_full(&push, 128, "", said);
    sys.set_answers(answers);
    let (ctx, _) = load(&sys);
    (remote::off_with(&ctx, asked).unwrap(), sys)
}

#[test]
fn the_reason_does_not_decide_whether_the_keys_stay_scenario() {
    if !child() {
        return;
    }
    for said in REASONS {
        let (code, sys) = forgets(said, FORGET, &[]);
        assert_eq!(code, 1, "{said}");
        assert!(!gone(&sys, "/remote-key") && !gone(&sys, "/agent-git-key"));
        assert!(!sys.called(&git("ls-remote")), "{:?}", sys.calls());
    }
}

#[test]
fn keys_that_stay_come_with_the_command_that_deletes_them() {
    let out = printed!("the_reason_does_not_decide_whether_the_keys_stay_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "the keys remain, because the last report of this Mac is not in the repository; the same command tries that again, and `heimr remote off --forget-keys --without-report --yes` deletes the keys anyway; the old report remains there until `heimr fleet remove` runs on the Mac that controls this one";
    assert_eq!(flat.matches(way).count(), REASONS.len(), "{out}");
    let why = "the last report remains in the repository for now: ";
    assert_eq!(flat.matches(why).count(), REASONS.len(), "{out}");
    assert!(!flat.contains("refuses the deploy key"), "{out}");
}

fn hinted(yes: bool, without_report: bool, answers: &[&str]) {
    let asked = Forget {
        keys: true,
        yes,
        without_report,
    };
    let (code, _) = forgets(SHUT_OUT, asked, answers);
    println!("== {code} {yes} {without_report} {}", answers.len());
}

#[test]
fn hints_scenario() {
    if child() {
        hinted(true, false, &[]);
        hinted(false, true, &[]);
        hinted(false, false, &[]);
        hinted(false, false, &["y", "n", "spare"]);
    }
}

#[test]
fn a_hint_keeps_the_options_and_works_where_nobody_can_answer() {
    let out = printed!("hints_scenario");
    let all = "heimr remote off --forget-keys --without-report --yes";
    assert_eq!(out.matches(&format!("`{all}` deletes")).count(), 1, "{out}");
    assert_eq!(out.matches(&format!("  {all}")).count(), 1, "{out}");
    let plain = "  heimr remote off --forget-keys --yes";
    assert_eq!(out.matches(plain).count(), 1, "{out}");
    let at_a_terminal = "`heimr remote off --forget-keys --without-report` deletes";
    assert_eq!(out.matches(at_a_terminal).count(), 1, "{out}");
    let without = Forget {
        without_report: true,
        ..FORGET
    };
    assert_eq!(forgets(SHUT_OUT, without, &[]).0, 0);
}

#[test]
fn the_keys_go_without_the_last_report_once_a_person_says_so() {
    let no_yes = Forget {
        yes: false,
        ..FORGET
    };
    let without = Forget {
        without_report: true,
        ..FORGET
    };
    for said in REASONS {
        for (asked, answers, code) in [
            (without, &[][..], 0),
            (no_yes, &["y", "y"], 0),
            (no_yes, &["y", "n"], 1),
        ] {
            let (ended, sys) = forgets(said, asked, answers);
            assert_eq!(ended, code, "{said} {answers:?}");
            let went = gone(&sys, "/remote-key") && gone(&sys, "/agent-git-key");
            assert_eq!(went, code == 0, "{said} {answers:?}");
            let (ctx, _) = load(&sys);
            assert_eq!(remote::load_memo(&ctx).published.is_none(), code == 0);
        }
    }
}

#[test]
fn an_agent_key_that_signs_commits_goes_once_git_has_another_scenario() {
    if !child() {
        return;
    }
    let sys = shut_out_mac();
    let agent = format!("{} heimr agent TestMac\n", blob(OTHER));
    sys.add_file(Path::new("/agent-git-key.pub"), agent.as_bytes());
    sys.add_dir(Path::new("/repo"));
    let signing = "git -C /repo config --get-all user.signingkey";
    sys.set_output(signing, 0, "/agent-git-key.pub\n");
    let (ctx, _) = load(&sys);
    sys.remove(Path::new(AGENT_PLIST)).unwrap();
    let asked = Forget {
        without_report: true,
        ..FORGET
    };
    assert_eq!(remote::off_with(&ctx, asked).unwrap(), 0);
    assert!(gone(&sys, "/remote-key") && !gone(&sys, "/agent-git-key"));
    sys.set_output(signing, 0, "/Users/test/.ssh/id_ed25519.pub\n");
    assert_eq!(remote::off_with(&ctx, asked).unwrap(), 0);
    assert!(gone(&sys, "/agent-git-key"));
}

#[test]
fn an_agent_key_that_signs_commits_says_how_it_can_go() {
    let out = printed!("an_agent_key_that_signs_commits_goes_once_git_has_another_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "/agent-git-key remains, because Git signs the commits of a repository here with it; once user.signingkey names another key, the same command deletes this one";
    assert_eq!(flat.matches(way).count(), 1, "{out}");
}

#[test]
fn agent_keeps_its_key_scenario() {
    if !child() {
        return;
    }
    let sys = with_an_agent();
    let (ctx, _) = load(&sys);
    for _ in 0..2 {
        assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    }
}

#[test]
fn a_key_that_stays_for_the_agent_is_named() {
    let out = printed!("agent_keeps_its_key_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let stays = "/agent-git-key remains, because the agent on this Mac uses it; for a new one, run `heimr agent uninstall` first";
    assert_eq!(flat.matches(stays).count(), 2, "{out}");
    assert!(!flat.contains("no key or line of heimr"), "{out}");
}

#[test]
fn a_list_in_the_repository_is_not_touched() {
    let (sys, _) = remote_mac("");
    sys.set_output(&git("rev-parse --show-toplevel"), 0, "/repo\n");
    sys.add_file(Path::new("/repo/signers"), ours(PROBE).as_bytes());
    let (ctx, _) = load(&sys);
    let mut policy = agent::load_policy(&ctx).unwrap();
    policy.signers = Some("/repo/signers".into());
    agent::save_policy(&ctx, &policy).unwrap();
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert_eq!(file(&sys, "/repo/signers"), ours(PROBE));
}

#[test]
fn off_never_deletes_a_key_git_signs_with() {
    let blob = blob(PROBE);
    for (value, copy) in [
        ("/remote-key.pub".to_string(), None),
        ("/remote-key".to_string(), None),
        (format!("key::{blob}"), None),
        (
            "~/.ssh/same.pub".to_string(),
            Some("/Users/test/.ssh/same.pub"),
        ),
    ] {
        for everywhere in [false, true] {
            let (sys, _) = remote_mac("");
            if let Some(copy) = copy {
                sys.add_file(Path::new(copy), format!("{blob} me\n").as_bytes());
            }
            let config = match everywhere {
                true => "git config --global --get-all user.signingkey".to_string(),
                false => git("config --get-all user.signingkey"),
            };
            sys.set_output(&config, 0, format!("{value}\n"));
            own_key(&sys, "/agent-git-key", "heimr agent TestMac");
            let other = format!("{} heimr agent TestMac\n", self::blob(OTHER));
            sys.add_file(Path::new("/agent-git-key.pub"), other.as_bytes());
            let (ctx, _) = load(&sys);
            assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
            assert!(!gone(&sys, "/remote-key"), "{value}");
            assert!(sys.exists(Path::new("/remote-key")), "{value}");
            assert!(gone(&sys, "/agent-git-key"), "{value}");
        }
    }
}

#[test]
fn signing_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = remote_mac("");
    let config = git("config --get-all user.signingkey");
    sys.set_output(&config, 0, "/remote-key\n/agent-git-key\n");
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
}

#[test]
fn a_key_that_stays_for_git_is_named() {
    let out = printed!("signing_scenario");
    let stays = "remains, because Git signs the commits";
    assert_eq!(out.matches(stays).count(), 2, "{out}");
    assert!(
        out.contains("its public half may still be a deploy key on the Git host"),
        "{out}"
    );
    assert!(!out.contains("no key or line of heimr"), "{out}");
}

#[test]
fn one_of_two_senders_goes_scenario() {
    if !child() {
        return;
    }
    for keys in [vec![PROBE, OTHER], vec![PROBE]] {
        let sys = with_signers(&format!("{}{}", ours(PROBE), ours(OTHER)));
        let mut given = grant("manage");
        given.keys = keys.iter().map(|key| key.to_string()).collect();
        given.areas = vec!["dock".into()];
        given.poll = 300;
        write_grant(&sys, &given);
        println!("== {}", keys.len());
        assert_eq!(take_off(&sys, &[PROBE_PRINT], true, false).unwrap(), 0);
    }
}

#[test]
fn a_signer_that_goes_names_how_only_its_requests_end() {
    let out = printed!("one_of_two_senders_goes_scenario");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, two) = words.split_once("== 2").unwrap();
    let (two, one) = two.split_once("== 1").unwrap();
    let allow = format!("may still send requests to this Mac; `heimr remote allow --mode manage --key '{OTHER}' --areas dock --poll 300` ends that and leaves the other keys");
    assert!(two.contains(&allow) && !two.contains("remote off"), "{two}");
    let off = "may still send requests to this Mac; `heimr remote off` ends that";
    assert!(one.contains(off) && !one.contains("remote allow"), "{one}");
}

#[test]
fn a_damaged_permission_does_not_keep_a_signer_on_the_list() {
    for grant in ["{\"mode\": \"man", "{\"mode\": \"all\", \"keys\": []}"] {
        let sys = with_signers(&format!("{}{}", ours(PROBE), ours(OTHER)));
        sys.add_file(Path::new("/remote.json"), grant.as_bytes());
        let (ctx, _) = load(&sys);
        assert!(remote::load_grant(&ctx).is_err());
        assert_eq!(trusted_keys::list_commits(&ctx).unwrap(), 0);
        assert_eq!(take_off(&sys, &[PROBE_PRINT], true, false).unwrap(), 0);
        assert_eq!(file(&sys, SIGNERS), ours(OTHER));
    }
}

#[test]
fn the_list_and_the_upgrade_read_the_same_release_keys() {
    let blob = blob(PROBE);
    for line in [
        format!("release0 namespaces=\"git\" {blob} me@test"),
        format!("release0 {blob}"),
        format!("# me@test\nrelease0 namespaces=\"git\" {blob}"),
    ] {
        let sys = setup_as("TestMac", BASE);
        sys.add_file(Path::new(RELEASE), format!("{line}\n").as_bytes());
        let (ctx, _) = load(&sys);
        let keys = heimr::release::signers(&ctx);
        assert_eq!(keys.len(), 1, "{line}");
        assert_eq!(keys[0].comment == "me@test", line.contains("me@test"));
        assert_eq!(take_off(&sys, &[PROBE_PRINT], true, true).unwrap(), 0);
    }
}

#[test]
fn several_scenario() {
    if !child() {
        return;
    }
    let sys = two_releases();
    let both = ["probe@test", "other@test"];
    assert_eq!(take_off(&sys, &both, false, true).unwrap(), 2);
    let sys = with_signers(&format!("{}{}", ours(PROBE), ours(OTHER)));
    let print = remote::fingerprint(&remote::parse_key(OTHER).unwrap());
    let both = [PROBE_PRINT, &print];
    assert_eq!(take_off(&sys, &both, false, false).unwrap(), 2);
}

#[test]
fn the_command_for_several_keys_works_as_it_is_shown() {
    let out = printed!("several_scenario");
    let release = "heimr release trust --remove probe@test --remove other@test --yes";
    assert!(out.contains(release), "{out}");
    let commits = format!("heimr agent signers --remove {PROBE_PRINT} --remove SHA256:");
    assert!(out.contains(&commits), "{out}");
}

const AGENT: &str = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";

#[test]
fn no_signers_scenario() {
    if !child() {
        return;
    }
    let required = format!("{BASE}\n[automation]\nrequire_signed = true\n");
    let shown = |sys: &FakeSystem| {
        let (ctx, _) = load(sys);
        println!("exit {}\n==", trusted_keys::list_commits(&ctx).unwrap());
    };
    let sys = setup_as("TestMac", &required);
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &Policy::default()).unwrap();
    sys.add_file(Path::new(AGENT), b"<plist/>");
    sys.set_output(&git("config --get gpg.ssh.allowedSignersFile"), 0, "/git\n");
    shown(&sys);
    let sys = setup_as("TestMac", &required);
    sys.set_output(&git("config --get gpg.ssh.allowedSignersFile"), 0, "/git\n");
    shown(&sys);
    shown(&setup_as("TestMac", &required));
    shown(&setup_as("TestMac", BASE));
}

#[test]
fn a_mac_without_signers_of_its_own_says_what_that_means() {
    let out = printed!("no_signers_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = out.split("==").collect();
    for (at, text) in [
        (
            0,
            "the agent applies nothing and heimr sync takes nothing. exit 1",
        ),
        (
            1,
            "the file Git names as gpg.ssh.allowedSignersFile. exit 0",
        ),
        (2, "heimr sync takes nothing. exit 1"),
        (
            3,
            "takes commits without a signature, so it trusts no single keys. exit 0",
        ),
    ] {
        assert!(parts[at].contains(text), "{at} {text}: {out}");
    }
}

#[test]
fn off_leaves_a_line_for_commits_you_wrote_yourself() {
    let mine = format!("me@x namespaces=\"git\" {}\n", blob(OTHER));
    let (sys, _) = remote_mac(&format!("{mine}{}", ours(PROBE)));
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off_with(&ctx, FORGET).unwrap(), 0);
    assert_eq!(file(&sys, SIGNERS), mine);
}

#[test]
fn a_signer_goes_from_a_list_that_is_a_link() {
    let sys = with_signers("");
    let real = "/Users/test/dotfiles/signers";
    sys.add_file(
        Path::new(real),
        format!("{}{}", ours(PROBE), ours(OTHER)).as_bytes(),
    );
    sys.remove(Path::new(SIGNERS)).unwrap();
    sys.add_dir_link(Path::new(SIGNERS), Path::new(real));
    assert_eq!(take_off(&sys, &[PROBE_PRINT], true, false).unwrap(), 0);
    assert_eq!(file(&sys, real), ours(OTHER));
    assert!(sys.is_symlink(Path::new(SIGNERS)));
}
