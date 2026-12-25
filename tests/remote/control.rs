use crate::support::{dict, load, setup_as};
use heimr::agent::{self, Policy};
use heimr::commands::ApplyOptions;
use heimr::ctx::Ctx;
use heimr::doctor::Checks;
use heimr::fake::FakeSystem;
use heimr::remote::{self, Ask, Grant, Incoming, Memo, Mode};
use heimr::rollout::Rollout;
use heimr::system::System;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const PROBE: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJnlrKR1D+wJ76M82trvSaQ5IUhz9rYL1wxgeu2kgota probe@test";

const PROBE_PRINT: &str = "SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98";

const TIP: &str = "1111111111111111111111111111111111111111";

const AT: &str = "2222222222222222222222222222222222222222";

const SIG: &[u8] = b"-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";

const BASE: &str = "[machine.TestMac]\n\n[machine.Ctrl]\n\n[defaults.\"dev.test\"]\na = 1\n";

fn grant(mode: &str) -> Grant {
    Grant {
        mode: mode.into(),
        keys: vec![PROBE.into()],
        areas: Vec::new(),
        until: None,
        poll: 0,
        granted: 0,
    }
}

fn write_grant(sys: &FakeSystem, g: &Grant) {
    sys.add_file(
        Path::new("/remote.json"),
        &serde_json::to_vec_pretty(g).unwrap(),
    );
    if !sys.exists(Path::new("/remote-state.json")) {
        sys.add_file(Path::new("/remote-state.json"), b"{}");
    }
}

fn git(args: &str) -> String {
    format!("git -C /repo {args}")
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
    git("fetch --quiet --no-tags --no-write-fetch-head --prune origin +refs/heads/heimr/reports/*:refs/heimr/heimr/reports/*")
}

fn report_tip(sys: &FakeSystem, machine: &str, commit: &str) {
    sys.set_output(&fetch_reports_cmd(), 0, "");
    branch_tip(sys, &format!("heimr/reports/{machine}"), commit);
}

fn looked_at_reports(sys: &FakeSystem) -> bool {
    sys.calls().iter().any(|c| c.contains("heimr/reports"))
}

fn no_branch(sys: &FakeSystem, branch: &str) {
    sys.set_output_full(
        &fetch_cmd(branch),
        128,
        "",
        &format!("fatal: couldn't find remote ref {branch}\n"),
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

fn signature_ok(sys: &FakeSystem) {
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

struct Window {
    issued: u64,
    expires: u64,
}

fn request_with(
    machines: &[&str],
    command: &str,
    seq: u64,
    at: Option<&str>,
    valid: Window,
) -> Vec<u8> {
    let Window { issued, expires } = valid;
    let r = remote::Request {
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

fn fresh(command: &str, seq: u64, at: Option<&str>) -> Vec<u8> {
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

fn waiting(sys: &FakeSystem, payload: &[u8], signed: bool) {
    on_branch(sys);
    branch_tip(sys, "requests", TIP);
    blob(sys, TIP, "requests/TestMac.json", payload);
    blob(sys, TIP, "requests/TestMac.json.sig", SIG);
    if signed {
        signature_ok(sys);
    }
}

fn reason(incoming: Option<Incoming>) -> String {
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
                &["Other"],
                "plan",
                10,
                None,
                Window {
                    issued: now,
                    expires: now + 3600,
                },
            ),
            "meant for Other",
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

fn ground(policy: &Policy, may_apply: bool) -> remote::Ground<'_> {
    remote::Ground {
        policy,
        trusted: true,
        signed: true,
        uncommitted: &[],
        may_apply,
    }
}

fn accepted(command: &str, at: Option<&str>, new: bool, areas: &[&str]) -> Incoming {
    let now = agent::now();
    Incoming::Accepted {
        req: remote::Request {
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
                uncommitted: &["heimr.toml".to_string()],
                may_apply: true,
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

fn report_key_files(sys: &FakeSystem) {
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

fn publishable(sys: &FakeSystem) {
    on_branch(sys);
    report_key_files(sys);
    no_branch(sys, "heimr/reports/TestMac");
    sys.set_output(&git("read-tree --empty"), 0, "");
    sys.set_output(&git("hash-object -w --stdin"), 0, "aaaa\n");
    for path in ["reports/TestMac.json", "reports/TestMac.json.sig"] {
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

#[test]
fn a_mac_that_switched_off_withdraws_its_report() {
    let sys = setup_as("TestMac", BASE);
    on_branch(&sys);
    sys.add_file(
        Path::new("/remote-state.json"),
        br#"{"published": "x", "published_at": 5}"#,
    );
    branch_tip(&sys, "heimr/reports/TestMac", TIP);
    sys.set_output(&git(&format!("read-tree {TIP}")), 0, "");
    for path in ["reports/TestMac.json", "reports/TestMac.json.sig"] {
        sys.set_output(
            &git(&format!("update-index --force-remove -- {path}")),
            0,
            "",
        );
    }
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
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    assert!(sys.called(&push), "{:?}", sys.calls());
    assert!(remote::load_memo(&ctx).published.is_none());
}

fn sendable(sys: &FakeSystem) {
    on_branch(sys);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    sys.set_output(&git("fetch --quiet origin"), 0, "");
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
    for path in [
        "requests/Air.json",
        "requests/Air.json.sig",
        "requests/Mini.json",
        "requests/Mini.json.sig",
    ] {
        sys.set_output(
            &git(&format!(
                "update-index --add --cacheinfo 100644,bbbb,{path}"
            )),
            0,
            "",
        );
    }
    sys.set_output(&git("write-tree"), 0, "tttt\n");
    for what in ["apply for Air, Mini", "apply for Air", "plan for Air"] {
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

fn ask(command: &'static str) -> Ask {
    Ask {
        command,
        new: false,
        areas: Vec::new(),
        no_quit: false,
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
    assert!(run("settings", vec![PROBE.into()], vec!["sudo".into()], None).is_err());
    assert!(run("read", vec![PROBE.into()], vec![], Some(5)).is_err());
    assert!(!sys.exists(Path::new("/remote.json")));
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

fn report_body(machine: &str, key: &str, seq: u64, digest: Option<&str>) -> Vec<u8> {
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

type Untrusted<'a> = (Vec<u8>, Option<&'a [u8]>, bool, &'a str, bool);

#[test]
fn a_report_that_cannot_be_trusted_is_set_apart() {
    let other = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA7n3Al4O8+8NcJ9qO0JxC8cS1b8W0kq7Bv7m1jzX1y0 other@test";
    let cases: Vec<Untrusted> = vec![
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
            remote::Seen::Untrusted(why) => assert!(why.contains(expected), "{expected}: {why}"),
            other => panic!("{expected}: {other:?}"),
        }
    }
}

#[test]
fn an_answer_to_a_replaced_request_is_not_taken_as_mine() {
    let sent = remote::Sent {
        req: remote::Request {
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
    assert!(remote::trust(&ctx, "Air", "SHA256:short").is_err());
    assert!(remote::trust(&ctx, "Nobody", PROBE_PRINT).is_err());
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
fn remote_off_takes_the_report_back_without_an_agent() {
    let sys = setup_as("TestMac", BASE);
    write_grant(&sys, &grant("read"));
    sys.add_file(
        Path::new("/remote-state.json"),
        br#"{"published": "x", "published_at": 5}"#,
    );
    on_branch(&sys);
    branch_tip(&sys, "heimr/reports/TestMac", TIP);
    sys.set_output(&git(&format!("read-tree {TIP}")), 0, "");
    for path in ["reports/TestMac.json", "reports/TestMac.json.sig"] {
        sys.set_output(
            &git(&format!("update-index --force-remove -- {path}")),
            0,
            "",
        );
    }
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
    let (ctx, _) = load(&sys);
    assert_eq!(remote::off(&ctx).unwrap(), 0);
    assert!(sys.called(&push), "{:?}", sys.calls());
    assert!(remote::load_memo(&ctx).published.is_none());
}

fn sent_for(machine: &str, seq: u64) -> remote::Sent {
    remote::Sent {
        req: remote::Request {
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
    }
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
    assert_eq!(
        remote::replaced(&ctx, &["Air".into()], &sent_for("Air", 9)),
        vec!["Air".to_string()]
    );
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
    sys.set_output(
        &git("config --get remote.origin.url"),
        0,
        "forgejo:me/mac-config.git\n",
    );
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
        "the new key stays out of Time Machine: {:?}",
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
        "the repository's own git configuration is left alone: {:?}",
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
        "agent that picks up requests is not installed",
        "poll that looks for requests",
        "answers only through your SSH agent",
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
        .find(|f| f.text.contains("picks up requests is not installed"))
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
        uncommitted: &[],
        may_apply: true,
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
            uncommitted: &[],
            may_apply: true,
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
    sys.set_output(&fetch_reports_cmd(), 0, "");
    for what in ["plan for Mini", "apply for Air, Mini"] {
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
            "update-index --add --cacheinfo 100644,bbbb,requests/Air.json"
        )),
        "{:?}",
        sys.calls()
    );
    let sent = remote::send(&ctx, &["Air".into(), "Mini".into()], &ask("apply")).unwrap();
    assert!(sent.held.is_empty());
    assert_eq!(sent.req.machines, ["Air", "Mini"]);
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
        out.contains("no trusted report from Air says whether it took the apply request"),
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
        out.contains("no trusted report from Air says whether it took the apply request"),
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
    let fetch = "git -C /repo -c rebase.autoStash=false -c core.quotePath=false fetch --quiet";
    sys.set_output_full(fetch, 128, "", "Permission denied (publickey).\n");
    sys.set_output("git -C /repo fetch --quiet", 0, "");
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
    let env = sys.environment_of("git -C /repo fetch --quiet").unwrap();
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
