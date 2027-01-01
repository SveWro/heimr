use crate::support::{child, copy_base, load, printed, rerun, row_status, setup_as, text, xml};
use heimr::areas::services::ServiceKind;
use heimr::commands::{self, ApplyOptions, CaptureOptions, Row, UndoOptions};
use heimr::fake::FakeSystem;
use heimr::launchd::{Job, Loaded};
use heimr::model::{EntryId, Status};
use heimr::service_commands::{self, Named, Verb};
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const LIST: &str = "brew services list --json";
const INFO: &str = "brew info --json=v2 --installed";
const LABEL: &str = "com.example.backup";
const PRINT: &str = "launchctl print gui/501/com.example.backup";
const BOOTSTRAP: &str =
    "launchctl bootstrap gui/501 /Users/test/Library/LaunchAgents/com.example.backup.plist";
const BOOTOUT: &str = "launchctl bootout gui/501/com.example.backup";
const ENABLE: &str = "launchctl enable gui/501/com.example.backup";
const DISABLE: &str = "launchctl disable gui/501/com.example.backup";
const DISABLED: &str = "launchctl print-disabled gui/501";
const PLIST: &str = "/Users/test/Library/LaunchAgents/com.example.backup.plist";
const COPY: &str = "/repo/files/home/Library/LaunchAgents/com.example.backup.plist";
const REDIS: &str = "[services]\nbrew = [\"redis\"]\n";
const OTHER_SERVICES: &str = "[machine.Other.services]";
const BACKUP: &str = "[services]\nagents = [\"com.example.backup\"]\n";

fn info(names: &[&str]) -> String {
    let formulae: Vec<_> = names
        .iter()
        .map(|n| {
            serde_json::json!({
                "name": n.rsplit('/').next(), "full_name": n,
                "versions": {"stable": "1.0"}, "revision": 0, "outdated": false, "pinned": false,
                "linked_keg": "1.0", "installed": [{"version": "1.0", "installed_on_request": true}]
            })
        })
        .collect();
    serde_json::json!({"formulae": formulae, "casks": []}).to_string()
}

fn listed(name: &str, status: &str) -> serde_json::Value {
    let folder = match status {
        "none" => "/opt/homebrew/opt/x",
        _ => "/Users/test/Library/LaunchAgents",
    };
    serde_json::json!({
        "name": name, "status": status, "user": (status != "none").then_some("test"),
        "file": format!("{folder}/homebrew.mxcl.{name}.plist"),
        "exit_code": (status == "error").then_some(78)
    })
}

fn list(services: &[serde_json::Value]) -> String {
    serde_json::Value::from(services.to_vec()).to_string()
}

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", &format!("[machine.TestMac]\n\n{config}"));
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO, 0, info(&["redis", "gh"]));
    sys.set_output("brew list --formula", 0, "redis\ngh\n");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output(DISABLED, 0, "disabled services = {\n}\n");
    sys.set_output(PRINT, 113, "");
    sys
}

fn with_redis(status: &str) -> FakeSystem {
    let sys = mac(REDIS);
    sys.set_output(LIST, 0, list(&[listed("redis", status)]));
    sys
}

fn turns(sys: &FakeSystem, verb: &str, status: &str) {
    let call = format!("brew services {verb} redis");
    sys.set_output(&call, 0, "");
    sys.set_output_after(&call, LIST, 0, list(&[listed("redis", status)]));
}

fn words(list: &[&str]) -> Value {
    Value::Array(list.iter().map(|w| Value::String(w.to_string())).collect())
}

fn job(label: &str, arguments: &[&str]) -> Vec<u8> {
    let mut d = Dictionary::new();
    d.insert("Label".into(), Value::String(label.into()));
    d.insert("ProgramArguments".into(), words(arguments));
    xml(&Value::Dictionary(d))
}

fn printed_job(arguments: &[&str], more: &str) -> String {
    let list: String = arguments.iter().map(|a| format!("\t\t{a}\n")).collect();
    format!("gui/501/{LABEL} = {{\n\tactive count = 1\n\tpath = {PLIST}\n\ttype = LaunchAgent\n\tstate = running\n\n\tprogram = {}\n\targuments = {{\n{list}\t}}\n\n\tinherited environment = {{\n\t\tpath = /elsewhere\n\t}}\n{more}}}\n", arguments[0])
}

#[test]
fn a_note_counts_only_between_the_steps_heimr_was_taking() {
    let text = |t: &str| Some(Value::String(t.into()));
    let (up, logout) = (
        Some(Value::Boolean(true)),
        text("running until logout only"),
    );
    let (off, out) = (text("switched off"), None);
    let rows = [
        ((false, false), &up, &up, true),
        ((false, false), &logout, &up, true),
        ((false, false), &off, &up, true),
        ((false, false), &out, &up, false),
        ((false, false), &up, &logout, true),
        ((false, false), &up, &off, true),
        ((false, false), &up, &out, false),
        ((false, false), &logout, &out, false),
        ((false, true), &up, &up, false),
        ((false, true), &logout, &up, true),
        ((false, true), &logout, &logout, true),
        ((false, true), &off, &up, false),
        ((false, true), &out, &up, false),
        ((false, true), &up, &off, false),
        ((false, true), &logout, &off, false),
        ((false, true), &logout, &out, false),
        ((true, false), &up, &up, false),
        ((true, false), &out, &up, false),
        ((true, false), &off, &up, false),
        ((true, false), &logout, &up, false),
        ((true, false), &logout, &logout, true),
        ((true, false), &out, &logout, true),
        ((true, false), &up, &out, false),
        ((true, false), &up, &off, false),
        ((true, true), &logout, &logout, false),
        ((true, true), &up, &logout, false),
        ((true, true), &up, &up, false),
        ((true, true), &out, &up, false),
    ];
    for (at, ((loaded, disabled), was, to, counts)) in rows.into_iter().enumerate() {
        let sys = with_agent(loaded);
        if disabled {
            let list = format!("disabled services = {{\n\t\"{LABEL}\" => disabled\n}}\n");
            sys.set_output(DISABLED, 0, list);
        }
        let (ctx, _) = load(&sys);
        let id = EntryId::Service(ServiceKind::Agent, LABEL.into());
        heimr::journal::begin_steps(&ctx, &format!("agent/{LABEL}"), was.as_ref(), to.as_ref());
        let before = heimr::areas::services::before_steps(&ctx, &id);
        assert_eq!(before, counts.then(|| was.clone()), "row {at}");
        heimr::areas::services::forget_ended_steps(&ctx);
        assert_eq!(
            !heimr::journal::begun_steps(&ctx).is_empty(),
            counts,
            "row {at}"
        );
    }
}

#[test]
fn status_leaves_the_note_alone_while_another_heimr_runs() {
    let sys = with_agent(true);
    let (ctx, mut state) = load(&sys);
    let up = Value::Boolean(true);
    heimr::journal::begin_steps(&ctx, &format!("agent/{LABEL}"), None, Some(&up));
    let lock = heimr::state::lock_path(&ctx.state_path);
    for held in [true, false] {
        if held {
            sys.hold_lock(&lock);
        } else {
            sys.release_lock(&lock);
        }
        let options = commands::StatusOptions::default();
        commands::status(&ctx, &mut state, None, None, options).unwrap();
        assert_eq!(!heimr::journal::begun_steps(&ctx).is_empty(), held);
    }
}

fn with_agent(loaded: bool) -> FakeSystem {
    let sys = mac(BACKUP);
    let run = ["/usr/local/bin/backup", "--all"];
    sys.add_file(Path::new(PLIST), &job(LABEL, &run));
    if loaded {
        sys.set_output(PRINT, 0, printed_job(&run, ""));
    }
    for call in [BOOTSTRAP, BOOTOUT, ENABLE, DISABLE] {
        sys.set_output(call, 0, "");
    }
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    sys.set_output_after(BOOTOUT, PRINT, 113, "");
    sys
}

fn rows(sys: &FakeSystem) -> Vec<Row> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("services"), None).unwrap()
}

fn note(sys: &FakeSystem, key: &str) -> String {
    let rows = rows(sys);
    let row = rows.iter().find(|r| r.entry.key() == key).unwrap();
    row.entry.note.clone().unwrap_or_default()
}

fn status(sys: &FakeSystem, key: &str) -> Status {
    row_status(&rows(sys), key)
}

fn apply(sys: &FakeSystem, area: &str, all: bool) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(all).yes(true);
    commands::apply(&ctx, &mut state, Some(area), None, options).unwrap()
}

fn capture(sys: &FakeSystem, all: bool, filter: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().all(all).yes(true);
    commands::capture_to(&ctx, &mut state, Some("services"), filter, options).unwrap()
}

fn undo(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    commands::undo(
        &ctx,
        &mut state,
        None,
        None,
        UndoOptions::default().yes(true),
    )
    .unwrap()
}

fn changing(sys: &FakeSystem) -> Vec<String> {
    let mut calls = sys.calls();
    calls.retain(|c| {
        ["start ", "stop ", "run "]
            .iter()
            .any(|v| c.starts_with(&format!("brew services {v}")))
            || ["bootstrap", "bootout", "enable ", "disable "]
                .iter()
                .any(|v| c.starts_with(&format!("launchctl {v}")))
            || c.starts_with("brew bundle")
    });
    calls
}

fn desired(sys: &FakeSystem) -> (Vec<String>, Vec<String>) {
    let (ctx, _) = load(sys);
    (
        ctx.desired.services_brew.clone(),
        ctx.desired.services_agents.clone(),
    )
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn run(sys: &FakeSystem, verb: Verb, list: &[&str]) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let names = names(list);
    let named = Named {
        names: &names,
        kind: None,
    };
    service_commands::run(&ctx, &mut state, named, verb)
}

fn add(sys: &FakeSystem, name: &str, kind: Option<ServiceKind>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let names = names(&[name]);
    let named = Named {
        names: &names,
        kind,
    };
    service_commands::add(&ctx, &mut state, named, None)
}

fn remove(sys: &FakeSystem, name: &str, to: Option<&str>, stop: bool) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let names = names(&[name]);
    let named = Named {
        names: &names,
        kind: None,
    };
    service_commands::remove(&ctx, &mut state, named, to, stop)
}

#[test]
fn a_stopped_service_starts_and_counts_as_in_sync() {
    let sys = with_redis("none");
    turns(&sys, "start", "started");
    assert_eq!(status(&sys, "services/brew/redis"), Status::New);
    assert_eq!(apply(&sys, "services", true), 0);
    assert_eq!(changing(&sys), ["brew services start redis"]);
    assert_eq!(status(&sys, "services/brew/redis"), Status::InSync);
}

#[test]
fn a_service_that_stopped_later_is_started_by_a_plain_apply() {
    let sys = with_redis("started");
    assert_eq!(apply(&sys, "services", true), 0);
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    turns(&sys, "start", "started");
    assert_eq!(status(&sys, "services/brew/redis"), Status::Apply);
    assert_eq!(capture(&sys, false, None), 0);
    assert_eq!(desired(&sys).0, ["redis"]);
    assert_eq!(apply(&sys, "services", false), 0);
    assert_eq!(changing(&sys), ["brew services start redis"]);
}

#[test]
fn a_failing_service_is_not_in_sync() {
    let sys = with_redis("started");
    apply(&sys, "services", true);
    sys.set_output(LIST, 0, list(&[listed("redis", "error")]));
    assert_eq!(status(&sys, "services/brew/redis"), Status::Apply);
    assert!(note(&sys, "services/brew/redis").contains("exit code 78"));
    turns(&sys, "stop", "none");
    turns(&sys, "start", "started");
    assert_eq!(apply(&sys, "services", false), 0);
    assert_eq!(
        changing(&sys),
        ["brew services stop redis", "brew services start redis"]
    );
}

#[test]
fn a_service_that_goes_on_failing_ends_the_apply_with_an_error() {
    let sys = with_redis("none");
    turns(&sys, "start", "error");
    assert_eq!(apply(&sys, "services", true), 1);
    assert_ne!(status(&sys, "services/brew/redis"), Status::InSync);
}

#[test]
fn a_service_running_only_until_logout_is_registered_for_login() {
    let sys = mac(REDIS);
    let mut now = listed("redis", "started");
    now["file"] = "/opt/homebrew/opt/redis/homebrew.mxcl.redis.plist".into();
    sys.set_output(LIST, 0, list(&[now]));
    turns(&sys, "stop", "none");
    turns(&sys, "start", "started");
    assert_eq!(status(&sys, "services/brew/redis"), Status::New);
    assert_eq!(apply(&sys, "services", true), 0);
    assert_eq!(
        changing(&sys),
        ["brew services stop redis", "brew services start redis"]
    );
}

#[test]
fn what_heimr_must_not_touch_is_left_alone_with_the_reason() {
    let root = |v: &mut serde_json::Value| {
        v["user"] = "root".into();
        v["file"] = "/Library/LaunchDaemons/homebrew.mxcl.redis.plist".into();
    };
    let mut rooted = listed("redis", "started");
    root(&mut rooted);
    let cases = [
        (REDIS, list(&[rooted]), "root runs it"),
        (REDIS, list(&[]), "has no service"),
        (REDIS, list(&[listed("redis", "unknown")]), "as unknown"),
        (REDIS, "nonsense".into(), "did not report which services"),
        (
            "[services]\nbrew = [\"nginx\"]\n",
            list(&[]),
            "heimr add nginx",
        ),
        (
            "[services]\nbrew = [\"me/tap/tool\"]\n",
            list(&[]),
            "the short one, tool",
        ),
        (
            "[services]\nbrew = [\"red is\"]\n",
            list(&[]),
            "not the name of a formula",
        ),
    ];
    for (config, services, words) in cases {
        let sys = mac(config);
        sys.set_output(LIST, 0, services);
        let rows = rows(&sys);
        assert_eq!(rows.len(), 1, "{words}");
        assert_eq!(rows[0].status, Status::Unreadable, "{words}");
        let note = rows[0].entry.note.clone().unwrap();
        assert!(note.contains(words), "{note}");
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(true).yes(true);
        let _ = commands::apply(&ctx, &mut state, Some("services"), None, options);
        assert!(changing(&sys).is_empty(), "{:?}", changing(&sys));
    }
}

#[test]
fn nothing_starts_while_nobody_is_logged_in_at_the_screen() {
    let sys = with_redis("none");
    sys.set_output("stat -f %Su /dev/console", 0, "root\n");
    sys.set_output("id -un", 0, "test\n");
    assert_eq!(status(&sys, "services/brew/redis"), Status::Unreadable);
    assert!(note(&sys, "services/brew/redis").contains("logged in at the screen"));
    apply(&sys, "services", true);
    assert_eq!(run(&sys, Verb::Start, &["redis"]).unwrap(), 2);
    assert!(changing(&sys).is_empty());
}

#[test]
fn the_formula_is_installed_before_its_service_starts() {
    let sys = mac(
        "[manage]\nfiles = false\nsudo = false\n\n[packages]\nformulae = [\"nginx\"]\n\n[services]\nbrew = [\"nginx\"]\n",
    );
    sys.set_output(LIST, 0, "[]");
    assert_eq!(status(&sys, "services/brew/nginx"), Status::New);
    assert!(note(&sys, "services/brew/nginx").contains("not installed yet"));
    apply(&sys, "services", true);
    assert!(changing(&sys).is_empty());
    let bundle = "brew bundle";
    sys.set_output_prefix(bundle, 0, "");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert!(!sys.called("brew services start"), "{:?}", changing(&sys));
    let call = changing(&sys)
        .into_iter()
        .find(|c| c.starts_with(bundle))
        .expect("packages were tried");
    sys.set_output_after(&call, INFO, 0, info(&["nginx"]));
    sys.set_output_after(&call, LIST, 0, list(&[listed("nginx", "none")]));
    let start = "brew services start nginx";
    sys.set_output(start, 0, "");
    sys.set_output_after(start, LIST, 0, list(&[listed("nginx", "started")]));
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(changing(&sys).last().map(String::as_str), Some(start));
    assert_eq!(status(&sys, "services/brew/nginx"), Status::InSync);
}

#[test]
fn a_formula_that_turns_out_to_have_no_service_is_not_recorded() {
    let sys = mac(
        "[manage]\nfiles = false\nsudo = false\n\n[packages]\nformulae = [\"nginx\"]\n\n[services]\nbrew = [\"nginx\"]\n",
    );
    sys.set_output(LIST, 0, "[]");
    let install = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(install, 0, "");
    sys.set_output_after(install, INFO, 0, info(&["redis", "nginx"]));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let runs = heimr::journal::runs(&ctx).0;
    let changes = runs[0].run.changes.iter();
    let keys: Vec<&str> = changes.map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["packages/formula/nginx"]);
}

#[test]
fn an_agent_is_switched_on_and_loaded() {
    let sys = with_agent(false);
    assert_eq!(
        status(&sys, "services/agent/com.example.backup"),
        Status::New
    );
    let said = note(&sys, "services/agent/com.example.backup");
    assert!(
        said.contains("runs /usr/local/bin/backup with 1 argument"),
        "{said}"
    );
    assert_eq!(apply(&sys, "services", true), 0);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP]);
    assert_eq!(
        status(&sys, "services/agent/com.example.backup"),
        Status::InSync
    );
}

#[test]
fn an_agent_whose_property_list_is_newer_is_loaded_again() {
    let sys = with_agent(true);
    apply(&sys, "services", true);
    assert!(changing(&sys).is_empty());
    let run = ["/usr/local/bin/backup", "--some"];
    sys.add_file(Path::new(PLIST), &job(LABEL, &run));
    assert_eq!(
        status(&sys, "services/agent/com.example.backup"),
        Status::Apply
    );
    sys.set_output(BOOTSTRAP, 0, "");
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    assert_eq!(apply(&sys, "services", false), 0);
    assert_eq!(changing(&sys), [BOOTOUT, ENABLE, BOOTSTRAP]);
}

#[test]
fn a_failing_or_switched_off_agent_is_not_in_sync() {
    let failing = printed_job(
        &["/usr/local/bin/backup", "--all"],
        "\tlast exit code = 3\n",
    )
    .replace("state = running", "state = not running");
    let sys = with_agent(true);
    apply(&sys, "services", true);
    sys.set_output(PRINT, 0, failing);
    let key = "services/agent/com.example.backup";
    assert_eq!(status(&sys, key), Status::Apply);
    assert!(note(&sys, key).contains("exit code 3"));

    let sys = with_agent(true);
    let off = format!("disabled services = {{\n\t\t\"{LABEL}\" => disabled\n\t}}\n");
    sys.set_output(DISABLED, 0, off);
    assert_eq!(status(&sys, key), Status::New);
}

#[test]
fn an_agent_heimr_cannot_trust_is_left_alone() {
    let other = printed_job(&["/usr/local/bin/backup", "--all"], "")
        .replace(PLIST, "/Library/LaunchAgents/com.example.backup.plist");
    let key = "services/agent/com.example.backup";
    type Break<'a> = Box<dyn Fn(&FakeSystem) + 'a>;
    let cases: Vec<(Break, &str)> = vec![
        (
            Box::new(|s| s.add_file(Path::new(PLIST), &job("com.other", &["/bin/ls"]))),
            "has the Label \"com.other\"",
        ),
        (
            Box::new(|s| s.add_file(Path::new(PLIST), &job(LABEL, &[]))),
            "names no program",
        ),
        (
            Box::new(|s| s.add_file(Path::new(PLIST), b"junk")),
            "is not a property list",
        ),
        (
            Box::new(|s| s.set_unreadable(Path::new(PLIST))),
            "could not be read",
        ),
        (
            Box::new(|s| s.add_symlink(Path::new(PLIST), &job(LABEL, &["/bin/ls"]))),
            "symbolic link",
        ),
        (
            Box::new(|s| s.set_output(PRINT, 0, other.clone())),
            "launchd has it from /Library/LaunchAgents",
        ),
        (
            Box::new(|s| s.set_output(PRINT, 1, "")),
            "did not report whether it is loaded",
        ),
    ];
    for (broken, words) in cases {
        let sys = with_agent(false);
        broken(&sys);
        assert_eq!(status(&sys, key), Status::Unreadable, "{words}");
        assert!(note(&sys, key).contains(words), "{}", note(&sys, key));
        apply(&sys, "services", true);
        assert!(changing(&sys).is_empty(), "{words}");
    }
    let sys = mac(BACKUP);
    assert!(note(&sys, key).contains("neither on this Mac nor among the files"));
}

#[test]
fn heimrs_own_agents_and_paths_are_refused() {
    for label in [
        "dev.heimr.agent",
        "Dev.Heimr.agent",
        "../evil",
        "/tmp/x",
        "--help",
        ".hidden",
        "a.plist",
        "homebrew.mxcl.redis",
        "",
    ] {
        assert!(ServiceKind::Agent.problem(label).is_some(), "{label:?}");
        let sys = mac(&format!("[services]\nagents = [{label:?}]\n"));
        if !label.starts_with('-') {
            assert_eq!(rows(&sys)[0].status, Status::Unreadable, "{label:?}");
            let (ctx, _) = load(&sys);
            assert_eq!(commands::check(&ctx, false).unwrap(), 1, "{label:?}");
        }
        assert!(add(&sys, label, Some(ServiceKind::Agent)).is_err());
        assert!(!sys.called("launchctl"), "{label:?}");
    }
    assert_eq!(ServiceKind::Agent.problem("com.example.My Back-up ü"), None);
}

#[test]
fn a_property_list_from_the_repo_arrives_before_the_agent_loads() {
    let sys = mac(BACKUP);
    let run = ["/usr/local/bin/backup"];
    sys.add_file(Path::new(COPY), &job(LABEL, &run));
    for call in [ENABLE, BOOTSTRAP] {
        sys.set_output(call, 0, "");
    }
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    let key = "services/agent/com.example.backup";
    assert_eq!(status(&sys, key), Status::New);
    assert!(note(&sys, key).contains("runs /usr/local/bin/backup"));
    apply(&sys, "services", true);
    assert!(changing(&sys).is_empty());
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    assert!(sys.file(Path::new(PLIST)).is_some());
    let changes = changing(&sys);
    assert_eq!(changes, [ENABLE, BOOTSTRAP]);
    assert_eq!(status(&sys, key), Status::InSync);
}

#[test]
fn a_label_with_a_space_is_quoted_in_the_command_that_writes_its_file() {
    let label = "com.example.sync (work)";
    let sys = mac(&format!("[services]\nagents = [{label:?}]\n"));
    let copy = format!("/repo/files/home/Library/LaunchAgents/{label}.plist");
    sys.add_file(Path::new(&copy), &job(label, &["/usr/local/bin/backup"]));
    sys.set_output(&format!("launchctl print gui/501/{label}"), 113, "");
    let (ctx, _) = load(&sys);
    let reader = heimr::areas::services::Reader::new(&ctx);
    let seen = reader.read(ServiceKind::Agent, label).unwrap();
    let waits = seen.waits.unwrap_or_default();
    let way = "heimr apply files 'Library/LaunchAgents/com.example.sync (work).plist' writes it";
    assert!(waits.ends_with(way), "{waits}");
}

#[test]
fn a_new_property_list_from_the_repo_is_loaded_again_after_the_file() {
    let sys = with_agent(true);
    apply(&sys, "services", true);
    let run = ["/usr/local/bin/backup", "--all"];
    let mut d = Dictionary::new();
    d.insert("Label".into(), Value::String(LABEL.into()));
    d.insert("ProgramArguments".into(), words(&run));
    d.insert("StartInterval".into(), Value::Integer(60.into()));
    sys.add_file(Path::new(COPY), &xml(&Value::Dictionary(d)));
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    assert_eq!(apply(&sys, "files", true), 0);
    assert_eq!(changing(&sys), [BOOTOUT, ENABLE, BOOTSTRAP]);

    let sys = with_agent(true);
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n");
    sys.add_file(Path::new(COPY), &job(LABEL, &["/bin/other"]));
    apply(&sys, "files", true);
    assert!(changing(&sys).is_empty(), "nobody listed it");

    let sys = with_agent(false);
    sys.add_file(Path::new(COPY), &job(LABEL, &["/bin/other"]));
    apply(&sys, "files", true);
    assert!(changing(&sys).is_empty(), "it was not loaded");
}

#[test]
fn a_new_property_list_reloads_no_agent_while_services_are_switched_off() {
    let sys = with_agent(true);
    let config = format!("{}\n[manage]\nservices = false\n", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let new = job(LABEL, &["/bin/other"]);
    sys.add_file(Path::new(COPY), &new);
    assert_eq!(apply(&sys, "files", true), 0);
    assert_eq!(sys.file(Path::new(PLIST)), Some(new));
    assert!(changing(&sys).is_empty(), "{:?}", changing(&sys));
}

#[test]
fn only_running_formulae_and_agents_of_the_repo_count_as_unlisted() {
    let sys = mac("");
    sys.add_file(
        Path::new("/Users/test/Library/LaunchAgents/homebrew.mxcl.redis.plist"),
        b"x",
    );
    sys.add_file(
        Path::new("/Users/test/Library/LaunchAgents/com.vendor.update.plist"),
        &job("com.vendor.update", &["/bin/ls"]),
    );
    sys.set_output("launchctl print gui/501/com.vendor.update", 0, "x = {\n}\n");
    let run = ["/usr/local/bin/backup"];
    sys.add_file(Path::new(PLIST), &job(LABEL, &run));
    sys.add_file(Path::new(COPY), &job(LABEL, &run));
    sys.set_output(PRINT, 0, printed_job(&run, ""));
    let mut root = listed("dnsmasq", "started");
    root["user"] = "root".into();
    let all = [listed("redis", "started"), listed("nginx", "none"), root];
    sys.set_output(LIST, 0, list(&all));
    let rows = rows(&sys);
    let keys: Vec<String> = rows.iter().map(|r| r.entry.key()).collect();
    assert_eq!(
        keys,
        ["services/brew/redis", "services/agent/com.example.backup"]
    );
    assert!(rows.iter().all(|r| r.status == Status::Unmanaged));
    assert_eq!(capture(&sys, true, None), 0);
    assert_eq!(
        desired(&sys),
        (names(&["redis"]), names(&["com.example.backup"]))
    );
}

#[test]
fn capture_takes_a_stopped_service_out_only_when_asked() {
    let sys = with_redis("started");
    apply(&sys, "services", true);
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    assert_eq!(capture(&sys, false, None), 0);
    assert_eq!(desired(&sys).0, ["redis"]);
    assert_eq!(capture(&sys, false, Some("redis")), 0);
    assert!(desired(&sys).0.is_empty(), "{}", text(&sys));
}

#[test]
fn capture_leaves_the_line_of_a_failing_service() {
    let sys = with_redis("started");
    apply(&sys, "services", true);
    sys.set_output(LIST, 0, list(&[listed("redis", "error")]));
    capture(&sys, true, None);
    assert_eq!(desired(&sys).0, ["redis"]);
}

#[test]
fn a_layer_takes_a_service_out_again() {
    let config = "[services]\nbrew = [\"redis\", \"nginx\"]\n\n[machine.TestMac.services]\nbrew = [\"-Redis\"]\n";
    let sys = mac("");
    let whole = format!("[machine.TestMac]\n\n{config}").replacen("[machine.TestMac]\n\n", "", 1);
    sys.add_file(Path::new("/repo/heimr.toml"), whole.as_bytes());
    assert_eq!(desired(&sys).0, ["nginx"]);
}

#[test]
fn capture_excludes_a_stopped_service_of_the_base() {
    let sys = mac("");
    copy_base(&sys, REDIS);
    sys.set_output(LIST, 0, list(&[listed("redis", "started")]));
    apply(&sys, "services", true);
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    assert_eq!(capture(&sys, false, Some("redis")), 0);
    assert!(text(&sys).contains("brew = [\"-redis\"]"), "{}", text(&sys));
    assert!(desired(&sys).0.is_empty());
}

#[test]
fn undo_stops_what_the_run_started() {
    let sys = with_redis("none");
    turns(&sys, "start", "started");
    assert_eq!(apply(&sys, "services", true), 0);
    turns(&sys, "stop", "none");
    assert_eq!(undo(&sys), 0);
    assert_eq!(
        changing(&sys),
        ["brew services start redis", "brew services stop redis"]
    );
    assert_ne!(status(&sys, "services/brew/redis"), Status::Apply);

    let sys = with_agent(false);
    apply(&sys, "services", true);
    assert_eq!(undo(&sys), 0);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP, BOOTOUT, DISABLE]);
}

#[test]
fn undo_fails_when_the_agent_cannot_be_kept_from_the_next_login() {
    let sys = with_agent(false);
    apply(&sys, "services", true);
    sys.set_output(DISABLE, 1, "");
    assert_eq!(undo(&sys), 1);
}

#[test]
fn undo_unloads_an_agent_before_its_property_list_goes() {
    let sys = mac(BACKUP);
    let run = ["/usr/local/bin/backup"];
    sys.add_file(Path::new(COPY), &job(LABEL, &run));
    for call in [ENABLE, BOOTSTRAP, BOOTOUT] {
        sys.set_output(call, 0, "");
    }
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    sys.set_output_after(BOOTOUT, PRINT, 113, "");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    undo(&sys);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP, BOOTOUT]);
    assert!(sys.file(Path::new(PLIST)).is_none());
}

#[test]
fn undo_switches_an_agent_off_again_that_was_off_before() {
    let sys = with_agent(false);
    let off = format!("disabled services = {{\n\t\t\"{LABEL}\" => disabled\n\t}}\n");
    sys.set_output(DISABLED, 0, off.clone());
    sys.set_output_after(ENABLE, DISABLED, 0, "disabled services = {\n}\n");
    sys.set_output_after(DISABLE, DISABLED, 0, off);
    assert_eq!(apply(&sys, "services", true), 0);
    assert_eq!(undo(&sys), 0);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP, BOOTOUT, DISABLE]);
}

#[test]
fn start_stop_and_restart_act_on_this_mac() {
    let sys = with_redis("none");
    turns(&sys, "start", "started");
    assert_eq!(run(&sys, Verb::Start, &["Redis"]).unwrap(), 0);
    assert_eq!(status(&sys, "services/brew/redis"), Status::InSync);
    assert_eq!(run(&sys, Verb::Start, &["redis"]).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services start redis"]);
    turns(&sys, "stop", "none");
    turns(&sys, "start", "started");
    assert_eq!(run(&sys, Verb::Restart, &["redis"]).unwrap(), 0);
    assert_eq!(changing(&sys).len(), 3);
    turns(&sys, "stop", "none");
    assert_eq!(run(&sys, Verb::Stop, &["redis"]).unwrap(), 0);
    assert_eq!(status(&sys, "services/brew/redis"), Status::Apply);

    let sys = with_agent(true);
    assert_eq!(run(&sys, Verb::Stop, &[LABEL]).unwrap(), 0);
    assert_eq!(changing(&sys), [BOOTOUT, DISABLE]);
}

#[test]
fn a_service_already_in_the_wanted_state_is_not_touched() {
    let sys = with_redis("none");
    assert_eq!(run(&sys, Verb::Stop, &["redis", "Redis"]).unwrap(), 0);
    let sys2 = with_agent(true);
    assert_eq!(run(&sys2, Verb::Start, &[LABEL]).unwrap(), 0);
    assert!(changing(&sys).is_empty() && changing(&sys2).is_empty());
    let sys = with_redis("started");
    turns(&sys, "stop", "none");
    turns(&sys, "start", "started");
    assert_eq!(run(&sys, Verb::Restart, &["redis", "Redis"]).unwrap(), 0);
    assert_eq!(changing(&sys).len(), 2, "{:?}", changing(&sys));
}

#[test]
fn a_service_that_does_not_do_as_told_is_an_error() {
    let sys = with_redis("started");
    sys.set_output("brew services stop redis", 0, "");
    assert_eq!(run(&sys, Verb::Stop, &["redis"]).unwrap(), 1);
    let sys = with_redis("none");
    sys.set_output_full("brew services start redis", 1, "", "Error: no\n");
    assert_eq!(run(&sys, Verb::Start, &["redis"]).unwrap(), 1);
    let sys = with_redis("none");
    turns(&sys, "start", "error");
    assert_eq!(run(&sys, Verb::Start, &["redis"]).unwrap(), 1);
}

#[test]
fn foreign_agents_and_switched_off_services_are_refused() {
    let sys = mac("");
    sys.add_file(Path::new(PLIST), &job(LABEL, &["/bin/ls"]));
    let why = run(&sys, Verb::Stop, &[LABEL]).unwrap_err().to_string();
    assert!(why.contains("does not manage"), "{why}");
    assert!(run(&sys, Verb::Stop, &["dev.heimr.agent"]).is_err());
    let sys = with_redis("none");
    let config = format!("{}\n[manage]\nservices = false\n", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert_eq!(run(&sys, Verb::Start, &["redis"]).unwrap(), 2);
    assert_eq!(remove(&sys, "redis", None, true).unwrap(), 2);
    assert_eq!(desired(&sys).0, ["redis"]);
    assert!(changing(&sys).is_empty());
}

#[test]
fn add_finds_out_what_a_name_is() {
    let sys = mac("[packages]\nformulae = [\"redis\"]\n");
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    assert_eq!(add(&sys, "redis", None).unwrap(), 0);
    assert_eq!(desired(&sys).0, ["redis"]);
    assert_eq!(status(&sys, "services/brew/redis"), Status::Apply);
    sys.add_file(Path::new(PLIST), &job(LABEL, &["/bin/ls"]));
    assert_eq!(add(&sys, LABEL, None).unwrap(), 0);
    assert_eq!(desired(&sys).1, [LABEL]);
    assert!(add(&sys, "nothing.such", None).is_err());
    let why = add(&sys, "gh", None).unwrap_err().to_string();
    assert!(why.contains("has no service"), "{why}");
    assert!(changing(&sys).is_empty());
    let before = text(&sys);
    assert_eq!(add(&sys, "REDIS", None).unwrap(), 0);
    assert_eq!(text(&sys), before);
}

#[test]
fn a_name_that_is_both_wants_a_flag() {
    let sys = mac("");
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    let plist = PathBuf::from("/Users/test/Library/LaunchAgents/redis.plist");
    sys.add_file(&plist, &job("redis", &["/bin/ls"]));
    let why = add(&sys, "redis", None).unwrap_err().to_string();
    assert!(why.contains("--brew or --agent"), "{why}");
    assert_eq!(add(&sys, "redis", Some(ServiceKind::Agent)).unwrap(), 0);
    assert_eq!(desired(&sys), (vec![], names(&["redis"])));
}

#[test]
fn add_refuses_a_property_list_with_another_label() {
    let sys = mac("");
    sys.add_file(Path::new(PLIST), &job("com.other", &["/bin/ls"]));
    let why = add(&sys, LABEL, None).unwrap_err().to_string();
    assert!(why.contains("has the Label"), "{why}");
    assert!(desired(&sys).1.is_empty());
}

#[test]
fn a_formula_of_one_mac_gets_its_service_there() {
    let sys = mac("[machine.TestMac.packages]\nformulae = [\"redis\"]\n");
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    add(&sys, "redis", None).unwrap();
    assert!(
        text(&sys).contains("[machine.TestMac.services]\nbrew = [\"redis\"]"),
        "{}",
        text(&sys)
    );
}

#[test]
fn removing_a_line_stops_nothing_unless_asked() {
    let sys = with_redis("started");
    assert_eq!(remove(&sys, "redis", None, false).unwrap(), 0);
    assert!(desired(&sys).0.is_empty());
    assert!(changing(&sys).is_empty());
    let sys = with_redis("started");
    turns(&sys, "stop", "none");
    assert_eq!(remove(&sys, "redis", None, true).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services stop redis"]);
}

#[test]
fn a_service_another_layer_still_lists_is_not_stopped() {
    let sys =
        mac("[services]\nbrew = [\"redis\"]\n\n[machine.TestMac.services]\nbrew = [\"redis\"]\n");
    sys.set_output(LIST, 0, list(&[listed("redis", "started")]));
    assert_eq!(remove(&sys, "redis", Some("here"), true).unwrap(), 1);
    assert_eq!(desired(&sys).0, ["redis"]);
    assert!(changing(&sys).is_empty());
}

#[test]
fn removing_a_service_of_the_base_excludes_it() {
    let sys = mac("");
    copy_base(&sys, REDIS);
    sys.set_output(LIST, 0, "[]");
    assert_eq!(remove(&sys, "redis", None, false).unwrap(), 0);
    assert!(text(&sys).contains("\"-redis\""), "{}", text(&sys));
    assert!(desired(&sys).0.is_empty());
}

#[test]
fn removing_the_formula_takes_its_service_along() {
    let sys = mac("[packages]\nformulae = [\"gh\", \"redis\"]\n\n[services]\nbrew = [\"redis\"]\n");
    sys.set_output(LIST, 0, "[]");
    let (ctx, mut state) = load(&sys);
    let removal = heimr::remove::Removal {
        name: "redis",
        kind: None,
        to: None,
    };
    heimr::remove::remove(&ctx, &mut state, removal).unwrap();
    assert!(desired(&sys).0.is_empty(), "{}", text(&sys));

    let sys = mac("[packages]\nformulae = [\"redis\"]\n\n[services]\nbrew = [\"redis\"]\n\n[profile.x.packages]\nformulae = [\"redis\"]\n");
    sys.set_output(LIST, 0, "[]");
    let (ctx, mut state) = load(&sys);
    heimr::remove::remove(&ctx, &mut state, removal).unwrap();
    assert_eq!(desired(&sys).0, ["redis"]);
}

#[test]
fn check_names_what_is_wrong_with_the_lists() {
    let good = mac(BACKUP);
    good.add_file(Path::new(COPY), &job(LABEL, &["/bin/ls"]));
    assert_eq!(commands::check(&load(&good).0, false).unwrap(), 0);
    let wrong = mac(BACKUP);
    wrong.add_file(Path::new(COPY), &job("com.other", &["/bin/ls"]));
    assert_eq!(commands::check(&load(&wrong).0, false).unwrap(), 1);
    for config in [
        "[services]\nbrews = [\"redis\"]\n",
        "[services]\nbrew = [\"me/tap/tool\"]\n",
        "[services]\nagents = [\"-dev.heimr.agent\"]\n",
    ] {
        let sys = mac(config);
        assert_eq!(
            commands::check(&load(&sys).0, false).unwrap(),
            1,
            "{config}"
        );
    }
}

#[test]
fn what_launchctl_prints_is_read_with_care() {
    let run = ["/usr/local/bin/my tool", "a  b", "ü"];
    let l = Loaded::parse(&printed_job(&run, "\tlast exit code = 78: EX_CONFIG\n"));
    assert_eq!(l.path.as_deref(), Some(PLIST));
    assert_eq!(l.exit.as_deref(), Some("exit code 78"));
    assert!(l.running && !l.fails());
    let same = Job::parse(&job(LABEL, &run)).unwrap();
    assert!(!l.differs(&same));
    let odd = Job::parse(&job(LABEL, &["/usr/local/bin/my tool", "a\nb"])).unwrap();
    assert!(!l.differs(&odd), "a line break cannot be compared");
    let other = Job::parse(&job(LABEL, &["/bin/ls"])).unwrap();
    assert!(l.differs(&other));
    for harmless in ["0", "(never exited)"] {
        let text = printed_job(&run, &format!("\tlast exit code = {harmless}\n"));
        assert_eq!(Loaded::parse(&text).exit, None, "{harmless}");
    }
}

#[test]
fn an_entry_has_a_name_that_reads_back() {
    use heimr::areas::AreaKind;
    for text in ["brew/postgresql@17", "agent/com.example.My Backup"] {
        let id = EntryId::parse(AreaKind::Services, text).unwrap();
        assert_eq!(id.to_string(), text);
        assert_eq!(id.area(), AreaKind::Services);
    }
    assert_eq!(EntryId::parse(AreaKind::Services, "other/x"), None);
}

#[test]
fn plan_scenario() {
    if !child() {
        return;
    }
    let sys = with_agent(true);
    sys.add_file(Path::new(COPY), &job(LABEL, &["/bin/new", "x"]));
    let config = format!("{}\nbrew = [\"redis\"]\n", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output(LIST, 0, list(&[listed("redis", "none")]));
    let (ctx, mut state) = load(&sys);
    let options = commands::PlanOptions::default().all(true);
    commands::plan(&ctx, &mut state, None, None, options).unwrap();
    commands::diff(&ctx, &mut state, Some("services"), None).unwrap();
    service_commands::list(&ctx, false).unwrap();
}

#[test]
fn plan_says_which_program_will_run() {
    let out = printed!("plan_scenario");
    for words in [
        "start it now and at every login",
        "loads agent com.example.backup again with the new property list; it runs /bin/new with 1",
        "mac stopped",
        "runs /usr/local/bin/backup with 1 argument",
    ] {
        let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(words) || words == "left unchanged",
            "{words}\n{out}"
        );
    }
}

#[test]
fn a_tool_that_answers_with_an_error_leaves_everything_as_it_was() {
    let sys = mac(BACKUP);
    sys.add_file(Path::new(PLIST), &job(LABEL, &["/bin/ls"]));
    sys.set_output(ENABLE, 0, "");
    sys.set_output_full(
        BOOTSTRAP,
        5,
        "",
        "Bootstrap failed: 5: Input/output error\n",
    );
    assert_eq!(apply(&sys, "services", true), 1);
    assert_ne!(
        status(&sys, "services/agent/com.example.backup"),
        Status::InSync
    );
}

fn flat(out: &str) -> String {
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn plan_of_a_new_program_scenario() {
    if !child() {
        return;
    }
    let same = ["/usr/local/bin/backup", "--none"];
    for run in [&["/bin/evil", "x"], &same] {
        let sys = with_agent(false);
        for program in ["/bin/evil", "/usr/local/bin/backup"] {
            sys.add_file(Path::new(program), b"x");
        }
        sys.add_file(Path::new(COPY), &job(LABEL, run));
        let (ctx, mut state) = load(&sys);
        for area in [None, Some("services"), Some("files")] {
            println!("==");
            let options = commands::PlanOptions::default().all(true);
            commands::plan(&ctx, &mut state, area, None, options).unwrap();
        }
    }
}

#[test]
fn plan_names_the_program_an_agent_runs_after_its_new_property_list() {
    let out = printed!("plan_of_a_new_program_scenario");
    let parts: Vec<String> = out.split("==").skip(1).map(flat).collect();
    let row = "every login; runs /usr/local/bin/backup with 1 argument; its property list in the repo runs /bin/evil with 1 argument";
    let note = "the new property list of agent com.example.backup before loading it, so it runs /bin/evil with 1 argument";
    assert!(parts[0].contains(row), "{out}");
    assert!(parts[0].contains(note), "{out}");
    assert!(parts[1].contains(row), "{out}");
    assert!(!parts[1].contains("before loading it"), "{out}");
    assert!(!parts[2].contains("before loading it"), "{out}");
    let other = "its property list in the repo gives it other arguments";
    assert!(parts[3].contains(other), "{out}");
}

#[test]
fn an_agent_that_stays_down_after_its_new_property_list_is_a_failure() {
    let sys = with_agent(true);
    apply(&sys, "services", true);
    sys.add_file(Path::new(COPY), &job(LABEL, &["/bin/new"]));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    sys.set_output_full(
        BOOTSTRAP,
        5,
        "",
        "Bootstrap failed: 5: Input/output error\n",
    );
    let why = commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap_err();
    let why = why.to_string();
    assert!(why.contains("was not loaded again"), "{why}");
    assert!(why.contains("Input/output error"), "{why}");
    let key = "services/agent/com.example.backup";
    assert_eq!(status(&sys, key), Status::Apply);

    let old = printed_job(&["/bin/new"], "");
    sys.set_output(PRINT, 0, old);
    sys.set_output_after(BOOTOUT, PRINT, 113, "");
    assert_eq!(undo(&sys), 1);
}

#[test]
fn without_a_session_the_new_property_list_waits_for_the_login() {
    let sys = with_agent(true);
    sys.add_file(Path::new(COPY), &job(LABEL, &["/bin/new"]));
    sys.set_output("stat -f %Su /dev/console", 0, "root\n");
    sys.set_output("id -un", 0, "test\n");
    assert_eq!(apply(&sys, "files", true), 0);
    assert!(changing(&sys).is_empty());
}

fn agent_from_the_repo() -> FakeSystem {
    let sys = mac(BACKUP);
    let run = ["/usr/local/bin/backup"];
    sys.add_file(Path::new(COPY), &job(LABEL, &run));
    for call in [ENABLE, BOOTSTRAP, BOOTOUT, DISABLE] {
        sys.set_output(call, 0, "");
    }
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    apply_everything(&sys);
    sys.set_output_after(BOOTOUT, PRINT, 113, "");
    sys
}

fn apply_everything(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    assert_eq!(
        commands::apply(&ctx, &mut state, None, None, options).unwrap(),
        0
    );
}

fn undo_files(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = UndoOptions::default().yes(true);
    let code = commands::undo(&ctx, &mut state, Some("files"), None, options);
    assert_eq!(code.unwrap(), 0);
    assert!(sys.file(Path::new(PLIST)).is_none());
}

#[test]
fn undo_of_the_files_scenario() {
    if child() {
        undo_files(&agent_from_the_repo());
    }
}

#[test]
fn undo_of_the_files_says_that_the_agent_goes_on() {
    let out = flat(&printed!("undo_of_the_files_scenario"));
    let words = "agent com.example.backup continues to run without its property list until the next logout; heimr services stop com.example.backup ends it";
    assert!(out.contains(words), "{out}");
}

#[test]
fn a_loaded_agent_without_its_property_list_can_still_be_undone() {
    let sys = agent_from_the_repo();
    undo_files(&sys);
    let key = "services/agent/com.example.backup";
    let loaded = rows(&sys).into_iter().find(|r| r.entry.key() == key);
    assert_eq!(
        heimr::areas::services::state_words(
            &EntryId::Service(ServiceKind::Agent, LABEL.into()),
            loaded.unwrap().entry.mac.as_ref()
        ),
        "running until logout only"
    );
    assert_eq!(undo(&sys), 0);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP, BOOTOUT]);

    let sys = agent_from_the_repo();
    undo_files(&sys);
    assert_eq!(run(&sys, Verb::Stop, &[LABEL]).unwrap(), 0);
    assert_eq!(changing(&sys), [ENABLE, BOOTSTRAP, BOOTOUT, DISABLE]);

    let sys = agent_from_the_repo();
    let elsewhere = printed_job(&["/bin/ls"], "").replace(PLIST, "/tmp/other.plist");
    sys.set_output(PRINT, 0, elsewhere);
    undo_files(&sys);
    assert_eq!(status(&sys, key), Status::Unreadable);
    sys.set_output(PRINT, 1, "");
    assert_eq!(status(&sys, key), Status::Unreadable);
}

#[test]
fn an_agent_is_loaded_once_when_its_property_list_comes_back() {
    let sys = agent_from_the_repo();
    undo_files(&sys);
    let run = ["/bin/newer"];
    sys.add_file(Path::new(COPY), &job(LABEL, &run));
    sys.set_output_after(BOOTSTRAP, PRINT, 0, printed_job(&run, ""));
    apply_everything(&sys);
    assert_eq!(
        changing(&sys)[2..],
        [BOOTOUT, ENABLE, BOOTSTRAP],
        "{:?}",
        changing(&sys)
    );
    let key = "services/agent/com.example.backup";
    assert_eq!(status(&sys, key), Status::InSync);
}

fn remove_formula(sys: &FakeSystem, to: Option<&str>) {
    let (ctx, mut state) = load(sys);
    let removal = heimr::remove::Removal {
        name: "redis",
        kind: None,
        to,
    };
    heimr::remove::remove(&ctx, &mut state, removal).unwrap();
}

fn got_by(sys: &FakeSystem, machine: &str) -> (Vec<String>, Vec<String>) {
    let (ctx, _) = load(sys);
    let d = ctx.config.desired_for(machine).unwrap();
    (d.formulae, d.services_brew)
}

#[test]
fn removing_a_formula_from_one_layer_leaves_the_service_of_other_macs() {
    let formula = "[packages]\nformulae = [\"redis\"]\n";
    let both = format!("{formula}\n{REDIS}");
    let one = (names(&["redis"]), names(&["redis"]));
    let none = (vec![], vec![]);
    let cases = [
        ("[machine.Other]\n", both.as_str()),
        (
            "[machine.Other.services]\nbrew = [\"redis\"]\n\n[machine.TestMac.services]\nbrew = [\"redis\"]\n",
            formula,
        ),
        (
            "[services]\nbrew = [\"redis\"]\n\n[machine.Other]\n",
            formula,
        ),
    ];
    for (config, base) in cases {
        for (to, mine, other) in [
            (Some("here"), &none, &one),
            (Some("machine:Other"), &one, &none),
            (None, &none, &none),
        ] {
            let sys = mac("");
            let whole = match config.contains("TestMac") {
                true => config.to_string(),
                false => format!("{config}\n[machine.TestMac]\n"),
            };
            sys.add_file(Path::new("/repo/heimr.toml"), whole.as_bytes());
            copy_base(&sys, base);
            sys.set_output(LIST, 0, "[]");
            remove_formula(&sys, to);
            assert_eq!(&got_by(&sys, "TestMac"), mine, "{to:?}\n{}", text(&sys));
            assert_eq!(&got_by(&sys, "Other"), other, "{to:?}\n{}", text(&sys));
        }
    }
    let sys = mac("[profile.work]\n\n[machine.Other]\nprofiles = [\"work\"]\n");
    copy_base(&sys, &both);
    sys.set_output(LIST, 0, "[]");
    remove_formula(&sys, Some("profile:work"));
    assert_eq!(got_by(&sys, "TestMac"), one, "{}", text(&sys));
    assert_eq!(got_by(&sys, "Other"), none, "{}", text(&sys));

    let sys = mac(
        "[profile.work.services]\nbrew = [\"redis\"]\n\n[machine.Other]\nprofiles = [\"work\"]\n",
    );
    copy_base(&sys, formula);
    sys.set_output(LIST, 0, "[]");
    remove_formula(&sys, Some("machine:Other"));
    assert_eq!(got_by(&sys, "Other"), none, "{}", text(&sys));
}

fn with_alias(status: &str) -> FakeSystem {
    let sys = mac("[packages]\nformulae = [\"rds\"]\n\n[services]\nbrew = [\"rds\"]\n");
    let mut known: serde_json::Value = serde_json::from_str(&info(&["redis"])).unwrap();
    known["formulae"][0]["aliases"] = serde_json::json!(["rds"]);
    sys.set_output(INFO, 0, known.to_string());
    sys.set_output("brew list --formula", 0, "redis\n");
    sys.set_output(LIST, 0, list(&[listed("redis", status)]));
    sys
}

#[test]
fn a_service_listed_under_another_name_of_its_formula_is_found() {
    let sys = with_alias("started");
    let found = rows(&sys);
    assert_eq!(found.len(), 1, "redis is not unlisted");
    assert_eq!(found[0].entry.key(), "services/brew/rds");
    assert_eq!(found[0].status, Status::InSync);

    let sys = with_alias("none");
    turns(&sys, "start", "started");
    assert_eq!(apply(&sys, "services", true), 0);
    turns(&sys, "stop", "none");
    assert_eq!(undo(&sys), 0);
    let pair = ["brew services start redis", "brew services stop redis"];
    assert_eq!(changing(&sys), pair);

    let sys = with_alias("started");
    apply(&sys, "services", true);
    turns(&sys, "stop", "none");
    assert_eq!(run(&sys, Verb::Stop, &["redis", "rds"]).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services stop redis"]);
    assert_eq!(status(&sys, "services/brew/rds"), Status::Apply);
    let before = text(&sys);
    assert_eq!(add(&sys, "redis", None).unwrap(), 0);
    assert_eq!(text(&sys), before, "it is on the list as rds");

    let sys = with_alias("started");
    sys.set_output(LIST, 0, "[]");
    assert!(note(&sys, "services/brew/rds").contains("has no service"));
}

#[test]
fn a_service_goes_and_restarts_under_another_name_of_its_formula() {
    for (listed_as, typed) in [("rds", "redis"), ("redis", "rds"), ("redis", "core/x/rds")] {
        for (layer, there) in [
            ("[services]", None),
            (OTHER_SERVICES, Some("machine:Other")),
        ] {
            let sys = with_alias("started");
            let config = format!("[machine.TestMac]\n\n{layer}\nbrew = [\"{listed_as}\"]\n");
            sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
            assert_eq!(remove(&sys, typed, there, false).unwrap(), 0);
            assert!(!text(&sys).contains(listed_as), "{}", text(&sys));
        }
    }
    let sys = with_alias("started");
    turns(&sys, "stop", "none");
    assert_eq!(run(&sys, Verb::Stop, &["rds"]).unwrap(), 0);
    turns(&sys, "start", "started");
    assert_eq!(run(&sys, Verb::Start, &["rds"]).unwrap(), 0);
    let pair = ["brew services stop redis", "brew services start redis"];
    assert_eq!(changing(&sys), pair);
    let before = text(&sys);
    let said = remove(&sys, "mysql", None, false).unwrap_err().to_string();
    assert!(said.contains("lists no service \"mysql\""), "{said}");
    let (ctx, mut state) = load(&sys);
    let names = names(&["redis"]);
    let named = Named {
        names: &names,
        kind: Some(ServiceKind::Agent),
    };
    assert!(service_commands::remove(&ctx, &mut state, named, None, false).is_err());
    assert_eq!(text(&sys), before);
}

#[test]
fn a_service_follows_a_name_homebrew_no_longer_gives() {
    let sys = with_alias("started");
    let (ctx, mut state) = load(&sys);
    state.know_as("packages/formula/rds", Some("redis"));
    state.save(ctx.sys).unwrap();
    sys.set_output(INFO, 0, info(&["redis"]));
    assert_eq!(status(&sys, "services/brew/rds"), Status::InSync);
}

fn registered_but_idle() -> FakeSystem {
    let sys = mac(REDIS);
    let mut now = listed("redis", "none");
    now["file"] = "/Users/test/Library/LaunchAgents/homebrew.mxcl.redis.plist".into();
    sys.set_output(LIST, 0, list(&[now]));
    sys
}

#[test]
fn stop_ends_the_start_at_login_of_a_service_that_is_not_running() {
    let sys = registered_but_idle();
    assert!(note(&sys, "services/brew/redis").contains("starts at the next login"));
    turns(&sys, "stop", "none");
    assert_eq!(run(&sys, Verb::Stop, &["redis"]).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services stop redis"]);

    let sys = registered_but_idle();
    turns(&sys, "stop", "none");
    assert_eq!(remove(&sys, "redis", None, true).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services stop redis"]);

    let sys = registered_but_idle();
    sys.set_output("brew services stop redis", 0, "");
    assert_eq!(run(&sys, Verb::Stop, &["redis"]).unwrap(), 1);

    let sys = with_agent(false);
    assert_eq!(remove(&sys, LABEL, None, true).unwrap(), 0);
    assert_eq!(changing(&sys), [DISABLE]);
}

#[test]
fn stop_scenario() {
    if !child() {
        return;
    }
    let sys = with_redis("started");
    turns(&sys, "stop", "none");
    turns(&sys, "start", "started");
    run(&sys, Verb::Restart, &["redis"]).unwrap();
    turns(&sys, "stop", "none");
    run(&sys, Verb::Stop, &["redis"]).unwrap();
    run(&sys, Verb::Stop, &["redis"]).unwrap();
    turns(&sys, "start", "started");
    run(&sys, Verb::Start, &["redis"]).unwrap();
    remove(&registered_but_idle(), "redis", None, false).unwrap();
}

#[test]
fn the_last_line_says_what_happened_to_the_services() {
    let out = printed!("stop_scenario");
    for words in [
        "Restarted 1 service.",
        "Stopped 1 service.",
        "Nothing to stop.",
        "Started 1 service.",
        "service redis is not running, but it starts at the next login",
    ] {
        assert!(flat(&out).contains(words), "{words}\n{out}");
    }
    assert!(!out.contains("heimr services stop: 1"), "{out}");
}

#[test]
fn move_scenario() {
    if !child() {
        return;
    }
    let sys = mac("[machine.Other]\n\n[services]\nbrew = [\"redis\"]\n");
    sys.set_output(LIST, 0, list(&[listed("redis", "started")]));
    for moving in [false, true] {
        let (ctx, mut state) = load(&sys);
        let options = CaptureOptions::default().yes(true).to(Some("here"));
        let options = options.move_in_sync(moving);
        let code = commands::capture_to(&ctx, &mut state, Some("services"), Some("redis"), options);
        println!("code {:?}", code.unwrap());
    }
    println!(
        "{:?} {:?}",
        got_by(&sys, "TestMac").1,
        got_by(&sys, "Other").1
    );
}

#[test]
fn a_shared_service_moves_to_one_mac_when_asked() {
    let out = flat(&printed!("move_scenario"));
    for words in [
        "the other Macs no longer receive what leaves the shared layer or a profile",
        "moved service redis from shared to machine:TestMac; the other Macs no longer receive it",
        "[\"redis\"] []",
    ] {
        assert!(out.contains(words), "{words}\n{out}");
    }
}

#[test]
fn a_tool_that_hangs_holds_nothing_up() {
    let sys = with_redis("started");
    sys.hang(LIST);
    assert!(note(&sys, "services/brew/redis").contains("did not report which services"));
    let key = "services/agent/com.example.backup";
    let sys = with_agent(true);
    sys.hang(PRINT);
    assert!(note(&sys, key).contains("did not report whether it is loaded"));
    for call in [BOOTSTRAP, ENABLE] {
        let sys = with_agent(false);
        sys.hang(call);
        assert_eq!(apply(&sys, "services", true), 1, "{call}");
    }
    let sys = with_agent(true);
    sys.set_output_after(BOOTOUT, PRINT, 0, printed_job(&["/bin/ls"], ""));
    sys.hang(BOOTOUT);
    let start = std::time::Instant::now();
    assert_eq!(run(&sys, Verb::Restart, &[LABEL]).unwrap(), 1);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn a_launch_agent_heimr_would_not_load_is_not_listed() {
    let real = job(LABEL, &["/bin/ls"]);
    type Break<'a> = Box<dyn Fn(&FakeSystem) + 'a>;
    let cases: Vec<(Break, &str)> = vec![
        (
            Box::new(|s| s.add_symlink(Path::new(PLIST), &real)),
            "is a symbolic link, and heimr loads only a plain file",
        ),
        (
            Box::new(|s| s.set_unreadable(Path::new(PLIST))),
            "could not be read",
        ),
        (
            Box::new(|s| {
                s.add_file(Path::new(COPY), &real);
                s.set_unreadable(Path::new(COPY));
            }),
            "could not be read",
        ),
    ];
    for (broken, words) in cases {
        let sys = mac("");
        broken(&sys);
        let before = text(&sys);
        let why = add(&sys, LABEL, Some(ServiceKind::Agent)).unwrap_err();
        assert!(why.to_string().contains(words), "{why}");
        assert_eq!(text(&sys), before, "{words}");
    }
    let sys = mac(BACKUP);
    sys.add_file(Path::new(COPY), &real);
    sys.set_unreadable(Path::new(COPY));
    let (ctx, _) = load(&sys);
    let said = heimr::areas::services::label_problems(&ctx).join("\n");
    assert!(said.contains("could not be read"), "{said}");
}

#[test]
fn what_this_mac_has_does_not_decide_about_an_agent_for_another_one() {
    let (real, other) = (job(LABEL, &["/bin/ls"]), job("other", &["/bin/ls"]));
    let config = "[machine.TestMac]\n\n[machine.Air]\nprofiles = [\"road\"]\n\n[profile.road]\n";
    let listed = |copy: &[u8], here: &dyn Fn(&FakeSystem), to: &str| {
        let sys = mac("");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        sys.add_file(Path::new(COPY), copy);
        here(&sys);
        let (ctx, mut state) = load(&sys);
        let names = names(&[LABEL]);
        let named = Named {
            names: &names,
            kind: None,
        };
        let done = service_commands::add(&ctx, &mut state, named, Some(to));
        let there = text(&sys).contains(&format!("agents = [\"{LABEL}\"]"));
        assert_eq!(done.is_ok(), there);
        done.map_err(|e| e.to_string())
    };
    let link = |s: &FakeSystem| s.add_symlink(Path::new(PLIST), &real);
    let odd = |s: &FakeSystem| s.add_file(Path::new(PLIST), &other);
    for to in ["machine:Air", "profile:road"] {
        assert_eq!(listed(&real, &link, to), Ok(0), "{to}");
        assert_eq!(listed(&real, &odd, to), Ok(0), "{to}");
        let why = listed(&other, &link, to).unwrap_err();
        assert!(why.contains("has the Label \"other\""), "{why}");
    }
    for to in ["machine:TestMac", "shared"] {
        let why = listed(&real, &link, to).unwrap_err();
        assert!(why.contains("symbolic link"), "{why}");
    }
    let of_air = |s: &FakeSystem| {
        let copy = COPY.replace("files/home", "files/machines/Air");
        s.add_file(Path::new(&copy), &real);
    };
    assert_eq!(listed(&other, &of_air, "machine:Air"), Ok(0));
    assert!(listed(&other, &of_air, "machine:TestMac").is_err());
}

fn several(sys: &FakeSystem, typed: &[&str], stop: Option<bool>) {
    let (ctx, mut state) = load(sys);
    let names = names(typed);
    let named = Named {
        names: &names,
        kind: None,
    };
    let code = match stop {
        Some(stop) => service_commands::remove(&ctx, &mut state, named, None, stop),
        None => service_commands::add(&ctx, &mut state, named, None),
    };
    println!("code {}", code.unwrap());
}

#[test]
fn counted_scenario() {
    if !child() {
        return;
    }
    let sys = mac("[services]\nbrew = [\"redis\"]\n");
    sys.set_output(INFO, 0, info(&["redis", "gh", "postgresql"]));
    let running = ["redis", "postgresql"].map(|n| listed(n, "started"));
    sys.set_output(LIST, 0, list(&running));
    several(&sys, &["redis", "postgresql", "Postgresql"], None);
    println!("== again");
    several(&sys, &["redis", "Redis"], None);
    println!("== out");
    several(&sys, &["Redis", "redis"], Some(false));
    println!("== based");
    copy_base(&sys, REDIS);
    let left_out = "[machine.TestMac]\n\n[services]\nbrew = [\"-redis\", \"postgresql\"]\n";
    sys.add_file(Path::new("/repo/heimr.toml"), left_out.as_bytes());
    several(&sys, &["redis", "postgresql"], Some(false));
    println!("== nothing");
    several(&sys, &["redis"], Some(false));
}

#[test]
fn a_service_named_twice_counts_once() {
    let out = flat(&printed!("counted_scenario"));
    let (add, rest) = out.split_once("== again").unwrap();
    let (again, rest) = rest.split_once("== out").unwrap();
    let (gone, rest) = rest.split_once("== based").unwrap();
    let (based, nothing) = rest.split_once("== nothing").unwrap();
    assert!(add.contains("Listed 1 service in heimr.toml."), "{add}");
    assert_eq!(add.matches("service postgresql").count(), 1, "{add}");
    assert!(again.contains("Nothing to add to heimr.toml."), "{again}");
    assert_eq!(again.matches("already in the repo").count(), 1, "{again}");
    assert!(gone.contains("removed service redis from shared"), "{gone}");
    assert!(gone.contains("Took 1 service out of heimr.toml."), "{gone}");
    assert_eq!(gone.matches("keeps running").count(), 1, "{gone}");
    assert!(based.contains("Took 1 service out of"), "{based}");
    assert!(
        nothing.contains("Nothing to take out of heimr.toml."),
        "{nothing}"
    );
}

#[test]
fn removing_a_service_in_another_spelling_forgets_its_state() {
    let sys = with_redis("started");
    apply(&sys, "services", true);
    let key = EntryId::Service(ServiceKind::Brew, "redis".into()).key();
    assert!(load(&sys).1.get(&key).is_some());
    turns(&sys, "stop", "none");
    assert_eq!(remove(&sys, "Redis", None, true).unwrap(), 0);
    assert_eq!(changing(&sys), ["brew services stop redis"]);
    assert!(load(&sys).1.get(&key).is_none());
}

fn run_by_hand(config: &str, names: &[&str]) -> FakeSystem {
    let sys = mac(config);
    let running: Vec<_> = names
        .iter()
        .map(|n| {
            let mut one = listed(n, "started");
            one["file"] = format!("/opt/homebrew/opt/{n}/homebrew.mxcl.{n}.plist").into();
            one
        })
        .collect();
    sys.set_output(LIST, 0, list(&running));
    sys
}

#[test]
fn unseen_scenario() {
    if !child() {
        return;
    }
    let look = |sys: &FakeSystem, area: Option<&str>| {
        let (ctx, mut state) = load(sys);
        let options = commands::StatusOptions::default();
        commands::status(&ctx, &mut state, area, None, options).unwrap();
        for all in [false, true] {
            let options = CaptureOptions::default().yes(true).all(all);
            commands::capture_to(&ctx, &mut state, area, None, options).unwrap();
        }
    };
    look(&run_by_hand("", &["redis", "postgresql"]), Some("services"));
    println!("== one");
    look(&run_by_hand("", &["redis"]), Some("services"));
    println!("== none");
    look(&run_by_hand("", &[]), Some("services"));
    look(&run_by_hand("", &["redis"]), Some("dock"));
    let off = "[manage]\nservices = false\n";
    look(&run_by_hand(off, &["redis"]), Some("services"));
    look(&run_by_hand(REDIS, &["redis", "gh"]), Some("services"));
}

#[test]
fn services_that_run_without_a_list_are_counted_and_pointed_to() {
    let out = flat(&printed!("unseen_scenario"));
    let (two, rest) = out.split_once("== one").unwrap();
    let (one, none) = rest.split_once("== none").unwrap();
    let words =
        "2 services run on this Mac and are not in the repo; heimr services list shows them";
    assert_eq!(two.matches(words).count(), 3, "{two}");
    assert!(!two.contains("postgresql"), "{two}");
    let words = "1 service runs on this Mac and is not in the repo; heimr services list shows it";
    assert_eq!(one.matches(words).count(), 3, "{one}");
    assert!(!none.contains("not in the repo;"), "{none}");
    assert!(none.contains("service gh"), "{none}");
}

#[test]
fn first_load_scenario() {
    if !child() {
        return;
    }
    let sys = mac(BACKUP);
    let program = "/usr/local/bin/a-backup-with-a-rather-long-name-that-fills-the-whole-line";
    sys.add_file(Path::new(COPY), &job(LABEL, &[program, "x"]));
    let (ctx, mut state) = load(&sys);
    for area in [None, Some("services")] {
        println!("== plan");
        let options = commands::PlanOptions::default().all(true);
        commands::plan(&ctx, &mut state, area, None, options).unwrap();
    }
    println!("NOTE {}", note(&sys, "services/agent/com.example.backup"));
}

#[test]
fn the_first_load_of_an_agent_names_its_program() {
    let out = printed!("first_load_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let said = "heimr apply loads agent com.example.backup, which runs /usr/local/bin/a-backup-with-a-rather-long-name-that-fills-the-whole-line with 1 argument";
    assert_eq!(flat.matches(said).count(), 2, "{out}");
    let (_, note) = flat.split_once("NOTE ").unwrap();
    assert!(note.starts_with("runs /usr/local/bin"), "{note}");
}

#[test]
fn a_silent_homebrew_is_not_taken_for_a_missing_service() {
    let sys = mac("[packages]\nformulae = [\"redis\"]\n");
    sys.set_output(LIST, 1, "");
    let mut said = vec![add(&sys, "redis", None).unwrap_err()];
    for verb in [Verb::Stop, Verb::Restart] {
        said.push(run(&sys, verb, &["redis"]).unwrap_err());
    }
    for why in said {
        let why = format!("{why:#}");
        assert!(why.contains("did not report which services"), "{why}");
    }
    sys.without_tool("brew");
    let why = run(&sys, Verb::Stop, &["redis"]).unwrap_err();
    assert!(
        format!("{why:#}").contains("there is no service"),
        "{why:#}"
    );
}

#[test]
fn a_service_waits_for_a_formula_listed_under_its_other_name() {
    let sys =
        mac("[packages]\nformulae = [\"postgresql\"]\n\n[services]\nbrew = [\"postgresql@17\"]\n");
    sys.set_output(LIST, 0, "[]");
    let key = "services/brew/postgresql@17";
    assert_eq!(status(&sys, key), Status::Unreadable);
    let why = note(&sys, key);
    assert!(why.contains("under this name"), "{why}");
    let payload = serde_json::json!({
        "metadata": {"generated_at": 0},
        "formulae": {}, "casks": {},
        "formula_aliases": {"postgresql": "postgresql@17"}
    });
    let index = serde_json::json!({"payload": payload.to_string()}).to_string();
    let place = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";
    sys.add_file(Path::new(place), index.as_bytes());
    assert_eq!(status(&sys, key), Status::New);
    let why = note(&sys, key);
    assert!(
        why.contains("heimr apply packages postgresql does"),
        "{why}"
    );
}

#[test]
fn silent_list_scenario() {
    if !child() {
        return;
    }
    for config in ["", BACKUP] {
        let sys = mac(config);
        sys.add_file(Path::new(PLIST), &job(LABEL, &["/bin/ls"]));
        for json in [false, true] {
            println!("==");
            let (ctx, _) = load(&sys);
            sys.set_output(LIST, 1, "");
            assert_eq!(service_commands::list(&ctx, json).unwrap(), 0);
        }
        println!("==");
        let (ctx, _) = load(&sys);
        sys.set_output(LIST, 0, "[]");
        service_commands::list(&ctx, false).unwrap();
    }
}

#[test]
fn the_list_claims_nothing_about_running_services_when_homebrew_does_not_answer() {
    let out = rerun!("silent_list_scenario");
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said.matches("did not report which services").count(), 4);
    let shown = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = shown.split("==").skip(1).collect();
    for silent in [parts[0], parts[3]] {
        assert!(!silent.contains("none run"), "{silent}");
        assert!(!silent.contains("without being listed"), "{silent}");
    }
    assert!(parts[0].contains("No services are listed."), "{shown}");
    assert!(parts[1].trim().starts_with("[]"), "{shown}");
    assert!(parts[2].contains("none run"), "{shown}");
    assert!(parts[3].contains("1 service listed for this Mac."));
    assert!(parts[5].contains("0 running without being listed"));
}

const BY_ALIAS: &str = "[manage]\nfiles = false\nsudo = false\n\n[packages]\nformulae = [\"postgresql\"]\n\n[services]\nbrew = [\"postgresql@17\"]\n";

fn installs_postgresql(sys: &FakeSystem, found: &str) {
    sys.set_output(LIST, 0, "[]");
    sys.set_output(INFO, 0, info(&[]));
    sys.set_output("brew list --formula", 0, "");
    sys.set_output_prefix("brew bundle", 0, "");
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let call = changing(sys)
        .into_iter()
        .find(|c| c.starts_with("brew bundle"))
        .unwrap();
    let mut known: serde_json::Value = serde_json::from_str(&info(&["postgresql@17"])).unwrap();
    known["formulae"][0]["aliases"] = serde_json::json!(["postgresql"]);
    sys.set_output_after(&call, INFO, 0, known.to_string());
    sys.set_output_after(&call, LIST, 0, found);
}

#[test]
fn alias_run_scenario() {
    if !child() {
        return;
    }
    let ready = list(&[listed("postgresql@17", "none")]);
    for found in [ready.as_str(), "[]"] {
        let sys = mac(BY_ALIAS);
        println!("==");
        installs_postgresql(&sys, found);
        println!("==");
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(true).yes(true);
        commands::apply(&ctx, &mut state, None, None, options).unwrap();
        assert!(!sys.called("brew services start"), "{:?}", changing(&sys));
    }
}

#[test]
fn a_service_listed_under_an_alias_is_named_once_its_formula_is_there() {
    let out = printed!("alias_run_scenario");
    let parts: Vec<String> = out.split("==").skip(1).map(flat).collect();
    assert!(
        parts[1].contains("`heimr apply services postgresql@17` starts it now"),
        "{out}"
    );
    assert!(!parts[1].contains("is not installed"), "{out}");
    assert!(!parts[1].contains("left out"), "{out}");
    assert!(parts[3].contains("has no service"), "{out}");
    assert!(!parts[3].contains("starts it now"), "{out}");
}

#[test]
fn an_unknown_formula_may_be_another_name_when_there_is_no_index() {
    let sys = mac(BY_ALIAS);
    sys.set_output(LIST, 0, "[]");
    let why = note(&sys, "services/brew/postgresql@17");
    assert!(why.contains("unless it is another name"), "{why}");
    let sys = mac("[services]\nbrew = [\"postgresql@17\"]\n");
    sys.set_output(LIST, 0, "[]");
    let why = note(&sys, "services/brew/postgresql@17");
    assert!(why.ends_with("heimr add postgresql@17 does"), "{why}");
}
