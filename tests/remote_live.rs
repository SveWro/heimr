use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CONFIG: &str = "[machine.Ctrl]\n\n[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.remotelivetest\"]\nk = 1\n";

const LAUNCHCTL: &str = "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/../launchctl.log\"\n";

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-remote-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["home", "bin", "c-state", "t-state"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let launchctl = dir.join("bin/launchctl");
        std::fs::write(&launchctl, LAUNCHCTL).unwrap();
        std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
        dir.join("gitconfig"),
        "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
    )
    .unwrap();
        let world = World { dir: dir.clone() };
        world.git(&dir, &["init", "--quiet", "--bare", "origin.git"]);
        std::fs::create_dir_all(dir.join("seed")).unwrap();
        world.git(&dir.join("seed"), &["init", "--quiet"]);
        std::fs::write(dir.join("seed/heimr.toml"), CONFIG).unwrap();
        world.git(&dir.join("seed"), &["add", "heimr.toml"]);
        world.git(&dir.join("seed"), &["commit", "--quiet", "-m", "init"]);
        let origin = dir.join("origin.git").to_string_lossy().into_owned();
        world.git(&dir.join("seed"), &["remote", "add", "origin", &origin]);
        world.git(
            &dir.join("seed"),
            &["push", "--quiet", "-u", "origin", "main"],
        );
        world.git(&dir, &["clone", "--quiet", &origin, "c"]);
        world.git(&dir, &["clone", "--quiet", &origin, "t"]);
        for (name, comment) in [("control", "control@test"), ("stranger", "stranger@test")] {
            let o = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"])
                .arg(dir.join(name))
                .env_remove("SSH_AUTH_SOCK")
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        }
        world
    }

    fn path(&self) -> String {
        let own = self.dir.join("bin").to_string_lossy().into_owned();
        format!("{own}:/usr/bin:/bin:/usr/sbin:/sbin")
    }

    fn gitconfig(&self) -> PathBuf {
        self.dir.join("gitconfig")
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.gitconfig())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.dir.join("home"))
            .env_remove("SSH_AUTH_SOCK")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn heimr(&self, repo: &str, machine: &str, args: &[&str]) -> (i32, String) {
        let state = self.dir.join(format!("{repo}-state"));
        let o = Command::new(env!("CARGO_BIN_EXE_heimr"))
            .arg("--repo")
            .arg(self.dir.join(repo))
            .arg("--machine")
            .arg(machine)
            .arg("--state")
            .arg(state.join("state.json"))
            .args(args)
            .env("PATH", self.path())
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", state.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.gitconfig())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE")
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    fn grant(&self, mode: &str) {
        let key = std::fs::read_to_string(self.dir.join("control.pub")).unwrap();
        let grant = serde_json::json!({
            "mode": mode,
            "keys": [key.trim()],
            "areas": [],
            "until": null,
            "poll": 0,
            "granted": 0
        });
        std::fs::write(
            self.dir.join("t-state/remote.json"),
            serde_json::to_vec_pretty(&grant).unwrap(),
        )
        .unwrap();
    }

    fn first_report(&self) -> String {
        self.heimr("t", "T", &["agent", "run"]);
        let listed = Command::new("ssh-keygen")
            .args(["-l", "-E", "sha256", "-f"])
            .arg(self.dir.join("t-state/remote-key.pub"))
            .output()
            .unwrap();
        assert!(
            listed.status.success(),
            "{}",
            String::from_utf8_lossy(&listed.stderr)
        );
        String::from_utf8_lossy(&listed.stdout)
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_string()
    }

    fn ask(&self, args: &[&str]) -> (i32, String) {
        let (tx, rx) = mpsc::channel();
        let dir = self.dir.clone();
        let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let asking = std::thread::spawn(move || {
            let world = World { dir };
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            let answer = world.heimr("c", "Ctrl", &refs);
            let _ = tx.send(());
            answer
        });
        let start = Instant::now();
        while rx.try_recv().is_err() && start.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_millis(700));
            self.heimr("t", "T", &["agent", "run"]);
        }
        asking.join().unwrap()
    }
}

#[test]
fn a_signed_request_travels_through_the_repository_and_comes_back_as_a_report() {
    let world = World::new("round-trip");
    let dir = world.dir.clone();
    let origin = dir.join("origin.git").to_string_lossy().into_owned();
    let control = dir.join("control").to_string_lossy().into_owned();
    let stranger = dir.join("stranger").to_string_lossy().into_owned();
    world.grant("settings");
    let print = world.first_report();
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 1, "a report key nobody trusted is set apart: {out}");
    assert!(out.contains("not trusted yet"), "{out}");
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "trust", "T", &print]);
    assert_eq!(code, 0, "{out}");

    let (code, out) = world.ask(&[
        "fleet",
        "plan",
        "--machines",
        "T",
        "--wait",
        "30",
        "--key",
        &control,
    ]);
    let row = out
        .lines()
        .find(|l| l.starts_with("T "))
        .unwrap_or_else(|| panic!("no row for T: {out}"));
    assert!(!row.contains("no answer"), "{out}");
    assert!(!row.contains("refused"), "{out}");
    assert_eq!(code, 2, "the new entry waits on both Macs: {out}");

    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 0, "{out}");
    let row = out
        .lines()
        .find(|l| l.starts_with("T "))
        .unwrap_or_else(|| panic!("no row for T: {out}"));
    assert!(row.contains("settings"), "{out}");
    assert!(row.contains("plan done"), "{out}");

    let (code, out) = world.ask(&[
        "fleet",
        "apply",
        "--machines",
        "T",
        "--yes",
        "--wait",
        "30",
        "--key",
        &control,
    ]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T  nothing to apply"), "{out}");
    assert!(out.contains("new, fleet apply --new takes it"), "{out}");

    let (code, out) = world.ask(&[
        "fleet",
        "plan",
        "--machines",
        "T",
        "--wait",
        "30",
        "--key",
        &stranger,
    ]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("not signed by a key this Mac allows"), "{out}");

    world.grant("read");
    let (code, out) = world.ask(&[
        "fleet",
        "apply",
        "--machines",
        "T",
        "--yes",
        "--wait",
        "30",
        "--key",
        &control,
    ]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("this Mac allows mode read, and apply needs settings"),
        "{out}"
    );

    world.git(&dir, &["clone", "--quiet", &origin, "x"]);
    world.git(&dir.join("x"), &["checkout", "--quiet", "heimr/reports/T"]);
    let forged = dir.join("x/reports/T.json");
    let text = std::fs::read_to_string(&forged).unwrap();
    assert!(text.contains("\"ok\": true"), "{text}");
    std::fs::write(&forged, text.replacen("\"ok\": true", "\"ok\":  true", 1)).unwrap();
    world.git(&dir.join("x"), &["commit", "--quiet", "-am", "forged"]);
    world.git(
        &dir.join("x"),
        &["push", "--quiet", "--force", "origin", "heimr/reports/T"],
    );
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("not trusted"), "{out}");
    assert!(out.contains("does not match"), "{out}");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("heimr agent run there does so"), "{out}");
    world.heimr("t", "T", &["agent", "run"]);
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 0, "{out}");

    let (code, out) = world.heimr("t", "T", &["remote", "off"]);
    assert_eq!(code, 0, "{out}");
    world.heimr("t", "T", &["agent", "run"]);
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 0, "{out}");
    let row = out
        .lines()
        .find(|l| l.starts_with("T "))
        .unwrap_or_else(|| panic!("no row for T: {out}"));
    assert!(row.contains("stopped reporting"), "{out}");

    let bare = dir.join("origin.git");
    for branch in ["requests", "heimr/reports/T"] {
        assert_eq!(
            world.git(&bare, &["rev-list", "--count", branch]),
            "1",
            "{branch} keeps no history"
        );
    }
    world.git(&bare, &["update-ref", "-d", "refs/heads/heimr/reports/T"]);
    let (code, out) = world.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("without the signed last report"), "{out}");
    let log =
        std::fs::read_to_string(dir.join("t-state/home/Library/Logs/heimr/remote.log")).unwrap();
    assert!(log.contains("control@test"), "{log}");
    assert!(log.contains("refused"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_starts_the_agent_although_the_local_heimr_toml_is_broken() {
    let world = World::new("poll");
    world.grant("settings");
    let trust = ["fleet", "trust", "T", &world.first_report()];
    assert_eq!(world.heimr("c", "Ctrl", &trust).0, 0);
    let control = world.dir.join("control").to_string_lossy().into_owned();
    let plan = ["fleet", "plan", "--machines", "T", "--wait", "0", "--key"];
    let (code, out) = world.heimr("c", "Ctrl", &[&plan[..], &[&control]].concat());
    assert_eq!(code, 0, "{out}");
    std::fs::write(world.dir.join("t/heimr.toml"), "[machine.T\n").unwrap();
    let (code, out) = world.heimr("t", "T", &["agent", "poll"]);
    assert_eq!((code, out.as_str()), (0, ""));
    let asked = std::fs::read_to_string(world.dir.join("launchctl.log")).unwrap_or_default();
    assert!(asked.contains("kickstart gui/"), "{asked}");
    let broken = ["commit", "--quiet", "-am", "broken"];
    world.git(&world.dir.join("t"), &broken);
    let (code, out) = world.heimr("t", "T", &["agent", "poll"]);
    assert_eq!((code, out.as_str()), (0, ""));
    let _ = std::fs::remove_dir_all(&world.dir);
}

#[test]
fn a_request_starts_the_agent_although_the_state_file_is_damaged() {
    let world = World::new("poll-state");
    world.grant("settings");
    let trust = ["fleet", "trust", "T", &world.first_report()];
    assert_eq!(world.heimr("c", "Ctrl", &trust).0, 0);
    let control = world.dir.join("control").to_string_lossy().into_owned();
    let plan = ["fleet", "plan", "--machines", "T", "--wait", "0", "--key"];
    let (code, out) = world.heimr("c", "Ctrl", &[&plan[..], &[&control]].concat());
    assert_eq!(code, 0, "{out}");
    let state = world.dir.join("t-state/state.json");
    std::fs::write(&state, "{").unwrap();
    let (code, out) = world.heimr("t", "T", &["agent", "poll"]);
    assert_eq!((code, out.as_str()), (0, ""));
    let asked = std::fs::read_to_string(world.dir.join("launchctl.log")).unwrap_or_default();
    assert!(asked.contains("kickstart gui/"), "{asked}");
    assert_eq!(std::fs::read_to_string(&state).unwrap(), "{");
    let (code, out) = world.heimr("t", "T", &["agent", "run"]);
    assert!(
        out.contains("this command continues without it"),
        "{code} {out}"
    );
    let _ = std::fs::remove_dir_all(&world.dir);
}
