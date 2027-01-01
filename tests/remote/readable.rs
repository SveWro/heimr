use super::control::{agent_report, air_answers, air_reports, ask, publishable, AIR, BASE};
use crate::support::{child, dict, int, load, printed, setup_as};
use heimr::agent::{self, Answer};
use heimr::fake::FakeSystem;
use heimr::fleet;
use heimr::fleet::machine_readable::as_json;
use heimr::fleet::report::{csv_cell, markdown_cell, report, Format};
use heimr::remote::{self, Memo};
use heimr::rollout::Rollout;
use serde_json::Value;

const FIELDS: [&str; 21] = [
    "apply",
    "capture",
    "commit",
    "conflict",
    "findings",
    "heimr",
    "here",
    "in_sync",
    "last_request",
    "machine",
    "macos",
    "mode",
    "new",
    "pending",
    "pending_more",
    "problem",
    "reported",
    "state",
    "unmanaged",
    "unread",
    "updates",
];

fn full(r: &mut agent::Report) {
    r.mode = Some("settings".into());
    r.version = "0.4.0".into();
    r.macos = Some("27.3".into());
    r.updates = Some(4);
    r.commit = Some("c0ffee".into());
    (r.in_sync, r.to_apply, r.new, r.conflicts) = (7, 3, 2, 1);
}

fn status_json(sys: &FakeSystem, only: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    as_json(&ctx, only, || fleet::status_pull(&ctx, &mut state, only)).unwrap()
}

fn parsed(out: &str) -> Vec<Value> {
    let start = out.find("<<<\n").unwrap() + 4;
    let end = out.find(">>>").unwrap();
    serde_json::from_str(&out[start..end]).unwrap_or_else(|e| panic!("{e}: {out}"))
}

fn shown_as_json(change: &dyn Fn(&mut agent::Report), only: Option<&str>) {
    let sys = air_reports(AIR, change);
    sys.set_output("sw_vers -productVersion", 0, "27.2\n");
    println!("<<<");
    let code = status_json(&sys, only);
    println!(">>>\nexit {code}");
}

#[test]
fn status_json_scenario() {
    if child() {
        shown_as_json(&full, None);
    }
}

#[test]
fn fleet_status_as_json_is_one_array_with_fixed_names() {
    let out = printed!("status_json_scenario");
    let rows = parsed(&out);
    assert!(out.contains("exit 0"), "{out}");
    let names: Vec<&str> = rows
        .iter()
        .map(|r| r["machine"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Air", "TestMac"]);
    for row in &rows {
        let mut keys: Vec<&String> = row.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, FIELDS);
    }
    let air = &rows[0];
    assert_eq!((&air["state"], &air["here"]), (&"ok".into(), &false.into()));
    for (field, value) in [
        ("in_sync", 7),
        ("apply", 3),
        ("new", 2),
        ("conflict", 1),
        ("updates", 4),
    ] {
        assert_eq!(air[field], value, "{field}");
    }
    assert_eq!(air["macos"], "27.3");
    assert_eq!(air["heimr"], "0.4.0");
    assert!(air["reported"].as_str().unwrap().ends_with('Z'), "{air}");
    assert_eq!(air["last_request"]["command"], "plan");
    assert_eq!(
        (&rows[1]["macos"], &rows[1]["here"]),
        (&"27.2".into(), &true.into())
    );
}

#[test]
fn troubled_status_json_scenario() {
    if !child() {
        return;
    }
    match std::env::var("CASE").unwrap().as_str() {
        "failed" => shown_as_json(
            &|r| {
                full(r);
                r.ok = false;
                r.why = Some("brew has been removed".into());
            },
            Some("Air"),
        ),
        "off" => shown_as_json(&|r| r.mode = Some("off".into()), Some("Air")),
        "stale" => shown_as_json(&|r| r.at -= 5 * 86_400, Some("Air")),
        _ => {
            let sys = setup_as("TestMac", AIR);
            println!("<<<");
            let code = status_json(&sys, Some("TestMac"));
            println!(">>>\nexit {code}");
        }
    }
}

fn case(name: &str) -> (Vec<Value>, String) {
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args(["readable::troubled_status_json_scenario", "--exact"])
        .args(["--nocapture", "--test-threads=1"])
        .env("CASE", name)
        .env(crate::support::CHILD, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (parsed(&text), text)
}

#[test]
fn trouble_is_named_in_the_json_and_the_exit_code_stays() {
    let (rows, out) = case("failed");
    assert_eq!(rows[0]["state"], "failed");
    assert_eq!(rows[0]["problem"], "brew has been removed");
    assert!(rows[0]["apply"].is_null(), "old numbers would mislead");
    assert!(out.contains("exit 1"), "{out}");
    let (rows, _) = case("off");
    assert_eq!(rows[0]["state"], "off");
    let (rows, out) = case("stale");
    assert_eq!(rows[0]["state"], "stale");
    assert!(out.contains("exit 1"), "{out}");
    let (rows, out) = case("here");
    assert_eq!((rows.len(), &rows[0]["here"]), (1, &true.into()));
    assert!(out.contains("exit 0"), "{out}");
}

const NEAR: &str = "[machine.TestMac]\n\n[machine.Air]\nssh = \"me@air\"\n\n[machine.Mini]\n";

#[test]
fn ssh_json_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", NEAR);
    let (ctx, mut state) = load(&sys);
    let there = fleet::remote_command(&ctx, "Air", "status --json");
    let call = format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes me@air -- {there}"
    );
    let rows = r#"[{"area":"dock","id":"dock/left","label":"left \u001b[31mside","status":"apply"},{"area":"dock","id":"dock/right","label":"right side","status":"in_sync"}]"#;
    sys.set_output(&call, 0, rows);
    println!("<<<");
    let code = as_json(&ctx, None, || {
        fleet::status_ssh(&ctx, &mut state, None, false, Rollout::default())
    });
    println!(">>>\nexit {}", code.unwrap());
}

#[test]
fn over_ssh_the_json_lists_what_waits_there() {
    let out = printed!("ssh_json_scenario");
    let rows = parsed(&out);
    let air = &rows[0];
    assert_eq!(
        (&air["machine"], &air["state"]),
        (&"Air".into(), &"ok".into())
    );
    assert_eq!((&air["apply"], &air["in_sync"]), (&1.into(), &1.into()));
    assert_eq!(air["pending"][0]["status"], "apply");
    assert_eq!(air["pending_more"], 0);
    let entry = air["pending"][0]["entry"].as_str().unwrap();
    assert!(entry.contains("side") && !entry.contains('\u{1b}'), "{air}");
    assert_eq!(rows[1]["machine"], "Mini");
    assert_eq!(rows[1]["state"], "not_asked");
    assert!(rows[1]["problem"].as_str().unwrap().contains("no ssh"));
}

#[test]
fn silent_ssh_json_scenario() {
    if !child() {
        return;
    }
    for (code, said) in [(127, ""), (255, ""), (0, "hello\n"), (3, "[]")] {
        let sys = setup_as("TestMac", NEAR);
        let (ctx, mut state) = load(&sys);
        sys.set_output_prefix("ssh ", code, said);
        println!("<<<");
        let ended = as_json(&ctx, Some("Air"), || {
            fleet::status_ssh(&ctx, &mut state, Some("Air"), true, Rollout::default())
        });
        println!(">>>\nexit {}", ended.unwrap());
    }
}

#[test]
fn a_mac_that_gave_no_answer_over_ssh_has_null_for_every_list() {
    let out = printed!("silent_ssh_json_scenario");
    let mut rest = out.as_str();
    for _ in 0..4 {
        let air = parsed(rest).remove(0);
        assert_eq!(air["state"], "no_answer", "{air}");
        for field in ["unread", "pending", "pending_more", "apply", "findings"] {
            assert!(air[field].is_null(), "{field}: {air}");
        }
        rest = rest.split_once(">>>\n").unwrap().1;
        assert!(rest.starts_with("exit 1"), "{rest}");
    }
}

#[test]
fn a_cell_cannot_break_out_of_a_markdown_table() {
    assert_eq!(markdown_cell("a|b\\|c"), "a\\|b\\\\\\|c");
    assert_eq!(markdown_cell("one\ntwo\r\n| three"), "one two \\| three");
    assert_eq!(markdown_cell("<b>&`x`"), "&lt;b&gt;&amp;\\`x\\`");
    assert_eq!(markdown_cell("[x](y) @team"), "\\[x\\](y) &#64;team");
    assert_eq!(markdown_cell("Büro Mac"), "Büro Mac");
    assert!(!markdown_cell("a\u{1b}[31mb").contains('\u{1b}'));
}

#[test]
fn a_cell_never_starts_a_formula_in_a_spreadsheet() {
    for start in ["=", "+", "-", "@", "\t=", " =", "＝", "\r="] {
        let cell = csv_cell(&format!("{start}cmd|' /C calc'!A0"));
        assert!(cell.starts_with("\"'"), "{start:?}: {cell}");
    }
    assert_eq!(csv_cell("a;=1+1"), "\"a;'=1+1\"");
    assert_eq!(csv_cell("a,\"b\""), "\"a,\"\"b\"\"\"");
    assert_eq!(csv_cell("two\nlines"), "two lines");
    assert_eq!(csv_cell("Büro-Mac"), "Büro-Mac");
    assert_eq!(csv_cell("27.3"), "27.3");
}

#[test]
fn report_scenario() {
    if !child() {
        return;
    }
    let sys = air_reports(AIR, &|r| {
        full(r);
        r.ok = false;
        r.why = Some("=HYPERLINK(\"http://x\")|\nnext".into());
    });
    sys.set_output("sw_vers -productVersion", 0, "27.2\n");
    let (ctx, mut state) = load(&sys);
    println!();
    for format in [Format::Markdown, Format::Csv] {
        println!("exit {}", report(&ctx, &mut state, None, format).unwrap());
    }
    let sys = air_reports(AIR, &|r| {
        full(r);
        r.answer = Some(Answer {
            command: "apply".into(),
            outcome: "refused".into(),
            reason: Some("no".into()),
            ..Default::default()
        });
    });
    let (ctx, mut state) = load(&sys);
    report(&ctx, &mut state, Some("Air"), Format::Csv).unwrap();
}

#[test]
fn a_fleet_report_holds_a_row_for_every_mac() {
    let out = printed!("report_scenario");
    let table: Vec<&str> = out.lines().filter(|l| l.starts_with('|')).collect();
    assert_eq!(table.len(), 4, "{out}");
    assert_eq!(
        table[0],
        "| Mac | heimr | Last report | macOS | To apply | New | Conflicts | Updates | Last error |"
    );
    for row in &table {
        let bars = row.replace("\\|", "").matches('|').count();
        assert_eq!(bars, 10, "{row}");
    }
    assert!(table[2].starts_with("| TestMac | "), "{out}");
    assert!(table[2].contains("| 27.2 |"), "{out}");
    assert!(table[3].contains("| 0.4.0 |") && table[3].contains("| 27.3 |"));
    assert!(table[3].contains("HYPERLINK"), "{out}");
    let csv = out.lines().find(|l| l.starts_with("Air,0.4.0,")).unwrap();
    assert!(
        csv.contains(",\"'=HYPERLINK(\"\"http://x\"\")| next\""),
        "{csv}"
    );
    assert!(out.contains(",27.3,3,2,1,4,apply refused: no\n"), "{out}");
}

#[test]
fn the_agent_reports_the_version_of_macos_and_no_updates_it_cannot_count() {
    let sys = setup_as("TestMac", BASE);
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    sys.set_output("sw_vers -productVersion", 0, "27.3\n");
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let r = agent_report(&sys);
    assert_eq!(r["macos"], "27.3", "{r}");
    assert!(r.get("updates").is_none(), "brew gave no answer: {r}");
    let both = r#"{"formulae":[{"name":"jq","full_name":"jq","versions":{"stable":"2.0"},"revision":0,"outdated":true,"pinned":false,"linked_keg":"1.0","installed":[{"version":"1.0","installed_on_request":true,"runtime_dependencies":[]}]},{"name":"yq","full_name":"yq","versions":{"stable":"2.0"},"revision":0,"outdated":true,"pinned":true,"linked_keg":"1.0","installed":[{"version":"1.0","installed_on_request":true,"runtime_dependencies":[]}]}],"casks":[]}"#;
    sys.set_output("brew info --json=v2 --installed", 0, both);
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output("sw_vers -productVersion", 1, "");
    let (ctx, mut state) = load(&sys);
    agent::run(&ctx, &mut state, true).unwrap();
    let r = agent_report(&sys);
    assert_eq!(r["updates"], 1, "a pinned one waits for nobody: {r}");
    assert!(r.get("macos").is_none(), "{r}");
}

fn sent_by_a_mac(entries: usize) -> agent::Report {
    let sys = setup_as("TestMac", BASE);
    publishable(&sys);
    let (ctx, _) = load(&sys);
    let named = |word: &str| (0..entries).map(|i| format!("{word}k{i}")).collect();
    let report = agent::Report {
        machine: "TestMac".into(),
        ok: true,
        unread: named(""),
        answer: Some(Answer {
            left: named("apply: "),
            lines: named("note: "),
            ..Default::default()
        }),
        ..Default::default()
    };
    remote::publish(&ctx, &report, &mut Memo::default());
    let body = sys.input_of("/usr/bin/ssh-keygen -Y sign -n heimr-report -f /remote-key");
    serde_json::from_slice(&body.unwrap()).unwrap()
}

#[test]
fn long_lists_json_scenario() {
    if !child() {
        return;
    }
    for (command, entries) in [("plan", 507), ("plan", 500), ("doctor", 507)] {
        let long = sent_by_a_mac(entries);
        let sys = air_answers(command, &|r| {
            let there = long.answer.clone().unwrap();
            let answer = r.answer.as_mut().unwrap();
            (answer.left, answer.lines) = (there.left, there.lines);
            r.unread = long.unread.clone();
        });
        let (ctx, mut state) = load(&sys);
        println!("<<<");
        let code = as_json(&ctx, Some("Air"), || {
            fleet::ask_pull(&ctx, &mut state, Some("Air"), ask(command), 20)
        });
        println!(">>>\nexit {}", code.unwrap());
    }
}

#[test]
fn a_list_cut_off_on_its_way_says_so_in_the_json() {
    let out = printed!("long_lists_json_scenario");
    let (first, rest) = out.split_once(">>>\n").unwrap();
    let (second, third) = rest.split_once(">>>\n").unwrap();
    let air = |text: &str| parsed(&format!("{text}>>>")).remove(0);
    let len = |v: &Value| v.as_array().unwrap().len();
    let cut = air(first);
    assert_eq!(
        (len(&cut["pending"]), &cut["pending_more"]),
        (500, &7.into())
    );
    assert_eq!(
        (len(&cut["unread"]), &cut["unread"][500]),
        (501, &"and 7 more".into())
    );
    let whole = air(second);
    assert_eq!(
        (len(&whole["pending"]), &whole["pending_more"]),
        (500, &0.into())
    );
    let checked = air(third);
    assert!(checked["pending_more"].is_null());
    assert_eq!(len(&checked["findings"]), 1002);
}
