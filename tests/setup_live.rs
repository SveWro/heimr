use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const CONFIG: &str = "[machine.Pro]\n\n[machine.Mini]\n\n[machine.Air]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n";

const SSH: &str = r#"#!/bin/bash
key=""; leave=0
while [ $# -gt 0 ]; do
  case "$1" in
    -G) echo "user git"; echo "hostname $2"; exit 0 ;;
    -O) leave=1; shift 2 ;;
    -S) shift 2 ;;
    -i) key="$2"; shift 2 ;;
    -o) shift 2 ;;
    --) shift; break ;;
    -*) shift ;;
    *) target="$1"; shift; break ;;
  esac
done
[ "$1" = "--" ] && shift
[ "$leave" = 1 ] && exit 0
case "$target" in
  git@forge.test)
    if [ -n "$key" ] && ! grep -qF "$(cut -d' ' -f1,2 "$key.pub")" "$WORLD/deploy-keys" 2>/dev/null; then
      echo "git@forge.test: Permission denied (publickey)." >&2
      exit 255
    fi
    c="$*"
    exec /bin/sh -c "git ${c#git-}"
    ;;
  me@mini) home="$WORLD/mini" ;;
  *) echo "ssh: connect to host $target port 22: Connection refused" >&2; exit 255 ;;
esac
[ $# -eq 0 ] && exit 0
export HOME="$home" HEIMR_HOME="$home"
exec /bin/zsh -f -c "$*"
"#;
const LAUNCHCTL: &str = "#!/bin/bash\nexit 0\n";
const SCUTIL: &str = "#!/bin/bash\n[ \"$1 $2\" = \"--get ComputerName\" ] || exit 1\ncase \"$HOME\" in\n  */mini) echo Mini ;;\n  */air) echo Air ;;\n  *) echo Pro ;;\nesac\n";
const SUDO: &str = "#!/bin/bash\necho \"sudo $*\" >> \"$WORLD/sudo\"\nexit 1\n";
const PBCOPY: &str = "#!/bin/bash\ncat > \"$WORLD/clipboard\"\n";
const OPEN: &str =
    "#!/bin/bash\necho \"$*\" >> \"$WORLD/opened\"\ncat \"$WORLD/clipboard\" >> \"$WORLD/deploy-keys\"\necho >> \"$WORLD/deploy-keys\"\n";

struct Terminal {
    name: String,
    input: File,
    output: Receiver<Vec<u8>>,
    child: Child,
    text: String,
}

impl Terminal {
    fn start(name: &str, mut command: Command) -> Terminal {
        let (mut master, mut slave) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 50,
            ws_col: 120,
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
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        command
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        let input = unsafe { File::from_raw_fd(master) };
        let mut reader = input.try_clone().unwrap();
        let (tx, output) = channel();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 || tx.send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
        Terminal {
            name: name.to_string(),
            input,
            output,
            child,
            text: String::new(),
        }
    }

    fn take(&mut self) {
        while let Ok(bytes) = self.output.try_recv() {
            self.text.push_str(&plain(&String::from_utf8_lossy(&bytes)));
        }
    }

    fn expect(&mut self, wanted: &str) -> String {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            self.take();
            if let Some(at) = self.text.find(wanted) {
                let upto = at + wanted.len();
                let said = self.text[..upto].to_string();
                self.text.drain(..upto);
                return said;
            }
            if Instant::now() > end {
                panic!("{}: no {wanted:?} in:\n{}", self.name, self.text);
            }
            if let Ok(bytes) = self.output.recv_timeout(Duration::from_millis(100)) {
                self.text.push_str(&plain(&String::from_utf8_lossy(&bytes)));
            }
        }
    }

    fn send(&mut self, text: &str) {
        self.input.write_all(text.as_bytes()).unwrap();
    }

    fn finish(&mut self) -> i32 {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            self.take();
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().unwrap_or(-1);
            }
            if Instant::now() > end {
                let _ = self.child.kill();
                panic!("{} did not end:\n{}", self.name, self.text);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    for d in chars.by_ref() {
                        if d.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
                Some(']') => {
                    for d in chars.by_ref() {
                        if d == '\u{7}' {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

struct World {
    dir: PathBuf,
    bin: PathBuf,
    socket: PathBuf,
}

impl World {
    fn home(&self, mac: &str) -> PathBuf {
        self.dir.join(mac)
    }

    fn env(&self, command: &mut Command, mac: &str) {
        command
            .current_dir(self.home(mac))
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", self.bin.display()),
            )
            .env("HOME", self.home(mac))
            .env("HEIMR_HOME", self.home(mac))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("TERM", "xterm-256color")
            .env("LANG", "en_US.UTF-8")
            .env("WORLD", &self.dir);
        if mac == "pro" {
            command.env("SSH_AUTH_SOCK", &self.socket);
        }
    }

    fn heimr(&self, mac: &str, machine: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        self.env(&mut command, mac);
        command
            .arg("--repo")
            .arg(self.repo(mac))
            .arg("--machine")
            .arg(machine)
            .args(args);
        command
    }

    fn repo(&self, mac: &str) -> PathBuf {
        match mac {
            "pro" => self.home(mac).join("my cfg"),
            _ => self.home(mac).join(".config/heimr/repo"),
        }
    }

    fn run(&self, mut command: Command) -> (i32, String) {
        let o = command.stdin(Stdio::null()).output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let mut command = Command::new("git");
        self.env(&mut command, "pro");
        command.current_dir(cwd).args(args);
        let (code, said) = self.run(command);
        assert_eq!(code, 0, "git {args:?}: {said}");
        said.trim().to_string()
    }

    fn fleet_file(&self) -> serde_json::Value {
        let dir = self.home("pro").join("Library/Application Support/heimr");
        let file = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("fleet-"))
                    && p.extension().is_some_and(|e| e == "json")
            })
            .expect("a fleet file");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }
}

fn tool(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
    std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn world(dir: &Path) -> World {
    let _ = std::fs::remove_dir_all(dir);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, text) in [
        ("ssh", SSH),
        ("launchctl", LAUNCHCTL),
        ("pbcopy", PBCOPY),
        ("open", OPEN),
        ("scutil", SCUTIL),
        ("sudo", SUDO),
    ] {
        tool(&bin, name, text);
    }
    std::fs::write(
        dir.join("gitconfig"),
        "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n",
    )
    .unwrap();
    let socket = PathBuf::from(format!("/tmp/heimr-live-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let world = World {
        dir: dir.to_path_buf(),
        bin: bin.clone(),
        socket,
    };
    for mac in ["pro", "mini", "air"] {
        let tools = world.home(mac).join(".cargo/bin");
        std::fs::create_dir_all(&tools).unwrap();
        symlink(env!("CARGO_BIN_EXE_heimr"), tools.join("heimr")).unwrap();
        for name in ["ssh", "launchctl", "pbcopy", "open", "scutil", "sudo"] {
            symlink(bin.join(name), tools.join(name)).unwrap();
        }
    }
    let origin = dir.join("origin.git");
    let seed = dir.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    world.git(
        dir,
        &["init", "--quiet", "--bare", &origin.to_string_lossy()],
    );
    world.git(&seed, &["init", "--quiet"]);
    std::fs::write(seed.join("heimr.toml"), CONFIG).unwrap();
    world.git(&seed, &["add", "heimr.toml"]);
    world.git(&seed, &["commit", "--quiet", "-m", "init"]);
    let url = format!("ssh://git@forge.test{}", origin.display());
    world.git(&seed, &["remote", "add", "origin", &url]);
    world.git(&seed, &["push", "--quiet", "-u", "origin", "main"]);
    for mac in ["mini", "air"] {
        std::fs::create_dir_all(world.home(mac).join(".config/heimr")).unwrap();
    }
    for mac in ["pro", "mini", "air"] {
        world.git(
            dir,
            &["clone", "--quiet", &url, &world.repo(mac).to_string_lossy()],
        );
    }
    world
}

fn key_in_agent(world: &World, name: &str) {
    let file = world.dir.join(name);
    let made = Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(made.status.success());
    let added = Command::new("/usr/bin/ssh-add")
        .arg("-q")
        .arg(&file)
        .env("SSH_AUTH_SOCK", &world.socket)
        .output()
        .unwrap();
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
}

fn over_ssh_with_a_key_from_the_list(world: &World) {
    let mut key = Terminal::start("fleet key", world.heimr("pro", "Pro", &["fleet", "key"]));
    key.expect("esc cancel");
    key.send("\u{1b}");
    assert_eq!(key.finish(), 2);
    let mut pro = Terminal::start(
        "fleet add Mini",
        world.heimr("pro", "Pro", &["fleet", "add", "Mini", "--ssh", "me@mini"]),
    );
    pro.expect("Which key signs requests");
    let list = pro.expect("esc cancel");
    assert!(list.contains("heimr fleet"), "{list}");
    assert!(list.contains("work laptop"), "{list}");
    pro.send("\r");
    pro.expect("How far may requests");
    pro.expect("esc cancel");
    pro.send("\r");
    let shown = pro.expect("Return when it is added");
    assert!(shown.contains("heimr agent Mini"), "{shown}");
    pro.send("\r");
    pro.expect("The repository takes the key");
    pro.expect("Let this key send requests in mode settings");
    pro.send("y\r");
    pro.expect("Mini takes requests");
    assert_eq!(pro.finish(), 0);
    let fleet = world.fleet_file();
    assert!(fleet["trusted"]["Mini"].as_str().is_some(), "{fleet}");
    assert!(fleet["signer"]["line"]
        .as_str()
        .unwrap()
        .ends_with("heimr fleet"));
    assert_eq!(fleet["signer"]["agent"].as_str(), None);
    let config = std::fs::read_to_string(world.repo("pro").join("heimr.toml")).unwrap();
    assert!(config.contains("ssh = \"me@mini\""), "{config}");
    let opened = std::fs::read_to_string(world.dir.join("opened")).unwrap();
    assert!(opened.contains("/settings/keys"), "{opened}");
}

fn a_request_is_signed_through_the_agent_and_answered(world: &World) {
    let (code, said) = world.run(world.heimr("mini", "Mini", &["agent", "run"]));
    assert_eq!(code, 0, "{said}");
    let mut asking = world
        .heimr(
            "pro",
            "Pro",
            &["fleet", "plan", "--machines", "Mini", "--wait", "60"],
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(70);
    while asking.try_wait().unwrap().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(700));
        world.run(world.heimr("mini", "Mini", &["agent", "run"]));
    }
    let o = asking.wait_with_output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(o.status.code(), Some(0), "{said}");
    assert!(said.contains("Nothing to apply on 1 machine"), "{said}");
    assert!(!said.contains("not trusted"), "{said}");
}

fn a_mac_without_ssh_takes_the_key_from_the_repository(world: &World) {
    let mut pro = Terminal::start(
        "fleet add Air",
        world.heimr("pro", "Pro", &["fleet", "add", "Air"]),
    );
    pro.expect("How far may requests");
    pro.expect("esc cancel");
    pro.send("\r");
    pro.expect("How does this Mac reach Air");
    pro.send("\r");
    let said = pro.expect("Return when Air is done");
    let at = said.find("SHA256:").expect("the fingerprint");
    let code: String = said[at + 7..].chars().take(12).collect();

    let setup = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        world.env(&mut command, "air");
        command.args(["--machine", "Air", "remote", "setup"]);
        command
    };
    let mut air = Terminal::start("setup with a wrong code", setup());
    let asked = air.expect("First 12 characters");
    assert!(!asked.contains("SHA256:"), "{asked}");
    air.send("WRONGCOD\r");
    air.expect("so heimr does not take");
    air.expect("Public key of the Mac");
    air.send("\r");
    assert_eq!(air.finish(), 2);
    assert!(!world
        .home("air")
        .join("Library/LaunchAgents/dev.heimr.agent.plist")
        .exists());

    let mut air = Terminal::start("setup with the right code", setup());
    air.expect("First 12 characters");
    air.send(&format!("{code}\r"));
    air.expect("esc cancel");
    air.send("\r");
    air.expect("Return when it is added");
    air.send("\r");
    air.expect("The repository takes the key");
    air.expect("Let this key send requests in mode settings");
    air.send("y\r");
    let done = air.expect("Remote control is on");
    assert!(done.contains("heimr fleet trust Air"), "{done}");
    assert!(!done.contains("--machine"), "{done}");
    assert_eq!(air.finish(), 0);

    let mut report = Command::new(env!("CARGO_BIN_EXE_heimr"));
    world.env(&mut report, "air");
    report.args(["--machine", "Air", "agent", "run"]);
    let (code, said) = world.run(report);
    assert_eq!(code, 0, "{said}");

    pro.send("\r");
    pro.expect("Does Air show the same");
    pro.send("y\r");
    pro.expect("Air takes requests");
    assert_eq!(pro.finish(), 0);
    assert!(world.fleet_file()["trusted"]["Air"].as_str().is_some());
}

fn mode_manage_starts_from_a_signed_commit(world: &World) {
    let mut pro = Terminal::start(
        "fleet add --mode manage",
        world.heimr("pro", "Pro", &["fleet", "add", "Mini", "--mode", "manage"]),
    );
    pro.expect("Make one and push it now");
    pro.send("\r");
    pro.expect("The top of the repository is a signed commit");
    pro.expect("Let this key send requests in mode manage");
    pro.send("y\r");
    pro.expect("Mini takes requests");
    assert_eq!(pro.finish(), 0);
    assert_eq!(
        world.git(&world.repo("pro"), &["log", "-1", "--format=%s"]),
        "Sign commits from here on"
    );
    assert_eq!(
        world.git(&world.repo("mini"), &["log", "-1", "--format=%s"]),
        "Sign commits from here on"
    );
    let (code, said) = world.run(world.heimr("mini", "Mini", &["agent", "run"]));
    assert_eq!(code, 0, "{said}");
    let report =
        std::fs::read_to_string(world.home("mini").join("Library/Logs/heimr/report.json")).unwrap();
    assert!(!report.contains("not signed"), "{report}");
    assert!(report.contains("\"ok\": true"), "{report}");

    let mut again = Terminal::start(
        "fleet add again",
        world.heimr("pro", "Pro", &["fleet", "add", "Mini", "--mode", "manage"]),
    );
    let said = again.expect("Mini takes requests");
    assert!(said.contains("already on"), "{said}");
    assert_eq!(again.finish(), 0);
}

#[test]
fn fleet_add_and_remote_setup_work_in_a_real_terminal() {
    let dir = std::env::temp_dir().join(format!("heimr-setup-{}", std::process::id()));
    let world = world(&dir);
    let mut agent = Command::new("/usr/bin/ssh-agent")
        .arg("-D")
        .arg("-a")
        .arg(&world.socket)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !world.socket.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    key_in_agent(&world, "work laptop");
    key_in_agent(&world, "heimr fleet");
    over_ssh_with_a_key_from_the_list(&world);
    a_request_is_signed_through_the_agent_and_answered(&world);
    a_mac_without_ssh_takes_the_key_from_the_repository(&world);
    mode_manage_starts_from_a_signed_commit(&world);
    assert!(
        !dir.join("sudo").exists(),
        "nothing asked for root: {:?}",
        std::fs::read_to_string(dir.join("sudo"))
    );
    let _ = agent.kill();
    let _ = agent.wait();
    let _ = std::fs::remove_file(&world.socket);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_sets_the_entries_it_leaves_out_apart_from_its_question() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("apply-live");
    let _ = std::fs::remove_dir_all(&dir);
    let world = World {
        bin: dir.join("bin"),
        socket: dir.join("no-agent"),
        dir,
    };
    std::fs::create_dir_all(&world.bin).unwrap();
    for (name, text) in [
        ("ssh", SSH),
        ("launchctl", LAUNCHCTL),
        ("open", OPEN),
        ("scutil", SCUTIL),
        ("sudo", SUDO),
    ] {
        tool(&world.bin, name, text);
    }
    let files = world.repo("air").join("files/home");
    std::fs::create_dir_all(&files).unwrap();
    let config = CONFIG.replace("files = false\n", "");
    std::fs::write(world.repo("air").join("heimr.toml"), config).unwrap();
    std::fs::write(files.join(".one"), "1\n").unwrap();
    let (code, said) = world.run(world.heimr("air", "Air", &["apply", "--all", "--yes"]));
    assert_eq!(code, 0, "{said}");
    std::fs::write(files.join(".one"), "2\n").unwrap();
    std::fs::write(files.join(".two"), "repo\n").unwrap();
    std::fs::write(world.home("air").join(".two"), "mac\n").unwrap();
    let mut t = Terminal::start("apply", world.heimr("air", "Air", &["apply"]));
    let said = t.expect("Apply 1 change? y yes, p pick, n no (no)");
    t.send("n\r");
    t.expect("Nothing done.");
    assert_eq!(t.finish(), 2);
    let said = said.replace("\r\n", "\n");
    assert!(
        said.contains("\n\n1 more entry differs and is left out; p offers it too\n  "),
        "{said}"
    );
    let after = said.split("p offers it too").nth(1).unwrap();
    assert!(after.contains("~/.two\n\n~ Apply 1 change?"), "{after}");
    assert!(!said.contains("--all"), "{said}");
}

fn key_file(world: &World, name: &str) -> String {
    let key = world.dir.join(name);
    let made = Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(made.status.success());
    key.to_string_lossy().into_owned()
}

fn signed_commit(world: &World, key: &str, text: &str) -> String {
    let seed = world.dir.join("seed");
    let signing = format!("user.signingkey={key}");
    world.git(&seed, &["add", "-A"]);
    let sign = ["-c", "gpg.format=ssh", "-c", &signing];
    world.git(&seed, &[&sign[..], &["commit", "-S", "-qm", text]].concat());
    world.git(&seed, &["push", "--quiet"]);
    world.git(&seed, &["rev-parse", "HEAD"])
}

fn manage_mini(world: &World, key: &str, ends: &str) -> (i32, String) {
    let public = format!("{key}.pub");
    let args = [
        "remote", "setup", "--key", &public, "--mode", "manage", "--poll", "0",
    ];
    let mut mac = Terminal::start("remote setup", world.heimr("mini", "Mini", &args));
    mac.expect("Let this key send requests in mode manage?");
    mac.send("y\r");
    let said = mac.expect(ends);
    (mac.finish(), said)
}

fn mini_on_a_signed_commit(world: &World, key: &str) {
    let (origin, mini) = (world.dir.join("origin.git"), world.repo("mini"));
    let origin = origin.to_string_lossy();
    world.git(&mini, &["remote", "set-url", "origin", &origin]);
    std::fs::write(world.dir.join("seed/notes.txt"), "one\n").unwrap();
    signed_commit(world, key, "signed");
    world.git(&mini, &["pull", "--quiet"]);
}

#[test]
fn remote_setup_leaves_open_edits_alone_and_runs_no_hook_of_the_repository() {
    let dir = std::env::temp_dir().join(format!("heimr-plain-setup-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    let (config, ran) = (dir.join("seed/heimr.toml"), dir.join("hook-ran"));
    let hooks = dir.join("seed/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = format!("#!/bin/bash\ntouch '{}'\n", ran.display());
    for name in ["post-merge", "reference-transaction"] {
        tool(&hooks, name, &hook);
    }
    mini_on_a_signed_commit(&world, &key);
    let mini = world.repo("mini");
    world.git(&mini, &["config", "merge.autoStash", "true"]);
    world.git(&mini, &["config", "core.hooksPath", "hooks"]);
    std::fs::write(&config, format!("# there\n{CONFIG}")).unwrap();
    let incoming = signed_commit(&world, &key, "there");
    let edited = format!("# here\n{CONFIG}");
    std::fs::write(mini.join("heimr.toml"), &edited).unwrap();
    let on = "Remote control is on in mode manage.";
    let (code, said) = manage_mini(&world, &key, on);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("could not catch up"), "{said}");
    let now = std::fs::read_to_string(mini.join("heimr.toml")).unwrap();
    assert_eq!(now, edited, "{said}");
    let plain = ["-c", "core.hooksPath=/dev/null"];
    let git = |args: &[&str]| world.git(&mini, &[&plain[..], args].concat());
    assert_eq!(git(&["stash", "list"]), "");
    git(&["checkout", "--quiet", "heimr.toml"]);
    let (code, said) = manage_mini(&world, &key, on);
    assert_eq!(code, 0, "{said}");
    assert_eq!(git(&["rev-parse", "HEAD"]), incoming, "{said}");
    assert!(!ran.exists(), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
