use super::control::{follows, git, PROBE, PROBE_PRINT};
use crate::support::{child, load, printed, setup_as, text};
use heimr::agent;
use heimr::fake::FakeSystem;
use heimr::fleet::removal::{remove, Remove};
use heimr::fleet::waves::{self, Book, Mac, Terms, Turn, Way};
use heimr::remote;
use heimr::system::System;
use std::path::Path;

const THREE: &str = "[machine.TestMac]\n\n[machine.Air]\nssh = \"me@air\"\n\n[machine.Mini]\n";
const OTHER: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g other";
const LIST: &str = "gh repo deploy-key list --repo me/cfg --json id,title,key";
const PROBING: &str = "true";
const EVERY_REPORT: &str = "ls-remote origin refs/heads/heimr/reports/*";

fn blob(line: &str) -> &str {
    line.rsplit_once(' ').unwrap().0
}

fn listed(keys: &[(u64, &str)]) -> String {
    let keys = keys
        .iter()
        .map(|(id, line)| {
            serde_json::json!({"id": id, "title": "heimr agent Air", "key": blob(line)})
        })
        .collect();
    serde_json::Value::Array(keys).to_string()
}

fn controls(deploy: &[(&str, &str)], url: &str) -> FakeSystem {
    let sys = setup_as("TestMac", THREE);
    sys.set_output(&git("symbolic-ref --short -q HEAD"), 0, "main\n");
    sys.set_output(&git("config --get branch.main.remote"), 0, "origin\n");
    sys.set_output(&git("ls-remote origin refs/heads/heimr/reports/Air"), 0, "");
    sys.set_output(
        &git("ls-remote origin refs/heads/heimr/reports/Mini"),
        0,
        "",
    );
    sys.set_output(&git(EVERY_REPORT), 0, "");
    follows(&sys, format!("{url}\n"));
    sys.set_output_full(
        &git("fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/requests"),
        128,
        "",
        "fatal: couldn't find remote ref requests\n",
    );
    let keys: std::collections::BTreeMap<_, _> = deploy.iter().copied().collect();
    let fleet = serde_json::json!({
        "trusted": {"Air": PROBE_PRINT, "Mini": "x"},
        "deploy_keys": keys,
    });
    sys.add_file(Path::new("/fleet.json"), fleet.to_string().as_bytes());
    sys
}

fn at_github(deploy: &[(&str, &str)]) -> FakeSystem {
    let sys = controls(deploy, "git@github.com:me/cfg.git");
    sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
    sys.set_output("gh auth status", 0, "");
    sys
}

fn end(sys: &FakeSystem, names: &[&str], keep_section: bool) -> i32 {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    remove(
        &ctx,
        &Remove {
            names: &names,
            web: None,
            keep_section,
            delete_key: false,
            key_deleted: false,
            yes: true,
        },
    )
    .unwrap()
}

fn cuts_off(sys: &FakeSystem, names: &[&str]) -> i32 {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    remove(
        &ctx,
        &Remove {
            names: &names,
            web: None,
            keep_section: false,
            delete_key: true,
            key_deleted: false,
            yes: true,
        },
    )
    .unwrap()
}

fn told_gone(sys: &FakeSystem, names: &[&str], web: Option<&str>, yes: bool) -> i32 {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let asked = Remove {
        names: &names,
        web,
        keep_section: false,
        delete_key: false,
        key_deleted: true,
        yes,
    };
    remove(&ctx, &asked).unwrap()
}

fn end_with_web(sys: &FakeSystem, names: &[&str], web: &str, yes: bool) -> anyhow::Result<i32> {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    remove(
        &ctx,
        &Remove {
            names: &names,
            web: Some(web),
            keep_section: false,
            delete_key: false,
            key_deleted: false,
            yes,
        },
    )
}

fn trusted(sys: &FakeSystem, name: &str) -> bool {
    let (ctx, _) = load(sys);
    remote::load_fleet(&ctx).trusted.contains_key(name)
}

fn deletes(sys: &FakeSystem) -> Vec<String> {
    let calls = sys.calls().into_iter();
    calls
        .filter(|c| c.contains("delete") || c.contains("DELETE"))
        .collect()
}

#[test]
fn the_deploy_key_is_found_by_the_key_and_not_by_its_title() {
    let sys = at_github(&[("Air", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(7, OTHER), (12, PROBE)]));
    let delete = "gh repo deploy-key delete 12 --repo me/cfg";
    sys.set_output(delete, 0, "");
    sys.set_output_after(delete, LIST, 0, listed(&[(7, OTHER)]));
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [delete]);
    assert!(!trusted(&sys, "Air") && trusted(&sys, "Mini"));
    assert_eq!(text(&sys), "[machine.TestMac]\n\n[machine.Mini]\n");
}

#[test]
fn a_key_with_the_same_title_alone_stays() {
    let sys = at_github(&[("Air", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(7, OTHER)]));
    assert_eq!(end(&sys, &["Air"], true), 0);
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert_eq!(text(&sys), THREE);
}

#[test]
fn a_key_two_macs_share_stays() {
    let sys = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), Vec::<String>::new());
}

struct Voice<'a> {
    name: &'a str,
    key: &'a str,
    at: u64,
    mode: Option<&'a str>,
    every: Option<u64>,
}

fn says<'a>(name: &'a str, at: u64) -> Voice<'a> {
    Voice {
        name,
        key: PROBE,
        at,
        mode: None,
        every: None,
    }
}

fn hears(sys: &FakeSystem, voices: &[Voice]) {
    let mut listed = String::new();
    for voice in voices {
        let branch = remote::report_branch(voice.name);
        let slot = branch.rsplit('/').next().unwrap();
        let commit = format!("tip{slot}");
        listed.push_str(&format!("{commit}\trefs/heads/{branch}\n"));
        let local = format!("rev-parse --verify --quiet refs/heimr/report/{slot}/at^{{commit}}");
        sys.set_output(&git(&local), 0, format!("{commit}\n"));
        let body = agent::Report {
            machine: voice.name.into(),
            key: Some(voice.key.into()),
            at: voice.at,
            mode: voice.mode.map(String::from),
            every: voice.every,
            ..Default::default()
        };
        let body = serde_json::to_string(&body).unwrap();
        let path = remote::report_path(voice.name);
        for (path, text) in [(path.clone(), body), (path + ".sig", "sig".into())] {
            let size = text.len().to_string();
            sys.set_output(&git(&format!("cat-file -s {commit}:{path}")), 0, size);
            sys.set_output(&git(&format!("cat-file blob {commit}:{path}")), 0, text);
        }
    }
    sys.set_output(&git(EVERY_REPORT), 0, listed);
    for flag in ["--prune", "--refmap="] {
        let fetch = format!("fetch --quiet --no-tags --no-write-fetch-head {flag} origin ");
        sys.set_output_prefix(&git(&fetch), 0, "");
    }
    sys.set_output_prefix("/usr/bin/ssh-keygen -Y verify", 0, "");
}

fn at_github_with_the_key() -> FakeSystem {
    let sys = at_github(&[("Air", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 0, "");
    sys.set_output_after(DELETE, LIST, 0, "[]");
    sys
}

fn trusts_as(sys: &FakeSystem, name: &str, print: &str) {
    let path = Path::new("/fleet.json");
    let mut fleet: serde_json::Value = serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
    fleet["trusted"][name] = print.into();
    sys.add_file(path, fleet.to_string().as_bytes());
}

fn with_mini(sys: FakeSystem, print: &str) -> FakeSystem {
    trusts_as(&sys, "Mini", print);
    sys
}

fn air_is_mini() -> FakeSystem {
    with_mini(at_github_with_the_key(), PROBE_PRINT)
}

fn noted_keys(sys: &FakeSystem) -> Vec<String> {
    let (ctx, _) = load(sys);
    remote::load_fleet(&ctx).deploy_keys.into_keys().collect()
}

#[test]
fn a_deploy_key_stays_with_the_mac_that_signs_under_another_name() {
    for own in [None, Some(5), Some(20)] {
        let sys = air_is_mini();
        let mut voices = vec![says("Mini", 20)];
        voices.extend(own.map(|at| says("Air", at)));
        hears(&sys, &voices);
        assert_eq!(end(&sys, &["Air"], false), 0, "{own:?}");
        assert_eq!(deletes(&sys), Vec::<String>::new(), "{own:?}");
        assert_eq!(noted_keys(&sys), ["Mini"], "{own:?}");
        assert!(!trusted(&sys, "Air"));
    }
}

#[test]
fn a_mac_that_signed_lately_under_a_name_not_noted_for_it_is_not_removed() {
    let bare = format!("{THREE}\n[machine.Bare]\n");
    let ahead = agent::now() + 90_000;
    for (name, at, stops) in [
        ("Büro Mac", hours_ago(1), true),
        ("Büro Mac", hours_ago(13), false),
        ("Bare", hours_ago(13), false),
        ("Büro Mac", ahead, true),
        ("Bare", hours_ago(1), true),
        ("Mini", hours_ago(1), false),
        ("TestMac", hours_ago(1), false),
    ] {
        let sys = at_github_with_the_key();
        sys.add_file(Path::new("/repo/heimr.toml"), bare.as_bytes());
        hears(&sys, &[says("Air", hours_ago(2)), says(name, at)]);
        assert_eq!(end(&sys, &["Air"], false), i32::from(stops), "{name} {at}");
        assert_eq!(deletes(&sys).is_empty(), stops, "{name} {at}");
        assert_eq!(trusted(&sys, "Air"), stops, "{name} {at}");
        assert_eq!(text(&sys) == bare, stops, "{name} {at}");
        let left: &[&str] = if stops { &["Air"] } else { &[] };
        assert_eq!(noted_keys(&sys), left, "{name} {at}");
    }
}

#[test]
fn a_mac_silent_for_long_under_a_newer_unknown_name_is_not_removed() {
    let ahead = agent::now() + 90_000;
    for (own, other, stops) in [
        (Some(hours_ago(100)), hours_ago(13), true),
        (Some(hours_ago(1000)), hours_ago(900), true),
        (Some(hours_ago(100)), hours_ago(100), true),
        (Some(ahead), hours_ago(100), true),
        (None, hours_ago(100), true),
        (Some(hours_ago(1)), hours_ago(2), true),
        (Some(hours_ago(100)), hours_ago(101), false),
    ] {
        let sys = at_github_with_the_key();
        let mut voices = vec![says("Büro Mac", other)];
        voices.extend(own.map(|at| says("Air", at)));
        hears(&sys, &voices);
        let case = format!("{own:?} {other}");
        assert_eq!(end(&sys, &["Air"], false), i32::from(stops), "{case}");
        assert_eq!(deletes(&sys).is_empty(), stops, "{case}");
        assert_eq!(trusted(&sys, "Air"), stops, "{case}");
        if stops {
            assert_eq!(cuts_off(&sys, &["Air"]), 0, "{case}");
        }
    }
}

#[test]
fn a_name_that_reads_as_an_option_is_none_of_a_mac() {
    for name in ["--web=https://git.evil.example", "--keep-section", "-y"] {
        let sys = at_github_with_the_key();
        hears(&sys, &[says(name, hours_ago(1))]);
        assert_eq!(end(&sys, &["Air"], false), 0, "{name}");
        assert_eq!(deletes(&sys), [DELETE], "{name}");

        let sys = at_github_with_the_key();
        let look = git(&format!(
            "ls-remote origin refs/heads/{}",
            remote::report_branch(name)
        ));
        sys.set_output(
            &look,
            0,
            format!("abc\trefs/heads/{}\n", remote::report_branch(name)),
        );
        let (ctx, _) = load(&sys);
        let names = ["Air".to_string(), name.to_string()];
        let asked = Remove {
            names: &names,
            web: None,
            keep_section: false,
            delete_key: false,
            key_deleted: false,
            yes: true,
        };
        let why = remove(&ctx, &asked).unwrap_err().to_string();
        let wanted = format!("{name:?} does not work as the name of a machine; it starts with -");
        assert!(why.starts_with(&wanted), "{why}");
        assert!(trusted(&sys, "Air"), "{name}");
    }
}

#[test]
fn a_report_branch_with_an_unprintable_name_is_none_of_a_mac() {
    let sys = at_github_with_the_key();
    hears(&sys, &[says("a\nb; rm x", hours_ago(1))]);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn a_mac_trusted_under_a_name_that_reads_as_an_option_can_be_removed() {
    let sys = at_github_with_the_key();
    trusts_as(&sys, "--web=https://git.evil.example", "SHA256:other");
    let branch = remote::report_branch("--web=https://git.evil.example");
    let look = git(&format!("ls-remote origin refs/heads/{branch}"));
    sys.set_output(&look, 0, "");
    assert_eq!(end(&sys, &["--web=https://git.evil.example"], false), 0);
    assert!(!trusted(&sys, "--web=https://git.evil.example"));
    let out = printed!("option_as_a_name_scenario");
    let wanted = "heimr fleet remove --yes -- --web=https://git.evil.example";
    assert!(out.contains(wanted), "{out}");
}

#[test]
fn option_as_a_name_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    trusts_as(&sys, "--web=https://git.evil.example", "SHA256:other");
    let (ctx, _) = load(&sys);
    let asked = Remove {
        names: &["--web=https://git.evil.example".to_string()],
        web: None,
        keep_section: false,
        delete_key: false,
        key_deleted: false,
        yes: false,
    };
    assert_eq!(remove(&ctx, &asked).unwrap(), 2);
}

#[test]
fn the_mac_you_are_on_is_never_another_name_of_the_removed_one() {
    let sys = at_github_with_the_key();
    let path = Path::new("/fleet.json");
    let text = sys.file_text(path).unwrap();
    let mut fleet: serde_json::Value = serde_json::from_str(&text).unwrap();
    fleet["trusted"]["TestMac"] = PROBE_PRINT.into();
    sys.add_file(path, fleet.to_string().as_bytes());
    hears(&sys, &[says("TestMac", hours_ago(1))]);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE]);
    assert_eq!(noted_keys(&sys), Vec::<String>::new());
}

#[test]
fn a_deploy_key_noted_for_a_mac_with_another_report_key_is_left_alone() {
    let sys = at_github(&[("Mini", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 0, "");
    hears(&sys, &[says("Air", hours_ago(1)), says("Mini", 20)]);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert_eq!(noted_keys(&sys), ["Mini"]);
}

#[test]
fn many_names_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    let names = ["Büro Mac", "x1", "x2"].map(|name| says(name, hours_ago(1)));
    hears(&sys, &names);
    end(&sys, &["Air"], false);
    let names: Vec<String> = (10..21).map(|n| format!("x{n}")).collect();
    let voices: Vec<Voice> = names.iter().map(|n| says(n, hours_ago(1))).collect();
    let sys = at_github_with_the_key();
    hears(&sys, &voices);
    println!("== many");
    end(&sys, &["Air"], false);
}

#[test]
fn every_name_a_removed_mac_signed_under_is_named_at_once() {
    let out = printed!("many_names_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        format!("reports signed with the key of Air, {PROBE_PRINT}, also came in as Büro Mac, x1, x2, and no record on this Mac shows that Air uses another name"),
        format!("nothing was changed heimr sync heimr fleet trust 'Büro Mac' {PROBE_PRINT} heimr fleet trust x1 {PROBE_PRINT}"),
        "heimr fleet remove Air 'Büro Mac' x1 x2 heimr fleet remove Air --delete-key".into(),
        "if Air is to lose its access, --delete-key deletes its deploy key regardless of the reports".into(),
        "nothing was changed heimr fleet remove Air --delete-key".into(),
        "x18, x19 and 1 more".into(),
    ] {
        assert!(out.contains(&part), "{part}: {out}");
    }
    assert!(!out.contains("fleet trust x10"), "{out}");
}

#[test]
fn a_mac_whose_last_word_under_another_name_is_older_loses_its_deploy_key() {
    for mode in [None, Some("off")] {
        for (own, goes) in [(Some(50), true), (Some(5), false), (None, false)] {
            let sys = air_is_mini();
            let mut voices = vec![Voice {
                mode,
                ..says("Mini", 20)
            }];
            voices.extend(own.map(|at| says("Air", at)));
            hears(&sys, &voices);
            assert_eq!(end(&sys, &["Air"], false), 0, "{own:?}");
            assert_eq!(!deletes(&sys).is_empty(), goes, "{own:?}");
        }
    }
}

fn hours_ago(hours: u64) -> u64 {
    agent::now() - hours * 3600
}

#[test]
fn a_mac_heard_a_short_while_ago_under_another_name_keeps_the_deploy_key() {
    for (own, other, every, goes) in [
        (1, 2, None, false),
        (1, 11, None, false),
        (1, 13, None, true),
        (14, 15, None, true),
        (1, 13, Some(6 * 3600), false),
        (1, 19, Some(6 * 3600), true),
        (1, 60, Some(7 * 24 * 3600), false),
        (1, 73, Some(7 * 24 * 3600), true),
    ] {
        let sys = air_is_mini();
        let mini = Voice {
            every,
            ..says("Mini", hours_ago(other))
        };
        hears(&sys, &[says("Air", hours_ago(own)), mini]);
        let case = format!("{own} {other} {every:?}");
        assert_eq!(end(&sys, &["Air"], false), i32::from(!goes), "{case}");
        assert_eq!(!deletes(&sys).is_empty(), goes, "{case}");
        let noted: &[&str] = if goes { &["Mini"] } else { &["Air"] };
        assert_eq!(noted_keys(&sys), noted, "{case}");
        assert_eq!(trusted(&sys, "Air"), !goes, "{case}");
    }
}

#[test]
fn ahead_scenario() {
    if !child() {
        return;
    }
    let ahead = agent::now() + 90_000;
    let old = hours_ago(100);
    for (own, mini) in [(ahead, old), (old, ahead), (ahead, ahead)] {
        let sys = air_is_mini();
        hears(&sys, &[says("Air", own), says("Mini", mini)]);
        println!("== exit {}", end(&sys, &["Air"], false));
        assert_eq!(deletes(&sys), Vec::<String>::new());
        assert_eq!(noted_keys(&sys), ["Air"]);
    }
    let sys = air_is_mini();
    let path = Path::new("/fleet.json");
    let mut fleet: serde_json::Value = serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
    fleet["seen"] = serde_json::json!({"Air": ahead});
    sys.add_file(path, fleet.to_string().as_bytes());
    hears(&sys, &[says("Mini", old)]);
    println!("== exit {}", end(&sys, &["Air"], false));
    assert_eq!(deletes(&sys), Vec::<String>::new());
}

#[test]
fn a_report_dated_ahead_decides_nothing_about_a_deploy_key() {
    let out = printed!("ahead_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = |name: &str| {
        let start = format!("remains for now, because the last report of {name} is dated ");
        let parts = out.split(&start).skip(1);
        parts
            .filter(|p| {
                p[..90].contains(", ahead of the clock of this Mac, so heimr cannot determine")
            })
            .count()
    };
    assert_eq!((why("Air"), why("Mini")), (3, 1), "{out}");
    assert_eq!(out.matches("== exit 1").count(), 4, "{out}");
    let way = "check the clocks of both Macs; `heimr fleet remove Air Mini` removes both names and the key, and `heimr fleet remove Air --delete-key` deletes the key regardless of the reports";
    assert_eq!(out.matches(way).count(), 4, "{out}");
}

#[test]
fn a_date_ahead_changes_nothing_about_what_this_mac_noted() {
    let ahead = agent::now() + 90_000;
    let sys = with_mini(at_github(&[("Air", PROBE), ("Mini", OTHER)]), PROBE_PRINT);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 0, "");
    sys.set_output_after(DELETE, LIST, 0, "[]");
    hears(&sys, &[says("Air", ahead), says("Mini", ahead)]);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn a_name_heimr_noted_as_the_earlier_one_keeps_no_deploy_key() {
    let mini: &[&str] = &["Mini"];
    for (print, noted) in [(None, mini), (Some(PROBE_PRINT), mini), (Some("x"), &[])] {
        let sys = at_github_with_the_key();
        let path = Path::new("/fleet.json");
        let text = sys.file_text(path).unwrap();
        let mut fleet: serde_json::Value = serde_json::from_str(&text).unwrap();
        fleet["renamed"] = serde_json::json!({"Air": {"name": "Mini"}});
        fleet["trusted"] = serde_json::json!({"Air": PROBE_PRINT});
        if let Some(print) = print {
            fleet["trusted"]["Mini"] = print.into();
        }
        sys.add_file(path, fleet.to_string().as_bytes());
        hears(
            &sys,
            &[says("Air", hours_ago(1)), says("Mini", hours_ago(2))],
        );
        assert_eq!(end(&sys, &["Air"], false), 0, "{print:?}");
        assert_eq!(deletes(&sys), [DELETE], "{print:?}");
        assert_eq!(noted_keys(&sys), noted, "{print:?}");
    }
}

#[test]
fn two_macs_with_one_key_scenario() {
    if !child() {
        return;
    }
    let sys = air_is_mini();
    hears(
        &sys,
        &[says("Air", hours_ago(1)), says("Mini", hours_ago(2))],
    );
    println!("== exit {}", end(&sys, &["Air"], false));
}

#[test]
fn two_macs_that_seem_to_share_a_key_are_named_with_the_way_out() {
    let out = printed!("two_macs_with_one_key_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "remains for now, because Mini also signed a report with the key of Air a short while ago, so two Macs seem to share one key",
        "if these are two Macs, run `heimr agent uninstall` and `heimr remote off --forget-keys` on Mini and then `heimr fleet add Mini` here, which gives it a new key; if it is one Mac, `heimr fleet remove Air Mini` removes both names and the key",
        "Something of Air is left.",
        "== exit 1",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
}

#[test]
fn the_last_known_word_counts_when_the_report_is_gone() {
    for (seen, goes) in [(50, true), (5, false)] {
        let sys = air_is_mini();
        let path = Path::new("/fleet.json");
        let mut fleet: serde_json::Value =
            serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
        fleet["seen"] = serde_json::json!({"Air": seen});
        sys.add_file(path, fleet.to_string().as_bytes());
        hears(&sys, &[says("Mini", 20)]);
        assert_eq!(end(&sys, &["Air"], false), 0);
        assert_eq!(!deletes(&sys).is_empty(), goes, "{seen}");
    }
}

#[test]
fn reports_that_prove_nothing_do_not_keep_a_deploy_key() {
    let other = Voice {
        key: OTHER,
        ..says("Mini", 20)
    };
    let own = Voice {
        key: OTHER,
        ..says("Air", 30)
    };
    for own in [says("Air", 5), own] {
        let sys = at_github_with_the_key();
        hears(&sys, &[Voice { ..other }, own]);
        assert_eq!(end(&sys, &["Air"], false), 0);
        assert_eq!(deletes(&sys), [DELETE]);
    }

    let sys = at_github_with_the_key();
    hears(&sys, &[says("Mini", 20)]);
    let verify = "/usr/bin/ssh-keygen -Y verify -f /tmp/heimr-report-signers -I report -n heimr-report -s /tmp/heimr-report.sig";
    sys.set_output(verify, 255, "");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn a_mac_that_has_another_deploy_key_under_its_new_name_loses_the_old_one() {
    for (key, goes) in [(OTHER, true), (PROBE, false)] {
        let sys = with_mini(at_github(&[("Air", PROBE), ("Mini", key)]), PROBE_PRINT);
        sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
        sys.set_output(DELETE, 0, "");
        sys.set_output_after(DELETE, LIST, 0, "[]");
        hears(&sys, &[says("Mini", 20)]);
        assert_eq!(end(&sys, &["Air"], false), 0);
        assert_eq!(!deletes(&sys).is_empty(), goes);
        assert_eq!(noted_keys(&sys), ["Mini"]);
    }
}

#[test]
fn a_deploy_key_goes_once_when_both_names_of_the_mac_go() {
    for names in [["Air", "Mini"], ["Mini", "Air"]] {
        let sys = air_is_mini();
        hears(&sys, &[says("Air", 5), says("Mini", 20)]);
        assert_eq!(end(&sys, &names, false), 0);
        assert_eq!(deletes(&sys), [DELETE]);
        assert_eq!(noted_keys(&sys), Vec::<String>::new());
    }
}

#[test]
fn unread_reports_scenario() {
    if !child() {
        return;
    }
    let refused = "fatal: unable to access the repository\n";
    let list = |sys: &FakeSystem| sys.set_output_full(&git(EVERY_REPORT), 128, "", refused);
    let fetch = |sys: &FakeSystem| {
        hears(sys, &[says("Studio", 20)]);
        let fetch = "fetch --quiet --no-tags --no-write-fetch-head --refmap= origin refs/heads/heimr/reports/Studio";
        sys.set_output_full(&git(fetch), 128, "", refused);
    };
    for unread in [&list as &dyn Fn(&FakeSystem), &fetch] {
        let sys = at_github_with_the_key();
        unread(&sys);
        println!("== exit {}", end(&sys, &["Air"], false));
        assert_eq!(deletes(&sys), Vec::<String>::new());
        assert_eq!(noted_keys(&sys), ["Air"]);
        assert!(trusted(&sys, "Air"));
    }
}

#[test]
fn a_deploy_key_stays_while_heimr_cannot_tell_who_uses_it() {
    let out = printed!("unread_reports_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let stays =
        "remains for now, because heimr cannot determine whether that Mac uses it under another name: ";
    let (listing, fetching) = (
        "git ls-remote origin failed: fatal: unable to access",
        "git fetch of the reports from origin failed: fatal: unable to access",
    );
    for why in [listing, fetching] {
        assert!(out.contains(&format!("{stays}{why}")), "{out}");
    }
    assert_eq!(out.matches("== exit 1").count(), 2, "{out}");
}

#[test]
fn one_unfetched_report_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    let moved = "moved\trefs/heads/heimr/reports/Air\n";
    sys.set_output(
        &git("ls-remote origin refs/heads/heimr/reports/Air"),
        0,
        moved,
    );
    let prune = "fetch --quiet --no-tags --no-write-fetch-head --prune origin ";
    let one = "fetch --quiet --no-tags --no-write-fetch-head origin ";
    for fetch in [prune, one] {
        sys.set_output_prefix(&git(fetch), 128, "");
    }
    hears(&sys, &[says("Air", 20)]);
    end(&sys, &["Air"], false);
}

#[test]
fn a_mac_whose_report_alone_was_not_fetched_is_not_said_to_be_silent() {
    let out = printed!("one_unfetched_report_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let unread = "heimr could not read the last report of Air, so it cannot determine whether remote control is off there or which heimr runs there: its report could not be fetched";
    assert!(out.contains(unread), "{out}");
    assert!(!out.contains("has not said"), "{out}");
}

#[test]
fn no_report_stands_in_the_way_of_deleting_the_key() {
    let names: Vec<String> = (10..30).map(|n| format!("x{n}")).collect();
    let many: Vec<Voice> = names.iter().map(|n| says(n, hours_ago(1))).collect();
    let ahead = vec![says("Air", agent::now() + 90_000), says("Mini", 20)];
    let lately = vec![says("Air", hours_ago(2)), says("Mini", hours_ago(3))];
    for (case, voices) in [
        ("newer", vec![says("Mini", hours_ago(1))]),
        ("unknown", vec![says("Büro Mac", hours_ago(1))]),
        ("two Macs", lately),
        ("ahead", ahead),
        ("many", many),
    ] {
        let sys = air_is_mini();
        hears(&sys, &voices);
        assert_eq!(cuts_off(&sys, &["Air"]), 0, "{case}");
        assert_eq!(deletes(&sys), [DELETE], "{case}");
        assert!(!trusted(&sys, "Air"), "{case}");
        assert!(!text(&sys).contains("machine.Air"), "{case}");
    }
    let sys = at_github_with_the_key();
    sys.set_output(&git(EVERY_REPORT), 128, "");
    assert_eq!(cuts_off(&sys, &["Air"]), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn the_deploy_key_goes_before_the_report_that_could_come_back_with_it() {
    let sys = at_github_with_the_key();
    let look = git("ls-remote origin refs/heads/heimr/reports/Air");
    sys.set_output(&look, 0, "abc\trefs/heads/heimr/reports/Air\n");
    assert_eq!(end(&sys, &["Air"], false), 1);
    let calls = sys.calls();
    let first = |part: &str| calls.iter().position(|call| call.contains(part)).unwrap();
    assert!(first(DELETE) < first(" push "), "{calls:?}");
}

#[test]
fn key_of_two_deleted_scenario() {
    if !child() {
        return;
    }
    let shared = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
    for sys in [air_is_mini(), shared] {
        sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
        sys.set_output(DELETE, 0, "");
        sys.set_output_after(DELETE, LIST, 0, "[]");
        println!("== exit {}", cuts_off(&sys, &["Air"]));
        assert_eq!(deletes(&sys), [DELETE]);
    }
}

#[test]
fn a_key_deleted_on_request_names_who_else_loses_it() {
    let out = printed!("key_of_two_deleted_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let lost = "the deploy key is also the one of Mini, which loses its access with it; run `heimr agent uninstall` and `heimr remote off --forget-keys` on Mini and then `heimr fleet add Mini` here, which gives it a new one";
    assert_eq!(out.matches(lost).count(), 2, "{out}");
    assert_eq!(out.matches("== exit 0").count(), 2, "{out}");
}

#[test]
fn key_of_another_mac_on_request_scenario() {
    if !child() {
        return;
    }
    let sys = with_mini(at_github(&[("Mini", PROBE)]), PROBE_PRINT);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 0, "");
    println!("== exit {}", cuts_off(&sys, &["Air"]));
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert_eq!(noted_keys(&sys), ["Mini"]);
}

#[test]
fn delete_key_leaves_the_key_noted_for_a_mac_with_the_same_report_key() {
    let out = printed!("key_of_another_mac_on_request_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "== exit 1",
        "heimr did not note its key when it was added",
        "delete the deploy key of Air at https://github.com/me/cfg/settings/keys, or that Mac can still read and write the repository; its title is \"heimr agent Air\"",
        "; Air can read and write the repository until that key has been deleted",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    for part in ["also the one of", "keeps its note"] {
        assert!(!out.contains(part), "{part}: {out}");
    }
}

#[test]
fn delete_key_takes_the_key_noted_before_heimr_renamed_the_mac() {
    let sys = at_github(&[("Mini", PROBE)]);
    let path = Path::new("/fleet.json");
    let mut fleet: serde_json::Value = serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
    fleet["trusted"] = serde_json::json!({"Air": PROBE_PRINT});
    fleet["renamed"]["Air"] = serde_json::json!({"name": "Mini", "ended": false});
    sys.add_file(path, fleet.to_string().as_bytes());
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 0, "");
    sys.set_output_after(DELETE, LIST, 0, "[]");
    assert_eq!(cuts_off(&sys, &["Air"]), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn key_to_delete_by_hand_scenario() {
    if !child() {
        return;
    }
    for noted in [&[("Air", PROBE)][..], &[]] {
        let sys = controls(noted, "git@github.com:me/cfg.git");
        sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
        let login = "To receive started with GitHub CLI, please run: gh auth login\n";
        sys.set_output_full(LIST, 4, "", login);
        for run in 1..3 {
            hears(&sys, &[says("x1", hours_ago(1))]);
            println!("== run {run} exit {}", cuts_off(&sys, &["Air"]));
        }
        assert!(!text(&sys).contains("machine.Air"));
        println!("== then exit {}", end(&sys, &["Air"], false));
        let (ctx, _) = load(&sys);
        let kept = remote::knows_mac(&ctx, "Air").unwrap();
        assert_eq!(kept, !noted.is_empty());
    }
    let sys = at_github_with_the_key();
    sys.set_output_full(LIST, 1, "", "error connecting to api.github.com\n");
    println!("== no answer {}", cuts_off(&sys, &["Air"]));
}

#[test]
fn a_key_heimr_cannot_delete_on_request_is_no_success() {
    let out = printed!("key_to_delete_by_hand_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "delete the deploy key of Air at https://github.com/me/cfg/settings/keys, or that Mac can still read and write the repository",
        "its title is \"heimr agent Air\" with the fingerprint SHA256:",
        "if it is deleted by hand, heimr cannot see that it has been removed; `heimr fleet remove Air` ends the control then",
        "if it is deleted by hand, heimr keeps its note of the key until it can see that it has been removed; `heimr fleet remove Air` checks again once gh or glab has a login or a token is set, and `heimr fleet remove Air --key-deleted` ends the control without a check",
        "== then exit 1",
        "== then exit 0",
        "Something of Air is left.",
        "\"heimr fleet remove Air --delete-key\" tries the rest again",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    assert_eq!(out.matches("== no answer 1").count(), 1, "{out}");
    let page = "delete the deploy key of Air at https://github.com/me/cfg/settings/keys";
    assert_eq!(out.matches(page).count(), 7, "{out}");
    for part in ["== run 1 exit 1", "== run 2 exit 1"] {
        assert_eq!(out.matches(part).count(), 2, "{part}: {out}");
    }
}

#[test]
fn shared_key_scenario() {
    if child() {
        let sys = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
        end(&sys, &["Air"], false);
    }
}

#[test]
fn a_mac_that_keeps_its_way_in_is_not_passed_over_in_silence() {
    let out = printed!("shared_key_scenario");
    assert!(out.contains("Mini uses the same one"), "{out}");
}

#[test]
fn a_key_that_stays_at_the_host_keeps_the_mac_for_a_second_run() {
    let sys = at_github(&[("Air", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output("gh repo deploy-key delete 12 --repo me/cfg", 0, "");
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert!(trusted(&sys, "Air"));
}

fn at_forgejo(web: Option<&str>, host: Option<&str>) -> FakeSystem {
    forgejo_at("git@git.example.com:me/cfg.git", web, host)
}

fn forgejo_at(url: &str, web: Option<&str>, host: Option<&str>) -> FakeSystem {
    let sys = controls(&[("Air", PROBE)], url);
    let shown = "hostname git.example.com\nport 22\n";
    sys.set_output("ssh -G git@git.example.com", 0, shown);
    sys.set_output("ssh -G git@Git.Example.com", 0, shown);
    sys.set_output("ssh -G git@10.0.0.1", 0, "hostname 10.0.0.1\nport 22\n");
    for forge in ["ssh -G forge", "ssh -G git@forge"] {
        sys.set_output(forge, 0, "hostname 10.0.0.1\nport 2222\n");
    }
    sys.set_variable("FORGEJO_TOKEN", "s3cret");
    let text = sys.file_text(Path::new("/fleet.json")).unwrap();
    let mut fleet: serde_json::Value = serde_json::from_str(&text).unwrap();
    for (key, value) in [("web", web), ("web_host", host)] {
        if let Some(value) = value {
            fleet[key] = value.into();
        }
    }
    if host.is_some() {
        fleet["web_confirmed"] = true.into();
    }
    sys.add_file(Path::new("/fleet.json"), fleet.to_string().as_bytes());
    sys
}

#[test]
fn a_forgejo_key_goes_with_the_token_off_the_command_line() {
    let sys = at_forgejo(Some("https://git.example.com"), Some("git.example.com"));
    let keys = "https://git.example.com/api/v1/repos/me/cfg/keys";
    let list = format!("curl -gfsS --max-time 20 -K - -X GET {keys}?limit=50&page=1");
    let next = format!("curl -gfsS --max-time 20 -K - -X GET {keys}?limit=50&page=2");
    let delete = format!("curl -gfsS --max-time 20 -K - -X DELETE {keys}/12");
    sys.set_output(&list, 0, listed(&[(7, OTHER)]));
    sys.set_output(&next, 0, listed(&[(12, PROBE)]));
    sys.set_output(&delete, 0, "");
    sys.set_output_after(&delete, &next, 0, "[]");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), std::slice::from_ref(&delete));
    assert!(!sys.calls().iter().any(|c| c.contains("s3cret")));
    let config = String::from_utf8(sys.input_of(&delete).unwrap()).unwrap();
    assert_eq!(config, "header = \"Authorization: token s3cret\"\n");
}

fn stays_without_a_token(web: Option<&str>, host: Option<&str>) {
    let sys = at_forgejo(web, host);
    sys.set_output_prefix("curl ", 0, listed(&[(12, PROBE)]));
    kept_without_a_token(&sys);
}

fn kept_without_a_token(sys: &FakeSystem) {
    assert_eq!(end(sys, &["Air"], false), 1);
    assert!(!sys.called("curl"), "{:?}", sys.calls());
    let (ctx, _) = load(sys);
    assert!(remote::load_fleet(&ctx).deploy_keys.contains_key("Air"));
}

#[test]
fn after_a_move_no_token_goes_to_the_web_address_of_the_earlier_git_host() {
    stays_without_a_token(Some("https://old.example.com"), Some("old.example.com"));
}

#[test]
fn looking_for_a_deploy_key_sends_no_token_to_a_guessed_web_address() {
    stays_without_a_token(None, None);
}

#[test]
fn a_web_address_noted_without_its_git_host_gets_no_token() {
    stays_without_a_token(Some("https://git.example.com"), None);
}

#[test]
fn an_https_remote_alone_is_no_leave_to_send_a_token() {
    let sys = controls(&[("Air", PROBE)], "https://git.example.com/me/cfg.git");
    sys.set_variable("FORGEJO_TOKEN", "s3cret");
    kept_without_a_token(&sys);
}

#[test]
fn without_a_terminal_no_token_leaves_before_the_answer() {
    for (web, host) in [
        (Some("https://old.example.com"), Some("old.example.com")),
        (Some("https://old.example.com"), None),
        (None, None),
    ] {
        let sys = at_forgejo(web, host);
        let (ctx, _) = load(&sys);
        let names = ["Air".to_string()];
        let asked = Remove {
            names: &names,
            web: None,
            keep_section: false,
            delete_key: false,
            key_deleted: false,
            yes: false,
        };
        assert_eq!(remove(&ctx, &asked).unwrap(), 2);
        assert!(!sys.called("curl"), "{:?}", sys.calls());
        assert!(trusted(&sys, "Air"));
    }
}

fn sends_the_token(url: &str, pushes: Option<&str>, host: &str) -> bool {
    let sys = forgejo_at(url, Some("https://git.example.com"), Some(host));
    if let Some(pushes) = pushes {
        sys.set_output(&git("remote get-url --push --all origin"), 0, pushes);
    }
    sys.set_output_prefix("curl ", 0, "[]");
    let code = end(&sys, &["Air"], false);
    let sent = sys.called("curl");
    assert_eq!(code, i32::from(!sent));
    sent
}

#[test]
fn a_confirmed_web_address_counts_for_one_git_host_and_port() {
    for (url, host) in [
        ("git@git.example.com:me/cfg.git", "git.example.com"),
        ("ssh://git@git.example.com:22/me/cfg.git", "git.example.com"),
        ("https://Git.Example.com/me/cfg.git", "git.example.com:443"),
        ("https://git.example.com:443/a/b.git", "git.example.com:443"),
        ("ssh://git@10.0.0.1:2222/me/cfg.git", "10.0.0.1:2222"),
        ("[git@10.0.0.1:2222]:me/cfg.git", "10.0.0.1:2222"),
        ("forge:me/cfg.git", "10.0.0.1:2222"),
    ] {
        assert!(sends_the_token(url, None, host), "{url} {host}");
    }
    for (url, host) in [
        ("ssh://git@10.0.0.1:3333/me/cfg.git", "10.0.0.1"),
        ("ssh://git@10.0.0.1:3333/me/cfg.git", "10.0.0.1:2222"),
        ("[git@10.0.0.1:3333]:me/cfg.git", "10.0.0.1:2222"),
        ("ssh://git@forge:3333/me/cfg.git", "10.0.0.1:2222"),
        ("git@10.0.0.1:me/cfg.git", "10.0.0.1:2222"),
        ("forge:me/cfg.git", "10.0.0.1"),
        ("https://10.0.0.1:3333/me/cfg.git", "10.0.0.1"),
        ("https://10.0.0.1/me/cfg.git", "10.0.0.1"),
        ("http://10.0.0.1/me/cfg.git", "10.0.0.1:443"),
        ("ssh://git@[2001:db8::1]:3333/me/cfg.git", "2001:db8::1"),
    ] {
        assert!(!sends_the_token(url, None, host), "{url} {host}");
    }
}

#[test]
fn a_confirmed_web_address_counts_only_while_pushes_go_where_they_went() {
    let url = "git@git.example.com:me/cfg.git";
    let old = "git.example.com";
    let both = "git.example.com and 10.0.0.1:2222";
    let mirror = "git@git.example.com:me/cfg.git\nforge:me/cfg.git\n";
    for (pushes, host, sent) in [
        ("git@Git.Example.com:me/cfg.git", old, true),
        ("no_push", old, true),
        ("forge:me/cfg.git", old, false),
        (mirror, old, false),
        (mirror, both, true),
        ("git@10.0.0.1:me/cfg.git", both, false),
    ] {
        let said = sends_the_token(url, Some(pushes), host);
        assert_eq!(said, sent, "{pushes} {host}");
    }
}

#[test]
fn an_address_nobody_said_yes_to_gets_no_token() {
    let sys = at_forgejo(Some("https://git.example.com"), Some("git.example.com"));
    let noted = sys.file_text(Path::new("/fleet.json")).unwrap();
    let noted = noted.replace("\"web_confirmed\":true", "\"web_confirmed\":false");
    sys.add_file(Path::new("/fleet.json"), noted.as_bytes());
    kept_without_a_token(&sys);
}

#[test]
fn the_git_host_is_the_one_git_talks_to_after_instead_of() {
    let sys = at_forgejo(Some("https://old.example.com"), Some("old.example.com"));
    let written = "git@old.example.com:me/cfg.git\n";
    sys.set_output(&git("config --get remote.origin.url"), 0, written);
    sys.set_output(
        "ssh -G git@old.example.com",
        0,
        "hostname old.example.com\n",
    );
    kept_without_a_token(&sys);
}

#[test]
fn the_git_host_is_the_one_ssh_reaches_with_the_user_of_the_address() {
    let sys = at_forgejo(Some("https://git.example.com"), Some("git.example.com"));
    let shown = "hostname git.example.com\nport 22\n";
    sys.set_output("ssh -G git.example.com", 0, shown);
    let moved = "user git\nhostname new.example.com\nport 22\n";
    sys.set_output("ssh -G git@git.example.com", 0, moved);
    kept_without_a_token(&sys);
}

#[test]
fn github_in_capital_letters_is_still_github() {
    for url in [
        "https://GitHub.com/me/cfg.git",
        "ssh://git@GitHub.com/me/cfg.git",
    ] {
        let sys = controls(&[("Air", PROBE)], url);
        sys.set_output("ssh -G git@GitHub.com", 0, "user git\n");
        sys.set_variable("FORGEJO_TOKEN", "s3cret");
        sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
        let delete = "gh repo deploy-key delete 12 --repo me/cfg";
        sys.set_output(delete, 0, "");
        sys.set_output_after(delete, LIST, 0, "[]");
        assert_eq!(end(&sys, &["Air"], false), 0, "{url}");
        assert_eq!(deletes(&sys), [delete]);
    }
}

#[test]
fn after_a_removal_that_left_the_key_an_address_given_with_web_deletes_it() {
    let sys = at_forgejo(Some("https://git.example.com:3000"), None);
    let keys = "https://git.example.com:3000/api/v1/repos/me/cfg/keys";
    let list = format!("curl -gfsS --max-time 20 -K - -X GET {keys}?limit=50&page=1");
    let delete = format!("curl -gfsS --max-time 20 -K - -X DELETE {keys}/12");
    sys.set_output(&list, 0, listed(&[(12, PROBE)]));
    sys.set_output(&delete, 0, "");
    sys.set_output_after(&delete, &list, 0, "[]");
    kept_without_a_token(&sys);
    assert!(!text(&sys).contains("machine.Air"));
    let web = "https://git.example.com:3000/";
    assert_eq!(end_with_web(&sys, &["Air"], web, true).unwrap(), 0);
    assert_eq!(deletes(&sys), [delete]);
    let (ctx, _) = load(&sys);
    let left = remote::load_fleet(&ctx);
    assert!(!left.deploy_keys.contains_key("Air") && !trusted(&sys, "Air"));
}

fn web_notes(sys: &FakeSystem) -> (Option<String>, Option<String>, bool) {
    let (ctx, _) = load(sys);
    let fleet = remote::load_fleet(&ctx);
    (fleet.web, fleet.web_host, fleet.web_confirmed)
}

const NEW_WEB: &str = "https://new.example.com";

#[test]
fn an_address_given_for_a_mac_heimr_does_not_control_gets_no_token_and_is_not_noted() {
    let config = format!("{THREE}\n[machine.Bare]\n");
    for names in [&["Nobody"][..], &["Air", "Nobody"], &["Air", "Bare"]] {
        let sys = at_forgejo(Some("https://old.example.com"), Some("old.example.com"));
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        for at in ["Nobody", "Bare"] {
            let look = git(&format!("ls-remote origin refs/heads/heimr/reports/{at}"));
            sys.set_output(&look, 0, "");
        }
        sys.set_output_prefix("curl ", 0, listed(&[(12, PROBE)]));
        let before = web_notes(&sys);
        let ended = end_with_web(&sys, names, NEW_WEB, true);
        assert!(!matches!(ended, Ok(0)), "{names:?}: {ended:?}");
        assert!(!sys.called("curl"), "{names:?}: {:?}", sys.calls());
        assert_eq!(web_notes(&sys), before, "{names:?}");
    }
}

fn has_the_key_at(sys: &FakeSystem, web: &str) {
    let keys = format!("{web}/api/v1/repos/me/cfg/keys");
    let list = format!("curl -gfsS --max-time 20 -K - -X GET {keys}?limit=50&page=1");
    let delete = format!("curl -gfsS --max-time 20 -K - -X DELETE {keys}/12");
    sys.set_output(&list, 0, listed(&[(12, PROBE)]));
    sys.set_output(&delete, 0, "");
    sys.set_output_after(&delete, &list, 0, "[]");
}

#[test]
fn unlisted_scenario() {
    if !child() {
        return;
    }
    let sys = at_forgejo(Some("https://git.example.com"), None);
    sys.set_output_prefix("curl ", 0, "[]");
    let before = web_notes(&sys);
    for run in 1..3 {
        let ended = end_with_web(&sys, &["Air"], NEW_WEB, true).unwrap();
        println!("== run {run} exit {ended}");
        assert_eq!(noted_keys(&sys), ["Air"]);
        assert_eq!(web_notes(&sys), before);
    }
    println!("== plain exit {}", end(&sys, &["Air"], false));
    let sys = at_forgejo(Some(NEW_WEB), Some("git.example.com"));
    sys.set_output_prefix("curl ", 0, "[]");
    let ended = end_with_web(&sys, &["Air"], NEW_WEB, true).unwrap();
    println!("== confirmed exit {ended}");
    assert_eq!(noted_keys(&sys), Vec::<String>::new());
    let sys = at_forgejo(Some("https://old.example.com"), Some("git.example.com"));
    sys.set_output_prefix("curl ", 0, "[]");
    let ended = end_with_web(&sys, &["Air"], NEW_WEB, true).unwrap();
    println!("== another exit {ended}");
}

#[test]
fn an_address_nobody_confirmed_does_not_prove_that_the_key_is_gone() {
    let out = printed!("unlisted_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "remains for now, because https://new.example.com does not list it, and this Mac has not confirmed that address for git.example.com";
    assert_eq!(out.matches(why).count(), 3, "{out}");
    for part in [
        "== another exit 1",
        "== run 1 exit 1",
        "== run 2 exit 1",
        "== plain exit 1",
        "== confirmed exit 0",
        "delete the deploy key of Air at https://git.example.com/me/cfg/settings/keys",
        "if it is deleted by hand, heimr keeps its note of the key until a confirmed web address no longer lists it; `heimr fleet remove Air --key-deleted` ends the control without that",
        "\"heimr fleet remove Air\" tries the rest again",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
}

fn notes_keys(sys: &FakeSystem, names: &[&str]) {
    let path = Path::new("/fleet.json");
    let mut fleet: serde_json::Value = serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
    let keys = names.iter().map(|name| (name.to_string(), PROBE.into()));
    fleet["deploy_keys"] = serde_json::Value::Object(keys.collect());
    sys.add_file(path, fleet.to_string().as_bytes());
}

const HELD_UP: [&str; 9] = [
    "alone",
    "shared",
    "continues, heard",
    "continues, unheard",
    "no reports",
    "clock ahead",
    "two Macs",
    "no note",
    "no token",
];

fn held_up(case: &str) -> FakeSystem {
    let sys = at_forgejo(Some("https://old.example.com"), Some("old.example.com"));
    let one = [
        "continues, heard",
        "continues, unheard",
        "clock ahead",
        "two Macs",
    ];
    if one.contains(&case) {
        trusts_as(&sys, "Mini", PROBE_PRINT);
    }
    match case {
        "shared" => notes_keys(&sys, &["Air", "Mini"]),
        "continues, heard" => hears(&sys, &[says("Mini", hours_ago(1))]),
        "no reports" => sys.set_output(&git(EVERY_REPORT), 128, ""),
        "clock ahead" => hears(&sys, &[says("Mini", agent::now() + 90_000)]),
        "two Macs" => hears(
            &sys,
            &[says("Air", hours_ago(1)), says("Mini", hours_ago(2))],
        ),
        "no note" => notes_keys(&sys, &[]),
        "no token" => sys.set_variable("FORGEJO_TOKEN", "no\"token"),
        _ => {}
    }
    sys
}

fn new_web_says(sys: &FakeSystem, answer: &str) {
    let list = format!(
        "curl -gfsS --max-time 20 -K - -X GET {NEW_WEB}/api/v1/repos/me/cfg/keys?limit=50&page=1"
    );
    match answer {
        "lists it" => has_the_key_at(sys, NEW_WEB),
        "lists none" => sys.set_output(&list, 0, "[]"),
        "lists another" => {
            sys.set_output(&list, 0, listed(&[(7, OTHER)]));
            sys.set_output_prefix("curl ", 0, "[]");
        }
        "refuses" => sys.set_output_full(
            &list,
            22,
            "",
            "curl: (22) The requested URL returned error: 403\n",
        ),
        _ => sys.set_output_full(&list, 28, "", "curl: (28) Operation timed out\n"),
    }
}

fn held_up_with_web(case: &str, answer: &str, option: &str) -> (FakeSystem, i32) {
    let sys = held_up(case);
    new_web_says(&sys, answer);
    let (ctx, _) = load(&sys);
    let asked = Remove {
        names: &["Air".to_string()],
        web: Some(NEW_WEB),
        keep_section: false,
        delete_key: option == "--delete-key",
        key_deleted: option == "--key-deleted",
        yes: true,
    };
    let code = remove(&ctx, &asked).unwrap();
    (sys, code)
}

#[test]
fn only_an_address_that_lists_the_key_is_noted_as_confirmed() {
    let old = web_notes(&held_up("alone"));
    let new = (Some(NEW_WEB.into()), Some("git.example.com".into()), true);
    for case in HELD_UP {
        for answer in [
            "lists it",
            "lists none",
            "lists another",
            "refuses",
            "is silent",
        ] {
            for option in ["", "--key-deleted", "--delete-key"] {
                let what = format!("{case}, {answer} {option}");
                let (sys, _) = held_up_with_web(case, answer, option);
                let looked = !["no note", "no token"].contains(&case);
                assert_eq!(sys.called("curl"), looked, "{what}");
                let proven = looked && answer == "lists it";
                let expected = if proven { &new } else { &old };
                assert_eq!(&web_notes(&sys), expected, "{what}");
            }
        }
    }
}

#[test]
fn held_up_scenario() {
    if !child() {
        return;
    }
    for case in HELD_UP {
        println!("== {case}");
        held_up_with_web(case, "lists none", "");
    }
    for answer in ["refuses", "is silent"] {
        println!("== {answer}");
        held_up_with_web("alone", answer, "");
    }
}

#[test]
fn an_address_that_could_not_prove_itself_stays_in_the_command_that_tries_again() {
    let out = printed!("held_up_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let part = |case: &str| {
        let rest = out.split(&format!("== {case} ")).nth(1).unwrap();
        rest.split(" == ").next().unwrap().to_string()
    };
    for (case, reached) in [
        ("shared", "Mini uses the same one"),
        ("continues, heard", "the same Mac also reports as Mini"),
        (
            "continues, unheard",
            "no report shows whether it still has that name",
        ),
        (
            "no reports",
            "cannot determine whether that Mac uses it under another name",
        ),
        ("clock ahead", "ahead of the clock of this Mac"),
        ("two Macs", "two Macs seem to share one key"),
    ] {
        assert!(part(case).contains(reached), "{case}: {out}");
    }
    let again = format!("`heimr fleet remove Air --web {NEW_WEB}` checks again");
    for case in ["no token", "refuses"] {
        assert!(part(case).contains(&again), "{case}: {out}");
    }
    let page = format!("delete the deploy key of Air at {NEW_WEB}/me/cfg/settings/keys,");
    assert_eq!(out.matches(&page).count(), 3, "{out}");
    let hint = format!("\"heimr fleet remove Air --web {NEW_WEB}\" tries the rest again");
    assert_eq!(out.matches(&hint).count(), 3, "{out}");
}

#[test]
fn the_question_about_the_key_names_the_page_at_the_address_you_gave() {
    let sys = held_up("no token");
    sys.set_answers(&["y", "y"]);
    let before = web_notes(&sys);
    assert_eq!(end_with_web(&sys, &["Air"], NEW_WEB, false).unwrap(), 0);
    let asked = sys.questions();
    let page = format!("Is the deploy key of Air deleted at {NEW_WEB}/me/cfg/settings/keys?");
    assert!(asked[1].contains(&page), "{asked:?}");
    assert_eq!(web_notes(&sys), before);
}

#[test]
fn an_address_given_with_web_is_noted_only_after_a_yes() {
    for (answers, code) in [(&["n"][..], 2), (&[], 2), (&["y"], 0)] {
        let sys = at_forgejo(Some("https://old.example.com"), Some("old.example.com"));
        has_the_key_at(&sys, NEW_WEB);
        sys.set_answers(answers);
        let before = web_notes(&sys);
        let ended = end_with_web(&sys, &["Air"], NEW_WEB, false).unwrap();
        assert_eq!(ended, code, "{answers:?}");
        assert!(sys.called("curl"), "{:?}", sys.calls());
        let new = (Some(NEW_WEB.into()), Some("git.example.com".into()), true);
        let expected = if code == 0 { new } else { before };
        assert_eq!(web_notes(&sys), expected, "{answers:?}");
        assert_eq!(trusted(&sys, "Air"), code != 0);
    }
}

#[test]
fn unanswered_web_scenario() {
    if child() {
        let sys = at_forgejo(None, None);
        sys.set_output_prefix("curl ", 0, listed(&[(12, PROBE)]));
        end_with_web(&sys, &["Air"], NEW_WEB, false).unwrap();
    }
}

#[test]
fn without_a_terminal_the_named_command_still_has_the_address() {
    let out = printed!("unanswered_web_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains("is deleted from the Git host"), "{out}");
    let command = format!("heimr fleet remove Air --web {NEW_WEB} --yes");
    assert!(out.contains(&command), "{out}");
}

#[test]
fn unconfirmed_web_scenario() {
    if child() {
        let sys = at_forgejo(Some("https://old.example.com"), Some("old.example.com"));
        end(&sys, &["Air"], false);
    }
}

#[test]
fn web_with_port_noted_without_its_host_scenario() {
    if child() {
        let sys = at_forgejo(Some("https://git.example.com:3000"), None);
        end(&sys, &["Air"], false);
    }
}

#[test]
fn web_noted_without_its_host_for_an_ip_address_scenario() {
    if child() {
        let web = Some("https://git.example.com");
        let sys = forgejo_at("ssh://git@10.0.0.1:3333/me/cfg.git", web, None);
        end(&sys, &["Air"], true);
    }
}

#[test]
fn an_address_noted_without_its_git_host_still_names_the_page_and_the_command() {
    let words = |out: String| out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = words(printed!("web_with_port_noted_without_its_host_scenario"));
    let page = "at https://git.example.com:3000/me/cfg/settings/keys,";
    let command = "`heimr fleet remove Air --web https://git.example.com:3000` confirms one";
    assert!(out.contains(page) && out.contains(command), "{out}");
    let last = "heimr fleet remove Air --web https://git.example.com:3000\" tries the rest again";
    assert!(out.contains(last), "{out}");
    let out = words(printed!(
        "web_noted_without_its_host_for_an_ip_address_scenario"
    ));
    let page = "heimr noted https://git.example.com/me/cfg/settings/keys as the page for it";
    let command =
        "for 10.0.0.1:3333; `heimr fleet remove Air --keep-section --web <URL>` confirms one";
    assert!(out.contains(page) && out.contains(command), "{out}");
}

#[test]
fn a_token_that_stays_here_is_explained_with_the_page_of_the_git_host_now() {
    let out = printed!("unconfirmed_web_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains(
            "because heimr sends the token only over HTTPS and only to a web address that was confirmed for git.example.com; `heimr fleet remove Air --web https://git.example.com` confirms one"
        ),
        "{out}"
    );
    assert!(
        out.contains("at https://git.example.com/me/cfg/settings/keys,"),
        "{out}"
    );
    assert!(!out.contains("old.example.com"), "{out}");
    let by_hand =
        "heimr keeps its note of the key until a confirmed web address no longer lists it";
    assert!(out.contains(by_hand), "{out}");
}

#[test]
fn old_web_noted_without_its_host_scenario() {
    if child() {
        let sys = at_forgejo(Some("https://old.example.com"), None);
        end(&sys, &["Air"], false);
    }
}

#[test]
fn a_page_that_may_be_of_an_earlier_git_host_is_not_given_as_the_place_of_the_key() {
    let out = printed!("old_web_noted_without_its_host_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let place =
        "delete the deploy key of Air in the settings of the repository on git.example.com, or";
    assert!(out.contains(place), "{out}");
    let doubt = "heimr noted https://old.example.com/me/cfg/settings/keys as the page for it, and cannot determine";
    assert!(out.contains(doubt), "{out}");
    assert!(!out.contains("--web https://old.example.com"), "{out}");
}

#[test]
fn confirmed_plain_http_scenario() {
    if child() {
        let web = Some("http://10.0.0.1:3000");
        let url = "ssh://git@10.0.0.1:3333/me/cfg.git";
        let sys = forgejo_at(url, web, Some("10.0.0.1:3333"));
        end(&sys, &["Air"], false);
        assert!(!sys.called("curl"), "{:?}", sys.calls());
    }
}

#[test]
fn a_confirmed_address_over_plain_http_is_named_as_the_reason() {
    let out = printed!("confirmed_plain_http_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "remains, because heimr sends a token only over HTTPS, and the web address http://10.0.0.1:3000 is plain HTTP";
    assert!(out.contains(why), "{out}");
    assert!(!out.contains("no access"), "{out}");
}

fn asked_of(command: &str) -> String {
    format!("/bin/sh -c {command} \"$@\" {command} -G git@git.example.com")
}

#[test]
fn the_git_host_is_the_one_the_ssh_command_of_git_reaches() {
    let configured = "ssh -F /work/config";
    for (reached, variable, sent) in [
        ("git.example.com", None, true),
        ("new.example.com", None, false),
        ("git.example.com", Some("ssh -F /other"), false),
    ] {
        let sys = at_forgejo(Some("https://git.example.com"), Some("git.example.com"));
        sys.set_output(&git("config --get core.sshCommand"), 0, configured);
        let shown = format!("hostname {reached}\nport 22\n");
        sys.set_output(&asked_of(configured), 0, shown);
        if let Some(command) = variable {
            sys.set_variable("GIT_SSH_COMMAND", command);
            sys.set_output(&asked_of(command), 0, "hostname new.example.com\n");
        }
        sys.set_output_prefix("curl ", 0, "[]");
        end(&sys, &["Air"], false);
        assert_eq!(sys.called("curl"), sent, "{reached} {variable:?}");
    }
}

#[test]
fn a_key_deleted_by_hand_is_done_with_once_the_git_host_can_be_asked() {
    let sys = controls(&[("Air", PROBE)], "git@git.example.com:me/cfg.git");
    let shown = "hostname git.example.com\nport 22\n";
    sys.set_output("ssh -G git@git.example.com", 0, shown);
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert_eq!(noted_keys(&sys), ["Air"]);
    assert!(!trusted(&sys, "Air"));
    let notes = sys.file_text(Path::new("/fleet.json")).unwrap();
    let sys = at_forgejo(None, None);
    let mut fleet: serde_json::Value = serde_json::from_str(&notes).unwrap();
    fleet["web"] = "https://git.example.com".into();
    fleet["web_host"] = "git.example.com".into();
    fleet["web_confirmed"] = true.into();
    sys.add_file(Path::new("/fleet.json"), fleet.to_string().as_bytes());
    sys.set_output_prefix("curl ", 0, "[]");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(noted_keys(&sys), Vec::<String>::new());
}

#[test]
fn without_a_note_or_a_git_host_no_deploy_key_holds_up_the_removal() {
    let github = "git@github.com:me/cfg.git";
    for (noted, url) in [(&[][..], github), (&[("Air", PROBE)], "/backup/cfg.git")] {
        let sys = controls(noted, url);
        sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
        sys.set_output_full(LIST, 4, "", "please run: gh auth login\n");
        assert_eq!(end(&sys, &["Air"], false), 0, "{url}");
        let (ctx, _) = load(&sys);
        assert!(!remote::knows_mac(&ctx, "Air").unwrap(), "{url}");
    }
}

#[test]
fn a_gitlab_key_goes_through_glab() {
    let sys = controls(&[("Air", PROBE)], "git@gitlab.com:group/sub/cfg.git");
    sys.set_output("ssh -G git@gitlab.com", 0, "hostname gitlab.com\n");
    sys.set_output("glab auth status", 0, "");
    let api = "glab api --hostname gitlab.com";
    let path = "projects/group%2Fsub%2Fcfg/deploy_keys";
    let list = format!("{api} {path}?per_page=50&page=1");
    let delete = format!("{api} --method DELETE {path}/12");
    sys.set_output(&list, 0, listed(&[(12, PROBE)]));
    sys.set_output(&delete, 0, "");
    sys.set_output_after(&delete, &list, 0, "[]");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [delete]);
}

#[test]
fn a_repository_path_that_is_no_plain_path_never_reaches_a_tool() {
    let sys = controls(&[("Air", PROBE)], "git@github.com:--host=evil/cfg.git");
    sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
    sys.set_output("gh auth status", 0, "");
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert!(!sys.called("gh repo"), "{:?}", sys.calls());
}

#[test]
fn a_key_nobody_noted_is_named_with_its_page() {
    let out = printed!("by_hand_scenario");
    assert!(
        out.contains("https://github.com/me/cfg/settings/keys"),
        "{out}"
    );
    assert!(!out.contains("settings/keys/new"), "{out}");
    assert!(out.contains("\"heimr agent Air\""), "{out}");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let noted = "`heimr fleet add Air` takes the note, and heimr can delete the key";
    assert!(words.contains(noted), "{out}");
    assert!(
        out.contains("Air answers over SSH. If no other Mac controls it, run these two there:"),
        "{out}"
    );
}

fn puts(sys: &FakeSystem, commit: &str, path: &str, text: &str) {
    let size = text.len().to_string();
    sys.set_output(&git(&format!("cat-file -s {commit}:{path}")), 0, size);
    sys.set_output(&git(&format!("cat-file blob {commit}:{path}")), 0, text);
}

fn signs_with(sys: &FakeSystem, line: &str) {
    let path = Path::new("/fleet.json");
    let mut fleet: serde_json::Value = serde_json::from_str(&sys.file_text(path).unwrap()).unwrap();
    fleet["signer"] = serde_json::json!({ "line": line });
    sys.add_file(path, fleet.to_string().as_bytes());
}

fn asked_by(sys: &FakeSystem, by: &str) {
    let fetch = "fetch --quiet --no-tags --no-write-fetch-head origin +refs/heads/requests:refs/heimr/requests";
    sys.set_output(&git(fetch), 0, "");
    let tip = "rev-parse --verify --quiet refs/heimr/requests^{commit}";
    sys.set_output(&git(tip), 0, "asked\n");
    let body = serde_json::json!({"heimr": 1, "machines": ["Air"], "command": "plan", "seq": 5,
        "issued": 1, "expires": 2, "by": by});
    puts(sys, "asked", "requests/Air.json", &body.to_string());
    puts(sys, "asked", "requests/Air.json.sig", "sig");
}

fn answered(sys: &FakeSystem, by: &str) {
    hears(sys, &[says("Air", hours_ago(1))]);
    let body = agent::Report {
        machine: "Air".into(),
        key: Some(PROBE.into()),
        at: hours_ago(1),
        answer: Some(agent::Answer {
            seq: 4,
            command: "plan".into(),
            by: by.into(),
            outcome: "done".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let body = serde_json::to_string(&body).unwrap();
    puts(sys, "tipAir", &remote::report_path("Air"), &body);
    let branch = "ls-remote origin refs/heads/heimr/reports/Air";
    sys.set_output(&git(branch), 0, "tipAir\trefs/heads/heimr/reports/Air\n");
}

fn two_control_it(case: &str) -> FakeSystem {
    let sys = at_github_with_the_key();
    signs_with(&sys, OTHER);
    let own = format!(
        "other {}",
        remote::fingerprint(&remote::parse_key(OTHER).unwrap())
    );
    match case {
        "key" => answered(&sys, "office@desk SHA256:abc"),
        "own" => answered(&sys, &own),
        "asked" => {
            sys.set_output_prefix("/usr/bin/ssh-keygen -Y verify", 255, "");
            answered(&sys, &own);
            asked_by(&sys, "Office");
        }
        "renamed" => {
            answered(&sys, &own);
            asked_by(&sys, "OldName");
        }
        _ => {}
    }
    sys
}

fn asked_to_end(sys: &FakeSystem, answer: &str) -> i32 {
    sys.set_answers(&[answer, "no", "spare"]);
    let (mut ctx, _) = load(sys);
    ctx.interactive = true;
    let names = ["Air".to_string()];
    let asked = Remove {
        names: &names,
        web: None,
        keep_section: true,
        delete_key: false,
        key_deleted: false,
        yes: false,
    };
    remove(&ctx, &asked).unwrap()
}

#[test]
fn second_mac_scenarios() {
    if !child() {
        return;
    }
    for case in ["key", "own", "asked", "renamed", "silent"] {
        let sys = two_control_it(case);
        println!("== {case}");
        assert_eq!(asked_to_end(&sys, "no"), 2);
        assert_eq!(sys.questions(), ["End the control of Air? y yes, n no"]);
        assert_eq!(deletes(&sys), Vec::<String>::new());
    }
}

fn in_case(out: &str, case: &str) -> String {
    let (_, rest) = out.split_once(&format!("== {case}\n")).unwrap();
    let rest = rest.split("\n== ").next().unwrap();
    rest.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn what_another_mac_loses_with_the_removal_is_said_before_the_question() {
    let out = printed!("second_mac_scenarios");
    let cut = "as well, and Air can no longer fetch its requests from the repository";
    for case in ["own", "renamed", "silent"] {
        let said = in_case(&out, case);
        let any = "if another Mac controls Air too, it loses the report branch";
        let any = if case == "silent" {
            "if another Mac controls Air too, it loses"
        } else {
            any
        };
        assert!(said.contains(any) && said.contains(cut), "{case}: {said}");
    }
    for known in [
        "the last report of Air answers a request signed with office@desk SHA256:abc, which is not the key this Mac signs with now; if another Mac controls Air too, it loses the report branch and the deploy key",
        "the last request for Air came from Office; if Office or another Mac controls Air too, it loses the report branch, the request and the deploy key",
    ] {
        let known = format!("{known} {cut}");
        assert_eq!(out.matches(&known).count(), 1, "{known}: {out}");
    }
}

fn never_controlled() -> FakeSystem {
    let sys = at_github(&[]);
    sys.set_output_prefix("/usr/bin/ssh-keygen -Y verify", 255, "");
    answered(&sys, "office@desk SHA256:abc");
    let left = serde_json::json!({"trusted": {"Mini": "x"}, "signer": {"line": OTHER}});
    sys.add_file(Path::new("/fleet.json"), left.to_string().as_bytes());
    let branch = "refs/heads/heimr/reports/Air";
    let push = git(&format!(
        "push --quiet --force-with-lease={branch}:tipAir origin :{branch}"
    ));
    sys.set_output(&push, 0, "");
    sys.set_output_after(&push, &git(&format!("ls-remote origin {branch}")), 0, "");
    sys
}

#[test]
fn never_controlled_scenario() {
    if !child() {
        return;
    }
    let sys = never_controlled();
    asked_by(&sys, "Office");
    assert_eq!(asked_to_end(&sys, "no"), 2);
    assert_eq!(
        sys.questions(),
        ["Delete what the repository holds for Air? y yes, n no"]
    );
    let sys = never_controlled();
    assert_eq!(end(&sys, &["Air"], true), 0);
    assert!(sys.called(&git("push --quiet --force-with-lease")));
}

#[test]
fn unknown_mac_scenario() {
    if !child() {
        return;
    }
    println!("== no section");
    let sys = never_controlled();
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n");
    assert_eq!(end(&sys, &["Air"], true), 0);
    println!("== delete the key");
    assert_eq!(cuts_off(&never_controlled(), &["Air"]), 1);
}

#[test]
fn a_mac_nothing_is_known_of_still_has_its_key_named() {
    let out = printed!("unknown_mac_scenario");
    let line = "if no Mac uses the deploy key \"heimr agent Air\" any more, under this name or another, delete it at https://github.com/me/cfg/settings/keys";
    assert_eq!(
        in_case(&out, "no section").matches(line).count(),
        1,
        "{out}"
    );
    let cut = in_case(&out, "delete the key");
    let rest =
        "heimr cannot see that it has been removed; `heimr fleet remove Air` deletes the rest then";
    assert!(cut.contains(rest), "{out}");
    assert!(!out.contains("ends the control"), "{out}");
}

#[test]
fn removing_a_mac_this_one_never_controlled_ends_no_control() {
    let out = printed!("never_controlled_scenario");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "this Mac does not control Air; if a Mac still reports as Air, its agent writes the report again",
        "the last request for Air came from Office; if Office or another Mac controls Air, it loses the report branch and the request as well",
        "if another Mac controls Air, it loses the report branch as well",
        "if no Mac uses the deploy key \"heimr agent Air\" any more, under this name or another, delete it at https://github.com/me/cfg/settings/keys",
        "If no Mac controls Air any more, run these two there:",
        "Reports and requests of Air have been removed.",
    ] {
        assert!(words.contains(said), "{said}: {out}");
    }
    for wrong in [
        "no longer controls",
        "answers over SSH",
        "did not note its key",
    ] {
        assert!(!words.contains(wrong), "{wrong}: {out}");
    }
}

#[test]
fn a_mac_that_answers_over_ssh_may_have_an_older_heimr() {
    let out = printed!("by_hand_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "Air answers over SSH. If no other Mac controls it, run these two there: heimr remote off heimr uninstall A heimr there that is older than 0.4.0 does not support the second one; heimr agent uninstall removes its agent.";
    assert!(out.contains(way), "{out}");
}

#[test]
fn by_hand_scenario() {
    if !child() {
        return;
    }
    let sys = at_github(&[]);
    sys.set_output_prefix("ssh ", 0, "");
    sys.set_output("ssh -G git@github.com", 0, "hostname github.com\n");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert!(sys.calls().iter().any(|c| c.ends_with(PROBING)));
    assert!(!sys.called("gh repo"));
}

#[test]
fn a_noted_key_goes_when_the_repository_is_reached_over_https() {
    let sys = controls(&[("Air", PROBE)], "https://me@github.com/me/cfg.git");
    sys.set_output("gh auth status", 0, "");
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    let delete = "gh repo deploy-key delete 12 --repo me/cfg";
    sys.set_output(delete, 0, "");
    sys.set_output_after(delete, LIST, 0, "[]");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [delete]);
}

#[test]
fn unknown_host_scenario() {
    if !child() {
        return;
    }
    for (url, code) in [
        ("/Volumes/disk/cfg.git", 0),
        ("https://me:s3cret@git.example:3000/me/cfg.git", 1),
    ] {
        println!("== {url:.8}");
        let sys = controls(&[("Air", PROBE)], url);
        assert_eq!(end(&sys, &["Air"], false), code);
        assert_eq!(deletes(&sys), Vec::<String>::new());
    }
}

#[test]
fn a_noted_key_heimr_cannot_delete_is_named_whatever_the_remote_is() {
    let out = printed!("unknown_host_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (folder, https) = out.split_once("== https:/").unwrap();
    for part in [folder, https] {
        assert!(
            part.contains(&format!("fingerprint {PROBE_PRINT} remains")),
            "{out}"
        );
        assert!(part.contains("delete the deploy key of Air"), "{out}");
    }
    assert!(
        folder.contains("in the settings of the repository"),
        "{out}"
    );
    assert!(
        https.contains("at https://git.example:3000/me/cfg/settings/keys,"),
        "{out}"
    );
    assert!(!out.contains("s3cret"), "{out}");
}

#[test]
fn without_a_git_host_and_a_noted_key_there_is_no_word_about_one() {
    let sys = controls(&[], "/Volumes/disk/cfg.git");
    assert_eq!(end(&sys, &["Air"], false), 0);
    let out = printed!("no_key_scenario");
    assert!(!out.contains("deploy key of Air"), "{out}");
}

#[test]
fn no_key_scenario() {
    if child() {
        let sys = controls(&[], "/Volumes/disk/cfg.git");
        end(&sys, &["Air"], false);
    }
}

fn book(sys: &FakeSystem, waves: &[&[&str]], stopped: bool) {
    let (ctx, _) = load(sys);
    let waves = waves
        .iter()
        .map(|w| w.iter().map(|m| m.to_string()).collect())
        .collect();
    let terms = Terms {
        way: Way::Repository,
        areas: Vec::new(),
        new: false,
        wait: 0,
        expires: 3600,
        parallel: 4,
        key: None,
    };
    let mut book = Book::new("2".repeat(40), waves, terms);
    book.macs
        .insert("Air".into(), Mac::with(Turn::Done, "applied"));
    book.stopped = stopped.then_some(5);
    book.save(&ctx).unwrap();
}

fn kept(sys: &FakeSystem) -> Option<Book> {
    let (ctx, _) = load(sys);
    Book::load(&ctx).unwrap()
}

#[test]
fn a_rollout_goes_on_without_the_mac() {
    let sys = at_github(&[]);
    book(&sys, &[&["Air"], &["Mini"]], false);
    assert_eq!(end(&sys, &["Air"], false), 0);
    let left = kept(&sys).unwrap();
    assert_eq!(left.waves, [vec![], vec!["Mini".to_string()]]);
    assert!(left.macs.is_empty() && left.is_open());
    assert_eq!(end(&sys, &["Mini"], false), 0);
    assert!(kept(&sys).is_none());
}

#[test]
fn a_mac_whose_name_only_begins_alike_stays_in_the_rollout() {
    let sys = at_github(&[]);
    let config = format!("{THREE}\n[machine.\"Air 2\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    book(&sys, &[&["Air"], &["Air 2", "Mini"]], false);
    assert_eq!(end(&sys, &["Air"], false), 0);
    let left = kept(&sys).unwrap();
    assert_eq!(left.waves[1], ["Air 2", "Mini"]);
}

#[test]
fn a_rename_takes_the_name_in_a_finished_rollout_along() {
    let sys = at_github(&[]);
    book(&sys, &[&["Air"], &["Mini"]], true);
    let (ctx, _) = load(&sys);
    assert_eq!(waves::open_with(&ctx, "Air").unwrap(), None);
    waves::rename(&ctx, "Air", "Büro Mac").unwrap();
    let left = kept(&sys).unwrap();
    assert_eq!(left.waves[0], ["Büro Mac"]);
    assert_eq!(left.macs.keys().collect::<Vec<_>>(), ["Büro Mac"]);
}

#[test]
fn an_open_rollout_stops_a_rename() {
    let sys = at_github(&[]);
    book(&sys, &[&["Air"], &["Mini"]], false);
    let (ctx, _) = load(&sys);
    let rename = heimr::machines::rename::Rename {
        old: "Air",
        new: "Studio",
        yes: true,
        follow: false,
    };
    let why = heimr::machines::rename::machine(&ctx, &rename).unwrap_err();
    let why = format!("{why:#}");
    assert!(why.contains("heimr fleet rollout stop"), "{why}");
    assert_eq!(text(&sys), THREE);
    assert_eq!(kept(&sys).unwrap().waves[0], ["Air"]);
}

#[test]
fn host_key_for_unlock_scenario() {
    if child() {
        for name in ["Air", "Mini"] {
            let sys = at_github(&[]);
            let hosts = Path::new("/Users/test/.ssh/known_hosts.heimr-unlock");
            let line = format!("{} ssh-ed25519 AAAA\n", heimr::power::unlock_alias(name));
            sys.add_file(hosts, line.as_bytes());
            let (ctx, _) = load(&sys);
            let asked = Remove {
                names: &["Air".to_string()],
                keep_section: false,
                delete_key: false,
                key_deleted: false,
                yes: false,
                web: None,
            };
            assert_eq!(remove(&ctx, &asked).unwrap(), 2);
            assert_eq!(sys.file_text(hosts).unwrap(), line);
            println!("NEXT");
        }
    }
}

#[test]
fn the_host_key_for_unlock_is_named_before_the_question() {
    let out = printed!("host_key_for_unlock_scenario");
    let (its, another) = out.split_once("NEXT").unwrap();
    let row = "the host key for heimr fleet unlock is deleted";
    assert!(its.contains(row), "{out}");
    assert!(!another.contains(row), "{out}");
}

#[test]
fn the_host_key_for_unlock_and_the_log_go_too() {
    let sys = at_github(&[]);
    let hosts = Path::new("/Users/test/.ssh/known_hosts.heimr-unlock");
    let (ctx, _) = load(&sys);
    let mine = format!("{} ssh-ed25519 AAAA\n", heimr::power::unlock_alias("Air"));
    let other = format!("{} ssh-ed25519 BBBB\n", heimr::power::unlock_alias("Mini"));
    sys.add_file(hosts, format!("{mine}{other}").as_bytes());
    let log = heimr::fleet::log_path(&ctx, "Air");
    sys.add_file(&log, b"a line\n");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(sys.file_text(hosts).unwrap(), other);
    assert!(!sys.exists(&log));
    assert!(sys.called("/usr/bin/trash"));
}

#[test]
fn only_a_key_heimr_made_is_noted_for_later() {
    let sys = at_github(&[]);
    let (ctx, _) = load(&sys);
    remote::leaving::remember_deploy_key(&ctx, "Air", PROBE).unwrap();
    assert!(remote::load_fleet(&ctx).deploy_keys.is_empty());
    let own = format!("{} heimr agent Air", blob(PROBE));
    remote::leaving::remember_deploy_key(&ctx, "Air", &own).unwrap();
    assert_eq!(remote::load_fleet(&ctx).deploy_keys["Air"], own);
    remote::rename_trust(&ctx, "Air", "Studio").unwrap();
    assert_eq!(remote::load_fleet(&ctx).deploy_keys["Studio"], own);
}

fn silent(sys: &FakeSystem, stderr: &str) {
    sys.set_output_full(LIST, 1, "", stderr);
}

const DELETE: &str = "gh repo deploy-key delete 12 --repo me/cfg";

#[test]
fn a_git_host_that_does_not_answer_keeps_the_noted_key_for_the_next_run() {
    for said in [
        "error connecting to api.github.com\n",
        "HTTP 502: Bad Gateway (https://api.github.com/repos/me/cfg/keys)\n",
        "HTTP 429: too many requests\n",
    ] {
        let sys = at_github(&[("Air", PROBE)]);
        silent(&sys, said);
        assert_eq!(end(&sys, &["Air"], false), 1, "{said}");
        assert_eq!(text(&sys), "[machine.TestMac]\n\n[machine.Mini]\n");
        sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
        sys.set_output(DELETE, 0, "");
        sys.set_output_after(DELETE, LIST, 0, "[]");
        assert_eq!(end(&sys, &["Air"], false), 0, "{said}");
        assert_eq!(deletes(&sys), [DELETE]);
        assert!(!trusted(&sys, "Air"));
    }
}

const REFUSED: &str = "dial tcp 127.0.0.1:443: connect: connection refused";

fn offline_glab() -> FakeSystem {
    let sys = controls(&[("Air", PROBE)], "git@gitlab.com:group/sub/cfg.git");
    sys.set_output("ssh -G git@gitlab.com", 0, "hostname gitlab.com\n");
    let login = format!("gitlab.com\n  x API call failed: Get https://gitlab.com: {REFUSED}\n");
    sys.set_output_full("glab auth status", 1, "", &login);
    let list =
        "glab api --hostname gitlab.com projects/group%2Fsub%2Fcfg/deploy_keys?per_page=50&page=1";
    let said = format!("\n   ERROR  \n\n  Get \"https://gitlab.com/\": {REFUSED}\n");
    sys.set_output_full(list, 1, "", &said);
    sys
}

#[test]
fn offline_glab_scenario() {
    if child() {
        println!("exit {}", end(&offline_glab(), &["Air"], false));
    }
}

#[test]
fn an_offline_glab_is_quoted_without_its_banner() {
    let out = printed!("offline_glab_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains("gave no answer: Get"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn a_tool_that_cannot_check_its_login_keeps_the_noted_key() {
    let sys = at_github(&[("Air", PROBE)]);
    let login = format!("X Failed to log in to github.com using token (GH_TOKEN)\n- The token in GH_TOKEN is invalid.\n- Error: Post https://api.github.com/graphql: {REFUSED}\n");
    sys.set_output_full("gh auth status", 1, "", &login);
    silent(
        &sys,
        &format!("Get \"https://api.github.com/\": {REFUSED}\n"),
    );
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert!(trusted(&sys, "Air"));

    let sys = offline_glab();
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert!(trusted(&sys, "Air"));
}

#[test]
fn a_tool_without_a_login_or_not_installed_leaves_the_key_to_you() {
    let ask = "To receive started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n";
    let none = "You are not logged into any GitHub hosts. To log in, run: gh auth login\n";
    for installed in [true, false] {
        let sys = at_github(&[("Air", PROBE)]);
        sys.set_output_full("gh auth status", 1, "", none);
        sys.set_output_full(LIST, 4, "", ask);
        if !installed {
            sys.without_tool("gh");
        }
        for _ in 0..2 {
            assert_eq!(end(&sys, &["Air"], false), 1, "{installed}");
            assert!(!trusted(&sys, "Air"), "{installed}");
            assert_eq!(noted_keys(&sys), ["Air"], "{installed}");
            assert_eq!(deletes(&sys), Vec::<String>::new());
        }
        let later = at_github_with_the_key();
        let notes = sys.file_text(Path::new("/fleet.json")).unwrap();
        later.add_file(Path::new("/fleet.json"), notes.as_bytes());
        assert_eq!(end(&later, &["Air"], false), 0, "{installed}");
        assert_eq!(deletes(&later), [DELETE]);
        assert_eq!(noted_keys(&later), Vec::<String>::new());
    }
}

#[test]
fn a_git_host_that_hangs_keeps_the_noted_key_too() {
    let sys = at_github(&[("Air", PROBE)]);
    sys.set_output(LIST, 0, listed(&[]));
    sys.hang(LIST);
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert!(trusted(&sys, "Air"));
}

#[test]
fn a_git_host_that_refuses_leaves_the_key_to_you() {
    for said in [
        "HTTP 403: Resource not accessible (https://api.github.com/repos/me/cfg/keys)\n",
        "curl: (22) The requested URL returned error: 404\n",
        "GraphQL: Could not resolve to a Repository\n",
    ] {
        let sys = at_github(&[("Air", PROBE)]);
        silent(&sys, said);
        assert_eq!(end(&sys, &["Air"], false), 1, "{said}");
        assert!(!trusted(&sys, "Air"));
        assert_eq!(noted_keys(&sys), ["Air"], "{said}");
    }
}

const NO_LOGIN: &str = "You are not logged into any GitHub hosts. To log in, run: gh auth login\n";

fn without_a_login(deploy: &[(&str, &str)]) -> FakeSystem {
    let sys = at_github(deploy);
    lose_the_login(&sys);
    sys
}

fn lose_the_login(sys: &FakeSystem) {
    sys.set_output_full("gh auth status", 1, "", NO_LOGIN);
    sys.set_output_full(LIST, 4, "", "please run:  gh auth login\n");
}

fn out_of_reach() -> Vec<(&'static str, FakeSystem, Option<&'static str>)> {
    let missing = at_github(&[("Air", PROBE)]);
    missing.without_tool("gh");
    let refusing = at_github(&[("Air", PROBE)]);
    silent(&refusing, "HTTP 403: Resource not accessible\n");
    let url = "ssh://git@10.0.0.1:3333/me/cfg.git";
    let plain = forgejo_at(url, Some("http://10.0.0.1:3000"), Some("10.0.0.1:3333"));
    let unlisted = at_forgejo(Some("https://git.example.com"), None);
    unlisted.set_output_prefix("curl ", 0, "[]");
    vec![
        ("no login", without_a_login(&[("Air", PROBE)]), None),
        ("no gh", missing, None),
        ("refused", refusing, None),
        ("plain HTTP", plain, None),
        ("unconfirmed", at_forgejo(None, None), None),
        ("unlisted", unlisted, Some(NEW_WEB)),
    ]
}

#[test]
fn a_key_you_say_is_deleted_ends_the_control_where_heimr_cannot_look() {
    for again in [false, true] {
        for (case, sys, web) in out_of_reach() {
            let before = web_notes(&sys);
            if again {
                assert_eq!(end(&sys, &["Air"], false), 1, "{case}");
                assert_eq!(noted_keys(&sys), ["Air"], "{case}");
            }
            assert_eq!(told_gone(&sys, &["Air"], web, true), 0, "{case}");
            assert_eq!(noted_keys(&sys), Vec::<String>::new(), "{case}");
            assert!(!trusted(&sys, "Air"), "{case}");
            assert_eq!(deletes(&sys), Vec::<String>::new(), "{case}");
            assert_eq!(web_notes(&sys), before, "{case}");
        }
    }
}

#[test]
fn a_way_out_after_delete_key_without_a_login() {
    let sys = without_a_login(&[("Air", PROBE)]);
    hears(&sys, &[says("Studio", hours_ago(1))]);
    assert_eq!(told_gone(&sys, &["Air"], None, true), 1);
    assert!(trusted(&sys, "Air"));
    assert_eq!(cuts_off(&sys, &["Air"]), 1);
    assert_eq!(noted_keys(&sys), ["Air"]);
    assert_eq!(told_gone(&sys, &["Air"], None, true), 0);
    assert_eq!(noted_keys(&sys), Vec::<String>::new());
}

#[test]
fn told_gone_scenario() {
    if !child() {
        return;
    }
    let show = |what: &str, code: i32| println!("== {what} exit {code}");
    for (case, sys, web) in out_of_reach() {
        show(case, told_gone(&sys, &["Air"], web, true));
    }
    let sys = without_a_login(&[]);
    show("without a note", told_gone(&sys, &["Air"], None, true));
    let sys = without_a_login(&[("Air", PROBE)]);
    show("nobody to ask", told_gone(&sys, &["Air"], None, false));
    hears(&sys, &[says("Studio", hours_ago(1))]);
    show("stranger", told_gone(&sys, &["Air"], None, true));
    let sys = without_a_login(&[("Air", PROBE), ("Mini", PROBE)]);
    show("shared", told_gone(&sys, &["Air"], None, true));
    assert_eq!(noted_keys(&sys), ["Mini"]);
}

#[test]
fn heimr_says_that_it_only_took_your_word_for_a_deleted_key() {
    let out = printed!("told_gone_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = format!("\"heimr agent Air\" with the fingerprint {PROBE_PRINT}");
    let row =
        "counts as deleted, because the user confirmed it; heimr cannot check this itself, because";
    let word = "the deploy key of Air counts as deleted, because the user confirmed it";
    assert_eq!(out.matches(row).count(), 8, "{out}");
    assert_eq!(out.matches(word).count(), 7, "{out}");
    assert!(!out.contains("delete the deploy key of Air at"), "{out}");
    assert_eq!(out.matches(&format!("{title} {row}")).count(), 7, "{out}");
    for said in [
        "itself, because heimr did not note its key when it was added heimr.toml",
        "heimr fleet remove Air --key-deleted --yes",
        "heimr fleet remove Air Studio --key-deleted",
        "heimr fleet remove Air --delete-key",
        "because the user confirmed it, and heimr did not check that itself; Mini uses the same one and loses its access with it",
        "`heimr fleet add Mini` here, which gives it a new one",
        "== without a note exit 0",
        "== nobody to ask exit 2",
        "== stranger exit 1",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
    assert!(!out.contains("--delete-key --key-deleted"), "{out}");
    assert!(out.contains("== shared exit 0"), "{out}");
}

#[test]
fn still_listed_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    println!("== exit {}", told_gone(&sys, &["Air"], None, true));
    assert_eq!(noted_keys(&sys), ["Air"]);
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert!(trusted(&sys, "Air"));
    println!("== plain exit {}", end(&sys, &["Air"], false));
    assert_eq!(noted_keys(&sys), Vec::<String>::new());
    assert_eq!(deletes(&sys), [DELETE]);
    let sys = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    println!("== shared exit {}", told_gone(&sys, &["Air"], None, true));
    assert_eq!(noted_keys(&sys), ["Air", "Mini"]);
    assert_eq!(deletes(&sys), Vec::<String>::new());
}

#[test]
fn a_key_the_git_host_still_lists_is_not_gone_because_you_say_so() {
    let out = printed!("still_listed_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "remains for now, because the Git host still lists it",
        "the Git host still lists it; Air can read and write the repository until that key has been deleted, and heimr keeps its note of the key",
        "\"heimr fleet remove Air\" tries the rest again",
        "== exit 1",
        "== plain exit 0",
        "the Git host still lists it, and Mini uses the same one",
        "== shared exit 1",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
}

fn with_offers(sys: &FakeSystem, notes: serde_json::Value) {
    sys.add_file(Path::new("/fleet.json"), notes.to_string().as_bytes());
}

fn file_notes(sys: &FakeSystem) -> serde_json::Value {
    let bytes = sys.read(Path::new("/fleet.json")).unwrap().unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn only_the_offered_key_goes_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    with_offers(&sys, serde_json::json!({"offered_keys": {"Air": [PROBE]}}));
    hears(&sys, &[says("Air", 1798300000)]);
    let tip = "ls-remote origin refs/heads/heimr/reports/Air";
    let there = "tipAir\trefs/heads/heimr/reports/Air\n";
    sys.set_output(&git(tip), 0, there);
    println!("== exit {}", end(&sys, &["Air"], false));
    assert_eq!(deletes(&sys), [DELETE]);
    assert_eq!(text(&sys), THREE);
    assert!(!sys.called("git -C /repo push"), "{:?}", sys.calls());
    assert!(!sys.called("ssh -o"), "{:?}", sys.calls());
    assert_eq!(file_notes(&sys)["offered_keys"], serde_json::Value::Null);
    assert_eq!(file_notes(&sys)["seen"]["Air"], serde_json::Value::Null);
}

#[test]
fn an_unfinished_setup_leaves_only_its_key_to_remove() {
    let out = printed!("only_the_offered_key_goes_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "touches only the deploy key heimr offered for it; its section and its reports remain",
        "Air writes reports into the repository; if another Mac controls it with this key, it loses its access",
        "No deploy key heimr offered for Air is left.",
        "== exit 0",
    ] {
        assert!(flat.contains(part), "{part}: {out}");
    }
    assert!(!flat.contains("remote off"), "{out}");
    assert!(!flat.contains("no longer control"), "{out}");
}

#[test]
fn an_offered_key_nobody_may_look_for_stays_noted() {
    let sys = at_github_with_the_key();
    with_offers(&sys, serde_json::json!({"offered_keys": {"Air": [PROBE]}}));
    silent(&sys, "gh: not allowed\n");
    assert_eq!(end(&sys, &["Air"], false), 1);
    let left = file_notes(&sys);
    assert_eq!(left["offered_keys"], serde_json::json!({"Air": [PROBE]}));
    assert_eq!(left["seen"]["Air"], serde_json::Value::Null);
    assert_eq!(text(&sys), THREE);
}

#[test]
fn the_noted_key_and_the_offered_one_go_together() {
    let sys = at_github(&[("Air", PROBE)]);
    let keys = serde_json::json!({
        "trusted": {"Air": PROBE_PRINT},
        "deploy_keys": {"Air": PROBE},
        "offered_keys": {"Air": [OTHER]},
    });
    with_offers(&sys, keys);
    sys.set_output(LIST, 0, listed(&[(7, OTHER), (12, PROBE)]));
    let other = DELETE.replace(" 12 ", " 7 ");
    sys.set_output(DELETE, 0, "");
    sys.set_output(&other, 0, "");
    sys.set_output_after(DELETE, LIST, 0, listed(&[(7, OTHER)]));
    sys.set_output_after(&other, LIST, 0, "[]");
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE.to_string(), other]);
    assert_eq!(file_notes(&sys)["offered_keys"], serde_json::Value::Null);
    assert_eq!(file_notes(&sys)["trusted"], serde_json::json!({}));
}

#[test]
fn an_unfinished_offer_is_no_other_mac_that_uses_the_key() {
    let sys = at_github_with_the_key();
    let keys = serde_json::json!({
        "trusted": {"Air": PROBE_PRINT},
        "deploy_keys": {"Air": PROBE},
        "offered_keys": {"Mini": [PROBE]},
    });
    with_offers(&sys, keys);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn an_offered_key_that_another_mac_uses_stays() {
    let sys = at_github_with_the_key();
    let keys = serde_json::json!({
        "trusted": {"Mini": PROBE_PRINT},
        "deploy_keys": {"Mini": PROBE},
        "offered_keys": {"Air": [PROBE]},
    });
    with_offers(&sys, keys);
    assert_eq!(end(&sys, &["Air"], false), 0);
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert_eq!(noted_keys(&sys), ["Mini"]);
}

#[test]
fn an_offered_key_goes_along_with_a_new_name() {
    let sys = at_github_with_the_key();
    with_offers(&sys, serde_json::json!({"offered_keys": {"Air": [PROBE]}}));
    let (ctx, _) = load(&sys);
    remote::rename_trust(&ctx, "Air", "Studio").unwrap();
    let keys = serde_json::json!({"Studio": [PROBE]});
    assert_eq!(file_notes(&sys)["offered_keys"], keys);
}

#[test]
fn what_becomes_of_the_trust_scenario() {
    if !child() {
        return;
    }
    let show = |what: &str, sys: &FakeSystem, told: bool| {
        println!("== {what}");
        let code = match told {
            true => told_gone(sys, &["Air"], None, true),
            false => end(sys, &["Air"], false),
        };
        println!("exit {code} trusted {}", trusted(sys, "Air"));
    };
    show("gone", &at_github_with_the_key(), false);
    show("listed", &at_github_with_the_key(), true);
    let sys = at_github_with_the_key();
    silent(&sys, "error connecting to api.github.com\n");
    show("silent", &sys, false);
    let sys = at_github_with_the_key();
    sys.set_output(&git(EVERY_REPORT), 128, "");
    show("no reports", &sys, false);
    let sys = at_github_with_the_key();
    let branch = "ls-remote origin refs/heads/heimr/reports/Air";
    sys.set_output(&git(branch), 128, "");
    show("no repository", &sys, false);
    show("no login", &without_a_login(&[("Air", PROBE)]), false);
    let sys = at_github_with_the_key();
    sys.set_output(DELETE, 1, "");
    show("refused", &sys, false);
}

#[test]
fn the_preview_says_whether_the_reports_go_on_counting() {
    let out = printed!("what_becomes_of_the_trust_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let part = |head: &str| {
        let from = out.find(&format!("== {head} ")).unwrap() + 3;
        let rest = &out[from..];
        rest[..rest.find("== ").unwrap_or(rest.len())].to_string()
    };
    for case in ["gone", "no login"] {
        let said = part(case);
        assert!(said.contains("no longer count"), "{said}");
        assert!(said.contains("trusted false"), "{said}");
    }
    for (case, until) in [
        ("listed", "the deploy key has been removed"),
        ("silent", "the deploy key has been removed"),
        ("no reports", "the deploy key has been removed"),
        ("no repository", "heimr can access the repository"),
    ] {
        let said = part(case);
        assert!(
            said.contains(&format!("still count until {until}")),
            "{said}"
        );
        assert!(!said.contains("no longer count"), "{said}");
        assert!(said.contains("exit 1 trusted true"), "{said}");
    }
    let refused = part("refused");
    assert!(
        refused.contains("Air: its reports still count here until the rest has been removed"),
        "{refused}"
    );
    assert!(refused.contains("exit 1 trusted true"), "{refused}");
}

#[test]
fn your_word_does_not_count_while_the_git_host_or_the_reports_do_not_answer() {
    let sys = at_github(&[("Air", PROBE)]);
    silent(&sys, "error connecting to api.github.com\n");
    assert_eq!(told_gone(&sys, &["Air"], None, true), 1);
    assert_eq!(noted_keys(&sys), ["Air"]);
    let sys = without_a_login(&[("Air", PROBE)]);
    sys.set_output(&git(EVERY_REPORT), 128, "");
    assert_eq!(told_gone(&sys, &["Air"], None, true), 1);
    assert_eq!(noted_keys(&sys), ["Air"]);
}

#[test]
fn a_mac_that_goes_on_keeps_its_note_whatever_you_say_about_the_key() {
    let sys = air_is_mini();
    lose_the_login(&sys);
    hears(
        &sys,
        &[says("Mini", hours_ago(1)), says("Air", hours_ago(2))],
    );
    assert_eq!(told_gone(&sys, &["Air"], None, true), 0);
    assert_eq!(noted_keys(&sys), ["Mini"]);
}

const DELETED: &str =
    "Is the deploy key of Air deleted at https://github.com/me/cfg/settings/keys?";

#[test]
fn a_person_is_asked_once_whether_the_key_is_deleted() {
    for (answers, code) in [
        (&["y", "y"][..], 0),
        (&["y", "n"], 1),
        (&["y", ""], 1),
        (&["y"], 1),
    ] {
        let sys = without_a_login(&[("Air", PROBE)]);
        sys.set_answers(answers);
        assert_eq!(asks(&sys, &["Air"], false), code, "{answers:?}");
        let left = if code == 0 { &[][..] } else { &["Air"] };
        assert_eq!(noted_keys(&sys), left, "{answers:?}");
        let asked = sys.questions();
        let there = asked.iter().filter(|q| q.contains(DELETED)).count();
        assert_eq!(there, answers.len() - 1, "{asked:?}");
    }
    let sys = without_a_login(&[("Air", PROBE), ("Mini", OTHER)]);
    sys.set_answers(&["y", "y"]);
    assert_eq!(asks(&sys, &["Air", "Mini"], false), 0);
    let asked = sys.questions();
    assert!(
        asked[1].contains("Are the deploy keys of Air, Mini deleted at"),
        "{asked:?}"
    );
    assert_eq!(asked.len(), 2, "{asked:?}");
}

#[test]
fn nobody_is_asked_about_a_key_heimr_can_look_for_or_was_told_to_delete() {
    let sys = without_a_login(&[("Air", PROBE)]);
    sys.set_answers(&["y", "y"]);
    assert_eq!(end(&sys, &["Air"], false), 1);
    assert_eq!(sys.questions(), Vec::<String>::new());
    let cases = [
        (without_a_login(&[("Air", PROBE)]), true, 1),
        (at_github_with_the_key(), false, 0),
        (at_forgejo(None, None), false, 1),
        (without_a_login(&[]), false, 0),
    ];
    for (sys, delete_key, code) in cases {
        sys.set_answers(&["y", "y"]);
        assert_eq!(asks(&sys, &["Air"], delete_key), code);
        assert_eq!(sys.questions().len(), 1, "{:?}", sys.questions());
    }
}

fn asks(sys: &FakeSystem, names: &[&str], delete_key: bool) -> i32 {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let asked = Remove {
        names: &names,
        web: None,
        keep_section: false,
        delete_key,
        key_deleted: false,
        yes: false,
    };
    remove(&ctx, &asked).unwrap()
}

#[test]
fn half_done_scenario() {
    if !child() {
        return;
    }
    let sys = at_github(&[("Air", PROBE)]);
    silent(&sys, "error connecting to api.github.com\n");
    println!("exit {}", end(&sys, &["Air", "Mini"], false));
    println!("SECOND");
    println!("exit {}", end(&sys, &["Air"], false));
}

#[test]
fn only_the_mac_with_something_left_is_named_for_the_second_run() {
    let out = printed!("half_done_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains("gave no answer: error connecting"), "{out}");
    assert!(out.contains("heimr keeps its note of the key"), "{out}");
    assert!(
        out.contains("This Mac no longer controls Mini. Something of Air is left."),
        "{out}"
    );
    assert!(out.contains("heimr fleet remove Air"), "{out}");
    assert!(!out.contains("fleet remove Air Mini"), "{out}");
    assert_eq!(out.matches("exit 1").count(), 2, "{out}");
}

#[test]
fn a_key_only_leaving_macs_share_goes_once() {
    for names in [["Air", "Mini"], ["Mini", "Air"]] {
        let sys = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
        sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
        sys.set_output(DELETE, 0, "");
        sys.set_output_after(DELETE, LIST, 0, "[]");
        assert_eq!(end(&sys, &names, false), 0);
        assert_eq!(deletes(&sys), [DELETE], "{names:?}");
    }
}

#[test]
fn a_shared_key_that_stays_at_the_host_is_not_forgotten() {
    let sys = at_github(&[("Air", PROBE), ("Mini", PROBE)]);
    sys.set_output(LIST, 0, listed(&[(12, PROBE)]));
    sys.set_output(DELETE, 1, "");
    assert_eq!(end(&sys, &["Air", "Mini"], false), 1);
    let (ctx, _) = load(&sys);
    let keys = remote::load_fleet(&ctx).deploy_keys;
    assert_eq!(keys.keys().collect::<Vec<_>>(), ["Mini"]);
}

fn leaves_a_rollout(gone: &[&str], keep_section: bool, stopped: bool) {
    let sys = at_github(&[]);
    book(&sys, &[&["Air"], &["Mini"]], stopped);
    assert_eq!(end(&sys, gone, keep_section), 0);
}

#[test]
fn open_rollout_scenario() {
    if child() {
        leaves_a_rollout(&["Air"], false, false);
    }
}

#[test]
fn open_rollout_and_section_stays_scenario() {
    if child() {
        leaves_a_rollout(&["Air"], true, false);
    }
}

#[test]
fn stopped_rollout_scenario() {
    if child() {
        leaves_a_rollout(&["Air"], false, true);
    }
}

#[test]
fn rollout_without_anybody_scenario() {
    if child() {
        leaves_a_rollout(&["Air", "Mini"], false, false);
    }
}

#[test]
fn a_removal_says_that_an_open_rollout_ends_with_it() {
    let ends = "cannot continue once this removal is pushed";
    let out = printed!("open_rollout_scenario");
    assert!(out.contains(ends), "{out}");
    for quiet in [
        "open_rollout_and_section_stays_scenario",
        "stopped_rollout_scenario",
        "rollout_without_anybody_scenario",
    ] {
        let out = printed!(quiet);
        assert!(out.contains("no longer controls Air"), "{out}");
        assert!(!out.contains(ends), "{out}");
    }
}

#[test]
fn renamed_since_scenario() {
    if child() {
        let line = format!("{} heimr agent Six", blob(PROBE));
        let sys = controls(&[("Air", &line)], "/Volumes/disk/cfg.git");
        end(&sys, &["Air"], false);
    }
}

#[test]
fn a_key_to_delete_by_hand_has_the_title_from_before_a_rename() {
    let out = printed!("renamed_since_scenario");
    let title = format!("\"heimr agent Six\" with the fingerprint {PROBE_PRINT}");
    assert!(out.contains(&title), "{out}");
}

#[test]
fn an_offer_without_a_known_host_scenario() {
    if !child() {
        return;
    }
    for url in [
        "forge:me/cfg.git",
        "git@forge:me/cfg.git",
        "forge:cfg.git",
        "/Volumes/disk/cfg.git",
    ] {
        println!("== {url}");
        let sys = controls(&[], url);
        for forge in ["ssh -G forge", "ssh -G git@forge"] {
            sys.set_output(forge, 0, "hostname 10.0.0.1\nport 2222\n");
        }
        with_offers(&sys, serde_json::json!({"offered_keys": {"Air": [PROBE]}}));
        assert_eq!(end(&sys, &["Air"], true), 1, "{url}");
        let left = serde_json::json!({"Air": [PROBE]});
        assert_eq!(file_notes(&sys)["offered_keys"], left, "{url}");
        println!("== told");
        assert_eq!(told_gone(&sys, &["Air"], None, true), 0, "{url}");
        let none = serde_json::Value::Null;
        assert_eq!(file_notes(&sys)["offered_keys"], none, "{url}");
    }
}

#[test]
fn an_offered_key_heimr_cannot_delete_keeps_its_note() {
    let out = printed!("an_offer_without_a_known_host_scenario");
    let ends = "drops the note without a check";
    let blind = "heimr cannot see that it has been removed; `heimr fleet remove Air --keep-section --key-deleted` drops its note of the key then";
    let told = out.matches(ends).count() + out.matches(blind).count();
    assert_eq!(told, 4, "{out}");
    assert!(out.contains(blind), "{out}");
    let last = "heimr no longer notes a deploy key for Air";
    assert_eq!(out.matches(last).count(), 4, "{out}");
    assert!(!out.contains("No deploy key heimr offered"), "{out}");
    assert!(!out.contains("ends the control"), "{out}");
}

#[test]
fn an_offered_key_another_mac_uses_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    let notes = serde_json::json!({
        "trusted": {"Air": PROBE_PRINT},
        "deploy_keys": {"Air": PROBE},
        "offered_keys": {"Mini": [PROBE]},
    });
    with_offers(&sys, notes);
    assert_eq!(end(&sys, &["Mini"], true), 0);
    assert_eq!(deletes(&sys), Vec::<String>::new());
    assert_eq!(file_notes(&sys)["offered_keys"], serde_json::Value::Null);
}

#[test]
fn an_offered_key_another_mac_uses_is_not_told_as_gone() {
    let out = printed!("an_offered_key_another_mac_uses_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let last = "heimr no longer notes a deploy key for Mini";
    assert!(flat.contains(last), "{out}");
    assert!(!flat.contains("No deploy key heimr offered"), "{out}");
}

#[test]
fn an_older_key_beside_an_offer_scenario() {
    if !child() {
        return;
    }
    let sys = at_github_with_the_key();
    let notes = serde_json::json!({
        "trusted": {"Air": PROBE_PRINT},
        "offered_keys": {"Air": [PROBE]},
    });
    with_offers(&sys, notes);
    println!("== exit {}", end(&sys, &["Air"], true));
    assert_eq!(deletes(&sys), [DELETE]);
}

#[test]
fn an_offer_does_not_hide_that_the_older_key_was_never_noted() {
    let out = printed!("an_older_key_beside_an_offer_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in ["heimr did not note", "== exit 0", PROBE_PRINT] {
        assert!(flat.contains(part), "{part}: {out}");
    }
}
