use std::os::unix::fs::PermissionsExt;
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
    let clones = "`heimr --machine Test init <git url>` clones one";
    assert!(text.contains(clones), "{text}");
    assert!(text.contains("init --new"), "{text}");
    let o = p.heimr(&["init"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(2), "{text}");
    let starts = "`heimr --machine Test init --new` starts one";
    assert!(text.contains(starts), "{text}");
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
    let url = |login: &str| format!("https://{login}@git.example/mac.git");
    let old = url("me:old");
    p.git(&p.repo(), &["remote", "set-url", "origin", &old]);
    let o = p.heimr(&["init", "--new", &url("me:new")]);
    let text = said(&o);
    assert!(
        text.contains("(the login in https://***@git.example/mac.git differs)"),
        "{text}"
    );
    assert!(!text.contains("me:"), "{text}");
    p.git(&p.repo(), &["remote", "set-url", "origin", &origin]);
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
fn an_address_with_a_login_is_printed_without_it() {
    let p = Place::new("login");
    let url = "http://me:s3cret@127.0.0.1:1/priv.git";
    let hidden = "http://***@127.0.0.1:1/priv.git";
    let shows = |o: &Output, line: &str| {
        let text = said(o);
        assert!(text.contains(line), "{line}\n{text}");
        assert!(!text.contains("s3cret"), "{text}");
    };
    shows(&p.heimr(&["init", url]), &format!("cloning {hidden}"));
    std::fs::create_dir_all(p.repo()).unwrap();
    p.git(&p.repo(), &["init", "--quiet"]);
    p.git(&p.repo(), &["remote", "add", "origin", url]);
    shows(&p.heimr(&["init", url]), &format!("fetching {hidden}"));
    std::fs::write(p.repo().join("notes"), "").unwrap();
    p.git(&p.repo(), &["add", "notes"]);
    p.git(&p.repo(), &["commit", "--quiet", "-m", "start"]);
    shows(
        &p.heimr(&["init", "--new", "/nowhere"]),
        &format!("whose origin ({hidden}) differs"),
    );
    shows(
        &p.heimr(&["init", "--new", url]),
        &format!("already holds a clone of {hidden}"),
    );
    let config = format!("[tap]\nname = \"me/priv\"\nurl = \"{url}\" # heimr: not a secret\n\n[machine.Test]\n\n[manage]\npackages = false\n");
    std::fs::write(p.repo().join("heimr.toml"), config).unwrap();
    shows(
        &p.heimr(&["cask", "list"]),
        &format!("tap me/priv ({hidden})"),
    );
    let empty = p.origin(None);
    let rule = format!("url.{empty}.insteadOf");
    p.git(&p.repo(), &["config", &rule, url]);
    let hook = p.repo().join(".git/hooks/pre-push");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let refuse = format!("#!/bin/sh\necho 'Cannot access URL {url}' >&2\nexit 1\n");
    std::fs::write(&hook, refuse).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    shows(
        &p.heimr(&["commit", "--push"]),
        &format!("Cannot access URL {hidden}"),
    );
}

#[test]
fn a_clone_made_before_the_first_push_is_filled_by_the_next_init() {
    let p = Place::new("too-early");
    let origin = p.origin(None);
    let o = p.heimr(&["init", &origin]);
    assert_eq!(o.status.code(), Some(1), "{}", said(&o));
    p.origin(Some("[machine.Other]\n"));
    let o = p.heimr(&["init", "/somewhere/else.git"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert_eq!(p.config(), None);
    let o = p.heimr(&["init", &origin]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert_eq!(
        p.config().as_deref(),
        Some("[machine.Other]\n\n[machine.Test]\n")
    );
    assert_eq!(
        p.git(&p.repo(), &["rev-parse", "HEAD"]),
        p.git(&p.repo(), &["rev-parse", "origin/main"])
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
fn a_section_whose_name_differs_only_in_case_gets_no_second_one() {
    let p = Place::new("case");
    let config = "[machine.Mini]\nprofiles = [\"office\"]\n\n[profile.office]\n";
    let origin = p.origin(Some(config));
    let o = p.heimr_as("mini", &["init", &origin]);
    assert!(o.status.success(), "{}", said(&o));
    let out = said(&o);
    for way in [
        "heimr.toml has [machine.Mini]",
        "sudo scutil --set ComputerName Mini",
        "export HEIMR_MACHINE=Mini",
    ] {
        assert!(out.contains(way), "{way}: {out}");
    }
    assert!(!out.contains("heimr commit --push"), "{out}");
    assert_eq!(p.config().as_deref(), Some(config));
    let o = p.heimr_as("mini", &["capture", "--to", "here", "--yes", "files"]);
    assert!(!o.status.success(), "{}", said(&o));
    assert!(
        said(&o).contains("export HEIMR_MACHINE=Mini"),
        "{}",
        said(&o)
    );
    assert_eq!(p.config().as_deref(), Some(config));
}

#[test]
fn init_adds_the_section_to_machines_in_an_inline_table() {
    let p = Place::new("inline-machines");
    let origin = p.origin(Some(
        "machine = { Air = { profiles = [] } } # both\n\n[manage]\ndock = false\n",
    ));
    let text = said(&p.heimr(&["init", &origin]));
    assert!(
        text.contains("added an empty [machine.Test] section"),
        "{text}"
    );
    let config = p.config().unwrap();
    assert!(
        config.starts_with("machine = { Air = { profiles = [] }, Test = {} } # both\n"),
        "{config}"
    );
    let status = said(&p.heimr(&["--machine", "Test", "check"]));
    assert!(!status.contains("no [machine.Test]"), "{status}");
}

#[test]
fn the_first_commit_names_what_heimr_toml_holds() {
    let p = Place::new("first-message");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let config =
        "[machine.Test]\n\n[manage]\npackages = false\n\n[packages]\nformulae = [\"jq\"]\n";
    std::fs::write(p.repo().join("heimr.toml"), config).unwrap();
    let text = said(&p.heimr(&["commit"]));
    let message = p.git(&p.repo(), &["log", "--format=%s"]);
    assert_eq!(message.trim(), "heimr: machine, manage, packages", "{text}");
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
            text.contains("this command does not need the repository and continues without it"),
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
    assert!(now.ends_with(" heimr docs\n"), "{now}");
}

#[test]
fn a_value_on_the_command_line_does_not_stay_in_the_lock_file() {
    let p = Place::new("lock-value");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let state = p.dir.join("state.json").to_string_lossy().into_owned();
    let set = ["set", "com.example.tool", "token", "hunter2"];
    let o = p.heimr(&[&["--state", &state][..], &set].concat());
    assert!(o.status.success(), "{}", said(&o));
    let kept = std::fs::read_to_string(p.dir.join("state.lock")).unwrap();
    let (pid, command) = kept.trim_end().split_once(' ').unwrap();
    assert!(pid.parse::<u32>().is_ok(), "{kept}");
    assert_eq!(command, "heimr set");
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
fn a_failed_clone_names_the_missing_command_line_tools_only_if_they_are_missing() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new("tools");
    let bin = place.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let probe = bin.join("xcode-select");
    let gone = place.dir.join("gone.git").to_string_lossy().into_owned();
    let mut shown = Vec::new();
    for code in [2, 0] {
        std::fs::write(&probe, format!("#!/bin/sh\nexit {code}\n")).unwrap();
        std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
        c.args(["--machine", "Test", "init", &gone]);
        place.env(&mut c);
        c.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        let o = c.output().unwrap();
        assert!(!o.status.success());
        shown.push(said(&o));
    }
    let way = "`heimr --machine Test bootstrap` installs them";
    assert!(shown[0].contains(way), "{}", shown[0]);
    assert!(!shown[1].contains(" bootstrap"), "{}", shown[1]);
}

fn origin_with_an_empty_default(p: &Place, branches: &[&str]) -> String {
    let origin = p.origin(Some("[machine.Other]\n"));
    for b in branches {
        p.git(
            &p.dir.join("seed"),
            &["push", "-q", "origin", &format!("HEAD:{b}")],
        );
    }
    p.git(
        Path::new(&origin),
        &["symbolic-ref", "HEAD", "refs/heads/master"],
    );
    origin
}

#[test]
fn init_checks_out_the_only_branch_when_the_default_one_is_empty() {
    let p = Place::new("only-branch");
    let origin = origin_with_an_empty_default(&p, &[]);
    let o = p.heimr(&["init", origin.as_str()]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(text.contains("heimr checked out origin/main"), "{text}");
    assert!(p.config().is_some_and(|c| c.contains("[machine.Other]")));
    let o = p.heimr(&["commit", "--push"]);
    assert!(
        said(&o).contains("Pushed 1 commit to origin/main"),
        "{}",
        said(&o)
    );
}

#[test]
fn init_new_starts_on_the_empty_default_branch_despite_other_branches() {
    let p = Place::new("new-empty-default");
    let origin = origin_with_an_empty_default(&p, &["dev"]);
    let o = p.heimr(&["init", "--new", &origin]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    let config = p.config().unwrap_or_default();
    assert!(config.contains("[machine.Test]"), "{config}");
    assert!(
        !config.contains("[machine.Other]"),
        "--new must not hijack another branch: {config}"
    );
    let branch = p.git(&p.repo(), &["symbolic-ref", "--short", "HEAD"]);
    assert_eq!(
        branch.trim(),
        "master",
        "--new remains on the empty default branch"
    );
}

#[test]
fn init_names_the_branches_when_the_default_one_is_empty() {
    let p = Place::new("many-branches");
    let origin = origin_with_an_empty_default(&p, &["dev"]);
    for args in [
        &["init", origin.as_str()][..],
        &["init", origin.as_str()][..],
    ] {
        let o = p.heimr(args);
        let text = said(&o);
        assert_eq!(o.status.code(), Some(1), "{text}");
        assert!(text.contains("has commits on dev, main"), "{text}");
        assert!(
            text.contains("the default branch on the Git host"),
            "{text}"
        );
        assert!(!text.contains("--new"), "{text}");
        assert_eq!(p.config(), None);
    }
    p.git(
        Path::new(&origin),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    std::fs::remove_dir_all(p.repo()).unwrap();
    let o = p.heimr(&["init", &origin]);
    assert!(o.status.success(), "{}", said(&o));
    assert!(p.config().is_some_and(|c| c.contains("[machine.Test]")));
}

#[test]
fn a_git_that_fails_is_not_called_a_missing_repository() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new("licence");
    let origin = place.origin(Some("[machine.Test]\n"));
    let o = place.heimr(&["init", &origin]);
    assert!(o.status.success(), "{}", said(&o));
    let bin = place.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let git = bin.join("git");
    std::fs::write(
        &git,
        "#!/bin/sh\necho 'You have not agreed to the Xcode license agreements.' >&2\nexit 69\n",
    )
    .unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    for args in [&["sync"][..], &["commit", "-m", "x"], &["agent", "run"]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
        c.args(["--machine", "Test"]).args(args);
        place.env(&mut c);
        c.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        let o = c.output().unwrap();
        let text = said(&o);
        assert!(!o.status.success(), "{args:?}: {text}");
        assert!(text.contains("Xcode license"), "{args:?}: {text}");
        assert!(!text.contains("not a Git working copy"), "{args:?}: {text}");
    }
}

#[test]
fn the_new_section_keeps_crlf_and_comes_after_the_last_comment() {
    let p = Place::new("clone-crlf");
    let config = "[machine.Other]\r\n# about Other\r\n";
    let origin = p.origin(Some(config));
    let o = p.heimr(&["init", &origin]);
    assert!(o.status.success(), "{}", said(&o));
    assert_eq!(
        p.config().unwrap(),
        format!("{config}\r\n[machine.Test]\r\n")
    );
}

#[test]
fn a_clone_of_an_empty_repository_makes_its_first_push() {
    let p = Place::new("first-push-clone");
    let origin = p.origin(None);
    let o = p.heimr(&["init", "--new", &origin]);
    assert!(o.status.success(), "{}", said(&o));
    let o = p.heimr(&["commit"]);
    assert!(o.status.success(), "{}", said(&o));
    let o = p.heimr(&["sync"]);
    assert!(!said(&o).contains("git fetch failed"), "{}", said(&o));
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(text.contains("Pushed to origin/main"), "{text}");
    let there = p.git(&p.dir, &["-C", &origin, "show", "main:heimr.toml"]);
    assert_eq!(there, "[machine.Test]\n");
    p.git(
        &p.dir,
        &["-C", &origin, "update-ref", "-d", "refs/heads/main"],
    );
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("couldn't find remote ref"), "{text}");
}

#[test]
fn the_first_push_takes_the_only_remote_whatever_its_name() {
    let p = Place::new("first-push-name");
    assert!(p.heimr(&["init", "--new"]).status.success());
    let origin = p.origin(None);
    p.git(&p.repo(), &["remote", "add", "hub", &origin]);
    p.git(&p.repo(), &["remote", "add", "copy", &origin]);
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert_eq!(o.status.code(), Some(1), "{text}");
    assert!(text.contains("the remotes copy, hub"), "{text}");
    p.git(&p.repo(), &["remote", "remove", "copy"]);
    let o = p.heimr(&["commit", "--push"]);
    let text = said(&o);
    assert!(o.status.success(), "{text}");
    assert!(text.contains("Pushed to hub/main"), "{text}");
}

#[test]
fn a_relative_folder_is_shown_with_its_full_path() {
    let p = Place::new("relative");
    let origin = p.origin(Some("[machine.Test]\n"));
    let mut c = Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.current_dir(&p.dir)
        .args(["--machine", "Test", "--repo", "mac-config", "init", &origin]);
    p.env(&mut c);
    let text = said(&c.output().unwrap());
    let shown = text
        .lines()
        .find_map(|l| l.split_once("export HEIMR_REPO=").map(|(_, r)| r))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(shown.starts_with('/'), "{text}");
    assert!(shown.contains("/mac-config"), "{text}");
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
