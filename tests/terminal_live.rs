use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SSH: &str = r#"#!/bin/bash
for last; do :; done
case "$last" in
  *"uname -sm"*) uname -sm; echo "copied by heimr fleet from Air"; echo "heimr 0.0.1" ;;
  *"head -c"*)
    case "$*" in
      *maxi*) echo "No space left on device" >&2; exit 1 ;;
    esac
    cat > /dev/null ;;
  *) echo "Nothing to upgrade." ;;
esac
"#;
const CURL: &str = "#!/bin/bash\nwhile [ $# -gt 0 ]; do [ \"$1\" = -o ] && out=\"$2\"; shift; done\nsleep 1\ncp \"$HOME/picture.png\" \"$out\"\n";
const WALLPAPER: &str = "#!/bin/bash\nif [ \"$1\" = get ]; then cat \"$HOME/shown\"; else for last; do :; done; echo \"$last\" > \"$HOME/shown\"; fi\n";
const SCUTIL: &str = "#!/bin/bash\necho Air\n";
const BREW: &str = "#!/bin/bash\ncase \"$1\" in\n  --version) echo 'Homebrew 7.0.2' ;;\n  info) cat \"$HOME/info.json\" 2> /dev/null ;;\n  upgrade) [ -e \"$HOME/slow\" ] && sleep 3; echo \"$* unattended=${HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK-no}\" >> \"$HOME/brew.log\" ;;\nesac\n";
const NOTHING: &str = "#!/bin/bash\nexit 0\n";

struct World(PathBuf);

impl World {
    fn new(name: &str, config: &str) -> World {
        let dir =
            std::env::temp_dir().join(format!("heimr-terminal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        for (name, text) in [
            ("ssh", SSH),
            ("curl", CURL),
            ("wallpaper", WALLPAPER),
            ("scutil", SCUTIL),
            ("brew", BREW),
            ("defaults", NOTHING),
            ("killall", NOTHING),
            ("launchctl", NOTHING),
            ("open", NOTHING),
            ("osascript", NOTHING),
        ] {
            let path = dir.join("bin").join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.join("repo/heimr.toml"), config).unwrap();
        let git = Command::new("git")
            .args(["init", "-q"])
            .arg(dir.join("repo"))
            .status()
            .unwrap();
        assert!(git.success());
        World(dir)
    }

    fn heimr(&self, args: &[&str], term: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        command
            .current_dir(&self.0)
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
            .env("TERM", term)
            .env("LANG", "en_US.UTF-8")
            .args(["--repo", "repo", "--state", "state.json"])
            .args(args);
        command
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn signals_as_in_a_new_terminal() {
    for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
}

struct Pty {
    slave: OwnedFd,
    keys: File,
    seen: Arc<Mutex<Vec<u8>>>,
    reader: std::thread::JoinHandle<()>,
    child: Child,
}

impl Pty {
    fn start(mut command: Command, columns: u16) -> Pty {
        let (mut master, mut slave) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: columns,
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
        unsafe {
            command.pre_exec(|| {
                signals_as_in_a_new_terminal();
                Ok(())
            });
        }
        let child = command
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave.try_clone().unwrap()))
            .spawn()
            .unwrap();
        drop(command);
        let keys = master.try_clone().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let all = seen.clone();
        let reader = std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read @ 1..) = master.read(&mut buffer) {
                all.lock().unwrap().extend_from_slice(&buffer[..read]);
            }
        });
        Pty {
            slave,
            keys,
            seen,
            reader,
            child,
        }
    }

    fn echoes(&self) -> bool {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::tcgetattr(self.slave.as_raw_fd(), &mut t) },
            0
        );
        t.c_lflag & libc::ECHO != 0
    }

    fn ended(&mut self) -> std::process::ExitStatus {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() > end {
                let _ = self.child.kill();
                panic!("heimr did not end");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn answer(&mut self, question: &str, keys: &str) {
        let end = Instant::now() + Duration::from_secs(90);
        while !self.text().contains(question) {
            assert!(
                Instant::now() < end && self.child.try_wait().unwrap().is_none(),
                "{question} never came\n{}",
                self.text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    fn output(mut self) -> String {
        let status = self.ended();
        drop(self.slave);
        self.reader.join().unwrap();
        let text = String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned();
        assert!(status.success(), "{status:?}\n{text}");
        text
    }
}

#[test]
fn a_mac_that_refuses_the_copy_does_not_end_the_fleet_upgrade() {
    let world = World::new(
        "copy",
        "[machine.Air]\n\n[machine.Maxi]\nssh = \"maxi\"\n\n[machine.Mini]\nssh = \"mini\"\n",
    );
    let out = world
        .heimr(&["fleet", "upgrade", "--ssh", "--yes"], "xterm-256color")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("Maxi  copying heimr failed: No space left on device"),
        "{text}"
    );
    assert!(text.contains("Mini  Nothing to upgrade."), "{text}");
}

#[test]
fn a_stopped_password_question_turns_the_echo_back_on() {
    let world = World::new("echo", "[machine.Air]\n\n[machine.Mini]\nssh = \"mini\"\n");
    let args = ["fleet", "apply", "--ssh", "--sudo", "once", "--yes"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 80);
    let end = Instant::now() + Duration::from_secs(90);
    while pty.echoes() {
        assert!(Instant::now() < end, "heimr never asked");
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { libc::kill(pty.child.id() as libc::pid_t, libc::SIGTERM) };
    assert!(!pty.ended().success());
    assert!(pty.echoes());
}

const PRUNING_BREW: &str = r#"#!/bin/bash
trusted="$HOME/trusted"
none='{"taps":[],"formulae":[],"casks":[],"commands":[]}'
case "$*" in
  --version) echo 'Homebrew 7.0.2' ;;
  "trust --json=v1") cat "$trusted" ;;
  "trust --tap me/mac") echo '{"taps":["me/mac"],"formulae":[],"casks":[],"commands":[]}' > "$trusted" ;;
  "tap-info --json --installed") echo '[{"name":"me/mac","remote":"https://git.example/me/mac"}]' ;;
  "info --json=v2 --installed") echo '{"formulae":[],"casks":[]}' ;;
  *cleanup*--force*) echo "$none" > "$trusted"; touch "$HOME/removing"; sleep 5 ;;
  *cleanup*) printf 'Would uninstall formulae:\njq\nRun `brew bundle cleanup --force` to make these changes.\n'; exit 1 ;;
esac
"#;

#[test]
fn an_interrupted_prune_does_not_lose_what_homebrew_trusts() {
    let config = "[machine.Air]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[packages]\nformulae = [\"gh\"]\n";
    let world = World::new("trust", config);
    std::fs::write(world.0.join("bin/brew"), PRUNING_BREW).unwrap();
    let trusted = world.0.join("trusted");
    std::fs::write(
        &trusted,
        r#"{"taps":["me/mac"],"formulae":[],"casks":[],"commands":[]}"#,
    )
    .unwrap();
    let args = ["prune", "--yes"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 80);
    let end = Instant::now() + Duration::from_secs(90);
    while !world.0.join("removing").exists() {
        assert!(Instant::now() < end, "{}", pty.text());
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { libc::kill(pty.child.id() as libc::pid_t, libc::SIGINT) };
    assert!(!pty.ended().success());
    let now = || std::fs::read_to_string(&trusted).unwrap();
    assert!(!now().contains("me/mac"), "{}", now());
    let out = world
        .heimr(&["prune"], "xterm-256color")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(now().contains("me/mac"), "{text}");
    assert!(
        text.contains(
            "an earlier heimr prune was interrupted, so heimr restored Homebrew's trust in 1 entry"
        ),
        "{text}"
    );
    assert!(!world.0.join("state.trust").exists());
}

const STOPPED_BREW: &str = r#"#!/bin/bash
trusted="$HOME/trusted"
case "$*" in
  --version) echo 'Homebrew 7.0.2' ;;
  "trust --json=v1") cat "$trusted" ;;
  "trust --"*) echo "$*" >> "$HOME/given" ;;
  "tap-info --json --installed") echo '[{"name":"other/tools","remote":"https://git.example/other/tools"}]' ;;
  "info --json=v2 --installed") echo '{"formulae":[],"casks":[]}' ;;
  "list --formula"*) printf 'later\n' ;;
  --cellar) echo "$HOME/Cellar" ;;
  "list --cask"*) ;;
  *cleanup*--force*) echo '{}' > "$trusted"; touch "$HOME/removing"; sleep 5 ;;
  *cleanup*) printf 'Would uninstall formulae:\nother/tools/gone\nother/tools/later\nRun `brew bundle cleanup --force` to make these changes.\n'; exit 1 ;;
esac
"#;

#[test]
fn an_interrupted_prune_does_not_trust_what_it_removed() {
    let config = "[machine.Air]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[packages]\ntaps = [\"other/tools\"]\nformulae = [\"gh\"]\n";
    let world = World::new("gone", config);
    std::fs::write(world.0.join("bin/brew"), STOPPED_BREW).unwrap();
    std::fs::write(
        world.0.join("trusted"),
        r#"{"taps":["other/tools"],"formulae":["other/tools/gone","other/tools/later"],"casks":["other/tools/new"],"commands":[]}"#,
    )
    .unwrap();
    let mut pty = Pty::start(world.heimr(&["prune", "--yes"], "xterm-256color"), 80);
    let end = Instant::now() + Duration::from_secs(90);
    while !world.0.join("removing").exists() {
        assert!(Instant::now() < end, "{}", pty.text());
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { libc::kill(pty.child.id() as libc::pid_t, libc::SIGINT) };
    assert!(!pty.ended().success());
    let out = world
        .heimr(&["prune"], "xterm-256color")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let given = std::fs::read_to_string(world.0.join("given")).unwrap();
    assert_eq!(
        given,
        "trust --tap other/tools\ntrust --formula other/tools/later\ntrust --cask other/tools/new\n",
        "{text}"
    );
    assert!(
        text.contains("Homebrew no longer trusts what prune removed: other/tools/gone"),
        "{text}"
    );
    assert!(!world.0.join("state.trust").exists());
}

fn download(name: &str, term: &str) -> String {
    let picture = b"\x89PNG\r\n\x1a\nabcdefgh";
    let config = format!(
        "[machine.Air]\n\n[wallpaper]\nsource = \"url\"\nurl = \"https://pictures.example/{}/beach.png\"\nsha256 = \"{}\"\n",
        "long/".repeat(20),
        heimr::areas::files::sha256(picture)
    );
    let world = World::new(name, &config);
    std::fs::write(world.0.join("picture.png"), picture).unwrap();
    std::fs::write(world.0.join("shown"), "/old.png\n").unwrap();
    let args = ["apply", "wallpaper", "--all", "--yes"];
    Pty::start(world.heimr(&args, term), 80).output()
}

#[test]
fn a_waiting_line_stays_within_the_terminal() {
    let text = download("narrow", "xterm-256color");
    let drawn: Vec<&str> = text
        .split("\r\u{1b}[2K")
        .skip(1)
        .filter_map(|f| f.lines().next())
        .filter(|f| f.contains("downloading"))
        .collect();
    assert!(!drawn.is_empty(), "{text:?}");
    for frame in drawn {
        assert!(heimr::ui::visible_width(frame) < 80, "{frame:?}");
    }
}

#[test]
fn a_long_error_wraps_with_its_explanation() {
    let world = World::new("long", "[machine.Air]\n");
    let name = "a computer with a name ".repeat(5);
    let mut command = world.heimr(&["--machine", name.trim(), "apply"], "xterm-256color");
    command.env("NO_COLOR", "1");
    let mut pty = Pty::start(command, 80);
    assert_eq!(pty.ended().code(), Some(1));
    std::thread::sleep(Duration::from_millis(200));
    let text = pty.text();
    let from = text.find("× no [machine.\"a computer").expect(&text);
    let lines = text[from..].lines();
    let error: Vec<&str> = lines.take_while(|l| !l.starts_with('\x1b')).collect();
    assert!(error.len() > 3, "{text}");
    assert!(error.iter().all(|l| l.chars().count() <= 80), "{text}");
    assert!(error[1..].iter().all(|l| l.starts_with("  ")), "{text}");
}

#[test]
fn a_dumb_terminal_gets_no_escape_sequences() {
    let text = download("dumb", "dumb");
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

fn behind(name: &str, asked: bool) -> String {
    format!("{{\"name\":\"{name}\",\"full_name\":\"{name}\",\"linked_keg\":\"1.0\",\"installed\":[{{\"version\":\"1.0\",\"installed_on_request\":{asked}}}],\"versions\":{{\"stable\":\"2.0\"}},\"revision\":0,\"outdated\":true,\"pinned\":false}}")
}

fn world_behind(name: &str) -> World {
    let world = World::new(
        name,
        "[machine.Air]\n\n[packages]\nformulae = [\"alpha\", \"beta\"]\n",
    );
    let formulae = [
        behind("alpha", true),
        behind("beta", true),
        behind("libdep", false),
    ];
    let info = format!("{{\"formulae\":[{}],\"casks\":[]}}", formulae.join(","));
    std::fs::write(world.0.join("info.json"), info).unwrap();
    world
}

fn upgrade_with_a_choice(name: &str, keys: &str) -> (String, String) {
    let world = world_behind(name);
    let mut pty = Pty::start(world.heimr(&["upgrade"], "xterm-256color"), 100);
    pty.answer("p pick", "p\r");
    pty.answer("Upgrade which?", keys);
    let _ = pty.ended();
    let log = std::fs::read_to_string(world.0.join("brew.log")).unwrap_or_default();
    (pty.text(), log)
}

#[test]
fn a_configuration_edited_during_the_question_is_not_overwritten() {
    let config = "[machine.Air]\n\n[machine.Mini]\n\n[defaults_whole]\n\"dev.w\" = \"w.plist\"\n\n[defaults.\"dev.t\"]\nk = 1\n";
    let world = World::new("edited", config);
    let plist = |k: u8| {
        format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>k</key><integer>{k}</integer></dict></plist>\n")
    };
    std::fs::write(world.0.join("domain.plist"), plist(2)).unwrap();
    std::fs::write(world.0.join("repo/w.plist"), plist(1)).unwrap();
    std::fs::write(
        world.0.join("bin/defaults"),
        "#!/bin/bash\ncat \"$HOME/domain.plist\"\n",
    )
    .unwrap();
    let args = ["capture", "defaults", "--all"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 100);
    pty.answer("Capture which?", "\r");
    let edited = format!("{config}\n[machine.Mini.dock]\nleft = []\n");
    std::fs::write(world.0.join("repo/heimr.toml"), &edited).unwrap();
    pty.answer("Write as shown?", "y\r");
    assert_eq!(pty.ended().code(), Some(1), "{}", pty.text());
    let text = pty.text();
    assert!(text.contains("run the command again"), "{text}");
    let now = |name: &str| std::fs::read_to_string(world.0.join("repo").join(name)).unwrap();
    assert_eq!(now("heimr.toml"), edited);
    assert_eq!(now("w.plist"), plist(1));
}

fn capture_while_a_copy_changes(name: &str, answer: &str, changed: (&str, Option<&str>)) {
    let config = "[manage]\npackages = false\n\n[machine.Air]\n\n[machine.Mini]\n\n[defaults_whole]\n\"dev.w\" = \"w.plist\"\n";
    let world = World::new(name, config);
    let repo = world.0.join("repo");
    std::fs::create_dir_all(repo.join("files/home")).unwrap();
    std::fs::create_dir_all(repo.join("files/machines/Air")).unwrap();
    std::fs::write(repo.join("files/home/.vtest"), "one\n").unwrap();
    std::fs::write(repo.join("w.plist"), integers(&["a"])).unwrap();
    std::fs::write(world.0.join(".vtest"), "mine\n").unwrap();
    std::fs::write(world.0.join("domain.plist"), integers(&["b"])).unwrap();
    std::fs::write(
        world.0.join("bin/defaults"),
        "#!/bin/bash\ncat \"$HOME/domain.plist\"\n",
    )
    .unwrap();
    let files = [
        "heimr.toml",
        "files/home/.vtest",
        "files/machines/Air/.vtest",
        "w.plist",
        "w-air.plist",
    ];
    let now = || files.map(|f| std::fs::read_to_string(repo.join(f)).ok());
    let mut pty = Pty::start(world.heimr(&["capture", "--all"], "xterm-256color"), 100);
    pty.answer("Capture which?", "\r");
    pty.answer("Write as shown?", "");
    match changed {
        (file, Some(text)) => std::fs::write(repo.join(file), text).unwrap(),
        (file, None) => std::fs::remove_file(repo.join(file)).unwrap(),
    }
    let pulled = now();
    pty.answer("Write as shown?", answer);
    assert_eq!(pty.ended().code(), Some(1), "{name}: {}", pty.text());
    let text = pty.text().split_whitespace().collect::<Vec<_>>().join(" ");
    let said = format!("{} changed while this command was running", changed.0);
    assert!(text.contains(&said), "{name}: {text}");
    assert!(text.contains("run the command again"), "{name}: {text}");
    assert_eq!(now(), pulled, "{name}");
    let again = world.heimr(&["capture", "--all", "--yes"], "xterm-256color");
    let mut pty = Pty::start(again, 100);
    assert_eq!(pty.ended().code(), Some(0), "{name}: {}", pty.text());
}

#[test]
fn a_copy_that_changed_during_the_question_is_not_overwritten() {
    let theirs = integers(&["a", "c"]);
    let dotfile = "files/home/.vtest";
    let own = "files/machines/Air/.vtest";
    for (name, answer, changed) in [
        ("dotfile", "y\r", (dotfile, Some("one\ntwo\n"))),
        ("removed", "s\r", (dotfile, None)),
        ("plist", "y\r", ("w.plist", Some(theirs.as_str()))),
        ("arrived", "h\r", (own, Some("air\n"))),
        ("deciding", "y\r", (own, Some("air\n"))),
    ] {
        capture_while_a_copy_changes(name, answer, changed);
    }
}

fn integers(keys: &[&str]) -> String {
    let body: String = keys
        .iter()
        .map(|k| format!("<key>{k}</key><integer>1</integer>"))
        .collect();
    format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{body}</dict></plist>\n")
}

fn world_with_a_domain(name: &str) -> (World, PathBuf) {
    let rel = format!("{}w.plist", "folder/".repeat(12));
    let config = format!("[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"{rel}\"\n");
    let world = World::new(name, &config);
    let file = world.0.join("repo").join(rel);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, integers(&["a"])).unwrap();
    let mac = integers(&["b", "NewKey"]);
    std::fs::write(world.0.join("domain.plist"), mac).unwrap();
    std::fs::write(
        world.0.join("bin/defaults"),
        "#!/bin/bash\nif [ \"$1\" = export ]; then cat \"$HOME/domain.plist\"; else echo \"$*\" >> \"$HOME/defaults.log\"; fi\n",
    )
    .unwrap();
    (world, file)
}

const DELETED: &str = "deletes 2 keys of dev.w";

#[test]
fn a_plan_in_a_terminal_names_the_keys_it_deletes() {
    let (world, _) = world_with_a_domain("named");
    let args = ["plan", "defaults", "--all"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 150);
    assert_eq!(pty.ended().code(), Some(2), "{}", pty.text());
    let text = pty.text();
    assert!(text.contains(DELETED), "{text}");
    assert!(text.contains("b, NewKey"), "{text}");
}

#[test]
fn a_long_recorded_value_stays_within_the_terminal() {
    let world = World::new("record", "[machine.Air]\n");
    let long = "word ".repeat(30);
    let plist = |value: &str| {
        format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>k</key><string>{value}</string></dict></plist>\n")
    };
    std::fs::write(world.0.join("before.plist"), plist("short")).unwrap();
    std::fs::write(world.0.join("after.plist"), plist(&long)).unwrap();
    let counting = "#!/bin/bash\n[ \"$1\" = export ] || exit 1\necho >> \"$HOME/reads\"\nif [ \"$(wc -l < \"$HOME/reads\")\" -gt 2 ]; then cat \"$HOME/after.plist\"; else cat \"$HOME/before.plist\"; fi\n";
    std::fs::write(world.0.join("bin/defaults"), counting).unwrap();
    let recorded = |wide: Option<&str>| {
        let _ = std::fs::remove_file(world.0.join("reads"));
        let mut args = vec!["record", "--domain", "dev.w", "--wait", "0", "--no-prompt"];
        args.extend(wide);
        let mut command = world.heimr(&args, "xterm-256color");
        command.env("NO_COLOR", "1");
        Pty::start(command, 100).output()
    };
    let text = recorded(None);
    let row = text
        .lines()
        .find(|l| l.contains("short"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(row.trim_end().chars().count() <= 100, "{row}");
    assert!(row.contains("word wo"), "{row}");
    let whole = recorded(Some("--wide"));
    assert!(whole.contains(long.trim_end()), "{whole}");
}

#[test]
fn a_key_added_to_the_file_during_the_question_is_not_deleted() {
    let (world, file) = world_with_a_domain("added");
    let args = ["apply", "defaults", "dev.w"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 150);
    let end = Instant::now() + Duration::from_secs(90);
    while !pty.text().contains("Apply 1 change?") {
        assert!(Instant::now() < end, "{}", pty.text());
        std::thread::sleep(Duration::from_millis(20));
    }
    let asked = pty.text();
    std::fs::write(&file, integers(&["a", "b"])).unwrap();
    pty.answer("Apply 1 change?", "y\r");
    let _ = pty.ended();
    assert!(asked.contains(DELETED), "{asked}");
    assert!(asked.contains("b, NewKey"), "{asked}");
    let log = std::fs::read_to_string(world.0.join("defaults.log")).unwrap();
    assert!(log.contains("import dev.w"), "{log}");
    assert!(log.contains("delete dev.w NewKey"), "{log}");
    assert!(!log.contains("delete dev.w b"), "{log}");
}

#[test]
fn a_domain_offered_in_the_list_names_the_keys_it_deletes() {
    let (world, _) = world_with_a_domain("offered");
    let args = ["apply", "defaults"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 150);
    pty.answer("p pick", "p\r");
    pty.answer("Apply which?", "\u{1b}");
    let _ = pty.ended();
    let text = pty.text();
    assert!(text.contains(DELETED), "{text}");
    assert!(text.contains("b, NewKey"), "{text}");
}

#[test]
fn a_formula_taken_off_the_list_is_not_upgraded_as_a_dependent() {
    let (text, log) = upgrade_with_a_choice("choice", " \r");
    assert!(log.contains("--formula beta"), "{log}\n{text}");
    assert!(!log.contains("alpha") && !log.contains("libdep"), "{log}");
    assert!(!log.contains("unattended=no"), "{log}");
    assert!(text.contains("because only a part was chosen"), "{text}");
}

#[test]
fn a_list_left_as_it_is_keeps_the_dependencies() {
    let (text, log) = upgrade_with_a_choice("whole", "\r");
    assert!(log.contains("--formula alpha beta libdep"), "{log}\n{text}");
    assert!(log.contains("unattended=no"), "{log}");
}

const REFUSING_BREW: &str = r#"#!/bin/bash
case "$*" in
  --version) echo 'Homebrew 7.0.2' ;;
  "info --json=v2 --installed") echo '{"formulae":[],"casks":[]}' ;;
  "info --json=v2 --cask "*) echo '{"casks":[{"token":"duo","artifacts":[{"app":["Duo.app","Duo Helper.app"]}]}]}' ;;
  "trust --json=v1") echo '{"taps":["other/tools"],"formulae":[],"casks":[],"commands":[]}' ;;
  "tap-info --json --installed") echo '[{"name":"other/tools","remote":"https://git.example/other/tools"}]' ;;
  tap) echo other/tools ;;
  "--cache --cask "*) echo "$HOME/duo.dmg" ;;
  "bundle install"*) echo 'Error: It seems there is already an App'; exit 1 ;;
esac
"#;

#[test]
fn the_question_before_a_replacement_counts_apps_like_the_table() {
    let config = "[machine.Air]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[packages]\ncasks = [{ name = \"other/tools/duo\", appdir = \"~/Applications\" }]\n";
    let world = World::new("replace", config);
    std::fs::write(world.0.join("bin/brew"), REFUSING_BREW).unwrap();
    std::fs::write(world.0.join("duo.dmg"), "").unwrap();
    for app in ["Duo.app", "Duo Helper.app"] {
        std::fs::create_dir_all(world.0.join("Applications").join(app).join("Contents")).unwrap();
    }
    let args = ["apply", "packages", "--all"];
    let mut pty = Pty::start(world.heimr(&args, "xterm-256color"), 100);
    pty.answer("y yes", "y\r");
    pty.answer("with Homebrew's?", "n\r");
    let _ = pty.ended();
    let text = pty.text();
    assert!(text.contains("Replace 2 apps with Homebrew's?"), "{text}");
    assert!(world.0.join("Applications/Duo Helper.app").exists());
}

#[test]
fn a_terminal_without_utf8_gets_only_ascii() {
    let world = world_behind("ascii");
    std::fs::write(world.0.join("slow"), "").unwrap();
    let mut command = world.heimr(&["upgrade", "--yes"], "xterm-256color");
    command.env("LANG", "C");
    let mut pty = Pty::start(command, 100);
    let _ = pty.ended();
    let text = pty.text();
    assert!(text.contains(" 2 s") || text.contains(" 3 s"), "{text:?}");
    let other: Vec<&str> = text.lines().filter(|l| !l.is_ascii()).collect();
    assert!(other.is_empty(), "{other:?}");
}

#[test]
fn extensions_can_be_taken_off_the_list_like_packages() {
    let world = world_behind("extensions");
    let code = "#!/bin/bash\necho \"$*\" >> \"$HOME/code.log\"\ncase \"$*\" in\n  --help) echo --update-extensions ;;\n  --list-extensions) echo golang.go ;;\n  --list-extensions*) echo golang.go@1.0 ;;\nesac\n";
    let path = world.0.join("bin/code");
    std::fs::write(&path, code).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut pty = Pty::start(world.heimr(&["upgrade"], "xterm-256color"), 120);
    pty.answer("and look for newer versions of 1 more?", "p\r");
    pty.answer("Upgrade which?", "\x1b[B\x1b[B \r");
    let _ = pty.ended();
    let text = pty.text();
    let read = |name: &str| std::fs::read_to_string(world.0.join(name)).unwrap_or_default();
    assert!(read("brew.log").contains("--formula alpha beta"), "{text}");
    assert!(!read("code.log").contains("--update-extensions"), "{text}");
    assert!(text.contains("1.0 installed, newest not known"), "{text}");
}

const ASKING: &str = r#"#!/bin/bash
script=$(cat)
[ "$1 $2 $3" = "-l JavaScript -" ] && [ -n "$script" ] || exit 1
app() { printf '{"id":"com.example.%s","path":"/Applications/%s.app"}' "$1" "$1"; }
if [ "$4" = set ]; then
  new=$(echo "$5" | grep -o 'Applications/[a-z]*' | cut -d/ -f2)
  case "$5" in
    *'"mailto"'*) echo "$new" > "$HOME/mailto" ;;
    *) touch "$HOME/question" ;;
  esac
fi
kinds=$(for kind in $(echo "$5" | grep -o '"http"\|"mailto"' | tr -d '"'); do
  printf '{"known":true,"app":%s},' "$(app "$(cat "$HOME/$kind")")"
done)
apps=$(for id in $(echo "$5" | grep -o 'com\.example\.[a-z]*' | cut -d. -f3); do printf '%s,' "$(app "$id")"; done)
[ -e "$HOME/question" ] && asking=1 || asking=0
printf '{"kinds":[%s],"apps":[%s],"asking":%s,"saw":false}' "${kinds%,}" "${apps%,}" "$asking"
"#;

fn world_that_asks(name: &str) -> World {
    let config = "[machine.Air]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[default_apps]\nbrowser = \"com.example.new\"\nmail = \"com.example.new\"\n";
    let world = World::new(name, config);
    std::fs::write(world.0.join("bin/osascript"), ASKING).unwrap();
    std::fs::write(world.0.join("http"), "old").unwrap();
    std::fs::write(world.0.join("mailto"), "old").unwrap();
    world
}

impl World {
    fn opens(&self, what: &str) -> String {
        let app = std::fs::read_to_string(self.0.join(what)).unwrap();
        app.trim().to_string()
    }

    fn waits_for_an_answer(&self, line: &str) -> Pty {
        let args = ["apply", "default_apps", "--all", "--yes"];
        let pty = Pty::start(self.heimr(&args, "xterm-256color"), 100);
        let end = Instant::now() + Duration::from_secs(90);
        while !pty.text().contains(line) {
            assert!(Instant::now() < end, "{}", pty.text());
            std::thread::sleep(Duration::from_millis(20));
        }
        pty
    }
}

#[test]
fn heimr_waits_until_the_question_of_macos_is_answered() {
    let world = world_that_asks("answered");
    let pty = world.waits_for_an_answer("Ctrl-C stops");
    assert_eq!(world.opens("mailto"), "new");
    std::fs::write(world.0.join("http"), "new").unwrap();
    std::fs::remove_file(world.0.join("question")).unwrap();
    let text = pty.output();
    assert!(
        text.contains("macOS asks at the screen before it changes the app for browser"),
        "{text}"
    );
    assert!(text.contains("Applied 2 of 2."), "{text}");
}

#[test]
fn what_changed_before_an_interrupted_question_can_be_taken_back() {
    let world = world_that_asks("interrupted");
    let mut pty = world.waits_for_an_answer("waiting for your answer about browser");
    unsafe { libc::kill(pty.child.id() as libc::pid_t, libc::SIGINT) };
    assert!(!pty.ended().success());
    assert_eq!(world.opens("http"), "old");
    assert_eq!(world.opens("mailto"), "new");
    std::fs::remove_file(world.0.join("question")).unwrap();
    let out = world
        .heimr(&["undo", "--yes"], "xterm-256color")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(world.opens("mailto"), "old", "{text}");
}

#[test]
fn the_list_of_default_apps_goes_to_scripts_as_json() {
    let world = world_that_asks("list");
    let run = |args: &[&str]| {
        let mut command = world.heimr(args, "xterm-256color");
        let out = command.stdin(Stdio::null()).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let rows: serde_json::Value =
        serde_json::from_str(&run(&["default-app", "list", "--json"])).unwrap();
    assert_eq!(rows[0]["kind"], "browser");
    assert_eq!(rows[0]["layer"], "shared");
    assert_eq!(rows[0]["repo"]["id"], "com.example.new");
    assert_eq!(rows[0]["mac"]["name"], "old");
    assert_eq!(rows[0]["in_sync"], false);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    run(&["default-app", "unset", "browser"]);
    run(&[
        "default-app",
        "set",
        "MAIL",
        "com.example.other",
        "--to",
        "here",
    ]);
    let rows: serde_json::Value =
        serde_json::from_str(&run(&["--json", "default-app", "list"])).unwrap();
    assert_eq!(rows[0]["kind"], "mail");
    assert_eq!(rows[0]["layer"], "machine:Air");
    assert_eq!(rows[0]["repo"]["id"], "com.example.other");
    assert_eq!(rows[1]["layer"], serde_json::Value::Null);
}
