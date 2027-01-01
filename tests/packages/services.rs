use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::commands;
use heimr::fake::FakeSystem;
use heimr::prune::{self, PruneOptions};
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";
const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;
const LIST: &str = "brew services list --json";
const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";
const AT_LOGIN: &str = "/Users/test/Library/LaunchAgents/homebrew.mxcl";
const FOR_ALL: &str = "/Library/LaunchDaemons/homebrew.mxcl";
const IN_PREFIX: &str = "/opt/homebrew/opt/x/homebrew.mxcl";

fn formula(name: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name.rsplit('/').next(), "full_name": name,
        "versions": {"stable": "1.0"}, "revision": 0, "outdated": false, "pinned": false,
        "linked_keg": "1.0", "installed": [{"version": "1.0", "installed_on_request": true}]
    })
}

fn info(names: &[&str]) -> String {
    let formulae: Vec<_> = names.iter().map(|n| formula(n)).collect();
    serde_json::json!({"formulae": formulae, "casks": []}).to_string()
}

fn service(name: &str, status: &str, folder: &str) -> serde_json::Value {
    let user = (status != "none").then_some("test");
    serde_json::json!({
        "name": name, "status": status, "user": user,
        "file": format!("{folder}.{name}.plist"), "exit_code": null
    })
}

fn services(list: &[serde_json::Value]) -> String {
    serde_json::Value::from(list.to_vec()).to_string()
}

fn mac(names: &[&str], running: &[serde_json::Value]) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let config = format!("{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, info(names));
    sys.set_output(LIST, 0, services(running));
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys
}

fn stops(sys: &FakeSystem, names: &str, then: &[serde_json::Value]) {
    let call = format!("brew services stop {names}");
    sys.set_output(&call, 0, "");
    sys.set_output_after(&call, LIST, 0, services(then));
}

fn goes(sys: &FakeSystem, names: &str) {
    let call = format!("brew uninstall --formula --force {names}");
    sys.set_output(&call, 0, "");
    sys.set_output_after(&call, INFO_CALL, 0, EMPTY_INFO);
}

fn named(sys: &FakeSystem, names: &[&str], yes: bool) -> i32 {
    let (ctx, _) = load(sys);
    let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    prune::named(&ctx, &names, PruneOptions::default().yes(yes)).unwrap()
}

fn whole(sys: &FakeSystem, going: &str, yes: bool) -> i32 {
    let text = format!("Would uninstall formulae:\n{going}\nRun `brew bundle cleanup --force` to make these changes.\n");
    sys.set_output(CLEANUP, 1, text);
    let force = format!("{CLEANUP} --force");
    sys.set_output(&force, 0, "");
    sys.set_output_after(&force, CLEANUP, 0, "");
    let (ctx, _) = load(sys);
    commands::prune(&ctx, PruneOptions::default().yes(yes)).unwrap()
}

fn changing(sys: &FakeSystem) -> Vec<String> {
    let mut calls = sys.calls();
    calls.retain(|c| {
        c.contains("services stop")
            || c.contains(" uninstall")
            || c.contains("cleanup") && c.contains("--force")
    });
    calls
}

#[test]
fn a_service_stops_before_its_formula_goes() {
    for (status, folder) in [
        ("started", AT_LOGIN),
        ("none", AT_LOGIN),
        ("error", IN_PREFIX),
    ] {
        let sys = mac(&["redis"], &[service("redis", status, folder)]);
        stops(&sys, "redis", &[service("redis", "none", IN_PREFIX)]);
        goes(&sys, "redis");
        assert_eq!(named(&sys, &["redis"], true), 0, "{status}");
        assert_eq!(
            changing(&sys),
            [
                "brew services stop redis",
                "brew uninstall --formula --force redis"
            ],
            "{status}"
        );
    }
}

#[test]
fn a_formula_without_a_running_service_just_goes() {
    let idle = service("redis", "none", IN_PREFIX);
    let sys = mac(&["redis"], &[idle, service("nginx", "started", AT_LOGIN)]);
    goes(&sys, "redis");
    assert_eq!(named(&sys, &["redis"], true), 0);
    assert_eq!(changing(&sys), ["brew uninstall --formula --force redis"]);
}

#[test]
fn a_formula_from_a_tap_has_its_service_stopped_by_its_short_name() {
    let sys = mac(&["me/tap/tool"], &[service("tool", "started", AT_LOGIN)]);
    stops(&sys, "tool", &[]);
    goes(&sys, "me/tap/tool");
    assert_eq!(named(&sys, &["me/tap/tool"], true), 0);
    assert_eq!(changing(&sys)[0], "brew services stop tool");
}

#[test]
fn prune_without_a_name_stops_services_first_too() {
    let sys = mac(&["gh", "redis"], &[service("redis", "started", AT_LOGIN)]);
    stops(&sys, "redis", &[]);
    assert_eq!(whole(&sys, "redis", true), 0);
    let force = format!("{CLEANUP} --force");
    assert_eq!(changing(&sys), ["brew services stop redis", force.as_str()]);
}

#[test]
fn a_service_that_does_not_stop_keeps_its_formula() {
    for all in [false, true] {
        let running = [service("redis", "started", AT_LOGIN)];
        let sys = mac(&["gh", "redis"], &running);
        stops(&sys, "redis", &running);
        let code = match all {
            true => whole(&sys, "redis", true),
            false => named(&sys, &["redis"], true),
        };
        assert_eq!(code, 1);
        assert_eq!(changing(&sys), ["brew services stop redis"]);
    }
}

#[test]
fn a_service_started_as_root_keeps_its_formula_and_the_others() {
    for all in [false, true] {
        let running = [
            service("dnsmasq", "started", FOR_ALL),
            service("redis", "started", AT_LOGIN),
        ];
        let sys = mac(&["gh", "dnsmasq", "redis"], &running);
        let code = match all {
            true => whole(&sys, "dnsmasq redis", true),
            false => named(&sys, &["dnsmasq", "redis"], true),
        };
        assert_eq!(code, 2);
        assert!(changing(&sys).is_empty(), "{:?}", sys.calls());
    }
}

#[test]
fn the_preview_stops_nothing() {
    for all in [false, true] {
        let sys = mac(&["gh", "redis"], &[service("redis", "started", AT_LOGIN)]);
        let code = match all {
            true => whole(&sys, "redis", false),
            false => named(&sys, &["redis"], false),
        };
        assert_eq!(code, 2);
        assert!(changing(&sys).is_empty(), "{:?}", sys.calls());
    }
}

#[test]
fn service_words_scenario() {
    if !child() {
        return;
    }
    let redis = || service("redis", "started", AT_LOGIN);
    let dns = || service("dnsmasq", "started", FOR_ALL);
    println!("== preview");
    let sys = mac(&["dnsmasq", "nginx", "redis"], &[redis(), dns()]);
    named(&sys, &["redis", "dnsmasq", "nginx"], false);
    println!("== whole");
    whole(&mac(&["gh", "redis"], &[redis()]), "redis", false);
    println!("== root");
    named(&sys, &["dnsmasq"], true);
    println!("== unread");
    let sys = mac(&["redis"], &[]);
    sys.set_output(LIST, 1, "");
    goes(&sys, "redis");
    named(&sys, &["redis"], false);
    println!("exit {}", named(&sys, &["redis"], true));
    println!("== partly");
    let nginx = || service("nginx", "started", AT_LOGIN);
    let sys = mac(&["nginx", "redis"], &[nginx(), redis()]);
    stops(&sys, "nginx redis", &[nginx()]);
    sys.set_output_full(
        "brew services stop nginx redis",
        0,
        "",
        "Warning: Unable to stop `nginx`\n",
    );
    named(&sys, &["nginx", "redis"], true);
    println!("== kept");
    let sys = mac(&["redis"], &[redis()]);
    stops(&sys, "redis", &[]);
    sys.set_output("brew uninstall --formula --force redis", 1, "");
    named(&sys, &["redis"], true);
    println!("== kept whole");
    let sys = mac(&["gh", "redis"], &[redis()]);
    stops(&sys, "redis", &[]);
    let (ctx, _) = load(&sys);
    sys.set_output(CLEANUP, 1, "Would uninstall formulae:\nredis\nRun `brew bundle cleanup --force` to make these changes.\n");
    sys.set_output(&format!("{CLEANUP} --force"), 0, "");
    commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
    println!("== end");
    let sys = mac(&["dnsmasq"], &[]);
    sys.set_output_full(
        "brew uninstall --formula --force dnsmasq",
        1,
        "",
        "Error: Could not remove dnsmasq keg! Do so manually:\n  sudo rm -rf /opt/homebrew/Cellar/dnsmasq/2.93\n",
    );
    named(&sys, &["dnsmasq"], true);
}

fn part<'a>(out: &'a str, name: &str) -> &'a str {
    let from = out.split(&format!("== {name}\n")).nth(1).unwrap();
    from.split("== ").next().unwrap()
}

#[test]
fn prune_says_what_happens_to_services() {
    let out = printed!("service_words_scenario");
    let own = "redis runs as a service; heimr stops it and removes its start at login first";
    let has = |name: &str, said: &str| {
        let text = part(&out, name)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains(said), "{name}: {said}\n{out}");
    };
    has("preview", own);
    has("preview", "`sudo brew services stop dnsmasq`");
    has("whole", own);
    has(
        "preview",
        "dnsmasq runs as a service of root; stop it by hand",
    );
    for said in [
        "[x] dnsmasq runs as a service of root\n",
        "    sudo brew services stop dnsmasq\n",
        "so nothing was removed",
        "Do so manually: `sudo rm -rf /opt/homebrew/Cellar/dnsmasq/2.93`",
        "[x] nginx could not be stopped\n  Unable to stop `nginx`\n  redis is stopped; `brew services start redis` starts it again\n  nothing was removed\n",
    ] {
        assert!(out.contains(said), "{said}\n{out}");
    }
    has("unread", "Homebrew did not report which services run");
    has("unread", "exit 0");
    has("kept", "`brew services start redis` starts it again");
    has("kept whole", "`brew services start redis` starts it again");
}

#[test]
fn a_declared_service_of_a_pruned_formula_scenario() {
    if !child() {
        return;
    }
    for yes in [false, true] {
        println!("== yes {yes}");
        let sys = mac(&["gh", "redis"], &[service("redis", "started", AT_LOGIN)]);
        let config = format!(
            "{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n\n[services]\nbrew = [\"redis\"]\n"
        );
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        stops(&sys, "redis", &[]);
        goes(&sys, "redis");
        named(&sys, &["redis"], yes);
        assert_eq!(
            sys.file_text(Path::new("/repo/heimr.toml")),
            Some(config.clone())
        );
    }
    println!("== whole");
    let sys = mac(&["gh", "redis"], &[]);
    let config = format!(
        "{ONLY_PACKAGES}[packages]\nformulae = [\"gh\"]\n\n[services]\nbrew = [\"redis\"]\n"
    );
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    whole(&sys, "redis", false);
}

#[test]
fn prune_names_the_line_of_a_service_it_leaves_in_the_repo() {
    let out = printed!("a_declared_service_of_a_pruned_formula_scenario");
    let line = "heimr services remove redis removes it";
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches(line).count(), 3, "{out}");
}

#[test]
fn hanging_scenario() {
    if !child() {
        return;
    }
    let running = [service("redis", "started", AT_LOGIN)];
    let sys = mac(&["redis"], &running);
    stops(&sys, "redis", &running);
    sys.hang("brew services stop redis");
    assert_eq!(named(&sys, &["redis"], true), 1);
    assert_eq!(changing(&sys), ["brew services stop redis"]);
    let sys = mac(&["redis"], &running);
    sys.hang(LIST);
    named(&sys, &["redis"], false);
}

#[test]
fn a_homebrew_that_hangs_does_not_hold_up_prune() {
    let out = printed!("hanging_scenario");
    for words in [
        "brew services stop redis did not answer within 120 s",
        "Homebrew did not report which services run",
    ] {
        assert!(out.contains(words), "{words}\n{out}");
    }
}
