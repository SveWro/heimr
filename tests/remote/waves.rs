use super::control::{
    air_reports, allows_dev, blob, fresh, git, grant, ground, no_branch, sendable, AT, BASE,
    PROBE_PRINT, TIP,
};
use crate::support::{child, load, printed, setup_as};
use heimr::agent::{self, Answer, LastRun};
use heimr::commands;
use heimr::fake::FakeSystem;
use heimr::fleet::waves::{self, divide, Book, Mac, Next, Plan, Terms, Turn, Way};
use heimr::remote::direct::Reply;
use heimr::remote::{self, Incoming, Mode, Request};
use heimr::system::System;
use std::path::Path;

const THREE: &str = "[machine.TestMac]\n\n[machine.Air]\n\n[machine.Mini]\n";
const SIGN: &str = "/usr/bin/ssh-keygen -Y sign -n heimr-request -f /Users/test/.ssh/control.pub";
const ELSEWHERE: &str = "4444444444444444444444444444444444444444";
const BOOK: &str = "/rollout.json";

type Case<'a> = (&'a dyn Fn(&mut Answer), &'a str);

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|m| m.to_string()).collect()
}

fn terms(way: Way) -> Terms {
    Terms {
        way,
        areas: Vec::new(),
        new: false,
        wait: 0,
        expires: 3600,
        parallel: 4,
        key: None,
    }
}

fn near(change: &dyn Fn(&mut agent::Report)) -> FakeSystem {
    let sys = air_reports(THREE, change);
    sendable(&sys);
    let trusted = format!("{{\"trusted\": {{\"Air\": \"{PROBE_PRINT}\", \"Mini\": \"x\"}}}}");
    sys.add_file(Path::new("/fleet.json"), trusted.as_bytes());
    sys.set_output(
        &git("commit-tree tttt --no-gpg-sign -m heimr: apply for Mini"),
        0,
        "cccc\n",
    );
    sys
}

fn asked(seq: u64) -> Mac {
    Mac {
        seq,
        digest: "d".into(),
        expires: agent::now() + 600,
        ..Mac::with(Turn::Asked, "")
    }
}

fn book(sys: &FakeSystem, air: Option<Mac>) {
    let (ctx, _) = load(sys);
    let waves = vec![names(&["Air"]), names(&["Mini"])];
    let mut book = Book::new(AT.into(), waves, terms(Way::Repository));
    book.macs.extend(air.map(|mac| ("Air".to_string(), mac)));
    book.save(&ctx).unwrap();
}

fn kept(sys: &FakeSystem) -> Book {
    let (ctx, _) = load(sys);
    Book::load(&ctx).unwrap().unwrap()
}

fn begin(sys: &FakeSystem, first: &str, yes: bool) -> i32 {
    let (ctx, _) = load(sys);
    let plan = Plan {
        first,
        wave: None,
        yes,
        again: "heimr fleet rollout start --first Air".into(),
    };
    waves::start(&ctx, None, &plan, terms(Way::Repository)).unwrap()
}

fn go_on(sys: &FakeSystem, next: Next) -> anyhow::Result<i32> {
    let (ctx, _) = load(sys);
    waves::go_on(&ctx, &next)
}

fn yes() -> Next {
    Next {
        yes: true,
        ..Default::default()
    }
}

fn skipping(list: &[&str]) -> Next {
    Next {
        skip: names(list),
        ..yes()
    }
}

fn sent(sys: &FakeSystem) -> Option<Request> {
    let bytes = sys.input_of(SIGN)?;
    Some(serde_json::from_slice(&bytes).unwrap())
}

fn applied(r: &mut agent::Report) {
    r.mode = Some("settings".into());
    r.answer = Some(Answer {
        seq: 9,
        command: "apply".into(),
        outcome: "done".into(),
        at: Some(AT.into()),
        digest: Some("d".into()),
        applied: vec!["dev.test a".into()],
        ..Default::default()
    });
}

#[test]
fn the_first_wave_is_a_number_or_names_and_the_rest_follows() {
    let config = "[machine.TestMac]\n\n[machine.\"2\"]\n\n[machine.Air]\n\n[machine.\"Büro Mac\"]\n\n[machine.Mini]\n\n[machine.Zoe]\nprofiles = [\"test\"]\n\n[profile.test]\n";
    let sys = setup_as("TestMac", config);
    let (ctx, _) = load(&sys);
    let all = names(&["Air", "Büro Mac", "Mini", "Zoe"]);
    let cut = |first: &str, wave| divide(&ctx, &all, first, wave);
    let waves = cut("1", None).unwrap();
    assert_eq!(
        waves,
        [names(&["Air"]), names(&["Büro Mac", "Mini", "Zoe"])]
    );
    let waves = cut("Zoe,Büro Mac", Some(1)).unwrap();
    assert_eq!(waves[1..], [names(&["Air"]), names(&["Mini"])]);
    assert_eq!(waves[0].len(), 2);
    assert_eq!(cut("@test", None).unwrap()[0], names(&["Zoe"]));
    assert_eq!(cut("99", Some(3)).unwrap(), vec![all.to_vec()]);
    for (first, why) in [
        ("0", "--first 0"),
        ("TestMac", "which is this Mac"),
        ("Nobody", "Nobody"),
    ] {
        let said = cut(first, None).unwrap_err();
        assert!(said.contains(why), "{first}: {said}");
    }
    let with_two = names(&["2", "Air", "Mini"]);
    let waves = divide(&ctx, &with_two, "2", None).unwrap();
    assert_eq!(waves[0], names(&["2"]), "a Mac with that name comes first");
    let less = divide(&ctx, &names(&["Air"]), "Mini", None).unwrap_err();
    assert!(less.contains("not among the Macs"), "{less}");
}

#[test]
fn a_rollout_asks_the_first_wave_only_and_notes_the_commit() {
    let sys = near(&applied);
    assert_eq!(begin(&sys, "Air", true), 0);
    let req = sent(&sys).expect("a request went out");
    assert_eq!(
        (req.command.as_str(), req.at.as_deref()),
        ("apply", Some(AT))
    );
    assert_eq!(req.machines, ["Air"]);
    let book = kept(&sys);
    assert_eq!((book.commit.as_str(), book.current), (AT, 0));
    let air = &book.macs["Air"];
    assert_eq!((air.turn, air.seq), (Turn::Asked, req.seq));
    assert_eq!(air.expires, req.expires);
    let (ctx, _) = load(&sys);
    let seen = remote::load_fleet(&ctx).seen["Air"];
    assert_eq!(air.reported, Some(seen));
    assert!(!book.macs.contains_key("Mini"));
    let writes = sys.calls().join("\n");
    assert!(!writes.contains("for Mini"), "{writes}");
}

#[test]
fn nothing_is_open_when_nobody_was_asked() {
    let sys = near(&|r| r.mode = Some("off".into()));
    assert_eq!(begin(&sys, "Air", true), 1);
    assert!(sent(&sys).is_none());
    assert!(!sys.exists(Path::new(BOOK)));
    let sys = near(&applied);
    sys.set_output(SIGN, 1, "");
    let (ctx, _) = load(&sys);
    let plan = Plan {
        first: "Air",
        wave: None,
        yes: true,
        again: String::new(),
    };
    assert!(waves::start(&ctx, None, &plan, terms(Way::Repository)).is_err());
    assert!(!sys.exists(Path::new(BOOK)));
}

#[test]
fn a_second_rollout_is_refused_while_one_is_open() {
    let sys = near(&|_| {});
    book(&sys, Some(asked(10)));
    let before = kept(&sys);
    assert_eq!(begin(&sys, "Mini", true), 1);
    assert_eq!(kept(&sys), before);
    assert!(sent(&sys).is_none());
    let (ctx, _) = load(&sys);
    assert_eq!(waves::stop(&ctx).unwrap(), 0);
    assert!(!kept(&sys).is_open());
    assert_eq!(begin(&sys, "Mini", true), 0);
    assert_eq!(sent(&sys).unwrap().machines, ["Mini"]);
}

#[test]
fn the_next_wave_gets_the_same_commit_after_every_mac_reported_success() {
    let sys = near(&applied);
    book(&sys, Some(asked(9)));
    assert_eq!(go_on(&sys, yes()).unwrap(), 0);
    let req = sent(&sys).expect("the second wave is asked");
    assert_eq!(
        (req.machines, req.at.as_deref()),
        (names(&["Mini"]), Some(AT))
    );
    let book = kept(&sys);
    assert_eq!((book.current, book.macs["Air"].turn), (1, Turn::Done));
}

#[test]
fn only_success_for_exactly_this_commit_and_request_counts() {
    let cases: [Case; 7] = [
        (
            &|a| a.at = Some(ELSEWHERE.into()),
            "answered for commit 4444444",
        ),
        (&|a| a.at = None, "names no commit"),
        (&|a| a.outcome = "failed".into(), "failed"),
        (&|a| a.outcome = "refused".into(), "refused"),
        (&|a| a.digest = Some("other".into()), "replaced"),
        (&|a| a.seq = 8, "no answer yet"),
        (&|a| a.waits = true, "no user was logged in"),
    ];
    for (change, why) in cases {
        let sys = near(&|r| {
            applied(r);
            change(r.answer.as_mut().unwrap());
        });
        book(&sys, Some(asked(9)));
        assert_eq!(go_on(&sys, yes()).unwrap(), 1, "{why}");
        assert!(sent(&sys).is_none(), "{why}");
        let book = kept(&sys);
        assert_eq!(book.current, 0, "{why}");
        let said = book.macs["Air"].text(agent::now());
        assert!(said.contains(why), "{why}: {said}");
    }
}

#[test]
fn an_expired_or_cut_off_request_counts_as_silent() {
    let late = Mac {
        expires: agent::now() - 1,
        ..asked(10)
    };
    for (mac, why) in [
        (late, "has expired"),
        (Mac::with(Turn::Asked, ""), "was cut off"),
        (Mac::with(Turn::NoRequest, "off"), "received no request"),
    ] {
        let sys = near(&|_| {});
        book(&sys, Some(mac));
        assert_eq!(go_on(&sys, yes()).unwrap(), 1, "{why}");
        assert!(sent(&sys).is_none(), "{why}");
        let said = kept(&sys).macs["Air"].text(agent::now());
        assert!(said.contains(why), "{why}: {said}");
        let (ctx, _) = load(&sys);
        assert_eq!(waves::status(&ctx).unwrap(), 1, "{why}");
    }
}

#[test]
fn skip_goes_past_a_silent_mac_and_names_only_macs_of_the_wave() {
    let sys = near(&|_| {});
    book(&sys, Some(asked(10)));
    let why = go_on(&sys, skipping(&["Mini"])).unwrap_err().to_string();
    assert!(why.contains("--skip Mini: wave 1 of 2 has Air"), "{why}");
    assert!(sent(&sys).is_none());
    assert_eq!(go_on(&sys, skipping(&["Air"])).unwrap(), 0);
    assert_eq!(sent(&sys).unwrap().machines, ["Mini"]);
    let book = kept(&sys);
    assert_eq!((book.current, book.macs["Air"].turn), (1, Turn::Skipped));
    assert_eq!(go_on(&sys, skipping(&["Mini"])).unwrap(), 0);
    assert!(!kept(&sys).is_open());
    assert_eq!(go_on(&sys, yes()).unwrap(), 0, "finished remains finished");
}

#[test]
fn retry_asks_the_same_wave_again() {
    let sys = near(&|r| {
        applied(r);
        r.answer.as_mut().unwrap().outcome = "failed".into();
    });
    book(&sys, Some(asked(9)));
    let next = Next {
        retry: true,
        ..yes()
    };
    assert_eq!(go_on(&sys, next).unwrap(), 0);
    let req = sent(&sys).unwrap();
    assert_eq!(
        (req.machines, req.at.as_deref()),
        (names(&["Air"]), Some(AT))
    );
    let book = kept(&sys);
    assert_eq!((book.current, book.macs["Air"].turn), (0, Turn::Asked));
    assert_eq!(book.macs["Air"].seq, req.seq);
}

#[test]
fn a_repository_that_moved_on_gets_no_further_wave() {
    let sys = near(&applied);
    book(&sys, Some(asked(9)));
    sys.set_output(&git("rev-parse @{u}"), 0, format!("{ELSEWHERE}\n"));
    assert_eq!(go_on(&sys, yes()).unwrap(), 1);
    assert!(sent(&sys).is_none());
    assert_eq!(kept(&sys).current, 0);
    sys.set_output(&git("rev-parse @{u}"), 0, format!("{AT}\n"));
    sys.set_output(&git("rev-parse HEAD"), 0, format!("{ELSEWHERE}\n"));
    assert_eq!(
        go_on(&sys, yes()).unwrap(),
        0,
        "commits only here do not matter"
    );
    assert_eq!(sent(&sys).unwrap().at.as_deref(), Some(AT));
}

#[test]
fn a_wave_waits_for_a_yes() {
    let sys = near(&applied);
    assert_eq!(begin(&sys, "Air", false), 2);
    assert!(!sys.exists(Path::new(BOOK)));
    book(&sys, Some(asked(9)));
    assert_eq!(go_on(&sys, Next::default()).unwrap(), 2);
    assert_eq!(kept(&sys).current, 0);
    sys.set_answers(&["n", "y"]);
    assert_eq!(go_on(&sys, Next::default()).unwrap(), 2);
    assert!(sent(&sys).is_none());
    assert_eq!(go_on(&sys, Next::default()).unwrap(), 0);
    assert_eq!(sys.questions()[0].matches("Continue with Mini?").count(), 1);
    assert!(sent(&sys).is_some());
}

#[test]
fn a_damaged_or_newer_note_of_a_rollout_is_left_alone() {
    let sys = near(&applied);
    book(&sys, Some(asked(9)));
    let good = sys.file_text(Path::new(BOOK)).unwrap();
    let newer = good.replacen("\"heimr\": 1", "\"heimr\": 2", 1);
    let past = good.replacen("\"current\": 0", "\"current\": 7", 1);
    let odd = good.replacen(AT, "main; rm", 1);
    let lost = good.replacen("\"Air\": {", "\"Else\": {", 1);
    for (text, why) in [
        ("{ half", "is damaged"),
        (newer.as_str(), "a newer heimr"),
        (past.as_str(), "is damaged"),
        (odd.as_str(), "is damaged"),
        (lost.as_str(), "is damaged"),
    ] {
        sys.add_file(Path::new(BOOK), text.as_bytes());
        let (ctx, _) = load(&sys);
        let plan = Plan {
            first: "1",
            wave: None,
            yes: true,
            again: String::new(),
        };
        for said in [
            waves::start(&ctx, None, &plan, terms(Way::Repository)),
            waves::go_on(&ctx, &yes()),
            waves::status(&ctx),
            waves::stop(&ctx),
        ] {
            let said = format!("{:#}", said.unwrap_err());
            assert!(said.contains(why), "{said}");
        }
        assert_eq!(sys.file_text(Path::new(BOOK)).unwrap(), text);
    }
    assert!(sent(&sys).is_none());
}

const SSH: &str = "[machine.TestMac]\n\n[machine.Air]\nssh = \"me@air\"\n\n[machine.Mini]\n";

fn answers_over_ssh(sys: &FakeSystem, code: i32, said: &str) {
    both_over_ssh(sys, code, (said, ""));
}

fn both_over_ssh(sys: &FakeSystem, code: i32, (stdout, stderr): (&str, &str)) {
    let (ctx, _) = load(sys);
    sys.set_output_prefix("ssh ", 0, "");
    let command = heimr::fleet::guarded_command(&ctx, "Air", "apply --yes", AT);
    let options = "-o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes";
    let call = format!("ssh {options} me@air -- {command}");
    sys.set_output_full(&call, code, stdout, stderr);
}

fn start_over_ssh(sys: &FakeSystem) -> i32 {
    let (ctx, _) = load(sys);
    let plan = Plan {
        first: "1",
        wave: None,
        yes: true,
        again: String::new(),
    };
    waves::start(&ctx, None, &plan, terms(Way::Ssh)).unwrap()
}

fn over_ssh(code: i32, said: &str) -> (Book, i32) {
    let sys = setup_as("TestMac", SSH);
    sendable(&sys);
    answers_over_ssh(&sys, code, said);
    let ended = start_over_ssh(&sys);
    (kept(&sys), ended)
}

#[test]
fn a_wave_over_ssh_counts_only_what_ran_at_the_commit() {
    for (exit, said) in [
        (0, "Applied 1 entry.\n"),
        (0, "Nothing to apply.\n"),
        (
            1,
            "Nothing to apply; 1 entry was left out, and the reason is above.\nthis was no run, nothing was recorded\n",
        ),
        (
            1,
            "Applied 2 entries. 1 entry is not readable and was left out.\n",
        ),
    ] {
        let (book, code) = over_ssh(exit, said);
        assert_eq!((book.macs["Air"].turn, code), (Turn::Done, 0), "{said}");
    }
    for (exit, said, why) in [
        (93, ELSEWHERE, "is at 4444444"),
        (93, "\u{1b}[31mhello", "no commit heimr can read"),
        (94, "", "uncommitted changes"),
        (1, "it broke\n", "failed"),
        (2, "2 entries wait for a decision\n", "wait for a decision"),
        (255, "", "may or may not have applied"),
        (
            1,
            "Nothing to apply; 1 entry is not readable.\n",
            "nothing applied, 1 entry is not readable",
        ),
        (
            1,
            "Nothing to apply; 1 entry is not readable and 2 more were left out, and the reasons are above.\n",
            "nothing applied, 1 entry is not readable and 2 more were left out; heimr status",
        ),
    ] {
        let (book, code) = over_ssh(exit, said);
        let air = &book.macs["Air"];
        assert_eq!((air.turn, code), (Turn::Failed, 1), "{exit}");
        assert!(air.said.contains(why), "{exit}: {}", air.said);
    }
}

#[test]
fn a_wave_over_ssh_names_what_still_differs() {
    let differs = |label: &str| {
        format!("FAIL  still differs: dock {label} (1 | 2)\nstill differs after heimr wrote it: {label}\n")
    };
    let one = differs("size");
    let two = differs("size") + &differs("side");
    let unread = "Applied 1 of 1.\nWARN  1 entry is not readable and was left out.\n";
    let before = "this commit was applied before, in run 700: 1\n";
    for (said, why) in [
        (
            one.clone(),
            "1 entry still differs after heimr wrote it: size",
        ),
        (
            two,
            "2 entries still differ after heimr wrote them: size, side",
        ),
        (
            one.clone() + unread,
            "1 entry still differs after heimr wrote it: size",
        ),
        (
            before.to_string() + &one,
            "1 entry still differs after heimr wrote it: size",
        ),
    ] {
        let (book, code) = over_ssh(1, &said);
        let air = &book.macs["Air"];
        assert_eq!((air.turn, code), (Turn::Failed, 1), "{said}");
        assert_eq!(air.said, format!("failed: {why}"), "{said}");
    }
}

#[test]
fn a_wave_over_ssh_hears_what_was_taken_back_or_applied_before() {
    let none = "this was no run, nothing was recorded\n";
    let taken = "taken back here with heimr undo and left alone: Dock size\n";
    let before = "this commit was applied before, in run 700: 2\n";
    let waits = "\nNothing applied; 1 entry is new or in conflict and waits for a decision.\n";
    let idle = "\nNothing to apply.\n";
    let unread = "\nNothing to apply; 1 entry is not readable.\n";
    let undone = "taken back there with heimr undo: Dock size";
    for (exit, said, turn, why) in [
        (
            0,
            [taken, idle],
            Turn::Failed,
            format!("nothing applied, 1 left there; {undone}"),
        ),
        (2, [taken, waits], Turn::Failed, undone.into()),
        (1, [taken, unread], Turn::Failed, undone.into()),
        (
            0,
            [&format!("{before}{taken}"), idle],
            Turn::Failed,
            undone.into(),
        ),
        (
            0,
            [before, idle],
            Turn::Done,
            "applied 2 in an earlier run".into(),
        ),
        (
            2,
            [before, waits],
            Turn::Done,
            "in an earlier run, and other entries wait".into(),
        ),
        (
            1,
            [before, unread],
            Turn::Done,
            "in an earlier run, 1 entry is not readable".into(),
        ),
        (1, [before, "it broke\n"], Turn::Failed, "failed".into()),
        (2, ["", waits], Turn::Failed, "wait for a decision".into()),
    ] {
        let (book, code) = over_ssh(exit, &(said.concat() + none));
        let air = &book.macs["Air"];
        assert_eq!(air.turn, turn, "{said:?}: {}", air.said);
        assert_eq!(code, i32::from(turn == Turn::Failed), "{said:?}");
        assert!(air.said.contains(&why), "{said:?}: {}", air.said);
        let named = if turn == Turn::Done {
            vec![700]
        } else {
            vec![]
        };
        assert_eq!(air.earlier, named, "{said:?}");
    }
    let applied = format!("{before}this was run 720\nApplied 1 entry.\n");
    let (book, _) = over_ssh(0, &applied);
    let air = &book.macs["Air"];
    assert_eq!((air.said.as_str(), air.run), ("applied", Some(720)));
    assert_eq!(air.earlier, [700]);
}

#[test]
fn the_guard_runs_heimr_only_in_a_clean_repository_at_the_commit() {
    let dir = std::env::temp_dir().join(format!("heimr-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |text: &str| {
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", text])
            .current_dir(&dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap().trim().to_string();
        (out.status.code().unwrap(), said)
    };
    let made = run("git init -q . && git -c user.name=T -c user.email=t@example.invalid commit -q --allow-empty -m one && git rev-parse HEAD");
    let head = made.1;
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let guarded = |at: &str| {
        let whole = heimr::fleet::guarded_command(&ctx, "Air", "apply", at);
        let from = whole.find("at=$(").unwrap();
        let to = whole.find("heimr --repo").unwrap();
        run(&format!("repo=.; {}echo ran", &whole[from..to]))
    };
    assert_eq!(guarded(&head), (0, "ran".into()));
    assert_eq!(guarded(AT), (93, head.clone()));
    std::fs::write(dir.join(".DS_Store"), "x").unwrap();
    assert_eq!(guarded(&head), (0, "ran".into()));
    std::fs::write(dir.join("new file"), "x").unwrap();
    assert_eq!(guarded(&head), (94, String::new()));
    run(
        "git add 'new file' && git -c user.name=T -c user.email=t@example.invalid commit -q -m two",
    );
    let head = run("git rev-parse HEAD").1;
    assert_eq!(guarded(&head), (0, "ran".into()));
    std::fs::write(dir.join("new file"), "y").unwrap();
    assert_eq!(guarded(&head), (94, String::new()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rollout_texts_scenario() {
    if !child() {
        return;
    }
    let sys = near(&|r| {
        applied(r);
        let a = r.answer.as_mut().unwrap();
        a.outcome = "failed".into();
        a.reason = Some("no\u{1b}[2J disk\nMini done".into());
    });
    book(&sys, Some(asked(9)));
    let (ctx, _) = load(&sys);
    println!("\nstatus {}", waves::status(&ctx).unwrap());
    println!("continue {}", go_on(&sys, yes()).unwrap());
    println!("again {}", begin(&sys, "1", true));
    println!("skip {}", go_on(&sys, skipping(&["Air"])).unwrap());
    println!("stop {}", waves::stop(&ctx).unwrap());
    println!("status {}", waves::status(&ctx).unwrap());
    let sys = near(&applied);
    println!("asks {}", begin(&sys, "Air", false));
}

#[test]
fn a_rollout_says_where_it_stands_and_how_to_go_on() {
    let out = printed!("rollout_texts_scenario");
    for said in [
        "status 1",
        "did not report success, so the rollout remains there.",
        "heimr fleet rollout continue --retry",
        "heimr fleet rollout continue --skip Air",
        "continue 1",
        "No rollout started",
        "again 1",
        "skip 0",
        "stopping withdraws no request, so Mini may still apply this commit",
        "The rollout was stopped",
        "every wave receives commit 2222222, by signed requests through the repository",
        "heimr fleet rollout start --first Air --yes",
        "asks 2",
    ] {
        assert!(out.contains(said), "{said}\n---\n{out}");
    }
    assert!(!out.contains('\u{1b}'), "{out:?}");
    assert!(!out.lines().any(|l| l.starts_with("Mini done")), "{out}");
}

#[test]
fn an_answer_says_when_settings_wait_for_a_login() {
    let answered = |away: bool, areas: &[&str]| {
        let sys = setup_as("TestMac", BASE);
        sys.set_output(&git("rev-parse HEAD"), 0, format!("{AT}\n"));
        let (mut ctx, mut state) = load(&sys);
        ctx.no_session = away;
        let mut req: Request = serde_json::from_slice(&fresh("apply", 20, Some(AT))).unwrap();
        req.areas = names(areas);
        let incoming = Incoming::Accepted {
            req,
            signer: "probe@test".into(),
            digest: "d".into(),
        };
        let (grant, policy) = (grant("manage"), allows_dev());
        let ground = ground(&policy, true);
        let terms = remote::Terms::new(Mode::Manage, &grant, &ground);
        remote::answer(&ctx, &mut state, incoming, terms)
    };
    assert!(answered(true, &[]).waits);
    assert!(answered(true, &["defaults"]).waits);
    assert!(!answered(true, &["packages"]).waits);
    assert!(!answered(false, &[]).waits);
}

fn applied_run(run: Option<u64>) -> Mac {
    Mac {
        run,
        seq: 9,
        ..Mac::with(Turn::Done, "applied 1")
    }
}

fn took_back(run: u64) -> impl Fn(&mut agent::Report) {
    move |r| {
        applied(r);
        r.undo = Some(LastRun {
            taken: [(run, 1)].into(),
            ..Default::default()
        });
    }
}

#[test]
fn a_commit_a_mac_took_back_goes_no_further() {
    let sys = near(&took_back(700));
    book(&sys, Some(applied_run(Some(700))));
    let (ctx, _) = load(&sys);
    assert_eq!(waves::status(&ctx).unwrap(), 1);
    for retry in [false, true] {
        let next = Next { retry, ..yes() };
        assert_eq!(go_on(&sys, next).unwrap(), 1, "{retry}");
    }
    assert!(sent(&sys).is_none());
    let air = kept(&sys).macs.remove("Air").unwrap();
    assert_eq!(air.turn, Turn::TakenBack);
    assert_eq!(air.text(agent::now()), "applied 1, reverted since");
    assert_eq!(go_on(&sys, skipping(&["Air"])).unwrap(), 0);
    assert_eq!(sent(&sys).unwrap().machines, ["Mini"]);
    assert_eq!(waves::status(&ctx).unwrap(), 0);
    assert_eq!(kept(&sys).macs["Air"].turn, Turn::Skipped);
}

#[test]
fn an_undo_of_another_run_leaves_the_rollout_alone() {
    for (mac, taken) in [(Some(700), 699), (None, 700)] {
        let sys = near(&took_back(taken));
        book(&sys, Some(applied_run(mac)));
        assert_eq!(go_on(&sys, yes()).unwrap(), 0, "{mac:?}");
        assert_eq!(sent(&sys).unwrap().machines, ["Mini"]);
    }
}

#[test]
fn a_mac_that_stopped_reporting_holds_the_rollout_up_only_after_an_undo_of_its_run() {
    for (undone, turn) in [
        (Some(700), Turn::TakenBack),
        (Some(699), Turn::Done),
        (None, Turn::Done),
    ] {
        let sys = near(&|r| {
            r.mode = Some("off".into());
            r.undo = undone.map(|run| LastRun {
                taken: [(run, 1)].into(),
                ..Default::default()
            });
        });
        book(&sys, Some(applied_run(Some(700))));
        let held = i32::from(turn == Turn::TakenBack);
        assert_eq!(go_on(&sys, yes()).unwrap(), held, "{undone:?}");
        assert_eq!(sent(&sys).is_none(), held == 1, "{undone:?}");
        assert_eq!(kept(&sys).macs["Air"].turn, turn, "{undone:?}");
        if held == 1 {
            assert_eq!(go_on(&sys, skipping(&["Air"])).unwrap(), 0);
            assert_eq!(sent(&sys).unwrap().machines, ["Mini"]);
        }
    }
}

#[test]
fn a_mac_that_answers_is_remembered_with_the_run_it_recorded() {
    let sys = near(&|r| {
        applied(r);
        r.answer.as_mut().unwrap().run = Some(700);
    });
    book(&sys, Some(asked(9)));
    assert_eq!(go_on(&sys, yes()).unwrap(), 0);
    assert_eq!(kept(&sys).macs["Air"].run, Some(700));
}

#[test]
fn the_runs_of_an_earlier_request_count_like_the_one_of_this_answer() {
    let conflict = "changed on this Mac too: Dock size";
    let undone = "taken back there with heimr undo: Dock size";
    for (earlier, left, turn, said) in [
        (
            &[(700, 2)][..],
            &[][..],
            Turn::Done,
            "applied 2 in an earlier run",
        ),
        (
            &[(700, 2), (650, 1)],
            &[conflict],
            Turn::Done,
            "applied 3 in an earlier run, 1 left there",
        ),
        (&[(700, 0)], &[], Turn::Done, "nothing to apply"),
        (&[(700, 0)], &[conflict], Turn::Failed, conflict),
        (&[(700, 2)], &[undone], Turn::Failed, undone),
        (&[], &[undone], Turn::Failed, undone),
    ] {
        let sys = near(&|r| {
            applied(r);
            let answer = r.answer.as_mut().unwrap();
            answer.applied.clear();
            answer.earlier = earlier.iter().copied().collect();
            answer.left = names(left);
        });
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        let code = i32::from(turn == Turn::Failed);
        assert_eq!(waves::status(&ctx).unwrap(), code, "{said}");
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, turn, "{}", air.said);
        assert!(air.said.ends_with(said), "{}", air.said);
        if turn == Turn::Done {
            let named: Vec<u64> = air.earlier.clone();
            assert_eq!(named.len(), earlier.len());
            assert!(earlier.iter().all(|(run, _)| named.contains(run)));
        }
    }
}

#[test]
fn an_undo_of_a_run_named_as_earlier_stops_the_rollout() {
    let mac = || Mac {
        earlier: vec![650, 700],
        ..applied_run(Some(720))
    };
    for (undone, turn) in [
        (650, Turn::TakenBack),
        (700, Turn::TakenBack),
        (720, Turn::TakenBack),
        (701, Turn::Done),
    ] {
        let sys = near(&took_back(undone));
        book(&sys, Some(mac()));
        let (ctx, _) = load(&sys);
        waves::status(&ctx).unwrap();
        assert_eq!(kept(&sys).macs["Air"].turn, turn, "{undone}");
        let sys = setup_as("TestMac", SSH);
        sendable(&sys);
        book(&sys, Some(mac()));
        let said = format!("this was run {undone}\nTook back 1 of 1 change.\n");
        undo_over_ssh(&sys, 0, &said);
        assert_eq!(kept(&sys).macs["Air"].turn, turn, "{undone}");
    }
}

#[test]
fn a_mac_of_an_earlier_wave_holds_the_rollout_up_too() {
    let sys = near(&took_back(700));
    let (ctx, _) = load(&sys);
    let waves = vec![names(&["Air"]), names(&["Mini"])];
    let mut second = Book::new(AT.into(), waves, terms(Way::Repository));
    second.current = 1;
    let mini = Mac::with(Turn::Failed, "failed");
    second.macs = [
        ("Air".to_string(), applied_run(Some(700))),
        ("Mini".to_string(), mini),
    ]
    .into();
    second.save(&ctx).unwrap();
    assert_eq!(waves::status(&ctx).unwrap(), 1);
    assert_eq!(kept(&sys).waiting_for(), ["Air", "Mini"]);
    assert_eq!(go_on(&sys, skipping(&["Mini"])).unwrap(), 1);
    assert!(kept(&sys).is_open());
    assert_eq!(go_on(&sys, skipping(&["Air"])).unwrap(), 0);
    assert!(!kept(&sys).is_open());
}

#[test]
fn a_finished_or_stopped_rollout_does_not_open_again() {
    for stopped in [None, Some(5)] {
        let sys = near(&took_back(700));
        let (ctx, _) = load(&sys);
        let mut over = Book::new(AT.into(), vec![names(&["Air"])], terms(Way::Repository));
        over.macs.insert("Air".into(), applied_run(Some(700)));
        over.stopped = stopped;
        over.save(&ctx).unwrap();
        assert_eq!(waves::status(&ctx).unwrap(), 0);
        assert_eq!(kept(&sys), over);
    }
}

#[test]
fn a_wave_over_ssh_stops_only_for_an_undo_of_its_own_run() {
    let mac = |named: bool, no_run| Mac {
        run: named.then_some(0),
        no_run,
        ..Mac::with(Turn::Done, "applied")
    };
    let (own, other, before) = (10, 80_000, -10_i64);
    for (mac, undone, ends) in [
        (mac(true, false), own, (Turn::TakenBack, false)),
        (mac(true, false), other, (Turn::Done, false)),
        (mac(false, true), other, (Turn::Done, false)),
        (mac(false, false), other, (Turn::TakenBack, true)),
        (mac(false, false), before, (Turn::Done, false)),
    ] {
        let started = agent::now() - 100;
        let at = |after: i64| started.saturating_add_signed(after);
        let sys = near(&took_back(at(undone)));
        let (ctx, _) = load(&sys);
        let waves = vec![names(&["Air"]), names(&["Mini"])];
        let mut open = Book::new(AT.into(), waves, terms(Way::Ssh));
        open.started = started;
        let mac = Mac {
            run: mac.run.map(|_| at(own)),
            ..mac
        };
        open.macs.insert("Air".into(), mac.clone());
        open.save(&ctx).unwrap();
        let code = i32::from(ends.0 == Turn::TakenBack);
        assert_eq!(waves::status(&ctx).unwrap(), code, "{mac:?} {undone}");
        let air = &kept(&sys).macs["Air"];
        assert_eq!((air.turn, air.unsure), ends, "{mac:?} {undone}");
    }
}

#[test]
fn a_wave_over_ssh_remembers_the_run_the_mac_names() {
    for (said, run, no_run) in [
        ("this was run 700\nApplied 1 of 1.\n", Some(700), false),
        (
            "Nothing to apply.\nthis was no run, nothing was recorded\n",
            None,
            true,
        ),
        ("Applied 1 of 1.\n", None, false),
        ("this was run x\nApplied 1 of 1.\n", None, false),
    ] {
        let (book, code) = over_ssh(0, said);
        let air = &book.macs["Air"];
        assert_eq!((air.turn, code), (Turn::Done, 0), "{said}");
        assert_eq!((air.run, air.no_run), (run, no_run), "{said}");
    }
}

#[test]
fn a_second_try_over_ssh_keeps_the_run_of_the_first_one() {
    let nothing = "Nothing to apply.\nthis was no run, nothing was recorded\n";
    for (first, run, no_run) in [
        ("this was run 700\nApplied 1 of 2.\n", Some(700), false),
        ("it broke\n", None, false),
    ] {
        let sys = setup_as("TestMac", SSH);
        sendable(&sys);
        answers_over_ssh(&sys, 1, first);
        start_over_ssh(&sys);
        assert_eq!(kept(&sys).macs["Air"].turn, Turn::Failed);
        answers_over_ssh(&sys, 0, nothing);
        let next = Next {
            retry: true,
            ..yes()
        };
        assert_eq!(go_on(&sys, next).unwrap(), 0);
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!((air.turn, air.run), (Turn::Done, run), "{first}");
        assert_eq!(air.no_run, no_run, "{first}");
    }
}

fn undo_over_ssh(sys: &FakeSystem, code: i32, said: &str) {
    let (ctx, _) = load(sys);
    sys.set_output_prefix("ssh ", 0, "");
    let command = heimr::fleet::remote_command(&ctx, "Air", "undo --yes");
    let options = "-o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes";
    sys.set_output(&format!("ssh {options} me@air -- {command}"), code, said);
    let rollout = heimr::rollout::Rollout::default();
    heimr::fleet::undo::over_ssh(&ctx, Some("Air"), (false, true), rollout).unwrap();
}

#[test]
fn lines_read_from_a_mac_with_0_4_0_keep_their_wording() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for (file, line) in [
        ("commands/undo.rs", "\"Took back \""),
        ("journal.rs", "\"this commit was applied before, in run \""),
        (
            "journal.rs",
            "\"taken back here with heimr undo and left alone: \"",
        ),
        ("remote.rs", "\"held for a person at this Mac\""),
        ("remote.rs", "\"new, fleet apply --new takes it\""),
        ("remote.rs", "\"taken back there with heimr undo\""),
        ("remote.rs", "\"nothing to take back\""),
        (
            "agent.rs",
            "\"nobody is logged in at the screen, so settings, services, default apps, the Dock, the menu bar and the wallpaper wait for the next login\"",
        ),
        (
            "agent.rs",
            "\"heimr cannot tell there where a value it filled in is, because its notes about them are damaged or missing; `heimr check` on that Mac names the way\"",
        ),
    ] {
        let text = std::fs::read_to_string(src.join(file)).unwrap();
        assert!(text.contains(line), "{file}: {line}");
    }
}

#[test]
fn an_undo_over_ssh_is_noted_in_the_open_rollout() {
    let (back, done) = (Turn::TakenBack, Turn::Done);
    let took = "Took back 2 of 2 changes.\n";
    for (code, said, turn, unsure) in [
        (0, format!("this was run 700\n{took}"), back, false),
        (0, format!("this was run 800\n{took}"), done, false),
        (0, took.to_string(), back, true),
        (
            1,
            "this was run 700\nit broke\nTook back 1 of 2 changes.\n".into(),
            back,
            false,
        ),
        (
            1,
            "this was run 700\nTook back 0 of 2 changes.\n".into(),
            done,
            false,
        ),
        (
            1,
            "Nothing undone; 2 changes are left out.\n".into(),
            done,
            false,
        ),
        (0, "Nothing to undo.\n".into(), done, false),
        (2, "error: unrecognized subcommand\n".into(), done, false),
        (127, String::new(), done, false),
        (1, "it broke\n".into(), back, true),
        (1, "this was run 700\nit broke\n".into(), back, true),
        (1, "this was run 800\nit broke\n".into(), done, false),
        (255, String::new(), back, true),
    ] {
        let sys = setup_as("TestMac", SSH);
        sendable(&sys);
        book(&sys, Some(applied_run(Some(700))));
        undo_over_ssh(&sys, code, &said);
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!((air.turn, air.unsure), (turn, unsure), "{code} {said}");
        let doubtful = air.text(1).contains("may have been reverted");
        assert_eq!(doubtful, unsure, "{}", air.text(1));
    }
}

#[test]
fn a_mac_that_applied_nothing_and_left_entries_holds_the_wave_up() {
    let left = |applied: &[&str], left: &[&str]| {
        near(&move |r| {
            self::applied(r);
            let answer = r.answer.as_mut().unwrap();
            answer.applied = names(applied);
            answer.left = names(left);
        })
    };
    let conflict = "changed on this Mac too: Dock size";
    let login = "needs administrator rights: Computer name";
    for (applied, stays, turn) in [
        (&[][..], &[conflict][..], Turn::Failed),
        (&[], &[login, conflict], Turn::Failed),
        (
            &[],
            &["new, fleet apply --new takes it: Dock size"],
            Turn::Failed,
        ),
        (&[], &["not readable on this Mac: Dock size"], Turn::Failed),
        (
            &[],
            &["needs a commit signed by a key this Mac allows: Dock size"],
            Turn::Failed,
        ),
        (
            &[],
            &[login, "packages is not allowed here: wget"],
            Turn::Failed,
        ),
        (
            &[],
            &["held for a person at this Mac: desktop picture"],
            Turn::Failed,
        ),
        (
            &[],
            &["it belongs to a service, and services are not allowed here: ~/Library/LaunchAgents/a.plist"],
            Turn::Failed,
        ),
        (&[], &[login], Turn::Done),
        (&[], &[login, "and 3 more"], Turn::Failed),
        (&["Dock size"], &["packages is not allowed here: wget"], Turn::Done),
        (
            &[],
            &["a profile for managed Macs sets it: Time zone"],
            Turn::Done,
        ),
        (&["Dock size"], &[conflict], Turn::Done),
        (&[], &[], Turn::Done),
    ] {
        let sys = left(applied, stays);
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        let code = waves::status(&ctx).unwrap();
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, turn, "{stays:?}: {}", air.said);
        assert_eq!(code, i32::from(turn == Turn::Failed), "{stays:?}");
        if turn == Turn::Failed {
            let why = stays.last().unwrap().replace(
                "new, fleet apply --new takes it",
                "new, only a rollout started with --new takes it",
            );
            assert!(air.said.contains(&why), "{}", air.said);
            assert_eq!(go_on(&sys, yes()).unwrap(), 1);
        }
    }
}

#[test]
fn entries_of_areas_nobody_asked_for_do_not_hold_a_wave_up() {
    let wget = "packages is not allowed here: wget";
    let size = "dock is not allowed here: Dock size";
    for (left, turn, said) in [
        (&[wget][..], Turn::Done, "nothing to apply, 1 left there"),
        (
            &[wget, size],
            Turn::Failed,
            "nothing applied, 1 left there; dock is not allowed here: Dock size",
        ),
        (
            &[wget, "and 3 more"],
            Turn::Failed,
            "nothing applied, 3 left there; heimr status on that Mac shows the reason",
        ),
    ] {
        let sys = near(&|r| {
            applied(r);
            let answer = r.answer.as_mut().unwrap();
            answer.applied.clear();
            answer.left = names(left);
        });
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        let mut open = kept(&sys);
        open.terms.areas = names(&["dock"]);
        open.save(&ctx).unwrap();
        let code = waves::status(&ctx).unwrap();
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!((air.turn, air.said.as_str()), (turn, said));
        assert_eq!(code, i32::from(turn == Turn::Failed), "{said}");
    }
}

#[test]
fn a_mac_that_applied_nothing_is_kept_with_the_names_of_what_it_left() {
    let back = |label: &str| format!("taken back there with heimr undo: {label}");
    let conflict = |label: &str| format!("changed on this Mac too: {label}");
    let new = "new, fleet apply --new takes it: k".to_string();
    let root = "needs administrator rights: Computer name".to_string();
    let undone = "nothing applied, 2 left there; taken back there with heimr undo: a, b";
    let many: Vec<String> = ["a", "b", "c", "d", "e", "f"].map(back).into();
    let cut = "6 left there; taken back there with heimr undo: a, b, c, d, e and 1 more";
    let more = |list: &[String]| [list, &["and 7 more".to_string()]].concat();
    for (left, why) in [
        (vec![back("a"), back("b")], undone),
        (
            vec![root, back("a"), conflict("b"), new, back("c")],
            "5 left there; taken back there with heimr undo: a, c; changed on this Mac too: b; new, only a rollout started with --new takes it: k; needs administrator rights: Computer name",
        ),
        (many.clone(), cut),
        (
            more(&many),
            "13 left there; taken back there with heimr undo: a, b, c, d, e and 8 more",
        ),
        (
            more(&many[..2]),
            "9 left there; taken back there with heimr undo: a, b and 7 more",
        ),
    ] {
        let sys = near(&|r| {
            applied(r);
            let answer = r.answer.as_mut().unwrap();
            answer.applied = Vec::new();
            answer.left = left.clone();
        });
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        assert_eq!(waves::status(&ctx).unwrap(), 1);
        let said = kept(&sys).macs["Air"].said.clone();
        assert!(said.ends_with(why), "{said}");
    }
    let lines =
        ["a", "b"].map(|l| format!("taken back here with heimr undo and left alone: {l}\n"));
    let (book, _) = over_ssh(0, &(lines.concat() + "\nNothing to apply.\n"));
    assert_eq!(book.macs["Air"].said, undone);
}

#[test]
fn taken_back_texts_scenario() {
    if !child() {
        return;
    }
    let sys = near(&took_back(700));
    book(&sys, Some(applied_run(Some(700))));
    let (ctx, _) = load(&sys);
    println!("\nstatus {}", waves::status(&ctx).unwrap());
    println!("continue {}", go_on(&sys, yes()).unwrap());
    let sys = setup_as("TestMac", SSH);
    sendable(&sys);
    book(&sys, Some(applied_run(Some(700))));
    undo_over_ssh(&sys, 0, "this was run 700\nTook back 2 of 2 changes.\n");
}

#[test]
fn a_rollout_names_the_mac_that_took_the_commit_back() {
    let out = printed!("taken_back_texts_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let held = "Air reverted commit 2222222, so the rollout remains at wave 1 of 2.";
    assert_eq!(flat.matches(held).count(), 2, "{out}");
    for said in [
        "applied 1, reverted since",
        "status 1",
        "continue 1",
        "(\"heimr fleet rollout stop\" ends it, so that another commit can go out)",
        "(\"heimr fleet rollout continue --skip Air\" continues without them)",
        "Air applied commit 2222222 in the open rollout, which does not continue once that is reverted; heimr fleet rollout stop ends it",
    ] {
        assert!(flat.contains(said), "{said}\n---\n{out}");
    }
    assert!(!flat.contains("--retry"), "{out}");
}

const NEAR: &str =
    "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n";

fn direct_wave(said: Option<(i32, &str)>) -> (FakeSystem, Mac) {
    let sys = setup_as("TestMac", NEAR);
    sendable(&sys);
    sys.add_file(Path::new("/direct-key"), b"PRIVATE");
    let (code, text) = said.unwrap_or((0, ""));
    sys.set_output_prefix("ssh ", code, text);
    let (ctx, _) = load(&sys);
    if said.is_none() {
        let plan = |first| Plan {
            first,
            wave: None,
            yes: true,
            again: String::new(),
        };
        let by_direct = Terms {
            wait: 120,
            ..terms(Way::Direct)
        };
        waves::start(&ctx, None, &plan("B"), by_direct).unwrap();
        let call = sys.calls().into_iter().find(|c| c.starts_with("ssh "));
        sys.hang(&call.unwrap());
        sys.remove(Path::new(BOOK)).unwrap();
    }
    let plan = Plan {
        first: "B",
        wave: None,
        yes: true,
        again: String::new(),
    };
    let by_direct = Terms {
        wait: 120,
        ..terms(Way::Direct)
    };
    assert_eq!(waves::start(&ctx, None, &plan, by_direct).unwrap(), 1);
    let mac = kept(&sys).macs.remove("B").unwrap();
    (sys, mac)
}

#[test]
fn a_direct_request_that_reached_nobody_is_not_waited_for() {
    let busy = "{\"heimr\":1,\"refused\":\"another direct request is running there\"}\n";
    let greeted = format!("Welcome\n\n{busy}");
    for (said, why) in [
        ((255, ""), "unreachable"),
        ((127, "welcome\n"), "gave no answer heimr understands"),
        (
            (1, busy),
            "refused: another direct request is running there",
        ),
        (
            (1, &greeted),
            "refused: another direct request is running there",
        ),
    ] {
        let (sys, mac) = direct_wave(Some(said));
        assert_eq!(mac.turn, Turn::Failed, "{said:?}");
        assert!(mac.said.contains(why), "{said:?}: {}", mac.said);
        let (ctx, _) = load(&sys);
        assert_eq!(waves::status(&ctx).unwrap(), 1, "{said:?}");
    }
}

#[test]
fn a_direct_request_that_was_taken_may_still_be_answered() {
    let late = Reply::Unanswered("its agent gave no answer within 1 h".into()).to_text();
    let newer = "{\"heimr\":2,\"report\":\"{}\",\"signature\":\"\"}\n";
    let odd = "{\"heimr\":1,\"report\":\"{}\",\"signature\":\"\"}\n";
    for said in [
        None,
        Some((255, "\n\n")),
        Some((1, late.as_str())),
        Some((0, odd)),
        Some((0, newer)),
    ] {
        let (sys, mac) = direct_wave(said);
        assert_eq!(mac.turn, Turn::Asked, "{said:?}");
        assert!(mac.may_still_run(agent::now()), "{said:?}");
        let (ctx, _) = load(&sys);
        assert_eq!(waves::status(&ctx).unwrap(), 0, "{said:?}");
    }
}

#[test]
fn a_wave_over_ssh_says_what_a_person_there_has_to_do() {
    let system = "system settings need root; run `heimr apply system --all` in a terminal\n";
    let asks = format!(
        "browser: left out; {}\n\n[x] Applied 1 of 2, 1 skipped or failed.\n",
        heimr::areas::default_apps::OVER_SSH
    );
    let login = format!(
        "headless: left out; {}\n\n[x] Applied 0 of 1, 1 skipped or failed.\n",
        heimr::areas::headless::ASKS_FOR_A_PASSWORD
    );
    let login_before_040 = "headless: headless auto_login asks for the password of that account and needs a terminal; run heimr apply headless in one, or heimr fleet apply --ssh --sudo each --yes, which opens a terminal session on every Mac\n\n[x] Applied 0 of 1, 1 skipped or failed.\n";
    for (said, why) in [
        (
            login_before_040,
            "a user has to run heimr apply headless --all in a terminal at the screen of that Mac",
        ),
        (
            system,
            "heimr fleet apply --machines Air --ssh --sudo each --yes gives them",
        ),
        (
            &format!("{login}{system}"),
            "heimr fleet apply --machines Air --ssh --sudo each --yes gives them",
        ),
        (
            &login,
            "a user has to run heimr apply headless --all in a terminal at the screen of that Mac",
        ),
        (
            &asks,
            "a user has to run heimr apply default_apps at that Mac",
        ),
    ] {
        let (book, code) = over_ssh(1, said);
        let air = &book.macs["Air"];
        assert_eq!((air.turn, code), (Turn::Failed, 1), "{said}");
        assert!(air.said.contains(why), "{}", air.said);
    }
}

#[test]
fn only_an_automatic_login_left_scenario() {
    if !child() {
        return;
    }
    let there = setup_as(
        "Air",
        "[machine.Air]\n\n[headless]\nauto_login = \"admin\"\n",
    );
    let (ctx, state) = load(&there);
    let rows = commands::collect(&ctx, &state, Some("headless"), None).unwrap();
    let done = heimr::areas::headless::apply_entries(&ctx, &[&rows[0].entry]).unwrap();
    over_ssh(1, &format!("{}\n", done.notes.join("\n")));
}

#[test]
fn a_wave_over_ssh_asks_for_no_rights_when_only_an_automatic_login_is_left() {
    let out = printed!("only_an_automatic_login_left_scenario");
    assert!(
        out.contains("in a terminal at the screen of that Mac"),
        "{out}"
    );
    assert!(!out.contains("--sudo"), "{out}");
}

#[test]
fn a_wave_over_ssh_names_every_reason_a_mac_was_left_unfinished_for() {
    let asks = format!(
        "browser: left out; {}\n",
        heimr::areas::default_apps::OVER_SSH
    );
    let login = format!("{}\n", heimr::areas::headless::ASKS_FOR_A_PASSWORD);
    let system = "system settings need root; run `heimr apply system --all` in a terminal\n";
    let done = |n: usize| format!("\n[x] Applied 1 of 9, {n} skipped or failed.\n");
    let (for_login, for_app, for_rights) = (
        "automatic login asks for the password",
        "a user has to run heimr apply default_apps at that Mac",
        "some changes there need administrator rights",
    );
    let one = "; 1 other entry could not be applied there either, and heimr status on that Mac shows the reason";
    let two =
        "; 2 other entries could not be applied there either, and heimr status on that Mac shows the reason";
    let differs = "[x] still differs: defaults dev.test a (1 on this Mac, 2 in the repo)\n";
    let broke = "[x] dock: could not write the Dock\n    the disk is full\n";
    let also = "; apply also failed there: dock: could not write the Dock; the disk is full";
    for (stdout, stderr, reasons, last) in [
        (
            format!("{login}{}", done(1)),
            "",
            &[for_login][..],
            "outside tmux",
        ),
        (format!("{login}{}", done(2)), "", &[for_login], one),
        (format!("{asks}{}", done(3)), "", &[for_app], two),
        (
            format!("{asks}{asks}{}", done(2)),
            "",
            &[for_app],
            "at that Mac",
        ),
        (
            format!("{asks}{login}{}", done(2)),
            "",
            &[for_login, for_app],
            "at that Mac",
        ),
        (format!("{asks}{differs}{}", done(1)), "", &[for_app], one),
        (format!("{asks}{}", done(2)), broke, &[for_app], also),
        (
            format!("{login}{system}{}", done(4)),
            "",
            &[for_rights, for_login],
            "outside tmux",
        ),
    ] {
        let sys = setup_as("TestMac", SSH);
        sendable(&sys);
        both_over_ssh(&sys, 1, (&stdout, stderr));
        assert_eq!(start_over_ssh(&sys), 1);
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, Turn::Failed);
        for why in reasons {
            assert!(air.said.contains(why), "{why}: {}", air.said);
        }
        assert!(air.said.ends_with(last), "{last}: {}", air.said);
        assert!(!air.said.contains("dev.test"), "{}", air.said);
    }
}

fn without_gone(air: Mac, waves: &[&[&str]], current: usize) -> FakeSystem {
    let sys = near(&applied);
    let (ctx, _) = load(&sys);
    let waves = waves.iter().map(|w| names(w)).collect();
    let mut book = Book::new(AT.into(), waves, terms(Way::Repository));
    book.current = current;
    book.macs.insert("Air".into(), air);
    if current > 0 {
        book.macs.insert("Gone".into(), asked(9));
    }
    book.save(&ctx).unwrap();
    waves::take_out(&ctx, "Gone").unwrap();
    sys
}

#[test]
fn emptied_wave_scenario() {
    if !child() {
        return;
    }
    let done = Mac::with(Turn::Done, "applied 1");
    let sys = without_gone(done, &[&["Air"], &["Gone"], &["Mini"]], 1);
    let (ctx, _) = load(&sys);
    println!("exit {}", waves::status(&ctx).unwrap());
    heimr::ui::flush_hints();
}

#[test]
fn an_emptied_wave_is_not_called_gone_through() {
    let out = printed!("emptied_wave_scenario");
    assert!(out.contains("No Mac is left in wave 2 of 3."), "{out}");
    assert!(!out.contains("was completed"), "{out}");
    assert!(out.contains("asks Mini"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn a_wave_whose_macs_all_left_the_fleet_is_passed_over() {
    let done = || Mac::with(Turn::Done, "applied 1");
    let three: &[&[&str]] = &[&["Air"], &["Gone"], &["Mini"]];
    for (air, current) in [(asked(9), 0), (done(), 0), (done(), 1)] {
        let sys = without_gone(air, three, current);
        assert_eq!(go_on(&sys, yes()).unwrap(), 0);
        let req = sent(&sys).expect("the wave after the empty one is asked");
        assert_eq!(req.machines, ["Mini"]);
        assert_eq!(kept(&sys).current, 2);
    }
    let sys = without_gone(done(), three, 1);
    let why = go_on(&sys, skipping(&["Mini"])).unwrap_err().to_string();
    assert!(why.contains("no Mac is left in wave 2 of 3"), "{why}");
    let sys = without_gone(done(), &[&["Air"], &["Gone"]], 0);
    assert!(!kept(&sys).is_open(), "no user is left to ask");
    let sys = without_gone(asked(9), &[&["Air"], &["Gone"]], 0);
    assert!(kept(&sys).is_open());
    assert_eq!(go_on(&sys, yes()).unwrap(), 0);
    assert!(!kept(&sys).is_open() && sent(&sys).is_none());
}

#[test]
fn a_wave_over_ssh_says_how_many_entries_stayed_behind() {
    let said = "this was run 720\nentries this run left out: 2\nApplied 1 of 1.\n";
    let (book, code) = over_ssh(0, said);
    let air = &book.macs["Air"];
    assert_eq!((air.turn, code), (Turn::Done, 0));
    assert_eq!(air.said, "applied, 2 left there");
}

#[test]
fn left_there_scenario() {
    if child() {
        over_ssh(0, "entries this run left out: 2\nApplied 1 of 1.\n");
    }
}

#[test]
fn entries_that_stayed_behind_are_named_before_the_next_wave() {
    let out = printed!("left_there_scenario");
    assert!(out.contains("Air  2 left there; heimr status"), "{out}");
    assert!(!out.contains("entries this run left out"), "{out}");
}

#[test]
fn a_mac_that_answered_a_newer_request_is_not_waited_for() {
    for (seq, turn) in [(8, Turn::Asked), (10, Turn::Failed)] {
        let sys = near(&|r| {
            applied(r);
            r.answer.as_mut().unwrap().seq = seq;
        });
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        let code = waves::status(&ctx).unwrap();
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, turn, "{}", air.said);
        assert_eq!(code, i32::from(turn == Turn::Failed));
        assert_eq!(air.said.contains("a newer request"), code == 1);
    }
}

#[test]
fn a_refused_request_ends_a_wait_only_when_its_number_was_used_up() {
    type Change = fn(&mut agent::Report);
    let cases: [(&str, Change, Turn); 9] = [
        ("a number not used up", |r| r.taken = Some(8), Turn::Asked),
        ("a Mac that names no number", |_| {}, Turn::Asked),
        (
            "the same number without a signature",
            |r| {
                r.taken = Some(8);
                r.answer.as_mut().unwrap().seq = 9;
            },
            Turn::Asked,
        ),
        ("a number used up", |r| r.taken = Some(99), Turn::Failed),
        (
            "a newer request before it",
            |r| r.taken = Some(10),
            Turn::Failed,
        ),
        (
            "an answer that came before it",
            |r| {
                applied(r);
                r.counted = r.answer.take();
                r.answer = Some(turned_away());
                r.taken = Some(9);
            },
            Turn::Done,
        ),
        (
            "another request with its number, taken before it",
            |r| {
                r.counted = r.answer.clone();
                r.counted.as_mut().unwrap().seq = 9;
                r.taken = Some(9);
            },
            Turn::Failed,
        ),
        (
            "a refusal with its number before it",
            |r| {
                r.counted = r.answer.clone();
                r.counted.as_mut().unwrap().seq = 9;
                r.taken = Some(8);
            },
            Turn::Asked,
        ),
        (
            "the same request once more",
            |r| {
                applied(r);
                r.counted = r.answer.clone();
                r.answer.as_mut().unwrap().outcome = "refused".into();
                r.taken = Some(9);
            },
            Turn::Done,
        ),
    ];
    for (name, change, turn) in cases {
        let sys = near(&|r| {
            r.mode = Some("settings".into());
            r.answer = Some(turned_away());
            change(r);
        });
        book(&sys, Some(asked(9)));
        let (ctx, _) = load(&sys);
        waves::status(&ctx).unwrap();
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, turn, "{name}: {}", air.said);
    }
}

const OURS: &[u8] = b"ours";
const OTHER: &[u8] = b"other";
const EARLIER: &[u8] = b"earlier";

struct Lies<'a> {
    read: &'a [u8],
    there: Option<&'a [u8]>,
    way: Way,
    taken: Option<u64>,
}

const REPLACED: Lies = Lies {
    read: OTHER,
    there: Some(OTHER),
    way: Way::Repository,
    taken: Some(8),
};

fn status_when(lies: &Lies, seq: u64) -> (Mac, i32) {
    let sys = near(&|r| {
        r.mode = Some("settings".into());
        r.answer = Some(Answer {
            seq,
            digest: Some(remote::digest(&[lies.read])),
            ..turned_away()
        });
        r.taken = lies.taken;
        r.settled = r.taken.map(|_| remote::digest(&[lies.read]));
    });
    match lies.there {
        Some(bytes) => blob(&sys, TIP, "requests/Air.json", bytes),
        None => no_branch(&sys, "requests"),
    }
    let mine = Mac {
        digest: remote::digest(&[OURS]),
        ..asked(9)
    };
    let (ctx, _) = load(&sys);
    let waves = vec![names(&["Air"]), names(&["Mini"])];
    let mut book = Book::new(AT.into(), waves, terms(lies.way));
    book.macs.insert("Air".into(), mine);
    book.save(&ctx).unwrap();
    let code = waves::status(&ctx).unwrap();
    (kept(&sys).macs["Air"].clone(), code)
}

#[test]
fn a_request_a_mac_can_no_longer_read_is_not_waited_for() {
    let unsure = "it may have run before that";
    for (seq, taken, why) in [
        (99, Some(8), "that Mac did not run this one"),
        (9, Some(8), "that Mac did not run this one"),
        (99, None, unsure),
        (99, Some(0), unsure),
        (99, Some(9), unsure),
    ] {
        let lies = Lies { taken, ..REPLACED };
        let (air, code) = status_when(&lies, seq);
        assert_eq!((air.turn, code), (Turn::Failed, 1), "{seq} {}", air.said);
        assert!(air.said.contains(why), "{}", air.said);
    }
}

#[test]
fn a_request_a_mac_can_still_read_is_waited_for() {
    let still_there = Lies {
        there: Some(OURS),
        ..REPLACED
    };
    let refused_before = Lies {
        read: EARLIER,
        ..REPLACED
    };
    let nobody_knows = Lies {
        there: None,
        ..REPLACED
    };
    let over_ssh = Lies {
        way: Way::Direct,
        ..REPLACED
    };
    for (name, lies) in [
        ("still there", still_there),
        ("replaced, and not looked at since", refused_before),
        ("nobody knows", nobody_knows),
        ("sent over SSH", over_ssh),
    ] {
        let (air, code) = status_when(&lies, 99);
        assert_eq!((air.turn, code), (Turn::Asked, 0), "{name}: {}", air.said);
    }
}

fn read_the_other_one(at: u64, before: Option<Answer>) -> FakeSystem {
    let sys = near(&|r| {
        r.at = at;
        r.mode = Some("settings".into());
        r.answer = Some(Answer {
            digest: Some(remote::digest(&[OTHER])),
            ..turned_away()
        });
        r.taken = Some(before.as_ref().map_or(8, |a| a.seq));
        r.counted = before.clone();
        r.settled = Some(remote::digest(&[OTHER]));
    });
    blob(&sys, TIP, "requests/Air.json", OTHER);
    sys
}

#[test]
fn a_report_from_before_the_request_does_not_say_what_became_of_it() {
    let status = |sys: &FakeSystem| {
        let (ctx, _) = load(sys);
        let code = waves::status(&ctx).unwrap();
        (kept(sys).macs["Air"].clone(), code)
    };
    let done = Answer {
        seq: 9,
        command: "apply".into(),
        outcome: "done".into(),
        at: Some(AT.into()),
        digest: Some(remote::digest(&[OURS])),
        applied: vec!["dev.test a".into()],
        ..Default::default()
    };
    for hours in [0, 5] {
        let earlier = agent::now() - 60 - hours * 3600;
        let sys = read_the_other_one(earlier, None);
        let mine = Mac {
            digest: remote::digest(&[OURS]),
            reported: Some(earlier),
            ..asked(9)
        };
        book(&sys, Some(mine));
        let (air, code) = status(&sys);
        assert_eq!((air.turn, code), (Turn::Asked, 0), "{}", air.said);
        for (answer, turn) in [(Some(done.clone()), Turn::Done), (None, Turn::Failed)] {
            let later = read_the_other_one(earlier + 1, answer);
            let noted = sys.read(Path::new(BOOK)).unwrap().unwrap();
            later.add_file(Path::new(BOOK), &noted);
            let (air, _) = status(&later);
            assert_eq!(air.turn, turn, "{hours}: {}", air.said);
        }
    }
}

#[test]
fn a_higher_number_used_before_the_request_was_sent_does_not_overtake_it() {
    let earlier = agent::now() - 60;
    for (at, turn, code) in [(earlier, Turn::Asked, 0), (earlier + 1, Turn::Failed, 1)] {
        let sys = near(&|r| {
            r.at = at;
            r.mode = Some("settings".into());
            r.taken = Some(20);
            r.settled = Some(remote::digest(&[OTHER]));
            r.answer = None;
        });
        blob(&sys, TIP, "requests/Air.json", OURS);
        let mine = Mac {
            digest: remote::digest(&[OURS]),
            reported: Some(earlier),
            ..asked(9)
        };
        book(&sys, Some(mine));
        let (ctx, _) = load(&sys);
        assert_eq!(waves::status(&ctx).unwrap(), code);
        let air = kept(&sys).macs["Air"].clone();
        assert_eq!(air.turn, turn, "{}", air.said);
        let newer = air.said.contains("it has answered a newer request since");
        assert_eq!(newer, turn == Turn::Failed, "{}", air.said);
    }
}

fn turned_away() -> Answer {
    Answer {
        seq: 99,
        outcome: "refused".into(),
        digest: Some("other".into()),
        ..Default::default()
    }
}

#[test]
fn a_key_named_from_the_current_folder_is_kept_by_its_full_path() {
    let here = std::env::current_dir().unwrap().join("control");
    let here = here.to_string_lossy().into_owned();
    let named_like_a_key = here.replace("/control", "/ssh-control");
    for (given, kept_as) in [
        ("control", here.as_str()),
        ("ssh-control", named_like_a_key.as_str()),
        ("~/.ssh/control", "~/.ssh/control"),
        ("ssh-ed25519 AAAA", "ssh-ed25519 AAAA"),
    ] {
        let sys = setup_as("TestMac", SSH);
        sendable(&sys);
        answers_over_ssh(&sys, 1, "it broke\n");
        sys.add_file(Path::new(&named_like_a_key), b"key");
        let (ctx, _) = load(&sys);
        let plan = Plan {
            first: "1",
            wave: None,
            yes: true,
            again: String::new(),
        };
        let with_key = Terms {
            key: Some(given.into()),
            ..terms(Way::Ssh)
        };
        waves::start(&ctx, None, &plan, with_key).unwrap();
        assert_eq!(kept(&sys).terms.key.as_deref(), Some(kept_as));
        let sys = near(&applied);
        sys.add_file(Path::new(&named_like_a_key), b"key");
        book(&sys, Some(asked(10)));
        let next = Next {
            key: Some(given.into()),
            ..yes()
        };
        assert_eq!(go_on(&sys, next).unwrap(), 1);
        assert_eq!(kept(&sys).terms.key.as_deref(), Some(kept_as));
    }
}
