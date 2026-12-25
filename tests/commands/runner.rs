use crate::support::{child, load, printed, setup_as, ONLY_PACKAGES};
use heimr::commands;
use heimr::commands::ApplyOptions;
use heimr::commands::UpgradeOptions;
use heimr::fake::FakeSystem;
use heimr::output::shell_quote;
use heimr::prune::PruneOptions;
use heimr::rollout::Rollout;
use heimr::runner::{brew_events, mas_events, Event, Item};
use heimr::system::System;
use std::path::Path;

fn items(keys: &[&str]) -> Vec<Item> {
    keys.iter()
        .map(|k| Item::new(k, k.rsplit('/').next().unwrap(), "9.9"))
        .collect()
}

#[test]
fn homebrew_lines_become_steps_results_and_problems() {
    let it = items(&["node", "hashicorp/tap/terraform", "zed", "git", "jq"]);
    let ev = |line: &str| brew_events(line, &it);
    assert_eq!(ev("==> Upgrading node"), [Event::Working(0, "upgrading")]);
    assert_eq!(ev("==> Upgrading 3 outdated packages:"), []);
    assert_eq!(
        ev("✔︎ Bottle node (26.10.0)"),
        [Event::Working(0, "downloaded")]
    );
    assert_eq!(ev("✘ Bottle node (26.10.0)"), [Event::Failed(0)]);
    assert_eq!(
        ev("/opt/homebrew/Cellar/node/26.10.0: 2,345 files, 80MB"),
        [Event::Done(0)]
    );
    assert_eq!(
        ev("==> Upgrading hashicorp/tap/terraform"),
        [Event::Working(1, "upgrading")]
    );
    assert_eq!(
        ev("/opt/homebrew/Cellar/terraform/1.16.4: 7 files, 90MB"),
        [Event::Done(1)]
    );
    assert_eq!(ev("zed was successfully upgraded!"), [Event::Done(2)]);
    assert_eq!(ev("🍺  zed was successfully upgraded!"), [Event::Done(2)]);
    assert_eq!(
        ev("==> Purging files for version 1.20.1 of Cask zed"),
        [Event::Done(2)]
    );
    assert_eq!(ev("Using git"), [Event::Done(3)]);
    assert_eq!(ev("Installing jq has failed!"), [Event::Failed(4)]);
    assert_eq!(
        ev("Uninstalling /opt/homebrew/Cellar/jq/1.8.1... (20 files, 1MB)"),
        [Event::Done(4)]
    );
    assert_eq!(
        ev("Warning: Not upgrading zed"),
        [Event::Warning("Not upgrading zed".into())]
    );
    assert_eq!(ev("Error: boom"), [Event::Error("boom".into())]);
    assert_eq!(ev("sudo: a password is required"), [Event::Password]);
    assert_eq!(ev("some other line about node"), []);
    assert_eq!(
        ev("curl: (6) Could not resolve host: ghcr.io"),
        [Event::Unreachable("ghcr.io".into())]
    );
    assert_eq!(
        ev("curl: (7) Failed to connect to formulae.brew.sh port 443 after 3 ms: Couldn't connect to server"),
        [Event::Unreachable("formulae.brew.sh".into())]
    );
    assert_eq!(ev("curl: (22) The requested URL returned error: 404"), []);
}

fn download_run(sys: &FakeSystem, output: &str) -> heimr::runner::Outcome {
    sys.set_output("brew bundle", 1, output);
    let (ctx, _) = load(sys);
    let items = items(&["opentofu"]);
    heimr::runner::run_holding_errors(
        &ctx,
        &heimr::runner::Job {
            tag: "apply",
            title: "Installing",
            tool: heimr::runner::Tool::Brew,
            cmd: "brew",
            args: &["bundle"],
            env: &[],
            items: &items,
            keep_root: false,
        },
    )
    .unwrap()
}

#[test]
fn a_download_that_found_no_network_says_so() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    let outcome = download_run(
        &sys,
        "Error: Failed to download resource \"opentofu\"\n\
         Download failed: https://ghcr.io/v2/homebrew/core/opentofu/blobs/sha256:4dc4\n\
         curl: (6) Could not resolve host: ghcr.io\n\
         curl: (6) Could not resolve host: ghcr.io\n",
    );
    assert_eq!(
        outcome.errors,
        [
            "Failed to download resource \"opentofu\"".to_string(),
            "ghcr.io could not be reached, so the download failed; once the network is back, the next run tries again".to_string(),
        ]
    );
}

#[test]
fn a_cached_fallback_without_an_error_stays_quiet() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    let outcome = download_run(
        &sys,
        "curl: (6) Could not resolve host: formulae.brew.sh\n\
         Warning: packages.arm64_tahoe.jws.json: update failed, falling back to cached version.\n",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

#[test]
fn the_password_prompt_names_the_reason_once() {
    let why = "installing 100% Outlook needs administrator rights";
    assert_eq!(heimr::runner::sudo_prompt(why, true), "Password for %p: ");
    assert_eq!(
        heimr::runner::sudo_prompt(why, false),
        "heimr: installing 100%% Outlook needs administrator rights. Password for %p: "
    );
}

#[test]
fn touch_id_is_promised_only_where_it_can_answer() {
    let sys = FakeSystem::new("TestMac");
    let pam = Path::new("/etc/pam.d/sudo_local");
    let touch = "macOS asks for Touch ID or your password";
    let password = "macOS asks for your password";
    assert_eq!(heimr::runner::answer_with(&sys), password);
    sys.add_file(pam, b"auth       sufficient     pam_tid.so\n");
    assert_eq!(heimr::runner::answer_with(&sys), touch);
    sys.set_variable("TMUX", "/private/tmp/tmux-501/default,1,0");
    assert_eq!(heimr::runner::answer_with(&sys), password);
    sys.add_file(
        pam,
        b"auth       optional       /opt/homebrew/lib/pam/pam_reattach.so\nauth       sufficient     pam_tid.so\n",
    );
    assert_eq!(heimr::runner::answer_with(&sys), touch);
    sys.set_variable("SSH_CONNECTION", "100.64.0.2 50000 100.64.0.1 22");
    assert_eq!(heimr::runner::answer_with(&sys), password);
}

#[test]
fn app_store_lines_follow_the_app_name() {
    let mut it = vec![Item::new("424389933", "Final Cut Pro", "12.3")];
    it[0].names.push("Final Cut Pro".into());
    assert_eq!(
        mas_events("==> Downloading Final Cut Pro (12.3)", &it),
        [Event::Working(0, "downloading")]
    );
    assert_eq!(
        mas_events("==> Installed Final Cut Pro (12.3)", &it),
        [Event::Done(0)]
    );
    assert_eq!(
        mas_events("Error: not signed in", &it),
        [Event::Error("not signed in".into())]
    );
}

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const KEYNOTE: &str =
    r#"{"adamID":361285480,"name":"Keynote","version":"14.0","newVersion":"14.2"}"#;

fn store_mac() -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        &format!(
            "{ONLY_PACKAGES}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}]\n"
        ),
    );
    sys.set_output("brew info --json=v2 --installed", 0, EMPTY_INFO);
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.0)\n");
    sys.set_output("mas outdated --json", 0, format!("{KEYNOTE}\n"));
    sys
}

#[test]
fn the_app_store_is_upgraded_through_sudo_and_checked_again() {
    let sys = store_mac();
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let update = "/usr/bin/sudo -n /opt/homebrew/bin/mas update 361285480";
    sys.set_output(update, 0, "==> Installed Keynote (14.2)\n");
    sys.set_output_after(update, "mas outdated --json", 0, "");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    assert!(sys.called(update), "{:?}", sys.calls());
}

#[test]
fn without_a_password_the_app_store_is_left_out() {
    let sys = store_mac();
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        2,
        "without a terminal heimr cannot ask for the password, so nothing ran"
    );
    assert!(
        !sys.called("/usr/bin/sudo -n /opt/homebrew/bin/mas"),
        "{:?}",
        sys.calls()
    );
    assert!(
        !sys.called("/usr/bin/sudo -v"),
        "without a terminal heimr does not ask for the password"
    );
}

#[test]
fn homebrew_asking_for_a_password_prompts_once_and_is_retried() {
    crate::support::apart!("homebrew_asking_for_a_password_prompts_once_and_is_retried");
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"zed\"]\n"),
    );
    let behind = r#"{"formulae":[],"casks":[{"token":"zed","full_token":"zed","installed":"1.0","version":"2.0","outdated":true,"auto_updates":null,"bundle_short_version":null}]}"#;
    let current = r#"{"formulae":[],"casks":[{"token":"zed","full_token":"zed","installed":"2.0","version":"2.0","outdated":false,"auto_updates":null,"bundle_short_version":null}]}"#;
    sys.set_output("brew info --json=v2 --installed", 0, behind);
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let cask = "brew upgrade --cask zed";
    sys.set_output(cask, 1, "sudo: a password is required\n");
    sys.set_output("/usr/bin/sudo -v", 0, "");
    sys.set_output_after(
        "/usr/bin/sudo -v",
        cask,
        0,
        "zed was successfully upgraded!\n",
    );
    sys.set_output_after(
        "/usr/bin/sudo -v",
        "brew info --json=v2 --installed",
        0,
        current,
    );
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0,
        "the second run fixed what the missing password broke"
    );
    let calls = sys.calls();
    assert_eq!(
        calls.iter().filter(|c| c.as_str() == cask).count(),
        2,
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.as_str() == "/usr/bin/sudo -v")
            .count(),
        1
    );
    let env = sys.environment_of("/usr/bin/sudo -v").unwrap();
    assert!(
        env.contains(&(
            "SUDO_PROMPT".to_string(),
            "heimr: Homebrew asked for administrator rights to update zed. Password for %p: "
                .to_string()
        )),
        "{env:?}"
    );
}

const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";

#[test]
fn prune_shows_its_own_preview_and_checks_what_it_removed() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[packages]\nformulae = [\"gh\"]\n",
    );
    sys.set_output("brew info --json=v2 --installed", 0, EMPTY_INFO);
    sys.set_output(
        CLEANUP,
        1,
        "Would uninstall casks:\nfoo         bar\nWould uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default()).unwrap(),
        2,
        "a preview with something to remove"
    );
    assert!(!sys.called(&format!("{CLEANUP} --force")));
    let force = format!("{CLEANUP} --force");
    sys.set_output(
        &force,
        0,
        "==> Uninstalling Cask foo\n==> Purging files for version 1 of Cask foo\nUninstalling /opt/homebrew/Cellar/jq/1.8.1... (20 files, 1MB)\n",
    );
    sys.set_output_after(&force, CLEANUP, 1, "Would uninstall casks:\nbar\n");
    assert_eq!(
        commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap(),
        1,
        "bar is still there"
    );
    assert!(sys.called(&force));
}

#[test]
fn fleet_upgrade_needs_yes_and_reports_each_machine() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        heimr::fleet::upgrade_ssh(&ctx, None, UpgradeOptions::default(), Rollout::default())
            .unwrap(),
        2
    );
    let call = |m: &str, target: &str| {
        format!(
            "ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=yes {target} -- {}",
            heimr::fleet::remote_command(&ctx, m, "upgrade --yes --no-quit")
        )
    };
    sys.set_output(&call("B", "me@b"), 0, "OK    Upgraded 3 packages.\n");
    sys.set_output(
        &call("C", "me@c"),
        1,
        "FAIL  still behind: zed (1.0 installed, 2.0 available)\n\nFAIL  Upgraded 2 of 3; 1 still behind.\n",
    );
    assert_eq!(
        heimr::fleet::upgrade_ssh(
            &ctx,
            None,
            UpgradeOptions::default().yes(true).no_quit(true),
            Rollout::default()
        )
        .unwrap(),
        1
    );
    assert!(sys.called(&call("B", "me@b")), "{:?}", sys.calls());
    assert_eq!(
        heimr::fleet::upgrade_ssh(
            &ctx,
            Some("B"),
            UpgradeOptions::default().yes(true).no_quit(true),
            Rollout::default()
        )
        .unwrap(),
        0
    );
    sys.set_output(
        &call("C", "me@c"),
        2,
        "SKIP  Nothing upgraded; 3 packages need a password, which heimr upgrade asks for in a terminal.\n",
    );
    assert_eq!(
        heimr::fleet::upgrade_ssh(
            &ctx,
            Some("C"),
            UpgradeOptions::default().yes(true).no_quit(true),
            Rollout::default()
        )
        .unwrap(),
        0,
        "a Mac where every package waits for a password counts as skipped, so the fleet run exits 0"
    );
}

#[test]
fn a_child_left_holding_the_output_does_not_keep_heimr_waiting() {
    use heimr::system::{RealSystem, System};
    let start = std::time::Instant::now();
    let mut lines = Vec::new();
    let code = RealSystem
        .run_lines(
            "/bin/sh",
            &["-c", "echo one; (sleep 8; echo late) & echo two; exit 3"],
            &[],
            &mut |l| {
                if let Some(l) = l {
                    lines.push(l.to_string());
                }
            },
        )
        .unwrap();
    assert_eq!(code, 3);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(6),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(lines, ["one", "two"]);
}

#[test]
fn one_command_keeps_its_runs_in_one_log() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    sys.set_output("brew one", 0, "a\n");
    sys.set_output("brew two", 0, "b\n");
    let (ctx, _) = load(&sys);
    for step in ["one", "two"] {
        heimr::runner::run(
            &ctx,
            &heimr::runner::Job {
                tag: "upgrade",
                title: "Test",
                tool: heimr::runner::Tool::Brew,
                cmd: "brew",
                args: &[step],
                env: &[],
                items: &[],
                keep_root: false,
            },
        )
        .unwrap();
    }
    let dir = Path::new("/Users/test/Library/Logs/heimr");
    let logs = heimr::system::System::list_dir(&sys, dir).unwrap();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let text = sys.file_text(&logs[0]).unwrap();
    assert!(
        text.contains("$ brew one") && text.contains("$ brew two"),
        "{text}"
    );
}

#[test]
fn apply_asks_once_when_homebrew_wants_a_password_and_installs_again() {
    crate::support::apart!("apply_asks_once_when_homebrew_wants_a_password_and_installs_again");
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"zed\"]\n"),
    );
    let missing = r#"{"formulae":[],"casks":[]}"#;
    let there = r#"{"formulae":[],"casks":[{"token":"zed","full_token":"zed","installed":"2.0","version":"2.0","outdated":false}]}"#;
    sys.set_output("brew info --json=v2 --installed", 0, missing);
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 1, "Installing zed\nsudo: a password is required\n");
    sys.set_output("/usr/bin/sudo -v", 0, "");
    sys.set_output_after(
        "/usr/bin/sudo -v",
        bundle,
        0,
        "zed was successfully installed!\n",
    );
    sys.set_output_after(
        "/usr/bin/sudo -v",
        "brew info --json=v2 --installed",
        0,
        there,
    );
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    assert_eq!(
        commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            None,
            ApplyOptions::default().all(true).yes(true)
        )
        .unwrap(),
        0
    );
    let calls = sys.calls();
    assert_eq!(
        calls.iter().filter(|c| c.as_str() == bundle).count(),
        2,
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.as_str() == "/usr/bin/sudo -v")
            .count(),
        1
    );
    let env = sys.environment_of("/usr/bin/sudo -v").unwrap();
    assert!(
        env.contains(&(
            "SUDO_PROMPT".to_string(),
            "heimr: Homebrew asked for administrator rights to install zed. Password for %p: "
                .to_string()
        )),
        "{env:?}"
    );
}

#[test]
fn slow_commands_are_cut_off() {
    use heimr::system::RealSystem;
    let sys = RealSystem;
    let err = sys.run_timeout("sleep", &["5"], 1).expect_err("timeout");
    assert!(
        err.to_string().contains("did not answer within 1 s"),
        "{err}"
    );
    let out = sys.run_timeout("echo", &["hi"], 5).unwrap();
    assert_eq!(out.stdout_str().trim(), "hi");
}

#[test]
fn slow_commands_keep_what_they_printed() {
    use heimr::system::RealSystem;
    let sys = RealSystem;
    let started = std::time::Instant::now();
    let out = sys
        .run_timeout("sh", &["-c", "echo early; sleep 6 &"], 20)
        .unwrap();
    assert_eq!(out.stdout_str().trim(), "early");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "a background child holding the pipe does not hold heimr: {:?}",
        started.elapsed()
    );
    let out = sys
        .run_timeout("sh", &["-c", "head -c 300000 /dev/zero"], 20)
        .unwrap();
    assert_eq!(out.stdout.len(), 300000);
}

#[test]
fn a_printed_word_with_a_leading_tilde_is_quoted_so_the_shell_keeps_it() {
    assert_eq!(shell_quote("~/.zshrc"), "'~/.zshrc'");
    assert_eq!(shell_quote("~"), "'~'");
    assert_eq!(shell_quote("a~b"), "a~b");
    assert_eq!(shell_quote(".zshrc"), ".zshrc");
}

#[test]
fn an_app_store_error_with_an_id_marks_that_app_as_failed() {
    let it = vec![Item::new("1444383602", "Goodnotes", "7.1.34")];
    assert_eq!(
        mas_events("Error: Failed to update app for ADAM ID 1444383602", &it),
        vec![
            Event::Failed(0),
            Event::Error("Failed to update app for ADAM ID 1444383602".into())
        ]
    );
    assert_eq!(
        mas_events("Error: Failed to update app for ADAM ID 1", &it),
        vec![Event::Error("Failed to update app for ADAM ID 1".into())]
    );
}

#[test]
fn an_app_missing_from_spotlight_is_counted_and_not_a_warning_of_its_own() {
    let it = vec![Item::new("361285480", "Keynote", "14.2")];
    assert_eq!(
        mas_events(
            "Warning: Found a likely App Store app that is not indexed in Spotlight in /Applications/Keynote.app",
            &it
        ),
        vec![Event::Unindexed]
    );
    assert_eq!(
        mas_events("Warning: something else", &it),
        vec![Event::Warning("something else".into())]
    );
}

#[test]
fn foreign_lines_scenario() {
    if !child() {
        return;
    }
    heimr::ui::mark(heimr::ui::Mark::Fail, "App Store: broke\n✓ Keynote 14.2");
    heimr::ui::facts(&[("bad\u{1b}[2Jkey".to_string(), "value".to_string())]);
}

#[test]
fn foreign_text_stays_on_its_line_and_loses_escapes() {
    let out = printed!("foreign_lines_scenario");
    assert!(out.contains("App Store: broke ✓ Keynote 14.2"), "{out}");
    assert!(!out.contains('\u{1b}'), "{out:?}");
}

#[test]
fn admin_prompt_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    sys.add_file(
        Path::new("/etc/pam.d/sudo_local"),
        b"auth       sufficient     pam_tid.so\n",
    );
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys.set_output("/usr/bin/sudo -v", 0, "");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let held = heimr::runner::root(
        &ctx,
        "updating 100% Orange Juice from the App Store needs administrator rights",
    );
    let prompt = sys
        .environment_of("/usr/bin/sudo -v")
        .unwrap_or_default()
        .into_iter()
        .find(|(k, _)| k == "SUDO_PROMPT")
        .map(|(_, v)| v)
        .unwrap_or_default();
    println!("held={held} prompt=[{prompt}]");
}

#[test]
fn the_admin_prompt_names_heimr_the_step_and_touch_id() {
    let out = printed!("admin_prompt_scenario");
    assert!(
        out.contains("INFO  updating 100% Orange Juice from the App Store needs administrator rights; macOS asks for Touch ID or your password"),
        "{out}"
    );
    assert!(
        out.contains("held=true prompt=[heimr: updating 100%% Orange Juice from the App Store needs administrator rights. Password for %p: ]"),
        "{out}"
    );
}

#[test]
fn taps_homebrew_does_not_trust_are_collected_and_not_shown_as_a_warning() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    let outcome = download_run(
        &sys,
        "Warning: The following taps are not trusted:\n  hashicorp/tap\n  me/mac\n\
         Homebrew is currently ignoring formulae, casks and commands\n  not/listed\n\
         Error: No available formula with the name \"hashicorp/tap/consul-template\"\n",
    );
    assert_eq!(outcome.untrusted, ["hashicorp/tap", "me/mac"]);
}

#[test]
fn only_a_script_of_this_run_that_takes_long_counts_as_a_question() {
    let waits = |pid: u32, parent: u32, age: &str, name: &str| {
        let table = format!(
            "    1     0 05-05:37:31 launchd\n  100     1 10:00 heimr\n  200   100 05:00 ruby\n  300   301 10:00 sh\n  301   300 10:00 sh\n{pid:>5} {parent:>5} {age} {name}\n"
        );
        heimr::runner::script_waits(&table, 100)
    };
    for age in ["00:15", "02:29", "01:00:00", "01-00:00:01"] {
        assert!(waits(201, 200, age, "osascript"), "{age}");
    }
    assert!(!waits(201, 200, "00:14", "osascript"));
    assert!(!waits(201, 200, "05:00", "curl"));
    assert!(!waits(201, 1, "05:00", "osascript"));
    assert!(!waits(201, 300, "05:00", "osascript"));
    assert!(!heimr::runner::script_waits("garbage\n1 2\n", 1));
}

fn permission_scenario(age: &str) {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    let table = format!("  777 {} {age} osascript\n", std::process::id());
    sys.set_output("/bin/ps -axo pid=,ppid=,etime=,ucomm=", 0, table);
    let outcome = download_run(&sys, "==> Removing login item\n");
    print!("{}", sys.file_text(&outcome.log.unwrap()).unwrap());
}

#[test]
fn a_waiting_question_scenario() {
    if child() {
        permission_scenario("00:16");
    }
}

#[test]
fn a_quick_script_scenario() {
    if child() {
        permission_scenario("00:03");
    }
}

#[test]
fn a_question_on_the_screen_is_named_while_homebrew_waits() {
    let shown = printed!("a_waiting_question_scenario");
    assert_eq!(shown.matches("macOS may be asking").count(), 2, "{shown}");
    let quiet = printed!("a_quick_script_scenario");
    assert!(!quiet.contains("macOS may be asking"), "{quiet}");
}
