use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const OFF: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n";

const MACHINES: &str = "\n[machine.Boss]\n\n[machine.Mini]\nssh = \"me@mini.invalid\"\n";

const TWO_KEYS: &str = "\n[defaults.\"dev.heimr.suggest\"]\na = 1\nb = 1\n";

const DEFAULTS: &str = "#!/bin/sh\ncase \"$1\" in\nexport) cat \"$(dirname \"$0\")/$2.plist\" 2>/dev/null || cat \"$(dirname \"$0\")/empty.plist\" ;;\ndomains) echo dev.heimr.suggest ;;\n*) exit 1 ;;\nesac\n";

struct Room {
    dir: PathBuf,
}

impl Room {
    fn new(name: &str, config: &str) -> Room {
        let dir = std::env::temp_dir().join(format!("heimr-suggest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("home/my repo")).unwrap();
        let room = Room {
            dir: std::fs::canonicalize(dir).unwrap(),
        };
        room.program("scutil", "#!/bin/sh\necho Boss\n");
        room.program("defaults", DEFAULTS);
        for refused in [
            "brew",
            "killall",
            "launchctl",
            "open",
            "osascript",
            "pmset",
            "ssh",
            "sudo",
        ] {
            room.program(refused, "#!/bin/sh\nexit 1\n");
        }
        room.on_mac("empty", "");
        std::fs::write(room.config(), config).unwrap();
        room
    }

    fn program(&self, name: &str, text: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn on_mac(&self, domain: &str, values: &str) {
        std::fs::write(
            self.dir.join("bin").join(format!("{domain}.plist")),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{values}</dict></plist>"),
        )
        .unwrap();
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn config(&self) -> PathBuf {
        self.home().join("my repo/heimr.toml")
    }

    fn start(&self, program: &str, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                    self.dir.join("bin").display()
                ),
            )
            .env("HOME", self.home())
            .env("HEIMR_HOME", self.home())
            .env("HEIMR_REPO", self.home().join("my repo"))
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        command
    }

    fn run_in(&self, dir: &Path, args: &[&str]) -> (i32, String) {
        read(
            self.start(env!("CARGO_BIN_EXE_heimr"), dir)
                .args(args)
                .output()
                .unwrap(),
        )
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.run_in(&self.home(), args)
    }

    fn git_init(&self) {
        let dir = self.home().join("my repo");
        let out = self
            .start("git", &dir)
            .args(["init", "--quiet"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn read(o: Output) -> (i32, String) {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code().unwrap_or(-1), text)
}

fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "{wanted:?} is missing in:\n{text}");
}

#[test]
fn the_move_hint_names_the_entry_that_was_asked_for() {
    let room = Room::new("move", &format!("{OFF}{MACHINES}{TWO_KEYS}"));
    room.on_mac(
        "dev.heimr.suggest",
        "<key>a</key><integer>1</integer><key>b</key><integer>1</integer>",
    );
    let entry = "dev.heimr.suggest/a";
    let (_, text) = room.run(&["capture", "defaults", entry, "--to", "here", "--yes"]);
    has(
        &text,
        "\"heimr capture defaults dev.heimr.suggest/a --to here --move\" moves it into",
    );
    let (_, text) = room.run(&["capture", entry, "--to", "here", "--yes"]);
    has(
        &text,
        "\"heimr capture <area> dev.heimr.suggest/a --to here --move\"",
    );
}

#[test]
fn capture_hints_keep_the_layer() {
    let room = Room::new("layer", &format!("{OFF}{MACHINES}{TWO_KEYS}"));
    room.on_mac(
        "dev.heimr.suggest",
        "<key>a</key><integer>2</integer><key>b</key><integer>2</integer>",
    );
    let (_, text) = room.run(&["capture", "defaults", "--to", "here", "--yes"]);
    has(&text, "\"heimr capture <area> <entry> --to here\"");
    has(&text, "\"heimr capture defaults --all --to here\"");
    let on = OFF.replace("appearance = false", "appearance = true");
    std::fs::write(room.config(), format!("{on}{MACHINES}")).unwrap();
    let (_, text) = room.run(&["capture", "--to", "here", "--yes"]);
    has(&text, "\"heimr capture <area> --to here\" adds the");
}

#[test]
fn apply_suggestions_keep_replace_and_no_quit() {
    let room = Room::new("apply", &format!("{OFF}{MACHINES}{TWO_KEYS}"));
    let (code, text) = room.run(&["apply", "--all", "--replace", "--no-quit"]);
    assert_eq!(code, 2, "{text}");
    has(&text, "    heimr apply --replace --no-quit --all --yes\n");
    let (_, text) = room.run(&["apply", "defaults", "--no-quit", "--yes"]);
    has(&text, "\"heimr apply defaults --no-quit --all\"");
}

#[test]
fn the_remote_allow_suggestion_keeps_the_limits() {
    let room = Room::new("allow", &format!("{OFF}{MACHINES}"));
    let (code, text) = room.run(&[
        "remote",
        "allow",
        "--mode",
        "settings",
        "--areas",
        "dock,defaults",
        "--for",
        "2h",
        "--poll",
        "0",
    ]);
    assert_eq!(code, 2, "{text}");
    has(&text, "heimr remote allow --mode settings --key ~/.ssh/control.pub --areas dock,defaults --for 2h --poll 0\n");
}

#[test]
fn a_poll_that_is_too_short_is_a_wrong_use() {
    let room = Room::new("poll", &format!("{OFF}{MACHINES}"));
    let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIF6yzikcfSJ91oTsg/ndwFd24v6aDE5ikntFkjg+Zvso";
    let start = ["remote", "allow", "--mode", "read", "--key", key];
    let (code, text) = room.run(&[start.as_slice(), &["--poll", "10"]].concat());
    assert_eq!(code, 2, "{text}");
    has(&text, "the interval is at least 30 s");
    let (_, text) = room.run(&["remote", "allow", "--help"]);
    has(&text, "at least 30");
}

#[test]
fn the_hook_suggestion_names_the_repository() {
    let room = Room::new("hook", &format!("{OFF}{MACHINES}"));
    room.git_init();
    for args in [
        ["--repo", "my repo", "hook", "status"].as_slice(),
        &["--repo", "my repo", "config"],
    ] {
        let (_, text) = room.run(args);
        has(
            &text,
            "not installed (`heimr --repo 'my repo' hook install`)",
        );
    }
}

#[test]
fn the_diff_hint_works_where_it_is_shown() {
    let room = Room::new("diff", &format!("{OFF}{MACHINES}{TWO_KEYS}"));
    room.git_init();
    let values = |a: u8| format!("<key>a</key><integer>{a}</integer>");
    let entry = ["capture", "defaults", "dev.heimr.suggest/a", "--yes"];
    room.on_mac("dev.heimr.suggest", &values(2));
    let (code, text) = room.run(&entry);
    assert_eq!(code, 0, "{text}");
    has(&text, "(\"git -C ~/'my repo' diff\" shows what changed)");
    let out = room
        .start("/bin/sh", &room.home())
        .args(["-c", "git -C ~/'my repo' diff"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    room.on_mac("dev.heimr.suggest", &values(3));
    let (code, text) = room.run_in(&room.home().join("my repo"), &entry);
    assert_eq!(code, 0, "{text}");
    has(&text, "(\"git diff\" shows what changed)");
}

#[test]
fn restart_and_unlock_ask_for_a_terminal_with_code_2() {
    let room = Room::new("restart", &format!("{OFF}{MACHINES}"));
    let (code, text) = room.run(&["fleet", "restart", "--machines", "Mini", "--wait", "0"]);
    assert_eq!(code, 2, "{text}");
    has(
        &text,
        "    heimr fleet restart --machines Mini --wait 0 --yes\n",
    );
    let (_, text) = room.run(&["fleet", "restart"]);
    has(&text, "    heimr fleet restart --yes\n");
    for (args, what) in [
        (
            ["fleet", "restart", "--yes"].as_slice(),
            "Nothing restarted",
        ),
        (&["fleet", "unlock"], "Nothing unlocked"),
    ] {
        let (code, text) = room.run(args);
        assert_eq!(code, 2, "{text}");
        has(&text, what);
        has(&text, "needs a terminal");
    }
}

#[test]
fn an_area_that_is_switched_off_gets_no_apply_hint() {
    let room = Room::new("off", &format!("{OFF}defaults = false\n{MACHINES}"));
    room.on_mac("dev.heimr.suggest", "<key>b</key><integer>1</integer>");
    let mut wrong = Vec::new();
    for (args, area) in [
        (["add", "jq", "--type", "formula"].as_slice(), "packages"),
        (&["dock", "add", "/Applications/Safari.app"], "dock"),
        (
            &["set", "dev.heimr.suggest", "a", "3", "--type", "int"],
            "defaults",
        ),
        (&["reset", "dev.heimr.suggest", "b"], "defaults"),
        (&["reset", "dev.heimr.suggest", "missing"], "defaults"),
        (&["headless", "on"], "headless"),
    ] {
        let (code, text) = room.run(args);
        let off = format!("{area} is switched off for Boss with [manage] {area} = false");
        if code != 0 || !text.contains(&off) || text.contains("heimr apply") {
            wrong.push(format!("{args:?} {code}\n{text}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn status_says_which_areas_are_switched_off() {
    let some = Room::new("some-off", &format!("{OFF}{MACHINES}"));
    let (code, text) = some.run(&["status"]);
    assert_eq!(code, 0, "{text}");
    has(&text, "Nothing is managed for Boss: [manage] switches off files, sudo, packages, apps, appearance, menubar, terminal, dock, wallpaper, headless, and heimr.toml has nothing for the other areas.");
    let rest = "services = false\ndefault_apps = false\ndefaults = false\nsystem = false\n";
    let all = Room::new("all-off", &format!("{OFF}{rest}{MACHINES}{TWO_KEYS}"));
    for command in ["status", "apply"] {
        let (code, text) = all.run(&[command]);
        assert_eq!(code, 0, "{text}");
        has(&text, "Nothing is managed for Boss: [manage] switches off every area, so heimr leaves this Mac unchanged.");
        assert!(!text.contains("add sections"), "{text}");
    }
}

#[test]
fn a_heimr_that_is_too_old_names_the_command_it_stops() {
    let config = format!("[heimr]\nrequires = \"99.0.0\"\n\n{OFF}{MACHINES}");
    let room = Room::new("too-old", &config);
    let list = "apply, undo, capture, prune, record, headless, sudo, files refresh, services start, services stop, services restart and services remove --stop";
    for args in [
        ["services", "start", "redis"].as_slice(),
        &["services", "stop", "redis"],
        &["services", "restart", "redis"],
        &["services", "remove", "redis", "--stop"],
        &["files", "refresh"],
    ] {
        let (code, text) = room.run(args);
        assert_eq!(code, 1, "{args:?}: {text}");
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        has(&flat, list);
    }
}

#[test]
fn the_help_names_every_area_and_what_a_removal_does_without_a_layer() {
    let room = Room::new("help", MACHINES);
    let help = |args: &[&str]| {
        let (code, text) = room.run(&[args, &["--help"]].concat());
        assert_eq!(code, 0, "{text}");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    has(
        &help(&[]),
        "running without a display and system values such as the computer name",
    );
    for args in [
        ["default-app", "unset"].as_slice(),
        &["services", "remove"],
        &["unset"],
    ] {
        has(&help(args), "(default: every layer this Mac uses)");
    }
}

#[test]
fn the_control_suggestion_keeps_the_project_name() {
    let room = Room::new("project", &format!("{OFF}\n[machine.Mini]\n"));
    let (code, text) = room.run(&["projects", "add", "my repo", "--name", "film"]);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        "\"heimr projects add 'my repo' --name film --control\"",
    );
}

#[test]
fn a_command_inside_an_error_or_a_table_keeps_the_project_name() {
    let files = OFF.replace("files = false", "files = true");
    let secrets = "\n[files]\nsecrets = [\".netrc\"]\n";
    let room = Room::new("inside", &format!("{files}{MACHINES}{secrets}"));
    let repo = room.home().join("my repo");
    std::fs::create_dir_all(repo.join("files/home")).unwrap();
    std::fs::write(repo.join("files/home/.netrc"), "machine a.example\n").unwrap();
    std::fs::write(
        room.home().join(".netrc"),
        "machine a.example login me password hunter2hunter2\n",
    )
    .unwrap();
    let shared = std::fs::Permissions::from_mode(0o644);
    std::fs::set_permissions(room.home().join(".netrc"), shared).unwrap();
    let base = heimr::base::stamped(
        &"a".repeat(40),
        "[apps.Stats]\ndomain = \"dev.stats\"\n\n[apps.Stats.values]\nk = 1\n",
    );
    std::fs::write(repo.join("base.toml"), base).unwrap();
    let (code, text) = room.run(&["projects", "add", "my repo", "--name", "film"]);
    assert_eq!(code, 0, "{text}");
    let unset = ["unset", "--app", "Stats", "Stats", "k"];
    let netrc = room.home().join(".netrc");
    let add = ["files", "add", netrc.to_str().unwrap()];
    for (args, code, command) in [
        (unset.as_slice(), 4, "reset dev.stats k` lets"),
        (&unset, 4, "set` gives it"),
        (&add, 1, "files add ~/.netrc --secret <reference>` puts"),
        (&["status", "files"], 0, "files refresh` sets 600"),
        (&["status", "files", "--json"], 0, "files refresh` sets 600"),
    ] {
        let (got, text) = room.run(&[&["--project", "film"], args].concat());
        assert_eq!(got, code, "{args:?}: {text}");
        has(&text, &format!("`heimr --project film {command}"));
        assert!(!text.contains(&format!("`heimr {command}")), "{text}");
        let (_, text) = room.run(args);
        has(&text, &format!("`heimr {command}"));
    }
}
