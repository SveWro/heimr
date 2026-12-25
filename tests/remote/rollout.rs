use crate::support::{load, setup_as};
use heimr::agent;
use heimr::commands::UpgradeOptions;
use heimr::fleet;
use heimr::rollout::{run, Halt, Rollout};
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
    assert_eq!(halted, None, "two failures stay under a limit of three");

    let (_, results, halted) = shown_in_order(&jobs, rollout(1, 0, None), &[1, 2, 3, 4, 5]);
    assert!(
        results.iter().all(Option::is_some),
        "without a limit every machine runs"
    );
    assert_eq!(halted, None);
}

const THREE: &str = "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n\n[machine.D]\nssh = \"me@d\"\n";

fn ssh(ctx: &heimr::ctx::Ctx, machine: &str, target: &str, args: &str) -> String {
    format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {target} -- {}",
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
        "FAIL brew is gone\n",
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
    assert!(log.contains("FAIL brew is gone"), "{log}");
    assert!(log.contains("ssh me@b -- heimr apply --yes"), "{log}");
    assert!(log.ends_with('\n'));
    assert_eq!(
        fleet::log_path(&ctx, "B"),
        agent::log_dir(&ctx).join("fleet/B.log")
    );

    let code =
        fleet::apply_with(&ctx, None, true, rollout(4, 0, None), &fleet::Root::Plain).unwrap();
    assert_eq!(code, 1, "without a canary C and D run, and B still fails");
    assert!(sys.called(&ssh(&ctx, "C", "me@c", "apply --yes")));
    assert!(sys.called(&ssh(&ctx, "D", "me@d", "apply --yes")));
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
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {t} -- {}",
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
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {t} -- {}",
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
        "a heimr that was not copied stays"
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
            "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {t} -- {}",
            fleet::remote_command(&ctx, m, "apply --yes")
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
            "ssh -t -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {t} -- {}",
            fleet::remote_command(&ctx, m, "apply --yes")
        )
    };
    sys.set_output(&session("B", "me@b"), 0, "");
    sys.set_output(&session("C", "me@c"), 2, "");
    sys.set_output(&session("D", "me@d"), 0, "");
    let code = fleet::apply_with(&ctx, None, true, rollout(4, 0, None), &fleet::Root::Each);
    assert_eq!(code.unwrap(), 0, "{:?}", sys.calls());
}

#[test]
fn synced_first_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("TestMac", THREE);
    let (ctx, mut state) = load(&sys);
    sys.set_output(
        &ssh(&ctx, "B", "me@b", "sync"),
        0,
        "Took 2 new commits from origin/main.\n",
    );
    sys.set_output_full(
        &ssh(&ctx, "C", "me@c", "sync"),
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
    assert!(at("sync") < at("apply --yes"), "{calls:?}");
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
    fleet::apply_with(&ctx, None, true, rollout(1, 0, None), &once).unwrap();
}

#[test]
fn a_wrong_password_over_ssh_is_named_as_the_reason() {
    let out = crate::support::printed!("wrong_password_scenario");
    assert!(out.contains("the password was missing or wrong"), "{out}");
}
