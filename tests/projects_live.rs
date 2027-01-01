use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const QUIET: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[defaults.\"dev.heimr.projectstest\"]\nk = 1\n";

struct Room {
    dir: PathBuf,
}

impl Room {
    fn new(name: &str) -> Room {
        let dir =
            std::env::temp_dir().join(format!("heimr-projects-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let scutil = dir.join("bin/scutil");
        std::fs::write(&scutil, "#!/bin/sh\necho Boss\n").unwrap();
        std::fs::set_permissions(&scutil, std::fs::Permissions::from_mode(0o755)).unwrap();
        Room { dir }
    }

    fn repo(&self, name: &str, config: &str) -> PathBuf {
        let repo = self.dir.join(name);
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("heimr.toml"), config).unwrap();
        repo
    }

    fn start(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.dir.join("home"))
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                    self.dir.join("bin").display()
                ),
            )
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        command
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = self.start(env!("CARGO_BIN_EXE_heimr"), args).output();
        read(output.unwrap())
    }

    fn in_terminal(&self, args: &[&str], answer: &str) -> (i32, String) {
        let mut all = vec!["-q", "/dev/null", env!("CARGO_BIN_EXE_heimr")];
        all.extend(args);
        let mut child = self
            .start("/usr/bin/script", &all)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(answer.as_bytes()).unwrap();
        let result = read(child.wait_with_output().unwrap());
        drop(input);
        result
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

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn a_relative_state_file_is_found_with_everything_beside_it() {
    let room = Room::new("relative");
    let repo = shown(&room.repo("only", "[machine.Boss]\n"));
    let notes = room.dir.join("home/notes");
    std::fs::create_dir_all(notes.join("state.undo")).unwrap();
    std::fs::write(notes.join("state.json"), r#"{"entries": {}}"#).unwrap();
    let trust = r#"{"sent": 0, "trusted": {}, "seen": {}}"#;
    std::fs::write(notes.join("fleet.json"), trust).unwrap();
    let run = |folder: &Path, state: &str, by_flag: bool, args: &[&str]| {
        let mut all = vec!["--repo", repo.as_str()];
        if by_flag {
            all.extend(["--state", state]);
        }
        all.extend(args);
        let mut command = room.start(env!("CARGO_BIN_EXE_heimr"), &all);
        if !by_flag {
            command.env("HEIMR_STATE", state);
        }
        read(command.current_dir(folder).output().unwrap())
    };
    let home = room.dir.join("home");
    for by_flag in [true, false] {
        for (folder, state) in [(&notes, "state.json"), (&home, "notes/state.json")] {
            let (code, out) = run(folder, state, by_flag, &["uninstall", "--dry-run"]);
            assert_eq!(code, 0, "{out}");
            let all = "fleet.json, state.json, state.undo in ~/notes";
            assert!(out.contains(all), "{state} {by_flag}: {out}");
            let note = shown(&notes.join("fleet.json"));
            let (code, out) = run(folder, state, by_flag, &["files", "add", &note]);
            assert_eq!(code, 1, "{out}");
            let own = "heimr keeps its own files about this Mac there";
            assert!(out.contains(own), "{state} {by_flag}: {out}");
        }
    }
}

#[test]
fn every_command_that_changes_the_mac_stops_on_a_controlling_mac() {
    let room = Room::new("control");
    let config = format!("[machine.Boss]\ncontrol = true\n\n[machine.Air]\n\n{QUIET}");
    let repo = shown(&room.repo("fleet", &config));
    let commands: [&[&str]; 16] = [
        &["apply"],
        &["apply", "--yes"],
        &["capture", "--yes"],
        &["capture", "--to", "here"],
        &["prune"],
        &["prune", "--yes"],
        &["record", "--domain", "dev.x", "--wait", "0"],
        &["upgrade", "--yes"],
        &["headless", "on"],
        &["agent", "install"],
        &["agent", "run"],
        &["remote", "setup"],
        &["remote", "allow", "--mode", "read", "--key", "x"],
        &["remote", "direct", "on", "--key", "x"],
        &["undo", "--yes"],
        &["files", "refresh"],
    ];
    for command in commands {
        for machine in [None, Some("Air")] {
            let mut args = vec!["--repo", repo.as_str()];
            args.extend(machine.iter().flat_map(|m| ["--machine", m]));
            args.extend(command);
            let (code, out) = room.run(&args);
            assert_eq!(code, 1, "{command:?} as {machine:?}: {out}");
            assert!(
                out.contains("Boss only controls the other Macs"),
                "{command:?} as {machine:?}: {out}"
            );
        }
    }
    let (code, out) = room.run(&["--repo", &repo, "status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Boss only controls the other Macs"), "{out}");
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/projects.md");
    let page = std::fs::read_to_string(page).unwrap();
    let sentence = page.split("\nOn Laptop, ").nth(1).unwrap();
    let sentence = sentence.split(" then refuse to").next().unwrap();
    for command in commands {
        let words = command.iter().take_while(|w| !w.starts_with("--"));
        let words: Vec<&str> = words
            .copied()
            .filter(|w| *w != "on" || command[0] != "headless")
            .collect();
        let named = format!("`{}`", words.join(" "));
        assert!(
            sentence.replace('\n', " ").contains(&named),
            "{named}: {sentence}"
        );
    }
    let (code, out) = room.run(&["--repo", &repo, "check"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        std::fs::read_to_string(room.dir.join("fleet/heimr.toml")).unwrap(),
        config
    );
}

fn two_projects(room: &Room) {
    for name in ["office", "lab"] {
        let config = format!("[machine.Boss]\ncontrol = true\n\n[machine.Air]\n\n{QUIET}");
        let repo = shown(&room.repo(name, &config));
        let (code, out) = room.run(&["projects", "add", &repo]);
        assert_eq!(code, 0, "{out}");
    }
}

#[test]
fn each_name_reaches_its_own_repository_and_its_own_state() {
    let room = Room::new("names");
    two_projects(&room);
    let set = [
        "set",
        "com.apple.dock",
        "tilesize",
        "40",
        "--to",
        "machine:Air",
    ];
    let mut args = vec!["--project", "lab"];
    args.extend(set);
    let (code, out) = room.run(&args);
    assert_eq!(code, 0, "{out}");
    let text =
        |name: &str| std::fs::read_to_string(room.dir.join(name).join("heimr.toml")).unwrap();
    assert!(text("lab").contains("tilesize = 40"), "{}", text("lab"));
    assert!(!text("office").contains("tilesize"), "{}", text("office"));
    let state = |args: &[&str]| {
        let (code, out) = room.run(args);
        assert_eq!(code, 0, "{out}");
        out.lines()
            .find(|l| l.starts_with("state"))
            .unwrap_or_else(|| panic!("no state: {out}"))
            .to_string()
    };
    let lab = shown(&room.dir.join("lab"));
    let by_name = state(&["--project", "lab", "config"]);
    assert_eq!(by_name, state(&["--repo", &lab, "config"]));
    assert_ne!(by_name, state(&["--project", "office", "config"]));
}

#[test]
fn a_renamed_project_keeps_its_folder_and_its_base() {
    let room = Room::new("rename");
    two_projects(&room);
    let file = room
        .dir
        .join("home/Library/Application Support/heimr/projects.json");
    let mut kept: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    kept["bases"] = serde_json::json!({ "lab": "/somewhere/common" });
    std::fs::write(&file, kept.to_string()).unwrap();
    for (old, new, code) in [
        ("lab", "office", 2),
        ("lab", "OFFICE", 2),
        ("lab", "-x", 2),
        ("lab", "two words", 2),
        ("nobody", "work", 4),
    ] {
        let (got, out) = room.run(&["projects", "rename", "--", old, new]);
        assert_eq!(got, code, "{old} {new}: {out}");
    }
    let unchanged: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(unchanged, kept);
    for (old, new) in [("lab", "Lab"), ("Lab", "work")] {
        let (code, out) = room.run(&["projects", "rename", old, new]);
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains(&format!("heimr --project {new} status")),
            "{out}"
        );
    }
    let mut wanted = kept.clone();
    for part in ["projects", "bases"] {
        let value = wanted[part].as_object_mut().unwrap().remove("lab").unwrap();
        wanted[part]["work"] = value;
    }
    let now: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(now, wanted);
    let (code, out) = room.run(&["--project", "work", "status"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn suggested_commands_name_the_project_they_belong_to() {
    let room = Room::new("hints");
    two_projects(&room);
    let (code, out) = room.run(&["--project", "lab", "fleet", "apply", "--machines", "Air"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("heimr --project lab fleet apply"), "{out}");
    assert!(!out.contains("office"), "{out}");
    let (code, out) = room.run(&["--project", "lab", "status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("heimr --project lab fleet status"), "{out}");
    let (code, out) = room.run(&["--project", "office", "apply"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("heimr --project office fleet status"), "{out}");
}

#[test]
fn a_wrong_project_never_falls_back_to_another_repository() {
    let room = Room::new("wrong");
    two_projects(&room);
    let own = room.dir.join("home/.config/heimr/repo");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("heimr.toml"), QUIET).unwrap();
    let lab = shown(&room.dir.join("lab"));
    for args in [
        &["--project", "nobody", "status"][..],
        &["--project", "lab", "--repo", &lab, "status"],
        &["--repo", &lab, "status", "--project", "lab"],
        &["--project", "lab", "projects", "list"],
        &["--project", "lab", "init", "--new"],
    ] {
        let (code, out) = room.run(args);
        assert_eq!(code, 2, "{args:?}: {out}");
    }
    std::fs::remove_dir_all(room.dir.join("lab")).unwrap();
    let (code, out) = room.run(&["--project", "lab", "status"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("heimr projects remove lab"), "{out}");
    assert!(!out.contains("--project lab projects"), "{out}");
    let (code, out) = room.run(&["projects", "list"]);
    assert_eq!(code, 0, "{out}");
    let row = |name: &str| out.lines().find(|l| l.starts_with(name)).unwrap_or("");
    assert!(row("lab").contains("folder no longer exists"), "{out}");
    assert!(row("office").contains("only controls"), "{out}");
}

#[test]
fn a_second_repository_that_manages_the_same_mac_is_pointed_out() {
    let room = Room::new("twice");
    let own = room.dir.join("home/.config/heimr/repo");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("heimr.toml"), "[machine.Boss]\n").unwrap();
    let repo = shown(&room.repo("office", "[machine.Boss]\n\n[machine.Air]\n"));
    let (code, out) = room.run(&["projects", "add", &repo]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Boss is also managed by ~/.config/heimr/repo"),
        "{out}"
    );
    let (code, out) = room.run(&["projects", "add", &repo, "--control"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("also managed"), "{out}");
}

#[test]
fn a_mac_that_asks_in_the_terminal_says_itself_whether_it_failed_or_only_could_not_read() {
    let room = Room::new("terminal");
    let base = QUIET
        .replace("files = false", "files = true")
        .replace("[defaults.\"dev.heimr.projectstest\"]\nk = 1\n", "");
    let macs =
        "[machine.Boss]\n\n[machine.Air]\nssh = \"me@Air\"\n\n[machine.Pro]\nssh = \"me@Pro\"\n\n";
    let config = format!("{macs}{base}");
    let repo = room.repo("fleet", &config);
    std::fs::create_dir_all(repo.join("files/home")).unwrap();
    std::fs::write(repo.join("files/home/.labrc"), "x\n").unwrap();
    let runs = room.dir.join("runs");
    let ssh = room.dir.join("bin/ssh");
    let script = format!(
        "#!/bin/sh\nwhile [ \"$1\" != -- ]; do target=\"$1\"; shift; done\ncase \"$2\" in *' plan'*) ;; *' apply --yes'*) echo \"$target\" >> '{}' ;; *) exit 0 ;; esac\nexport HOME='{}'/\"$target\"\nHEIMR_HOME=\"$HOME\" exec sh -c \"$2\"\n",
        runs.display(),
        room.dir.display()
    );
    std::fs::write(&ssh, script).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    for mac in ["me@Air", "me@Pro"] {
        let bin = room.dir.join(mac).join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heimr"), bin.join("heimr")).unwrap();
    }
    std::fs::write(room.dir.join("me@Pro/.labrc"), "x\n").unwrap();
    let unread = room.dir.join("me@Air/.labrc");
    std::fs::write(&unread, "y\n").unwrap();
    std::fs::set_permissions(&unread, std::fs::Permissions::from_mode(0o000)).unwrap();
    let repo = shown(&repo);
    let words = "fleet apply --ssh --sudo each --canary 1 --yes";
    let mut args = vec!["--repo", &repo];
    args.extend(words.split(' '));
    let (code, out) = room.in_terminal(&args, "");
    let line = "Air  applied; some entries were left out, heimr status there shows the reason";
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(&line), "{out}");
    assert!(out.contains("Applied on 2 machines."), "{out}");
    assert_eq!(code, 0, "{out}");
    let ran = || std::fs::read_to_string(&runs).unwrap();
    assert_eq!(ran(), "me@Air\nme@Pro\n", "{out}");

    let broken = format!("{config}\n[machine.Air.files_mode]\n\".labrc\" = \"9999\"\n");
    std::fs::write(room.dir.join("fleet/heimr.toml"), broken).unwrap();
    let (code, out) = room.in_terminal(&args, "");
    assert!(out.contains("nothing was applied"), "{out}");
    assert!(out.contains("Air  exit 1"), "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(!flat.contains(&line), "{out}");
    assert_eq!(code, 1, "{out}");
    assert_eq!(ran(), "me@Air\nme@Pro\nme@Air\n", "{out}");
}

#[test]
fn a_question_names_the_project_it_changes() {
    let room = Room::new("question");
    let manage = QUIET
        .replace("files = false", "files = true")
        .replace("[defaults.\"dev.heimr.projectstest\"]\nk = 1\n", "");
    let repo = room.repo("lab", &format!("[machine.Boss]\n\n{manage}"));
    std::fs::create_dir_all(repo.join("files/home")).unwrap();
    std::fs::write(repo.join("files/home/.labrc"), "x\n").unwrap();
    let (code, out) = room.run(&["projects", "add", &shown(&repo)]);
    assert_eq!(code, 0, "{out}");
    let target = room.dir.join("home/.labrc");
    let (_, out) = room.in_terminal(&["--project", "lab", "apply", "--all"], "n\n");
    assert!(out.contains("lab: "), "{out}");
    assert!(out.contains("]0;lab: heimr apply"), "{out:?}");
    assert!(!target.exists(), "{out}");
    let (_, out) = room.in_terminal(&["--project", "lab", "apply", "--all"], "y\n");
    assert!(target.exists(), "{out}");
}

const SEEN: &str = "shift; exec \"$0\" \"$@\"";
const UNSEEN: &str = "log=$1; shift; exec \"$0\" \"$@\" 2> \"$log\"";

fn in_shell(room: &Room, script: &str, args: &[&str], answer: &str) -> (i32, String, String) {
    let log = shown(&room.dir.join("log"));
    let heimr = env!("CARGO_BIN_EXE_heimr");
    let mut all = vec!["-q", "/dev/null", "/bin/sh", "-c"];
    all.extend([script, heimr, &log]);
    all.extend(args);
    let mut child = room
        .start("/usr/bin/script", &all)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(answer.as_bytes()).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            child.kill().unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (code, out) = read(child.wait_with_output().unwrap());
    (code, out, std::fs::read_to_string(log).unwrap_or_default())
}

#[test]
fn a_question_that_would_go_into_a_file_is_not_asked() {
    let room = Room::new("unseen");
    let office = shown(&room.repo("office", "[machine.Air]\n"));
    let args = ["projects", "add", &office];
    let (code, out, log) = in_shell(&room, UNSEEN, &args, "n\n");
    assert_eq!(code, 0, "{out}{log}");
    assert!(!log.contains("control = true?"), "{log}");
    assert!(log.contains("--control"), "{log}");
}

#[test]
fn bootstrap_does_not_ask_into_a_file() {
    let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];
    if !brew.iter().any(|b| Path::new(b).exists()) {
        return;
    }
    let room = Room::new("bootstrap");
    let tools = room.dir.join("bin/xcode-select");
    std::fs::write(&tools, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&tools, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, out, log) = in_shell(&room, UNSEEN, &["bootstrap"], "n\n");
    assert_eq!(code, 0, "{out}{log}");
    assert!(!log.contains("to ~/.zprofile so that"), "{log}");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("heimr bootstrap --yes adds"), "{out}");
}

#[test]
fn one_password_for_all_macs_is_not_asked_for_unseen() {
    let room = Room::new("password");
    let repo = shown(&room.repo("lab", "[machine.Boss]\n\n[machine.Air]\nssh = \"air\"\n"));
    let args = [
        "--repo", &repo, "fleet", "apply", "--ssh", "--yes", "--sudo", "once",
    ];
    let again = format!("heimr --repo {repo} fleet apply --yes --ssh --sudo once");
    let (code, out, log) = in_shell(&room, UNSEEN, &args, "\n");
    assert_eq!(code, 2, "{out}{log}");
    assert!(!log.contains("sudo password of the account"), "{log}");
    assert!(log.contains("--sudo once and --sudo each ask"), "{log}");
    assert!(log.contains(&again), "{log}");
    let mut quiet = args.to_vec();
    quiet.push("--quiet");
    let (code, out, _) = in_shell(&room, SEEN, &quiet, "\n");
    assert_eq!(code, 2, "{out}");
    assert!(!out.contains("sudo password of the account"), "{out}");
    assert!(out.contains("--quiet asks nothing"), "{out}");
    quiet[7] = "each";
    let (code, out, _) = in_shell(&room, SEEN, &quiet, "\n");
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("--quiet asks nothing"), "{out}");
    let ssh = room.dir.join("bin/ssh");
    std::fs::write(&ssh, "#!/bin/sh\necho down >&2\nexit 255\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    quiet[7] = "once";
    let mut child = room
        .start(env!("CARGO_BIN_EXE_heimr"), &quiet)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"pw\n").unwrap();
    let (code, out) = read(child.wait_with_output().unwrap());
    assert_eq!(code, 1, "a password from a pipe needs no question: {out}");
    assert!(out.contains("Air  "), "{out}");
    assert!(!out.contains("sudo password of the account"), "{out}");
}

#[test]
fn a_project_added_while_another_add_asks_stays_on_the_list() {
    let room = Room::new("meanwhile");
    let office = shown(&room.repo("office", "[machine.Air]\n"));
    let lab = shown(&room.repo("lab", "[machine.Air]\n"));
    let heimr = env!("CARGO_BIN_EXE_heimr");
    let mut child = room
        .start(
            "/usr/bin/script",
            &["-q", "/dev/null", heimr, "projects", "add", &office],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut seen = Vec::new();
    let mut byte = [0];
    while !String::from_utf8_lossy(&seen).contains("control = true?") {
        assert_eq!(output.read(&mut byte).unwrap(), 1, "no question");
        seen.push(byte[0]);
    }
    let (code, out) = room.run(&["projects", "add", &lab]);
    assert_eq!(code, 0, "{out}");
    input.write_all(b"n\n").unwrap();
    output.read_to_end(&mut seen).unwrap();
    assert!(child.wait().unwrap().success());
    let (_, out) = room.run(&["projects", "list"]);
    for name in ["lab", "office"] {
        assert!(out.lines().any(|l| l.starts_with(name)), "{name}: {out}");
    }
}

#[test]
fn a_controlling_mac_named_by_the_environment_is_not_lost_with_machine() {
    let room = Room::new("env");
    let config = format!("[machine.desk]\ncontrol = true\n\n[machine.Air]\n\n{QUIET}");
    let repo = shown(&room.repo("office", &config));
    let args = [
        "--repo",
        &repo,
        "--machine",
        "Air",
        "apply",
        "--all",
        "--yes",
    ];
    let mut command = room.start(env!("CARGO_BIN_EXE_heimr"), &args);
    let (code, out) = read(command.env("HEIMR_MACHINE", "desk").output().unwrap());
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("desk only controls"), "{out}");
}

#[test]
fn uninstall_wants_one_project_or_all_and_a_look_leaves_everything() {
    let room = Room::new("uninstall");
    let config = format!("[machine.Boss]\n\n{QUIET}");
    let work = shown(&room.repo("work", &config));
    let own = shown(&room.repo("own", &config));
    assert_eq!(room.run(&["projects", "add", &work]).0, 0);
    assert_eq!(room.run(&["projects", "add", &own]).0, 0);
    let notes = room.dir.join("home/Library/Application Support/heimr");
    let state = notes.join("release-signers");
    std::fs::write(&state, "heimr x\n").unwrap();
    let listing = || {
        let files = std::fs::read_dir(&notes).unwrap();
        let mut names: Vec<_> = files.map(|f| f.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = listing();
    let (code, out) = room.run(&["uninstall", "--dry-run"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("uninstall --all-projects"), "{out}");
    let (code, out) = room.run(&["--project", "work", "uninstall", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("work leaves the list"), "{out}");
    assert!(!out.contains("own leaves the list"), "{out}");
    let (code, out) = room.run(&["uninstall", "--all-projects", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("own leaves the list"), "{out}");
    let (code, out) = room.run(&["uninstall", "--all-projects"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("heimr uninstall --all-projects --yes"),
        "{out}"
    );
    assert!(!out.contains("--yes --yes"), "{out}");
    let (code, out) = room.run(&["--repo", &work, "uninstall", "--all-projects"]);
    assert_eq!(code, 2, "{out}");
    let mine = room.dir.join("state.json");
    std::fs::write(&mine, "{}\n").unwrap();
    let mine = mine.to_string_lossy().into_owned();
    let args = ["--state", &mine, "--project", "work", "uninstall"];
    let (code, out) = room.run(&args);
    assert_eq!(code, 2, "{out}");
    let again = format!("heimr --project work --state {mine} uninstall --yes");
    assert!(out.contains(&again), "{again}: {out}");
    let (code, out) = room.run(&["--project", "work", "uninstall", "--program"]);
    assert_eq!(code, 2, "{out}");
    let all = "heimr uninstall --all-projects --program";
    assert!(out.contains(all), "{out}");
    assert_eq!(listing(), before);
}

#[test]
fn heimr_state_of_one_repository_does_not_stand_for_the_others() {
    let room = Room::new("uninstall-state");
    let shared = room.dir.join("home/Library/Application Support/heimr");
    let mut states = Vec::new();
    for name in ["own", "work"] {
        let repo = shown(&room.repo(name, &format!("[machine.Boss]\n\n{QUIET}")));
        assert_eq!(room.run(&["projects", "add", &repo]).0, 0);
        let sum = heimr::areas::files::sha256(repo.as_bytes());
        states.push(shared.join(format!("state-{}.json", &sum[..8])));
    }
    states.iter().for_each(|s| std::fs::write(s, "{}").unwrap());
    let run = |args: &[&str]| {
        let mut heimr = room.start(env!("CARGO_BIN_EXE_heimr"), args);
        heimr.env("HEIMR_STATE", &states[0]);
        read(heimr.output().unwrap())
    };
    let (code, out) = run(&["--project", "work", "uninstall", "--dry-run"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("holds the notes of the repository"), "{out}");
    let (code, out) = run(&["--project", "own", "uninstall", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("own leaves the list"), "{out}");
    assert!(!out.contains("projects.json"), "{out}");
    assert!(out.contains("notes  1 item"), "{out}");
}

#[test]
fn a_hook_another_worktree_uses_stays_while_heimr_looks_after_that_one() {
    let room = Room::new("worktree-hook");
    let config = format!("[machine.Boss]\n\n{QUIET}");
    let git = |repo: &str, args: &[&str]| {
        let mut all = vec!["-C", repo, "-c", "user.name=T", "-c", "user.email=t@t"];
        all.extend(args);
        let (code, out) = read(room.start("git", &all).output().unwrap());
        assert_eq!(code, 0, "git {args:?}: {out}");
    };
    let beside = shown(&room.dir.join("beside"));
    let repos = ["main", "alone"].map(|name| shown(&room.repo(name, &config)));
    for repo in &repos {
        git(repo, &["init", "--quiet"]);
        git(repo, &["add", "heimr.toml"]);
        git(repo, &["commit", "--quiet", "-m", "x"]);
        assert_eq!(room.run(&["--repo", repo, "hook", "install"]).0, 0);
    }
    let add = ["worktree", "add", "--quiet", "-b", "trial", &beside];
    git(&repos[0], &add);
    for repo in repos.iter().chain([&beside]) {
        assert_eq!(room.run(&["projects", "add", repo]).0, 0);
    }
    for (name, of, there) in [
        ("alone", "alone", false),
        ("beside", "main", true),
        ("main", "main", false),
    ] {
        let look = ["--project", name, "uninstall", "--dry-run"];
        let (code, out) = room.run(&look);
        assert_eq!(code, 0, "{out}");
        let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
        let why = format!("remains, because the worktree in {} uses it too", repos[0]);
        assert_eq!(flat.contains(&why), there, "{out}");
        assert_eq!(flat.contains("git hook"), !there, "{out}");
        let (code, out) = room.run(&["--project", name, "uninstall", "--yes"]);
        assert_eq!(code, 0, "{out}");
        let hook = room.dir.join(of).join(".git/hooks/pre-commit");
        assert_eq!(hook.exists(), there, "{name}: {out}");
    }
}

#[test]
fn a_worktree_heimr_never_looked_after_does_not_keep_the_hook() {
    let room = Room::new("worktree-stray");
    let config = format!("[machine.Boss]\n\n{QUIET}");
    let main = shown(&room.repo("main", &config));
    let git = |args: &[&str]| {
        let mut all = vec!["-C", &main, "-c", "user.name=T", "-c", "user.email=t@t"];
        all.extend(args);
        let (code, out) = read(room.start("git", &all).output().unwrap());
        assert_eq!(code, 0, "git {args:?}: {out}");
    };
    git(&["init", "--quiet"]);
    git(&["add", "heimr.toml"]);
    git(&["commit", "--quiet", "-m", "x"]);
    let trees = ["home/.config/heimr/repo", "noted"].map(|name| shown(&room.dir.join(name)));
    for tree in &trees {
        let branch = Path::new(tree).file_name().unwrap().to_string_lossy();
        git(&["worktree", "add", "--quiet", "-b", &branch, tree]);
    }
    let office = shown(&room.repo("office", &config));
    assert_eq!(room.run(&["projects", "add", &office]).0, 0);
    let hook = room.dir.join("main/.git/hooks/pre-commit");
    let out_of = |repo: &str| {
        let (code, out) = room.run(&["--repo", repo, "uninstall", "--yes"]);
        assert_eq!(code, 0, "{out}");
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let install = || assert_eq!(room.run(&["--repo", &main, "hook", "install"]).0, 0);
    install();
    let look = room.run(&["--repo", &main, "uninstall", "--dry-run"]).1;
    let look = look.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = format!("the worktrees in ~/.config/heimr/repo and {}", trees[1]);
    assert!(
        look.contains("git hook ") && look.contains(&named),
        "{look}"
    );
    let out = out_of(&main);
    assert!(!hook.exists(), "{out}");

    install();
    let shared = room.dir.join("home/Library/Application Support/heimr");
    let sum = heimr::areas::files::sha256(trees[1].as_bytes());
    let state = shared.join(format!("state-{}.json", &sum[..8]));
    std::fs::write(state, "{\"entries\": {}}").unwrap();
    for _ in 0..2 {
        let out = out_of(&main);
        assert!(hook.exists(), "{out}");
        assert!(
            out.contains(&format!("the worktree in {} uses it too", trees[1])),
            "{out}"
        );
        assert!(!out.contains("nothing of heimr is left"), "{out}");
        assert!(out.contains("still there: the Git hook."), "{out}");
    }
    let out = out_of(&trees[1]);
    assert!(!hook.exists(), "{out}");
}
