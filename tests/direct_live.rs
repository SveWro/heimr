use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const CONFIG: &str = "[machine.Ctrl]\n\n[machine.T]\nssh = \"me@t\"\n\n[machine.Gone]\nssh = \"me@gone\"\n\n[machine.Zoe]\nssh = \"me@zoe\"\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.directlivetest\"]\nk = 1\n";

const SSH: &str = r#"#!/bin/bash
key=""
while [ $# -gt 0 ]; do
  case "$1" in
    -i) key="$2"; shift 2 ;;
    -o) shift 2 ;;
    -T) shift ;;
    *) target="$1"; shift; break ;;
  esac
done
[ "$1" = "--" ] && shift
if [ "$target" != me@t ]; then
  cat > "$WORLD/got-${target#me@}"
  echo "ssh: connect to host gone port 22: Connection refused" >&2
  exit 255
fi
if [ -f "$WORLD/say-this-instead" ]; then cat > /dev/null; cat "$WORLD/say-this-instead"; exit 0; fi
export HOME="$WORLD/t-state/home" HEIMR_HOME="$WORLD/t-state/home"
blob="$(cut -d' ' -f2 "$key.pub")"
line="$(grep -F "$blob" "$HOME/.ssh/authorized_keys" 2>/dev/null)"
if [ -z "$line" ]; then
  echo "$target: Permission denied (publickey)." >&2
  exit 255
fi
if [ -f "$WORLD/greets" ]; then cat "$WORLD/greets"; fi
command="${line#*command=\"}"
command="${command%%\" ssh-*}"
export SSH_ORIGINAL_COMMAND="$*"
tee "$WORLD/last-message" | /bin/zsh -f -c "$command" | tee "$WORLD/last-answer"
exit "${PIPESTATUS[1]}"
"#;

const IOREG: &str = r#"#!/bin/bash
echo "    \"IOPlatformUUID\" = \"$(cat "$WORLD/hardware" 2>/dev/null || echo FIRST)\""
"#;

const LAUNCHCTL: &str = r#"#!/bin/bash
if [ "$1" = kickstart ]; then
  echo kick >> "$WORLD/kicks"
  [ -f "$WORLD/asleep" ] && exit 0
  touch "$WORLD/busy"
  nohup /bin/bash -c '/bin/bash "$WORLD/agent.sh"; rm -f "$WORLD/busy"' > /dev/null 2>&1 &
fi
exit 0
"#;

struct World {
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn program(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in [
            "bin",
            "home",
            "c-state/home",
            "t-state/home/Library/LaunchAgents",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = dir.canonicalize().unwrap();
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        program(&dir.join("bin/ssh"), SSH);
        program(&dir.join("bin/launchctl"), LAUNCHCTL);
        program(&dir.join("bin/ioreg"), IOREG);
        let world = World { dir };
        world.repositories();
        world.agent();
        for key in ["control", "stranger"] {
            world.key(key);
        }
        world.grant("settings", None);
        world.heimr("t", &["agent", "run"]);
        world.trust();
        world
    }

    fn at(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", self.at("bin") + ":/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.at("home"))
            .env("GIT_CONFIG_GLOBAL", self.at("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm")
            .env("LANG", "en_US.UTF-8")
            .env("TMPDIR", std::env::temp_dir())
            .env("WORLD", &self.dir)
            .current_dir(&self.dir);
        command
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let out = self
            .command("git")
            .args(["-C", &self.at(cwd)])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", text(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn repositories(&self) {
        self.git("", &["init", "--quiet", "--bare", "origin.git"]);
        self.git("", &["init", "--quiet", "seed"]);
        std::fs::write(self.dir.join("seed/heimr.toml"), CONFIG).unwrap();
        self.git("seed", &["add", "heimr.toml"]);
        self.git("seed", &["commit", "--quiet", "-m", "init"]);
        let origin = self.at("origin.git");
        self.git("seed", &["remote", "add", "origin", &origin]);
        self.git("seed", &["push", "--quiet", "-u", "origin", "main"]);
        for clone in ["c", "t"] {
            self.git("", &["clone", "--quiet", &origin, clone]);
        }
    }

    fn args(&self, mac: &str) -> Vec<String> {
        let machine = if mac == "c" { "Ctrl" } else { "T" };
        [
            "--repo",
            &self.at(mac),
            "--machine",
            machine,
            "--state",
            &self.at(&format!("{mac}-state/state.json")),
        ]
        .map(String::from)
        .to_vec()
    }

    fn agent(&self) {
        let args = self.args("t");
        let quoted: Vec<String> = args.iter().map(|a| format!("'{a}'")).collect();
        let binary = env!("CARGO_BIN_EXE_heimr");
        let home = self.at("t-state/home");
        std::fs::write(
            self.dir.join("agent.sh"),
            format!(
                "export HOME='{home}' HEIMR_HOME='{home}'\nexec '{binary}' {} agent run\n",
                quoted.join(" ")
            ),
        )
        .unwrap();
        let strings: String = args
            .iter()
            .map(|a| format!("<string>{a}</string>"))
            .collect();
        std::fs::write(
            self.dir
                .join("t-state/home/Library/LaunchAgents/dev.heimr.agent.plist"),
            format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>dev.heimr.agent</string><key>ProgramArguments</key><array><string>{binary}</string>{strings}<string>agent</string><string>run</string></array></dict></plist>"),
        )
        .unwrap();
    }

    fn key(&self, name: &str) {
        let out = self
            .command("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C"])
            .arg(format!("{name}@test"))
            .args(["-f", &self.at(name)])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
    }

    fn grant(&self, mode: &str, until: Option<u64>) {
        let key = self.read("control.pub");
        let grant = serde_json::json!({
            "mode": mode, "keys": [key.trim()], "areas": [],
            "until": until, "poll": 0, "granted": 0
        });
        std::fs::write(
            self.dir.join("t-state/remote.json"),
            serde_json::to_vec(&grant).unwrap(),
        )
        .unwrap();
    }

    fn trust(&self) {
        let out = self
            .command("ssh-keygen")
            .args([
                "-l",
                "-E",
                "sha256",
                "-f",
                &self.at("t-state/remote-key.pub"),
            ])
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&out.stdout).into_owned();
        let print = listed.split_whitespace().nth(1).unwrap();
        let (code, out) = self.heimr("c", &["fleet", "trust", "T", print]);
        assert_eq!(code, 0, "{out}");
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn heimr(&self, mac: &str, args: &[&str]) -> (i32, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_heimr"))
            .env("HEIMR_HOME", self.at(&format!("{mac}-state/home")))
            .args(self.args(mac))
            .args(args)
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), text(&out))
    }

    fn in_a_terminal(&self, args: &[&str], answer: &str) -> (i32, String) {
        let mut child = self
            .command("/usr/bin/script")
            .env("HEIMR_HOME", self.at("t-state/home"))
            .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_heimr")])
            .args(self.args("t"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        input.write_all(answer.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), text(&out))
    }

    fn open(&self) {
        let (code, out) = self.heimr("c", &["fleet", "key", "--direct"]);
        assert_eq!(code, 0, "{out}");
        let line = self.read("c-state/direct-key.pub");
        assert!(out.contains(line.trim()), "{out}");
        let key = std::fs::metadata(self.dir.join("c-state/direct-key")).unwrap();
        assert_eq!(key.permissions().mode() & 0o777, 0o600);
        let on = ["remote", "direct", "on", "--key", line.trim()];
        let (code, out) = self.in_a_terminal(&on, "y\n");
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("are allowed"), "{out}");
    }

    fn direct(&self, command: &str) -> (i32, String) {
        let control = self.at("control");
        let mut args = vec!["fleet", command, "--machines", "T", "--direct"];
        if ["apply", "undo"].contains(&command) {
            args.push("--yes");
        }
        args.extend(["--wait", "60", "--key", &control]);
        self.heimr("c", &args)
    }

    fn ssh(&self, original: &str) -> Command {
        let mut command = self.command("ssh");
        command
            .args(["-T", "-i", &self.at("c-state/direct-key"), "me@t", "--"])
            .arg(original)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn start(&self, message: &[u8]) -> Child {
        let mut child = self.ssh("heimr-direct-request").spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(message);
        child
    }

    fn deliver(&self, message: &[u8]) -> serde_json::Value {
        let out = self.start(message).wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stderr), "");
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
    }

    fn request(&self, change: serde_json::Value) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let mut request = serde_json::json!({
            "heimr": 1, "machines": ["T"], "command": "plan",
            "seq": now.as_millis() as u64, "issued": now.as_secs(),
            "expires": now.as_secs() + 600, "by": "Ctrl"
        });
        for (key, value) in change.as_object().unwrap() {
            request[key] = value.clone();
        }
        request.to_string()
    }

    fn signature(&self, request: &str, key: &str, namespace: &str) -> String {
        let mut child = self
            .command("ssh-keygen")
            .args(["-Y", "sign", "-n", namespace, "-f", &self.at(key)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(request.as_bytes()).unwrap();
        drop(input);
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    }

    fn signed(&self, request: &str) -> Vec<u8> {
        message(
            request,
            &self.signature(request, "control", "heimr-request"),
        )
    }

    fn taken(&self) -> usize {
        self.read("t-state/home/Library/Logs/heimr/remote.log")
            .lines()
            .filter(|l| l.contains("control@test") && l.contains("plan"))
            .count()
    }

    fn put_in_the_repository(&self, request: &str, signature: &str) {
        let _ = std::fs::remove_dir_all(self.dir.join("x"));
        self.git("", &["init", "--quiet", "x"]);
        std::fs::create_dir_all(self.dir.join("x/requests")).unwrap();
        std::fs::write(self.dir.join("x/requests/T.json"), request).unwrap();
        std::fs::write(self.dir.join("x/requests/T.json.sig"), signature).unwrap();
        self.git("x", &["add", "requests"]);
        self.git("x", &["commit", "--quiet", "-m", "request"]);
        let origin = self.at("origin.git");
        self.git(
            "x",
            &["push", "--quiet", "--force", &origin, "HEAD:requests"],
        );
    }
}

impl World {
    fn log(&self) -> String {
        self.read("t-state/home/Library/Logs/heimr/remote.log")
    }

    fn ran(&self, command: &str) -> usize {
        let named = format!(" {command} ");
        let log = self.log();
        log.lines()
            .filter(|l| l.contains(&named) && l.contains(": done"))
            .count()
    }

    fn apply_for_a_later_commit(&self) -> (String, String) {
        std::fs::write(self.dir.join("seed/later.txt"), "later\n").unwrap();
        self.git("seed", &["add", "later.txt"]);
        self.git("seed", &["commit", "--quiet", "-m", "later"]);
        let commit = self.git("seed", &["rev-parse", "HEAD"]);
        let waiting = self.request(serde_json::json!({ "command": "apply", "at": commit }));
        let signature = self.signature(&waiting, "control", "heimr-request");
        self.put_in_the_repository(&waiting, &signature);
        self.heimr("t", &["agent", "run"]);
        assert!(!self.log().contains(" apply "), "{}", self.log());
        (waiting, signature)
    }

    fn the_commit_arrives(&self) {
        self.git("seed", &["push", "--quiet", "origin", "main"]);
        self.heimr("t", &["agent", "run"]);
    }

    fn through_the_repository(&self, command: &str) -> (i32, String) {
        let control = self.at("control");
        let mut args = vec!["fleet", command, "--machines", "T"];
        if ["apply", "undo"].contains(&command) {
            args.push("--yes");
        }
        args.extend(["--wait", "0", "--key", &control]);
        let (code, out) = self.heimr("c", &args);
        (code, flat(&out))
    }

    fn status(&self) -> (i32, String) {
        let (code, out) = self.heimr("c", &["fleet", "status", "--machines", "T"]);
        (code, flat(&out))
    }
}

const REPORTS_OF_T: &str = "refs/heads/heimr/reports/T";

fn flat(out: &str) -> String {
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn message(request: &str, signature: &str) -> Vec<u8> {
    serde_json::json!({ "heimr": 1, "request": request, "signature": signature })
        .to_string()
        .into_bytes()
}

fn parts(message: &str) -> (serde_json::Value, String, String) {
    let message: serde_json::Value = serde_json::from_str(message).unwrap();
    let text = |name: &str| message[name].as_str().unwrap().to_string();
    let request = text("request");
    let read = serde_json::from_str(&request).unwrap();
    (read, request, text("signature"))
}

fn nothing_learned(answer: &serde_json::Value) -> bool {
    *answer == serde_json::json!({ "heimr": 1, "refused": "" })
}

#[test]
fn a_direct_request_gets_nothing_from_a_mac_with_copied_files() {
    let world = World::new("direct-copied");
    world.open();
    let (code, out) = world.direct("doctor");
    assert_eq!(code, 0, "{out}");
    std::fs::write(world.dir.join("hardware"), "SECOND").unwrap();
    let kicks = world.read("kicks");
    let answer = world.deliver(&world.signed(&world.request(serde_json::json!({}))));
    assert!(nothing_learned(&answer), "{answer}");
    assert_eq!(world.read("kicks"), kicks);
    std::fs::write(world.dir.join("hardware"), "FIRST").unwrap();
    let answer = world.deliver(&world.signed(&world.request(serde_json::json!({}))));
    assert!(!nothing_learned(&answer), "{answer}");
}

#[test]
fn a_direct_request_gets_nothing_when_the_state_belongs_to_another_name() {
    let world = World::new("direct-belongs");
    world.open();
    let (code, out) = world.direct("doctor");
    assert_eq!(code, 0, "{out}");
    let file = world.dir.join("t-state/state.json");
    let own = std::fs::read_to_string(&file).unwrap();
    let mut state: serde_json::Value = serde_json::from_str(&own).unwrap();
    assert_eq!(state["machine"], "T");
    state["machine"] = "Zoe".into();
    std::fs::write(&file, state.to_string()).unwrap();
    let kicks = world.read("kicks");
    let answer = world.deliver(&world.signed(&world.request(serde_json::json!({}))));
    assert!(nothing_learned(&answer), "{answer}");
    assert_eq!(world.read("kicks"), kicks);
    std::fs::write(&file, own).unwrap();
    let answer = world.deliver(&world.signed(&world.request(serde_json::json!({}))));
    assert!(!nothing_learned(&answer), "{answer}");
}

#[test]
fn signed_requests_go_straight_to_the_other_mac_and_back() {
    let world = World::new("direct-ways");
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("no key for direct requests yet"), "{out}");
    world.heimr("c", &["fleet", "key", "--direct"]);
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("does not take the key"), "{out}");

    world.open();
    let before = Instant::now();
    let (code, out) = world.direct("plan");
    assert_eq!(code, 2, "the new entry waits on both Macs: {out}");
    assert!(before.elapsed() < Duration::from_secs(40));
    let branches = world.git("origin.git", &["for-each-ref", "--format=%(refname)"]);
    assert!(!branches.contains("refs/heads/requests"), "{branches}");

    let (code, out) = world.direct("apply");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("nothing to apply"), "{out}");
    let (code, out) = world.direct("doctor");
    assert!(!out.contains("no answer"), "{code} {out}");
    let (code, out) = world.direct("upgrade");
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("fleet upgrade --machines T --yes --direct"),
        "{out}"
    );
    let control = world.at("control");
    let upgrade = [
        "fleet",
        "upgrade",
        "--machines",
        "T",
        "--direct",
        "--yes",
        "--key",
        &control,
    ];
    let (code, out) = world.heimr("c", &upgrade);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("this Mac allows mode settings, and upgrade needs manage"),
        "{out}"
    );
    let (code, out) = world.direct("status");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("settings"), "{out}");

    let old = world.read("last-answer");
    std::fs::write(world.dir.join("say-this-instead"), &old).unwrap();
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("does not answer this request"), "{out}");
    let forged = old.replacen("\\\"ok\\\": true", "\\\"ok\\\":  true", 1);
    assert_ne!(forged, old);
    std::fs::write(world.dir.join("say-this-instead"), forged).unwrap();
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("does not match"), "{out}");
    assert!(!out.contains("replaces it"), "{out}");
    std::fs::write(
        world.dir.join("say-this-instead"),
        vec![b' '; 17 * 1024 * 1024],
    )
    .unwrap();
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("sent more than heimr reads"), "{out}");
    std::fs::remove_file(world.dir.join("say-this-instead")).unwrap();

    let both = ["fleet", "plan", "--direct", "--key", &control];
    let (code, out) = world.heimr("c", &both);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Gone"), "{out}");
    assert!(out.contains("fleet plan --machines Gone"), "{out}");

    let (code, out) = world.heimr("t", &["remote", "off"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(world.read("t-state/home/.ssh/authorized_keys"), "");
    let (code, out) = world.direct("plan");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("does not take the key"), "{out}");
}

#[test]
fn the_transport_key_alone_is_worth_nothing() {
    let world = World::new("direct-hostile");
    world.open();
    let kicks = || world.read("kicks").lines().count();
    let request = world.request(serde_json::json!({}));
    let by =
        |key: &str, namespace: &str| message(&request, &world.signature(&request, key, namespace));
    for (name, message) in [
        ("unsigned", message(&request, "")),
        ("wrong key", by("stranger", "heimr-request")),
        ("wrong namespace", by("control", "heimr-report")),
        ("empty", Vec::new()),
        ("too large", vec![b' '; 600 * 1024]),
    ] {
        assert!(nothing_learned(&world.deliver(&message)), "{name}");
        assert_eq!(kicks(), 0, "{name}");
    }

    let mut child = world
        .ssh("/bin/sh -c 'touch \"$WORLD/broken-in\"'")
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(nothing_learned(
        &serde_json::from_slice(&out.stdout).unwrap()
    ));
    assert!(!world.dir.join("broken-in").exists());

    let start = Instant::now();
    let mut endless = world.ssh("x").spawn().unwrap();
    let mut input = endless.stdin.take().unwrap();
    let feeding = std::thread::spawn(move || while input.write_all(&[b'x'; 4096]).is_ok() {});
    let out = endless.wait_with_output().unwrap();
    assert!(nothing_learned(
        &serde_json::from_slice(&out.stdout).unwrap()
    ));
    feeding.join().unwrap();

    let mut silent = world.ssh("x").spawn().unwrap();
    let held = silent.stdin.take();
    let out = silent.stdout.take().unwrap();
    let mut answer = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut answer).unwrap();
    assert!(nothing_learned(&serde_json::from_str(&answer).unwrap()));
    drop(held);
    silent.wait().unwrap();
    assert!(start.elapsed() < Duration::from_secs(40));
    assert_eq!(kicks(), 0);

    let past = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 5;
    world.grant("settings", Some(past));
    assert!(nothing_learned(&world.deliver(&world.signed(&request))));
    std::fs::remove_file(world.dir.join("t-state/remote.json")).unwrap();
    assert!(nothing_learned(&world.deliver(&world.signed(&request))));
    assert_eq!(kicks(), 0);
}

#[test]
fn a_request_runs_once_whichever_way_it_comes() {
    let world = World::new("direct-replay");
    world.open();
    let first = world.request(serde_json::json!({}));
    let signature = world.signature(&first, "control", "heimr-request");
    let answer = world.deliver(&message(&first, &signature));
    assert!(answer["report"].is_string(), "{answer}");
    let taken = world.taken();
    assert!(taken > 0);
    world.put_in_the_repository(&first, &signature);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.taken(), taken, "taken again from the repository");
    assert!(nothing_learned(
        &world.deliver(&message(&first, &signature))
    ));

    let second = world.request(serde_json::json!({}));
    let signature = world.signature(&second, "control", "heimr-request");
    world.put_in_the_repository(&second, &signature);
    world.heimr("t", &["agent", "run"]);
    let after = world.taken();
    assert!(after > taken, "taken from the repository");
    let answer = world.deliver(&message(&second, &signature));
    assert!(nothing_learned(&answer), "{answer}");
    let answer = world.deliver(&message(
        &first,
        &world.signature(&first, "control", "heimr-request"),
    ));
    assert!(answer["report"].is_null(), "{answer}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.taken(), after);

    let unknown = world.request(serde_json::json!({
        "command": "apply", "at": "1111111111111111111111111111111111111111"
    }));
    let answer = world.deliver(&world.signed(&unknown));
    let report = answer["report"].as_str().unwrap();
    assert!(report.contains("commit 1111111"), "{report}");
    assert!(report.contains("refused"), "{report}");

    std::fs::write(world.dir.join("t/heimr.toml"), "not toml").unwrap();
    let (code, out) = world.heimr("t", &["remote", "direct", "off"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(world.read("t-state/home/.ssh/authorized_keys"), "");
}

#[test]
fn options_that_make_no_sense_with_direct_are_refused() {
    let world = World::new("direct-options");
    for extra in [&["--wait", "0"][..], &["--expires", "2h"], &["--ssh"]] {
        let mut args = vec!["fleet", "apply", "--yes", "--direct"];
        args.extend(extra);
        let (code, out) = world.heimr("c", &args);
        assert_eq!(code, 2, "{extra:?}: {out}");
        assert!(!out.contains("Asked"), "{extra:?}: {out}");
    }
    for args in [
        &["--direct", "--all-projects"][..],
        &["--direct", "--wait", "0"],
        &["--wait", "5"],
        &["--key", "control"],
        &["--ssh", "--key", "control"],
    ] {
        let (code, out) = world.heimr("c", &[&["fleet", "status"], args].concat());
        assert_eq!(code, 2, "{args:?}: {out}");
        assert!(!out.contains("Asked"), "{args:?}: {out}");
    }
    let (code, out) = world.heimr("t", &["remote", "direct", "on", "--key", "x", "--yes"]);
    assert_eq!(code, 2, "{out}");
}

#[test]
fn the_way_through_the_repository_asks_for_nothing_more() {
    let world = World::new("direct-fallback");
    let (code, out) = world.heimr("c", &["fleet", "key", "--direct"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("\"heimr remote direct on --key 'ssh-ed25519 "),
        "the other Mac knows no folder of this one: {out}"
    );
    let control = world.at("control");
    let own = format!("--wait 60 --key {control}");
    let own: Vec<&str> = own.split(' ').collect();
    let suggested = |machines: &str, args: &[&str]| {
        let rest = ["--machines", machines, "--direct"];
        let args = [&["fleet"], args, &rest[..], &own[..]].concat();
        let (code, out) = world.heimr("c", &args);
        assert_eq!(code, 1, "{out}");
        let hint = out
            .split("(\"heimr ")
            .nth(1)
            .unwrap_or_else(|| panic!("{out}"));
        let command = hint.split('"').next().unwrap();
        command[command.find("fleet ").unwrap()..].to_string()
    };
    let own = own.join(" ");
    assert_eq!(
        suggested(
            "T",
            &["apply", "--areas", "dock,defaults", "--new", "--yes"]
        ),
        format!("fleet apply --machines T --yes --new --areas dock,defaults {own}")
    );
    assert_eq!(
        suggested("Gone", &["upgrade", "--no-quit", "--yes"]),
        format!("fleet upgrade --machines Gone --yes --no-quit {own}")
    );
    for command in ["plan", "doctor"] {
        assert_eq!(
            suggested("Gone", &[command]),
            format!("fleet {command} --machines Gone {own}")
        );
    }
    assert_eq!(
        suggested("Gone", &["status"]),
        "fleet status --machines Gone"
    );
    assert_eq!(
        suggested("T,Gone", &["apply", "--canary", "1", "--yes"]),
        format!("fleet apply --machines Gone --yes {own}"),
        "a Mac held back by --canary is not named"
    );
}

#[test]
fn a_second_connection_waits_for_nobody() {
    let world = World::new("direct-second");
    world.open();
    std::fs::write(world.dir.join("asleep"), "").unwrap();
    let first = world.start(&world.signed(&world.request(serde_json::json!({}))));
    let end = Instant::now() + Duration::from_secs(30);
    while !world.dir.join("t-state/direct-request.json").exists() {
        assert!(Instant::now() < end, "the first request never arrived");
        std::thread::sleep(Duration::from_millis(50));
    }
    let answer = world.deliver(&world.signed(&world.request(serde_json::json!({}))));
    let why = answer["refused"].as_str().unwrap();
    assert!(why.contains("another direct request is running"), "{why}");
    std::fs::remove_file(world.dir.join("asleep")).unwrap();
    let out = first.wait_with_output().unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(answer["report"].is_string(), "{answer}");

    std::fs::write(world.dir.join("asleep"), "").unwrap();
    let inbox = world.dir.join("t-state/direct-request.json");
    let cut_off = world.start(&world.signed(&world.request(serde_json::json!({}))));
    let end = Instant::now() + Duration::from_secs(30);
    while std::fs::remove_file(&inbox).is_err() {
        assert!(Instant::now() < end, "the request never arrived");
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = cut_off.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(said.contains("ended before it answered"), "{said}");

    let mut leaving = world.start(&world.signed(&world.request(serde_json::json!({}))));
    std::thread::sleep(Duration::from_millis(1500));
    drop(leaving.stdout.take());
    let end = Instant::now() + Duration::from_secs(30);
    while world.dir.join("t-state/direct-request.json").exists() {
        assert!(Instant::now() < end, "the request of a gone caller remains");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = leaving.wait();
}

#[test]
fn a_mac_the_canary_held_back_cannot_be_handed_the_request() {
    let world = World::new("direct-canary");
    world.open();
    let control = world.at("control");
    let apply = |machines: &str| {
        let args = [
            "fleet",
            "apply",
            "--machines",
            machines,
            "--direct",
            "--yes",
            "--areas",
            "dock",
            "--new",
            "--canary",
            "1",
            "--wait",
            "60",
            "--key",
            &control,
        ];
        world.heimr("c", &args)
    };
    let (code, out) = apply("Gone,T");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("received no request"), "{out}");
    let flat = |out: &str| out.split_whitespace().collect::<Vec<_>>().join(" ");
    let same =
        format!("fleet apply --machines Gone --yes --new --areas dock --wait 60 --key {control}");
    assert!(flat(&out).contains(&same), "{out}");
    let upgrade = [
        "fleet",
        "upgrade",
        "--machines",
        "Gone",
        "--direct",
        "--yes",
        "--no-quit",
        "--key",
        &control,
    ];
    let (_, out) = world.heimr("c", &upgrade);
    let same = format!("fleet upgrade --machines Gone --yes --no-quit --key {control}");
    assert!(flat(&out).contains(&same), "{out}");
    let (code, out) = apply("Gone,T");
    assert_eq!(code, 1, "{out}");
    assert_eq!(world.read("last-message"), "");
    let (request, text, signature) = parts(&world.read("got-gone"));
    assert_eq!(request["machines"], serde_json::json!(["Gone"]));
    world.put_in_the_repository(&text, &signature);
    world.heimr("t", &["agent", "run"]);
    let log = world.read("t-state/home/Library/Logs/heimr/remote.log");
    assert!(log.contains("refused, it is meant for Gone"), "{log}");
    assert!(!log.contains(": done"), "{log}");

    let (code, out) = apply("T,Zoe");
    assert_eq!(code, 1, "{out}");
    let (first, _, _) = parts(&world.read("last-message"));
    let (second, _, _) = parts(&world.read("got-zoe"));
    assert_eq!(first["machines"], serde_json::json!(["T"]));
    assert_eq!(second["machines"], serde_json::json!(["Zoe"]));
    assert!(first["seq"].as_u64() < second["seq"].as_u64());
    assert_eq!(first["at"], second["at"]);
    let (code, out) = apply("T");
    assert_eq!(code, 0, "the numbers continue where they were: {out}");
}

#[test]
fn a_repository_request_that_waits_for_its_commit_holds_nobody_up() {
    let world = World::new("direct-later");
    world.open();
    world.apply_for_a_later_commit();
    for _ in 0..2 {
        let (code, out) = world.direct("plan");
        assert_eq!(code, 2, "{out}");
    }
    assert!(!world.log().contains(" apply "), "{}", world.log());
    std::fs::write(world.dir.join("asleep"), "").unwrap();
    let kicks = world.read("kicks").lines().count();
    let (code, out) = world.heimr("t", &["agent", "poll"]);
    assert_eq!(code, 0, "{out}");
    let kicked = world.read("kicks").lines().count();
    assert_eq!(kicked, kicks + 1, "the apply still counts as waiting");
    std::fs::remove_file(world.dir.join("asleep")).unwrap();

    let waiting = world.git("origin.git", &["rev-parse", "requests"]);
    let (code, out) = world.through_the_repository("plan");
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("may not have taken its apply request"),
        "{out}"
    );
    let still = world.git("origin.git", &["rev-parse", "requests"]);
    assert_eq!(still, waiting, "nothing replaced the apply");

    world.the_commit_arrives();
    assert_eq!(world.ran("apply"), 1, "it still runs: {}", world.log());
    world.heimr("t", &["agent", "run"]);
    let (_, out) = world.direct("plan");
    assert!(!out.contains("no answer"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.ran("apply"), 1, "and only once: {}", world.log());
    let (code, out) = world.through_the_repository("plan");
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_newer_direct_apply_replaces_one_that_waits_in_the_repository() {
    let world = World::new("direct-newer");
    world.open();
    let missing = world.request(serde_json::json!({
        "command": "apply", "at": "1111111111111111111111111111111111111111"
    }));
    let signature = world.signature(&missing, "control", "heimr-request");
    world.put_in_the_repository(&missing, &signature);
    world.heimr("t", &["agent", "run"]);

    let control = world.at("control");
    let upgrade = [
        "fleet",
        "upgrade",
        "--machines",
        "T",
        "--direct",
        "--yes",
        "--key",
        &control,
    ];
    let (code, out) = world.heimr("c", &upgrade);
    assert_eq!(code, 1, "{out}");
    assert!(!out.contains("replaced it"), "a refused one: {out}");
    let (_, out) = world.through_the_repository("plan");
    assert!(
        out.contains("may not have taken its apply request"),
        "{out}"
    );

    let (code, out) = world.direct("apply");
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains("this newer request replaced it"),
        "{out}"
    );
    for _ in 0..2 {
        world.heimr("t", &["agent", "run"]);
        let (code, out) = world.status();
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("apply done"), "{out}");
    }
    let log = world.log();
    assert!(
        log.contains("apply: replaced by a newer request before its commit arrived"),
        "{log}"
    );
    assert!(!log.contains("came first"), "{log}");
    let (_, out) = world.through_the_repository("plan");
    assert!(!out.contains("may not have taken"), "{out}");
}

#[test]
fn a_waiting_apply_does_not_outlive_a_newer_request_in_the_repository() {
    let world = World::new("direct-put-back");
    world.open();
    let (waiting, signature) = world.apply_for_a_later_commit();
    let newer = world.request(serde_json::json!({}));
    let signed = world.signature(&newer, "control", "heimr-request");
    world.put_in_the_repository(&newer, &signed);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.ran("plan"), 1, "{}", world.log());
    world.put_in_the_repository(&waiting, &signature);
    world.the_commit_arrives();
    assert_eq!(world.ran("apply"), 0, "{}", world.log());
    assert!(world.log().contains("came first"), "{}", world.log());
}

#[test]
fn a_waiting_apply_handed_over_with_the_transport_key_still_runs() {
    let world = World::new("direct-handed");
    world.open();
    let (waiting, signature) = world.apply_for_a_later_commit();
    let handed = message(&waiting, &signature);
    let refused = || {
        let answer = world.deliver(&handed);
        let why = answer["refused"].as_str().unwrap_or_default().to_string();
        assert!(why.contains("already waits in the repository"), "{answer}");
        assert!(!world.log().contains("refused"), "{}", world.log());
    };
    refused();
    assert_eq!(world.read("kicks"), "", "the agent is not even started");
    let mut unseen: serde_json::Value =
        serde_json::from_str(&world.read("t-state/remote-state.json")).unwrap();
    unseen.as_object_mut().unwrap().remove("put_off").unwrap();
    let memo = world.dir.join("t-state/remote-state.json");
    std::fs::write(memo, unseen.to_string()).unwrap();
    refused();

    world.the_commit_arrives();
    assert_eq!(world.ran("apply"), 1, "{}", world.log());
    assert!(nothing_learned(&world.deliver(&handed)));
}

#[test]
fn a_direct_answer_counts_until_the_repository_has_a_newer_report() {
    let world = World::new("direct-older");
    world.open();
    let (code, out) = world.through_the_repository("apply");
    assert_eq!(code, 0, "{out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.status();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("apply done"), "{out}");
    let before = world.git("origin.git", &["rev-parse", REPORTS_OF_T]);

    let hook = world.dir.join("origin.git/hooks/update");
    let closed = "#!/bin/bash\ncase $1 in *reports*) exit 1;; esac\n";
    program(&hook, closed);
    std::thread::sleep(Duration::from_millis(1100));
    let (_, out) = world.direct("doctor");
    assert!(!out.contains("no answer"), "{out}");
    let shows_the_answer = || {
        let (code, out) = world.status();
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("doctor done"), "{out}");
        assert!(out.contains("its last answer over SSH"), "{out}");
    };
    shows_the_answer();
    let (code, out) = world.through_the_repository("plan");
    assert_eq!(code, 0, "the apply was answered: {out}");
    world.git("origin.git", &["update-ref", "-d", REPORTS_OF_T]);
    shows_the_answer();

    std::fs::remove_file(&hook).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.status();
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("over SSH"), "{out}");
    world.git("origin.git", &["update-ref", REPORTS_OF_T, &before]);
    let (code, out) = world.status();
    assert_eq!(code, 1, "an old one put back: {out}");
    assert!(out.contains("older than one already seen"), "{out}");
}

#[test]
fn a_fresh_direct_answer_counts_after_the_clock_there_was_put_right() {
    let world = World::new("direct-clock");
    world.open();
    let path = world.dir.join("c-state/fleet.json");
    let fleet = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let ahead = now.as_secs() + 200;
    let mut before = fleet();
    before["seen"]["T"] = ahead.into();
    std::fs::write(&path, before.to_string()).unwrap();
    let (code, out) = world.direct("plan");
    assert_eq!(code, 2, "{out}");
    assert!(fleet()["seen"]["T"].as_u64().unwrap() < ahead);
    let (code, out) = world.status();
    assert_eq!(code, 0, "{out}");
}

const DEFAULTS: &str = r#"#!/bin/sh
at="$WORLD/prefs.plist"
buddy=/usr/libexec/PlistBuddy
case "$1" in
export) cat "$at" ;;
write)
  $buddy -c "Delete :$3" "$at" > /dev/null 2>&1
  $buddy -c "Add :$3 integer $5" "$at" > /dev/null ;;
delete) $buddy -c "Delete :$3" "$at" > /dev/null ;;
*) exit 1 ;;
esac
"#;

impl World {
    fn with_a_setting(name: &str) -> World {
        let world = World::new(name);
        program(&world.dir.join("bin/defaults"), DEFAULTS);
        world.set(7);
        let applied = ["apply", "defaults", "--all", "--yes"];
        let (code, out) = world.heimr("t", &applied);
        assert_eq!(code, 0, "{out}");
        assert_eq!(world.setting(), 1);
        let policy = r#"{"domains": ["dev.heimr.*"]}"#;
        std::fs::write(world.dir.join("t-state/agent.json"), policy).unwrap();
        world.heimr("t", &["agent", "run"]);
        world
    }

    fn set(&self, k: u64) {
        let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">";
        let text = format!("{head}<dict><key>k</key><integer>{k}</integer></dict></plist>\n");
        std::fs::write(self.dir.join("prefs.plist"), text).unwrap();
    }

    fn setting(&self) -> u64 {
        self.setting_of("k")
    }

    fn setting_of(&self, key: &str) -> u64 {
        let text = self.read("prefs.plist");
        let (_, rest) = text.split_once(&format!("<key>{key}</key>")).unwrap();
        let value = rest.split("<integer>").nth(1).unwrap();
        value.split('<').next().unwrap().parse().unwrap()
    }
}

#[test]
fn a_renamed_mac_that_has_not_followed_answers_with_the_way_to_the_new_name() {
    let world = World::with_a_setting("direct-renamed");
    world.open();
    let control = world.at("control");
    for step in [
        &["machine", "rename", "T", "New", "--yes"][..],
        &["commit", "--push"],
    ] {
        let (code, out) = world.heimr("c", step);
        assert_eq!(code, 0, "{out}");
    }
    let fleet = [
        "fleet",
        "apply",
        "--machines",
        "New",
        "--direct",
        "--yes",
        "--key",
        &control,
    ];
    let (code, out) = world.heimr("c", &fleet);
    assert_eq!(code, 1, "{out}");
    let told = "it is meant for New, and that Mac uses the name T; if New is its new name, run heimr sync and heimr machine rename T New --follow there";
    assert!(flat(&out).contains(told), "{out}");
}

#[test]
fn undo_goes_through_the_repository_and_a_copy_of_it_runs_nothing() {
    let world = World::with_a_setting("undo-repository");
    let (code, out) = world.through_the_repository("undo");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("defaults dev.heimr.directlivetest k"), "{out}");
    assert!(out.contains("Request sent"), "{out}");
    assert_eq!(world.setting(), 1, "nothing changes before the agent runs");
    let asked = ["show", "requests:requests/T.json"];
    let request = world.git("origin.git", &asked);
    let signature = world.git("origin.git", &["show", "requests:requests/T.json.sig"]);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 7, "{}", world.log());
    let (_, out) = world.status();
    assert!(out.contains("undo done"), "{out}");

    world.set(1);
    let copy = message(&format!("{request}\n"), &format!("{signature}\n"));
    world.open();
    let answer = world.deliver(&copy);
    assert!(nothing_learned(&answer), "{answer}");
    let (code, out) = world.direct("undo");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("no recorded run of heimr apply"), "{out}");
    assert_eq!((world.setting(), world.ran("undo")), (1, 1));
}

#[test]
fn undo_with_direct_looks_first_and_takes_back_the_run_it_showed() {
    let world = World::with_a_setting("undo-direct");
    world.open();
    let (code, out) = world.heimr("c", &["fleet", "undo", "T", "--direct"]);
    assert_eq!(
        code, 1,
        "without a key to sign with nothing is asked: {out}"
    );
    let control = world.at("control");
    let args = ["fleet", "undo", "T", "--direct", "--key", &control];
    let (code, out) = world.heimr("c", &args);
    assert_eq!(code, 2, "{out}");
    let again = format!("fleet undo --machines T --yes --direct --key {control}");
    assert!(flat(&out).contains(&again), "{out}");
    assert_eq!(world.setting(), 1);
    let (code, out) = world.direct("undo");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("reverted 1"), "{out}");
    assert_eq!(world.setting(), 7);
}

#[test]
fn a_forged_or_stale_undo_changes_nothing() {
    let world = World::with_a_setting("undo-forged");
    world.open();
    let record = std::fs::read_dir(world.dir.join("t-state/state.undo")).unwrap();
    let record = record.last().unwrap().unwrap().path();
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    let run = &record["at"];
    let undo = |runs: serde_json::Value| {
        world.request(serde_json::json!({ "command": "undo", "runs": runs }))
    };
    let good = undo(serde_json::json!({ "T": run }));
    for (key, namespace) in [("stranger", "heimr-request"), ("control", "heimr-report")] {
        let signature = world.signature(&good, key, namespace);
        let answer = world.deliver(&message(&good, &signature));
        assert!(nothing_learned(&answer), "{answer}");
    }
    let signature = world.signature(&good, "control", "heimr-request");
    let changed = good.replace("\"by\":\"Ctrl\"", "\"by\":\"Else\"");
    assert_ne!(changed, good);
    assert!(nothing_learned(
        &world.deliver(&message(&changed, &signature))
    ));
    let other = undo(serde_json::json!({ "T": 5 }));
    let answer = world.deliver(&world.signed(&other));
    let report = answer["report"].as_str().unwrap();
    assert!(
        report.contains("check the recorded runs before undoing"),
        "{report}"
    );
    assert_eq!(world.setting(), 1);
}

#[test]
fn json_and_report_print_nothing_else_on_stdout() {
    let world = World::with_a_setting("fleet-json");
    let control = world.at("control");
    let stdout = |args: &[&str]| {
        let out = world
            .command(env!("CARGO_BIN_EXE_heimr"))
            .env("HEIMR_HOME", world.at("c-state/home"))
            .args(world.args("c"))
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        (out.status.code().unwrap(), said)
    };
    let rows = |args: &[&str]| {
        let (code, said) = stdout(&[args, &["--json"][..]].concat());
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}"));
        (code, rows)
    };
    let (code, kept) = rows(&["fleet", "plan", "--machines", "T", "--direct"]);
    assert_eq!((code, &kept[0]["state"]), (1, &"not_asked".into()));
    world.open();
    let (code, all) = rows(&["fleet", "status"]);
    assert_eq!((code, all.len()), (0, 4), "{all:?}");
    let t = all.iter().find(|r| r["machine"] == "T").unwrap();
    assert_eq!((&t["state"], &t["in_sync"]), (&"ok".into(), &1.into()));
    assert_eq!(all.iter().filter(|r| r["state"] == "no_report").count(), 2);
    let near = ["--machines", "T,Gone", "--direct", "--key", &control];
    let (code, asked) = rows(&[&["fleet", "plan"][..], &near].concat());
    assert_eq!((code, asked.len()), (1, 2), "{asked:?}");
    assert_eq!(asked[0]["state"], "no_answer");
    assert_eq!(asked[1]["pending"], serde_json::json!([]));
    let near = ["--machines", "T", "--direct", "--key", &control];
    let (_, checked) = rows(&[&["fleet", "doctor"][..], &near].concat());
    assert!(checked[0]["findings"].is_array(), "{checked:?}");
    let quiet = ["fleet", "doctor", "--machines", "T", "--wait", "0"];
    let (code, sent) = rows(&[&quiet[..], &["--key", &control]].concat());
    assert_eq!((code, &sent[0]["state"]), (0, &"asked".into()));
    let (code, csv) = stdout(&["fleet", "report", "--format", "csv"]);
    assert_eq!((code, csv.lines().count()), (0, 5), "{csv}");
    assert!(csv.starts_with("Mac,heimr,Last report,macOS,"), "{csv}");
    let (code, none) = stdout(&["fleet", "status", "--all-projects", "--json"]);
    assert_eq!((code, none.as_str()), (2, ""));
    let (code, none) = stdout(&["fleet", "status", "--machines", "Nobody", "--json"]);
    assert!(code != 0 && none.is_empty(), "{none}");
}

impl World {
    fn wants(&self, k: u64) -> String {
        let text = self.read("seed/heimr.toml");
        let (before, _) = text.rsplit_once("k = ").unwrap();
        std::fs::write(
            self.dir.join("seed/heimr.toml"),
            format!("{before}k = {k}\n"),
        )
        .unwrap();
        self.git("seed", &["commit", "--quiet", "-a", "-m", "another value"]);
        self.git("seed", &["push", "--quiet", "origin", "main"]);
        self.git("c", &["pull", "--quiet"]);
        self.git("c", &["rev-parse", "HEAD"])
    }

    fn rollout(&self, args: &[&str]) -> (i32, String) {
        let (code, out) = self.heimr("c", &[&["fleet", "rollout"][..], args].concat());
        (code, flat(&out))
    }
}

#[test]
fn a_rollout_through_the_repository_goes_on_only_after_a_real_success() {
    let world = World::with_a_setting("rollout-repository");
    let control = world.at("control");
    let commit = world.wants(2);
    let start = ["start", "T", "Gone", "--first", "T", "--wait", "0"];
    let start = [&start[..], &["--key", &control, "--yes"]].concat();
    let (code, out) = world.rollout(&start);
    assert_eq!(code, 0, "{out}");
    let (code, out) = world.rollout(&["continue", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("T no answer yet"), "{out}");
    let (code, out) = world.rollout(&["start", "--first", "Zoe", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("is still open, at wave 1 of 2"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 2, "{}", world.log());
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T applied 1"), "{out}");
    let (code, out) = world.heimr("t", &["undo", "--yes"]);
    assert_eq!((code, world.setting()), (0, 1), "{out}");
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "that Mac has not reported since: {out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.rollout(&["continue", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("T applied 1, reverted since"), "{out}");

    let later = world.wants(3);
    assert_ne!(later, commit);
    let (code, out) = world.rollout(&["continue", "--skip", "T", "--yes"]);
    assert_eq!(code, 1, "{out}");
    let why = format!("is at commit {} now", &later[..7]);
    assert!(out.contains(&why), "{out}");
    let asked = world.git("origin.git", &["ls-tree", "-r", "--name-only", "requests"]);
    assert!(!asked.contains("Gone"), "{asked}");
    let (code, out) = world.rollout(&["stop"]);
    assert_eq!(code, 0, "{out}");
    let kept = world.read("c-state/rollout.json");
    assert!(kept.contains(&commit), "{kept}");
    let file = std::fs::metadata(world.dir.join("c-state/rollout.json")).unwrap();
    assert_eq!(file.permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_rollout_waits_for_a_mac_that_answers_a_question_before_its_commit_arrives() {
    let world = World::with_a_setting("rollout-put-off");
    world.open();
    world.wants(2);
    let origin = |args: &[&str]| world.git("origin.git", args);
    let tip = origin(&["rev-parse", "main"]);
    assert_eq!(world.begins().0, 0);
    origin(&["update-ref", "refs/heads/main", "main~1"]);
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.direct("doctor");
    assert_eq!(code, 0, "{out}");
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T no answer yet"), "{out}");
    origin(&["update-ref", "refs/heads/main", &tip]);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 2, "{}", world.log());
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T applied 1"), "{out}");
}

#[test]
fn a_rollout_with_direct_reaches_one_wave_at_a_time() {
    let world = World::with_a_setting("rollout-direct");
    world.open();
    let control = world.at("control");
    world.wants(2);
    let start = ["start", "T", "Gone", "--first", "T", "--direct"];
    let start = [&start[..], &["--wait", "60", "--key", &control, "--yes"]].concat();
    let (code, out) = world.rollout(&start);
    assert_eq!(code, 0, "{out}");
    assert_eq!(world.setting(), 2);
    assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
    assert!(!world.dir.join("got-gone").exists());
    let (code, out) = world.rollout(&["continue", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(world.dir.join("got-gone").exists());
    assert!(out.contains("Gone unreachable"), "{out}");
    let (code, out) = world.rollout(&["continue", "--skip", "Gone", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("1 machine reported success, 1 skipped"),
        "{out}"
    );
}

const GIT_THAT_BREAKS: &str = r#"#!/bin/bash
how="$(cat "$WORLD/breaks" 2>/dev/null)"
broken() { echo "client_loop: send disconnect: Broken pipe" >&2; exit 128; }
there() { /usr/bin/git --git-dir "$WORLD/origin.git" -c user.name=o -c user.email=o@o "$@"; }
puts() {
  tree="$([ -n "$1" ] && printf '100644 blob %s\tT.json\n' "$1" | there mktree)"
  tree="$([ -n "$tree" ] && printf '040000 tree %s\trequests\n' "$tree" | there mktree || there mktree < /dev/null)"
  there update-ref refs/heads/requests "$(there commit-tree -m other "$tree")"
}
case "$how $*" in
  "offline "*" push "*) echo "ssh: Could not resolve host" >&2; exit 128 ;;
  "after "*" push "*:refs/heads/requests*) /usr/bin/git "$@"; broken ;;
  "reports "*" push "*:refs/heads/heimr/reports/*) broken ;;
  "before "*" push "*:refs/heads/requests*) broken ;;
  "other "*" push "*:refs/heads/requests*) puts "$(echo '{}' | there hash-object -w --stdin)"; broken ;;
  "empty "*" push "*:refs/heads/requests*) puts ""; broken ;;
  "unread "*" push "*:refs/heads/requests*) /usr/bin/git "$@"; touch "$WORLD/pushed"; broken ;;
  "unread -C $WORLD/c fetch "*refs/heads/requests:*) [ -f "$WORLD/pushed" ] && broken ;;
esac
exec /usr/bin/git "$@"
"#;

impl World {
    fn breaks(&self, how: &str) {
        program(&self.dir.join("bin/git"), GIT_THAT_BREAKS);
        let _ = std::fs::remove_file(self.dir.join("pushed"));
        std::fs::write(self.dir.join("breaks"), how).unwrap();
    }

    fn begins(&self) -> (i32, String) {
        let control = self.at("control");
        let start = ["start", "T", "Gone", "--first", "T", "--wait", "0"];
        self.rollout(&[&start[..], &["--key", &control, "--yes"]].concat())
    }
}

#[test]
fn a_request_in_doubt_says_what_lies_in_its_place() {
    let world = World::with_a_setting("in-place");
    world.wants(2);
    let unread = "the branch with the requests could not be read again afterwards";
    let other = "another request for T is now stored there";
    let gone = "the request that lay there for T before has been removed";
    for (how, shown) in [("other", other), ("empty", gone), ("unread", unread)] {
        world.breaks("");
        world.through_the_repository("plan");
        world.breaks(how);
        let (code, out) = world.through_the_repository("plan");
        assert_eq!(code, 1, "{how}: {out}");
        assert!(
            out.contains("cannot determine whether the plan request"),
            "{out}"
        );
        for why in [unread, other, gone] {
            assert_eq!(out.contains(why), why == shown, "{how}: {out}");
        }
    }
    world.breaks("other");
    let (code, out) = world.begins();
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("cannot determine whether the request"),
        "{out}"
    );
    assert!(out.contains(other), "{out}");
}

#[test]
fn a_request_that_landed_before_the_connection_broke_counts_as_sent() {
    let world = World::with_a_setting("landed");
    world.wants(2);
    world.breaks("after");
    let (code, out) = world.begins();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Request sent"), "{out}");
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T no answer yet"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 2, "{}", world.log());
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T applied 1"), "{out}");
    let (code, out) = world.through_the_repository("undo");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Request sent"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 1, "{}", world.log());
}

#[test]
fn a_request_that_never_landed_leaves_no_rollout_behind() {
    let world = World::with_a_setting("not-landed");
    world.wants(2);
    world.breaks("before");
    let (code, out) = world.begins();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Broken pipe"), "{out}");
    let (_, out) = world.rollout(&["status"]);
    assert!(out.contains("No rollout has been started here"), "{out}");
    let (code, out) = world.through_the_repository("apply");
    assert_eq!(code, 1, "{out}");
    assert!(!out.contains("cannot determine"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 1, "{}", world.log());
}

#[test]
fn a_request_nobody_can_look_up_stays_in_the_rollout_and_can_be_asked_again() {
    let world = World::with_a_setting("unread");
    world.wants(2);
    world.breaks("unread");
    let (code, out) = world.through_the_repository("apply");
    assert_eq!(code, 1, "{out}");
    let said = "cannot determine whether the apply request was sent";
    assert!(out.contains(said), "{out}");
    let _ = std::fs::remove_file(world.dir.join("pushed"));
    let (code, out) = world.begins();
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("cannot determine whether the request"),
        "{out}"
    );
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("T no answer; the connection broke"), "{out}");
    assert!(out.contains("may or may not have applied"), "{out}");
    let (code, out) = world.rollout(&["continue", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("continue --retry"), "{out}");

    world.breaks("");
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "the request is there after all: {out}");
    assert!(out.contains("T no answer yet"), "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 2, "{}", world.log());
    let (_, out) = world.rollout(&["status"]);
    assert!(out.contains("T applied 1"), "{out}");
}

#[test]
fn asking_again_after_a_break_applies_once() {
    let world = World::with_a_setting("again");
    world.wants(2);
    world.breaks("unread");
    assert_eq!(world.begins().0, 1);
    world.breaks("");
    let (code, out) = world.rollout(&["continue", "--retry", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("this apply request replaces it"), "{out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
    let (code, out) = world.through_the_repository("apply");
    assert_eq!(code, 0, "{out}");
    world.heimr("t", &["agent", "run"]);
    let log = world.log();
    assert_eq!((world.setting(), world.ran("apply")), (2, 2), "{log}");
    assert_eq!(log.matches("1 applied").count(), 1, "{log}");
}

impl World {
    fn applies_twice(&self, direct: bool) {
        self.breaks("reports");
        let (code, out) = self.begins();
        assert_eq!(code, 0, "{out}");
        self.heimr("t", &["agent", "run"]);
        assert_eq!(self.setting(), 2, "{}", self.log());
        let (code, out) = self.rollout(&["status"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("T no answer yet"), "{out}");
        self.breaks("");
        self.asks_again(direct);
    }

    fn asks_again(&self, direct: bool) {
        if direct {
            let book = self.read("c-state/rollout.json");
            let over_ssh = book.replace("\"way\": \"repository\"", "\"way\": \"direct\"");
            assert_ne!(book, over_ssh);
            let over_ssh = over_ssh.replace("\"wait\": 0", "\"wait\": 60");
            std::fs::write(self.dir.join("c-state/rollout.json"), over_ssh).unwrap();
            self.open();
        }
        let (_, out) = self.rollout(&["continue", "--retry", "--yes"]);
        if direct {
            assert!(!out.contains("no answer"), "{out}");
        } else {
            self.heimr("t", &["agent", "run"]);
        }
    }

    fn publishes(&self, config: &str) {
        std::fs::write(self.dir.join("seed/heimr.toml"), config).unwrap();
        self.git("seed", &["commit", "--quiet", "-a", "-m", "another config"]);
        self.git("seed", &["push", "--quiet", "origin", "main"]);
        self.git("c", &["pull", "--quiet"]);
    }

    fn answer_of_t(&self) -> serde_json::Value {
        let name = format!("{REPORTS_OF_T}:reports/T.json");
        let report = self.git("origin.git", &["show", &name]);
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        report["answer"].clone()
    }
}

#[test]
fn an_undo_after_a_second_request_for_the_same_commit_stops_the_rollout() {
    for direct in [false, true] {
        let world = World::with_a_setting(&format!("second-{direct}"));
        world.wants(2);
        world.applies_twice(direct);
        let (code, out) = world.rollout(&["status"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("T applied 1 in an earlier run"), "{out}");
        assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
        let (code, out) = world.heimr("t", &["undo", "--yes"]);
        assert_eq!((code, world.setting()), (0, 1), "{out}");
        world.heimr("t", &["agent", "run"]);
        for args in [&["status"][..], &["continue", "--yes"]] {
            let (code, out) = world.rollout(args);
            assert_eq!(code, 1, "{out}");
            let back = "T applied 1 in an earlier run, reverted since";
            assert!(out.contains(back), "{out}");
        }
    }
}

#[test]
fn a_second_request_that_finds_only_what_was_left_does_not_fail_the_wave() {
    let world = World::with_a_setting("left-over");
    let config = world
        .read("seed/heimr.toml")
        .replace("k = 1", "k = 2\nn = 5");
    let prefs = world.read("prefs.plist");
    let both = prefs.replace("</dict>", "<key>n</key><integer>9</integer></dict>");
    std::fs::write(world.dir.join("prefs.plist"), both).unwrap();
    world.publishes(&config);
    world.applies_twice(false);
    let log = world.log();
    assert_eq!(
        (world.ran("apply"), log.matches("1 applied").count()),
        (2, 1)
    );
    let answer = world.answer_of_t();
    assert!(answer["run"].is_null() && answer["applied"].is_null());
    assert_eq!(answer["left"].as_array().unwrap().len(), 1, "{answer}");
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    let state = "T applied 1 in an earlier run, 1 left there";
    assert!(out.contains(state), "{out}");
    assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
}

#[test]
fn a_commit_the_agent_applied_by_itself_can_be_taken_back_too() {
    let world = World::with_a_setting("by-itself");
    let policy = r#"{"allow": ["defaults"], "domains": ["dev.heimr.*"]}"#;
    std::fs::write(world.dir.join("t-state/agent.json"), policy).unwrap();
    let config = world.read("seed/heimr.toml").replace("k = 1", "k = 2");
    world.publishes(&format!(
        "{config}\n[automation]\nauto_apply = [\"defaults\"]\n"
    ));
    let (code, out) = world.begins();
    assert_eq!(code, 0, "{out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T applied 1 in an earlier run"), "{out}");
    let (code, out) = world.heimr("t", &["undo", "--yes"]);
    assert_eq!((code, world.setting()), (0, 1), "{out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("reverted since"), "{out}");
}

#[test]
fn a_commit_taken_back_before_remote_control_ended_goes_no_further() {
    for (n, (undo, runs_out)) in [(true, false), (true, true), (false, false), (false, true)]
        .into_iter()
        .enumerate()
    {
        let world = World::with_a_setting(&format!("ended-{n}"));
        world.wants(2);
        assert_eq!(world.begins().0, 0);
        world.heimr("t", &["agent", "run"]);
        let (code, out) = world.rollout(&["status"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("T applied 1"), "{out}");
        if undo {
            let (code, out) = world.heimr("t", &["undo", "--yes"]);
            assert_eq!((code, world.setting()), (0, 1), "{out}");
        }
        if runs_out {
            world.grant("manage", Some(1));
            world.heimr("t", &["agent", "run"]);
        } else {
            let (code, out) = world.heimr("t", &["remote", "off"]);
            assert_eq!(code, 0, "{out}");
        }
        let (_, out) = world.heimr("c", &["fleet", "status"]);
        assert!(flat(&out).contains("stopped reporting"), "{out}");
        let (code, out) = world.rollout(&["status"]);
        assert_eq!(code, i32::from(undo), "{out}");
        assert_eq!(out.contains("reverted since"), undo, "{out}");
        let (_, out) = world.rollout(&["continue", "--yes"]);
        assert_eq!(out.contains("wave 2 of 2 receives commit"), !undo, "{out}");
    }
}

#[test]
fn a_commit_taken_back_before_the_second_request_does_not_count_as_applied() {
    let world = World::with_a_setting("undone-between");
    world.wants(2);
    world.breaks("reports");
    assert_eq!(world.begins().0, 0);
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.heimr("t", &["undo", "--yes"]);
    assert_eq!((code, world.setting()), (0, 1), "{out}");
    world.breaks("");
    world.asks_again(false);
    assert_eq!(world.setting(), 1, "{}", world.log());
    assert!(world.answer_of_t()["earlier"].is_null());
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 1, "{out}");
    let why = "T nothing applied, 1 left there; taken back there with heimr undo: ";
    assert!(out.contains(why), "{out}");

    let (code, out) = world.heimr("t", &["apply", "defaults", "--all", "--yes"]);
    assert_eq!((code, world.setting()), (0, 2), "{out}");
    world.asks_again(false);
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
}

#[test]
fn a_wave_that_applied_nothing_because_of_a_conflict_goes_no_further() {
    let world = World::with_a_setting("conflict");
    world.wants(2);
    world.set(9);
    let (code, out) = world.begins();
    assert_eq!(code, 0, "{out}");
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 9, "{}", world.log());
    for args in [&["status"][..], &["continue", "--yes"]] {
        let (code, out) = world.rollout(args);
        assert_eq!(code, 1, "{out}");
        let why = "T nothing applied, 1 left there; changed on this Mac too: ";
        assert!(out.contains(why), "{out}");
    }
    world.set(2);
    let control = world.at("control");
    let retry = ["continue", "--retry", "--key", &control, "--yes"];
    let (code, out) = world.rollout(&retry);
    assert_eq!(code, 0, "{out}");
    world.heimr("t", &["agent", "run"]);
    let (code, out) = world.rollout(&["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("T nothing to apply"), "{out}");
    assert!(out.contains("Wave 1 of 2 was completed"), "{out}");
}

#[test]
fn a_wave_goes_no_further_when_the_permission_there_does_not_cover_the_change() {
    let world = World::with_a_setting("not-covered");
    world.wants(2);
    let grant = world.read("t-state/remote.json");
    let mut narrow: serde_json::Value = serde_json::from_str(&grant).unwrap();
    narrow["areas"] = serde_json::json!(["dock"]);
    std::fs::write(world.dir.join("t-state/remote.json"), narrow.to_string()).unwrap();
    assert_eq!(world.begins().0, 0);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 1, "{}", world.log());
    for args in [&["status"][..], &["continue", "--yes"]] {
        let (code, out) = world.rollout(args);
        assert_eq!(code, 1, "{out}");
        let why = "T nothing applied, 1 left there; defaults is not allowed here: ";
        assert!(out.contains(why), "{out}");
    }
}

#[test]
fn names_of_macs_work_as_plain_words_in_every_fleet_command() {
    let world = World::with_a_setting("words");
    let control = world.at("control");
    let quiet = ["--wait", "0", "--key", &control];
    for (args, asks) in [
        (&["status", "T"][..], false),
        (&["report", "T"], false),
        (&["plan", "T"], true),
        (&["doctor", "T"], true),
        (&["apply", "T", "--yes"], true),
        (&["upgrade", "T", "--yes"], true),
    ] {
        let more = if asks { &quiet[..] } else { &[] };
        let (code, out) = world.heimr("c", &[&["fleet"][..], args, more].concat());
        assert_eq!(code, 0, "{args:?}: {out}");
        assert!(
            out.contains('T') && !out.contains("Gone"),
            "{args:?}: {out}"
        );
    }
    let asked = world.git("origin.git", &["ls-tree", "-r", "--name-only", "requests"]);
    assert_eq!(asked, "requests/T.json\nrequests/T.json.sig");
    let (code, out) = world.heimr("c", &["fleet", "upgrade", "fish", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("has no machine fish"), "{out}");
    let all = ["fleet", "status", "T", "--all-projects"];
    let (code, out) = world.heimr("c", &all);
    assert_eq!(code, 2, "{out}");
}

#[test]
fn a_direct_apply_says_when_the_other_mac_could_not_fetch() {
    let world = World::with_a_setting("direct-unfetched");
    world.open();
    world.wants(2);
    let origin = world.at("origin.git");
    let gone = world.at("gone.git");
    world.git("t", &["remote", "set-url", "origin", &gone]);
    let (code, out) = world.direct("apply");
    let out = flat(&out);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("T could not fetch from its Git host: fatal:"),
        "{out}"
    );
    assert!(!out.contains("follow the same branch"), "{out}");
    assert_eq!(world.setting(), 1);
    world.git("t", &["remote", "set-url", "origin", &origin]);
    let (code, out) = world.direct("apply");
    assert_eq!(code, 0, "{out}");
    assert_eq!(world.setting(), 2);
}

#[test]
fn an_answer_counts_behind_words_of_the_shell_there() {
    let world = World::with_a_setting("direct-greeting");
    world.open();
    for (k, greeting) in [(2, "Welcome to T\n"), (3, "Welcome\n\nto T")] {
        std::fs::write(world.dir.join("greets"), greeting).unwrap();
        world.wants(k);
        let (code, out) = world.direct("apply");
        assert_eq!(code, 0, "{greeting:?}: {out}");
        assert_eq!(world.setting(), k);
    }
    std::fs::write(
        world.dir.join("say-this-instead"),
        "Welcome\u{1b}[2J to T\n",
    )
    .unwrap();
    let (code, out) = world.direct("plan");
    let out = flat(&out);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("printed \"Welcome [2J to T\" and no answer"),
        "{out}"
    );
    assert!(out.contains("the request may have run"), "{out}");
}

#[test]
fn the_agent_waits_while_a_rebase_or_a_bisect_is_not_finished() {
    let world = World::with_a_setting("rebase");
    let policy = r#"{"allow": ["defaults"], "domains": ["dev.heimr.*"]}"#;
    std::fs::write(world.dir.join("t-state/agent.json"), policy).unwrap();
    let auto = "[automation]\nauto_apply = [\"defaults\"]\n\n[manage]";
    world.publishes(&world.read("seed/heimr.toml").replace("[manage]", auto));
    world.heimr("t", &["agent", "run"]);
    let seed = world.git("t", &["rev-parse", "HEAD"]);
    world.wants(2);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(world.setting(), 2);
    let git = |args: &[&str]| world.git("t", args);
    let stop = ["-c", "sequence.editor=sed -i '' '1s/^/break\\n/'"];
    let begin = [&stop[..], &["rebase", "--quiet", "-i", &seed]].concat();
    for (what, start, end) in [
        ("a rebase", &begin[..], &["rebase", "--abort"][..]),
        (
            "a bisect",
            &["bisect", "start", "--no-checkout"],
            &["bisect", "reset"],
        ),
    ] {
        git(start);
        if what == "a bisect" {
            git(&["checkout", "--quiet", &seed]);
        }
        assert_eq!(git(&["rev-parse", "HEAD"]), seed);
        assert_eq!(git(&["status", "--porcelain"]), "");
        let (_, out) = world.heimr("t", &["agent", "run"]);
        assert_eq!(world.setting(), 2, "{what}: {out}");
        let note = format!("{what} is not finished in the repository; nothing applied");
        assert!(flat(&out).contains(&note), "{out}");
        git(end);
        git(&["checkout", "--quiet", "main"]);
    }
    git(&["checkout", "--quiet", &seed]);
    world.heimr("t", &["agent", "run"]);
    assert_eq!(
        world.setting(),
        1,
        "a commit checked out intentionally counts"
    );
}

impl World {
    fn plants(&self, branch: &str, files: &[&str]) {
        let entries = files.iter().map(|file| {
            std::fs::write(self.dir.join("planted"), "x").unwrap();
            let planted = self.at("planted");
            let blob = self.git("origin.git", &["hash-object", "-w", &planted]);
            format!("100644,{blob},{file}")
        });
        let entries: Vec<String> = entries.collect();
        let _ = std::fs::remove_dir_all(self.dir.join("y"));
        self.git("", &["init", "--quiet", "y"]);
        self.git("y", &["fetch", "--quiet", &self.at("origin.git"), "main"]);
        for entry in &entries {
            std::fs::copy(self.dir.join("planted"), self.dir.join("y/planted")).unwrap();
            self.git("y", &["hash-object", "-w", "planted"]);
            self.git("y", &["update-index", "--add", "--cacheinfo", entry]);
        }
        self.git("y", &["commit", "--quiet", "-m", "planted"]);
        let target = format!("HEAD:refs/heads/{branch}");
        let origin = self.at("origin.git");
        self.git("y", &["push", "--quiet", "--force", &origin, &target]);
    }

    fn files_on(&self, branch: &str) -> String {
        self.git("origin.git", &["ls-tree", "-r", "--name-only", branch])
    }
}

#[test]
fn a_foreign_commit_on_a_branch_of_heimr_blocks_neither_reports_nor_requests() {
    let world = World::new("planted");
    for planted in [&["reports"][..], &["huge", "reports/T.json/x"]] {
        world.plants("heimr/reports/T", planted);
        let (_, out) = world.heimr("t", &["agent", "run"]);
        assert!(!out.contains("did not reach the repository"), "{out}");
        let files = world.files_on("heimr/reports/T");
        assert_eq!(files, "reports/T.json\nreports/T.json.sig");
        let (code, out) = world.status();
        assert_eq!(code, 0, "{out}");
    }
    for planted in ["requests", "requests/T.json/x"] {
        world.plants("requests", &[planted, "offer.json"]);
        let (_, out) = world.through_the_repository("plan");
        assert!(out.contains("Request sent"), "{out}");
        let files = world.files_on("requests");
        assert_eq!(files, "offer.json\nrequests/T.json\nrequests/T.json.sig");
    }
}

#[test]
fn a_foreign_report_is_replaced_even_after_a_push_that_failed() {
    let world = World::new("not-ours");
    world.heimr("t", &["agent", "run"]);
    let tip = || world.git("origin.git", &["rev-parse", REPORTS_OF_T]);
    let ours = tip();
    world.heimr("t", &["agent", "run"]);
    assert_eq!(tip(), ours, "an unchanged report remains");
    world.plants("heimr/reports/T", &["foreign"]);
    let foreign = tip();
    world.breaks("offline");
    let (_, out) = world.heimr("t", &["agent", "run"]);
    assert!(out.contains("did not reach the repository"), "{out}");
    assert_eq!(tip(), foreign);
    std::fs::remove_file(world.dir.join("breaks")).unwrap();
    world.heimr("t", &["agent", "run"]);
    assert_ne!(tip(), foreign);
    let (code, out) = world.status();
    assert_eq!(code, 0, "{out}");
}

const FILLED_IN: &str = "filled-in-value-4711";

impl World {
    fn with_a_filled_in_value(name: &str) -> World {
        let world = World::new(name);
        program(&world.dir.join("bin/defaults"), DEFAULTS);
        let op = format!("#!/bin/sh\nprintf %s {FILLED_IN}\n");
        program(&world.dir.join("bin/op"), &op);
        world.set(1);
        std::fs::create_dir_all(world.dir.join("seed/files/home")).unwrap();
        let copy = "//reg/:_authToken={{secret op://Private/npm/token}}\n";
        std::fs::write(world.dir.join("seed/files/home/.npmrc"), copy).unwrap();
        let config = CONFIG.replace("files = false", "files = true");
        world.publishes_all(&format!("{config}\n[files]\nsecrets = [\".npmrc\"]\n"));
        let (code, out) = world.in_a_terminal(&["apply", "files", "--all", "--yes"], "");
        assert_eq!(code, 0, "{out}");
        assert!(
            world.read("t-state/home/.npmrc").contains(FILLED_IN),
            "{out}"
        );
        world.grant("manage", None);
        world.open();
        let policy = r#"{"domains": ["dev.heimr.*"]}"#;
        std::fs::write(world.dir.join("t-state/agent.json"), policy).unwrap();
        world
    }

    fn publishes_all(&self, config: &str) {
        std::fs::write(self.dir.join("seed/heimr.toml"), config).unwrap();
        self.git("seed", &["add", "heimr.toml", "files"]);
        self.git("seed", &["commit", "--quiet", "-m", "config"]);
        self.the_commit_arrives();
        self.git("c", &["pull", "--quiet"]);
    }

    fn asks_for_another_value(&self) {
        self.publishes_all(&self.read("seed/heimr.toml").replace("k = 1", "k = 2"));
    }

    fn reads_back_the_value(&self) {
        let stub = DEFAULTS.replace("integer $5", &format!("string {FILLED_IN}"));
        program(&self.dir.join("bin/defaults"), &stub);
    }

    fn logs_in_over_ssh(&self) {
        let home = self.at("t-state/home");
        for dir in [".cargo/bin", ".config/heimr"] {
            std::fs::create_dir_all(self.dir.join("t-state/home").join(dir)).unwrap();
        }
        let link = |to: &str, from: &str| {
            std::os::unix::fs::symlink(to, format!("{home}/{from}")).unwrap();
        };
        link(env!("CARGO_BIN_EXE_heimr"), ".cargo/bin/heimr");
        link(&self.at("t"), ".config/heimr/repo");
        let ssh = format!(
            "#!/bin/sh\nfor last; do :; done\nlast=$(printf %s \"$last\" | sed -e 's#{}#/nowhere#g' -e 's#export PATH;#PATH=\"$WORLD/bin:$PATH\"; export PATH; [ \"$(command -v defaults)\" = \"$WORLD/bin/defaults\" ] || exit 99;#')\nexport HOME='{home}' HEIMR_HOME='{home}' HEIMR_STATE='{}'\nexec /bin/zsh -f -c \"$last\"\n",
            self.at("c"),
            self.at("t-state/state.json"),
        );
        program(&self.dir.join("bin/ssh"), &ssh);
    }

    fn files_with_the_value(&self) -> Vec<String> {
        let args = ["-rlF", FILLED_IN, ".", "--exclude-dir=bin"];
        let found = self.command("grep").args(args).output().unwrap();
        let mut found: Vec<String> = text(&found).lines().map(String::from).collect();
        found.sort();
        found
    }
}

#[test]
fn a_value_that_comes_back_after_a_request_never_leaves_the_mac() {
    for (name, damaged, instead) in [
        ("back-known", false, "(holds a secret, not shown)"),
        ("back-unsure", true, "(may hold a secret, not shown)"),
    ] {
        let world = World::with_a_filled_in_value(name);
        let own = ["./prefs.plist", "./t-state/home/.npmrc"];
        for command in ["apply", "undo"] {
            program(&world.dir.join("bin/defaults"), DEFAULTS);
            if command == "apply" {
                world.asks_for_another_value();
            } else {
                world.set(7);
                let applied = ["apply", "defaults", "--all", "--yes"];
                let (code, out) = world.heimr("t", &applied);
                assert_eq!(code, 0, "{out}");
            }
            if damaged {
                std::fs::write(world.dir.join("t-state/state.secrets"), "{").unwrap();
            }
            world.reads_back_the_value();
            let (_, out) = world.direct(command);
            world.waits_for_the_agent();
            if command == "undo" {
                assert!(out.contains("still differs"), "{out}");
                assert!(out.contains(instead), "{out}");
            }
            assert!(!out.contains(FILLED_IN), "{command}: {out}");
            let report = world.git("origin.git", &["log", "-p", REPORTS_OF_T]);
            assert!(!report.contains(FILLED_IN), "{command}: {report}");
            assert_eq!(world.files_with_the_value(), own, "{command}");
        }
    }
}

#[test]
fn a_value_that_comes_back_over_ssh_stays_out_of_the_log_here() {
    let world = World::with_a_filled_in_value("back-ssh");
    world.logs_in_over_ssh();
    world.asks_for_another_value();
    world.reads_back_the_value();
    let args = ["fleet", "apply", "--ssh", "--machines", "T", "--yes"];
    let (_, out) = world.heimr("c", &args);
    assert!(!out.contains(FILLED_IN), "{out}");
    let log = world.read("c-state/home/Library/Logs/heimr/fleet/c/T.log");
    assert!(log.contains("still differs"), "{log}\n{out}");
    assert!(log.contains("(holds a secret, not shown)"), "{log}");
    assert_eq!(
        world.files_with_the_value(),
        ["./prefs.plist", "./t-state/home/.npmrc"]
    );
}

#[test]
fn the_command_for_after_the_login_keeps_the_direct_way() {
    let world = World::with_a_setting("direct-login");
    world.open();
    world.wants(2);
    program(&world.dir.join("bin/stat"), "#!/bin/sh\necho root\n");
    let background = world.read("agent.sh").replace("agent run", "agent tick");
    std::fs::write(world.dir.join("agent.sh"), background).unwrap();
    let (_, out) = world.direct("apply");
    let out = flat(&out);
    let again = "run `heimr fleet apply --machines T --direct` after the login";
    assert!(out.contains(again), "{out}");
}

const REPORT_OF_T: &str = "t-state/home/Library/Logs/heimr/report.json";

impl World {
    fn changes(&self, old: &str, new: &str) {
        let config = self.read("seed/heimr.toml");
        assert_eq!(config.matches(old).count(), 1, "{config}");
        let config = config.replace(old, new);
        self.publishes(&config);
    }

    fn with_two_settings(name: &str) -> World {
        let world = World::with_a_setting(name);
        world.changes("k = 1", "j = 1\nk = 1");
        world.git("t", &["pull", "--quiet"]);
        let (code, out) = world.heimr("t", &["apply", "defaults", "--all", "--yes"]);
        assert_eq!(code, 0, "{out}");
        world.changes("j = 1\nk = 1", "j = 2\nk = 2");
        world
    }

    fn writes_of_k(&self, how: &str) {
        let write = format!("write)\n  if [ \"$3\" = k ]; then {how}; fi\n");
        let defaults = DEFAULTS.replace("write)\n", &write);
        program(&self.dir.join("bin/defaults"), &defaults);
    }

    fn plain_ssh(&self) {
        let home = self.dir.join("t-state/home");
        for (from, to) in [
            (
                PathBuf::from(env!("CARGO_BIN_EXE_heimr")),
                ".cargo/bin/heimr",
            ),
            (self.dir.join("t"), ".config/heimr/repo"),
        ] {
            let to = home.join(to);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(from, to).unwrap();
        }
        let ssh = format!(
            "#!/bin/sh\nfor last; do :; done\nlast=$(printf %s \"$last\" | sed -e 's#{here}#/nowhere#g' -e 's#export PATH;#PATH=\"$WORLD/bin:$PATH\"; export PATH; [ \"$(command -v defaults)\" = \"$WORLD/bin/defaults\" ] || exit 99;#')\nexport HOME='{home}' HEIMR_HOME='{home}' HEIMR_STATE='{state}'\nexec /bin/zsh -f -c \"$last\"\n",
            here = self.dir.join("c").display(),
            home = home.display(),
            state = self.dir.join("t-state/state.json").display(),
        );
        program(&self.dir.join("bin/ssh"), &ssh);
    }

    fn starts(&self, way: &str) -> (i32, String) {
        let control = self.at("control");
        let mut args = vec!["start", "T", "--first", "T", way, "--yes"];
        if way == "--direct" {
            args.extend(["--wait", "60", "--key", &control]);
        }
        self.rollout(&args)
    }
}

const IGNORED: &str = "exit 0";
const TURNED: &str = "set -- write \"$2\" k -int 9";
const K_DIFFERS: &str = "1 entry still differs after heimr wrote it: dev.heimr.directlivetest k";

#[test]
fn the_agent_does_not_count_what_still_differs_as_applied() {
    let world = World::with_two_settings("agent-differs");
    let policy = r#"{"allow": ["defaults"], "domains": ["dev.heimr.*"]}"#;
    std::fs::write(world.dir.join("t-state/agent.json"), policy).unwrap();
    world.writes_of_k(IGNORED);
    let auto = "[automation]\nauto_apply = [\"defaults\"]\n\n[manage]\n";
    world.changes("[manage]\n", auto);
    for applied in [&["dev.heimr.directlivetest j"][..], &[]] {
        let (code, out) = world.heimr("t", &["agent", "run"]);
        assert_eq!(code, 1, "{out}");
        let report: serde_json::Value = serde_json::from_str(&world.read(REPORT_OF_T)).unwrap();
        assert_eq!(report["applied"], serde_json::json!(applied), "{report}");
        assert_eq!(report["ok"], false, "{report}");
        assert_eq!(report["to_apply"], 1, "{report}");
        assert_eq!(report["in_sync"], 1, "{report}");
        assert_eq!(report["why"], K_DIFFERS, "{report}");
        let (code, out) = world.heimr("c", &["fleet", "status", "--machines", "T"]);
        assert_eq!(code, 1, "{out}");
        assert!(flat(&out).contains(K_DIFFERS), "{out}");
    }
}

#[test]
fn a_request_does_not_count_what_still_differs_as_applied() {
    let world = World::with_two_settings("request-differs");
    world.open();
    world.writes_of_k(IGNORED);
    for applied in ["+ dev.heimr.directlivetest j", ""] {
        let (code, out) = world.direct("apply");
        assert_eq!(code, 1, "{out}");
        let said = flat(&out);
        assert!(said.contains(&format!("T failed: {K_DIFFERS}")), "{out}");
        assert!(said.contains(applied), "{out}");
        assert!(!said.contains("+ dev.heimr.directlivetest k"), "{out}");
    }
    let (code, out) = world.starts("--direct");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&format!("T failed: {K_DIFFERS}")), "{out}");
    assert!(!out.contains("reported success"), "{out}");
}

#[test]
fn a_value_changed_after_a_run_that_went_through_fails_no_later_request() {
    let world = World::with_two_settings("later-change");
    world.open();
    let (code, out) = world.direct("apply");
    assert_eq!(code, 0, "{out}");
    let change = ["-c", "Set :k 9", &world.at("prefs.plist")];
    let changed = Command::new("/usr/libexec/PlistBuddy")
        .args(change)
        .status();
    assert!(changed.unwrap().success());
    let (code, out) = world.direct("apply");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("nothing to apply"), "{out}");
    assert_eq!(world.setting_of("k"), 9, "{out}");
}

#[test]
fn an_earlier_run_does_not_make_a_success_of_what_still_differs() {
    for way in ["--direct", "--ssh"] {
        let world = World::with_two_settings(&format!("earlier{way}"));
        if way == "--direct" {
            world.open();
        } else {
            world.plain_ssh();
        }
        world.writes_of_k(TURNED);
        let shown = match way {
            "--direct" => K_DIFFERS,
            _ => "still differs: defaults dev.heimr.directlivetest k",
        };
        let (code, out) = world.starts(way);
        assert_eq!(code, 1, "{out}");
        assert!(out.contains(shown), "{way}: {out}");
        assert_eq!(world.setting_of("k"), 9, "{out}");
        assert_eq!(world.setting_of("j"), 2, "{out}");
        for (again, said) in [
            (&["continue", "--retry", "--yes"][..], shown),
            (&["status"], K_DIFFERS),
        ] {
            let (code, out) = world.rollout(again);
            assert_eq!(code, 1, "{way} {again:?}: {out}");
            assert!(out.contains(said), "{way} {again:?}: {out}");
            assert!(!out.contains("in an earlier run"), "{way} {again:?}: {out}");
        }
        program(&world.dir.join("bin/defaults"), DEFAULTS);
        let (code, out) = world.heimr("t", &["apply", "defaults", "--all", "--yes"]);
        assert_eq!(code, 0, "{out}");
        let (code, out) = world.rollout(&["continue", "--retry", "--yes"]);
        assert_eq!(code, 0, "{way}: {out}");
        let (code, out) = world.rollout(&["status"]);
        assert_eq!(code, 0, "{way}: {out}");
        assert!(
            out.contains("T applied 2 in an earlier run"),
            "{way}: {out}"
        );
    }
}

const VALUE: &str = "first-value-4711";
const OP: &str = r#"#!/bin/bash
value="$(cat "$WORLD/value")"
[ -f "$WORLD/locked" ] && { echo "not signed in, last value $value" >&2; exit 1; }
printf %s "$value"
"#;
const NPMRC: &str = "//reg/:_authToken={{secret op://Private/npm/token}}\n";

impl World {
    fn with_a_secret(name: &str) -> World {
        let world = World::with_a_setting(name);
        program(&world.dir.join("bin/op"), OP);
        std::fs::write(world.dir.join("value"), VALUE).unwrap();
        let listed = CONFIG.replace("files = false", "files = true");
        let listed = format!("{listed}\n[files]\nsecrets = [\".npmrc\"]\n");
        std::fs::write(world.dir.join("seed/heimr.toml"), listed).unwrap();
        let signers = format!("test@example.invalid {}", world.read("control.pub"));
        std::fs::write(world.dir.join("signers"), signers).unwrap();
        let policy = serde_json::json!({
            "domains": ["dev.heimr.*"], "require_signed": true, "signers": world.at("signers")
        });
        std::fs::write(world.dir.join("t-state/agent.json"), policy.to_string()).unwrap();
        world.publishes_npmrc(NPMRC);
        let applied = ["apply", "files", "--all", "--yes"];
        let (code, out) = world.in_a_terminal(&applied, "");
        assert_eq!(code, 0, "{out}");
        assert!(world.npmrc().contains(VALUE), "{out}");
        world.grant("manage", None);
        world.open();
        world
    }

    fn publishes_npmrc(&self, copy: &str) {
        std::fs::create_dir_all(self.dir.join("seed/files/home")).unwrap();
        std::fs::write(self.dir.join("seed/files/home/.npmrc"), copy).unwrap();
        self.git("seed", &["add", "heimr.toml", "files"]);
        let key = format!("user.signingkey={}", self.at("control"));
        let sign = ["-c", "gpg.format=ssh", "-c", &key];
        let commit = ["commit", "--quiet", "-S", "-m", "files"];
        self.git("seed", &[&sign[..], &commit].concat());
        self.the_commit_arrives();
        self.git("c", &["pull", "--quiet"]);
    }

    fn npmrc(&self) -> String {
        self.read("t-state/home/.npmrc")
    }

    fn asks_both_ways(&self, command: &str) -> String {
        let (_, sent) = self.through_the_repository(command);
        self.heimr("t", &["agent", "run"]);
        let (_, told) = self.heimr("c", &["fleet", "status", "--machines", "T", "--json"]);
        let tip = || self.git("origin.git", &["rev-parse", REPORTS_OF_T]);
        let before = tip();
        let (_, said) = self.direct(command);
        self.waits_for_the_agent();
        assert_ne!(tip(), before, "{command}: no new report");
        let report = self.git("origin.git", &["log", "-1", "-p", REPORTS_OF_T]);
        [sent, told, said, report, self.read("last-answer")].join("\n")
    }

    fn waits_for_the_agent(&self) {
        let start = std::time::Instant::now();
        while self.dir.join("busy").exists() {
            assert!(start.elapsed().as_secs() < 60, "the agent still runs");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn holding(&self, value: &str) -> Vec<String> {
        let found = self
            .command("grep")
            .args(["-rlF", value, "."])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&found.stderr), "");
        let mut found: Vec<String> = text(&found).lines().map(String::from).collect();
        found.sort();
        found
    }

    fn committed(&self, clone: &str) -> String {
        let all = ["cat-file", "--batch-all-objects", "--batch", "--buffer"];
        self.git(clone, &all)
    }
}

#[test]
fn a_secret_on_the_other_mac_stays_out_of_answers_reports_and_commits() {
    let world = World::with_a_secret("secret");
    std::fs::write(world.dir.join("locked"), "").unwrap();
    let ask = |case: &str, commands: &[&str], expected: &str| {
        for command in commands {
            let said = world.asks_both_ways(command);
            assert!(!said.contains(VALUE), "{case}, {command}: {said}");
            assert!(said.contains(expected), "{case}, {command}: {said}");
        }
    };
    world.publishes_npmrc(&format!("{NPMRC}save=1\n"));
    ask("changed in the repository", &["plan"], "apply: ~/.npmrc");
    ask(
        "changed in the repository",
        &["apply"],
        "while a user is at this Mac",
    );
    let there = world.dir.join("t-state/home/.npmrc");
    std::fs::write(&there, format!("{}copy={VALUE}\n", world.npmrc())).unwrap();
    ask("edited there too", &["plan", "doctor", "apply"], "~/.npmrc");
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">";
    let setting = format!("{head}<dict><key>k</key><string>{VALUE}</string></dict></plist>\n");
    std::fs::write(world.dir.join("prefs.plist"), setting).unwrap();
    let config = world.read("seed/heimr.toml").replace("k = 1", "k = 2");
    std::fs::write(world.dir.join("seed/heimr.toml"), config).unwrap();
    world.publishes_npmrc(NPMRC);
    ask("in a setting", &["plan", "apply"], "directlivetest");
    let there_too = ["./prefs.plist", "./t-state/home/.npmrc", "./value"];
    assert_eq!(world.holding(VALUE), there_too);
    std::fs::write(
        &there,
        NPMRC.replace("{{secret op://Private/npm/token}}", VALUE),
    )
    .unwrap();
    let config = world.read("seed/heimr.toml");
    let config = config.replace("secrets = [\".npmrc\"]\n", "");
    std::fs::write(world.dir.join("seed/heimr.toml"), config).unwrap();
    world.publishes_npmrc("save=1\n");
    ask("no reference any more", &["apply", "undo"], "~/.npmrc");
    for clone in ["origin.git", "c", "t"] {
        assert!(!world.committed(clone).contains(VALUE), "{clone}");
    }
    assert_eq!(world.holding(VALUE), ["./prefs.plist", "./value"]);
}

#[test]
fn a_mac_with_a_new_computer_name_refuses_direct_requests_in_every_mode() {
    for (mode, command) in [("read", "plan"), ("settings", "apply"), ("manage", "apply")] {
        let world = World::with_two_settings(&format!("new-name-{mode}"));
        world.open();
        world.grant(mode, None);
        let own = world.read("agent.sh").replace(" '--machine' 'T'", "");
        std::fs::write(world.dir.join("agent.sh"), own).unwrap();
        program(&world.dir.join("bin/scutil"), "#!/bin/sh\necho T\n");
        let (_, out) = world.direct("plan");
        assert!(out.contains("2 changes pending"), "{mode}: {out}");
        program(&world.dir.join("bin/scutil"), "#!/bin/sh\necho 'Pult 2'\n");
        let (code, out) = world.direct(command);
        assert_eq!(code, 1, "{mode}: {out}");
        let told = "macOS calls the agent's Mac Pult 2 now, and heimr knows it as T";
        assert!(out.contains(told), "{mode}: {out}");
        assert!(out.contains("machine rename T 'Pult 2'"), "{mode}: {out}");
        assert_eq!(world.setting_of("k"), 1, "{mode}: {out}");
    }
}
