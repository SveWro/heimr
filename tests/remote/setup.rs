use super::control::follows;
use crate::support::{child, load, printed, setup_as, text};
use heimr::agent;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::output::shell_quote;
use heimr::remote::{self, Ask, Fleet, Grant, Mode, Signer};
use heimr::setup::{self, AddArgs, ForgeKind, Offer, Prepared, SetupArgs};
use heimr::system::System;
use std::path::Path;

const FLEET_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIF6yzikcfSJ91oTsg/ndwFd24v6aDE5ikntFkjg+Zvso heimr fleet";
const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINkpihDRsHNYN9xL2F2sZBsPPO8npH5dU6VPLz9bL8/6 work laptop";
const GIT_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMj4nZvu4DEmR8KayOvBO8+MKXcaLhgWrxHua52YfhOJ heimr agent Mini";
const REPORT_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIRekYMTGeicTWVr24DCeKwJpyMNYeXf0uGx+7Q2rIkX heimr report Mini";
const FILE_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDucNY828KMbatPhTzCcfPGYrJJG6DFvnOVD1bGawCuA own@test";

const CONFIG: &str = "[machine.Pro]\n\n[machine.Mini]\n\n[machine.Air]\n";
const TARGET: &str = "me@mini";
const TIP: &str = "1111111111111111111111111111111111111111";
const AT: &str = "2222222222222222222222222222222222222222";
const SIG: &[u8] = b"-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";
const SECRETIVE: &str =
    "/Users/test/Library/Containers/com.maxgoedjen.Secretive.SecretAgent/Data/socket.ssh";

fn git(args: &str) -> String {
    format!("git -C /repo {args}")
}

fn print(line: &str) -> String {
    remote::fingerprint(&remote::parse_key(line).unwrap())
}

fn on_repo(sys: &FakeSystem) {
    sys.set_output(&git("rev-parse --is-inside-work-tree"), 0, "true\n");
    sys.set_output(&git("symbolic-ref --short -q HEAD"), 0, "main\n");
    sys.set_output(&git("config --get branch.main.remote"), 0, "origin\n");
    sys.set_output(&git("ls-files -- heimr.toml"), 0, "");
    sys.set_output_prefix(&git("diff --cached --raw"), 0, "");
    let write_tree = git("-c rebase.autoStash=false -c core.quotePath=false write-tree");
    sys.set_output(&write_tree, 0, "4b825dc\n");
}

fn at_mac(name: &str) -> FakeSystem {
    let sys = setup_as(name, CONFIG);
    on_repo(&sys);
    sys.set_output(&ssh_query(TARGET, setup::TOOLS_PROBE), 0, "tools\n");
    sys.set_output(&ssh_query(TARGET, &setup::probe()), 0, "");
    sys.add_file(Path::new("/bin/heimr"), b"heimr");
    sys.set_output("launchctl print gui/501/dev.heimr.agent", 0, "");
    sys
}

fn store_signer(sys: &FakeSystem, signer: Signer) {
    let fleet = Fleet {
        signer: Some(signer),
        ..Default::default()
    };
    sys.add_file(
        Path::new("/fleet.json"),
        &serde_json::to_vec_pretty(&fleet).unwrap(),
    );
}

fn chosen_key() -> Signer {
    Signer {
        line: FLEET_KEY.to_string(),
        file: None,
        agent: Some(SECRETIVE.to_string()),
    }
}

fn fleet_of(ctx: &Ctx) -> Fleet {
    remote::load_fleet(ctx)
}

fn socket() -> String {
    "/tmp/heimr-ssh/s".to_string()
}

fn ssh_open(target: &str) -> String {
    format!(
        "ssh -f -N -M -S {} -o ControlPersist=1800 -o ConnectTimeout=10 -o StrictHostKeyChecking=ask -o ForwardAgent=no {target}",
        socket()
    )
}

fn ssh_query(target: &str, command: &str) -> String {
    format!(
        "ssh -S {} -o ControlMaster=no -o BatchMode=yes {target} -- {command}",
        socket()
    )
}

fn ssh_session(target: &str, command: &str) -> String {
    format!(
        "ssh -t -S {} -o ControlMaster=no {target} -- {command}",
        socket()
    )
}

fn prepared(pushes: bool) -> Vec<u8> {
    serde_json::to_vec(&Prepared {
        version: "test".into(),
        git_key: GIT_KEY.into(),
        report_key: REPORT_KEY.into(),
        reaches: pushes,
        pushes,
        why: if pushes {
            String::new()
        } else {
            "git@host: Permission denied (publickey).".to_string()
        },
        ..Default::default()
    })
    .unwrap()
}

fn add_mini() -> AddArgs {
    AddArgs {
        machines: vec!["Mini".into()],
        ssh: Some(TARGET.into()),
        ..Default::default()
    }
}

fn setup_session(ctx: &Ctx, mode: &str) -> String {
    ssh_session(
        TARGET,
        &setup::there(
            ctx,
            "Mini",
            &format!(
                "remote setup --key {} --mode {mode} --driven",
                shell_quote(FLEET_KEY)
            ),
        ),
    )
}

fn prepare_query(ctx: &Ctx) -> String {
    ssh_query(TARGET, &setup::there(ctx, "Mini", "remote prepare"))
}

#[test]
fn the_key_list_shows_every_key_once_and_names_where_it_lives() {
    let sys = setup_as("Pro", CONFIG);
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output(
        "/usr/bin/ssh-add -L",
        0,
        format!("{OTHER_KEY}\n{FLEET_KEY}\nnot a key\n"),
    );
    sys.add_file(Path::new("/Users/test/.ssh/own"), b"PRIVATE");
    sys.add_file(
        Path::new("/Users/test/.ssh/own.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    sys.add_file(Path::new("/Users/test/.ssh/twice"), b"PRIVATE");
    sys.add_file(
        Path::new("/Users/test/.ssh/twice.pub"),
        format!("{OTHER_KEY}\n").as_bytes(),
    );
    sys.add_file(
        Path::new("/Users/test/.ssh/orphan.pub"),
        format!("{GIT_KEY}\n").as_bytes(),
    );
    sys.add_file(Path::new("/Users/test/.ssh/known_hosts"), b"host key\n");
    let (ctx, _) = load(&sys);
    let choices = setup::key_choices(&ctx);
    let shown: Vec<(&str, &str)> = choices
        .iter()
        .map(|c| (c.label.as_str(), c.source.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("heimr fleet", "Secretive"),
            ("work laptop", "Secretive"),
            ("own", "~/.ssh"),
        ]
    );
    assert_eq!(choices[0].signer.agent.as_deref(), Some(SECRETIVE));
    assert_eq!(choices[0].signer.file, None);
    assert_eq!(choices[2].signer.file.as_deref(), Some("~/.ssh/own"));
    assert_eq!(choices[2].signer.agent, None);
}

#[test]
fn the_key_git_signs_with_comes_before_other_keys() {
    let sys = setup_as("Pro", CONFIG);
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output(
        "/usr/bin/ssh-add -L",
        0,
        format!("{FILE_KEY}\n{OTHER_KEY}\n"),
    );
    sys.set_output(&git("config --get gpg.format"), 0, "ssh\n");
    sys.set_output(
        &git("config --get user.signingkey"),
        0,
        format!("key::{OTHER_KEY}\n"),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key_choices(&ctx)[0].label, "work laptop");
}

#[test]
fn a_private_key_file_that_git_signs_with_comes_first_too() {
    for named in ["~/.ssh/zz_key", "/Users/test/.ssh/zz_key.pub"] {
        let sys = setup_as("Pro", CONFIG);
        for (name, line) in [("aa_key", OTHER_KEY), ("zz_key", FLEET_KEY)] {
            let file = format!("/Users/test/.ssh/{name}");
            let private = b"-----BEGIN OPENSSH PRIVATE KEY-----\n";
            sys.add_file(Path::new(&file), private);
            sys.add_file(Path::new(&format!("{file}.pub")), line.as_bytes());
        }
        sys.set_output(&git("config --get gpg.format"), 0, "ssh\n");
        sys.set_output(
            &git("config --get user.signingkey"),
            0,
            format!("{named}\n"),
        );
        let (ctx, _) = load(&sys);
        let first = &setup::key_choices(&ctx)[0];
        assert_eq!((first.label.as_str(), first.first), ("zz_key", true));
    }
}

#[test]
fn an_agent_that_ssh_auth_sock_names_counts_too_and_secretive_only_once() {
    let sys = setup_as("Pro", CONFIG);
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_variable("SSH_AUTH_SOCK", SECRETIVE);
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{FILE_KEY}\n"));
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key_choices(&ctx).len(), 1);
    let elsewhere = setup_as("Pro", CONFIG);
    elsewhere.set_variable("SSH_AUTH_SOCK", "/tmp/agent.sock");
    elsewhere.set_output("/usr/bin/ssh-add -L", 0, format!("{FILE_KEY}\n"));
    let (ctx, _) = load(&elsewhere);
    let choices = setup::key_choices(&ctx);
    assert_eq!(choices[0].source, "SSH agent");
    assert_eq!(choices[0].signer.agent, None);
    assert_eq!(setup::signer_from(&ctx, FILE_KEY).unwrap().agent, None);
    let env = elsewhere.environment_of("/usr/bin/ssh-add -L").unwrap();
    assert!(
        env.contains(&("SSH_AUTH_SOCK".to_string(), "/tmp/agent.sock".to_string())),
        "{env:?}"
    );
}

#[test]
fn a_chosen_key_signs_every_request_through_its_agent() {
    let sys = at_mac("Pro");
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{FLEET_KEY}\n"));
    sys.set_answers(&["heimr fleet"]);
    sys.set_output(OFFER_SIGN, 0, SIG.to_vec());
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, None).unwrap(), 0);
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));
    let (call, ask) = request_call(&sys);
    sys.set_output(&call, 0, SIG.to_vec());
    let before = sys.calls().len();
    let err = remote::send(&ctx, &["Air".into()], &ask);
    let env = sys.environment_of(&call).expect("signed");
    assert!(
        env.contains(&("SSH_AUTH_SOCK".to_string(), SECRETIVE.to_string())),
        "{env:?} {err:?}"
    );
    assert_eq!(
        sys.removed_text(Path::new("/tmp/heimr-signing.pub"))
            .as_deref(),
        Some(format!("{FLEET_KEY}\n").as_str())
    );
    assert!(!sys.calls()[before..]
        .iter()
        .any(|c| *c == git("config --get gpg.format")));
}

fn request_call(sys: &FakeSystem) -> (String, Ask) {
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    (
        "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /tmp/heimr-signing.pub".to_string(),
        Ask {
            at: None,
            command: "plan",
            new: false,
            areas: Vec::new(),
            no_quit: false,
            runs: Default::default(),
            expires: remote::DEFAULT_EXPIRES,
            key: None,
        },
    )
}

#[test]
fn a_private_key_file_signs_by_its_path_without_an_agent() {
    let sys = at_mac("Pro");
    sys.add_file(
        Path::new("/Users/test/.ssh/own"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    sys.add_file(
        Path::new("/Users/test/.ssh/own.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    let check = "/usr/bin/ssh-keygen -Y sign -n heimr-offer -f /Users/test/.ssh/own";
    sys.set_output(check, 0, SIG.to_vec());
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, Some("~/.ssh/own")).unwrap(), 0);
    let signer = fleet_of(&ctx).signer.unwrap();
    assert_eq!(signer.line, FILE_KEY);
    assert_eq!(signer.file.as_deref(), Some("~/.ssh/own"));
    assert_eq!(signer.agent, None);
    assert!(sys.called(check));
}

fn own_key_file(sys: &FakeSystem) {
    sys.add_file(
        Path::new("/Users/test/.ssh/own"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    sys.add_file(
        Path::new("/Users/test/.ssh/own.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y sign -n heimr-offer -f /Users/test/.ssh/own",
        0,
        SIG.to_vec(),
    );
}

fn add_mini_with_own_key() -> AddArgs {
    AddArgs {
        key: Some("~/.ssh/own".into()),
        ..add_mini()
    }
}

#[test]
fn a_fleet_add_that_is_cancelled_keeps_the_key_from_before() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_answers(&["cancel"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::add(&ctx, add_mini_with_own_key()).unwrap(), 2);
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));

    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_output(&git("show @{u}:./heimr.toml"), 0, "[machine.Pro]\n");
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::add(&ctx, add_mini_with_own_key()).unwrap(), 2);
    assert!(sys.questions()[1].contains("not in the pushed repository"));
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));

    let sys = manage_mac();
    own_key_file(&sys);
    sys.set_output(&git("rev-parse @{u}"), 0, format!("{TIP}\n"));
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini_with_own_key()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(
        format!("{err:#}").contains("nothing has changed yet"),
        "{err:#}"
    );
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));
}

fn new_key_on(codes: &[(&str, &str, i32)]) -> Option<Signer> {
    let sections: String = codes
        .iter()
        .map(|(name, target, _)| format!("\n[machine.{name}]\nssh = \"{target}\"\n"))
        .collect();
    let sys = setup_as("Pro", &format!("[machine.Pro]\n{sections}"));
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    for (name, target, code) in codes {
        sys.set_output(&ssh_open(target), 0, "");
        let query = setup::there(&ctx, name, "remote prepare");
        sys.set_output(&ssh_query(target, &query), 0, prepared(true));
        let args = format!(
            "remote setup --key {} --mode settings --driven",
            shell_quote(FILE_KEY)
        );
        let session = ssh_session(target, &setup::there(&ctx, name, &args));
        sys.set_output(&session, *code, "");
    }
    let args = AddArgs {
        machines: codes.iter().map(|(name, ..)| name.to_string()).collect(),
        key: Some("~/.ssh/own".into()),
        ..Default::default()
    };
    setup::add(&ctx, args).unwrap();
    for (_, target, _) in codes {
        assert!(sys.called(&ssh_open(target)), "{:?}", sys.calls());
    }
    fleet_of(&ctx).signer
}

#[test]
fn a_new_key_that_every_mac_refuses_gives_way_to_the_one_from_before() {
    let own = |signer: Option<Signer>| signer.unwrap().line == FILE_KEY;
    for (code, kept) in [(0, true), (1, true), (2, false), (3, true), (255, true)] {
        let signer = new_key_on(&[("Mini", TARGET, code)]);
        assert_eq!(own(signer.clone()), kept, "exit {code}");
        assert_eq!(signer == Some(chosen_key()), !kept, "exit {code}");
    }
    for (mini, air, kept) in [(0, 2, true), (2, 0, true), (2, 3, true), (2, 2, false)] {
        let signer = new_key_on(&[("Mini", TARGET, mini), ("Air", "me@air", air)]);
        assert_eq!(own(signer), kept, "exit {mini} and {air}");
    }
}

#[test]
fn a_new_key_stays_when_a_step_fails_after_the_mac_took_it() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    let args = format!(
        "remote setup --key {} --mode settings --driven",
        shell_quote(FILE_KEY)
    );
    let session = ssh_session(TARGET, &setup::there(&ctx, "Mini", &args));
    sys.set_output(&session, 0, "");
    let direct = AddArgs {
        direct: true,
        ..add_mini_with_own_key()
    };
    setup::add(&ctx, direct).unwrap_err();
    assert!(sys.called(&session));
    assert_eq!(fleet_of(&ctx).signer.unwrap().line, FILE_KEY);
}

#[test]
fn a_new_key_stays_while_a_mac_set_up_by_hand_is_open() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_answers(&["settings", "s"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 255, "");
    assert_eq!(setup::add(&ctx, add_mini_with_own_key()).unwrap(), 0);
    let asked = sys.questions();
    assert!(asked.last().unwrap().contains("s if that comes later"));
    assert_eq!(fleet_of(&ctx).signer.unwrap().line, FILE_KEY);
}

#[test]
fn new_key_in_fleet_add_scenario() {
    if !child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    let session = setup_session(&ctx, "settings").replace(FLEET_KEY, FILE_KEY);
    sys.set_output(&session, 0, "");
    let code = setup::add(&ctx, add_mini_with_own_key()).unwrap();
    println!("add {code}");
    assert_eq!(fleet_of(&ctx).signer.unwrap().line, FILE_KEY);
}

#[test]
fn a_new_key_in_fleet_add_comes_with_the_note_about_the_old_one() {
    let out = printed!("new_key_in_fleet_add_scenario");
    assert!(out.contains("add 0"), "{out}");
    assert!(out.contains("own@test"), "{out}");
    assert!(
        out.contains("Macs that allow the old key refuse requests from the new one"),
        "{out}"
    );
}

fn signing_mac() -> FakeSystem {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_key_file(&sys);
    sys.add_file(
        Path::new("/repo/.git/config"),
        format!("[user]\n\tsigningkey = key::{FLEET_KEY}\n").as_bytes(),
    );
    sys.set_output(&git("config --type=bool --get commit.gpgsign"), 0, "true\n");
    sys.set_output(
        &git("config --get user.signingkey"),
        0,
        format!("key::{FLEET_KEY}\n"),
    );
    sys
}

#[test]
fn commits_still_sign_through_the_agent_of_the_old_key_after_a_change() {
    let sys = signing_mac();
    let (ctx, _) = load(&sys);
    let socket = Some(SECRETIVE.to_string());
    assert_eq!(remote::commit_signing_socket(&ctx), socket);
    for _ in 0..2 {
        assert_eq!(setup::key(&ctx, Some("~/.ssh/own")).unwrap(), 0);
        assert_eq!(fleet_of(&ctx).signer.unwrap().line, FILE_KEY);
        assert_eq!(remote::commit_signing_socket(&ctx), socket);
    }
    sys.add_file(
        Path::new("/repo/.git/config"),
        b"[user]\n\tsigningkey = ~/.ssh/own\n",
    );
    assert_eq!(remote::commit_signing_socket(&ctx), None);
}

#[test]
fn key_change_while_git_signs_scenario() {
    if !child() {
        return;
    }
    let sys = signing_mac();
    let (ctx, _) = load(&sys);
    setup::key(&ctx, Some("~/.ssh/own")).unwrap();
}

#[test]
fn fleet_key_says_that_git_still_signs_with_the_old_key() {
    let out = printed!("key_change_while_git_signs_scenario");
    assert!(
        out.contains("Git still signs the commits in this repository with the old key"),
        "{out}"
    );
    assert!(
        out.contains("heimr fleet add <machine> --mode manage"),
        "{out}"
    );
}

#[test]
fn key_change_back_while_git_signs_scenario() {
    if !child() {
        return;
    }
    let sys = signing_mac();
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{FLEET_KEY}\n"));
    sys.set_output(OFFER_SIGN, 0, SIG.to_vec());
    let (ctx, _) = load(&sys);
    setup::key(&ctx, Some("~/.ssh/own")).unwrap();
    println!("and back");
    setup::key(&ctx, Some(FLEET_KEY)).unwrap();
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));
}

#[test]
fn a_change_back_to_the_key_git_signs_with_has_no_note_about_git() {
    let out = printed!("key_change_back_while_git_signs_scenario");
    let (_, back) = out.split_once("and back").expect(&out);
    assert!(back.contains("Macs that allow the old key"), "{out}");
    assert!(!back.contains("Git still signs"), "{out}");
}

#[test]
fn a_public_file_finds_its_private_half_or_the_agent_that_holds_it() {
    let sys = at_mac("Pro");
    sys.add_file(
        Path::new("/Users/test/.ssh/own.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::signer_from(&ctx, "~/.ssh/own.pub").unwrap(),
        Signer {
            line: FILE_KEY.to_string(),
            file: None,
            agent: None
        }
    );
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{FILE_KEY}\n"));
    assert_eq!(
        setup::signer_from(&ctx, "~/.ssh/own.pub")
            .unwrap()
            .agent
            .as_deref(),
        Some(SECRETIVE)
    );
    sys.add_file(Path::new("/Users/test/.ssh/own"), b"PRIVATE");
    assert_eq!(
        setup::signer_from(&ctx, "~/.ssh/own.pub")
            .unwrap()
            .file
            .as_deref(),
        Some("~/.ssh/own")
    );
}

#[test]
fn a_key_this_mac_cannot_sign_with_is_not_kept() {
    let sys = at_mac("Pro");
    sys.set_output_full(
        "/usr/bin/ssh-keygen -Y sign -n heimr-offer -f /tmp/heimr-signing.pub",
        255,
        "",
        "Couldn't find key in agent\n",
    );
    let (ctx, _) = load(&sys);
    let err = setup::key(&ctx, Some(FLEET_KEY)).unwrap_err();
    assert!(format!("{err:#}").contains("cannot sign"), "{err:#}");
    assert!(fleet_of(&ctx).signer.is_none());
}

#[test]
fn a_new_key_in_secretive_is_taken_as_soon_as_it_appears() {
    let sys = at_mac("Pro");
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{OTHER_KEY}\n"));
    sys.set_output("open -a Secretive", 0, "");
    sys.set_output_after(
        "open -a Secretive",
        "/usr/bin/ssh-add -L",
        0,
        format!("{OTHER_KEY}\n{FLEET_KEY}\n"),
    );
    sys.set_answers(&["Create a key in Secretive", ""]);
    sys.set_output(OFFER_SIGN, 0, SIG.to_vec());
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, None).unwrap(), 0);
    assert_eq!(fleet_of(&ctx).signer, Some(chosen_key()));
    assert!(sys.questions()[1].contains("Create a key there"));
}

#[test]
fn a_new_key_that_appears_must_sign_like_any_other() {
    let sys = at_mac("Pro");
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{OTHER_KEY}\n"));
    sys.set_output("open -a Secretive", 0, "");
    sys.set_output_after(
        "open -a Secretive",
        "/usr/bin/ssh-add -L",
        0,
        format!("{OTHER_KEY}\n{FLEET_KEY}\n"),
    );
    sys.set_output(OFFER_SIGN, 1, "");
    sys.set_answers(&["Create a key in Secretive", ""]);
    let (ctx, _) = load(&sys);
    let _ = setup::key(&ctx, None);
    assert!(fleet_of(&ctx).signer.is_none());
}

#[test]
fn a_new_key_file_is_made_in_the_terminal_and_kept_by_path() {
    let sys = at_mac("Pro");
    let make =
        "/usr/bin/ssh-keygen -q -t ed25519 -C heimr fleet Pro -f /Users/test/.ssh/heimr-fleet";
    sys.set_output(make, 0, "");
    sys.set_file_after(
        make,
        Path::new("/Users/test/.ssh/heimr-fleet"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\n",
    );
    sys.set_file_after(
        make,
        Path::new("/Users/test/.ssh/heimr-fleet.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    sys.set_output(FILE_SIGN, 0, SIG.to_vec());
    sys.set_answers(&["Create a key file"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, None).unwrap(), 0);
    let signer = fleet_of(&ctx).signer.unwrap();
    assert_eq!(signer.file.as_deref(), Some("~/.ssh/heimr-fleet"));
    assert_eq!(signer.line, FILE_KEY);
}

const FILE_SIGN: &str =
    "/usr/bin/ssh-keygen -Y sign -n heimr-offer -f /Users/test/.ssh/heimr-fleet";

#[test]
fn an_existing_key_file_that_cannot_sign_is_not_kept() {
    let sys = at_mac("Pro");
    sys.add_file(
        Path::new("/Users/test/.ssh/heimr-fleet"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\n",
    );
    sys.add_file(
        Path::new("/Users/test/.ssh/heimr-fleet.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    sys.set_output_full(
        FILE_SIGN,
        255,
        "",
        "incorrect passphrase supplied to decrypt private key\n",
    );
    sys.set_answers(&["Create a key file"]);
    let (ctx, _) = load(&sys);
    assert_ne!(setup::key(&ctx, None).unwrap(), 0);
    assert!(sys.called(FILE_SIGN), "{:?}", sys.calls());
    assert!(fleet_of(&ctx).signer.is_none());
}

#[test]
fn a_mac_reached_over_ssh_is_set_up_from_here_and_its_reports_trusted() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    let session = setup_session(&ctx, "settings");
    sys.set_output(&session, 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&session), "{:?}", sys.calls());
    assert_eq!(fleet_of(&ctx).trusted["Mini"], print(REPORT_KEY));
    assert!(text(&sys).contains("ssh = \"me@mini\""), "{}", text(&sys));
    assert!(sys.called(&format!("ssh -S {} -O exit {TARGET}", socket())));
    let calls = sys.calls();
    let made = calls.iter().position(|c| c == "private dir /tmp/heimr-ssh");
    let opened = calls.iter().position(|c| c == &ssh_open(TARGET));
    let gone = calls
        .iter()
        .position(|c| c == "remove private dir /tmp/heimr-ssh");
    assert!(
        made.is_some() && made < opened && opened < gone,
        "{calls:?}"
    );
    assert!(!sys.called("pbcopy"));
    assert!(!sys.called("open"));
}

fn carrier() -> String {
    format!("{} heimr direct Pro", &GIT_KEY[..80])
}

fn direct_key(sys: &FakeSystem) {
    sys.add_file(Path::new("/direct-key"), b"PRIVATE");
    sys.add_file(
        Path::new("/direct-key.pub"),
        format!("{}\n", carrier()).as_bytes(),
    );
}

fn add_with_direct(there: i32) -> (FakeSystem, String) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    direct_key(&sys);
    let on = {
        let (ctx, _) = load(&sys);
        sys.set_output(&ssh_open(TARGET), 0, "");
        sys.set_output(&prepare_query(&ctx), 0, prepared(true));
        sys.set_output(&setup_session(&ctx, "settings"), 0, "");
        let args = format!("remote direct on --key {}", shell_quote(&carrier()));
        ssh_session(TARGET, &setup::there(&ctx, "Mini", &args))
    };
    sys.set_output(&on, there, "");
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        direct: true,
        ..add_mini()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    assert_eq!(fleet_of(&ctx).trusted["Mini"], print(REPORT_KEY));
    (sys, on)
}

#[test]
fn direct_requests_are_allowed_there_in_the_same_session() {
    let (sys, on) = add_with_direct(0);
    let calls = sys.calls();
    let at = |wanted: &str| calls.iter().position(|c| c == wanted);
    let closed = at(&format!("ssh -S {} -O exit {TARGET}", socket()));
    assert!(at(&on).is_some() && at(&on) < closed, "{calls:?}");
}

#[test]
fn a_mac_that_refuses_the_direct_key_is_still_set_up() {
    if child() {
        add_with_direct(2);
        return;
    }
    let out = printed!("a_mac_that_refuses_the_direct_key_is_still_set_up");
    assert!(out.contains("Mini takes no direct requests"), "{out}");
}

#[test]
fn a_new_key_comes_before_a_long_list_and_the_key_in_use_before_all() {
    let sys = at_mac("Pro");
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output(
        "/usr/bin/ssh-add -L",
        0,
        format!("{OTHER_KEY}\n{FILE_KEY}\n"),
    );
    sys.set_answers(&["work laptop"]);
    sys.set_output(OFFER_SIGN, 0, SIG.to_vec());
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, None).unwrap(), 0);
    assert_eq!(
        sys.last_rows(),
        [
            "Create a key in Secretive",
            "Create a key file",
            "Another key",
            "work laptop",
            "own@test",
        ]
    );
    sys.set_answers(&["work laptop"]);
    assert_eq!(setup::key(&ctx, None).unwrap(), 0);
    assert_eq!(
        sys.last_rows(),
        [
            "work laptop",
            "Create a key in Secretive",
            "Create a key file",
            "Another key",
            "own@test",
        ]
    );
    assert_eq!(setup::key_choices(&ctx)[0].source, "Secretive, in use");
}

#[test]
fn an_address_in_the_repository_never_reaches_ssh_as_an_option() {
    let sys = setup_as(
        "Pro",
        "[machine.Pro]\n\n[machine.Mini]\nssh = \"-oProxyCommand=touch /tmp/owned\"\n",
    );
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Mini".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(format!("{err:#}").contains("not a host"), "{err:#}");
    assert!(!sys.called("ssh"), "{:?}", sys.calls());
}

#[test]
fn an_answer_without_valid_keys_is_never_trusted() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let forged = serde_json::to_vec(&Prepared {
        version: "test".into(),
        git_key: GIT_KEY.into(),
        report_key: "not a key".into(),
        reaches: true,
        pushes: true,
        why: String::new(),
        ..Default::default()
    })
    .unwrap();
    sys.set_output(&prepare_query(&ctx), 0, forged);
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    assert!(fleet_of(&ctx).trusted.is_empty());
    assert!(!sys.called(&setup_session(&ctx, "settings")));
}

#[test]
fn a_failed_update_there_stops_at_once() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output_full(
        &prepare_query(&ctx),
        2,
        "",
        "FAIL  unrecognized subcommand 'prepare'\n",
    );
    let upgrade = ssh_session(TARGET, &setup::there(&ctx, "Mini", "upgrade heimr --yes"));
    sys.set_output(&upgrade, 1, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    let asked = sys
        .calls()
        .iter()
        .filter(|c| **c == prepare_query(&ctx))
        .count();
    assert_eq!(asked, 1);
}

#[test]
fn a_clone_question_never_shows_credentials_from_the_address() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "https://me:s3cret@git.example.com/me/cfg.git\n");
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output_full(
        &prepare_query(&ctx),
        1,
        "",
        "FAIL  no repository found: pass --repo\n",
    );
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    let asked = sys.questions();
    assert!(
        asked[1].contains("Clone https://git.example.com/me/cfg.git there"),
        "{asked:?}"
    );
    assert!(!asked[1].contains("s3cret"), "{asked:?}");
    assert!(
        !sys.calls().iter().any(|c| c.contains("s3cret")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_clone_there_never_carries_the_login_of_this_mac() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "https://me:s3cret@git.example.com/me/cfg.git\n");
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output_full(&prepare, 1, "", "FAIL  no repository found: pass --repo\n");
    let inner = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; heimr --machine Mini init https://git.example.com/me/cfg.git";
    let clone = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(inner)));
    sys.set_output(&clone, 128, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    assert!(sys.called(&clone), "{:?}", sys.calls());
    assert!(
        !sys.calls().iter().any(|c| c.contains("s3cret")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn the_address_from_the_config_is_used_and_not_written_again() {
    let config = "[machine.Pro]\n\n[machine.Mini]\nssh = \"me@mini\"\n";
    let sys = setup_as("Pro", config);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["read"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "read"), 0, "");
    let args = AddArgs {
        machines: vec!["Mini".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    assert_eq!(text(&sys), config);
}

#[test]
fn a_mac_without_a_way_in_for_the_agent_gets_a_deploy_key_first() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    sys.set_output(
        "ssh -G git@git.example.com",
        0,
        "user git\nhostname git.example.com\n",
    );
    sys.set_output("pbcopy", 0, "");
    sys.set_output("open https://git.example.com/me/cfg/settings/keys", 0, "");
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_outputs_in_order(
        &prepare_query(&ctx),
        &[(0, prepared(false)), (0, prepared(true))],
    );
    let session = setup_session(&ctx, "settings");
    sys.set_output(&session, 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert_eq!(sys.input_of("pbcopy").as_deref(), Some(GIT_KEY.as_bytes()));
    assert!(sys.called("open https://git.example.com/me/cfg/settings/keys"));
    let order = sys.calls();
    let asked_again = order
        .iter()
        .rposition(|c| *c == prepare_query(&ctx))
        .unwrap();
    let setup_at = order.iter().position(|c| *c == session).unwrap();
    assert!(asked_again < setup_at, "{order:?}");
}

const HTTPS_HERE: &str = "https://git.example.com:8443/me/cfg.git\n";

fn goes_over(sys: &FakeSystem, url: &str) {
    sys.set_output(&git("remote get-url origin"), 0, url);
}

#[test]
fn a_rewrite_to_https_on_this_mac_keeps_the_deploy_key_of_the_other_one() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    goes_over(&sys, HTTPS_HERE);
    sys.set_output("pbcopy", 0, "");
    let page = "open https://git.example.com:8443/me/cfg/settings/keys";
    sys.set_output(page, 0, "");
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let answers = [(0, prepared(false)), (0, prepared(true))];
    sys.set_outputs_in_order(&prepare_query(&ctx), &answers);
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert_eq!(sys.input_of("pbcopy").as_deref(), Some(GIT_KEY.as_bytes()));
    assert!(sys.called(page), "{:?}", sys.calls());
}

#[test]
fn a_new_mac_clones_the_address_as_written_and_not_the_rewrite_of_this_mac() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    goes_over(&sys, HTTPS_HERE);
    sys.set_output("pbcopy", 0, "");
    sys.set_answers(&["settings", "", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    let refused = for_clone(false, "Permission denied (publickey).");
    let answers = [(0, refused), (0, for_clone(true, ""))];
    sys.set_outputs_in_order(&url_query, &answers);
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert_eq!(sys.input_of("pbcopy").as_deref(), Some(GIT_KEY.as_bytes()));
    assert!(sys.called(&clone), "{:?}", sys.calls());
}

fn needs_a_key_here(written: &str, used: &str) -> FakeSystem {
    let sys = at_mac("Mini");
    deploy_answers(&sys, written);
    goes_over(&sys, used);
    sys.set_output("pbcopy", 0, "");
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_answers(&["s", "n"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    sys
}

#[test]
fn on_the_mac_itself_the_address_git_uses_decides_about_the_deploy_key() {
    let https = "https://git.example.com/me/cfg.git";
    assert!(needs_a_key_here(https, SSH_URL).called("pbcopy"));
    let out = printed!("rewrite_to_https_here_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains("url.<base>.insteadOf in the Git configuration of this Mac"),
        "{out}"
    );
    assert!(!out.contains("git remote set-url"), "{out}");
}

#[test]
fn rewrite_to_https_here_scenario() {
    if child() {
        assert!(!needs_a_key_here(SSH_URL, HTTPS_HERE).called("pbcopy"));
    }
}

#[test]
fn over_ssh_nothing_goes_to_the_remote_macs_clipboard() {
    let sys = at_mac("Mini");
    sys.set_variable("SSH_CONNECTION", "100.0.0.1 1 100.0.0.2 22");
    sys.add_file(Path::new("/agent-git-key"), b"PRIVATE");
    sys.add_file(
        Path::new("/agent-git-key.pub"),
        format!("{GIT_KEY}\n").as_bytes(),
    );
    report_key_files(&sys);
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    sys.set_output_full(
        &git("ls-remote --heads origin"),
        128,
        "",
        "Permission denied\n",
    );
    sys.set_answers(&["s", "n"]);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        keys: vec![FLEET_KEY.into()],
        mode: Some("read".into()),
        ..Default::default()
    };
    assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 2);
    assert!(!sys.called("pbcopy"));
    assert!(!sys.called("open"));
}

#[test]
fn when_ssh_cannot_reach_a_mac_the_step_moves_to_that_mac() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    no_branch(&sys, "requests");
    offerable(&sys);
    sys.set_answers(&["settings", "s"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 255, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&git("push --quiet --force-with-lease=refs/heads/requests:")));
    assert!(fleet_of(&ctx).trusted.is_empty());
    assert!(
        !text(&sys).contains("ssh ="),
        "an address that did not work is not kept: {}",
        text(&sys)
    );
}

#[test]
fn an_old_heimr_is_updated_with_a_yes_and_asked_again() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output_full(&prepare, 2, "", "FAIL  unrecognized subcommand 'prepare'\n");
    let upgrade = ssh_session(TARGET, &setup::there(&ctx, "Mini", "upgrade heimr --yes"));
    sys.set_output(&upgrade, 0, "");
    sys.set_output_after(&upgrade, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&upgrade), "{:?}", sys.calls());
    assert!(sys.questions()[1].contains("too old"));
}

#[test]
fn a_mac_without_the_repository_gets_a_clone_with_a_yes() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output_full(&prepare, 1, "", "FAIL  no repository found: pass --repo\n");
    let inner = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; heimr --machine Mini init git@git.example.com:me/cfg.git";
    let clone = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(inner)));
    sys.set_output(&clone, 0, "");
    sys.set_output_after(&clone, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&clone), "{:?}", sys.calls());
    assert!(sys.questions()[1].contains("no copy of the repository"));
}

#[test]
fn a_mac_without_heimr_or_a_no_there_ends_without_trust() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 127, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    assert!(fleet_of(&ctx).trusted.is_empty());

    let declined = at_mac("Pro");
    store_signer(&declined, chosen_key());
    declined.set_answers(&["settings"]);
    let (ctx, _) = load(&declined);
    declined.set_output(&ssh_open(TARGET), 0, "");
    declined.set_output(&prepare_query(&ctx), 0, prepared(true));
    declined.set_output(&setup_session(&ctx, "settings"), 2, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 2);
    assert!(fleet_of(&ctx).trusted.is_empty());
}

#[test]
fn fleet_add_refuses_what_it_cannot_do() {
    let sys = at_mac("Pro");
    let (ctx, _) = load(&sys);
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 2);

    sys.set_answers(&["unused"]);
    let unknown = AddArgs {
        machines: vec!["Nobody".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, unknown).unwrap_err();
    assert!(format!("{err:#}").contains("no machine Nobody"), "{err:#}");
    let this = AddArgs {
        machines: vec!["Pro".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, this).unwrap_err();
    assert!(format!("{err:#}").contains("this Mac"), "{err:#}");
    let two = AddArgs {
        machines: vec!["Mini".into(), "Air".into()],
        ssh: Some(TARGET.into()),
        ..Default::default()
    };
    let err = setup::add(&ctx, two).unwrap_err();
    assert!(format!("{err:#}").contains("--ssh"), "{err:#}");
    let every = AddArgs {
        machines: vec!["*".into()],
        ssh: Some(TARGET.into()),
        ..Default::default()
    };
    let err = setup::add(&ctx, every).unwrap_err();
    assert!(format!("{err:#}").contains("--ssh"), "{err:#}");
    for (machines, except, why) in [
        ("M*", Some("Mini"), "--except leaves no machine"),
        ("@build", None, "has no profiles"),
        ("Mini", Some("Nope"), "--except names Nope"),
    ] {
        let args = AddArgs {
            machines: vec![machines.into()],
            except: except.map(Into::into),
            ..Default::default()
        };
        let err = setup::add(&ctx, args).unwrap_err();
        assert!(format!("{err:#}").contains(why), "{machines}: {err:#}");
    }
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let option = AddArgs {
        machines: vec!["Mini".into()],
        ssh: Some("-oProxyCommand=touch /tmp/owned".into()),
        ..Default::default()
    };
    let err = setup::add(&ctx, option).unwrap_err();
    assert!(format!("{err:#}").contains("not a host"), "{err:#}");
    assert!(!sys.called("ssh"), "{:?}", sys.calls());
    assert!(!text(&sys).contains("ProxyCommand"));
}

#[test]
fn without_a_name_fleet_add_offers_the_macs_not_trusted_yet() {
    let sys = at_mac("Pro");
    let fleet = Fleet {
        signer: Some(chosen_key()),
        trusted: [("Air".to_string(), print(REPORT_KEY))]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    sys.add_file(
        Path::new("/fleet.json"),
        &serde_json::to_vec_pretty(&fleet).unwrap(),
    );
    sys.set_answers(&["settings", "me@mini"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, AddArgs::default()).unwrap(), 0);
    assert!(sys.called(&setup_session(&ctx, "settings")));

    sys.set_answers(&["unused"]);
    let (ctx, _) = load(&sys);
    let mut fleet = fleet_of(&ctx);
    fleet.trusted.insert("Mini".into(), print(REPORT_KEY));
    sys.add_file(
        Path::new("/fleet.json"),
        &serde_json::to_vec_pretty(&fleet).unwrap(),
    );
    let before = sys.calls().len();
    assert_eq!(setup::add(&ctx, AddArgs::default()).unwrap(), 0);
    assert_eq!(
        sys.calls()[before..]
            .iter()
            .filter(|c| c.starts_with("ssh"))
            .count(),
        0
    );
}

fn no_branch(sys: &FakeSystem, branch: &str) {
    sys.set_output_full(
        &git(&format!(
            "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/{branch}:refs/heimr/{branch}"
        )),
        128,
        "",
        &format!("fatal: couldn't find remote ref {branch}\n"),
    );
}

fn fetch_reports_cmd() -> String {
    git("fetch --quiet --no-tags --no-write-fetch-head --prune origin +refs/heads/heimr/reports/")
}

fn report_tip(sys: &FakeSystem, machine: &str, commit: &str) {
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    branch_tip(sys, &format!("heimr/reports/{machine}"), commit);
    sys.set_output(
        &git(&format!(
            "rev-parse --verify --quiet refs/heimr/report/{machine}/at^{{commit}}"
        )),
        0,
        format!("{commit}\n"),
    );
}

fn branch_tip(sys: &FakeSystem, branch: &str, commit: &str) {
    sys.set_output(
        &git(&format!(
            "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/{branch}:refs/heimr/{branch}"
        )),
        0,
        "",
    );
    sys.set_output(
        &git(&format!(
            "rev-parse --verify --quiet refs/heimr/{branch}^{{commit}}"
        )),
        0,
        format!("{commit}\n"),
    );
}

fn blob(sys: &FakeSystem, commit: &str, path: &str, bytes: &[u8]) {
    sys.set_output(
        &git(&format!("cat-file -s {commit}:{path}")),
        0,
        format!("{}\n", bytes.len()),
    );
    sys.set_output(
        &git(&format!("cat-file blob {commit}:{path}")),
        0,
        bytes.to_vec(),
    );
}

const IDENTITY: &str = "git -C /repo -c rebase.autoStash=false -c core.quotePath=false -c user.useConfigOnly=true var GIT_COMMITTER_IDENT";

const OFFER_SIGN: &str = "/usr/bin/ssh-keygen -Y sign -n heimr-offer -f /tmp/heimr-signing.pub";
const OFFER_VERIFY: &str = "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-report-signers -I report -n heimr-offer -s /tmp/heimr-report.sig";
const REPORT_VERIFY: &str = "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-report-signers -I report -n heimr-report -s /tmp/heimr-report.sig";

fn offerable(sys: &FakeSystem) {
    sys.set_output(OFFER_SIGN, 0, SIG.to_vec());
    sys.set_output(&git("read-tree --empty"), 0, "");
    sys.set_output(&git("hash-object -w --stdin"), 0, "aaaa\n");
    sys.set_output_prefix(&git("update-index --add --replace --cacheinfo"), 0, "");
    sys.set_output(&git("write-tree"), 0, "tttt\n");
    sys.set_output(
        &git("commit-tree tttt --no-gpg-sign -m heimr: key offered by Pro"),
        0,
        "cccc\n",
    );
    sys.set_output(
        &git(
            "push --quiet --force-with-lease=refs/heads/requests: origin cccc:refs/heads/requests",
        ),
        0,
        "",
    );
    sys.set_output("pbcopy", 0, "");
}

#[test]
fn a_mac_without_ssh_finds_the_key_in_the_repository() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    no_branch(&sys, "requests");
    offerable(&sys);
    sys.set_answers(&["settings", "", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        web: Some("https://git.example.com/".into()),
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    let offer: Offer = serde_json::from_slice(&sys.input_of(OFFER_SIGN).unwrap()).unwrap();
    assert_eq!(offer.by, "Pro");
    assert_eq!(offer.key, FLEET_KEY);
    assert_eq!(offer.web.as_deref(), Some("https://git.example.com"));
    assert_eq!(
        sys.input_of("pbcopy").as_deref(),
        Some(FLEET_KEY.as_bytes())
    );
    assert!(sys.called(&git("push --quiet --force-with-lease=refs/heads/requests:")));
    assert!(!text(&sys).contains("ssh ="), "{}", text(&sys));
    assert!(fleet_of(&ctx).trusted.is_empty());
}

#[test]
fn an_offer_that_is_still_fresh_costs_no_second_signature() {
    let sys = at_mac("Pro");
    let fleet = Fleet {
        signer: Some(chosen_key()),
        web: Some("https://git.example.com".into()),
        web_host: Some("git.example.com".into()),
        web_confirmed: true,
        ..Default::default()
    };
    sys.add_file(
        Path::new("/fleet.json"),
        &serde_json::to_vec_pretty(&fleet).unwrap(),
    );
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    waiting_offer(&sys, &offer_from("Pro", agent::now() - 60));
    sys.set_answers(&["settings", "", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    assert!(!sys.called(OFFER_SIGN), "{:?}", sys.calls());
}

#[test]
fn when_the_mac_is_done_its_report_key_is_compared_and_trusted() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    no_branch(&sys, "requests");
    offerable(&sys);
    report_waits(&sys);
    let tips = [AT, AT, TIP].map(|tip| (0, format!("{tip}\n").into_bytes()));
    sys.set_outputs_in_order(&git(AIR_REPORT), &tips);
    sys.set_answers(&["settings", "", "", "y"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    assert_eq!(fleet_of(&ctx).trusted["Air"], print(REPORT_KEY));
    let asked = sys.questions();
    assert!(asked[3].contains(&print(REPORT_KEY)), "{asked:?}");
}

const AIR_REPORT: &str = "rev-parse --verify --quiet refs/heimr/heimr/reports/Air^{commit}";

fn add_air_with_a_report_from_before(sys: &FakeSystem, answers: &[&str]) -> i32 {
    store_signer(sys, chosen_key());
    no_branch(sys, "requests");
    offerable(sys);
    report_waits(sys);
    sys.set_answers(&[&["settings", "", ""], answers].concat());
    let (ctx, _) = load(sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        ..Default::default()
    };
    setup::add(&ctx, args).unwrap()
}

#[test]
fn a_report_from_before_does_not_make_a_mac_without_ssh_ready() {
    for (unread, answers, code) in [
        (false, vec![""], 1),
        (true, vec![""], 1),
        (false, vec!["y", "y"], 0),
    ] {
        let sys = at_mac("Pro");
        follows(&sys, OWN_URL);
        if unread {
            let fetch = "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Air:refs/heimr/heimr/reports/Air";
            sys.set_output_sequence(&git(fetch), &[128, 0]);
        }
        let ended = add_air_with_a_report_from_before(&sys, &answers);
        let asked = sys.questions();
        assert_eq!(ended, code, "{asked:?}");
        assert!(
            asked[3].contains(OWN_URL) && asked[3].contains("same server"),
            "{asked:?}"
        );
        let (ctx, _) = load(&sys);
        assert_eq!(fleet_of(&ctx).trusted.contains_key("Air"), code == 0);
    }
}

#[test]
fn a_report_from_before_scenario() {
    if child() {
        let sys = at_mac("Pro");
        follows(&sys, OWN_URL);
        let written = git("config --get remote.origin.url");
        sys.set_output(&written, 0, "work:config.git\n");
        add_air_with_a_report_from_before(&sys, &["n"]);
    }
}

#[test]
fn a_mac_without_ssh_on_the_old_server_gets_the_command_that_moves_it() {
    let out = printed!("a_report_from_before_scenario");
    let way =
        format!("cd ~/.config/heimr/repo && git remote set-url origin {OWN_URL} && git fetch");
    assert!(out.contains(&way), "{out}");
    assert!(out.contains("Air not set up"), "{out}");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains("heimr asks even when nothing is wrong"),
        "{out}"
    );
}

#[test]
fn a_new_report_gets_fifteen_seconds_before_the_earlier_one_counts() {
    let sys = at_mac("Pro");
    follows(&sys, OWN_URL);
    add_air_with_a_report_from_before(&sys, &["y", "y"]);
    let mut pauses = sys.calls();
    pauses.retain(|c| c.starts_with("pause"));
    assert_eq!(pauses, ["pause 5000"; 3]);
}

fn add_named(machines: &[&str]) -> AddArgs {
    AddArgs {
        machines: machines.iter().map(|m| m.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn a_wrong_mac_or_mode_counts_as_wrong_use() {
    let in_mode = |mode: &str| AddArgs {
        mode: Some(mode.into()),
        ..add_named(&["Mini"])
    };
    let at = |machines: &[&str], ssh: &str| AddArgs {
        ssh: Some(ssh.into()),
        ..add_named(machines)
    };
    let sys = setup_as(
        "Pro",
        &format!("{CONFIG}\n[machine.Desk]\ncontrol = true\n"),
    );
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&[""]);
    let (ctx, _) = load(&sys);
    let no_profile = AddArgs {
        profiles: vec!["none".into()],
        mode: Some("settings".into()),
        ..at(&["Node"], "me@node")
    };
    for args in [
        add_named(&["Nope"]),
        add_named(&["N*"]),
        add_named(&["Pro"]),
        add_named(&["Desk"]),
        add_named(&["mini"]),
        in_mode("banana"),
        in_mode("off"),
        at(&["Mini", "Air"], "me@mini"),
        at(&[], "me@mini"),
        at(&["Mini"], "-oProxyCommand=x"),
        no_profile,
    ] {
        let shown = format!("{args:?}");
        let err = setup::add(&ctx, args).expect_err(&shown);
        assert!(err.is::<heimr::ui::WrongUse>(), "{shown}: {err:#}");
    }
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&[""]);
    let (ctx, _) = load(&sys);
    for mode in ["banana", "off"] {
        let err = setup::setup(&ctx, with_key(mode), "/bin/heimr").unwrap_err();
        assert!(err.is::<heimr::ui::WrongUse>(), "{mode}: {err:#}");
    }
}

fn report_waits(sys: &FakeSystem) {
    report_written_for(sys, "Air");
}

fn report_written_for(sys: &FakeSystem, machine: &str) {
    let body = serde_json::to_vec_pretty(&agent::Report {
        machine: machine.into(),
        at: agent::now(),
        ok: true,
        key: Some(REPORT_KEY.into()),
        ..Default::default()
    })
    .unwrap();
    report_tip(sys, "Air", TIP);
    blob(sys, TIP, "reports/Air.json", &body);
    blob(sys, TIP, "reports/Air.json.sig", SIG);
    sys.set_output(REPORT_VERIFY, 0, "Good\n");
}

#[test]
fn return_alone_does_not_trust_the_key_of_a_report() {
    let sys = at_mac("Pro");
    report_waits(&sys);
    sys.set_answers(&[""]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
    assert_eq!(sys.questions().len(), 1);
    assert!(fleet_of(&ctx).trusted.is_empty());
}

#[test]
fn fleet_trust_without_a_fingerprint_asks_you_to_compare_it() {
    let sys = at_mac("Pro");
    report_waits(&sys);
    sys.set_answers(&["n"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
    assert!(fleet_of(&ctx).trusted.is_empty());
    sys.set_answers(&["y"]);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 0);
    assert_eq!(fleet_of(&ctx).trusted["Air"], print(REPORT_KEY));
    assert!(setup::trust(&ctx, "Nobody").is_err());
    let quiet = at_mac("Pro");
    let (ctx, _) = load(&quiet);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
}

#[test]
fn a_report_with_a_bad_signature_is_never_offered_for_comparing() {
    let sys = at_mac("Pro");
    report_waits(&sys);
    sys.set_output(REPORT_VERIFY, 1, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
    assert!(fleet_of(&ctx).trusted.is_empty());
    assert!(sys.questions().is_empty(), "{:?}", sys.questions());
}

#[test]
fn no_report_yet_is_looked_for_a_while_and_then_left_for_later() {
    let sys = at_mac("Pro");
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    no_branch(&sys, "heimr/reports/Air");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
    let pauses = sys
        .calls()
        .iter()
        .filter(|c| c.starts_with("pause"))
        .count();
    assert_eq!(pauses, 11);
}

fn report_key_files(sys: &FakeSystem) {
    sys.add_file(Path::new("/remote-key"), b"PRIVATE");
    sys.add_file(
        Path::new("/remote-key.pub"),
        format!("{REPORT_KEY}\n").as_bytes(),
    );
}

fn target_ready(sys: &FakeSystem) {
    sys.add_file(Path::new("/agent-git-key"), b"PRIVATE");
    sys.add_file(
        Path::new("/agent-git-key.pub"),
        format!("{GIT_KEY}\n").as_bytes(),
    );
    report_key_files(sys);
    sys.set_output(&git("rev-list HEAD..@{u}"), 0, "");
    sys.set_output(&git("ls-remote --heads origin"), 0, "");
    sys.set_output(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        0,
        "",
    );
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "/usr/bin/ssh-keygen -y -P  -f /agent-git-key",
        0,
        format!("{GIT_KEY}\n"),
    );
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        0,
        "",
    );
    sys.set_output(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.poll.plist",
        0,
        "",
    );
    sys.set_output("launchctl print gui/501/dev.heimr.agent", 0, "");
}

fn grant_of(sys: &FakeSystem) -> Option<Grant> {
    sys.file_text(Path::new("/remote.json"))
        .map(|t| serde_json::from_str(&t).unwrap())
}

fn with_key(mode: &str) -> SetupArgs {
    SetupArgs {
        keys: vec![FLEET_KEY.into()],
        mode: Some(mode.into()),
        ..Default::default()
    }
}

#[test]
fn remote_setup_installs_the_agent_with_its_own_key_and_switches_on() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let grant = grant_of(&sys).expect("a grant");
    assert_eq!(grant.mode, "settings");
    assert_eq!(grant.keys, [FLEET_KEY]);
    assert_eq!(grant.poll, remote::DEFAULT_POLL);
    let memo = remote::load_memo(&ctx);
    assert!(sys.exists(&remote::memo_path(&ctx)));
    assert_eq!(memo.seq, grant.granted.saturating_sub(300) * 1000);
    let policy = agent::load_policy(&ctx).unwrap();
    assert_eq!(policy.git_key.as_deref(), Some("/agent-git-key"));
    assert_eq!(policy.signers, None);
    assert!(!policy.require_signed);
    let plist = sys
        .file_text(Path::new(
            "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        ))
        .expect("the agent");
    assert!(plist.contains("GIT_SSH_COMMAND"), "{plist}");
    assert!(sys
        .file(Path::new(
            "/Users/test/Library/LaunchAgents/dev.heimr.poll.plist"
        ))
        .is_some());
}

#[test]
fn saying_no_at_the_mac_changes_nothing() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["n"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        2
    );
    assert!(grant_of(&sys).is_none());
    assert!(sys
        .file(Path::new(
            "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist"
        ))
        .is_none());
    assert!(!sys.called("launchctl"));
}

#[test]
fn without_a_person_at_the_mac_nothing_is_switched_on() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        2
    );
    assert!(grant_of(&sys).is_none());
    assert!(
        !sys.called(&git("ls-remote")),
        "it stops before it does anything: {:?}",
        sys.calls()
    );
}

#[test]
fn a_second_mac_that_may_steer_joins_the_first_and_keeps_its_terms() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let until = agent::now() + 3600;
    let old = Grant {
        mode: "settings".into(),
        keys: vec![OTHER_KEY.into()],
        areas: vec!["dock".into()],
        until: Some(until),
        poll: 120,
        granted: 1,
    };
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(&old).unwrap(),
    );
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let grant = grant_of(&sys).unwrap();
    assert_eq!(grant.keys, [OTHER_KEY, FLEET_KEY]);
    assert_eq!(grant.areas, ["dock"]);
    assert_eq!(grant.until, Some(until));
    assert_eq!(grant.poll, 120);
}

#[test]
fn going_through_setup_again_with_nothing_new_asks_nothing() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let asked = sys.questions().len();
    let before = sys.calls().len();
    sys.set_answers(&["unused"]);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(sys.questions().len(), asked);
    assert!(!sys.calls()[before..]
        .iter()
        .any(|c| c.starts_with("launchctl boot")));
}

#[test]
fn going_through_setup_again_starts_a_count_that_lay_ahead_of_the_clock_again() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let ahead = (agent::now() + 86400) * 1000;
    let mut memo = remote::load_memo(&ctx);
    memo.seq = ahead;
    let kept = serde_json::to_vec(&memo).unwrap();
    sys.add_file(&remote::memo_path(&ctx), &kept);
    sys.set_answers(&["y"]);
    assert_eq!(run(), 0);
    assert!(remote::load_memo(&ctx).seq < ahead);
}

#[test]
fn setup_after_a_move_drops_the_permission_of_the_old_folder() {
    for (repo, failing) in [("/moved", false), ("/repo", false), ("/moved", true)] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        let words = ["/bin/heimr", "--repo", repo, "--state", "/state-old.json"];
        let array: String = words.map(|w| format!("<string>{w}</string>")).concat();
        let job = format!("<plist version=\"1.0\"><dict><key>ProgramArguments</key><array>{array}</array></dict></plist>");
        sys.add_file(&agent::plist_path(&ctx), job.as_bytes());
        let old = Path::new("/remote-old.json");
        sys.add_file(old, b"{}");
        if failing {
            let plist = agent::plist_path(&ctx);
            let start = format!("launchctl bootstrap gui/501 {}", plist.display());
            sys.set_output(&start, 5, "");
        }
        let done = setup::setup(&ctx, with_key("settings"), "/bin/heimr");
        assert_eq!(done.is_err(), failing, "{:?}", sys.calls());
        assert_eq!(sys.exists(old), failing, "{repo}");
        assert_eq!(grant_of(&sys).is_some(), !failing);
    }
}

#[test]
fn going_through_setup_again_still_installs_the_background_agent_it_was_asked_for() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let before = sys.calls().len();
    sys.set_answers(&["unused"]);
    let again = SetupArgs {
        background: true,
        ..with_key("settings")
    };
    let outcome = setup::setup(&ctx, again, "/bin/heimr");
    assert!(
        sys.calls()[before..]
            .iter()
            .any(|c| c.starts_with("id -un")),
        "{outcome:?} {:?}",
        &sys.calls()[before..]
    );
}

#[test]
fn going_through_setup_again_still_says_when_the_agent_holds_back() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        0
    );
    let asked = sys.questions().len();
    sys.set_output(&commit_check("/allowed-signers", "HEAD"), 1, "");
    sys.set_answers(&["unused"]);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        setup::HELD_BACK
    );
    assert_eq!(sys.questions().len(), asked);
}

#[test]
fn mode_manage_takes_the_interval_from_the_commits_it_catches_up_with() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    one_signed_commit_comes_in(&sys);
    sys.set_output(
        &git("show aaaaaaa1111:./heimr.toml"),
        0,
        format!("{CONFIG}\n[automation]\ninterval = 1800\n"),
    );
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        0
    );
    let plist = sys
        .file_text(Path::new(
            "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist",
        ))
        .expect("the agent");
    assert!(
        plist.contains("<key>StartInterval</key><integer>1800</integer>"),
        "{plist}"
    );
}

#[test]
fn mode_manage_writes_the_allowed_signers_before_it_catches_up() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    one_signed_commit_comes_in(&sys);
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        0
    );
    let key = remote::parse_key(FLEET_KEY).unwrap();
    assert_eq!(
        sys.file_text(Path::new("/allowed-signers")).unwrap(),
        format!("heimr namespaces=\"git\" {} {}\n", key.kind, key.blob)
    );
    let policy = agent::load_policy(&ctx).unwrap();
    assert_eq!(policy.signers.as_deref(), Some("/allowed-signers"));
    assert!(policy.require_signed);
    let fetch_env = sys.environment_of(&git("fetch --quiet --no-tags")).unwrap();
    assert!(
        fetch_env
            .iter()
            .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains("/agent-git-key")),
        "{fetch_env:?}"
    );
    let order = sys.calls();
    let at = |call: &str| order.iter().position(|c| c == call).unwrap();
    let merged = at(&git("merge --ff-only --quiet aaaaaaa1111"));
    assert!(at(&verify) < at("write /allowed-signers"), "{order:?}");
    assert!(at("write /allowed-signers") < merged, "{order:?}");
}

#[test]
fn mode_manage_catches_up_only_with_the_branch_it_follows() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("symbolic-ref -q HEAD"), 0, "refs/heads/main\n");
    sys.set_output(
        &git("for-each-ref --format=%(upstream:remotename) %(upstream:remoteref) %(upstream) refs/heads/main"),
        0,
        "origin refs/heads/main refs/remotes/origin/main\n",
    );
    let fetch = git("fetch --quiet --no-tags origin +refs/heads/main:refs/heimr/upstream");
    let settle = git("update-ref refs/remotes/origin/main refs/heimr/upstream");
    let merge = git("merge --ff-only --quiet aaaaaaa1111");
    one_signed_commit_comes_in(&sys);
    for command in [&fetch, &settle, &merge] {
        sys.set_output(command, 0, "");
    }
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    let calls = sys.calls();
    let at = |command: &String| calls.iter().position(|c| c == command);
    assert!(at(&fetch).is_some(), "{calls:?}");
    assert!(at(&fetch) < at(&settle), "{calls:?}");
    assert!(at(&settle) < at(&merge), "{calls:?}");
}

#[test]
fn mode_manage_takes_nothing_when_one_of_the_new_commits_is_unsigned() {
    for unsigned in [
        None,
        Some("aaaaaaa1111"),
        Some("bbbbbbb2222"),
        Some("ccccccc3333"),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        catches_up(&sys);
        one_signed_commit_comes_in(&sys);
        let new = ["aaaaaaa1111", "bbbbbbb2222", "ccccccc3333"];
        sys.set_output(&git("rev-list HEAD..@{u}"), 0, new.join("\n") + "\n");
        for commit in new {
            let check = commit_check("/tmp/heimr-allowed-signers", commit);
            sys.set_output(&check, i32::from(unsigned == Some(commit)), "");
        }
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
        let merges = |c: &String| c.contains(" merge ");
        let merged = sys.calls().iter().any(merges);
        assert_eq!(
            merged,
            unsigned.is_none(),
            "{unsigned:?}: {:?}",
            sys.calls()
        );
        assert!(agent::load_policy(&ctx).unwrap().require_signed);
    }
}

#[test]
fn mode_manage_takes_no_signed_commit_whose_heimr_toml_does_not_load() {
    let show = git("show aaaaaaa1111:./heimr.toml");
    let list = git("ls-tree -r -z --full-tree aaaaaaa1111");
    let link = "120000 blob 0a1b2c3d\theimr.toml\0";
    for (command, code, answer, taken) in [
        (&show, 0, CONFIG, true),
        (&show, 0, "[machine.Mini\n", false),
        (&show, 0, "[machine.Pro]\n", false),
        (&show, 128, "", false),
        (&list, 0, link, false),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        catches_up(&sys);
        one_signed_commit_comes_in(&sys);
        sys.set_output(command, code, answer);
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        let ended = setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
        assert_eq!(ended == 0, taken, "{answer}");
        assert_eq!(ended == setup::HELD_BACK, !taken, "{answer}");
        let merged = sys.called(&git("merge --ff-only --quiet aaaaaaa1111"));
        assert_eq!(merged, taken, "{answer}");
        assert!(agent::load_policy(&ctx).unwrap().require_signed);
    }
}

#[test]
fn mode_manage_merges_nothing_when_the_fetch_fails() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(
        &git("fetch --quiet --no-tags"),
        1,
        "",
        "fatal: could not read\n",
    );
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let _ = setup::setup(&ctx, with_key("manage"), "/bin/heimr");
    let merged = |c: &String| c.contains(" merge ");
    assert!(!sys.calls().iter().any(merged), "{:?}", sys.calls());
}

#[test]
fn remote_setup_ends_with_3_while_the_agent_holds_back() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        setup::HELD_BACK
    );
}

#[test]
fn only_commands_that_sign_get_the_socket_even_behind_options() {
    assert!(heimr::repo::signs(&[
        "-c", "a=b", "-c", "c=d", "rebase", "--quiet", "x"
    ]));
    assert!(heimr::repo::signs(&["commit", "-m", "x"]));
    assert!(!heimr::repo::signs(&[
        "-c",
        "user.useConfigOnly=true",
        "var",
        "GIT_COMMITTER_IDENT"
    ]));
    assert!(!heimr::repo::signs(&["push", "origin"]));
}

#[test]
fn an_existing_signers_file_keeps_its_lines_and_gets_each_key_once() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let policy = agent::Policy {
        signers: Some("/mine".into()),
        ..Default::default()
    };
    sys.add_file(
        Path::new("/agent.json"),
        &serde_json::to_vec_pretty(&policy).unwrap(),
    );
    sys.add_file(Path::new("/mine"), b"me ssh-ed25519 AAAAold");
    sys.set_output(
        &git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD"),
        0,
        "",
    );
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        0
    );
    let key = remote::parse_key(FLEET_KEY).unwrap();
    assert_eq!(
        sys.file_text(Path::new("/mine")).unwrap(),
        format!(
            "me ssh-ed25519 AAAAold\nheimr namespaces=\"git\" {} {}\n",
            key.kind, key.blob
        )
    );
}

#[test]
fn a_signers_line_that_does_not_count_for_commits_gets_one_that_does() {
    let key = remote::parse_key(FLEET_KEY).unwrap();
    let (kind, blob) = (&key.kind, &key.blob);
    let own = format!("heimr namespaces=\"git\" {kind} {blob}\n");
    let cases = [
        (format!("#me {kind} {blob}\n"), "after"),
        (format!("  # {kind} {blob}\n"), "after"),
        (format!("me namespaces=\"file\" {kind} {blob}\n"), "before"),
        (format!("me cert-authority {kind} {blob}\n"), "before"),
        (format!("me {kind} {blob} laptop\n"), "none"),
        (
            format!("me namespaces=\"file,git\" {kind} {blob}\n"),
            "none",
        ),
        (
            format!("me valid-before=\"20200101\" {kind} {blob}\n"),
            "none",
        ),
        (own.clone(), "none"),
    ];
    for (line, place) in cases {
        let sys = at_mac("Mini");
        target_ready(&sys);
        catches_up(&sys);
        let policy = agent::Policy {
            signers: Some("/mine".into()),
            ..Default::default()
        };
        let policy = serde_json::to_vec_pretty(&policy).unwrap();
        sys.add_file(Path::new("/agent.json"), &policy);
        sys.add_file(Path::new("/mine"), line.as_bytes());
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
        let wanted = match place {
            "after" => format!("{line}{own}"),
            "before" => format!("{own}{line}"),
            _ => line.clone(),
        };
        assert_eq!(sys.file_text(Path::new("/mine")).unwrap(), wanted);
    }
}

fn offer_from(by: &str, issued: u64) -> Offer {
    Offer {
        by: by.into(),
        key: FLEET_KEY.into(),
        web: Some("https://git.example.com".into()),
        issued,
    }
}

fn waiting_offer(sys: &FakeSystem, offer: &Offer) {
    branch_tip(sys, "requests", TIP);
    blob(
        sys,
        TIP,
        "offer.json",
        &serde_json::to_vec_pretty(offer).unwrap(),
    );
    blob(sys, TIP, "offer.sig", SIG);
    sys.set_output(OFFER_VERIFY, 0, "Good\n");
}

fn code() -> String {
    print(FLEET_KEY)
        .strip_prefix("SHA256:")
        .unwrap()
        .chars()
        .take(12)
        .collect()
}

#[test]
fn the_key_from_the_repository_counts_only_with_the_code_from_the_other_screen() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    waiting_offer(&sys, &offer_from("Pro", agent::now() + 120));
    sys.set_answers(&[&code(), "settings", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(grant_of(&sys).unwrap().keys, [FLEET_KEY]);
    assert!(
        !sys.questions()[0].contains(&code()),
        "{:?}",
        sys.questions()
    );
}

#[test]
fn setup_reads_the_offer_with_the_key_of_the_agent_when_yours_is_refused() {
    let fetch = git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/requests");
    for keyed in [true, false] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        waiting_offer(&sys, &offer_from("Pro", agent::now()));
        sys.set_output_sequence(&fetch, &[128, 0]);
        let (ctx, _) = load(&sys);
        let policy = agent::Policy {
            git_key: keyed.then(|| "/agent-git-key".into()),
            ..Default::default()
        };
        agent::save_policy(&ctx, &policy).unwrap();
        let found = setup::read_offer(&ctx);
        assert_eq!(found.is_ok_and(|o| o.is_some()), keyed);
        let with_key: Vec<bool> = sys
            .environments_of(&fetch)
            .iter()
            .map(|env| env.iter().any(|(k, _)| k == "GIT_SSH_COMMAND"))
            .collect();
        let wanted: &[bool] = if keyed { &[false, true] } else { &[false] };
        assert_eq!(with_key, wanted, "your own access is first");
    }
}

#[test]
fn a_wrong_code_leaves_the_offered_key_out_and_asks_for_one_by_hand() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    waiting_offer(&sys, &offer_from("Pro", agent::now()));
    sys.set_answers(&["AAAAAAAA", ""]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
        2
    );
    assert!(grant_of(&sys).is_none());
    assert!(sys.questions()[1].contains("Public key"));
}

#[test]
fn a_part_of_the_code_does_not_take_the_offered_key() {
    for typed in ["", &code()[..4]] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        waiting_offer(&sys, &offer_from("Pro", agent::now()));
        sys.set_answers(&[typed, "", "settings", "y"]);
        let (ctx, _) = load(&sys);
        let code = setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap();
        assert_eq!(code, 2, "{typed:?}");
        assert!(grant_of(&sys).is_none(), "{typed:?}");
        assert!(sys.questions()[1].contains("Public key"), "{typed:?}");
    }
}

#[test]
fn a_key_offered_with_a_bad_signature_long_ago_or_ahead_of_time_is_not_shown() {
    for (issued, verified) in [
        (agent::now(), 1),
        (agent::now() - remote::MAX_LIFETIME - 10, 0),
        (agent::now() + 24 * 3600, 0),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        waiting_offer(&sys, &offer_from("Pro", issued));
        sys.set_output(OFFER_VERIFY, verified, "");
        sys.set_answers(&[""]);
        let (ctx, _) = load(&sys);
        assert_eq!(
            setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
            2
        );
        let asked = sys.questions();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].contains("Public key"), "{asked:?}");
    }
}

#[test]
fn a_mac_does_not_take_its_own_offer() {
    let sys = at_mac("Pro");
    target_ready(&sys);
    waiting_offer(&sys, &offer_from("Pro", agent::now()));
    sys.set_answers(&[""]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
        2
    );
    assert!(sys.questions()[0].contains("Public key"));
}

#[test]
fn at_the_mac_itself_the_deploy_key_step_uses_the_web_address_from_the_offer() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    waiting_offer(&sys, &offer_from("Pro", agent::now()));
    follows(&sys, "forgejo:me/cfg.git\n");
    sys.set_output("ssh -G forgejo", 0, "hostname 100.80.0.1\nport 2222\n");
    sys.set_output("pbcopy", 0, "");
    sys.set_output("open https://git.example.com/me/cfg/settings/keys", 0, "");
    let list = git("ls-remote --heads origin");
    sys.set_outputs_in_order(&list, &[(128, Vec::new()), (0, Vec::new())]);
    sys.set_answers(&[&code(), "settings", "", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(sys.input_of("pbcopy").as_deref(), Some(GIT_KEY.as_bytes()));
    assert!(sys.called("open https://git.example.com/me/cfg/settings/keys"));
    assert!(sys.questions()[2].contains("Return when it is added"));
}

#[test]
fn an_offer_names_no_web_address_without_the_typed_fingerprint() {
    let sys = at_mac("Mini");
    deploy_answers(&sys, "git@git.new.example:me/cfg.git");
    let old = Grant {
        mode: "settings".into(),
        keys: vec![FLEET_KEY.into()],
        areas: Vec::new(),
        until: None,
        poll: 60,
        granted: 1,
    };
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec(&old).unwrap(),
    );
    let offer = Offer {
        web: Some("https://evil.example".into()),
        ..offer_from("Pro", agent::now())
    };
    waiting_offer(&sys, &offer);
    sys.set_variable("FORGEJO_TOKEN", "s3cret");
    sys.set_output("pbcopy", 0, "");
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_answers(&["n", "s", "n"]);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        mode: Some("read".into()),
        ..Default::default()
    };
    assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 2);
    let asked = sys.questions();
    assert!(asked[0].contains("at https://git.new.example with the token"));
    assert!(!asked.iter().any(|q| q.contains("evil")), "{asked:?}");
    assert!(!sys.called("curl") && !sys.called("open https://evil"));
    assert!(fleet_of(&ctx).web.is_none());
}

fn refused_at(url: &str, fleet: &Fleet, answers: &[&str]) -> FakeSystem {
    let sys = without_token(url, fleet, answers);
    sys.set_variable("FORGEJO_TOKEN", "s3cret");
    sys
}

fn without_token(url: &str, fleet: &Fleet, answers: &[&str]) -> FakeSystem {
    let sys = at_mac("Mini");
    deploy_answers(&sys, url);
    let shown = "hostname git.example.com\n";
    sys.set_output("ssh -G git@git.example.com", 0, shown);
    sys.set_output("ssh -G forgejo", 0, "hostname 100.80.0.1\nport 2222\n");
    let noted = serde_json::to_vec(fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &noted);
    sys.set_output("pbcopy", 0, "");
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_answers(answers);
    sys
}

fn noted_web(web: &str, host: Option<&str>) -> Fleet {
    Fleet {
        web: Some(web.into()),
        web_host: host.map(String::from),
        web_confirmed: host.is_some(),
        ..Default::default()
    }
}

#[test]
fn a_mac_that_moved_is_asked_about_the_new_git_host_and_not_the_earlier_one() {
    let earlier = noted_web("https://old.example", Some("old.example"));
    let url = "git@git.new.example:me/cfg.git";
    let sys = refused_at(url, &earlier, &["n", "s", "n"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    let asked = sys.questions();
    assert!(asked[0].contains("at https://git.new.example with the token"));
    assert!(!sys.calls().iter().any(|c| c.contains("old.example")));
}

#[test]
fn an_address_noted_without_its_git_host_is_asked_about_before_a_guess() {
    let noted = noted_web("https://git.example.com:3000", None);
    let url = "git@git.example.com:me/cfg.git";
    let sys = refused_at(url, &noted, &["", "s", "n"]);
    let keys = "https://git.example.com:3000/api/v1/repos/me/cfg/keys";
    sys.set_download(keys, b"{}");
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    let asked = sys.questions();
    assert!(asked[0].contains("at https://git.example.com:3000 with the token"));
    let sent: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("curl"))
        .collect();
    assert!(sent.len() == 1 && sent[0].ends_with(keys), "{sent:?}");
    assert!(fleet_of(&ctx).web_confirmed);
}

#[test]
fn an_offered_address_of_the_git_host_comes_before_one_noted_without_a_host() {
    let url = "git@git.example.com:me/cfg.git";
    let offered = "https://git.example.com";
    let bound = Fleet {
        web_confirmed: false,
        ..noted_web("https://web.example", Some("git.example.com"))
    };
    for (noted, named) in [
        (noted_web("https://old.example", None), offered),
        (bound, "https://web.example"),
    ] {
        let sys = refused_at(url, &noted, &[&code(), "", "s", "n"]);
        waiting_offer(&sys, &offer_of(offered));
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, offered_key(), "/bin/heimr").unwrap();
        let asked = sys.questions();
        assert!(
            asked[1].contains(&format!("at {named} with the token")),
            "{asked:?}"
        );
    }
}

#[test]
fn return_sends_no_token_to_an_address_that_may_be_of_an_earlier_git_host() {
    let noted = noted_web("https://old.example", None);
    let url = "git@git.example.com:me/cfg.git";
    let sys = refused_at(url, &noted, &["", "s", "n"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    assert!(sys.questions()[0].contains("at https://old.example with the token"));
    assert!(!sys.called("curl"), "{:?}", sys.calls());
    assert!(!fleet_of(&ctx).web_confirmed);
}

#[test]
fn an_offered_address_is_confirmed_only_by_a_yes_to_the_token_question() {
    for (answer, confirmed) in [("n", false), ("y", true)] {
        let code = code();
        let answers = [code.as_str(), answer, "s", "n"];
        let url = "git@git.example.com:me/cfg.git";
        let sys = refused_at(url, &Fleet::default(), &answers);
        let web = "https://git.example.com:3000";
        let offer = Offer {
            web: Some(web.into()),
            ..offer_from("Pro", agent::now())
        };
        waiting_offer(&sys, &offer);
        sys.set_download(&format!("{web}/api/v1/repos/me/cfg/keys"), b"{}");
        let (ctx, _) = load(&sys);
        let args = SetupArgs {
            mode: Some("read".into()),
            ..Default::default()
        };
        setup::setup(&ctx, args, "/bin/heimr").unwrap();
        assert!(sys.questions()[1].contains("at https://git.example.com:3000 with the token"));
        assert_eq!(sys.called("curl"), confirmed);
        let noted = fleet_of(&ctx);
        assert_eq!(noted.web.as_deref(), Some(web));
        assert_eq!(noted.web_confirmed, confirmed);
    }
}

#[test]
fn return_sends_no_token_to_an_offered_address_of_another_host() {
    let code = code();
    let answers = [code.as_str(), "", "s", "n", "", "s", "n"];
    let url = "git@git.example.com:me/cfg.git";
    let sys = refused_at(url, &Fleet::default(), &answers);
    waiting_offer(&sys, &offer_of("https://old.example"));
    sys.set_output_prefix("curl ", 0, "{}");
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, offered_key(), "/bin/heimr").unwrap();
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    let asked = sys.questions();
    for at in [1, 4] {
        let named = "at https://old.example with the token";
        assert!(asked[at].contains(named), "{asked:?}");
    }
    assert!(!sys.called("curl"), "{:?}", sys.calls());
    assert!(!sys.called("open"), "{:?}", sys.calls());
    assert!(!fleet_of(&ctx).web_confirmed);
}

const TWO_HOSTS: [&str; 10] = [
    "https://git.example.com\\@old.example",
    "https://git.example.com:{443/,x@old.example}",
    "https://git.example.com@old.example",
    "https://old.example#@git.example.com",
    "https://old.example?@git.example.com",
    "https://{git.example.com,old.example}",
    "https://[git.example.com]old.example",
    "https://git.example.com]old.example",
    "https://git.example.com:x@old.example",
    "https://git.example.com:443:old.example",
];

#[test]
fn an_address_that_could_name_two_hosts_is_never_proposed() {
    let url = "git@git.example.com:me/cfg.git";
    let guess = "at https://git.example.com with the token";
    for web in TWO_HOSTS {
        let code = code();
        let sys = refused_at(url, &Fleet::default(), &[code.as_str(), "n", "s", "n"]);
        waiting_offer(&sys, &offer_of(web));
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, offered_key(), "/bin/heimr").unwrap();
        assert!(sys.questions()[1].contains(guess), "{:?}", sys.questions());
        assert!(fleet_of(&ctx).web.is_none(), "{web}");
        let noted = refused_at(url, &noted_web(web, None), &["n", "s", "n"]);
        let (ctx, _) = load(&noted);
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
        assert!(noted.questions()[0].contains(guess), "{web}");
        for sys in [&sys, &noted] {
            let calls = sys.calls();
            assert!(!calls.iter().any(|c| c.contains("open https://old")));
            assert!(!sys.called("curl"), "{calls:?}");
        }
    }
}

fn offer_of(web: &str) -> Offer {
    Offer {
        web: Some(web.into()),
        ..offer_from("Pro", agent::now())
    }
}

fn offered_key() -> SetupArgs {
    SetupArgs {
        mode: Some("read".into()),
        ..Default::default()
    }
}

#[test]
fn the_page_of_an_earlier_git_host_is_not_opened() {
    let noted = noted_web("https://old.example", None);
    let url = "git@git.example.com:me/cfg.git";
    for sys in [
        without_token(url, &noted, &["s", "n"]),
        refused_at(url, &noted, &["n", "s", "n"]),
    ] {
        sys.set_output_prefix("open ", 0, "");
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
        assert!(!sys.called("open"), "{:?}", sys.calls());
    }
}

#[test]
fn page_of_an_earlier_git_host_scenario() {
    if child() {
        let noted = noted_web("https://old.example", None);
        let sys = without_token("git@git.example.com:me/cfg.git", &noted, &["s", "n"]);
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    }
}

#[test]
fn the_page_of_an_earlier_git_host_is_named_with_the_doubt_about_it() {
    let out = printed!("page_of_an_earlier_git_host_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let place = "Add it in the settings of the repository on git.example.com";
    assert!(out.contains(place), "{out}");
    let doubt = "heimr noted https://old.example/me/cfg/settings/keys as the page for it, and cannot determine whether that is the right server; --web names the right one on the next run";
    assert!(out.contains(doubt), "{out}");
}

#[test]
fn github_and_gitlab_com_open_their_own_page_whatever_was_noted_earlier() {
    for (host, page) in [
        ("github.com", "me/cfg/settings/keys/new"),
        (
            "gitlab.com",
            "me/cfg/-/settings/repository#js-deploy-keys-settings",
        ),
    ] {
        let noted = noted_web("https://old.example", None);
        let sys = without_token(&format!("git@{host}:me/cfg.git"), &noted, &["s", "n"]);
        let shown = format!("hostname {host}\n");
        sys.set_output(&format!("ssh -G git@{host}"), 0, shown);
        sys.set_output_prefix("open ", 0, "");
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
        let opened = format!("open https://{host}/{page}");
        assert!(sys.called(&opened), "{:?}", sys.calls());
        assert!(!sys.called("open https://old.example"));
    }
}

#[test]
fn return_sends_the_token_to_the_address_just_typed() {
    let answers = ["git.example.com", "", "s", "n"];
    let sys = refused_at("forgejo:me/cfg.git", &Fleet::default(), &answers);
    let keys = "https://git.example.com/api/v1/repos/me/cfg/keys";
    sys.set_download(keys, b"{}");
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    assert!(sys.called("curl"), "{:?}", sys.calls());
    let noted = fleet_of(&ctx);
    assert!(noted.web_confirmed);
    assert_eq!(noted.web_host.as_deref(), Some("100.80.0.1:2222"));
}

#[test]
fn an_offer_never_takes_the_place_of_a_confirmed_address() {
    let code = code();
    let own = noted_web("https://web.example.com", Some("git.example.com"));
    let answers = [code.as_str(), "n", "s", "n"];
    let sys = refused_at("git@git.example.com:me/cfg.git", &own, &answers);
    let offer = Offer {
        web: Some("https://git.example.com:3000".into()),
        ..offer_from("Pro", agent::now())
    };
    waiting_offer(&sys, &offer);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        mode: Some("read".into()),
        ..Default::default()
    };
    setup::setup(&ctx, args, "/bin/heimr").unwrap();
    assert!(sys.questions()[1].contains("at https://web.example.com with the token"));
    assert_eq!(fleet_of(&ctx).web, own.web);
    assert!(fleet_of(&ctx).web_confirmed);
}

#[test]
fn a_typed_address_followed_by_no_is_kept_for_the_page_and_not_for_the_token() {
    let answers = ["git.example.com", "n", "s", "n", "n", "s", "n"];
    let sys = refused_at("forgejo:me/cfg.git", &Fleet::default(), &answers);
    let (ctx, _) = load(&sys);
    for _ in 0..2 {
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap();
    }
    let noted = fleet_of(&ctx);
    assert_eq!(noted.web.as_deref(), Some("https://git.example.com"));
    assert_eq!(noted.web_host.as_deref(), Some("100.80.0.1:2222"));
    assert!(!noted.web_confirmed);
    let asked = sys.questions();
    assert_eq!(
        asked.iter().filter(|q| q.contains("Web address")).count(),
        1
    );
}

#[test]
fn an_address_given_with_web_is_confirmed_for_the_git_host_of_the_repository() {
    let url = "forgejo:me/cfg.git";
    let web = Some("https://git.example.com/".to_string());
    let here = refused_at(url, &Fleet::default(), &["n", "s", "n"]);
    let (ctx, _) = load(&here);
    let args = SetupArgs {
        web: web.clone(),
        ..with_key("read")
    };
    setup::setup(&ctx, args, "/bin/heimr").unwrap();
    let pro = at_mac("Pro");
    store_signer(&pro, chosen_key());
    no_branch(&pro, "requests");
    offerable(&pro);
    follows(&pro, format!("{url}\n"));
    pro.set_output("ssh -G forgejo", 0, "hostname 100.80.0.1\nport 2222\n");
    pro.set_answers(&["settings", "", "s"]);
    let (there, _) = load(&pro);
    let args = AddArgs {
        machines: vec!["Air".into()],
        web,
        ..Default::default()
    };
    assert_eq!(setup::add(&there, args).unwrap(), 0);
    for noted in [fleet_of(&ctx), fleet_of(&there)] {
        assert_eq!(noted.web.as_deref(), Some("https://git.example.com"));
        assert_eq!(noted.web_host.as_deref(), Some("100.80.0.1:2222"));
        assert!(noted.web_confirmed);
    }
}

#[test]
fn over_https_the_offer_carries_the_confirmed_address() {
    let sys = at_mac("Pro");
    let noted = noted_web("https://web.example.com", Some("git.example.com:443"));
    let url = "https://git.example.com/me/cfg.git";
    let web = offered_with(&sys, noted, url);
    assert_eq!(web.as_deref(), Some("https://web.example.com"));
}

#[test]
fn an_address_that_may_be_of_an_earlier_git_host_stays_out_of_the_offer() {
    for (noted, offered) in [
        ("https://old.example", None),
        (
            "https://git.example.com:3000",
            Some("https://git.example.com:3000"),
        ),
    ] {
        let sys = at_mac("Pro");
        sys.set_output(
            "ssh -G git@git.example.com",
            0,
            "hostname git.example.com\n",
        );
        let url = "git@git.example.com:me/cfg.git";
        let web = offered_with(&sys, noted_web(noted, None), url);
        assert_eq!(web.as_deref(), offered);
    }
}

#[test]
fn address_left_out_of_the_offer_scenario() {
    if child() {
        let sys = at_mac("Pro");
        let shown = "hostname 100.80.0.1\nport 2222\n";
        sys.set_output("ssh -G forgejo", 0, shown);
        let noted = noted_web("https://git.example.com", None);
        assert!(offered_with(&sys, noted, "forgejo:me/cfg.git").is_none());
    }
}

#[test]
fn an_address_left_out_of_the_offer_comes_with_the_command_that_confirms_it() {
    let out = printed!("address_left_out_of_the_offer_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let said = "the offer leaves out https://git.example.com, because heimr noted it without the Git host it belongs to; if it is the web address of 100.80.0.1:2222, `heimr fleet add Air --web https://git.example.com` confirms it";
    assert!(out.contains(said), "{out}");
}

#[test]
fn a_rewrite_to_https_on_this_mac_keeps_the_page_in_the_offer() {
    let sys = at_mac("Pro");
    follows(&sys, format!("{SSH_URL}\n"));
    goes_over(&sys, HTTPS_HERE);
    let web = offered(&sys, Fleet::default());
    assert_eq!(web.as_deref(), Some("https://git.example.com:8443"));
}

fn offered_with(sys: &FakeSystem, noted: Fleet, url: &str) -> Option<String> {
    follows(sys, format!("{url}\n"));
    offered(sys, noted)
}

fn offered(sys: &FakeSystem, noted: Fleet) -> Option<String> {
    let fleet = Fleet {
        signer: Some(chosen_key()),
        ..noted
    };
    let fleet = serde_json::to_vec(&fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &fleet);
    no_branch(sys, "requests");
    offerable(sys);
    sys.set_answers(&["settings", "", "s"]);
    let (ctx, _) = load(sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    let offer: Offer = serde_json::from_slice(&sys.input_of(OFFER_SIGN).unwrap()).unwrap();
    offer.web
}

#[test]
fn a_host_known_only_by_address_is_asked_for_its_web_address_once() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    follows(&sys, "forgejo:me/cfg.git\n");
    sys.set_output("ssh -G forgejo", 0, "hostname 100.80.0.1\n");
    sys.set_output("pbcopy", 0, "");
    sys.set_output("open https://git.example.com/me/cfg/settings/keys", 0, "");
    let list = git("ls-remote --heads origin");
    sys.set_outputs_in_order(&list, &[(128, Vec::new()), (0, Vec::new())]);
    sys.set_answers(&["https://git.example.com/", "", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert!(sys.questions()[0].contains("Web address"));
    let noted = fleet_of(&ctx);
    assert_eq!(noted.web.as_deref(), Some("https://git.example.com"));
    assert_eq!(noted.web_host.as_deref(), Some("100.80.0.1"));
    assert!(!noted.web_confirmed);
    assert!(sys.called("open https://git.example.com/me/cfg/settings/keys"));
}

#[test]
fn a_read_only_deploy_key_is_named_and_can_be_skipped() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    sys.set_output_full(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        1,
        "",
        "ERROR: the key is read only\n",
    );
    sys.set_output("pbcopy", 0, "");
    sys.set_answers(&["", "s", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(sys.questions()[1], "Return when it is added; s skips this");
    assert!(grant_of(&sys).is_some());
}

#[test]
fn driven_from_another_mac_the_deploy_key_is_not_asked_for_again() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        driven: true,
        ..with_key("settings")
    };
    assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 0);
    assert_eq!(sys.questions().len(), 1);
    assert!(!sys.called("pbcopy"));
}

fn deploy_answers(sys: &FakeSystem, url: &str) {
    target_ready(sys);
    follows(sys, format!("{url}\n"));
    sys.set_output_after(&git("hash-object"), &git("ls-remote --heads origin"), 0, "");
}

fn denied_until(sys: &FakeSystem, trigger: &str) {
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_output_after(trigger, &git("ls-remote --heads origin"), 0, "");
}

#[test]
fn github_takes_the_deploy_key_through_gh_with_write_access() {
    let sys = at_mac("Mini");
    deploy_answers(&sys, "git@github.com:me/cfg.git");
    sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
    sys.set_output("gh auth status", 0, "");
    let add = "gh repo deploy-key add /tmp/heimr-deploy-key.pub --allow-write --title heimr agent Mini --repo me/cfg";
    sys.set_output(add, 0, "");
    denied_until(&sys, add);
    sys.set_answers(&["y", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert!(sys.called(add), "{:?}", sys.calls());
    assert!(
        sys.questions()
            .iter()
            .any(|q| q.contains("with gh, with write access for its reports")),
        "{:?}",
        sys.questions()
    );
    assert_eq!(
        sys.removed_text(Path::new("/tmp/heimr-deploy-key.pub"))
            .as_deref(),
        Some(format!("{GIT_KEY}\n").as_str())
    );
    assert!(!sys.called("pbcopy"));
}

#[test]
fn an_empty_host_name_from_ssh_keeps_the_host_of_the_remote() {
    let sys = at_mac("Mini");
    deploy_answers(&sys, "git@github.com:me/cfg.git");
    sys.set_output("ssh -G git@github.com", 0, "user git\nhostname \n");
    sys.set_output("gh auth status", 0, "");
    let add = "gh repo deploy-key add /tmp/heimr-deploy-key.pub --allow-write --title heimr agent Mini --repo me/cfg";
    sys.set_output(add, 0, "");
    denied_until(&sys, add);
    sys.set_answers(&["y", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert!(sys.called(add), "{:?}", sys.calls());
}

#[test]
fn gitlab_takes_the_deploy_key_through_glab_with_push_rights() {
    let sys = at_mac("Mini");
    deploy_answers(&sys, "git@gitlab.com:me/cfg.git");
    sys.set_output("ssh -G git@gitlab.com", 0, "hostname gitlab.com\n");
    sys.set_output("glab auth status", 0, "");
    let add = "glab deploy-key add /tmp/heimr-deploy-key.pub --title heimr agent Mini --can-push=true --repo https://gitlab.com/me/cfg";
    sys.set_output(add, 0, "");
    denied_until(&sys, add);
    sys.set_answers(&["y", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert!(sys.called(add), "{:?}", sys.calls());
}

#[test]
fn a_forgejo_token_stays_off_the_command_line() {
    let sys = at_mac("Mini");
    deploy_answers(&sys, "git@git.example.com:me/cfg.git");
    sys.set_output(
        "ssh -G git@git.example.com",
        0,
        "hostname git.example.com\n",
    );
    sys.set_variable("FORGEJO_TOKEN", "s3cret");
    let url = "https://git.example.com/api/v1/repos/me/cfg/keys";
    sys.set_download(url, b"{}");
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
    sys.set_outputs_in_order(
        &git("ls-remote --heads origin"),
        &[(128, Vec::new()), (0, Vec::new())],
    );
    sys.set_answers(&["y", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let call = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("curl"))
        .expect("curl ran");
    assert!(!call.contains("s3cret"), "{call}");
    assert!(call.starts_with("curl -gfsS "), "{call}");
    assert!(call.contains("\"read_only\":false"), "{call}");
    let config = String::from_utf8(sys.input_of(&call).unwrap()).unwrap();
    assert_eq!(config, "header = \"Authorization: token s3cret\"\n");
    let noted = fleet_of(&ctx);
    assert_eq!(noted.web.as_deref(), Some("https://git.example.com"));
    assert_eq!(noted.web_host.as_deref(), Some("git.example.com"));
    assert!(noted.web_confirmed);
}

#[test]
fn a_token_never_travels_over_plain_http_or_with_odd_characters() {
    for (web, token) in [
        ("http://git.example.com", "s3cret"),
        ("https://git.example.com", "bad\"token"),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        follows(&sys, "git@git.example.com:me/cfg.git\n");
        sys.set_output_full(&git("ls-remote --heads origin"), 128, "", "denied\n");
        sys.set_variable("FORGEJO_TOKEN", token);
        sys.set_answers(&["y", "s", "n"]);
        let (ctx, _) = load(&sys);
        let args = SetupArgs {
            web: Some(web.into()),
            ..with_key("settings")
        };
        assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 2);
        assert!(!sys.called("curl"), "{:?}", sys.calls());
    }
}

#[test]
fn remotes_are_read_in_all_their_spellings() {
    let cases = [
        ("git@github.com:me/cfg.git", "github.com", "me/cfg", true),
        ("forge:me/macs.git", "forge", "me/macs", true),
        (
            "ssh://git@git.example.com:2222/team/cfg.git",
            "git.example.com",
            "team/cfg",
            true,
        ),
        (
            "https://user:token@github.com/me/cfg.git",
            "github.com",
            "me/cfg",
            false,
        ),
        (
            "http://gitlab.example.com/group/sub/cfg",
            "gitlab.example.com",
            "group/sub/cfg",
            false,
        ),
        (
            "git@[2001:db8::1]:me/cfg.git",
            "2001:db8::1",
            "me/cfg",
            true,
        ),
        (
            "[fe80::1%en0]:/srv/a@b:c/cfg",
            "fe80::1%en0",
            "srv/a@b:c/cfg",
            true,
        ),
        (
            "ssh://git@[2001:db8::1]:2222/me/cfg.git",
            "2001:db8::1",
            "me/cfg",
            true,
        ),
        (
            "https://[2001:db8::1]/me/cfg",
            "2001:db8::1",
            "me/cfg",
            false,
        ),
        ("[git@forge:2222]:me/cfg.git", "forge", "me/cfg", true),
        ("ssh://git@forge:2222/~/me/cfg.git", "forge", "me/cfg", true),
        ("git@forge:me/[old]:cfg", "forge", "me/[old]:cfg", true),
    ];
    for (url, host, path, ssh) in cases {
        let forge = setup::parse_remote(url).unwrap_or_else(|| panic!("{url}"));
        assert_eq!(
            (forge.host.as_str(), forge.path.as_str(), forge.ssh),
            (host, path, ssh),
            "{url}"
        );
    }
    for url in [
        "/srv/git/cfg.git",
        "./cfg",
        "~/cfg.git",
        "file:///srv/cfg",
        "",
    ] {
        assert!(setup::parse_remote(url).is_none(), "{url}");
    }
}

#[test]
fn each_git_host_has_its_own_page_for_deploy_keys() {
    let at = |host: &str| setup::Forge {
        user: Some("git".to_string()),
        host: host.to_string(),
        path: "me/cfg".to_string(),
        ssh: true,
        port: None,
        pushes: Vec::new(),
    };
    assert_eq!(at("github.com").kind(), ForgeKind::GitHub);
    assert_eq!(
        at("github.com").keys_page("https://github.com"),
        "https://github.com/me/cfg/settings/keys/new"
    );
    assert_eq!(at("gitlab.example.com").kind(), ForgeKind::GitLab);
    assert_eq!(
        at("gitlab.com").keys_page("https://gitlab.com/"),
        "https://gitlab.com/me/cfg/-/settings/repository#js-deploy-keys-settings"
    );
    assert_eq!(at("git.example.com").kind(), ForgeKind::Other);
    assert_eq!(
        at("git.example.com").keys_page("https://git.example.com/me/cfg"),
        "https://git.example.com/me/cfg/settings/keys"
    );
}

#[test]
fn mode_manage_signs_commits_here_and_makes_a_signed_commit_first() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 1, "");
    for args in [
        "config --local gpg.format ssh",
        "config --local commit.gpgsign true",
        "rev-parse HEAD",
        "fetch --quiet --no-tags origin",
        "rev-parse @{u}",
        "commit --allow-empty --quiet -m Sign commits from here on",
        "push --quiet origin HEAD",
    ] {
        sys.set_output(&git(args), 0, format!("{AT}\n"));
    }
    let signing = git(&format!("config --local user.signingkey key::{FLEET_KEY}"));
    sys.set_output(&signing, 0, "");
    sys.set_output(IDENTITY, 0, "Me <me@example.org> 0 +0000\n");
    sys.set_answers(&["", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    let session = setup_session(&ctx, "manage");
    sys.set_output(&session, 0, "");
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    let order = sys.calls();
    let committed = order
        .iter()
        .position(|c| c.contains("commit --allow-empty"))
        .expect("a signed commit");
    let pushed = order
        .iter()
        .position(|c| *c == git("push --quiet origin HEAD"))
        .unwrap();
    let there = order.iter().position(|c| *c == session).unwrap();
    assert!(committed < pushed && pushed < there, "{order:?}");
    let env = sys
        .environment_of(&git(
            "commit --allow-empty --quiet -m Sign commits from here on",
        ))
        .unwrap();
    assert!(
        env.contains(&("SSH_AUTH_SOCK".to_string(), SECRETIVE.to_string())),
        "{env:?}"
    );
    assert!(sys.called(&signing));
}

#[test]
fn the_signed_commit_needs_a_git_identity_first() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 1, "");
    for args in [
        "config --local gpg.format ssh",
        "config --local commit.gpgsign true",
        "rev-parse HEAD",
        "fetch --quiet --no-tags origin",
        "rev-parse @{u}",
    ] {
        sys.set_output(&git(args), 0, format!("{AT}\n"));
    }
    sys.set_output(
        &git(&format!("config --local user.signingkey key::{FLEET_KEY}")),
        0,
        "",
    );
    sys.set_output(IDENTITY, 128, "");
    sys.set_answers(&["", ""]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(
        format!("{err:#}").contains("no user.name or user.email"),
        "{err:#}"
    );
    assert!(
        !sys.called(&git("commit --allow-empty")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_top_commit_already_signed_by_the_key_needs_no_new_commit() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    for args in [
        "config --local gpg.format ssh",
        "config --local commit.gpgsign true",
    ] {
        sys.set_output(&git(args), 0, "");
    }
    sys.set_output(
        &git(&format!("config --local user.signingkey key::{FLEET_KEY}")),
        0,
        "",
    );
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "manage"), 0, "");
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    assert!(
        !sys.called(&git("commit --allow-empty")),
        "{:?}",
        sys.calls()
    );
    assert!(sys.questions().is_empty(), "{:?}", sys.questions());
}

fn signed_top(ahead: &str, answers: &[&str]) -> FakeSystem {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    for args in [
        "config --local gpg.format ssh",
        "config --local commit.gpgsign true",
        "push --quiet origin HEAD",
    ] {
        sys.set_output(&git(args), 0, "");
    }
    sys.set_output(
        &git(&format!("config --local user.signingkey key::{FLEET_KEY}")),
        0,
        "",
    );
    sys.set_output(&git("rev-list --count @{u}..HEAD"), 0, format!("{ahead}\n"));
    sys.set_answers(answers);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "manage"), 0, "");
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    sys
}

#[test]
fn a_signed_top_alone_is_pushed_and_more_local_commits_are_asked_for() {
    let sys = signed_top("1", &["y"]);
    assert!(
        sys.called(&git("push --quiet origin HEAD")),
        "{:?}",
        sys.calls()
    );
    assert!(sys.questions().is_empty(), "{:?}", sys.questions());

    let sys = signed_top("3", &["n"]);
    assert!(
        !sys.called(&git("push --quiet origin HEAD")),
        "{:?}",
        sys.calls()
    );
    assert!(
        sys.questions()[0].contains("3 commits of this Mac are not on origin yet"),
        "{:?}",
        sys.questions()
    );

    let sys = signed_top("3", &["y"]);
    assert!(
        sys.called(&git("push --quiet origin HEAD")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn prepare_reports_both_keys_and_its_access_to_the_repository() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        1,
        "",
        "read only\n",
    );
    let (ctx, _) = load(&sys);
    let reached = setup::access(&ctx, Path::new("/agent-git-key"));
    assert!(reached.reaches);
    assert!(!reached.pushes);
    assert_eq!(reached.why, "read only");
    assert_eq!(setup::prepare(&ctx, None).unwrap(), 0);
    let env = sys
        .environment_of(&git("ls-remote --heads origin"))
        .unwrap();
    assert!(
        env.iter().any(|(k, v)| k == "GIT_SSH_COMMAND"
            && v.contains("-i /agent-git-key")
            && v.contains("BatchMode=yes")),
        "{env:?}"
    );
}

#[test]
fn prepare_with_an_address_tries_the_repository_without_a_copy_of_it() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let url = "git@git.example.com:me/cfg.git";
    let listed = format!("git ls-remote --heads -- {url}");
    sys.set_output(&listed, 0, "");
    let (ctx, _) = load(&sys);
    assert_eq!(setup::prepare(&ctx, Some(url)).unwrap(), 0);
    let env = sys.environment_of(&listed).unwrap();
    assert!(
        env.iter()
            .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains("-i /agent-git-key")),
        "{env:?}"
    );
    assert!(
        !sys.called(&git("ls-remote --heads origin")),
        "{:?}",
        sys.calls()
    );
}

const SSH_URL: &str = "git@git.example.com:me/cfg.git";
const AGENT_SSH: &str = "ssh -i /k -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes";

fn for_clone(reaches: bool, why: &str) -> Vec<u8> {
    serde_json::to_vec(&Prepared {
        version: "test".into(),
        git_key: GIT_KEY.into(),
        report_key: REPORT_KEY.into(),
        reaches,
        pushes: reaches,
        why: why.into(),
        ssh_command: AGENT_SSH.into(),
    })
    .unwrap()
}

fn clone_scene(sys: &FakeSystem, ctx: &Ctx) -> (String, String, String) {
    let prepare = prepare_query(ctx);
    sys.set_output_full(&prepare, 1, "", "FAIL  no repository found: pass --repo\n");
    let url_query = ssh_query(
        TARGET,
        &setup::there(
            ctx,
            "Mini",
            &format!("remote prepare --url {}", shell_quote(SSH_URL)),
        ),
    );
    let inner = format!(
        "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; GIT_SSH_COMMAND={} heimr --machine Mini init {SSH_URL}",
        shell_quote("ssh -i /k -o IdentitiesOnly=yes -o IdentityAgent=none")
    );
    let clone = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(&inner)));
    sys.set_output(&clone, 0, "");
    sys.set_output_after(&clone, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(ctx, "settings"), 0, "");
    (prepare, url_query, clone)
}

#[test]
fn a_new_mac_clones_with_its_own_key() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(&url_query, 0, for_clone(true, ""));
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&url_query), "{:?}", sys.calls());
    assert!(sys.called(&clone), "{:?}", sys.calls());
    let url_at = sys.calls().iter().position(|c| *c == url_query).unwrap();
    let clone_at = sys.calls().iter().position(|c| *c == clone).unwrap();
    assert!(url_at < clone_at, "the key is tried before the clone");
}

#[test]
fn an_unknown_git_host_is_confirmed_at_the_terminal_before_the_clone() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(
        &url_query,
        0,
        for_clone(false, "Host key verification failed."),
    );
    let inner = format!(
        "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; GIT_SSH_COMMAND={} git ls-remote --heads -- {} > /dev/null",
        shell_quote("ssh -i /k -o IdentitiesOnly=yes -o IdentityAgent=none"),
        shell_quote(SSH_URL)
    );
    let ask = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(&inner)));
    sys.set_output(&ask, 0, "");
    sys.set_output_after(&ask, &url_query, 0, for_clone(true, ""));
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&ask), "{:?}", sys.calls());
    assert!(sys.called(&clone), "{:?}", sys.calls());
}

#[test]
fn the_command_for_the_other_mac_falls_back_to_the_default_repository() {
    let sys = setup_as("Pro", CONFIG);
    let (ctx, _) = load(&sys);
    let command = setup::there(&ctx, "Mi'ni", "remote prepare");
    assert!(command.starts_with("sh -lc "), "{command}");
    assert!(command.contains("/repo"), "{command}");
    assert!(command.contains(".config/heimr/repo"), "{command}");
    assert!(command.contains("Mi'\\''"), "{command}");
}

#[test]
fn a_web_address_has_to_be_one() {
    let sys = at_mac("Pro");
    sys.set_answers(&["unused"]);
    let (ctx, _) = load(&sys);
    for web in [
        "ftp://git.example.com",
        "git.example.com",
        "https://git example.com",
        "-oops",
        "https://",
        "https://git.example.com:70000",
        "https://git.example.com:+443",
        "https://[::1",
        "https://[git.example.com]",
    ]
    .into_iter()
    .chain(TWO_HOSTS)
    {
        let args = AddArgs {
            machines: vec!["Mini".into()],
            web: Some(web.into()),
            ..Default::default()
        };
        let err = setup::add(&ctx, args).unwrap_err();
        assert!(format!("{err:#}").contains("not a web address"), "{err:#}");
    }
    assert!(fleet_of(&ctx).web.is_none());
    for web in [
        "https://git.example.com:3000/git",
        "https://g\u{fc}nther.example",
        "https://git_lan",
        "http://10.0.0.1:3000",
        "https://[2001:db8::1]",
        "https://[2001:db8::1]:3000",
    ] {
        setup::confirm_web(&ctx, web).unwrap();
        assert_eq!(fleet_of(&ctx).web.as_deref(), Some(web));
    }
}

#[test]
fn a_report_written_for_another_mac_is_not_offered() {
    let sys = at_mac("Pro");
    report_written_for(&sys, "Mini");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::trust(&ctx, "Air").unwrap(), 2);
    assert!(fleet_of(&ctx).trusted.is_empty());
    assert!(sys.questions().is_empty(), "{:?}", sys.questions());
}

#[test]
fn keys_get_their_folder_first() {
    let sys = at_mac("Mini");
    let git_key = "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr agent Mini -f /agent-git-key";
    let report_key = "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr report Mini -f /remote-key";
    sys.set_output(git_key, 0, "");
    sys.set_output(report_key, 0, "");
    sys.set_file_after(
        git_key,
        Path::new("/agent-git-key.pub"),
        format!("{GIT_KEY}\n").as_bytes(),
    );
    sys.set_file_after(
        report_key,
        Path::new("/remote-key.pub"),
        format!("{REPORT_KEY}\n").as_bytes(),
    );
    sys.set_output(&git("ls-remote --heads origin"), 0, "");
    sys.set_output(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(setup::prepare(&ctx, None).unwrap(), 0);
    let order = sys.calls();
    let at = |call: &str| order.iter().position(|c| c == call).expect(call);
    let folders: Vec<usize> = order
        .iter()
        .enumerate()
        .filter(|(_, c)| *c == "/bin/mkdir -p /")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(folders.len(), 2, "{order:?}");
    assert!(folders[0] < at(git_key), "{order:?}");
    assert!(at(git_key) < folders[1], "{order:?}");
    assert!(folders[1] < at(report_key), "{order:?}");
}

fn peers(online: bool) -> String {
    format!(
        r#"{{"Self":{{"HostName":"pro"}},"Peer":{{"nodekey:1":{{"HostName":"other","TailscaleIPs":["100.64.0.9"],"Online":true}},"nodekey:2":{{"HostName":"mini","TailscaleIPs":["100.64.0.7","fd7a::7"],"Online":{online}}}}}}}"#
    )
}

fn add_without_address() -> AddArgs {
    AddArgs {
        machines: vec!["Mini".into()],
        ..Default::default()
    }
}

#[test]
fn tailscale_suggests_the_address_of_a_mac_of_that_name() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_output("tailscale status --json", 0, peers(true));
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let target = "100.64.0.7";
    sys.set_output(&ssh_open(target), 0, "");
    sys.set_output(
        &ssh_query(target, &setup::there(&ctx, "Mini", "remote prepare")),
        0,
        prepared(true),
    );
    let session = ssh_session(
        target,
        &setup::there(
            &ctx,
            "Mini",
            &format!(
                "remote setup --key {} --mode settings --driven",
                shell_quote(FLEET_KEY)
            ),
        ),
    );
    sys.set_output(&session, 0, "");
    assert_eq!(setup::add(&ctx, add_without_address()).unwrap(), 0);
    assert!(sys.called(&session), "{:?}", sys.calls());
    assert!(
        text(&sys).contains("ssh = \"100.64.0.7\""),
        "{}",
        text(&sys)
    );
}

#[test]
fn a_suggested_address_can_be_refused_and_an_offline_mac_is_not_suggested() {
    for (online, answer) in [(true, "n"), (false, "")] {
        let sys = at_mac("Pro");
        store_signer(&sys, chosen_key());
        sys.set_output("tailscale status --json", 0, peers(online));
        no_branch(&sys, "requests");
        offerable(&sys);
        sys.set_answers(&["settings", answer, "s"]);
        let (ctx, _) = load(&sys);
        assert_eq!(setup::add(&ctx, add_without_address()).unwrap(), 0);
        assert!(!sys.called("ssh -f"), "{:?}", sys.calls());
        assert!(!text(&sys).contains("ssh ="), "{}", text(&sys));
    }
}

#[test]
fn the_tailscale_app_answers_when_the_cli_is_not_on_the_path() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_output(
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale status --json",
        0,
        peers(true),
    );
    sys.set_answers(&["settings", "n", "s"]);
    no_branch(&sys, "requests");
    offerable(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::add(&ctx, add_without_address()).unwrap(), 0);
    assert!(sys.questions()[1].contains("n if it does not"));
}

#[test]
fn a_missing_heimr_is_installed_the_way_this_mac_got_its_own() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.8 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.8#0123456789abcdef)":{}}}"#,
    );
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output(&prepare, 127, "");
    let inner = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git ssh://git.example.com/me/heimr.git --tag v0.2.8 --locked heimr";
    let install = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(inner)));
    sys.set_output(&install, 0, "");
    sys.set_output_after(&install, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&install), "{:?}", sys.calls());
    assert!(sys.questions()[1].contains("cargo install"));
}

fn own_binary_here(sys: &FakeSystem) -> Vec<u8> {
    let exe = std::env::current_exe().unwrap();
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bytes = b"#!/bin/sh\necho heimr test\n".to_vec();
    sys.add_file(&exe, &bytes);
    bytes
}

#[test]
fn login_in_the_source_of_heimr_scenario() {
    if !child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_binary_here(&sys);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.8 (git+https://me:TOKEN@git.example.com/me/heimr.git?tag=v0.2.8#0123456789abcdef)":{}}}"#,
    );
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 127, "");
    let other = ["arm64", "x86_64"]
        .into_iter()
        .find(|arch| *arch != setup::own_arch())
        .unwrap();
    let probe = ssh_query(TARGET, &setup::probe());
    sys.set_output(&probe, 0, format!("Darwin {other}\n"));
    let _ = setup::add(&ctx, add_mini());
    println!("{:?}\n{:?}", sys.questions(), sys.calls());
}

#[test]
fn a_login_in_the_source_of_heimr_stays_on_this_mac() {
    let out = printed!("login_in_the_source_of_heimr_scenario");
    assert!(!out.contains("TOKEN"), "{out}");
    let install = "cargo install --git https://git.example.com/me/heimr.git --tag v0.2.8";
    assert!(out.matches(install).count() >= 2, "{out}");
    assert!(
        out.contains("carries a login, which remains on this Mac; Mini reads https://git.example.com/me/heimr.git with its own"),
        "{out}"
    );
}

#[test]
fn a_missing_heimr_is_copied_to_a_mac_of_the_same_kind() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let binary = own_binary_here(&sys);
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output(&prepare, 127, "");
    sys.set_output(
        &ssh_query(TARGET, &setup::probe()),
        0,
        format!("Darwin {}\n", setup::own_arch()),
    );
    let feed = ssh_query(TARGET, &setup::copy_command("Pro"));
    sys.set_output(&feed, 0, "heimr test\n");
    sys.set_output_after(&feed, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert_eq!(sys.input_of(&feed), Some(setup::framed(&binary)));
    assert!(
        sys.questions()[1].contains("Copy this Mac's heimr"),
        "{:?}",
        sys.questions()
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("cargo install")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_mac_of_another_kind_gets_heimr_the_way_this_mac_got_its_own() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_binary_here(&sys);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.8 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.8#0123456789abcdef)":{}}}"#,
    );
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output(&prepare, 127, "");
    let other = if setup::own_arch() == "arm64" {
        "x86_64"
    } else {
        "arm64"
    };
    sys.set_output(
        &ssh_query(TARGET, &setup::probe()),
        0,
        format!("Darwin {other}\n"),
    );
    let inner = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git ssh://git.example.com/me/heimr.git --tag v0.2.8 --locked heimr";
    let install = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(inner)));
    sys.set_output(&install, 0, "");
    sys.set_output_after(&install, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(sys.called(&install), "{:?}", sys.calls());
    assert!(!sys.called(&ssh_query(TARGET, &setup::copy_command("Pro"))));
}

#[test]
fn a_linux_server_of_the_same_processor_gets_no_heimr() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    own_binary_here(&sys);
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"heimr 0.2.8 (git+ssh://git.example.com/me/heimr.git?tag=v0.2.8#0123456789abcdef)":{}}}"#,
    );
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 127, "");
    sys.set_output(
        &ssh_query(TARGET, &setup::probe()),
        0,
        format!("Linux {}\n", setup::own_arch()),
    );
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    assert_eq!(sys.questions().len(), 1, "{:?}", sys.questions());
    assert!(!sys.called(&ssh_query(TARGET, &setup::copy_command("Pro"))));
    assert!(
        !sys.calls().iter().any(|c| c.contains("cargo install")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn an_old_copy_is_replaced_and_an_old_install_is_upgraded() {
    for (copied, expect_copy) in [(true, true), (false, false)] {
        let sys = at_mac("Pro");
        store_signer(&sys, chosen_key());
        own_binary_here(&sys);
        sys.set_answers(&["settings", ""]);
        let (ctx, _) = load(&sys);
        sys.set_output(&ssh_open(TARGET), 0, "");
        let prepare = prepare_query(&ctx);
        sys.set_output_full(
            &prepare,
            2,
            "",
            "error: unrecognized subcommand 'prepare'\n",
        );
        let probe = if copied {
            format!(
                "Darwin {}\ncopied by heimr fleet from Pro\nheimr 0.1.0\n",
                setup::own_arch()
            )
        } else {
            format!("Darwin {}\n", setup::own_arch())
        };
        sys.set_output(&ssh_query(TARGET, &setup::probe()), 0, probe);
        let feed = ssh_query(TARGET, &setup::copy_command("Pro"));
        let upgrade = ssh_session(TARGET, &setup::there(&ctx, "Mini", "upgrade heimr --yes"));
        for step in [&feed, &upgrade] {
            sys.set_output(step, 0, "");
            sys.set_output_after(step, &prepare, 0, prepared(true));
        }
        sys.set_output(&setup_session(&ctx, "settings"), 0, "");
        assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0, "copied {copied}");
        assert_eq!(sys.called(&feed), expect_copy, "{:?}", sys.calls());
        assert_eq!(sys.called(&upgrade), !expect_copy, "{:?}", sys.calls());
    }
}

#[test]
fn the_probe_tells_what_is_there() {
    let me = setup::own_arch();
    let bare = setup::parse_probe(&format!("Darwin {me}\n"));
    assert!(bare.fits() && !bare.behind() && bare.copied.is_none());
    let old = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\nheimr 0.0.1\n"
    ));
    assert_eq!(old.version.as_deref(), Some("0.0.1"));
    assert!(old.behind());
    let same = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\nheimr {}\n",
        setup::own_version()
    ));
    assert!(!same.behind());
    let printed = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\n{}\n",
        setup::own_version()
    ));
    assert_eq!(printed.version.as_deref(), Some(setup::own_version()));
    assert!(!printed.behind(), "heimr --version prints the bare version");
    let newer_printed = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\n99.0.0\n"
    ));
    assert!(!newer_printed.behind());
    let newer = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\nheimr 99.0.0\n"
    ));
    assert!(
        !newer.behind(),
        "a newer copy is never replaced by an older heimr"
    );
    let broken = setup::parse_probe(&format!(
        "Darwin {me}\ncopied by heimr fleet from Pro\nheimr none\n"
    ));
    assert!(broken.behind() && broken.version.is_none());
    assert!(!setup::parse_probe("").fits());
    assert_eq!(bare.other_system(), None);
    let server = setup::parse_probe(&format!("Linux {me}\n"));
    assert!(!server.fits());
    assert_eq!(server.other_system(), Some("Linux"));
}

#[test]
fn the_copy_command_works_in_a_real_shell() {
    let dir = std::env::temp_dir().join(format!("heimr-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for round in ["0.0.1", "0.0.2"] {
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(setup::copy_command("Kim's Pro"))
            .env("HOME", &dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&setup::framed(
                format!("#!/bin/sh\necho {round}\n").as_bytes(),
            ))
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{round}\n"));
    }
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(dir.join(".local/bin/heimr"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
    assert_eq!(
        std::fs::read_to_string(dir.join(".local/bin/.heimr-copied")).unwrap(),
        "copied by heimr fleet from Kim's Pro\n"
    );
    assert!(!dir.join(".local/bin/heimr.new").exists());
    let mut cut = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(setup::copy_command("Kim's Pro"))
        .env("HOME", &dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        cut.stdin
            .take()
            .unwrap()
            .write_all(b"4000\n#!/bin/sh\necho heimr half\n")
            .unwrap();
    }
    let cut = cut.wait_with_output().unwrap();
    assert!(!cut.status.success());
    assert!(String::from_utf8_lossy(&cut.stderr).contains("arrived incomplete"));
    assert_eq!(
        std::fs::read_to_string(dir.join(".local/bin/heimr")).unwrap(),
        "#!/bin/sh\necho 0.0.2\n"
    );
    assert!(!dir.join(".local/bin/heimr.new").exists());
    let probe = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(setup::probe())
        .env("HOME", &dir)
        .output()
        .unwrap();
    let seen = setup::parse_probe(&String::from_utf8_lossy(&probe.stdout));
    assert_eq!(
        seen.copied.as_deref(),
        Some("copied by heimr fleet from Kim's Pro")
    );
    assert_eq!(seen.version.as_deref(), Some("0.0.2"));
    let _ = std::fs::remove_dir_all(&dir);
}

const WITH_DOMAINS: &str = "[machine.Mini]\n\n[defaults.\"eu.exelban.Stats\"]\na = 1\n\n[defaults.\"com.apple.dock\"]\nb = 1\n\n[defaults.\"com.apple.Terminal\"]\nc = 1\n\n[apps.AlDente]\ndomain = \"com.apphousekitchen.aldente-pro\"\n\n[apps.AlDente.values]\nd = 1\n";

fn with_domains(answers: &[&str]) -> FakeSystem {
    let sys = setup_as("Mini", WITH_DOMAINS);
    on_repo(&sys);
    target_ready(&sys);
    sys.set_answers(answers);
    sys
}

#[test]
fn requests_write_more_domains_only_with_a_yes_and_never_the_held_ones() {
    let sys = with_domains(&["n", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let asked = sys.questions();
    assert!(
        asked[0].contains("com.apphousekitchen.aldente-pro, eu.exelban.Stats"),
        "{asked:?}"
    );
    assert!(!asked[0].contains("com.apple"), "{asked:?}");
    assert!(agent::load_policy(&ctx).unwrap().domains.is_empty());

    let sys = with_domains(&["y", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(
        agent::load_policy(&ctx).unwrap().domains,
        [
            "com.apple.*",
            "NSGlobalDomain",
            "com.apphousekitchen.aldente-pro",
            "eu.exelban.Stats"
        ]
    );
}

#[test]
fn in_mode_manage_the_question_about_domains_says_what_the_answer_decides() {
    let there = "com.apphousekitchen.aldente-pro, eu.exelban.Stats. ";
    let manage = "In mode manage, requests at a signed commit write these too. May requests at an unsigned commit and the agent by itself write them as well?";
    for (mode, ask) in [
        ("settings", "May requests write these too?"),
        ("manage", manage),
    ] {
        let sys = with_domains(&["n", "n"]);
        let (ctx, _) = load(&sys);
        let _ = setup::setup(&ctx, with_key(mode), "/bin/heimr");
        let asked = sys.questions();
        let said = format!("heimr.toml also sets {there}{ask}");
        assert!(asked.iter().any(|q| q.contains(&said)), "{mode}: {asked:?}");
    }
}

#[test]
fn domains_on_the_command_line_and_mode_read_ask_nothing_about_them() {
    let sys = with_domains(&["y"]);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        domains: vec!["eu.exelban.Stats".into()],
        ..with_key("settings")
    };
    assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 0);
    assert_eq!(sys.questions().len(), 1);
    assert_eq!(
        agent::load_policy(&ctx).unwrap().domains,
        ["eu.exelban.Stats"]
    );

    let sys = with_domains(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap(),
        0
    );
    assert_eq!(sys.questions().len(), 1);
    assert!(agent::load_policy(&ctx).unwrap().domains.is_empty());
}

#[test]
fn an_address_with_spaces_is_refused_before_it_is_kept() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Mini".into()],
        ssh: Some("me@mini -oProxyCommand=x".into()),
        ..Default::default()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(format!("{err:#}").contains("not a host"), "{err:#}");
    assert!(!text(&sys).contains("ssh ="), "{}", text(&sys));
}

#[test]
fn control_characters_in_an_offer_never_reach_the_terminal() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let mut offer = offer_from("Pro", agent::now());
    offer.by = "Pro\u{1b}[2J\u{7}".into();
    waiting_offer(&sys, &offer);
    sys.set_answers(&["AAAAAAAA", ""]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, SetupArgs::default(), "/bin/heimr").unwrap(),
        2
    );
    let asked = sys.questions();
    assert!(!asked[0].contains('\u{1b}'), "{asked:?}");
    assert!(!asked[0].contains('\u{7}'), "{asked:?}");
}

#[test]
fn the_web_address_goes_into_the_offer_so_the_other_mac_needs_no_question() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    no_branch(&sys, "requests");
    offerable(&sys);
    follows(&sys, "forgejo:me/cfg.git\n");
    sys.set_output("ssh -G forgejo", 0, "hostname 100.80.0.1\nport 2222\n");
    sys.set_answers(&["settings", "", "https://git.example.com", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0);
    let offer: Offer = serde_json::from_slice(&sys.input_of(OFFER_SIGN).unwrap()).unwrap();
    assert_eq!(offer.web.as_deref(), Some("https://git.example.com"));
    assert_eq!(
        fleet_of(&ctx).web.as_deref(),
        Some("https://git.example.com")
    );
}

#[test]
fn a_shorter_list_of_domains_still_never_offers_the_held_ones() {
    let sys = with_domains(&["n", "y"]);
    let policy = agent::Policy {
        domains: vec!["NSGlobalDomain".into()],
        ..Default::default()
    };
    sys.add_file(
        Path::new("/agent.json"),
        &serde_json::to_vec_pretty(&policy).unwrap(),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let asked = sys.questions();
    assert!(asked[0].contains("com.apple.dock"), "{asked:?}");
    assert!(!asked[0].contains("com.apple.Terminal"), "{asked:?}");
    assert_eq!(
        agent::load_policy(&ctx).unwrap().domains,
        ["NSGlobalDomain"]
    );
}

#[test]
fn a_socket_that_is_gone_does_not_stop_signing() {
    let sys = at_mac("Pro");
    store_signer(
        &sys,
        Signer {
            line: FLEET_KEY.to_string(),
            file: None,
            agent: Some("/private/tmp/com.apple.launchd.old/Listeners".to_string()),
        },
    );
    let (ctx, _) = load(&sys);
    let (call, ask) = request_call(&sys);
    sys.set_output(&call, 0, SIG.to_vec());
    let _ = remote::send(&ctx, &["Air".into()], &ask);
    let env = sys.environment_of(&call).expect("signed");
    assert!(
        !env.iter().any(|(name, _)| name == "SSH_AUTH_SOCK"),
        "{env:?}"
    );
}

#[test]
fn a_key_file_named_from_the_current_folder_is_kept_by_its_full_path() {
    let sys = at_mac("Pro");
    let here = std::env::current_dir().unwrap();
    let private = here.join("keys/control");
    let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
    sys.add_file(&private, key);
    sys.add_file(
        &here.join("keys/control.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    sys.add_file(
        Path::new("keys/control.pub"),
        format!("{FILE_KEY}\n").as_bytes(),
    );
    let (ctx, _) = load(&sys);
    let full = private.to_string_lossy().into_owned();
    let signer = setup::signer_from(&ctx, "keys/control").unwrap();
    assert_eq!(signer.file.as_deref(), Some(full.as_str()));
    let signer = setup::signer_from(&ctx, "keys/control.pub").unwrap();
    assert_eq!(signer.file.as_deref(), Some(full.as_str()));
}

fn settings_grant(sys: &FakeSystem, mode: &str, areas: &[&str]) {
    let old = Grant {
        mode: mode.into(),
        keys: vec![FLEET_KEY.into()],
        areas: areas.iter().map(|a| a.to_string()).collect(),
        until: None,
        poll: 120,
        granted: 1,
    };
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(&old).unwrap(),
    );
}

fn without_key(mode: &str) -> SetupArgs {
    SetupArgs {
        mode: Some(mode.into()),
        ..Default::default()
    }
}

#[test]
fn return_at_the_key_question_keeps_the_keys_already_allowed() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "settings", &[]);
    sys.set_answers(&["", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, without_key("read"), "/bin/heimr").unwrap(),
        0
    );
    let grant = grant_of(&sys).unwrap();
    assert_eq!(grant.mode, "read");
    assert_eq!(grant.keys, [FLEET_KEY]);
    assert!(
        sys.questions()
            .iter()
            .any(|q| q.contains("Return keeps the 1 key already allowed")),
        "{:?}",
        sys.questions()
    );
}

fn hold_only_a_cut_key(sys: &FakeSystem) {
    let mut grant = grant_of(sys).unwrap();
    grant.keys = vec![format!("{} fleet@heimr", &FLEET_KEY[..60])];
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(&grant).unwrap(),
    );
}

#[test]
fn setup_with_the_whole_key_replaces_one_that_was_cut_off() {
    for mode in ["read", "settings"] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        let (ctx, _) = load(&sys);
        let again = |answer: &str| {
            sys.set_answers(&[answer]);
            setup::setup(&ctx, with_key(mode), "/bin/heimr").unwrap()
        };
        assert_eq!(again("y"), 0);
        hold_only_a_cut_key(&sys);
        assert_eq!(again("n"), 2, "{mode}: the whole key needs consent");
        assert_ne!(grant_of(&sys).unwrap().keys, [FLEET_KEY]);
        assert_eq!(again("y"), 0);
        assert_eq!(grant_of(&sys).unwrap().keys, [FLEET_KEY], "{mode}");
    }
}

#[test]
fn setup_does_not_offer_to_keep_a_key_that_was_cut_off() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "read", &[]);
    hold_only_a_cut_key(&sys);
    sys.set_answers(&["", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, without_key("read"), "/bin/heimr").unwrap(),
        2
    );
    assert!(
        !sys.questions().iter().any(|q| q.contains("Return keeps")),
        "{:?}",
        sys.questions()
    );
}

#[test]
fn setup_again_after_a_move_points_the_agent_at_this_state() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "read", &[]);
    let (ctx, _) = load(&sys);
    let again = || {
        sys.set_answers(&["", "y"]);
        assert_eq!(
            setup::setup(&ctx, without_key("read"), "/bin/heimr").unwrap(),
            0
        );
    };
    again();
    let agent = agent::plist_path(&ctx);
    let text = sys.file_text(&agent).unwrap();
    let here = "<string>--state</string><string>/state.json</string>";
    assert!(text.contains(here), "{text}");
    sys.add_file(&agent, text.replace("/state.json", "/old.json").as_bytes());
    again();
    let text = sys.file_text(&agent).unwrap();
    assert!(text.contains(here), "{text}");
}

#[test]
fn setup_again_takes_the_jobs_back_from_another_repository() {
    type Change = fn(String) -> String;
    let changes: [Change; 2] = [
        |text| text.replace("<string>/repo</string>", "<string>/other</string>"),
        |_| "<plist/>".to_string(),
    ];
    for change in changes {
        for job in [agent::plist_path, remote::poll_plist] {
            let sys = at_mac("Mini");
            target_ready(&sys);
            sys.add_file(Path::new("/other/heimr.toml"), CONFIG.as_bytes());
            let (ctx, _) = load(&sys);
            let again = || {
                sys.set_answers(&["y"]);
                setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap()
            };
            assert_eq!(again(), 0);
            let before = sys.file_text(&job(&ctx)).unwrap();
            assert!(before.contains("<string>/repo</string>"), "{before}");
            sys.add_file(&job(&ctx), change(before.clone()).as_bytes());
            assert_eq!(again(), 0);
            assert_eq!(sys.file_text(&job(&ctx)).unwrap(), before);
        }
    }
}

#[test]
fn return_without_any_key_still_changes_nothing() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["", "y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, without_key("read"), "/bin/heimr").unwrap(),
        2
    );
    assert!(grant_of(&sys).is_none());
}

#[test]
fn a_new_mode_leaves_out_the_areas_it_does_not_apply() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "manage", &["packages", "dock"]);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let grant = grant_of(&sys).unwrap();
    assert_eq!(grant.mode, "settings");
    assert_eq!(grant.areas, ["dock"]);
    sys.set_answers(&["y"]);
    assert_eq!(
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap(),
        0
    );
    let grant = grant_of(&sys).unwrap();
    assert_eq!(grant.mode, "read");
    assert!(grant.areas.is_empty(), "{grant:?}");
}

#[test]
fn an_agent_that_cannot_start_leaves_remote_control_as_it_was() {
    let failing =
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let err = setup::setup(&ctx, with_key("settings"), "/bin/heimr").expect_err("no agent");
    assert!(
        format!("{err:#}").contains("remote control remains unchanged"),
        "{err:#}"
    );
    assert!(grant_of(&sys).is_none());

    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "settings", &["dock"]);
    sys.set_output_full(failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").expect_err("no agent");
    let grant = grant_of(&sys).unwrap();
    assert_eq!(grant.mode, "settings");
    assert_eq!(grant.areas, ["dock"]);
}

#[test]
fn an_agent_that_cannot_start_puts_back_the_agent_from_before() {
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let failing =
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let policy = agent::policy_path(&ctx);
    let mut kept_plist = sys.file(plist).unwrap();
    kept_plist.extend_from_slice(b"\n");
    sys.add_file(plist, &kept_plist);
    let mut kept_policy = sys.file(&policy).unwrap();
    kept_policy.extend_from_slice(b"\n");
    sys.add_file(&policy, &kept_policy);
    let started = sys.calls().iter().filter(|c| *c == failing).count();

    sys.set_output_full(failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
    sys.set_answers(&["y"]);
    setup::setup(&ctx, with_key("read"), "/bin/heimr").expect_err("no agent");
    assert_eq!(sys.file(plist).unwrap(), kept_plist);
    assert_eq!(sys.file(&policy).unwrap(), kept_policy);
    assert_eq!(grant_of(&sys).unwrap().mode, "settings");
    let tried = sys.calls().iter().filter(|c| *c == failing).count();
    assert_eq!(tried - started, 2, "{:?}", sys.calls());
}

fn commit_check(signers: &str, commit: &str) -> String {
    git(&format!("-c gpg.ssh.allowedSignersFile={signers} -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit {commit}"))
}

fn catches_up(sys: &FakeSystem) {
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    sys.set_output(&commit_check("/tmp/heimr-allowed-signers", "HEAD"), 0, "");
    sys.set_output(&commit_check("/allowed-signers", "HEAD"), 0, "");
}

fn one_signed_commit_comes_in(sys: &FakeSystem) {
    sys.set_output(&git("rev-list HEAD..@{u}"), 0, "aaaaaaa1111\n");
    let check = commit_check("/tmp/heimr-allowed-signers", "aaaaaaa1111");
    sys.set_output(&check, 0, "");
    sys.set_output(&git("merge --ff-only --quiet aaaaaaa1111"), 0, "");
    sys.set_output(&git("show aaaaaaa1111:./heimr.toml"), 0, CONFIG);
}

fn manage_with(key: &str) -> SetupArgs {
    SetupArgs {
        keys: vec![key.into()],
        ..with_key("manage")
    }
}

#[test]
fn the_key_of_a_setup_that_failed_does_not_stay_trusted() {
    let agent_job =
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
    let poll_job =
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.poll.plist";
    let kept = [
        "/allowed-signers",
        "/remote.json",
        "/agent.json",
        "/state.verified",
        "/state.upstream",
    ]
    .map(Path::new);
    for failing in [agent_job, poll_job] {
        for first in [true, false] {
            let sys = at_mac("Mini");
            target_ready(&sys);
            catches_up(&sys);
            let (ctx, _) = load(&sys);
            if first {
                sys.set_answers(&["y"]);
                setup::setup(&ctx, manage_with(OTHER_KEY), "/bin/heimr").unwrap();
                sys.add_file(Path::new("/state.verified"), format!("{TIP}\n").as_bytes());
                sys.add_file(Path::new("/state.upstream"), format!("{TIP}\n").as_bytes());
            }
            let before = kept.map(|path| sys.file(path));
            assert_eq!(before.iter().all(Option::is_some), first);
            sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
            sys.set_output_full(failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
            sys.set_answers(&["y"]);
            let err = setup::setup(&ctx, manage_with(FLEET_KEY), "/bin/heimr").unwrap_err();
            assert!(format!("{err:#}").contains("remains unchanged"), "{err:#}");
            let log = Path::new("/Users/test/Library/Logs/heimr/remote.log");
            let log = sys.file_text(log).unwrap();
            let last = log.lines().last().unwrap();
            assert!(
                last.ends_with("setup failed, so the earlier settings are back"),
                "{log}"
            );
            for (path, held) in kept.iter().zip(before) {
                assert_eq!(sys.file(path), held, "{failing} {}", path.display());
            }
        }
    }
}

#[test]
fn a_setup_that_failed_takes_no_commits_of_the_refused_key() {
    let jobs = ["agent", "poll"].map(|job| {
        format!(
            "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.{job}.plist"
        )
    });
    let merge = git("merge --ff-only --quiet aaaaaaa1111");
    for failing in jobs {
        let sys = at_mac("Mini");
        target_ready(&sys);
        catches_up(&sys);
        one_signed_commit_comes_in(&sys);
        let check = commit_check("/tmp/heimr-allowed-signers", "aaaaaaa1111");
        sys.set_output_full(&failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, manage_with(FLEET_KEY), "/bin/heimr").unwrap_err();
        assert!(sys.called(&check), "{:?}", sys.calls());
        assert!(!sys.called(&merge), "{failing}: {:?}", sys.calls());

        sys.set_output(&failing, 0, "");
        sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
        sys.set_answers(&["y"]);
        assert_eq!(
            setup::setup(&ctx, manage_with(FLEET_KEY), "/bin/heimr").unwrap(),
            0
        );
        let calls = sys.calls();
        let at = |call: &str| calls.iter().rposition(|c| c == call).expect("the call");
        assert!(at("write /allowed-signers") < at(&merge), "{calls:?}");
        assert!(at(&merge) < at("write /state.verified"), "{calls:?}");
    }
}

#[test]
fn a_new_key_is_trusted_only_once_the_mac_has_caught_up() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    catches_up(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    let calls = sys.calls();
    let at = |call: &str| calls.iter().position(|c| c == call).expect("the call");
    let written = at("write /allowed-signers");
    assert!(at(&git("fetch --quiet --no-tags")) < written, "{calls:?}");
    assert!(
        at(&commit_check("/tmp/heimr-allowed-signers", "HEAD")) < written,
        "{calls:?}"
    );
    assert!(at("write /remote.json") < written, "{calls:?}");
    assert!(!sys.exists(Path::new("/tmp/heimr-allowed-signers")));
}

#[test]
fn failed_takeover_scenario() {
    if !child() {
        return;
    }
    for job in ["agent", "poll"] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.add_file(Path::new("/other/heimr.toml"), CONFIG.as_bytes());
        let (ctx, _) = load(&sys);
        sys.set_answers(&["y"]);
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
        let jobs = [agent::plist_path(&ctx), remote::poll_plist(&ctx)];
        let theirs = jobs.clone().map(|plist| {
            let text = sys.file_text(&plist).unwrap();
            let text = text.replace("<string>/repo</string>", "<string>/other</string>");
            sys.add_file(&plist, text.as_bytes());
            text
        });
        let bootstrap = |job: &str| {
            format!("launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.{job}.plist")
        };
        sys.set_output_sequence(&bootstrap(job), &[5, 0]);
        sys.set_answers(&["y"]);
        println!("TRY {job}");
        let err = setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap_err();
        println!("{err:#}");
        for (plist, text) in jobs.iter().zip(theirs) {
            let kept = sys.file_text(plist).unwrap() == text;
            println!("{job} fails, kept {kept}");
        }
        let last = sys
            .calls()
            .into_iter()
            .rfind(|c| c.contains("dev.heimr.poll"));
        assert_eq!(last, Some(bootstrap("poll")));
        sys.set_answers(&["y"]);
        eprintln!("AGAIN");
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
        eprintln!("END");
    }
}

#[test]
fn a_failed_setup_leaves_both_jobs_to_the_other_repository() {
    let out = printed!("failed_takeover_scenario");
    for job in ["agent", "poll"] {
        let kept = out.matches(&format!("{job} fails, kept true")).count();
        assert_eq!(kept, 2, "{out}");
    }
    assert_eq!(out.matches("remains unchanged").count(), 2, "{out}");
    let told = "worked for /other until now";
    assert_eq!(out.matches(told).count(), 2, "{out}");
    for again in out.split("AGAIN").skip(1) {
        assert!(again.split("END").next().unwrap().contains(told), "{out}");
    }
}

#[test]
fn an_agent_that_cannot_start_on_a_fresh_mac_leaves_no_agent_behind() {
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let failing =
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/dev.heimr.agent.plist";
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(failing, 5, "", "Bootstrap failed: 5: Input/output error\n");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("settings"), "/bin/heimr").expect_err("no agent");
    assert!(sys.file(plist).is_none());
    assert!(sys.file(&agent::policy_path(&ctx)).is_none());
    assert!(grant_of(&sys).is_none());
    assert_eq!(
        sys.calls().iter().filter(|c| *c == failing).count(),
        1,
        "{:?}",
        sys.calls()
    );
}

#[test]
fn remote_setup_takes_the_interval_from_the_repository_first() {
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let sys = setup_as("Mini", &format!("{CONFIG}\n[automation]\ninterval = 600\n"));
    on_repo(&sys);
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let text = sys.file_text(plist).unwrap();
    sys.add_file(
        plist,
        text.replace("<integer>600</integer>", "<integer>300</integer>")
            .as_bytes(),
    );
    assert_eq!(agent::installed_interval(&ctx), Some(300));
    sys.set_answers(&["y"]);
    assert_eq!(
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap(),
        0
    );
    let text = sys.file_text(plist).unwrap();
    assert!(
        text.contains("<key>StartInterval</key><integer>600</integer>"),
        "{text}"
    );
}

#[test]
fn remote_setup_keeps_the_interval_the_agent_runs_with() {
    let plist = Path::new("/Users/test/Library/LaunchAgents/dev.heimr.agent.plist");
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap(),
        0
    );
    let text = sys.file_text(plist).unwrap();
    assert!(
        text.contains("<key>StartInterval</key><integer>900</integer>"),
        "{text}"
    );
    sys.add_file(
        plist,
        text.replace("<integer>900</integer>", "<integer>300</integer>")
            .as_bytes(),
    );
    assert_eq!(agent::installed_interval(&ctx), Some(300));
    sys.set_answers(&["y"]);
    assert_eq!(
        setup::setup(&ctx, with_key("read"), "/bin/heimr").unwrap(),
        0
    );
    let text = sys.file_text(plist).unwrap();
    assert!(
        text.contains("<key>StartInterval</key><integer>300</integer>"),
        "{text}"
    );
}

#[test]
fn held_back_setup_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Mini",
        &format!("{CONFIG}\n[automation]\nremote = \"read\"\n"),
    );
    on_repo(&sys);
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let code = setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    println!("exit {code}");
}

#[test]
fn the_last_line_names_the_mode_the_repository_holds_this_mac_at() {
    let out = printed!("held_back_setup_scenario");
    assert!(
        out.contains(
            "This Mac allows mode settings, and [automation] remote in heimr.toml holds it at read."
        ),
        "{out}"
    );
    assert!(
        !out.contains("Remote control is on in mode settings"),
        "{out}"
    );
    assert!(out.contains("exit 0"), "{out}");
}

fn clone_through_alias(shown: &str) -> FakeSystem {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "forge:me/cfg.git\n");
    sys.set_output("ssh -G forge", 0, shown);
    sys.set_answers(&["settings", ""]);
    sys
}

fn cloned_from(shown: &str, address: &str) -> bool {
    cloned_with(shown, address, 128)
}

fn cloned_with(shown: &str, address: &str, home_probe: i32) -> bool {
    let sys = clone_through_alias(shown);
    sys.set_output(
        &git("ls-remote --heads ssh://forge/~/me/cfg.git"),
        home_probe,
        "",
    );
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let prepare = prepare_query(&ctx);
    sys.set_output_full(&prepare, 1, "", "FAIL  no repository found: pass --repo\n");
    let inner = format!(
        "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; heimr --machine Mini init {}",
        shell_quote(address)
    );
    let clone = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(&inner)));
    sys.set_output(&clone, 0, "");
    sys.set_output_after(&clone, &prepare, 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    let _ = setup::add(&ctx, add_mini());
    sys.called(&clone)
}

#[test]
fn an_alias_of_this_mac_reaches_the_other_mac_as_the_host_behind_it() {
    assert!(cloned_from(
        "user git\nhostname git.example.com\nport 22\n",
        "git@git.example.com:me/cfg.git"
    ));
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let own = "git@[2001:db8::1]:me/cfg.git";
    follows(&sys, own);
    let behind = "user git\nhostname 2001:db8::1\nport 2222\n";
    sys.set_output("ssh -G 2001:db8::1", 0, behind);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let missing = "FAIL  no repository found: pass --repo\n";
    sys.set_output_full(&prepare_query(&ctx), 1, "", missing);
    let _ = setup::add(&ctx, add_mini());
    let asked = sys.questions();
    assert!(
        asked
            .iter()
            .any(|q| q.contains("Clone ssh://git@[2001:db8::1]:2222/me/cfg.git there")),
        "{asked:?}"
    );
    assert!(cloned_from(
        "user git\nhostname 10.0.0.7\nport 2222\n",
        "ssh://git@10.0.0.7:2222/me/cfg.git"
    ));
    assert!(cloned_from(
        "user me\nhostname fd7a::7\nport 22\n",
        "me@[fd7a::7]:me/cfg.git"
    ));
    assert!(cloned_from(
        "user me\nhostname forge\nport 22\n",
        "forge:me/cfg.git"
    ));
    assert!(cloned_from("", "forge:me/cfg.git"));
}

fn clone_question(url: &str, shown: &str) -> String {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_variable("USER", "me");
    follows(&sys, format!("{url}\n"));
    sys.set_output_prefix("ssh -G ", 0, shown);
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output_full(
        &prepare_query(&ctx),
        1,
        "",
        "FAIL  no repository found: pass --repo\n",
    );
    let _ = setup::add(&ctx, add_mini());
    let asked = sys.questions().join("\n");
    let (_, rest) = asked.split_once("Clone ").expect(&asked);
    rest.split_once(" there now?").expect(&asked).0.to_string()
}

#[test]
fn the_clone_address_carries_port_and_user_from_the_ssh_configuration() {
    let own = "user git\nhostname git.example.com\nport 2222\n";
    let plain = "user me\nhostname git.example.com\nport 22\n";
    let alias = "user git\nhostname 10.0.0.7\nport 2222\n";
    for (url, shown, expected) in [
        (
            "git@git.example.com:me/cfg.git",
            own,
            "ssh://git@git.example.com:2222/me/cfg.git",
        ),
        (
            "git.example.com:me/cfg.git",
            "user git\nhostname git.example.com\nport 22\n",
            "git@git.example.com:me/cfg.git",
        ),
        (
            "git.example.com:me/cfg.git",
            plain,
            "git.example.com:me/cfg.git",
        ),
        (
            "ssh://git.example.com/me/cfg.git",
            plain,
            "ssh://git.example.com/me/cfg.git",
        ),
        (
            "ssh://git@git.example.com/me/cfg.git",
            own,
            "ssh://git@git.example.com:2222/me/cfg.git",
        ),
        (
            "ssh://forge/me/cfg.git",
            alias,
            "ssh://git@10.0.0.7:2222/me/cfg.git",
        ),
        (
            "ssh://admin@forge:29418/me/cfg.git",
            alias,
            "ssh://admin@10.0.0.7:29418/me/cfg.git",
        ),
        (
            "ssh://git@[fd7a::7]:2222/me/cfg.git",
            "user me\nhostname fd7a::7\nport 22\n",
            "ssh://git@[fd7a::7]:2222/me/cfg.git",
        ),
    ] {
        assert_eq!(clone_question(url, shown), expected, "{url}");
    }
}

#[test]
fn a_server_that_finds_the_repository_in_its_home_keeps_the_path_there() {
    assert!(cloned_with(
        "user git\nhostname 10.0.0.7\nport 2222\n",
        "ssh://git@10.0.0.7:2222/~/me/cfg.git",
        0
    ));
    assert!(cloned_with(
        "user git\nhostname 10.0.0.7\nport 2222\n",
        "ssh://git@10.0.0.7:2222/me/cfg.git",
        128
    ));
}

fn manage_mac() -> FakeSystem {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let verify = git("-c gpg.ssh.allowedSignersFile=/tmp/heimr-allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 1, "");
    for args in [
        "rev-parse HEAD",
        "fetch --quiet --no-tags origin",
        "rev-parse @{u}",
    ] {
        sys.set_output(&git(args), 0, format!("{AT}\n"));
    }
    sys.set_answers(&[""]);
    sys
}

fn manage_add(sys: &FakeSystem) -> anyhow::Result<i32> {
    let (ctx, _) = load(sys);
    let args = AddArgs {
        mode: Some("manage".into()),
        ..add_mini()
    };
    setup::add(&ctx, args)
}

fn set_locally(call: &str) -> bool {
    call.contains("config --local") && !call.contains("--get")
}

#[test]
fn mode_manage_changes_nothing_when_the_signed_commit_cannot_go_out() {
    let sys = manage_mac();
    sys.set_output(&git("rev-parse @{u}"), 0, format!("{TIP}\n"));
    let err = manage_add(&sys).unwrap_err();
    assert!(
        format!("{err:#}").contains("nothing has changed yet"),
        "{err:#}"
    );
    assert!(
        !sys.calls().iter().any(|c| set_locally(c)),
        "{:?}",
        sys.calls()
    );
    let sys = manage_mac();
    sys.set_output(&git("diff --cached --name-only"), 0, "notes.txt\n");
    let err = manage_add(&sys).unwrap_err();
    assert!(
        format!("{err:#}").contains("files are staged in this repository (notes.txt)"),
        "{err:#}"
    );
    assert!(
        !sys.calls().iter().any(|c| set_locally(c)),
        "{:?}",
        sys.calls()
    );
}

fn skipped_deploy_key(ready: Vec<u8>) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "git@git.example.com:me/cfg.git\n");
    sys.set_output(
        "ssh -G git@git.example.com",
        0,
        "user git\nhostname git.example.com\n",
    );
    sys.set_output("pbcopy", 0, "");
    sys.set_output("open https://git.example.com/me/cfg/settings/keys", 0, "");
    sys.set_answers(&["settings", "s"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, ready);
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    let code = setup::add(&ctx, add_mini()).unwrap();
    println!("exit {code}");
}

#[test]
fn skipped_deploy_key_scenario() {
    if crate::support::child() {
        skipped_deploy_key(prepared(false));
    }
}

#[test]
fn read_only_deploy_key_scenario() {
    if crate::support::child() {
        let mut ready: Prepared = serde_json::from_slice(&prepared(false)).unwrap();
        ready.reaches = true;
        skipped_deploy_key(serde_json::to_vec(&ready).unwrap());
    }
}

#[test]
fn a_skipped_deploy_key_leaves_the_mac_waiting() {
    let out = crate::support::printed!("skipped_deploy_key_scenario");
    assert!(
        out.contains("the agent on Mini cannot push to the repository yet"),
        "{out}"
    );
    assert!(
        out.contains("nor answers them; once its deploy key is added"),
        "{out}"
    );
    assert!(out.contains("Mini still to finish"), "{out}");
    assert!(!out.contains("Mini takes requests"), "{out}");
}

#[test]
fn a_deploy_key_that_may_only_read_is_not_said_to_hide_requests() {
    let out = crate::support::printed!("read_only_deploy_key_scenario");
    assert!(
        out.contains(
            "it sees requests, but none of its answers arrive; once its deploy key may write"
        ),
        "{out}"
    );
    assert!(!out.contains("neither sees"), "{out}");
}

#[test]
fn a_yes_to_the_address_question_takes_the_suggestion() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_output("tailscale status --json", 0, peers(true));
    sys.set_variable("USER", "pro");
    no_branch(&sys, "requests");
    offerable(&sys);
    sys.set_answers(&["settings", "y", "s"]);
    let (ctx, _) = load(&sys);
    let _ = setup::add(&ctx, add_without_address());
    let asked = sys.questions();
    assert!(
        asked[1].contains("user@host when the account there is not pro"),
        "{asked:?}"
    );
    assert!(sys.called(&ssh_open("100.64.0.7")), "{:?}", sys.calls());
}

#[test]
fn a_no_and_a_skip_count_in_capital_letters_too() {
    for (no, skip) in [("N", "S"), ("no", "s"), ("Nein", "S")] {
        let sys = at_mac("Pro");
        store_signer(&sys, chosen_key());
        sys.set_output("tailscale status --json", 0, peers(true));
        no_branch(&sys, "requests");
        offerable(&sys);
        sys.set_answers(&["settings", no, skip]);
        let (ctx, _) = load(&sys);
        assert_eq!(setup::add(&ctx, add_without_address()).unwrap(), 0);
        assert!(!sys.called("ssh -f"), "{no}: {:?}", sys.calls());
        assert!(!sys.called("pause"), "{skip}: {:?}", sys.calls());
    }
}

#[test]
fn a_skipped_deploy_key_takes_a_capital_s() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let push = "push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe";
    sys.set_output(&git(push), 1, "");
    sys.set_answers(&["S", "n"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    let asked = sys.questions();
    assert!(asked[0].contains("s skips this"), "{asked:?}");
    assert!(asked[1].contains("send requests"), "{asked:?}");
}

#[test]
fn a_key_from_the_list_that_cannot_sign_is_not_taken() {
    let sys = at_mac("Pro");
    sys.add_file(Path::new(SECRETIVE), b"");
    sys.set_output("/usr/bin/ssh-add -L", 0, format!("{FLEET_KEY}\n"));
    sys.set_output_full(OFFER_SIGN, 255, "", "agent refused operation\n");
    sys.set_answers(&["heimr fleet"]);
    let (ctx, _) = load(&sys);
    assert_eq!(setup::key(&ctx, None).unwrap(), 2);
    assert!(fleet_of(&ctx).signer.is_none());
    assert!(sys.called(OFFER_SIGN), "{:?}", sys.calls());
}

#[test]
fn prepare_with_an_address_runs_on_a_mac_without_a_repository() {
    let dir = std::env::temp_dir().join(format!("heimr-prepare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .args(["--repo"])
        .arg(dir.join("no-repo"))
        .args(["--machine", "Mini", "--state"])
        .arg(dir.join("state.json"))
        .args(["remote", "prepare", "--url"])
        .arg(format!("file://{}", dir.join("nothing.git").display()))
        .env("HEIMR_HOME", &dir)
        .env("HOME", &dir)
        .env_remove("HEIMR_REPO")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let answer: Prepared = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!answer.reaches, "{answer:?}");
    assert!(answer.git_key.starts_with("ssh-ed25519 "), "{answer:?}");
    assert!(
        answer.ssh_command.contains("IdentitiesOnly=yes"),
        "{answer:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mac_without_command_line_tools_is_offered_bootstrap_before_the_clone() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", "", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(&url_query, 0, for_clone(true, ""));
    sys.set_output(&ssh_query(TARGET, setup::TOOLS_PROBE), 0, "none\n");
    let inner = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; export PATH; heimr bootstrap";
    let bootstrap = ssh_session(TARGET, &format!("sh -lc {}", shell_quote(inner)));
    sys.set_output(&bootstrap, 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    let at = |call: &str| sys.calls().iter().position(|c| c == call).expect(call);
    assert!(at(&bootstrap) < at(&url_query), "{:?}", sys.calls());
    assert!(at(&url_query) < at(&clone));
    assert!(
        sys.questions()[1].contains("Command Line Tools"),
        "{:?}",
        sys.questions()
    );
}

#[test]
fn declined_bootstrap_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(&url_query, 0, for_clone(true, ""));
    sys.set_output(&ssh_query(TARGET, setup::TOOLS_PROBE), 0, "none\n");
    let code = setup::add(&ctx, add_mini()).unwrap();
    assert!(!sys.called(&url_query), "{:?}", sys.calls());
    assert!(!sys.called(&clone), "{:?}", sys.calls());
    println!("exit {code}");
}

#[test]
fn a_declined_bootstrap_stops_before_the_clone_and_names_the_tools() {
    let out = crate::support::printed!("declined_bootstrap_scenario");
    assert!(
        out.contains("the clone needs the Command Line Tools on Mini"),
        "{out}"
    );
    assert!(
        !out.contains("a key on Mini that the Git host accepts"),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
}

const CLUSTER: &str =
    "[profile.build]\nssh = \"admin@{machine}.local\"\n\n[machine.Pro]\n\n[machine.Mini]\n";

fn new_node(ssh: &str) -> (FakeSystem, String) {
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some(ssh.into()),
        profiles: vec!["build".into()],
        ..Default::default()
    };
    let outcome = setup::add(&ctx, args);
    let said = match outcome {
        Ok(code) => format!("exit {code}"),
        Err(e) => format!("{e:#}"),
    };
    (sys, said)
}

#[test]
fn a_new_mac_with_a_bad_address_gets_no_section() {
    for bad in ["me@node-03 host", "-oProxyCommand=x"] {
        let (sys, said) = new_node(bad);
        assert!(said.contains("not a host"), "{said}");
        assert_eq!(text(&sys), CLUSTER);
        assert!(!sys.called(&git("add")), "{:?}", sys.calls());
    }
}

#[test]
fn a_new_mac_gets_its_section_before_anything_happens_there() {
    let (sys, said) = new_node("admin@node-03.local");
    let toml = text(&sys);
    assert!(
        toml.contains("[machine.node-03]\nprofiles = [\"build\"]\n"),
        "{toml}\n{said}"
    );
    assert!(!toml.contains("ssh = \"admin@node-03.local\""), "{toml}");
    assert!(sys.questions()[1].contains("Add [machine.node-03] with the profile build"));
    let calls = sys.calls();
    let committed = calls
        .iter()
        .position(|c| c.starts_with("git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store"))
        .unwrap_or_else(|| panic!("no commit: {said} {calls:?}"));
    assert!(
        !calls[..committed].iter().any(|c| c.starts_with("ssh ")),
        "the section is committed before heimr reaches the new Mac: {calls:?}"
    );

    let (sys, _) = new_node("root@10.0.0.3");
    assert!(
        text(&sys).contains("ssh = \"root@10.0.0.3\""),
        "{}",
        text(&sys)
    );
}

#[test]
fn a_commit_signs_through_the_agent_of_the_chosen_key() {
    let commit = git("-c user.useConfigOnly=true commit -m Add machine node-03");
    for (configured, expected) in [(true, Some(SECRETIVE)), (false, None)] {
        let sys = setup_as("Pro", CLUSTER);
        on_repo(&sys);
        store_signer(&sys, chosen_key());
        if configured {
            sys.add_file(
                Path::new("/repo/.git/config"),
                format!("[user]\n\tsigningkey = key::{FLEET_KEY}\n").as_bytes(),
            );
        }
        sys.set_answers(&["settings", ""]);
        sys.set_output(IDENTITY, 0, "Me <me@example.org> 0 +0000\n");
        sys.set_output(&commit, 0, "[main abc1234] Add machine node-03\n");
        sys.set_output(
            "git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store",
            0,
            "",
        );
        sys.set_output_after(
            "git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store",
            &git("-c core.quotePath=false diff --cached --name-only --relative"),
            0,
            "heimr.toml\n",
        );
        let (ctx, _) = load(&sys);
        let args = AddArgs {
            machines: vec!["node-03".into()],
            ssh: Some("admin@node-03.local".into()),
            profiles: vec!["build".into()],
            ..Default::default()
        };
        let _ = setup::add(&ctx, args);
        let env = sys
            .environment_of(&commit)
            .unwrap_or_else(|| panic!("no commit: {:?}", sys.calls()));
        let socket = env
            .iter()
            .find(|(k, _)| k == "SSH_AUTH_SOCK")
            .map(|(_, v)| v.as_str());
        assert_eq!(socket, expected, "{env:?}");
    }
}

#[test]
fn adding_a_mac_leaves_uncommitted_changes_alone() {
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_output(
        &git("-c core.quotePath=false status --porcelain -z --no-renames --ignore-submodules=dirty --untracked-files=all -- :(literal)heimr.toml :(exclude,glob)**/.DS_Store"),
        0,
        " M heimr.toml\0",
    );
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        profiles: vec!["build".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(
        err.to_string()
            .contains("changes to heimr.toml are not committed yet"),
        "{err}"
    );
    assert!(!text(&sys).contains("[machine.node-03]"), "{}", text(&sys));
    assert!(!sys.called(&git("push")), "{:?}", sys.calls());
}

#[test]
fn adding_a_mac_asks_for_no_commit_of_an_older_submodule() {
    let link = "files/home";
    let plain = |args: &str| {
        git(&format!(
            "-c rebase.autoStash=false -c core.quotePath=false {args}"
        ))
    };
    let inside = |args: &str| plain(&format!("-C {link} {args}"));
    for contains in [true, false] {
        let sys = setup_as("Pro", CLUSTER);
        on_repo(&sys);
        store_signer(&sys, chosen_key());
        sys.add_file(Path::new("/repo/.gitmodules"), b"");
        sys.add_file(Path::new("/repo/files/home/.git"), b"");
        let status = git("-c core.quotePath=false status --porcelain");
        sys.set_output_prefix(&status, 0, format!(" M {link}\0"));
        let modules = format!("submodule.dots.path\n{link}\0");
        sys.set_output_prefix(
            &plain("config -z -f /repo/.gitmodules"),
            0,
            modules.as_str(),
        );
        let entry = format!("160000 abc 0\t{link}\0");
        sys.set_output_prefix(&plain("ls-files --stage"), 0, entry.as_str());
        sys.set_output(&inside("rev-parse --verify --quiet HEAD"), 0, "def\n");
        let code = if contains { 0 } else { 1 };
        sys.set_output(&inside("merge-base --is-ancestor abc HEAD"), code, "");
        sys.set_answers(&["settings", ""]);
        let (ctx, _) = load(&sys);
        let args = AddArgs {
            machines: vec!["node-03".into()],
            ssh: Some("admin@node-03.local".into()),
            profiles: vec!["build".into()],
            ..Default::default()
        };
        let said = setup::add(&ctx, args).map_err(|e| e.to_string());
        let open = "changes to files/home are not committed yet";
        let refused = said.as_ref().is_err_and(|e| e.contains(open));
        assert_eq!(refused, contains, "{said:?}");
        let added = text(&sys).contains("[machine.node-03]");
        assert_eq!(added, !contains, "{}", text(&sys));
    }
}

#[test]
fn a_commit_in_a_worktree_signs_through_the_agent_of_the_chosen_key() {
    let commit = git("-c user.useConfigOnly=true commit -m Add machine node-03");
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.add_file(
        Path::new("/repo/.git"),
        b"gitdir: /main/.git/worktrees/repo\n",
    );
    sys.add_file(Path::new("/main/.git/worktrees/repo/commondir"), b"../..\n");
    sys.add_file(
        Path::new("/main/.git/config"),
        format!("[user]\n\tsigningkey = key::{FLEET_KEY}\n").as_bytes(),
    );
    sys.set_answers(&["settings", ""]);
    sys.set_output(IDENTITY, 0, "Me <me@example.org> 0 +0000\n");
    sys.set_output(&commit, 0, "[main abc1234] Add machine node-03\n");
    sys.set_output(
        "git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store",
        0,
        "",
    );
    sys.set_output_after(
        "git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store",
        &git("-c core.quotePath=false diff --cached --name-only --relative"),
        0,
        "heimr.toml\n",
    );
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        profiles: vec!["build".into()],
        ..Default::default()
    };
    let _ = setup::add(&ctx, args);
    let env = sys
        .environment_of(&commit)
        .unwrap_or_else(|| panic!("no commit: {:?}", sys.calls()));
    let socket = env
        .iter()
        .find(|(k, _)| k == "SSH_AUTH_SOCK")
        .map(|(_, v)| v.as_str());
    assert_eq!(socket, Some(SECRETIVE), "{env:?}");
}

#[test]
fn the_question_before_adding_a_mac_names_the_commits_the_push_takes_along() {
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_output(&git("rev-list --count @{u}..HEAD"), 0, "3\n");
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        profiles: vec!["build".into()],
        ..Default::default()
    };
    let _ = setup::add(&ctx, args);
    let asked = sys.questions();
    assert!(
        asked
            .iter()
            .any(|q| q
                .contains("the push also sends 3 commits of this Mac that are not on origin yet")),
        "{asked:?}"
    );
    assert!(!sys.called(&git("push")), "{:?}", sys.calls());
}

#[test]
fn picking_from_several_macs_takes_no_ssh_address_and_can_be_cancelled() {
    let sys = setup_as("Pro", "[machine.Pro]\n\n[machine.Mini]\n\n[machine.Air]\n");
    on_repo(&sys);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        ssh: Some("admin@node-01.local".into()),
        ..Default::default()
    };
    sys.set_answers(&["Mini,Air"]);
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(
        format!("{err:#}").contains("--ssh is the address of one Mac"),
        "{err:#}"
    );
    sys.set_answers(&[""]);
    assert_eq!(setup::add(&ctx, AddArgs::default()).unwrap(), 2);
    assert!(sys.questions().iter().any(|q| q.contains("Which Macs")));
}

#[test]
fn a_new_mac_needs_a_known_profile_and_an_address() {
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        profiles: vec!["gpu".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(format!("{err:#}").contains("no profile gpu"), "{err:#}");
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ..Default::default()
    };
    let err = setup::add(&ctx, args).unwrap_err();
    assert!(format!("{err:#}").contains("no machine node-03"), "{err:#}");
    assert_eq!(text(&sys), CLUSTER);
}

#[test]
fn a_network_name_takes_only_letters_digits_and_dashes() {
    for (machine, host) in [
        ("node-03", "node-03"),
        ("Kim's Mac mini", "Kim-s-Mac-mini"),
        ("--x--", "x"),
        ("!!!", "mac"),
        ("Mäc", "M-c"),
    ] {
        assert_eq!(setup::host_name(machine), host, "{machine}");
    }
}

#[test]
fn a_mac_with_another_name_is_offered_its_name_from_heimr_toml() {
    for (agree, renamed) in [("", true), ("n", false)] {
        let sys = at_mac("Pro");
        store_signer(&sys, chosen_key());
        sys.set_answers(&["settings", agree]);
        let (ctx, _) = load(&sys);
        let target = "me@Mac-mini.local";
        sys.set_output(&ssh_open(target), 0, "");
        sys.set_output(&ssh_query(target, setup::NAME_PROBE), 0, "Mac mini\n");
        let script = "scutil --set ComputerName Mini && scutil --set LocalHostName Mini && scutil --set HostName Mini";
        let rename = ssh_session(target, &format!("sudo sh -c {}", shell_quote(script)));
        sys.set_output(&rename, 0, "");
        sys.set_output(
            &ssh_query(target, &setup::there(&ctx, "Mini", "remote prepare")),
            0,
            prepared(true),
        );
        let args = AddArgs {
            machines: vec!["Mini".into()],
            ssh: Some(target.into()),
            ..Default::default()
        };
        let _ = setup::add(&ctx, args);
        assert_eq!(sys.called(&rename), renamed, "{:?}", sys.calls());
        assert!(
            sys.questions()[1].contains("has the name \"Mac mini\""),
            "{:?}",
            sys.questions()
        );
        let meet = "ssh -o ConnectTimeout=10 -o StrictHostKeyChecking=ask me@Mini.local -- true";
        assert_eq!(
            sys.called(meet),
            renamed,
            "the new address is met while a user can accept its host key: {:?}",
            sys.calls()
        );
        let kept = if renamed { "me@Mini.local" } else { target };
        assert!(
            text(&sys).contains(&format!("ssh = \"{kept}\"")),
            "{}",
            text(&sys)
        );
    }
}

#[test]
fn a_mac_set_up_from_another_takes_the_answer_given_there_for_this_key_and_mode() {
    let agreed = setup::agreement(Mode::Settings, &[FLEET_KEY.to_string()]);
    for (driven, digest, asked) in [
        (true, agreed.clone(), false),
        (
            true,
            setup::agreement(Mode::Manage, &[FLEET_KEY.to_string()]),
            true,
        ),
        (
            true,
            setup::agreement(Mode::Settings, &[OTHER_KEY.to_string()]),
            true,
        ),
        (false, agreed.clone(), true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        let args = SetupArgs {
            driven,
            agreed: Some(digest),
            ..with_key("settings")
        };
        assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 0);
        let consent = sys
            .questions()
            .iter()
            .any(|q| q.contains("send requests in mode"));
        assert_eq!(consent, asked, "driven {driven}: {:?}", sys.questions());
        assert_eq!(grant_of(&sys).expect("a grant").mode, "settings");
    }
}

fn earlier_grant(sys: &FakeSystem, mode: &str, areas: &[&str], until: Option<u64>) {
    settings_grant(sys, mode, areas);
    let grant = Grant {
        keys: vec![OTHER_KEY.into()],
        until,
        poll: 0,
        ..grant_of(sys).unwrap()
    };
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec(&grant).unwrap(),
    );
}

fn agreed_elsewhere(mode: &str) -> SetupArgs {
    let parsed = Mode::parse(mode).unwrap();
    SetupArgs {
        driven: true,
        agreed: Some(setup::agreement(parsed, &[FLEET_KEY.to_string()])),
        ..with_key(mode)
    }
}

fn asks_for_both(sys: &FakeSystem, args: SetupArgs, name: &str) -> bool {
    sys.set_answers(&["n"]);
    let (ctx, _) = load(sys);
    let code = setup::setup(&ctx, args, "/bin/heimr").unwrap();
    let asked = sys.questions().iter().any(|q| q.contains("these 2 keys"));
    let keys = grant_of(sys).unwrap().keys.len();
    let wanted = if asked { (2, 1) } else { (0, 2) };
    assert_eq!((code, keys), wanted, "{name}: {:?}", sys.questions());
    asked
}

#[test]
fn an_answer_given_for_one_key_does_not_change_what_an_earlier_key_may_do() {
    let later = Some(agent::now() + 3600);
    let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let plain = || agreed_elsewhere("settings");
    let read = || agreed_elsewhere("read");
    let with_areas = |names: &[&str]| SetupArgs {
        areas: list(names),
        ..plain()
    };
    let for_long = || SetupArgs {
        until: Some("8h".into()),
        ..plain()
    };
    let domains = SetupArgs {
        domains: list(&["org.example.app"]),
        ..plain()
    };
    for (name, (mode, areas, until), args, asked) in [
        ("the same mode", ("settings", &[][..], None), plain(), false),
        ("a higher mode", ("manage", &[], None), plain(), true),
        ("the same limit", ("settings", &[], later), plain(), false),
        ("the same read", ("read", &[], None), read(), false),
        (
            "a limit where none was",
            ("settings", &[], None),
            for_long(),
            true,
        ),
        ("a lower mode", ("read", &[], None), plain(), true),
        (
            "the same areas",
            ("settings", &["dock"], None),
            plain(),
            false,
        ),
        (
            "no areas left",
            ("manage", &["packages"], None),
            plain(),
            true,
        ),
        (
            "areas and read",
            ("manage", &["packages"], None),
            read(),
            true,
        ),
        (
            "fewer areas",
            ("settings", &["dock", "apps"], None),
            with_areas(&["dock"]),
            true,
        ),
        (
            "more areas",
            ("settings", &["dock"], None),
            with_areas(&["dock", "apps"]),
            true,
        ),
        (
            "a limit in the past",
            ("settings", &[], Some(1)),
            plain(),
            true,
        ),
        ("more time", ("settings", &[], later), for_long(), true),
        ("more domains", ("settings", &[], None), domains, true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        earlier_grant(&sys, mode, areas, until);
        assert_eq!(asks_for_both(&sys, args, name), asked, "{name}");
    }
}

fn agreed_with_areas(mode: &str, areas: &[&str], answer: &str) -> (i32, bool, Grant) {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, "manage", areas);
    sys.set_answers(&[answer]);
    let (ctx, _) = load(&sys);
    let code = setup::setup(&ctx, agreed_elsewhere(mode), "/bin/heimr").unwrap();
    let asked = sys.questions().iter().any(|q| q.contains("this key"));
    (code, asked, grant_of(&sys).unwrap())
}

#[test]
fn an_answer_given_elsewhere_does_not_lift_a_limit_to_areas() {
    let (code, asked, grant) = agreed_with_areas("settings", &["files"], "n");
    assert!(asked);
    assert_eq!(code, 2);
    assert_eq!(
        (grant.mode.as_str(), grant.areas),
        ("manage", vec!["files".to_string()])
    );
    let (code, asked, grant) = agreed_with_areas("settings", &["files"], "y");
    assert!(asked);
    assert_eq!(code, 0);
    assert_eq!(
        (grant.mode.as_str(), grant.areas.len(), grant.keys.len()),
        ("settings", 0, 1)
    );
    for (mode, areas, left) in [
        ("settings", &["files", "dock"][..], &["dock"][..]),
        ("settings", &[], &[]),
        ("read", &["files"], &[]),
    ] {
        let (code, asked, grant) = agreed_with_areas(mode, areas, "n");
        assert_eq!((code, asked), (0, false), "{mode} {areas:?}");
        assert_eq!(grant.mode, mode);
        assert_eq!(grant.areas, left, "{mode} {areas:?}");
    }
}

fn setup_after_the_time_is_over(mode: &str, args: SetupArgs) -> (i32, bool, Grant) {
    let sys = at_mac("Mini");
    target_ready(&sys);
    settings_grant(&sys, mode, &[]);
    let over = Grant {
        until: Some(agent::now() - 1),
        ..grant_of(&sys).unwrap()
    };
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec(&over).unwrap(),
    );
    sys.set_answers(&["n"]);
    let (ctx, _) = load(&sys);
    let code = setup::setup(&ctx, args, "/bin/heimr").unwrap();
    let asked = sys.questions().iter().any(|q| q.contains("this key"));
    (code, asked, grant_of(&sys).unwrap())
}

#[test]
fn an_answer_given_elsewhere_does_not_lift_a_time_that_is_over() {
    for mode in ["settings", "read"] {
        let (code, asked, grant) = setup_after_the_time_is_over(mode, agreed_elsewhere(mode));
        assert_eq!((code, asked), (2, true), "{mode}");
        assert!(grant.until.is_some(), "{mode}");
    }
    let limited = SetupArgs {
        until: Some("2h".into()),
        ..agreed_elsewhere("settings")
    };
    let (code, asked, grant) = setup_after_the_time_is_over("settings", limited);
    assert_eq!((code, asked), (0, false));
    assert!(grant.until.unwrap() > agent::now());
}

#[test]
fn time_over_scenario() {
    if child() {
        setup_after_the_time_is_over("settings", agreed_elsewhere("settings"));
    }
}

#[test]
fn a_no_after_the_time_is_over_names_the_option_that_sets_one() {
    let out = printed!("time_over_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains("without --for the grant has no end"), "{out}");
    assert!(out.contains("--mode settings --for <duration>"), "{out}");
}

#[test]
fn limited_to_read_scenario() {
    if child() {
        agreed_with_areas("read", &["files", "dock"], "");
    }
}

#[test]
fn going_down_to_read_names_the_areas_it_forgets() {
    let out = printed!("limited_to_read_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains("this Mac allowed only files, dock so far, and mode read keeps no list"),
        "{out}"
    );
}

#[test]
fn lifted_limit_scenario() {
    if child() {
        agreed_with_areas("settings", &["files"], "n");
    }
}

#[test]
fn a_no_to_a_grant_without_its_limit_names_the_option_that_keeps_one() {
    let out = printed!("lifted_limit_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains("this Mac allowed only files so far, and mode settings does not apply it"),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "heimr remote setup --key '{FLEET_KEY}' --mode settings --areas <areas>"
        )),
        "{out}"
    );
    assert!(!out.contains("no longer names"), "{out}");
}

#[test]
fn earlier_limits_scenario() {
    if !child() {
        return;
    }
    let past = agent::now() - 1;
    for (name, until) in [("over", past), ("running", past + 7200)] {
        println!("== {name}");
        let sys = at_mac("Mini");
        target_ready(&sys);
        earlier_grant(&sys, "manage", &[], Some(until));
        assert!(asks_for_both(&sys, agreed_elsewhere("settings"), name));
    }
}

#[test]
fn a_key_whose_time_is_over_is_not_said_to_lose_rights() {
    let out = printed!("earlier_limits_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (over, running) = out.split_once("== running").unwrap();
    assert!(over.contains("would receive more rights here too"), "{out}");
    assert!(!over.contains("would lose rights here"), "{out}");
    assert!(running.contains("would lose rights here"), "{out}");
}

#[test]
fn an_answer_given_for_one_key_does_not_let_an_earlier_key_sign_commits() {
    let named = Some("/allowed-signers");
    for (name, mode, policy, listed, asked) in [
        ("listed", "manage", named, Some(OTHER_KEY), false),
        (
            "taken off, mode settings",
            "settings",
            named,
            Some(FILE_KEY),
            true,
        ),
        ("taken off", "manage", named, Some(FILE_KEY), false),
        ("without the file", "manage", named, None, true),
        ("without a policy", "manage", None, Some(OTHER_KEY), true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
        sys.set_output(&commit_check("/tmp/heimr-allowed-signers", "HEAD"), 0, "");
        earlier_grant(&sys, "manage", &[], None);
        if let Some(key) = listed {
            let line = format!("heimr namespaces=\"git\" {key}\n");
            sys.add_file(Path::new("/allowed-signers"), line.as_bytes());
        }
        let (ctx, _) = load(&sys);
        let policy = agent::Policy {
            signers: policy.map(String::from),
            require_signed: policy.is_some(),
            ..Default::default()
        };
        agent::save_policy(&ctx, &policy).unwrap();
        assert_eq!(
            asks_for_both(&sys, agreed_elsewhere(mode), name),
            asked,
            "{name}"
        );
    }
}

#[test]
fn a_key_taken_off_the_signers_stays_off_when_another_key_is_set_up() {
    let blob = |line: &str| remote::parse_key(line).unwrap().blob;
    for (mode, signers, back) in [
        ("manage", Some(FILE_KEY), false),
        ("manage", None, true),
        ("settings", Some(FILE_KEY), true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
        sys.set_output(&commit_check("/tmp/heimr-allowed-signers", "HEAD"), 0, "");
        settings_grant(&sys, mode, &[]);
        let mut grant = grant_of(&sys).unwrap();
        grant.keys = vec![OTHER_KEY.into()];
        sys.add_file(
            Path::new("/remote.json"),
            &serde_json::to_vec(&grant).unwrap(),
        );
        if let Some(line) = signers {
            let line = format!("heimr namespaces=\"git\" {line}\n");
            sys.add_file(Path::new("/allowed-signers"), line.as_bytes());
        }
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        let policy = agent::Policy {
            signers: Some("/allowed-signers".into()),
            require_signed: true,
            ..Default::default()
        };
        agent::save_policy(&ctx, &policy).unwrap();
        let code = setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
        assert_eq!(code, 0, "{mode} {signers:?}");
        let text = sys.file_text(Path::new("/allowed-signers")).unwrap();
        assert!(text.contains(&blob(FLEET_KEY)), "{mode}: {text}");
        assert_eq!(text.contains(&blob(OTHER_KEY)), back, "{mode}: {text}");
        assert_eq!(grant_of(&sys).unwrap().keys.len(), 2);
        sys.set_output(&commit_check("/allowed-signers", "HEAD"), 0, "");
        let written = sys.calls().len();
        sys.set_answers(&["unused"]);
        let code = setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
        assert_eq!((code, sys.questions().len()), (0, 1), "{mode} {signers:?}");
        let again = &sys.calls()[written..];
        let starts = |c: &String| c.starts_with("launchctl boot") || c.starts_with("write ");
        assert!(!again.iter().any(starts), "{again:?}");
    }
}

#[test]
fn several_macs_over_ssh_take_one_answer_at_the_driving_mac() {
    let config =
        "[machine.Pro]\n\n[machine.Mini]\nssh = \"me@mini\"\n\n[machine.Air]\nssh = \"me@air\"\n";
    for (answer, agreed) in [("y", true), ("n", false), ("", false)] {
        let sys = setup_as("Pro", config);
        on_repo(&sys);
        store_signer(&sys, chosen_key());
        sys.set_answers(&["settings", answer]);
        let (ctx, _) = load(&sys);
        let digest = setup::agreement(Mode::Settings, &[FLEET_KEY.to_string()]);
        let mut sessions = Vec::new();
        for (m, t) in [("Mini", "me@mini"), ("Air", "me@air")] {
            sys.set_output(&ssh_open(t), 0, "");
            sys.set_output(
                &ssh_query(t, &setup::there(&ctx, m, "remote prepare")),
                0,
                prepared(true),
            );
            let mut args = format!(
                "remote setup --key {} --mode settings --driven",
                shell_quote(FLEET_KEY)
            );
            if agreed {
                args.push_str(&format!(" --agreed {digest}"));
            }
            let session = ssh_session(t, &setup::there(&ctx, m, &args));
            sys.set_output(&session, 0, "");
            sessions.push(session);
        }
        let args = AddArgs {
            machines: vec!["Mini".into(), "Air".into()],
            ..Default::default()
        };
        assert_eq!(setup::add(&ctx, args).unwrap(), 0, "{:?}", sys.calls());
        for s in &sessions {
            assert!(sys.called(s), "{s}\n{:?}", sys.calls());
        }
        assert!(
            sys.questions()[1].contains("on all 2 Macs"),
            "{:?}",
            sys.questions()
        );
    }
}

#[test]
fn fleet_add_passes_background_on_to_remote_setup() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    let session = ssh_session(
        TARGET,
        &setup::there(
            &ctx,
            "Mini",
            &format!(
                "remote setup --key {} --mode settings --driven --background",
                shell_quote(FLEET_KEY)
            ),
        ),
    );
    sys.set_output(&session, 0, "");
    let args = AddArgs {
        background: true,
        ..add_mini()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 0, "{:?}", sys.calls());
    assert!(sys.called(&session));

    let target = at_mac("Mini");
    target_ready(&target);
    target.set_output("id -un", 0, "test\n");
    target.set_answers(&["y"]);
    let (ctx, _) = load(&target);
    let args = SetupArgs {
        background: true,
        ..with_key("settings")
    };
    assert_eq!(setup::setup(&ctx, args, "/bin/heimr").unwrap(), 6);
    assert!(
        grant_of(&target).is_some(),
        "remote control is on before the background agent"
    );
}

fn by_hand_with_options(offered: bool) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    if offered {
        no_branch(&sys, "requests");
        offerable(&sys);
    }
    sys.set_answers(&["", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        web: Some("https://git.example.com".into()),
        mode: Some("read".into()),
        background: true,
        ..Default::default()
    };
    let code = setup::add(&ctx, args).unwrap();
    println!("add {code}");
}

#[test]
fn by_hand_with_an_offer_scenario() {
    if child() {
        by_hand_with_options(true);
    }
}

#[test]
fn by_hand_without_an_offer_scenario() {
    if child() {
        by_hand_with_options(false);
    }
}

#[test]
fn the_command_for_the_other_mac_carries_mode_and_background() {
    let out = printed!("by_hand_with_an_offer_scenario");
    assert!(
        out.contains("    heimr remote setup --mode read --background\n"),
        "{out}"
    );
    let out = printed!("by_hand_without_an_offer_scenario");
    assert!(
        out.contains(&format!(
            "    heimr remote setup --key {} --mode read --background --web https://git.example.com\n",
            shell_quote(FLEET_KEY)
        )),
        "{out}"
    );
}

#[test]
fn by_hand_with_a_guessed_address_scenario() {
    if !child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    let url = "git@git.example.com:me/cfg.git\n";
    follows(&sys, url);
    let shown = "hostname git.example.com\n";
    sys.set_output("ssh -G git@git.example.com", 0, shown);
    sys.set_answers(&["", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        mode: Some("read".into()),
        ..Default::default()
    };
    setup::add(&ctx, args).unwrap();
}

#[test]
fn the_command_for_the_other_mac_confirms_no_guessed_address() {
    let out = printed!("by_hand_with_a_guessed_address_scenario");
    let command = format!(
        "    heimr remote setup --key {} --mode read\n",
        shell_quote(FLEET_KEY)
    );
    assert!(out.contains(&command), "{out}");
}

#[test]
fn by_hand_with_direct_scenario() {
    if !child() {
        return;
    }
    heimr::ui::set_prefix("heimr --project office --machine Pro".into());
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    no_branch(&sys, "requests");
    offerable(&sys);
    direct_key(&sys);
    sys.set_answers(&["", "s"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["Air".into()],
        web: Some("https://git.example.com".into()),
        mode: Some("read".into()),
        direct: true,
        ..Default::default()
    };
    setup::add(&ctx, args).unwrap();
}

#[test]
fn the_direct_command_for_the_other_mac_names_nothing_of_this_one() {
    let out = printed!("by_hand_with_direct_scenario");
    let command = format!(
        "    heimr remote direct on --key {}\n",
        shell_quote(&carrier())
    );
    assert!(out.contains(&command), "{out}");
    assert!(
        out.contains("`heimr --project office --machine Pro fleet trust Air`"),
        "{out}"
    );
}

#[test]
fn a_probe_without_an_answer_stops_instead_of_guessing() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 127, "");
    sys.set_output_full(
        &ssh_query(TARGET, &setup::probe()),
        255,
        "",
        "Connection to mini closed by remote host.\n",
    );
    assert_eq!(
        setup::add(&ctx, add_mini()).unwrap(),
        1,
        "only this Mac fails, the run continues to the next one"
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("cargo install")),
        "{:?}",
        sys.calls()
    );

    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(&url_query, 0, for_clone(true, ""));
    sys.set_output_full(
        &ssh_query(TARGET, setup::TOOLS_PROBE),
        255,
        "",
        "Connection to mini closed by remote host.\n",
    );
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    assert!(!sys.called(&clone), "{:?}", sys.calls());
}

#[test]
fn half_rename_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    let target = "me@Mac-mini.local";
    sys.set_output(&ssh_open(target), 0, "");
    let name = ssh_query(target, setup::NAME_PROBE);
    sys.set_output(&name, 0, "Mac mini\n");
    let script = "scutil --set ComputerName Mini && scutil --set LocalHostName Mini && scutil --set HostName Mini";
    let rename = ssh_session(target, &format!("sudo sh -c {}", shell_quote(script)));
    sys.set_output(&rename, 1, "");
    sys.set_output_after(&rename, &name, 0, "Mini\n");
    sys.set_output(
        &ssh_query(target, &setup::there(&ctx, "Mini", "remote prepare")),
        0,
        prepared(true),
    );
    let args = AddArgs {
        machines: vec!["Mini".into()],
        ssh: Some(target.into()),
        ..Default::default()
    };
    let _ = setup::add(&ctx, args);
}

#[test]
fn a_rename_that_stops_halfway_names_what_the_mac_calls_itself_now() {
    let out = crate::support::printed!("half_rename_scenario");
    assert!(
        out.contains("the rename on Mini ended with exit 1; it has the name \"Mini\""),
        "{out}"
    );
}

#[test]
fn held_back_there_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), setup::HELD_BACK, "");
    let code = setup::add(&ctx, add_mini()).unwrap();
    println!("add {code}");
}

#[test]
fn a_mac_whose_agent_holds_back_is_not_called_ready() {
    let out = crate::support::printed!("held_back_there_scenario");
    assert!(
        out.contains("applies nothing until a signed commit it may take arrives"),
        "{out}"
    );
    assert!(!out.contains("takes requests from this Mac"), "{out}");
}

#[test]
fn the_tools_probe_answers_in_any_login_shell() {
    for shell in ["/bin/sh", "/bin/zsh", "/bin/tcsh"] {
        let out = std::process::Command::new(shell)
            .args(["-c", setup::TOOLS_PROBE])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(
            out.status.success() && (said == "tools" || said == "none"),
            "{shell}: {out:?}"
        );
    }
}

#[test]
fn no_session_there_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), setup::NO_SESSION, "");
    let code = setup::add(&ctx, add_mini()).unwrap();
    println!("add {code}");
}

#[test]
fn a_mac_with_nobody_at_the_screen_is_not_called_ready() {
    let out = crate::support::printed!("no_session_there_scenario");
    assert!(out.contains("heimr fleet add Mini --background"), "{out}");
    assert!(!out.contains("takes requests from this Mac"), "{out}");
}

#[test]
fn remote_setup_ends_with_5_while_nobody_is_logged_in_at_the_screen() {
    let run = |at_screen: &str, daemon: bool| {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_output("stat -f %Su /dev/console", 0, format!("{at_screen}\n"));
        sys.set_output("id -un", 0, "test\n");
        if daemon {
            sys.add_file(&heimr::background::plist_path(), b"x");
            sys.set_output("launchctl print system/dev.heimr.background", 0, "");
        }
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap()
    };
    assert_eq!(run("test", false), 0);
    assert_eq!(run("root", true), 0);
    assert_eq!(run("root", false), setup::NO_SESSION);
}

const OWN_URL: &str = "git@forge.test:me/config.git";

fn origin_there(sys: &FakeSystem, ctx: &Ctx, said: &str) {
    follows(sys, OWN_URL);
    sys.set_output(&git("rev-list --max-parents=0 HEAD"), 0, format!("{TIP}\n"));
    sys.set_output(&ssh_query(TARGET, &setup::origin_probe(ctx)), 0, said);
}

fn add_with_origin(said: &str) -> (i32, Vec<String>, String) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    origin_there(&sys, &ctx, said);
    if let Some(url) = said.lines().find_map(|l| l.strip_prefix("url ")) {
        let probe = ssh_query(TARGET, &setup::server_probe(&ctx, url));
        sys.set_output(&probe, 0, format!("pushes {url}\n"));
    }
    let code = setup::add(&ctx, add_mini()).unwrap();
    (code, sys.calls(), text(&sys))
}

#[test]
fn a_mac_that_follows_another_repository_is_left_alone() {
    for said in [
        format!("url https://me:secret@forge.test/owner/film.git\nroot {AT}\n"),
        "url git@forge.test:owner/film.git\n".to_string(),
        format!("url origin\nroot {AT}\n"),
    ] {
        let (code, calls, config) = add_with_origin(&said);
        assert_eq!(code, 1, "{said}");
        assert!(
            !calls
                .iter()
                .any(|c| c.contains("remote prepare") || c.contains("remote setup")),
            "{calls:?}"
        );
        assert!(!config.contains("ssh ="), "{config}");
    }
}

#[test]
fn the_same_repository_under_another_address_is_accepted() {
    for said in [
        format!("url https://forge.test/Me/Config\nroot {TIP}\n"),
        format!("url ssh://git@forge.test/me/config.git\nroot {AT}\n"),
        String::new(),
    ] {
        assert_eq!(add_with_origin(&said).0, 0, "{said}");
    }
}

#[test]
fn a_mac_with_another_name_for_the_server_is_accepted() {
    for (here, there, told) in [
        (
            OWN_URL,
            "forgejo:me/config.git",
            "hostname forge.test\nport 22\n",
        ),
        (
            "git@github.com:me/config",
            "ssh://git@ssh.github.com:443/me/config.git",
            "",
        ),
        (OWN_URL, "git@10.0.0.7:me/config.git", "hostname 10.0.0.7\n"),
    ] {
        let asks = there.contains("10.0.0.7");
        let (code, questions, _) = add_to_server(here, there, told, if asks { "y" } else { "" });
        assert_eq!(code, 0, "{there}");
        assert_eq!(
            questions.iter().any(|q| q.contains("same server")),
            asks,
            "{questions:?}"
        );
    }
}

#[test]
fn an_alias_there_for_the_old_server_is_noticed() {
    let alias = "forge:me/config.git";
    let (code, questions, _) = add_to_server(OWN_URL, alias, "hostname old.test\nport 22\n", "");
    assert_eq!(code, 1);
    let asked = questions.last().unwrap();
    assert!(
        asked.contains(&format!("{alias} on old.test")) && asked.contains(OWN_URL),
        "{asked}"
    );
}

#[test]
fn a_port_from_the_ssh_configuration_is_named_in_the_question() {
    let told = "hostname forge.test\nport 2222\n";
    let (code, questions, _) = add_to_server(OWN_URL, OWN_URL, told, "");
    assert_eq!(code, 1);
    let asked = questions.last().unwrap();
    assert!(
        asked.contains(&format!("{OWN_URL} on forge.test:2222")),
        "{asked}"
    );
}

const OLD_URL: &str = "ssh://git@old.example/me/config.git";

#[test]
fn a_mac_that_pushes_to_another_server_is_not_called_ready() {
    let told = |pushes: &str| format!("remote origin\n{pushes}hostname forge.test\n");
    let old = format!("pushes {OLD_URL}\n");
    let own = format!("pushes {OWN_URL}\n");
    let (code, questions, calls) = add_to_server(OWN_URL, OWN_URL, &told(&old), "n");
    assert_eq!(code, 1);
    let asked = questions.last().unwrap();
    assert!(
        asked.contains(&format!("Mini pushes to {OLD_URL}")) && asked.contains(OWN_URL),
        "{asked}"
    );
    assert!(!calls.iter().any(|c| c.contains("remote prepare")));
    for (pushes, answer, asks) in [
        (old.clone(), "y", true),
        (format!("{old}{own}"), "", false),
        (own, "", false),
    ] {
        let (code, questions, _) = add_to_server(OWN_URL, OWN_URL, &told(&pushes), answer);
        assert_eq!(code, 0, "{pushes}");
        let asked = questions.iter().any(|q| q.contains("same server"));
        assert_eq!(asked, asks, "{pushes}: {questions:?}");
    }
}

#[test]
fn a_control_mac_that_pushes_to_another_server_calls_no_mac_ready() {
    for (pushes, answer, asks, wanted) in [
        (format!("{OLD_URL}\n"), "n", true, 1),
        (format!("{OLD_URL}\n"), "y", true, 0),
        (format!("{OLD_URL}\n{OWN_URL}\n"), "", false, 0),
        (format!("{OWN_URL}\n"), "", false, 0),
    ] {
        let told = "remote origin\nhostname forge.test\n";
        let (code, questions) = add_pushing_to(&pushes, told, answer);
        assert_eq!(code, wanted, "{pushes}");
        let asked = questions
            .iter()
            .any(|q| q.contains(&format!("This Mac pushes to {OLD_URL}")));
        assert_eq!(asked, asks, "{pushes}: {questions:?}");
    }
}

fn add_pushing_to(pushes: &str, told: &str, answer: &str) -> (i32, Vec<String>) {
    let sys = at_mac("Pro");
    sys.set_output(&git("remote get-url --push --all origin"), 0, pushes);
    let (code, questions, _) = add_from(&sys, (OWN_URL, OWN_URL), told, answer);
    (code, questions)
}

#[test]
fn pushes_elsewhere_there_scenario() {
    if child() {
        let told =
            format!("remote origin\npushes {OLD_URL}\npushurl {OLD_URL}\nhostname forge.test\n");
        add_to_server(OWN_URL, OWN_URL, &told, "n");
    }
}

#[test]
fn pushes_elsewhere_here_scenario() {
    if child() {
        let told = "remote origin\nhostname forge.test\n";
        add_pushing_to(&format!("{OLD_URL}\n"), told, "n");
    }
}

#[test]
fn pushes_rewritten_there_scenario() {
    if child() {
        let told = format!(
            "remote origin\npushes {OLD_URL}\ninstead git@forge.test:\nhostname forge.test\n"
        );
        add_to_server(OWN_URL, OWN_URL, &told, "n");
    }
}

#[test]
fn pushes_rewritten_here_scenario() {
    if child() {
        let sys = at_mac("Pro");
        let rules = "config --get-regexp ^url[.].*[.]pushinsteadof";
        let rule = "url.ssh://git@old.example/.pushinsteadof git@forge.test:\n";
        sys.set_output(&git(rules), 0, rule);
        let asked = git("remote get-url --push --all origin");
        sys.set_output(&asked, 0, format!("{OLD_URL}\n"));
        add_from(&sys, (OWN_URL, OWN_URL), "hostname forge.test\n", "n");
    }
}

#[test]
fn a_rewritten_push_address_comes_with_a_command_that_sets_one() {
    let out = printed!("pushes_rewritten_there_scenario");
    let way = format!("git remote set-url origin {OWN_URL} && git config --replace-all remote.origin.pushurl {OWN_URL} && git fetch");
    assert!(out.contains(&way), "{out}");
    assert!(!out.contains("--unset-all"), "{out}");
    let out = printed!("pushes_rewritten_here_scenario");
    let way = "git -C /repo config --replace-all remote.origin.pushurl \"$(git -C /repo config --get remote.origin.url)\"";
    assert!(out.contains(way), "{out}");
    assert!(!out.contains("--unset-all"), "{out}");
}

fn add_without_an_answer(origin: i32, asked: (i32, &str), pushed: i32) -> (i32, Vec<String>) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", "y", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    origin_there(&sys, &ctx, "");
    let probe = ssh_query(TARGET, &setup::origin_probe(&ctx));
    sys.set_output(&probe, origin, format!("url {OWN_URL}\nroot {TIP}\n"));
    let probe = |url: &str| ssh_query(TARGET, &setup::server_probe(&ctx, url));
    sys.set_output(&probe(OWN_URL), asked.0, asked.1);
    sys.set_output(&probe(OLD_URL), pushed, "hostname old.example\n");
    (setup::add(&ctx, add_mini()).unwrap(), sys.calls())
}

#[test]
fn a_mac_that_does_not_say_where_it_pushes_is_not_called_ready() {
    let own = format!("pushes {OWN_URL}\nhostname forge.test\n");
    let old = format!("pushes {OLD_URL}\nhostname forge.test\n");
    for (origin, asked, pushed, wanted) in [
        (0, (0, own.as_str()), 0, 0),
        (0, (0, old.as_str()), 0, 0),
        (255, (0, own.as_str()), 0, 1),
        (0, (255, ""), 0, 1),
        (0, (255, own.as_str()), 0, 1),
        (0, (0, "sh: something odd\n"), 0, 1),
        (0, (0, old.as_str()), 255, 1),
    ] {
        let (code, calls) = add_without_an_answer(origin, asked, pushed);
        assert_eq!(code, wanted, "{origin} {asked:?} {pushed}");
        let went_on = calls.iter().any(|c| c.contains("remote prepare"));
        assert_eq!(went_on, wanted == 0, "{origin} {asked:?} {pushed}");
    }
}

#[test]
fn no_answer_about_pushes_scenario() {
    if child() {
        add_without_an_answer(0, (255, ""), 0);
    }
}

#[test]
fn a_mac_that_does_not_say_where_it_pushes_is_named() {
    let out = printed!("no_answer_about_pushes_scenario");
    assert!(out.contains("Mini did not report which server"), "{out}");
    assert!(
        out.contains("`heimr fleet add Mini` asks it again"),
        "{out}"
    );
    assert!(!out.contains("Mini takes requests"), "{out}");
}

#[test]
fn a_push_address_of_another_server_comes_with_the_command_that_removes_it() {
    let out = printed!("pushes_elsewhere_there_scenario");
    assert!(
        out.contains("git config --unset-all remote.origin.pushurl"),
        "{out}"
    );
    assert!(out.contains("Run it there"), "{out}");
    assert!(out.contains("Mini not set up"), "{out}");
    let out = printed!("pushes_elsewhere_here_scenario");
    assert!(
        out.contains("git -C /repo config --unset-all remote.origin.pushurl"),
        "{out}"
    );
    assert!(!out.contains("Run it there"), "{out}");
}

#[test]
fn another_server_scenario() {
    if !child() {
        return;
    }
    let told = "folder /Users/me/own config\nremote forge\npushes git@old.test:me/config.git\npushurl git@old.test:me/config.git\nhostname old.test\n";
    add_to_server(
        OWN_URL,
        "https://me:secret@old.test/me/config.git",
        told,
        "n",
    );
}

#[test]
fn a_mac_that_stays_with_the_old_server_gets_the_command_that_moves_it() {
    let out = printed!("another_server_scenario");
    let way = format!(
        "cd '/Users/me/own config' && git remote set-url forge {OWN_URL} && git config --unset-all remote.forge.pushurl && git fetch"
    );
    assert!(out.contains(&way), "{out}");
    assert!(out.contains("Mini not set up"), "{out}");
    assert!(!out.contains("secret"), "{out}");
}

fn add_to_server(
    here: &str,
    there: &str,
    told: &str,
    answer: &str,
) -> (i32, Vec<String>, Vec<String>) {
    add_from(&at_mac("Pro"), (here, there), told, answer)
}

fn add_from(
    sys: &FakeSystem,
    (here, there): (&str, &str),
    told: &str,
    answer: &str,
) -> (i32, Vec<String>, Vec<String>) {
    store_signer(sys, chosen_key());
    sys.set_answers(&["settings", answer, ""]);
    let (ctx, _) = load(sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    origin_there(sys, &ctx, &format!("url {there}\nroot {TIP}\n"));
    follows(sys, here);
    let pushes = match told.contains("pushes ") {
        true => String::new(),
        false => format!("pushes {there}\n"),
    };
    sys.set_output(
        &ssh_query(TARGET, &setup::server_probe(&ctx, there)),
        0,
        format!("{pushes}{told}"),
    );
    let old = ssh_query(TARGET, &setup::server_probe(&ctx, OLD_URL));
    sys.set_output(&old, 0, "hostname old.example\n");
    let code = setup::add(&ctx, add_mini()).unwrap();
    (code, sys.questions(), sys.calls())
}

#[test]
fn a_mac_that_follows_another_server_is_not_called_ready() {
    for url in [
        "git@old.test:me/config.git",
        "https://old.test/me/config",
        "ssh://git@forge.test:2222/me/config.git",
        "git@forge.test:me/fork.git",
    ] {
        let (code, calls, config) = add_with_origin(&format!("url {url}\nroot {TIP}\n"));
        assert_eq!(code, 1, "{url}");
        let went_on = |c: &String| c.contains("remote prepare") || c.contains("remote setup");
        assert!(!calls.iter().any(went_on), "{url}: {calls:?}");
        assert!(!config.contains("ssh ="), "{config}");
    }
}

#[test]
fn another_repository_scenario() {
    if !child() {
        return;
    }
    add_with_origin(&format!(
        "url https://me:secret@forge.test/owner/film.git\nroot {AT}\n"
    ));
}

#[test]
fn the_other_repository_is_named_without_its_login() {
    let out = printed!("another_repository_scenario");
    assert!(out.contains("follows another repository"), "{out}");
    assert!(out.contains("forge.test/owner/film.git"), "{out}");
    assert!(!out.contains("secret"), "{out}");
}

#[test]
fn a_clone_without_the_new_section_is_pulled_once() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", "", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output_full(
        &prepare_query(&ctx),
        1,
        "",
        "× no [machine.Mini] section in heimr.toml (known: Air, Pro); check --machine or HEIMR_MACHINE, or add the section first\n",
    );
    let pull = ssh_session(TARGET, &setup::pull_there(&ctx, ""));
    sys.set_output(&pull, 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 1);
    let pulls = sys.calls().iter().filter(|c| **c == pull).count();
    assert_eq!(pulls, 1, "{:?}", sys.calls());
    sys.set_output_after(&pull, &prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    sys.set_answers(&["settings", "", ""]);
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
}

#[test]
fn a_bad_address_does_not_stop_the_other_macs() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Pro]\n\n[machine.Air]\nssh = \"me@air now\"\n\n[machine.Mini]\nssh = \"me@mini\"\n",
    );
    let (ctx, _) = load(&sys);
    sys.set_answers(&["settings", "n", "", ""]);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    let args = AddArgs {
        machines: vec!["Air".into(), "Mini".into()],
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, args).unwrap(), 1);
    assert!(fleet_of(&ctx).trusted.contains_key("Mini"));
}

#[test]
fn going_through_setup_again_repairs_an_agent_that_cannot_run() {
    type Damage = fn(&FakeSystem);
    let damages: [Damage; 2] = [
        |sys| {
            sys.remove(Path::new("/bin/heimr")).unwrap();
        },
        |sys| sys.set_output("launchctl print gui/501/dev.heimr.agent", 113, ""),
    ];
    for damage in damages {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.add_file(Path::new("/new/heimr"), b"heimr");
        sys.set_answers(&["y"]);
        let (ctx, _) = load(&sys);
        let run = |binary: &str| setup::setup(&ctx, with_key("settings"), binary).unwrap();
        assert_eq!(run("/bin/heimr"), 0);
        damage(&sys);
        sys.set_answers(&["y"]);
        assert_eq!(run("/new/heimr"), 0);
        let plist = sys.file_text(&agent::plist_path(&ctx)).unwrap();
        assert!(plist.contains("<string>/new/heimr</string>"), "{plist}");
    }
}

#[test]
fn remote_setup_on_a_mac_that_is_already_on_tries_the_repository() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let refused = "git@forge.test: Permission denied (publickey).\n";
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", refused);
    sys.set_answers(&["s"]);
    assert_eq!(run(), 1);
}

fn first_setup_with_a_key_that_may_only_read(driven: bool) {
    let sys = at_mac("Mini");
    target_ready(&sys);
    let push = "push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe";
    sys.set_output_full(&git(push), 128, "", "remote: this key may only read\n");
    let answers: &[&str] = if driven { &["y"] } else { &["s", "y"] };
    sys.set_answers(answers);
    let (ctx, _) = load(&sys);
    let args = SetupArgs {
        driven,
        ..with_key("settings")
    };
    println!("exit {}", setup::setup(&ctx, args, "/bin/heimr").unwrap());
}

#[test]
fn first_setup_with_a_key_that_may_only_read_scenario() {
    if crate::support::child() {
        first_setup_with_a_key_that_may_only_read(false);
    }
}

#[test]
fn driven_setup_with_a_key_that_may_only_read_scenario() {
    if crate::support::child() {
        first_setup_with_a_key_that_may_only_read(true);
    }
}

#[test]
fn a_first_setup_with_a_key_that_may_only_read_does_not_say_that_requests_wait() {
    for out in [
        crate::support::printed!("first_setup_with_a_key_that_may_only_read_scenario"),
        crate::support::printed!("driven_setup_with_a_key_that_may_only_read_scenario"),
    ] {
        let joined = out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            joined.contains("(remote: this key may only read), so it sees requests, but none of its answers arrive; heimr doctor --remote shows the state"),
            "{out}"
        );
        assert!(!joined.contains("requests wait until"), "{out}");
        assert!(out.contains("exit 0"), "{out}");
    }
}

#[test]
fn already_on_with_a_key_that_may_only_read_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let push = "push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe";
    sys.set_output_full(&git(push), 128, "", "remote: this key may only read\n");
    sys.set_answers(&["s"]);
    println!("exit {}", run());
}

#[test]
fn a_mac_that_is_already_on_with_a_key_that_may_only_read_still_sees_requests() {
    let out = crate::support::printed!("already_on_with_a_key_that_may_only_read_scenario");
    assert!(
        out.contains("(remote: this key may only read), so it sees requests, but none of its answers arrive."),
        "{out}"
    );
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn remote_setup_on_a_mac_that_is_already_on_asks_for_no_key_while_the_git_host_is_away() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let away = "ssh: Could not resolve hostname forge.test: nodename nor servname provided\n";
    sys.set_output_full(&git("ls-remote --heads origin"), 128, "", away);
    sys.set_answers(&["s"]);
    let asked = sys.questions();
    assert_eq!(run(), 1);
    assert_eq!(sys.questions(), asked);
}

fn problems(ctx: &Ctx) -> String {
    heimr::doctor::remote_problems(ctx).join("\n")
}

fn agent_in_place(sys: &FakeSystem) -> Ctx<'_> {
    target_ready(sys);
    let (ctx, _) = load(sys);
    agent::install(&ctx, None, "/bin/heimr", agent::Policy::default()).unwrap();
    ctx
}

#[test]
fn doctor_remote_names_a_program_that_is_gone() {
    let sys = at_mac("Mini");
    let ctx = agent_in_place(&sys);
    assert!(!problems(&ctx).contains("/bin/heimr"), "{}", problems(&ctx));
    sys.remove(Path::new("/bin/heimr")).unwrap();
    assert!(
        problems(&ctx).contains("/bin/heimr, and there is no such file"),
        "{}",
        problems(&ctx)
    );
}

#[test]
fn doctor_remote_names_a_policy_the_agent_cannot_read() {
    let sys = at_mac("Mini");
    let ctx = agent_in_place(&sys);
    sys.add_file(&agent::policy_path(&ctx), b"{\"allow\": [\"gone\"]}");
    assert!(
        problems(&ctx).contains("unknown area \"gone\""),
        "{}",
        problems(&ctx)
    );
    sys.add_file(&agent::policy_path(&ctx), b"{broken");
    assert!(
        problems(&ctx).contains("is unreadable"),
        "{}",
        problems(&ctx)
    );
}

#[test]
fn doctor_remote_names_an_agent_without_a_section() {
    let sys = at_mac("Mini");
    let ctx = agent_in_place(&sys);
    assert!(!problems(&ctx).contains("every run stops"));
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Pro]\n\n[machine.Air]\n",
    );
    let ctx = Ctx::load(
        &sys,
        Some("/repo".into()),
        Some("Air".into()),
        Some("/state.json".into()),
    )
    .unwrap();
    assert!(
        problems(&ctx).contains("The agent runs as Mini"),
        "{}",
        problems(&ctx)
    );
}

#[test]
fn doctor_remote_names_a_background_agent_with_other_settings() {
    let sys = at_mac("Mini");
    let ctx = agent_in_place(&sys);
    let daemon = |binary: &str| {
        let plist = heimr::background::daemon_plist(&ctx, binary, "test").unwrap();
        sys.add_file(&heimr::background::plist_path(), plist.as_bytes());
    };
    daemon("/bin/heimr");
    assert!(!heimr::background::outdated(&ctx));
    assert!(!problems(&ctx).contains(heimr::background::OUTDATED));
    daemon("/old/heimr");
    assert!(problems(&ctx).contains(heimr::background::OUTDATED));
}

#[test]
fn a_background_agent_that_still_names_this_mac_is_outdated() {
    let sys = at_mac("Mini");
    let _ = agent_in_place(&sys);
    let load_as = |name: Option<&str>| {
        Ctx::load(
            &sys,
            Some("/repo".into()),
            name.map(String::from),
            Some("/state.json".into()),
        )
        .unwrap()
    };
    let plain = load_as(None);
    agent::install(&plain, None, "/bin/heimr", agent::Policy::default()).unwrap();
    let text = sys.file_text(&agent::plist_path(&plain)).unwrap();
    assert!(!text.contains("--machine"), "{text}");
    let put = |text: &str| sys.add_file(&heimr::background::plist_path(), text.as_bytes());
    let written = |name: &str| {
        let named = load_as(Some(name));
        heimr::background::daemon_plist(&named, "/bin/heimr", "test").unwrap()
    };
    let current = written("Mini");
    assert!(!current.contains("--machine"), "{current}");
    put(&current);
    assert!(!heimr::background::outdated(&plain));
    let state = "<string>--state</string>";
    let older = format!("<string>--machine</string><string>Mini</string>{state}");
    put(&current.replace(state, &older));
    assert!(heimr::background::outdated(&plain));
    put(&written("Air"));
    assert!(heimr::background::outdated(&plain));
}

#[test]
fn a_background_agent_without_a_name_is_outdated_only_when_it_goes_by_another() {
    for (name, owner, outdated) in [
        ("Mini", "Mini", false),
        ("Air", "Mini", true),
        ("Air", "Air", false),
    ] {
        let sys = at_mac("Mini");
        let ctx = agent_in_place(&sys);
        let state = "<string>--state</string>";
        let named = format!("<string>--machine</string><string>{name}</string>{state}");
        let plist = agent::plist_path(&ctx);
        let text = sys.file_text(&plist).unwrap();
        assert!(!text.contains("--machine"), "{text}");
        sys.add_file(&plist, text.replace(state, &named).as_bytes());
        let daemon = heimr::background::daemon_plist(&ctx, "/bin/heimr", "test").unwrap();
        assert!(!daemon.contains("--machine"), "{daemon}");
        sys.add_file(&heimr::background::plist_path(), daemon.as_bytes());
        let state = format!("{{\"machine\":\"{owner}\"}}");
        sys.add_file(Path::new("/state.json"), state.as_bytes());
        let found = heimr::background::outdated(&ctx);
        assert_eq!(found, outdated, "{name} {owner}");
        assert_eq!(
            problems(&ctx).contains(heimr::background::OUTDATED),
            outdated
        );
    }
}

#[test]
fn setup_with_background_tries_again_until_launchd_has_the_job() {
    let plist = "/Library/LaunchDaemons/dev.heimr.background.plist";
    let bootstrap = format!("/usr/bin/sudo -n /bin/launchctl bootstrap system {plist}");
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output("stat -f %Su /dev/console", 0, "root\n");
    sys.set_output("id -un", 0, "test\n");
    for step in [
        "true".to_string(),
        format!("/usr/bin/tee {plist}"),
        format!("/usr/sbin/chown root:wheel {plist}"),
        format!("/bin/chmod 644 {plist}"),
    ] {
        sys.set_output(&format!("/usr/bin/sudo -n {step}"), 0, "");
    }
    sys.set_output(&bootstrap, 5, "");
    sys.set_output("launchctl print system/dev.heimr.background", 113, "");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let run = |background: bool| {
        sys.set_answers(&["y"]);
        let args = SetupArgs {
            background,
            ..with_key("settings")
        };
        setup::setup(&ctx, args, "/bin/heimr").unwrap()
    };
    let tries = || sys.calls().iter().filter(|c| **c == bootstrap).count();
    assert_eq!(run(true), 6);
    let written = heimr::background::daemon_plist(&ctx, "/bin/heimr", "test").unwrap();
    sys.add_file(Path::new(plist), written.as_bytes());
    assert_eq!(tries(), 1);
    assert_eq!(run(true), 6);
    assert_eq!(tries(), 2);
    assert_eq!(run(false), setup::NO_SESSION);
    assert!(
        problems(&ctx).contains("The background agent is installed, but launchd has not loaded it"),
        "{}",
        problems(&ctx)
    );
    sys.set_output(&bootstrap, 0, "");
    sys.set_output("launchctl print system/dev.heimr.background", 0, "");
    assert_eq!(run(true), 0);
    assert!(!problems(&ctx).contains("background agent"));
}

#[test]
fn outdated_background_scenario() {
    if !child() {
        return;
    }
    let sys = at_mac("Mini");
    target_ready(&sys);
    let (ctx, _) = load(&sys);
    let plist = heimr::background::daemon_plist(&ctx, "/old/heimr", "test").unwrap();
    sys.add_file(&heimr::background::plist_path(), plist.as_bytes());
    for round in ["first", "second"] {
        sys.set_answers(&["y"]);
        setup::setup(&ctx, with_key("settings"), "/bin/heimr").unwrap();
        eprintln!("end of the {round} round");
    }
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
}

#[test]
fn remote_setup_says_when_the_background_agent_has_other_settings() {
    let out = printed!("outdated_background_scenario");
    let told = out.matches(heimr::background::OUTDATED).count();
    assert_eq!(told, 2, "{out}");
    assert!(out.contains("heimr agent install --background"), "{out}");
    assert!(out.contains("end of the second round"), "{out}");
}

fn add_node(config: &str) -> (FakeSystem, String) {
    let sys = setup_as("Pro", config);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let pushed = "show @{u}:./heimr.toml";
    sys.set_output(&git(pushed), 0, "[machine.Mini]\n");
    let state = Some("/state.json".into());
    let ctx = heimr::ctx::Ctx::load_with(&sys, Some("/repo".into()), None, state, true).unwrap();
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        ..Default::default()
    };
    let mut ctx = ctx;
    ctx.interactive = true;
    ctx.terminal = true;
    let said = match setup::add(&ctx, args) {
        Ok(code) => format!("exit {code}"),
        Err(e) => format!("{e:#}"),
    };
    (sys, said)
}

#[test]
fn a_mac_without_a_section_of_its_own_can_add_another() {
    let (sys, said) = add_node("[machine.Mini]\n");
    assert!(text(&sys).contains("[machine.node-03]"), "{said}");
    assert!(!said.contains("no [machine.Pro]"), "{said}");
    assert!(
        sys.called("git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store"),
        "{said}"
    );
}

#[test]
fn a_section_that_was_never_pushed_is_offered_again() {
    let (sys, said) = add_node("[machine.Pro]\n\n[machine.Mini]\n\n[machine.node-03]\n");
    let asked = sys.questions().join("\n");
    assert!(
        asked.contains("not in the pushed repository"),
        "{asked} {said}"
    );
    assert!(
        sys.called("git -C /repo add -- heimr.toml :(exclude,glob)**/.DS_Store"),
        "{said}"
    );
}

#[test]
fn ssh_over_the_https_port_leads_to_the_page_of_the_git_host() {
    for (url, kind, page) in [
        (
            "ssh://git@ssh.github.com:443/me/cfg.git",
            setup::ForgeKind::GitHub,
            "https://github.com/me/cfg/settings/keys/new",
        ),
        (
            "ssh://git@altssh.gitlab.com:443/me/cfg.git",
            setup::ForgeKind::GitLab,
            "https://gitlab.com/me/cfg/-/settings/repository#js-deploy-keys-settings",
        ),
    ] {
        let forge = setup::parse_remote(url).unwrap();
        assert_eq!(forge.kind(), kind, "{url}");
        assert_eq!(forge.keys_page(&format!("https://{}", forge.host)), page);
    }
}

#[test]
fn a_name_that_differs_only_in_capital_letters_is_not_a_new_mac() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    let before = text(&sys);
    let args = AddArgs {
        machines: vec!["mini".into()],
        ssh: Some(TARGET.into()),
        ..Default::default()
    };
    let said = format!("{:#}", setup::add(&ctx, args).unwrap_err());
    assert!(said.contains("already has [machine.Mini]"), "{said}");
    assert!(said.contains("heimr fleet add Mini"), "{said}");
    assert_eq!(text(&sys), before);
}

#[test]
fn this_mac_and_control_macs_are_known_in_any_spelling() {
    let toml = "[machine.Pro]\n\n[machine.Ctl]\ncontrol = true\n\n[machine.Mini]\n";
    for (name, why) in [
        ("pro", "Pro is this Mac"),
        ("CTL", "Ctl has control = true"),
    ] {
        let sys = setup_as("Pro", toml);
        on_repo(&sys);
        sys.set_answers(&["settings"]);
        let (ctx, _) = load(&sys);
        let args = AddArgs {
            machines: vec![name.into()],
            ..Default::default()
        };
        let said = format!("{:#}", setup::add(&ctx, args).unwrap_err());
        assert!(said.contains(why), "{name}: {said}");
        assert!(!said.contains("run `heimr"), "{name}: {said}");
    }
}

#[test]
fn profiles_for_a_mac_that_has_its_section_are_refused() {
    let toml = "[profile.build]\n\n[machine.Pro]\n\n[machine.Mini]\n";
    let sys = setup_as("Pro", toml);
    on_repo(&sys);
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        profiles: vec!["build".into()],
        ..add_mini()
    };
    let said = format!("{:#}", setup::add(&ctx, args).unwrap_err());
    assert!(said.contains("with no profiles"), "{said}");
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("ssh ")),
        "{:?}",
        sys.calls()
    );
    assert_eq!(text(&sys), toml);
}

#[test]
fn the_pull_there_uses_the_key_that_reaches_the_repository() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_answers(&["settings", "", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (prepare, url_query, _) = clone_scene(&sys, &ctx);
    sys.set_output_full(
        &prepare,
        1,
        "",
        "x no [machine.Mini] section in heimr.toml (known: Air, Pro)\n",
    );
    sys.set_output(&url_query, 0, for_clone(true, ""));
    let key = AGENT_SSH.replace(" -o BatchMode=yes", "");
    let pull = ssh_session(TARGET, &setup::pull_there(&ctx, &key));
    assert!(pull.contains("GIT_SSH_COMMAND="), "{pull}");
    sys.set_output(&pull, 0, "");
    let _ = setup::add(&ctx, add_mini());
    assert!(sys.called(&pull), "{:?}", sys.calls());
}

#[test]
fn the_pull_there_tests_the_address_the_copy_there_follows() {
    for (followed, reaches, with_key) in [
        (SSH_URL, false, false),
        (SSH_URL, true, true),
        ("https://git.example.com/me/cfg.git", true, false),
    ] {
        let sys = at_mac("Pro");
        store_signer(&sys, chosen_key());
        sys.set_answers(&["settings", "", ""]);
        let (ctx, _) = load(&sys);
        sys.set_output(&ssh_open(TARGET), 0, "");
        let (prepare, url_query, _) = clone_scene(&sys, &ctx);
        origin_there(&sys, &ctx, &format!("url {followed}\nroot {TIP}\n"));
        let own = "https://git.example.com/me/cfg.git";
        follows(&sys, own);
        let probe = ssh_query(TARGET, &setup::server_probe(&ctx, followed));
        sys.set_output(&probe, 0, format!("pushes {followed}\n"));
        let own_query = url_query.replace(SSH_URL, own);
        sys.set_output(&own_query, 0, for_clone(true, ""));
        sys.set_output_full(
            &prepare,
            1,
            "",
            "x no [machine.Mini] section in heimr.toml (known: Air, Pro)\n",
        );
        sys.set_output(&url_query, 0, for_clone(reaches, ""));
        let key = AGENT_SSH.replace(" -o BatchMode=yes", "");
        let expected = if with_key { key.as_str() } else { "" };
        let pull = ssh_session(TARGET, &setup::pull_there(&ctx, expected));
        let _ = setup::add(&ctx, add_mini());
        assert!(sys.called(&pull), "{followed} {reaches}: {:?}", sys.calls());
    }
}

fn failed_clone(reaches: bool) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, SSH_URL);
    sys.set_answers(&["settings", "s", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    sys.set_output(&url_query, 0, for_clone(reaches, "Permission denied"));
    sys.set_output(&clone, 1, "");
    let _ = setup::add(&ctx, add_mini());
}

#[test]
fn failed_clone_with_access_scenario() {
    if child() {
        failed_clone(true);
    }
}

#[test]
fn failed_clone_without_access_scenario() {
    if child() {
        failed_clone(false);
    }
}

#[test]
fn a_failed_clone_blames_the_key_only_when_the_git_host_refused_it() {
    let out = printed!("failed_clone_with_access_scenario");
    assert!(out.contains("lets Mini read the repository"), "{out}");
    assert!(!out.contains("the clone needs a key on Mini"), "{out}");
    let out = printed!("failed_clone_without_access_scenario");
    assert!(out.contains("the clone needs a key on Mini"), "{out}");
}

#[test]
fn an_alias_that_both_macs_use_is_the_same_repository() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", ""]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    let alias = "ssh://git.home/me/config.git";
    origin_there(&sys, &ctx, &format!("url {alias}\n"));
    follows(&sys, alias);
    sys.set_output(
        "ssh -G git.home",
        0,
        "user git\nhostname 10.0.0.7\nport 22\n",
    );
    let probe = ssh_query(TARGET, &setup::server_probe(&ctx, alias));
    let told = format!("pushes {alias}\nhostname 10.0.0.7\nport 22\n");
    sys.set_output(&probe, 0, told);
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
}

#[test]
fn a_background_agent_that_is_missing_leaves_the_report_key_trusted() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 6, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert!(fleet_of(&ctx).trusted.contains_key("Mini"));
}

fn ssh_open_with_the_password(target: &str) -> String {
    ssh_open(target).replace(
        "ForwardAgent=no ",
        "ForwardAgent=no -o PubkeyAuthentication=no -o PreferredAuthentications=keyboard-interactive,password ",
    )
}

fn ssh_probe(target: &str) -> String {
    format!("ssh -o BatchMode=yes -o ConnectTimeout=10 {target} -- true")
}

#[test]
fn too_many_keys_in_the_agent_leave_the_password() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 255, "");
    sys.set_output_full(
        &ssh_probe(TARGET),
        255,
        "",
        "Received disconnect from 10.0.0.2 port 22:2: Too many authentication failures\n",
    );
    sys.set_output(&ssh_open_with_the_password(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
    assert_eq!(fleet_of(&ctx).trusted["Mini"], print(REPORT_KEY));
}

#[test]
fn a_refused_login_is_not_tried_again_without_keys() {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&["settings", "s"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 255, "");
    sys.set_output_full(
        &ssh_probe(TARGET),
        255,
        "",
        "me@mini: Permission denied (publickey,password).\n",
    );
    setup::add(&ctx, add_mini()).unwrap();
    assert!(sys.called(&ssh_probe(TARGET)), "{:?}", sys.calls());
    assert!(!sys.called(&ssh_open_with_the_password(TARGET)));
}

fn add_mini_in(mode: &str) {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_answers(&[mode]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, mode), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
}

#[test]
fn add_in_read_scenario() {
    if crate::support::child() {
        add_mini_in("read");
    }
}

#[test]
fn add_in_settings_scenario() {
    if crate::support::child() {
        add_mini_in("settings");
    }
}

#[test]
fn next_steps_name_apply_only_for_a_mode_that_allows_it() {
    let read = crate::support::printed!("add_in_read_scenario");
    assert!(read.contains("heimr fleet plan"), "{read}");
    assert!(!read.contains("fleet apply"), "{read}");
    let settings = crate::support::printed!("add_in_settings_scenario");
    assert!(settings.contains("heimr fleet apply --yes"), "{settings}");
}

#[test]
fn going_through_setup_under_another_name_starts_the_agent_under_it() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = |ctx: &Ctx| setup::setup(ctx, with_key("settings"), "/bin/heimr").unwrap();
    assert_eq!(run(&ctx), 0);
    let ctx = Ctx::load(
        &sys,
        Some("/repo".into()),
        Some("Air".into()),
        Some("/state.json".into()),
    );
    let mut ctx = ctx.unwrap();
    ctx.interactive = true;
    ctx.terminal = true;
    assert!(
        problems(&ctx).contains("The agent runs as Mini, so nothing on this Mac answers for Air"),
        "{}",
        problems(&ctx)
    );
    sys.set_answers(&["y"]);
    assert_eq!(run(&ctx), 0);
    for plist in [agent::plist_path(&ctx), remote::poll_plist(&ctx)] {
        let plist = sys.file_text(&plist).unwrap();
        assert!(plist.contains("<string>Air</string>"), "{plist}");
        assert!(!plist.contains("<string>Mini</string>"), "{plist}");
    }
    assert!(!problems(&ctx).contains("The agent runs as"));
}

const ADD_MINI: &str = "gh repo deploy-key add /tmp/heimr-deploy-key.pub --allow-write --title heimr agent Mini --repo me/cfg";

fn mini_gets_its_key(ends: i32) -> FakeSystem {
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, "git@github.com:me/cfg.git\n");
    sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
    sys.set_output("gh auth status", 0, "");
    sys.set_output(ADD_MINI, 0, "");
    sys.set_answers(&["settings", "y"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(false));
    sys.set_output_after(ADD_MINI, &prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), ends, "");
    looks_for_reports(&sys, "fatal: couldn't find remote ref heimr/reports/Mini\n");
    sys
}

fn looks_for_reports(sys: &FakeSystem, said: &str) {
    let fetch = "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Mini:refs/heimr/heimr/reports/Mini";
    sys.set_output_full(&git(fetch), 128, "", said);
}

fn has_reported(sys: &FakeSystem) {
    let fetch = "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Mini:refs/heimr/heimr/reports/Mini";
    sys.set_output(&git(fetch), 0, "");
    let tip = "rev-parse --verify --quiet refs/heimr/heimr/reports/Mini^{commit}";
    sys.set_output(&git(tip), 0, "tipMini\n");
}

fn has_notes(sys: &FakeSystem, extra: serde_json::Value) {
    let fleet = Fleet {
        signer: Some(chosen_key()),
        ..Default::default()
    };
    let mut fleet = serde_json::to_value(&fleet).unwrap();
    for (key, value) in extra.as_object().unwrap() {
        fleet[key] = value.clone();
    }
    sys.add_file(Path::new("/fleet.json"), fleet.to_string().as_bytes());
}

fn works_already(sys: &FakeSystem) {
    let (ctx, _) = load(sys);
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
}

const KEY_A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g heimr agent Mini";

fn notes(sys: &FakeSystem, what: &str) -> serde_json::Value {
    let bytes = sys.read(Path::new("/fleet.json")).unwrap().unwrap();
    let fleet: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    fleet[what].clone()
}

fn add_mini_on(sys: &FakeSystem) -> i32 {
    let (ctx, _) = load(sys);
    setup::add(&ctx, add_mini()).unwrap()
}

fn under_control(sys: &FakeSystem) {
    let fleet = Fleet {
        signer: Some(chosen_key()),
        trusted: [("Mini".to_string(), print(REPORT_KEY))].into(),
        deploy_keys: [("Mini".to_string(), KEY_A.to_string())].into(),
        ..Default::default()
    };
    let fleet = serde_json::to_vec(&fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &fleet);
}

fn ends_unfinished(sys: &FakeSystem, code: i32, added: bool) {
    let noted = notes(sys, "deploy_keys");
    assert_eq!(add_mini_on(sys), code);
    assert_eq!(sys.called(ADD_MINI), added, "{:?}", sys.calls());
    assert_eq!(notes(sys, "deploy_keys"), noted);
    assert_eq!(
        notes(sys, "offered_keys"),
        serde_json::json!({"Mini": [GIT_KEY]})
    );
}

#[test]
fn a_key_left_on_the_git_host_scenario() {
    if child() {
        for (ends, code) in [(2, 2), (255, 1)] {
            ends_unfinished(&mini_gets_its_key(ends), code, true);
        }
    }
}

#[test]
fn a_key_nobody_added_scenario() {
    if child() {
        let sys = mini_gets_its_key(2);
        sys.set_answers(&["settings", "n", "s"]);
        ends_unfinished(&sys, 2, false);
    }
}

#[test]
fn a_key_left_before_the_clone_scenario() {
    if !child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    follows(&sys, format!("{SSH_URL}\n"));
    sys.set_output("pbcopy", 0, "");
    sys.set_answers(&["settings", "", "n"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    let (_, url_query, clone) = clone_scene(&sys, &ctx);
    let refused = for_clone(false, "Permission denied (publickey).");
    let answers = [(0, refused), (0, for_clone(true, ""))];
    sys.set_outputs_in_order(&url_query, &answers);
    looks_for_reports(&sys, "fatal: couldn't find remote ref heimr/reports/Mini\n");
    ends_unfinished(&sys, 1, false);
    assert!(!sys.called(&clone), "{:?}", sys.calls());
}

#[test]
fn a_setup_that_ends_early_says_that_the_deploy_key_stays() {
    let way = "can use the repository with it; `heimr fleet remove Mini --keep-section` removes it";
    let there = "the deploy key of Mini remains on the Git host";
    let perhaps = "if the deploy key of Mini is already on the Git host, it remains there";
    for (out, said, times) in [
        (printed!("a_key_left_on_the_git_host_scenario"), there, 2),
        (printed!("a_key_left_before_the_clone_scenario"), there, 1),
        (printed!("a_key_nobody_added_scenario"), perhaps, 1),
    ] {
        let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(flat.matches(said).count(), times, "{out}");
        assert_eq!(flat.matches(way).count(), times, "{out}");
    }
}

fn ends_with(notes: serde_json::Value) -> FakeSystem {
    let sys = mini_gets_its_key(2);
    has_notes(&sys, notes);
    works_already(&sys);
    sys
}

#[test]
fn a_noted_key_that_works_by_now_scenario() {
    if !child() {
        return;
    }
    let offered = || serde_json::json!({"offered_keys": {"Mini": [GIT_KEY]}});
    println!("== offered before");
    assert_eq!(add_mini_on(&ends_with(offered())), 2);
    println!("== kept by a removal");
    let kept = serde_json::json!({"deploy_keys": {"Mini": GIT_KEY}, "seen": {"Mini": 0}});
    let sys = mini_gets_its_key(2);
    has_notes(&sys, kept);
    assert_eq!(add_mini_on(&sys), 2);
    assert!(sys.called(ADD_MINI), "{:?}", sys.calls());
    println!("== used by another Mac");
    let shared =
        serde_json::json!({"offered_keys": {"Mini": [GIT_KEY]}, "deploy_keys": {"Air": GIT_KEY}});
    assert_eq!(add_mini_on(&ends_with(shared)), 2);
    println!("== with reports");
    let sys = ends_with(offered());
    has_reported(&sys);
    assert_eq!(add_mini_on(&sys), 2);
    println!("== reports out of reach");
    let sys = ends_with(offered());
    looks_for_reports(&sys, "ssh: Could not resolve hostname github.com\n");
    assert_eq!(add_mini_on(&sys), 2);
    println!("== never noted");
    assert_eq!(add_mini_on(&ends_with(serde_json::json!({}))), 2);
    println!("== under control without a note");
    let trusted = serde_json::json!({"trusted": {"Mini": print(REPORT_KEY)}, "offered_keys": {"Mini": [GIT_KEY]}});
    assert_eq!(add_mini_on(&ends_with(trusted)), 2);
    println!("== a new key that another Mac uses");
    let sys = mini_gets_its_key(2);
    let second = serde_json::json!({"trusted": {"Mini": print(REPORT_KEY)}, "deploy_keys": {"Mini": KEY_A, "Air": GIT_KEY}});
    has_notes(&sys, second);
    assert_eq!(add_mini_on(&sys), 2);
}

#[test]
fn a_noted_key_is_named_whichever_run_offered_it() {
    let out = printed!("a_noted_key_that_works_by_now_scenario");
    let said: Vec<&str> = out
        .lines()
        .filter(|line| line.contains(" on the Git host"))
        .collect();
    let there =
        "the deploy key of Mini remains on the Git host, and Mini can use the repository with it; ";
    let command = "`heimr fleet remove Mini --keep-section` removes it";
    let ways = [
        command,
        command,
        "Air uses the same one, so leave it there",
        "Mini also writes reports into the repository, so another Mac may control it with this key",
        "if no other Mac controls Mini, `heimr fleet remove Mini --keep-section` removes it",
    ];
    assert_eq!(said.len(), ways.len() + 2, "{out}");
    for (line, way) in said.iter().zip(ways) {
        assert!(line.ends_with(&format!("{there}{way}")), "{way}: {line}");
    }
    let own = format!("the deploy key of Mini, {}, remains on the Git host, and Mini can use the repository with it; Mini remains under control as before. `heimr fleet add Mini` finishes the setup", print(GIT_KEY));
    assert!(said[ways.len()].ends_with(&own), "{out}");
    let last = "finishes the setup with the new key; Air uses the same one, so leave it there";
    assert!(said[ways.len() + 1].ends_with(last), "{out}");
}

#[test]
fn a_key_that_may_write_by_hand_scenario() {
    if !child() {
        return;
    }
    let reads = |pushes: bool| {
        let ready = Prepared {
            version: "test".into(),
            git_key: GIT_KEY.into(),
            report_key: REPORT_KEY.into(),
            reaches: true,
            pushes,
            why: "read only".into(),
            ..Default::default()
        };
        (0, serde_json::to_vec(&ready).unwrap())
    };
    for (then, noted) in [(true, true), (false, false)] {
        println!("== {then}");
        let sys = mini_gets_its_key(2);
        let (ctx, _) = load(&sys);
        sys.set_outputs_in_order(&prepare_query(&ctx), &[reads(false), reads(then)]);
        sys.set_answers(&["settings", "n", "", "n"]);
        let _ = add_mini_on(&sys);
        let offered = match noted {
            true => serde_json::json!({"Mini": [GIT_KEY]}),
            false => serde_json::Value::Null,
        };
        assert_eq!(notes(&sys, "offered_keys"), offered, "{then}");
    }
}

#[test]
fn a_key_that_got_write_access_by_hand_is_noted_as_an_offer() {
    let out = printed!("a_key_that_may_write_by_hand_scenario");
    let way = "the deploy key of Mini remains on the Git host, and Mini can use the repository with it; `heimr fleet remove Mini --keep-section` removes it";
    assert_eq!(out.matches(way).count(), 1, "{out}");
}

#[test]
fn a_new_key_for_a_controlled_mac_scenario() {
    if !child() {
        return;
    }
    let sys = mini_gets_its_key(2);
    under_control(&sys);
    ends_unfinished(&sys, 2, true);
    let sys = mini_gets_its_key(2);
    under_control(&sys);
    sys.set_answers(&["settings", "n", "s"]);
    ends_unfinished(&sys, 2, false);
}

#[test]
fn a_controlled_mac_keeps_its_noted_key_until_a_setup_with_the_new_one_ends_well() {
    let out = printed!("a_new_key_for_a_controlled_mac_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let key = format!("the new deploy key of Mini, {},", print(GIT_KEY));
    let way = "Mini remains under control as before. `heimr fleet add Mini` finishes the setup with the new key; to remove it, delete the key with this fingerprint";
    assert!(
        flat.contains(&format!("{key} remains on the Git host")),
        "{out}"
    );
    assert!(
        flat.contains(&format!("if {key} is already on the Git host")),
        "{out}"
    );
    assert_eq!(flat.matches(way).count(), 2, "{out}");
    assert!(!flat.contains("fleet remove"), "{out}");
    let sys = mini_gets_its_key(0);
    under_control(&sys);
    assert_eq!(add_mini_on(&sys), 0);
    assert_eq!(
        notes(&sys, "deploy_keys"),
        serde_json::json!({"Mini": GIT_KEY})
    );
    assert_eq!(notes(&sys, "offered_keys"), serde_json::Value::Null);
}

#[test]
fn a_key_that_worked_before_scenario() {
    if !child() {
        return;
    }
    let github = "git@github.com:me/cfg.git\n";
    for (url, reaches) in [
        (github, true),
        (github, false),
        ("https://github.com/me/cfg.git\n", true),
        ("https://github.com/me/cfg.git\n", false),
    ] {
        let sys = mini_gets_its_key(2);
        follows(&sys, url);
        sys.set_answers(&["settings", "n", "s"]);
        let (ctx, _) = load(&sys);
        let ready = Prepared {
            reaches: true,
            pushes: reaches,
            ..serde_json::from_slice(&prepared(true)).unwrap()
        };
        let ready = serde_json::to_vec(&ready).unwrap();
        sys.set_output(&prepare_query(&ctx), 0, ready);
        assert_eq!(add_mini_on(&sys), 2);
        assert_eq!(notes(&sys, "deploy_keys"), serde_json::Value::Null);
        assert_eq!(notes(&sys, "offered_keys"), serde_json::Value::Null);
    }
}

#[test]
fn a_key_that_worked_before_is_not_called_left_over() {
    let out = printed!("a_key_that_worked_before_scenario");
    assert_eq!(out.matches("Mini unchanged").count(), 4, "{out}");
    assert!(!out.contains("remains"), "{out}");
    assert!(!out.contains("fleet remove"), "{out}");
}

#[test]
fn a_setup_under_the_right_name_ends_the_offer_under_the_wrong_one() {
    let sys = mini_gets_its_key(2);
    ends_unfinished(&sys, 2, true);
    let (ctx, _) = load(&sys);
    let there = |what: &str| setup::there(&ctx, "Air", what);
    let ready = there("remote prepare");
    sys.set_output(&ssh_query(TARGET, &ready), 0, prepared(true));
    let key = shell_quote(FLEET_KEY);
    let session = there(&format!(
        "remote setup --key {key} --mode settings --driven"
    ));
    sys.set_output(&ssh_session(TARGET, &session), 0, "");
    sys.set_answers(&["settings", "y", "y", "y"]);
    let air = AddArgs {
        machines: vec!["Air".into()],
        ssh: Some(TARGET.into()),
        ..Default::default()
    };
    assert_eq!(setup::add(&ctx, air).unwrap(), 0);
    assert_eq!(
        notes(&sys, "deploy_keys"),
        serde_json::json!({"Air": GIT_KEY})
    );
    assert_eq!(notes(&sys, "offered_keys"), serde_json::Value::Null);
}

fn two_macs_with_one_key() -> FakeSystem {
    let sys = mini_gets_its_key(0);
    let git_key = |name: &str| (name.to_string(), GIT_KEY.to_string());
    let fleet = Fleet {
        signer: Some(chosen_key()),
        trusted: [("Air", FILE_KEY), ("Mini", REPORT_KEY)]
            .map(|(name, key)| (name.to_string(), print(key)))
            .into(),
        deploy_keys: ["Air", "Mini"].map(git_key).into(),
        ..Default::default()
    };
    let fleet = serde_json::to_vec(&fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &fleet);
    let tip = "ls-remote origin refs/heads/heimr/reports/Air";
    sys.set_output(&git(tip), 0, "");
    let requests = "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/requests";
    let none = "fatal: couldn't find remote ref requests\n";
    sys.set_output_full(&git(requests), 128, "", none);
    let list = "gh repo deploy-key list --repo me/cfg --json id,title,key";
    let key = serde_json::json!([{"id": 12, "title": "heimr agent Air", "key": GIT_KEY}]);
    sys.set_output(list, 0, key.to_string());
    sys.set_output(CUT_OFF, 0, "");
    sys.set_output_after(CUT_OFF, list, 0, "[]");
    sys
}

const CUT_OFF: &str = "gh repo deploy-key delete 12 --repo me/cfg";

#[test]
fn a_mac_that_shared_a_deleted_key_comes_back_with_a_new_one() {
    let sys = two_macs_with_one_key();
    let (ctx, _) = load(&sys);
    let cut = heimr::fleet::removal::Remove {
        names: &["Air".to_string()],
        web: None,
        keep_section: true,
        delete_key: true,
        key_deleted: false,
        yes: true,
    };
    assert_eq!(heimr::fleet::removal::remove(&ctx, &cut).unwrap(), 0);
    assert!(sys.called(CUT_OFF), "{:?}", sys.calls());

    let refused = setup::add(&ctx, add_mini()).unwrap_err().to_string();
    let way = "run `heimr agent uninstall` and `heimr remote off --forget-keys` on Mini and then `heimr fleet add Mini` here, which gives it a new one; if Git on Mini signs commits with that key, set another user.signingkey there first";
    assert!(refused.contains(way), "{refused}");
    assert!(!sys.called(ADD_MINI), "{:?}", sys.calls());

    let mini = super::trusted::shut_out_mac();
    super::trusted::gets_a_new_key(&mini);

    let with_new_key = |works: bool| {
        let ready = Prepared {
            git_key: KEY_A.into(),
            ..serde_json::from_slice(&prepared(works)).unwrap()
        };
        serde_json::to_vec(&ready).unwrap()
    };
    let query = prepare_query(&ctx);
    sys.set_output(&query, 0, with_new_key(false));
    sys.set_output_after(ADD_MINI, &query, 0, with_new_key(true));
    sys.set_answers(&["settings", "y"]);
    assert_eq!(add_mini_on(&sys), 0);
    let added = sys.removed_text(Path::new("/tmp/heimr-deploy-key.pub"));
    assert_eq!(added.unwrap().trim(), KEY_A);
    assert_eq!(
        notes(&sys, "deploy_keys"),
        serde_json::json!({"Mini": KEY_A})
    );
}

fn added_again(before: &str) {
    let sys = at_mac("Pro");
    let fleet = Fleet {
        signer: Some(chosen_key()),
        deploy_keys: [("Mini".to_string(), before.to_string())].into(),
        ..Default::default()
    };
    let fleet = serde_json::to_vec_pretty(&fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &fleet);
    sys.set_answers(&["settings"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(true));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    assert_eq!(setup::add(&ctx, add_mini()).unwrap(), 0);
}

#[test]
fn new_deploy_key_scenario() {
    if child() {
        added_again(REPORT_KEY);
    }
}

#[test]
fn same_deploy_key_scenario() {
    if child() {
        added_again(GIT_KEY);
    }
}

#[test]
fn a_mac_added_again_with_a_new_key_names_the_old_one() {
    let other = printed!("new_deploy_key_scenario");
    let said = other.lines().find(|l| l.contains("until it is deleted"));
    assert!(
        said.is_some_and(|l| l.contains(&print(REPORT_KEY))),
        "{other}"
    );
    assert!(
        said.is_some_and(|l| l.contains("check first whether another Mac still uses it")),
        "{other}"
    );
    let same = printed!("same_deploy_key_scenario");
    assert!(same.contains("takes requests from this Mac"), "{same}");
    assert!(!same.contains("until it is deleted"), "{same}");
}

#[test]
fn a_key_taken_off_the_signers_comes_back_with_the_next_setup() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    for signers in ["/tmp/heimr-allowed-signers", "/allowed-signers"] {
        sys.set_output(&commit_check(signers, "HEAD"), 0, "");
    }
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let list = Path::new("/allowed-signers");
    let whole = sys.file_text(list).unwrap();
    let asked = sys.questions().len();
    sys.set_answers(&["unused"]);
    assert_eq!(run(), 0);
    assert_eq!(sys.questions().len(), asked);
    let blob = remote::parse_key(FLEET_KEY).unwrap().blob;
    for left in ["", "# nobody\n", &format!("# {blob}\n")] {
        sys.add_file(list, left.as_bytes());
        sys.set_answers(&["y"]);
        assert_eq!(run(), 0);
        let now = sys.file_text(list).unwrap();
        assert_eq!(now, format!("{left}{whole}"));
    }
}

#[test]
fn renamed_since_scenario() {
    if child() {
        added_again(&format!("{} heimr agent Six", key_part(REPORT_KEY)));
    }
}

fn key_part(line: &str) -> &str {
    let end = line.match_indices(' ').nth(1).unwrap().0;
    &line[..end]
}

#[test]
fn an_earlier_deploy_key_keeps_the_title_from_before_a_rename() {
    let said = printed!("renamed_since_scenario");
    let title = format!(
        "\"heimr agent Six\" with the fingerprint {}",
        print(REPORT_KEY)
    );
    assert!(said.contains(&title), "{said}");
}

#[test]
fn a_granted_key_that_may_only_send_requests_does_not_keep_setup_from_settling() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    for signers in ["/tmp/heimr-allowed-signers", "/allowed-signers"] {
        sys.set_output(&commit_check(signers, "HEAD"), 0, "");
    }
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let run = || setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    assert_eq!(run(), 0);
    let mut grant = grant_of(&sys).unwrap();
    grant.keys.push(FILE_KEY.into());
    let grant = serde_json::to_vec(&grant).unwrap();
    sys.add_file(Path::new("/remote.json"), &grant);
    let asked = sys.questions().len();
    sys.set_answers(&["unused"]);
    assert_eq!(run(), 0);
    assert_eq!(sys.questions().len(), asked, "{:?}", sys.questions());
}

#[test]
fn mode_manage_without_a_key_for_commits_is_not_called_ready() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet --no-tags"), 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    let grant = remote::load_grant(&ctx).unwrap().unwrap();
    let (_, said) = remote::allowed(&ctx, &grant);
    assert_eq!(said, "Remote control is on in mode manage.");
    for left in ["", "# nobody\n\n"] {
        sys.add_file(Path::new("/allowed-signers"), left.as_bytes());
        let (mark, said) = remote::allowed(&ctx, &grant);
        assert!(matches!(mark, heimr::ui::Mark::Warn), "{said}");
        assert!(said.contains("/allowed-signers holds no key"), "{said}");
        let way = "`heimr remote setup --mode manage --key <public key>`";
        assert!(said.contains(way), "{said}");
    }
}

#[test]
fn freed_name_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Pro", CLUSTER);
    on_repo(&sys);
    let fleet = Fleet {
        signer: Some(chosen_key()),
        went_on_as: [("node-03".to_string(), "Mini".to_string())].into(),
        ..Default::default()
    };
    let fleet = serde_json::to_vec_pretty(&fleet).unwrap();
    sys.add_file(Path::new("/fleet.json"), &fleet);
    sys.set_answers(&["settings", "n"]);
    let (ctx, _) = load(&sys);
    let args = AddArgs {
        machines: vec!["node-03".into()],
        ssh: Some("admin@node-03.local".into()),
        ..Default::default()
    };
    let _ = setup::add(&ctx, args);
    assert_eq!(text(&sys), CLUSTER);
}

#[test]
fn fleet_add_warns_about_the_mac_that_had_the_name_before_it_adds_the_section() {
    let said = printed!("freed_name_scenario");
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "`heimr machine rename node-03 Mini --follow` there";
    assert!(said.contains(way), "{said}");
}
