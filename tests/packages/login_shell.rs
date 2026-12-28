use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::commands::{self, ApplyOptions, UndoOptions};
use heimr::fake::FakeSystem;
use heimr::journal;
use heimr::prune::{self, PruneOptions};
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";
const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";
const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
const ASK_SHELL: &str = "dscl . -read /Users/me UserShell";
const FISH: &str = "/opt/homebrew/bin/fish";
const CHSH: &str = "/usr/bin/sudo -n /usr/bin/chsh -s";

fn info(names: &[&str]) -> String {
    let formula = |name: &&str| {
        serde_json::json!({
            "name": name.rsplit('/').next(), "full_name": name,
            "versions": {"stable": "1.0"}, "revision": 0, "outdated": false, "pinned": false,
            "linked_keg": "1.0", "installed": [{"version": "1.0", "installed_on_request": true}]
        })
    };
    let formulae: Vec<_> = names.iter().map(formula).collect();
    serde_json::json!({"formulae": formulae, "casks": []}).to_string()
}

fn mac(shell: &str, installed: &[&str], config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let config = format!("{ONLY_PACKAGES}{config}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, info(installed));
    sys.set_output("brew services list --json", 0, "[]");
    sys.set_output("ps -A -o comm=", 0, "/sbin/launchd\n");
    sys.set_output("id -un", 0, "me\n");
    sys.set_output(ASK_SHELL, 0, format!("UserShell: {shell}\n"));
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"brew");
    sys.add_file_mode(Path::new("/bin/zsh"), b"shell", 0o755);
    sys.add_file(
        Path::new("/etc/shells"),
        format!("/bin/zsh\n{FISH}\n").as_bytes(),
    );
    let real = Path::new("/opt/homebrew/Cellar/fish/4.1/bin/fish");
    sys.add_file_mode(real, b"shell", 0o755);
    sys.add_file_mode(Path::new(FISH), b"shell", 0o755);
    sys.add_link(Path::new(FISH), real);
    sys
}

fn named(sys: &FakeSystem, name: &str, yes: bool) -> (i32, bool) {
    let call = format!("brew uninstall --formula --force {name}");
    sys.set_output(&call, 0, "");
    sys.set_output_after(&call, INFO_CALL, 0, info(&[]));
    let (ctx, _) = load(sys);
    let code = prune::named(&ctx, &[name.into()], PruneOptions::default().yes(yes)).unwrap();
    (code, sys.called(&call))
}

fn whole(sys: &FakeSystem, would: &str, yes: bool) -> String {
    sys.set_output(CLEANUP, i32::from(!would.is_empty()), would);
    let force = format!("{CLEANUP} --force");
    sys.set_output(&force, 0, "");
    sys.set_output_after(&force, CLEANUP, 0, "");
    let (ctx, _) = load(sys);
    commands::prune(&ctx, PruneOptions::default().yes(yes)).unwrap();
    assert_eq!(sys.called(&force), yes && !would.is_empty());
    sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap()
}

fn undone(both: bool, yes: bool) {
    let shell = if both {
        "[system]\nshell = \"/opt/homebrew/bin/fish\"\n"
    } else {
        ""
    };
    let before = if both { "/bin/zsh" } else { FISH };
    let config = format!("[packages]\nformulae = [\"fish\"]\n\n{shell}");
    let sys = mac(before, &[], &config);
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "");
    sys.set_output_after(BUNDLE, INFO_CALL, 0, info(&["fish"]));
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    for (to, now) in [(FISH, FISH), ("/bin/zsh", "/bin/zsh")] {
        let call = format!("{CHSH} {to} me");
        sys.set_output(&call, 0, "");
        sys.set_output_after(&call, ASK_SHELL, 0, format!("UserShell: {now}\n"));
    }
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    ctx.interactive = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    println!("-- undo");
    let call = "brew uninstall --formula --force fish";
    sys.set_output(call, 0, "");
    sys.set_output_after(call, INFO_CALL, 0, info(&[]));
    if !yes {
        sys.set_answers(&["n"]);
    }
    let options = UndoOptions::default().packages(true).yes(yes);
    commands::undo(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(sys.called(call), both && yes, "{:?}", sys.calls());
    assert_eq!(sys.called(&format!("{CHSH} /bin/zsh me")), both && yes);
    let left = journal::runs(&load(&sys).0).0.len();
    assert_eq!(left, usize::from(!(both && yes)));
}

#[test]
fn a_formula_stays_while_its_shell_is_still_the_login_shell() {
    let every = [None, Some("packages formula fish,packages formula jq")];
    every.into_iter().for_each(only_jq_goes);
}

fn only_jq_goes(picked: Option<&str>) {
    let sys = mac("/bin/zsh", &[], "[packages]\nformulae = [\"fish\", \"jq\"]\n\n[system]\nshell = \"/opt/homebrew/bin/fish\"\n");
    let to_fish = format!("{CHSH} {FISH} me");
    sys.set_output(&to_fish, 0, "");
    sys.set_output_after(&to_fish, ASK_SHELL, 0, format!("UserShell: {FISH}\n"));
    sys.set_output(BUNDLE, 0, "");
    sys.set_output_after(BUNDLE, INFO_CALL, 0, info(&["fish", "jq"]));
    for quiet in ["brew update --quiet", "brew tap", "/usr/bin/sudo -n true"] {
        sys.set_output(quiet, 0, "");
    }
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    ctx.interactive = true;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    sys.set_output(&format!("{CHSH} /bin/zsh me"), 1, "");
    let call = "brew uninstall --formula --force jq";
    sys.set_output(call, 0, "");
    sys.set_output_after(call, INFO_CALL, 0, info(&["fish"]));
    if let Some(picked) = picked {
        sys.set_answers(&["p", picked]);
    }
    let options = UndoOptions::default().packages(true).yes(picked.is_none());
    let code = commands::undo(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(code, 1);
    let mut calls = sys.calls();
    calls.retain(|c| c.starts_with("brew uninstall"));
    assert_eq!(calls, [call]);
}

#[test]
fn prune_by_name_leaves_the_formula_of_the_login_shell() {
    for yes in [false, true] {
        for name in ["fish", "me/tap/fish"] {
            let sys = mac(FISH, &[name], GH);
            assert_eq!(named(&sys, name, yes), (2, false), "{name}");
            let sys = mac("/bin/zsh", &[name], GH);
            assert_eq!(named(&sys, name, yes).1, yes, "{name}");
        }
        let sys = mac(FISH, &["jq", "fish"], GH);
        assert_eq!(named(&sys, "jq", yes).1, yes);
    }
}

#[test]
fn a_whole_prune_keeps_the_formula_of_the_login_shell() {
    let has = |text: &str, line: &str| text.lines().any(|l| l == line);
    let fish = "brew \"fish\"";
    assert!(has(&whole(&mac(FISH, &["fish"], GH), "", true), fish));
    let sys = mac("/bin/zsh", &["fish"], GH);
    assert!(!has(&whole(&sys, "", true), fish));
    let from_tap = whole(&mac(FISH, &["me/tap/fish"], GH), "", true);
    for line in ["brew \"me/tap/fish\"", "tap \"me/tap\""] {
        assert!(has(&from_tap, line), "{line}\n{from_tap}");
    }
    let both = "[packages]\nformulae = [\"fish\", \"gh\"]\n";
    let text = whole(&mac(FISH, &["fish"], both), "", true);
    assert_eq!(text.matches(fish).count(), 1, "{text}");
}

#[test]
fn undo_leaves_the_formula_of_the_login_shell_unless_it_takes_the_shell_back() {
    for (both, yes) in [(true, true), (true, false), (false, true), (false, false)] {
        undone(both, yes);
    }
}

const WOULD: &str =
    "Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n";

const GH: &str = "[packages]\nformulae = [\"gh\"]\n";

#[test]
fn named_child() {
    if child() {
        named(&mac(FISH, &["fish"], GH), "fish", true);
    }
}

#[test]
fn whole_child() {
    if child() {
        whole(&mac(FISH, &["gh", "fish", "jq"], GH), WOULD, true);
        println!("== only the shell");
        whole(&mac(FISH, &["gh", "fish"], GH), "", false);
        println!("== listed");
        let config = "[packages]\nformulae = [\"gh\", \"fish\"]\n";
        whole(&mac(FISH, &["gh", "fish"], config), "", false);
    }
}

#[test]
fn undo_child() {
    if child() {
        undone(false, true);
    }
}

#[test]
fn heimr_says_why_the_formula_of_the_login_shell_stays() {
    let flat = |out: String| out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = flat(printed!("named_child"));
    let said = "fish stays, because /opt/homebrew/bin/fish is your login shell";
    assert!(out.contains(said), "{out}");
    assert!(out.contains("chsh -s /bin/zsh"), "{out}");

    let out = flat(printed!("whole_child"));
    let parts: Vec<&str> = out.split("== ").collect();
    let kept = "kept because it is your login shell: fish; without it new terminal windows and SSH sessions do not start. To remove it, switch to another shell with chsh -s /bin/zsh first";
    assert!(parts[0].contains(kept), "{out}");
    assert!(parts[1].contains(kept), "{out}");
    assert!(parts[1].contains("Nothing else to remove."), "{out}");
    let all = "Nothing to remove; every package is in the repo.";
    assert!(parts[2].contains(all), "{out}");
    assert!(!parts[2].contains("login shell"), "{out}");

    let out = flat(printed!("undo_child"));
    let said = "left out: formula fish: /opt/homebrew/bin/fish is your login shell; to remove it, switch to another shell with chsh -s /bin/zsh first";
    assert!(out.contains(said), "{out}");
}
