use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Place {
    dir: PathBuf,
}

impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("heimr-init-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        Place { dir }
    }

    fn env(&self, c: &mut Command) {
        c.env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE");
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.current_dir(cwd).args(args);
        self.env(&mut c);
        let o = c.output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", said(&o));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn heimr(&self, args: &[&str]) -> Output {
        self.heimr_as("Test", args)
    }

    fn heimr_as(&self, machine: &str, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
        c.arg("--machine").arg(machine).args(args);
        self.env(&mut c);
        c.output().unwrap()
    }

    fn origin(&self, config: Option<&str>) -> String {
        self.git(&self.dir, &["init", "--quiet", "--bare", "origin.git"]);
        if let Some(config) = config {
            self.git(&self.dir, &["clone", "--quiet", "origin.git", "seed"]);
            let seed = self.dir.join("seed");
            std::fs::write(seed.join("heimr.toml"), config).unwrap();
            self.git(&seed, &["add", "heimr.toml"]);
            self.git(&seed, &["commit", "--quiet", "-m", "start"]);
            self.git(&seed, &["push", "--quiet", "origin", "HEAD"]);
        }
        self.dir.join("origin.git").to_string_lossy().into_owned()
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("home/.config/heimr/repo")
    }

    fn config(&self) -> Option<String> {
        std::fs::read_to_string(self.repo().join("heimr.toml")).ok()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn said(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn without_a_repository_heimr_names_both_ways_to_get_one() {
    let p = Place::new("none");
    let o = p.heimr(&["status"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("no repository found"), "{text}");
    assert!(text.contains("`heimr init <git url>` clones one"), "{text}");
    assert!(text.contains("init --new"), "{text}");
    let o = p.heimr(&["init"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(2), "{text}");
    assert!(text.contains("`heimr init --new` starts one"), "{text}");
    assert!(!p.repo().exists());
}

#[test]
fn init_new_starts_a_repository_with_this_mac() {
    let p = Place::new("new");
    let o = p.heimr(&["init", "--new"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert_eq!(p.config().as_deref(), Some("[machine.Test]\n"), "{text}");
    assert!(p.repo().join(".git/hooks/pre-commit").exists(), "{text}");
    assert!(text.contains("capture packages"), "{text}");
    assert!(text.contains("git remote add origin <url>"), "{text}");
    let o = p.heimr(&["check"]);
    assert!(o.status.success(), "{}", said(&o));
    let o = p.heimr(&["init", "--new"]);
    let text = said(&o);
    assert!(!o.status.success(), "{text}");
    assert!(text.contains("already holds a heimr.toml"), "{text}");
}

#[test]
fn init_quotes_a_name_with_spaces_as_the_file_does() {
    let p = Place::new("spaces");
    let o = p.heimr_as("Pro of Ann", &["init", "--new"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    let header = "[machine.\"Pro of Ann\"]";
    assert_eq!(p.config().as_deref(), Some(format!("{header}\n").as_str()));
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(header), "{text}");
}

#[test]
fn a_clone_without_heimr_toml_says_how_to_go_on() {
    let p = Place::new("empty");
    let origin = p.origin(None);
    let o = p.heimr(&["init", &origin]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("has no heimr.toml at its root"), "{text}");
    assert!(text.contains("init --new"), "{text}");
    let o = p.heimr(&["init", &origin]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(
        text.contains("holds a Git repository without heimr.toml"),
        "{text}"
    );
    let o = p.heimr(&["init", "--new", "/somewhere/else.git"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("differs from /somewhere/else.git"), "{text}");
    assert_eq!(p.config(), None);
    let o = p.heimr(&["init", "--new"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert_eq!(p.config().as_deref(), Some("[machine.Test]\n"));
    assert_eq!(
        p.git(&p.repo(), &["remote", "get-url", "origin"]).trim(),
        origin
    );
}

#[test]
fn init_new_with_a_source_clones_and_writes_the_first_config() {
    let p = Place::new("newclone");
    let origin = p.origin(None);
    let o = p.heimr(&["init", "--new", &origin]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert_eq!(p.config().as_deref(), Some("[machine.Test]\n"));
}

#[test]
fn a_folder_with_other_files_is_left_alone() {
    let p = Place::new("other");
    std::fs::create_dir_all(p.repo()).unwrap();
    std::fs::write(p.repo().join("notes.txt"), "mine\n").unwrap();
    for args in [&["init", "--new"][..], &["init", "/nowhere.git"][..]] {
        let o = p.heimr(args);
        let text = said(&o);
        assert_eq!(o.status.code(), Some(1), "{text}");
        assert!(text.contains("exists and is not empty"), "{text}");
    }
    assert!(!p.repo().join(".git").exists());
    assert_eq!(p.config(), None);
}

#[test]
fn init_names_the_checks_and_the_commit_for_the_new_section() {
    let p = Place::new("clone");
    let origin = p.origin(Some("[machine.Other]\n"));
    let o = p.heimr(&["init", &origin]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(
        p.config().is_some_and(|c| c.contains("[machine.Test]")),
        "{text}"
    );
    for word in ["doctor", "plan --all", "commit --push"] {
        assert!(text.contains(word), "{word}: {text}");
    }
    assert!(
        text.contains("until it is committed, the agent applies nothing on this Mac"),
        "{text}"
    );
    let q = Place::new("clone-known");
    let origin = q.origin(Some("[machine.Test]\n"));
    let o = q.heimr(&["init", &origin]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(!text.contains("commit --push"), "{text}");
}

#[test]
fn remote_and_agent_status_work_with_a_config_that_does_not_parse() {
    let p = Place::new("rescue");
    assert!(p.heimr(&["init", "--new"]).status.success());
    std::fs::write(p.repo().join("heimr.toml"), "[machine.Test\n").unwrap();
    let o = p.heimr(&["status"]);
    assert_eq!(o.status.code(), Some(1), "{}", said(&o));
    for args in [&["remote", "status"][..], &["agent", "status"][..]] {
        let o = p.heimr(args);
        let text = said(&o);
        assert!(o.status.success(), "{args:?}: {text}");
        assert!(
            text.contains("this command does not need the repository and goes on without it"),
            "{text}"
        );
    }
}

#[test]
fn flags_without_effect_are_refused() {
    let p = Place::new("flags");
    assert!(p.heimr(&["init", "--new"]).status.success());
    for args in [
        &["commit", "--prefer", "local"][..],
        &["unset", "dev.t", "k", "--host", "--app", "x"][..],
        &["add", "Xcode", "--mas", "497799835", "--type", "cask"][..],
        &["set", "dev.t", "k", "1", "--host", "--app", "x"][..],
        &["dock", "spacer", "--small", "--flex"][..],
        &["fleet", "apply", "--ssh", "--yes", "--max-failures", "0"][..],
        &["fleet", "apply", "--ssh", "--yes", "--key", "/k"][..],
        &["fleet", "plan", "--ssh", "--wait", "5"][..],
        &["fleet", "upgrade", "--ssh", "--yes", "--expires", "1h"][..],
    ] {
        let o = p.heimr(args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", said(&o));
    }
    let o = p.heimr(&["unset", "dev.t", "k", "--host", "--app", "x"]);
    assert!(
        said(&o).contains("'--host' cannot be used with '--app"),
        "{}",
        said(&o)
    );
    let o = p.heimr(&["fleet", "apply", "--ssh", "--yes", "--key", "/k"]);
    assert!(said(&o).contains("do nothing with --ssh"), "{}", said(&o));
    assert_eq!(p.config().as_deref(), Some("[machine.Test]\n"));
}

#[test]
fn a_held_lock_names_its_holder_and_reading_goes_on() {
    use std::os::unix::io::AsRawFd;
    let p = Place::new("lock");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let state = p.dir.join("state.json");
    let lock = p.dir.join("state.lock");
    std::fs::write(&lock, "4242 heimr apply --yes\n").unwrap();
    let held = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
    assert_eq!(
        unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let state = state.to_string_lossy().into_owned();
    let o = p.heimr(&["--state", &state, "docs"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("another heimr run is active"), "{text}");
    assert!(text.contains("heimr apply --yes, process 4242"), "{text}");
    let o = p.heimr(&["--state", &state, "files", "list"]);
    assert!(o.status.success(), "{}", said(&o));
    let o = p.heimr(&["--state", &state, "remote", "setup"]);
    assert!(
        said(&o).contains("another heimr run is active"),
        "remote setup merges and installs the agent, so it waits for the lock: {}",
        said(&o)
    );
    drop(held);
    let o = p.heimr(&["--state", &state, "docs"]);
    assert!(o.status.success(), "{}", said(&o));
    let now = std::fs::read_to_string(&lock).unwrap();
    assert!(now.contains("heimr --machine Test --state"), "{now}");
}

#[test]
fn an_agent_run_waits_for_a_lock_that_is_released_soon() {
    use std::os::unix::io::AsRawFd;
    let p = Place::new("patient");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let state = p.dir.join("state.json").to_string_lossy().into_owned();
    let lock = p.dir.join("state.lock");
    std::fs::write(&lock, "4242 heimr remote setup\n").unwrap();
    let held = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
    assert_eq!(
        unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.args(["--machine", "Test", "--state", &state, "agent", "run"]);
    p.env(&mut c);
    let child = c
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    drop(held);
    let o = child.wait_with_output().unwrap();
    assert!(!said(&o).contains("this one is skipped"), "{}", said(&o));
}

#[test]
fn a_command_waits_for_the_agent_and_reads_what_it_brought() {
    use std::os::unix::io::AsRawFd;
    let p = Place::new("behind-agent");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let state = p.dir.join("state.json").to_string_lossy().into_owned();
    let lock = p.dir.join("state.lock");
    std::fs::write(&lock, "4242 heimr --state /x/state.json agent run\n").unwrap();
    let held = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
    assert_eq!(
        unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.args(["--state", &state, "docs"]);
    p.env(&mut c);
    let child = c
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let config = p.repo().join("heimr.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        format!("{text}\n[packages]\nformulae = [\"late-arrival\"]\n"),
    )
    .unwrap();
    drop(held);
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", said(&o));
    assert!(
        said(&o).contains("waiting for the agent to finish its run"),
        "{}",
        said(&o)
    );
    let catalog = std::fs::read_to_string(p.repo().join("docs/catalog.md")).unwrap();
    assert!(catalog.contains("late-arrival"), "{catalog}");
}

#[test]
fn the_first_push_goes_to_an_empty_origin_without_git_commands() {
    let p = Place::new("first-push");
    let o = p.heimr(&["init", "--new"]);
    assert!(o.status.success(), "{}", said(&o));
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("has no remote to push to"), "{text}");
    assert!(text.contains("remote add origin <url>"), "{text}");
    let origin = p.origin(None);
    p.git(&p.repo(), &["remote", "add", "origin", &origin]);
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(text.contains("Pushed to origin/main"), "{text}");
    let there = p.git(&p.dir, &["-C", &origin, "show", "main:heimr.toml"]);
    assert_eq!(there, "[machine.Test]\n");
    let o = p.heimr(&["commit", "--push"]);
    assert!(said(&o).contains("Nothing to push"), "{}", said(&o));
}

#[test]
fn the_first_push_leaves_an_origin_with_other_commits_alone() {
    let p = Place::new("first-push-taken");
    assert!(p.heimr(&["init", "--new"]).status.success());
    assert!(p.heimr(&["commit"]).status.success());
    let origin = p.origin(Some("[machine.Other]\n"));
    p.git(&p.repo(), &["remote", "add", "origin", &origin]);
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("origin already has commits"), "{text}");
    let there = p.git(&p.dir, &["-C", &origin, "show", "main:heimr.toml"]);
    assert_eq!(there, "[machine.Other]\n");
}

#[test]
fn doctor_looks_at_a_mac_without_a_repository() {
    let p = Place::new("doctor");
    let doctor = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
        c.arg("doctor");
        p.env(&mut c);
        c.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
        said(&c.output().unwrap())
    };
    let text = doctor();
    assert!(
        text.contains("There is no config repository on this Mac yet"),
        "{text}"
    );
    assert!(text.contains("heimr init --new"), "{text}");
    assert!(text.contains("Command Line Tools are"), "{text}");
    assert!(!text.contains("no repository found"), "{text}");
    std::fs::create_dir_all(p.repo()).unwrap();
    std::fs::write(p.repo().join("heimr.toml"), "[machine\n").unwrap();
    let text = doctor();
    assert!(!text.contains("There is no config repository"), "{text}");
    assert!(text.contains("heimr.toml"), "{text}");
    assert!(!text.contains("Command Line Tools are"), "{text}");
}

#[test]
fn init_writes_nothing_through_a_heimr_toml_that_leads_elsewhere() {
    let p = Place::new("linked");
    let origin = p.origin(Some("[machine.Other]\n"));
    let outside = p.dir.join("outside.toml");
    std::fs::write(&outside, "[machine.Other]\n").unwrap();
    let seed = p.dir.join("seed");
    std::fs::remove_file(seed.join("heimr.toml")).unwrap();
    std::os::unix::fs::symlink(&outside, seed.join("heimr.toml")).unwrap();
    p.git(&seed, &["commit", "--quiet", "-am", "link"]);
    p.git(&seed, &["push", "--quiet", "origin", "HEAD"]);
    let text = said(&p.heimr(&["init", &origin]));
    assert!(text.contains("leads out of the repository"), "{text}");
    let there = std::fs::read_to_string(&outside).unwrap();
    assert_eq!(there, "[machine.Other]\n", "{text}");
}
