use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CONFIG: &str = "[machine.Ctrl]\n\n[machine.T]\n\n[machine.N]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.answerslivetest\"]\nk = 1\n";

struct World {
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-answers-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["home", "c-state", "t-state", "seed", "bin"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        let world = World { dir: dir.clone() };
        let seed = dir.join("seed");
        world.git(&dir, &["init", "--quiet", "--bare", "origin.git"]);
        world.git(&seed, &["init", "--quiet"]);
        std::fs::write(seed.join("heimr.toml"), CONFIG).unwrap();
        world.git(&seed, &["add", "heimr.toml"]);
        world.git(&seed, &["commit", "--quiet", "-m", "init"]);
        let origin = dir.join("origin.git").to_string_lossy().into_owned();
        world.git(&seed, &["remote", "add", "origin", &origin]);
        world.git(&seed, &["push", "--quiet", "-u", "origin", "main"]);
        world.git(&dir, &["clone", "--quiet", &origin, "c"]);
        world.git(&dir, &["clone", "--quiet", &origin, "t"]);
        world.allow();
        world
    }

    fn allow(&self) {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "control@test", "-f"])
            .arg(self.dir.join("control"))
            .output()
            .unwrap();
        assert!(made.status.success());
        let key = std::fs::read_to_string(self.dir.join("control.pub")).unwrap();
        let grant = serde_json::json!({
            "mode": "settings",
            "keys": [key.trim()],
            "areas": [],
            "until": null,
            "poll": 60,
            "granted": 0
        });
        let bytes = serde_json::to_vec_pretty(&grant).unwrap();
        std::fs::write(self.dir.join("t-state/remote.json"), bytes).unwrap();
        self.heimr("t", "T", &["agent", "run"]);
        let listed = Command::new("ssh-keygen")
            .args(["-l", "-E", "sha256", "-f"])
            .arg(self.dir.join("t-state/remote-key.pub"))
            .output()
            .unwrap();
        let line = String::from_utf8_lossy(&listed.stdout).into_owned();
        let print = line.split_whitespace().nth(1).unwrap();
        let (code, out) = self.heimr("c", "Ctrl", &["fleet", "trust", "T", print]);
        assert_eq!(code, 0, "{out}");
    }

    fn nobody_at_the_screen(&self) {
        let stand_in = self.dir.join("bin/stat");
        std::fs::write(&stand_in, "#!/bin/sh\necho root\n").unwrap();
        std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        let path = format!(
            "{}:/usr/bin:/bin:/usr/sbin:/sbin",
            self.dir.join("bin").display()
        );
        c.env("PATH", path)
            .env("HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        c
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let o = self
            .command("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn heimr(&self, repo: &str, machine: &str, args: &[&str]) -> (i32, String) {
        let state = self.dir.join(format!("{repo}-state"));
        let o = self
            .command(env!("CARGO_BIN_EXE_heimr"))
            .arg("--repo")
            .arg(self.dir.join(repo))
            .arg("--machine")
            .arg(machine)
            .arg("--state")
            .arg(state.join("state.json"))
            .args(args)
            .env("HEIMR_HOME", state.join("home"))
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

    fn status_after_a_run(&self) -> (i32, String) {
        self.heimr("t", "T", &["agent", "run"]);
        let (code, out) = self.heimr("c", "Ctrl", &["fleet", "status", "--machines", "T"]);
        (code, out.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    fn ask(&self, words: &str, agent: &str) -> (i32, String) {
        let key = self.dir.join("control").to_string_lossy().into_owned();
        let mut args: Vec<&str> = words.split_whitespace().collect();
        args.extend(["--wait", "30", "--key", &key]);
        std::thread::scope(|s| {
            let (tx, rx) = mpsc::channel();
            let args = &args;
            let asking = s.spawn(move || {
                let answer = self.heimr("c", "Ctrl", args);
                let _ = tx.send(());
                answer
            });
            let start = Instant::now();
            while rx.try_recv().is_err() && start.elapsed() < Duration::from_secs(40) {
                std::thread::sleep(Duration::from_millis(700));
                self.heimr("t", "T", &["agent", agent]);
            }
            asking.join().unwrap()
        })
    }
}

#[test]
fn a_named_mac_that_was_never_set_up_ends_the_command_with_1() {
    let w = World::new("never");
    let (code, out) = w.ask("fleet apply --machines T,N --yes", "run");
    assert!(out.contains("N has never reported"), "{out}");
    assert!(
        out.contains("Done on 1 machine: 0 applied. 1 machine received no request."),
        "{out}"
    );
    assert_eq!(code, 1, "{out}");
    let (code, out) = w.ask("fleet plan --machines T,N", "run");
    assert!(out.contains("1 machine received no request."), "{out}");
    assert_eq!(code, 1, "{out}");
    let (code, out) = w.ask("fleet apply --yes", "run");
    assert!(!out.contains("received no request."), "{out}");
    assert_eq!(code, 0, "N was not named: {out}");
}

#[test]
fn a_refused_commit_is_named_as_the_reason_for_an_answer_from_another_one() {
    let w = World::new("refused");
    let c = w.dir.join("c");
    std::fs::write(c.join(".lfsconfig"), "[lfs]\n").unwrap();
    w.git(&c, &["add", ".lfsconfig"]);
    w.git(&c, &["commit", "--quiet", "-m", "other server"]);
    w.git(&c, &["push", "--quiet"]);
    let (code, out) = w.ask("fleet plan --machines T", "run");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("T answered for commit"), "{out}");
    assert!(
        out.contains("its last run failed: .lfsconfig changes on origin/main"),
        "{out}"
    );
    assert!(!out.contains("commit --push"), "{out}");
}

#[test]
fn a_mac_that_follows_another_branch_is_named_with_both_branches() {
    let w = World::new("branches");
    let c = w.dir.join("c");
    let run = |args: &[&str]| {
        w.heimr("t", "T", &["agent", "run"]);
        let (code, out) = w.heimr("c", "Ctrl", args);
        (code, out.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let why = "T works with other commits than the repository, because its repository follows the branch main, while this Mac follows trunk";
    let status = ["fleet", "status", "--machines", "T"];
    w.git(&c, &["branch", "--quiet", "-m", "trunk"]);
    w.git(&c, &["push", "--quiet", "-u", "origin", "trunk"]);
    let (code, out) = run(&status);
    assert_eq!(code, 0, "both hold the same commit: {out}");
    w.git(&c, &["commit", "--quiet", "--allow-empty", "-m", "new"]);
    w.git(&c, &["push", "--quiet"]);
    let (code, out) = run(&status);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(why), "{out}");
    let (code, out) = w.ask("fleet plan --machines T", "run");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("while this Mac follows trunk"), "{out}");
    let key = w.dir.join("control").to_string_lossy().into_owned();
    let apply = ["fleet", "apply", "--yes", "--wait", "0", "--key", &key];
    let (_, out) = run(&apply);
    assert!(out.contains(why), "{out}");
}

#[test]
fn a_local_branch_is_named_only_while_it_lacks_a_pushed_commit() {
    let w = World::new("local-branch");
    let (c, t) = (w.dir.join("c"), w.dir.join("t"));
    let why = "because the branch there follows none on the Git host";
    w.git(&t, &["switch", "--quiet", "-c", "try"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains(why), "{out}");
    w.git(&c, &["commit", "--quiet", "--allow-empty", "-m", "new"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "nothing is pushed yet: {out}");
    w.git(&c, &["push", "--quiet"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(why), "{out}");
}

#[test]
fn another_branch_that_is_ahead_is_no_problem_before_this_mac_has_fetched_it() {
    let w = World::new("ahead-branch");
    let (c, t) = (w.dir.join("c"), w.dir.join("t"));
    w.git(&t, &["switch", "--quiet", "-c", "testing"]);
    w.git(&t, &["commit", "--quiet", "--allow-empty", "-m", "try"]);
    w.git(&t, &["push", "--quiet", "-u", "origin", "testing"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "{out}");
    w.git(&t, &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "a commit of its own changes nothing: {out}");
    let why = "its repository follows the branch testing, while this Mac follows main";
    let (code, out) = w.ask("fleet plan --machines T", "run");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(why), "{out}");
    let key = w.dir.join("control").to_string_lossy().into_owned();
    let apply = ["fleet", "apply", "--yes", "--wait", "0", "--key", &key];
    let (_, out) = w.heimr("c", "Ctrl", &apply);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(out.contains(why), "{out}");
    w.heimr("t", "T", &["agent", "run"]);
    let (code, out) = w.heimr("t", "T", &["remote", "status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("ask again after looking"), "{out}");
    assert!(!out.contains("commit --push"), "{out}");
    w.git(&c, &["commit", "--quiet", "--allow-empty", "-m", "new"]);
    w.git(&c, &["push", "--quiet"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(why), "{out}");
    assert!(out.contains("--except T leaves it out"), "{out}");
}

#[test]
fn a_mac_with_a_commit_it_never_pushed_is_named_until_it_pushes() {
    let w = World::new("not-pushed");
    let (c, t) = (w.dir.join("c"), w.dir.join("t"));
    let flat = |out: &str| out.split_whitespace().collect::<Vec<_>>().join(" ");
    w.git(&t, &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    let why = "T works with other commits than the repository, because it has commits that are not pushed; run heimr commit --push on that Mac and then heimr sync on this one";
    let refused = "T has commits that are not pushed, so it is not at commit";
    for _ in 0..2 {
        let (code, out) = w.status_after_a_run();
        assert_eq!(code, 1, "{out}");
        assert!(out.contains(why), "{out}");
        let (code, out) = w.ask("fleet apply --machines T --yes", "run");
        assert_eq!(code, 1, "{out}");
        assert!(flat(&out).contains(refused), "{out}");
        let (code, out) = w.heimr("t", "T", &["sync"]);
        assert_eq!(code, 0, "{out}");
    }
    let (code, out) = w.heimr("t", "T", &["commit", "--push"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "{out}");
    let (code, out) = w.heimr("c", "Ctrl", &["sync"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = w.ask("fleet apply --machines T --yes", "run");
    assert_eq!(code, 0, "{out}");
    w.git(&c, &["commit", "--quiet", "--allow-empty", "-m", "new"]);
    w.git(&c, &["push", "--quiet"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_control_mac_whose_branch_is_gone_blames_no_mac_on_the_new_one() {
    let w = World::new("control-gone");
    let (c, t) = (w.dir.join("c"), w.dir.join("t"));
    w.git(&t, &["branch", "--quiet", "-m", "trunk"]);
    w.git(&t, &["push", "--quiet", "-u", "origin", "trunk"]);
    let origin = w.dir.join("origin.git");
    w.git(&origin, &["update-ref", "-d", "refs/heads/main"]);
    w.git(&c, &["fetch", "--quiet", "--prune"]);
    let (code, out) = w.status_after_a_run();
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_mac_without_any_setting_waits_for_no_login() {
    let w = World::new("nosettings");
    let c = w.dir.join("c");
    let bare = "[machine.Ctrl]\n\n[machine.T]\n\n[manage]\npackages = false\n";
    std::fs::write(c.join("heimr.toml"), bare).unwrap();
    w.git(&c, &["commit", "--quiet", "-am", "no settings"]);
    w.git(&c, &["push", "--quiet"]);
    w.nobody_at_the_screen();
    let (code, out) = w.ask("fleet apply --machines T --yes", "tick");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T  nothing to apply\n"), "{out}");
    assert!(out.contains("Done on 1 machine: 0 applied.\n"), "{out}");
    let (code, out) = w.ask("fleet plan --machines T", "tick");
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("login"), "{out}");
    let (_, out) = w.heimr("c", "Ctrl", &["fleet", "status"]);
    assert!(!out.contains("logged in"), "{out}");
}

#[test]
fn settings_that_wait_for_a_login_are_not_called_nothing_to_apply() {
    let w = World::new("login");
    w.nobody_at_the_screen();
    let note = "nobody is logged in at the screen, so settings";
    let (code, out) = w.ask("fleet plan --machines T", "tick");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("T: {note}")), "{out}");
    assert!(
        out.contains("Nothing to apply on 1 machine; 1 machine waits for a login at the screen."),
        "{out}"
    );
    let (code, out) = w.ask("fleet apply --machines T --yes", "tick");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T  nothing to apply without a login"), "{out}");
    assert!(out.contains(note), "{out}");
    assert!(
        out.contains("Done on 1 machine: 0 applied; 1 machine waits for a login at the screen."),
        "{out}"
    );
    assert!(
        out.contains("fleet apply --machines T` after the login"),
        "{out}"
    );
    let (_, out) = w.ask(
        "fleet apply --machines T --areas defaults --new --yes",
        "tick",
    );
    assert!(
        out.contains("fleet apply --machines T --areas defaults --new` after the login"),
        "{out}"
    );
    let (_, out) = w.ask("fleet apply --machines T --areas packages --yes", "tick");
    assert!(!out.contains("login"), "{out}");
}

#[test]
fn notes_about_values_that_cannot_be_read_show_in_the_status() {
    let w = World::new("notes");
    let note = "T: heimr cannot tell there where a value it filled in is";
    let (_, out) = w.status_after_a_run();
    assert!(!out.contains(note), "{out}");
    std::fs::write(w.dir.join("t-state/state.secrets"), "no json").unwrap();
    let (_, out) = w.status_after_a_run();
    assert!(out.contains(note), "{out}");
}
