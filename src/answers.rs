use crate::system::Output;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const GOOD_FOR: Duration = Duration::from_secs(60);

const LISTINGS: [&[&str]; 19] = [
    &["brew", "info", "--json=v2", "--installed"],
    &["brew", "list", "--formula"],
    &["brew", "--cellar"],
    &["brew", "tap"],
    &["brew", "--version"],
    &["brew", "--repository"],
    &["mas", "list"],
    &["mas", "outdated", "--json"],
    &["code", "--list-extensions"],
    &["code", "--version"],
    &["codium", "--list-extensions"],
    &["cursor", "--list-extensions"],
    &["code-insiders", "--list-extensions"],
    &["npm", "ls", "-g", "--json", "--depth=0"],
    &["uv", "tool", "list"],
    &["go", "env", "GOBIN"],
    &["go", "env", "GOPATH"],
    &["scutil", "--get", "ComputerName"],
    &["ioreg", "-rd1", "-c", "IOPlatformExpertDevice"],
];

const READERS: [&str; 31] = [
    "codesign",
    "curl",
    "defaults",
    "dscl",
    "fdesetup",
    "find",
    "gh",
    "glab",
    "id",
    "killall",
    "launchctl",
    "ls",
    "mdfind",
    "mdls",
    "open",
    "osascript",
    "pgrep",
    "plutil",
    "pmset",
    "ps",
    "rustc",
    "scutil",
    "ssh",
    "ssh-keygen",
    "stat",
    "sw_vers",
    "sysctl",
    "test",
    "uname",
    "which",
    "xcode-select",
];

const ASKING: [(&str, &[&str]); 14] = [
    (
        "brew",
        &[
            "--cache", "--prefix", "cat", "config", "deps", "info", "list", "outdated", "search",
            "tap-info", "uses",
        ],
    ),
    ("mas", &["help", "info", "outdated", "search", "version"]),
    ("npm", &["--version", "ls", "outdated", "view"]),
    ("cargo", &["--version", "search"]),
    ("go", &["env", "list", "version"]),
    ("pkgutil", &["--file-info"]),
    ("rustup", &["--version", "check", "show"]),
    (
        "git",
        &[
            "cat-file",
            "check-ignore",
            "config",
            "diff",
            "for-each-ref",
            "log",
            "ls-files",
            "ls-remote",
            "merge-base",
            "remote",
            "rev-list",
            "rev-parse",
            "show",
            "status",
            "symbolic-ref",
            "var",
        ],
    ),
    ("uv", &["--version"]),
    ("wallpaper", &["get"]),
    ("code", &["--list-extensions", "--version"]),
    ("codium", &["--list-extensions", "--version"]),
    ("cursor", &["--list-extensions", "--version"]),
    ("code-insiders", &["--list-extensions", "--version"]),
];

const ASKING_PAIRS: [(&str, [&str; 2]); 6] = [
    ("brew", ["doctor", "check_access_directories"]),
    ("brew", ["services", "list"]),
    ("brew", ["trust", "--json=v1"]),
    ("rustup", ["toolchain", "list"]),
    ("uv", ["tool", "dir"]),
    ("uv", ["tool", "list"]),
];

struct Kept {
    output: Output,
    at: Instant,
}

#[derive(Default)]
pub struct Answers {
    kept: HashMap<String, Kept>,
    turn: u64,
}

fn line(cmd: &str, args: &[&str]) -> String {
    std::iter::once(cmd)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join("\u{0}")
}

fn is_listing(cmd: &str, args: &[&str]) -> bool {
    LISTINGS.iter().any(|l| l[0] == cmd && l[1..] == *args)
}

fn file_name(cmd: &str) -> &str {
    cmd.rsplit('/').next().unwrap_or(cmd)
}

pub fn only_asks(cmd: &str, args: &[&str]) -> bool {
    let mut words = args;
    while let ("git", ["-C" | "-c", _, rest @ ..]) = (cmd, words) {
        words = rest;
    }
    is_listing(cmd, args)
        || READERS.contains(&file_name(cmd))
        || (cmd != "git" && words.last() == Some(&"--help"))
        || ASKING_PAIRS
            .iter()
            .any(|(c, pair)| *c == cmd && words.starts_with(pair))
        || (cmd == "brew"
            && words.starts_with(&["bundle", "cleanup"])
            && !words.contains(&"--force"))
        || ASKING
            .iter()
            .any(|(c, subs)| *c == cmd && words.first().is_some_and(|w| subs.contains(w)))
}

impl Answers {
    pub fn before(&mut self, cmd: &str, args: &[&str]) -> (Option<Output>, u64) {
        if !only_asks(cmd, args) {
            self.forget();
        }
        let known = self
            .kept
            .get(&line(cmd, args))
            .filter(|k| k.at.elapsed() < GOOD_FOR)
            .map(|k| k.output.clone());
        (known, self.turn)
    }

    pub fn after(&mut self, cmd: &str, args: &[&str], turn: u64, output: &Output) {
        if !only_asks(cmd, args) {
            self.forget();
        } else if output.ok() && turn == self.turn && is_listing(cmd, args) {
            self.kept.insert(
                line(cmd, args),
                Kept {
                    output: output.clone(),
                    at: Instant::now(),
                },
            );
        }
    }

    pub fn forget(&mut self) {
        self.kept.clear();
        self.turn += 1;
    }
}

static ANSWERS: Mutex<Option<Answers>> = Mutex::new(None);

fn with<T>(act: impl FnOnce(&mut Answers) -> T) -> T {
    let mut held = ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
    act(held.get_or_insert_with(Answers::default))
}

pub fn forget() {
    with(Answers::forget);
}

pub fn remembered(
    cmd: &str,
    args: &[&str],
    run: impl FnOnce() -> anyhow::Result<Output>,
) -> anyhow::Result<Output> {
    let (known, turn) = with(|a| a.before(cmd, args));
    if let Some(output) = known {
        return Ok(output);
    }
    let out = run();
    match &out {
        Ok(o) => with(|a| a.after(cmd, args, turn, o)),
        Err(_) if !only_asks(cmd, args) => forget(),
        Err(_) => {}
    }
    out
}

pub fn changing<T>(cmd: &str, args: &[&str], run: impl FnOnce() -> T) -> T {
    let changes = !only_asks(cmd, args);
    if changes {
        forget();
    }
    let out = run();
    if changes {
        forget();
    }
    out
}
