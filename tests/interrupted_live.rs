use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CONFIG: &str = "[machine.Air]\n\n[manage]\npackages = false\ndefaults = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\napps = false\nheadless = false\n";

const GITCONFIG: &str = "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n";

struct Mac {
    dir: PathBuf,
}

impl Mac {
    fn new(name: &str) -> Mac {
        let dir =
            std::env::temp_dir().join(format!("heimr-interrupted-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = Mac { dir };
        for folder in ["bin", "home", "state", "repo/files/home"] {
            std::fs::create_dir_all(m.dir.join(folder)).unwrap();
        }
        for tool in ["launchctl", "ssh", "curl", "defaults", "scutil"] {
            m.write(&format!("bin/{tool}"), "#!/bin/sh\nexit 1\n");
            m.chmod(&format!("bin/{tool}"), 0o755);
        }
        m.write("gitconfig", GITCONFIG);
        m.write("repo/heimr.toml", CONFIG);
        m.write("repo/files/home/.zshrc", "export A=1\n");
        m.write("home/.zshrc", "export A=1\n");
        m
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn chmod(&self, rel: &str, mode: u32) {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.dir.join(rel), mode).unwrap();
    }

    fn run(&self, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(self.dir.join("repo"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("bin").display()),
            )
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE")
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let o = self.run("git", args);
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn heimr(&self, args: &[&str]) -> (i32, String, String) {
        let repo = self.dir.join("repo").to_string_lossy().into_owned();
        let state = self.dir.join("state/state.json");
        let state = state.to_string_lossy().into_owned();
        let mut all = vec!["--machine", "Air", "--repo", &repo, "--state", &state];
        all.extend(args);
        let o = self.run(env!("CARGO_BIN_EXE_heimr"), &all);
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (
            o.status.code().unwrap_or(-1),
            text(&o.stdout),
            text(&o.stderr),
        )
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ended_process() -> u32 {
    let mut done = Command::new("/usr/bin/true").spawn().unwrap();
    let pid = done.id();
    done.wait().unwrap();
    pid
}

#[test]
fn commit_leaves_out_what_an_interrupted_write_left() {
    let m = Mac::new("commit");
    m.git(&["init", "--quiet"]);
    m.git(&["add", "."]);
    m.git(&["commit", "--quiet", "-m", "start"]);
    let ended = ended_process();
    let left = [
        format!("repo/.heimr.toml.tmp.heimr-{ended}-0"),
        format!("repo/files/home/..f1.heimr-{ended}-0"),
        format!("repo/files/defaults/.dock.plist.heimr-{ended}-3"),
    ];
    let written_now = format!("repo/files/home/..f2.heimr-{}-0", std::process::id());
    for path in left.iter().chain([&written_now]) {
        m.write(path, "half");
    }
    m.write("repo/files/home/.gitignore", "*-0\n");
    m.write("repo/files/home/.zshrc", "export A=2\n");
    let (code, out, err) = m.heimr(&["commit", "-m", "after"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        m.git(&["show", "--name-only", "--format="]),
        "files/home/.gitignore\nfiles/home/.zshrc\n"
    );
    let there = |rel: &String| Path::new(&m.dir.join(rel)).exists();
    assert!(
        !left.iter().any(there),
        "the process that wrote it has been removed"
    );
    assert!(there(&written_now), "its process still runs");
    m.write("repo/files/home/.gitignore", "");
    let (_, out, err) = m.heimr(&["commit", "-m", "the rule went"]);
    let held = m.git(&["ls-files"]);
    assert!(!held.contains(".heimr-"), "{held}{out}{err}");
}

#[test]
fn commands_that_only_read_answer_without_writing_the_state_file() {
    let m = Mac::new("readonly");
    m.write("state/state.lock", "");
    m.chmod("state", 0o500);
    let answers = [
        &["status"][..],
        &["status", "--json"],
        &["plan"],
        &["plan", "--json"],
        &["diff"],
    ]
    .map(|args| (args, m.heimr(args)));
    m.chmod("state", 0o700);
    for (args, (code, out, err)) in answers {
        assert_eq!(code, 0, "{args:?}: {out}{err}");
        assert!(!out.trim().is_empty(), "{args:?}: {err}");
        assert!(err.contains("could not be remembered"), "{args:?}: {err}");
        assert!(err.contains("state.json.tmp"), "{args:?}: {err}");
        if args.contains(&"--json") {
            serde_json::from_str::<serde_json::Value>(&out).unwrap();
        }
    }
    let (code, out, err) = m.heimr(&["status"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
}

#[test]
fn switching_off_and_doctor_run_with_a_damaged_state_file() {
    let m = Mac::new("damaged");
    m.write("state/state.json", "{");
    let commands: [&[&str]; 5] = [
        &["remote", "off"],
        &["remote", "status"],
        &["agent", "status"],
        &["agent", "uninstall"],
        &["doctor", "--remote"],
    ];
    for command in commands {
        let (code, out, err) = m.heimr(command);
        let doctor = command[0] == "doctor";
        assert!(code == 0 || doctor, "{command:?}: {out}{err}");
        assert!(!out.trim().is_empty(), "{command:?}: {err}");
        assert!(err.contains("continues without it"), "{command:?}: {err}");
        assert!(err.contains("it can be deleted"), "{command:?}: {err}");
    }
    let (code, _, err) = m.heimr(&["status"]);
    assert_eq!(code, 1);
    assert!(err.contains("cannot parse state file"), "{err}");
    let kept = std::fs::read_to_string(m.dir.join("state/state.json")).unwrap();
    assert_eq!(kept, "{");
}
