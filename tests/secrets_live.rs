use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const OP: &str = "#!/bin/bash\necho \"$*\" >> \"$HOME/op.log\"\n[ -t 0 ] && echo 'op got the terminal' >> \"$HOME/op.log\"\n[ -e \"$HOME/locked\" ] && { echo \"not signed in, last value $(cat \"$HOME/value\")\" >&2; exit 1; }\nprintf %s \"$(cat \"$HOME/value\")\"\n";
const SCUTIL: &str = "#!/bin/bash\necho Air\n";
const NOTHING: &str = "#!/bin/bash\nexit 0\n";
const CONFIG: &str = "[machine.Air]\n\n[files]\nsecrets = [\".npmrc\"]\n";
const COPY: &str = "color=true\n//reg/:_authToken={{secret op://Private/npm/token}}\n";
const FIRST: &str = "first-value-4711";
const SECOND: &str = "second-value-4712";

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-secrets-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("repo/files/home")).unwrap();
        let world = World(std::fs::canonicalize(&dir).unwrap());
        for (name, text) in [
            ("op", OP),
            ("scutil", SCUTIL),
            ("brew", NOTHING),
            ("defaults", NOTHING),
            ("killall", NOTHING),
            ("launchctl", NOTHING),
            ("open", NOTHING),
            ("osascript", NOTHING),
            ("ssh", NOTHING),
            ("curl", NOTHING),
        ] {
            let path = world.0.join("bin").join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        world.write("repo/heimr.toml", CONFIG);
        world.write("value", FIRST);
        let git = Command::new("git")
            .args(["init", "-q"])
            .arg(world.0.join("repo"))
            .status()
            .unwrap();
        assert!(git.success());
        world
    }

    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.0.join(rel), text).unwrap();
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }

    fn heimr(&self, args: &[&str]) -> Command {
        let mut command = self.with_world(Command::new(env!("CARGO_BIN_EXE_heimr")));
        command
            .current_dir(&self.0)
            .args(["--repo", "repo", "--state", "state.json", "--verbose"])
            .args(args);
        command
    }

    fn with_world(&self, mut command: Command) -> Command {
        command
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.0.join("bin").display()),
            )
            .env("HOME", &self.0)
            .env("HEIMR_HOME", &self.0)
            .env("TMPDIR", &self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("TERM", "xterm-256color")
            .env("LANG", "en_US.UTF-8");
        command
    }

    fn git(&self, args: &[&str]) -> (bool, String) {
        let mut command = self.with_world(Command::new("git"));
        let state = self.0.join("state.json");
        let out = command
            .current_dir(self.0.join("repo"))
            .env("HEIMR_STATE", state)
            .env("GIT_AUTHOR_NAME", "Me")
            .env("GIT_AUTHOR_EMAIL", "me@example.com")
            .env("GIT_COMMITTER_NAME", "Me")
            .env("GIT_COMMITTER_EMAIL", "me@example.com")
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    }

    fn commits(&self, message: &str) {
        let (done, text) = self.git(&["commit", "-qm", message]);
        assert!(done, "{message}: {text}");
    }

    fn commit_is_refused(&self, expected: &str) {
        let (done, text) = self.git(&["commit", "-qm", "refused"]);
        assert!(!done && text.contains(expected), "{expected}: {text}");
        free_of_values(&text);
    }

    fn stages(&self, args: &[&str]) {
        let (done, text) = self.git(args);
        assert!(done, "{args:?}: {text}");
    }

    fn with_hook(&self) {
        let link = self.0.join("bin/heimr");
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heimr"), link).unwrap();
        let (code, text) = self.piped(&["hook", "install"]);
        assert_eq!(code, 0, "{text}");
    }

    fn piped(&self, args: &[&str]) -> (i32, String) {
        let out = self.heimr(args).stdin(Stdio::null()).output().unwrap();
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text).into_owned();
        (out.status.code().unwrap_or(-1), text)
    }

    fn at_a_terminal(&self, args: &[&str]) -> (i32, String) {
        self.answering(args, "")
    }

    fn answering(&self, args: &[&str], answer: &str) -> (i32, String) {
        let (mut master, mut slave) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 200,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        assert_eq!(opened, 0);
        let (mut master, slave) =
            unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        master.write_all(answer.as_bytes()).unwrap();
        let mut command = self.heimr(args);
        let mut child = command
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave.try_clone().unwrap()))
            .spawn()
            .unwrap();
        drop(command);
        let reader = std::thread::spawn(move || {
            let (mut seen, mut buffer) = (Vec::new(), [0u8; 4096]);
            while let Ok(read @ 1..) = master.read(&mut buffer) {
                seen.extend_from_slice(&buffer[..read]);
            }
            seen
        });
        let end = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > end {
                let _ = child.kill();
                panic!("heimr did not end");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        drop(slave);
        let seen = reader.join().unwrap();
        let text = String::from_utf8_lossy(&seen).into_owned();
        (status.code().unwrap_or(-1), text)
    }

    fn files_with(&self, value: &str) -> Vec<String> {
        fn walk(dir: &Path, value: &str, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, value, out);
                } else if std::fs::read(&path)
                    .is_ok_and(|b| String::from_utf8_lossy(&b).contains(value))
                {
                    out.push(path.file_name().unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, value, &mut out);
        out.sort();
        out
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn free_of_values(text: &str) {
    assert!(!text.contains(FIRST) && !text.contains(SECOND), "{text}");
}

#[test]
fn a_reference_goes_through_apply_refresh_and_capture() {
    let world = World::new("round");
    world.write("repo/files/home/.npmrc", COPY);
    let (_, text) = world.piped(&["apply", "files", "--all", "--yes"]);
    assert!(text.contains("while a person is at this Mac"), "{text}");
    assert_eq!(world.text(".npmrc") + &world.text("op.log"), "");

    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    free_of_values(&text);
    assert!(
        text.contains("op read --no-newline op://Private/npm/token"),
        "{text}"
    );
    assert_eq!(
        world.text(".npmrc"),
        COPY.replace("{{secret op://Private/npm/token}}", FIRST)
    );
    let mode = std::fs::metadata(world.0.join(".npmrc")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        world.text("op.log"),
        "read --no-newline op://Private/npm/token\n"
    );

    for args in [
        &["status", "files", "--json"][..],
        &["diff", "files"],
        &["check"],
    ] {
        let (code, text) = world.piped(args);
        assert_eq!(code, 0, "{text}");
        free_of_values(&text);
    }
    assert_eq!(world.text("op.log").lines().count(), 1);

    world.write("value", SECOND);
    let (code, text) = world.at_a_terminal(&["files", "refresh"]);
    assert_eq!(code, 0, "{text}");
    free_of_values(&text);
    assert!(world.text(".npmrc").contains(SECOND));

    world.write(".npmrc", &format!("{}save=1\n", world.text(".npmrc")));
    let (code, text) = world.at_a_terminal(&["capture", "files", "--yes", "--allow-text"]);
    assert_eq!(code, 0, "{text}");
    free_of_values(&text);
    assert_eq!(
        world.text("repo/files/home/.npmrc"),
        format!("{COPY}save=1\n")
    );
    assert_eq!(world.files_with(SECOND), [".npmrc", "value"]);
    assert_eq!(world.files_with(FIRST), Vec::<String>::new());
}

#[test]
fn a_locked_vault_says_so_without_the_text_of_op() {
    let world = World::new("locked");
    world.write("repo/files/home/.npmrc", COPY);
    world.write("repo/files/home/.zshrc", "x\n");
    world.write("locked", "");
    let (_, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    free_of_values(&text);
    assert!(text.contains("1Password did not give out"), "{text}");
    assert_eq!(world.text(".zshrc"), "x\n");
    assert!(!world.0.join(".npmrc").exists());
}

#[test]
fn files_add_takes_a_reference_and_writes_the_list() {
    let world = World::new("add");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.write(".npmrc", &format!("//reg/:_authToken={FIRST}\n"));
    let add = [
        "files",
        "add",
        "~/.npmrc",
        "--secret",
        "op://Private/npm/token",
    ];
    let (code, text) = world.piped(&add);
    assert_ne!(code, 0, "{text}");
    assert_eq!(world.text("repo/heimr.toml"), "[machine.Air]\n");
    let (code, text) = world.at_a_terminal(&add);
    assert_eq!(code, 0, "{text}");
    free_of_values(&text);
    let config = world.text("repo/heimr.toml");
    assert!(
        config.contains("requires = \"0.4.0\"") && config.contains("secrets = [\".npmrc\"]"),
        "{config}"
    );
    assert_eq!(world.files_with(FIRST), [".npmrc", "value"]);
    let (_, text) = world.piped(&["status", "files"]);
    assert!(text.contains("in sync on Air (1 entry)"), "{text}");
}

#[test]
fn a_hard_link_to_the_repository_gets_no_value() {
    let world = World::new("hard");
    world.write("repo/files/home/.npmrc", COPY);
    let (copy, mac) = (
        world.0.join("repo/files/home/.npmrc"),
        world.0.join(".npmrc"),
    );
    std::fs::hard_link(&copy, &mac).unwrap();
    for args in [
        &["files", "refresh"][..],
        &["apply", "files", ".npmrc", "--yes"],
    ] {
        let (_, text) = world.at_a_terminal(args);
        free_of_values(&text);
        assert!(text.contains("hard link"), "{text}");
        assert_eq!(world.text("repo/files/home/.npmrc"), COPY);
        assert_eq!(world.text("op.log"), "");
    }
    std::fs::remove_file(&mac).unwrap();
    let (code, text) = world.at_a_terminal(&["apply", "files", ".npmrc", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(world.files_with(FIRST), [".npmrc", "value"]);
}

#[test]
fn a_file_inside_the_clone_gets_no_value() {
    let world = World::new("inside");
    let rel = "repo/files/home/.zshrc";
    world.write("repo/heimr.toml", &CONFIG.replace(".npmrc", rel));
    let at = world.0.join("repo/files/home").join(rel);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, COPY).unwrap();
    let (_, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert!(text.contains("lies inside the repository"), "{text}");
    assert!(!world.0.join(rel).exists());
    let (code, text) = world.piped(&["check"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("lies inside the repository"), "{text}");
    assert_eq!(world.files_with(FIRST), ["value"]);
}

#[test]
fn an_edited_file_off_the_list_shows_and_stores_nothing() {
    let world = World::new("off");
    let copy = "proxy-pass={{secret op://Private/proxy/pw}}\n";
    world.write("repo/files/home/.npmrc", copy);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.write(".npmrc", &format!("{}save=1\n", world.text(".npmrc")));
    for args in [
        &["diff", "files"][..],
        &["status", "files", "--json"],
        &["capture", "files", "--all", "--yes"],
        &["files", "add", "~/.npmrc"],
    ] {
        free_of_values(&world.piped(args).1);
        free_of_values(&world.at_a_terminal(args).1);
    }
    assert_eq!(world.text("repo/files/home/.npmrc"), copy);
    assert_eq!(world.files_with(FIRST), [".npmrc", "value"]);
}

#[test]
fn hints_name_commands_that_can_work() {
    let world = World::new("hints");
    world.write("repo/files/home/.npmrc", COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write(".npmrc", &format!("{}save=1\n", world.text(".npmrc")));
    let (code, text) = world.piped(&["capture", "files", ".npmrc"]);
    assert_eq!(code, 2, "{text}");
    assert!(
        text.contains("only while a person is at the terminal"),
        "{text}"
    );
    assert!(
        text.contains("heimr --repo repo --state state.json capture files .npmrc\n"),
        "{text}"
    );
    assert!(!text.contains("--yes"), "{text}");
    world.write("repo/files/home/.zshrc", "a\n");
    world.write(".zshrc", "b\n");
    let (_, text) = world.piped(&["capture", "files", "--all"]);
    assert!(text.contains("--yes writes the other entry"), "{text}");
    world.write(".netrc", "machine h login me password x\n");
    let (code, text) = world.piped(&["files", "add", "~/.netrc"]);
    assert_eq!(code, 1, "{text}");
    let way = "`heimr --repo repo --state state.json files add ~/.netrc --secret <reference>` puts a reference in their place";
    assert!(text.contains(way), "{text}");
    assert_eq!(text.matches("--secret").count(), 1, "{text}");
}

const DEFAULTS: &str = "#!/bin/bash\n[ \"$2\" = dev.rec ] || exit 1\necho x >> \"$HOME/count\"\nn=$(wc -l < \"$HOME/count\" | tr -d ' ')\necho \"<?xml version=\\\"1.0\\\"?><plist version=\\\"1.0\\\"><dict><key>login</key><string>$([ $n -gt 2 ] && cat \"$HOME/value\")</string><key>size</key><integer>$((n > 2 ? 2 : 1))</integer></dict></plist>\"\n";

#[test]
fn recording_a_setting_leaves_a_filled_in_value_out() {
    let world = World::new("record");
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("bin/defaults", DEFAULTS);
    let args = ["record", "--domain", "dev.rec", "--wait", "0"];
    let (_, text) = world.answering(&args, "all\n");
    assert!(text.contains("(holds a secret, not shown)"), "{text}");
    assert!(!text.contains(FIRST), "{text}");
    let why = "dev.rec login holds a value heimr knows for op://Private/npm/token, and heimr puts references only into files, so it stays on this Mac";
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(shown.contains(why), "{text}");
    let config = world.text("repo/heimr.toml");
    assert!(config.contains("size = 2"), "{config}\n{text}");
    assert_eq!(world.files_with(FIRST), [".npmrc", "value"]);
}

#[test]
fn an_import_leaves_filled_in_values_and_tokens_out() {
    let world = World::new("import");
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let address = |rest: &str| format!("\"https://git.example.com/{rest}\"");
    let known = address(&format!("{FIRST}/x.git"));
    let token = address(&format!("{TOKEN}/x.git"));
    let lines = [
        format!("tap \"b/tools\", {known}"),
        format!("tap \"c/tools\", {token}"),
        format!("tap \"d/tools\", {}", address("y.git")),
        "brew \"b/tools/one\"".to_string(),
        "brew \"c/tools/two\"".to_string(),
        "brew \"d/tools/three\"".to_string(),
        format!("cask \"iterm2\", args: {{ appdir: \"~/{FIRST}\" }}"),
    ];
    world.write("Brewfile", &lines.join("\n"));
    let (code, text) = world.piped(&["import", "Brewfile", "--yes"]);
    assert_eq!(code, 0, "{text}");
    free_of_values(&text);
    assert!(!text.contains(TOKEN), "{text}");
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let known = "it holds a value heimr knows for op://Private/npm/token";
    assert_eq!(shown.matches(known).count(), 2, "{text}");
    assert!(
        shown.contains("it holds what looks like an npm token"),
        "{text}"
    );
    let lost = "the line of its tap b/tools is left out as well (line 1)";
    assert!(shown.contains(lost), "{text}");
    let config = world.text("repo/heimr.toml");
    let packages = config.split_once("[packages]\n").unwrap().1;
    let wanted = "taps = [{ name = \"d/tools\", url = \"https://git.example.com/y.git\" }]\nformulae = [\"d/tools/three\"]\n";
    assert_eq!(packages, wanted, "{text}");
    assert_eq!(world.files_with(FIRST), [".npmrc", "Brewfile", "value"]);
}

#[test]
fn an_import_finds_a_value_in_every_spelling_and_never_prints_it() {
    let world = World::new("import-spelling");
    let value = "Mixed-Value-4711";
    world.write("value", value);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let lines = [
        "tap \"b/tools\", \"https://git.example.com/%4Dixed-Value-4711/x.git\"".to_string(),
        format!("tap \"{value}/tools\""),
        format!("brew \"{value}/tools/one\""),
        format!("brew \"wget\" if ENV[\"{value}\"]"),
        format!("{value} \"wget\""),
        "brew \"jq\"".to_string(),
    ];
    world.write("Brewfile", &lines.join("\n"));
    let (code, text) = world.piped(&["import", "Brewfile", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let shown = text.to_lowercase();
    assert!(!shown.contains("ixed-value-4711"), "{text}");
    assert!(text.contains("5 lines are left out"), "{text}");
    let config = world.text("repo/heimr.toml");
    let packages = config.split_once("[packages]\n").unwrap().1;
    assert_eq!(packages, "formulae = [\"jq\"]\n", "{text}");
}

const STUBBORN: &str = "#!/bin/bash\n[ \"$1\" = export ] || exit 0\n[ \"$2\" = dev.rec ] || exit 1\necho \"<?xml version=\\\"1.0\\\"?><plist version=\\\"1.0\\\"><dict><key>login</key><string>$(cat \"$HOME/mac\")</string><key>more</key><dict><key>token</key><string>$(cat \"$HOME/mac\")</string><key>size</key><integer>1</integer></dict></dict></plist>\"\n";

fn with_a_value_in_a_setting(name: &str, repo: &str, mac: &str) -> World {
    let world = World::new(name);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("bin/defaults", STUBBORN);
    world.write("mac", mac);
    let config = world.text("repo/heimr.toml");
    let on = config.replace("defaults = false", "defaults = true");
    let setting = format!(
        "{on}\n[defaults.\"dev.rec\"]\nlogin = \"{repo}\"\nmore = {{ token = \"{repo}\", size = 2 }}\n"
    );
    world.write("repo/heimr.toml", &setting);
    world
}

const DIGITS: &str = "471147114711";
const COUNTING: &str = "#!/bin/bash\n[ \"$2\" = dev.rec ] || exit 1\n[ \"$1\" = export ] || exit 0\necho x >> \"$HOME/count\"\nn=$(wc -l < \"$HOME/count\")\npin=$(cat \"$HOME/pin\")\n[ -e \"$HOME/late\" ] && [ $n -le 2 ] && pin=1\necho \"<?xml version=\\\"1.0\\\"?><plist version=\\\"1.0\\\"><dict><key>pin</key><integer>$pin</integer></dict></plist>\"\n";

#[test]
fn a_known_value_of_digits_alone_is_known_as_a_number_too() {
    let world = World::new("digits");
    world.write("value", DIGITS);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("bin/defaults", COUNTING);
    let on = world.text("repo/heimr.toml");
    let on = on.replace("defaults = false", "defaults = true");
    let with_pin = |pin: &str| format!("{on}\n[defaults.\"dev.rec\"]\npin = {pin}\n");
    for (repo, mac) in [("1", DIGITS), (DIGITS, "1")] {
        world.write("repo/heimr.toml", &with_pin(repo));
        world.write("pin", mac);
        for args in [
            &["status", "defaults"][..],
            &["status", "defaults", "--json"],
            &["plan", "defaults", "--all"],
            &["diff", "defaults"],
            &["apply", "defaults", "--all", "--yes"],
        ] {
            let (_, text) = world.at_a_terminal(args);
            assert!(!text.contains(DIGITS), "{args:?}: {text}");
            assert!(text.contains("dev.rec"), "{args:?}: {text}");
        }
    }
    world.write("repo/heimr.toml", &with_pin("1"));
    world.write("pin", DIGITS);
    let (_, text) = world.piped(&["capture", "defaults", "--all", "--yes"]);
    assert!(!text.contains(DIGITS), "{text}");
    assert_eq!(world.text("repo/heimr.toml"), with_pin("1"));

    world.write("repo/heimr.toml", &on);
    world.write("late", "");
    std::fs::remove_file(world.0.join("count")).unwrap();
    let args = ["record", "--domain", "dev.rec", "--wait", "0"];
    let (_, text) = world.answering(&args, "all\n");
    assert!(!text.contains(DIGITS), "{text}");
    assert!(text.contains("holds a value heimr knows for"), "{text}");
    assert!(!world.text("repo/heimr.toml").contains(DIGITS));
}

#[test]
fn a_known_value_is_never_printed_with_a_setting() {
    for (name, repo, mac) in [
        ("shown-mac", "plain-text-1", FIRST),
        ("shown-repo", FIRST, "plain-text-1"),
        ("shown-both", FIRST, "first-value-4711 twice"),
    ] {
        let world = with_a_value_in_a_setting(name, repo, mac);
        for args in [
            &["status", "defaults"][..],
            &["status", "defaults", "--json"],
            &["plan", "defaults", "--all"],
            &["plan", "defaults", "--all", "--json"],
            &["diff", "defaults"],
            &["apply", "defaults", "--all", "--yes"],
            &["undo", "--yes"],
            &["set", "dev.rec", "login", "other"],
            &["unset", "dev.rec", "login"],
        ] {
            let (_, text) = world.at_a_terminal(args);
            assert!(
                text.contains("dev.rec") || args[0] == "undo",
                "{args:?}: {text}"
            );
            assert!(!text.contains(FIRST), "{args:?}: {text}");
            if args[0] == "apply" {
                let echoed = "defaults write dev.rec login -string";
                assert!(text.contains(echoed), "{text}");
                assert!(text.contains("still differs"), "{text}");
            }
            if args[0] == "diff" {
                assert!(text.contains("(holds a secret, not shown)"), "{text}");
                assert!(text.contains("size: repo 2, mac 1"), "{text}");
                let same = name == "shown-both";
                assert_eq!(
                    text.contains("a value that is not shown differs too"),
                    same,
                    "{text}"
                );
            }
        }
    }
}

#[test]
fn set_warns_before_it_writes_a_known_value_and_does_not_print_it() {
    let world = with_a_value_in_a_setting("set-known", "plain-text-1", "plain-text-1");
    let (code, text) = world.at_a_terminal(&["set", "dev.rec", "login", FIRST]);
    assert_eq!(code, 0, "{text}");
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "the value holds one heimr knows for op://Private/npm/token, and heimr.toml keeps it in plain text for every Mac";
    assert!(shown.contains(why), "{text}");
    assert!(!text.contains(FIRST), "{text}");
    assert!(world.text("repo/heimr.toml").contains(FIRST), "{text}");
    let (_, text) = world.at_a_terminal(&["set", "dev.rec", "login", "plain-text-2"]);
    assert!(!text.contains("plain text for every Mac"), "{text}");
    assert!(text.contains("plain-text-2"), "{text}");
}

#[test]
fn damaged_notes_print_no_text_that_could_be_a_value() {
    let world = with_a_value_in_a_setting("shown-damaged", "short", FIRST);
    world.write("state.secrets", "{");
    for args in [&["status", "defaults"][..], &["diff", "defaults"]] {
        let (_, text) = world.at_a_terminal(args);
        assert!(text.contains("(may hold a secret, not shown)"), "{text}");
        assert!(text.contains("short"), "{text}");
        assert!(!text.contains(FIRST), "{text}");
    }
    let (_, text) = world.at_a_terminal(&["set", "dev.rec", "login", FIRST]);
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "heimr cannot tell right now whether the value is a secret";
    assert!(shown.contains(why), "{text}");
    assert!(!text.contains(FIRST), "{text}");
}

#[test]
fn a_known_value_in_a_plain_file_is_not_printed_by_diff() {
    let world = with_a_value_in_a_setting("file-diff", "plain-text-1", "plain-text-1");
    for (rel, repo, mac) in [(".onerc", "none", FIRST), (".tworc", FIRST, "none")] {
        let copy = format!("a=1\nkey={repo}\n");
        world.write(&format!("repo/files/home/{rel}"), &copy);
        world.write(rel, &format!("a=2\nkey={mac}\n"));
        let (_, text) = world.at_a_terminal(&["diff", rel]);
        assert!(text.contains("a=1"), "{text}");
        assert!(!text.contains(FIRST), "{text}");
    }
}

const OBEDIENT: &str = "#!/bin/bash\n[ \"$2\" = dev.rec ] || exit 1\n[ \"$1\" = write ] && { printf %s \"$5\" > \"$HOME/mac\"; exit 0; }\necho \"<?xml version=\\\"1.0\\\"?><plist version=\\\"1.0\\\"><dict><key>login</key><string>$(cat \"$HOME/mac\")</string></dict></plist>\"\n";

#[test]
fn undo_puts_a_value_back_that_became_known_and_does_not_print_it() {
    let world = World::new("undo-known");
    world.write(NPMRC, COPY);
    world.write("bin/defaults", OBEDIENT);
    world.write("mac", FIRST);
    let on = world.text("repo/heimr.toml");
    let on = on.replace("defaults = false", "defaults = true");
    let setting = "\n[defaults.\"dev.rec\"]\nlogin = \"plain-text-1\"\n";
    world.write("repo/heimr.toml", &format!("{on}{setting}"));
    let (code, text) = world.at_a_terminal(&["apply", "defaults", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(world.text("mac"), "plain-text-1");
    let filled = COPY.replace("{{secret op://Private/npm/token}}", FIRST);
    world.write(".npmrc", &filled);
    world.piped(&["status", "files"]);
    let (_, text) = world.at_a_terminal(&["undo", "--yes"]);
    assert_eq!(world.text("mac"), FIRST, "{text}");
    assert!(text.contains("defaults write dev.rec login"), "{text}");
    assert!(!text.contains(FIRST), "{text}");
}

#[test]
fn a_known_value_on_both_sides_of_a_file_with_references_is_not_printed_by_diff() {
    let world = World::new("both-sides");
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let own = world.text(".npmrc");
    world.write(NPMRC, &format!("{COPY}note={FIRST}\nlast=1\n"));
    world.write(".npmrc", &format!("{own}note={FIRST}\n"));
    let (_, text) = world.at_a_terminal(&["diff", "~/.npmrc"]);
    assert!(text.contains("last=1"), "{text}");
    assert!(text.contains("(holds a secret, not shown)"), "{text}");
    assert!(!text.contains(FIRST), "{text}");
}

#[test]
fn removing_a_machine_or_a_profile_never_prints_a_known_value() {
    let world = World::new("removal");
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let config = world.text("repo/heimr.toml");
    let held = |layer: &str, size: u8| {
        format!("\n[{layer}.defaults.\"dev.rec\"]\nlogin = \"{FIRST}{size}\"\nmore = [{{ a = \"{FIRST}{size}\" }}, {{ name = \"{FIRST}{size}\" }}]\nsize = {size}\n")
    };
    let (machine, profile) = (held("machine.Old", 2), held("profile.lab", 3));
    world.write("repo/heimr.toml", &format!("{config}{machine}{profile}"));
    for (args, size) in [
        (["machine", "remove", "Old"], "size: 2"),
        (["profile", "remove", "lab"], "size: 3"),
    ] {
        let (_, text) = world.piped(&args);
        assert!(!text.contains(FIRST), "{args:?}: {text}");
        let hidden = "login: (holds a secret, not shown)";
        assert!(
            text.contains(hidden) && text.contains(size),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn a_known_value_is_found_wherever_it_stands_in_a_long_text_and_soon() {
    let world = with_a_value_in_a_setting("long", "none", "none");
    let long = "aZ3\u{e4}".repeat(200_000);
    let texts = [
        (format!("{FIRST}{long}"), true),
        (format!("{long}{FIRST}"), true),
        (format!("{long}\n\u{e4}{FIRST}\u{e4}\n{long}"), true),
        (format!("first-value-471{FIRST}"), true),
        (format!("{long}first-value-4712"), false),
        (format!("{long}first-value\n-4711"), false),
    ];
    let notes = world.text("state.secrets");
    let mut old: serde_json::Value = serde_json::from_str(&notes).unwrap();
    let marks = old["files"][".npmrc"].as_object_mut().unwrap();
    for mark in marks.values_mut().flat_map(|f| f["values"].as_array_mut()) {
        for mark in mark {
            assert!(mark.as_object_mut().unwrap().remove("check").is_some());
        }
    }
    let started = std::time::Instant::now();
    for (text, known) in &texts {
        world.write("mac", text);
        let (_, said) = world.piped(&["status", "defaults"]);
        assert_eq!(said.contains("(holds a secret, not shown)"), *known);
    }
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    world.write("state.secrets", &old.to_string());
    for (text, known) in [(FIRST, true), ("first-value-4712", false)] {
        world.write("mac", text);
        let (_, said) = world.piped(&["status", "defaults"]);
        assert_eq!(
            said.contains("(holds a secret, not shown)"),
            known,
            "{said}"
        );
    }
}

#[test]
fn json_says_that_a_value_is_not_shown() {
    for (repo, mac, hidden) in [
        (FIRST, FIRST, true),
        ("plain-text-1", FIRST, true),
        (FIRST, "plain-text-1", true),
        ("plain-text-1", "plain-text-2", false),
    ] {
        let world = with_a_value_in_a_setting("json-hidden", repo, mac);
        for args in [
            &["status", "defaults", "--all", "--json"][..],
            &["plan", "defaults", "--all", "--json"],
        ] {
            let (_, text) = world.piped(args);
            let list = &text[text.find("[\n").unwrap_or(0)..=text.rfind("\n]").unwrap() + 1];
            let list: serde_json::Value = serde_json::from_str(list).unwrap();
            let rows = list.as_array().unwrap();
            let row = |id: &str| rows.iter().find(|r| r["id"] == format!("dev.rec/{id}"));
            if let Some(login) = row("login") {
                assert_eq!(login["hidden"], hidden, "{args:?}: {login}");
            } else {
                assert!(repo == mac && args[0] == "plan", "{args:?}: {text}");
            }
        }
    }
}

fn with_damaged_notes(name: &str) -> World {
    let world = World::new(name);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.write("state.secrets", "no json");
    world
}

fn with_the_same_key_changed_twice(name: &str) -> World {
    let world = World::new(name);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let config = world.text("repo/heimr.toml");
    let holding = |login: &str, list: &str| {
        format!("{config}\n[defaults.\"dev.rec\"]\nlogin = {login}\nlist = [{list}]\n")
    };
    let commits = |text: &str, message: &str| {
        world.write("repo/heimr.toml", text);
        world.stages(&["add", "-A"]);
        world.stages(&["commit", "-q", "--no-verify", "-m", message]);
    };
    world.stages(&["config", "user.name", "Me"]);
    world.stages(&["config", "user.email", "me@example.com"]);
    commits(&holding("\"start\"", "\"start\""), "start");
    world.stages(&["init", "-q", "--bare", "../origin.git"]);
    world.stages(&["remote", "add", "origin", "../origin.git"]);
    world.stages(&["push", "-q", "-u", "origin", "HEAD"]);
    commits(&holding("\"plain-text-2\"", "\"there\""), "there");
    world.stages(&["push", "-q"]);
    world.stages(&["reset", "-q", "--hard", "HEAD~1"]);
    let here = format!("\"{FIRST}\"");
    commits(&holding(&here, &format!("\"a\", {here}")), "here");
    world
}

#[test]
fn a_conflict_never_prints_a_known_value() {
    let world = with_the_same_key_changed_twice("conflict");
    let (_, text) = world.piped(&["sync"]);
    assert!(!text.contains(FIRST), "{text}");
    for told in [
        "has \"plain-text-2\", this Mac's commit has \"(holds a secret, not shown)\"",
        "has [\"there\"], this Mac's commit has [\"a\", \"(holds a secret, not shown)\"]",
    ] {
        assert!(text.contains(told), "{told}: {text}");
    }
    world.write("state.secrets", "no json");
    let (_, text) = world.piped(&["sync"]);
    assert!(!text.contains(FIRST), "{text}");
    assert!(text.contains("dev.rec.login"), "{text}");
}

const WAY: &str = "`mv ~/state.secrets ~/state.secrets.damaged && heimr --repo repo --state state.json files refresh`";
const REFRESH: &str = "`heimr --repo repo --state state.json files refresh`";

#[test]
fn notes_that_were_only_put_aside_let_no_value_into_a_commit() {
    let world = with_damaged_notes("put-aside");
    world.stages(&["config", "user.name", "Me"]);
    world.stages(&["config", "user.email", "me@example.com"]);
    world.with_hook();
    std::fs::rename(
        world.0.join("state.secrets"),
        world.0.join("state.secrets.damaged"),
    )
    .unwrap();
    let netpass = "repo/files/home/.netpass";
    world.write(netpass, &format!("me {FIRST}\n"));
    let why = "heimr filled values into ~/.npmrc and has no notes about them any more";
    let (code, text) = world.piped(&["commit", "-m", "mine"]);
    let told = text.contains(why) && text.contains(REFRESH);
    assert!(code == 1 && told, "{code}: {text}");
    world.stages(&["add", "-A"]);
    world.commit_is_refused(why);
    world.write(NPMRC, &format!("{COPY}more=true\n"));
    world.stages(&["add", "-A"]);
    world.commit_is_refused(why);
    world.write(NPMRC, COPY);
    world.stages(&["add", "-A"]);
    let (code, text) = world.at_a_terminal(&["files", "refresh"]);
    assert_eq!(code, 0, "{text}");
    world.commit_is_refused("holds a value heimr knows for op://Private/npm/token");
    world.write(netpass, "me\n");
    world.stages(&["add", "-A"]);
    world.commits("without the value");
}

#[test]
fn missing_notes_stop_no_mac_that_has_no_filled_in_value() {
    for (name, copy, mac, applied) in [
        ("clone-without", COPY, None, false),
        (
            "clone-with-own",
            COPY,
            Some("color=false\ntoken=mine-4711\n"),
            false,
        ),
        ("clone-plain", "color=true\n", Some("color=false\n"), true),
    ] {
        let world = World::new(name);
        world.write("repo/heimr.toml", "[machine.Air]\n");
        world.write(NPMRC, "color=true\n");
        if applied {
            let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
            assert_eq!(code, 0, "{text}");
        }
        world.write("repo/heimr.toml", CONFIG);
        world.write(NPMRC, copy);
        if let Some(mac) = mac {
            world.write(".npmrc", mac);
        }
        world.with_hook();
        world.stages(&["add", "-A"]);
        if !applied {
            world.commits("start");
        }
        let (_, text) = world.piped(&["check", "--staged"]);
        assert!(!text.contains("no notes"), "{name}: {text}");
    }
}

#[test]
fn damaged_notes_of_another_project_name_it_and_the_whole_way() {
    let world = with_a_filled_in_value("two-projects", COPY, FIRST);
    world.stages(&["init", "-q", "../other"]);
    world.write("other/heimr.toml", CONFIG);
    std::fs::create_dir_all(world.0.join("other/files/home")).unwrap();
    world.write("other/files/home/.npmrc", COPY);
    let (code, text) = projects(&world, &["add", "other", "--name", "office"]);
    assert_eq!(code, 0, "{text}");
    let heimr = |args: &[&str]| {
        let mut command = world.with_world(Command::new(env!("CARGO_BIN_EXE_heimr")));
        let out = command.current_dir(&world.0).args(args).output().unwrap();
        let text = [out.stdout, out.stderr].concat();
        String::from_utf8_lossy(&text).into_owned()
    };
    heimr(&["--project", "office", "status", "files"]);
    let folder = "Library/Application Support/heimr";
    let held = std::fs::read_dir(world.0.join(folder)).unwrap().flatten();
    let mut held = held.map(|e| e.file_name().to_string_lossy().into_owned());
    let notes = held.find(|n| n.ends_with(".secrets")).unwrap();
    let notes = format!("{folder}/{notes}");
    world.write(&notes, "no json");
    world.write("repo/files/home/.netpass", &format!("me {FIRST}\n"));
    world.stages(&["add", "-A"]);
    let check = || heimr(&["--repo", "repo", "check", "--staged"]);
    let text = check();
    let way =
        format!("`mv ~/'{notes}' ~/'{notes}'.damaged && heimr --project office files refresh`");
    let named = text.contains("for the project office");
    assert!(named && text.contains(&way), "{way}: {text}");
    let aside = format!("{notes}.damaged");
    std::fs::rename(world.0.join(&notes), world.0.join(&aside)).unwrap();
    let text = check();
    let way = "`heimr --project office files refresh`";
    let named = text.contains("for the project office");
    assert!(named && text.contains(way), "{text}");
    heimr(&["--project", "office", "status", "files"]);
    let text = check();
    assert!(
        !text.contains("office") && text.contains("holds a value"),
        "{text}"
    );

    std::fs::remove_file(world.0.join(&notes)).unwrap();
    std::fs::remove_file(world.0.join(".npmrc")).unwrap();
    world.write("other/heimr.toml", "[machine.Air]\n");
    assert!(check().contains("office"));
    heimr(&["--project", "office", "files", "refresh"]);
    let text = check();
    assert!(!text.contains("office"), "{text}");
}

#[test]
fn damaged_notes_let_no_value_into_the_config() {
    let world = with_damaged_notes("damaged-config");
    let before = world.text("repo/heimr.toml");
    world.write(
        "Brewfile",
        &format!("cask \"iterm2\", args: {{ appdir: \"~/{FIRST}\" }}"),
    );
    let (code, text) = world.piped(&["import", "Brewfile", "--yes"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains(WAY), "{text}");
    assert_eq!(world.text("repo/heimr.toml"), before);

    let unsure =
        "dev.rec login may hold a secret, and heimr cannot tell right now, so it stays on this Mac";
    let shown = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    world.write("bin/defaults", DEFAULTS);
    let args = ["record", "--domain", "dev.rec", "--wait", "0"];
    let (_, text) = world.answering(&args, "all\n");
    assert!(shown(&text).contains(unsure), "{text}");
    let config = world.text("repo/heimr.toml");
    assert!(
        config.contains("size = 2") && !config.contains(FIRST),
        "{config}"
    );

    let tracked = format!("{before}\n[defaults.\"dev.rec\"]\nlogin = \"none\"\nsize = 1\n");
    world.write("repo/heimr.toml", &tracked);
    let args = ["capture", "defaults", "--all", "--yes"];
    let (_, text) = world.piped(&args);
    assert!(shown(&text).contains(unsure), "{text}");
    let config = world.text("repo/heimr.toml");
    assert!(
        config.contains("size = 2") && config.contains("login = \"none\""),
        "{config}"
    );
    let (_, text) = world.piped(&["check"]);
    assert!(text.contains(WAY), "{text}");
}

#[test]
fn damaged_notes_let_no_value_into_a_commit() {
    let world = with_damaged_notes("damaged-commit");
    world.write("repo/files/home/.netpass", &format!("me {FIRST}\n"));
    let (code, text) = world.piped(&["commit", "-m", "mine"]);
    assert_eq!(code, 1, "{text}");
    let why = "the staged files could not be checked for values of references: heimr notes in ~/state.secrets";
    assert!(text.contains(why) && text.contains(WAY), "{text}");
    world.stages(&["add", "-A"]);
    let (code, text) = world.piped(&["check", "--staged"]);
    assert!(code == 1 && text.contains(why), "{code}: {text}");
    world.with_hook();
    world.commit_is_refused(why);
    world.stages(&["rm", "-qf", "files/home/.netpass"]);

    world.stages(&["config", "user.name", "Me"]);
    world.stages(&["config", "user.email", "me@example.com"]);
    world.stages(&["init", "-q", "../base"]);
    base_with(&world, "");
    for args in [
        ["add", "repo", "--name", "office"].as_slice(),
        &["base", "office", "base"],
    ] {
        let (code, text) = projects(&world, args);
        assert_eq!(code, 0, "{text}");
    }
    let (code, text) = projects(&world, &["update-base", "--yes"]);
    assert_eq!(code, 1, "{text}");
    let why = "the base could not be checked for values of references: heimr notes in";
    assert!(text.contains(why), "{text}");
    assert!(!world.0.join("repo/base.toml").exists());
}

#[test]
fn recording_a_setting_leaves_a_token_out() {
    let world = World::new("record-token");
    world.write("value", TOKEN);
    world.write("bin/defaults", DEFAULTS);
    let args = ["record", "--domain", "dev.rec", "--wait", "0"];
    let (_, text) = world.answering(&args, "all\n");
    let why = "dev.rec login holds what looks like an npm token, so it stays on this Mac; if it is no secret, write it into heimr.toml by hand and end the line with # heimr: not a secret";
    let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(shown.contains(why), "{text}");
    let config = world.text("repo/heimr.toml");
    assert!(config.contains("size = 2"), "{config}\n{text}");
    assert_eq!(world.files_with(TOKEN), ["value"]);
}

const TOKEN: &str = "npm_abcdefghijklmnopqrstuvwxyz0123456789";
const NPMRC: &str = "repo/files/home/.npmrc";

#[test]
fn the_hook_reads_what_is_staged_and_every_way_it_names_works() {
    let world = World::new("hook");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.with_hook();
    world.write("value", TOKEN);
    let login = format!("//r/:_authToken={TOKEN}\n");
    world.write(".npmrc", &login);
    world.write(NPMRC, &login);
    world.stages(&["add", "-A"]);
    world.commit_is_refused("holds an npm token");

    let reference = "op://Private/npm/token";
    let add = ["files", "add", "~/.npmrc", "--secret", reference];
    let (code, text) = world.at_a_terminal(&add);
    assert_eq!(code, 0, "{text}");
    world.commit_is_refused("`git -C ~/repo add files/home/.npmrc` stages it as it is now");
    world.stages(&["add", "files/home/.npmrc"]);
    world.commit_is_refused("`git -C ~/repo add heimr.toml` stages the heimr.toml it goes with");
    world.stages(&["add", "heimr.toml"]);
    world.commits("npmrc");
    let (_, log) = world.git(&["log", "-p", "--all"]);
    assert!(
        log.contains("{{secret op://") && !log.contains(TOKEN),
        "{log}"
    );

    let key = "myToken = \"abcdefghijklmnopqrstuvw\"\n";
    let config = world.text("repo/heimr.toml");
    let more = format!("{config}\n[defaults.\"a.b\"]\n{key}");
    world.write("repo/heimr.toml", &more);
    world.stages(&["add", "heimr.toml"]);
    world.write("repo/heimr.toml", &config);
    world.commit_is_refused("staged heimr.toml:");
}

#[test]
fn a_filled_in_value_never_gets_into_a_commit() {
    let world = World::new("commit");
    world.write(
        NPMRC,
        "user=me\nproxy-pass={{secret op://Private/proxy/pw}}\n",
    );
    world.write("repo/heimr.toml", CONFIG);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.write("repo/files/home/.netpass", &world.text(".npmrc"));
    let (code, text) = world.piped(&["commit", "-m", "mine"]);
    assert_eq!(code, 1, "{text}");
    free_of_values(&text);
    let why = "staged files/home/.netpass holds a value heimr knows for op://Private/proxy/pw";
    assert!(text.contains(why), "{text}");
    world.with_hook();
    world.commit_is_refused(why);
    world.stages(&["rm", "-qf", "files/home/.netpass"]);

    let config = format!("{CONFIG}[defaults.\"a.b\"]\nx = \"{FIRST}\"");
    world.write("repo/heimr.toml", &format!("{config}\n"));
    world.stages(&["add", "-A"]);
    world.commit_is_refused("end the line with # heimr: not a secret");
    world.write(
        "repo/heimr.toml",
        &format!("{config} # heimr: not a secret\n"),
    );
    world.stages(&["add", "-A"]);
    world.commits("marked");
    let quoted = |inside: &str, after: &str| {
        let line = "[defaults.\"a.b\"]\nx = \"\"\"";
        let text = format!("{CONFIG}{line}\nuse {FIRST}{inside}\n\"\"\"{after}\n");
        world.write("repo/heimr.toml", &text);
        world.stages(&["add", "-A"]);
    };
    for inside in ["", " # heimr: not a secret"] {
        quoted(inside, "");
        world.commit_is_refused("write # heimr: not a secret after the closing \"\"\" if it is");
    }
    quoted("", " # heimr: not a secret");
    world.commits("marked after the quotes");
    let two = |first: &str| {
        let text = format!("{CONFIG}[defaults.\"a.b\"]\nx = {first}\"\"\"\nuse\n\"\"\"] ");
        let marked = format!("{text}# heimr: not a secret\n");
        world.write("repo/heimr.toml", &marked);
        world.stages(&["add", "-A"]);
    };
    two(&format!("[\"\"\"\nuse {FIRST}!\n\"\"\", "));
    world.commit_is_refused("write # heimr: not a secret after the closing \"\"\" if it is");
    two(&format!("[\"{FIRST}\", "));
    let alone = "write the value on a line of its own and end that line with # heimr: not a secret";
    world.commit_is_refused(alone);
    world.stages(&["commit", "-qnm", "by hand"]);
    world.write(
        "repo/heimr.toml",
        &format!("{}\n", world.text("repo/heimr.toml")),
    );
    world.stages(&["add", "-A"]);
    world.commits("a line that is there already");
    let copy = format!("user={FIRST}\nproxy-pass={{{{secret op://Private/proxy/pw}}}}\n");
    world.write(NPMRC, &copy);
    world.stages(&["add", "-A"]);
    world.commit_is_refused("staged files/home/.npmrc holds a value heimr knows for");
    world.stages(&["commit", "-qnm", "text next to the reference it equals"]);
    world.write("repo/notes", &format!("{FIRST}\n"));
    world.stages(&["add", "-A"]);
    world.commit_is_refused("or repeat the commit with --no-verify if it is no secret");
    world.stages(&["commit", "-qnm", "by hand"]);
    world.write("repo/notes", &format!("{FIRST}\nmore\n"));
    world.stages(&["add", "-A"]);
    world.commits("a line the last commit has already");

    world.stages(&["checkout", "-qb", "side", "HEAD~1"]);
    world.write("repo/theirs", &format!("{FIRST}\n"));
    world.stages(&["add", "-A"]);
    world.stages(&["commit", "-qnm", "theirs"]);
    world.stages(&["checkout", "-q", "-"]);
    world.stages(&["merge", "-q", "--no-ff", "--no-commit", "side"]);
    world.commits("a merge that brings what the other side has");
}

#[test]
fn the_hook_knows_the_values_of_a_state_file_named_on_the_command_line() {
    let world = with_a_filled_in_value("own state", COPY, FIRST);
    world.write("repo/notes", &format!("{FIRST}\n"));
    world.stages(&["add", "notes"]);
    let commit = || {
        let mut command = world.with_world(Command::new("git"));
        command
            .current_dir(world.0.join("repo"))
            .args(["-c", "user.name=Me", "-c", "user.email=me@example.com"])
            .args(["commit", "-qm", "x"]);
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), text)
    };
    let (done, text) = commit();
    let why = "staged notes holds a value heimr knows for op://Private/npm/token";
    assert!(!done && text.contains(why), "{text}");

    let hook = "repo/.git/hooks/pre-commit";
    world.write(hook, "#!/bin/sh\nexit 0\n");
    let (code, text) = world.piped(&["hook", "install"]);
    let line = text.split_once("add this line to it: ").unwrap().1;
    let state = world.0.join("state.json").display().to_string();
    assert!(
        code == 1 && line.contains(&format!("--state '{state}' check")),
        "{text}"
    );
    world.write(hook, &format!("#!/bin/sh\n{line}\n"));
    let (done, text) = commit();
    assert!(!done && text.contains(why), "{text}");
}

#[test]
fn a_filled_in_value_in_binary_data_stops_the_commit() {
    let world = with_a_filled_in_value("data", COPY, FIRST);
    let dump = format!("\u{1}user=me\npass={FIRST}\n");
    for data in [FIRST, &dump] {
        let data = heimr::values::encode(data.as_bytes());
        for line in [
            format!("x = {{ base64 = \"{data}\" }}"),
            format!("x = [1, {{ 'base64' = '{data}' }}]"),
        ] {
            let config = format!("{CONFIG}\n[defaults.\"a.b\"]\n{line}");
            world.write("repo/heimr.toml", &format!("{config}\n"));
            world.stages(&["add", "-A"]);
            let why = "staged heimr.toml holds a value heimr knows for op://Private/npm/token";
            world.commit_is_refused(why);
            world.write(
                "repo/heimr.toml",
                &format!("{config} # heimr: not a secret\n"),
            );
            world.stages(&["add", "-A"]);
            world.commits("marked");
        }
    }
    let other = heimr::values::encode(b"another-value-0815");
    let config = format!("{CONFIG}\n[defaults.\"a.b\"]\nx = {{ base64 = \"{other}\" }}\n");
    world.write("repo/heimr.toml", &config);
    world.stages(&["add", "-A"]);
    world.commits("data without the value");
}

fn projects(world: &World, args: &[&str]) -> (i32, String) {
    world.piped(&[&["projects"], args].concat())
}

fn base_with(world: &World, end: &str) {
    let text = format!("[defaults.\"a.b\"]\nx = \"{FIRST}\"{end}\n");
    world.write("base/base.toml", &text);
    world.stages(&["-C", "../base", "add", "base.toml"]);
    world.stages(&["-C", "../base", "commit", "-qm", "base"]);
}

fn the_base_brings_no_value(name: &str, config: &str) {
    let world = World::new(name);
    world.write(NPMRC, COPY);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("repo/heimr.toml", config);
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.stages(&["config", "user.name", "Me"]);
    world.stages(&["config", "user.email", "me@example.com"]);
    world.stages(&["init", "-q", "../base"]);
    base_with(&world, "");
    for args in [
        ["add", "repo", "--name", "office"].as_slice(),
        &["base", "office", "base"],
    ] {
        let (code, text) = projects(&world, args);
        assert_eq!(code, 0, "{text}");
    }
    let (_, before) = world.git(&["rev-parse", "HEAD"]);
    let (code, text) = projects(&world, &["update-base", "--yes"]);
    assert_eq!(code, 1, "{text}");
    let why = "office is left out: the base holds a value heimr knows for op://Private/npm/token";
    assert!(text.contains(why), "{text}");
    free_of_values(&text);
    assert_eq!(world.git(&["rev-parse", "HEAD"]).1, before);
    assert!(!world.0.join("repo/base.toml").exists());
    base_with(&world, " # heimr: not a secret");
    let (code, text) = projects(&world, &["update-base", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert!(world.text("repo/base.toml").contains(FIRST));
}

#[test]
fn the_base_brings_no_filled_in_value_into_a_project() {
    the_base_brings_no_value("base", CONFIG);
}

#[test]
fn the_base_reaches_a_project_that_does_not_load_for_this_mac() {
    let config = "[files]\nsecrets = [\".npmrc\"]\n\n[apps.ed]\nprocess = \"Ed\"\n\n[machine.Mini.apps.ed]\ndomain = \"com.ed\"\n";
    the_base_brings_no_value("base-elsewhere", config);
}

fn with_a_filled_in_value(name: &str, copy: &str, value: &str) -> World {
    let world = World::new(name);
    world.write(NPMRC, copy);
    world.write("value", value);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.with_hook();
    world.stages(&["add", "-A"]);
    world.commits("start");
    world
}

#[test]
fn a_value_beside_its_own_reference_stops_the_commit() {
    let copy = "color=true\npass={{secret op://first-value-4711/login/pw}}\n";
    let world = with_a_filled_in_value("beside", copy, FIRST);
    world.write(NPMRC, &format!("{copy}[dump]\npass={FIRST}\n"));
    world.stages(&["add", "-A"]);
    let (done, text) = world.git(&["commit", "-qm", "leak"]);
    assert!(
        !done && text.contains("staged files/home/.npmrc holds a value heimr knows for"),
        "{text}"
    );
    world.write(NPMRC, &format!("{copy}[dump]\n"));
    world.stages(&["add", "-A"]);
    world.commits("without the value");

    let short = with_a_filled_in_value("short", COPY, "root");
    short.write(NPMRC, &format!("{COPY}# not for chroot\n"));
    short.stages(&["add", "-A"]);
    short.commits("a short value inside another word");
    short.write(NPMRC, &format!("{COPY}user=root\n"));
    short.stages(&["add", "-A"]);
    short.commit_is_refused("staged files/home/.npmrc holds a value heimr knows for");
    let free = format!("{CONFIG}not_secret = [\"op://Private/npm/token\"]\n");
    short.write("repo/heimr.toml", &free);
    short.stages(&["add", "-A"]);
    short.commits("a short value listed as no secret");
    for (name, value) in [("mixed", "Zx9-pas"), ("umlaut", "Z\u{fc}9-p\u{e4}s")] {
        let world = with_a_filled_in_value(name, COPY, value);
        world.write(NPMRC, &format!("{COPY}# x{value} {value}x\n"));
        world.stages(&["add", "-A"]);
        world.commits("parts of longer words");
        world.write(NPMRC, &format!("{COPY}password={value};\n"));
        world.stages(&["add", "-A"]);
        world.commit_is_refused("staged files/home/.npmrc holds a value heimr knows for");
    }
}

#[test]
fn lines_the_last_commit_holds_elsewhere_stop_nothing() {
    let world = with_a_filled_in_value("moved", COPY, FIRST);
    std::fs::create_dir_all(world.0.join("repo/files/machines/Air")).unwrap();
    let shared = "repo/files/home/.gitcfg";
    let line = format!("name={FIRST}\r\n");
    std::fs::write(
        world.0.join(shared),
        [b"\xe4 = 1\r\n", line.as_bytes()].concat(),
    )
    .unwrap();
    world.stages(&["add", "-A"]);
    world.commit_is_refused("staged files/home/.gitcfg holds");
    world.stages(&["commit", "-qnm", "known"]);

    let own = "repo/files/machines/Air/.gitcfg";
    std::fs::copy(world.0.join(shared), world.0.join(own)).unwrap();
    world.stages(&["add", "-A"]);
    world.commits("a copy for one Mac");
    world.stages(&["mv", "files/home/.gitcfg", "files/home/.gitcfg2"]);
    world.write("repo/files/home/.gitcfg2", &format!("{line}size=2\r\n"));
    world.stages(&["add", "-A"]);
    world.commits("renamed and edited");
    for more in ["x", " "] {
        world.write(own, &format!("{line}name={FIRST}{more}\r\n"));
        world.stages(&["add", "-A"]);
        world.commit_is_refused("staged files/machines/Air/.gitcfg holds");
    }
}

#[test]
fn the_generated_catalog_repeats_no_alarm() {
    let world = with_a_filled_in_value("catalog", COPY, FIRST);
    let config = |line: &str| {
        format!("[settings]\ncatalog = \"docs/catalog.md\"\n\n{CONFIG}\n[defaults.\"a.b\"]\n{line}")
    };
    for (key, value) in [("user.name", "Me"), ("user.email", "me@example.com")] {
        world.stages(&["config", key, value]);
    }
    let marked = config(&format!("x = \"{FIRST}\" # heimr: not a secret\n"));
    world.write("repo/heimr.toml", &marked);
    let (code, text) = world.piped(&["commit", "-m", "marked"]);
    assert_eq!(code, 0, "{text}");
    let catalog = world.text("repo/docs/catalog.md");
    assert!(catalog.contains(FIRST), "{catalog}");

    world.write("repo/docs/catalog.md", &format!("{catalog}{FIRST}\n"));
    world.stages(&["add", "-A"]);
    world.commit_is_refused("staged docs/catalog.md holds a value");

    world.write("repo/heimr.toml", &marked.replace("x =", "y ="));
    let (code, text) = world.piped(&["docs"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "docs"]);
    world.commit_is_refused("staged docs/catalog.md holds a value");
    world.stages(&["add", "-A"]);
    world.commits("with the heimr.toml it comes from");
}

fn with_a_catalog(name: &str, value: &str) -> (World, String) {
    let world = with_a_filled_in_value(name, COPY, value);
    let config = format!("[settings]\ncatalog = \"docs/catalog.md\"\n\n{CONFIG}");
    world.write("repo/heimr.toml", &config);
    let (code, text) = world.piped(&["docs"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commits("with a catalog");
    (world, config)
}

#[test]
fn an_escaped_value_is_found_in_the_config_and_stays_out_of_the_catalog() {
    let (world, config) = with_a_catalog("escaped", "pa\"ss|word\\-12");
    let line = "\n[defaults.\"a.b\"]\nx = \"pa\\\"ss|word\\\\-12\"";
    world.write("repo/heimr.toml", &format!("{config}{line}\n"));
    let (code, text) = world.piped(&["commit", "-m", "x"]);
    assert!(
        code == 1 && text.contains("staged heimr.toml holds a value heimr knows for"),
        "{text}"
    );
    assert!(!text.contains("staged docs/catalog.md"), "{text}");
    world.write(
        "repo/heimr.toml",
        &format!("{config}{line} # heimr: not a secret\n"),
    );
    world.stages(&["add", "-A"]);
    world.commits("marked");

    let (world, config) = with_a_catalog("folded", FIRST);
    let folded = "\n[defaults.\"a.b\"]\nx = \"\"\"first-\\\n  value-4711\"\"\"\n";
    world.write("repo/heimr.toml", &format!("{config}{folded}"));
    let (code, text) = world.piped(&["docs"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commit_is_refused("staged docs/catalog.md holds a value heimr knows for");
}

#[test]
fn a_catalog_line_from_an_unstaged_source_stops_the_commit() {
    let (world, config) = with_a_catalog("sources", FIRST);
    let config = format!("{config}\n[tap]\nname = \"me/own\"\n");
    world.write("repo/heimr.toml", &config);
    std::fs::create_dir_all(world.0.join("repo/Casks")).unwrap();
    let cask = |url: &str| {
        let text = format!("cask \"nova\" do\n  version \"1\"\n  sha256 :no_check\n  url \"{url}\"\n  name \"Nova\"\n  homepage \"https://example.com\"\n  app \"Nova.app\"\nend\n");
        world.write("repo/Casks/nova.rb", &text);
        let (code, text) = world.piped(&["docs"]);
        assert_eq!(code, 0, "{text}");
    };
    cask("https://dl.example.com/x.zip");
    world.stages(&["add", "-A"]);
    world.commits("a cask");
    cask(&format!("https://dl.example.com/x.zip?key={FIRST}"));
    assert!(world.text("repo/docs/catalog.md").contains(FIRST));
    world.stages(&["add", "docs"]);
    world.commit_is_refused("heimr writes this file, so take the value out where it comes from");
    let marked = format!("{config}\n[defaults.\"a.b\"]\nx = \"{FIRST}\" # heimr: not a secret\n");
    world.write("repo/heimr.toml", &marked);
    world.commit_is_refused("`git -C ~/repo add heimr.toml` stages the heimr.toml it goes with");

    cask("https://dl.example.com/x.zip");
    let (code, text) = world.piped(&["docs"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["rm", "-q", "--cached", "heimr.toml"]);
    world.stages(&["commit", "-qnm", "no config"]);
    world.stages(&["add", "docs"]);
    world.commit_is_refused("`git -C ~/repo add heimr.toml` stages the heimr.toml it goes with");
    world.stages(&["add", "heimr.toml"]);
    world.commits("with its source");
}

#[test]
fn the_advice_works_for_a_commit_of_named_paths() {
    let world = World::new("named");
    world.with_hook();
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.write(NPMRC, "color=true\n");
    world.stages(&["add", "-A"]);
    world.commits("no list");
    world.write("repo/heimr.toml", CONFIG);
    world.write(NPMRC, COPY);
    let only = ["commit", "-qm", "x", "files/home/.npmrc"];
    let (done, text) = world.git(&only);
    let what = "holds references, and the staged heimr.toml does not list it under files.secrets";
    assert!(!done && text.contains(what), "{text}");
    assert!(!text.contains("token"), "{text}");
    let way = "`git -C ~/repo commit files/home/.npmrc heimr.toml` commits it with";
    assert!(text.contains(way), "{text}");
    world.stages(&[&only[..], &["heimr.toml"]].concat());

    world.write("value", FIRST);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.write("repo/notes", &format!("{FIRST}\n"));
    world.stages(&["add", "-N", "notes"]);
    let (done, text) = world.git(&["commit", "-qm", "x", "notes"]);
    let way = "or repeat the commit with --no-verify if it is no secret";
    assert!(!done && text.contains(way), "{text}");
    world.stages(&["commit", "-qm", "x", "--no-verify", "notes"]);

    world.write("repo/notes", &format!("{FIRST}\nagain={FIRST}\n"));
    let (done, text) = world.git(&["commit", "-qam", "x"]);
    assert!(!done && text.contains(way), "{text}");
    assert!(!text.contains("commit --no-verify"), "{text}");
    world.stages(&["commit", "-qam", "x", "--no-verify"]);
    world.write("repo/files/home/.a", &format!("a={FIRST}\n"));
    let (code, text) = world.piped(&["commit", "-m", "x"]);
    let way = "commit with `git -C ~/repo commit --no-verify` if it is no secret";
    assert!(code == 1 && text.contains(way), "{text}");
}

#[test]
fn a_repository_named_by_relative_paths_is_checked() {
    let world = World::new("relative");
    let top = world.0.join("repo");
    std::fs::create_dir_all(top.join("cfg/files/home")).unwrap();
    std::fs::rename(top.join("heimr.toml"), top.join("cfg/heimr.toml")).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heimr"), world.0.join("bin/heimr")).unwrap();
    let installed = world
        .heimr(&["hook", "install"])
        .args(["--repo", "repo/cfg"])
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    world.write("repo/cfg/heimr.toml", "[machine.Air]\n");
    world.stages(&["add", "-A"]);
    world.commits("start");
    let file = "repo/cfg/files/home/t";
    world.write(file, &format!("x={TOKEN}\n"));
    let sides = [
        (".", vec!["--git-dir=.git", "--work-tree=."]),
        ("..", vec!["--git-dir=repo/.git", "--work-tree=repo"]),
        ("cfg", vec!["--git-dir=../.git", "--work-tree=.."]),
    ];
    for index in [None, Some("other.index")] {
        let mut stage = world.with_world(Command::new("git"));
        stage
            .current_dir(&top)
            .envs(index.map(|i| ("GIT_INDEX_FILE", i)));
        world.write(file, &format!("x={TOKEN}\n"));
        assert!(stage.args(["add", "cfg"]).status().unwrap().success());
        world.write(file, "x=1\n");
        for (from, named) in &sides {
            let mut commit = world.with_world(Command::new("git"));
            commit.current_dir(top.join(from));
            commit.envs(index.map(|i| ("GIT_INDEX_FILE", i)));
            commit.env("HEIMR_STATE", world.0.join("state.json"));
            commit.args(["-c", "user.name=Me", "-c", "user.email=me@example.com"]);
            let out = commit
                .args(named)
                .args(["commit", "-qm", "x"])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stderr).into_owned();
            let refused = !out.status.success() && text.contains("staged files/home/t holds");
            assert!(refused, "{index:?} {from}: {text}");
        }
    }
}

#[test]
fn a_staged_config_git_does_not_give_out_stops_the_check() {
    let world = World::new("unmerged");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.stages(&["checkout", "-qb", "side"]);
    world.write("repo/heimr.toml", "[machine.Air]\n# side\n");
    world.stages(&["commit", "-qam", "side"]);
    world.stages(&["checkout", "-q", "-"]);
    world.write("repo/heimr.toml", "[machine.Air]\n# main\n");
    world.stages(&["commit", "-qam", "main"]);
    assert!(!world.git(&["merge", "side"]).0);
    world.write("repo/heimr.toml", "[machine.Air]\n");
    let (code, text) = world.piped(&["check", "--staged"]);
    let why = "the staged files could not be checked: Git does not give out the staged heimr.toml";
    assert!(code == 1 && text.contains(why), "{text}");
    world.stages(&["rm", "-q", "--cached", "heimr.toml"]);
    let (code, text) = world.piped(&["check", "--staged"]);
    assert_eq!(code, 0, "{text}");
}

#[test]
fn the_hook_copes_with_every_kind_of_staged_change() {
    let world = World::new("kinds");
    let top = world.0.join("repo");
    std::fs::rename(top.join("heimr.toml"), world.0.join("heimr.toml")).unwrap();
    std::fs::remove_dir_all(top.join("files")).unwrap();
    std::fs::create_dir_all(top.join("my mac/files/home/Ä b")).unwrap();
    std::fs::rename(world.0.join("heimr.toml"), top.join("my mac/heimr.toml")).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heimr"), world.0.join("bin/heimr")).unwrap();
    let sub = "repo/my mac";
    let state = world.0.join("state.json");
    let heimr = |args: &[&str]| {
        let mut command = world.with_world(Command::new(env!("CARGO_BIN_EXE_heimr")));
        command
            .current_dir(&world.0)
            .args(["--repo", sub, "--state", state.to_str().unwrap()])
            .args(args);
        let out = command.output().unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.code(), String::from_utf8(text).unwrap())
    };
    let (code, text) = heimr(&["hook", "install"]);
    assert_eq!(code, Some(0), "{text}");
    let file = |name: &str| format!("{sub}/files/home/{name}");
    world.write(&format!("{sub}/heimr.toml"), "[machine.Air]\n");
    let token = format!("x={TOKEN}\n");

    world.write(&file("Ä b/c"), &token);
    world.stages(&["add", "-A"]);
    world.write(&file("Ä b/c"), "x=1\n");
    world.commit_is_refused("`git -C ~/'repo/my mac' add 'files/home/Ä b/c'`");
    let (done, text) = world.git(&["commit", "-qam", "all"]);
    assert!(done, "{text}");

    world.stages(&["mv", "my mac/files/home/Ä b/c", "my mac/files/home/d"]);
    world.commits("renamed");
    world.write(&file("d"), &token);
    world.stages(&["add", "-A"]);
    std::fs::remove_file(world.0.join(file("d"))).unwrap();
    world.commit_is_refused("staged files/home/d holds");
    world.stages(&["add", "-A"]);
    world.commits("deleted");

    let other = world.0.join("other").display().to_string();
    world.stages(&["init", "-q", &other]);
    world.stages(&["-C", "../other", "commit", "-q", "--allow-empty", "-m", "x"]);
    world.stages(&["submodule", "add", "-q", &other, "my mac/files/part"]);
    std::fs::create_dir_all(top.join("my mac/files/home")).unwrap();
    std::os::unix::fs::symlink("nowhere", world.0.join(file("link"))).unwrap();
    world.stages(&["add", "-A"]);
    world.commits("a submodule and a link");

    world.stages(&["checkout", "-qb", "side"]);
    world.write(&file("both"), "side\n");
    world.write(&file("theirs"), "side\n");
    world.stages(&["add", "-A"]);
    world.commits("side");
    world.stages(&["checkout", "-q", "-"]);
    world.write(&file("both"), "main\n");
    world.stages(&["add", "-A"]);
    world.commits("main");
    assert!(!world.git(&["merge", "side"]).0);
    let (code, text) = heimr(&["check", "--staged"]);
    assert_eq!(code, Some(0), "with a conflict still open: {text}");
    world.write(&file("both"), &token);
    world.stages(&["add", "-A"]);
    world.write(&file("both"), "x\n");
    world.commit_is_refused("staged files/home/both holds");
    world.stages(&["add", "-A"]);
    world.commits("merged");
}

#[test]
fn a_file_git_encrypts_is_not_judged_by_its_encrypted_text() {
    let world = World::new("filter");
    world.with_hook();
    world.write(NPMRC, COPY);
    world.write("repo/.gitattributes", "files/home/.npmrc filter=swap\n");
    world.stages(&["config", "filter.swap.clean", "tr 'a-z{}' 'b-za()'"]);
    world.stages(&["config", "filter.swap.smudge", "tr 'b-za()' 'a-z{}'"]);
    world.stages(&["add", "-A"]);
    let (_, stored) = world.git(&["show", ":files/home/.npmrc"]);
    assert!(!stored.contains("{{secret"), "{stored}");
    world.commits("encrypted");
}

#[test]
fn a_link_that_became_a_file_is_read_by_the_hook() {
    let world = World::new("typechange");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.write("repo/files/home/npmrc", "color=true\n");
    std::os::unix::fs::symlink("npmrc", world.0.join(NPMRC)).unwrap();
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.with_hook();
    std::fs::remove_file(world.0.join(NPMRC)).unwrap();
    world.write(NPMRC, &format!("//r/:_authToken={TOKEN}\n"));
    world.stages(&["add", "-A"]);
    world.write(NPMRC, "color=true\n");
    world.commit_is_refused("holds an npm token");
}

#[test]
fn a_filter_of_git_that_leaves_a_token_readable_excuses_nothing() {
    let world = World::new("open-filter");
    world.with_hook();
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.write("repo/.gitattributes", "files/home/.toolrc filter=same\n");
    world.stages(&["config", "filter.same.clean", "cat"]);
    world.write("repo/files/home/.toolrc", &format!("key={TOKEN}\n"));
    world.stages(&["add", "-A"]);
    world.write("repo/files/home/.toolrc", "key=\n");
    world.commit_is_refused("staged files/home/.toolrc");
}

#[test]
fn a_filter_of_git_excuses_no_token_in_a_binary_plist() {
    let world = World::new("plist-filter");
    let config = "[machine.Air]\n\n[defaults_whole]\n\"dev.a\" = \"files/a.plist\"\n";
    world.write("repo/heimr.toml", config);
    world.write("repo/.gitattributes", "*.plist filter=same\n");
    world.stages(&["config", "filter.same.clean", "cat"]);
    let mut domain = plist::Dictionary::new();
    domain.insert("login".into(), format!("für {TOKEN}").into());
    let mut bytes = Vec::new();
    let domain = plist::Value::Dictionary(domain);
    domain.to_writer_binary(&mut bytes).unwrap();
    world.write("repo/files/a.plist", "");
    let file = world.0.join("repo/files/a.plist");
    std::fs::write(&file, bytes).unwrap();
    world.stages(&["add", "-A"]);
    let empty = plist::Value::Dictionary(Default::default());
    empty.to_file_xml(&file).unwrap();
    let (code, text) = world.piped(&["check", "--staged"]);
    let why = "staged files/a.plist holds what looks like an npm token";
    assert!(code == 1 && text.contains(why), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
}

#[test]
fn a_tag_named_like_an_open_merge_lets_no_token_through() {
    let world = World::new("merge-tag");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.stages(&["checkout", "-qb", "side"]);
    world.write("repo/files/home/.toolrc", &format!("key={TOKEN}\n"));
    world.stages(&["add", "-A"]);
    world.commits("side");
    world.stages(&["tag", "MERGE_HEAD"]);
    world.stages(&["reset", "-q", "--soft", "HEAD~1"]);
    world.write("repo/files/home/.toolrc", "key=\n");
    let (code, text) = world.piped(&["check", "--staged"]);
    let why = "staged files/home/.toolrc holds";
    assert!(code == 1 && text.contains(why), "{text}");
}

#[test]
fn a_staged_content_git_lost_stops_the_check() {
    let world = World::new("lost-content");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.write("repo/files/home/.toolrc", &format!("key={TOKEN}\n"));
    world.stages(&["add", "-A"]);
    world.write("repo/files/home/.toolrc", "key=\n");
    let (_, sum) = world.git(&["rev-parse", ":files/home/.toolrc"]);
    let (folder, name) = sum.trim().split_at(2);
    let objects = world.0.join("repo/.git/objects");
    std::fs::remove_file(objects.join(folder).join(name)).unwrap();
    let (code, text) = world.piped(&["check", "--staged"]);
    let why = "the staged files could not be checked: Git did not give out the staged content";
    assert!(code == 1 && text.contains(why), "{text}");
}

#[test]
fn a_mark_for_the_config_excuses_no_value_in_another_file() {
    let world = with_a_filled_in_value("mark", COPY, FIRST);
    let line = format!("{FIRST} # heimr: not a secret\n");
    world.write("repo/notes", &line);
    world.stages(&["add", "-A"]);
    world.commit_is_refused("staged notes holds a value heimr knows for");
}

#[test]
fn a_token_that_moved_to_another_file_never_gets_into_a_commit() {
    let world = World::new("moved-token");
    world.write(NPMRC, COPY);
    world.write("repo/files/home/.zshrc", "a=1\n");
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.with_hook();
    let line = format!("a=1\nexport NPM_TOKEN={FIRST}\n");
    world.write(".zshrc", &line);
    world.write(".npmrc", "color=true\n//reg/:_authToken=${NPM_TOKEN}\n");
    let (_, text) = world.piped(&["status", "files"]);
    free_of_values(&text);
    let (code, text) = world.at_a_terminal(&["capture", "files", "--yes"]);
    assert_eq!(code, 1, "{text}");
    free_of_values(&text);
    let (_, text) = world.at_a_terminal(&["diff", "files"]);
    free_of_values(&text);
    assert_eq!(world.files_with(FIRST), [".zshrc", "value"]);
    world.write("repo/files/home/.zshrc", &line);
    world.stages(&["add", "-A"]);
    world.commit_is_refused(
        "op://Private/npm/token in files.not_secret in heimr.toml lets it pass for good",
    );
    let free = format!("{CONFIG}not_secret = [\"op://Private/npm/token\"]\n");
    world.write("repo/heimr.toml", &free);
    world.stages(&["add", "-A"]);
    world.commits("listed as no secret");
}

#[test]
fn a_token_replaced_by_a_command_can_be_committed_and_stays_known() {
    let world = with_a_filled_in_value("command", COPY, FIRST);
    let line = "//reg/:_authToken=$(op read op://Private/npm/token)";
    world.write(".npmrc", &format!("color=true\n{line}\n"));
    let (_, text) = world.piped(&["status", "files"]);
    assert!(text.contains("capture"), "{text}");
    world.write("repo/heimr.toml", "[machine.Air]\n");
    let (code, text) = world.at_a_terminal(&["files", "add", "~/.npmrc", "--plain"]);
    assert_eq!(code, 0, "{text}");
    world.stages(&["add", "-A"]);
    world.commits("the command in place of the token");
    world.write(".bashrc", &format!("export T={FIRST}\n"));
    let (code, text) = world.at_a_terminal(&["files", "add", "~/.bashrc"]);
    assert_eq!(code, 1, "{text}");
}

#[test]
fn a_person_decides_about_new_lines_in_a_file_with_a_reference() {
    let world = World::new("question");
    world.write("repo/heimr.toml", &CONFIG.replace(".npmrc", ".toolrc"));
    let copy = "color=true\npassword={{secret op://Private/npm/token}}\n";
    world.write("repo/files/home/.toolrc", copy);
    let (code, text) = world.at_a_terminal(&["apply", "files", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let line = "password=winter # b";
    let edited = format!("{}{line}\n", world.text(".toolrc"));
    world.write(".toolrc", &edited);
    let stored = || world.text("repo/files/home/.toolrc");
    let capture = ["capture", "files", "~/.toolrc"];
    let asked = "Store this line as it is? y yes, n no";
    let shown = format!("  3  {line}");

    let (code, text) = world.piped(&capture);
    assert_eq!(code, 2, "{text}");
    let (code, text) = world.piped(&["capture", "files", "--yes", "--allow-text"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("only for a person at a terminal"), "{text}");
    let (code, text) = world.at_a_terminal(&["capture", "files", "--yes"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("the same command with"), "{text}");
    assert!(
        text.contains("`--allow-text`") && !text.contains(asked),
        "{text}"
    );
    free_of_values(&text);

    for answer in ["n\n", "\n", "\u{4}"] {
        let (code, text) = world.answering(&capture, answer);
        assert_eq!(code, 1, "{answer:?}: {text}");
        assert_eq!(text.matches(asked).count(), 1, "{text}");
        assert!(text.contains(&shown), "{text}");
        assert!(text.contains("--secret <reference>"), "{text}");
        assert_eq!(stored(), copy);
        free_of_values(&text);
    }
    let (code, text) = world.answering(&capture, "y\n");
    assert_eq!(code, 0, "{text}");
    assert_eq!(text.matches(asked).count(), 1, "{text}");
    assert_eq!(stored(), format!("{copy}{line}\n"));
    free_of_values(&text);

    world.write("repo/files/home/.toolrc", copy);
    let (code, text) = world.at_a_terminal(&["capture", "files", "--all", "--yes", "--allow-text"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(stored(), format!("{copy}{line}\n"));
    let (_, text) = world.piped(&["status", "files"]);
    assert!(text.contains("in sync on Air (1 entry)"), "{text}");
}

fn with_a_name(name: &str, value: &str) -> World {
    let world = with_a_filled_in_value(name, COPY, value);
    for (key, value) in [("user.name", "Me"), ("user.email", "me@example.com")] {
        world.stages(&["config", key, value]);
    }
    world
}

const ELSEWHERE: &str = "[machine.Air]\n\n[files]\ndir = \"dots/home\"\nsecrets = [\".npmrc\"]\n";

#[test]
fn a_refused_file_that_was_taken_back_is_not_in_the_next_commit() {
    for (n, old) in [None, Some("old=1\n")].into_iter().enumerate() {
        let world = with_a_name(&format!("taken-back-{n}"), "root");
        let copy = "repo/dots/home/.npmrc";
        std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
        if let Some(old) = old {
            world.write(copy, old);
            world.stages(&["add", "-A"]);
            world.commits("old");
        }
        world.write("repo/README.md", "mine\n");
        world.stages(&["add", "README.md"]);
        world.write("repo/heimr.toml", ELSEWHERE);
        world.write(copy, &format!("{COPY}user=root\n"));
        for _ in 0..2 {
            let (code, text) = world.piped(&["commit"]);
            let why = "staged dots/home/.npmrc holds a value heimr knows for";
            assert!(code == 1 && text.contains(why), "{text}");
        }
        match old {
            Some(old) => world.write(copy, old),
            None => std::fs::remove_file(world.0.join(copy)).unwrap(),
        }
        world.write("repo/heimr.toml", CONFIG);
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 0, "{text}");
        let said = "staged before this run and part of the commit as well: README.md\n";
        assert!(text.contains(said), "{text}");
        let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
        assert_eq!(held, "README.md\n");
        assert_eq!(world.git(&["status", "--porcelain"]).1, "");
    }
}

#[test]
fn a_refused_file_committed_by_hand_stays_in_the_next_commit() {
    let world = with_a_name("by-hand", "root");
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.write("repo/heimr.toml", ELSEWHERE);
    world.write("repo/dots/home/.npmrc", &format!("{COPY}user=root\n"));
    let (code, text) = world.piped(&["commit"]);
    assert!(code == 1 && text.contains("commit --no-verify`"), "{text}");
    world.stages(&["commit", "--no-verify", "-qm", "by hand"]);
    assert_eq!(world.git(&["status", "--porcelain"]).1, "");
    world.write("repo/heimr.toml", CONFIG);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(held, "heimr.toml\n");
    assert_eq!(world.git(&["status", "--porcelain"]).1, "");
}

#[test]
fn a_refused_file_staged_again_by_hand_is_part_of_the_next_commit() {
    let world = with_a_name("staged-again", "root");
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.write("repo/heimr.toml", ELSEWHERE);
    world.write("repo/dots/home/.npmrc", &format!("{COPY}user=root\n"));
    assert_eq!(world.piped(&["commit"]).0, 1);
    world.write("repo/heimr.toml", CONFIG);
    world.write("repo/dots/home/.npmrc", "fixed=1\n");
    world.stages(&["add", "dots/home/.npmrc"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    let (_, held) = world.git(&["show", "HEAD:dots/home/.npmrc"]);
    assert_eq!(held, "fixed=1\n");
}

fn refused_elsewhere(world: &World) {
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.write("repo/heimr.toml", ELSEWHERE);
    world.write("repo/dots/home/.npmrc", &format!("{COPY}user=root\n"));
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    std::fs::remove_file(world.0.join("repo/dots/home/.npmrc")).unwrap();
    world.write("repo/heimr.toml", CONFIG);
}

const TAKEN_BACK: &str =
    "heimr had staged dots/home/.npmrc for a commit that did not go through and took it back out";

#[test]
fn a_refused_file_stays_out_when_git_cannot_take_it_back_at_first() {
    let world = with_a_name("locked-index", "root");
    refused_elsewhere(&world);
    let head = world.git(&["rev-parse", "HEAD"]).1;
    let lock = world.0.join("repo/.git/index.lock");
    for _ in 0..2 {
        std::fs::write(&lock, "").unwrap();
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("nothing was committed"), "{text}");
        assert!(text.contains("index.lock"), "{text}");
    }
    std::fs::remove_file(&lock).unwrap();
    world.write("repo/heimr.toml", &format!("{CONFIG}\n"));
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(TAKEN_BACK), "{text}");
    assert_ne!(world.git(&["rev-parse", "HEAD"]).1, head);
    let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(held, "heimr.toml\n");
}

#[test]
fn a_refused_file_stays_out_when_git_has_forgotten_what_was_staged_before() {
    let world = with_a_name("forgotten-tree", "root");
    world.write("repo/README.md", "mine\n");
    world.stages(&["add", "README.md"]);
    refused_elsewhere(&world);
    world.stages(&["gc", "--quiet", "--prune=now"]);
    let head = world.git(&["rev-parse", "HEAD"]).1;
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    assert_eq!(world.git(&["rev-parse", "HEAD"]).1, head);
    assert!(!text.contains("README.md"), "{text}");
    goes_the_named_way(&world, &text);
    assert_eq!(
        world.git(&["diff", "--cached", "--name-only"]).1,
        "README.md\n"
    );
    world.write("repo/heimr.toml", CONFIG);
    world.stages(&["reset", "-q"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(world.git(&["rev-parse", "HEAD"]).1, head);
    world.write("repo/heimr.toml", &format!("{CONFIG}\n"));
    world.stages(&["add", "heimr.toml"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
}

const STOPS_IN_THE_HOOK: &str =
    "#!/bin/sh\nkill -9 $(/bin/ps -o ppid= -p $PPID)\nsleep 1\nexit 1\n";

const STOPS_AFTER_ADD: &str =
    "#!/bin/sh\n/usr/bin/git \"$@\"\ndone=$?\n[ \"$3\" = add ] && kill -9 $PPID\nexit $done\n";

#[test]
fn what_a_stopped_commit_had_staged_is_not_in_the_next_one() {
    for (n, (place, script)) in [
        ("repo/.git/hooks/pre-commit", STOPS_IN_THE_HOOK),
        ("bin/git", STOPS_AFTER_ADD),
    ]
    .into_iter()
    .enumerate()
    {
        let world = with_a_name(&format!("stopped-{n}"), "root");
        for folder in ["repo/.git/hooks", "repo/dots/home"] {
            std::fs::create_dir_all(world.0.join(folder)).unwrap();
        }
        world.write("repo/heimr.toml", ELSEWHERE);
        world.write("repo/dots/home/.npmrc", COPY);
        world.write(place, script);
        let exec = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(world.0.join(place), exec).unwrap();
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, -1, "{place}: {text}");
        std::thread::sleep(std::time::Duration::from_millis(1500));
        std::fs::remove_file(world.0.join(place)).unwrap();
        let staged = world.git(&["diff", "--cached", "--name-only"]).1;
        assert!(staged.contains("dots/home/.npmrc\n"), "{place}: {staged}");
        std::fs::remove_file(world.0.join("repo/dots/home/.npmrc")).unwrap();
        world.write("repo/heimr.toml", &format!("{CONFIG}\n"));
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 0, "{place}: {text}");
        assert!(text.contains(TAKEN_BACK), "{place}: {text}");
        let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
        assert_eq!(held, "heimr.toml\n", "{place}");
        world.write("repo/README.md", "mine\n");
        world.stages(&["add", "README.md"]);
        next_commit_holds(&world, "README.md\n");
    }
}

fn next_commit_holds(world: &World, expected: &str) {
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("did not go through"), "{text}");
    let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(held, expected);
}

#[test]
fn a_file_staged_after_a_commit_that_a_hook_refused_goes_into_the_next_one() {
    let world = with_a_name("hook-refuses", "root");
    let hook = "repo/.git/hooks/pre-commit";
    std::fs::create_dir_all(world.0.join("repo/.git/hooks")).unwrap();
    world.write(hook, "#!/bin/sh\nexit 1\n");
    let exec = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(world.0.join(hook), exec).unwrap();
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.write("repo/heimr.toml", ELSEWHERE);
    world.write("repo/dots/home/.npmrc", COPY);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    std::fs::remove_file(world.0.join(hook)).unwrap();
    world.write("repo/heimr.toml", CONFIG);
    world.stages(&["add", "dots/home/.npmrc"]);
    next_commit_holds(&world, "dots/home/.npmrc\n");
}

#[test]
fn a_file_staged_after_git_add_failed_goes_into_the_next_commit() {
    let world = with_a_name("add-failed", "root");
    let nested = world.0.join("repo/files/home/.nested");
    std::fs::create_dir_all(&nested).unwrap();
    world.stages(&["init", "-q", "files/home/.nested"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    std::fs::remove_dir_all(&nested).unwrap();
    world.write("repo/README.md", "mine\n");
    world.stages(&["add", "README.md"]);
    next_commit_holds(&world, "README.md\n");
}

fn goes_the_named_way(world: &World, text: &str) {
    let mut ways = text.split('`').skip(1).step_by(2);
    let way = ways.find(|way| way.contains(" -- "));
    let way = way.unwrap_or_else(|| panic!("{text}"));
    let mine = format!("{CONFIG}\n");
    world.write("repo/heimr.toml", &mine);
    let mut run = world.with_world(Command::new("/bin/sh"));
    let done = run.current_dir(&world.0).args(["-c", way]).output();
    assert!(done.unwrap().status.success(), "{way}");
    assert_eq!(world.text("repo/heimr.toml"), mine);
}

fn fixed(world: &World) {
    let _ = std::fs::remove_file(world.0.join("repo/dots/home/.npmrc"));
    world.write("repo/heimr.toml", &format!("{CONFIG}\n"));
}

fn stops(world: &World, script: &str) {
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.write("repo/heimr.toml", ELSEWHERE);
    world.write("repo/dots/home/.npmrc", COPY);
    stops_as_it_is(world, script);
}

fn stops_as_it_is(world: &World, script: &str) {
    world.write("bin/git", script);
    let exec = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(world.0.join("bin/git"), exec).unwrap();
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, -1, "{text}");
    std::fs::remove_file(world.0.join("bin/git")).unwrap();
}

fn stopped_at(name: &str, script: &str) -> World {
    let world = with_a_name(name, "root");
    stops(&world, script);
    world
}

#[test]
fn a_nested_repository_heimr_had_staged_before_a_stop_is_taken_out() {
    let world = with_a_name("own-nested", "root");
    std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
    world.stages(&["init", "-q", "dots"]);
    for text in ["one\n", "two\n"] {
        world.write("repo/dots/home/.zshrc", text);
        world.stages(&["-C", "dots", "add", "home"]);
        world.stages(&["-C", "dots", "commit", "-qm", text.trim()]);
        if text == "one\n" {
            world.stages(&["add", "dots"]);
            world.commits("nested");
        }
    }
    let own = "[machine.Air]\nfiles.dir = \"dots/home\"\n";
    world.write("repo/heimr.toml", &CONFIG.replace("[machine.Air]\n", own));
    stops_as_it_is(&world, STOPS_AFTER_ADD);
    let (_, held) = world.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(held, "dots\nheimr.toml\n");
    fixed(&world);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("heimr had staged dots for"), "{text}");
    let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(held, "heimr.toml\n");
}

const IN_THE_LAST_COMMIT: &str = "dots/home/.npmrc is in the last commit, although heimr had refused it because of a value that looks secret";

#[test]
fn a_refused_secret_that_was_committed_by_hand_is_named_as_committed() {
    for (n, only) in [&[][..], &["--", "dots/home/.npmrc"]].iter().enumerate() {
        let world = with_a_name(&format!("hand-{n}"), "root");
        std::fs::create_dir_all(world.0.join("repo/dots/home")).unwrap();
        world.write("repo/heimr.toml", ELSEWHERE);
        world.write("repo/dots/home/.npmrc", &format!("{COPY}user=root\n"));
        let (code, text) = world.piped(&["commit"]);
        assert!(code == 1 && text.contains("commit --no-verify`"), "{text}");
        let by_hand = [&["commit", "--no-verify", "-qm", "hand"], *only].concat();
        world.stages(&by_hand);
        fixed(&world);
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains(IN_THE_LAST_COMMIT), "{text}");
        assert!(!text.contains("back out"), "{text}");
        world.write("repo/heimr.toml", CONFIG);
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 0, "{text}");
        assert!(!text.contains("in the last commit"), "{text}");
    }
}

#[test]
fn a_file_without_a_secret_that_was_committed_by_hand_is_not_named() {
    let after_commit = STOPS_AFTER_ADD.replace("\"$3\" = add", "\"$5\" = commit");
    for (name, script) in [("in", after_commit.as_str()), ("add", STOPS_AFTER_ADD)] {
        let world = stopped_at(&format!("no-secret-{name}"), script);
        if name == "add" {
            world.stages(&["commit", "-qm", "hand", "--", "dots/home/.npmrc"]);
        }
        let (_, held) = world.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(held.contains("dots/home/.npmrc"), "{held}");
        world.write("repo/README.md", "mine\n");
        world.stages(&["add", "README.md"]);
        fixed(&world);
        next_commit_holds(&world, "README.md\nheimr.toml\n");
    }
}

#[test]
fn only_what_heimr_was_about_to_stage_is_taken_out_after_a_stop() {
    let world = stopped_at("own-files", STOPS_AFTER_ADD);
    world.write("repo/own.txt", "first\n");
    world.stages(&["add", "own.txt"]);
    world.write("repo/own.txt", "second\n");
    fixed(&world);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(TAKEN_BACK), "{text}");
    assert_eq!(world.git(&["show", "HEAD:own.txt"]).1, "first\n");
}

#[test]
fn what_a_pull_brought_after_a_stop_is_not_taken_for_staged_by_heimr() {
    let world = with_a_name("pulled-after", "root");
    let config = world.text("repo/heimr.toml");
    let start = world.git(&["branch", "--show-current"]).1;
    world.stages(&["switch", "-qc", "theirs"]);
    world.write("repo/theirs.txt", "theirs\n");
    world.stages(&["add", "theirs.txt"]);
    world.commits("theirs");
    world.stages(&["switch", "-q", start.trim()]);
    stops(&world, STOPS_AFTER_ADD);
    world.stages(&["merge", "-q", "--ff-only", "theirs"]);
    std::fs::remove_file(world.0.join("repo/dots/home/.npmrc")).unwrap();
    world.write("repo/heimr.toml", &format!("{config}\n"));
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(TAKEN_BACK), "{text}");
    let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(held, "heimr.toml\n");
}

#[test]
fn a_lock_left_in_the_repository_is_named_and_keeps_the_note() {
    let before_add = STOPS_AFTER_ADD.replace(
        "/usr/bin/git \"$@\"\n",
        "[ \"$3\" = add ] || /usr/bin/git \"$@\"\n",
    );
    for (name, script) in [("staged", STOPS_AFTER_ADD), ("nothing", &before_add)] {
        let world = stopped_at(&format!("lock-{name}"), script);
        let lock = world.0.join("repo/.git/index.lock");
        std::fs::write(&lock, "").unwrap();
        fixed(&world);
        for _ in 0..2 {
            let (code, text) = world.piped(&["commit"]);
            assert_eq!(code, 1, "{name}: {text}");
            assert!(text.contains("index.lock"), "{name}: {text}");
            assert!(!text.contains("reset -q`"), "{name}: {text}");
            let at_first = text.contains("git write-tree failed");
            assert_eq!(at_first, name == "nothing", "{name}: {text}");
        }
        std::fs::remove_file(&lock).unwrap();
        let (code, text) = world.piped(&["commit"]);
        assert_eq!(code, 0, "{name}: {text}");
        assert_eq!(
            text.contains(TAKEN_BACK),
            name == "staged",
            "{name}: {text}"
        );
        let (_, held) = world.git(&["show", "--format=", "--name-only", "HEAD"]);
        assert_eq!(held, "heimr.toml\n", "{name}");
    }
}

#[test]
fn the_way_out_when_git_has_forgotten_what_was_staged_keeps_an_open_merge() {
    let world = with_a_name("merge-forgotten", "root");
    world.write("repo/README.md", "base\n");
    world.stages(&["add", "-A"]);
    world.commits("base");
    let start = world.git(&["branch", "--show-current"]).1;
    world.stages(&["switch", "-qc", "side"]);
    world.write("repo/README.md", "side\n");
    world.stages(&["commit", "-qam", "side"]);
    world.stages(&["switch", "-q", start.trim()]);
    world.write("repo/README.md", "main\n");
    world.stages(&["commit", "-qam", "main"]);
    assert!(!world.git(&["merge", "-q", "side"]).0);
    world.write("repo/README.md", "both\n");
    world.stages(&["add", "README.md"]);
    refused_elsewhere(&world);
    world.stages(&["gc", "--quiet", "--prune=now"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    goes_the_named_way(&world, &text);
    assert!(world.0.join("repo/.git/MERGE_HEAD").exists(), "{text}");
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    let (_, held) = world.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(!held.contains("dots/"), "{held}");
    assert_eq!(world.git(&["show", "HEAD:README.md"]).1, "both\n");
    assert!(world.git(&["rev-parse", "--verify", "-q", "HEAD^2"]).0);
}

fn refused_then_orphaned(name: &str) -> World {
    let world = with_a_name(name, "root");
    world.write("repo/old.txt", "old\n");
    world.stages(&["add", "-A"]);
    world.commits("start");
    world.write("repo/README.md", "mine\n");
    world.stages(&["add", "README.md"]);
    refused_elsewhere(&world);
    world.stages(&["checkout", "-q", "--orphan", "fresh"]);
    world
}

fn first_commit_holds_no_refused_file(world: &World) {
    let (_, held) = world.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(!held.contains("dots/"), "{held}");
    for file in ["old.txt", "README.md", "heimr.toml"] {
        assert!(held.contains(file), "{held}");
    }
}

#[test]
fn a_refused_commit_is_taken_back_on_a_branch_without_a_commit_too() {
    let world = refused_then_orphaned("orphan");
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(TAKEN_BACK), "{text}");
    first_commit_holds_no_refused_file(&world);
}

#[test]
fn the_way_out_when_git_has_forgotten_what_was_staged_works_without_a_commit() {
    let world = refused_then_orphaned("orphan-forgotten");
    world.stages(&["gc", "--quiet", "--prune=now"]);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 1, "{text}");
    goes_the_named_way(&world, &text);
    let (code, text) = world.piped(&["commit"]);
    assert_eq!(code, 0, "{text}");
    first_commit_holds_no_refused_file(&world);
}
