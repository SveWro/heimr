use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const LABEL: &str = "com.example.my backup";

const CONFIG: &str = "[machine.Air]\n\n[manage]\npackages = false\ndefaults = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\napps = false\nheadless = false\n";

const BREW: &str = r#"#!/bin/sh
at="$HOME/brew"
echo "$*" >> "$HOME/calls"
if [ "$1 $2" = "services stop" ] && [ ! -e "$at/$3" ]; then
  echo "Warning: Service $3 is not started." >&2; exit 0
fi
case "$1 $2" in
"--version "*) echo "Homebrew 7.0.7" ;;
"services list")
  if [ -e "$at/redis" ]; then
    status=$(cat "$at/redis")
    file="$HOME/Library/LaunchAgents/homebrew.mxcl.redis.plist"
  else
    status=none
    file="/opt/homebrew/opt/redis/homebrew.mxcl.redis.plist"
  fi
  [ ! -s "$HOME/until-logout" ] || file="/opt/homebrew/opt/redis/homebrew.mxcl.redis.plist"
  printf '[{"name":"redis","status":"%s","user":null,"file":"%s","exit_code":null}]' "$status" "$file" ;;
"services start") mkdir -p "$at" && echo started > "$at/$3" && : > "$HOME/until-logout" ;;
"services run") mkdir -p "$at" && echo started > "$at/$3" && echo yes > "$HOME/until-logout" ;;
"services stop") rm "$at/$3" ;;
"info --json=v2") echo '{"formulae":[],"casks":[]}' ;;
"list --formula") ;;
*) exit 1 ;;
esac
if [ "$1 $2" = "services stop" ] && [ -s "$HOME/stop-at-brew" ]; then
  : > "$HOME/stop-at-brew"; kill -9 $PPID
fi
"#;

const LAUNCHCTL: &str = r#"#!/bin/sh
at="$HOME/launchd"
mkdir -p "$at/on" "$at/off"
label="${2#gui/*/}"
case "$1" in
print)
  [ -e "$at/on/$label" ] || { echo "Could not find service" >&2; exit 113; }
  cat "$at/on/$label" ;;
print-disabled)
  echo "disabled services = {"
  for f in "$at"/off/*; do [ -e "$f" ] && printf '\t\t"%s" => disabled\n' "${f##*/}"; done
  echo "}" ;;
bootstrap)
  echo "$*" >> "$HOME/calls"
  label=$(/usr/libexec/PlistBuddy -c "Print :Label" "$3")
  [ -e "$at/off/$label" ] && { echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; }
  {
    printf 'gui/501/%s = {\n\tpath = %s\n\tstate = running\n\n\targuments = {\n' "$label" "$3"
    /usr/libexec/PlistBuddy -c "Print :ProgramArguments" "$3" | sed '1d;$d' | sed "s/^ */$(printf '\t\t')/"
    printf '\t}\n\n\tlast exit code = (never exited)\n}\n'
  } > "$at/on/$label" ;;
bootout)
  echo "$*" >> "$HOME/calls"; rm "$at/on/$label"
  [ ! -e "$HOME/stop-at-bootout" ] || { rm "$HOME/stop-at-bootout"; kill -9 $PPID; } ;;
enable)
  echo "$*" >> "$HOME/calls"; rm -f "$at/off/$label"
  [ ! -e "$HOME/stop-at-enable" ] || { rm "$HOME/stop-at-enable"; kill -9 $PPID; } ;;
disable)
  echo "$*" >> "$HOME/calls"; : > "$at/off/$label"
  [ ! -e "$HOME/stop-at-disable" ] || { rm "$HOME/stop-at-disable"; kill -9 $PPID; } ;;
*) exit 1 ;;
esac
"#;

const DEFAULTS: &str = r#"#!/bin/sh
at="$HOME/store.plist"
case "$1" in
export) cat "$at" ;;
write)
  /usr/libexec/PlistBuddy -c "Set :$3 $5" "$at"
  [ ! -e "$HOME/stop-at-write" ] || { rm "$HOME/stop-at-write"; kill -9 $PPID; } ;;
*) exit 1 ;;
esac
"#;

struct Mac {
    dir: PathBuf,
}

impl Mac {
    fn new(name: &str) -> Mac {
        let folder = format!("heimr-services-{}-{name}", std::process::id());
        let m = Mac {
            dir: std::env::temp_dir().join(folder),
        };
        let _ = std::fs::remove_dir_all(&m.dir);
        for tool in ["ssh", "curl", "scutil", "killall", "defaults", "osascript"] {
            m.tool(tool, "#!/bin/sh\nexit 1\n");
        }
        m.tool("brew", BREW);
        m.tool("launchctl", LAUNCHCTL);
        m.tool("stat", "#!/bin/sh\nid -un\n");
        m.write("repo/heimr.toml", CONFIG);
        m.write("state/keep", "");
        m.write(&plist(), &job("--all"));
        m
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn tool(&self, name: &str, text: &str) {
        let rel = format!("bin/{name}");
        self.write(&rel, text);
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.dir.join(rel), mode).unwrap();
    }

    fn heimr(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["--machine", "Air", "--repo"])
            .arg(self.dir.join("repo"))
            .arg("--state")
            .arg(self.dir.join("state/state.json"))
            .args(args)
            .current_dir(self.dir.join("repo"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("bin").display()),
            )
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (out.status.code().unwrap_or(-1), flat)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, text) = self.heimr(args);
        assert_eq!(code, 0, "{args:?}: {text}");
        text
    }

    fn settled(&self, words: &str) {
        let text = self.ok(&["status"]);
        assert!(text.contains(words), "{words}: {text}");
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.join(rel)).unwrap()
    }

    fn config(&self) -> String {
        self.text("repo/heimr.toml")
    }

    fn holds(&self, rel: &str) -> bool {
        self.dir.join(rel).exists()
    }

    fn calls(&self) -> usize {
        let text = std::fs::read_to_string(self.dir.join("home/calls")).unwrap_or_default();
        let reads = ["list", "--version", "info"];
        text.lines()
            .filter(|l| !reads.iter().any(|r| l.contains(r)))
            .count()
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn plist() -> String {
    format!("home/Library/LaunchAgents/{LABEL}.plist")
}

fn job(argument: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>{LABEL}</string><key>ProgramArguments</key><array><string>/bin/ls</string><string>{argument}</string></array></dict></plist>\n")
}

fn copy() -> String {
    format!("repo/files/home/Library/LaunchAgents/{LABEL}.plist")
}

fn with_a_setting(name: &str) -> Mac {
    let m = Mac::new(name);
    m.tool("defaults", DEFAULTS);
    let store = "<plist version=\"1.0\"><dict><key>k</key><integer>7</integer></dict></plist>\n";
    m.write("home/store.plist", store);
    let config = CONFIG.replace("defaults = false\n", "");
    let rest = format!("\n[services]\nagents = [\"{LABEL}\"]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    m.write("repo/heimr.toml", &format!("{config}{rest}"));
    m
}

fn undo_in_two_parts(m: &Mac, stop: &str) -> String {
    m.write(&format!("home/{stop}"), "");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, -1, "{out}");
    let store = std::fs::read_to_string(m.dir.join("home/store.plist")).unwrap();
    assert!(store.contains("<integer>7</integer>"), "{store}");
    let out = m.ok(&["undo", "--yes"]);
    let list = m.ok(&["undo", "--list"]);
    assert!(list.contains("No run of heimr apply"), "{list}");
    out
}

fn loaded() -> String {
    format!("home/launchd/on/{LABEL}")
}

#[test]
fn a_formula_service_goes_from_the_list_to_running_and_back() {
    let m = Mac::new("brew");
    m.ok(&["services", "add", "redis"]);
    assert!(
        m.config().contains("[services]\nbrew = [\"redis\"]"),
        "{}",
        m.config()
    );
    assert_eq!(m.calls(), 0);
    let (code, plan) = m.heimr(&["plan"]);
    assert_eq!(code, 2, "{plan}");
    assert!(plan.contains("service redis"), "{plan}");
    let (code, refused) = m.heimr(&["apply"]);
    assert_eq!(code, 2, "{refused}");
    assert_eq!(m.calls(), 0);
    m.ok(&["apply", "--yes"]);
    assert!(m.holds("home/brew/redis"));
    m.settled("in sync on Air (1 entry)");
    m.ok(&["undo", "--yes"]);
    assert!(!m.holds("home/brew/redis"));
    m.ok(&["services", "start", "redis"]);
    m.ok(&["services", "restart", "redis"]);
    let json = m.ok(&["services", "list", "--json"]);
    assert!(json.contains("\"state\": \"running\""), "{json}");
    m.ok(&["services", "remove", "redis"]);
    assert!(m.holds("home/brew/redis"));
    assert!(!m.config().contains("redis"), "{}", m.config());
    let (code, text) = m.heimr(&["services", "remove", "redis", "--stop"]);
    assert_eq!(code, 4, "{text}");
    m.ok(&["services", "stop", "redis"]);
    assert!(!m.holds("home/brew/redis"));
}

#[test]
fn an_agent_from_the_repo_is_loaded_reloaded_and_unloaded() {
    let m = Mac::new("agent");
    let file = format!("~/Library/LaunchAgents/{LABEL}.plist");
    m.ok(&["files", "add", &file]);
    m.ok(&["services", "add", LABEL, "--to", "here"]);
    assert!(m.config().contains("[machine.Air.services]"));
    m.ok(&["check"]);
    let (_, plan) = m.heimr(&["plan"]);
    assert!(plan.contains("runs /bin/ls with 1 argument"), "{plan}");
    m.ok(&["apply", "--yes"]);
    assert!(m.holds(&loaded()));
    m.settled("in sync on Air (2 entries)");

    m.write(
        &format!("repo/files/home/Library/LaunchAgents/{LABEL}.plist"),
        &job("--some thing"),
    );
    let (_, plan) = m.heimr(&["plan"]);
    assert!(
        plan.contains("again with the new property list; it runs /bin/ls"),
        "{plan}"
    );
    m.ok(&["apply", "--yes"]);
    let now = std::fs::read_to_string(m.dir.join(loaded())).unwrap();
    assert!(now.contains("--some thing"), "{now}");
    m.settled("in sync on Air (2 entries)");

    m.ok(&["services", "stop", LABEL]);
    assert!(!m.holds(&loaded()));
    assert!(m.holds(&format!("home/launchd/off/{LABEL}")));
    let (_, status) = m.heimr(&["status"]);
    assert!(status.contains("1 to apply"), "{status}");
    m.ok(&["apply", "--yes"]);
    assert!(m.holds(&loaded()));
    m.ok(&["services", "remove", LABEL, "--stop"]);
    assert!(!m.holds(&loaded()));
    assert!(!m.config().contains("[machine.Air.services]\nagents"));
}

#[test]
fn an_undo_that_was_stopped_still_keeps_the_agent_from_the_next_login() {
    let m = with_a_setting("stopped-off");
    m.ok(&["apply", "--all", "--yes"]);
    assert!(m.holds(&loaded()));
    let out = undo_in_two_parts(&m, "stop-at-write");
    assert!(!m.holds(&loaded()));
    assert!(m.holds(&format!("home/launchd/off/{LABEL}")), "{out}");
    assert!(out.contains("not loaded, not finished"), "{out}");
    assert!(out.contains("Took back 1 of 1 change."), "{out}");
}

#[test]
fn an_undo_that_was_stopped_after_the_agent_was_switched_off_is_done() {
    let m = with_a_setting("stopped-late");
    m.ok(&["apply", "--all", "--yes"]);
    let out = undo_in_two_parts(&m, "stop-at-disable");
    assert!(m.holds(&format!("home/launchd/off/{LABEL}")), "{out}");
    assert!(out.contains("already has the earlier values"), "{out}");
}

#[test]
fn an_undo_that_was_stopped_still_loads_the_agent_with_its_earlier_property_list() {
    for stop in ["stop-at-write", "stop-at-bootout"] {
        let m = with_a_setting(stop);
        m.write(&copy(), &job("--all"));
        m.ok(&["apply", "services", "--all", "--yes"]);
        std::fs::remove_dir_all(m.dir.join("state/state.undo")).unwrap();
        m.write(&copy(), &job("--some"));
        m.ok(&["apply", "--all", "--yes"]);
        let list = || std::fs::read_to_string(m.dir.join(loaded())).unwrap_or_default();
        assert!(list().contains("--some"), "{}", list());
        let out = undo_in_two_parts(&m, stop);
        assert!(list().contains("--all"), "{stop}: {}{out}", list());
        assert!(out.contains("Took back 1 of 1 change."), "{stop}: {out}");
    }
}

fn killed(m: &Mac, stop: &str, args: &[&str]) {
    m.write(&format!("home/{stop}"), "now");
    let (code, out) = m.heimr(args);
    assert_eq!(code, -1, "{stop}: {out}");
}

fn only_services(name: &str, list: &str) -> Mac {
    let m = Mac::new(name);
    m.write(
        "repo/heimr.toml",
        &format!("{CONFIG}\n[services]\n{list}\n"),
    );
    m
}

fn redis_until_logout(name: &str) -> Mac {
    let m = only_services(name, "brew = [\"redis\"]");
    m.write("home/brew/redis", "started\n");
    m.write("home/until-logout", "yes\n");
    m.ok(&["apply", "--all", "--yes"]);
    assert_eq!(m.text("home/until-logout"), "");
    m
}

fn nothing_is_recorded(m: &Mac) {
    let list = m.ok(&["undo", "--list"]);
    assert!(list.contains("No run of heimr apply"), "{list}");
}

#[test]
fn an_undo_killed_between_the_two_steps_of_an_agent_is_finished() {
    let m = only_services("between-agent", &format!("agents = [\"{LABEL}\"]"));
    let off = format!("home/launchd/off/{LABEL}");
    m.write(&off, "");
    m.ok(&["apply", "--all", "--yes"]);
    assert!(m.holds(&loaded()) && !m.holds(&off));
    killed(&m, "stop-at-bootout", &["undo", "--yes"]);
    assert!(!m.holds(&loaded()) && !m.holds(&off));
    let out = m.ok(&["undo", "--yes"]);
    assert!(m.holds(&off), "{out}");
    assert!(out.contains("Took back 1 of 1 change."), "{out}");
    nothing_is_recorded(&m);
}

#[test]
fn an_undo_killed_between_the_two_steps_of_a_formula_service_is_finished() {
    let m = redis_until_logout("between-brew");
    killed(&m, "stop-at-brew", &["undo", "--yes"]);
    assert!(!m.holds("home/brew/redis"));
    let out = m.ok(&["undo", "--yes"]);
    assert!(m.holds("home/brew/redis"), "{out}");
    assert_eq!(m.text("home/until-logout"), "yes\n", "{out}");
    nothing_is_recorded(&m);
}

#[test]
fn a_service_stopped_by_hand_after_the_run_is_not_taken_for_an_unfinished_undo() {
    let m = redis_until_logout("by-hand");
    m.ok(&["services", "stop", "redis"]);
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("changed on this Mac since that run"), "{out}");
    assert!(!m.holds("home/brew/redis"), "{out}");
}

fn switched_off(m: &Mac) -> String {
    let on = m.config();
    let off = on.replace("[manage]\n", "[manage]\nservices = false\n");
    m.write("repo/heimr.toml", &off);
    on
}

#[test]
fn a_stopped_undo_leaves_services_alone_that_are_switched_off_by_now() {
    let m = with_a_setting("stopped-area-off");
    m.ok(&["apply", "--all", "--yes"]);
    killed(&m, "stop-at-write", &["undo", "--yes"]);
    let on = switched_off(&m);
    let calls = m.calls();
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(m.calls(), calls, "{out}");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("services is switched off"), "{out}");
    m.write("repo/heimr.toml", &on);
    m.ok(&["undo", "--yes"]);
    assert!(m.holds(&format!("home/launchd/off/{LABEL}")));
    nothing_is_recorded(&m);
}

#[test]
fn a_stopped_undo_keeps_the_agent_it_owes_while_services_are_switched_off() {
    for stop in ["stop-at-write", "stop-at-bootout"] {
        let m = with_new_arguments(&format!("owed-{stop}"));
        m.ok(&["apply", "--all", "--yes"]);
        killed(&m, stop, &["undo", "--yes"]);
        let on = switched_off(&m);
        let calls = m.calls();
        for _ in 0..2 {
            let (code, out) = m.heimr(&["undo", "--yes"]);
            assert_eq!(code, 1, "{stop}: {out}");
            assert!(out.contains("services is switched off"), "{stop}: {out}");
        }
        assert_eq!(m.calls(), calls, "{stop}");
        m.write("repo/heimr.toml", &on);
        let out = m.ok(&["undo", "--yes"]);
        assert!(m.text(&loaded()).contains("--all"), "{stop}: {out}");
        nothing_is_recorded(&m);
    }
}

fn with_new_arguments(name: &str) -> Mac {
    let m = with_a_setting(name);
    m.write(&copy(), &job("--all"));
    m.ok(&["apply", "services", "--all", "--yes"]);
    std::fs::remove_dir_all(m.dir.join("state/state.undo")).unwrap();
    m.write(&copy(), &job("--some"));
    m
}

#[test]
fn an_agent_that_a_stopped_apply_left_unloaded_is_loaded_again_by_undo() {
    for (name, again) in [("apply-stopped", false), ("both-stopped", true)] {
        let m = with_new_arguments(name);
        killed(&m, "stop-at-bootout", &["apply", "--all", "--yes"]);
        assert!(!m.holds(&loaded()));
        if again {
            killed(&m, "stop-at-write", &["undo", "--yes"]);
            assert!(!m.holds(&loaded()));
        }
        let out = m.ok(&["undo", "--yes"]);
        assert!(m.holds(&loaded()), "{name}: {out}");
        assert!(m.text(&loaded()).contains("--all"), "{name}: {out}");
        nothing_is_recorded(&m);
    }
}

#[test]
fn undo_leaves_an_agent_stopped_that_was_stopped_since_the_run() {
    let m = with_new_arguments("stopped-since");
    m.ok(&["apply", "--all", "--yes"]);
    m.ok(&["services", "stop", LABEL]);
    let out = m.ok(&["undo", "--yes"]);
    assert!(m.text(&plist()).contains("--all"), "{out}");
    assert!(!m.holds(&loaded()), "{out}");
}

fn off() -> String {
    format!("home/launchd/off/{LABEL}")
}

fn boot_out(m: &Mac) {
    std::fs::remove_file(m.dir.join(loaded())).unwrap();
}

#[test]
fn undo_leaves_an_agent_out_that_was_booted_out_after_a_whole_run() {
    for (name, listed) in [("out-listed", true), ("out-unlisted", false)] {
        let m = with_new_arguments(name);
        m.ok(&["apply", "--all", "--yes"]);
        if !listed {
            let config = m.config().replace(&format!("\"{LABEL}\""), "");
            m.write("repo/heimr.toml", &config);
        }
        boot_out(&m);
        let out = m.ok(&["undo", "--yes"]);
        assert!(m.text(&plist()).contains("--all"), "{name}: {out}");
        assert!(!m.holds(&loaded()), "{name}: {out}");
    }
}

#[test]
fn a_run_after_a_stopped_one_remembers_that_the_agent_was_loaded_before() {
    for (name, again) in [("stopped-then-whole", false), ("stopped-twice", true)] {
        let m = with_new_arguments(name);
        let apply = ["apply", "--all", "--yes"];
        killed(&m, "stop-at-bootout", &apply);
        if again {
            killed(&m, "stop-at-enable", &apply);
        } else {
            m.ok(&apply);
            assert!(m.text(&loaded()).contains("--some"));
        }
        for _ in 0..2 {
            m.ok(&["undo", "--yes"]);
        }
        assert!(m.holds(&loaded()) && !m.holds(&off()), "{name}");
        assert!(m.text(&loaded()).contains("--all"), "{name}");
        nothing_is_recorded(&m);
    }
}

#[test]
fn a_whole_run_after_a_stopped_one_ends_what_was_stopped() {
    let m = with_new_arguments("whole-then-by-hand");
    killed(&m, "stop-at-bootout", &["apply", "--all", "--yes"]);
    m.ok(&["apply", "--all", "--yes"]);
    boot_out(&m);
    let out = m.ok(&["undo", "--yes"]);
    m.heimr(&["undo", "--yes"]);
    assert!(m.text(&plist()).contains("--all"), "{out}");
    assert!(!m.holds(&loaded()), "{out}");
}

#[test]
fn heimr_services_stop_counts_more_than_a_stopped_undo_or_apply() {
    for stopped in ["undo", "apply"] {
        let m = with_new_arguments(&format!("stop-after-{stopped}"));
        if stopped == "undo" {
            m.ok(&["apply", "--all", "--yes"]);
        }
        let all: &[&str] = if stopped == "undo" { &[] } else { &["--all"] };
        killed(&m, "stop-at-bootout", &[&[stopped, "--yes"], all].concat());
        m.ok(&["services", "stop", LABEL]);
        assert!(m.holds(&off()));
        let out = m.ok(&["undo", "--yes"]);
        assert!(m.text(&plist()).contains("--all"), "{stopped}: {out}");
        assert!(!m.holds(&loaded()), "{stopped}: {out}");
    }
}

#[test]
fn heimr_services_stop_counts_for_an_agent_that_ran_until_logout() {
    let m = with_new_arguments("stop-until-logout");
    m.write(&off(), "");
    killed(&m, "stop-at-enable", &["apply", "--all", "--yes"]);
    m.ok(&["services", "stop", LABEL]);
    m.heimr(&["undo", "--yes"]);
    assert!(m.holds(&off()) && !m.holds(&loaded()));
}

#[test]
fn heimr_services_stop_counts_for_a_formula_that_is_stopped_already() {
    let m = redis_until_logout("stop-twice");
    killed(&m, "stop-at-brew", &["undo", "--yes"]);
    let said = m.ok(&["services", "stop", "redis"]);
    assert!(said.contains("is stopped already"), "{said}");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(!m.holds("home/brew/redis"), "{out}");
}

#[test]
fn an_apply_killed_while_it_loads_an_agent_is_taken_back() {
    let agents = format!("agents = [\"{LABEL}\"]");
    for (stop, was_off) in [("stop-at-enable", true), ("stop-at-bootout", false)] {
        let m = only_services(&format!("apply-{stop}"), &agents);
        if was_off {
            m.write(&off(), "");
        } else {
            m.ok(&["apply", "--all", "--yes"]);
            std::fs::remove_dir_all(m.dir.join("state/state.undo")).unwrap();
            m.write(&plist(), &job("--some"));
        }
        killed(&m, stop, &["apply", "--all", "--yes"]);
        assert!(!m.holds(&loaded()) && !m.holds(&off()));
        let out = m.ok(&["undo", "--yes"]);
        assert_eq!(m.holds(&off()), was_off, "{stop}: {out}");
        assert_eq!(m.holds(&loaded()), !was_off, "{stop}: {out}");
        nothing_is_recorded(&m);
    }
}

#[test]
fn an_apply_killed_between_the_two_steps_of_a_formula_service_is_taken_back() {
    let m = only_services("apply-brew", "brew = [\"redis\"]");
    m.write("home/brew/redis", "started\n");
    m.write("home/until-logout", "yes\n");
    killed(&m, "stop-at-brew", &["apply", "--all", "--yes"]);
    assert!(!m.holds("home/brew/redis"));
    let out = m.ok(&["undo", "--yes"]);
    assert!(m.holds("home/brew/redis"), "{out}");
    assert_eq!(m.text("home/until-logout"), "yes\n", "{out}");
    nothing_is_recorded(&m);
}

#[test]
fn a_new_property_list_does_not_change_whether_an_agent_starts_at_login() {
    let m = with_new_arguments("until-logout-file");
    m.write(&off(), "");
    m.ok(&["apply", "files", "--all", "--yes"]);
    assert!(m.text(&loaded()).contains("--some"));
    assert!(m.holds(&off()));
}

#[test]
fn undo_takes_back_a_property_list_and_a_service_that_ran_until_logout_at_once() {
    for stop in ["", "stop-at-bootout", "stop-at-enable"] {
        let m = with_new_arguments(&format!("both-until-logout-{stop}"));
        m.write(&off(), "");
        m.ok(&["apply", "--all", "--yes"]);
        assert!(!m.holds(&off()));
        if !stop.is_empty() {
            killed(&m, stop, &["undo", "--yes"]);
        }
        let out = m.ok(&["undo", "--yes"]);
        assert!(m.text(&loaded()).contains("--all"), "{stop}: {out}");
        assert!(m.holds(&off()), "{stop}: {out}");
        nothing_is_recorded(&m);
    }
}

const CUT: &str = r#"#!/bin/sh
real="$(dirname "$0")/real-$(basename "$0")"
count() {
  [ -s "$HOME/cut-at" ] || return 0
  n=$(cat "$HOME/cut-at")
  if [ "$n" = 1 ]; then : > "$HOME/cut-at"; kill -9 $PPID; exit 0; fi
  echo $((n - 1)) > "$HOME/cut-at"
}
case "$1 $2" in
print*|--version*|"services list"|info*|list*) exec "$real" "$@" ;;
esac
"$real" "$@"
code=$?
count
exit $code
"#;

const APPLY: &[&str] = &["apply", "--all", "--yes"];
const UNDO: &[&str] = &["undo", "--yes"];
const NOTE: &str = "state/state.undo/steps.json";

fn cuts_anywhere(m: &Mac) {
    for (name, text) in [("launchctl", LAUNCHCTL), ("brew", BREW)] {
        m.tool(&format!("real-{name}"), text);
        m.tool(name, CUT);
    }
}

fn cut(m: &Mac, at: usize, args: &[&str]) -> bool {
    m.write("home/cut-at", &at.to_string());
    let (code, _) = m.heimr(args);
    m.write("home/cut-at", "");
    code == -1
}

fn both_services(name: &str, start: &str) -> Mac {
    let m = Mac::new(name);
    m.write(&copy(), &job("--all"));
    let list = format!("\n[services]\nagents = [\"{LABEL}\"]\nbrew = [\"redis\"]\n");
    m.write("repo/heimr.toml", &format!("{CONFIG}{list}"));
    m.write("home/until-logout", "");
    m.ok(&["apply", "services", "--all", "--yes"]);
    std::fs::remove_dir_all(m.dir.join("state/state.undo")).unwrap();
    if start == "until logout" {
        m.write("home/until-logout", "yes\n");
    }
    if start == "off" || start == "out" {
        boot_out(&m);
        std::fs::remove_file(m.dir.join("home/brew/redis")).unwrap();
    }
    if start == "off" || start == "until logout" {
        m.write(&off(), "");
    }
    m.write(&copy(), &job("--some"));
    cuts_anywhere(&m);
    m
}

fn how_it_is(m: &Mac) -> String {
    let up = m.holds(&loaded());
    let agent = match (up, m.holds(&off())) {
        (true, false) => "up",
        (true, true) => "up until logout",
        (false, false) => "out",
        (false, true) => "off",
    };
    let old = |rel: &str| m.text(rel).contains("--all");
    let running = if up && !old(&loaded()) { "new" } else { "old" };
    let list = if old(&plist()) { "old" } else { "new" };
    let brew = match m.holds("home/brew/redis") {
        false => "stopped",
        true if m.text("home/until-logout").is_empty() => "started",
        true => "started until logout",
    };
    format!("agent {agent} {running}, list {list}, redis {brew}")
}

fn settled(m: &Mac, start: &str) -> String {
    let now = how_it_is(m);
    match start {
        "out" => now.replace("agent off", "agent out"),
        _ => now,
    }
}

fn undone(m: &Mac) {
    for _ in 0..4 {
        let (code, out) = m.heimr(UNDO);
        assert!(code == 0, "{out}");
        if out.contains("No run of heimr apply") {
            return;
        }
    }
    panic!("a record remains");
}

fn cut_off_everywhere(start: &'static str, name: &str, before: &[&[&str]], after: &[&[&str]]) {
    let (cut_run, whole) = before.split_last().unwrap();
    for at in 1..40 {
        let m = both_services(&format!("cut-{name}-{start}-{at}"), start);
        let at_first = how_it_is(&m);
        for args in whole {
            m.ok(args);
        }
        if !cut(&m, at, cut_run) {
            assert!(at > 1, "{name} {start}");
            return;
        }
        let there = how_it_is(&m);
        for args in after {
            m.ok(args);
        }
        undone(&m);
        assert_eq!(settled(&m, start), at_first, "{name} at {at}, left {there}");
        assert!(!m.holds(NOTE), "{name} {start} at {at}: {}", m.text(NOTE));
        if name == "undo" {
            m.ok(APPLY);
            undone(&m);
            assert_eq!(settled(&m, start), at_first, "{name} at {at}, once more");
        }
    }
    panic!("{name} {start} never ran whole");
}

const STARTS: &[&str] = &["login", "until logout", "off", "out"];

fn from_each(
    starts: &'static [&str],
    name: &'static str,
    before: &'static [&[&str]],
    after: &'static [&[&str]],
) {
    let run = |start: &&'static str| {
        let start = *start;
        std::thread::spawn(move || cut_off_everywhere(start, name, before, after))
    };
    let runs: Vec<_> = starts.iter().map(run).collect();
    let failed = runs.into_iter().filter_map(|run| run.join().err()).count();
    assert_eq!(failed, 0, "{name} from {starts:?}");
}

#[test]
fn an_apply_cut_off_anywhere_is_taken_back() {
    from_each(STARTS, "apply", &[APPLY], &[]);
}

#[test]
fn an_apply_cut_off_anywhere_and_run_again_is_taken_back() {
    from_each(STARTS, "apply-again", &[APPLY], &[APPLY]);
}

#[test]
fn an_undo_cut_off_anywhere_is_finished() {
    from_each(STARTS, "undo", &[APPLY, UNDO], &[]);
}

#[test]
fn an_undo_cut_off_anywhere_before_the_next_apply_is_finished() {
    from_each(STARTS, "undo-apply", &[APPLY, UNDO], &[APPLY]);
}

#[test]
fn an_apply_of_the_files_alone_cut_off_anywhere_is_taken_back() {
    const FILES: &[&str] = &["apply", "files", "--all", "--yes"];
    from_each(&STARTS[..2], "files", &[FILES], &[]);
    from_each(&STARTS[..2], "files-undo", &[FILES, UNDO], &[]);
}

#[test]
fn a_restart_cut_off_anywhere_does_not_keep_undo_from_the_run_before() {
    const AGENT: &[&str] = &["services", "restart", LABEL];
    const FORMULA: &[&str] = &["services", "restart", "redis"];
    from_each(STARTS, "restart-agent", &[APPLY, AGENT], &[]);
    from_each(&STARTS[1..], "restart-formula", &[APPLY, FORMULA], &[]);
}

#[test]
fn undo_of_the_files_alone_does_not_load_an_agent_heimr_was_switching_off() {
    let m = both_services("files-of-off", "off");
    m.ok(APPLY);
    m.tool("launchctl", LAUNCHCTL);
    killed(&m, "stop-at-bootout", UNDO);
    assert!(!m.holds(&loaded()) && !m.holds(&off()));
    let out = m.ok(&["undo", "files", "--yes"]);
    assert!(m.text(&plist()).contains("--all"), "{out}");
    assert!(!m.holds(&loaded()), "{out}");
    undone(&m);
    assert!(m.holds(&off()) && !m.holds(&loaded()));
}

#[test]
fn an_undo_that_is_done_leaves_nothing_for_the_next_one() {
    let m = only_services("note-formula", "brew = [\"redis\"]");
    m.write("home/until-logout", "");
    cuts_anywhere(&m);
    m.ok(APPLY);
    assert!(cut(&m, 1, UNDO));
    m.ok(UNDO);
    m.ok(APPLY);
    assert!(m.holds("home/brew/redis"));
    let out = m.ok(UNDO);
    assert!(!m.holds("home/brew/redis"), "{out}");

    let m = only_services("note-new-list", &format!("agents = [\"{LABEL}\"]"));
    m.write(&copy(), &job("--some"));
    std::fs::remove_file(m.dir.join(plist())).unwrap();
    cuts_anywhere(&m);
    m.ok(APPLY);
    assert!(cut(&m, 1, UNDO));
    m.ok(UNDO);
    m.ok(APPLY);
    assert!(m.holds(&loaded()));
    let out = m.ok(UNDO);
    assert!(!m.holds(&loaded()) && !m.holds(&plist()), "{out}");
}

#[test]
fn an_agent_heimr_saw_up_again_counts_as_stopped_by_hand_afterwards() {
    for seen_by in [&["status"][..], &["capture", "--yes"]] {
        let m = with_new_arguments(&format!("seen-{}", seen_by[0]));
        let on = format!("{}-kept", loaded());
        std::fs::copy(m.dir.join(loaded()), m.dir.join(&on)).unwrap();
        killed(&m, "stop-at-bootout", APPLY);
        assert!(m.holds(NOTE));
        m.ok(&["status"]);
        assert!(m.holds(NOTE));
        std::fs::rename(m.dir.join(&on), m.dir.join(loaded())).unwrap();
        m.heimr(seen_by);
        assert!(!m.holds(NOTE), "{seen_by:?}");
        boot_out(&m);
        let out = m.heimr(UNDO);
        assert!(!m.holds(&loaded()), "{seen_by:?}: {out:?}");
    }
}

#[test]
fn json_is_only_for_the_list() {
    let m = Mac::new("json");
    let (code, text) = m.heimr(&["services", "start", "redis", "--json"]);
    assert_eq!(code, 2, "{text}");
    assert_eq!(m.calls(), 0);
    let (code, text) = m.heimr(&["services", "add", "nosuch"]);
    assert_eq!(code, 4, "{text}");
}
