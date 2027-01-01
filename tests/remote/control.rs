use crate::support::desk::Desk;
use crate::support::{child, dict, load, printed, setup_as, ONLY_PACKAGES};
use heimr::agent::{self, Policy};
use heimr::commands::{self, ApplyOptions};
use heimr::ctx::Ctx;
use heimr::doctor::Checks;
use heimr::fake::FakeSystem;
use heimr::remote::{self, Ask, Grant, Incoming, Memo, Mode};
use heimr::rollout::Rollout;
use heimr::system::System;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

pub(super) const PROBE: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota probe@test";

pub(super) const PROBE_PRINT: &str = "SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98";

pub(super) const TIP: &str = "1111111111111111111111111111111111111111";

pub(super) const AT: &str = "2222222222222222222222222222222222222222";

pub(super) const SIG: &[u8] =
    b"-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";

pub(super) const BASE: &str =
    "[machine.TestMac]\n\n[machine.Ctrl]\n\n[defaults.\"dev.test\"]\na = 1\n";

pub(super) fn grant(mode: &str) -> Grant {
    Grant {
        mode: mode.into(),
        keys: vec![PROBE.into()],
        areas: Vec::new(),
        until: None,
        poll: 0,
        granted: 0,
    }
}

pub(super) fn write_grant(sys: &FakeSystem, g: &Grant) {
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(g).unwrap(),
    );
    if !sys.exists(Path::new("/remote-state.json")) {
        sys.add_file(Path::new("/remote-state.json"), b"{}");
    }
}

pub(super) fn git(args: &str) -> String {
    format!("git -C /repo {args}")
}

pub(super) fn follows(sys: &FakeSystem, url: impl Into<Vec<u8>>) {
    let url = url.into();
    sys.set_output(&git("config --get remote.origin.url"), 0, url.clone());
    sys.set_output(&git("remote get-url origin"), 0, url);
}

fn on_branch(sys: &FakeSystem) {
    sys.set_output(&git("symbolic-ref --short -q HEAD"), 0, "main\n");
    sys.set_output(&git("config --get branch.main.remote"), 0, "origin\n");
}

fn fetch_cmd(branch: &str) -> String {
    git(&format!(
        "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/{branch}:refs/heimr/{branch}"
    ))
}

fn branch_tip(sys: &FakeSystem, branch: &str, commit: &str) {
    sys.set_output(&fetch_cmd(branch), 0, "");
    sys.set_output(
        &git(&format!(
            "rev-parse --verify --quiet refs/heimr/{branch}^{{commit}}"
        )),
        0,
        format!("{commit}\n"),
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

fn looked_at_reports(sys: &FakeSystem) -> bool {
    sys.calls().iter().any(|c| c.contains("heimr/reports"))
}

pub(super) fn no_branch(sys: &FakeSystem, branch: &str) {
    sys.set_output_full(
        &fetch_cmd(branch),
        128,
        "",
        &format!("fatal: couldn't find remote ref {branch}\n"),
    );
}

pub(super) fn blob(sys: &FakeSystem, commit: &str, path: &str, bytes: &[u8]) {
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

pub(super) fn signature_ok(sys: &FakeSystem) {
    sys.set_output(
        "/usr/bin/ssh-keygen -Y find-principals -s /tmp/heimr-request.sig -f /tmp/heimr-signers",
        0,
        "key0\n",
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-signers -I key0 -n heimr-request -s /tmp/heimr-request.sig",
        0,
        "Good \"heimr-request\" signature for key0\n",
    );
}

pub(super) struct Window {
    pub(super) issued: u64,
    pub(super) expires: u64,
}

pub(super) fn request_with(
    machines: &[&str],
    command: &str,
    seq: u64,
    at: Option<&str>,
    valid: Window,
) -> Vec<u8> {
    let Window { issued, expires } = valid;
    let r = remote::Request {
        runs: Default::default(),
        heimr: 1,
        machines: machines.iter().map(|m| m.to_string()).collect(),
        command: command.into(),
        seq,
        issued,
        expires,
        at: at.map(String::from),
        new: false,
        areas: Vec::new(),
        no_quit: false,
        by: "Ctrl".into(),
    };
    let mut v = serde_json::to_vec_pretty(&r).unwrap();
    v.push(b'\n');
    v
}

pub(super) fn fresh(command: &str, seq: u64, at: Option<&str>) -> Vec<u8> {
    let now = agent::now();
    request_with(
        &["TestMac"],
        command,
        seq,
        at,
        Window {
            issued: now,
            expires: now + 3600,
        },
    )
}

pub(super) fn waiting(sys: &FakeSystem, payload: &[u8], signed: bool) {
    on_branch(sys);
    branch_tip(sys, "requests", TIP);
    blob(sys, TIP, "requests/TestMac.json", payload);
    blob(sys, TIP, "requests/TestMac.json.sig", SIG);
    if signed {
        signature_ok(sys);
    }
}

pub(super) fn reason(incoming: Option<Incoming>) -> String {
    match incoming {
        Some(Incoming::Refused { reason, .. }) => reason,
        Some(Incoming::Accepted { req, .. }) => panic!("accepted {req:?}"),
        None => panic!("nothing picked up"),
    }
}

#[test]
fn the_fingerprint_is_the_one_ssh_keygen_shows() {
    let key = remote::parse_key(PROBE).unwrap();
    assert_eq!(remote::fingerprint(&key), PROBE_PRINT);
    assert_eq!(remote::describe(&key), format!("probe@test {PROBE_PRINT}"));
}

#[test]
fn a_damaged_or_foreign_key_line_is_refused() {
    let swapped = PROBE.replacen("ssh-ed25519", "ssh-rsa", 1);
    assert!(remote::parse_key(&swapped).is_err());
    assert!(remote::parse_key("ssh-ed25519 not-base64!").is_err());
    assert!(remote::parse_key("hello world").is_err());
    assert!(remote::parse_key("").is_err());
}

#[test]
fn a_key_that_was_cut_off_is_refused() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let blob = PROBE.split(' ').nth(1).unwrap();
    for length in [25, 50, blob.len() - 4, blob.len() - 1] {
        let cut = format!("ssh-ed25519 {} probe@test", &blob[..length]);
        let err = remote::read_key(&ctx, &cut).unwrap_err();
        assert!(
            format!("{err:#}").contains("whole line of the .pub file"),
            "{err:#}"
        );
    }
    let ecdsa = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEEhPALLpGlRXSbuR9iGYf3T8SvO29Hdt3R+wSs44bdoxCxkCEQTiS5n55hNavKmTP0N7sOgPPz2NEHcVPPgo5Q=";
    assert_eq!(remote::read_key(&ctx, ecdsa).unwrap(), ecdsa);
    let curve_only = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTY=";
    assert!(remote::read_key(&ctx, curve_only).is_err());
}

#[test]
fn a_private_key_is_never_taken() {
    let sys = setup_as("TestMac", BASE);
    sys.add_file(
        Path::new("/Users/test/.ssh/control"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    sys.add_file(
        Path::new("/Users/test/.ssh/control.pub"),
        format!("{PROBE}\n").as_bytes(),
    );
    let (ctx, _) = load(&sys);
    let err = remote::read_key(&ctx, "~/.ssh/control").unwrap_err();
    assert!(format!("{err:#}").contains(".pub"), "{err:#}");
    assert_eq!(remote::read_key(&ctx, "~/.ssh/control.pub").unwrap(), PROBE);
    assert_eq!(remote::read_key(&ctx, PROBE).unwrap(), PROBE);
}

#[test]
fn durations_read_the_way_people_write_them() {
    assert_eq!(remote::parse_duration("90s").unwrap(), 90);
    assert_eq!(remote::parse_duration("30m").unwrap(), 1800);
    assert_eq!(remote::parse_duration("8h").unwrap(), 8 * 3600);
    assert_eq!(remote::parse_duration("2d").unwrap(), 2 * 86400);
    for wrong in ["", "5", "h", "0m", "5w", "-3h", "2 h"] {
        assert!(remote::parse_duration(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn machine_names_become_safe_file_names() {
    assert_eq!(remote::slot("Studio"), "Studio");
    assert_eq!(remote::slot("Kim's Air"), "Kim%27s Air");
    assert_eq!(remote::slot(".hidden"), "%2Ehidden");
    assert_eq!(remote::slot("a/b"), "a%2Fb");
    assert_eq!(remote::slot("Zoë"), "Zo%C3%AB");
    assert_eq!(
        remote::request_path("a/b"),
        "requests/a%2Fb.json".to_string()
    );
}

#[test]
fn the_repository_can_lower_the_mode_but_never_raise_it() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nremote = \"read\"\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(remote::effective(&ctx, Some(&grant("manage"))), Mode::Read);
    assert_eq!(remote::effective(&ctx, None), Mode::Off);
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nremote = \"manage\"\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(remote::effective(&ctx, Some(&grant("read"))), Mode::Read);
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nremote = \"of\"\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(remote::effective(&ctx, Some(&grant("manage"))), Mode::Off);
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let mut ran_out = grant("settings");
    ran_out.until = Some(agent::now() - 1);
    assert_eq!(remote::effective(&ctx, Some(&ran_out)), Mode::Off);
}

#[test]
fn a_grant_with_areas_outside_its_mode_is_refused() {
    for (mode, areas) in [
        ("read", vec!["dock"]),
        ("settings", vec!["packages"]),
        ("manage", vec!["sudo"]),
        ("off", vec![]),
        ("everything", vec![]),
    ] {
        let sys = setup_as("TestMac", BASE);
        let mut g = grant(mode);
        g.areas = areas.iter().map(|a| a.to_string()).collect();
        write_grant(&sys, &g);
        let (ctx, _) = load(&sys);
        assert!(remote::load_grant(&ctx).is_err(), "{mode} {areas:?}");
    }
    let sys = setup_as("TestMac", BASE);
    let mut g = grant("manage");
    g.areas = vec!["packages".into(), "dock".into()];
    write_grant(&sys, &g);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::load_grant(&ctx).unwrap(), Some(g));
}

#[test]
fn a_signed_request_for_this_mac_is_taken_once() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("plan", 7, None), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    match got {
        Some(Incoming::Accepted { req, signer, .. }) => {
            assert_eq!(req.command, "plan");
            assert_eq!(signer, format!("probe@test {PROBE_PRINT}"));
        }
        _ => panic!("the request was not accepted"),
    }
    assert_eq!(memo.seq, 7);
    assert_eq!(memo.requests.as_deref(), Some(TIP));
    let again = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(again.is_none(), "the same request is never taken twice");
    assert!(!sys.exists(Path::new("/tmp/heimr-signers")));
    assert!(!sys.exists(Path::new("/tmp/heimr-request.sig")));
}

#[test]
fn the_signature_covers_exactly_the_request_bytes() {
    let sys = setup_as("TestMac", BASE);
    let payload = fresh("plan", 8, None);
    waiting(&sys, &payload, true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert_eq!(
        sys.input_of("/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-signers -I key0 -n heimr-request -s /tmp/heimr-request.sig"),
        Some(payload)
    );
    let signers = sys
        .calls()
        .iter()
        .any(|c| c.starts_with("/usr/bin/ssh-keygen -Y find-principals"));
    assert!(signers);
}

#[test]
fn a_request_signed_by_another_key_is_refused() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("apply", 9, Some(AT)), false);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("manage"), Mode::Manage, &mut memo).unwrap();
    assert!(reason(got).contains("not signed by a key this Mac allows"));
    assert_eq!(memo.seq, 0, "an unsigned request does not move the counter");
}

#[test]
fn an_older_request_is_refused_with_its_reason() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("plan", 5, None), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo {
        seq: 6,
        ..Default::default()
    };
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    let why = reason(got);
    assert!(
        why.contains("not higher than that of the last request this Mac took (6)"),
        "{why}"
    );
    assert!(why.contains("(Ctrl) is behind"), "{why}");
    assert_eq!(memo.seq, 6);
    let log = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/remote.log"))
        .unwrap();
    assert!(log.contains("refused request 5"), "{log}");
    let again = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(again.is_none(), "the same request is answered once");
}

#[test]
fn a_request_after_one_from_a_clock_ahead_is_told_when_a_new_one_works() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let mut take = |seq: u64| {
        waiting(&sys, &fresh("plan", seq, None), true);
        remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap()
    };
    let now = agent::now();
    assert!(matches!(
        take((now + 240) * 1000),
        Some(Incoming::Accepted { .. })
    ));
    let why = reason(take(now * 1000));
    assert!(why.contains("a Mac whose clock is ahead"), "{why}");
    assert!(why.contains(&agent::local_time(now + 300)), "{why}");
    assert!(!why.contains("(Ctrl)"), "{why}");
}

#[test]
fn a_request_overtaken_by_another_is_told_to_try_again() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let mut memo = Memo {
        seq: 6,
        ..Default::default()
    };
    waiting(&sys, &fresh("plan", 5, None), true);
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    let why = reason(got);
    assert!(why.contains("another request came first"), "{why}");
    assert!(why.contains("send a new request"), "{why}");
}

#[test]
fn requests_outside_their_time_or_target_are_refused() {
    let now = agent::now();
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (
            request_with(
                &["TestMac"],
                "plan",
                10,
                None,
                Window {
                    issued: now - 7200,
                    expires: now - 3600,
                },
            ),
            "expired",
        ),
        (
            request_with(
                &["TestMac"],
                "plan",
                10,
                None,
                Window {
                    issued: now + 3600,
                    expires: now + 7200,
                },
            ),
            "in the future",
        ),
        (
            request_with(
                &["TestMac"],
                "plan",
                10,
                None,
                Window {
                    issued: now,
                    expires: now + 8 * 86400,
                },
            ),
            "more than",
        ),
        (
            request_with(
                &["TestMac"],
                "shell",
                10,
                None,
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "not a request heimr knows",
        ),
        (
            request_with(
                &["TestMac"],
                "apply",
                10,
                None,
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "names no commit",
        ),
        (
            request_with(
                &["TestMac"],
                "apply",
                10,
                Some("abc"),
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "not a full commit id",
        ),
    ];
    for (payload, expected) in cases {
        let sys = setup_as("TestMac", BASE);
        waiting(&sys, &payload, true);
        let (ctx, _) = load(&sys);
        let mut memo = Memo::default();
        let got = remote::pick_up(&ctx, &grant("manage"), Mode::Manage, &mut memo).unwrap();
        let why = reason(got);
        assert!(why.contains(expected), "{expected}: {why}");
        assert_eq!(
            memo.seq, 10,
            "{expected}: a signed request counts as seen even when it is refused"
        );
        let again = remote::pick_up(&ctx, &grant("manage"), Mode::Manage, &mut memo).unwrap();
        assert!(
            again.is_none(),
            "{expected}: the same request is judged only once"
        );
    }
}

#[test]
fn a_request_meant_for_another_mac_does_not_move_this_macs_counter() {
    let now = agent::now();
    let payload = request_with(
        &["Other"],
        "plan",
        10,
        None,
        Window {
            issued: now,
            expires: now + 3600,
        },
    );
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &payload, true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("manage"), Mode::Manage, &mut memo).unwrap();
    assert!(reason(got).contains("meant for Other"));
    assert_eq!(
        memo.seq, 0,
        "a request for another Mac must not raise this Mac's counter, or an earlier genuine request would be refused as late"
    );
}

#[test]
fn a_request_signed_before_the_grant_is_refused() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("plan", 11, None), true);
    let (ctx, _) = load(&sys);
    let mut g = grant("read");
    g.granted = agent::now() + 3600;
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &g, Mode::Read, &mut memo).unwrap();
    let why = reason(got);
    assert!(why.contains("signed before this Mac allowed"), "{why}");
    assert_eq!(memo.seq, 11);
}

#[test]
fn a_request_beyond_the_mode_is_refused() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("apply", 11, Some(AT)), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    let why = reason(got);
    assert!(
        why.contains("allows mode read, and apply needs settings"),
        "{why}"
    );
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("upgrade", 12, Some(AT)), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("settings"), Mode::Settings, &mut memo).unwrap();
    assert!(reason(got).contains("upgrade needs manage"));
}

#[test]
fn a_request_for_an_area_never_applied_remotely_is_refused() {
    for (seq, area) in [(14, "sudo"), (15, "nonsense")] {
        let now = agent::now();
        let r = remote::Request {
            runs: Default::default(),
            heimr: 1,
            machines: vec!["TestMac".into()],
            command: "apply".into(),
            seq,
            issued: now,
            expires: now + 3600,
            at: Some(AT.into()),
            new: false,
            areas: vec![area.into()],
            no_quit: false,
            by: "Ctrl".into(),
        };
        let mut payload = serde_json::to_vec_pretty(&r).unwrap();
        payload.push(b'\n');
        let sys = setup_as("TestMac", BASE);
        waiting(&sys, &payload, true);
        let (ctx, _) = load(&sys);
        let mut memo = Memo::default();
        let got = remote::pick_up(&ctx, &grant("manage"), Mode::Manage, &mut memo).unwrap();
        let why = reason(got);
        assert!(
            why.contains(&format!("{area:?} is not an area heimr applies remotely")),
            "{why}"
        );
    }
}

#[test]
fn a_newer_request_format_asks_for_an_update() {
    let sys = setup_as("TestMac", BASE);
    let now = agent::now();
    let payload = format!(
        "{{\"heimr\": 2, \"machines\": [\"TestMac\"], \"command\": \"plan\", \"seq\": 13, \"issued\": {now}, \"expires\": {}, \"color\": \"blue\"}}\n",
        now + 3600
    );
    waiting(&sys, payload.as_bytes(), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("update heimr here"));
}

pub(super) fn ground(policy: &Policy, may_apply: bool) -> remote::Ground<'_> {
    remote::Ground {
        policy,
        trusted: true,
        signed: true,
        unfinished: None,
        may_apply,
        rows: None,
    }
}

fn accepted(command: &str, at: Option<&str>, new: bool, areas: &[&str]) -> Incoming {
    let now = agent::now();
    Incoming::Accepted {
        req: remote::Request {
            runs: Default::default(),
            heimr: 1,
            machines: vec!["TestMac".into()],
            command: command.into(),
            seq: 20,
            issued: now,
            expires: now + 3600,
            at: at.map(String::from),
            new,
            areas: areas.iter().map(|a| a.to_string()).collect(),
            no_quit: false,
            by: "Ctrl".into(),
        },
        signer: "probe@test".into(),
        digest: "d".into(),
    }
}

fn apply_mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("a", Value::Integer(5.into()))]),
    );
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    sys
}

#[test]
fn apply_writes_what_the_repo_changed_at_the_planned_commit() {
    let sys = apply_mac(BASE);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    assert_eq!(a.applied.len(), 1, "{a:?}");
    assert!(sys.called("defaults write dev.test a -int 1"));
    let (runs, _) = heimr::journal::runs(&ctx);
    assert_eq!(runs[0].run.by.words(), "another Mac (Ctrl)");
    let undo = commands::UndoOptions::default().yes(true);
    commands::undo(&ctx, &mut state, None, None, undo).unwrap();
    assert!(sys.called("defaults write dev.test a -int 5"));
}

#[test]
fn apply_refuses_another_commit_and_a_plan_only_run() {
    let sys = apply_mac(BASE);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let policy = Policy::default();
    let other = "3333333333333333333333333333333333333333";
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(other), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "refused");
    assert!(a.reason.unwrap().contains("this Mac is at 22222222"));
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, false)),
    );
    assert_eq!(a.outcome, "refused");
    assert!(a.reason.unwrap().contains("--no-apply"));
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(
            Mode::Settings,
            &grant("settings"),
            &remote::Ground {
                policy: &policy,
                trusted: true,
                signed: true,
                unfinished: Some(&agent::Unfinished::Files(vec!["heimr.toml".to_string()])),
                may_apply: true,
                rows: None,
            },
        ),
    );
    assert!(a
        .reason
        .unwrap()
        .contains("uncommitted changes: heimr.toml"));
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn a_tap_that_comes_along_is_not_left_for_another_apply() {
    let sys = apply_mac("[machine.TestMac]\n\n[manage]\ndefaults = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[packages]\ntaps = [\"me/mac\", \"other/tap\"]\ncasks = [\"me/mac/nova\"]\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        "{\"formulae\":[],\"casks\":[]}",
    );
    sys.set_output("brew tap", 0, "");
    let (ctx, mut state) = load(&sys);
    state.set("packages/cask/me/mac/nova", "<absent>".into());
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(
            Mode::Manage,
            &grant("manage"),
            &ground(&Policy::default(), true),
        ),
    );
    assert_eq!(a.left, ["new, fleet apply --new takes it: tap other/tap"]);
    let brewfile = sys
        .removed_text(Path::new("/tmp/heimr-Brewfile"))
        .expect("brewfile");
    assert!(brewfile.contains("tap \"me/mac\""), "{brewfile}");
}

#[test]
fn apply_leaves_a_change_made_on_this_mac_alone() {
    let sys = apply_mac(BASE);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:3".into());
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), true, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "done");
    assert!(
        a.left
            .iter()
            .any(|l| l.starts_with("changed on this Mac too")),
        "{a:?}"
    );
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn apply_names_every_entry_it_could_not_read() {
    let sys = apply_mac(BASE);
    sys.set_output("defaults export dev.test -", 0, "garbage");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac\n");
    sys.set_unreadable(Path::new("/Users/test/.zshrc"));
    let (ctx, mut state) = load(&sys);
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    for label in ["dev.test a", "~/.zshrc"] {
        let line = format!("not readable on this Mac: {label}");
        assert!(a.left.contains(&line), "{line}\n{a:?}");
    }
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn apply_keeps_to_the_areas_of_the_grant_and_the_request() {
    for (grant_areas, request_areas) in [(vec!["dock"], vec![]), (vec![], vec!["dock"])] {
        let sys = apply_mac(BASE);
        let (ctx, mut state) = load(&sys);
        state.set("defaults/dev.test/a", "i:5".into());
        let policy = Policy {
            domains: vec!["dev.*".into()],
            ..Default::default()
        };
        let mut g = grant("settings");
        g.areas = grant_areas.iter().map(|a| a.to_string()).collect();
        let a = remote::answer(
            &ctx,
            &mut state,
            accepted("apply", Some(AT), false, &request_areas),
            remote::Terms::new(Mode::Settings, &g, &ground(&policy, true)),
        );
        assert!(
            a.left
                .iter()
                .any(|l| l.starts_with("defaults is not allowed here")),
            "{a:?}"
        );
        assert!(!sys.called("defaults write"), "{:?}", sys.calls());
    }
}

#[test]
fn new_entries_need_the_new_flag() {
    let config = "[machine.TestMac]\n\n[defaults.\"dev.test\"]\na = 1\nb = 2\n";
    let sys = apply_mac(config);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:1".into());
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert!(
        a.left
            .iter()
            .any(|l| l.starts_with("new, fleet apply --new")),
        "{a:?}"
    );
    assert!(!sys.called("defaults write dev.test b"));
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), true, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    assert!(
        sys.called("defaults write dev.test b -int 2"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn held_domains_wait_for_a_person_unless_the_mode_is_manage() {
    let config = "[machine.TestMac]\n\n[defaults.\"org.example.tool\"]\nx = 1\n";
    let sys = setup_as("TestMac", config);
    sys.set_plist(
        "defaults export org.example.tool -",
        &dict(&[("x", Value::Integer(5.into()))]),
    );
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/org.example.tool/x", "i:5".into());
    let policy = Policy::default();
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert!(
        a.left
            .iter()
            .any(|l| l.starts_with("held for a person at this Mac")),
        "{a:?}"
    );
    assert!(!sys.called("defaults write"));
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(&policy, true)),
    );
    assert_eq!(a.applied.len(), 1, "{a:?}");
    assert!(sys.called("defaults write org.example.tool x -int 1"));
}

#[test]
fn the_agent_answers_a_request_and_offers_its_report() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 30, None), true);
    report_key_files(&sys);
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let report: serde_json::Value = serde_json::from_str(
        &sys.file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(report["mode"], "read", "{report}");
    assert_eq!(report["answer"]["seq"], 30, "{report}");
    assert_eq!(report["answer"]["outcome"], "done", "{report}");
    let reads = sys
        .calls()
        .iter()
        .filter(|c| *c == "defaults export dev.test -")
        .count();
    assert_eq!(reads, 1, "a plan reads this Mac once: {:?}", sys.calls());
    assert!(
        sys.called(&fetch_cmd("heimr/reports/TestMac")),
        "{:?}",
        sys.calls()
    );
    let memo = remote::load_memo(&ctx);
    assert_eq!(memo.seq, 30);
    assert!(
        memo.publish_error.is_some(),
        "the fake has no remote to push to"
    );
}

pub(super) fn agent_report(sys: &FakeSystem) -> serde_json::Value {
    let path = Path::new("/Users/test/Library/Logs/heimr/report.json");
    serde_json::from_str(&sys.file_text(path).unwrap()).unwrap()
}

pub(super) fn one_to_apply(sys: &FakeSystem) {
    let export = "defaults export dev.test -";
    let value = |n: i64| dict(&[("a", Value::Integer(n.into()))]);
    sys.set_plist(export, &value(5));
    sys.set_output_after(
        "defaults write dev.test a -int 1",
        export,
        0,
        heimr::plistutil::to_xml(&value(1)).unwrap(),
    );
}

pub(super) fn allows_dev() -> Policy {
    Policy {
        allow: vec!["defaults".into()],
        domains: vec!["dev.*".into()],
        ..Default::default()
    }
}

#[test]
fn a_plan_request_sees_what_the_agent_has_just_applied() {
    let config = format!("{BASE}\n[automation]\nauto_apply = [\"defaults\"]\n");
    let sys = setup_as("TestMac", &config);
    one_to_apply(&sys);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 30, None), true);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    let r = agent_report(&sys);
    assert_eq!(r["applied"].as_array().unwrap().len(), 1, "{r}");
    let first = r["answer"]["lines"][0].as_str().unwrap();
    assert!(first.starts_with("0 to apply"), "{r}");
}

#[test]
fn the_report_counts_again_after_an_apply_request() {
    let sys = setup_as("TestMac", BASE);
    one_to_apply(&sys);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 30, Some(AT)), true);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    let r = agent_report(&sys);
    assert_eq!(
        r["answer"]["applied"].as_array().map(Vec::len),
        Some(1),
        "{r}"
    );
    assert_eq!((&r["to_apply"], &r["in_sync"]), (&0.into(), &1.into()));
}

#[test]
fn a_report_says_how_often_its_agent_runs() {
    let every_day = |repo: &str| {
        let sys = setup_as("TestMac", BASE);
        let (ctx, mut state) = load(&sys);
        let job = String::from_utf8(job_for(repo)).unwrap().replace(
            "<dict>",
            "<dict><key>StartInterval</key><integer>86400</integer>",
        );
        sys.add_file(&agent::plist_path(&ctx), job.as_bytes());
        agent::run(&ctx, &mut state, true).unwrap();
        let kept = Path::new("/Users/test/Library/Logs/heimr/report.json");
        let text = sys.file_text(kept).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["every"].clone()
    };
    assert_eq!(every_day("/repo"), 86400);
    assert!(every_day("/other").is_null());
}

#[test]
fn without_a_grant_the_agent_never_looks_for_requests() {
    let sys = setup_as("TestMac", BASE);
    on_branch(&sys);
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called(&fetch_cmd("requests")), "{:?}", sys.calls());
    assert!(!looked_at_reports(&sys), "{:?}", sys.calls());
    let mut ran_out = grant("manage");
    ran_out.until = Some(agent::now() - 10);
    write_grant(&sys, &ran_out);
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called(&fetch_cmd("requests")), "{:?}", sys.calls());
}

pub(super) fn report_key_files(sys: &FakeSystem) {
    sys.add_file(
        Path::new("/remote-key"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    sys.add_file(
        Path::new("/remote-key.pub"),
        format!("{PROBE}\n").as_bytes(),
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y sign -n heimr-report -f /remote-key",
        0,
        SIG.to_vec(),
    );
}

const PUSH_REPORT: &str = "push --quiet --force-with-lease=refs/heads/heimr/reports/TestMac: origin cccc:refs/heads/heimr/reports/TestMac";

pub(super) fn publishable(sys: &FakeSystem) {
    on_branch(sys);
    report_key_files(sys);
    no_branch(sys, "heimr/reports/TestMac");
    sys.set_output(&git("read-tree --empty"), 0, "");
    sys.set_output(&git("hash-object -w --stdin"), 0, "aaaa\n");
    sys.set_output_prefix(&git("update-index --add --replace --cacheinfo"), 0, "");
    sys.set_output(&git("write-tree"), 0, "tttt\n");
    sys.set_output(
        &git("commit-tree tttt --no-gpg-sign -m heimr: report from TestMac"),
        0,
        "cccc\n",
    );
    sys.set_output(&git(PUSH_REPORT), 0, "");
}

fn pushes(sys: &FakeSystem) -> usize {
    sys.calls()
        .iter()
        .filter(|c| c.starts_with(&git("push")))
        .count()
}

#[test]
fn a_report_is_signed_pushed_as_one_commit_and_not_again_while_unchanged() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        at: 100,
        ok: true,
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    assert!(memo.publish_error.is_none(), "{:?}", memo.publish_error);
    assert_eq!(pushes(&sys), 1);
    let env = sys
        .environment_of(&git(
            "commit-tree tttt --no-gpg-sign -m heimr: report from TestMac",
        ))
        .unwrap();
    assert!(env.contains(&("GIT_AUTHOR_NAME".into(), "heimr".into())));
    assert!(env.contains(&("LC_ALL".into(), "C".into())));
    let body = sys
        .input_of("/usr/bin/ssh-keygen -Y sign -n heimr-report -f /remote-key")
        .unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(sent["machine"], "TestMac");
    assert_eq!(sent["key"], PROBE);
    let later = agent::Report {
        at: 200,
        ..report.clone()
    };
    remote::publish(&ctx, &later, &mut memo);
    assert_eq!(pushes(&sys), 1, "only the time changed");
    let changed = agent::Report {
        to_apply: 3,
        ..later
    };
    remote::publish(&ctx, &changed, &mut memo);
    assert_eq!(pushes(&sys), 2);
}

#[test]
fn a_report_sent_while_the_clock_was_ahead_is_sent_again() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    sys.set_output(
        &git("rev-parse --verify --quiet refs/heimr/heimr/reports/TestMac^{commit}"),
        0,
        "cccc\n",
    );
    remote_report(&sys, 0, "cccc\trefs/heads/heimr/reports/TestMac\n");
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        ok: true,
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 1);
    memo.published_at = agent::now() + 24 * 3600;
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 2);
    assert!(memo.published_at <= agent::now());
}

fn remote_report(sys: &FakeSystem, code: i32, listed: &str) {
    sys.set_output(
        &git("ls-remote origin refs/heads/heimr/reports/TestMac"),
        code,
        listed.to_string(),
    );
}

#[test]
fn a_report_removed_or_replaced_in_the_repository_is_written_again() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    sys.set_output(
        &git("rev-parse --verify --quiet refs/heimr/heimr/reports/TestMac^{commit}"),
        0,
        "cccc\n",
    );
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        at: 100,
        ok: true,
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 1);
    remote_report(&sys, 0, "cccc\trefs/heads/heimr/reports/TestMac\n");
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 1, "the branch still holds this Mac's commit");
    remote_report(&sys, 0, "");
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 2, "the branch was deleted");
    remote_report(&sys, 0, "dddd\trefs/heads/heimr/reports/TestMac\n");
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 3, "the branch was overwritten");
    remote_report(&sys, 128, "");
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(
        pushes(&sys),
        3,
        "an unreachable remote is no reason to push"
    );
    assert!(memo.publish_error.is_none(), "{:?}", memo.publish_error);
}

#[test]
fn a_report_sent_while_the_clock_was_ahead_does_not_stop_the_next_one() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let tip = "rev-parse --verify --quiet refs/heimr/heimr/reports/TestMac^{commit}";
    sys.set_output(&git(tip), 0, "cccc\n");
    remote_report(&sys, 0, "cccc\trefs/heads/heimr/reports/TestMac\n");
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    memo.published_at = agent::now() + 7 * 86400;
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 2);
    assert!(memo.published_at <= agent::now());
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(pushes(&sys), 2);
}

#[test]
fn every_mac_reports_on_a_branch_of_its_own() {
    assert_eq!(remote::report_branch("Mini"), "heimr/reports/Mini");
    assert_eq!(
        remote::report_branch("node-01_a"),
        "heimr/reports/node-01_a"
    );
    assert_eq!(
        remote::report_branch("Kim's Mac.lock"),
        "heimr/reports/Kim%27s%20Mac%2Elock"
    );
    assert_eq!(remote::report_branch("Mäc"), "heimr/reports/M%C3%A4c");
    assert_ne!(remote::report_branch("a b"), remote::report_branch("a_b"));
    for name in [
        "Mini", "a..b", ".x", "x.lock", "a b", "a/b", "@{u}", "~^:?*[\\", "-x",
    ] {
        let branch = remote::report_branch(name);
        let valid = std::process::Command::new("git")
            .args(["check-ref-format", &format!("refs/heads/{branch}")])
            .status()
            .unwrap()
            .success();
        assert!(valid, "{name:?} gives {branch:?}");
    }
}

#[test]
fn a_server_that_refuses_replacing_the_branch_is_named() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    sys.set_output_full(
        &git(PUSH_REPORT),
        1,
        "",
        " ! [remote rejected] cccc -> reports (non-fast-forward)\nerror: failed to push some refs\n",
    );
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        at: 1,
        ok: true,
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    let err = memo.publish_error.unwrap();
    assert!(
        err.contains("does not let heimr replace the branch heimr/reports/TestMac"),
        "{err}"
    );
    assert_eq!(pushes(&sys), 1, "no retries against a refusal");
}

pub(super) fn withdrawable(sys: &FakeSystem) -> String {
    on_branch(sys);
    report_key_files(sys);
    sys.add_file(
        Path::new("/remote-state.json"),
        br#"{"published": "x", "published_at": 5}"#,
    );
    branch_tip(sys, "heimr/reports/TestMac", TIP);
    sys.set_output(&git("read-tree --empty"), 0, "");
    sys.set_output(&git("hash-object -w --stdin"), 0, "aaaa\n");
    sys.set_output_prefix(&git("update-index --add --replace --cacheinfo"), 0, "");
    sys.set_output(&git("write-tree"), 0, "tnew\n");
    sys.set_output(&git(&format!("rev-parse {TIP}^{{tree}}")), 0, "told\n");
    sys.set_output(
        &git("commit-tree tnew --no-gpg-sign -m heimr: TestMac stopped reporting"),
        0,
        "cccc\n",
    );
    let push = git(&format!(
        "push --quiet --force-with-lease=refs/heads/heimr/reports/TestMac:{TIP} origin cccc:refs/heads/heimr/reports/TestMac"
    ));
    sys.set_output(&push, 0, "");
    push
}

fn last_signed_report(sys: &FakeSystem) -> agent::Report {
    let body = sys
        .input_of("/usr/bin/ssh-keygen -Y sign -n heimr-report -f /remote-key")
        .expect("a signed last report");
    serde_json::from_slice(&body).unwrap()
}

#[test]
fn foreign_report_scenario() {
    if !crate::support::child() {
        return;
    }
    let theirs = PROBE.replace("AAAAC3NzaC1lZDI1NTE5AAAAI", "AAAAC3NzaC1lZDI1NTE5AAAAJ");
    for (name, key) in [("Kitchen", theirs.as_str()), ("Studio", PROBE)] {
        let sys = setup_as("TestMac", BASE);
        withdrawable(&sys);
        let (push, _) = reported_as(&sys, name);
        let memo = format!("{{\"published\": \"x\", \"published_as\": \"{name}\"}}");
        sys.add_file(Path::new("/remote-state.json"), memo.as_bytes());
        let report = report_body(name, key, 8, None);
        blob(&sys, TIP, &format!("reports/{name}.json"), &report);
        let (ctx, _) = load(&sys);
        assert_eq!(remote::off(&ctx).unwrap(), 0);
        assert_eq!(sys.called(&push), key == PROBE, "{key}");
        assert!(remote::load_memo(&ctx).published.is_none());
    }
}

#[test]
fn remote_off_says_when_a_foreign_report_kept_the_last_one_out() {
    let out = crate::support::printed!("foreign_report_scenario");
    let said = |name: &str| {
        out.contains(&format!(
            "the report of {name} in the repository is signed with another key"
        ))
    };
    assert!(said("Kitchen"), "{out}");
    assert!(!said("Studio"), "{out}");
}

#[test]
fn a_mac_that_switched_off_leaves_a_signed_last_report() {
    let sys = setup_as("TestMac", BASE);
    let push = withdrawable(&sys);
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(sys.called(&push), "{:?}", sys.calls());
    assert!(!sys.called(&git("update-index --force-remove -- reports/TestMac.json")));
    let last = last_signed_report(&sys);
    assert_eq!(last.mode.as_deref(), Some("off"));
    assert_eq!(last.key.as_deref(), Some(PROBE));
    assert!(remote::stopped(&last));
    assert!(remote::load_memo(&ctx).published.is_none());
}

pub(super) fn sendable(sys: &FakeSystem) {
    on_branch(sys);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    sys.set_output(&git("fetch --quiet --no-tags origin"), 0, "");
    sys.set_output(&git("rev-parse @{u}"), 0, format!("{AT}\n"));
    sys.set_output(&git("config --get gpg.format"), 0, "ssh\n");
    sys.set_output(
        &git("config --get user.signingkey"),
        0,
        "~/.ssh/control.pub\n",
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/.ssh/control.pub",
        0,
        SIG.to_vec(),
    );
    branch_tip(sys, "requests", TIP);
    blob(
        sys,
        TIP,
        "requests/Air.json",
        b"{\"heimr\": 1, \"seq\": 18446744073709551615}\n",
    );
    sys.set_output(&git(&format!("read-tree {TIP}")), 0, "");
    sys.set_output(&git(&format!("rev-parse {TIP}^{{tree}}")), 0, "told\n");
    sys.set_output(&git("hash-object -w --stdin"), 0, "bbbb\n");
    sys.set_output_prefix(&git("update-index --add --replace --cacheinfo"), 0, "");
    sys.set_output(&git("write-tree"), 0, "tttt\n");
    for what in [
        "apply for Air, Mini",
        "apply for Air",
        "plan for Air",
        "undo for Air",
    ] {
        sys.set_output(
            &git(&format!("commit-tree tttt --no-gpg-sign -m heimr: {what}")),
            0,
            "cccc\n",
        );
    }
    sys.set_output(
        &git(&format!(
            "push --quiet --force-with-lease=refs/heads/requests:{TIP} origin cccc:refs/heads/requests"
        )),
        0,
        "",
    );
}

pub(super) fn ask(command: &'static str) -> Ask {
    Ask {
        at: None,
        command,
        new: false,
        areas: Vec::new(),
        no_quit: false,
        runs: Default::default(),
        expires: remote::DEFAULT_EXPIRES,
        key: None,
    }
}

#[test]
fn a_request_names_the_commit_and_is_signed_once_for_every_machine() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    let (ctx, _) = load(&sys);
    let sent = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("apply")).unwrap();
    let req = &sent.req;
    assert_eq!(req.at.as_deref(), Some(AT));
    assert_eq!(req.expires - req.issued, remote::DEFAULT_EXPIRES);
    let signed = "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/.ssh/control.pub";
    assert_eq!(
        sys.calls().iter().filter(|c| c.as_str() == signed).count(),
        1
    );
    let count = |what: &str| {
        let calls = sys.calls();
        calls.iter().filter(|c| c.starts_with(what)).count()
    };
    assert_eq!(
        count(&git("hash-object")),
        2,
        "one request and one signature for both Macs"
    );
    assert_eq!(count(&fetch_cmd("requests")), 1, "{:?}", sys.calls());
    let payload = sys.input_of(signed).unwrap();
    let signed: remote::Request = serde_json::from_slice(&payload).unwrap();
    assert_eq!(&signed, req);
    assert_eq!(signed.machines, vec!["Air".to_string(), "Mini".to_string()]);
    assert_eq!(sent.digest.len(), 64);
    assert!(sys.called(&git(&format!(
        "push --quiet --force-with-lease=refs/heads/requests:{TIP} origin cccc:refs/heads/requests"
    ))));
}

#[test]
fn apply_is_not_requested_while_this_mac_differs_from_the_remote() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    sys.set_output(
        &git("rev-parse @{u}"),
        0,
        "4444444444444444444444444444444444444444\n",
    );
    let (ctx, _) = load(&sys);
    let err = remote::send(&ctx, &["Air".into()], &ask("apply")).unwrap_err();
    assert!(format!("{err:#}").contains("heimr sync"), "{err:#}");
    assert!(!sys.called("/usr/bin/ssh-keygen -Y sign"));
}

#[test]
fn without_a_signing_key_nothing_is_sent() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    sys.set_output(&git("config --get gpg.format"), 1, "");
    let (ctx, _) = load(&sys);
    let err = remote::send(&ctx, &["Air".into()], &ask("plan")).unwrap_err();
    assert!(
        format!("{err:#}").contains("no key to sign requests with"),
        "{err:#}"
    );
    assert!(!sys.called(&git("push")));
}

#[test]
fn remote_allow_asks_a_person_and_writes_nothing_without_a_terminal() {
    let sys = setup_as("TestMac", BASE);
    sys.add_file(
        Path::new("/Users/test/.ssh/control.pub"),
        format!("{PROBE}\n").as_bytes(),
    );
    let (ctx, _) = load(&sys);
    let code = remote::allow(
        &ctx,
        remote::AllowArgs {
            mode: "settings".into(),
            keys: vec!["~/.ssh/control.pub".into()],
            areas: Vec::new(),
            until: Some("2h".into()),
            poll: None,
        },
        "/usr/local/bin/heimr",
    )
    .unwrap();
    assert_eq!(code, 2);
    assert!(!sys.exists(Path::new("/remote.json")));
    assert!(!sys.called("launchctl"));
}

fn limited(change: &dyn Fn(&mut Grant)) -> Grant {
    let mut old = grant("settings");
    old.areas = vec!["defaults".into(), "dock".into()];
    old.until = Some(agent::now() + 7200);
    old.poll = 300;
    change(&mut old);
    old
}

const NEW_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA7n3Al4O8+8NcJ9qO0JxC8cS1b8W0kq7Bv7m1jzX1y0 new@test";

#[test]
fn a_new_permission_scenario() {
    if !crate::support::child() {
        return;
    }
    let plain = |mode: &str| remote::AllowArgs {
        mode: mode.into(),
        keys: vec![NEW_KEY.into()],
        areas: Vec::new(),
        until: None,
        poll: None,
    };
    let named = remote::AllowArgs {
        keys: vec![PROBE.into(), NEW_KEY.into()],
        areas: vec!["dock".into(), "defaults".into()],
        until: Some("2h".into()),
        poll: Some(120),
        ..plain("settings")
    };
    let narrow = || remote::AllowArgs {
        areas: vec!["dock".into()],
        until: Some("1h".into()),
        poll: Some(300),
        ..plain("settings")
    };
    let more = |g: &mut Grant| {
        g.mode = "manage".into();
        g.keys = vec![PROBE.into(), NEW_KEY.into(), PROBE.into()];
    };
    let endless = |g: &mut Grant| {
        more(g);
        g.areas = Vec::new();
        g.until = None;
    };
    let over = |g: &mut Grant| {
        more(g);
        g.until = Some(agent::now() - 60);
    };
    let same = |g: &mut Grant| {
        g.areas = Vec::new();
        g.until = None;
        g.poll = remote::DEFAULT_POLL;
        g.keys = vec![NEW_KEY.into()];
    };
    for (name, old, args) in [
        ("plain", Some(limited(&|_| {})), plain("settings")),
        ("named", Some(limited(&|_| {})), named),
        ("read", Some(limited(&|_| {})), plain("read")),
        ("over", Some(limited(&over)), plain("settings")),
        ("narrow", Some(limited(&more)), narrow()),
        ("endless", Some(limited(&endless)), narrow()),
        ("spent", Some(limited(&over)), narrow()),
        ("same", Some(limited(&same)), plain("settings")),
        ("first", None, plain("settings")),
    ] {
        let sys = setup_as("TestMac", BASE);
        if let Some(old) = &old {
            write_grant(&sys, old);
        }
        let (ctx, _) = load(&sys);
        println!("\nbegin {name}");
        assert_eq!(remote::allow(&ctx, args, "/bin/heimr").unwrap(), 2);
        println!("\nend {name}");
    }
}

#[test]
fn a_new_permission_names_what_the_earlier_one_had_and_it_has_not() {
    let out = crate::support::printed!("a_new_permission_scenario");
    let part = |name: &str| {
        let rest = out.split(&format!("begin {name}\n")).nth(1).unwrap();
        let part = rest.split(&format!("end {name}\n")).next().unwrap();
        part.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let until = agent::local_time(limited(&|_| {}).until.unwrap());
    let areas = "this Mac allowed only defaults, dock so far, and without --areas the grant covers every area of mode settings";
    let read = "this Mac allowed only defaults, dock so far, and mode read keeps no list of areas; when the mode is raised later, --areas sets the limit again";
    let time = "this Mac allowed requests only until";
    let end = "so far, and without --for the grant has no end";
    let over =
        "the time this Mac allowed requests for is over, and without --for the grant has no end";
    let poll = "so far, and without --poll it looks every";
    let key = "and a grant without its --key takes no more requests from it";
    let fewer = "this Mac allowed defaults so far, and the new grant does not cover it";
    let every =
        "this Mac allowed every area of mode manage so far, and the new grant covers only dock";
    let earlier = "so far, and the new grant ends earlier, on";
    let ends = "this Mac allowed requests without an end so far, and the new grant ends on";
    let from_manage =
        "this Mac allowed mode manage so far, and the new grant allows only mode settings";
    let to_read = "this Mac allowed mode settings so far, and the new grant allows only mode read";
    let all = [
        areas,
        read,
        time,
        end,
        over,
        poll,
        key,
        fewer,
        every,
        earlier,
        ends,
        from_manage,
        to_read,
    ];
    for (name, said) in [
        ("plain", &[areas, time, end, poll, key][..]),
        ("named", &[]),
        ("read", &[read, time, end, poll, key, to_read]),
        ("over", &[areas, over, poll]),
        ("narrow", &[fewer, earlier, from_manage, key]),
        ("endless", &[every, ends, from_manage, key]),
        ("spent", &[]),
        ("same", &[]),
        ("first", &[]),
    ] {
        let part = part(name);
        let found: Vec<&str> = all.into_iter().filter(|t| part.contains(t)).collect();
        let wanted: Vec<&str> = all.into_iter().filter(|t| said.contains(t)).collect();
        assert_eq!(found, wanted, "{name}: {part}");
        assert!(part.matches(key).count() < 2, "{name}: {part}");
    }
    let day = until.split(' ').next().unwrap();
    assert!(part("plain").contains(day), "{out}");
    let looks =
        "this Mac looked for requests every 300 s so far, and without --poll it looks every 60 s";
    assert!(part("plain").contains(looks), "{out}");
}

#[test]
fn remote_allow_refuses_what_it_cannot_take() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let run = |mode: &str, keys: Vec<String>, areas: Vec<String>, poll: Option<u64>| {
        remote::allow(
            &ctx,
            remote::AllowArgs {
                mode: mode.into(),
                keys,
                areas,
                until: None,
                poll,
            },
            "/usr/local/bin/heimr",
        )
    };
    assert!(run("root", vec![PROBE.into()], vec![], None).is_err());
    assert!(run("off", vec![PROBE.into()], vec![], None).is_err());
    assert_eq!(run("read", vec![], vec![], None).unwrap(), 2);
    for (mode, area) in [
        ("settings", "sudo"),
        ("settings", "nonsense"),
        ("read", "dock"),
    ] {
        let err = run(mode, vec![PROBE.into()], vec![area.into()], None).unwrap_err();
        assert!(err.is::<heimr::ui::WrongUse>(), "{mode} {area}: {err:#}");
    }
    assert!(run("read", vec![PROBE.into()], vec![], Some(5)).is_err());
    assert!(!sys.exists(Path::new("/remote.json")));
    let mut stored = grant("settings");
    stored.areas = vec!["sudo".into()];
    write_grant(&sys, &stored);
    let err = remote::load_grant(&ctx).unwrap_err();
    assert!(
        format!("{err:#}").contains("does not apply sudo"),
        "{err:#}"
    );
    assert!(!err.is::<heimr::ui::WrongUse>(), "{err:#}");
}

#[test]
fn remote_off_removes_the_grant_and_the_poll_job() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("manage"));
    sys.add_file(
        Path::new("/Users/test/Library/LaunchAgents/dev.heimr.poll.plist"),
        b"<plist/>",
    );
    sys.set_output("id -u", 0, "501\n");
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    assert!(!sys.exists(Path::new("/remote.json")));
    assert!(!sys.exists(Path::new(
        "/Users/test/Library/LaunchAgents/dev.heimr.poll.plist"
    )));
    assert!(sys.called("launchctl bootout gui/501/dev.heimr.poll"));
}

#[test]
fn off_with_a_trusted_key_scenario() {
    if !child() {
        return;
    }
    let key = remote::parse_key(PROBE).unwrap();
    let theirs = format!("me {} {}\n", key.kind, key.blob);
    let own = "me ssh-ed25519 AAAAown\n";
    let earlier = format!(
        "heimr namespaces=\"git\" {} {}\n",
        key.kind,
        key.blob.replace("NTE5AAAAI", "NTE5AAAAJ")
    );
    for (case, text, signed) in [
        ("both", format!("{earlier}{theirs}"), true),
        ("trusted", format!("{own}{theirs}"), true),
        ("commented", format!("{own}#{theirs}"), true),
        ("missing", own.to_string(), true),
        ("unsigned", format!("{own}{theirs}"), false),
    ] {
        let sys = setup_as("TestMac", BASE);
        write_grant(&sys, &grant("manage"));
        sys.add_file(Path::new("/mine"), text.as_bytes());
        let (ctx, _) = load(&sys);
        let policy = Policy {
            signers: Some("/mine".into()),
            require_signed: signed,
            ..Default::default()
        };
        agent::save_policy(&ctx, &policy).unwrap();
        println!("CASE {case}");
        assert_eq!(remote::off(&ctx).unwrap(), 0);
        assert_eq!(sys.file_text(Path::new("/mine")).unwrap(), text);
    }
}

#[test]
fn remote_off_names_the_keys_that_stay_trusted_for_commits() {
    let out = printed!("off_with_a_trusted_key_scenario");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let told = format!(
        "this Mac still takes commits signed by {}; to end that, delete line 2 of /mine",
        remote::describe(&remote::parse_key(PROBE).unwrap())
    );
    for case in words.split("CASE ").skip(1) {
        let both = case.starts_with("both");
        assert_eq!(case.contains("delete lines 1, 2 of /mine"), both, "{case}");
        assert_eq!(case.matches("SHA256:").count() == 2, both, "{case}");
        assert_eq!(case.contains(&told), case.starts_with("trusted"), "{case}");
        let trusted = both || case.starts_with("trusted");
        assert_eq!(case.contains("still takes commits"), trusted, "{case}");
    }
    assert_eq!(words.matches("CASE ").count(), 5, "{words}");
}

#[test]
fn remote_off_finds_the_report_although_the_record_of_it_is_lost() {
    let theirs = PROBE.replace("probe@test", "other");
    let theirs = theirs.replace("AAAAC3NzaC1lZDI1NTE5AAAAI", "AAAAC3NzaC1lZDI1NTE5AAAAJ");
    let started = agent::now() * 1000;
    for (record, key, taken_back) in [
        (None, PROBE, true),
        (Some("{\"published\""), PROBE, true),
        (Some("{}"), PROBE, false),
        (None, theirs.as_str(), false),
    ] {
        let sys = setup_as("TestMac", BASE);
        let push = withdrawable(&sys);
        let memo = Path::new("/remote-state.json");
        sys.remove(memo).unwrap();
        if let Some(text) = record {
            sys.add_file(memo, text.as_bytes());
        }
        let report = report_body("TestMac", key, 8, None);
        blob(&sys, TIP, "reports/TestMac.json", &report);
        let (ctx, _) = load(&sys);
        assert_eq!(remote::off(&ctx).unwrap(), 0);
        assert_eq!(sys.called(&push), taken_back, "{record:?} {key}");
        if taken_back {
            assert!(remote::stopped(&last_signed_report(&sys)));
            assert!(
                remote::load_memo(&ctx).seq >= started,
                "older requests remain taken"
            );
            let calls = sys.calls().len();
            remote::off(&ctx).unwrap();
            assert!(!sys.calls()[calls..].contains(&push), "only once");
        }
    }
}

#[test]
fn a_lost_record_is_tried_again_when_the_last_report_did_not_go_out() {
    let sys = setup_as("TestMac", BASE);
    let push = withdrawable(&sys);
    sys.remove(Path::new("/remote-state.json")).unwrap();
    let report = report_body("TestMac", PROBE, 8, None);
    blob(&sys, TIP, "reports/TestMac.json", &report);
    sys.set_output(&push, 128, "");
    let (ctx, _) = load(&sys);
    remote::off(&ctx).unwrap();
    assert!(remote::load_memo(&ctx).published.is_some());
    sys.set_output(&push, 0, "");
    remote::off(&ctx).unwrap();
    assert!(remote::load_memo(&ctx).published.is_none());
}

#[test]
fn a_permission_the_repository_holds_lower_is_not_called_on() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    sys.add_file(&agent::plist_path(&ctx), &job_for("/repo"));
    let (mark, said) = remote::allowed(&ctx, &grant("settings"));
    assert_eq!(mark, heimr::ui::Mark::Ok);
    assert_eq!(said, "Remote control is on in mode settings.");
    for cap in ["read", "off"] {
        let config = format!("{BASE}\n[automation]\nremote = \"{cap}\"\n");
        let sys = setup_as("TestMac", &config);
        let (ctx, _) = load(&sys);
        sys.add_file(&agent::plist_path(&ctx), &job_for("/repo"));
        let (mark, said) = remote::allowed(&ctx, &grant("settings"));
        assert_eq!(mark, heimr::ui::Mark::Warn);
        assert_eq!(
            said,
            format!("This Mac allows mode settings, and [automation] remote in heimr.toml holds it at {cap}.")
        );
        assert_eq!(remote::allowed(&ctx, &grant("read")).0, mark_for(cap));
    }
}

fn mark_for(cap: &str) -> heimr::ui::Mark {
    match cap {
        "read" => heimr::ui::Mark::Ok,
        _ => heimr::ui::Mark::Warn,
    }
}

fn poll_branch(sys: &FakeSystem, signed: bool) {
    on_branch(sys);
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        &git("ls-remote origin refs/heads/requests"),
        0,
        format!("{TIP}\trefs/heads/requests\n"),
    );
    sys.set_output("launchctl kickstart gui/501/dev.heimr.agent", 0, "");
    sys.set_output(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/poll"),
        0,
        "",
    );
    sys.set_output(
        &git("rev-parse --verify --quiet refs/heimr/poll^{commit}"),
        0,
        format!("{TIP}\n"),
    );
    blob(sys, TIP, "requests/TestMac.json", &fresh("plan", 50, None));
    blob(sys, TIP, "requests/TestMac.json.sig", SIG);
    if signed {
        signature_ok(sys);
    }
}

fn kicks(sys: &FakeSystem) -> usize {
    sys.calls()
        .iter()
        .filter(|c| c.starts_with("launchctl kickstart"))
        .count()
}

#[test]
fn poll_starts_the_agent_only_for_a_new_signed_request_for_this_mac() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    poll_branch(&sys, true);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(kicks(&sys), 1);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(kicks(&sys), 1, "the same tip is not kicked again at once");
    sys.add_file(
        Path::new("/remote-state.json"),
        format!("{{\"requests\": \"{TIP}\"}}").as_bytes(),
    );
    sys.add_file(Path::new("/remote-poll.json"), b"{}");
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(kicks(&sys), 1, "the agent has seen this tip");
}

#[test]
fn at_the_login_window_a_request_waits_for_the_next_run_with_poll_0() {
    for poll in [60, 0] {
        let sys = setup_as("TestMac", BASE);
        let mut looks = grant("read");
        looks.poll = poll;
        write_grant(&sys, &looks);
        poll_branch(&sys, true);
        sys.set_output("stat -f %Su /dev/console", 0, "root\n");
        let report = Path::new("/Users/test/Library/Logs/heimr/report.json");
        for (ago, runs) in [(120, poll > 0), (3600, true)] {
            sys.add_file(Path::new("/remote-poll.json"), b"{}");
            let at = format!("{{\"at\": {}}}", agent::now() - ago);
            sys.add_file(report, at.as_bytes());
            let (mut ctx, mut state) = load(&sys);
            heimr::background::tick(&mut ctx, &mut state).unwrap();
            let ran = sys.file_text(report).unwrap() != at;
            assert_eq!(ran, runs, "poll {poll}, {ago} s after the last run");
        }
    }
}

#[test]
fn poll_does_not_start_the_agent_of_another_repository() {
    for (repo, started) in [("/other", 0), ("/repo", 1)] {
        let sys = setup_as("TestMac", BASE);
        sys.add_file(Path::new("/other/heimr.toml"), BASE.as_bytes());
        write_grant(&sys, &grant("read"));
        poll_branch(&sys, true);
        let (ctx, _) = load(&sys);
        sys.add_file(&agent::plist_path(&ctx), &job_for(repo));
        assert_eq!(remote::poll(&ctx).unwrap(), 0);
        assert_eq!(kicks(&sys), started, "{repo}: {:?}", sys.calls());
    }
}

#[test]
fn poll_looks_only_at_the_branch_for_requests() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    poll_branch(&sys, true);
    sys.set_output(
        &git("ls-remote origin refs/heads/requests"),
        0,
        format!("{AT}\trefs/heads/a/refs/heads/requests\n{TIP}\trefs/heads/requests\n"),
    );
    sys.add_file(
        Path::new("/remote-poll.json"),
        format!("{{\"tip\": \"{AT}\", \"kicked\": false}}").as_bytes(),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(kicks(&sys), 1, "{:?}", sys.calls());
}

#[test]
fn poll_starts_the_agent_again_after_the_clock_was_ahead() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    poll_branch(&sys, true);
    let (ctx, _) = load(&sys);
    for (at, started) in [(agent::now() - 10, 0), (agent::now() + 24 * 3600, 1)] {
        sys.add_file(
            Path::new("/remote-poll.json"),
            format!("{{\"tip\": \"{TIP}\", \"kicked\": true, \"at\": {at}}}").as_bytes(),
        );
        remote::poll(&ctx).unwrap();
        assert_eq!(kicks(&sys), started);
    }
}

#[test]
fn poll_leaves_an_unsigned_request_to_the_regular_agent_run() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    poll_branch(&sys, false);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(kicks(&sys), 0);
    let fetches = |sys: &FakeSystem| {
        sys.calls()
            .iter()
            .filter(|c| c.contains("refs/heimr/poll") && c.contains("fetch"))
            .count()
    };
    assert_eq!(fetches(&sys), 1);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!(fetches(&sys), 1, "a tip is looked at once");
}

#[test]
fn poll_waits_longer_each_time_the_requests_do_not_arrive() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    poll_branch(&sys, true);
    let fetch = git(
        "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/poll",
    );
    let fetched = |code| sys.set_output_full(&fetch, code, "", "fatal: early EOF\n");
    let fetches = || sys.calls().iter().filter(|c| **c == fetch).count();
    let watch = Path::new("/remote-poll.json");
    let later = |secs: u64| {
        let text = sys.file_text(watch).unwrap();
        let mut seen: serde_json::Value = serde_json::from_str(&text).unwrap();
        seen["at"] = (seen["at"].as_u64().unwrap() - secs).into();
        sys.add_file(watch, seen.to_string().as_bytes());
    };
    let part = Path::new("/repo/.git/objects/pack/tmp_pack_new");
    sys.set_output(&git("rev-parse --git-path objects"), 0, ".git/objects\n");
    sys.set_file_after(&fetch, part, b"part");
    let lsof = format!("/usr/sbin/lsof -w -n -P -Fn -c git -- {}", part.display());
    sys.set_output(&lsof, 1, "");
    let (ctx, _) = load(&sys);
    fetched(128);
    for (tries, wait) in [(1, 120), (2, 240), (3, 480)] {
        assert_eq!(remote::poll(&ctx).unwrap(), 1);
        assert!(!sys.exists(part));
        assert_eq!(fetches(), tries);
        later(wait - 30);
        assert_eq!(remote::poll(&ctx).unwrap(), 0);
        assert_eq!(fetches(), tries, "after {} s", wait - 30);
        later(30);
    }
    fetched(0);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!((fetches(), kicks(&sys)), (4, 1));
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert_eq!((fetches(), kicks(&sys)), (4, 1));
}

#[test]
fn poll_does_nothing_without_a_grant() {
    let sys = setup_as("TestMac", BASE);
    on_branch(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::poll(&ctx).unwrap(), 0);
    assert!(!sys.called(&git("ls-remote")), "{:?}", sys.calls());
}

#[test]
fn check_flags_a_mistyped_repo_cap() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[automation]\nremote = \"everything\"\n",
    );
    let (ctx, _) = load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("[automation] remote")),
        "{problems:?}"
    );
}

#[test]
fn a_request_never_reaches_root_even_when_sudo_would_answer() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[packages]\nappstore = [{ name = \"Keynote\", id = 361285480 }]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        "{\"adamID\":361285480,\"name\":\"Keynote\",\"version\":\"14.0\",\"newVersion\":\"14.2\"}\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output(
        "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480",
        0,
        "==> Installed Keynote (14.2)\n",
    );
    withdrawn_npm_package(&sys);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    signed_repo(&sys);
    write_grant(&sys, &grant("manage"));
    waiting(&sys, &fresh("upgrade", 40, Some(AT)), true);
    let (ctx, mut state) = load(&sys);
    agent::save_policy(&ctx, &signing_policy()).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas update"),
        "root over the network: {:?}",
        sys.calls()
    );
    assert!(sys.called("/usr/bin/sudo -k"));
    let memo = remote::load_memo(&ctx);
    let answer = memo.last.expect("an answer");
    assert_eq!(answer.outcome, "done", "{answer:?}");
    assert!(
        answer.left.iter().any(|l| l.contains("Keynote")),
        "{answer:?}"
    );
    let kept = "left unchanged: npm typescript; 5.9.3 is out";
    assert!(
        answer.left.iter().any(|l| l.starts_with(kept)),
        "{answer:?}"
    );
}

fn withdrawn_npm_package(sys: &FakeSystem) {
    let quiet = "--json --fetch-retries=0 --fetch-timeout=10000 --no-update-notifier";
    let here = r#"{"dependencies":{"typescript":{"version":"5.8.2"}}}"#;
    sys.set_output("npm ls -g --json --depth=0", 0, here);
    let offer = r#"{"typescript":{"current":"5.8.2","latest":"5.9.3"}}"#;
    sys.set_output(&format!("npm outdated -g {quiet}"), 1, offer);
    let gone = r#"{"error":{"code":"E404","summary":"No match found"}}"#;
    let view = format!("npm view typescript@5.8.2 version {quiet}");
    sys.set_output(&view, 1, gone);
}

#[test]
fn root_is_never_asked_for_while_a_request_runs() {
    let sys = setup_as("TestMac", BASE);
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (mut ctx, _) = load(&sys);
    assert!(heimr::runner::root(&ctx, "probe"));
    ctx.no_root = true;
    let before = sys.calls().len();
    assert!(!heimr::runner::root(&ctx, "probe"));
    assert_eq!(sys.calls().len(), before, "not even sudo -n is tried");
}

#[test]
fn a_number_in_the_branch_never_raises_the_next_request() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    let (ctx, _) = load(&sys);
    let first = remote::send(&ctx, &["Air".into()], &ask("plan")).unwrap();
    assert!(first.req.seq < u64::MAX / 2, "{}", first.req.seq);
    assert!(
        first.req.seq / 1000 <= agent::now() + 1,
        "{}",
        first.req.seq
    );
    assert_eq!(remote::load_fleet(&ctx).sent, first.req.seq);
    let second = remote::send(&ctx, &["Air".into()], &ask("plan")).unwrap();
    assert!(second.req.seq > first.req.seq);
}

#[test]
fn a_number_in_the_future_is_refused_and_not_kept() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("plan", u64::MAX, None), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("lies in the future"));
    assert_eq!(memo.seq, 0);
}

#[test]
fn a_request_refused_for_a_number_in_the_future_stays_refused() {
    let sys = setup_as("TestMac", BASE);
    let start = agent::now();
    let ahead = fresh("doctor", (start + 303) * 1000, None);
    waiting(&sys, &ahead, true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("lies in the future"));
    waiting(&sys, &fresh("plan", 7, None), true);
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(matches!(got, Some(Incoming::Accepted { .. })));
    let kept = serde_json::to_vec(&memo).unwrap();
    let mut memo: Memo = serde_json::from_slice(&kept).unwrap();
    while agent::now() < start + 3 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    waiting(&sys, &ahead, true);
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("refused it before"));
    assert_eq!(memo.seq, 7);
    for until in memo.refused.values_mut() {
        *until = 1;
    }
    waiting(&sys, &fresh("plan", 8, None), true);
    remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(memo.refused.is_empty());
}

#[test]
fn an_unsigned_request_echoes_none_of_its_text() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    let payload =
        b"{\"heimr\": 1, \"seq\": 7, \"command\": \"plan\\n2026-01-01T00:00:00Z request 1 upgrade: done\"}\n";
    waiting(&sys, payload, false);
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    let policy = Policy::default();
    run.handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    let a = run.shown().unwrap();
    assert_eq!(a.command, "");
    assert_eq!(a.seq, 7);
    let log = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/remote.log"))
        .unwrap();
    assert!(!log.contains("upgrade: done"), "{log}");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn a_request_is_marked_as_taken_before_it_runs() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 60, None), true);
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    let policy = Policy::default();
    run.handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    let saved = remote::load_memo(&ctx);
    assert_eq!(
        saved.seq, 60,
        "the sequence number is saved before the answer goes out"
    );
    assert!(saved.handled.is_some());
}

#[test]
fn a_grant_limited_to_other_areas_refuses_upgrade() {
    let sys = apply_mac(BASE);
    let (ctx, mut state) = load(&sys);
    let policy = Policy::default();
    let mut g = grant("manage");
    g.areas = vec!["dock".into()];
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("upgrade", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &g, &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "refused");
    assert!(a.reason.unwrap().contains("upgrade changes packages"));
    assert!(!sys.called("brew"), "{:?}", sys.calls());
}

pub(super) fn report_body(machine: &str, key: &str, seq: u64, digest: Option<&str>) -> Vec<u8> {
    let r = agent::Report {
        machine: machine.into(),
        at: agent::now(),
        ok: true,
        mode: Some("read".into()),
        key: Some(key.into()),
        answer: Some(agent::Answer {
            seq,
            command: "plan".into(),
            outcome: "done".into(),
            digest: digest.map(String::from),
            ..Default::default()
        }),
        ..Default::default()
    };
    serde_json::to_vec_pretty(&r).unwrap()
}

fn reports_branch(sys: &FakeSystem, body: &[u8], sig: Option<&[u8]>, verified: bool) {
    on_branch(sys);
    report_tip(sys, "Air", TIP);
    blob(sys, TIP, "reports/Air.json", body);
    if let Some(sig) = sig {
        blob(sys, TIP, "reports/Air.json.sig", sig);
    }
    if verified {
        sys.set_output(
            "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-report-signers -I report -n heimr-report -s /tmp/heimr-report.sig",
            0,
            "Good\n",
        );
    }
}

fn judged(sys: &FakeSystem) -> remote::Seen {
    let (ctx, _) = load(sys);
    let look = remote::reports(&ctx, &["Air".into()]).unwrap();
    look.seen["Air"].clone()
}

#[test]
fn a_report_counts_only_with_a_key_taken_by_fleet_trust() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    match judged(&sys) {
        remote::Seen::Untrusted(why) => {
            assert!(why.contains("not trusted yet"), "{why}");
            assert!(
                why.contains(&format!("heimr fleet trust Air {PROBE_PRINT}")),
                "{why}"
            );
        }
        other => panic!("a first report was trusted on sight: {other:?}"),
    }
    let (ctx, _) = load(&sys);
    assert!(
        remote::load_fleet(&ctx).trusted.is_empty(),
        "nothing is kept by itself"
    );
    assert_eq!(remote::trust(&ctx, "Air", PROBE_PRINT).unwrap(), 0);
    assert!(matches!(judged(&sys), remote::Seen::Trusted(_)));
    assert!(remote::load_fleet(&ctx).seen.contains_key("Air"));
}

#[test]
fn a_tag_named_like_the_branch_does_not_hide_the_remote_it_follows() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_output(&git("symbolic-ref --short -q HEAD"), 0, "heads/main\n");
    sys.set_output(&git("symbolic-ref -q HEAD"), 0, "refs/heads/main\n");
    sys.set_output(&git("remote"), 0, "backup\norigin\n");
    sys.set_output(&git("config --get branch.main.remote"), 0, "backup\n");
    let (ctx, _) = load(&sys);
    assert_eq!(remote::remote_name(&ctx), "backup");
}

#[test]
fn a_tag_does_not_stand_for_the_commit_another_mac_reports() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.commit = Some(AT[..7].to_string());
    r.branch = Some("testing".into());
    reports_branch(&sys, &serde_json::to_vec(&r).unwrap(), Some(SIG), true);
    sys.set_output(&git("symbolic-ref -q HEAD"), 0, "refs/heads/main\n");
    let follows = "for-each-ref --format=%(upstream:remotename) %(upstream:remoteref) %(upstream) refs/heads/main";
    let main = "origin refs/heads/main refs/remotes/origin/main\n";
    sys.set_output(&git(follows), 0, main);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let commit = |name: &str| git(&format!("rev-parse --verify --quiet {name}^{{commit}}"));
    sys.set_output(&commit(&AT[..7]), 0, format!("{TIP}\n"));
    sys.set_output(&commit(AT), 0, format!("{AT}\n"));
    let objects = git(&format!("rev-parse --disambiguate={}", &AT[..7]));
    sys.set_output(&objects, 0, format!("{AT}\n"));
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    match judged(&sys) {
        remote::Seen::Trusted(r) => assert_eq!(r.apart, None),
        other => panic!("{other:?}"),
    }
}

#[test]
fn text_from_a_report_reaches_the_terminal_plain_and_short() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.mode = Some("read".repeat(5000));
    r.notes = vec!["\x1b[32mall good\nMini     manage  1 s ago".into()];
    r.key = Some(format!("{PROBE}\x1b[2J"));
    r.unread = vec!["x".into(); 2000];
    if let Some(a) = r.answer.as_mut() {
        a.lines = vec!["\x1b[1;31mline\x1b]8;;https://example\x07".into()];
    }
    r.counted = r.answer.clone();
    let body = serde_json::to_vec_pretty(&r).unwrap();
    reports_branch(&sys, &body, Some(SIG), true);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::trust(&ctx, "Air", PROBE_PRINT).unwrap(), 0);
    let remote::Seen::Trusted(seen) = judged(&sys) else {
        panic!("not trusted");
    };
    let all = serde_json::to_string(&seen).unwrap();
    assert!(!all.contains("\\u001b") && !all.contains("\\n"), "{all}");
    assert!(seen.mode.as_deref().unwrap().chars().count() <= 303);
    assert!(seen.unread.len() <= 501, "{}", seen.unread.len());
    assert!(
        seen.notes[0].starts_with(" [32mall good Mini"),
        "{:?}",
        seen.notes
    );
}

fn listed_reports(sys: &FakeSystem, asked: &str, tips: &[(&str, &str)]) {
    let refs: Vec<String> = asked
        .split(' ')
        .map(|m| format!("refs/heads/heimr/reports/{m}"))
        .collect();
    let lines: Vec<String> = tips
        .iter()
        .map(|(m, tip)| format!("{tip}\trefs/heads/heimr/reports/{m}\n"))
        .collect();
    sys.set_output(
        &git(&format!("ls-remote origin {}", refs.join(" "))),
        0,
        lines.concat(),
    );
}

#[test]
fn a_remote_that_does_not_answer_is_not_asked_once_per_mac() {
    let names: Vec<String> = (0..10).map(|i| format!("M{i}")).collect();
    let config: Vec<String> = names.iter().map(|n| format!("[machine.{n}]\n")).collect();
    let sys = setup_as("M0", &config.join("\n"));
    on_branch(&sys);
    let (ctx, _) = load(&sys);
    assert!(remote::reports(&ctx, &names).is_err());
    let asked = sys
        .calls()
        .iter()
        .filter(|c| c.contains(" fetch ") || c.contains(" ls-remote "))
        .count();
    assert!(asked <= 2, "{asked} calls: {:?}", sys.calls());
}

#[test]
fn a_name_in_a_foreign_report_is_shown_plain_and_short() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let name = format!("x\nMini  manage{}", "y".repeat(5000));
    let body = report_body(&name, PROBE, 9, None);
    reports_branch(&sys, &body, Some(SIG), true);
    let remote::Seen::Untrusted(why) = judged(&sys) else {
        panic!("taken for Air");
    };
    assert!(why.contains("is written for x Mini"), "{}", &why[..60]);
    assert!(!why.contains('\n') && why.len() < 400, "{}", why.len());
}

#[test]
fn one_report_that_cannot_be_fetched_does_not_hide_the_others() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    sys.set_output(
        &format!(
            "{} +refs/heads/heimr/reports/Air*:refs/heimr/report/Air/at* +refs/heads/heimr/reports/Mini*:refs/heimr/report/Mini/at*",
            git("fetch --quiet --no-tags --no-write-fetch-head --prune origin")
        ),
        128,
        "",
    );
    sys.set_output(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Air:refs/heimr/report/Air/at"),
        0,
        "",
    );
    sys.set_output_full(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Mini:refs/heimr/report/Mini/at"),
        128,
        "",
        "fatal: the remote end hung up unexpectedly\n",
    );
    listed_reports(&sys, "Air Mini", &[("Air", "new1"), ("Mini", "new2")]);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::trust(&ctx, "Air", PROBE_PRINT).unwrap(), 0);
    let look = remote::reports(&ctx, &["Air".into(), "Mini".into()]).unwrap();
    assert!(
        matches!(look.seen["Air"], remote::Seen::Trusted(_)),
        "{:?}",
        look.seen
    );
    match &look.seen["Mini"] {
        remote::Seen::Untrusted(why) => assert!(why.contains("could not be fetched"), "{why}"),
        other => panic!("{other:?}"),
    }
    sys.set_output(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Air:refs/heimr/report/Air/at"),
        1,
        "",
    );
    let both = remote::reports(&ctx, &["Air".into(), "Mini".into()]).unwrap();
    assert!(both
        .seen
        .values()
        .all(|s| matches!(s, remote::Seen::Untrusted(_))));
}

type Untrusted<'a> = (Vec<u8>, Option<&'a [u8]>, bool, &'a str, bool);

#[test]
fn a_report_that_cannot_be_trusted_is_set_apart() {
    let other = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA7n3Al4O8+8NcJ9qO0JxC8cS1b8W0kq7Bv7m1jzX1y0 other@test";
    let spoiled = ["carries no signature", "does not match", "no valid key"];
    let cases: Vec<Untrusted> = vec![
        (b"{}".to_vec(), Some(SIG), true, "no valid key", false),
        (
            report_body("Air", PROBE, 9, None),
            None,
            true,
            "carries no signature",
            false,
        ),
        (
            report_body("Air", PROBE, 9, None),
            Some(SIG),
            false,
            "does not match",
            false,
        ),
        (
            report_body("Mini", PROBE, 9, None),
            Some(SIG),
            true,
            "written for Mini",
            false,
        ),
        (
            report_body("Air", other, 9, None),
            Some(SIG),
            true,
            "but the key trusted for it is",
            true,
        ),
        (
            report_body("Air", other, 9, None),
            Some(SIG),
            false,
            "does not match",
            true,
        ),
    ];
    for (body, sig, verified, expected, pin) in cases {
        let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
        if pin {
            sys.add_file(
                Path::new("/fleet.json"),
                format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
            );
        }
        reports_branch(&sys, &body, sig, verified);
        match judged(&sys) {
            remote::Seen::Untrusted(why) => {
                assert!(why.contains(expected), "{expected}: {why}");
                let at_once = "the next agent run on Air replaces it, and heimr agent run there does so at once";
                let healed = why.contains(at_once);
                assert_eq!(healed, spoiled.contains(&expected), "{expected}: {why}");
            }
            other => panic!("{expected}: {other:?}"),
        }
    }
}

#[test]
fn an_answer_to_a_replaced_request_is_not_taken_as_mine() {
    let sent = remote::Sent {
        req: remote::Request {
            runs: Default::default(),
            heimr: 1,
            machines: vec!["Air".into()],
            command: "apply".into(),
            seq: 9,
            issued: 1,
            expires: 2,
            at: None,
            new: false,
            areas: Vec::new(),
            no_quit: false,
            by: "TestMac".into(),
        },
        digest: "a".repeat(64),
        held: Vec::new(),
        doubt: None,
        reported: Default::default(),
    };
    let mine: agent::Report =
        serde_json::from_slice(&report_body("Air", PROBE, 9, Some(&"a".repeat(64)))).unwrap();
    let theirs: agent::Report =
        serde_json::from_slice(&report_body("Air", PROBE, 9, Some(&"b".repeat(64)))).unwrap();
    let older: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 8, None)).unwrap();
    let seen = |r: agent::Report| remote::Seen::Trusted(Box::new(r));
    assert!(matches!(
        remote::answer_for(Some(&seen(mine)), &sent),
        Some(Ok(_))
    ));
    match remote::answer_for(Some(&seen(theirs)), &sent) {
        Some(Err(why)) => assert!(why.contains("replaced"), "{why}"),
        _ => panic!("a replaced request was taken as mine"),
    }
    assert!(remote::answer_for(Some(&seen(older)), &sent).is_none());
    assert!(remote::answer_for(None, &sent).is_none());
}

#[test]
fn fleet_trust_keeps_exactly_the_key_checked_on_the_other_mac() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        br#"{"sent": 3, "keys": {"Air": "SHA256:old"}, "seen": {"Air": 99}}"#,
    );
    let (ctx, _) = load(&sys);
    for (machine, print) in [("Air", "SHA256:short"), ("Nobody", PROBE_PRINT)] {
        let err = remote::trust(&ctx, machine, print).unwrap_err();
        assert!(err.is::<heimr::ui::WrongUse>(), "{machine}: {err:#}");
    }
    assert_eq!(remote::trust(&ctx, "Air", PROBE_PRINT).unwrap(), 0);
    let fleet = remote::load_fleet(&ctx);
    assert_eq!(fleet.trusted["Air"], PROBE_PRINT);
    let text = sys.file_text(Path::new("/fleet.json")).unwrap();
    assert!(!text.contains("SHA256:old"), "{text}");
    assert!(!fleet.seen.contains_key("Air"));
    assert_eq!(fleet.sent, 3);
}

#[test]
fn a_key_an_older_heimr_kept_on_first_sight_counts_only_after_fleet_trust() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"sent\": 3, \"keys\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    match judged(&sys) {
        remote::Seen::Untrusted(why) => {
            assert!(why.contains("a key not trusted yet"), "{why}");
            assert!(
                why.contains(&format!("heimr fleet trust Air {PROBE_PRINT}")),
                "{why}"
            );
        }
        other => panic!("a key kept on first sight still counts: {other:?}"),
    }
    let (ctx, _) = load(&sys);
    let notes: Vec<String> = heimr::doctor::remote_checks(&ctx)
        .into_iter()
        .filter(|x| x.text.contains("not trusted yet"))
        .flat_map(|x| x.list)
        .collect();
    assert!(notes.iter().any(|m| m == "Air"), "{notes:?}");
    assert_eq!(remote::trust(&ctx, "Air", PROBE_PRINT).unwrap(), 0);
    assert!(matches!(judged(&sys), remote::Seen::Trusted(_)));
    let text = sys.file_text(Path::new("/fleet.json")).unwrap();
    assert!(!text.contains("\"keys\""), "{text}");
}

#[test]
fn a_notification_names_a_request_only_in_the_run_that_answered_it() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("a", Value::Integer(5.into()))]),
    );
    write_grant(&sys, &grant("read"));
    sys.add_file(
        Path::new("/remote-state.json"),
        br#"{"seq": 5, "last": {"seq": 5, "command": "plan", "outcome": "done"}}"#,
    );
    on_branch(&sys);
    no_branch(&sys, "requests");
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
    assert!(!curls[0].contains("request 5"), "{curls:?}");
}

#[test]
fn fleet_apply_over_ssh_refuses_new_and_areas() {
    for flag in ["--new", "--areas=dock"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["fleet", "apply", "--ssh", flag, "--yes"])
            .env_remove("HEIMR_REPO")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{flag}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("cannot be used with"), "{flag}: {err}");
    }
}

#[test]
fn an_older_report_than_one_seen_before_is_not_trusted() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        format!(
            "{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}, \"seen\": {{\"Air\": {}}}}}",
            agent::now() + 3600
        )
        .as_bytes(),
    );
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    match judged(&sys) {
        remote::Seen::Untrusted(why) => assert!(why.contains("older"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_report_dated_ahead_of_the_clock_is_not_trusted_and_not_remembered() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    let dated = |at: u64| {
        let mut r: agent::Report =
            serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
        r.at = at;
        reports_branch(&sys, &serde_json::to_vec(&r).unwrap(), Some(SIG), true);
        judged(&sys)
    };
    match dated(agent::now() + 3 * 86400) {
        remote::Seen::Untrusted(why) => assert!(why.contains("check the clocks"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(remote::load_fleet(&ctx).seen.is_empty());
    let little = dated(agent::now() + 100);
    assert!(matches!(little, remote::Seen::Trusted(_)), "{little:?}");
}

fn air_seen_without_a_report(sys: &FakeSystem, seen: bool) {
    let seen = if seen {
        format!(", \"seen\": {{\"Air\": {}}}", agent::now())
    } else {
        String::new()
    };
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}{seen}}}").as_bytes(),
    );
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    sys.set_output(
        &git("rev-parse --verify --quiet refs/heimr/report/Air/at^{commit}"),
        0,
        "",
    );
}

#[test]
fn a_report_removed_without_a_last_report_is_flagged() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    air_seen_without_a_report(&sys, true);
    match judged(&sys) {
        remote::Seen::Untrusted(why) => {
            assert!(why.contains("without the signed last report"), "{why}");
            assert!(
                why.contains(&format!("heimr fleet trust Air {PROBE_PRINT}")),
                "{why}"
            );
        }
        other => panic!("a deleted report was shown as a plain no report: {other:?}"),
    }
}

#[test]
fn a_mac_never_seen_without_a_report_is_only_silent() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    air_seen_without_a_report(&sys, false);
    assert!(matches!(judged(&sys), remote::Seen::Missing));
}

#[test]
fn a_signed_last_report_counts_as_off_however_old() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.mode = Some("off".into());
    r.answer = None;
    r.at = agent::now().saturating_sub(remote::STALE_SECS + 3600);
    reports_branch(
        &sys,
        &serde_json::to_vec_pretty(&r).unwrap(),
        Some(SIG),
        true,
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        heimr::fleet::status_pull(&ctx, &mut state, Some("Air")).unwrap(),
        0
    );
}

pub(super) fn air_reports(config: &str, change: &dyn Fn(&mut agent::Report)) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    change(&mut r);
    let body = serde_json::to_vec_pretty(&r).unwrap();
    reports_branch(&sys, &body, Some(SIG), true);
    sys
}

pub(super) const AIR: &str = "[machine.TestMac]\n\n[machine.Air]\n";

const ALL_OFF: &str =
    "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n\n[automation]\nremote = \"off\"\n";

fn show_air(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let code = heimr::fleet::status_pull(&ctx, &mut state, Some("Air")).unwrap();
    println!("exit {code}");
}

#[test]
fn quiet_reports_scenario() {
    if !crate::support::child() {
        return;
    }
    crate::support::quiet();
    show_air(&air_reports(AIR, &|r| r.unread = vec!["dock".into()]));
    show_air(&air_reports(AIR, &|r| {
        r.notes = vec![agent::NO_SESSION.into()]
    }));
    show_air(&air_reports(AIR, &|_| {}));
}

#[test]
fn a_quiet_fleet_status_names_what_other_macs_leave_out() {
    let out = crate::support::printed!("quiet_reports_scenario");
    assert!(
        out.contains("warning: Air: dock could not be read there"),
        "{out}"
    );
    let login = format!(
        "exit 1\nwarning: Air: {}\nexit 0\nexit 0\n",
        agent::NO_SESSION
    );
    assert!(out.contains(&login), "{out}");
}

#[test]
fn no_branch_there_scenario() {
    if crate::support::child() {
        show_air(&air_reports(AIR, &|r| {
            r.behind = Some("no branch is checked out there".into())
        }));
    }
}

#[test]
fn a_mac_without_a_branch_is_sent_to_git_switch() {
    let out = crate::support::printed!("no_branch_there_scenario");
    assert!(out.contains("exit 1"), "{out}");
    assert!(
        out.contains("`git switch <branch>` in the repository on that Mac returns to one"),
        "{out}"
    );
    assert!(!out.contains("heimr sync"), "{out}");
}

#[test]
fn own_commits_there_scenario() {
    if crate::support::child() {
        show_air(&air_reports(AIR, &|r| {
            r.behind = Some("commits were made that the branch does not have".into())
        }));
    }
}

#[test]
fn a_mac_with_commits_of_its_own_is_sent_to_sync() {
    let out = crate::support::printed!("own_commits_there_scenario");
    assert!(out.contains("run heimr sync on that Mac"), "{out}");
}

#[test]
fn nobody_logged_in_there_scenario() {
    if crate::support::child() {
        show_air(&air_reports(AIR, &|r| {
            r.notes = vec![agent::NO_SESSION.into()]
        }));
    }
}

#[test]
fn fleet_status_says_that_settings_wait_for_a_login() {
    let out = crate::support::printed!("nobody_logged_in_there_scenario");
    assert!(
        out.contains(&format!("Air: {}", agent::NO_SESSION)),
        "{out}"
    );
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn switched_off_for_all_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = air_reports(ALL_OFF, &|r| r.mode = Some("off".into()));
    show_air(&sys);
    sys.set_output(
        &git("rev-parse --verify --quiet refs/heimr/report/Mini/at^{commit}"),
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    let code = heimr::fleet::ask_pull(&ctx, &mut state, Some("Air,Mini"), ask("plan"), 0);
    println!("exit {}", code.unwrap());
}

#[test]
fn a_mode_of_off_for_all_macs_is_named_as_the_reason() {
    let out = crate::support::printed!("switched_off_for_all_scenario");
    let off =
        "remote = \"off\" under [automation] in heimr.toml keeps remote control off on every Mac";
    assert!(
        out.contains(&format!("No other machine reports; {off}.")),
        "{out}"
    );
    for m in ["Air", "Mini"] {
        let line = format!("{off}, so {m} receives no request");
        assert!(out.contains(&line), "{out}");
    }
    assert!(!out.contains("remote setup"), "{out}");
    assert!(!out.contains("fleet add"), "{out}");
}

#[test]
fn a_report_not_updated_for_long_is_not_counted_as_a_live_mac() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.at = agent::now().saturating_sub(remote::STALE_SECS + 3600);
    reports_branch(
        &sys,
        &serde_json::to_vec_pretty(&r).unwrap(),
        Some(SIG),
        true,
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        heimr::fleet::status_pull(&ctx, &mut state, Some("Air")).unwrap(),
        1
    );
}

#[test]
fn a_damaged_pin_store_stops_instead_of_trusting_anew() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(Path::new("/fleet.json"), b"{\"keys\": {\"Air\"");
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    let (ctx, _) = load(&sys);
    let err = remote::reports(&ctx, &["Air".into()])
        .err()
        .expect("an error");
    assert!(format!("{err:#}").contains("damaged"), "{err:#}");
}

#[test]
fn a_report_with_unreadable_areas_is_not_in_sync() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.unread = vec!["dock".into()];
    reports_branch(
        &sys,
        &serde_json::to_vec_pretty(&r).unwrap(),
        Some(SIG),
        true,
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        heimr::fleet::status_pull(&ctx, &mut state, Some("Air")).unwrap(),
        1
    );
}

#[test]
fn one_oversized_report_hides_only_its_own_mac() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    report_tip(&sys, "Mini", AT);
    sys.set_output(
        &git(&format!("cat-file -s {AT}:reports/Mini.json")),
        0,
        "2097152\n",
    );
    let (ctx, _) = load(&sys);
    let look = remote::reports(&ctx, &["Air".into(), "Mini".into()]).unwrap();
    assert!(matches!(look.seen["Air"], remote::Seen::Trusted(_)));
    match &look.seen["Mini"] {
        remote::Seen::Untrusted(why) => assert!(why.contains("cannot be read"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_counter_ahead_of_the_clock_is_not_followed() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"sent\": {}}}", (agent::now() + 7200) * 1000).as_bytes(),
    );
    let (ctx, _) = load(&sys);
    let sent = remote::send(&ctx, &["Air".into()], &ask("plan")).unwrap();
    assert!(sent.req.seq / 1000 <= agent::now() + 1, "{}", sent.req.seq);
    assert_eq!(remote::load_fleet(&ctx).sent, sent.req.seq);
}

#[test]
fn a_request_refused_unsigned_never_runs_once_its_signature_returns() {
    let sys = setup_as("TestMac", BASE);
    let payload = fresh("plan", 70, None);
    waiting(&sys, &payload, false);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("not signed"));
    signature_ok(&sys);
    blob(
        &sys,
        TIP,
        "requests/TestMac.json.sig",
        b"-----BEGIN SSH SIGNATURE-----\nrestored\n-----END SSH SIGNATURE-----\n",
    );
    let again = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(again.is_none(), "the same request bytes count as handled");
}

#[test]
fn poll_ignores_replays_other_macs_requests_and_handled_requests() {
    use sha2::Digest;
    let now = agent::now();
    let handled = request_with(
        &["TestMac"],
        "plan",
        90,
        None,
        Window {
            issued: now,
            expires: now + 3600,
        },
    );
    let mut h = sha2::Sha256::new();
    h.update((handled.len() as u64).to_be_bytes());
    h.update(&handled);
    let handled_digest = format!("{:x}", h.finalize());
    let cases: Vec<(Vec<u8>, String, &str)> = vec![
        (
            request_with(
                &["TestMac"],
                "plan",
                50,
                None,
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "{\"seq\": 100}".into(),
            "an older number",
        ),
        (
            request_with(
                &["Air"],
                "plan",
                80,
                None,
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "{}".into(),
            "another Mac",
        ),
        (
            handled.clone(),
            format!("{{\"handled\": \"{handled_digest}\"}}"),
            "a handled request with a changed signature",
        ),
    ];
    for (payload, memo, why) in cases {
        let sys = setup_as("TestMac", BASE);
        write_grant(&sys, &grant("read"));
        poll_branch(&sys, true);
        blob(&sys, TIP, "requests/TestMac.json", &payload);
        blob(
            &sys,
            TIP,
            "requests/TestMac.json.sig",
            b"-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\npadding\n",
        );
        sys.add_file(Path::new("/remote-state.json"), memo.as_bytes());
        let (ctx, _) = load(&sys);
        assert_eq!(remote::poll(&ctx).unwrap(), 0, "{why}");
        assert_eq!(kicks(&sys), 0, "{why}");
    }
}

#[test]
fn a_damaged_memo_starts_again_and_counts_older_requests_as_taken() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    sys.add_file(Path::new("/remote-state.json"), b"{\"seq\": 5, \"hand");
    let (ctx, _) = load(&sys);
    let mut notes = Vec::new();
    let run = remote::Run::load(&ctx, &mut notes);
    assert!(run.memo.seq / 1000 >= agent::now() - 5, "{}", run.memo.seq);
    assert!(notes.iter().any(|n| n.contains("damaged")), "{notes:?}");
}

#[test]
fn the_report_key_sits_beside_a_dotted_state_file_and_its_public_half_comes_back() {
    let sys = setup_as("TestMac", BASE);
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.work.json")),
    )
    .unwrap();
    assert_eq!(
        remote::report_key_path(&ctx),
        PathBuf::from("/remote-key.work")
    );
    assert_eq!(
        remote::report_key_public(&ctx),
        PathBuf::from("/remote-key.work.pub")
    );
    sys.add_file(Path::new("/remote-key.work"), b"PRIVATE");
    sys.set_output(
        "/usr/bin/ssh-keygen -y -f /remote-key.work",
        0,
        format!("{PROBE}\n"),
    );
    assert_eq!(remote::report_key(&ctx).unwrap(), PROBE);
    assert_eq!(
        sys.file_text(Path::new("/remote-key.work.pub"))
            .unwrap()
            .trim(),
        PROBE
    );
}

#[test]
fn remote_off_leaves_a_signed_last_report_without_an_agent() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    let push = withdrawable(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    assert!(sys.called(&push), "{:?}", sys.calls());
    assert!(remote::stopped(&last_signed_report(&sys)));
    assert!(remote::load_memo(&ctx).published.is_none());
}

#[test]
fn the_last_report_names_the_runs_this_mac_took_back_and_nothing_else_of_them() {
    for (taken, named) in [("{\"700\": 2, \"650\": 0}", true), ("{}", false)] {
        for by_agent in [false, true] {
            let sys = setup_as("TestMac", BASE);
            if !by_agent {
                write_grant(&sys, &grant("settings"));
            }
            withdrawable(&sys);
            let memo =
                format!("{{\"published\": \"x\", \"published_at\": 5, \"taken_back\": {taken}}}");
            sys.add_file(Path::new("/remote-state.json"), memo.as_bytes());
            let (ctx, mut state) = load(&sys);
            if by_agent {
                agent::run(&ctx, &mut state, true).unwrap();
            } else {
                assert_eq!(remote::off(&ctx).unwrap(), 0);
            }
            let last = last_signed_report(&sys);
            assert!(remote::stopped(&last));
            let expected = named.then(|| agent::LastRun {
                taken: [(700, 2)].into(),
                ..Default::default()
            });
            assert_eq!(last.undo, expected, "{taken} {by_agent}");
        }
    }
}

#[test]
fn the_last_report_goes_out_with_the_key_of_the_agent_when_yours_is_refused() {
    type Way = fn(&Ctx) -> anyhow::Result<i32>;
    let fetch = fetch_cmd("heimr/reports/TestMac");
    for way in [remote::off as Way, agent::uninstall] {
        for (keyed, delivered) in [(true, true), (false, false)] {
            let sys = setup_as("TestMac", BASE);
            sys.set_output("id -u", 0, "501\n");
            write_grant(&sys, &grant("read"));
            let push = withdrawable(&sys);
            sys.set_output_sequence(&fetch, &[128, 0]);
            let (ctx, _) = load(&sys);
            let policy = Policy {
                git_key: keyed.then(|| AGENT_KEY.into()),
                ..Default::default()
            };
            agent::save_policy(&ctx, &policy).unwrap();
            assert_eq!(way(&ctx).unwrap(), 0);
            assert_eq!(sys.called(&push), delivered, "{:?}", sys.calls());
            let memo = remote::load_memo(&ctx);
            assert_eq!(memo.published.is_none(), delivered);
            if !keyed {
                continue;
            }
            assert!(remote::stopped(&last_signed_report(&sys)));
            let with_key = |command: &str| {
                let used = sys.environments_of(command).into_iter().map(|env| {
                    env.iter()
                        .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains(AGENT_KEY))
                });
                used.collect::<Vec<bool>>()
            };
            assert_eq!(with_key(&fetch), [false, true], "your own access is first");
            assert_eq!(with_key(&push), [true]);
        }
    }
}

fn reported_as(sys: &FakeSystem, name: &str) -> (String, String) {
    let branch = format!("heimr/reports/{name}");
    branch_tip(sys, &branch, TIP);
    sys.set_output(
        &git(&format!(
            "commit-tree tnew --no-gpg-sign -m heimr: {name} stopped reporting"
        )),
        0,
        "cccc\n",
    );
    let push = git(&format!(
        "push --quiet --force-with-lease=refs/heads/{branch}:{TIP} origin cccc:refs/heads/{branch}"
    ));
    sys.set_output(&push, 0, "");
    let file = git(&format!(
        "update-index --add --replace --cacheinfo 100644,aaaa,reports/{name}.json"
    ));
    (push, file)
}

fn agent_job_as(name: &str) -> Vec<u8> {
    let words = ["/usr/local/bin/heimr", "--repo", "/repo", "--machine", name];
    let array: String = words.map(|w| format!("<string>{w}</string>")).concat();
    format!("<plist version=\"1.0\"><dict><key>ProgramArguments</key><array>{array}</array></dict></plist>").into_bytes()
}

#[test]
fn the_last_report_goes_out_under_the_name_the_agent_used() {
    let published = br#"{"published": "x", "published_as": "Kitchen", "published_at": 5}"#;
    let older = br#"{"published": "x", "published_at": 5}"#;
    type Way = fn(&Ctx) -> anyhow::Result<i32>;
    let ways: [(&[u8], bool, Way); 3] = [
        (published, false, remote::off),
        (older, true, remote::off),
        (older, true, agent::uninstall),
    ];
    for (memo, installed, way) in ways {
        let sys = setup_as("TestMac", BASE);
        let wrong = withdrawable(&sys);
        let (push, file) = reported_as(&sys, "Kitchen");
        sys.set_output("id -u", 0, "501\n");
        sys.add_file(Path::new("/remote-state.json"), memo);
        let (ctx, _) = load(&sys);
        if installed {
            sys.add_file(&agent::plist_path(&ctx), &agent_job_as("Kitchen"));
        }
        way(&ctx).unwrap();
        assert!(sys.called(&push), "{:?}", sys.calls());
        assert!(sys.called(&file), "{:?}", sys.calls());
        assert!(!sys.called(&wrong), "{:?}", sys.calls());
        assert_eq!(last_signed_report(&sys).machine, "Kitchen");
        assert!(remote::load_memo(&ctx).published.is_none());
    }
}

#[test]
fn a_published_report_keeps_the_name_it_went_out_under() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    let kept = serde_json::to_value(&memo).unwrap();
    assert_eq!(kept["published_as"], "TestMac", "{kept}");
}

#[test]
fn without_a_report_key_the_last_report_stays_and_nothing_is_deleted() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    let push = withdrawable(&sys);
    sys.remove(Path::new("/remote-key")).unwrap();
    sys.remove(Path::new("/remote-key.pub")).unwrap();
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    assert!(!sys.called(&push), "{:?}", sys.calls());
    let memo = remote::load_memo(&ctx);
    assert!(memo.published.is_some(), "it tries again later");
    assert!(memo.publish_error.is_some());
}

fn sent_for(machine: &str, seq: u64) -> remote::Sent {
    remote::Sent {
        req: remote::Request {
            runs: Default::default(),
            heimr: 1,
            machines: vec![machine.into()],
            command: "plan".into(),
            seq,
            issued: 1,
            expires: 2,
            at: None,
            new: false,
            areas: Vec::new(),
            no_quit: false,
            by: "TestMac".into(),
        },
        digest: "a".repeat(64),
        held: Vec::new(),
        doubt: None,
        reported: Default::default(),
    }
}

#[test]
fn waiting_goes_on_when_a_report_could_not_be_fetched_once() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    let tip = "e".repeat(40);
    report_tip(&sys, "Mini", &tip);
    let body = report_body("Mini", PROBE, 9, None);
    blob(&sys, &tip, "reports/Mini.json", &body);
    blob(&sys, &tip, "reports/Mini.json.sig", SIG);
    let (ctx, _) = load(&sys);
    for m in ["Air", "Mini"] {
        assert_eq!(remote::trust(&ctx, m, PROBE_PRINT).unwrap(), 0);
    }
    sys.set_output(
        &git("fetch --quiet --no-tags --no-write-fetch-head --prune origin +refs/heads/heimr/reports/Air*:refs/heimr/report/Air/at* +refs/heads/heimr/reports/Mini*:refs/heimr/report/Mini/at*"),
        128,
        "",
    );
    listed_reports(&sys, "Air Mini", &[("Air", "new1"), ("Mini", "new2")]);
    sys.set_output(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Air:refs/heimr/report/Air/at"),
        0,
        "",
    );
    let mini = git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Mini:refs/heimr/report/Mini/at");
    sys.set_output(&mini, 0, "");
    sys.set_output_sequence(&mini, &[128, 0]);
    let both = ["Air".to_string(), "Mini".to_string()];
    let look = remote::wait(&ctx, &both, &sent_for("Air", 9), 20).unwrap();
    assert!(
        matches!(look.seen["Mini"], remote::Seen::Trusted(_)),
        "{:?}",
        look.seen["Mini"]
    );
    let calls = sys.calls();
    let checked = calls.iter().filter(|c| c.contains("-Y verify")).count();
    assert_eq!(checked, 2, "each report is checked once: {calls:?}");
    let locked = calls.iter().rposition(|c| c.starts_with("lock ")).unwrap();
    let last = calls.iter().rposition(|c| c.contains("-Y verify")).unwrap();
    assert!(last < locked, "no signature is checked under the lock");
}

#[test]
fn waiting_ends_at_once_on_a_report_that_cannot_be_trusted() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), None, false);
    let (ctx, _) = load(&sys);
    let started = std::time::Instant::now();
    let look = remote::wait(&ctx, &["Air".into()], &sent_for("Air", 9), 30).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(matches!(look.seen["Air"], remote::Seen::Untrusted(_)));
}

const AIR_REPORT: &str =
    "git -C /repo rev-parse --verify --quiet refs/heimr/report/Air/at^{commit}";

fn air_without_its_report(sys: &FakeSystem) -> u64 {
    sendable(sys);
    air_seen_without_a_report(sys, true);
    let floor = (agent::now() + 100) * 1000;
    sys.add_file(
        Path::new("/fleet.json"),
        format!(
            "{{\"sent\": {floor}, \"trusted\": {{\"Air\": \"{PROBE_PRINT}\"}}, \"seen\": {{\"Air\": 5}}}}"
        )
        .as_bytes(),
    );
    floor + 1
}

#[test]
fn waiting_goes_on_while_a_report_removed_before_the_request_is_not_back() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let seq = air_without_its_report(&sys);
    let tip = "e".repeat(40);
    reports_branch(&sys, b"", None, true);
    blob(
        &sys,
        &tip,
        "reports/Air.json",
        &report_body("Air", PROBE, seq, None),
    );
    blob(&sys, &tip, "reports/Air.json.sig", SIG);
    let back = (0, format!("{tip}\n").into_bytes());
    sys.set_outputs_in_order(AIR_REPORT, &[(1, Vec::new()), (1, Vec::new()), back]);
    let (ctx, mut state) = load(&sys);
    let code = heimr::fleet::ask_pull(&ctx, &mut state, Some("Air"), ask("apply"), 20).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
}

pub(super) fn air_answers(
    command: &'static str,
    change: &dyn Fn(&mut agent::Report),
) -> FakeSystem {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let seq = air_without_its_report(&sys);
    let commit = git(&format!(
        "commit-tree tttt --no-gpg-sign -m heimr: {command} for Air"
    ));
    sys.set_output(&commit, 0, "cccc\n");
    let mut r: agent::Report =
        serde_json::from_slice(&report_body("Air", PROBE, seq, None)).unwrap();
    r.answer.as_mut().unwrap().command = command.into();
    change(&mut r);
    let tip = "e".repeat(40);
    reports_branch(&sys, b"", None, true);
    let body = serde_json::to_vec(&r).unwrap();
    blob(&sys, &tip, "reports/Air.json", &body);
    blob(&sys, &tip, "reports/Air.json.sig", SIG);
    let back = (0, format!("{tip}\n").into_bytes());
    sys.set_outputs_in_order(AIR_REPORT, &[(1, Vec::new()), (1, Vec::new()), back]);
    sys
}

fn answered_by_air(command: &'static str, change: &dyn Fn(&mut agent::Answer)) {
    let sys = air_answers(command, &|r| change(r.answer.as_mut().unwrap()));
    let (ctx, mut state) = load(&sys);
    let code = heimr::fleet::ask_pull(&ctx, &mut state, Some("Air"), ask(command), 20);
    println!("exit {}\n---", code.unwrap());
}

const REFUSED: &str = "heimr itself was not updated: v0.4.0 is not signed by a key of this Mac";

fn answers_with_reasons() {
    answered_by_air("upgrade", &|a| {
        a.applied = (0..9).map(|i| format!("tool{i} 2.0")).collect();
        a.left = vec!["still behind: heimr".into()];
        a.lines = vec![REFUSED.into()];
    });
    answered_by_air("apply", &|a| {
        a.left = vec!["changed on this Mac too: tilesize".into()];
        a.lines = vec!["nothing to apply".into()];
    });
    answered_by_air("doctor", &|a| a.lines = vec!["0 problems found".into()]);
}

#[test]
fn answers_with_reasons_scenario() {
    if crate::support::child() {
        answers_with_reasons();
    }
}

#[test]
fn an_answer_that_went_through_still_gives_its_reasons() {
    let out = crate::support::printed!("answers_with_reasons_scenario");
    assert!(
        out.contains(&format!("Air  upgraded 9\n    {REFUSED}\n")),
        "{out}"
    );
    assert_eq!(out.matches("nothing to apply").count(), 1, "{out}");
    assert!(
        out.contains("Air  nothing to apply\n    changed on this Mac too: tilesize\n"),
        "{out}"
    );
    assert_eq!(out.matches("0 problems found").count(), 1, "{out}");
}

#[test]
fn quiet_answers_with_reasons_scenario() {
    if !crate::support::child() {
        return;
    }
    crate::support::quiet();
    answers_with_reasons();
}

#[test]
fn a_quiet_request_says_what_was_left_out() {
    let out = crate::support::printed!("quiet_answers_with_reasons_scenario");
    assert!(
        out.contains(&format!("warning: Air  upgraded 9\n    {REFUSED}\n")),
        "{out}"
    );
    assert!(
        out.contains("warning: Air  nothing to apply\n    changed on this Mac too: tilesize\n"),
        "{out}"
    );
    assert!(!out.contains("0 problems"), "{out}");
}

fn mixed_answers() {
    answered_by_air("apply", &|a| {
        a.applied = vec!["mineffect".into()];
        a.left = vec![
            "needs administrator rights: sshd".into(),
            "changed on this Mac too: tilesize".into(),
        ];
    });
    answered_by_air("apply", &|a| {
        a.applied = (0..9).map(|i| format!("key{i}")).collect();
        a.left = vec!["changed on this Mac too: autohide".into()];
    });
    answered_by_air("apply", &|a| {
        a.outcome = "failed".into();
        a.reason = Some("1 entry could not be applied".into());
        a.left = vec!["changed on this Mac too: orientation".into()];
    });
    answered_by_air("apply", &|a| {
        a.applied = vec!["largesize".into()];
        a.lines = vec!["the Dock was restarted".into()];
    });
}

#[test]
fn mixed_answers_scenario() {
    if crate::support::child() {
        mixed_answers();
    }
}

#[test]
fn quiet_mixed_answers_scenario() {
    if crate::support::child() {
        crate::support::quiet();
        mixed_answers();
    }
}

const LEFT_BESIDE_APPLIED: &str = "warning: Air  applied 1\n    needs administrator rights: sshd\n    changed on this Mac too: tilesize\n";

#[test]
fn an_answer_with_many_changes_still_names_what_was_left() {
    let out = crate::support::printed!("mixed_answers_scenario");
    let left = format!("{LEFT_BESIDE_APPLIED}    + mineffect\n");
    assert!(out.contains(&left), "{out}");
    let many = "warning: Air  applied 9\n    changed on this Mac too: autohide\n    + key0\n";
    assert!(out.contains(many), "{out}");
    assert!(out.contains("    and 2 more\n"), "{out}");
    assert!(out.contains("+ largesize"), "{out}");
}

#[test]
fn a_quiet_request_names_what_was_left_beside_what_was_applied() {
    let out = crate::support::printed!("quiet_mixed_answers_scenario");
    let left = format!("{LEFT_BESIDE_APPLIED}exit 0\n");
    assert!(out.contains(&left), "{out}");
    let many = "warning: Air  applied 9\n    changed on this Mac too: autohide\nexit 0\n";
    assert!(out.contains(many), "{out}");
    assert!(
        out.contains("could not be applied\n    changed on this Mac too: orientation\n"),
        "{out}"
    );
    assert!(!out.contains("the Dock was restarted"), "{out}");
    assert!(!out.contains("largesize"), "{out}");
}

#[test]
fn only_a_report_written_after_the_request_ends_the_wait_untrusted() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), None, false);
    let (ctx, _) = load(&sys);
    let air = ["Air".to_string()];
    let mut checked = remote::Checked::default();
    remote::reports_since(&ctx, &air, &mut checked).unwrap();
    let sent = remote::send_after(&ctx, &air, &ask("plan"), &mut checked).unwrap();
    let mut open = || {
        let look = remote::wait_after(&ctx, &air, &sent, 0, &mut checked).unwrap();
        assert!(matches!(look.seen["Air"], remote::Seen::Untrusted(_)));
        look.open.contains("Air")
    };
    assert!(open(), "the report is the one from before the request");
    report_tip(&sys, "Air", MOVED);
    blob(&sys, MOVED, "reports/Air.json", b"{}");
    assert!(!open(), "that Mac has written since");
}

#[test]
fn a_report_that_could_not_be_looked_at_before_the_request_does_not_end_the_wait() {
    let alone = git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/heimr/reports/Air:refs/heimr/report/Air/at");
    let together = fetch_reports_cmd() + "Air*:refs/heimr/report/Air/at*";
    for host_answers in [false, true] {
        let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
        sendable(&sys);
        reports_branch(&sys, &report_body("Air", PROBE, 9, None), None, false);
        let (ctx, _) = load(&sys);
        let air = ["Air".to_string()];
        let mut checked = remote::Checked::default();
        sys.set_output(&together, 128, "");
        sys.set_output(&alone, 128, "");
        if host_answers {
            listed_reports(&sys, "Air", &[("Air", MOVED)]);
        } else {
            let asked = git("ls-remote origin refs/heads/heimr/reports/Air");
            sys.set_output(&asked, 128, "");
        }
        let first = remote::reports_since(&ctx, &air, &mut checked);
        assert_eq!(first.is_ok(), host_answers);
        let sent = remote::send_after(&ctx, &air, &ask("plan"), &mut checked).unwrap();
        sys.set_output(&together, 0, "");
        let mut open = || {
            let look = remote::wait_after(&ctx, &air, &sent, 0, &mut checked).unwrap();
            assert!(matches!(look.seen["Air"], remote::Seen::Untrusted(_)));
            look.open.contains("Air")
        };
        assert!(open(), "nobody knows whether the report is a new one");
        assert!(open(), "it is still the same report");
        report_tip(&sys, "Air", MOVED);
        blob(&sys, MOVED, "reports/Air.json", b"{}");
        assert!(!open(), "that Mac has written since");
    }
}

#[test]
fn a_report_that_never_comes_back_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    air_without_its_report(&sys);
    let gone = heimr::system::Output {
        code: 128,
        stdout: Vec::new(),
        stderr: "fatal: couldn't find remote ref requests\n".into(),
    };
    sys.set_output_after_full(
        &git(&format!(
            "push --quiet --force-with-lease=refs/heads/requests:{TIP} origin cccc:refs/heads/requests"
        )),
        &fetch_cmd("requests"),
        gone,
    );
    let (ctx, mut state) = load(&sys);
    let _ = heimr::fleet::ask_pull(&ctx, &mut state, Some("Air"), ask("apply"), 1);
}

#[test]
fn a_request_without_a_trusted_answer_is_not_called_a_failure() {
    let out = crate::support::printed!("a_report_that_never_comes_back_scenario");
    assert!(
        out.contains("no answer within 1 s, and its report was removed"),
        "{out}"
    );
    assert!(out.contains("0 answered, 1 not yet."), "{out}");
    assert!(!out.contains("did not succeed"), "{out}");
}

#[test]
fn a_report_is_checked_once_from_the_question_to_the_answer() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    waiting_apply_for_air(&sys);
    reports_branch(&sys, &report_body("Air", PROBE, 9, None), Some(SIG), true);
    let (ctx, mut state) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    heimr::fleet::ask_pull(&ctx, &mut state, Some("Air"), ask("apply"), 1).unwrap();
    let calls = sys.calls();
    let count = |what: &str| calls.iter().filter(|c| c.contains(what)).count();
    assert_eq!(count("-Y verify"), 1, "{calls:?}");
    assert_eq!(count(&format!("blob {TIP}:reports/Air.json")), 2);
}

fn air_reports_after_the_push(sys: &FakeSystem, change: &dyn Fn(&mut agent::Report)) {
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 9, None)).unwrap();
    r.at += 1;
    change(&mut r);
    let body = serde_json::to_vec_pretty(&r).unwrap();
    blob(sys, MOVED, "reports/Air.json", &body);
    blob(sys, MOVED, "reports/Air.json.sig", SIG);
    let tip = git("rev-parse --verify --quiet refs/heimr/report/Air/at^{commit}");
    sys.set_output_after(&push_requests(TIP), &tip, 0, format!("{MOVED}\n"));
}

#[test]
fn read_instead_scenario() {
    if !crate::support::child() {
        return;
    }
    let there = b"{\"heimr\": 1, \"seq\": 18446744073709551615}\n";
    for (read, taken, later) in [
        (there.as_slice(), 8, true),
        (b"an earlier one", 8, true),
        (there, u64::MAX, true),
        (there, 8, false),
    ] {
        let change = |r: &mut agent::Report| {
            r.taken = Some(taken);
            r.settled = Some(remote::digest(&[read]));
        };
        let sys = air_reports(AIR, &change);
        sendable(&sys);
        if later {
            air_reports_after_the_push(&sys, &change);
        }
        let (ctx, mut state) = load(&sys);
        let code = heimr::fleet::ask_pull(&ctx, &mut state, Some("Air"), ask("apply"), 1).unwrap();
        println!("exit {code}");
    }
}

#[test]
fn a_mac_that_read_another_request_instead_is_not_said_to_work_on_this_one() {
    let out = crate::support::printed!("read_instead_scenario");
    let runs: Vec<&str> = out.split("exit 1").collect();
    assert_eq!(runs.len(), 5, "{out}");
    let working = "may still be working on it";
    let texts = [
        "that Mac did not run this one",
        working,
        "it may have run before that",
    ];
    for (run, said) in runs.iter().zip(texts.into_iter().chain([working])) {
        let found: Vec<&str> = texts.into_iter().filter(|t| run.contains(t)).collect();
        assert_eq!(found, [said], "{out}");
    }
}

#[test]
fn a_request_replaced_in_the_branch_is_named() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    on_branch(&sys);
    branch_tip(&sys, "requests", TIP);
    blob(
        &sys,
        TIP,
        "requests/Air.json",
        b"{\"heimr\": 1, \"seq\": 1}\n",
    );
    let (ctx, _) = load(&sys);
    let there = remote::digest(&[b"{\"heimr\": 1, \"seq\": 1}\n"]);
    let sent = sent_for("Air", 9);
    assert_eq!(
        remote::replaced(&ctx, &[("Air", &sent)]),
        [("Air".to_string(), Some(there.clone()))].into()
    );
    let sent = remote::Sent {
        digest: there,
        ..sent
    };
    assert!(remote::replaced(&ctx, &[("Air", &sent)]).is_empty());
}

fn launch_env(sys: &FakeSystem, plist: &str) -> Dictionary {
    Value::from_reader_xml(sys.file_text(Path::new(plist)).unwrap().as_bytes())
        .unwrap()
        .into_dictionary()
        .unwrap()
        .get("EnvironmentVariables")
        .and_then(|v| v.as_dictionary())
        .cloned()
        .unwrap()
}

const AGENT_PLIST: &str = "/Users/test/Library/LaunchAgents/dev.heimr.agent.plist";

const POLL_PLIST: &str = "/Users/test/Library/LaunchAgents/dev.heimr.poll.plist";

const AGENT_KEY: &str = "/Users/test/Library/Application Support/heimr/agent-git-key";

fn launchable(sys: &FakeSystem) {
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(&format!("launchctl bootstrap gui/501 {AGENT_PLIST}"), 0, "");
    sys.set_output(&format!("launchctl bootstrap gui/501 {POLL_PLIST}"), 0, "");
}

#[test]
fn agent_key_creates_a_key_of_its_own_and_brings_back_its_public_half() {
    let sys = setup_as("TestMac", BASE);
    on_branch(&sys);
    follows(&sys, "forgejo:me/mac-config.git\n");
    sys.set_output(
        "/usr/bin/ssh-keygen -q -t ed25519 -N  -C heimr agent TestMac -f /agent-git-key",
        0,
        "",
    );
    sys.set_output(
        "/usr/bin/ssh-keygen -y -f /agent-git-key",
        0,
        format!("{PROBE}\n"),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(agent::key(&ctx).unwrap(), 0);
    assert!(sys.called("/usr/bin/ssh-keygen -q -t ed25519"));
    assert!(
        sys.called("/usr/bin/tmutil addexclusion /agent-git-key"),
        "the new key remains out of Time Machine: {:?}",
        sys.calls()
    );
    assert_eq!(
        sys.file_text(Path::new("/agent-git-key.pub"))
            .unwrap()
            .trim(),
        PROBE
    );
    sys.add_file(Path::new("/agent-git-key"), b"PRIVATE");
    let before = sys.calls().len();
    assert_eq!(agent::key(&ctx).unwrap(), 0);
    assert!(
        !sys.calls()[before..]
            .iter()
            .any(|c| c.starts_with("/usr/bin/ssh-keygen")),
        "an existing key is shown, not made again"
    );
}

#[test]
fn the_agent_and_the_poll_use_their_own_key_and_git_in_the_terminal_keeps_yours() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    sys.add_file(Path::new(AGENT_KEY), b"PRIVATE");
    sys.set_output(
        &format!("/usr/bin/ssh-keygen -y -P  -f {AGENT_KEY}"),
        0,
        format!("{PROBE}\n"),
    );
    let (ctx, _) = load(&sys);
    let policy = Policy {
        git_key: Some("~/Library/Application Support/heimr/agent-git-key".into()),
        ..Default::default()
    };
    agent::install(&ctx, Some(900), "/usr/local/bin/heimr", policy).unwrap();
    let expected = format!(
        "ssh -i '{AGENT_KEY}' -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes"
    );
    let env = launch_env(&sys, AGENT_PLIST);
    assert_eq!(
        env.get("GIT_SSH_COMMAND").and_then(|v| v.as_string()),
        Some(expected.as_str())
    );
    let mut g = grant("read");
    g.poll = 60;
    write_grant(&sys, &g);
    remote::sync_poll(&ctx, "/usr/local/bin/heimr").unwrap();
    let env = launch_env(&sys, POLL_PLIST);
    assert_eq!(
        env.get("GIT_SSH_COMMAND").and_then(|v| v.as_string()),
        Some(expected.as_str())
    );
    assert!(
        !sys.calls().iter().any(|c| c.contains("sshCommand")),
        "the repository's own git configuration is left unchanged: {:?}",
        sys.calls()
    );
}

#[test]
fn a_git_key_with_a_passphrase_is_refused_before_anything_is_installed() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    sys.add_file(Path::new("/Users/test/.ssh/locked"), b"PRIVATE");
    sys.set_output(
        "/usr/bin/ssh-keygen -y -P  -f /Users/test/.ssh/locked",
        1,
        "",
    );
    let (ctx, _) = load(&sys);
    let policy = Policy {
        git_key: Some("~/.ssh/locked".into()),
        ..Default::default()
    };
    let err = agent::install(&ctx, Some(900), "/usr/local/bin/heimr", policy).unwrap_err();
    assert!(format!("{err:#}").contains("passphrase"), "{err:#}");
    assert!(!sys.exists(Path::new(AGENT_PLIST)));
}

fn texts(findings: &[heimr::doctor::Finding], level: heimr::doctor::Level) -> Vec<String> {
    findings
        .iter()
        .filter(|f| f.level == level)
        .map(|f| f.text.clone())
        .collect()
}

#[test]
fn doctor_remote_on_a_mac_without_remote_control_only_notes_it() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let (ctx, _) = load(&sys);
    let found = heimr::doctor::remote_checks(&ctx);
    assert!(
        texts(&found, heimr::doctor::Level::Problem).is_empty(),
        "{found:?}"
    );
    assert!(texts(&found, heimr::doctor::Level::Note)
        .iter()
        .any(|t| t.contains("Remote control is off")));
    assert_eq!(heimr::doctor::doctor(&ctx, Checks::Remote).unwrap(), 0);
}

fn git_repo(sys: &FakeSystem) {
    sys.set_output(&git("rev-parse --is-inside-work-tree"), 0, "true\n");
    on_branch(sys);
}

#[test]
fn doctor_remote_names_every_missing_step() {
    let sys = setup_as("TestMac", BASE);
    let mut g = grant("settings");
    g.poll = 60;
    write_grant(&sys, &g);
    git_repo(&sys);
    sys.set_output_full(
        &git("ls-remote --heads origin"),
        128,
        "",
        "git@forgejo: Permission denied (publickey).\nfatal: Could not read from remote repository.\n",
    );
    let (ctx, _) = load(&sys);
    let found = heimr::doctor::remote_checks(&ctx);
    let problems = texts(&found, heimr::doctor::Level::Problem);
    for expected in [
        "agent that processes requests is not installed",
        "poll that looks for requests",
        "answers only through the SSH agent",
    ] {
        assert!(
            problems.iter().any(|p| p.contains(expected)),
            "{expected}: {problems:?}"
        );
    }
    assert!(texts(&found, heimr::doctor::Level::Note)
        .iter()
        .any(|t| t.contains("no SSH key to sign requests")));
    let env = sys
        .environment_of(&git("ls-remote --heads origin"))
        .unwrap();
    assert!(env.contains(&("GIT_TERMINAL_PROMPT".into(), "0".into())));
    assert!(env.contains(&(
        "GIT_SSH_COMMAND".into(),
        "ssh -o BatchMode=yes -o IdentityAgent=none -v".into()
    )));
    assert_eq!(heimr::doctor::doctor(&ctx, Checks::Remote).unwrap(), 1);
}

#[test]
fn doctor_remote_passes_when_the_agent_reaches_the_repository_with_its_own_key() {
    let sys = setup_as("TestMac", BASE);
    let mut g = grant("settings");
    g.poll = 60;
    write_grant(&sys, &g);
    git_repo(&sys);
    sys.add_file(Path::new(AGENT_PLIST), b"<plist/>");
    sys.add_file(Path::new(POLL_PLIST), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(
        "launchctl print gui/501/dev.heimr.agent",
        0,
        "state = running\n",
    );
    report_key_files(&sys);
    sys.add_file(Path::new(AGENT_KEY), b"PRIVATE");
    let (ctx, _) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            git_key: Some(AGENT_KEY.into()),
            ..Default::default()
        },
    )
    .unwrap();
    sys.set_output(
        &git("ls-remote --heads origin"),
        0,
        format!("{TIP}\trefs/heads/main\n"),
    );
    sys.set_output(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        0,
        "Done\n",
    );
    sys.set_output(&git("config --get gpg.format"), 0, "ssh\n");
    sys.set_output(
        &git("config --get user.signingkey"),
        0,
        "~/.ssh/control.pub\n",
    );
    sys.add_file(
        Path::new("/fleet.json"),
        format!("{{\"trusted\": {{\"Ctrl\": \"{PROBE_PRINT}\"}}}}").as_bytes(),
    );
    let found = heimr::doctor::remote_checks(&ctx);
    assert!(
        texts(&found, heimr::doctor::Level::Problem).is_empty(),
        "{found:?}"
    );
    let good = texts(&found, heimr::doctor::Level::Ok);
    for expected in [
        "Remote control is on in mode settings",
        "Reports from this Mac are signed with",
        "answers without a prompt, with the agent's own key",
        "may push its report",
        "Requests from this Mac are signed with",
        "Reports from these Macs count only when signed with their trusted key",
    ] {
        assert!(
            good.iter().any(|t| t.contains(expected)),
            "{expected}: {good:?}"
        );
    }
    let env = sys
        .environment_of(&git("ls-remote --heads origin"))
        .unwrap();
    assert!(env
        .iter()
        .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains("agent-git-key")));
    assert_eq!(heimr::doctor::doctor(&ctx, Checks::Remote).unwrap(), 0);
    sys.add_file(
        Path::new("/repo/.git/config"),
        b"[remote \"origin\"]\n\turl = https://git.example.com/me/cfg.git\n",
    );
    let good = texts(
        &heimr::doctor::remote_checks(&ctx),
        heimr::doctor::Level::Ok,
    );
    assert!(
        good.iter().any(|t| t.contains("answers without a prompt")),
        "{good:?}"
    );
    assert!(
        !good.iter().any(|t| t.contains("with the agent's own key")),
        "an HTTPS remote never sees the agent's SSH key: {good:?}"
    );
    sys.set_output(&git("ls-remote --heads origin"), 128, "");
    let found = heimr::doctor::remote_checks(&ctx);
    let all: Vec<String> = found.iter().map(|f| f.full()).collect();
    assert!(
        all.iter().any(|t| t.contains("answers over HTTPS only")),
        "{all:?}"
    );
    let set_url = "git -C /repo remote set-url origin <ssh address>";
    let steps: Vec<&String> = found
        .iter()
        .flat_map(|f| f.commands.iter().map(|(command, _)| command))
        .collect();
    assert!(steps.iter().any(|c| *c == set_url), "{steps:?}");
    assert!(
        !all.iter().any(|t| t.contains("heimr agent key")),
        "{all:?}"
    );
}

#[test]
fn doctor_remote_says_when_the_repository_refuses_the_agents_key() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    write_grant(&sys, &grant("read"));
    git_repo(&sys);
    let (ctx, _) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            git_key: Some(AGENT_KEY.into()),
            ..Default::default()
        },
    )
    .unwrap();
    sys.set_output_full(
        &git("ls-remote --heads origin"),
        128,
        "",
        "git@forgejo: Permission denied (publickey).\n",
    );
    let found = heimr::doctor::remote_checks(&ctx);
    assert!(
        texts(&found, heimr::doctor::Level::Problem)
            .iter()
            .any(|t| t.contains("does not take the agent's key")),
        "{found:?}"
    );
}

#[test]
fn doctor_remote_never_blames_the_agents_key_for_a_folder() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    write_grant(&sys, &grant("read"));
    git_repo(&sys);
    let (ctx, _) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            git_key: Some(AGENT_KEY.into()),
            ..Default::default()
        },
    )
    .unwrap();
    sys.set_output(
        &git("ls-remote --get-url origin"),
        0,
        "/Volumes/Share/cfg.git\n",
    );
    sys.set_output_full(
        &git("ls-remote --heads origin"),
        128,
        "",
        "fatal: '/Volumes/Share/cfg.git' does not appear to be a git repository\n",
    );
    let found = heimr::doctor::remote_checks(&ctx);
    let all: Vec<String> = found.iter().map(|f| f.full()).collect();
    assert!(
        all.iter().any(|t| t.contains("is a folder on this Mac")),
        "{all:?}"
    );
    assert!(
        !all.iter()
            .any(|t| t.contains("agent's key") || t.contains("heimr agent key")),
        "{all:?}"
    );
}

#[test]
fn the_suggested_install_keeps_what_this_mac_already_allows() {
    let policy = Policy {
        allow: vec!["defaults".into(), "dock".into()],
        domains: vec!["com.apple.*".into(), "NSGlobalDomain".into()],
        require_signed: true,
        signers: Some("~/.config/heimr/signers".into()),
        notify_headers: Some("~/.config/heimr/headers".into()),
        git_key: Some("~/Library/Application Support/heimr/agent-git-key".into()),
        ..Default::default()
    };
    assert_eq!(
        agent::install_command(&policy),
        "heimr agent install --allow defaults,dock --domains 'com.apple.*,NSGlobalDomain' --signers '~/.config/heimr/signers' --notify-headers '~/.config/heimr/headers' --git-key '~/Library/Application Support/heimr/agent-git-key'"
    );
    assert_eq!(
        agent::install_command(&Policy {
            require_signed: true,
            ..Default::default()
        }),
        "heimr agent install --require-signed"
    );
    let sys = setup_as("TestMac", BASE);
    let mut g = grant("read");
    g.poll = 60;
    write_grant(&sys, &g);
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &policy).unwrap();
    let found = heimr::doctor::remote_checks(&ctx);
    let missing = found
        .iter()
        .find(|f| f.text.contains("processes requests is not installed"))
        .expect("the missing agent is named");
    assert!(
        missing
            .commands
            .iter()
            .any(|(c, _)| c.contains("--allow defaults,dock") && c.contains("--git-key")),
        "{:?}",
        missing.commands
    );
}

#[test]
fn touch_id_for_sudo_goes_through_stdin_and_is_read_back() {
    use heimr::areas::sudo::with_touch_id;
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let tee = "/usr/bin/sudo -n /usr/bin/tee /etc/pam.d/sudo_local";
    let chown = "/usr/bin/sudo -n /usr/sbin/chown root:wheel /etc/pam.d/sudo_local";
    let chmod = "/usr/bin/sudo -n /bin/chmod 644 /etc/pam.d/sudo_local";
    sys.set_output(tee, 0, "");
    sys.set_output(chown, 0, "");
    sys.set_output(chmod, 0, "");
    let built = with_touch_id("");
    sys.set_file_after(tee, Path::new("/etc/pam.d/sudo_local"), built.as_bytes());
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let code = heimr::commands::apply(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert_eq!(sys.input_of(tee).unwrap(), built.as_bytes());
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("sudo ")),
        "{:?}",
        sys.calls()
    );
    let calls = sys.calls();
    let at = |c: &str| {
        calls
            .iter()
            .position(|x| x == c)
            .unwrap_or_else(|| panic!("{c}: {calls:?}"))
    };
    assert!(at(tee) < at(chown) && at(chown) < at(chmod), "{calls:?}");

    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output(tee, 0, "");
    sys.set_output(chown, 0, "");
    sys.set_file_after(tee, Path::new("/etc/pam.d/sudo_local"), built.as_bytes());
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let result = heimr::commands::apply(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(
        !matches!(result, Ok(0)),
        "a file whose mode could not be set is reported: {result:?}"
    );

    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output(tee, 0, "");
    sys.set_output(chown, 0, "");
    sys.set_output(chmod, 0, "");
    sys.set_file_after(
        tee,
        Path::new("/etc/pam.d/sudo_local"),
        b"auth sufficient pam_permit.so\n",
    );
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let result = heimr::commands::apply(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(
        !matches!(result, Ok(0)),
        "a file that differs from what heimr wrote is reported: {result:?}"
    );
    assert!(sys.called(tee));
}

#[test]
fn notifications_send_their_text_raw() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nnotify = { ntfy = \"https://ntfy.example/mac\" }\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("a", Value::Integer(5.into()))]),
    );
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
    let curl = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("curl"))
        .expect("a notification");
    assert!(curl.contains(" --data-raw "), "{curl}");
    assert!(!curl.contains(" -d "), "{curl}");
}

#[test]
fn an_untracked_file_in_the_repository_stops_unattended_apply() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n");
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("a", Value::Integer(5.into()))]),
    );
    sys.set_output(&git("rev-parse --is-inside-work-tree"), 0, "true\n");
    sys.set_output(&git("diff --name-only -z HEAD"), 0, "");
    sys.set_output(
        &git("ls-files --others --exclude-standard -z"),
        0,
        "files/home/.zshrc\0",
    );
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
    state.set("defaults/dev.test/a", "i:5".into());
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(!sys.called("defaults write dev.test"), "{:?}", sys.calls());
    let report = sys
        .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
        .unwrap();
    assert!(report.contains("files/home/.zshrc"), "{report}");
}

#[test]
fn finder_files_do_not_hold_up_the_agent_and_a_long_list_is_cut_short() {
    let config = "[machine.TestMac]\n\n[automation]\nauto_apply = [\"defaults\"]\n\n[defaults.\"dev.test\"]\na = 1\n";
    let many: String = (0..25).map(|i| format!("cache/{i:02}.bin\0")).collect();
    for (untracked, applies) in [
        (
            ".DS_Store\0files/.DS_Store\0files/wallpaper/Urlaub S\u{fc}dtirol/.DS_Store\0"
                .to_string(),
            true,
        ),
        (
            ".heimr.toml.tmp.heimr-99999-0\0heimr.toml.tmp\0files/home/..f1.heimr-67986-0\0"
                .to_string(),
            true,
        ),
        (many, false),
    ] {
        let sys = setup_as("TestMac", config);
        sys.set_plist(
            "defaults export dev.test -",
            &dict(&[("a", Value::Integer(5.into()))]),
        );
        sys.set_output(&git("rev-parse --is-inside-work-tree"), 0, "true\n");
        sys.set_output(&git("diff --name-only -z HEAD"), 0, "");
        sys.set_output(
            &git("ls-files --others --exclude-standard -z"),
            0,
            untracked,
        );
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
        state.set("defaults/dev.test/a", "i:5".into());
        agent::run(&ctx, &mut state, true).unwrap();
        assert_eq!(
            sys.called("defaults write dev.test a -int 1"),
            applies,
            "{:?}",
            sys.calls()
        );
        if !applies {
            let report = sys
                .file_text(Path::new("/Users/test/Library/Logs/heimr/report.json"))
                .unwrap();
            assert!(report.contains("cache/09.bin and 15 more"), "{report}");
            assert!(!report.contains("cache/10.bin"), "{report}");
        }
    }
}

#[test]
fn fleet_over_ssh_talks_only_to_hosts_already_known() {
    let args = heimr::fleet::ssh_args("air", "true");
    let joined = args.join(" ");
    assert!(joined.contains("-o StrictHostKeyChecking=yes"), "{joined}");
    assert!(joined.contains("-o BatchMode=yes"), "{joined}");
}

fn signing_policy() -> Policy {
    Policy {
        require_signed: true,
        signers: Some("/Users/test/signers".into()),
        ..Default::default()
    }
}

fn signed_repo(sys: &FakeSystem) {
    sys.set_output(&git("rev-parse --is-inside-work-tree"), 0, "true\n");
    sys.set_output(
        &git("-c gpg.ssh.allowedSignersFile=/Users/test/signers -c gpg.ssh.program=/usr/bin/ssh-keygen -c gpg.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false verify-commit HEAD"),
        0,
        "",
    );
}

#[test]
fn manage_and_upgrade_run_only_at_signed_commits() {
    let sys = apply_mac(BASE);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=0\n");
    let (ctx, mut state) = load(&sys);
    let rows = heimr::commands::collect(&ctx, &state, None, None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.mac_canon());
    }
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let ground = |signed: bool| remote::Ground {
        policy: &policy,
        trusted: true,
        signed,
        unfinished: None,
        may_apply: true,
        rows: None,
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("upgrade", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(false)),
    );
    assert_eq!(a.outcome, "refused", "{a:?}");
    assert!(
        a.reason
            .as_deref()
            .unwrap_or_default()
            .contains("signed by a key this Mac allows"),
        "{a:?}"
    );
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(false)),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    assert!(sys.called("defaults write dev.test a -int 1"), "{a:?}");
    assert!(
        a.left
            .iter()
            .any(|l| l.starts_with("needs a commit signed by a key this Mac allows")),
        "{a:?}"
    );
    assert!(!sys.called("write /Users/test/.zshrc"), "{:?}", sys.calls());
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &["defaults"]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(false)),
    );
    assert!(
        !a.left
            .iter()
            .any(|l| l.starts_with("needs a commit signed")),
        "an area the request leaves out is not named: {a:?}"
    );
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(true)),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    assert!(sys.called("write /Users/test/.zshrc"), "{:?}", sys.calls());
}

#[test]
fn a_wallpaper_for_a_folder_the_repository_names_waits_in_mode_settings() {
    for (dir, held) in [("~/Pictures/walls", true), ("~/Pictures/heimr", false)] {
        let sys = apply_mac(&format!(
            "[settings]\nwallpaper_dir = \"{dir}\"\n\n{BASE}\n[machine.TestMac.wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n"
        ));
        sys.add_file(
            Path::new("/repo/files/wallpaper/beach.jpg"),
            b"\xFF\xD8\xFF\xE0BEACH",
        );
        sys.add_file(Path::new("/Users/test/Pictures/old.jpg"), b"OLD");
        sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
        let (ctx, mut state) = load(&sys);
        let rows = heimr::commands::collect(&ctx, &state, None, None).unwrap();
        for r in &rows {
            state.set(&r.entry.key(), r.entry.mac_canon());
        }
        let policy = Policy {
            domains: vec!["dev.*".into()],
            ..Default::default()
        };
        let ground = remote::Ground {
            policy: &policy,
            trusted: true,
            signed: false,
            unfinished: None,
            may_apply: true,
            rows: None,
        };
        let a = remote::answer(
            &ctx,
            &mut state,
            accepted("apply", Some(AT), false, &[]),
            remote::Terms::new(Mode::Settings, &grant("settings"), &ground),
        );
        let waits = a
            .left
            .iter()
            .any(|l| l == "held for a person at this Mac: desktop picture");
        assert_eq!(waits, held, "{dir}: {a:?}");
        assert_eq!(
            sys.called("wallpaper set"),
            !held,
            "{dir}: {:?}",
            sys.calls()
        );
    }
}

#[test]
fn remote_allow_for_manage_wants_allowed_signers_first() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let err = remote::allow(
        &ctx,
        remote::AllowArgs {
            mode: "manage".into(),
            keys: vec![PROBE.into()],
            areas: Vec::new(),
            until: None,
            poll: None,
        },
        "/usr/local/bin/heimr",
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("--signers"), "{err:#}");
    assert!(!sys.exists(Path::new("/remote.json")));
}

#[test]
fn doctor_remote_warns_about_unsigned_commits_where_they_matter() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    write_grant(&sys, &grant("manage"));
    let (ctx, _) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            allow: vec!["dock".into()],
            git_key: Some(AGENT_KEY.into()),
            ..Default::default()
        },
    )
    .unwrap();
    let found = heimr::doctor::remote_checks(&ctx);
    let manage = found
        .iter()
        .find(|f| {
            f.text
                .contains("Mode manage runs requests only at signed commits")
        })
        .expect("the missing signers are named");
    assert_eq!(manage.level, heimr::doctor::Level::Problem);
    assert!(manage
        .commands
        .iter()
        .any(|(c, _)| c.contains("--allow dock") && c.contains("--signers <file>")));
    assert!(found.iter().any(|f| f
        .text
        .contains("pushes with a key of its own but takes unsigned commits")));
}

#[test]
fn remote_off_stops_a_run_that_already_started() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 50, Some(AT)), true);
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("a", Value::Integer(5.into()))]),
    );
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    assert_eq!(run.mode, Mode::Settings);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let handled = run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    assert!(!handled);
    assert_eq!(run.mode, Mode::Off);
    assert!(
        !sys.called("defaults write dev.test a"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(&fetch_cmd("requests")), "{:?}", sys.calls());
}

fn answered_plan(published: bool) -> (FakeSystem, String) {
    let sys = setup_as("TestMac", BASE);
    let push = withdrawable(&sys);
    if !published {
        sys.add_file(Path::new("/remote-state.json"), b"{}");
    }
    let mut short = grant("read");
    short.until = Some(agent::now() + 3600);
    write_grant(&sys, &short);
    waiting(&sys, &fresh("plan", 63, None), true);
    (sys, push)
}

#[test]
fn a_permission_that_runs_out_during_a_run_still_delivers_the_answer() {
    for published in [true, false] {
        let (sys, push) = answered_plan(published);
        let (ctx, mut state) = load(&sys);
        let mut run = remote::Run::load(&ctx, &mut Vec::new());
        let policy = Policy::default();
        run.handle(&ctx, &mut state, &ground(&policy, true))
            .unwrap();
        let mut over = grant("read");
        over.until = Some(agent::now() - 1);
        write_grant(&sys, &over);
        run.finish(&ctx, &agent::Report::default());
        assert!(sys.called(&push), "{published}: {:?}", sys.calls());
        let last = last_signed_report(&sys);
        assert!(remote::stopped(&last));
        let answer = last.answer.expect("the answer");
        assert_eq!((answer.seq, answer.outcome.as_str()), (63, "done"));
    }
}

#[test]
fn remote_off_during_a_run_does_not_call_its_request_interrupted() {
    let (sys, push) = answered_plan(true);
    let (ctx, _) = load(&sys);
    let mut memo = remote::load_memo(&ctx);
    memo.last = Some(agent::Answer {
        seq: 63,
        command: "apply".into(),
        outcome: "interrupted".into(),
        ..Default::default()
    });
    sys.add_file(
        Path::new("/remote-state.json"),
        &serde_json::to_vec(&memo).unwrap(),
    );
    remote::off(&ctx).unwrap();
    assert!(sys.called(&push), "{:?}", sys.calls());
    assert_eq!(last_signed_report(&sys).answer, None);
}

#[test]
fn waiting_ends_when_the_mac_switches_remote_control_off() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let mut r: agent::Report = serde_json::from_slice(&report_body("Air", PROBE, 8, None)).unwrap();
    r.mode = Some("off".into());
    reports_branch(&sys, &serde_json::to_vec(&r).unwrap(), Some(SIG), true);
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    let sent = sent_for("Air", 9);
    let started = std::time::Instant::now();
    let look = remote::wait(&ctx, &["Air".into()], &sent, 6).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    match remote::answer_for(look.seen.get("Air"), &sent) {
        Some(Err(why)) => assert!(why.contains("is off there now"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn waiting_ends_when_the_mac_is_done_with_a_request_a_newer_one_followed() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    let sent = sent_for("Air", 9);
    let mut r: agent::Report =
        serde_json::from_slice(&report_body("Air", PROBE, 12, None)).unwrap();
    r.settled = Some(sent.digest.clone());
    reports_branch(&sys, &serde_json::to_vec(&r).unwrap(), Some(SIG), true);
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    let started = std::time::Instant::now();
    let look = remote::wait(&ctx, &["Air".into()], &sent, 6).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    match remote::answer_for(look.seen.get("Air"), &sent) {
        Some(Err(why)) => assert!(why.contains("is done with the request"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_request_already_taken_over_ssh_counts_as_settled_in_the_repository() {
    let sys = setup_as("TestMac", BASE);
    let request = fresh("plan", 7, None);
    waiting(&sys, &request, true);
    let (ctx, _) = load(&sys);
    let sent = remote::digest(&[&request]);
    let mut memo = Memo {
        direct: Some(sent.clone()),
        seq: 7,
        ..Default::default()
    };
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(got.is_none());
    assert_eq!(memo.handled, Some(sent));
}

#[test]
fn remote_off_before_the_end_of_a_run_publishes_no_report() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    on_branch(&sys);
    no_branch(&sys, "requests");
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    let policy = Policy::default();
    assert!(!run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    run.finish(&ctx, &agent::Report::default());
    assert!(!looked_at_reports(&sys), "{:?}", sys.calls());
    assert!(!sys.called(&git("push")), "{:?}", sys.calls());
    assert_eq!(remote::load_memo(&ctx).publish_error, None);
    assert!(!sys.called("/usr/bin/ssh-keygen"), "{:?}", sys.calls());
}

#[test]
fn a_lower_grant_written_during_a_run_is_the_one_that_counts() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 50, Some(AT)), true);
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    write_grant(&sys, &grant("read"));
    let policy = Policy::default();
    assert!(run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
    assert_eq!(run.mode, Mode::Read);
    let a = run.shown().unwrap();
    assert_eq!(a.outcome, "refused");
    assert!(
        a.reason
            .as_deref()
            .unwrap_or("")
            .contains("allows mode read"),
        "{a:?}"
    );
}

#[test]
fn a_request_whose_check_could_not_start_is_taken_on_the_next_run() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 60, None), true);
    sys.fail_once(
        "/usr/bin/ssh-keygen -Y find-principals -s /tmp/heimr-request.sig -f /tmp/heimr-signers",
    );
    let (ctx, mut state) = load(&sys);
    let policy = Policy::default();
    let mut notes = Vec::new();
    let mut first = remote::Run::load(&ctx, &mut notes);
    assert!(first
        .handle(&ctx, &mut state, &ground(&policy, true))
        .is_err());
    assert_eq!(remote::load_memo(&ctx).handled, None);
    let mut next = remote::Run::load(&ctx, &mut notes);
    assert!(next
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
    let a = next.shown().unwrap();
    assert_eq!((a.seq, a.command.as_str()), (60, "plan"));
    assert_ne!(a.outcome, "refused", "{a:?}");
    assert!(remote::load_memo(&ctx).handled.is_some());
}

#[test]
fn a_fleet_apply_leaves_an_unreadable_package_out() {
    let sys = apply_mac(
        "[machine.TestMac]\n\n[machine.Ctrl]\n\n[packages]\nvscode = [\"ms-python.python\"]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("code --list-extensions", 1, "");
    let (ctx, mut state) = load(&sys);
    let policy = Policy::default();
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), true, &[]),
        remote::Terms::new(Mode::Manage, &grant("manage"), &ground(&policy, true)),
    );
    assert!(
        a.left
            .iter()
            .any(|l| l == "not readable on this Mac: vscode ms-python.python"),
        "{a:?}"
    );
    assert!(!sys.called("brew bundle"), "{:?}", sys.calls());
}

#[test]
fn a_plan_answer_leaves_unreadable_entries_out_of_its_counts() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Ctrl]\n\n[packages]\nvscode = [\"ms-python.python\"]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("code --list-extensions", 1, "");
    let (ctx, mut state) = load(&sys);
    let policy = Policy::default();
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("plan", None, false, &[]),
        remote::Terms::new(Mode::Read, &grant("read"), &ground(&policy, false)),
    );
    assert_eq!(
        a.lines.first().map(String::as_str),
        Some("0 to apply, 0 new, 0 in conflict, 0 to capture"),
        "{a:?}"
    );
    assert!(a.left.is_empty(), "{a:?}");
}

#[test]
fn ssh_targets_that_look_like_options_are_refused() {
    assert!(heimr::fleet::check_target("-oProxyCommand=evil").is_err());
    assert!(heimr::fleet::check_target("").is_err());
    assert!(heimr::fleet::check_target("me@mini").is_ok());
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\nssh = \"-oProxyCommand=evil\"\n",
    );
    let (ctx, mut state) = load(&sys);
    heimr::fleet::status_ssh(&ctx, &mut state, Some("Mini"), false, Rollout::default()).unwrap();
    assert!(!sys.called("ssh"), "{:?}", sys.calls());
}

#[test]
fn credentials_in_a_url_never_reach_the_reports_branch() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        at: 100,
        ok: true,
        notes: vec![
            "git fetch failed: fatal: unable to access 'https://oauth2:s3cret@git.example/x.git/'"
                .into(),
        ],
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    assert!(memo.publish_error.is_none(), "{:?}", memo.publish_error);
    let body = sys
        .input_of("/usr/bin/ssh-keygen -Y sign -n heimr-report -f /remote-key")
        .unwrap();
    let text = String::from_utf8(body).unwrap();
    assert!(!text.contains("s3cret"), "{text}");
    assert!(text.contains("https://***@git.example/x.git/"), "{text}");
}

const BORROWED: &str =
    "OpenSSH_10.6p2\ndebug1: Offering public key: /agent-git-key ED25519 SHA256:aaa explicit\ndebug1: Server accepts key: /Users/test/.ssh/forgejo ED25519 SHA256:bbb explicit\nAuthenticated to forgejo using \"publickey\".\n";

#[test]
fn a_key_from_the_ssh_configuration_does_not_count_as_the_agents_key() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    git_repo(&sys);
    sys.set_output_full(&git("ls-remote --heads origin"), 0, "", BORROWED);
    let (ctx, _) = load(&sys);
    let got = heimr::setup::access(&ctx, Path::new("/agent-git-key"));
    assert!(!got.reaches && !got.pushes, "{got:?}");
    assert!(got.why.contains("~/.ssh/forgejo"), "{got:?}");
    assert!(!sys.called(&git("push --dry-run")), "{:?}", sys.calls());
    let own = BORROWED.replace("/Users/test/.ssh/forgejo", "/agent-git-key");
    sys.set_output_full(&git("ls-remote --heads origin"), 0, "", &own);
    sys.set_output(
        &git("push --dry-run --no-verify --porcelain origin HEAD:refs/heads/heimr-doctor-probe"),
        0,
        "",
    );
    let got = heimr::setup::access(&ctx, Path::new("/agent-git-key"));
    assert!(got.reaches && got.pushes, "{got:?}");
    sys.set_output_full(
        &git("ls-remote --heads origin"),
        128,
        "",
        "OpenSSH_10.6p2\ndebug1: Reading configuration data\ngit@forgejo: Permission denied (publickey).\n",
    );
    let got = heimr::setup::access(&ctx, Path::new("/agent-git-key"));
    assert_eq!(got.why, "git@forgejo: Permission denied (publickey).");
}

#[test]
fn doctor_remote_names_a_borrowed_key() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    write_grant(&sys, &grant("read"));
    git_repo(&sys);
    let (ctx, _) = load(&sys);
    agent::save_policy(
        &ctx,
        &Policy {
            git_key: Some(AGENT_KEY.into()),
            ..Default::default()
        },
    )
    .unwrap();
    sys.set_output_full(&git("ls-remote --heads origin"), 0, "", BORROWED);
    let found = heimr::doctor::remote_checks(&ctx);
    assert!(
        texts(&found, heimr::doctor::Level::Problem)
            .iter()
            .any(|t| t.contains("lets the agent in only with ~/.ssh/forgejo")),
        "{found:?}"
    );
}

#[test]
fn a_plan_answer_names_the_commit_it_was_made_at() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 61, Some(AT)), true);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{TIP}\n"));
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    let policy = Policy::default();
    run.handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    let a = run.shown().unwrap();
    assert_eq!(a.outcome, "done", "{a:?}");
    assert_eq!(a.at.as_deref(), Some(TIP), "{a:?}");
}

fn one_run(sys: &FakeSystem) -> remote::Run {
    let (ctx, mut state) = load(sys);
    let mut run = remote::Run::load(&ctx, &mut Vec::new());
    let policy = Policy::default();
    run.handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    run
}

#[test]
fn a_request_that_uses_up_no_number_leaves_the_last_answer_that_did() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    let first = fresh("plan", 62, None);
    waiting(&sys, &first, true);
    let run = one_run(&sys);
    assert_eq!((run.taken(), run.counted()), (Some(62), None));
    let ahead = (agent::now() + 86400) * 1000;
    let unsigned = br#"{"heimr":1,"seq":99999999999999999}"#;
    let refused: [(&[u8], &[u8], u64); 3] = [
        (unsigned, b"", 99999999999999999),
        (&fresh("plan", ahead, None), SIG, ahead),
        (&first, SIG, 62),
    ];
    for (payload, signature, seq) in refused {
        waiting(&sys, payload, true);
        blob(&sys, TIP, "requests/TestMac.json.sig", signature);
        let run = one_run(&sys);
        let shown = run.shown().unwrap();
        assert_eq!((shown.seq, shown.outcome.as_str()), (seq, "refused"));
        assert_eq!(run.taken(), Some(62));
        let counted = run.counted().expect("the answer before it");
        assert_eq!((counted.seq, counted.outcome.as_str()), (62, "done"));
    }
    waiting(&sys, &fresh("apply", 63, Some(AT)), true);
    let run = one_run(&sys);
    assert_eq!(run.shown().unwrap().outcome, "refused");
    assert_eq!((run.taken(), run.counted()), (Some(63), None));
}

#[test]
fn a_request_refused_before_another_one_is_not_said_to_be_unread() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 62, None), true);
    one_run(&sys);
    let unknown: [&[u8]; 2] = [br#"{"heimr":1,"seq":70}"#, br#"{"heimr":1,"seq":71}"#];
    let mut report = agent::Report::default();
    for payload in unknown {
        waiting(&sys, payload, true);
        blob(&sys, TIP, "requests/TestMac.json.sig", b"");
        let run = one_run(&sys);
        report.answer = run.shown();
        report.taken = run.taken();
        report.settled = run.settled();
    }
    let answered = report.answer.as_ref().map(|a| (a.seq, a.outcome.as_str()));
    assert_eq!((answered, report.taken), (Some((71, "refused")), Some(62)));
    let sent = remote::Sent {
        digest: remote::digest(&[unknown[0]]),
        ..sent_for("TestMac", 70)
    };
    let there = remote::digest(&[unknown[1]]);
    let seen = remote::Seen::Trusted(Box::new(report));
    let why = remote::read_instead(Some(&seen), &sent, Some(&there)).unwrap();
    assert!(why.contains("did not run this one"), "{why}");
    assert!(!why.contains("before that Mac read it"), "{why}");
}

fn turned_one_away(sys: &FakeSystem) {
    let answer = |seq, outcome: &str| agent::Answer {
        seq,
        outcome: outcome.into(),
        ..Default::default()
    };
    let memo = Memo {
        seq: 62,
        taken: Some(62),
        published: Some("x".into()),
        last: Some(answer(99, "refused")),
        counted: Some(answer(62, "done")),
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&memo).unwrap();
    sys.add_file(Path::new("/remote-state.json"), &bytes);
}

fn names_both(report: &agent::Report, refused: u64) {
    let seq = |a: &Option<agent::Answer>| a.as_ref().map(|a| a.seq);
    assert_eq!(seq(&report.answer), Some(refused));
    assert_eq!(seq(&report.counted), Some(62));
    assert_eq!(report.taken, Some(62));
}

#[test]
fn a_published_report_names_the_answer_and_the_number_used_up_before_a_refusal() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    turned_one_away(&sys);
    write_grant(&sys, &grant("read"));
    waiting(&sys, br#"{"heimr":1,"seq":98}"#, true);
    blob(&sys, TIP, "requests/TestMac.json.sig", b"");
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    names_both(&last_signed_report(&sys), 98);
}

#[test]
fn the_last_report_names_the_answer_and_the_number_used_up_before_a_refusal() {
    let sys = setup_as("TestMac", BASE);
    withdrawable(&sys);
    turned_one_away(&sys);
    let (ctx, _) = load(&sys);
    remote::off(&ctx).unwrap();
    let last = last_signed_report(&sys);
    assert!(remote::stopped(&last));
    names_both(&last, 99);
}

#[test]
fn an_answer_is_kept_when_the_run_ends_before_its_report() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    waiting(&sys, &fresh("plan", 62, None), true);
    let (ctx, mut state) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    let policy = Policy::default();
    run.handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap();
    let saved = remote::load_memo(&ctx).last.expect("an answer");
    assert_eq!(saved.seq, 62);
    assert_eq!(saved.outcome, "done");
}

fn waiting_apply_for_air(sys: &FakeSystem) {
    let now = agent::now();
    let apply = request_with(
        &["Air"],
        "apply",
        40,
        Some(AT),
        Window {
            issued: now,
            expires: now + 3600,
        },
    );
    blob(sys, TIP, "requests/Air.json", &apply);
    blob(sys, TIP, "requests/Air.json.sig", SIG);
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    for what in ["plan for Mini", "plan for Air, Mini", "apply for Air, Mini"] {
        sys.set_output(
            &git(&format!("commit-tree tttt --no-gpg-sign -m heimr: {what}")),
            0,
            "cccc\n",
        );
    }
}

#[test]
fn a_plan_never_replaces_an_apply_that_still_waits() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    waiting_apply_for_air(&sys);
    let (ctx, _) = load(&sys);
    let sent = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("plan")).unwrap();
    assert_eq!(sent.held, [("Air".to_string(), "apply".to_string())]);
    assert_eq!(sent.req.machines, ["Mini"]);
    assert!(
        !sys.called(&git(
            "update-index --add --replace --cacheinfo 100644,bbbb,requests/Air.json"
        )),
        "{:?}",
        sys.calls()
    );
    let sent = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("apply")).unwrap();
    assert!(sent.held.is_empty());
    assert_eq!(sent.req.machines, ["Air", "Mini"]);
}

const MOVED: &str = "3333333333333333333333333333333333333333";

fn push_requests(old: &str) -> String {
    git(&format!(
        "push --quiet --force-with-lease=refs/heads/requests:{old} origin cccc:refs/heads/requests"
    ))
}

fn requests_moved_before_the_push(sys: &FakeSystem) {
    sys.set_output_full(
        &push_requests(TIP),
        1,
        "",
        " ! [rejected]        cccc -> requests (stale info)\n",
    );
    sys.set_output_after(
        &push_requests(TIP),
        &git("rev-parse --verify --quiet refs/heimr/requests^{commit}"),
        0,
        format!("{MOVED}\n"),
    );
    sys.set_output(&git(&format!("read-tree {MOVED}")), 0, "");
    sys.set_output(&git(&format!("rev-parse {MOVED}^{{tree}}")), 0, "told\n");
    sys.set_output(&push_requests(MOVED), 0, "");
}

fn another_apply_arrives(sys: &FakeSystem) {
    let now = agent::now();
    let valid = Window {
        issued: now,
        expires: now + 3600,
    };
    let apply = request_with(&["Air"], "apply", 41, Some(AT), valid);
    blob(sys, MOVED, "requests/Air.json", &apply);
    blob(sys, MOVED, "requests/Air.json.sig", SIG);
}

#[test]
fn a_request_goes_out_again_when_another_mac_wrote_first() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    requests_moved_before_the_push(&sys);
    let (ctx, _) = load(&sys);
    let sent = remote::send(&ctx, &["Air".into()], &ask("apply")).unwrap();
    assert!(sent.held.is_empty());
    assert!(sys.called(&push_requests(MOVED)), "{:?}", sys.calls());
    let calls = sys.calls();
    let fetches = calls.iter().filter(|c| **c == fetch_cmd("requests"));
    assert_eq!(fetches.count(), 2, "{calls:?}");
}

#[test]
fn a_plan_leaves_an_apply_alone_that_arrives_while_it_is_signed() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    sys.set_output(
        &git("commit-tree tttt --no-gpg-sign -m heimr: plan for Air, Mini"),
        0,
        "cccc\n",
    );
    requests_moved_before_the_push(&sys);
    another_apply_arrives(&sys);
    let (ctx, _) = load(&sys);
    let held = [("Air".to_string(), "apply".to_string())];
    let sent = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("plan")).unwrap();
    assert_eq!(sent.held, held);
    let calls = sys.calls();
    let written = calls.iter().rfind(|c| c.contains("update-index")).unwrap();
    assert!(written.contains("requests/Mini.json"), "{written}");
    assert!(!written.contains("requests/Air.json"), "{written}");
    assert!(sys.called(&push_requests(MOVED)), "{calls:?}");
}

#[test]
fn a_plan_for_one_mac_is_not_sent_once_an_apply_arrived_for_it() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    requests_moved_before_the_push(&sys);
    another_apply_arrives(&sys);
    let (ctx, _) = load(&sys);
    let sent = remote::send(&ctx, &["Air".into()], &ask("plan")).unwrap();
    assert_eq!(sent.held, [("Air".to_string(), "apply".to_string())]);
    assert!(!sys.called(&push_requests(MOVED)), "{:?}", sys.calls());
}

#[test]
fn an_apply_overtaken_by_another_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Air]\n");
    sendable(&sys);
    sys.set_output_prefix(&fetch_reports_cmd(), 0, "");
    requests_moved_before_the_push(&sys);
    another_apply_arrives(&sys);
    let (ctx, _) = load(&sys);
    remote::send(&ctx, &["Air".into()], &ask("apply")).unwrap();
}

#[test]
fn an_apply_says_when_it_replaces_one_that_arrived_while_it_was_signed() {
    let out = crate::support::printed!("an_apply_overtaken_by_another_scenario");
    let said = out.matches("this apply request replaces it").count();
    assert_eq!(said, 1, "{out}");
}

#[test]
fn every_file_of_a_large_request_is_written() {
    let sys = setup_as("TestMac", BASE);
    sendable(&sys);
    sys.set_output(
        &git("commit-tree tttt --no-gpg-sign -m heimr: many"),
        0,
        "cccc\n",
    );
    let (ctx, _) = load(&sys);
    let files: Vec<(String, Vec<u8>)> = (0..201)
        .map(|i| (format!("requests/M{i}.json"), b"{}".to_vec()))
        .collect();
    remote::put_files(&ctx, "origin", "requests", &files, "heimr: many").unwrap();
    let calls = sys.calls();
    let written: usize = calls
        .iter()
        .filter(|c| c.starts_with(&git("update-index --add --replace")))
        .map(|c| c.matches("--cacheinfo").count())
        .sum();
    assert_eq!(written, 201);
}

fn held_after(answer: agent::Answer, signature: &[u8]) -> Vec<(String, String)> {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    waiting_apply_for_air(&sys);
    blob(&sys, TIP, "requests/Air.json.sig", signature);
    let report = agent::Report {
        machine: "Air".into(),
        at: agent::now(),
        key: Some(PROBE.into()),
        answer: Some(answer),
        ..Default::default()
    };
    reports_branch(&sys, &serde_json::to_vec(&report).unwrap(), Some(SIG), true);
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Air", PROBE_PRINT).unwrap();
    remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("plan"))
        .unwrap()
        .held
}

#[test]
fn only_a_number_a_mac_used_up_decides_what_waits() {
    let held = [("Air".to_string(), "apply".to_string())];
    let refused = |by: &str| agent::Answer {
        seq: u64::MAX,
        by: by.into(),
        outcome: "refused".into(),
        digest: Some("of another request".into()),
        ..Default::default()
    };
    assert_eq!(held_after(refused(""), SIG), held);
    assert_eq!(held_after(refused("probe@test"), SIG), held);
    let later = agent::Answer {
        outcome: "done".into(),
        ..refused("probe@test")
    };
    assert!(held_after(later, SIG).is_empty());
    let early = agent::Answer {
        seq: 1,
        by: "probe@test".into(),
        outcome: "done".into(),
        ..Default::default()
    };
    assert_eq!(held_after(early.clone(), SIG), held);
    assert!(held_after(early, b"").is_empty());
}

#[test]
fn an_answer_for_another_commit_is_told_apart() {
    let mut sent = sent_for("Air", 70);
    sent.req.at = Some(AT.into());
    let mut a = agent::Answer {
        seq: 70,
        command: "plan".into(),
        outcome: "done".into(),
        at: Some(AT.into()),
        ..Default::default()
    };
    assert_eq!(heimr::fleet::other_commit(&sent, &a), None);
    a.at = Some(TIP.into());
    assert_eq!(
        heimr::fleet::other_commit(&sent, &a),
        Some(("1111111".to_string(), "2222222".to_string()))
    );
    a.at = None;
    assert_eq!(heimr::fleet::other_commit(&sent, &a), None);
}

#[test]
fn a_poll_that_does_not_start_leaves_the_earlier_poll_in_place() {
    let sys = setup_as("TestMac", BASE);
    let mut old = grant("settings");
    old.poll = 60;
    write_grant(&sys, &old);
    let (ctx, _) = load(&sys);
    let poll = remote::poll_plist(&ctx);
    sys.add_file(&poll, b"<plist>earlier</plist>");
    sys.add_file(&agent::plist_path(&ctx), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("id -un", 0, "test\n");
    sys.set_output("stat -f %Su /dev/console", 0, "test\n");
    let bootstrap = format!("launchctl bootstrap gui/501 {}", poll.display());
    sys.set_output_full(
        &bootstrap,
        5,
        "",
        "Bootstrap failed: 5: Input/output error\n",
    );
    let mut new = grant("settings");
    new.poll = 120;
    let err = remote::record_grant(&ctx, &new, Mode::Settings, "/usr/local/bin/heimr").unwrap_err();
    assert!(
        format!("{err:#}").contains("keeps the permission it had before"),
        "{err:#}"
    );
    assert_eq!(sys.file_text(&poll).unwrap(), "<plist>earlier</plist>");
    let tries = sys.calls().iter().filter(|c| **c == bootstrap).count();
    assert_eq!(
        tries,
        2,
        "the earlier poll is loaded again: {:?}",
        sys.calls()
    );
    let kept: Grant =
        serde_json::from_slice(&sys.file(Path::new("/remote.json")).unwrap()).unwrap();
    assert_eq!(kept.poll, 60);
}

#[test]
fn a_permission_whose_count_cannot_start_is_not_written() {
    let sys = setup_as("TestMac", BASE);
    sys.add_symlink(Path::new("/remote-state.tmp"), b"");
    let (ctx, _) = load(&sys);
    let asked = grant("settings");
    remote::record_grant(&ctx, &asked, Mode::Settings, "/bin/heimr").unwrap_err();
    assert!(!sys.exists(Path::new("/remote.json")));
}

#[test]
fn a_request_for_a_commit_that_cannot_arrive_is_refused_at_once() {
    let sys = setup_as("TestMac", BASE);
    git_repo(&sys);
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 40, Some(AT)), true);
    sys.set_output(&git(&format!("cat-file -e {AT}^{{commit}}")), 128, "");
    sys.set_output(&git("symbolic-ref -q HEAD"), 0, "refs/heads/main\n");
    sys.set_output(
        &git("for-each-ref --format=%(upstream:remotename) %(upstream:remoteref) %(upstream) refs/heads/main"),
        0,
        "origin refs/heads/main refs/remotes/origin/main\n",
    );
    sys.set_output(
        &git("rev-parse --verify --quiet refs/remotes/origin/main^{commit}"),
        0,
        format!("{TIP}\n"),
    );
    sys.set_output_full(
        &git("fetch --quiet --no-tags origin +refs/heads/main:refs/heimr/upstream"),
        128,
        "",
        "fatal: couldn't find remote ref refs/heads/main\n",
    );
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let answer = remote::load_memo(&ctx).last.expect("an answer");
    assert_eq!((answer.seq, answer.outcome.as_str()), (40, "refused"));
    assert_eq!(
        answer.reason.as_deref(),
        Some("commit 22222222 does not arrive on TestMac: the branch main is no longer on origin")
    );
}

#[test]
fn a_request_for_a_known_commit_that_never_gets_checked_out_says_why() {
    let reasons = [
        (
            true,
            "commit 22222222 does not arrive on TestMac: no branch is checked out there",
        ),
        (
            false,
            "this Mac is at 11111111, and the request is for 22222222; ask again after looking at the plan",
        ),
    ];
    for (detached, expected) in reasons {
        let sys = setup_as("TestMac", BASE);
        git_repo(&sys);
        write_grant(&sys, &grant("settings"));
        waiting(&sys, &fresh("apply", 40, Some(AT)), true);
        sys.set_output(&git(&format!("cat-file -e {AT}^{{commit}}")), 0, "");
        sys.set_output(&git("rev-parse HEAD"), 0, format!("{TIP}\n"));
        sys.set_output(&git("symbolic-ref -q HEAD"), i32::from(detached), "");
        let (ctx, mut state) = load(&sys);
        agent::run(&ctx, &mut state, true).unwrap();
        let answer = remote::load_memo(&ctx).last.expect("an answer");
        assert_eq!((answer.seq, answer.outcome.as_str()), (40, "refused"));
        assert_eq!(answer.reason.as_deref(), Some(expected));
    }
}

#[test]
fn a_detached_mac_at_the_commit_of_the_request_still_applies() {
    let sys = setup_as("TestMac", BASE);
    git_repo(&sys);
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 40, Some(AT)), true);
    sys.set_output(&git(&format!("cat-file -e {AT}^{{commit}}")), 0, "");
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    sys.set_output(&git("symbolic-ref -q HEAD"), 1, "");
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let answer = remote::load_memo(&ctx).last.expect("an answer");
    assert_ne!(answer.outcome, "refused", "{answer:?}");
}

#[test]
fn a_first_poll_that_does_not_start_leaves_no_plist_behind() {
    let sys = setup_as("TestMac", BASE);
    let (ctx, _) = load(&sys);
    let poll = remote::poll_plist(&ctx);
    sys.add_file(&agent::plist_path(&ctx), b"<plist/>");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output("id -un", 0, "test\n");
    sys.set_output("stat -f %Su /dev/console", 0, "test\n");
    let bootstrap = format!("launchctl bootstrap gui/501 {}", poll.display());
    sys.set_output_full(
        &bootstrap,
        5,
        "",
        "Bootstrap failed: 5: Input/output error\n",
    );
    let mut new = grant("settings");
    new.poll = 120;
    assert!(remote::record_grant(&ctx, &new, Mode::Settings, "/usr/local/bin/heimr").is_err());
    assert!(!sys.exists(&poll));
    assert!(!sys.exists(Path::new("/remote.json")));
}

#[test]
fn unknown_answer_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    waiting_apply_for_air(&sys);
    let (ctx, _) = load(&sys);
    let _ = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("plan"));
}

#[test]
fn a_request_held_without_a_trusted_report_says_so() {
    let out = crate::support::printed!("unknown_answer_scenario");
    assert!(
        out.contains("no trusted report from Air shows whether it took the apply request"),
        "{out}"
    );
}

#[test]
fn unknown_answer_before_an_apply_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n",
    );
    sendable(&sys);
    waiting_apply_for_air(&sys);
    let (ctx, _) = load(&sys);
    let _ = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("apply"));
}

#[test]
fn a_replaced_request_without_a_trusted_report_is_not_called_untaken() {
    let out = crate::support::printed!("unknown_answer_before_an_apply_scenario");
    assert!(
        out.contains("no trusted report from Air shows whether it took the apply request"),
        "{out}"
    );
    assert!(!out.contains("Air has not taken"), "{out}");
}

#[test]
fn a_missing_memo_counts_every_older_request_as_taken() {
    let sys = setup_as("TestMac", BASE);
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(&grant("read")).unwrap(),
    );
    waiting(&sys, &fresh("plan", 7, None), true);
    let (ctx, _) = load(&sys);
    let mut notes = Vec::new();
    let mut run = remote::Run::load(&ctx, &mut notes);
    assert!(run.memo.seq > 7);
    assert!(
        notes.iter().any(|n| n.contains("remote state is missing")),
        "{notes:?}"
    );
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut run.memo).unwrap();
    assert!(reason(got).contains("not higher"));
}

fn started_a_day_ahead(sys: &FakeSystem) -> Grant {
    sys.set_output("id -u", 0, "501\n");
    let mut wrong = grant("settings");
    wrong.granted = agent::now() + 86400;
    write_grant(sys, &wrong);
    let seq = (wrong.granted - 300) * 1000;
    sys.add_file(
        Path::new("/remote-state.json"),
        format!("{{\"seq\": {seq}, \"handled\": \"x\"}}").as_bytes(),
    );
    wrong
}

fn allowed_again(ctx: &Ctx) {
    let mut new = grant("settings");
    new.granted = agent::now();
    remote::record_grant(ctx, &new, Mode::Settings, "/usr/local/bin/heimr").unwrap();
}

#[test]
fn a_new_permission_starts_a_count_that_lay_ahead_of_the_clock_again() {
    let sys = setup_as("TestMac", BASE);
    let wrong = started_a_day_ahead(&sys);
    let number = || agent::now() * 1000 + 2000;
    waiting(&sys, &fresh("plan", number(), None), true);
    let (ctx, _) = load(&sys);
    let mut memo = remote::load_memo(&ctx);
    let refused = remote::pick_up(&ctx, &wrong, Mode::Read, &mut memo).unwrap();
    let why = reason(refused);
    assert!(why.contains("heimr remote setup on TestMac"), "{why}");
    allowed_again(&ctx);
    let new = remote::load_grant(&ctx).unwrap().unwrap();
    let mut memo = remote::load_memo(&ctx);
    assert!(memo.seq <= (agent::now() + 1) * 1000, "{}", memo.seq);
    waiting(&sys, &fresh("plan", number() - 60_000, None), true);
    let older = remote::pick_up(&ctx, &new, Mode::Read, &mut memo).unwrap();
    assert!(reason(older).contains("not higher"));
    waiting(&sys, &fresh("plan", number(), None), true);
    let got = remote::pick_up(&ctx, &new, Mode::Read, &mut memo).unwrap();
    assert!(matches!(got, Some(Incoming::Accepted { .. })));
}

#[test]
fn a_permission_dated_ahead_of_the_clock_names_the_way_out() {
    let sys = setup_as("TestMac", BASE);
    let wrong = started_a_day_ahead(&sys);
    waiting(&sys, &fresh("plan", 5, None), true);
    let (ctx, _) = load(&sys);
    let got = remote::pick_up(&ctx, &wrong, Mode::Read, &mut Memo::default()).unwrap();
    let why = reason(got);
    assert!(why.contains("heimr remote setup on TestMac"), "{why}");
}

#[test]
fn poll_starts_the_agent_to_say_that_the_count_lies_ahead() {
    let number = agent::now() * 1000 + 2000;
    for (request, started) in [(number, 1), (number + 900_000, 0)] {
        let sys = setup_as("TestMac", BASE);
        let wrong = started_a_day_ahead(&sys);
        poll_branch(&sys, true);
        blob(
            &sys,
            TIP,
            "requests/TestMac.json",
            &fresh("plan", request, None),
        );
        let (ctx, _) = load(&sys);
        assert_eq!(remote::poll(&ctx).unwrap(), 0);
        assert_eq!(kicks(&sys), started);
        let mut memo = remote::load_memo(&ctx);
        waiting(&sys, &fresh("plan", request, None), true);
        remote::pick_up(&ctx, &wrong, Mode::Read, &mut memo).unwrap();
        sys.add_file(
            Path::new("/remote-state.json"),
            &serde_json::to_vec(&memo).unwrap(),
        );
        sys.add_file(Path::new("/remote-poll.json"), b"{}");
        assert_eq!(remote::poll(&ctx).unwrap(), 0);
        assert_eq!(kicks(&sys), started, "a request is answered once");
    }
}

#[test]
fn a_new_permission_never_counts_below_a_request_already_taken() {
    let taken = (agent::now() + 86400) * 1000 + 7;
    for memo in [
        format!("{{\"seq\": {taken}, \"taken\": {taken}, \"handled\": \"x\"}}"),
        format!("{{\"seq\": {taken}, \"handled\": \"x\"}}"),
    ] {
        let sys = setup_as("TestMac", BASE);
        sys.set_output("id -u", 0, "501\n");
        sys.add_file(Path::new("/remote-state.json"), memo.as_bytes());
        let (ctx, _) = load(&sys);
        allowed_again(&ctx);
        assert_eq!(remote::load_memo(&ctx).seq, taken, "{memo}");
    }
}

#[test]
fn a_refused_newer_request_keeps_an_older_one_from_running() {
    let sys = setup_as("TestMac", BASE);
    waiting(&sys, &fresh("apply", 20, Some(AT)), true);
    let (ctx, _) = load(&sys);
    let mut memo = Memo::default();
    let got = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(got).contains("needs"));
    waiting(&sys, &fresh("plan", 15, None), true);
    let older = remote::pick_up(&ctx, &grant("read"), Mode::Read, &mut memo).unwrap();
    assert!(reason(older).contains("not higher"));
}

#[test]
fn the_agents_key_is_recognized_in_a_folder_with_a_space() {
    let key = "/Users/test/Library/Application Support/heimr/agent-git-key-1";
    let said = BORROWED.replace("/Users/test/.ssh/forgejo", key);
    assert_eq!(remote::accepted_key(&said).as_deref(), Some(key));
    let from_agent = "debug1: Server accepts key: me@Air ED25519 SHA256:bbb agent\n";
    assert_eq!(remote::accepted_key(from_agent).as_deref(), Some("me@Air"));
}

#[test]
fn a_sync_by_hand_may_fetch_with_the_key_of_the_agent() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    git_repo(&sys);
    let policy = Policy {
        git_key: Some(AGENT_KEY.into()),
        ..Default::default()
    };
    let fetch =
        "git -C /repo -c rebase.autoStash=false -c core.quotePath=false fetch --quiet --no-tags";
    sys.set_output_full(fetch, 128, "", "Permission denied (publickey).\n");
    sys.set_output("git -C /repo fetch --quiet --no-tags", 0, "");
    let offline = || {
        let (ctx, _) = load(&sys);
        heimr::repo::integrate(&ctx, heimr::merge::Prefer::Neither)
            .unwrap()
            .offline
    };
    assert!(
        offline().is_some(),
        "without an agent there is no other key"
    );
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &policy).unwrap();
    assert_eq!(offline(), None);
    let env = sys
        .environment_of("git -C /repo fetch --quiet --no-tags")
        .unwrap();
    assert!(
        env.iter()
            .any(|(k, v)| k == "GIT_SSH_COMMAND" && v.contains("IdentitiesOnly=yes")),
        "{env:?}"
    );
}

#[test]
fn a_write_that_fails_makes_the_answer_a_failure() {
    let sys = apply_mac(BASE);
    let write = "defaults write dev.test a -int 1";
    sys.set_output_full(write, 1, "", "Could not write domain dev.test\n");
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let policy = Policy {
        domains: vec!["dev.*".into()],
        ..Default::default()
    };
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(Mode::Settings, &grant("settings"), &ground(&policy, true)),
    );
    assert_eq!(a.outcome, "failed", "{a:?}");
    assert_eq!(a.reason.as_deref(), Some("1 entry could not be applied"));
    assert!(a.lines.concat().contains("Could not write"), "{a:?}");
}

#[test]
fn an_old_publish_error_goes_once_the_report_is_known_to_be_there() {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let tip = "rev-parse --verify --quiet refs/heimr/heimr/reports/TestMac^{commit}";
    sys.set_output(&git(tip), 0, "cccc\n");
    let (ctx, _) = load(&sys);
    let report = agent::Report {
        machine: "TestMac".into(),
        ..Default::default()
    };
    let mut memo = Memo::default();
    remote::publish(&ctx, &report, &mut memo);
    memo.publish_error = Some("offline".into());
    remote_report(&sys, 128, "");
    remote::publish(&ctx, &report, &mut memo);
    assert!(memo.publish_error.is_some(), "nothing was confirmed yet");
    remote_report(&sys, 0, "cccc\trefs/heads/heimr/reports/TestMac\n");
    remote::publish(&ctx, &report, &mut memo);
    assert_eq!(memo.publish_error, None);
    assert_eq!(pushes(&sys), 1);
}

#[test]
fn a_new_permission_wakes_the_agent() {
    let sys = setup_as("TestMac", BASE);
    sys.set_output("id -u", 0, "501\n");
    let (ctx, _) = load(&sys);
    let mut new = grant("settings");
    new.poll = 0;
    remote::record_grant(&ctx, &new, Mode::Settings, "/usr/local/bin/heimr").unwrap();
    assert_eq!(kicks(&sys), 0, "there is no agent to wake");
    sys.add_file(&agent::plist_path(&ctx), b"<plist/>");
    remote::record_grant(&ctx, &new, Mode::Settings, "/usr/local/bin/heimr").unwrap();
    assert_eq!(kicks(&sys), 1);
}

fn job_for(repo: &str) -> Vec<u8> {
    let words = ["/usr/local/bin/heimr", "--repo", repo, "remote", "poll"];
    let array: String = words.map(|w| format!("<string>{w}</string>")).concat();
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>ProgramArguments</key><array>{array}</array></dict></plist>").into_bytes()
}

#[test]
fn switching_off_leaves_the_jobs_of_another_repository_alone() {
    for (repo, stays) in [("/other", true), ("/repo", false)] {
        let sys = setup_as("TestMac", BASE);
        sys.add_file(Path::new("/other/heimr.toml"), BASE.as_bytes());
        sys.set_output("id -u", 0, "501\n");
        let (ctx, _) = load(&sys);
        let (poll, job) = (remote::poll_plist(&ctx), agent::plist_path(&ctx));
        sys.add_file(&poll, &job_for(repo));
        sys.add_file(&job, &job_for(repo));
        assert_eq!(remote::off(&ctx).unwrap(), 0);
        assert_eq!(sys.exists(&poll), stays, "{repo}");
        assert_eq!(agent::uninstall(&ctx).unwrap(), i32::from(stays));
        assert_eq!(
            sys.called("launchctl bootout gui/501/dev.heimr.agent"),
            !stays
        );
    }
}

fn job_of(sys: &FakeSystem, plist: &str) -> Vec<String> {
    Value::from_reader_xml(sys.file_text(Path::new(plist)).unwrap().as_bytes())
        .unwrap()
        .as_dictionary()
        .and_then(|d| d.get("ProgramArguments"))
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .filter_map(|w| w.as_string().map(String::from))
        .collect()
}

#[test]
fn the_jobs_get_absolute_paths_when_heimr_was_called_with_relative_ones() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    sys.add_file(Path::new("conf/heimr.toml"), BASE.as_bytes());
    sys.add_file(Path::new("keys/signers"), b"me ssh-ed25519 AAAA\n");
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("conf")),
        None,
        Some(PathBuf::from("mine/state.json")),
    )
    .unwrap();
    let mut asked = grant("read");
    asked.poll = 60;
    remote::record_grant(&ctx, &asked, Mode::Read, "/bin/heimr").unwrap();
    let policy = Policy {
        signers: Some("keys/signers".into()),
        ..Default::default()
    };
    agent::install(&ctx, None, "/bin/heimr", policy).unwrap();
    let daemon = heimr::background::daemon_plist(&ctx, "/bin/heimr", "test").unwrap();
    let daemon_plist = "/Library/LaunchDaemons/dev.heimr.background.plist";
    sys.add_file(Path::new(daemon_plist), daemon.as_bytes());
    let here = std::env::current_dir().unwrap();
    let full = |rel: &str| here.join(rel).to_string_lossy().into_owned();
    for plist in [AGENT_PLIST, POLL_PLIST, daemon_plist] {
        let words = job_of(&sys, plist);
        assert_eq!(words[1..3], ["--repo".to_string(), full("conf")], "{plist}");
        assert_eq!(
            words[3..5],
            ["--state".to_string(), full("mine/state.json")],
            "{plist}"
        );
    }
    assert_eq!(
        agent::load_policy(&ctx).unwrap().signers,
        Some(full("keys/signers"))
    );
    let said = heimr::doctor::remote_problems(&ctx).join("\n");
    assert!(!said.contains("another state file"), "{said}");
}

#[test]
fn an_agent_whose_repository_is_gone_is_named_and_can_be_removed() {
    for lost in ["/gone", "conf", "."] {
        let sys = setup_as("TestMac", BASE);
        launchable(&sys);
        let (ctx, _) = load(&sys);
        let jobs = [agent::plist_path(&ctx), remote::poll_plist(&ctx)];
        for job in &jobs {
            sys.add_file(job, &job_for(lost));
        }
        let said = heimr::doctor::remote_problems(&ctx).join("\n");
        assert!(said.contains("does not find its repository"), "{said}");
        assert_eq!(agent::uninstall(&ctx).unwrap(), 0, "{lost}");
        assert!(sys.called(&format!("rm -f {AGENT_PLIST}")), "{lost}");
        assert!(!sys.exists(Path::new(POLL_PLIST)), "{lost}");
    }
}

fn at_other<'a>(sys: &'a FakeSystem, config: &str) -> Ctx<'a> {
    sys.add_file(Path::new("/other/heimr.toml"), config.as_bytes());
    Ctx::load(
        sys,
        Some(PathBuf::from("/other")),
        None,
        Some(PathBuf::from("/state-other.json")),
    )
    .unwrap()
}

#[test]
fn a_permission_leaves_the_jobs_of_another_repository_alone() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let other = at_other(&sys, BASE);
    let mut asked = grant("settings");
    asked.poll = 60;
    remote::record_grant(&other, &asked, Mode::Settings, "/bin/heimr").unwrap();
    agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap();
    let poll = sys.file_text(Path::new(POLL_PLIST)).unwrap();
    assert!(poll.contains("<string>/other</string>"), "{poll}");
    let (ctx, _) = load(&sys);
    let before = sys.calls().len();
    remote::record_grant(&ctx, &asked, Mode::Settings, "/bin/heimr").unwrap();
    assert_eq!(sys.file_text(Path::new(POLL_PLIST)).unwrap(), poll);
    assert!(
        !sys.calls()[before..]
            .iter()
            .any(|c| c.starts_with("launchctl")),
        "{:?}",
        sys.calls()
    );
    let said = heimr::doctor::remote_problems(&ctx).join("\n");
    assert!(
        said.contains("The agent on this Mac works for /other"),
        "{said}"
    );
    let said = heimr::doctor::remote_problems(&other).join("\n");
    assert!(!said.contains("works for"), "{said}");
}

pub(super) fn begin(name: &str) {
    println!("PART {name}");
    eprintln!("PART {name}");
}

pub(super) fn part_of(out: &str, name: &str) -> String {
    out.split("PART ")
        .filter_map(|p| p.strip_prefix(&format!("{name}\n")))
        .collect()
}

#[test]
fn two_repositories_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let mut asked = grant("settings");
    asked.poll = 60;
    let (ctx, _) = load(&sys);
    let other = at_other(&sys, BASE);
    remote::record_grant(&other, &asked, Mode::Settings, "/bin/heimr").unwrap();
    begin("other installs");
    agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap();
    begin("allow");
    remote::record_grant(&ctx, &asked, Mode::Settings, "/bin/heimr").unwrap();
    begin("status");
    remote::status(&ctx).unwrap();
    begin("other status");
    remote::status(&other).unwrap();
    begin("take over");
    agent::install(&ctx, None, "/bin/heimr", Policy::default()).unwrap();
    begin("failed start");
    sys.set_output(&format!("launchctl bootstrap gui/501 {AGENT_PLIST}"), 5, "");
    agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap_err();
    begin("end");
}

#[test]
fn a_repository_that_loses_or_lacks_the_agent_is_told_so() {
    let out = crate::support::printed!("two_repositories_scenario");
    let part = |name: &str| part_of(&out, name);
    assert!(!part("other installs").contains("until now"), "{out}");
    let nobody = "works for /other, so no requests are processed";
    assert!(part("allow").contains(nobody), "{out}");
    assert!(part("status").contains(nobody), "{out}");
    assert!(!part("status").contains("Remote control is on"), "{out}");
    assert!(
        part("other status").contains("Remote control is on in mode settings"),
        "{out}"
    );
    assert!(
        part("take over").contains("worked for /other until now"),
        "{out}"
    );
    assert!(!part("take over").contains("nothing runs for"), "{out}");
    assert!(
        part("failed start").contains("worked for /repo until now"),
        "{out}"
    );
}

#[test]
fn runs_of_two_repositories_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    write_grant(&sys, &grant("settings"));
    let (ctx, mut state) = load(&sys);
    agent::install(&ctx, None, "/bin/heimr", Policy::default()).unwrap();
    let other = at_other(&sys, "[machine.TestMac]\ncontrol = true\n");
    remote::record_grant(&other, &grant("read"), Mode::Read, "/bin/heimr").unwrap();
    remote::off(&other).unwrap();
    agent::run(&ctx, &mut state, true).unwrap();
    begin("agent of the other");
    agent::status(&other).unwrap();
    begin("agent here");
    agent::status(&ctx).unwrap();
    begin("remote here");
    remote::status(&ctx).unwrap();
    begin("end");
}

#[test]
fn a_repository_shows_only_its_own_runs_and_requests() {
    let out = crate::support::printed!("runs_of_two_repositories_scenario");
    let part = |name: &str| part_of(&out, name);
    let other = part("agent of the other");
    assert!(other.contains("no report yet"), "{out}");
    assert!(!other.contains("Last run"), "{out}");
    assert!(other.contains("works for /repo"), "{out}");
    assert!(part("agent here").contains("Last run"), "{out}");
    assert!(!part("remote here").contains("switched off"), "{out}");
}

#[test]
fn what_an_older_heimr_logged_stays_with_the_repository_of_the_agent() {
    let logs = Path::new("/Users/test/Library/Logs/heimr");
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let other = at_other(&sys, BASE);
    agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap();
    sys.add_file(&logs.join("remote.log"), b"2026-12-01T00:00:00Z earlier\n");
    sys.add_file(&logs.join("report.json"), b"{}");
    remote::record_grant(&other, &grant("read"), Mode::Read, "/bin/heimr").unwrap();
    let log = sys.file_text(&logs.join("remote-other.log")).unwrap();
    assert!(
        log.contains("earlier\n") && log.contains("allowed"),
        "{log}"
    );
    let mut state = heimr::state::State::load(&sys, &other.state_path).unwrap();
    agent::run(&other, &mut state, false).unwrap();
    assert!(sys.exists(&logs.join("report-other.json")));
    for shared in ["report.json", "remote.log"] {
        assert!(!sys.exists(&logs.join(shared)), "{shared}");
    }
    let (ctx, _) = load(&sys);
    assert_eq!(agent::installed_interval(&ctx), None);
    assert_eq!(agent::installed_interval(&other), Some(900));
}

#[test]
fn an_agent_file_with_an_impossible_date_is_unread() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let (ctx, _) = load(&sys);
    agent::install(&ctx, None, "/bin/heimr", Policy::default()).unwrap();
    assert_eq!(agent::installed_interval(&ctx), Some(900));
    let path = agent::plist_path(&ctx);
    assert!(agent::Installed::read(&ctx, &path).is_some());
    let good = sys.file_text(&path).unwrap();
    let date = "<dict><key>Since</key><date>9999-12-31T23:59:59-01:00</date>";
    sys.add_file(&path, good.replacen("<dict>", date, 1).as_bytes());
    assert_eq!(agent::installed_interval(&ctx), None);
    assert!(agent::Installed::read(&ctx, &path).is_none());
}

fn old_logs(sys: &FakeSystem) -> [PathBuf; 2] {
    let logs = Path::new("/Users/test/Library/Logs/heimr");
    let files = ["report.json", "remote.log"].map(|name| logs.join(name));
    for file in &files {
        sys.add_file(file, b"earlier");
    }
    files
}

#[test]
fn what_an_older_heimr_logged_does_not_go_to_the_next_repository() {
    type Change = fn(&Ctx, &Ctx);
    let changes: [Change; 2] = [
        |ctx, _| {
            agent::install(ctx, None, "/bin/heimr", Policy::default()).unwrap();
        },
        |ctx, other| {
            agent::uninstall(other).unwrap();
            other.sys.remove(&agent::plist_path(other)).unwrap();
            agent::install(ctx, None, "/bin/heimr", Policy::default()).unwrap();
        },
    ];
    for change in changes {
        let sys = setup_as("TestMac", BASE);
        launchable(&sys);
        let other = at_other(&sys, BASE);
        agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap();
        let shared = old_logs(&sys);
        let (ctx, _) = load(&sys);
        change(&ctx, &other);
        for file in &shared {
            assert!(!sys.exists(file), "{}", file.display());
            let stem = file.file_name().unwrap().to_string_lossy();
            let theirs = file.with_file_name(stem.replacen('.', "-other.", 1));
            assert_eq!(sys.file_text(&theirs).as_deref(), Some("earlier"));
        }
        remote::record_grant(&ctx, &grant("read"), Mode::Read, "/bin/heimr").unwrap();
        let own = sys.file_text(&agent::own_log(&ctx, "remote.log")).unwrap();
        assert!(!own.contains("earlier"), "{own}");
    }
}

#[test]
fn an_agent_run_takes_over_everything_an_older_heimr_logged() {
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let other = at_other(&sys, BASE);
    agent::install(&other, None, "/bin/heimr", Policy::default()).unwrap();
    let shared = old_logs(&sys);
    let mut state = heimr::state::State::load(&sys, &other.state_path).unwrap();
    agent::run(&other, &mut state, false).unwrap();
    for file in &shared {
        assert!(!sys.exists(file), "{}", file.display());
    }
    let log = sys.file_text(&agent::own_log(&other, "remote.log"));
    assert_eq!(log.as_deref(), Some("earlier"));
}

#[test]
fn a_request_for_a_commit_that_is_still_on_its_way_waits() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("settings"));
    waiting(&sys, &fresh("apply", 40, Some(AT)), true);
    let known = git(&format!("cat-file -e {AT}^{{commit}}"));
    sys.set_output(&known, 128, "");
    let (ctx, mut state) = load(&sys);
    let mut run = remote::Run::load(&ctx, &mut Vec::new());
    let seq = remote::load_memo(&ctx).seq;
    let policy = Policy::default();
    assert!(!run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
    assert!(run.shown().is_none());
    assert_eq!(remote::load_memo(&ctx).seq, seq);
    sys.set_output(&known, 0, "");
    assert!(run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
}

fn agent_plist(program: &str) -> Vec<u8> {
    let label = "com.example.backup";
    let run = Value::Array(vec![Value::String(program.into())]);
    crate::support::xml(&dict(&[
        ("Label", Value::String(label.into())),
        ("ProgramArguments", run),
    ]))
}

fn service_mac() -> FakeSystem {
    let label = "com.example.backup";
    let sys = apply_mac("[machine.TestMac]\n\n[services]\nagents = [\"com.example.backup\"]\n");
    let rel = format!("Library/LaunchAgents/{label}.plist");
    sys.add_file(
        &Path::new("/repo/files/home").join(&rel),
        &agent_plist("/bin/new"),
    );
    sys.add_file(
        &Path::new("/Users/test").join(&rel),
        &agent_plist("/bin/old"),
    );
    let loaded =
        "x = {\n\tstate = running\n\tprogram = /bin/old\n\targuments = {\n\t\t/bin/old\n\t}\n}\n";
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(&format!("launchctl print gui/501/{label}"), 0, loaded);
    let bootout = format!("launchctl bootout gui/501/{label}");
    sys.set_output(&bootout, 0, "");
    sys.set_output_after(
        &bootout,
        &format!("launchctl print gui/501/{label}"),
        113,
        "",
    );
    sys.set_output(&format!("launchctl enable gui/501/{label}"), 0, "");
    sys.set_output_prefix("launchctl bootstrap", 0, "");
    sys
}

fn asked_from_afar(sys: &FakeSystem, mode: Mode, areas: &[&str]) -> agent::Answer {
    let (ctx, mut state) = load(sys);
    let rows = heimr::commands::collect(&ctx, &state, None, None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.mac_canon());
    }
    let policy = Policy::default();
    let mut g = grant(mode.name());
    g.areas = areas.iter().map(|a| a.to_string()).collect();
    remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), false, &[]),
        remote::Terms::new(mode, &g, &ground(&policy, true)),
    )
}

#[test]
fn only_a_mac_in_mode_manage_that_allows_services_loads_an_agent() {
    let changes = |sys: &FakeSystem| {
        sys.called("launchctl bootout")
            || sys.called("launchctl bootstrap")
            || sys.called("write /Users/test/Library/LaunchAgents")
    };
    let sys = service_mac();
    let a = asked_from_afar(&sys, Mode::Settings, &[]);
    assert!(!changes(&sys), "{a:?}");
    let sys = service_mac();
    let a = asked_from_afar(&sys, Mode::Manage, &["files"]);
    assert!(!changes(&sys), "{a:?} {:?}", sys.calls());
    assert!(
        a.left
            .iter()
            .any(|l| l.starts_with("it belongs to a service, and services are not allowed here")),
        "{a:?}"
    );
    let sys = service_mac();
    let a = asked_from_afar(&sys, Mode::Manage, &[]);
    assert!(sys.called("launchctl bootstrap"), "{a:?} {:?}", sys.calls());
}

fn undone_from_afar(sys: &FakeSystem, areas: &[&str]) -> agent::Answer {
    let (ctx, mut state) = load(sys);
    let run = heimr::journal::runs(&ctx).0[0].run.at;
    let mut req: heimr::remote::Request = serde_json::from_slice(&fresh("undo", 20, None)).unwrap();
    req.runs = [("TestMac".to_string(), run)].into_iter().collect();
    let policy = Policy::default();
    let mut g = grant("manage");
    g.areas = areas.iter().map(|a| a.to_string()).collect();
    let request = remote::Incoming::Accepted {
        req,
        signer: "p".into(),
        digest: "d".into(),
    };
    let ground = ground(&policy, true);
    let terms = remote::Terms::new(Mode::Manage, &g, &ground);
    remote::answer(&ctx, &mut state, request, terms)
}

#[test]
fn undo_from_afar_loads_an_agent_only_where_services_are_allowed() {
    let plist = "/Users/test/Library/LaunchAgents/com.example.backup.plist";
    let applied = || {
        let sys = service_mac();
        let (ctx, mut state) = load(&sys);
        let options = heimr::commands::ApplyOptions::default().all(true).yes(true);
        heimr::commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap();
        let print = "launchctl print gui/501/com.example.backup";
        let loaded = "x = {\n\tstate = running\n\tprogram = /bin/new\n}\n";
        sys.set_output(print, 0, loaded);
        let bootout = "launchctl bootout gui/501/com.example.backup";
        sys.set_output_after(bootout, print, 113, "");
        sys
    };
    let sys = applied();
    let before = sys.calls().len();
    let a = undone_from_afar(&sys, &["files"]);
    let calls = sys.calls().split_off(before);
    assert!(!calls.iter().any(|c| c.contains("bootout")), "{calls:?}");
    assert_eq!(sys.file(Path::new(plist)), Some(agent_plist("/bin/new")));
    let why = "it belongs to a service, and services are not allowed here: ~/Library/LaunchAgents/com.example.backup.plist";
    assert_eq!(a.left, [why], "{a:?}");
    let sys = applied();
    let a = undone_from_afar(&sys, &[]);
    assert_eq!(a.outcome, "done", "{a:?}");
    assert_eq!(sys.file(Path::new(plist)), Some(agent_plist("/bin/old")));
}

#[test]
fn an_agent_that_stays_down_is_a_failure_for_the_mac_that_asked() {
    let sys = service_mac();
    sys.set_output_full(
        "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/com.example.backup.plist",
        5,
        "",
        "Bootstrap failed: 5: Input/output error\n",
    );
    let a = asked_from_afar(&sys, Mode::Manage, &[]);
    assert_eq!(a.outcome, "failed", "{a:?}");
    let said = |l: &String| l.contains("com.example.backup was not loaded again");
    assert!(a.lines.iter().any(said), "{a:?}");
}

#[test]
fn another_mac_changes_links_and_leaves_what_macos_asks_about() {
    let config = "[machine.TestMac]\n\n[default_apps]\nbrowser = \"Orion\"\n\"ssh:\" = \"Orion\"\n";
    let with = |mode: Mode| {
        let sys = apply_mac(config);
        let desk = Desk::on(&sys);
        let a = asked_from_afar(&sys, mode, &[]);
        (desk.sets(), a, sys)
    };
    let (sets, a, sys) = with(Mode::Manage);
    assert_eq!(sets, ["ssh com.kagi.kagimacOS"], "{a:?}");
    assert_eq!(a.applied, ["ssh links"], "{a:?}");
    let left = "macOS asks a user at the screen of that Mac first: browser";
    assert_eq!(a.left, [left]);
    let (ctx, state) = load(&sys);
    let rows = heimr::commands::collect(&ctx, &state, Some("default_apps"), None).unwrap();
    assert_eq!(rows.len(), 2);
    let (sets, a, _) = with(Mode::Settings);
    assert!(sets.is_empty(), "{a:?}");
}

#[test]
fn a_switched_off_agent_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", BASE);
    launchable(&sys);
    let (ctx, _) = load(&sys);
    agent::install(&ctx, None, "/bin/heimr", Policy::default()).unwrap();
    write_grant(&sys, &grant("read"));
    for (loaded, name) in [(0, "loaded"), (113, "switched off")] {
        sys.set_output("launchctl print gui/501", 0, "");
        sys.set_output("launchctl print gui/501/dev.heimr.agent", loaded, "");
        begin(name);
        remote::status(&ctx).unwrap();
        println!("{}", remote::allowed(&ctx, &grant("read")).1);
    }
    begin("end");
}

#[test]
fn remote_status_says_when_macos_keeps_the_agent_from_running() {
    let out = crate::support::printed!("a_switched_off_agent_scenario");
    let on = "Remote control is on in mode read";
    assert_eq!(part_of(&out, "loaded").matches(on).count(), 2, "{out}");
    let off = part_of(&out, "switched off");
    assert!(!off.contains(on), "{out}");
    assert!(off.contains("no agent processes requests"), "{out}");
    assert!(off.contains("Login Items"), "{out}");
    assert!(off.contains("macOS does not run the agent"), "{out}");
}

#[test]
fn a_mode_the_repository_holds_lower_counts_for_a_waiting_request() {
    let sys = apply_mac(&format!("{BASE}\n[automation]\nremote = \"read\"\n"));
    write_grant(&sys, &grant("manage"));
    waiting(&sys, &fresh("apply", 50, Some(AT)), true);
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:5".into());
    let mut run = remote::Run::load(&ctx, &mut Vec::new());
    let policy = allows_dev();
    assert!(run
        .handle(&ctx, &mut state, &ground(&policy, true))
        .unwrap());
    let a = run.shown().unwrap();
    assert_eq!(a.outcome, "refused", "{a:?}");
    assert!(a.reason.unwrap().contains("allows mode read"));
    assert!(!sys.called("defaults write"), "{:?}", sys.calls());
}

#[test]
fn a_request_is_on_record_before_it_changes_anything() {
    for direct in [false, true] {
        let sys: &'static FakeSystem = Box::leak(Box::new(apply_mac(BASE)));
        write_grant(sys, &grant("settings"));
        let request = fresh("apply", 50, Some(AT));
        if direct {
            signature_ok(sys);
            let inbox = serde_json::json!({
                "received": agent::now(),
                "request": String::from_utf8(request).unwrap(),
                "signature": "SIG",
            });
            let inbox = serde_json::to_vec(&inbox).unwrap();
            sys.add_file(Path::new("/direct-request.json"), &inbox);
        } else {
            waiting(sys, &request, true);
        }
        let (ctx, mut state) = load(sys);
        state.set("defaults/dev.test/a", "i:5".into());
        let (tell, told) = std::sync::mpsc::channel();
        sys.set_program("defaults", move |args| {
            if args[0] == "write" {
                let memo = sys.file_text(Path::new("/remote-state.json"));
                tell.send(memo.unwrap()).unwrap();
            }
            let value = dict(&[("a", Value::Integer(5.into()))]);
            heimr::system::Output {
                code: 0,
                stdout: heimr::plistutil::to_xml(&value).unwrap(),
                stderr: String::new(),
            }
        });
        let mut run = remote::Run::load(&ctx, &mut Vec::new());
        let policy = allows_dev();
        run.handle(&ctx, &mut state, &ground(&policy, true))
            .unwrap();
        let memo: Memo = serde_json::from_str(&told.try_recv().unwrap()).unwrap();
        assert_eq!(memo.seq, 50, "direct {direct}");
        assert_eq!(memo.last.unwrap().outcome, "interrupted", "direct {direct}");
    }
}

#[test]
fn switching_off_leaves_the_report_of_another_mac_with_this_name_alone() {
    let other = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g other@test";
    for (key, replaced) in [(other, false), (PROBE, true)] {
        let sys = setup_as("TestMac", BASE);
        write_grant(&sys, &grant("read"));
        let push = withdrawable(&sys);
        let body = report_body("TestMac", key, 8, None);
        blob(&sys, TIP, "reports/TestMac.json", &body);
        let (ctx, _) = load(&sys);
        assert_eq!(remote::off(&ctx).unwrap(), 0);
        assert_eq!(sys.called(&push), replaced, "{:?}", sys.calls());
    }
}

#[test]
fn an_app_from_the_app_store_waits_for_a_person_without_failing_the_request() {
    let sys = setup_as(
        "TestMac",
        &format!(
            "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
        ),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("mas list", 0, "");
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let (ctx, mut state) = load(&sys);
    let a = remote::answer(
        &ctx,
        &mut state,
        accepted("apply", Some(AT), true, &[]),
        remote::Terms::new(
            Mode::Manage,
            &grant("manage"),
            &ground(&Policy::default(), true),
        ),
    );
    assert_eq!(a.outcome, "done", "{a:?}");
    assert_eq!(
        a.left,
        ["needs administrator rights: mas Keynote (361285480)"]
    );
    assert!(!sys.called("brew bundle"), "{:?}", sys.calls());
}
