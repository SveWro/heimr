use heimr::answers::{only_asks, remembered, Answers};
use heimr::system::{Output, RealSystem, System};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const INFO: &[&str] = &["info", "--json=v2", "--installed"];

fn keep(a: &mut Answers, cmd: &str, args: &[&str], code: i32) {
    let (_, turn) = a.before(cmd, args);
    a.after(cmd, args, turn, &Output::text(code, "list", ""));
}

fn known(a: &mut Answers, cmd: &str, args: &[&str]) -> bool {
    a.before(cmd, args).0.is_some()
}

#[test]
fn a_listing_is_kept_until_something_could_change_it() {
    for (cmd, args) in [
        ("brew", &["upgrade", "node"][..]),
        ("brew", &["update", "--quiet"]),
        ("brew", &["tap", "me/tap"]),
        ("brew", &["bundle", "cleanup", "--force"]),
        ("sudo", &["-n", "mas", "upgrade"]),
        ("npm", &["uninstall", "-g", "x"]),
        ("sh", &["-c", "curl | sh"]),
        ("git", &["-C", "/opt/homebrew", "reset", "--hard"]),
        ("some-tool", &[]),
        ("rustup", &["toolchain", "install", "stable"]),
        ("rustup", &["update"]),
        ("pkgutil", &["--forget", "com.example.tool"]),
        ("/opt/homebrew/bin/brew", &["upgrade"]),
        ("/usr/bin/sudo", &["-k"]),
    ] {
        let mut a = Answers::default();
        keep(&mut a, "brew", INFO, 0);
        assert!(known(&mut a, "brew", INFO));
        assert!(!only_asks(cmd, args), "{cmd} {args:?}");
        a.before(cmd, args);
        assert!(!known(&mut a, "brew", INFO), "{cmd} {args:?}");
    }
    for (cmd, args) in [
        ("defaults", &["export", "com.apple.dock", "-"][..]),
        ("brew", &["deps", "--installed"]),
        ("brew", &["upgrade", "--help"]),
        ("brew", &["bundle", "cleanup", "--file", "/tmp/Brewfile"]),
        ("git", &["-C", "/repo", "rev-parse", "HEAD"]),
        ("rustup", &["check"]),
        ("rustup", &["toolchain", "list"]),
        ("wallpaper", &["get"]),
        ("osascript", &["-e", "tell application \"System Events\""]),
        ("pkgutil", &["--file-info", "/Applications/Firefox.app"]),
        ("curl", &["-sL", "https://index.crates.io/tr/un/trunk"]),
        ("/usr/bin/which", &["rustc"]),
    ] {
        let mut a = Answers::default();
        keep(&mut a, "brew", INFO, 0);
        a.before(cmd, args);
        assert!(known(&mut a, "brew", INFO), "{cmd} {args:?}");
    }
}

#[test]
fn a_failed_or_overtaken_listing_is_not_kept() {
    let mut a = Answers::default();
    keep(&mut a, "brew", INFO, 1);
    assert!(!known(&mut a, "brew", INFO));
    let (_, turn) = a.before("brew", INFO);
    a.forget();
    a.after("brew", INFO, turn, &Output::text(0, "old", ""));
    assert!(!known(&mut a, "brew", INFO));
    keep(&mut a, "brew", &["search", "x"], 0);
    assert!(!known(&mut a, "brew", &["search", "x"]));
}

#[test]
fn a_pause_lets_the_next_question_reach_the_tool() {
    let asked = std::cell::Cell::new(0);
    let list = || {
        remembered("mas", &["list"], || {
            asked.set(asked.get() + 1);
            Ok(Output::text(0, "", ""))
        })
        .unwrap()
    };
    list();
    list();
    assert_eq!(asked.get(), 1);
    RealSystem.pause(1);
    list();
    assert_eq!(asked.get(), 2);
}

struct Mac {
    dir: PathBuf,
}

const BREW: &str = r#"#!/bin/sh
echo "$*" >> "$HEIMR_HOME/brew.log"
version=1.0
[ -f "$HEIMR_HOME/upgraded" ] && version=2.0
outdated=true
[ -f "$HEIMR_HOME/upgraded" ] && outdated=false
case "$*" in
  "info --json=v2 --installed") echo "{\"formulae\":[{\"name\":\"node\",\"full_name\":\"node\",\"aliases\":[\"nodejs\"],\"linked_keg\":\"$version\",\"installed\":[{\"version\":\"$version\",\"installed_on_request\":true}],\"versions\":{\"stable\":\"2.0\"},\"revision\":0,\"outdated\":$outdated,\"pinned\":false}],\"casks\":[]}" ;;
  "--version") echo "Homebrew 7.0.21" ;;
  "upgrade --help") echo "--formula --cask --no-quit" ;;
  upgrade*) touch "$HEIMR_HOME/upgraded" ;;
esac
exit 0
"#;

impl Mac {
    fn new(name: &str) -> Mac {
        let dir = std::env::temp_dir().join(format!("heimr-answers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let mac = Mac { dir };
        mac.tool("brew", BREW);
        for tool in ["mas", "rustup", "cargo"] {
            mac.tool(tool, "#!/bin/sh\nexit 1\n");
        }
        let config = "[machine.TestMac]\n\n[manage]\ndefaults = false\nfiles = false\ndock = false\n\n[packages]\nformulae = [\"node\"]\n";
        std::fs::write(mac.dir.join("repo/heimr.toml"), config).unwrap();
        mac
    }

    fn tool(&self, name: &str, text: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn heimr(&self, args: &[&str]) -> (i32, String) {
        let _ = std::fs::remove_file(self.dir.join("brew.log"));
        let out = Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["--machine", "TestMac", "--repo"])
            .arg(self.dir.join("repo"))
            .arg("--state")
            .arg(self.dir.join("state.json"))
            .args(args)
            .env("HEIMR_HOME", &self.dir)
            .env("PATH", path_with(&self.dir.join("bin")))
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&text).into_owned(),
        )
    }

    fn asked(&self, call: &str) -> usize {
        std::fs::read_to_string(self.dir.join("brew.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| *l == call)
            .count()
    }
}

fn path_with(dir: &Path) -> String {
    format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", dir.display())
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn an_upgrade_asks_homebrew_once_before_and_once_after() {
    let mac = Mac::new("upgrade");
    let (code, text) = mac.heimr(&["upgrade", "nodejs", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Upgraded 1 package."), "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 2, "{text}");
    let (code, text) = mac.heimr(&["upgrade", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
}

#[test]
fn crates_and_toolchains_do_not_make_an_upgrade_ask_homebrew_again() {
    let mac = Mac::new("crates");
    mac.tool(
        "rustup",
        "#!/bin/sh\ncase \"$*\" in\n--version) echo 'rustup 1.28.0' ;;\n'toolchain list') echo 'stable-aarch64-apple-darwin (active, default)' ;;\ncheck) echo 'stable-aarch64-apple-darwin - Up to date : 1.90.0' ;;\nesac\n",
    );
    mac.tool(
        "curl",
        "#!/bin/sh\necho '{\"vers\":\"0.21.14\",\"yanked\":false}'\nprintf 200 >&2\n",
    );
    std::fs::create_dir_all(mac.dir.join(".cargo")).unwrap();
    std::fs::write(
        mac.dir.join(".cargo/.crates2.json"),
        r#"{"installs":{"trunk 0.21.14 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    )
    .unwrap();
    let (code, text) = mac.heimr(&["upgrade", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 2, "{text}");
    let (code, text) = mac.heimr(&["upgrade", "--yes"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
}

#[test]
fn an_apply_without_packages_asks_homebrew_once() {
    let mac = Mac::new("apply");
    let picture = mac.dir.join("repo/beach.png");
    std::fs::write(&picture, b"\x89PNG\r\n\x1a\n").unwrap();
    mac.tool("osascript", "#!/bin/sh\nexit 1\n");
    mac.tool(
        "wallpaper",
        "#!/bin/sh\ncase \"$1\" in\nget) cat \"$HEIMR_HOME/shown\" ;;\nset) for p; do :; done; echo \"$p\" > \"$HEIMR_HOME/shown\" ;;\nesac\n",
    );
    let shown = mac.dir.join("shown");
    std::fs::write(&shown, "/old.jpg\n").unwrap();
    let config = "[machine.TestMac]\n\n[manage]\ndefaults = false\nfiles = false\ndock = false\nmenubar = false\nappearance = false\nterminal = false\nsudo = false\napps = false\nheadless = false\n\n[packages]\nformulae = [\"node\"]\n\n[wallpaper]\nsource = \"file\"\npath = \"beach.png\"\n";
    std::fs::write(mac.dir.join("repo/heimr.toml"), config).unwrap();
    let (code, text) = mac.heimr(&["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{text}");
    let now = std::fs::read_to_string(&shown).unwrap();
    assert!(now.contains("beach.png"), "{now} {text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
    let (code, text) = mac.heimr(&["apply"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
}

#[test]
fn doctor_and_prune_read_the_packages_once() {
    let mac = Mac::new("doctor");
    let (_, text) = mac.heimr(&["doctor"]);
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
    assert_eq!(mac.asked("--version"), 1, "{text}");
    let (_, text) = mac.heimr(&["prune"]);
    assert_eq!(mac.asked("info --json=v2 --installed"), 1, "{text}");
}

const NPM: &str = r#"#!/bin/sh
echo "npm $*" >> "$HEIMR_HOME/brew.log"
version=1.0.0
[ -f "$HEIMR_HOME/newer" ] && version=1.1.0
case "$*" in
  "ls -g --json --depth=0") echo "{\"dependencies\":{\"cowsay\":{\"version\":\"$version\"}}}" ;;
  outdated*) echo '{"cowsay":{"current":"1.0.0","latest":"1.1.0"}}'; exit 1 ;;
  "view cowsay@1.0.0 "*) echo '"1.0.0"' ;;
  install*cowsay@1.1.0) touch "$HEIMR_HOME/newer" ;;
  *) exit 1 ;;
esac
"#;

const CODE: &str = r#"#!/bin/sh
version=1.0.0
[ -f "$HEIMR_HOME/extended" ] && version=1.2.0
case "$*" in
  --version) echo 1.147.0 ;;
  --help) echo "  --update-extensions" ;;
  --list-extensions) echo golang.go ;;
  "--list-extensions --show-versions") echo "golang.go@$version" ;;
  --update-extensions) touch "$HEIMR_HOME/extended" ;;
esac
"#;

#[test]
fn an_npm_and_an_editor_run_are_seen_in_the_check_afterwards() {
    let mac = Mac::new("npm");
    mac.tool("npm", NPM);
    mac.tool("code", CODE);
    let (code, text) = mac.heimr(&["upgrade", "--yes", "--except", "node"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("cowsay 1.1.0"), "{text}");
    assert!(text.contains("golang.go 1.0.0 to 1.2.0"), "{text}");
    assert!(text.contains("Upgraded 2 packages."), "{text}");
    assert_eq!(mac.asked("npm ls -g --json --depth=0"), 2, "{text}");
    assert_eq!(mac.asked("info --json=v2 --installed"), 2, "{text}");
}

#[test]
fn questions_about_newer_tools_keep_what_is_known() {
    for (cmd, args) in [
        ("npm", ["outdated", "-g"].as_slice()),
        ("go", &["list", "-C", "/", "-m"]),
        ("uv", &["tool", "dir"]),
        ("uv", &["tool", "list", "--outdated"]),
        ("code", &["--list-extensions", "--show-versions"]),
        ("cursor", &["--list-extensions", "--show-versions"]),
    ] {
        assert!(only_asks(cmd, args), "{cmd} {args:?}");
    }
    for (cmd, args) in [
        ("npm", ["install", "-g"].as_slice()),
        ("go", &["install", "-C", "/"]),
        ("uv", &["tool", "upgrade", "ruff"]),
        ("code", &["--update-extensions"]),
        ("code", &["--install-extension", "a.b"]),
    ] {
        assert!(!only_asks(cmd, args), "{cmd} {args:?}");
    }
}
