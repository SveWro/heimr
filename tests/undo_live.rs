use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const AREAS: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\napps = false\nheadless = false\n";

const VALUES: &str = "\n[defaults.\"dev.t\"]\nk = 1\n";

const DEFAULTS: &str = r#"#!/bin/sh
at="$HOME/store.plist"
buddy=/usr/libexec/PlistBuddy
case "$1" in
export) cat "$at" ;;
write)
  $buddy -c "Delete :$3" "$at" >/dev/null 2>&1
  $buddy -c "Add :$3 integer $5" "$at" >/dev/null
  if [ -e "$HOME/hang" ]; then : > "$HOME/written"; exec sleep 20; fi ;;
delete)
  $buddy -c "Delete :$3" "$at" >/dev/null
  if [ -e "$HOME/hang" ]; then : > "$HOME/written"; exec sleep 20; fi ;;
import)
  $buddy -c "Delete :k" "$at" >/dev/null 2>&1
  $buddy -c "Merge $3" "$at" >/dev/null ;;
*) exit 1 ;;
esac
"#;

struct Mac {
    dir: PathBuf,
}

impl Mac {
    fn new(name: &str) -> Mac {
        let dir = std::env::temp_dir().join(format!("heimr-undo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = Mac { dir };
        for tool in ["launchctl", "ssh", "curl", "scutil", "killall", "brew"] {
            m.tool(tool, "#!/bin/sh\nexit 1\n");
        }
        m.tool("defaults", DEFAULTS);
        m.config("[machine.Air]\n", VALUES);
        m.write("repo/files/home/.zshrc", "export A=1\n");
        m.write("repo/files/home/.new", "new\n");
        m.write("home/.zshrc", "export A=0\n");
        m.write("state/keep", "");
        m.write(
            "home/store.plist",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>k</key><integer>7</integer></dict></plist>\n",
        );
        m
    }

    fn config(&self, machines: &str, rest: &str) {
        self.write("repo/heimr.toml", &format!("{machines}\n{AREAS}{rest}"));
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn tool(&self, name: &str, text: &str) {
        let rel = format!("bin/{name}");
        self.write(&rel, text);
        self.chmod(&rel, 0o755);
    }

    fn chmod(&self, rel: &str, mode: u32) {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.dir.join(rel), mode).unwrap();
    }

    fn mode(&self, rel: &str) -> u32 {
        let at = std::fs::metadata(self.dir.join(rel)).unwrap();
        at.permissions().mode() & 0o777
    }

    fn text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(rel)).ok()
    }

    fn command(&self, args: &[&str]) -> Command {
        let bin = self.dir.join("bin");
        let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
        c.args(["--machine", "Air", "--repo"])
            .arg(self.dir.join("repo"))
            .arg("--state")
            .arg(self.dir.join("state/state.json"))
            .args(args)
            .current_dir(self.dir.join("repo"))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE")
            .stdin(Stdio::null());
        c
    }

    fn heimr(&self, args: &[&str]) -> (i32, String) {
        let Output {
            status,
            stdout,
            stderr,
        } = self.command(args).output().unwrap();
        let out = String::from_utf8_lossy(&stdout).into_owned();
        let err = String::from_utf8_lossy(&stderr).into_owned();
        (status.code().unwrap_or(-1), out + &err)
    }

    fn kill_after_a_write(&self, args: &[&str]) {
        self.write("home/hang", "");
        let mut child = self
            .command(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while self.text("home/written").is_none() {
            assert!(start.elapsed() < Duration::from_secs(60), "never written");
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_file(self.dir.join("home/hang")).unwrap();
    }

    fn holds(&self, value: i64) -> bool {
        let store = self.text("home/store.plist").unwrap();
        store.contains(&format!("<integer>{value}</integer>"))
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_real_run_is_taken_back_from_the_command_line() {
    let m = Mac::new("whole");
    m.chmod("home/.zshrc", 0o640);
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(1), "{out}");
    assert_eq!(m.mode("state/state.undo"), 0o700);
    assert_eq!(m.mode("state/state.undo/00000001.json"), 0o600);
    let (code, out) = m.heimr(&["undo", "--list"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("terminal"), "{out}");
    let (code, out) = m.heimr(&["undo"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("undo --yes"), "{out}");
    assert!(out.contains("other contents"), "{out}");
    assert!(m.holds(1), "{out}");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7), "{out}");
    assert_eq!(m.text("home/.zshrc").as_deref(), Some("export A=0\n"));
    assert_eq!(m.mode("home/.zshrc"), 0o640);
    assert_eq!(m.text("home/.new"), None);
    let (code, out) = m.heimr(&["apply", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7), "{out}");
    assert_eq!(m.text("home/.new"), None, "{out}");
}

#[test]
fn a_mac_names_the_run_only_when_another_one_asks_for_it() {
    let m = Mac::new("named");
    let ran = |args: &[&str], named: bool| {
        let mut command = m.command(args);
        if named {
            command.env("HEIMR_NAME_RUN", "1");
        }
        String::from_utf8(command.output().unwrap().stdout).unwrap()
    };
    let name = |out: &str| {
        let line = out.lines().find(|l| l.starts_with("this was ")).unwrap();
        line.to_string()
    };
    let applied = ran(&["apply", "--all", "--yes"], true);
    let run: serde_json::Value =
        serde_json::from_str(&m.text("state/state.undo/00000001.json").unwrap()).unwrap();
    assert_eq!(name(&applied), format!("this was run {}", run["at"]));
    let last = applied.lines().last().unwrap();
    assert!(last.contains("Applied "), "{applied}");
    let again = ran(&["apply", "--all", "--yes"], true);
    assert_eq!(name(&again), "this was no run, nothing was recorded");
    let undone = ran(&["undo", "--yes"], true);
    assert_eq!(name(&undone), name(&applied));
    for args in [
        &["apply", "--all", "--yes"][..],
        &["apply", "--all", "--yes"],
        &["undo", "--yes"],
        &["apply", "--yes"],
    ] {
        let out = ran(args, false);
        assert!(!out.contains("this was "), "{args:?}: {out}");
        assert!(!out.contains("taken back here"), "{args:?}: {out}");
        assert!(!out.contains("applied before"), "{args:?}: {out}");
    }
}

#[test]
fn a_mac_counts_what_a_run_left_out_when_another_one_asks_for_it() {
    let m = Mac::new("left");
    let ran = |named: bool| {
        let mut command = m.command(&["apply", "--yes"]);
        if named {
            command.env("HEIMR_NAME_RUN", "1");
        }
        String::from_utf8(command.output().unwrap().stdout).unwrap()
    };
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.write("home/.new", "by hand\n");
    for (value, named, there, line) in [
        (2, true, "theirs\n", true),
        (3, false, "theirs\n", false),
        (4, true, "by hand\n", false),
    ] {
        m.write("repo/files/home/.zshrc", &format!("export A={value}\n"));
        m.write("repo/files/home/.new", there);
        let out = ran(named);
        assert!(out.contains("Applied 1 of 1."), "{out}");
        let said = out.lines().any(|l| l == "entries this run left out: 1");
        assert_eq!(said, line, "{value}: {out}");
        assert_eq!(out.contains("entries this run left out"), line, "{out}");
    }
}

#[test]
fn a_run_killed_in_the_middle_is_taken_back() {
    let m = Mac::new("killed");
    m.kill_after_a_write(&["apply", "--all", "--yes"]);
    assert!(m.holds(1));
    let (_, out) = m.heimr(&["undo", "--list"]);
    assert!(out.contains("cut off"), "{out}");
    let (code, out) = m.heimr(&["undo", "defaults", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7), "{out}");
    let (code, out) = m.heimr(&["apply", "defaults", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7), "{out}");
}

#[test]
fn an_undo_killed_in_the_middle_is_finished_before_an_older_run_goes() {
    let m = Mac::new("undo-killed");
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.config("[machine.Air]\n", &VALUES.replace("k = 1", "k = 2"));
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(2), "{out}");
    m.kill_after_a_write(&["undo", "--yes"]);
    assert!(m.holds(1));
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(1), "{out}");
    assert_eq!(m.text("home/.zshrc").as_deref(), Some("export A=1\n"));
    assert!(m.text("home/.new").is_some(), "{out}");
    assert!(out.contains("has its earlier values already"), "{out}");
    assert!(out.contains("goes on with the run before it"), "{out}");
    let (_, out) = m.heimr(&["undo", "--list"]);
    assert!(out.contains("1 run recorded"), "{out}");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7), "{out}");
    assert_eq!(m.text("home/.new"), None);
}

#[test]
fn an_undo_of_a_whole_domain_killed_between_two_keys_is_finished() {
    let m = Mac::new("whole-domain");
    let (code, out) = m.heimr(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.config(
        "[machine.Air]\n",
        "\n[defaults_whole]\n\"dev.t\" = \"w.plist\"\n",
    );
    m.write(
        "repo/w.plist",
        "<plist version=\"1.0\"><dict><key>k</key><integer>1</integer><key>a</key><integer>2</integer><key>b</key><integer>3</integer></dict></plist>\n",
    );
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(1) && m.holds(2) && m.holds(3), "{out}");
    m.kill_after_a_write(&["undo", "--yes"]);
    assert!(m.holds(7) && !m.holds(2) && m.holds(3));
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(m.holds(7) && !m.holds(3), "{out}");
    assert!(m.text("home/.new").is_some(), "{out}");
    let (_, out) = m.heimr(&["undo", "--list"]);
    assert!(out.contains("1 run recorded"), "{out}");
}

#[test]
fn undo_works_while_the_config_does_not_load() {
    let m = Mac::new("broken");
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.write("repo/heimr.toml", "[machine\n");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("goes on without it"), "{out}");
    assert!(m.holds(7), "{out}");
}

#[test]
fn undo_works_on_a_mac_whose_section_is_gone() {
    let m = Mac::new("gone");
    let store = m.text("home/store.plist").unwrap();
    let kept = "<dict><key>kept</key><integer>3</integer>";
    m.write("home/store.plist", &store.replace("<dict>", kept));
    let own = "[machine.Mini]\n\n[machine.Air.defaults.\"dev.t\"]\nkept = 3\n";
    m.config(own, VALUES);
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let remembers = || m.text("state/state.json").unwrap().contains("dev.t/kept");
    assert!(remembers());
    m.config("[machine.Mini]\n", VALUES);
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("heimr capture records"), "{out}");
    assert!(m.holds(7), "{out}");
    assert_eq!(m.text("home/.new"), None);
    assert!(remembers());
}

#[test]
fn a_controlling_mac_refuses_undo_and_may_list() {
    let m = Mac::new("control");
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.config("[machine.Air]\ncontrol = true\n\n[machine.Mini]\n", VALUES);
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("only controls the other Macs"), "{out}");
    assert!(m.holds(1), "{out}");
    let (code, out) = m.heimr(&["undo", "--list"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_damaged_state_file_stops_undo_and_stays_as_it_is() {
    let m = Mac::new("state");
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    m.write("state/state.json", "{");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(m.holds(1), "{out}");
    assert_eq!(m.text("state/state.json").as_deref(), Some("{"));
    let (code, out) = m.heimr(&["undo", "--list"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_dotfile_whose_name_begins_with_a_tilde_comes_back() {
    let m = Mac::new("tilde");
    m.write("repo/files/home/~", "new\n");
    m.write("repo/files/home/~root/x", "new\n");
    m.write("home/~root/x", "mine\n");
    let (code, out) = m.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("cannot bring back"), "{out}");
    assert_eq!(m.text("home/~").as_deref(), Some("new\n"), "{out}");
    assert_eq!(m.text("home/~root/x").as_deref(), Some("new\n"), "{out}");
    let (code, out) = m.heimr(&["undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(m.text("home/~"), None, "{out}");
    assert_eq!(m.text("home/~root/x").as_deref(), Some("mine\n"), "{out}");
}
