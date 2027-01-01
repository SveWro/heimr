use super::control::{
    agent_report, air_reports, allows_dev, fresh, git, grant, ground, reason, request_with,
    sendable, signature_ok, waiting, write_grant, Window, AIR, AT, BASE,
};
use crate::support::desk::Desk;
use crate::support::{child, dict, int, load, printed, setup_as, ONLY_PACKAGES};
use heimr::agent::{self, Answer, LastRun, Policy};
use heimr::commands::{self, ApplyOptions};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::fleet::undo::{undo, Way, Wish};
use heimr::fleet::waves;
use heimr::journal;
use heimr::remote::{self, Ask, Grant, Incoming, Memo, Mode, Request};
use heimr::state::State;
use heimr::system::System;
use std::path::{Path, PathBuf};

const EXPORT: &str = "defaults export dev.test -";

const SIGN: &str = "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/.ssh/control.pub";

fn value(sys: &FakeSystem) -> i64 {
    let out = sys.run("defaults", &["export", "dev.test", "-"]).unwrap();
    let now = heimr::plistutil::parse_dict(&out.stdout);
    now["a"].as_signed_integer().unwrap()
}

fn apply(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
}

fn applied_mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    apply(&sys);
    assert_eq!(value(&sys), 1);
    sys
}

fn newest(sys: &FakeSystem) -> u64 {
    let (ctx, _) = load(sys);
    journal::runs(&ctx).0[0].run.at
}

fn records(sys: &FakeSystem) -> Vec<PathBuf> {
    sys.list_files(Path::new("/state.undo")).unwrap_or_default()
}

fn request(run: Option<u64>, areas: &[&str], seq: u64) -> Request {
    let bytes = fresh("undo", seq, None);
    let mut req: Request = serde_json::from_slice(&bytes).unwrap();
    req.areas = areas.iter().map(|a| a.to_string()).collect();
    req.runs = run
        .map(|at| ("TestMac".to_string(), at))
        .into_iter()
        .collect();
    req
}

fn accepted(req: Request) -> Incoming {
    Incoming::Accepted {
        req,
        signer: "probe@test".into(),
        digest: "d".into(),
    }
}

fn answered(sys: &FakeSystem, req: Request, mode: &str, policy: &Policy) -> Answer {
    let (mut ctx, mut state) = load(sys);
    ctx.no_root = true;
    let grant = grant(mode);
    let ground = ground(policy, true);
    let terms = remote::Terms::new(Mode::parse(mode).unwrap(), &grant, &ground);
    remote::answer(&ctx, &mut state, accepted(req), terms)
}

#[test]
fn undo_from_another_mac_puts_the_last_run_back_and_says_so() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let a = answered(&sys, request(Some(run), &[], 20), "settings", &allows_dev());
    assert_eq!(a.outcome, "done", "{a:?}");
    assert_eq!(a.applied, ["dev.test a"], "{a:?}");
    assert_eq!((a.run, a.left.len()), (Some(run), 0), "{a:?}");
    assert_eq!(value(&sys), 5);
    assert!(records(&sys).is_empty());
    assert!(remote::summary(&a).ends_with("1 reverted"), "{a:?}");
    assert!(!sys.calls().iter().any(|c| c.contains("sudo")));
}

#[test]
fn undo_refuses_every_run_but_the_one_the_request_names() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    for (named, why) in [
        (
            Some(run - 60),
            "the last one recorded on this Mac is that of",
        ),
        (None, "does not name the run"),
    ] {
        let a = answered(&sys, request(named, &[], 20), "manage", &allows_dev());
        assert_eq!(a.outcome, "refused", "{a:?}");
        assert!(a.reason.as_ref().unwrap().contains(why), "{a:?}");
    }
    assert_eq!(value(&sys), 1);
    let mut other = request(None, &[], 20);
    other.runs.insert("Air".into(), run);
    let a = answered(&sys, other, "manage", &allows_dev());
    assert!(a.reason.unwrap().contains("does not name the run"));
    let record = records(&sys).remove(0);
    sys.add_file(&Path::new("/state.undo").join(record), b"{ half");
    let a = answered(&sys, request(Some(run), &[], 20), "manage", &allows_dev());
    assert!(a.reason.unwrap().contains("damaged"));
    let empty = setup_as("TestMac", BASE);
    let a = answered(&empty, request(Some(run), &[], 20), "manage", &allows_dev());
    assert!(a.reason.unwrap().contains("no run of heimr apply"));
}

#[test]
fn a_damaged_newest_record_hides_the_older_run_from_a_request() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    sys.add_file(Path::new("/state.undo/99999999.json"), b"{ half");
    let a = answered(&sys, request(Some(run), &[], 20), "manage", &allows_dev());
    assert!(a.reason.unwrap().contains("damaged"));
    assert_eq!(value(&sys), 1);
}

#[test]
fn undo_from_afar_leaves_what_apply_from_afar_would_not_write() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let held = answered(
        &sys,
        request(Some(run), &[], 20),
        "settings",
        &Policy::default(),
    );
    assert_eq!(held.outcome, "done", "{held:?}");
    assert_eq!(held.left, ["held for a person at this Mac: dev.test a"]);
    assert_eq!(held.lines, [remote::NOTHING_TO_UNDO]);
    assert_eq!(value(&sys), 1);
    let elsewhere = answered(
        &sys,
        request(Some(run), &["dock"], 21),
        "manage",
        &allows_dev(),
    );
    assert!(elsewhere.applied.is_empty(), "{elsewhere:?}");
    assert!(elsewhere.lines[1].contains("1 change of that run in other areas"));
    let (ctx, mut state) = load(&sys);
    let narrow = Grant {
        areas: vec!["dock".into()],
        ..grant("manage")
    };
    let policy = allows_dev();
    let ground = ground(&policy, true);
    let terms = remote::Terms::new(Mode::Manage, &narrow, &ground);
    let req = accepted(request(Some(run), &[], 22));
    let kept = remote::answer(&ctx, &mut state, req, terms);
    assert_eq!(kept.left, ["defaults is not allowed here: dev.test a"]);
    assert_eq!(value(&sys), 1);
    let taken = answered(
        &sys,
        request(Some(run), &[], 23),
        "manage",
        &Policy::default(),
    );
    assert_eq!(taken.applied, ["dev.test a"], "manage takes held domains");
}

#[test]
fn undo_from_afar_leaves_an_area_that_is_switched_off_by_now() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let off = format!("{BASE}\n[manage]\ndefaults = false\n");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    let a = answered(&sys, request(Some(run), &[], 20), "manage", &allows_dev());
    assert_eq!(a.outcome, "done", "{a:?}");
    assert!(a.applied.is_empty(), "{a:?}");
    assert_eq!(
        a.left,
        ["defaults is switched off for TestMac with [manage] defaults = false, so heimr leaves it unchanged: dev.test a"]
    );
    assert_eq!(value(&sys), 1);
    assert_eq!(records(&sys).len(), 1);
}

#[test]
fn undo_from_afar_waits_for_a_login_and_for_an_agent_that_may_write() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let (mut ctx, mut state) = load(&sys);
    let policy = allows_dev();
    let grant = grant("manage");
    for (may_apply, trusted, why) in [(false, true, "--no-apply"), (true, false, "did not pass")] {
        let ground = remote::Ground {
            policy: &policy,
            trusted,
            signed: true,
            unfinished: None,
            may_apply,
            rows: None,
        };
        let terms = remote::Terms::new(Mode::Manage, &grant, &ground);
        let req = accepted(request(Some(run), &[], 20));
        let a = remote::answer(&ctx, &mut state, req, terms);
        assert_eq!(a.outcome, "refused", "{a:?}");
        assert!(a.reason.unwrap().contains(why));
    }
    ctx.no_session = true;
    let ground = ground(&policy, true);
    let terms = remote::Terms::new(Mode::Manage, &grant, &ground);
    let req = accepted(request(Some(run), &[], 20));
    let a = remote::answer(&ctx, &mut state, req, terms);
    assert!(a.left[0].starts_with("waits until a user is logged in"));
    assert_eq!(value(&sys), 1);
}

#[test]
fn a_value_changed_since_the_run_stays_and_is_named() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    sys.set_plist(EXPORT, &dict(&[("a", int(9))]));
    let a = answered(&sys, request(Some(run), &[], 20), "manage", &allows_dev());
    assert!(a.applied.is_empty(), "{a:?}");
    assert_eq!(a.left.len(), 1, "{a:?}");
    assert!(a.left[0].ends_with(": dev.test a"), "{a:?}");
    assert_eq!(value(&sys), 9);
}

const INFO: &str = "brew info --json=v2 --installed";

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const EMPTY: &str = r#"{"formulae":[],"casks":[]}"#;

const JQ: &str = r#"{"formulae":[{"name":"jq","full_name":"jq","versions":{"stable":"1.0"},"revision":0,"outdated":false,"pinned":false,"linked_keg":"1.0","installed":[{"version":"1.0","installed_on_request":true,"runtime_dependencies":[]}]}],"casks":[]}"#;

const ZED: &str = r#"{"formulae":[],"casks":[{"token":"zed","full_token":"zed","installed":"1.0","version":"1.0","outdated":false,"pinned":false,"auto_updates":true,"bundle_short_version":"1.0"}]}"#;

const REMOVE: &str = "brew uninstall --formula --force jq";

fn homebrew_mac(packages: &str, then: &str) -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[packages]\n{packages}\n"),
    );
    for (call, said) in [
        ("brew --version", "Homebrew 7.0.7\n"),
        ("brew update --quiet", ""),
        ("brew tap", ""),
        ("mas list", ""),
        ("code --list-extensions", ""),
        ("npm ls -g --json --depth=0", r#"{"dependencies":{}}"#),
        ("go env GOBIN", "\n"),
        ("go env GOPATH", "/Users/test/go\n"),
        ("uv tool list", ""),
        ("ps -A -o comm=", "/sbin/launchd\n"),
        (BUNDLE, ""),
        (INFO, EMPTY),
        (REMOVE, "Uninstalling jq\n"),
        (
            "mdfind kMDItemContentType == com.apple.application-bundle",
            "",
        ),
        ("/usr/bin/sudo -k", ""),
    ] {
        sys.set_output(call, 0, said);
    }
    sys.set_output_after(BUNDLE, INFO, 0, then);
    sys.set_output_after(REMOVE, INFO, 0, EMPTY);
    sys
}

fn installed_mac(packages: &str, then: &str) -> FakeSystem {
    let sys = homebrew_mac(packages, then);
    apply(&sys);
    assert_eq!(records(&sys).len(), 1, "{:?}", sys.calls());
    sys
}

fn removals(sys: &FakeSystem) -> usize {
    let calls = sys.calls();
    calls.iter().filter(|c| c.contains(" uninstall")).count()
}

#[test]
fn undo_from_afar_removes_packages_only_when_asked_and_only_with_manage() {
    let sys = installed_mac("formulae = [\"jq\"]", JQ);
    let run = newest(&sys);
    let plain = answered(
        &sys,
        request(Some(run), &[], 20),
        "manage",
        &Policy::default(),
    );
    assert_eq!(plain.lines[0], remote::NOTHING_TO_UNDO);
    assert!(plain.lines[1].contains("1 package that run installed remains"));
    let settings = answered(
        &sys,
        request(Some(run), &["packages"], 21),
        "settings",
        &Policy::default(),
    );
    assert_eq!(settings.left, ["packages is not allowed here: formula jq"]);
    let (ctx, mut state) = load(&sys);
    let (policy, grant) = (Policy::default(), grant("manage"));
    let unsigned = remote::Ground {
        policy: &policy,
        trusted: true,
        signed: false,
        unfinished: None,
        may_apply: true,
        rows: None,
    };
    let terms = remote::Terms::new(Mode::Manage, &grant, &unsigned);
    let req = accepted(request(Some(run), &["packages"], 22));
    let a = remote::answer(&ctx, &mut state, req, terms);
    assert!(a.left[0].starts_with("needs a commit signed by"), "{a:?}");
    assert_eq!(removals(&sys), 0);
    let gone = answered(
        &sys,
        request(Some(run), &["packages"], 23),
        "manage",
        &Policy::default(),
    );
    assert_eq!(gone.applied, ["formula jq"], "{gone:?}");
    assert_eq!(removals(&sys), 1);
}

const FISH: &str = "/opt/homebrew/bin/fish";
const WITH_FISH: &str = r#"{"formulae":[{"name":"fish","full_name":"fish","versions":{"stable":"4.1"},"revision":0,"outdated":false,"pinned":false,"linked_keg":"4.1","installed":[{"version":"4.1","installed_on_request":true}]}],"casks":[]}"#;
const REMOVE_FISH: &str = "brew uninstall --formula --force fish";
const ASK_SHELL: &str = "dscl . -read /Users/me UserShell";

fn mac_with_fish_as_the_shell() -> FakeSystem {
    let packages = format!("formulae = [\"jq\"]\n\n[system]\nshell = \"{FISH}\"");
    let sys = installed_mac(&packages, JQ);
    let config = format!("{ONLY_PACKAGES}[packages]\nformulae = [\"jq\", \"fish\"]\n\n[system]\nshell = \"{FISH}\"\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output_after(BUNDLE, INFO, 0, WITH_FISH);
    sys.set_output("id -un", 0, "me\n");
    sys.set_output(ASK_SHELL, 0, "UserShell: /bin/zsh\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"brew");
    let real = Path::new("/opt/homebrew/Cellar/fish/4.1/bin/fish");
    for shell in [Path::new("/bin/zsh"), real, Path::new(FISH)] {
        sys.add_file_mode(shell, b"shell", 0o755);
    }
    sys.add_link(Path::new(FISH), real);
    let listed = format!("/bin/zsh\n{FISH}\n");
    sys.add_file(Path::new("/etc/shells"), listed.as_bytes());
    let change = format!("/usr/bin/sudo -n /usr/bin/chsh -s {FISH} me");
    sys.set_output(&change, 0, "");
    sys.set_output_after(&change, ASK_SHELL, 0, format!("UserShell: {FISH}\n"));
    sys.set_output(REMOVE_FISH, 0, "");
    sys.set_output_after(REMOVE_FISH, INFO, 0, EMPTY);
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    ctx.interactive = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert!(sys.called(&change), "{:?}", sys.calls());
    sys
}

#[test]
fn undo_from_afar_keeps_the_formula_of_the_login_shell_and_names_it() {
    for areas in [&["packages", "system"][..], &["packages"]] {
        for terminal in [false, true] {
            let sys = mac_with_fish_as_the_shell();
            let wish = request(Some(newest(&sys)), areas, 20);
            let (mut ctx, mut state) = load(&sys);
            (ctx.no_root, ctx.terminal) = (true, terminal);
            let (grant, policy) = (grant("manage"), Policy::default());
            let ground = ground(&policy, true);
            let terms = remote::Terms::new(Mode::Manage, &grant, &ground);
            let a = remote::answer(&ctx, &mut state, accepted(wish), terms);
            assert!(!sys.called(REMOVE_FISH), "{terminal} {areas:?} {a:?}");
            let named = |l: &&String| l.contains("login shell") && l.contains("formula fish");
            assert_eq!(a.left.iter().filter(named).count(), 1, "{a:?}");
            assert!(a.applied.is_empty(), "{a:?}");
        }
    }
}

fn mac_with_another_time_zone() -> FakeSystem {
    let config = format!("{BASE}\n[system]\ntimezone = \"Europe/Berlin\"\n");
    let sys = setup_as("TestMac", &config);
    sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let (ask, zones) = ("readlink /etc/localtime", "/var/db/timezone/zoneinfo");
    let set = "/usr/bin/sudo -n /usr/sbin/systemsetup -settimezone Europe/Berlin";
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output(ask, 0, format!("{zones}/Europe/Rome\n"));
    sys.set_output(set, 0, "");
    sys.set_output_after(set, ask, 0, format!("{zones}/Europe/Berlin\n"));
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert!(sys.called(set));
    sys
}

#[test]
fn undo_of_every_area_says_why_a_system_value_stays() {
    let sys = mac_with_another_time_zone();
    let run = newest(&sys);
    let all: Vec<&str> = remote::mode_areas(Mode::Manage)
        .iter()
        .map(|a| a.name())
        .collect();
    let elsewhere = |a: &Answer| a.lines.iter().any(|l| l.contains("in other areas"));
    let one = answered(
        &sys,
        request(Some(run), &["dock"], 20),
        "manage",
        &allows_dev(),
    );
    assert!(elsewhere(&one) && one.left.is_empty(), "{one:?}");
    let every = answered(&sys, request(Some(run), &all, 21), "manage", &allows_dev());
    assert_eq!(every.applied, ["dev.test a"], "{every:?}");
    let left = ["changing it back needs administrator rights and a terminal: system timezone"];
    assert_eq!(every.left, left, "{every:?}");
    assert!(!elsewhere(&every), "{every:?}");
}

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn cask_index(artifacts: &str) -> Vec<u8> {
    let casks =
        format!(r#"{{"casks":{{"zed":{{"version":"1.0","raw_artifacts":[{artifacts}]}}}}}}"#);
    serde_json::to_vec(&serde_json::json!({"payload": casks})).unwrap()
}

#[test]
fn undo_from_afar_leaves_a_cask_that_may_ask_for_a_password() {
    let remove = "brew uninstall --cask --force zed";
    for (index, left) in [
        (None, 1),
        (Some(r#"[":pkg",["Zed.pkg"]]"#), 1),
        (Some(r#"[":uninstall",{":pkgutil":"dev.zed"}]"#), 1),
        (Some(r#"[":app",["Zed.app"]]"#), 0),
    ] {
        let sys = installed_mac("casks = [\"zed\"]", ZED);
        sys.set_output(remove, 0, "");
        sys.set_output_after(remove, INFO, 0, EMPTY);
        if let Some(artifacts) = index {
            sys.add_file(Path::new(INDEX), &cask_index(artifacts));
        }
        let run = newest(&sys);
        let a = answered(
            &sys,
            request(Some(run), &["packages"], 20),
            "manage",
            &Policy::default(),
        );
        let stays = ["its removal may need administrator rights: Homebrew app zed"];
        assert_eq!(a.left, stays[..left], "{index:?} {a:?}");
        assert_eq!(removals(&sys), 1 - left, "{index:?} {a:?}");
    }
}

fn payload(req: &Request) -> Vec<u8> {
    serde_json::to_vec_pretty(req).unwrap()
}

fn picked(
    sys: &FakeSystem,
    bytes: &[u8],
    signed: bool,
    mode: Mode,
    memo: &mut Memo,
) -> Option<Incoming> {
    waiting(sys, bytes, signed);
    let (ctx, _) = load(sys);
    remote::pick_up(&ctx, &grant(mode.name()), mode, memo).unwrap()
}

#[test]
fn an_undo_request_is_taken_once_and_never_again() {
    let sys = setup_as("TestMac", BASE);
    let mut memo = Memo::default();
    let bytes = payload(&request(Some(7), &[], 7));
    let got = picked(&sys, &bytes, true, Mode::Settings, &mut memo);
    assert!(matches!(got, Some(Incoming::Accepted { .. })));
    assert_eq!(memo.seq, 7);
    assert!(picked(&sys, &bytes, true, Mode::Settings, &mut memo).is_none());
    let mut other_tip = Memo {
        seq: 7,
        ..Default::default()
    };
    let why = reason(picked(&sys, &bytes, true, Mode::Settings, &mut other_tip));
    assert!(
        why.contains("not higher") || why.contains("came first"),
        "{why}"
    );
}

#[test]
fn an_undo_request_is_refused_forged_late_misaddressed_or_beyond_the_mode() {
    let now = agent::now();
    let hour = Window {
        issued: now,
        expires: now + 3600,
    };
    let past = Window {
        issued: now - 7200,
        expires: now - 3600,
    };
    let good = payload(&request(Some(7), &[], 9));
    let late = request_with(&["TestMac"], "undo", 9, None, past);
    let other = request_with(&["Air"], "undo", 9, None, hour);
    let cases = [
        (
            &good,
            false,
            Mode::Manage,
            "not signed by a key this Mac allows",
        ),
        (&late, true, Mode::Manage, "expired"),
        (&other, true, Mode::Manage, "meant for Air"),
        (
            &good,
            true,
            Mode::Read,
            "allows mode read, and undo needs settings",
        ),
    ];
    for (bytes, signed, mode, expected) in cases {
        let sys = applied_mac(BASE);
        let mut memo = Memo::default();
        let why = reason(picked(&sys, bytes, signed, mode, &mut memo));
        assert!(why.contains(expected), "{why}");
        assert_eq!(value(&sys), 1);
    }
}

#[test]
fn a_command_a_newer_heimr_added_is_named_instead_of_a_parse_error() {
    let sys = setup_as("TestMac", BASE);
    let mut later = serde_json::to_value(request(None, &[], 9)).unwrap();
    later["command"] = "polish".into();
    later["shine"] = 3.into();
    let bytes = serde_json::to_vec(&later).unwrap();
    let why = reason(picked(
        &sys,
        &bytes,
        true,
        Mode::Manage,
        &mut Memo::default(),
    ));
    assert!(
        why.contains("\"polish\" is not a request heimr knows"),
        "{why}"
    );
    assert!(why.contains(env!("CARGO_PKG_VERSION")), "{why}");
}

fn agent_runs(sys: &FakeSystem) -> serde_json::Value {
    let (ctx, mut state) = load(sys);
    agent::run(&ctx, &mut state, true).unwrap();
    agent_report(sys)
}

#[test]
fn the_agent_offers_its_last_run_and_marks_the_one_before_an_undo() {
    let sys = applied_mac(BASE);
    let first = newest(&sys);
    assert!(agent_runs(&sys).get("undo").is_none(), "no grant, no word");
    let mut record: serde_json::Value = {
        let (ctx, _) = load(&sys);
        let run = &journal::runs(&ctx).0[0];
        serde_json::from_slice(&sys.read(&run.path).unwrap().unwrap()).unwrap()
    };
    record["at"] = (first + 100).into();
    let bytes = serde_json::to_vec(&record).unwrap();
    sys.add_file(Path::new("/state.undo/00000500.json"), &bytes);
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    write_grant(&sys, &grant("settings"));
    let mut req = request(Some(first + 100), &[], 30);
    req.issued = agent::now();
    waiting(&sys, &payload(&req), true);
    let r = agent_runs(&sys);
    assert_eq!(r["answer"]["outcome"], "done", "{r}");
    assert_eq!(r["answer"]["run"], first + 100, "{r}");
    assert_eq!(r["undo"]["run"], first, "{r}");
    assert_eq!(r["undo"]["earlier"], true, "{r}");
    assert_eq!(r["undo"]["changes"][0], "defaults dev.test a", "{r}");
    assert_eq!(value(&sys), 5);
    assert_eq!(
        remote::load_memo(&ctx).taken_back,
        [(first + 100, 1)].into()
    );
}

fn two_runs() -> (FakeSystem, u64, u64) {
    let sys = applied_mac(BASE);
    let newer = newest(&sys);
    let (ctx, _) = load(&sys);
    let mut recorded = journal::runs(&ctx).0.remove(0);
    recorded.run.at = newer - 100;
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
    let both = format!("{BASE}b = 1\n");
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    sys.set_plist(EXPORT, &dict(&[("a", int(1)), ("b", int(7))]));
    apply(&sys);
    let last = newest(&sys);
    (sys, newer - 100, last)
}

fn undo_through_the_agent(sys: &FakeSystem, run: u64, seq: u64) -> serde_json::Value {
    let (ctx, _) = load(sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    write_grant(sys, &grant("settings"));
    let mut req = request(Some(run), &[], seq);
    req.issued = agent::now();
    waiting(sys, &payload(&req), true);
    agent_runs(sys)
}

#[test]
fn a_report_names_the_only_run_a_request_took_back() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let r = undo_through_the_agent(&sys, run, 30);
    assert_eq!(r["answer"]["outcome"], "done", "{r}");
    assert!(records(&sys).is_empty(), "{r}");
    assert!(r["undo"].get("run").is_none(), "{r}");
    let taken = serde_json::json!({ run.to_string(): 1 });
    assert_eq!(r["undo"]["taken"], taken, "{r}");
}

#[test]
fn a_run_with_something_left_does_not_block_the_one_before_it() {
    let (sys, older, newer) = two_runs();
    sys.set_plist(EXPORT, &dict(&[("a", int(1)), ("b", int(9))]));
    let r = undo_through_the_agent(&sys, older, 30);
    assert_eq!(r["answer"]["outcome"], "refused", "{r}");
    assert_eq!(r["undo"]["run"], newer, "{r}");
    assert!(r["undo"].get("before").is_none(), "{r}");
    let r = undo_through_the_agent(&sys, newer, 31);
    assert_eq!(r["answer"]["lines"][0], remote::NOTHING_TO_UNDO, "{r}");
    assert_eq!(
        r["undo"]["run"], newer,
        "what is left remains on offer: {r}"
    );
    assert_eq!(r["undo"]["asked"], true, "{r}");
    assert_eq!(r["undo"]["before"]["run"], older, "{r}");
    assert_eq!(r["undo"]["before"]["changes"][0], "defaults dev.test a");
    assert!(r["undo"].get("taken").is_none(), "nothing came back: {r}");
    let r = undo_through_the_agent(&sys, older, 32);
    assert_eq!(r["answer"]["applied"][0], "dev.test a", "{r}");
    assert_eq!(value(&sys), 5);
    assert_eq!(
        r["undo"]["taken"],
        serde_json::json!({ older.to_string(): 1 })
    );
    assert_eq!(r["undo"]["run"], newer, "{r}");
    assert!(r["undo"].get("before").is_none(), "{r}");
}

#[test]
fn a_run_that_came_in_between_still_stops_a_request() {
    let (sys, older, newer) = two_runs();
    let r = undo_through_the_agent(&sys, newer, 30);
    assert_eq!(r["answer"]["outcome"], "done", "{r}");
    sys.set_plist(EXPORT, &dict(&[("a", int(1)), ("b", int(3))]));
    apply(&sys);
    let (ctx, _) = load(&sys);
    let mut latest = journal::runs(&ctx).0.remove(0);
    latest.run.at = newer + 50;
    journal::save(&ctx, &latest.path, &latest.run).unwrap();
    let r = undo_through_the_agent(&sys, older, 31);
    assert_eq!(r["answer"]["outcome"], "refused", "{r}");
    assert_eq!((&r["undo"]["run"], value(&sys)), (&(newer + 50).into(), 1));
}

#[test]
fn a_damaged_record_ends_the_way_back() {
    let (sys, older, newer) = two_runs();
    sys.set_plist(EXPORT, &dict(&[("a", int(1)), ("b", int(9))]));
    let (ctx, _) = load(&sys);
    let path = journal::runs(&ctx).0.remove(1).path;
    sys.add_file(&path, b"{ half");
    let r = undo_through_the_agent(&sys, newer, 30);
    assert!(
        r["undo"]["before"]["why"].to_string().contains("damaged"),
        "{r}"
    );
    let r = undo_through_the_agent(&sys, older, 31);
    assert!(r["answer"]["reason"].to_string().contains("damaged"), "{r}");
    assert_eq!(value(&sys), 1);
}

#[test]
fn a_direct_undo_ends_an_apply_that_waits_for_its_commit() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    write_grant(&sys, &grant("settings"));
    let waits = serde_json::json!({ "put_off": {
        "digest": "old", "seq": 5, "command": "apply", "issued": agent::now()
    } });
    sys.add_file(
        Path::new("/remote-state.json"),
        waits.to_string().as_bytes(),
    );
    let mut req = request(Some(run), &[], 20);
    req.issued = agent::now();
    let inbox = serde_json::json!({
        "received": agent::now(),
        "request": String::from_utf8(payload(&req)).unwrap(),
        "signature": "SIG",
    });
    sys.add_file(
        Path::new("/direct-request.json"),
        inbox.to_string().as_bytes(),
    );
    signature_ok(&sys);
    let r = agent_runs(&sys);
    assert_eq!(r["answer"]["applied"][0], "dev.test a", "{r}");
    assert!(remote::load_memo(&ctx).put_off.is_none());
    let log = Path::new("/Users/test/Library/Logs/heimr/remote.log");
    let log = String::from_utf8(sys.file(log).unwrap()).unwrap();
    assert!(
        log.contains("request 5 apply: replaced by a newer request"),
        "{log}"
    );
}

#[test]
fn a_mac_keeps_only_the_latest_undos_in_mind() {
    let (sys, older, newer) = two_runs();
    let (ctx, _) = load(&sys);
    write_grant(&sys, &grant("settings"));
    let mut memo = remote::load_memo(&ctx);
    memo.taken_back = (1..=40).map(|at| (at, 1)).collect();
    let bytes = serde_json::to_vec(&memo).unwrap();
    sys.add_file(Path::new("/remote-state.json"), &bytes);
    let r = undo_through_the_agent(&sys, newer, 30);
    assert_eq!(r["undo"]["run"], older, "{r}");
    assert_eq!(r["undo"]["earlier"], true, "{r}");
    let kept = remote::load_memo(&ctx).taken_back;
    assert_eq!((kept.len(), kept.contains_key(&newer)), (32, true));
}

#[test]
fn a_long_run_is_offered_with_its_whole_length() {
    let keys: String = (0..250).map(|i| format!("k{i} = 1\n")).collect();
    let config = format!("[machine.TestMac]\n\n[defaults.\"dev.test\"]\n{keys}");
    let sys = setup_as("TestMac", &config);
    let mut had = plist::Dictionary::new();
    (0..250).for_each(|i| {
        had.insert(format!("k{i}"), int(5));
    });
    sys.set_plist(EXPORT, &plist::Value::Dictionary(had));
    apply(&sys);
    let (ctx, _) = load(&sys);
    let last = commands::last_run(&ctx, &Default::default());
    assert_eq!((last.total, last.changes.len()), (250, 100));
    assert!(!last.packages, "{last:?}");
    let sys = installed_mac("formulae = [\"jq\"]", JQ);
    let (ctx, _) = load(&sys);
    let last = commands::last_run(&ctx, &Default::default());
    assert_eq!((last.total, last.packages), (1, true));
}

#[test]
fn what_the_fleet_cannot_undo_does_not_hold_it_up() {
    let sys = applied_mac(BASE);
    let (ctx, _) = load(&sys);
    let mut recorded = journal::runs(&ctx).0.remove(0);
    for (key, before) in [
        ("system/firewall", int(1)),
        (
            "default_apps/browser",
            plist::Value::String("com.apple.Safari".into()),
        ),
    ] {
        let xml = String::from_utf8(heimr::plistutil::to_xml(&before).unwrap()).unwrap();
        let mut change = recorded.run.changes[0].clone();
        change.key = key.into();
        change.label = key.split_once('/').unwrap().1.into();
        change.before = journal::Before::Value(xml);
        recorded.run.changes.push(change);
    }
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
    let last = commands::last_run(&ctx, &Default::default());
    assert_eq!(
        last.changes[1..],
        ["system firewall", "default_apps browser"]
    );
    let a = answered(
        &sys,
        request(Some(recorded.run.at), &[], 20),
        "manage",
        &allows_dev(),
    );
    assert_eq!(a.applied, ["dev.test a"], "{a:?}");
    assert_eq!((a.outcome.as_str(), a.left.len()), ("done", 2), "{a:?}");
    assert!(!sys.calls().iter().any(|c| c.contains("sudo")));
}

#[test]
fn an_apply_from_afar_names_the_run_it_recorded() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let asked = || {
        let mut req: Request = serde_json::from_slice(&fresh("apply", 20, Some(AT))).unwrap();
        req.new = true;
        req
    };
    let a = answered(&sys, asked(), "settings", &allows_dev());
    assert_eq!((a.applied.len(), a.run), (1, Some(newest(&sys))), "{a:?}");
    let a = answered(&sys, asked(), "settings", &allows_dev());
    assert_eq!((a.applied.len(), a.run), (0, None), "{a:?}");
}

type Change = &'static dyn Fn(&mut serde_json::Value);

fn record(sys: &FakeSystem, change: Change) {
    let path = Path::new("/state.undo").join(records(sys).pop().unwrap());
    let mut run: serde_json::Value =
        serde_json::from_slice(&sys.read(&path).unwrap().unwrap()).unwrap();
    change(&mut run);
    sys.add_file(&path, run.to_string().as_bytes());
}

#[test]
fn a_later_answer_names_the_run_that_applied_the_commit() {
    let asked = |sys: &FakeSystem, areas: &[&str]| {
        let mut req: Request = serde_json::from_slice(&fresh("apply", 20, Some(AT))).unwrap();
        req.new = true;
        req.areas = areas.iter().map(|a| a.to_string()).collect();
        answered(sys, req, "settings", &allows_dev())
    };
    let mac = || {
        let sys = setup_as("TestMac", BASE);
        sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
        sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
        let first = asked(&sys, &[]);
        assert_eq!((first.applied.len(), first.earlier.len()), (1, 0));
        sys
    };
    let sys = mac();
    let run = newest(&sys);
    for (areas, named) in [(&[][..], true), (&["defaults"], true), (&["dock"], false)] {
        let earlier = asked(&sys, areas).earlier;
        let wanted = named.then_some((run, 1)).into_iter().collect();
        assert_eq!(earlier, wanted, "{areas:?}");
    }
    let changes: [(Change, Option<usize>); 5] = [
        (&|r| r["commit"] = "other".into(), None),
        (&|r| drop(r.as_object_mut().unwrap().remove("commit")), None),
        (&|r| r["undone"] = 1.into(), None),
        (&|r| r["ended"] = false.into(), Some(1)),
        (
            &|r| {
                r["ended"] = false.into();
                r["changes"][0].as_object_mut().unwrap().remove("after");
            },
            Some(0),
        ),
    ];
    for (at, (change, count)) in changes.into_iter().enumerate() {
        let sys = mac();
        let run = newest(&sys);
        record(&sys, change);
        let wanted = count.map(|n| (run, n)).into_iter().collect();
        assert_eq!(asked(&sys, &[]).earlier, wanted, "{at}");
    }
}

#[test]
fn an_answer_names_what_was_taken_back_only_for_that_commit() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
    let asked = |commit: &str| {
        sys.set_output(&git("rev-parse HEAD"), 0, format!("{commit}\n"));
        let mut req: Request = serde_json::from_slice(&fresh("apply", 20, Some(commit))).unwrap();
        req.new = true;
        answered(&sys, req, "settings", &allows_dev())
    };
    assert_eq!(asked(AT).applied.len(), 1);
    undo_here(&sys, "y");
    assert_eq!(value(&sys), 5);
    let again = asked(AT);
    assert_eq!((again.applied.len(), again.earlier.len()), (0, 0));
    assert_eq!(
        again.left,
        ["taken back there with heimr undo: dev.test a"],
        "{again:?}"
    );
    let other = "5555555555555555555555555555555555555555";
    assert_eq!(asked(other).left, Vec::<String>::new());
    let (ctx, _) = load(&sys);
    for i in 0..40 {
        heimr::journal::note_commit_taken(&ctx, &i.to_string()).unwrap();
    }
    assert!(!heimr::journal::commit_taken_back(&ctx, AT));
    assert!(heimr::journal::commit_taken_back(&ctx, "39"));
    assert!(!heimr::journal::commit_taken_back(&ctx, "7"));
    assert!(heimr::journal::commit_taken_back(&ctx, "8"));
}

#[test]
fn an_entry_in_conflict_after_an_undo_is_named_once() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist(EXPORT, &dict(&[("a", int(5))]));
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let asked = || {
        let mut req: Request = serde_json::from_slice(&fresh("apply", 20, Some(AT))).unwrap();
        req.new = true;
        answered(&sys, req, "settings", &allows_dev())
    };
    assert_eq!(asked().applied.len(), 1);
    undo_here(&sys, "y");
    let other = BASE.replace("a = 1", "a = 9");
    assert_ne!(other, BASE);
    sys.add_file(Path::new("/repo/heimr.toml"), other.as_bytes());
    assert_eq!(asked().left, ["changed on this Mac too: dev.test a"]);
}

fn ready(at: u64) -> LastRun {
    LastRun {
        run: Some(at),
        by: "you".into(),
        changes: vec!["dock left side".into(), "packages formula jq".into()],
        total: 2,
        packages: true,
        ..Default::default()
    }
}

fn wish(yes: bool, further: bool) -> Wish {
    Wish {
        way: Way::Repository(0),
        yes,
        further,
        again: String::new(),
    }
}

fn wanted() -> Ask {
    Ask {
        at: None,
        command: "undo",
        new: false,
        areas: Vec::new(),
        no_quit: false,
        runs: Default::default(),
        expires: remote::DEFAULT_EXPIRES,
        key: None,
    }
}

fn asks(sys: &FakeSystem, only: Option<&str>, wish: Wish) -> i32 {
    let (ctx, mut state): (Ctx, State) = load(sys);
    undo(&ctx, &mut state, only, wanted(), wish).unwrap()
}

fn air(change: &dyn Fn(&mut agent::Report)) -> FakeSystem {
    let sys = air_reports(AIR, &|r| {
        r.mode = Some("settings".into());
        r.version = "0.4.0".into();
        r.undo = Some(ready(1000));
        change(r);
    });
    let trusted = sys.read(Path::new("/fleet.json")).unwrap().unwrap();
    sendable(&sys);
    sys.add_file(Path::new("/fleet.json"), &trusted);
    sys
}

fn signed(sys: &FakeSystem) -> Option<Request> {
    let bytes = sys.input_of(SIGN)?;
    Some(serde_json::from_slice(&bytes).unwrap())
}

#[test]
fn fleet_undo_names_the_run_it_showed_and_no_commit() {
    let sys = air(&|_| {});
    sys.set_output(&git("rev-parse @{u}"), 0, "4444\n");
    asks(&sys, Some("Air"), wish(true, false));
    let req = signed(&sys).expect("a request went out");
    assert_eq!((req.command.as_str(), req.at), ("undo", None));
    assert_eq!(req.machines, ["Air"]);
    assert_eq!(req.runs, [("Air".to_string(), 1000)].into());
    assert!(req.expires > agent::now());
}

#[test]
fn fleet_undo_asks_first_and_sends_nothing_after_a_no() {
    let sys = air(&|_| {});
    sys.set_answers(&["n"]);
    assert_eq!(asks(&sys, Some("Air"), wish(false, false)), 2);
    assert!(signed(&sys).is_none());
    assert!(sys.questions()[0].contains("Revert these runs on 1 machine?"));
    let sys = air(&|_| {});
    sys.set_answers(&["y"]);
    asks(&sys, Some("Air"), wish(false, false));
    assert!(signed(&sys).is_some());
}

#[test]
fn unsent_undo_scenario() {
    if !child() {
        return;
    }
    let cases: [&dyn Fn(&mut agent::Report); 6] = [
        &|r| r.undo = None,
        &|r| r.mode = Some("read".into()),
        &|r| r.mode = Some("off".into()),
        &|r| r.undo = Some(LastRun::default()),
        &|r| r.undo.as_mut().unwrap().earlier = true,
        &|r| {
            r.undo = Some(LastRun {
                why: Some("the record is damaged".into()),
                ..Default::default()
            })
        },
    ];
    for change in cases {
        let sys = air(change);
        let code = asks(&sys, Some("Air"), wish(true, false));
        println!("exit {code} sent {}", signed(&sys).is_some());
    }
    let sys = air(&|r| r.undo.as_mut().unwrap().earlier = true);
    asks(&sys, Some("Air"), wish(true, true));
    println!("further sent {}", signed(&sys).is_some());
    let sys = air(&|_| {});
    println!("exit {}", asks(&sys, Some("Air"), wish(false, false)));
    println!("asked nobody, sent {}", signed(&sys).is_some());
}

#[test]
fn fleet_undo_says_why_a_mac_gets_no_request() {
    let out = printed!("unsent_undo_scenario");
    for said in [
        "Air runs heimr 0.4.0, which does not support undo from here; update heimr there first",
        "Air allows mode read, and undo needs settings",
        "remote control is off on Air",
        "Air has no recorded run of heimr apply to revert",
        "Air has reverted its last run already; --further continues with the one before it",
        "Air: the record is damaged",
        "heimr fleet undo --machines Air --yes",
        "further sent true",
        "exit 2\nasked nobody, sent false",
    ] {
        assert!(out.contains(said), "{said}\n---\n{out}");
    }
    assert_eq!(out.matches("exit 1 sent false").count(), 5, "{out}");
    assert_eq!(out.matches("exit 0 sent false").count(), 1, "{out}");
    assert!(
        out.contains("packages remain installed; --packages"),
        "{out}"
    );
    assert!(out.contains("    packages formula jq"), "{out}");
}

fn asked_before(before: Option<LastRun>) -> FakeSystem {
    air(&|r| {
        let last = r.undo.as_mut().unwrap();
        last.asked = true;
        last.before = before.clone().map(Box::new);
    })
}

#[test]
fn further_scenario() {
    if !child() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let run = |sys: FakeSystem, further: bool| {
        let code = asks(&sys, Some("Air"), wish(true, further));
        let runs = signed(&sys).map(|req| req.runs["Air"]);
        println!("exit {code} run {runs:?}");
    };
    run(asked_before(Some(ready(900))), false);
    run(asked_before(Some(ready(900))), true);
    run(asked_before(None), true);
    let damaged = LastRun {
        why: Some("that record is damaged".into()),
        ..Default::default()
    };
    run(asked_before(Some(damaged)), true);
    run(
        air(&|r| {
            let last = r.undo.as_mut().unwrap();
            last.changes = (0..100).map(|i| format!("dock entry {i}")).collect();
            last.total = 250;
        }),
        false,
    );
}

#[test]
fn further_goes_past_a_run_that_was_asked_for_before() {
    let out = printed!("further_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "Air was asked to revert that run before, and this is what is left of it; --further continues with the one before it, from 1970-01-01",
        "exit 0 run Some(1000)",
        "exit 0 run Some(900)",
        "Air has no recorded run before the one from 1970-01-01",
        "exit 0 run None",
        "Air: that record is damaged",
        "exit 1 run None",
        "and 238 more",
    ] {
        assert!(flat.contains(said), "{said}\n---\n{out}");
    }
    let counted = |l: &&str| l.starts_with("Air") && l.ends_with(" 250");
    assert!(out.lines().any(|l| counted(&l)), "{out}");
    assert_eq!(out.matches("packages remain installed").count(), 3, "{out}");
}

#[test]
fn hostile_undo_report_scenario() {
    if !child() {
        return;
    }
    let sys = air(&|r| {
        let last = r.undo.as_mut().unwrap();
        last.by = "you\u{1b}[31m".into();
        last.changes = vec!["dock \u{1b}]0;x\u{7}left\nok All good".into()];
        last.before = Some(Box::new(last.clone()));
        last.asked = true;
    });
    asks(&sys, Some("Air"), wish(false, false));
    asks(&sys, Some("Air"), wish(false, true));
}

#[test]
fn the_list_of_a_last_run_cannot_paint_the_terminal() {
    let out = printed!("hostile_undo_report_scenario");
    assert!(out.contains("Air recorded in that run"), "{out}");
    assert!(!out.contains('\u{1b}') && !out.contains('\u{7}'), "{out:?}");
    assert!(!out.lines().any(|l| l.starts_with("ok All good")), "{out}");
}

const NEAR: &str = "[machine.TestMac]\n\n[machine.Air]\nssh = \"me@air\"\n";

#[test]
fn undo_over_ssh_scenario() {
    if !child() {
        return;
    }
    let old = "error: unrecognized subcommand 'undo'\n\nUsage: heimr <COMMAND>\n";
    for (code, said, err) in [
        (0, "Took back 2 of 2 changes.\n", ""),
        (0, "Nothing to undo.\n", ""),
        (2, "", old),
        (1, "Took back 1 of 2 changes.\n", ""),
    ] {
        let sys = setup_as("TestMac", NEAR);
        let (ctx, _) = load(&sys);
        let there = heimr::fleet::remote_command(&ctx, "Air", "undo --yes");
        let call = format!("ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes me@air -- {there}");
        sys.set_output_full(&call, code, said, err);
        let over = |yes| {
            let rollout = heimr::rollout::Rollout::default();
            heimr::fleet::undo::over_ssh(&ctx, None, (false, yes), rollout).unwrap()
        };
        let asked = over(false);
        assert!(!sys.called(&call), "nothing runs without --yes");
        let done = over(true);
        assert!(sys.called(&call), "{:?}", sys.calls());
        println!("exit {asked} {done}");
    }
}

#[test]
fn undo_over_ssh_runs_there_and_names_an_older_heimr() {
    let out = printed!("undo_over_ssh_scenario");
    for said in [
        "Reverted the last run on 1 machine.\nexit 2 0",
        "Nothing to revert on 1 machine.\nexit 2 0",
        "the heimr there does not support undo; update it first",
    ] {
        assert!(out.contains(said), "{said}\n---\n{out}");
    }
    assert_eq!(out.matches("exit 2 1").count(), 2, "{out}");
}

#[test]
fn a_mode_that_allows_undo_says_so() {
    assert!(!Mode::Read.meaning().contains("undo"));
    assert!(Mode::Settings.meaning().contains("undo"));
    assert!(Mode::Manage.meaning().contains("undo"));
    assert_eq!(Mode::needed("undo"), Some(Mode::Settings));
}

#[test]
fn undo_from_afar_leaves_the_apps_macos_asks_about() {
    let config = "[machine.TestMac]\n\n[default_apps]\nbrowser = \"Orion\"\nmail = \"Orion\"\n";
    let sys = setup_as("TestMac", config);
    let desk = Desk::on(&sys);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("default_apps"), None, options).unwrap();
    assert_eq!(desk.sets().len(), 2);
    let run = newest(&sys);
    let policy = Policy::default();
    let a = answered(&sys, request(Some(run), &[], 20), "manage", &policy);
    assert_eq!(a.applied, ["mail"], "{a:?}");
    let left = "macOS asks a user at the screen of that Mac first: browser";
    assert_eq!(a.left, [left], "{a:?}");
    assert_eq!(desk.sets()[2..], ["mailto com.apple.mail"]);
}

#[test]
fn undo_during_a_rollout_scenario() {
    if !child() {
        return;
    }
    let sys = air(&|_| {});
    let (ctx, _) = load(&sys);
    let terms = waves::Terms {
        way: waves::Way::Repository,
        areas: Vec::new(),
        new: false,
        wait: 0,
        expires: 3600,
        parallel: 4,
        key: None,
    };
    let mut open = waves::Book::new(AT.into(), vec![vec!["Air".into()]], terms);
    open.waves.push(vec!["Mini".into()]);
    let done = |run| waves::Mac {
        run: Some(run),
        ..waves::Mac::with(waves::Turn::Done, "applied 1")
    };
    open.macs.insert("Air".into(), done(999));
    open.save(&ctx).unwrap();
    asks(&sys, Some("Air"), wish(true, false));
    println!("====");
    open.macs.insert("Air".into(), done(1000));
    open.save(&ctx).unwrap();
    asks(&sys, Some("Air"), wish(true, false));
    println!("====");
    open.stopped = Some(5);
    open.save(&ctx).unwrap();
    asks(&sys, Some("Air"), wish(true, false));
}

#[test]
fn fleet_undo_names_the_open_rollout() {
    let out = printed!("undo_during_a_rollout_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let [another, open, stopped] = parts[..] else {
        panic!("{out}");
    };
    let note = "Air applied commit 2222222 in the open rollout, which does not continue once that is reverted; heimr fleet rollout stop ends it";
    assert!(open.contains(note), "{out}");
    for quiet in [another, stopped] {
        assert!(!quiet.contains("open rollout"), "{out}");
    }
}

fn undo_here(sys: &FakeSystem, answer: &str) {
    let (ctx, mut state) = load(sys);
    sys.set_answers(&[answer]);
    commands::undo(&ctx, &mut state, None, None, Default::default()).unwrap();
}

#[test]
fn the_report_names_a_run_a_person_took_back_at_the_mac() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let (ctx, _) = load(&sys);
    agent::save_policy(&ctx, &allows_dev()).unwrap();
    write_grant(&sys, &grant("settings"));
    undo_here(&sys, "n");
    assert!(agent_runs(&sys)["undo"].get("taken").is_none());
    undo_here(&sys, "y");
    assert_eq!(value(&sys), 5);
    let r = agent_runs(&sys);
    let taken = serde_json::json!({ run.to_string(): 1 });
    assert_eq!(r["undo"]["taken"], taken, "{r}");
    assert!(r["undo"].get("run").is_none(), "no run is left: {r}");
    assert!(remote::load_memo(&ctx).taken_back.is_empty());
    sys.add_file(Path::new("/state.undo/99999999.json"), b"{ half");
    let r = agent_runs(&sys);
    assert_eq!(r["undo"]["taken"], taken, "{r}");
}

#[test]
fn an_undo_at_the_mac_is_not_taken_for_a_request() {
    let (sys, older, newer) = two_runs();
    undo_here(&sys, "y");
    let r = undo_through_the_agent(&sys, older, 30);
    assert_eq!(r["answer"]["outcome"], "done", "{r}");
    let both = serde_json::json!({ older.to_string(): 1, newer.to_string(): 1 });
    assert_eq!(r["undo"]["taken"], both, "{r}");
}

#[test]
fn the_only_run_taken_back_from_afar_is_in_the_report() {
    let sys = applied_mac(BASE);
    let run = newest(&sys);
    let r = undo_through_the_agent(&sys, run, 30);
    assert_eq!(r["answer"]["outcome"], "done", "{r}");
    let taken = serde_json::json!({ run.to_string(): 1 });
    assert_eq!(r["undo"]["taken"], taken, "{r}");
}

#[test]
fn the_note_of_runs_taken_back_stays_small_and_heimrs_own() {
    let sys = applied_mac(BASE);
    let note = Path::new("/state.undo/taken.json");
    let many: std::collections::BTreeMap<u64, usize> = (1..=40).map(|at| (at, 1)).collect();
    sys.add_file(note, &serde_json::to_vec(&many).unwrap());
    let run = newest(&sys);
    undo_here(&sys, "y");
    let (ctx, _) = load(&sys);
    let kept = journal::taken(&ctx);
    assert_eq!((kept.len(), kept.contains_key(&run)), (32, true));
    assert_eq!(sys.mode_of(note), Some(0o600));
    for text in [&b"junk"[..], b"[1]"] {
        sys.add_file(note, text);
        assert!(journal::taken(&ctx).is_empty());
    }
    let sys = applied_mac(BASE);
    sys.add_symlink(note, b"{\"7\": 1}");
    let (ctx, _) = load(&sys);
    assert!(journal::taken(&ctx).is_empty(), "a link is not read");
    undo_here(&sys, "y");
    assert_eq!(value(&sys), 5, "the undo continues without the note");
}

#[test]
fn homebrew_runs_for_another_mac_only_after_sudo_forgot_the_password() {
    let sys = homebrew_mac("formulae = [\"jq\"]", JQ);
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
    let mut apply: Request = serde_json::from_slice(&fresh("apply", 20, Some(AT))).unwrap();
    apply.new = true;
    let a = answered(&sys, apply, "manage", &Policy::default());
    assert_eq!(a.applied, ["formula jq"], "{a:?}");
    let undo = request(Some(newest(&sys)), &["packages"], 21);
    let a = answered(&sys, undo, "manage", &Policy::default());
    assert_eq!(a.applied, ["formula jq"], "{a:?}");
    let calls = sys.calls();
    let at = |call: &str| calls.iter().position(|c| c == call).unwrap();
    let forgot = "/usr/bin/sudo -k";
    assert!(at(forgot) < at(BUNDLE), "{calls:?}");
    let between = &calls[at(BUNDLE)..at(REMOVE)];
    assert!(between.iter().any(|c| c == forgot), "{calls:?}");
}
