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
        let grant = format!(
            "{{\"mode\":\"settings\",\"keys\":[\"{KEY}\"],\"areas\":[],\"until\":null,\"poll\":0,\"granted\":1}}"
        );
        std::fs::write(m.old_grant(), grant).unwrap();
        for (label, repo) in jobs {
            m.job(label, repo);
        }
        m
    }

    fn home(&self, rel: &str) -> PathBuf {
        self.dir.join("home").join(rel)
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

    fn repository(&self, folder: &str, config: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        std::fs::create_dir_all(self.home(folder)).unwrap();
        let place = std::fs::canonicalize(self.home(folder)).unwrap();
        std::fs::write(place.join("heimr.toml"), config).unwrap();
        let hex = format!("{:x}", Sha256::digest(place.to_string_lossy().as_bytes()));
        let grant = format!(
            "Library/Application Support/heimr/remote-{}.json",
            &hex[..8]
        );
        std::fs::copy(self.old_grant(), self.home(&grant)).unwrap();
        self.home(&grant)
    }

    fn heimr(&self, args: &[&str]) -> (i32, String) {
        self.standing("", args)
    }

    fn standing(&self, folder: &str, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_heimr"))
            .current_dir(self.home(folder))
            .args(["--machine", "Air"])
            .args(args)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("bin").display()),
            )
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("NO_COLOR", "1")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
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

#[test]
fn remote_off_acts_on_the_folder_you_stand_in_when_its_config_does_not_load() {
    for config in ["[machine.Air]\n", "[machine.Air\n", "[machine.Mini]\n"] {
        let m = Mac::new("broken", &[]);
        let grant = m.repository("Developer/other", config);
        let (_, said) = m.standing("Developer/other", &["remote", "status"]);
        assert!(said.contains("mode settings"), "{said}");
        let (code, said) = m.standing("Developer/other", &["remote", "off"]);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("Remote control is off."), "{said}");
        assert!(gone(&grant), "{said}");
        assert!(!gone(&m.old_grant()), "{said}");
    }
}

#[test]
fn remote_off_names_the_repository_whose_permission_stays() {
    let m = Mac::new("stays", &[]);
    let grant = m.repository("Developer/other", "[machine.Air\n");
    let state = grant.with_file_name(
        grant
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace("remote-", "state-"),
    );
    m.job_with("dev.heimr.agent", "Developer/other", &state);
    m.job_with("dev.heimr.poll", "Developer/other", &state);
    let other = m.home("Developer/other").to_string_lossy().into_owned();
    for word in ["status", "off"] {
        let (code, said) = m.heimr(&["remote", word]);
        assert_eq!(code, 0, "{said}");
        assert!(
            said.contains("Remote control is still on for the repository in ~/Developer/other."),
            "{said}"
        );
        assert!(
            said.contains(&format!("heimr --repo {other} remote off")),
            "{said}"
        );
        assert!(!said.contains("already off"), "{said}");
        assert!(!gone(&grant), "{said}");
        assert!(!gone(&m.home("Library/LaunchAgents/dev.heimr.poll.plist")));
    }
    let (_, said) = m.heimr(&["--repo", &other, "remote", "off"]);
    assert!(said.contains("Remote control is off."), "{said}");
    assert!(gone(&grant), "{said}");
    assert!(gone(&m.home("Library/LaunchAgents/dev.heimr.poll.plist")));
    let (_, said) = m.heimr(&["remote", "off"]);
    assert!(said.contains("was already off"), "{said}");
}

#[test]
fn remote_off_names_the_folder_you_stand_in_when_it_acts_on_another() {
    for (config, from) in [
        (None, "Developer/other"),
        (None, "Developer/other/files"),
        (Some("[machine.Air\n"), "Developer/other/files"),
        (Some("[machine.Air]\n"), "Developer/other/files"),
    ] {
        for with_default in [true, false] {
            let m = Mac::new("around", &[]);
            if !with_default {
                std::fs::remove_file(m.home(".config/heimr/repo")).unwrap();
            }
            let grant = m.repository("Developer/other", config.unwrap_or_default());
            std::fs::create_dir_all(m.home("Developer/other/files")).unwrap();
            if config.is_none() {
                std::fs::remove_file(m.home("Developer/other/heimr.toml")).unwrap();
            }
            for word in ["status", "off"] {
                let (_, said) = m.standing(from, &["remote", word]);
                assert!(
                    said.contains("Remote control is still on for the repository in"),
                    "{said}"
                );
                assert!(!said.contains("already off"), "{said}");
                assert!(!gone(&grant), "{said}");
            }
            let other = m.home("Developer/other").to_string_lossy().into_owned();
            let (_, said) = m.standing(from, &["--repo", &other, "remote", "off"]);
            assert!(said.contains("Remote control is off."), "{said}");
            assert!(gone(&grant), "{said}");
            let (_, said) = m.standing(from, &["remote", "off"]);
            assert!(said.contains("was already off"), "{said}");
        }
    }
}

#[test]
fn remote_off_leaves_the_agent_of_another_repository_alone() {
    let m = Mac::new("other", &[]);
    std::fs::create_dir_all(m.home("Developer/other")).unwrap();
    m.job("dev.heimr.agent", "Developer/other");
    let (_, said) = m.heimr(&["remote", "off"]);
    assert!(
        said.contains("is still on for the repository in ~/Developer/other"),
        "{said}"
    );
    assert!(!gone(&m.old_grant()));
}

#[test]
fn remote_off_removes_the_permission_of_a_repository_that_is_gone() {
    let m = Mac::new("vanished", &[]);
    let grant = m.repository("Developer/other", "[machine.Air]\n");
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

#[test]
fn remote_status_says_when_the_permission_of_another_repository_has_run_out() {
    let m = Mac::new("run-out", &[]);
    let grant = m.repository("Developer/other", "[machine.Air]\n");
    let state = grant.with_file_name("state-other.json");
    m.job_with("dev.heimr.agent", "Developer/other", &state);
    let there = grant.with_file_name("remote-other.json");
    let text = std::fs::read_to_string(&grant).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    value["until"] = 1.into();
    std::fs::remove_file(&grant).unwrap();
    std::fs::write(&there, value.to_string()).unwrap();
    let (_, said) = m.heimr(&["remote", "status"]);
    assert!(said.contains("has run out"), "{said}");
    assert!(!said.contains("still on"), "{said}");
}
