use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ1mvlnI8ZKLzBZDzLZDcXSi1iFCOfYQYQdGqXnH4WPp probe";

struct Mac {
    dir: PathBuf,
}

impl Mac {
    fn new(name: &str, jobs: &[(&str, &str)]) -> Mac {
        let dir = std::env::temp_dir().join(format!("heimr-moved-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let m = Mac { dir };
        for folder in [
            "bin",
            "home/Library/LaunchAgents",
            "home/Library/Application Support/heimr",
            "home/Developer/conf",
        ] {
            std::fs::create_dir_all(m.dir.join(folder)).unwrap();
        }
        for tool in ["launchctl", "ssh", "curl", "defaults", "scutil"] {
            let path = m.dir.join("bin").join(tool);
            std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(m.home("Developer/conf/heimr.toml"), "[machine.Air]\n").unwrap();
        std::fs::create_dir_all(m.home(".config/heimr")).unwrap();
        symlink(m.home("Developer/conf"), m.home(".config/heimr/repo")).unwrap();
        std::fs::write(m.old_grant(), m.grant()).unwrap();
        for (label, repo) in jobs {
            m.job(label, repo);
        }
        m
    }

    fn home(&self, rel: &str) -> PathBuf {
        self.dir.join("home").join(rel)
    }

    fn grant(&self) -> String {
        format!(
            "{{\"mode\":\"settings\",\"keys\":[\"{KEY}\"],\"areas\":[],\"until\":null,\"poll\":0,\"granted\":1}}"
        )
    }

    fn old_grant(&self) -> PathBuf {
        self.home("Library/Application Support/heimr/remote-00000000.json")
    }

    fn job(&self, label: &str, repo: &str) {
        let state = self.home("Library/Application Support/heimr/state-00000000.json");
        self.job_with(label, repo, &state);
    }

    fn job_with(&self, label: &str, repo: &str, state: &Path) {
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>ProgramArguments</key><array><string>heimr</string><string>--repo</string><string>{}</string><string>--state</string><string>{}</string><string>agent</string><string>run</string></array></dict></plist>\n",
            self.home(repo).display(),
            state.display()
        );
        std::fs::write(
            self.home(&format!("Library/LaunchAgents/{label}.plist")),
            text,
        )
        .unwrap();
    }

    fn heimr(&self, args: &[&str]) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        command.args(["--machine", "Air"]).args(args);
        self.said(&mut command)
    }

    fn typed(&self, line: &str) -> (i32, String) {
        self.typed_in("", line)
    }

    fn typed_in(&self, folder: &str, line: &str) -> (i32, String) {
        let program = self.dir.join("bin/heimr");
        if !program.exists() {
            symlink(env!("CARGO_BIN_EXE_heimr"), program).unwrap();
        }
        let mut command = Command::new("/bin/sh");
        self.said(command.current_dir(self.home(folder)).args(["-c", line]))
    }

    fn said(&self, command: &mut Command) -> (i32, String) {
        let o = command
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("bin").display()),
            )
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env("HEIMR_MACHINE", "Air")
            .env_remove("HEIMR_STATE")
            .output()
            .unwrap();
        let text = [&o.stdout, &o.stderr].map(|b| String::from_utf8_lossy(b).into_owned());
        let words: Vec<&str> = text.iter().flat_map(|t| t.split_whitespace()).collect();
        (o.status.code().unwrap_or(-1), words.join(" "))
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn gone(path: &Path) -> bool {
    !path.exists()
}

#[test]
fn remote_off_reaches_the_agent_of_a_repository_that_was_moved() {
    let m = Mac::new("off", &[("dev.heimr.agent", ".config/heimr/repo")]);
    let (_, said) = m.heimr(&["remote", "status"]);
    assert!(said.contains("Remote control is still on"), "{said}");
    assert!(said.contains("state-00000000.json"), "{said}");
    let (_, said) = m.heimr(&["doctor", "--remote"]);
    assert!(said.contains("another state file"), "{said}");
    assert!(!said.contains("Nothing stands in the way"), "{said}");
    let (_, said) = m.heimr(&["agent", "status"]);
    assert!(said.contains("state-00000000.json"), "{said}");
    let (code, said) = m.heimr(&["remote", "off"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Remote control is off."), "{said}");
    assert!(gone(&m.old_grant()));
    let (_, said) = m.heimr(&["remote", "off"]);
    assert!(said.contains("was already off"), "{said}");
}

impl Mac {
    fn standing(&self, folder: &str, args: &[&str]) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        self.said(command.current_dir(self.home(folder)).args(args))
    }

    fn stood_in(&self, folder: &str) -> String {
        format!("~/{folder}")
    }

    fn about(&self, folder: &str) -> String {
        format!("this is about the repository in {}", self.stood_in(folder))
    }

    fn repository(&self, folder: &str, config: &[u8]) -> PathBuf {
        use sha2::{Digest, Sha256};
        std::fs::create_dir_all(self.home(folder)).unwrap();
        std::fs::write(self.home(folder).join("heimr.toml"), config).unwrap();
        let place = std::fs::canonicalize(self.home(folder)).unwrap();
        let hex = format!("{:x}", Sha256::digest(place.to_string_lossy().as_bytes()));
        let grant = self.home(&format!(
            "Library/Application Support/heimr/remote-{}.json",
            &hex[..8]
        ));
        std::fs::write(&grant, self.grant()).unwrap();
        grant
    }
}

#[test]
fn remote_off_acts_on_the_folder_you_stand_in_when_its_config_does_not_load() {
    let broken: [&[u8]; 3] = [b"[machine.Air\n", b"# \xff\n", b"[machine.Pro]\n"];
    for (at, config) in broken.into_iter().enumerate() {
        for with_default in [true, false] {
            let m = Mac::new(&format!("here-{at}-{with_default}"), &[]);
            let default = m.repository("Developer/conf", b"[machine.Air]\n");
            if !with_default {
                std::fs::remove_file(m.home(".config/heimr/repo")).unwrap();
            }
            let here = m.repository("Developer/other", config);
            let (_, said) = m.standing("Developer/other", &["remote", "status"]);
            assert!(said.contains("mode settings"), "{said}");
            let (code, said) = m.standing("Developer/other", &["remote", "off"]);
            assert_eq!(code, 0, "{said}");
            assert!(said.contains("Remote control is off."), "{said}");
            assert!(gone(&here), "{said}");
            assert!(!gone(&default), "{said}");
        }
    }
}

#[test]
fn the_agent_belongs_to_the_folder_you_stand_in_when_its_config_does_not_load() {
    let m = Mac::new("here-agent", &[("dev.heimr.agent", "Developer/other")]);
    m.repository("Developer/other", b"[machine.Air\n");
    let (_, said) = m.standing("Developer/other", &["agent", "status"]);
    assert!(!said.contains("does nothing for this repository"), "{said}");
    let (code, said) = m.standing("Developer/other", &["agent", "uninstall"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Agent removed."), "{said}");
    assert!(gone(&m.home("Library/LaunchAgents/dev.heimr.agent.plist")));
}

#[test]
fn remote_off_finds_the_repository_from_a_subfolder_and_from_the_home_folder() {
    for config in [&b"[machine.Air\n"[..], b"[machine.Air]\n"] {
        for (from, job) in [("Developer/other/files", false), ("", true)] {
            let jobs = [("dev.heimr.agent", "Developer/other")];
            let m = Mac::new("above", if job { &jobs } else { &[] });
            std::fs::remove_file(m.home(".config/heimr/repo")).unwrap();
            std::fs::remove_file(m.old_grant()).unwrap();
            let there = m.repository("Developer/other", config);
            if job {
                std::fs::rename(&there, m.old_grant()).unwrap();
            }
            let there = if job { m.old_grant() } else { there };
            std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
            let (_, said) = m.standing(from, &["remote", "status"]);
            assert!(!said.contains("Remote control is off."), "{said}");
            assert!(said.contains("/Developer/other"), "{said}");
            let (code, said) = m.standing(from, &["remote", "off"]);
            assert_eq!(code, 0, "{said}");
            assert!(said.contains("Remote control is off."), "{said}");
            assert!(gone(&there), "{said}");
            let (_, said) = m.standing(from, &["remote", "off"]);
            assert!(said.contains("was already off"), "{said}");
        }
    }
}

#[test]
fn remote_off_acts_on_the_repository_above_before_the_default_one() {
    for config in [&b"[machine.Air]\n"[..], b"[machine.Air\n"] {
        for default_allows in [true, false] {
            let m = Mac::new("above-default", &[]);
            let default = m.repository("Developer/conf", b"[machine.Air]\n");
            if !default_allows {
                std::fs::remove_file(&default).unwrap();
            }
            let there = m.repository("Developer/other", config);
            std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
            let (_, said) = m.standing("Developer/other/files", &["remote", "status"]);
            assert!(said.contains("mode settings"), "{said}");
            assert!(said.contains(&m.about("Developer/other")), "{said}");
            let (code, said) = m.standing("Developer/other/files", &["remote", "off"]);
            assert_eq!(code, 0, "{said}");
            assert!(said.contains(&m.about("Developer/other")), "{said}");
            assert!(said.contains("Remote control is off."), "{said}");
            assert!(gone(&there), "{said}");
            assert_eq!(gone(&default), !default_allows, "{said}");
        }
    }
}

#[test]
fn remote_off_says_which_permission_it_removed_when_you_stand_elsewhere() {
    let told = "the permission for ~/.config/heimr/repo is removed";
    for (from, named) in [
        ("", true),
        ("Developer/other/files", true),
        ("Developer/conf", false),
        (".config/heimr/repo/files", false),
    ] {
        let m = Mac::new("shows", &[]);
        std::fs::remove_file(m.repository("Developer/other", b"[machine.Air]\n")).unwrap();
        for folder in ["Developer/other/files", "Developer/conf/files"] {
            std::fs::create_dir_all(m.home(folder)).unwrap();
        }
        let default = m.repository("Developer/conf", b"[machine.Air]\n");
        let (code, said) = m.standing(from, &["remote", "off"]);
        assert_eq!(code, 0, "{said}");
        assert!(gone(&default), "{said}");
        assert!(said.contains("Remote control is off."), "{said}");
        assert_eq!(said.contains(told), named, "{said}");
        let (_, said) = m.standing(from, &["remote", "off"]);
        assert!(!said.contains("is removed"), "{said}");
    }
}

#[test]
fn remote_off_finds_the_default_repository_from_its_own_subfolder() {
    let m = Mac::new("below-default", &[]);
    let default = m.repository("Developer/conf", b"[machine.Air]\n");
    std::fs::create_dir_all(m.home("Developer/conf/files")).unwrap();
    let (_, said) = m.standing("Developer/conf/files", &["remote", "status"]);
    assert!(said.contains("mode settings"), "{said}");
    assert!(!said.contains("--repo"), "{said}");
    let (_, said) = m.standing("Developer/conf/files", &["remote", "off"]);
    assert!(said.contains("Remote control is off."), "{said}");
    assert!(gone(&default), "{said}");
}

#[test]
fn remote_off_stays_with_the_nearest_repository() {
    let m = Mac::new("nested", &[]);
    let outer = m.repository("Developer/other", b"[machine.Air]\n");
    let inner = m.repository("Developer/other/inner", b"[machine.Air]\n");
    std::fs::remove_file(inner).unwrap();
    let (_, said) = m.standing("Developer/other/inner", &["remote", "off"]);
    assert!(said.contains("was already off"), "{said}");
    assert!(!gone(&outer), "{said}");
}

#[test]
fn remote_off_acts_on_the_folder_you_stand_in_after_its_config_was_deleted() {
    for with_default in [false, true] {
        for from in ["Developer/other", "Developer/other/files"] {
            let m = Mac::new("deleted", &[]);
            let default = m.repository("Developer/conf", b"[machine.Air]\n");
            if !with_default {
                std::fs::remove_file(m.home(".config/heimr/repo")).unwrap();
            }
            let here = m.repository("Developer/other", b"[machine.Air]\n");
            let other = m.home("Developer/other");
            std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
            git(&other, &["init", "-q", "-b", "main"]);
            git(&other, &["add", "heimr.toml"]);
            git(&other, &["commit", "-q", "-m", "init"]);
            std::fs::remove_file(other.join("heimr.toml")).unwrap();
            let (_, said) = m.standing(from, &["remote", "status"]);
            assert!(said.contains("mode settings"), "{said}");
            let (code, said) = m.standing(from, &["remote", "off"]);
            assert_eq!(code, 0, "{said}");
            assert!(said.contains("/Developer/other"), "{said}");
            assert!(said.contains("Remote control is off."), "{said}");
            assert!(gone(&here), "{said}");
            assert!(!gone(&default), "{said}");
        }
    }
}

#[test]
fn remote_off_for_another_repository_ends_with_the_permission_of_the_folder_you_stand_in() {
    let m = Mac::new("named-other", &[]);
    let default = m.repository("Developer/conf", b"[machine.Air]\n");
    let here = m.repository("Developer/other", b"[machine.Air]\n");
    let conf = m.home("Developer/conf").to_string_lossy().into_owned();
    let last = format!(
        "This Mac still allows requests for {}.",
        m.stood_in("Developer/other")
    );
    for gone_before in [false, true] {
        let (code, said) = m.standing("Developer/other", &["--repo", &conf, "remote", "off"]);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains(&last), "{said}");
        assert!(!said.contains("Remote control"), "{said}");
        let removed = "the permission for ~/Developer/conf is removed";
        assert_eq!(said.contains(removed), !gone_before, "{said}");
        assert!(gone(&default), "{said}");
        assert!(!gone(&here), "{said}");
    }
    let (_, said) = m.standing("Developer/other", &["--repo", &conf, "remote", "status"]);
    assert!(said.contains(&last), "{said}");
    assert!(!said.contains("Remote control is off."), "{said}");
    let (code, said) = m.typed(&named_command(&said));
    assert_eq!(code, 0, "{said}");
    assert!(gone(&here), "{said}");
}

#[test]
fn remote_off_and_status_name_the_other_repository_the_agent_works_for() {
    for (from, served) in [
        ("Developer/other", "Developer/conf"),
        ("Developer/other/files", "Developer/third"),
        ("", "Developer/other"),
    ] {
        for own in [false, true] {
            let m = Mac::new("served", &[("dev.heimr.agent", served)]);
            for folder in ["Developer/third", "Developer/other"] {
                std::fs::remove_file(m.repository(folder, b"[machine.Air]\n")).unwrap();
            }
            std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
            let here = if from.is_empty() {
                "Developer/conf"
            } else {
                "Developer/other"
            };
            let grant = m.repository(here, b"[machine.Air]\n");
            if !own {
                std::fs::remove_file(&grant).unwrap();
            }
            let last = format!("This Mac still allows requests for ~/{served}.");
            let (_, status) = m.standing(from, &["remote", "status"]);
            assert_eq!(status.contains(&last), !own, "{status}");
            assert!(!status.contains("other Macs can do nothing"), "{status}");
            assert!(!status.contains("Remote control is"), "{status}");
            let (_, checked) = m.standing(from, &["doctor", "--remote"]);
            assert!(!checked.contains("off on this Mac"), "{checked}");
            let (code, said) = m.standing(from, &["remote", "off"]);
            assert_eq!(code, 0, "{said}");
            assert!(said.contains(&last), "{said}");
            assert!(!said.contains("Remote control"), "{said}");
            assert_eq!(said.contains("is removed"), own, "{said}");
            assert!(gone(&grant), "{said}");
            assert!(!gone(&m.old_grant()), "{said}");
            let named = named_command(&said);
            assert!(status.contains(&named), "{status}");
            assert!(own || checked.contains(&named), "{checked}");
            let (code, said) = m.typed_in(from, &named);
            assert_eq!(code, 0, "{said}");
            assert!(gone(&m.old_grant()), "{said}");
            let (_, said) = m.standing(from, &["remote", "off"]);
            assert!(said.contains("was already off"), "{said}");
        }
    }
}

#[test]
fn a_permission_of_another_repository_that_has_run_out_allows_nothing() {
    let shown = "~/Developer/conf";
    for (until, allows) in [("5", false), ("99999999999", true), ("\"soon\"", true)] {
        let m = Mac::new("run-out", &[("dev.heimr.agent", "Developer/conf")]);
        std::fs::remove_file(m.repository("Developer/other", b"[machine.Air]\n")).unwrap();
        let grant = m.grant().replace("null", until);
        std::fs::write(m.old_grant(), grant).unwrap();
        let still = format!("This Mac still allows requests for {shown}.");
        let over = format!("the permission for {shown} has run out");
        let at = |args: &[&str]| m.standing("Developer/other", args);
        for (args, off) in [
            (["remote", "status"], "Remote control is off."),
            (["doctor", "--remote"], "Remote control is off on this Mac"),
            (["remote", "off"], "Remote control was already off."),
        ] {
            let (_, said) = at(&args);
            assert_eq!(said.contains(off), !allows, "{until}: {said}");
            assert_eq!(said.contains(&over), !allows, "{until}: {said}");
            assert_eq!(said.contains("still allows"), allows, "{until}: {said}");
            assert!(args[0] == "doctor" || said.contains(&still) == allows);
            assert!(!gone(&m.old_grant()), "{said}");
        }
        let (_, said) = at(&["remote", "off"]);
        let (code, said) = m.typed_in("Developer/other", &named_command(&said));
        assert_eq!(code, 0, "{said}");
        assert!(gone(&m.old_grant()), "{said}");
        let (_, said) = at(&["remote", "status"]);
        assert!(!said.contains(shown), "{said}");
    }
}

#[test]
fn a_permission_that_has_run_out_does_not_hide_one_the_agent_still_takes() {
    let m = Mac::new("hidden", &[("dev.heimr.agent", "Developer/conf")]);
    std::fs::remove_file(m.repository("Developer/third", b"[machine.Air]\n")).unwrap();
    let here = m.repository("Developer/other", b"[machine.Air]\n");
    std::fs::write(&here, m.grant().replace("null", "5")).unwrap();
    let third = m.home("Developer/third").to_string_lossy().into_owned();
    for command in ["status", "off"] {
        let args = ["--repo", &third, "remote", command];
        let (_, said) = m.standing("Developer/other", &args);
        let over = "/Developer/other has run out";
        assert!(said.contains(over), "{said}");
        let still = "This Mac still allows requests for ~/Developer/conf.";
        assert!(said.contains(still), "{said}");
    }
}

#[test]
fn agent_uninstall_removes_the_agent_of_the_repository_above_before_the_default_one() {
    for deleted in [false, true] {
        let m = Mac::new("above-agent", &[("dev.heimr.agent", "Developer/other")]);
        std::fs::remove_file(m.old_grant()).unwrap();
        std::fs::remove_file(m.repository("Developer/other", b"[machine.Air]\n")).unwrap();
        std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
        if deleted {
            std::fs::remove_file(m.home("Developer/other/heimr.toml")).unwrap();
        }
        let (code, said) = m.standing("Developer/other/files", &["agent", "uninstall"]);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains(&m.about("Developer/other")), "{said}");
        assert!(said.contains("Agent removed."), "{said}");
        assert!(gone(&m.home("Library/LaunchAgents/dev.heimr.agent.plist")));
    }
}

#[test]
fn the_commands_named_from_a_subfolder_work_there() {
    for with_default in [false, true] {
        let m = Mac::new("printed", &[("dev.heimr.agent", "Developer/other")]);
        if !with_default {
            std::fs::remove_file(m.home(".config/heimr/repo")).unwrap();
        }
        std::fs::remove_file(m.repository("Developer/other", QUIET.as_bytes())).unwrap();
        std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
        let other = m.home("Developer/other");
        git(&other, &["init", "-q", "-b", "main"]);
        git(&other, &["add", "heimr.toml"]);
        git(&other, &["commit", "-q", "-m", "init"]);
        let (_, said) = m.standing("Developer/other/files", &["agent", "status"]);
        assert!(said.contains(&m.about("Developer/other")), "{said}");
        let state = m.home("Library/Application Support/heimr/state-00000000.json");
        let line = format!(
            "heimr --repo {} --state '{}' agent run",
            other.display(),
            state.display()
        );
        assert!(said.contains(&line), "{said}");
        let (code, said) = m.typed_in("Developer/other/files", &line);
        assert_eq!(code, 0, "{said}");
        assert!(!gone(&m.home("Library/Logs/heimr/report-00000000.json")));
        let (_, said) = m.standing("Developer/other/files", &["remote", "status"]);
        let setup = format!("heimr --repo {} remote", other.display());
        assert!(said.contains(&setup), "{said}");
    }
}

fn a_day_ahead() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    now.as_secs() + 86400
}

#[test]
fn a_mac_that_refuses_every_request_until_its_clock_catches_up_says_so_everywhere() {
    let m = Mac::new("ahead", &[("dev.heimr.agent", "Developer/conf")]);
    let start = a_day_ahead();
    let grant = std::fs::read_to_string(m.old_grant()).unwrap();
    let grant = grant.replace("\"granted\":1", &format!("\"granted\":{start}"));
    std::fs::write(m.old_grant(), grant).unwrap();
    let support = "Library/Application Support/heimr";
    let repo = m.home("Developer/conf").to_string_lossy().into_owned();
    let state = m.home(&format!("{support}/state-00000000.json"));
    let here = ["--repo", &repo, "--state", &state.to_string_lossy()].map(String::from);
    let memo = format!(
        "{{\"seq\": {}, \"handled\": \"x\", \"last\": {{\"seq\": 5, \"command\": \"plan\", \"by\": \"a\", \"outcome\": \"refused\", \"reason\": \"it is late; heimr remote setup on Air starts it again, and heimr agent status on that Mac shows more\"}}}}",
        (start - 300) * 1000
    );
    std::fs::write(
        m.home(&format!("{support}/remote-state-00000000.json")),
        memo,
    )
    .unwrap();
    let refusal =
        "request 5 plan from a: refused, it is late; heimr remote setup on Air starts it again";
    let logs = m.home("Library/Logs/heimr");
    std::fs::create_dir_all(&logs).unwrap();
    let log = logs.join("remote-00000000.log");
    std::fs::write(&log, format!("2026-12-22T21:22:34Z {refusal}\n")).unwrap();
    let run = |args: &[&str]| {
        let all: Vec<&str> = here
            .iter()
            .map(String::as_str)
            .chain(args.iter().copied())
            .collect();
        m.heimr(&all).1
    };
    let said = run(&["remote", "status"]);
    assert!(
        said.contains("This Mac allows mode settings, but refuses every request for now."),
        "{said}"
    );
    let command = format!("heimr --repo {repo} ");
    assert_eq!(said.matches(&command).count(), 4, "{said}");
    assert!(said.contains("RECENT 2026-12-22T21:22:34Z"), "{said}");
    assert!(!said.contains("heimr remote setup"), "{said}");
    assert!(!said.contains("heimr agent status"), "{said}");
    let kept = std::fs::read_to_string(&log).unwrap();
    assert!(kept.contains(refusal), "{kept}");
    let last = "\"mode\":\"settings\",\"answer\":{\"seq\":5,\"command\":\"plan\",\"by\":\"a\",\"outcome\":\"refused\",\"reason\":\"it is late; heimr remote setup on Air starts it again\"}";
    std::fs::write(
        logs.join("report-00000000.json"),
        format!(
            "{{\"machine\":\"Air\",\"at\":1000,\"commit\":null,\"in_sync\":1,\"to_apply\":0,\"to_capture\":0,\"conflicts\":0,\"new\":0,\"unmanaged\":0,\"applied\":[],\"skipped_root\":[],\"notes\":[],\"ok\":true,{last}}}"
        ),
    )
    .unwrap();
    let said = run(&["agent", "status"]);
    assert!(said.contains("refused, it is late; heimr --repo"), "{said}");
    assert!(!said.contains("heimr remote setup"), "{said}");
    let said = run(&["doctor", "--remote"]);
    assert!(said.contains("This Mac refuses every request"), "{said}");
    assert!(!said.contains("heimr remote setup"), "{said}");
}

#[test]
fn a_run_dated_in_the_future_names_the_command_for_this_repository() {
    let m = Mac::new("dated", &[("dev.heimr.agent", "Developer/conf")]);
    let plist = m.home("Library/LaunchAgents/dev.heimr.agent.plist");
    let text = std::fs::read_to_string(&plist).unwrap();
    let every = "<key>StartInterval</key><integer>900</integer></dict></plist>";
    std::fs::write(&plist, text.replace("</dict></plist>", every)).unwrap();
    let support = m.home("Library/Application Support/heimr");
    let logs = m.home("Library/Logs/heimr");
    std::fs::create_dir_all(&logs).unwrap();
    let report = |at: u64| {
        let text = format!(
            "{{\"machine\":\"Air\",\"at\":{at},\"commit\":null,\"in_sync\":1,\"to_apply\":0,\"to_capture\":0,\"conflicts\":0,\"new\":0,\"unmanaged\":0,\"applied\":[],\"skipped_root\":[],\"notes\":[],\"ok\":true}}"
        );
        std::fs::write(logs.join("report-00000000.json"), text).unwrap();
        let repo = m.home("Developer/conf").to_string_lossy().into_owned();
        let state = support.join("state-00000000.json");
        let state = state.to_string_lossy().into_owned();
        let args = ["--repo", &repo, "--state", &state, "agent", "status"];
        m.heimr(&args).1
    };
    let said = report(a_day_ahead());
    assert!(said.contains("which is in the future"), "{said}");
    assert!(said.contains("replaces that report"), "{said}");
    assert!(!said.contains("heimr agent run"), "{said}");
    assert!(said.contains("agent run"), "{said}");
    let said = report(1000);
    assert!(said.contains("the agent has stopped"), "{said}");
    assert!(!said.contains("heimr doctor"), "{said}");
}

const QUIET: &str = "[machine.Air]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl Mac {
    fn reporting(name: &str) -> Mac {
        let jobs = [
            ("dev.heimr.agent", "Developer/conf"),
            ("dev.heimr.poll", "Developer/conf"),
        ];
        let m = Mac::new(name, &jobs);
        std::fs::write(m.dir.join("bin/launchctl"), "#!/bin/sh\nexit 0\n").unwrap();
        let conf = m.home("Developer/conf");
        let origin = m.dir.join("origin.git");
        git(&m.dir, &["init", "-q", "--bare", &origin.to_string_lossy()]);
        std::fs::write(conf.join("heimr.toml"), QUIET).unwrap();
        git(&conf, &["init", "-q", "-b", "main"]);
        git(&conf, &["add", "heimr.toml"]);
        git(&conf, &["commit", "-q", "-m", "init"]);
        git(
            &conf,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        git(&conf, &["push", "-q", "-u", "origin", "main"]);
        let (_, said) = m.earlier(&["agent", "run"]);
        assert_eq!(m.reported().as_deref(), Some("settings"), "{said}");
        m
    }

    fn earlier(&self, args: &[&str]) -> (i32, String) {
        let repo = self.home("Developer/conf").to_string_lossy().into_owned();
        let state = self.home("Library/Application Support/heimr/state-00000000.json");
        let state = state.to_string_lossy().into_owned();
        let mut all = vec!["--repo", &repo, "--state", &state];
        all.extend(args);
        self.heimr(&all)
    }

    fn at(&self, folder: &str, args: &[&str]) -> (i32, String) {
        let repo = self.home(folder).to_string_lossy().into_owned();
        let mut all = vec!["--repo", &repo];
        all.extend(args);
        self.heimr(&all)
    }

    fn grant_of_the_agent(&self) -> PathBuf {
        let plist = self.home("Library/LaunchAgents/dev.heimr.agent.plist");
        let value = plist::Value::from_file(plist).unwrap();
        let words = value.as_dictionary().unwrap()["ProgramArguments"]
            .as_array()
            .unwrap();
        let words: Vec<&str> = words.iter().filter_map(|w| w.as_string()).collect();
        let at = words.iter().position(|w| *w == "--state").unwrap();
        let state = Path::new(words[at + 1]);
        let name = state.file_name().unwrap().to_string_lossy();
        let rest = name.strip_prefix("state").unwrap_or(".json");
        state.with_file_name(format!("remote{rest}"))
    }

    fn reported(&self) -> Option<String> {
        let origin = self.dir.join("origin.git");
        let report = git(&origin, &["show", "heimr/reports/Air:reports/Air.json"]);
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        report["mode"].as_str().map(String::from)
    }
}

#[test]
fn a_permission_goes_with_the_folder_that_was_moved_and_stays_gone() {
    let ways: [(&str, &[&str]); 3] = [
        ("off", &["remote", "off"]),
        ("install", &["agent", "install"]),
        ("uninstall", &["agent", "uninstall"]),
    ];
    for (name, way) in ways {
        let m = Mac::reporting(&format!("lost-{name}"));
        std::fs::rename(m.home("Developer/conf"), m.home("Developer/conf.2")).unwrap();
        let (_, said) = m.at("Developer/conf.2", &["remote", "status"]);
        assert!(
            said.contains(
                "still allows requests for ~/Developer/conf, where no repository is any more"
            ),
            "{said}"
        );
        assert!(!gone(&m.old_grant()));
        let (_, said) = m.at("Developer/conf.2", way);
        assert!(said.contains("that permission is removed"), "{said}");
        assert!(!said.contains("already off"), "{said}");
        assert!(gone(&m.old_grant()), "{said}");
        assert_eq!(m.reported().as_deref(), Some("off"), "{said}");
        std::fs::rename(m.home("Developer/conf.2"), m.home("Developer/conf")).unwrap();
        let (_, said) = m.earlier(&["remote", "status"]);
        assert!(said.contains("Remote control is off."), "{said}");
    }
}

#[test]
fn a_permission_of_a_lost_folder_goes_from_another_repository_too() {
    let m = Mac::reporting("foreign");
    let other = m.home("Developer/other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("heimr.toml"), QUIET).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let (_, said) = m.at("Developer/other", &["remote", "off"]);
    assert!(
        said.contains("This Mac still allows requests for ~/Developer/conf."),
        "{said}"
    );
    assert!(!gone(&m.old_grant()), "that repository is still there");
    std::fs::rename(m.home("Developer/conf"), m.dir.join("away")).unwrap();
    let (code, said) = m.at("Developer/other", &["remote", "off"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Remote control is off."), "{said}");
    assert!(said.contains("remains in its repository"), "{said}");
    assert!(gone(&m.old_grant()));
    assert_eq!(m.reported().as_deref(), Some("settings"));
}

fn named_command(said: &str) -> String {
    let from = said.find("`heimr --repo").expect(said) + 1;
    let line = &said[from..];
    line[..line.find('`').unwrap()].to_string()
}

#[test]
fn the_command_named_for_a_folder_without_a_config_removes_its_permission() {
    let ways: [&[&str]; 3] = [
        &["agent", "install"],
        &["agent", "uninstall"],
        &["remote", "off"],
    ];
    for (at, way) in ways.into_iter().enumerate() {
        for own in [true, false] {
            let m = Mac::reporting(&format!("named-{at}-{own}"));
            std::fs::remove_file(m.old_grant()).unwrap();
            let support = m.home("Library/Application Support/heimr");
            let chosen = support.join("custom.json").to_string_lossy().into_owned();
            let state: &[&str] = if own { &["--state", &chosen] } else { &[] };
            let (code, said) = m.at("Developer/conf", &[state, &["agent", "install"]].concat());
            assert_eq!(code, 0, "{said}");
            let (_, said) = m.at("Developer/conf", &[state, &["remote", "status"]].concat());
            assert!(said.contains("Remote control is off."), "{said}");
            let grant = m.grant_of_the_agent();
            std::fs::write(&grant, m.grant()).unwrap();
            let other = m.home("Developer/other");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join("heimr.toml"), QUIET).unwrap();
            git(&other, &["init", "-q", "-b", "main"]);
            std::fs::remove_file(m.home("Developer/conf/heimr.toml")).unwrap();
            let (_, said) = m.at("Developer/other", way);
            assert!(!gone(&grant), "{said}");
            let line = named_command(&said);
            assert_eq!(line.contains(" --state "), own, "{line}");
            let (code, said) = m.typed(&line);
            assert_eq!(code, 0, "{line}: {said}");
            assert!(said.contains("Remote control is off."), "{line}: {said}");
            assert!(gone(&grant), "{line}: {said}");
        }
    }
}

#[test]
fn remote_off_leaves_the_agent_of_another_repository_alone() {
    let m = Mac::new("other", &[]);
    std::fs::create_dir_all(m.home("Developer/other")).unwrap();
    m.job("dev.heimr.agent", "Developer/other");
    let (_, said) = m.heimr(&["remote", "off"]);
    assert!(said.contains("was already off"), "{said}");
    assert!(!gone(&m.old_grant()));
    assert!(said.contains("where no heimr.toml is now"), "{said}");
    let command = format!(
        "heimr --repo {} --state '{}' remote off",
        m.home("Developer/other").display(),
        m.home("Library/Application Support/heimr/state-00000000.json")
            .display()
    );
    assert!(said.contains(&command), "{said}");
    let (code, said) = m.at("Developer/other", &["remote", "off"]);
    assert_eq!(code, 0, "{said}");
    assert!(gone(&m.old_grant()));
}

#[test]
fn remote_off_removes_the_permission_of_a_repository_that_is_gone() {
    let m = Mac::new("vanished", &[]);
    let grant = m.repository("Developer/other", b"[machine.Air]\n");
    let state = grant.with_file_name(
        grant
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace("remote-", "state-"),
    );
    m.job_with("dev.heimr.agent", "Developer/other", &state);
    m.job_with("dev.heimr.poll", "Developer/other", &state);
    std::fs::rename(m.home("Developer/other"), m.home("Developer/new")).unwrap();
    let (code, said) = m.standing("Developer/new", &["remote", "off"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("no repository is any more"), "{said}");
    assert!(said.contains("Remote control is off."), "{said}");
    assert!(gone(&grant), "{said}");
    assert!(gone(&m.home("Library/LaunchAgents/dev.heimr.poll.plist")));
}
