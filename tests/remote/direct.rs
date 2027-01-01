use crate::support::{apart, child, load, printed, setup_as};
use heimr::agent;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::fleet;
use heimr::remote::authorized::{self, Access};
use heimr::remote::direct::{self, Caller, Reply};
use heimr::remote::{self, Ask, Grant, Request};
use heimr::rollout::Rollout;
use heimr::system::System;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const SIGNER: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota control@test";

const CARRIER: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE5vrcwWLlOPQaGYzD6vnWdRr/wfIqdJZXq4Phca7WcY heimr direct Ctrl";

const CERTIFICATE: &str = "ssh-ed25519-cert-v01@openssh.com AAAAIHNzaC1lZDI1NTE5LWNlcnQtdjAxQG9wZW5zc2guY29tAAAAIL9nXpAdG3enyumXPLr/E1Q72mIYzQPmHJ5YhgvMXyGbAAAAIOPodo3QV9w/SNgpUQtFzDXXWhYoICbRM60WncuHjfFTAAAAAAAAAAAAAAABAAAABXByb2JlAAAAAAAAAAAAAAAA//////////8AAAAAAAAAggAAABVwZXJtaXQtWDExLWZvcndhcmRpbmcAAAAAAAAAF3Blcm1pdC1hZ2VudC1mb3J3YXJkaW5nAAAAAAAAABZwZXJtaXQtcG9ydC1mb3J3YXJkaW5nAAAAAAAAAApwZXJtaXQtcHR5AAAAAAAAAA5wZXJtaXQtdXNlci1yYwAAAAAAAAAAAAAAMwAAAAtzc2gtZWQyNTUxOQAAACDGfjWRiP4LEw6hsI9sxDhT+yPXlOL48yK6TZTGDuoxOwAAAFMAAAALc3NoLWVkMjU1MTkAAABAadVYVpTm345AX03wu0DMdUAR0IvdG5CA28zCbFCNk/fTkkQn4AzfFe3va02G9gGo3iB417rb7lJNzpm2VZkqAw== probe";

const CONFIG: &str =
    "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n\n[manage]\npackages = false\ndefaults = false\n";

const BINARY: &str = "/usr/local/bin/heimr";

const FILE: &str = "/Users/test/.ssh/authorized_keys";

const RECORD: &str = "/remote-direct.json";

const PLIST: &str = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";

const KICK: &str = "launchctl kickstart gui/501/dev.heimr.agent";

const INBOX: &str = "/direct-request.json";

const OUTBOX: &str = "/direct-answer.json";

const REMOTE_LOG: &str = "/Users/test/Library/Logs/heimr/remote.log";

fn path(at: &str) -> &Path {
    Path::new(at)
}

fn grant(mode: &str, until: Option<u64>) -> Grant {
    Grant {
        mode: mode.into(),
        keys: vec![SIGNER.into()],
        areas: Vec::new(),
        until,
        poll: 0,
        granted: 0,
    }
}

fn allow(sys: &FakeSystem, grant: &Grant) {
    sys.add_file(path("/remote.json"), &serde_json::to_vec(grant).unwrap());
}

fn mac() -> FakeSystem {
    mac_with(CONFIG)
}

fn mac_with(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    allow(&sys, &grant("manage", None));
    sys.add_file(path(BINARY), b"heimr");
    sys.add_dir(path("/Users/test/.ssh"));
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("id -un", 0, "test\n");
    sys.set_output(KICK, 0, "");
    sys.add_file(
        path(PLIST),
        b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>dev.heimr.agent</string><key>ProgramArguments</key><array><string>/usr/local/bin/heimr</string><string>--repo</string><string>/repo</string><string>--state</string><string>/state.json</string><string>agent</string><string>run</string></array></dict></plist>",
    );
    sys
}

fn access(key: &str, from: Option<&str>) -> Access {
    Access {
        key: key.into(),
        from: from.map(String::from),
    }
}

fn line(from: &str) -> String {
    format!("restrict,{from}command=\"{BINARY} --repo /repo --state /state.json remote serve\" {CARRIER}")
}

fn line_named(name: &str) -> String {
    line("").replace(" --state ", &format!(" --machine {name} --state "))
}

fn opened(sys: &FakeSystem, from: Option<&str>) -> i32 {
    sys.set_answers(&["y"]);
    let (ctx, _) = load(sys);
    authorized::open(&ctx, &access(CARRIER, from), BINARY).unwrap()
}

#[test]
fn a_person_allows_a_key_and_the_line_starts_only_heimr() {
    let sys = setup_as("TestMac", CONFIG);
    allow(&sys, &grant("read", None));
    sys.add_file(path(BINARY), b"heimr");
    sys.set_output("/bin/mkdir -m 700 /Users/test/.ssh", 0, "");
    assert_eq!(opened(&sys, None), 0);
    assert!(sys.called("/bin/mkdir -m 700 /Users/test/.ssh"));
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        format!("{}\n", line(""))
    );
    assert_eq!(sys.mode_of(path(FILE)), Some(0o600));
    let log = sys.file_text(path(REMOTE_LOG)).unwrap();
    assert!(log.contains("allowed direct requests"), "{log}");
}

#[test]
fn everything_else_in_the_file_stays_byte_for_byte() {
    for before in [
        &b"# mine\r\nssh-ed25519 AAAA other\n\n"[..],
        b"ssh-ed25519 AAAA last line without an end",
        b"odd \xff\xfe bytes\n",
        b"\n",
        b"",
    ] {
        let sys = mac();
        sys.add_file_mode(path(FILE), before, 0o640);
        assert_eq!(opened(&sys, None), 0);
        let after = sys.file(path(FILE)).unwrap();
        assert!(after.starts_with(before));
        assert!(after.ends_with(format!("{}\n", line("")).as_bytes()));
        assert_eq!(sys.mode_of(path(FILE)), Some(0o640));
        let (ctx, _) = load(&sys);
        assert_eq!(authorized::close(&ctx).unwrap(), 0);
        assert_eq!(sys.file(path(FILE)).unwrap(), before);
        assert!(!sys.exists(path(RECORD)));
    }
}

#[test]
fn a_line_added_behind_ours_survives_the_removal() {
    let sys = mac();
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA first");
    assert_eq!(opened(&sys, None), 0);
    let mut text = sys.file(path(FILE)).unwrap();
    text.extend_from_slice(b"ssh-ed25519 BBBB later\n");
    sys.add_file(path(FILE), &text);
    let (ctx, _) = load(&sys);
    assert_eq!(authorized::close(&ctx).unwrap(), 0);
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        "ssh-ed25519 AAAA first\nssh-ed25519 BBBB later\n"
    );
}

#[test]
fn what_changed_during_the_question_is_kept() {
    let sys = mac();
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA first\n");
    let question = "Let this key hand signed requests to heimr over SSH? y yes, n no";
    sys.set_file_after(question, path(FILE), b"ssh-ed25519 BBBB new\n");
    assert_eq!(opened(&sys, None), 0);
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        format!("ssh-ed25519 BBBB new\n{}\n", line(""))
    );
}

#[test]
fn a_second_time_changes_nothing_and_asks_nothing() {
    let sys = mac();
    assert_eq!(opened(&sys, None), 0);
    let before = sys.file(path(FILE)).unwrap();
    let asked = sys.questions().len();
    let (ctx, _) = load(&sys);
    assert_eq!(
        authorized::open(&ctx, &access(CARRIER, None), BINARY).unwrap(),
        0
    );
    assert_eq!(sys.questions().len(), asked);
    assert_eq!(sys.file(path(FILE)).unwrap(), before);
}

#[test]
fn new_addresses_replace_the_line_instead_of_adding_one() {
    let sys = mac();
    sys.add_file(path(FILE), b"# top\n");
    assert_eq!(opened(&sys, None), 0);
    assert_eq!(opened(&sys, Some("192.0.2.7,fd00::/8")), 0);
    let only = line("from=\"192.0.2.7,fd00::/8\",");
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        format!("# top\n{only}\n")
    );
    let (ctx, _) = load(&sys);
    assert_eq!(authorized::known(&ctx).unwrap().len(), 1);
}

#[test]
fn without_a_person_nothing_is_written() {
    let sys = mac();
    let (ctx, _) = load(&sys);
    let code = authorized::open(&ctx, &access(CARRIER, None), BINARY).unwrap();
    assert_eq!(code, 2);
    assert!(!sys.exists(path(FILE)));
    assert!(sys.questions().is_empty(), "no user is there to be asked");
    sys.set_answers(&["n"]);
    let code = authorized::open(&ctx, &access(CARRIER, None), BINARY).unwrap();
    assert_eq!(code, 2);
    assert!(!sys.exists(path(FILE)));
    assert!(!sys.exists(path(RECORD)));
}

#[test]
fn without_remote_control_no_key_is_allowed() {
    let gone = agent::now() - 1;
    for held in [None, Some(grant("manage", Some(gone)))] {
        let sys = mac();
        match held {
            Some(grant) => allow(&sys, &grant),
            None => {
                sys.remove(path("/remote.json")).unwrap();
            }
        }
        assert_eq!(opened(&sys, None), 2);
        assert!(sys.questions().is_empty());
        assert!(!sys.exists(path(FILE)));
    }
}

fn refused(sys: &FakeSystem, access: &Access, binary: &str) -> String {
    sys.set_answers(&["y"]);
    let (ctx, _) = load(sys);
    let before = sys.file(path(FILE));
    let err = authorized::open(&ctx, access, binary).unwrap_err();
    assert_eq!(sys.file(path(FILE)), before);
    assert!(sys.questions().is_empty(), "{:?}", sys.questions());
    format!("{err:#}")
}

#[test]
fn symbolic_links_and_odd_files_are_refused() {
    let sys = mac();
    sys.add_symlink(path(FILE), b"ssh-ed25519 AAAA elsewhere\n");
    let why = refused(&sys, &access(CARRIER, None), BINARY);
    assert!(why.contains("symbolic link"), "{why}");

    let sys = setup_as("TestMac", CONFIG);
    allow(&sys, &grant("manage", None));
    sys.add_file(path(BINARY), b"heimr");
    sys.add_dir_link(path("/Users/test/.ssh"), path("/Volumes/share/ssh"));
    let why = refused(&sys, &access(CARRIER, None), BINARY);
    assert!(why.contains("symbolic link"), "{why}");

    let sys = setup_as("TestMac", CONFIG);
    allow(&sys, &grant("manage", None));
    sys.add_file(path(BINARY), b"heimr");
    sys.add_file(path("/Users/test/.ssh"), b"a file");
    let why = refused(&sys, &access(CARRIER, None), BINARY);
    assert!(why.contains("not a folder"), "{why}");

    let sys = mac();
    sys.add_file(path(FILE), &vec![b'#'; 1024 * 1024 + 1]);
    let why = refused(&sys, &access(CARRIER, None), BINARY);
    assert!(why.contains("larger than heimr reads"), "{why}");
}

#[test]
fn a_key_that_already_has_rights_there_is_refused_with_its_line() {
    let blob = CARRIER.split(' ').nth(1).unwrap();
    let sys = mac();
    sys.add_file(
        path(FILE),
        format!("# note\nssh-ed25519 {blob} full shell\n").as_bytes(),
    );
    let why = refused(&sys, &access(CARRIER, None), BINARY);
    assert!(why.contains("line 2 of ~/.ssh/authorized_keys"), "{why}");

    let sys = mac();
    let commented = format!("# ssh-ed25519 {blob} switched off\n");
    sys.add_file(path(FILE), commented.as_bytes());
    assert_eq!(opened(&sys, None), 0, "a comment gives nobody rights");
}

#[test]
fn a_second_line_with_the_key_is_refused_and_named_everywhere() {
    use heimr::doctor::{remote_checks, Level};
    let bare = format!("{CARRIER}\n");
    for before in [true, false] {
        let sys = mac();
        assert_eq!(opened(&sys, None), 0);
        let ours = sys.file_text(path(FILE)).unwrap();
        let (text, at) = if before {
            (format!("{bare}{ours}"), "line 1 of")
        } else {
            (format!("{ours}{bare}"), "line 2 of")
        };
        sys.add_file(path(FILE), text.as_bytes());
        let (ctx, _) = load(&sys);
        let why = refused_again(&sys, &access(CARRIER, None));
        assert!(why.contains(at), "{why}");
        let found = remote_checks(&ctx);
        let found: Vec<_> = found
            .iter()
            .filter(|f| f.text.contains("direct requests"))
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].level, Level::Problem, "{}", found[0].text);
        assert_eq!(authorized::close(&ctx).unwrap(), 1);
        assert_eq!(sys.file_text(path(FILE)).unwrap(), bare);
        assert!(sys.exists(path(RECORD)), "doctor still knows the key");
        sys.add_file(path(FILE), b"");
        assert_eq!(authorized::close(&ctx).unwrap(), 0);
        assert!(!sys.exists(path(RECORD)));
    }
}

fn refused_again(sys: &FakeSystem, access: &Access) -> String {
    let asked = sys.questions().len();
    let (ctx, _) = load(sys);
    let err = authorized::open(&ctx, access, BINARY).unwrap_err();
    assert_eq!(sys.questions().len(), asked);
    format!("{err:#}")
}

#[test]
fn only_plain_public_keys_become_a_line() {
    let blob = CARRIER.split(' ').nth(1).unwrap();
    for key in [
        format!("command=\"/bin/sh\" ssh-ed25519 {blob}"),
        format!("ssh-ed25519 {}", &blob[..blob.len() - 8]),
        format!("ssh-ed25519-cert-v01@openssh.com {blob}"),
        CERTIFICATE.to_string(),
        "ssh-dss AAAAB3NzaC1kc3MAAAAUAQEBAQEBAQEBAQEBAQEBAQEBAQEAAAAUAgICAgICAgICAgICAgICAgICAgI= old".to_string(),
        "-----BEGIN OPENSSH PRIVATE KEY-----".to_string(),
        String::new(),
    ] {
        let sys = mac();
        refused(&sys, &access(&key, None), BINARY);
    }
}

#[test]
fn a_comment_brings_nothing_odd_into_the_line() {
    let blob = CARRIER.split(' ').nth(1).unwrap();
    let sys = mac();
    let odd = format!("ssh-ed25519 {blob} odd\u{7f}\"\\\u{e9}name\n");
    sys.add_file(path("/Users/test/direct.pub"), odd.as_bytes());
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let code = authorized::open(&ctx, &access("~/direct.pub", None), BINARY).unwrap();
    assert_eq!(code, 0);
    let text = sys.file_text(path(FILE)).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.trim_end().ends_with(" odd----name"), "{text}");
    let (ctx, _) = load(&sys);
    assert_eq!(authorized::close(&ctx).unwrap(), 0);
    assert_eq!(sys.file_text(path(FILE)).unwrap(), "");
}

#[test]
fn addresses_that_could_end_the_option_are_refused() {
    for from in [
        "192.0.2.7\",command=\"/bin/sh",
        "192.0.2.7 ",
        "192.0.2.7\n",
        "192.0.2.7,,192.0.2.8",
        "",
        "!192.0.2.7",
        "a\\b",
    ] {
        let sys = mac();
        let why = refused(&sys, &access(CARRIER, Some(from)), BINARY);
        assert!(why.contains("not a list of addresses"), "{from:?}: {why}");
    }
}

#[test]
fn ranges_sshd_would_not_take_are_refused() {
    for (from, said) in [
        ("192.0.2.7/24", "192.0.2.0/24"),
        ("fd00::1/8", "fd00::/8"),
        ("fe80::1%en0/64", "fe80::%en0/64"),
        ("192.0.2.0/99", "/0 to /32"),
        ("fd00::/129", "/0 to /128"),
        ("192.0.2.0/", "/0 to /32"),
        ("192.0.2.0/24/8", "/0 to /32"),
        ("192.0.2/24", "only a full address"),
        ("mac.example/24", "only a full address"),
        ("198.51.100.1,!192.0.2.7/24", "192.0.2.0/24"),
    ] {
        let sys = mac();
        let why = refused(&sys, &access(CARRIER, Some(from)), BINARY);
        assert!(why.contains(said), "{from:?}: {why}");
    }
    for from in [
        "192.0.2.0/24",
        "192.0.2.7/32",
        "0.0.0.0/0,::/0",
        "fd00::/8,!fd00::7",
        "192.0.2.?,198.51.100.*,fd00:*",
        "fe80::1%en0",
        "*,!192.0.2.7",
    ] {
        assert_eq!(opened(&mac(), Some(from)), 0, "{from:?}");
    }
}

#[test]
fn addresses_that_would_let_nobody_in_are_refused() {
    for from in [
        "laptop.local",
        "localhost",
        "192.0.2.300",
        "192.0.2",
        "fd00::zz",
        "*.example",
        "192.0.2.7%en0",
        "192.0.2.7,laptop.local",
        "*,!laptop.local",
    ] {
        let sys = mac();
        let why = refused(&sys, &access(CARRIER, Some(from)), BINARY);
        assert!(why.contains("looks up no names"), "{from:?}: {why}");
    }
    let mapped = access(CARRIER, Some("::ffff:192.0.2.7"));
    let why = refused(&mac(), &mapped, BINARY);
    assert!(why.contains("only as 192.0.2.7"), "{why}");
}

fn as_sshd_reads_it(line: &str) -> String {
    let rest = line.split_once("command=\"").unwrap().1;
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => out.extend(chars.next()),
            '"' => return out,
            c => out.push(c),
        }
    }
    panic!("the option does not end: {line}");
}

#[test]
fn odd_paths_reach_heimr_in_one_piece() {
    let binary = "/Users/test/Kim's $(touch x) `id` & ;tools/heimr";
    let sys = mac();
    sys.add_file(path(binary), b"heimr");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    let code = authorized::open(&ctx, &access(CARRIER, None), binary).unwrap();
    assert_eq!(code, 0);
    let text = sys.file_text(path(FILE)).unwrap();
    let command = as_sshd_reads_it(text.trim_end());
    for shell in ["/bin/sh", "/bin/zsh"] {
        let words = Command::new(shell)
            .args(["-c", &format!("printf '%s\\n' {command}")])
            .output()
            .unwrap();
        let words = String::from_utf8(words.stdout).unwrap();
        let expected = format!("{binary}\n--repo\n/repo\n--state\n/state.json\nremote\nserve\n");
        assert_eq!(words, expected, "{shell}");
    }
    assert_eq!(authorized::known(&ctx).unwrap()[0].program, binary);
}

#[test]
fn a_path_the_line_cannot_carry_is_refused() {
    for binary in [
        "/opt/a\"b/heimr",
        "/opt/a\\b/heimr",
        "/opt/a\nb/heimr",
        "heimr",
        "/opt/missing/heimr",
    ] {
        let sys = mac();
        if !binary.contains("missing") {
            sys.add_file(path(binary), b"heimr");
        }
        refused(&sys, &access(CARRIER, None), binary);
    }
}

#[test]
fn a_line_somebody_changed_stays_and_is_named() {
    let sys = mac();
    sys.add_file(path(FILE), b"# top\n");
    assert_eq!(opened(&sys, None), 0);
    let changed = sys
        .file_text(path(FILE))
        .unwrap()
        .replace("restrict,", "restrict,pty,");
    sys.add_file(path(FILE), changed.as_bytes());
    let (ctx, _) = load(&sys);
    assert_eq!(authorized::close(&ctx).unwrap(), 1);
    assert_eq!(sys.file_text(path(FILE)).unwrap(), changed);
    let known = authorized::known(&ctx).unwrap();
    assert!(!known[0].there, "it is still known, so doctor reports it");
}

#[test]
fn a_line_that_lost_its_command_is_named_as_an_open_door() {
    if child() {
        for how in ["direct", "remote", "agent"] {
            let sys = mac();
            assert_eq!(opened(&sys, None), 0);
            sys.add_file(path(FILE), format!("# top\n{CARRIER}\n").as_bytes());
            let (ctx, _) = load(&sys);
            println!("<<<");
            match how {
                "direct" => assert_eq!(authorized::close(&ctx).unwrap(), 1),
                "remote" => drop(remote::off(&ctx).unwrap()),
                _ => drop(agent::uninstall(&ctx).unwrap()),
            }
            println!(">>>");
            assert!(sys.exists(path(RECORD)), "{how}");
        }
        return;
    }
    let shown = printed!("a_line_that_lost_its_command_is_named_as_an_open_door");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = "line 2 of ~/.ssh/authorized_keys lets the key for direct requests start anything";
    assert_eq!(flat.matches(named).count(), 3, "{shown}");
}

#[test]
fn switching_remote_control_off_takes_the_line_along() {
    let sys = mac();
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA mine\n");
    assert_eq!(opened(&sys, None), 0);
    sys.add_file(path(INBOX), b"{}");
    let (ctx, _) = load(&sys);
    remote::off(&ctx).unwrap();
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        "ssh-ed25519 AAAA mine\n"
    );
    assert!(!sys.exists(path(RECORD)));
    assert!(!sys.exists(path(INBOX)));
}

#[test]
fn uninstalling_the_agent_takes_the_line_along() {
    let sys = mac();
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA mine\n");
    assert_eq!(opened(&sys, None), 0);
    let (ctx, _) = load(&sys);
    agent::uninstall(&ctx).unwrap();
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        "ssh-ed25519 AAAA mine\n"
    );
}

#[test]
fn doctor_and_status_know_the_line() {
    apart!("doctor_and_status_know_the_line");
    use heimr::doctor::{remote_checks, Level};
    let sys = mac();
    assert_eq!(opened(&sys, Some("192.0.2.7")), 0);
    let found = |level: Level| {
        let (ctx, _) = load(&sys);
        let found = remote_checks(&ctx);
        found
            .into_iter()
            .filter(|f| f.level == level)
            .map(|f| f.text)
            .collect::<Vec<String>>()
            .join("\n")
    };
    assert!(found(Level::Ok).contains("Direct requests over SSH are allowed"));
    sys.set_output(
        "launchctl print-disabled system",
        0,
        "disabled services = {\n\t\"com.openssh.sshd\" => disabled\n}\n",
    );
    assert!(found(Level::Problem).contains("Remote Login is off"));
    sys.remove(path(BINARY)).unwrap();
    assert!(found(Level::Problem).contains("there is no such file"));
    sys.add_file(path(FILE), b"");
    assert!(found(Level::Problem).contains("is missing from ~/.ssh/authorized_keys"));
    sys.remove(path("/remote.json")).unwrap();
    assert!(found(Level::Note).contains("though remote control is off"));
}

#[test]
fn status_shows_where_direct_requests_may_come_from() {
    if child() {
        let sys = mac();
        assert_eq!(opened(&sys, Some("192.0.2.7")), 0);
        let (ctx, _) = load(&sys);
        remote::status(&ctx).unwrap();
        return;
    }
    let shown = printed!("status_shows_where_direct_requests_may_come_from");
    assert!(
        shown.contains("requests over SSH from 192.0.2.7 with heimr direct Ctrl"),
        "{shown}"
    );
}

fn request(command: &str, seq: u64) -> Vec<u8> {
    let now = agent::now();
    serde_json::to_vec(&Request {
        runs: Default::default(),
        heimr: 1,
        machines: vec!["TestMac".into()],
        command: command.into(),
        seq,
        issued: now,
        expires: now + 600,
        at: None,
        new: false,
        areas: Vec::new(),
        no_quit: false,
        by: "Ctrl".into(),
    })
    .unwrap()
}

fn message(request: &[u8], signature: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "heimr": 1,
        "request": String::from_utf8(request.to_vec()).unwrap(),
        "signature": signature,
    }))
    .unwrap()
}

fn signature_fits(sys: &FakeSystem) {
    sys.set_output(
        "/usr/bin/ssh-keygen -Y find-principals -s /tmp/heimr-request.sig -f /tmp/heimr-signers",
        0,
        "key0\n",
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-signers -I key0 -n heimr-request -s /tmp/heimr-request.sig",
        0,
        "Good\n",
    );
}

struct Said {
    code: i32,
    text: String,
    heard: bool,
}

impl Said {
    fn refusal(&self) -> String {
        match Reply::from_bytes(self.text.as_bytes()) {
            Some(Reply::Refused(why) | Reply::Unanswered(why)) => why,
            other => panic!("no refusal: {other:?}"),
        }
    }
}

fn reached_the_agent(said: &Said) -> bool {
    matches!(
        Reply::from_bytes(said.text.as_bytes()),
        Some(Reply::Unanswered(_))
    )
}

fn served(sys: &FakeSystem, message: Option<Vec<u8>>) -> Said {
    served_while(sys, message, &|| {})
}

fn served_while(sys: &FakeSystem, message: Option<Vec<u8>>, meanwhile: &dyn Fn()) -> Said {
    let ctx = Ctx::without_config(
        sys,
        Some("/repo".into()),
        Some("TestMac".into()),
        Some("/state.json".into()),
    )
    .unwrap();
    let mut text = String::new();
    let mut heard = false;
    let mut hear = || {
        heard = true;
        message.clone()
    };
    let mut say = |part: &str| {
        text.push_str(part);
        meanwhile();
        true
    };
    let caller = &mut Caller {
        hear: &mut hear,
        say: &mut say,
    };
    let code = direct::serve(&ctx, caller);
    Said { code, text, heard }
}

fn answers_after_the_kick(sys: &FakeSystem, request: &[u8]) {
    let left = serde_json::json!({
        "digest": remote::digest(&[request]),
        "report": "{\"report\":1}",
        "signature": "SIG",
    });
    sys.set_file_after(KICK, path(OUTBOX), &serde_json::to_vec(&left).unwrap());
}

#[test]
fn a_signed_request_goes_to_the_agent_and_its_report_comes_back() {
    let sys = mac();
    signature_fits(&sys);
    let request = request("plan", 5);
    answers_after_the_kick(&sys, &request);
    let said = served(&sys, Some(message(&request, "SIG")));
    assert_eq!(said.code, 0, "{}", said.text);
    assert_eq!(
        Reply::from_bytes(said.text.as_bytes()),
        Some(Reply::Report {
            report: "{\"report\":1}".into(),
            signature: "SIG".into()
        })
    );
    assert!(sys.called(KICK));
    assert!(!sys.exists(path(INBOX)));
    assert!(!sys.exists(path(OUTBOX)));
    assert!(
        !sys.exists(path("/remote-state.json")),
        "the agent counts the request, not the one at the door"
    );
}

#[test]
fn an_answer_to_another_request_is_not_handed_out() {
    let sys = mac();
    signature_fits(&sys);
    answers_after_the_kick(&sys, b"another request");
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert_eq!(said.code, 1);
    assert!(said.refusal().contains("gave no answer within"));
    assert!(reached_the_agent(&said), "{}", said.text);
}

#[test]
fn a_request_the_agent_took_counts_as_taken_when_no_answer_comes() {
    let request = request("apply", 5);
    let digest = remote::digest(&[&request]);
    let put_off = serde_json::json!({
        "seq": 5,
        "put_off": { "digest": digest, "seq": 5, "command": "apply", "issued": 1 },
    });
    let put_off = serde_json::to_vec(&put_off).unwrap();
    type Change<'a> = &'a dyn Fn(&FakeSystem);
    let cases: [(&str, Change); 3] = [
        ("ended before it answered", &|sys| {
            sys.remove(path(INBOX)).unwrap();
        }),
        ("waits in the repository for its commit", &|sys| {
            sys.remove(path(INBOX)).unwrap();
            sys.add_file(path("/remote-state.json"), &put_off);
        }),
        ("switched off there in the meantime", &|sys| {
            sys.remove(path("/remote.json")).unwrap();
        }),
    ];
    for (why, meanwhile) in cases {
        let sys = mac();
        signature_fits(&sys);
        let sent = Some(message(&request, "SIG"));
        let said = served_while(&sys, sent, &|| meanwhile(&sys));
        assert_eq!(said.code, 1, "{why}");
        assert!(said.refusal().contains(why), "{}", said.text);
        assert!(reached_the_agent(&said), "{}", said.text);
    }
}

#[test]
fn whoever_brings_no_allowed_signature_learns_nothing() {
    let signed = message(&request("plan", 5), "SIG");
    let unsigned = message(&request("plan", 5), "");
    let run_out = grant("manage", Some(agent::now() - 1));
    type Change<'a> = &'a dyn Fn(&FakeSystem);
    let cases: [(&str, Option<Vec<u8>>, Change); 9] = [
        ("wrong key", Some(signed.clone()), &|_| {}),
        ("unsigned", Some(unsigned), &|sys| signature_fits(sys)),
        ("silent", None, &|sys| signature_fits(sys)),
        ("empty", Some(Vec::new()), &|sys| signature_fits(sys)),
        ("noise", Some(vec![0xff; 4096]), &|sys| signature_fits(sys)),
        (
            "extra",
            Some(b"{\"heimr\":1,\"request\":\"\",\"signature\":\"\",\"more\":1}".to_vec()),
            &|sys| signature_fits(sys),
        ),
        ("off", Some(signed.clone()), &|sys| {
            signature_fits(sys);
            sys.remove(path("/remote.json")).unwrap();
        }),
        ("damaged grant", Some(signed.clone()), &|sys| {
            signature_fits(sys);
            sys.add_file(path("/remote.json"), b"{");
        }),
        ("run out", Some(signed), &|sys| {
            signature_fits(sys);
            allow(sys, &run_out);
        }),
    ];
    for (name, message, change) in cases {
        let sys = mac();
        change(&sys);
        let said = served(&sys, message);
        assert_eq!(said.code, 1, "{name}");
        assert_eq!(said.text, "{\"heimr\":1,\"refused\":\"\"}\n", "{name}");
        assert!(!sys.called("launchctl"), "{name}");
        assert!(!sys.exists(path(INBOX)), "{name}");
        assert!(!sys.exists(path(REMOTE_LOG)), "{name}");
        assert!(!sys.exists(path("/remote-state.json")), "{name}");
    }
}

#[test]
fn a_request_taken_before_is_not_handed_over_again() {
    let request = request("plan", 5);
    for place in ["handled", "direct"] {
        let sys = mac();
        signature_fits(&sys);
        let memo = serde_json::json!({ "seq": 5, place: remote::digest(&[&request]) });
        sys.add_file(
            path("/remote-state.json"),
            &serde_json::to_vec(&memo).unwrap(),
        );
        let said = served(&sys, Some(message(&request, "SIG")));
        assert_eq!(said.refusal(), "", "{place}");
        assert!(!sys.called("launchctl"), "{place}");
    }
}

#[test]
fn an_older_signed_request_is_told_why_and_never_reaches_the_agent() {
    let sys = mac();
    signature_fits(&sys);
    sys.add_file(path("/remote-state.json"), b"{\"seq\":9}");
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    let why = said.refusal();
    assert!(why.contains("not higher than"), "{why}");
    assert!(!sys.called("launchctl"));
}

#[test]
fn only_one_direct_request_runs_at_a_time() {
    let sys = mac();
    signature_fits(&sys);
    sys.hold_lock(path("/direct-request.lock"));
    sys.add_file(path(INBOX), b"the first one");
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert!(said.refusal().contains("another direct request is running"));
    assert_eq!(sys.file(path(INBOX)).unwrap(), b"the first one");

    let sys = mac();
    signature_fits(&sys);
    sys.hold_lock(path("/direct-door.lock"));
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert_eq!(said.refusal(), "");
    assert!(!said.heard, "nothing is read while a user is at the door");
}

#[test]
fn what_keeps_the_agent_from_answering_is_said() {
    let off = format!("{CONFIG}\n[automation]\nremote = \"off\"\n");
    let sys = mac_with(&off);
    signature_fits(&sys);
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert!(said.refusal().contains("remote = \"off\""), "{}", said.text);

    let sys = mac();
    signature_fits(&sys);
    sys.add_file(path("/repo/heimr.toml"), b"not toml");
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert!(said.refusal().contains("does not load"), "{}", said.text);

    let sys = mac();
    signature_fits(&sys);
    sys.remove(path(PLIST)).unwrap();
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert!(said.refusal().contains("not installed"), "{}", said.text);

    let sys = mac();
    signature_fits(&sys);
    sys.set_output(KICK, 113, "");
    let said = served(&sys, Some(message(&request("plan", 5), "SIG")));
    assert!(said.refusal().contains("did not start"), "{}", said.text);
    assert!(!reached_the_agent(&said), "{}", said.text);
    assert!(
        !sys.exists(path(INBOX)),
        "a request nobody runs has been removed"
    );
}

#[test]
fn the_door_closes_when_the_other_side_hangs_up() {
    let sys = mac();
    signature_fits(&sys);
    let (ctx, _) = load(&sys);
    let said = message(&request("plan", 5), "SIG");
    let caller = &mut Caller {
        hear: &mut || Some(said.clone()),
        say: &mut |_| false,
    };
    assert_eq!(direct::serve(&ctx, caller), 1);
    assert!(!sys.exists(path(INBOX)));
    assert!(!sys.calls().iter().any(|c| c.starts_with("pause")));
}

struct Dripping;

impl Read for Dripping {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(Duration::from_millis(20));
        buffer[0] = b'x';
        Ok(1)
    }
}

#[test]
fn reading_has_a_size_and_a_time() {
    let full = vec![b'x'; 100];
    let heard = direct::hear(std::io::Cursor::new(full.clone()), 100, 5);
    assert_eq!(heard, Some(full.clone()));
    assert_eq!(direct::hear(std::io::Cursor::new(full), 99, 5), None);
    assert_eq!(direct::hear(std::io::repeat(b'x'), 1000, 5), None);
    let start = Instant::now();
    assert_eq!(direct::hear(Dripping, 1_000_000, 1), None);
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[test]
fn an_old_request_in_the_inbox_is_thrown_away() {
    let sys = mac();
    let now = agent::now();
    let put = |received: u64| {
        let waiting = serde_json::json!({ "received": received, "request": "{}", "signature": "" });
        sys.add_file(path(INBOX), &serde_json::to_vec(&waiting).unwrap());
    };
    let (ctx, _) = load(&sys);
    put(now);
    assert!(direct::waits(&ctx));
    put(now - 3600);
    assert!(!direct::waits(&ctx));
    assert!(!sys.exists(path(INBOX)));
    sys.add_file(path(INBOX), b"rubbish");
    assert!(!direct::waits(&ctx));
}

fn ask() -> Ask {
    Ask {
        at: None,
        command: "doctor",
        new: false,
        areas: Vec::new(),
        no_quit: false,
        runs: Default::default(),
        expires: 3600,
        key: Some("/Users/test/control".into()),
    }
}

fn controller() -> FakeSystem {
    let sys = setup_as("TestMac", CONFIG);
    sys.add_file(path("/direct-key"), b"PRIVATE");
    sys.add_file(path("/Users/test/control"), b"PRIVATE");
    sys.add_file(
        path("/Users/test/control.pub"),
        format!("{SIGNER}\n").as_bytes(),
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/control",
        0,
        "SIG",
    );
    sys
}

fn over_ssh(target: &str) -> String {
    format!("ssh -T -i /direct-key -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes -o IdentityAgent=none -o PreferredAuthentications=publickey -o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes -o PermitLocalCommand=no -o RemoteCommand=none -o ControlMaster=no -o ControlPath=none {target} -- heimr-direct-request")
}

fn sent(sys: &FakeSystem, only: Option<&str>, rollout: Rollout) -> i32 {
    let (ctx, mut state) = load(sys);
    let how = fleet::direct::How {
        wait: 120,
        rollout,
        again: String::new(),
    };
    fleet::direct::ask(&ctx, &mut state, only, ask(), how).unwrap()
}

fn with_macs(names: &[&str]) -> FakeSystem {
    let sys = controller();
    let macs: String = names
        .iter()
        .map(|m| format!("[machine.{m}]\nssh = \"me@{}\"\n\n", m.to_lowercase()))
        .collect();
    sys.add_file(
        path("/repo/heimr.toml"),
        format!("[machine.TestMac]\n\n{macs}").as_bytes(),
    );
    sys
}

fn request_to(sys: &FakeSystem, target: &str) -> Request {
    let message = sys.input_of(&over_ssh(target)).unwrap();
    let message: serde_json::Value = serde_json::from_slice(&message).unwrap();
    serde_json::from_str(message["request"].as_str().unwrap()).unwrap()
}

fn signatures(sys: &FakeSystem) -> usize {
    let calls = sys.calls();
    calls.iter().filter(|c| c.contains("-Y sign")).count()
}

#[test]
fn with_a_limit_of_failures_each_group_gets_a_request_of_its_own() {
    let sys = with_macs(&["B", "C", "D", "E", "F"]);
    let rollout = Rollout {
        parallel: 2,
        max_failures: Some(3),
        ..Default::default()
    };
    assert_eq!(sent(&sys, None, rollout), 1);
    let (first, second) = (request_to(&sys, "me@b"), request_to(&sys, "me@d"));
    assert_eq!(first.machines, ["B", "C"]);
    assert_eq!(second.machines, ["D", "E"]);
    assert_eq!(request_to(&sys, "me@e"), second);
    assert!(second.seq > first.seq);
    assert!(!sys.called(&over_ssh("me@f")));
    assert_eq!(signatures(&sys), 2, "nothing is signed for F");
}

#[test]
fn answers_stay_when_a_later_request_cannot_be_signed() {
    if child() {
        let sys = controller();
        sys.set_outputs_in_order(
            "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/control",
            &[(0, b"SIG".to_vec()), (255, Vec::new())],
        );
        let rollout = Rollout {
            parallel: 1,
            max_failures: Some(5),
            ..Default::default()
        };
        assert_eq!(sent(&sys, None, rollout), 1);
        assert!(sys.called(&over_ssh("me@b")));
        assert!(!sys.called(&over_ssh("me@c")));
        return;
    }
    let shown = printed!("answers_stay_when_a_later_request_cannot_be_signed");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("C received no request, because heimr could not sign one"),
        "{shown}"
    );
    assert!(flat.contains("2 of 2 machines"), "{shown}");
    assert!(flat.contains("--machines B\" sends"), "{shown}");
}

#[test]
fn a_request_lives_until_the_last_mac_has_had_its_time() {
    let sys = with_macs(&["B", "C", "D", "E", "F"]);
    let rollout = Rollout {
        parallel: 2,
        ..Default::default()
    };
    assert_eq!(sent(&sys, None, rollout), 1);
    let request = request_to(&sys, "me@f");
    assert_eq!(request.machines.len(), 5);
    assert_eq!(request.expires - request.issued, 3 * 120 + 600);
    assert_eq!(signatures(&sys), 1);

    let (ctx, mut state) = load(&sys);
    let how = fleet::direct::How {
        wait: u64::MAX,
        rollout,
        again: String::new(),
    };
    fleet::direct::ask(&ctx, &mut state, Some("B"), ask(), how).unwrap();
    let request = request_to(&sys, "me@b");
    assert_eq!(request.expires - request.issued, remote::MAX_LIFETIME);
}

#[test]
fn a_flood_of_words_from_the_other_side_is_cut() {
    if child() {
        let sys = controller();
        let flood = format!("\u{1b}[2J{}\n", "A".repeat(200_000));
        sys.set_output_full(&over_ssh("me@b"), 255, "", &flood);
        sent(&sys, Some("B"), Rollout::default());
        return;
    }
    let shown = printed!("a_flood_of_words_from_the_other_side_is_cut");
    assert!(shown.contains("unreachable:"), "{shown}");
    assert!(shown.matches('A').count() < 400, "{}", shown.len());
}

#[test]
fn several_macs_share_one_signed_request() {
    let sys = controller();
    assert_eq!(sent(&sys, None, Rollout::default()), 1);
    let signed: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.contains("-Y sign"))
        .collect();
    assert_eq!(signed.len(), 1, "{signed:?}");
    let to_b = sys.input_of(&over_ssh("me@b")).unwrap();
    assert_eq!(sys.input_of(&over_ssh("me@c")).unwrap(), to_b);
    let message: serde_json::Value = serde_json::from_slice(&to_b).unwrap();
    let request: Request = serde_json::from_str(message["request"].as_str().unwrap()).unwrap();
    assert_eq!(request.machines, ["B", "C"]);
    assert_eq!(request.expires - request.issued, 720);
    assert!(
        !sys.calls().iter().any(|c| c.contains("push")),
        "a direct request leaves the repository unchanged"
    );
}

#[test]
fn a_mac_that_gives_no_answer_is_named_with_the_ordinary_way() {
    if child() {
        let sys = controller();
        sys.hang(&over_ssh("me@b"));
        sys.set_output(&over_ssh("me@b"), 0, "");
        sys.set_output_full(
            &over_ssh("me@c"),
            255,
            "",
            "me@c: Permission denied (publickey).\n",
        );
        sent(&sys, None, Rollout::default());
        return;
    }
    let shown = printed!("a_mac_that_gives_no_answer_is_named_with_the_ordinary_way");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("no answer within 120 s"), "{shown}");
    assert!(
        flat.contains("does not take the key for direct requests"),
        "{shown}"
    );
    assert!(flat.contains("heimr fleet doctor --machines"), "{shown}");
    assert!(flat.contains("Problems on 2 of 2 machines"), "{shown}");
}

#[test]
fn a_mac_that_may_wait_for_filevault_is_not_only_sent_to_fleet_add() {
    if child() {
        let sys = controller();
        let refused = "Permission denied (publickey,password,keyboard-interactive).\n";
        let locked = format!("This system is locked. To unlock it, use a local\n{refused}");
        sys.set_output_full(&over_ssh("me@b"), 255, "", &locked);
        sys.set_output_full(&over_ssh("me@c"), 255, "", refused);
        sent(&sys, None, Rollout::default());
        return;
    }
    let shown = printed!("a_mac_that_may_wait_for_filevault_is_not_only_sent_to_fleet_add");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("it waits for its FileVault password; heimr fleet unlock opens it"),
        "{shown}"
    );
    assert_eq!(flat.matches("does not take the key").count(), 1, "{shown}");
    assert!(
        flat.contains("a Mac that waits for its FileVault password gives the same answer, and heimr fleet unlock opens it"),
        "{shown}"
    );
}

#[test]
fn a_mac_that_gets_too_many_keys_is_told_so_with_direct_as_well() {
    if child() {
        let sys = controller();
        let said = super::fleet::TOO_MANY;
        sys.set_output_full(&over_ssh("me@c"), 255, "", said);
        sent(&sys, Some("C"), Rollout::default());
        return;
    }
    let shown = printed!("a_mac_that_gets_too_many_keys_is_told_so_with_direct_as_well");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(super::fleet::TOO_MANY_WHY), "{shown}");
}

#[test]
fn an_answer_nobody_signed_does_not_count() {
    for (name, reply) in [
        ("a shell", "Welcome to B\n".to_string()),
        ("a plain refusal", "{\"heimr\":1,\"refused\":\"\"}\n".into()),
        ("a made-up report", "{\"heimr\":1,\"report\":\"{\\\"machine\\\":\\\"B\\\",\\\"ok\\\":true}\",\"signature\":\"SIG\"}".into()),
        ("another format", "{\"heimr\":2}".into()),
        ("half an answer", "{\"heimr\":1,\"report\":\"{}\"}".into()),
    ] {
        let sys = controller();
        sys.set_output(&over_ssh("me@b"), 0, reply);
        assert_eq!(sent(&sys, Some("B"), Rollout::default()), 1, "{name}");
        assert!(
            sys.file_text(path("/fleet.json")).is_none_or(|t| !t.contains("\"B\"")),
            "{name} leaves no trace in what this Mac knows of B"
        );
    }
}

#[test]
fn without_a_key_of_its_own_nothing_is_signed_or_sent() {
    let sys = controller();
    sys.remove(path("/direct-key")).unwrap();
    assert_eq!(sent(&sys, None, Rollout::default()), 1);
    assert!(!sys.called("ssh "));
    assert!(!sys.calls().iter().any(|c| c.contains("-Y sign")));
}

#[test]
fn a_failed_canary_keeps_the_request_from_the_others() {
    let sys = controller();
    let rollout = Rollout {
        canary: 1,
        ..Default::default()
    };
    assert_eq!(sent(&sys, None, rollout), 1);
    assert!(sys.called(&over_ssh("me@b")));
    assert!(!sys.called(&over_ssh("me@c")));
    assert_eq!(request_to(&sys, "me@b").machines, ["B"]);
    assert_eq!(signatures(&sys), 1);
}

#[test]
fn the_ordinary_way_names_the_same_request_and_only_macs_that_got_it() {
    if child() {
        let sys = controller();
        let (ctx, mut state) = load(&sys);
        let how = fleet::direct::How {
            wait: 120,
            rollout: Rollout {
                canary: 1,
                ..Default::default()
            },
            again: " --areas dock --new".into(),
        };
        fleet::direct::ask(&ctx, &mut state, None, ask(), how).unwrap();
        return;
    }
    let shown = printed!("the_ordinary_way_names_the_same_request_and_only_macs_that_got_it");
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("fleet doctor --machines B --areas dock --new"),
        "{shown}"
    );
}

#[test]
fn a_target_that_looks_like_an_option_is_not_used() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.B]\nssh = \"-oProxyCommand=x\"\n",
    );
    sys.add_file(path("/direct-key"), b"PRIVATE");
    assert_eq!(sent(&sys, Some("B"), Rollout::default()), 1);
    assert!(!sys.called("ssh "));
}

#[test]
fn the_key_for_direct_requests_is_made_once_and_kept_out_of_backups() {
    let sys = setup_as("TestMac", CONFIG);
    sys.set_output(
        "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr direct TestMac -f /direct-key",
        0,
        "",
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -y -f /direct-key",
        0,
        format!("{CARRIER}\n"),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(direct::key_path(&ctx), PathBuf::from("/direct-key"));
    assert_eq!(direct::public_key(&ctx).unwrap(), CARRIER);
    assert!(sys.called("/usr/bin/tmutil addexclusion /direct-key"));
    sys.add_file(path("/direct-key"), b"PRIVATE");
    let before = sys.calls().len();
    direct::public_key(&ctx).unwrap();
    assert!(!sys.calls()[before..]
        .iter()
        .any(|c| c.contains("-t ed25519")));
}

#[test]
fn a_line_that_stands_there_twice_goes_from_both_places() {
    let sys = mac();
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA mine\n");
    assert_eq!(opened(&sys, None), 0);
    let twice = format!("{}{}\n", sys.file_text(path(FILE)).unwrap(), line(""));
    sys.add_file(path(FILE), twice.as_bytes());
    let (ctx, _) = load(&sys);
    assert_eq!(authorized::close(&ctx).unwrap(), 0);
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        "ssh-ed25519 AAAA mine\n"
    );
}

#[test]
fn a_line_that_could_not_be_removed_goes_with_the_next_try() {
    let sys = mac();
    assert_eq!(opened(&sys, None), 0);
    let (ctx, _) = load(&sys);
    sys.fail_once(&format!("write {FILE}"));
    assert!(authorized::close(&ctx).is_err());
    assert!(sys.file_text(path(FILE)).unwrap().contains(CARRIER));
    assert_eq!(authorized::close(&ctx).unwrap(), 0);
    assert_eq!(sys.file_text(path(FILE)).unwrap(), "");
}

#[test]
fn no_line_is_left_that_heimr_does_not_remember() {
    let sys = mac();
    sys.fail_once("write /remote-direct.tmp");
    sys.set_answers(&["y"]);
    let (ctx, _) = load(&sys);
    assert!(authorized::open(&ctx, &access(CARRIER, None), BINARY).is_err());
    remote::off(&ctx).unwrap();
    let left = sys.file_text(path(FILE)).unwrap_or_default();
    assert!(!left.contains(CARRIER), "{left}");
}

#[test]
fn a_line_under_a_new_name_goes_even_when_the_rename_broke_off() {
    let sys = mac();
    assert_eq!(opened(&sys, None), 0);
    let (ctx, _) = load(&sys);
    let renamed = authorized::renamed(&ctx, ("TestMac", "Air")).unwrap();
    sys.fail_once(&format!("write {FILE}"));
    assert!(authorized::put_renamed(&ctx, &renamed).is_err());
    let moved = line_named("Air");
    sys.add_file(path(FILE), format!("{moved}\n").as_bytes());
    assert_eq!(authorized::close(&ctx).unwrap(), 0);
    assert_eq!(sys.file_text(path(FILE)).unwrap(), "");
}

#[test]
fn switching_off_takes_the_line_of_an_earlier_setup_along() {
    let sys = mac();
    let old = Ctx::load(
        &sys,
        Some("/repo".into()),
        Some("TestMac".into()),
        Some("/state-old.json".into()),
    )
    .unwrap();
    let earlier = serde_json::to_vec(&grant("manage", None)).unwrap();
    sys.add_file(path("/remote-old.json"), &earlier);
    let job = sys.file_text(path(PLIST)).unwrap();
    let job = job.replace("/state.json", "/state-old.json");
    sys.add_file(path(PLIST), job.as_bytes());
    sys.add_file(path(FILE), b"ssh-ed25519 AAAA mine\n");
    sys.set_answers(&["y"]);
    let key = access(CARRIER, None);
    assert_eq!(authorized::open(&old, &key, BINARY).unwrap(), 0);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    assert!(!sys.exists(path("/remote-old.json")));
    assert_eq!(
        sys.file_text(path(FILE)).unwrap(),
        "ssh-ed25519 AAAA mine\n"
    );
}

#[test]
fn a_signed_report_counts_only_with_the_answer_to_this_very_request() {
    let sys = controller();
    sys.set_output(
        "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-report-signers -I report -n heimr-report -s /tmp/heimr-report.sig",
        0,
        "Good\n",
    );
    let (ctx, _) = load(&sys);
    let print = remote::fingerprint(&remote::parse_key(SIGNER).unwrap());
    remote::trust(&ctx, "B", &print).unwrap();
    let letter = direct::write(&ctx, &["B".into()], &ask(), None).unwrap();
    let answered = |digest: &str| {
        let report = agent::Report {
            machine: "B".into(),
            at: agent::now(),
            key: Some(SIGNER.into()),
            answer: Some(agent::Answer {
                seq: letter.sent.req.seq,
                digest: Some(digest.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let reply = Reply::Report {
            report: serde_json::to_string(&report).unwrap(),
            signature: "SIG".into(),
        };
        direct::read(&ctx, "B", &letter, &reply)
    };
    assert!(answered(&letter.sent.digest).is_ok());
    let why = answered(&remote::digest(&[b"another request"])).unwrap_err();
    assert_eq!(why, "its report does not answer this request");
}

#[test]
fn the_line_names_the_mac_only_when_its_computer_name_is_another() {
    let sys = mac();
    sys.add_file(path(FILE), b"");
    let other = Ctx::load(
        &sys,
        Some("/repo".into()),
        Some("B".into()),
        Some("/state.json".into()),
    )
    .unwrap();
    sys.set_answers(&["y"]);
    let key = access(CARRIER, None);
    assert_eq!(authorized::open(&other, &key, BINARY).unwrap(), 0);
    let written = || sys.file_text(path(FILE)).unwrap();
    assert_eq!(written(), format!("{}\n", line_named("B")));
    let renamed = authorized::renamed(&other, ("B", "TestMac")).unwrap();
    assert_eq!(renamed.lines, 1);
    authorized::put_renamed(&other, &renamed).unwrap();
    assert_eq!(written(), format!("{}\n", line("")));
    let renamed = authorized::renamed(&other, ("TestMac", "Air")).unwrap();
    authorized::put_renamed(&other, &renamed).unwrap();
    assert_eq!(written(), format!("{}\n", line_named("Air")));
    assert_eq!(opened(&sys, None), 0);
    assert_eq!(written(), format!("{}\n", line("")));
}
