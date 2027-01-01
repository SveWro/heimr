use crate::support::{load, setup_as};
use heimr::agent;
use heimr::commands::UpgradeOptions;
use heimr::fleet;
use heimr::rollout::{by_turns, run, Halt, Rollout};
use heimr::system::System;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn rollout(parallel: usize, canary: usize, max_failures: Option<usize>) -> Rollout {
    Rollout {
        parallel,
        canary,
        max_failures,
    }
}

fn shown_in_order(
    jobs: &[u64],
    plan: Rollout,
    fail: &[u64],
) -> (Vec<usize>, Vec<Option<u64>>, Option<Halt>) {
    let mut shown = Vec::new();
    let work = |ms: &u64| {
        std::thread::sleep(Duration::from_millis(*ms));
        *ms
    };
    let failed = |ms: &u64| fail.contains(ms);
    let finished = run(jobs, plan, &work, &failed, &mut |i, _| shown.push(i));
    (shown, finished.results, finished.halted)
}

#[test]
fn answers_are_shown_in_the_order_of_the_machines() {
    let jobs = [60, 40, 20, 1];
    let (shown, results, halted) = shown_in_order(&jobs, rollout(4, 0, None), &[]);
    assert_eq!(shown, [0, 1, 2, 3]);
    assert_eq!(results, jobs.map(Some));
    assert_eq!(halted, None);
}

#[test]
fn no_more_machines_run_at_once_than_asked_for() {
    for (parallel, expected) in [(0, 1), (1, 1), (3, 3), (8, 6)] {
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let jobs = [0u8; 6];
        let work = |_: &u8| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            running.fetch_sub(1, Ordering::SeqCst);
        };
        let finished = run(
            &jobs,
            rollout(parallel, 0, None),
            &work,
            &|_| false,
            &mut |_, _| {},
        );
        assert!(finished.results.iter().all(Option::is_some));
        assert_eq!(most.load(Ordering::SeqCst), expected, "parallel {parallel}");
    }
}

#[test]
fn a_failing_canary_keeps_the_others_from_starting() {
    let (shown, results, halted) = shown_in_order(&[1, 2, 3, 4], rollout(4, 2, None), &[2]);
    assert_eq!(shown, [0, 1]);
    assert_eq!(results, [Some(1), Some(2), None, None]);
    assert_eq!(halted, Some(Halt::Canary));

    let (shown, results, halted) = shown_in_order(&[1, 2, 3, 4], rollout(4, 2, None), &[3]);
    assert_eq!(shown, [0, 1, 2, 3], "after a good canary everything runs");
    assert!(results.iter().all(Option::is_some));
    assert_eq!(halted, None);

    let (_, results, halted) = shown_in_order(&[1, 2], rollout(4, 5, None), &[]);
    assert_eq!(
        results,
        [Some(1), Some(2)],
        "a canary larger than the fleet covers every machine"
    );
    assert_eq!(halted, None);
}

#[test]
fn the_rollout_stops_starting_machines_after_enough_failures() {
    let jobs = [1, 2, 3, 4, 5];
    let (shown, results, halted) = shown_in_order(&jobs, rollout(1, 0, Some(2)), &[2, 3]);
    assert_eq!(shown, [0, 1, 2]);
    assert_eq!(results, [Some(1), Some(2), Some(3), None, None]);
    assert_eq!(halted, Some(Halt::Failures(2)));

    let (_, results, halted) = shown_in_order(&jobs, rollout(1, 0, Some(3)), &[2, 3]);
    assert!(results.iter().all(Option::is_some));
    assert_eq!(halted, None, "two failures remain under a limit of three");

    let (_, results, halted) = shown_in_order(&jobs, rollout(1, 0, None), &[1, 2, 3, 4, 5]);
    assert!(
        results.iter().all(Option::is_some),
        "without a limit every machine runs"
    );
    assert_eq!(halted, None);
}

fn turns(count: usize, plan: Rollout, fail: &[usize]) -> (Vec<Vec<usize>>, Option<Halt>) {
    let mut taken = Vec::new();
    let halted = by_turns(count, plan, &mut |turn| {
        let failures = turn.clone().filter(|i| fail.contains(i)).count();
        taken.push(turn.collect());
        Some(failures)
    });
    (taken, halted)
}

#[test]
fn a_turn_holds_only_machines_nothing_can_hold_back_any_more() {
    let all = |plan| turns(5, plan, &[]).0;
    assert_eq!(all(rollout(2, 0, None)), [vec![0, 1, 2, 3, 4]]);
    assert_eq!(all(rollout(2, 2, None)), [vec![0, 1], vec![2, 3, 4]]);
    assert_eq!(all(rollout(2, 9, None)), [vec![0, 1, 2, 3, 4]]);
    assert_eq!(
        all(rollout(2, 1, Some(1))),
        [vec![0], vec![1, 2], vec![3, 4]]
    );
    assert_eq!(all(rollout(0, 0, Some(1))).len(), 5);
    assert!(turns(0, rollout(4, 1, Some(1)), &[]).0.is_empty());

    let (taken, halted) = turns(5, rollout(2, 1, None), &[0]);
    assert_eq!((taken.len(), halted), (1, Some(Halt::Canary)));
    let (taken, halted) = turns(5, rollout(1, 3, Some(1)), &[0]);
    assert_eq!((taken.len(), halted), (1, Some(Halt::Canary)));
    let (taken, halted) = turns(5, rollout(2, 0, Some(2)), &[0, 2]);
    assert_eq!((taken.len(), halted), (2, Some(Halt::Failures(2))));
    let halted = by_turns(5, rollout(2, 1, None), &mut |_| None);
    assert_eq!(halted, None, "a turn that could not go ends it");
}

const THREE: &str = "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n\n[machine.D]\nssh = \"me@d\"\n";

fn ssh(ctx: &heimr::ctx::Ctx, machine: &str, target: &str, args: &str) -> String {
    format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {target} -- {}",
        fleet::remote_command(ctx, machine, args)
    )
}

#[test]
fn a_canary_that_fails_over_ssh_leaves_the_other_macs_alone() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "apply --yes"),
        1,
        "applying\n",
        "FAIL brew has been removed\n",
    );
    for (m, t) in [("C", "me@c"), ("D", "me@d")] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), 0, "Applied 1 change.\n");
    }
    let code =
        fleet::apply_with(&ctx, None, true, rollout(4, 1, None), &fleet::Root::Plain).unwrap();
    assert_eq!(code, 1);
    assert!(sys.called(&ssh(&ctx, "B", "me@b", "apply --yes")));
    assert!(
        !sys.called(&ssh(&ctx, "C", "me@c", "apply --yes")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(&ssh(&ctx, "D", "me@d", "apply --yes")));
    let log = sys
        .file_text(&fleet::log_path(&ctx, "B"))
        .expect("the whole answer of B is kept");
    assert!(log.contains("exit 1"), "{log}");
    assert!(log.contains("FAIL brew has been removed"), "{log}");
    assert!(log.contains("ssh me@b -- heimr apply --yes"), "{log}");
    assert!(log.ends_with('\n'));
    assert_eq!(
        fleet::log_path(&ctx, "B"),
        agent::log_dir(&ctx).join("fleet/repo/B.log")
    );

    let code =
        fleet::apply_with(&ctx, None, true, rollout(4, 0, None), &fleet::Root::Plain).unwrap();
    assert_eq!(code, 1, "without a canary C and D run, and B still fails");
    assert!(sys.called(&ssh(&ctx, "C", "me@c", "apply --yes")));
    assert!(sys.called(&ssh(&ctx, "D", "me@d", "apply --yes")));
}

#[test]
fn an_unreadable_file_beside_a_change_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("B", THREE);
    for (name, mac) in [(".foorc", "x=2\n"), (".zshrc", "x=2\n")] {
        let path = std::path::Path::new("/repo/files/home").join(name);
        sys.add_file(&path, b"x=1\n");
        let path = std::path::Path::new("/Users/test").join(name);
        sys.add_file(&path, mac.as_bytes());
    }
    sys.set_unreadable(std::path::Path::new("/Users/test/.foorc"));
    let (ctx, mut state) = load(&sys);
    let options = heimr::commands::ApplyOptions::default().all(true).yes(true);
    for _ in 0..2 {
        println!("<<<");
        let code = heimr::commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap();
        println!(">>>");
        assert_eq!(code, 1);
    }
}

const LEFT_OUT: &str = "1 entry is not readable and was left out.\n";

fn with_answer_of_b(root: &fleet::Root, code: i32, said: &str) -> (i32, bool) {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    sys.set_output(&ssh(&ctx, "B", "me@b", "apply --yes"), code, said);
    for (m, t) in [("C", "me@c"), ("D", "me@d")] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), 0, "Applied 1 of 1.\n");
    }
    let code = fleet::apply_with(&ctx, None, true, rollout(4, 1, Some(1)), root).unwrap();
    (code, sys.called(&ssh(&ctx, "C", "me@c", "apply --yes")))
}

#[test]
fn entries_a_mac_cannot_read_do_not_stop_the_rollout_over_ssh() {
    let real = crate::support::printed!("an_unreadable_file_beside_a_change_scenario");
    let mut answers: Vec<String> = real
        .split("<<<\n")
        .skip(1)
        .map(|part| part.split(">>>").next().unwrap().to_string())
        .collect();
    assert_eq!(answers.len(), 2, "{real}");
    assert!(answers[0].contains("Applied 1 of 1."), "{real}");
    assert!(answers[1].contains("Nothing to apply; 1 entry"), "{real}");
    answers.push(format!("[ok] Applied 2 of 2.\n\n{LEFT_OUT}"));
    answers.push("Applied 1 of 1.\n\n2 entries are not readable and were left out.\n".into());
    for said in &answers {
        assert_eq!(
            with_answer_of_b(&fleet::Root::Plain, 1, said),
            (0, true),
            "{said}"
        );
    }
}

#[test]
fn a_failure_beside_unreadable_entries_still_stops_the_rollout_over_ssh() {
    let unread = "packages could not be read before this run and was left out.\n";
    for said in [
        format!("× Applied 1 of 1.\n\n{LEFT_OUT}"),
        format!("[x] Applied 0 of 1, 1 skipped or failed.\n\n{LEFT_OUT}"),
        format!("✓ Applied 1 of 1.\n\n{LEFT_OUT}\n{unread}"),
        LEFT_OUT.to_string(),
        "✓ Applied 1 of 1.\n".to_string(),
    ] {
        assert_eq!(
            with_answer_of_b(&fleet::Root::Plain, 1, &said),
            (1, false),
            "{said}"
        );
    }
    let said = format!("✓ Applied 1 of 1.\n\n{LEFT_OUT}");
    assert_eq!(
        with_answer_of_b(&fleet::Root::Plain, 255, &said),
        (1, false)
    );
}

fn left_alone_there() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let one = "1 entry was left out, and the reason is above.\n";
    let more = "Nothing to apply; 2 entries were left out, and the reasons are above.\n";
    let done = "✓ Applied 3 of 3.\n";
    for (m, t, code, said) in [
        ("B", "me@b", 1, format!("✓ Applied 1 of 1.\n\n{one}")),
        ("C", "me@c", 1, more.to_string()),
        ("D", "me@d", 0, done.to_string()),
    ] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), code, said);
    }
    let plain = fleet::Root::Plain;
    let code = fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &plain).unwrap();
    println!("exit {code}");
}

#[test]
fn a_mac_that_leaves_entries_alone_does_not_stop_the_rollout() {
    if crate::support::child() {
        left_alone_there();
        return;
    }
    let said =
        crate::support::printed!("a_mac_that_leaves_entries_alone_does_not_stop_the_rollout");
    for line in [
        "warning: B  Applied 1 of 1. 1 entry was left out, and heimr status on that Mac shows the reason.\n",
        "warning: C  Nothing to apply; 2 entries were left out, and heimr status on that Mac shows the reason.\n",
        "exit 0\n",
    ] {
        assert!(said.contains(line), "{line} in\n{said}");
    }
}

fn unreadable_there() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let said = format!("✓ Applied 1 of 1.\nnot readable: a reason\n\n{LEFT_OUT}");
    for (m, t, code, said) in [
        ("B", "me@b", 1, said.as_str()),
        ("C", "me@c", 0, said.as_str()),
        ("D", "me@d", 0, "✓ Applied 3 of 3.\n"),
    ] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), code, said);
    }
    let plain = fleet::Root::Plain;
    let code = fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &plain).unwrap();
    println!("exit {code}");
}

#[test]
fn unreadable_there_scenario() {
    if crate::support::child() {
        unreadable_there();
    }
}

#[test]
fn quiet_unreadable_there_scenario() {
    if crate::support::child() {
        crate::support::quiet();
        unreadable_there();
    }
}

#[test]
fn a_mac_that_left_unreadable_entries_out_is_named_with_what_it_applied() {
    let loud = crate::support::printed!("unreadable_there_scenario");
    let quiet = crate::support::printed!("quiet_unreadable_there_scenario");
    for part in [&loud, &quiet] {
        for m in ["B", "C"] {
            let line = format!(
                "warning: {m}  Applied 1 of 1. 1 entry is not readable and was left out.\n"
            );
            assert!(part.contains(&line), "{part}");
        }
        assert!(part.contains("exit 0"), "{part}");
    }
    assert!(loud.contains("D  Applied 3 of 3."), "{loud}");
    assert!(loud.contains("Applied on 3 machines."), "{loud}");
    assert!(!quiet.contains("D  "), "{quiet}");
}

#[test]
fn unreadable_there_in_a_terminal_scenario() {
    if !crate::support::child() {
        return;
    }
    for code in [0, heimr::commands::ONLY_UNREADABLE, 1] {
        let sys = setup_as("TestMac", THREE);
        let (mut ctx, _) = load(&sys);
        ctx.terminal = true;
        let there = |m: &str, t: &str| {
            let command = fleet::terminal_command(&ctx, m, "apply --yes");
            format!("ssh -t -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {t} -- {command}")
        };
        sys.set_output(&there("B", "me@b"), code, "");
        let plan = "not readable: a file in the home folder could not be read\n\nNothing to apply; 1 entry is not readable.\n";
        sys.set_output(&ssh(&ctx, "B", "me@b", "plan"), 1, plan);
        sys.set_output(&there("C", "me@c"), 0, "");
        let each = fleet::Root::Each;
        let only = Some("B,C");
        let code = fleet::apply_with(&ctx, only, true, rollout(1, 1, None), &each).unwrap();
        println!("exit {code}, C {}", sys.called(&there("C", "me@c")));
    }
}

#[test]
fn entries_a_mac_cannot_read_do_not_stop_the_rollout_in_a_terminal_either() {
    let out = crate::support::printed!("unreadable_there_in_a_terminal_scenario");
    let ends: Vec<&str> = out.lines().filter(|l| l.starts_with("exit ")).collect();
    let (good, bad) = ("exit 0, C true", "exit 1, C false");
    assert_eq!(ends, [good, good, bad], "{out}");
    let line =
        "warning: B  applied; some entries were left out, heimr status there shows the reason\n";
    assert_eq!(out.matches(line).count(), 1, "{out}");
    assert!(out.contains("B  exit 1\n"), "{out}");
}

#[test]
fn an_upgrade_over_ssh_stops_after_the_failures_it_may_take() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    for (m, t) in [("B", "me@b"), ("C", "me@c")] {
        sys.set_output_full(
            &ssh(&ctx, m, t, "upgrade --yes"),
            255,
            "",
            "ssh: connect to host port 22: Operation timed out\n",
        );
    }
    sys.set_output(
        &ssh(&ctx, "D", "me@d", "upgrade --yes"),
        0,
        "Upgraded 2 packages.\n",
    );
    let options = UpgradeOptions::default().yes(true);
    let code = fleet::upgrade_ssh(&ctx, None, options, rollout(1, 0, Some(2))).unwrap();
    assert_eq!(code, 1);
    assert!(
        !sys.called(&ssh(&ctx, "D", "me@d", "upgrade --yes")),
        "{:?}",
        sys.calls()
    );
    let code = fleet::upgrade_ssh(&ctx, Some("D"), options, rollout(1, 0, Some(2))).unwrap();
    assert_eq!(code, 0);
}

const OTHER_THERE: &str = "url https://me:secret@forge.test/owner/film.git\nroot 3333333333333333333333333333333333333333\n";

fn follows(sys: &heimr::fake::FakeSystem, ctx: &heimr::ctx::Ctx, target: &str, said: &str) {
    let root = "2222222222222222222222222222222222222222\n";
    sys.set_output(
        "git -C /repo config --get remote.origin.url",
        0,
        "git@forge.test:me/config.git",
    );
    sys.set_output("git -C /repo rev-list --max-parents=0 HEAD", 0, root);
    sys.set_output(&origin_query(ctx, target), 0, said);
}

fn origin_query(ctx: &heimr::ctx::Ctx, target: &str) -> String {
    format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {target} -- {}",
        heimr::setup::origin_probe(ctx)
    )
}

fn calls_to(sys: &heimr::fake::FakeSystem, target: &str) -> Vec<String> {
    let calls = sys.calls().into_iter();
    calls
        .filter(|c| c.starts_with("ssh ") && c.contains(&format!(" {target} ")))
        .collect()
}

#[test]
fn a_mac_that_follows_another_repository_gets_no_command() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    follows(&sys, &ctx, "me@b", OTHER_THERE);
    let one = || rollout(1, 0, None);
    for plan in [true, false] {
        let code = fleet::status_ssh(&ctx, &mut state, Some("B"), plan, one()).unwrap();
        assert_eq!(code, 1, "plan {plan}");
    }
    for root in [
        fleet::Root::Plain,
        fleet::Root::Each,
        fleet::Root::Once("s3cret".into()),
    ] {
        let code = fleet::apply_with(&ctx, Some("B"), true, one(), &root).unwrap();
        assert_eq!(code, 1);
    }
    let options = UpgradeOptions::default().yes(true);
    let code = fleet::upgrade_ssh(&ctx, Some("B"), options, one()).unwrap();
    assert_eq!(code, 1);
    let asked = calls_to(&sys, "me@b");
    assert_eq!(asked, vec![origin_query(&ctx, "me@b"); 6], "{asked:?}");
}

#[test]
fn a_mac_that_goes_silent_after_its_sync_gets_no_apply() {
    let commit = "4444444444444444444444444444444444444444";
    for (silent, runs) in [(false, true), (true, false)] {
        let sys = setup_as("TestMac", THREE);
        let (ctx, _) = load(&sys);
        sys.set_output("git -C /repo remote", 0, "origin\n");
        sys.set_output("git -C /repo rev-parse HEAD", 0, format!("{commit}\n"));
        let look = format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes me@b -- {}",
            heimr::setup::repository_probe(&ctx, Some(commit))
        );
        let before = "follows origin refs/heads/main\n";
        let after = format!("{before}has {commit}\n");
        let second = if silent {
            (255, Vec::new())
        } else {
            (0, after.into_bytes())
        };
        sys.set_outputs_in_order(&look, &[(0, before.as_bytes().to_vec()), second]);
        let sync = ssh(&ctx, "B", "me@b", "sync --no-status");
        sys.set_output(&sync, 0, "Took 1 commit.\n");
        let apply = ssh(&ctx, "B", "me@b", "apply --yes");
        sys.set_output(&apply, 0, "Applied 1 change.\n");
        let plain = fleet::Root::Plain;
        let code = fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &plain).unwrap();
        assert!(sys.called(&sync), "{:?}", sys.calls());
        assert_eq!(sys.called(&apply), runs, "{:?}", sys.calls());
        assert_eq!(code, i32::from(silent));
    }
}

#[test]
fn the_same_path_on_another_git_host_is_another_repository() {
    let elsewhere =
        "url git@other.test:me/config.git\nroot 3333333333333333333333333333333333333333\n";
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    follows(&sys, &ctx, "me@b", elsewhere);
    let apply = ssh(&ctx, "B", "me@b", "apply --yes");
    sys.set_output(&apply, 0, "Applied 1 change.\n");
    let plain = fleet::Root::Plain;
    let code = fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &plain).unwrap();
    assert_eq!(code, 1);
    assert_eq!(calls_to(&sys, "me@b"), [origin_query(&ctx, "me@b")]);
}

#[test]
fn a_repository_without_a_remote_here_is_compared_by_its_first_commit() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    follows(&sys, &ctx, "me@b", OTHER_THERE);
    sys.set_output("git -C /repo config --get remote.origin.url", 1, "");
    fleet::status_ssh(&ctx, &mut state, Some("B"), true, rollout(1, 0, None)).unwrap();
    assert_eq!(calls_to(&sys, "me@b").len(), 1, "{:?}", sys.calls());
}

#[test]
fn the_same_repository_there_gets_its_commands() {
    let same = "url forgejo:me/config.git\nroot 2222222222222222222222222222222222222222\n";
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    follows(&sys, &ctx, "me@b", same);
    let apply = ssh(&ctx, "B", "me@b", "apply --yes");
    sys.set_output(&apply, 0, "Applied 1 change.\n");
    let plain = fleet::Root::Plain;
    let code = fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &plain).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(sys.called(&apply));
}

#[test]
fn other_repository_over_ssh_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    follows(&sys, &ctx, "me@b", OTHER_THERE);
    let one = || rollout(1, 0, None);
    fleet::status_ssh(&ctx, &mut state, Some("B"), true, one()).unwrap();
    println!("--- apply");
    fleet::apply_with(&ctx, Some("B"), true, one(), &fleet::Root::Plain).unwrap();
}

#[test]
fn the_other_repository_is_named_for_plan_and_apply() {
    let out = crate::support::printed!("other_repository_over_ssh_scenario");
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "follows another repository, https://";
    assert_eq!(squeezed.matches(why).count(), 2, "{out}");
    assert!(squeezed.contains("nothing was run there"), "{out}");
    assert!(out.contains("1 machine failed, 0 applied."), "{out}");
    assert!(!out.contains("secret"), "{out}");
}

#[test]
fn a_mac_that_does_not_answer_is_asked_once() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    let away = "ssh: connect to host b port 22: Operation timed out\n";
    sys.set_output_full(&origin_query(&ctx, "me@b"), 255, "", away);
    let code = fleet::status_ssh(&ctx, &mut state, Some("B"), true, rollout(1, 0, None));
    assert_eq!(code.unwrap(), 1);
    assert_eq!(calls_to(&sys, "me@b").len(), 1, "{:?}", sys.calls());
}

#[test]
fn status_over_ssh_asks_several_macs_at_once() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(
            &ssh(&ctx, m, t, "status --json"),
            0,
            r#"[{"status":"in_sync"}]"#,
        );
    }
    let code =
        fleet::status_ssh(&ctx, &mut state, Some("B,C,D"), false, rollout(3, 0, None)).unwrap();
    assert_eq!(code, 0);
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        assert!(sys.called(&ssh(&ctx, m, t, "status --json")), "{m}");
    }
}

#[test]
fn an_upgrade_over_ssh_first_replaces_a_copy_of_heimr_that_is_behind() {
    let sys = setup_as("TestMac", THREE);
    let exe = std::env::current_exe().unwrap();
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    sys.add_file(&exe, b"new heimr");
    let (ctx, _) = load(&sys);
    let probe = |t: &str| {
        format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {t} -- {}",
            heimr::setup::probe()
        )
    };
    let me = heimr::setup::own_arch();
    sys.set_output(
        &probe("me@b"),
        0,
        format!("Darwin {me}\ncopied by heimr fleet from TestMac\nheimr 0.0.1\n"),
    );
    sys.set_output(&probe("me@c"), 0, format!("Darwin {me}\n"));
    sys.set_output(
        &probe("me@d"),
        0,
        "Darwin other\ncopied by heimr fleet from TestMac\nheimr 0.0.1\n",
    );
    let feed = |t: &str| {
        format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {t} -- {}",
            heimr::setup::copy_command("TestMac")
        )
    };
    sys.set_output(&feed("me@b"), 0, "heimr new\n");
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(
            &ssh(&ctx, m, t, "upgrade --yes"),
            0,
            "Upgraded 1 package.\n",
        );
    }
    let options = UpgradeOptions::default().yes(true);
    assert_eq!(
        fleet::upgrade_ssh(&ctx, None, options, rollout(2, 0, None)).unwrap(),
        0
    );
    assert_eq!(
        sys.input_of(&feed("me@b")),
        Some(heimr::setup::framed(b"new heimr"))
    );
    assert!(
        !sys.called(&feed("me@c")),
        "a heimr that was not copied remains"
    );
    assert!(
        !sys.called(&feed("me@d")),
        "a Mac of another kind keeps its copy"
    );
    let b = sys.calls().iter().position(|c| *c == feed("me@b")).unwrap();
    let up = sys
        .calls()
        .iter()
        .position(|c| *c == ssh(&ctx, "B", "me@b", "upgrade --yes"))
        .unwrap();
    assert!(b < up, "the new heimr is there before it upgrades");
}

#[test]
fn one_password_goes_to_every_mac_on_stdin_and_nowhere_else() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(
            &ssh(&ctx, m, t, "apply --yes --password-stdin"),
            0,
            "Applied 2 changes.\n",
        );
    }
    let root = fleet::Root::Once("s3cret pass".into());
    assert_eq!(
        fleet::apply_with(&ctx, None, true, rollout(3, 0, None), &root).unwrap(),
        0
    );
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        let call = ssh(&ctx, m, t, "apply --yes --password-stdin");
        assert_eq!(sys.input_of(&call).as_deref(), Some(&b"s3cret pass\n"[..]));
    }
    assert!(
        !sys.calls().iter().any(|c| c.contains("s3cret")),
        "{:?}",
        sys.calls()
    );
    let log = sys.file_text(&fleet::log_path(&ctx, "B")).unwrap();
    assert!(!log.contains("s3cret"), "{log}");
}

#[test]
fn each_mac_asks_for_its_password_in_the_terminal_one_after_the_other() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let session = |m: &str, t: &str| {
        format!(
            "ssh -t -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {t} -- {}",
            fleet::terminal_command(&ctx, m, "apply --yes")
        )
    };
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(&session(m, t), 0, "");
    }
    let code = fleet::apply_with(&ctx, None, true, rollout(4, 0, None), &fleet::Root::Each);
    assert_eq!(code.unwrap(), 0);
    let calls = sys.calls();
    let order: Vec<usize> = [("B", "me@b"), ("C", "me@c"), ("D", "me@d")]
        .iter()
        .map(|(m, t)| {
            calls
                .iter()
                .position(|c| *c == session(m, t))
                .expect("each Mac")
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{calls:?}");
}

#[test]
fn with_a_password_on_each_mac_entries_that_wait_are_no_failure() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let session = |m: &str, t: &str| {
        format!(
            "ssh -t -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes {t} -- {}",
            fleet::terminal_command(&ctx, m, "apply --yes")
        )
    };
    sys.set_output(&session("B", "me@b"), 0, "");
    sys.set_output(&session("C", "me@c"), 2, "");
    sys.set_output(&session("D", "me@d"), 0, "");
    let code = fleet::apply_with(&ctx, None, true, rollout(4, 0, None), &fleet::Root::Each);
    assert_eq!(code.unwrap(), 0, "{:?}", sys.calls());
}

#[test]
fn failed_in_the_terminal_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let session = format!(
        "ssh -t -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes me@b -- {}",
        fleet::terminal_command(&ctx, "B", "apply --yes")
    );
    sys.set_output(&session, 3, "");
    let each = fleet::Root::Each;
    fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &each).unwrap();
    println!("{}", sys.file_text(&fleet::log_path(&ctx, "B")).unwrap());
}

#[test]
fn the_log_says_that_the_output_went_to_the_terminal() {
    let out = crate::support::printed!("failed_in_the_terminal_scenario");
    assert!(out.contains("B  exit 3"), "{out}");
    assert!(
        out.contains("the output appeared in the terminal and is not kept here"),
        "{out}"
    );
    assert!(
        !out.contains("B.log"),
        "a log without the reason is not offered: {out}"
    );
}

#[test]
fn synced_first_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "sync --no-status"),
        0,
        "Took 2 new commits from origin/main.\n",
    );
    sys.set_output_full(
        &ssh(&ctx, "C", "me@c", "sync --no-status"),
        1,
        "",
        "2026-12-17T16:01:47Z WARN  git fetch failed (no route); showing the local state\n",
    );
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), 0, "Applied 1 change.\n");
        sys.set_output(&ssh(&ctx, m, t, "status --json"), 0, "[]");
    }
    let plain = fleet::Root::Plain;
    fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &plain).unwrap();
    let calls = sys.calls();
    let at = |args: &str| {
        let wanted = ssh(&ctx, "B", "me@b", args);
        calls.iter().position(|c| *c == wanted).unwrap()
    };
    assert!(at("sync --no-status") < at("apply --yes"), "{calls:?}");
    assert!(
        !sys.called(&ssh(&ctx, "B", "me@b", "sync")),
        "the whole status is read once, not twice: {calls:?}"
    );
    println!("--- plan");
    fleet::status_ssh(&ctx, &mut state, None, true, rollout(1, 0, None)).unwrap();
    let before = sys.calls().len();
    fleet::status_ssh(&ctx, &mut state, None, false, rollout(1, 0, None)).unwrap();
    let synced = sys.calls()[before..].iter().any(|c| c.contains(" sync"));
    assert!(!synced, "status shows what is there and fetches nothing");
}

#[test]
fn over_ssh_apply_and_plan_first_bring_the_new_commits_there() {
    let out = crate::support::printed!("synced_first_scenario");
    assert!(
        out.contains("B  took 2 new commits from origin/main"),
        "{out}"
    );
    let failed = "works with the commit it has, because heimr sync failed there: git fetch failed (no route)";
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(squeezed.matches(failed).count(), 2, "{out}");
}

#[test]
fn the_log_of_another_mac_is_private_and_holds_no_login() {
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "apply --yes"),
        1,
        "cloning https://me:s3cret@git.example/tap.git\n",
        "fatal: https://me:s3cret@git.example/tap.git: not found\n",
    );
    let plain = fleet::Root::Plain;
    fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &plain).unwrap();
    let path = fleet::log_path(&ctx, "B");
    let log = sys.file_text(&path).unwrap();
    assert!(log.contains("git.example/tap.git"), "{log}");
    assert!(!log.contains("s3cret"), "{log}");
    assert_eq!(sys.mode_of(&path), Some(0o600));
}

#[test]
fn stopped_sync_there_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    let line = |text: &str| format!("2026-12-22T16:01:47Z WARN  {text}\n");
    let first = line("no heimr.toml in /r; heimr looks for a newer commit first");
    let section = line("no [machine.C] section in heimr.toml (known: B); heimr looks for it in newer commits first");
    let gone = line("the branch main is no longer on origin");
    let local = line("showing the local state");
    for (m, t, said) in [
        ("B", "me@b", format!("{first}{gone}")),
        ("C", "me@c", format!("{section}{gone}{local}")),
        (
            "D",
            "me@d",
            format!("{first}× no heimr.toml in /r\n  a commit removed it\n"),
        ),
    ] {
        sys.set_output_full(&ssh(&ctx, m, t, "sync --no-status"), 1, "", &said);
        sys.set_output(&ssh(&ctx, m, t, "status --json"), 0, "[]");
    }
    fleet::status_ssh(&ctx, &mut state, None, true, rollout(1, 0, None)).unwrap();
}

#[test]
fn a_stopped_sync_over_ssh_is_named_with_its_reason() {
    let out = crate::support::printed!("stopped_sync_there_scenario");
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "heimr sync failed there: the branch main is no longer on origin";
    assert_eq!(squeezed.matches(why).count(), 2, "{out}");
    let missing = "heimr sync failed there: no heimr.toml in /r; a commit removed it";
    assert!(squeezed.contains(missing), "{out}");
    assert!(!out.contains("looks for"), "{out}");
}

#[test]
fn no_branch_over_ssh_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    let detached = "2026-12-22T16:01:47Z WARN  HEAD is detached; check out a branch to sync it\n";
    for (m, t, code) in [("B", "me@b", 0), ("C", "me@c", 1)] {
        sys.set_output_full(&ssh(&ctx, m, t, "sync --no-status"), code, "", detached);
    }
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), 0, "Applied 1 change.\n");
        sys.set_output(&ssh(&ctx, m, t, "status --json"), 0, "[]");
    }
    fleet::status_ssh(&ctx, &mut state, Some("B,C"), true, rollout(1, 0, None)).unwrap();
    println!("--- apply");
    let plain = fleet::Root::Plain;
    let code = fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &plain).unwrap();
    println!("exit {code}");
    for (m, t, runs) in [
        ("B", "me@b", false),
        ("C", "me@c", false),
        ("D", "me@d", true),
    ] {
        assert_eq!(sys.called(&ssh(&ctx, m, t, "apply --yes")), runs, "{m}");
    }
}

#[test]
fn over_ssh_a_mac_without_a_branch_is_named_and_apply_leaves_it_alone() {
    let out = crate::support::printed!("no_branch_over_ssh_scenario");
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let apply = squeezed.split_once("--- apply").unwrap().1;
    let way = "`git switch <branch>` in the repository on that Mac returns to one";
    for m in ["B", "C"] {
        let told = format!(
            "{m} works with the commit it has, because no branch is checked out there; {way}"
        );
        assert!(squeezed.contains(&told), "{out}");
        let told = format!("{m} no branch is checked out there, so nothing was run there; {way}");
        assert!(apply.contains(&told), "{out}");
    }
    assert!(apply.contains("2 machines failed, 1 applied"), "{out}");
    assert!(apply.contains("exit 1"), "{out}");
}

#[test]
fn wrong_password_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n",
    );
    let (ctx, _) = load(&sys);
    sys.set_output_full(
        &ssh(&ctx, "B", "me@b", "apply --yes --password-stdin"),
        1,
        "headless settings need administrator rights, and none were given\n",
        "",
    );
    let once = fleet::Root::Once("wrong".into());
    for said in ["", MAS_RIGHTS, ZOOM_RIGHTS] {
        if !said.is_empty() {
            let call = ssh(&ctx, "B", "me@b", "apply --yes --password-stdin");
            sys.set_output(&call, 1, said);
        }
        fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &once).unwrap();
    }
}

#[test]
fn asked_for_a_password_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let asks = heimr::areas::headless::ASKS_FOR_A_PASSWORD;
    let said = format!("{asks}\n\n[x] Applied 0 of 2, 2 skipped or failed.\n");
    let call = ssh(&ctx, "B", "me@b", "apply --yes --password-stdin");
    sys.set_output(&call, 1, said);
    let once = fleet::Root::Once("right".into());
    fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &once).unwrap();
}

#[test]
fn an_apply_over_ssh_names_what_else_did_not_go_through() {
    let out = crate::support::printed!("asked_for_a_password_scenario");
    let why = "exit 1: automatic login asks for the password of its account";
    assert!(out.contains(why), "{out}");
    let one = "outside tmux; 1 other entry could not be applied there either";
    assert!(out.contains(one), "{out}");
}

const MAS_RIGHTS: &str =
    "Keynote (361285480): needs administrator rights; heimr apply in a terminal asks for them\n";
const ZOOM_RIGHTS: &str =
    "zoom: its installer needs administrator rights; heimr apply in a terminal asks for them\n";
const TOUCH_ID_RIGHTS: &str =
    "Touch ID for sudo needs root; run `heimr apply sudo touch_id` in a terminal\n";

#[test]
fn a_wrong_password_over_ssh_is_named_as_the_reason() {
    let out = crate::support::printed!("wrong_password_scenario");
    let why =
        "exit 1: administrator rights were not granted on that Mac, so the password was missing or wrong";
    assert_eq!(out.matches(why).count(), 3, "{out}");
    assert!(!out.contains("--sudo"), "{out}");
}

#[test]
fn rights_missing_there_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let headless = "headless settings need root; run `heimr apply headless --all` in a terminal\n";
    for (m, t, said) in [
        ("B", "me@b", headless),
        ("C", "me@c", MAS_RIGHTS),
        ("D", "me@d", ZOOM_RIGHTS),
    ] {
        sys.set_output(&ssh(&ctx, m, t, "apply --yes"), 1, said);
    }
    let plain = fleet::Root::Plain;
    fleet::apply_with(&ctx, Some("B,C,D"), true, rollout(1, 0, None), &plain).unwrap();
}

#[test]
fn an_apply_over_ssh_names_the_option_that_gives_administrator_rights() {
    let out = crate::support::printed!("rights_missing_there_scenario");
    let why = "exit 1: some changes there need administrator rights, and --sudo each or --sudo once gives them";
    assert_eq!(out.matches(why).count(), 3, "{out}");
}

#[test]
fn touch_id_rights_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, _) = load(&sys);
    let once = fleet::Root::Once("right".into());
    for (args, root) in [
        ("apply --yes", fleet::Root::Plain),
        ("apply --yes --password-stdin", once),
    ] {
        sys.set_output(&ssh(&ctx, "B", "me@b", args), 1, TOUCH_ID_RIGHTS);
        fleet::apply_with(&ctx, Some("B"), true, rollout(1, 0, None), &root).unwrap();
    }
}

#[test]
fn touch_id_for_sudo_over_ssh_names_the_only_option_with_a_terminal() {
    let out = crate::support::printed!("touch_id_rights_scenario");
    let why =
        "exit 1: Touch ID for sudo there needs administrator rights, and --sudo each gives them";
    assert_eq!(out.matches(why).count(), 2, "{out}");
    assert!(!out.contains("--sudo once"), "{out}");
}

#[test]
fn a_copy_of_heimr_that_did_not_arrive_fails_that_mac_and_stops_the_rollout() {
    let sys = setup_as("TestMac", THREE);
    let exe = std::env::current_exe().unwrap();
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    sys.add_file(&exe, b"new heimr");
    let (ctx, _) = load(&sys);
    let to_b = |command: &str| {
        format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes me@b -- {command}"
        )
    };
    sys.set_output(
        &to_b(&heimr::setup::probe()),
        0,
        format!(
            "Darwin {}\ncopied by heimr fleet from TestMac\n0.0.1\n",
            heimr::setup::own_arch()
        ),
    );
    sys.set_output(&to_b(&heimr::setup::copy_command("TestMac")), 1, "");
    for (m, t) in [("B", "me@b"), ("C", "me@c"), ("D", "me@d")] {
        sys.set_output(
            &ssh(&ctx, m, t, "upgrade --yes"),
            0,
            "Nothing to upgrade on it.\n",
        );
    }
    let options = UpgradeOptions::default().yes(true);
    for plan in [rollout(1, 1, None), rollout(1, 0, Some(1))] {
        assert_eq!(fleet::upgrade_ssh(&ctx, None, options, plan).unwrap(), 1);
    }
    assert!(sys.called(&ssh(&ctx, "B", "me@b", "upgrade --yes")));
    assert!(
        !sys.called(&ssh(&ctx, "C", "me@c", "upgrade --yes")),
        "{:?}",
        sys.calls()
    );
}
