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
}

fn at_mac(name: &str) -> FakeSystem {
    let sys = setup_as(name, CONFIG);
    on_repo(&sys);
    sys.set_output(&ssh_query(TARGET, setup::TOOLS_PROBE), 0, "tools\n");
    sys.set_output(&ssh_query(TARGET, &setup::probe()), 0, "");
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
            command: "plan",
            new: false,
            areas: Vec::new(),
            no_quit: false,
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "https://me:s3cret@git.example.com/me/cfg.git\n",
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "https://me:s3cret@git.example.com/me/cfg.git\n",
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "git@git.example.com:me/cfg.git\n",
    );
    sys.set_output(
        "ssh -G git.example.com",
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "git@git.example.com:me/cfg.git\n",
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "git@git.example.com:me/cfg.git\n",
    );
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
    git("fetch --quiet --no-tags --no-write-fetch-head --prune origin +refs/heads/heimr/reports/*:refs/heimr/heimr/reports/*")
}

fn report_tip(sys: &FakeSystem, machine: &str, commit: &str) {
    sys.set_output(&fetch_reports_cmd(), 0, "");
    branch_tip(sys, &format!("heimr/reports/{machine}"), commit);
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
    for path in ["offer.json", "offer.sig"] {
        sys.set_output(
            &git(&format!(
                "update-index --add --cacheinfo 100644,aaaa,{path}"
            )),
            0,
            "",
        );
    }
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
        ..Default::default()
    };
    sys.add_file(
        Path::new("/fleet.json"),
        &serde_json::to_vec_pretty(&fleet).unwrap(),
    );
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
    sys.set_output(&fetch_reports_cmd(), 0, "");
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
        .any(|c| c.starts_with("launchctl")));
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
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(
        &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
        0,
        "",
    );
    let verify = git("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        0
    );
    let asked = sys.questions().len();
    sys.set_output(&verify, 1, "");
    sys.set_answers(&["unused"]);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        setup::HELD_BACK
    );
    assert_eq!(sys.questions().len(), asked);
}

#[test]
fn mode_manage_takes_the_interval_from_the_caught_up_repository() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet"), 0, "");
    let merge = git("-c merge.autoStash=false merge --ff-only --quiet @{u}");
    sys.set_output(&merge, 0, "");
    sys.set_file_after(
        &merge,
        Path::new("/repo/heimr.toml"),
        format!("{CONFIG}\n[automation]\ninterval = 1800\n").as_bytes(),
    );
    let verify = git("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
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
fn mode_manage_writes_the_allowed_signers_and_catches_up_first() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(
        &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
        0,
        "",
    );
    let verify = git("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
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
    let fetch_env = sys.environment_of(&git("fetch --quiet")).unwrap();
    assert!(
        fetch_env
            .iter()
            .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains("/agent-git-key")),
        "{fetch_env:?}"
    );
    let order = sys.calls();
    let merged = order
        .iter()
        .position(|c| *c == git("-c merge.autoStash=false merge --ff-only --quiet @{u}"))
        .unwrap();
    let verified = order.iter().position(|c| *c == verify).unwrap();
    assert!(merged < verified, "{order:?}");
}

#[test]
fn mode_manage_does_not_take_a_commit_that_links_heimr_toml() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(
        &git("ls-tree -z @{u}"),
        0,
        "120000 blob 0a1b2c3d\theimr.toml\0",
    );
    let verify = git("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
    sys.set_output(&verify, 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert_eq!(
        setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap(),
        setup::HELD_BACK
    );
    assert!(sys.calls().iter().all(|c| !c.contains("merge --ff-only")));
}

#[test]
fn mode_manage_does_not_take_an_unsigned_commit_from_the_remote() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(&git("rev-list HEAD..@{u}"), 0, "aaaaaaa1111\nbbbbbbb2222\n");
    let check = |c: &str| {
        git(&format!("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit {c}"))
    };
    sys.set_output(&check("aaaaaaa1111"), 0, "");
    sys.set_output(&check("bbbbbbb2222"), 1, "");
    sys.set_output(&check("HEAD"), 0, "");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    setup::setup(&ctx, with_key("manage"), "/bin/heimr").unwrap();
    assert!(
        !sys.called(&git("merge")),
        "an unsigned commit was merged: {:?}",
        sys.calls()
    );
    assert!(agent::load_policy(&ctx).unwrap().require_signed);
}

#[test]
fn mode_manage_merges_nothing_when_the_fetch_fails() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output_full(&git("fetch --quiet"), 1, "", "fatal: could not read\n");
    sys.set_output(
        &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
        0,
        "",
    );
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let _ = setup::setup(&ctx, with_key("manage"), "/bin/heimr");
    assert!(!sys.called(&git("merge")), "{:?}", sys.calls());
}

#[test]
fn remote_setup_ends_with_3_while_the_agent_holds_back() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(
        &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
        0,
        "",
    );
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
        &git("-c gpg.ssh.allowedSignersFile=/mine -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD"),
        0,
        "",
    );
    sys.set_output(&git("fetch --quiet"), 0, "");
    sys.set_output(
        &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
        0,
        "",
    );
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
    waiting_offer(&sys, &offer_from("Pro", agent::now()));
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
fn a_key_offered_with_a_bad_signature_or_long_ago_is_not_shown() {
    for (issued, verified) in [
        (agent::now(), 1),
        (agent::now() - remote::MAX_LIFETIME - 10, 0),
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "forgejo:me/cfg.git\n",
    );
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
fn a_host_known_only_by_address_is_asked_for_its_web_address_once() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "forgejo:me/cfg.git\n",
    );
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
    assert_eq!(
        fleet_of(&ctx).web.as_deref(),
        Some("https://git.example.com")
    );
    assert!(sys.called("open https://git.example.com/me/cfg/settings/keys"));
}

#[test]
fn a_read_only_deploy_key_is_named_and_can_be_skipped() {
    let sys = at_mac("Mini");
    target_ready(&sys);
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "git@git.example.com:me/cfg.git\n",
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{url}\n"),
    );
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
    sys.set_output("ssh -G github.com", 0, "hostname github.com\n");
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
    sys.set_output("ssh -G github.com", 0, "user git\nhostname \n");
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
    sys.set_output("ssh -G gitlab.com", 0, "hostname gitlab.com\n");
    sys.set_output("glab auth status", 0, "");
    let add = "glab deploy-key add /tmp/heimr-deploy-key.pub --title heimr agent Mini --can-push true --repo https://gitlab.com/me/cfg";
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
    sys.set_output("ssh -G git.example.com", 0, "hostname git.example.com\n");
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
    assert!(call.contains("\"read_only\":false"), "{call}");
    let config = String::from_utf8(sys.input_of(&call).unwrap()).unwrap();
    assert_eq!(config, "header = \"Authorization: token s3cret\"\n");
}

#[test]
fn a_token_never_travels_over_plain_http_or_with_odd_characters() {
    for (web, token) in [
        ("http://git.example.com", "s3cret"),
        ("https://git.example.com", "bad\"token"),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_output(
            &git("config --get remote.origin.url"),
            0,
            "git@git.example.com:me/cfg.git\n",
        );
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
        host: host.to_string(),
        path: "me/cfg".to_string(),
        ssh: true,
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
        "fetch --quiet origin",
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
        "fetch --quiet origin",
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{SSH_URL}\n"),
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{SSH_URL}\n"),
    );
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
    ] {
        let args = AddArgs {
            machines: vec!["Mini".into()],
            web: Some(web.into()),
            ..Default::default()
        };
        let err = setup::add(&ctx, args).unwrap_err();
        assert!(format!("{err:#}").contains("not a web address"), "{err:#}");
    }
    assert!(fleet_of(&ctx).web.is_none());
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "forgejo:me/cfg.git\n",
    );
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
        format!("{err:#}").contains("remote control stays as it was"),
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "forge:me/cfg.git\n",
    );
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
    for args in ["rev-parse HEAD", "fetch --quiet origin", "rev-parse @{u}"] {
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
        !sys.calls().iter().any(|c| c.contains("config --local")),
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
        !sys.calls().iter().any(|c| c.contains("config --local")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn skipped_deploy_key_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "git@git.example.com:me/cfg.git\n",
    );
    sys.set_output(
        "ssh -G git.example.com",
        0,
        "user git\nhostname git.example.com\n",
    );
    sys.set_output("pbcopy", 0, "");
    sys.set_output("open https://git.example.com/me/cfg/settings/keys", 0, "");
    sys.set_answers(&["settings", "s"]);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh_open(TARGET), 0, "");
    sys.set_output(&prepare_query(&ctx), 0, prepared(false));
    sys.set_output(&setup_session(&ctx, "settings"), 0, "");
    let code = setup::add(&ctx, add_mini()).unwrap();
    println!("exit {code}");
}

#[test]
fn a_skipped_deploy_key_leaves_the_mac_waiting() {
    let out = crate::support::printed!("skipped_deploy_key_scenario");
    assert!(
        out.contains("the agent on Mini cannot push to the repository yet"),
        "{out}"
    );
    assert!(out.contains("Mini still to finish"), "{out}");
    assert!(!out.contains("Mini takes requests"), "{out}");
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{SSH_URL}\n"),
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{SSH_URL}\n"),
    );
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
        .position(|c| c.starts_with("git -C /repo add -- heimr.toml"))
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
        &git("-c core.quotePath=false status --porcelain --untracked-files=all -- heimr.toml :(exclude,glob)**/.DS_Store"),
        0,
        " M heimr.toml\n",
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
            sys.questions()[1].contains("calls itself \"Mac mini\""),
            "{:?}",
            sys.questions()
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
fn an_answer_given_for_one_key_does_not_give_an_earlier_key_more() {
    let later = Some(agent::now() + 3600);
    let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let plain = || agreed_elsewhere("settings");
    let read = || agreed_elsewhere("read");
    let with_areas = |names: &[&str]| SetupArgs {
        areas: list(names),
        ..plain()
    };
    let for_long = SetupArgs {
        until: Some("8h".into()),
        ..plain()
    };
    let domains = SetupArgs {
        domains: list(&["org.example.app"]),
        ..plain()
    };
    for (name, (mode, areas, until), args, asked) in [
        ("the same mode", ("settings", &[][..], None), plain(), false),
        ("a higher mode", ("manage", &[], None), plain(), false),
        ("the same limit", ("settings", &[], later), plain(), false),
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
            false,
        ),
        (
            "fewer areas",
            ("settings", &["dock", "apps"], None),
            with_areas(&["dock"]),
            false,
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
        ("more time", ("settings", &[], later), for_long, true),
        ("more domains", ("settings", &[], None), domains, true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        earlier_grant(&sys, mode, areas, until);
        assert_eq!(asks_for_both(&sys, args, name), asked, "{name}");
    }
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
            false,
        ),
        ("taken off", "manage", named, Some(FILE_KEY), true),
        ("without the file", "manage", named, None, true),
        ("without a policy", "manage", None, Some(OTHER_KEY), true),
    ] {
        let sys = at_mac("Mini");
        target_ready(&sys);
        sys.set_output(&git("fetch --quiet"), 0, "");
        sys.set_output(
            &git("-c merge.autoStash=false merge --ff-only --quiet @{u}"),
            0,
            "",
        );
        let verify = git("-c gpg.ssh.allowedSignersFile=/allowed-signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD");
        sys.set_output(&verify, 0, "");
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
fn several_macs_over_ssh_take_one_answer_at_the_driving_mac() {
    let config =
        "[machine.Pro]\n\n[machine.Mini]\nssh = \"me@mini\"\n\n[machine.Air]\nssh = \"me@air\"\n";
    for (answer, agreed) in [("y", true), ("n", false)] {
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
    let err = setup::setup(&ctx, args, "/bin/heimr").unwrap_err();
    assert!(
        format!("{err:#}").contains("/Library/LaunchDaemons"),
        "{err:#}"
    );
    assert!(
        grant_of(&target).is_some(),
        "remote control is on before the background agent"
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
        "only this Mac fails, the run goes on to the next one"
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("cargo install")),
        "{:?}",
        sys.calls()
    );

    let sys = at_mac("Pro");
    store_signer(&sys, chosen_key());
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        format!("{SSH_URL}\n"),
    );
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
        out.contains("the rename on Mini ended with exit 1; it calls itself \"Mini\""),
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
        out.contains("holds back until a signed commit it may take arrives"),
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
