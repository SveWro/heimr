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
trap '' HUP
key=""; leave=0
while [ $# -gt 0 ]; do
  case "$1" in
    -G) echo "user git"; echo "hostname ${2#*@}"; exit 0 ;;
    -O) leave=1; shift 2 ;;
    -S) socket="$2"; shift 2 ;;
    -i) key="$2"; shift 2 ;;
    -o) shift 2 ;;
    --) shift; break ;;
    -*) shift ;;
    *) target="$1"; shift; break ;;
  esac
done
[ "$1" = "--" ] && shift
if [ "$leave" = 1 ]; then echo "$target $socket" >> "$WORLD/left"; exit 0; fi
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

fn signals_as_in_a_new_terminal() {
    for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
}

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
                signals_as_in_a_new_terminal();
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

impl Drop for Terminal {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = self.child.wait();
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
    let name = dir.file_name().unwrap().to_string_lossy();
    let socket = PathBuf::from(format!("/tmp/{name}.sock"));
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
    pro.expect("Which permissions should requests");
    pro.expect("esc cancel");
    pro.send("\u{1b}[B\r");
    let shown = pro.expect("Return when it is added");
    assert!(shown.contains("heimr agent Mini"), "{shown}");
    pro.send("\r");
    pro.expect("The repository takes the key");
    pro.expect("Let this key send requests in mode read");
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

fn adding_a_mac_again_offers_the_mode_it_has(world: &World) {
    let mut pro = Terminal::start(
        "fleet add Mini again",
        world.heimr("pro", "Pro", &["fleet", "add", "Mini"]),
    );
    pro.expect("Mini has mode read so far");
    pro.expect("Which permissions should requests");
    let list = pro.expect("esc cancel");
    let (read, settings) = (list.find("read"), list.find("settings"));
    assert!(read.is_some() && read < settings, "{list}");
    pro.send("\u{1b}");
    assert_eq!(pro.finish(), 2);
}

fn adding_macs_with_different_modes_names_the_mode_of_each(world: &World) {
    let (code, said) = world.run(world.heimr("air", "Air", &["agent", "run"]));
    assert_eq!(code, 0, "{said}");
    let mut pro = Terminal::start(
        "fleet add Mini Air",
        world.heimr("pro", "Pro", &["fleet", "add", "Mini", "Air"]),
    );
    pro.expect("Mini has mode read so far");
    pro.expect("Air has mode settings so far");
    pro.expect("Which permissions should requests");
    let list = pro.expect("esc cancel");
    assert!(list.find("settings") < list.find("read"), "{list}");
    pro.send("\u{1b}");
    assert_eq!(pro.finish(), 2);
}

fn a_mac_without_ssh_takes_the_key_from_the_repository(world: &World) {
    let mut pro = Terminal::start(
        "fleet add Air",
        world.heimr("pro", "Pro", &["fleet", "add", "Air"]),
    );
    pro.expect("Which permissions should requests");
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
    let logs = std::fs::read_dir(world.home("mini").join("Library/Logs/heimr")).unwrap();
    let report = logs
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("report-"))
        })
        .expect("the agent wrote its report");
    let report = std::fs::read_to_string(report).unwrap();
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

fn a_clone_that_is_behind_is_pulled(world: &World) {
    world.git(&world.repo("pro"), &["commit", "--quiet", "-am", "address"]);
    let mut pro = Terminal::start(
        "fleet add Node",
        world.heimr(
            "pro",
            "Pro",
            &[
                "fleet", "add", "Node", "--ssh", "me@mini", "--mode", "settings",
            ],
        ),
    );
    pro.expect("Node is not in heimr.toml yet");
    pro.send("\r");
    pro.expect("Rename it to Node");
    pro.send("n\r");
    pro.expect("Run git pull there now?");
    pro.send("\r");
    pro.expect("requests in mode settings?");
    pro.send("n\r");
    assert_eq!(pro.finish(), 2);
    let config = std::fs::read_to_string(world.repo("mini").join("heimr.toml")).unwrap();
    assert!(config.contains("[machine.Node]"), "{config}");
}

fn a_mac_on_the_old_server_gets_a_command_for_its_only_remote(world: &World) {
    let repo = world.repo("mini");
    let old = "ssh://git@old.test/me/config.git";
    world.git(&repo, &["remote", "rename", "origin", "forge"]);
    world.git(&repo, &["config", "--unset", "branch.main.remote"]);
    world.git(&repo, &["remote", "set-url", "forge", old]);
    world.git(&repo, &["config", "remote.forge.pushurl", old]);
    let mut pro = Terminal::start(
        "fleet add with the old server",
        world.heimr(
            "pro",
            "Pro",
            &["fleet", "add", "Mini", "--mode", "settings"],
        ),
    );
    pro.expect("Mini follows ssh://git@old.test/me/config.git");
    pro.expect("on the same server?");
    pro.send("\r");
    let said = pro.expect("&& git fetch");
    assert!(said.contains("git remote set-url forge ssh://"), "{said}");
    assert!(said.contains("--unset-all remote.forge.pushurl"), "{said}");
    pro.expect("Mini not set up");
    assert_eq!(pro.finish(), 1);
}

fn a_tag_named_like_the_branch_does_not_point_the_command_at_another_remote(world: &World) {
    let repo = world.repo("mini");
    let other = "ssh://git@other.test/me/config.git";
    world.git(&repo, &["config", "branch.main.remote", "forge"]);
    world.git(&repo, &["remote", "add", "origin", other]);
    world.git(&repo, &["tag", "main"]);
    let mut pro = Terminal::start(
        "fleet add with a tag named like the branch",
        world.heimr(
            "pro",
            "Pro",
            &["fleet", "add", "Mini", "--mode", "settings"],
        ),
    );
    pro.expect("Mini follows ssh://git@old.test/me/config.git");
    pro.expect("on the same server?");
    pro.send("\r");
    let said = pro.expect("&& git fetch");
    assert!(said.contains("git remote set-url forge ssh://"), "{said}");
    assert!(said.contains("--unset-all remote.forge.pushurl"), "{said}");
    pro.expect("Mini not set up");
    assert_eq!(pro.finish(), 1);
}

fn a_mac_with_another_repository_is_left_alone(world: &World) {
    let repo = world.repo("mini");
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    world.git(&repo, &["init", "--quiet"]);
    std::fs::write(repo.join("heimr.toml"), CONFIG).unwrap();
    world.git(&repo, &["add", "heimr.toml"]);
    world.git(&repo, &["commit", "--quiet", "-m", "another start"]);
    let url = "https://me:secret@forge.test/owner/film.git";
    world.git(&repo, &["remote", "add", "origin", url]);
    let mut pro = Terminal::start(
        "fleet add over another repository",
        world.heimr(
            "pro",
            "Pro",
            &["fleet", "add", "Mini", "--mode", "settings"],
        ),
    );
    let said = pro.expect("nothing was changed there");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains("forge.test/owner/film.git"), "{said}");
    assert!(!said.contains("secret"), "{said}");
    pro.expect("Mini not set up");
    assert_eq!(pro.finish(), 1);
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
    adding_a_mac_again_offers_the_mode_it_has(&world);
    a_mac_without_ssh_takes_the_key_from_the_repository(&world);
    adding_macs_with_different_modes_names_the_mode_of_each(&world);
    mode_manage_starts_from_a_signed_commit(&world);
    a_clone_that_is_behind_is_pulled(&world);
    a_mac_on_the_old_server_gets_a_command_for_its_only_remote(&world);
    a_tag_named_like_the_branch_does_not_point_the_command_at_another_remote(&world);
    a_mac_with_another_repository_is_left_alone(&world);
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
fn fleet_add_pushes_the_signed_commit_to_the_branch_it_follows() {
    let dir = std::env::temp_dir().join(format!("heimr-followed-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    let repo = world.repo("pro");
    let branch = ["checkout", "--quiet", "-b", "own", "--track", "origin/main"];
    world.git(&repo, &branch);
    let add = ["fleet", "add", "Mini", "--ssh", "me@mini"];
    let args = [&add[..], &["--mode", "manage", "--key", &key]].concat();
    let start = || Terminal::start("fleet add on own", world.heimr("pro", "Pro", &args));
    let on_main = || {
        let there = world.git(&repo, &["ls-remote", "--heads", "origin"]);
        let head = world.git(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(there, format!("{head}\trefs/heads/main"));
    };
    let mut pro = start();
    pro.expect("Make one and push it now?");
    pro.send("\r");
    pro.expect("The top of the repository is a signed commit");
    on_main();
    drop(pro);
    world.git(&repo, &["commit", "--quiet", "--allow-empty", "-m", "next"]);
    let mut pro = start();
    pro.expect("The signed commit at the top of the repository is pushed");
    on_main();
    drop(pro);
    let _ = std::fs::remove_dir_all(&dir);
}

fn with_an_earlier_key(name: &str) -> (World, String, String) {
    let dir = std::env::temp_dir().join(format!("heimr-{name}-{}", std::process::id()));
    let world = world(&dir);
    let own = key_file(&world, "own");
    let first = key_file(&world, "first");
    let choose = ["fleet", "key", "--key", &first];
    let (code, said) = world.run(world.heimr("pro", "Pro", &choose));
    assert_eq!(code, 0, "{said}");
    (world, own, first)
}

fn add_in(world: &World, target: &[&str], mode: &str, key: &str) -> Terminal {
    let args = [&["fleet", "add"], target, &["--mode", mode, "--key", key]].concat();
    Terminal::start(&args.join(" "), world.heimr("pro", "Pro", &args))
}

const MINI: [&str; 3] = ["Mini", "--ssh", "me@mini"];

fn answered(terminal: &mut Terminal, steps: &[(&str, &str)]) -> String {
    let mut said = String::new();
    for (question, answer) in steps {
        said.push_str(&terminal.expect(question));
        terminal.send(answer);
    }
    said
}

fn end_of(terminal: &mut Terminal) -> (i32, String) {
    let code = terminal.finish();
    terminal.take();
    let words = terminal.text.split_whitespace().collect::<Vec<_>>();
    (code, words.join(" "))
}

fn old_server(world: &World) -> String {
    let old = world.dir.join("old.git");
    let origin = world.dir.join("origin.git");
    let (origin, old) = (origin.to_string_lossy(), old.to_string_lossy());
    let clone = ["clone", "--quiet", "--bare", &origin, &old];
    world.git(&world.dir, &clone);
    format!("ssh://git@forge.test{old}")
}

#[test]
fn fleet_add_checks_where_this_mac_pushes_for_a_mac_without_a_copy() {
    let (world, own, _) = with_an_earlier_key("pushes-new");
    let old = old_server(&world);
    let repo = world.repo("pro");
    world.git(&repo, &["config", "remote.origin.pushurl", &old]);
    std::fs::remove_dir_all(world.repo("mini")).unwrap();
    let before = world.git(&repo, &["ls-remote", &old]);
    let by_ssh: [(&str, &str); 1] = [("same server?", "n\r")];
    let by_hand = [("Return if it does not", "\r"), by_ssh[0]];
    for (target, steps) in [(&MINI[..], &by_ssh[..]), (&MINI[..1], &by_hand[..])] {
        let mut pro = add_in(&world, target, "settings", &own);
        let said = answered(&mut pro, steps);
        assert!(said.contains("This Mac pushes to"), "{said}");
        assert!(said.contains("and it follows"), "{said}");
        let (code, said) = end_of(&mut pro);
        assert_eq!(code, 1, "{said}");
        assert!(
            said.contains("config --unset-all remote.origin.pushurl"),
            "{said}"
        );
        assert!(!said.contains("takes requests from this Mac"), "{said}");
    }
    assert_eq!(world.git(&repo, &["ls-remote", &old]), before);
    assert!(!world.repo("mini").exists());
    let _ = std::fs::remove_dir_all(&world.dir);
}

#[test]
fn fleet_add_asks_git_where_both_macs_push() {
    let (world, own, _) = with_an_earlier_key("pushes-rules");
    let old = old_server(&world);
    let url = world.git(&world.repo("pro"), &["config", "remote.origin.url"]);
    let short = url.replace("ssh://git@forge.test/", "forge:");
    let mini = world.repo("mini");
    let rule = "url.ssh://git@forge.test/.insteadOf";
    world.git(&mini, &["config", rule, "forge:"]);
    world.git(&mini, &["config", "remote.origin.pushurl", &short]);
    let mut pro = add_in(&world, &MINI, "settings", &own);
    let said = pro.expect("Return when it is added");
    assert!(!said.contains("same server"), "{said}");
    drop(pro);
    world.git(&mini, &["config", "--unset", "remote.origin.pushurl"]);

    let rule = format!("url.{old}.pushInsteadOf");
    for (mac, whose) in [("mini", "Mini pushes to"), ("pro", "This Mac pushes to")] {
        let repo = world.repo(mac);
        world.git(&repo, &["config", &rule, &url]);
        let mut pro = add_in(&world, &MINI, "settings", &own);
        let said = answered(&mut pro, &[("same server?", "n\r")]);
        assert!(said.contains(whose), "{said}");
        assert_eq!(pro.finish(), 1);
        pro.take();
        let lines = pro.text.lines().map(str::trim);
        let way = lines.into_iter().find(|l| l.contains("--replace-all"));
        let way = way.expect("a command").trim_end_matches(" && git fetch");
        let mut command = Command::new("/bin/sh");
        world.env(&mut command, mac);
        command.args(["-c", way]);
        let (code, said) = world.run(command);
        assert_eq!(code, 0, "{way}: {said}");
        let pushes = ["remote", "get-url", "--push", "--all", "origin"];
        assert_eq!(world.git(&repo, &pushes), url);
    }
    let mut pro = add_in(&world, &MINI, "settings", &own);
    let said = pro.expect("requests in mode settings?");
    assert!(!said.contains("same server"), "{said}");
    drop(pro);
    let _ = std::fs::remove_dir_all(&world.dir);
}

const SIGN_NOW: (&str, &str) = ("Make one and push it now?", "\r");
const ADDED: (&str, &str) = ("Return when it is added", "\r");
const REFUSED: (&str, &str) = ("requests in mode manage?", "n\r");

#[test]
fn a_refused_fleet_add_leaves_signing_settings_chosen_meanwhile() {
    let (world, own, first) = with_an_earlier_key("chosen");
    let repo = world.repo("pro");
    for (name, value, left, steps) in [
        (
            "user.signingkey",
            "/my/key",
            ["ssh", "/my/key", ""],
            &[SIGN_NOW, ADDED][..],
        ),
        (
            "commit.gpgsign",
            "false",
            ["", first.as_str(), "false"],
            &[SIGN_NOW],
        ),
    ] {
        for name in SIGNING {
            let mut unset = Command::new("git");
            world.env(&mut unset, "pro");
            unset.current_dir(&repo).args(["config", "--unset", name]);
            world.run(unset);
        }
        world.git(&repo, &["config", "user.signingkey", &first]);
        let mut pro = add_in(&world, &MINI, "manage", &own);
        answered(&mut pro, steps);
        pro.expect(REFUSED.0);
        world.git(&repo, &["config", name, value]);
        pro.send(REFUSED.1);
        let (code, said) = end_of(&mut pro);
        assert_eq!(code, 2, "{said}");
        assert_eq!(signing(&world), left, "{said}");
        let kept = format!("{name} changed in the settings of this repository");
        assert!(said.contains(&kept), "{said}");
        world.git(&repo, &["checkout", "--quiet", "heimr.toml"]);
        let unsigned = [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "next",
        ];
        world.git(&repo, &unsigned);
        world.git(&repo, &["push", "--quiet"]);
    }
    let _ = std::fs::remove_dir_all(&world.dir);
}

#[test]
fn a_refused_fleet_add_names_only_commits_that_carry_the_key() {
    let (world, own, _) = with_an_earlier_key("carry");
    never_pushed(&world);
    let repo = world.repo("pro");
    let without = CONFIG.replace("[machine.Mini]\n", "");
    std::fs::write(repo.join("heimr.toml"), without).unwrap();
    world.git(&repo, &["commit", "--quiet", "-am", "without"]);
    std::fs::write(repo.join("heimr.toml"), CONFIG).unwrap();
    let mut pro = add_in(&world, &MINI, "manage", &own);
    let copy = ("has no copy of the repository", "\r");
    answered(
        &mut pro,
        &[("push now", "\r"), SIGN_NOW, ADDED, copy, REFUSED],
    );
    let (code, said) = end_of(&mut pro);
    assert_eq!(code, 2, "{said}");
    let head = world.git(&repo, &["rev-parse", "HEAD"]);
    let named = format!("warning: commit {} is signed with own", &head[..7]);
    assert!(said.contains(&named), "{said}");
    let _ = std::fs::remove_dir_all(&world.dir);
}

#[test]
fn a_refused_fleet_add_names_a_pushed_commit_without_an_upstream() {
    let (world, own, _) = with_an_earlier_key("no-upstream");
    let repo = world.repo("pro");
    let key = format!("user.signingkey={own}");
    let sign = [
        "-c",
        "gpg.format=ssh",
        "-c",
        &key,
        "commit",
        "-S",
        "--allow-empty",
    ];
    world.git(&repo, &[&sign[..], &["-qm", "signed"]].concat());
    world.git(&repo, &["branch", "--unset-upstream"]);
    let mut pro = add_in(&world, &MINI, "manage", &own);
    answered(&mut pro, &[ADDED, REFUSED]);
    let (code, said) = end_of(&mut pro);
    assert_eq!(code, 2, "{said}");
    let head = world.git(&repo, &["rev-parse", "HEAD"]);
    let there = world.git(&repo, &["ls-remote", "origin", "main"]);
    assert!(there.starts_with(&head), "{there}");
    let named = format!("commit {} is signed with own", &head[..7]);
    assert!(said.contains(&named), "{said}");
    assert!(said.contains("remains on origin"), "{said}");
    let _ = std::fs::remove_dir_all(&world.dir);
}

#[test]
fn fleet_add_sends_nothing_that_was_staged_or_committed_while_it_asked() {
    let (world, own, _) = with_an_earlier_key("committed");
    let repo = world.repo("pro");
    let on_origin = || world.git(&repo, &["ls-remote", "--heads", "origin", "main"]);
    let before = on_origin();
    let stops = |(target, mode): (&[&str], &str), question: &str, commits: bool| {
        let mut pro = add_in(&world, target, mode, &own);
        pro.expect(question);
        std::fs::write(repo.join("notes.txt"), question).unwrap();
        world.git(&repo, &["add", "notes.txt"]);
        if commits {
            world.git(&repo, &["commit", "--quiet", "-m", "private"]);
        }
        pro.send("y\r");
        let (code, said) = end_of(&mut pro);
        assert_eq!(code, 1, "{question}: {said}");
        let why = match commits {
            true => "the commit at the top of this repository changed while heimr was asking",
            false => "files are staged in this repository (notes.txt)",
        };
        assert!(said.contains(why), "{question}: {said}");
        assert_eq!(on_origin(), before, "{question}");
        world.git(&repo, &["reset", "--quiet", "--hard"]);
    };
    let new = ["Air2", "--ssh", "me@air2"];
    stops((&MINI, "manage"), SIGN_NOW.0, false);
    stops((&MINI, "manage"), SIGN_NOW.0, true);
    world.git(&repo, &["reset", "--quiet", "--hard", "origin/main"]);
    stops((&new, "settings"), "finds its section", true);
    world.git(&repo, &["reset", "--quiet", "--hard", "origin/main"]);
    let section = format!("{CONFIG}\n[machine.Air2]\n");
    std::fs::write(repo.join("heimr.toml"), section).unwrap();
    world.git(&repo, &["commit", "--quiet", "-am", "a section"]);
    stops((&new, "settings"), "Push now", true);
    world.git(&repo, &["reset", "--quiet", "--hard", "origin/main"]);
    let key = format!("user.signingkey={own}");
    let sign = [
        "-c",
        "gpg.format=ssh",
        "-c",
        &key,
        "commit",
        "-S",
        "--allow-empty",
    ];
    for name in ["one", "two"] {
        world.git(&repo, &[&sign[..], &["-qm", name]].concat());
    }
    stops((&MINI, "manage"), "Push them all now?", true);
    let _ = std::fs::remove_dir_all(&world.dir);
}

fn cancelled_at_the_modes(world: &World, name: &str, key: &str, note: &str) -> String {
    let args = ["fleet", "add", name, "--key", key];
    let mut pro = Terminal::start(note, world.heimr("pro", "Pro", &args));
    pro.expect(note);
    pro.expect("Which permissions should requests");
    let list = pro.expect("esc cancel");
    pro.send("\u{1b}");
    assert_eq!(pro.finish(), 2);
    list
}

#[test]
fn fleet_add_says_when_the_mode_so_far_is_capped_or_not_known() {
    let dir = std::env::temp_dir().join(format!("heimr-sofar-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    let repo = world.repo("pro");
    let add = ["fleet", "add", "Mini", "--ssh", "me@mini"];
    let args = [&add[..], &["--mode", "manage", "--key", &key]].concat();
    let mut pro = Terminal::start("fleet add in manage", world.heimr("pro", "Pro", &args));
    for (question, answer) in [
        ("Make one and push it now?", "\r"),
        ("Return when it is added", "\r"),
        ("requests in mode manage?", "y\r"),
        ("Mini takes requests", ""),
    ] {
        pro.expect(question);
        pro.send(answer);
    }
    assert_eq!(pro.finish(), 0);
    let config = std::fs::read_to_string(repo.join("heimr.toml")).unwrap();
    for (cap, first) in [
        ("settings", "settings"),
        ("read", "settings"),
        ("", "manage"),
    ] {
        let capped = format!("{config}\n[automation]\nremote = \"{cap}\"\n");
        let text = if cap.is_empty() { &config } else { &capped };
        std::fs::write(repo.join("heimr.toml"), text).unwrap();
        world.git(&repo, &["commit", "--quiet", "-am", "a cap"]);
        world.git(&repo, &["push", "--quiet"]);
        world.run(world.heimr("mini", "Mini", &["agent", "run"]));
        world.run(world.heimr("mini", "Mini", &["agent", "run"]));
        let note = match cap {
            "" => "Mini has mode manage so far".to_string(),
            cap => format!("Mini has mode {cap} so far, and remote under [automation]"),
        };
        let list = cancelled_at_the_modes(&world, "Mini", &key, &note);
        let at = |mode: &str| list.find(&format!("{mode} ")).expect(mode);
        let others = ["settings", "read", "manage"].into_iter();
        let others: Vec<usize> = others.filter(|m| *m != first).map(at).collect();
        assert!(others.iter().all(|o| at(first) < *o), "{cap}: {list}");
        if !cap.is_empty() {
            let add = ["fleet", "add", "Mini", "--key", &key];
            let mut pro = Terminal::start(cap, world.heimr("pro", "Pro", &add));
            let lower =
                format!("Mini may allow more than heimr.toml does. Lower that to mode {first}?");
            answered(&mut pro, &[("esc cancel", "\r"), (&lower, "\r")]);
            assert_eq!(pro.finish(), 2, "{cap}");
            let status = world.heimr("mini", "Mini", &["remote", "status"]);
            let (_, said) = world.run(status);
            assert!(said.contains("allowed mode manage"), "{said}");
            assert!(!said.contains("allowed mode settings"), "{said}");
        }
    }
    let rename = ["machine", "rename", "Mini", "Studio", "--yes"];
    let (code, said) = world.run(world.heimr("pro", "Pro", &rename));
    assert_eq!(code, 0, "{said}");
    let (code, said) = world.run(world.heimr("pro", "Pro", &["commit", "--push"]));
    assert_eq!(code, 0, "{said}");
    cancelled_at_the_modes(&world, "Studio", &key, "Studio has mode manage so far");
    let nowhere = "ssh://git@nowhere.test/me/config.git";
    world.git(&repo, &["remote", "set-url", "origin", nowhere]);
    let unknown = "heimr cannot determine the mode Studio has so far";
    cancelled_at_the_modes(&world, "Studio", &key, unknown);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fleet_add_names_the_step_that_shares_a_repository_first() {
    let dir = std::env::temp_dir().join(format!("heimr-unshared-{}", std::process::id()));
    let world = world(&dir);
    never_pushed(&world);
    let key = key_file(&world, "own");
    let repo = world.repo("pro");
    let refused = |way: &str| {
        for mode in ["manage", "settings"] {
            let add = ["fleet", "add", "Mini", "--ssh", "me@mini"];
            let args = [&add[..], &["--mode", mode, "--key", &key]].concat();
            let mut pro = Terminal::start(way, world.heimr("pro", "Pro", &args));
            let said = pro.expect("commit --push");
            assert_eq!(pro.finish(), 1);
            let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(said.contains(way), "{said}");
            assert!(!said.contains("fatal"), "{said}");
            assert!(!said.contains("along with it"), "{said}");
        }
    };
    world.git(&repo, &["update-ref", "-d", "HEAD"]);
    refused("nothing is committed in this repository yet");
    world.git(&repo, &["remote", "remove", "origin"]);
    refused("remote add origin <url>");
    let _ = std::fs::remove_dir_all(&dir);
}

fn never_pushed(world: &World) {
    let origin = world.dir.join("new.git");
    world.git(
        &world.dir,
        &["init", "--quiet", "--bare", &origin.to_string_lossy()],
    );
    let url = format!("ssh://git@forge.test{}", origin.display());
    for mac in ["pro", "mini"] {
        let repo = world.repo(mac);
        std::fs::remove_dir_all(&repo).unwrap();
        world.git(
            &world.dir,
            &["clone", "--quiet", &url, &repo.to_string_lossy()],
        );
    }
    let repo = world.repo("pro");
    std::fs::write(repo.join("heimr.toml"), CONFIG).unwrap();
    world.git(&repo, &["add", "heimr.toml"]);
    world.git(&repo, &["commit", "--quiet", "-m", "start"]);
}

fn a_repository_that_was_never_pushed_goes_out_first(world: &World, key: &str, mode: &str) {
    never_pushed(world);
    let mut pro = Terminal::start(
        "fleet add from a repository without a push",
        world.heimr(
            "pro",
            "Pro",
            &[
                "fleet", "add", "Mini", "--ssh", "me@mini", "--mode", mode, "--key", key,
            ],
        ),
    );
    pro.expect("The branch main is not on origin yet");
    pro.send("\r");
    pro.expect("Pushed to origin/main");
    if mode == "manage" {
        pro.expect("Make one and push it now?");
        pro.send("\r");
    }
    pro.expect("Requests from this Mac are signed with own");
    pro.expect("Return when it is added");
    pro.send("\r");
    pro.expect("The repository takes the key");
    pro.expect("has no copy of the repository");
    pro.send("\r");
    pro.expect("Repository ready");
    pro.expect(&format!("requests in mode {mode}"));
    pro.send("y\r");
    pro.expect("Mini takes requests");
    assert_eq!(pro.finish(), 0);
    let config = std::fs::read_to_string(world.repo("mini").join("heimr.toml")).unwrap();
    assert_eq!(config, CONFIG);
}

fn an_unpushed_section_takes_nothing_else_along(world: &World, key: &str) {
    let repo = world.repo("pro");
    let add = ["fleet", "add", "Air2", "--mode", "settings", "--key", key];
    let config = repo.join("heimr.toml");
    let before = std::fs::read_to_string(&config).unwrap() + "\n# the end\n";
    std::fs::write(&config, &before).unwrap();
    world.git(&repo, &["commit", "--quiet", "-am", "private work"]);
    let head = world.git(&repo, &["rev-parse", "HEAD"]);
    let section = "\n[machine.Air2]\nssh = \"me@air2\"\n";
    let setting = "\n[defaults.\"com.apple.finder\"]\nShowPathbar = true\n";
    std::fs::write(&config, format!("{before}{section}{setting}")).unwrap();
    let mut pro = Terminal::start(
        "fleet add with other changes",
        world.heimr("pro", "Pro", &add),
    );
    let said = pro.expect("are not committed yet");
    assert!(said.contains("changes to heimr.toml"), "{said}");
    assert_eq!(pro.finish(), 1);
    std::fs::write(&config, format!("{before}{section}")).unwrap();
    std::fs::write(repo.join("notes.txt"), "private\n").unwrap();
    world.git(&repo, &["add", "notes.txt"]);
    let mut pro = Terminal::start(
        "fleet add with a staged file",
        world.heimr("pro", "Pro", &add),
    );
    pro.expect("changes to notes.txt are not committed yet");
    assert_eq!(pro.finish(), 1);
    world.git(&repo, &["rm", "--quiet", "--cached", "notes.txt"]);
    assert_eq!(world.git(&repo, &["rev-parse", "HEAD"]), head);

    let mut pro = Terminal::start(
        "fleet add with a waiting commit",
        world.heimr("pro", "Pro", &add),
    );
    let said = pro.expect("not on origin yet?");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        joined.contains("Commit [machine.Air2] and push now; the push also sends 1 commit"),
        "{said}"
    );
    pro.send("n\r");
    assert_eq!(pro.finish(), 2);
    world.git(&repo, &["commit", "--quiet", "-am", "more"]);
    let mut pro = Terminal::start(
        "fleet add with a section in a commit",
        world.heimr("pro", "Pro", &add),
    );
    let said = pro.expect("not on origin yet?");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        joined.contains("Push now; the push sends 2 commits of this Mac"),
        "{said}"
    );
    pro.send("n\r");
    assert_eq!(pro.finish(), 2);
}

fn a_branch_without_a_push_needs_none_for_a_pushed_section(world: &World, key: &str) {
    let repo = world.repo("pro");
    let config = repo.join("heimr.toml");
    world.git(&repo, &["checkout", "--quiet", "-b", "aside"]);
    std::fs::write(&config, "[machine.Pro]\n").unwrap();
    world.git(&repo, &["commit", "--quiet", "-am", "aside"]);
    world.git(&repo, &["push", "--quiet", "origin", "aside"]);
    world.git(&repo, &["checkout", "--quiet", "-b", "feature", "main"]);
    let add = |machine: &str| {
        let args = [
            "fleet", "add", machine, "--ssh", "me@mini", "--mode", "settings", "--key", key,
        ];
        Terminal::start(
            &format!("fleet add {machine} on a local branch"),
            world.heimr("pro", "Pro", &args),
        )
    };
    for (default, step) in [
        ("--auto", "Return when it is added"),
        ("--delete", "Let this key send requests"),
    ] {
        world.git(&repo, &["remote", "set-head", "origin", default]);
        let mut pro = add("Mini");
        let said = pro.expect(step);
        assert!(!said.contains("not on origin"), "{said}");
        assert!(!said.contains("ush now"), "{said}");
        if default == "--auto" {
            pro.send("\r");
            pro.expect("Let this key send requests");
        }
        pro.send("n\r");
        assert_eq!(pro.finish(), 2);
        world.git(&repo, &["checkout", "--quiet", "heimr.toml"]);
    }
    let mut pro = add(".git");
    pro.expect("belongs to Git");
    assert_eq!(pro.finish(), 2);
    let mut pro = add("Air2");
    let said = pro.expect("finds its section?");
    assert!(said.contains("Air2 is not in heimr.toml yet"), "{said}");
    pro.send("n\r");
    assert_eq!(pro.finish(), 2);
    std::fs::write(&config, format!("{CONFIG}\n[machine.Air2]\n")).unwrap();
    world.git(&repo, &["commit", "--quiet", "-am", "section"]);
    std::fs::write(repo.join("notes.txt"), "more\n").unwrap();
    world.git(&repo, &["add", "notes.txt"]);
    world.git(&repo, &["commit", "--quiet", "-m", "notes"]);
    let mut pro = add("Air2");
    let said = pro.expect("not on origin yet?");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains("not in the pushed repository"), "{said}");
    assert!(joined.contains("the push sends 2 commits"), "{said}");
    pro.send("n\r");
    assert_eq!(pro.finish(), 2);
    let there = world.git(&repo, &["ls-remote", "--heads", "origin"]);
    assert!(!there.contains("feature"), "{there}");
}

fn the_stored_key_changes_only_after_the_section_went_out(world: &World, key: &str) {
    let first = key_file(world, "first");
    let (code, said) = world.run(world.heimr("pro", "Pro", &["fleet", "key", "--key", &first]));
    assert_eq!(code, 0, "{said}");
    let stored = |name: &str| {
        let fleet = world.fleet_file();
        assert!(
            fleet["signer"]["line"].as_str().unwrap().ends_with(name),
            "{fleet}"
        );
    };
    let add = || {
        let args = [
            "fleet", "add", "Air2", "--ssh", "me@air2", "--mode", "settings", "--key", key,
        ];
        Terminal::start("fleet add with a new key", world.heimr("pro", "Pro", &args))
    };
    let repo = world.repo("pro");
    let config = repo.join("heimr.toml");
    for (text, question) in [
        (CONFIG.to_string(), "finds its section?"),
        (
            format!("{CONFIG}\n[machine.Air2]\n"),
            "Commit [machine.Air2] and push now?",
        ),
    ] {
        std::fs::write(&config, text).unwrap();
        let mut pro = add();
        pro.expect(question);
        stored("first");
        pro.send("\u{3}");
        assert_ne!(pro.finish(), 0);
        stored("first");
    }
    let url = world.git(&repo, &["remote", "get-url", "origin"]);
    let broken = url.replace("forge.test", "nowhere.test");
    world.git(&repo, &["remote", "set-url", "origin", &broken]);
    let mut pro = add();
    pro.expect("Commit [machine.Air2] and push now?");
    pro.send("\r");
    assert_eq!(pro.finish(), 1);
    stored("first");
    world.git(&repo, &["remote", "set-url", "origin", &url]);
    let mut pro = add();
    pro.expect("Push now?");
    stored("first");
    pro.send("\r");
    pro.expect("Requests from this Mac are signed with own");
    pro.expect("Macs that allow the old key");
    pro.expect("s if that comes later");
    pro.send("s\r");
    pro.finish();
    stored("own");
}

fn a_change_made_during_the_question_stays_here(world: &World, key: &str) {
    let repo = world.repo("pro");
    let (config, dotfile) = (repo.join("heimr.toml"), repo.join("files/zshrc"));
    std::fs::create_dir_all(repo.join("files")).unwrap();
    std::fs::write(&dotfile, "one\n").unwrap();
    world.git(&repo, &["add", "files/zshrc"]);
    world.git(&repo, &["commit", "--quiet", "-m", "dotfile"]);
    world.git(&repo, &["push", "--quiet"]);
    let head = world.git(&repo, &["rev-parse", "HEAD"]);
    let add = ["fleet", "add", "Air2", "--ssh", "me@air2"];
    let args = [&add[..], &["--mode", "settings", "--key", key]].concat();
    let section = format!("{CONFIG}\n[machine.Air2]\n");
    for (text, question) in [
        (CONFIG, "finds its section?"),
        (&section, "Commit [machine.Air2] and push now?"),
    ] {
        let setting = format!("{text}\n[defaults.\"com.apple.finder\"]\nShowPathbar = true\n");
        for (file, change, said) in [
            (&config, setting.as_str(), "changed while this command"),
            (&dotfile, "half\n", "changes to files/zshrc are not"),
        ] {
            std::fs::write(&config, text).unwrap();
            let mut pro = Terminal::start(said, world.heimr("pro", "Pro", &args));
            pro.expect(question);
            std::fs::write(file, change).unwrap();
            pro.send("\r");
            pro.expect(said);
            assert_eq!(pro.finish(), 1);
            assert_eq!(std::fs::read_to_string(file).unwrap(), change);
            for at in ["HEAD", "origin/main"] {
                assert_eq!(world.git(&repo, &["rev-parse", at]), head, "{at}");
            }
            world.git(&repo, &["checkout", "--quiet", "HEAD", "--", "."]);
        }
    }
}

#[test]
fn fleet_add_stops_when_a_file_changes_while_it_asks() {
    let dir = std::env::temp_dir().join(format!("heimr-meanwhile-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    a_change_made_during_the_question_stays_here(&world, &key);
    let _ = std::fs::remove_dir_all(&dir);
}

const SIGNING: [&str; 3] = ["gpg.format", "user.signingkey", "commit.gpgsign"];

fn signing(world: &World) -> [String; 3] {
    let set = world.git(&world.repo("pro"), &["config", "--local", "--list"]);
    SIGNING.map(|name| {
        let held = set.lines().find_map(|l| l.strip_prefix(name));
        held.unwrap_or_default().trim_start_matches('=').to_string()
    })
}

fn refused_in_manage(
    world: &World,
    (target, key): (&[&str], &str),
    steps: &[(&str, &str)],
    ends: &str,
) -> String {
    let add = ["fleet", "add"];
    let args = [&add, target, &["--mode", "manage", "--key", key]].concat();
    let mut pro = Terminal::start("a refused fleet add", world.heimr("pro", "Pro", &args));
    let mut said = String::new();
    for (question, answer) in steps {
        said.push_str(&pro.expect(question));
        pro.send(answer);
    }
    said.push_str(&pro.expect(ends));
    assert_eq!(pro.finish(), 2);
    let signer = world.fleet_file()["signer"]["line"].to_string();
    assert!(signer.contains("first"), "{signer}");
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn a_no_puts_back_the_key_and_the_signing_of_git(world: &World, key: &str) {
    let first = key_file(world, "first");
    let (code, said) = world.run(world.heimr("pro", "Pro", &["fleet", "key", "--key", &first]));
    assert_eq!(code, 0, "{said}");
    let repo = world.repo("pro");
    let make = ("Make one and push it now?", "\r");
    let there = ("Let this key send requests in mode manage?", "n\r");
    let mini = ["Mini", "--ssh", "me@mini"];
    let added = ("Return when it is added", "\r");
    let said = refused_in_manage(
        world,
        (&mini, key),
        &[make, added, there],
        "Mini unchanged.",
    );
    world.git(&repo, &["checkout", "--quiet", "heimr.toml"]);
    assert_eq!(signing(world), ["", "", ""]);
    assert!(
        said.contains("Git has its earlier settings for signing commits"),
        "{said}"
    );
    let made = world.git(&repo, &["rev-parse", "HEAD"]);
    assert!(
        said.contains(&format!("commit {} is signed with own", &made[..7])),
        "{said}"
    );
    assert!(said.contains("remains on origin"), "{said}");

    let held = ["ssh", first.as_str(), "true"];
    for (name, value) in SIGNING.iter().zip(held) {
        world.git(&repo, &["config", "--local", name, value]);
    }
    let studio = ["Air2", "--ssh", "me@air2"];
    let section = ("finds its section?", "n\r");
    let said = refused_in_manage(world, (&studio, key), &[section], "Nothing changed.");
    assert_eq!(signing(world), held);
    assert!(!said.contains("remains on origin"), "{said}");

    world.git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "by first"],
    );
    world.git(&repo, &["push", "--quiet"]);
    let steps = [make, section];
    let said = refused_in_manage(world, (&studio, key), &steps, "No Mac was added.");
    assert_eq!(signing(world), held);
    assert!(said.contains("remains on origin"), "{said}");
}

#[test]
fn a_refused_fleet_add_leaves_the_keys_as_they_were() {
    let dir = std::env::temp_dir().join(format!("heimr-refused-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    a_no_puts_back_the_key_and_the_signing_of_git(&world, &key);
    let _ = std::fs::remove_dir_all(&dir);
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

#[test]
fn fleet_add_pushes_the_repository_before_the_other_mac_clones_it() {
    for mode in ["settings", "manage"] {
        let name = format!("heimr-unpushed-{mode}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let world = world(&dir);
        let key = key_file(&world, "own");
        a_repository_that_was_never_pushed_goes_out_first(&world, &key, mode);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn fleet_add_names_what_goes_out_with_a_section() {
    let dir = std::env::temp_dir().join(format!("heimr-section-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    an_unpushed_section_takes_nothing_else_along(&world, &key);
    let _ = std::fs::remove_dir_all(&dir);
}

fn line_in(path: &Path) -> String {
    let end = Instant::now() + Duration::from_secs(90);
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if text.ends_with('\n') || Instant::now() > end {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn fleet_add_closes_its_connection_when_it_is_interrupted() {
    let dir = std::env::temp_dir().join(format!("heimr-closing-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    let args = [
        "fleet", "add", "Mini", "--ssh", "me@mini", "--mode", "settings", "--key", &key,
    ];
    for (question, by_key) in [
        ("Return when it is added", true),
        ("Let this key send requests in mode settings?", false),
    ] {
        let mut pro = Terminal::start("fleet add", world.heimr("pro", "Pro", &args));
        pro.expect(question);
        assert!(!dir.join("left").exists());
        if by_key {
            pro.send("\u{3}");
        } else {
            unsafe { libc::kill(pro.child.id() as libc::pid_t, libc::SIGTERM) };
        }
        assert_eq!(pro.finish(), -1, "ended by the signal");
        let left = line_in(&dir.join("left"));
        assert_eq!(left.lines().count(), 1, "{left:?}");
        let (target, socket) = left.trim().split_once(' ').unwrap();
        assert_eq!(target, "me@mini");
        let folder = Path::new(socket).parent().unwrap();
        assert!(folder.to_string_lossy().contains("heimr-ssh-"), "{left}");
        assert!(!folder.exists(), "{left}");
        std::fs::remove_file(dir.join("left")).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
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

fn signer_line(key: &str) -> String {
    let line = std::fs::read_to_string(format!("{key}.pub")).unwrap();
    format!("me namespaces=\"git\" {line}")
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

fn setup_with_a_tracked_list(world: &World, list: &Path, absent: bool, adds: bool) {
    let [old, new] = ["old", "new"].map(|name| key_file(world, name));
    let (seed, mini) = (world.dir.join("seed"), world.repo("mini"));
    let origin = world.dir.join("origin.git");
    let origin = origin.to_string_lossy();
    world.git(&mini, &["remote", "set-url", "origin", &origin]);
    let tracked = mini.join("trust/signers");
    std::fs::create_dir_all(seed.join("trust")).unwrap();
    std::fs::write(seed.join("trust/signers"), signer_line(&old)).unwrap();
    let before = signed_commit(world, &old, "list");
    world.git(&mini, &["pull", "--quiet"]);
    if !list.exists() {
        symlink(&tracked, list).unwrap();
    }
    let install = ["agent", "install", "--signers", &list.to_string_lossy()];
    let (code, said) = world.run(world.heimr("mini", "Mini", &install));
    assert_eq!(code, 0, "{said}");
    let head = || world.git(&mini, &["rev-parse", "HEAD"]);
    let changed = || world.git(&mini, &["status", "--porcelain"]);
    let then = if adds {
        &new
    } else {
        &key_file(world, "third")
    };
    let listed = signer_line(&old) + &signer_line(then);
    std::fs::write(seed.join("trust/signers"), listed).unwrap();
    let signer = if absent { &new } else { &old };
    let incoming = signed_commit(world, signer, "more keys");

    let setup = |ends: &str| manage_mini(world, &new, ends);
    tool(&world.bin, "launchctl", "#!/bin/bash\nexit 5\n");
    let (code, said) = setup("remote control remains unchanged");
    assert_eq!(code, 1, "{said}");
    assert_eq!((head(), changed()), (before, String::new()), "{said}");
    assert!(!said.contains("could not be restored"), "{said}");
    tool(&world.bin, "launchctl", LAUNCHCTL);
    if absent {
        std::fs::remove_file(&tracked).unwrap();
    }
    let (code, said) = setup("Remote control is on in mode manage.");
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("could not catch up"), "{said}");
    assert_eq!(head(), incoming, "{said}");
    let trusted = std::fs::read_to_string(&tracked).unwrap();
    let blob = signer_line(&new);
    let blob = blob.split_whitespace().nth(3).unwrap();
    assert_eq!(trusted.matches(blob).count(), 1, "{trusted}");
    assert_eq!(changed().is_empty(), adds, "{}", changed());

    std::fs::write(seed.join("notes.txt"), "later\n").unwrap();
    let later = signed_commit(world, &new, "later");
    let (code, said) = world.run(world.heimr("mini", "Mini", &["agent", "run"]));
    assert_eq!(code, 0, "{said}");
    assert_eq!(head(), later, "{said}");
}

#[test]
fn remote_setup_catches_up_with_a_list_of_signers_from_the_repository() {
    for (name, linked, absent, adds) in [
        ("plain", false, false, true),
        ("linked", true, false, true),
        ("absent", false, true, true),
        ("others", false, false, false),
        ("linked-others", true, false, false),
    ] {
        let dir = format!("heimr-signers-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(dir);
        let world = world(&dir);
        let list = if linked {
            world.home("mini").join("signers")
        } else {
            world.repo("mini").join("trust/signers")
        };
        setup_with_a_tracked_list(&world, &list, absent, adds);
        let _ = std::fs::remove_dir_all(&dir);
    }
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

const FIX_THERE: &str = "it has to be fixed on the Mac that pushed it";

#[test]
fn remote_setup_after_a_rename_elsewhere_names_only_the_steps_for_this_mac() {
    let dir = std::env::temp_dir().join(format!("heimr-renamed-setup-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    mini_on_a_signed_commit(&world, &key);
    let renamed = CONFIG.replace("[machine.Mini]", "[machine.Midi]");
    std::fs::write(dir.join("seed/heimr.toml"), renamed).unwrap();
    signed_commit(&world, &key, "rename");
    let (code, said) = manage_mini(&world, &key, "applies nothing until a signed commit");
    assert_eq!(code, 3, "{said}");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains("machine rename Mini <new name>"), "{said}");
    assert!(joined.contains("otherwise restore the section"), "{said}");
    assert!(joined.contains("remains at its own commit"), "{said}");
    assert!(!joined.contains(FIX_THERE), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_setup_takes_no_signed_commit_that_links_heimr_toml() {
    let dir = std::env::temp_dir().join(format!("heimr-link-setup-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    mini_on_a_signed_commit(&world, &key);
    let (seed, mini) = (dir.join("seed"), world.repo("mini"));
    let head = || world.git(&mini, &["rev-parse", "HEAD"]);
    let before = head();
    let config = seed.join("heimr.toml");
    std::fs::rename(&config, seed.join("other.toml")).unwrap();
    symlink("other.toml", &config).unwrap();
    signed_commit(&world, &key, "link");
    let (code, said) = manage_mini(&world, &key, "applies nothing until a signed commit");
    assert_eq!(code, 3, "{said}");
    let joined = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains("it is a symbolic link"), "{said}");
    assert!(joined.contains(FIX_THERE), "{said}");
    assert_eq!(head(), before, "{said}");
    std::fs::remove_file(&config).unwrap();
    std::fs::rename(seed.join("other.toml"), &config).unwrap();
    let fixed = signed_commit(&world, &key, "plain again");
    let (code, said) = world.run(world.heimr("mini", "Mini", &["agent", "run"]));
    assert_eq!(code, 0, "{said}");
    assert_eq!(head(), fixed, "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fleet_add_from_a_local_branch_needs_no_push_when_the_section_is_pushed() {
    let dir = std::env::temp_dir().join(format!("heimr-branch-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    a_branch_without_a_push_needs_none_for_a_pushed_section(&world, &key);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fleet_add_stores_a_new_key_after_the_section_question() {
    let dir = std::env::temp_dir().join(format!("heimr-newkey-{}", std::process::id()));
    let world = world(&dir);
    let key = key_file(&world, "own");
    the_stored_key_changes_only_after_the_section_went_out(&world, &key);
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
        said.contains("\n\n1 more entry differs and is left out; it can be selected with p\n  "),
        "{said}"
    );
    let after = said.split("it can be selected with p").nth(1).unwrap();
    assert!(after.contains("~/.two\n\n~ Apply 1 change?"), "{after}");
    assert!(!said.contains("--all"), "{said}");
}

#[test]
fn agent_install_keeps_the_name_and_drops_the_interval_on_reset() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-install-live");
    let _ = std::fs::remove_dir_all(&dir);
    let world = World {
        bin: dir.join("bin"),
        socket: dir.join("no-agent"),
        dir,
    };
    std::fs::create_dir_all(&world.bin).unwrap();
    std::fs::create_dir_all(world.repo("air")).unwrap();
    for (name, text) in [
        ("ssh", SSH),
        ("launchctl", LAUNCHCTL),
        ("scutil", "#!/bin/bash\necho 'Old Name'\n"),
        ("sudo", SUDO),
    ] {
        tool(&world.bin, name, text);
    }
    std::fs::write(world.repo("air").join("heimr.toml"), CONFIG).unwrap();
    let install = |words: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heimr"));
        world.env(&mut command, "air");
        command.args(words);
        world.run(command)
    };
    let plist = || {
        std::fs::read_to_string(
            world
                .home("air")
                .join("Library/LaunchAgents/dev.heimr.agent.plist"),
        )
    };
    let (code, said) = install(&["agent", "install"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("called \"Old Name\""), "{said}");
    assert!(plist().is_err());
    let (code, said) = install(&["--machine", "Air", "agent", "install", "--interval", "3600"]);
    assert_eq!(code, 0, "{said}");
    let (code, said) = install(&["agent", "install"]);
    assert_eq!(code, 0, "{said}");
    let kept = plist().unwrap();
    assert!(
        kept.contains("<string>--machine</string><string>Air</string>"),
        "{kept}"
    );
    assert!(kept.contains("<integer>3600</integer>"), "{kept}");
    let (code, said) = install(&["agent", "install", "--reset"]);
    assert_eq!(code, 0, "{said}");
    let reset = plist().unwrap();
    assert!(reset.contains("<integer>900</integer>"), "{reset}");
}
