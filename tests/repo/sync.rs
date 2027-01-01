use heimr::base::stamped;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const GITCONFIG: &str = "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n[advice]\n\tdetachedHead = false\n";

fn sandbox(kind: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heimr-{kind}-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::write(dir.join("gitconfig"), GITCONFIG).unwrap();
    dir
}

fn base_env(dir: &Path, c: &mut Command) {
    c.env("GIT_CONFIG_GLOBAL", dir.join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HEIMR_HOME", dir.join("home"))
        .env_remove("HEIMR_REPO")
        .env_remove("HEIMR_MACHINE");
}

trait Harness {
    fn dir(&self) -> &Path;

    fn bin(&self) -> &Path;

    fn env(&self, c: &mut Command) {
        base_env(self.dir(), c);
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.current_dir(cwd).args(args);
        self.env(&mut c);
        let o = c.output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", text(&o));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn heimr(&self, repo: &Path, machine: &str, args: &[&str]) -> Output {
        let mut c = Command::new(self.bin());
        c.arg("--repo")
            .arg(repo)
            .arg("--machine")
            .arg(machine)
            .arg("--state")
            .arg(self.dir().join(format!("state-{machine}.json")))
            .args(args);
        self.env(&mut c);
        c.output().unwrap()
    }

    fn seed(&self, sub: &str, config: &str, macs: [&str; 2]) {
        let dir = self.dir();
        self.git(dir, &["init", "--quiet", "--bare", "remote.git"]);
        self.git(dir, &["clone", "--quiet", "remote.git", "seed"]);
        let seed = dir.join("seed").join(sub);
        std::fs::create_dir_all(&seed).unwrap();
        std::fs::write(seed.join("heimr.toml"), config).unwrap();
        let o = self.heimr(&seed, "Air", &["docs"]);
        assert!(o.status.success(), "{}", text(&o));
        self.git(&seed, &["add", "-A"]);
        self.git(&seed, &["commit", "--quiet", "-m", "start"]);
        self.git(&seed, &["push", "--quiet", "origin", "HEAD"]);
        for m in macs {
            self.git(dir, &["clone", "--quiet", "remote.git", m]);
        }
    }
}

struct World {
    dir: PathBuf,
}

const CONFIG: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.synctest\"]\na = 1\n\n[packages]\nformulae = [\n  \"git\", # vcs\n  \"jq\",\n]\n";

impl World {
    fn new(name: &str) -> World {
        World::with(name, "", CONFIG)
    }

    fn with(name: &str, sub: &str, config: &str) -> World {
        let w = World {
            dir: sandbox("sync", name),
        };
        std::fs::create_dir_all(w.dir.join("tmp")).unwrap();
        w.seed(sub, config, ["Air", "Pro"]);
        w
    }

    fn mac(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn file(&self, mac: &str, rel: &str) -> String {
        std::fs::read_to_string(self.mac(mac).join(rel)).unwrap()
    }

    fn put(&self, mac: &str, rel: &str, text: &str) {
        std::fs::write(self.mac(mac).join(rel), text).unwrap();
    }

    fn remote_config(&self) -> String {
        self.git(&self.dir.join("remote.git"), &["show", "main:heimr.toml"])
    }

    fn edit(&self, mac: &str, from: &str, to: &str) {
        let path = self.mac(mac).join("heimr.toml");
        let path = if path.exists() {
            path
        } else if self.mac(mac).join("mac/heimr.toml").exists() {
            self.mac(mac).join("mac/heimr.toml")
        } else {
            self.mac(mac).join("Mäcs/heimr.toml")
        };
        let old = std::fs::read_to_string(&path).unwrap();
        assert!(old.contains(from), "{old}");
        std::fs::write(&path, old.replacen(from, to, 1)).unwrap();
    }
}

impl Harness for World {
    fn dir(&self) -> &Path {
        &self.dir
    }

    fn bin(&self) -> &Path {
        Path::new(env!("CARGO_BIN_EXE_heimr"))
    }

    fn env(&self, c: &mut Command) {
        base_env(&self.dir, c);
        c.env("TMPDIR", self.dir.join("tmp"));
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn ok(o: Output) -> String {
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    t
}

#[test]
fn two_macs_push_to_the_same_repository() {
    let w = World::new("push");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "ripgrep", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "fzf", "--type", "formula"]));
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(out.contains("Took 1 new commit from"), "{out}");
    assert!(out.contains("Pushed 1 commit to"), "{out}");
    let remote = w.remote_config();
    assert!(
        remote.contains("formulae = [\n  \"fzf\",\n  \"git\", # vcs\n  \"jq\",\n  \"ripgrep\",\n]"),
        "{remote}"
    );
    w.git(&w.dir, &["clone", "--quiet", "remote.git", "check"]);
    let fresh = w.heimr(&w.mac("check"), "Air", &["docs", "--check"]);
    assert!(
        fresh.status.success(),
        "the catalog is current: {}",
        text(&fresh)
    );
    let out = ok(w.heimr(&air, "Air", &["sync"]));
    assert!(out.contains("Took 1 new commit from"), "{out}");
    let local = std::fs::read_to_string(air.join("heimr.toml")).unwrap();
    assert!(local.contains("\"fzf\""), "{local}");
}

#[test]
fn additions_at_the_same_place_are_combined() {
    let w = World::new("adjacent");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(out.contains("combining the changes in heimr.toml"), "{out}");
    let remote = w.remote_config();
    assert!(
        remote.contains("formulae = [\n  \"git\", # vcs\n  \"jq\",\n  \"zoxide\",\n  \"zsh\",\n]"),
        "{remote}"
    );
    let log = w.git(&pro, &["log", "--format=%s"]);
    assert_eq!(log.lines().count(), 3, "{log}");
}

#[test]
fn a_real_conflict_leaves_everything_as_it_was() {
    let w = World::new("conflict");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1", "a = 2");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1", "a = 3");
    let before = w.git(&pro, &["rev-parse", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("defaults.dev.heimr.synctest.a"), "{out}");
    assert!(
        out.contains("has 2") && out.contains("commit has 3"),
        "{out}"
    );
    let status = w.git(&pro, &["status", "--porcelain"]);
    assert!(status.trim().is_empty(), "{status}");
    assert!(!pro.join(".git/rebase-merge").exists());
    let after = w.git(&pro, &["rev-parse", "HEAD"]);
    assert_ne!(before, after, "the local commit exists");
    let head = w.git(&pro, &["show", "HEAD:heimr.toml"]);
    assert!(head.contains("a = 3"), "{head}");
    let remote = w.remote_config();
    assert!(remote.contains("a = 2"), "{remote}");
}

#[test]
fn sync_combines_local_commits_and_shows_the_combined_state() {
    let w = World::new("sync");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let out = ok(w.heimr(&air, "Air", &["sync"]));
    assert!(out.contains("put this Mac's commits on top"), "{out}");
    assert!(out.contains("1 local commit not pushed yet"), "{out}");
    assert!(
        out.contains("dev.heimr.synctest c"),
        "status after sync uses the combined file: {out}"
    );
    let out = ok(w.heimr(&air, "Air", &["commit", "--push"]));
    assert!(out.contains("nothing to commit"), "{out}");
    assert!(out.contains("Pushed 1 commit to"), "{out}");
    let remote = w.remote_config();
    assert!(
        remote.contains("a = 1") && remote.contains("b = 1") && remote.contains("c = 1"),
        "{remote}"
    );
}

const DOTFILES: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\ndefaults = false\napps = false\nheadless = false\n";

fn at_home(w: &World, mac: &str, args: &[&str]) -> String {
    named_at_home(w, (mac, mac), args)
}

fn named_at_home(w: &World, (mac, name): (&str, &str), args: &[&str]) -> String {
    let mut c = Command::new(w.bin());
    c.arg("--repo").arg(w.mac(mac)).args(["--machine", name]);
    c.arg("--state")
        .arg(w.dir.join(format!("state-{mac}.json")));
    c.args(args);
    w.env(&mut c);
    c.env("HEIMR_HOME", home_of(w, mac));
    let tools = w.dir.join("bin");
    c.env(
        "PATH",
        format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", tools.display()),
    );
    text(&c.output().unwrap())
}

fn home_of(w: &World, mac: &str) -> PathBuf {
    let home = w.dir.join(format!("home-{mac}"));
    std::fs::create_dir_all(&home).unwrap();
    home
}

fn dotfile_in_step(name: &str) -> World {
    let w = World::with(name, "", DOTFILES);
    for mac in ["Air", "Pro"] {
        std::fs::write(home_of(&w, mac).join(".toolrc"), "first\n").unwrap();
    }
    at_home(&w, "Air", &["files", "add", ".toolrc"]);
    at_home(&w, "Air", &["commit", "--push"]);
    at_home(&w, "Pro", &["sync"]);
    w
}

fn captured_and_pushed(w: &World, mac: &str, value: &str) {
    std::fs::write(home_of(w, mac).join(".toolrc"), value).unwrap();
    at_home(w, mac, &["capture", "--yes"]);
    let said = at_home(w, mac, &["commit", "--push"]);
    assert!(said.contains("Pushed 1 commit"), "{said}");
}

#[test]
fn a_change_from_another_mac_after_a_pushed_capture_is_applied() {
    for theirs in ["third\n", "first\n"] {
        let w = dotfile_in_step(&format!("pushed-capture-{}", theirs.trim()));
        captured_and_pushed(&w, "Air", "second\n");
        at_home(&w, "Pro", &["sync"]);
        at_home(&w, "Pro", &["apply", "--yes"]);
        captured_and_pushed(&w, "Pro", theirs);
        let said = at_home(&w, "Air", &["sync"]);
        assert!(said.contains("1 to apply"), "{theirs}: {said}");
        at_home(&w, "Air", &["apply", "--yes"]);
        let here = std::fs::read_to_string(home_of(&w, "Air").join(".toolrc")).unwrap();
        assert_eq!(here, theirs);
    }
}

#[test]
fn a_push_that_takes_new_commits_settles_the_capture_first() {
    let w = dotfile_in_step("push-settles");
    captured_and_pushed(&w, "Air", "second\n");
    at_home(&w, "Pro", &["sync"]);
    at_home(&w, "Pro", &["apply", "--yes"]);
    captured_and_pushed(&w, "Pro", "third\n");
    w.put(
        "Air",
        "heimr.toml",
        &format!("{DOTFILES}\n[settings]\nadvice = false\n"),
    );
    let said = at_home(&w, "Air", &["commit", "--push"]);
    assert!(said.contains("Took 1 new commit"), "{said}");
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("1 to apply"), "{said}");
}

const PACKAGE_AND_KEY: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[packages]\nformulae = [\"jq\"]\n\n[defaults.\"dev.t\"]\nk = 1\nstays = 1\n";

fn has_package_and_key(w: &World, mac: &str, both: bool) {
    let home = home_of(w, mac);
    let (formula, key) = if both {
        (
            r#"{"name":"jq","full_name":"jq","installed":[{"installed_on_request":true}]}"#,
            "<key>k</key><integer>1</integer>",
        )
    } else {
        ("", "")
    };
    let brew = format!("{{\"formulae\":[{formula}],\"casks\":[]}}");
    std::fs::write(home.join("brew.json"), brew).unwrap();
    let domain = format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{key}<key>stays</key><integer>1</integer></dict></plist>");
    std::fs::write(home.join("dev.t.plist"), domain).unwrap();
}

fn tool(w: &World, name: &str, call: &str, file: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = w.dir.join("bin").join(name);
    let body =
        format!("#!/bin/sh\ncase \"$*\" in \"{call}\") cat \"$HEIMR_HOME/{file}\" ;; esac\n");
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn removed_here_and_added_again(name: &str) -> World {
    let w = World::with(name, "", PACKAGE_AND_KEY);
    std::fs::create_dir_all(w.dir.join("bin")).unwrap();
    tool(&w, "brew", "info --json=v2 --installed", "brew.json");
    tool(&w, "defaults", "export dev.t -", "dev.t.plist");
    for mac in ["Air", "Pro"] {
        has_package_and_key(&w, mac, true);
        let state = format!("{{\"machine\":\"{mac}\"}}");
        std::fs::write(w.dir.join(format!("state-{mac}.json")), state).unwrap();
        let said = at_home(&w, mac, &["status"]);
        assert!(said.contains("Everything in sync"), "{said}");
    }
    has_package_and_key(&w, "Air", false);
    let said = at_home(&w, "Air", &["capture", "--yes"]);
    assert!(said.contains("2 entries written"), "{said}");
    let said = at_home(&w, "Air", &["commit", "--push"]);
    assert!(said.contains("Pushed 1 commit"), "{said}");
    at_home(&w, "Pro", &["sync"]);
    w.put("Pro", "heimr.toml", PACKAGE_AND_KEY);
    let said = at_home(&w, "Pro", &["commit", "--push"]);
    assert!(said.contains("Pushed 1 commit"), "{said}");
    w
}

#[test]
fn a_captured_removal_that_another_mac_takes_back_is_new() {
    let w = removed_here_and_added_again("removal-sync");
    let said = at_home(&w, "Air", &["sync"]);
    assert!(said.contains("2 new"), "{said}");
    assert!(!said.contains("to capture"), "{said}");
    at_home(&w, "Air", &["capture", "--yes"]);
    assert_eq!(w.file("Air", "heimr.toml"), PACKAGE_AND_KEY);
}

#[test]
fn a_push_settles_a_captured_removal_before_it_takes_new_commits() {
    let w = removed_here_and_added_again("removal-push");
    let config = w.file("Air", "heimr.toml");
    w.put(
        "Air",
        "heimr.toml",
        &format!("{config}\n[settings]\nadvice = false\n"),
    );
    let said = at_home(&w, "Air", &["commit", "--push"]);
    assert!(said.contains("Took 1 new commit"), "{said}");
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("2 new"), "{said}");
    assert!(!said.contains("to capture"), "{said}");
}

const OWN_KEY: &str = "[machine.Air]\n\n[machine.Pro]\n\n[machine.Pro.defaults.\"dev.t\"]\nk = 1\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n";

fn with_a_key_of_its_own(name: &str) -> World {
    let w = World::with(name, "", OWN_KEY);
    std::fs::create_dir_all(w.dir.join("bin")).unwrap();
    tool(&w, "defaults", "export dev.t -", "dev.t.plist");
    has_package_and_key(&w, "Pro", true);
    std::fs::write(w.dir.join("state-Pro.json"), "{\"machine\":\"Pro\"}").unwrap();
    let said = at_home(&w, "Pro", &["status"]);
    assert!(said.contains("Everything in sync"), "{said}");
    w
}

fn pushed_from_air(w: &World, config: &str) {
    let air = w.mac("Air");
    w.put("Air", "heimr.toml", config);
    w.git(&air, &["commit", "-qam", "air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn a_section_that_was_away_for_a_while_keeps_what_this_mac_remembers() {
    let w = with_a_key_of_its_own("section-away");
    let (start, _) = OWN_KEY.split_once("[machine.Pro]").unwrap();
    let (_, rest) = OWN_KEY.split_once("[manage]").unwrap();
    pushed_from_air(&w, &format!("{start}[manage]{rest}"));
    let said = at_home(&w, "Pro", &["sync"]);
    assert!(said.contains("no [machine.Pro] section"), "{said}");
    pushed_from_air(&w, &OWN_KEY.replace("k = 1", "k = 2"));
    let said = at_home(&w, "Pro", &["sync"]);
    assert!(said.contains("1 to apply"), "{said}");
}

#[test]
fn a_mistyped_machine_name_leaves_the_memory_of_this_mac_alone() {
    let w = with_a_key_of_its_own("section-typo");
    let state = w.dir.join("state-Pro.json");
    let kept = std::fs::read_to_string(&state).unwrap();
    let mut kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    kept.as_object_mut().unwrap().remove("machine");
    std::fs::write(&state, kept.to_string()).unwrap();
    pushed_from_air(&w, &OWN_KEY.replace("k = 1", "k = 2"));
    let said = named_at_home(&w, ("Pro", "Por"), &["sync"]);
    assert!(said.contains("Took 1 new commit"), "{said}");
    let now: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(now, kept, "{said}");
    let said = at_home(&w, "Pro", &["status"]);
    assert!(said.contains("1 to apply"), "{said}");
}

fn reads_of_brew(w: &World, args: &[&str]) -> (usize, String) {
    let log = home_of(w, "Air").join("brew.log");
    let _ = std::fs::remove_file(&log);
    let said = at_home(w, "Air", args);
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    let read = calls.lines().filter(|l| l.contains("--installed")).count();
    (read, said)
}

fn with_logged_brew(name: &str) -> World {
    use std::os::unix::fs::PermissionsExt;
    let w = World::with(name, "", PACKAGE_AND_KEY);
    let brew = w.dir.join("bin/brew");
    std::fs::create_dir_all(w.dir.join("bin")).unwrap();
    tool(&w, "defaults", "export dev.t -", "dev.t.plist");
    let body = "#!/bin/sh\necho \"$*\" >> \"$HEIMR_HOME/brew.log\"\ncase \"$*\" in \"info --json=v2 --installed\") cat \"$HEIMR_HOME/brew.json\" ;; esac\n";
    std::fs::write(&brew, body).unwrap();
    std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();
    has_package_and_key(&w, "Air", true);
    std::fs::write(w.dir.join("state-Air.json"), "{\"machine\":\"Air\"}").unwrap();
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("Everything in sync"), "{said}");
    w
}

#[test]
fn new_commits_come_in_without_a_read_of_the_packages_that_nothing_needs() {
    let w = with_logged_brew("packages-unread");
    for (from, to) in [
        ("stays = 1", "stays = 2"),
        ("[\"jq\"]", "[\"jq\", \"wget\"]"),
        ("[\"jq\", \"wget\"]", "[\"wget\"]"),
    ] {
        pushed_from_pro(&w, from, to);
        let (read, said) = reads_of_brew(&w, &["sync", "--no-status"]);
        assert!(said.contains("Took 1 new commit"), "{said}");
        assert_eq!(read, 0, "{to}: {said}");
    }
    let (read, said) = reads_of_brew(&w, &["status"]);
    assert_eq!(read, 1, "{said}");
    assert!(said.contains("wget"), "{said}");
}

fn pushed_from_pro(w: &World, from: &str, to: &str) {
    let pro = w.mac("Pro");
    w.edit("Pro", from, to);
    w.git(&pro, &["commit", "-qam", "pro"]);
    w.git(&pro, &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn a_package_that_was_never_seen_in_sync_is_read_before_a_commit_drops_it() {
    let w = with_logged_brew("packages-read");
    std::fs::write(w.dir.join("state-Air.json"), "{\"machine\":\"Air\"}").unwrap();
    pushed_from_pro(&w, "[\"jq\"]", "[]");
    let (read, said) = reads_of_brew(&w, &["sync", "--no-status"]);
    assert_eq!(read, 1, "{said}");
    let state = std::fs::read_to_string(w.dir.join("state-Air.json")).unwrap();
    assert!(state.contains("packages/formula/jq"), "{state}");
}

#[test]
fn a_package_captured_and_dropped_elsewhere_is_settled_first() {
    let w = with_logged_brew("packages-captured");
    pushed_from_pro(&w, "[\"jq\"]", "[]");
    at_home(&w, "Air", &["sync"]);
    let said = at_home(&w, "Air", &["capture", "packages", "jq", "--yes"]);
    assert!(said.contains("1 entry written"), "{said}");
    w.git(&w.mac("Air"), &["commit", "-qam", "plain"]);
    w.git(&w.mac("Air"), &["push", "-q", "origin", "HEAD"]);
    w.git(&w.mac("Pro"), &["pull", "-q"]);
    pushed_from_pro(&w, "stays = 1", "stays = 2");
    let (read, said) = reads_of_brew(&w, &["sync", "--no-status"]);
    assert!(said.contains("Took 1 new commit"), "{said}");
    assert_eq!(read, 0, "{said}");
    pushed_from_pro(&w, "\"jq\"", "");
    let (read, said) = reads_of_brew(&w, &["sync", "--no-status"]);
    assert_eq!(read, 1, "{said}");
    let state = std::fs::read_to_string(w.dir.join("state-Air.json")).unwrap();
    assert!(state.contains("packages/formula/jq"), "{state}");
    assert!(!state.contains("captured"), "{state}");
}

#[test]
fn a_capture_thrown_away_before_the_next_status_stays_pending() {
    let w = dotfile_in_step("thrown-away");
    std::fs::write(home_of(&w, "Air").join(".toolrc"), "second\n").unwrap();
    at_home(&w, "Air", &["capture", "--yes"]);
    w.git(&w.mac("Air"), &["checkout", "-q", "."]);
    captured_and_pushed(&w, "Pro", "third\n");
    let said = at_home(&w, "Air", &["sync"]);
    assert!(said.contains("1 in conflict"), "{said}");
}

fn set_back_after_a_capture(name: &str, commit: &[&str], back: &dyn Fn(&World)) -> World {
    let w = with_logged_brew(name);
    let domain = home_of(&w, "Air").join("dev.t.plist");
    let there = std::fs::read_to_string(&domain).unwrap();
    let bigger = there.replacen("<integer>1<", "<integer>2<", 1);
    std::fs::write(&domain, bigger).unwrap();
    let said = at_home(&w, "Air", &["capture", "--yes"]);
    assert!(said.contains("1 entry written"), "{said}");
    if !commit.is_empty() {
        let said = at_home(&w, "Air", commit);
        assert!(said.to_lowercase().contains("commit"), "{said}");
    }
    back(&w);
    assert!(w.file("Air", "heimr.toml").contains("\nk = 1\n"));
    w
}

#[test]
fn a_value_set_back_after_a_committed_capture_is_applied() {
    let by_hand = |w: &World| w.edit("Air", "\nk = 2\n", "\nk = 1\n");
    let reverted = |w: &World| {
        w.git(&w.mac("Air"), &["revert", "--no-edit", "HEAD"]);
    };
    type Case<'a> = (&'a str, &'a [&'a str], &'a dyn Fn(&World));
    let cases: [Case; 3] = [
        ("set-back-commit", &["commit"], &by_hand),
        ("set-back-push", &["commit", "--push"], &by_hand),
        ("set-back-revert", &["commit", "--push"], &reverted),
    ];
    for (name, commit, back) in cases {
        let w = set_back_after_a_capture(name, commit, back);
        let said = at_home(&w, "Air", &["status"]);
        assert!(said.contains("1 to apply"), "{name}: {said}");
        at_home(&w, "Air", &["capture", "--yes"]);
        let config = w.file("Air", "heimr.toml");
        assert!(config.contains("\nk = 1\n"), "{name}: {config}");
    }
}

#[test]
fn a_value_set_back_after_a_plain_git_commit_is_applied_once_heimr_pushed_it() {
    let w = set_back_after_a_capture("set-back-plain", &[], &|w| {
        at_home(w, "Air", &["docs"]);
        w.git(&w.mac("Air"), &["commit", "-qam", "plain"]);
        let said = at_home(w, "Air", &["commit", "--push"]);
        assert!(said.contains("nothing to commit"), "{said}");
        assert!(said.contains("Pushed 1 commit"), "{said}");
        w.edit("Air", "\nk = 2\n", "\nk = 1\n");
    });
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("1 to apply"), "{said}");
}

#[test]
fn a_value_set_back_before_the_commit_stays_a_capture() {
    let by_hand = |w: &World| w.edit("Air", "\nk = 2\n", "\nk = 1\n");
    let w = set_back_after_a_capture("set-back-uncommitted", &[], &by_hand);
    at_home(&w, "Air", &["commit"]);
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("1 to capture"), "{said}");
}

#[test]
fn a_value_changed_on_the_mac_after_a_committed_capture_is_captured() {
    let w = set_back_after_a_capture("changed-again", &["commit", "--push"], &|w| {
        w.edit("Air", "\nk = 2\n", "\nk = 1\n");
    });
    w.edit("Air", "\nk = 1\n", "\nk = 2\n");
    let domain = home_of(&w, "Air").join("dev.t.plist");
    let there = std::fs::read_to_string(&domain).unwrap();
    std::fs::write(&domain, there.replacen("<integer>2<", "<integer>3<", 1)).unwrap();
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("1 to capture"), "{said}");
    at_home(&w, "Air", &["capture", "--yes"]);
    assert!(w.file("Air", "heimr.toml").contains("\nk = 3\n"));
}

#[test]
fn a_dotfile_copy_edited_after_a_committed_capture_is_applied() {
    let w = dotfile_in_step("set-back-dotfile");
    captured_and_pushed(&w, "Air", "second\n");
    w.git(&w.mac("Air"), &["revert", "--no-edit", "HEAD"]);
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("1 to apply"), "{said}");
}

#[test]
fn packages_added_or_removed_again_after_a_committed_capture_are_no_captures() {
    let w = with_logged_brew("set-back-packages");
    has_package_and_key(&w, "Air", false);
    let said = at_home(&w, "Air", &["capture", "--yes"]);
    assert!(said.contains("2 entries written"), "{said}");
    let (read, said) = reads_of_brew(&w, &["commit"]);
    assert_eq!(read, 0, "{said}");
    w.put("Air", "heimr.toml", PACKAGE_AND_KEY);
    let said = at_home(&w, "Air", &["status"]);
    assert!(said.contains("2 new"), "{said}");
    assert!(!said.contains("to capture"), "{said}");
}

#[test]
fn sync_without_the_status_only_takes_the_commits() {
    let w = World::new("nostatus");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let out = ok(w.heimr(&air, "Air", &["sync", "--no-status"]));
    assert!(out.contains("Took 1 new commit from"), "{out}");
    assert!(!out.contains("synctest"), "{out}");
    assert!(w.file("Air", "heimr.toml").contains("c = 1"));
    w.git(&air, &["remote", "set-url", "origin", "/nowhere"]);
    let o = w.heimr(&air, "Air", &["sync", "--no-status"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("git fetch failed"), "{}", text(&o));
    assert!(!text(&o).contains("local state"), "{}", text(&o));
    let o = w.heimr(&air, "Air", &["sync"]);
    assert!(text(&o).contains("showing the local state"), "{}", text(&o));
}

#[test]
fn sync_without_the_status_announces_none_when_it_stops() {
    let w = World::new("nostatus-conflict");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Pro", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    w.edit("Air", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    for (args, told) in [
        (["sync", "--no-status"].as_slice(), false),
        (&["sync"], true),
    ] {
        let o = w.heimr(&air, "Air", args);
        let said = text(&o);
        assert_eq!(o.status.code(), Some(1), "{said}");
        assert!(said.contains("sync --prefer remote"), "{said}");
        assert_eq!(said.contains("showing the local state"), told, "{said}");
    }
}

#[test]
fn sync_refuses_to_rebase_over_uncommitted_changes() {
    let w = World::new("dirty");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    w.edit("Air", "b = 1\n", "b = 2\n");
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let o = w.heimr(&air, "Air", &["sync"]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("uncommitted changes in heimr.toml"), "{out}");
    let local = std::fs::read_to_string(air.join("heimr.toml")).unwrap();
    assert!(
        local.contains("b = 2") && !local.contains("c = 1"),
        "{local}"
    );
}

#[test]
fn a_plain_git_commit_is_combined_and_the_catalog_follows() {
    let w = World::new("plaingit");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "  \"jq\",\n", "  \"jq\",\n  \"wget\",\n");
    w.git(&pro, &["commit", "-qam", "by hand"]);
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(
        out.contains("Pushed 2 commits to"),
        "the hand-made commit and the catalog: {out}"
    );
    let remote = w.remote_config();
    assert!(
        remote.contains("a = 2") && remote.contains("\"wget\""),
        "{remote}"
    );
    w.git(&w.dir, &["clone", "--quiet", "remote.git", "check"]);
    let fresh = w.heimr(&w.mac("check"), "Air", &["docs", "--check"]);
    assert!(fresh.status.success(), "{}", text(&fresh));
}

#[test]
fn a_commit_with_only_comments_survives() {
    let w = World::new("comments");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1\n", "# the answer\na = 1 # first\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    assert!(remote.contains("# the answer\na = 2 # first"), "{remote}");
}

#[test]
fn prefer_settles_a_conflict_that_would_otherwise_repeat() {
    let w = World::new("prefer");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1\n", "a = 4\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("--prefer remote") && out.contains("--prefer local"),
        "{out}"
    );
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push", "--prefer", "local"]));
    assert!(out.contains("Pushed"), "{out}");
    assert!(w.remote_config().contains("a = 4"));
    let out = ok(w.heimr(&air, "Air", &["sync"]));
    assert!(out.contains("Took 1 new commit"), "{out}");
    assert!(w.file("Air", "heimr.toml").contains("a = 4"));
}

fn with_union_for_every_toml(name: &str) -> World {
    let list = "formulae = [\n  \"eza\",\n  \"fd\",\n  \"jq\",\n]\n";
    let config = CONFIG.replace(CONFIG.split_once("[packages]\n").unwrap().1, list);
    let w = World::with(name, "mac", &config);
    w.put("Air", ".gitattributes", "*.toml merge=union\n");
    w.put("Air", "other.toml", "a = 1\n");
    let air = w.mac("Air");
    w.git(&air, &["add", ".gitattributes", "other.toml"]);
    w.git(&air, &["commit", "--quiet", "-m", "union"]);
    w.git(&air, &["push", "--quiet"]);
    w.git(&w.mac("Pro"), &["pull", "--quiet"]);
    w
}

#[test]
fn a_merge_attribute_for_every_toml_leaves_heimr_toml_to_heimr() {
    let w = with_union_for_every_toml("union");
    let (air, pro) = (w.mac("Air/mac"), w.mac("Pro/mac"));
    let user = "*.md -text\n*.toml merge=union";
    let left =
        "\n# heimr needs these lines while it combines commits\nx\n# end of the lines of heimr\n";
    w.put("Pro", ".git/info/attributes", &format!("{user}{left}"));
    w.edit("Air", "a = 1\n", "a = 3\n");
    w.edit("Air", "  \"fd\",\n", "");
    w.put("Air", "other.toml", "a = 1\nair = 1\n");
    w.git(&air, &["commit", "--quiet", "-am", "air"]);
    w.git(&air, &["push", "--quiet"]);
    w.edit("Pro", "a = 1\n", "a = 4\n");
    w.edit("Pro", "  \"eza\",\n", "  \"bat\",\n  \"eza\",\n");
    w.put("Pro", "other.toml", "a = 1\npro = 1\n");
    w.git(&pro, &["commit", "--quiet", "-am", "pro"]);
    let out = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("--prefer local"), "{out}");
    assert_eq!(w.file("Pro", ".git/info/attributes"), user, "{out}");
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    let config = w.file("Pro", "mac/heimr.toml");
    assert!(
        config.contains("a = 4") && !config.contains("a = 3"),
        "{out}: {config}"
    );
    assert!(config.contains("bat") && !config.contains("fd"), "{config}");
    let other = w.file("Pro", "other.toml");
    assert!(
        other.contains("air = 1") && other.contains("pro = 1"),
        "{other}"
    );
    assert_eq!(w.file("Pro", ".git/info/attributes"), user);
}

#[test]
fn combining_leaves_no_attributes_file_that_was_not_there() {
    let w = with_union_for_every_toml("union-none");
    let own = w.mac("Pro/.git/info/attributes");
    let _ = std::fs::remove_file(&own);
    w.edit("Air", "  \"fd\",\n", "");
    w.git(&w.mac("Air"), &["commit", "--quiet", "-am", "air"]);
    w.git(&w.mac("Air"), &["push", "--quiet"]);
    w.edit("Pro", "  \"eza\",\n", "  \"bat\",\n  \"eza\",\n");
    ok(w.heimr(&w.mac("Pro/mac"), "Pro", &["commit", "--push"]));
    let config = w.git(&w.mac("Pro"), &["show", "origin/main:mac/heimr.toml"]);
    assert!(config.contains("bat") && !config.contains("fd"), "{config}");
    assert!(!own.exists());
}

fn at_rest(w: &World) {
    for mac in ["Air", "Pro"] {
        let before = w.git(&w.mac(mac), &["rev-parse", "HEAD"]);
        ok(w.heimr(&w.mac(mac), mac, &["sync"]));
        assert_eq!(w.git(&w.mac(mac), &["rev-parse", "HEAD"]), before);
        assert_eq!(w.git(&w.mac(mac), &["status", "--porcelain"]), "");
        assert_eq!(w.file(mac, "heimr.toml"), w.remote_config());
    }
}

#[test]
fn a_reset_and_an_app_value_of_two_macs_never_meet() {
    let app = "[apps.Foo]\ndomain = \"dev.heimr.synctest\"\n\n[apps.Foo.values]\nj = 1\n";
    let config = format!("{}\n{app}", CONFIG.replace("apps = false\n", ""));
    for (side, kept, gone) in [
        ("local", "k = 7", "defaults_reset"),
        ("remote", "defaults_reset", "k = 7"),
    ] {
        let w = World::with(&format!("undoing-{side}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        ok(w.heimr(&air, "Air", &["reset", "dev.heimr.synctest", "k"]));
        ok(w.heimr(&air, "Air", &["commit", "--push"]));
        ok(w.heimr(
            &pro,
            "Pro",
            &["set", "Foo", "k", "7", "--app", "Foo", "--type", "int"],
        ));
        let own = w.file("Pro", "heimr.toml");
        let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
        let out = text(&o);
        assert!(!o.status.success(), "{out}");
        assert!(
            out.contains("apps.Foo.values.k: origin/main resets it, this Mac's commit has 7"),
            "{out}"
        );
        assert_eq!(w.file("Pro", "heimr.toml"), own);
        ok(w.heimr(&pro, "Pro", &["commit", "--push", "--prefer", side]));
        ok(w.heimr(&air, "Air", &["sync"]));
        let now = w.remote_config();
        assert!(now.contains(kept) && !now.contains(gone), "{now}");
        at_rest(&w);
    }
}

#[test]
fn a_merge_attribute_for_every_toml_does_not_mix_two_copies_of_the_base() {
    for side in ["remote", "local"] {
        let w = with_union_for_every_toml(&format!("union-base-{side}"));
        let (air, pro) = (w.mac("Air/mac"), w.mac("Pro/mac"));
        let base = |digit: &str, k: u32| {
            let text = format!("[defaults.\"dev.heimr.synctest\"]\nb = 1\nk = {k}\n");
            stamped(&digit.repeat(40), &text)
        };
        let commit = |mac: &Path, message: &str| {
            w.git(mac, &["add", "base.toml"]);
            w.git(mac, &["commit", "--quiet", "-m", message]);
        };
        w.put("Air", "mac/base.toml", &base("a", 1));
        commit(&air, "base");
        w.git(&air, &["push", "--quiet"]);
        w.git(&pro, &["pull", "--quiet"]);
        w.put("Air", "mac/base.toml", &base("b", 2));
        commit(&air, "air");
        w.git(&air, &["push", "--quiet"]);
        let own = base("c", 3);
        w.put("Pro", "mac/base.toml", &own);
        commit(&pro, "pro");
        let was = w.git(&pro, &["rev-parse", "HEAD"]);
        let o = w.heimr(&pro, "Pro", &["sync"]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{out}");
        assert!(out.contains("base.toml was replaced here and on"), "{out}");
        assert_eq!(w.file("Pro", "mac/base.toml"), own, "{out}");
        assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), was, "{out}");
        let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", side]));
        let kept = if side == "local" { own } else { base("b", 2) };
        assert_eq!(w.file("Pro", "mac/base.toml"), kept, "{out}");
    }
}

#[test]
fn a_reset_and_a_value_of_an_app_from_the_base_never_meet() {
    let base = "[apps.Foo]\ndomain = \"dev.heimr.synctest\"\n\n[apps.Foo.values]\nk = 5\n";
    let config = CONFIG.replace("apps = false\n", "");
    for (side, kept, gone) in [
        ("local", "k = 7", "defaults_reset"),
        ("remote", "defaults_reset", "k = 7"),
    ] {
        let w = World::with(&format!("base-app-{side}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        w.put("Air", "base.toml", &stamped(&"a".repeat(40), base));
        w.git(&air, &["add", "base.toml"]);
        w.git(&air, &["commit", "-qm", "base"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        ok(w.heimr(&pro, "Pro", &["sync"]));
        ok(w.heimr(&air, "Air", &["reset", "dev.heimr.synctest", "k"]));
        ok(w.heimr(&air, "Air", &["commit", "--push"]));
        let k = ["dev.heimr.synctest", "k", "7", "--app", "Foo"];
        ok(w.heimr(&pro, "Pro", &[&["set"], &k[..]].concat()));
        let own = w.file("Pro", "heimr.toml");
        assert!(!own.contains("domain"), "{own}");
        let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
        let out = text(&o);
        assert!(!o.status.success(), "{out}");
        assert!(
            out.contains("apps.Foo.values.k: origin/main resets it, this Mac's commit has 7"),
            "{out}"
        );
        assert_eq!(w.file("Pro", "heimr.toml"), own);
        ok(w.heimr(&pro, "Pro", &["commit", "--push", "--prefer", side]));
        ok(w.heimr(&air, "Air", &["sync"]));
        let now = w.remote_config();
        assert!(now.contains(kept) && !now.contains(gone), "{now}");
        at_rest(&w);
    }
}

#[test]
fn a_reset_and_a_value_of_an_app_from_the_base_do_not_vanish_together() {
    let base = "[apps.Foo]\ndomain = \"dev.heimr.synctest\"\n\n[apps.Foo.values]\nk = 5\n";
    let reset = "[defaults_reset]\n\"dev.heimr.synctest\" = [\"k\"]\n";
    let value = "[apps.Foo.values]\nk = 7\n";
    let config = CONFIG.replace("apps = false\n", "");
    let both = format!("{config}\n{reset}\n{value}");
    for side in ["neither", "local", "remote"] {
        let w = World::with(&format!("base-both-{side}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        w.put("Air", "base.toml", &stamped(&"a".repeat(40), base));
        w.put("Air", "heimr.toml", &both);
        w.git(&air, &["add", "base.toml", "heimr.toml"]);
        w.git(&air, &["commit", "-qm", "base"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        w.git(&pro, &["pull", "-q"]);
        w.edit("Air", reset, "");
        w.git(&air, &["commit", "-qam", "no reset"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        w.edit("Pro", value, "");
        w.git(&pro, &["commit", "-qam", "no value"]);
        let own = w.file("Pro", "heimr.toml");
        if side == "neither" {
            let out = text(&w.heimr(&pro, "Pro", &["sync"]));
            assert!(out.contains("was edited at the same place"), "{out}");
            assert_eq!(w.file("Pro", "heimr.toml"), own, "{out}");
            continue;
        }
        let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", side]));
        assert!(out.contains(&format!("--prefer {side} kept")), "{out}");
        let now = w.file("Pro", "heimr.toml");
        assert_eq!(now.contains("k = 7"), side == "remote", "{now}");
        assert_eq!(now.contains("defaults_reset"), side == "local", "{now}");
    }
}

#[test]
fn a_setting_that_a_later_commit_brings_back_is_not_named_as_taken_out() {
    let work = "[profile.work.defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
    let config = format!("{}\n{work}", CONFIG.replace("appearance = false\n", ""));
    let w = World::with("brought-back", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let accent = |color| ["set", "appearance", "accent", color, "--to", "shared"];
    ok(w.heimr(&air, "Air", &accent("blue")));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["profile", "assign", "work", "Pro"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["profile", "unassign", "work", "Pro"]));
    ok(w.heimr(&pro, "Pro", &accent("red")));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    assert!(w.file("Pro", "heimr.toml").contains("accent = \"red\""));
    assert!(out.contains("--prefer local kept"), "{out}");
    assert!(!out.contains("out of heimr.toml"), "{out}");
}

#[test]
fn a_setting_this_mac_had_removed_itself_is_not_named_as_taken_out() {
    let config = CONFIG.replace("appearance = false\n", "");
    for removed in [true, false] {
        let w = World::with(&format!("removed-{removed}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        let reset = "\n[defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
        w.put("Air", "heimr.toml", &format!("{config}{reset}"));
        w.git(&air, &["commit", "-qam", "reset"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        let accent = "\n[appearance]\naccent = \"red\"\n";
        w.put("Pro", "heimr.toml", &format!("{config}{accent}"));
        w.git(&pro, &["commit", "-qam", "red"]);
        if removed {
            w.edit("Pro", accent, "");
        }
        w.put("Pro", "notes.txt", "mine\n");
        w.git(&pro, &["add", "notes.txt"]);
        w.git(&pro, &["commit", "-qam", "more"]);
        let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
        assert_eq!(w.file("Pro", "heimr.toml"), w.remote_config(), "{out}");
        let told = "--prefer remote removed appearance.accent from heimr.toml";
        assert_eq!(out.contains(told), !removed, "{out}");
    }
}

#[test]
fn a_profile_that_undoes_a_setting_names_both_and_what_the_choice_took_out() {
    let work = "[profile.work.defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
    let config = format!("{}\n{work}", CONFIG.replace("appearance = false\n", ""));
    for (side, way, gone) in [
        ("local", vec!["sync"], "appearance.accent"),
        ("remote", vec!["commit", "--push"], "machine.Pro.profiles"),
    ] {
        let w = World::with(&format!("joined-{side}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        let blue = ["set", "appearance", "accent", "blue", "--to", "shared"];
        ok(w.heimr(&air, "Air", &blue));
        ok(w.heimr(&air, "Air", &["commit", "--push"]));
        ok(w.heimr(&pro, "Pro", &["profile", "assign", "work", "Pro"]));
        let out = text(&w.heimr(&pro, "Pro", &["commit", "--push"]));
        for line in [
            "machine.Pro.profiles: origin/main has nothing, this Mac's commit has [\"work\"]",
            "appearance.accent: origin/main has \"blue\", this Mac's commit has nothing",
            "With both changes, NSGlobalDomain AppleAccentColor is reset in profile:work and set by [appearance] accent in shared for Pro.",
        ] {
            assert!(out.contains(line), "{out}");
        }
        let o = w.heimr(&pro, "Pro", &[way, vec!["--prefer", side]].concat());
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let went = format!("--prefer {side} removed {gone} from heimr.toml");
        assert!(out.contains(&went) && out.contains("2 entries"), "{out}");
    }
}

#[test]
fn what_a_choice_takes_out_is_named_with_the_new_name_of_a_mac() {
    let work = "[machine.Mini]\n\n[profile.work.defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
    let config = format!("{}\n{work}", CONFIG.replace("appearance = false\n", ""));
    let w = World::with("joined-renamed", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let blue = ["set", "appearance", "accent", "blue", "--to", "shared"];
    ok(w.heimr(&air, "Air", &blue));
    let rename = ["machine", "rename", "Mini", "Studio", "--yes"];
    ok(w.heimr(&air, "Air", &rename));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["profile", "assign", "work", "Mini"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let went = "--prefer remote removed machine.Studio.profiles from heimr.toml";
    assert!(out.contains(went), "{out}");
}

#[test]
fn a_picture_two_macs_chose_with_and_without_a_checksum_comes_to_rest() {
    let picture =
        |name: &str| format!("[wallpaper]\nsource = \"file\"\npath = \"files/{name}.png\"\n");
    let w = World::with("picture", "", &format!("{CONFIG}\n{}", picture("a")));
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let sum = format!("sha256 = \"{}\"\n", "0f".repeat(32));
    for (mac, more) in [("Air", ""), ("Pro", sum.as_str())] {
        w.edit(mac, &picture("a"), &format!("{}{more}", picture("b")));
        w.git(&w.mac(mac), &["commit", "--quiet", "-am", "picture"]);
    }
    w.git(&air, &["push", "--quiet", "origin", "HEAD"]);
    ok(w.heimr(&pro, "Pro", &["sync"]));
    w.git(&pro, &["push", "--quiet", "origin", "HEAD"]);
    ok(w.heimr(&air, "Air", &["sync"]));
    assert!(w
        .remote_config()
        .contains(&format!("{}{sum}", picture("b"))));
    at_rest(&w);
}

#[test]
fn a_checksum_one_mac_removed_and_another_changed_is_a_conflict() {
    let picture = "[wallpaper]\nsource = \"file\"\npath = \"files/a.png\"\n";
    let sum = |digit: &str| format!("sha256 = \"{}\"\n", digit.repeat(64));
    let config = format!("{CONFIG}\n{picture}{}", sum("1"));
    for (pushes, waits) in [("Air", "Pro"), ("Pro", "Air")] {
        for side in ["neither", "remote", "local"] {
            let w = World::with(&format!("sum-{pushes}-{side}"), "", &config);
            for (mac, new) in [("Air", String::new()), ("Pro", sum("2"))] {
                w.edit(mac, &sum("1"), &new);
                w.git(&w.mac(mac), &["commit", "--quiet", "-am", "sum"]);
            }
            w.git(&w.mac(pushes), &["push", "--quiet", "origin", "HEAD"]);
            let own = w.file(waits, "heimr.toml");
            let prefer = ["sync", "--prefer", side];
            let args = if side == "neither" {
                &prefer[..1]
            } else {
                &prefer
            };
            let out = text(&w.heimr(&w.mac(waits), waits, args));
            let now = w.file(waits, "heimr.toml");
            let kept = if side == "remote" {
                w.remote_config()
            } else {
                own
            };
            assert_eq!(now, kept, "{pushes} {side} {out}");
            let told = match side {
                "neither" => "wallpaper.sha256: origin/main ".to_string(),
                _ => format!("--prefer {side} kept"),
            };
            assert!(out.contains(&told), "{pushes} {side} {out}");
        }
    }
}

#[test]
fn inline_tables_with_comments_are_combined_with_edits_on_the_other_mac() {
    let inline = "[defaults]\n# Test\n\"dev.heimr.synctest\" = { a = 1, z = 2 }\n\n[files]\n# private\nmode = { \".ssh/config\" = \"600\" }\n";
    let config = CONFIG.replace("[defaults.\"dev.heimr.synctest\"]\na = 1\n", inline);
    let w = World::with("inline", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "z = 2 }", "z = 3 }");
    w.edit(
        "Air",
        "# private\nmode = { \".ssh/config\" = \"600\" }\n",
        "",
    );
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        "Pro",
        "[defaults]\n# Test\n\"dev.heimr.synctest\" = { a = 1, z = 2 }\n",
        "# Test\n[defaults.\"dev.heimr.synctest\"]\na = 1 # why\nz = 2\n",
    );
    w.edit("Pro", "\"600\" }", "\"600\", \".netrc\" = \"600\" }");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    for part in [
        "# Test\n[defaults.\"dev.heimr.synctest\"]\na = 1 # why\nz = 3\n",
        "# private\nmode = { \".netrc\" = \"600\" }\n",
    ] {
        assert!(remote.contains(part), "{remote}");
    }
    ok(w.heimr(&air, "Air", &["sync"]));
}

#[test]
fn a_comment_above_a_value_does_not_stop_the_section_from_the_other_mac() {
    let value = "[defaults.\"dev.heimr.synctest\"]\n# why\na = 1\nz = 2\n";
    let config = CONFIG.replace("[defaults.\"dev.heimr.synctest\"]\na = 1\n", value);
    let w = World::with("section", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let section =
        "[defaults.\"dev.heimr.synctest\"]\nz = 2\n\n[defaults.\"dev.heimr.synctest\".a]\nb = 1\n";
    w.edit("Air", value, section);
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "# why\n", "# why not\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(w.file("Pro", "heimr.toml").contains(section));
}

#[test]
fn a_combination_that_does_not_load_changes_nothing() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\n\n[profile.work]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n";
    let w = World::with("broken", "", config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let without = config
        .replace(
            "[machine.Air]\nprofiles = [\"work\"]\n\n",
            "[machine.Air]\n\n",
        )
        .replace("[profile.work]\n\n", "");
    w.put("Air", "heimr.toml", &without);
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        "Pro",
        "[machine.Pro]\n",
        "[machine.Pro]\nprofiles = [\"work\"]\n",
    );
    let before = w.git(&pro, &["rev-parse", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    assert!(!o.status.success(), "{}", text(&o));
    let after = w.git(&pro, &["log", "-1", "--format=%H", "HEAD"]);
    assert_ne!(before.trim(), after.trim(), "the local commit exists");
    assert!(w.git(&pro, &["status", "--porcelain"]).trim().is_empty());
    let head = w.git(&pro, &["show", "HEAD:heimr.toml"]);
    assert!(head.contains("profiles = [\"work\"]"), "{head}");
    let upstream_head = w.git(&pro, &["rev-parse", "origin/main"]);
    let base = w.git(&pro, &["merge-base", "HEAD", "origin/main"]);
    assert_ne!(
        upstream_head.trim(),
        base.trim(),
        "the local commit was not rebased"
    );
}

#[test]
fn two_harmless_commits_that_have_problems_together_are_not_pushed() {
    let w = World::new("problems-together");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let pushed = |step: &[&str]| {
        w.git(&air, step);
        w.git(&air, &["commit", "-q", "-m", "picture"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
    };
    w.put("Air", "wall.png", "png");
    pushed(&["add", "wall.png"]);
    w.git(&pro, &["pull", "-q"]);
    pushed(&["rm", "-q", "wall.png"]);
    let picture = "\n[wallpaper]\nsource = \"file\"\npath = \"wall.png\"\n";
    w.put("Pro", "heimr.toml", &format!("{CONFIG}{picture}"));
    let there = w.git(&air, &["rev-parse", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    for part in [
        "wallpaper file wall.png is missing from the repository",
        "the combined configuration has problems",
    ] {
        assert!(said.contains(part), "{said}");
    }
    let remote = w.dir.join("remote.git");
    assert_eq!(w.git(&remote, &["rev-parse", "main"]), there, "{said}");
    assert!(w.file("Pro", "heimr.toml").contains("wall.png"));

    w.put("Pro", "wall.png", "png");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(w.remote_config().contains("wall.png"));
}

#[test]
fn heimr_toml_in_a_subfolder_is_combined() {
    let w = World::with("subfolder", "mac", CONFIG);
    let (air, pro) = (w.mac("Air").join("mac"), w.mac("Pro").join("mac"));
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "  \"jq\",\n", "  \"jq\",\n  \"wget\",\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.git(&w.dir.join("remote.git"), &["show", "main:mac/heimr.toml"]);
    assert!(
        remote.contains("b = 1") && remote.contains("\"wget\""),
        "{remote}"
    );
}

#[test]
fn a_commit_in_a_subfolder_leaves_files_staged_outside_alone() {
    let w = World::with("outside", "mac", CONFIG);
    let (top, air) = (w.mac("Air"), w.mac("Air").join("mac"));
    std::fs::write(top.join("secret.env"), "TOKEN=1\n").unwrap();
    w.git(&top, &["add", "secret.env"]);
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    let before = w.git(&top, &["rev-parse", "HEAD"]);
    let o = w.heimr(&air, "Air", &["commit"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("secret.env"), "{}", text(&o));
    assert_eq!(before, w.git(&top, &["rev-parse", "HEAD"]));
    w.git(&top, &["restore", "--staged", "secret.env"]);
    ok(w.heimr(&air, "Air", &["commit"]));
    let files = w.git(&top, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        files.lines().all(|f| f.starts_with("mac/")) && files.contains("mac/heimr.toml"),
        "{files}"
    );
}

#[test]
fn a_file_staged_in_a_folder_with_a_longer_name_stays_out_of_the_commit() {
    let w = World::with("longer-name", "mac", CONFIG);
    let (top, air) = (w.mac("Air"), w.mac("Air").join("mac"));
    std::fs::create_dir(top.join("mac-private")).unwrap();
    std::fs::write(top.join("mac-private/token.txt"), "TOKEN=1\n").unwrap();
    w.git(&top, &["add", "mac-private"]);
    w.edit("Air", "a = 1\n", "a = 2\n");
    let before = w.git(&top, &["rev-parse", "HEAD"]);
    let o = w.heimr(&air, "Air", &["commit"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("mac-private/token.txt"), "{said}");
    assert_eq!(w.git(&top, &["rev-parse", "HEAD"]), before);
}

#[test]
fn no_rebase_without_a_fresh_fetch() {
    let w = World::new("offline");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.git(&pro, &["fetch", "--quiet"]);
    std::fs::rename(w.dir.join("remote.git"), w.dir.join("away.git")).unwrap();
    let before = w.git(&pro, &["rev-parse", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("git fetch failed"), "{}", text(&o));
    assert_eq!(before, w.git(&pro, &["rev-parse", "HEAD"]));
    let said = text(&w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(said.contains("git fetch failed"), "{said}");
    assert!(said.contains("nothing pushed"), "{said}");
    std::fs::rename(w.dir.join("away.git"), w.dir.join("remote.git")).unwrap();
}

#[test]
fn a_push_the_server_refuses_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("refused");
    let hook = w.dir.join("remote.git/hooks/pre-receive");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'policy: signed commits only' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let air = w.mac("Air");
    w.edit("Air", "a = 1\n", "a = 5\n");
    let o = w.heimr(&air, "Air", &["commit", "--push"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("policy: signed commits only"), "{out}");
    assert!(!out.contains("three times"), "{out}");
}

#[test]
fn the_same_package_added_in_two_places_ends_up_once() {
    let w = World::new("twice");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit(
        "Air",
        "  \"git\", # vcs\n",
        "  \"curl\",\n  \"git\", # vcs\n",
    );
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "  \"jq\",\n", "  \"jq\",\n  \"curl\",\n");
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    assert_eq!(remote.matches("\"curl\"").count(), 1, "{remote}");
}

#[test]
fn new_empty_machine_section_survives_the_rebase() {
    let w = World::new("new-machine");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "[machine.Pro]\n", "[machine.Pro]\n\n[machine.New]\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let remote = w.remote_config();
    assert!(
        remote.contains("[machine.New]"),
        "the new Mac's section was dropped:\n{remote}\n{}",
        text(&o)
    );
}

#[test]
fn both_delete_the_same_profile() {
    let config = CONFIG.replace(
        "[machine.Pro]\n",
        "[machine.Pro]\n\n[profile.old]\n\n[profile.work]\n",
    );
    let w = World::with("both-delete", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "[profile.old]\n\n", "");
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "[profile.old]\n\n", "");
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
}

#[test]
fn push_race() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("push-race");
    let pro = w.mac("Pro");
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    w.git(&w.mac("Air"), &["commit", "-qam", "air"]);
    let hook = pro.join(".git/hooks/pre-push");
    let flag = w.dir.join("raced");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\nif [ ! -e '{flag}' ]; then touch '{flag}'; git -C '{air}' push -q origin HEAD >&2; fi\nexit 0\n",
            flag = flag.display(),
            air = w.mac("Air").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    let remote = w.remote_config();
    assert!(o.status.success(), "{out}");
    assert!(
        remote.contains("b = 1") && remote.contains("c = 1"),
        "{remote}"
    );
}

#[test]
fn a_detached_head_is_neither_synced_nor_pushed() {
    let w = World::new("detached");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.git(&pro, &["checkout", "-q", "--detach"]);
    for args in [["sync"].as_slice(), &["sync", "--no-status"]] {
        let o = w.heimr(&pro, "Pro", args);
        let out = text(&o);
        assert!(
            out.contains("HEAD is detached; check out a branch to sync it"),
            "{out}"
        );
        assert_eq!(o.status.code(), Some(1), "{out}");
    }
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(
        !o.status.success() && out.contains("check out a branch, then push"),
        "{out}"
    );
    assert!(!w.remote_config().contains("c = 1"));
}

#[test]
fn a_profile_deleted_upstream_and_edited_here_is_a_conflict() {
    let config = CONFIG.replace(
        "[machine.Pro]\n",
        "[machine.Pro]\n\n[profile.old]\n\n[profile.old.defaults.\"x.y\"]\nk = 1\n",
    );
    let w = World::with("profile-gone", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit(
        "Air",
        "[profile.old]\n\n[profile.old.defaults.\"x.y\"]\nk = 1\n",
        "",
    );
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "k = 1\n", "k = 2\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(!o.status.success() && out.contains("profile.old"), "{out}");
    ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    assert!(w.file("Pro", "heimr.toml").contains("k = 2"));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(w.remote_config().contains("k = 2"));
}

#[test]
fn non_ascii_subfolder_catalog_conflict() {
    let w = World::with("non-ascii-subfolder", "Mäcs", CONFIG);
    let (air, pro) = (w.mac("Air").join("Mäcs"), w.mac("Pro").join("Mäcs"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
}

#[test]
fn ascii_subfolder_catalog_conflict() {
    let w = World::with("ascii-subfolder", "mac", CONFIG);
    let (air, pro) = (w.mac("Air").join("mac"), w.mac("Pro").join("mac"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
}

#[test]
fn a_folder_that_reads_like_a_pattern_takes_no_other_files_into_a_rebase() {
    let w = World::with("pattern-subfolder", "m[a]c", CONFIG);
    let (air, pro) = (w.mac("Air").join("m[a]c"), w.mac("Pro").join("m[a]c"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    for rel in ["mac/heimr.toml", "mac/docs/catalog.md"] {
        let path = w.mac("Pro").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "private\n").unwrap();
    }
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let held = w.git(&w.mac("Pro"), &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(held, "m[a]c/docs/catalog.md\nm[a]c/heimr.toml\n");
}

#[test]
fn subsumed_local_commit() {
    let w = World::new("subsumed");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "curl", "--type", "formula"]));
    w.edit("Air", "  \"jq\",\n", "");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "curl", "--type", "formula"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
}

#[test]
fn a_commented_out_entry_survives_the_rebase() {
    let w = World::new("commented-out");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        "Pro",
        "  \"jq\",\n]",
        "  \"jq\"\n  # \"wget\", once the mirror works\n]",
    );
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(w.remote_config().contains("once the mirror works"), "{out}");
}

#[test]
fn other_file_conflict_restores_commits() {
    let w = World::new("other-file");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    std::fs::write(air.join("notes.txt"), "air\n").unwrap();
    w.git(&air, &["add", "notes.txt"]);
    w.edit("Air", "a = 1\n", "a = 2\n");
    w.git(&air, &["commit", "-qam", "air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.edit("Pro", "a = 1\n", "a = 1\nb = 1\n");
    w.git(&pro, &["commit", "-qam", "pro one"]);
    std::fs::write(pro.join("notes.txt"), "pro\n").unwrap();
    w.git(&pro, &["add", "notes.txt"]);
    w.git(&pro, &["commit", "-qm", "pro two"]);
    w.edit("Pro", "b = 1\n", "b = 1\nc = 1\n");
    w.git(&pro, &["commit", "-qam", "pro three"]);
    let before = w.git(&pro, &["log", "--format=%H %s"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let after = w.git(&pro, &["log", "--format=%H %s"]);
    assert_eq!(before, after, "{}", text(&o));
    assert!(!pro.join(".git/rebase-merge").exists());
}

#[test]
fn no_config_written_and_driver_is_hidden() {
    let w = World::new("no-config");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "  \"jq\",\n", "  \"jq\",\n  \"zsh\",\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let before = std::fs::read_to_string(pro.join(".git/config")).unwrap();
    w.edit("Pro", "  \"jq\",\n", "  \"jq\",\n  \"zoxide\",\n");
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let after = std::fs::read_to_string(pro.join(".git/config")).unwrap();
    assert_eq!(before, after);
    assert!(!pro.join(".gitattributes").exists());
    assert!(
        !pro.join(".git/info/attributes").exists()
            || !std::fs::read_to_string(pro.join(".git/info/attributes"))
                .unwrap()
                .contains("heimr")
    );
    let left: Vec<_> = std::fs::read_dir(w.dir.join("tmp"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("heimr-attributes-"))
        .collect();
    assert!(left.is_empty(), "{left:?}\n{out}");
    let help = w.heimr(&pro, "Pro", &["--help"]);
    assert!(!text(&help).contains("merge-driver"));
    let d = w.dir.join("drv");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("O"), "k = 1\n").unwrap();
    std::fs::write(d.join("A"), "k = 2\n").unwrap();
    std::fs::write(d.join("B"), "k = 3\n").unwrap();
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.current_dir(&d).args(["merge-driver", "O", "A", "B"]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(d.join("A")).unwrap(), "k = 2\n");
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.current_dir(&d)
        .args(["merge-driver", "O", "A", "B", "--prefer", "local"]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(d.join("A")).unwrap(), "k = 3\n");
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.current_dir(&d)
        .args(["merge-driver", "missing", "A", "B"]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert!(!o.status.success(), "{}", text(&o));
    assert!(!d.join("missing").exists());
}

#[test]
fn one_reformats_one_adds() {
    let w = World::new("remote-reformat");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit(
        "Air",
        "formulae = [\n  \"git\", # vcs\n  \"jq\",\n]",
        "formulae = [\n    \"git\", # vcs\n    \"jq\",\n]",
    );
    w.edit(
        "Air",
        "packages = false\ndock = false\n",
        "dock = false\npackages = false\n",
    );
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "wget", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    assert!(remote.contains("    \"wget\","), "{remote}");
    assert!(
        remote.contains("dock = false\npackages = false\n"),
        "{remote}"
    );
}

#[test]
fn several_local_commits_rebased() {
    let w = World::new("several-commits");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit("Pro", "[machine.Pro]\n", "[machine.Pro]\nprofiles = []\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["add", "curl", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    for x in [
        "\"zsh\"",
        "\"zoxide\"",
        "\"curl\"",
        "a = 2",
        "profiles = []",
    ] {
        assert!(remote.contains(x), "{x} missing:\n{remote}");
    }
    w.git(&w.dir, &["clone", "--quiet", "remote.git", "check"]);
    let fresh = w.heimr(&w.mac("check"), "Air", &["docs", "--check"]);
    assert!(fresh.status.success(), "{}", text(&fresh));
}

#[test]
fn a_local_reformat_keeps_the_remote_addition() {
    let w = World::new("local-reformat");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "wget", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        "Pro",
        "formulae = [\n  \"git\", # vcs\n  \"jq\",\n]",
        "formulae = [\n    \"git\", # vcs\n    \"jq\",\n]",
    );
    w.edit(
        "Pro",
        "packages = false\ndock = false\n",
        "dock = false\npackages = false\n",
    );
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    assert!(
        remote.contains("\"wget\"") && remote.contains("dock = false\npackages = false\n"),
        "{remote}"
    );
}

struct Clones {
    dir: PathBuf,
    sub: String,
    macs: (String, String),
    bin: PathBuf,
}

impl Clones {
    fn with(
        name: &str,
        sub: &str,
        macs: (&str, &str),
        config: &str,
        bin_dir: Option<&str>,
    ) -> Clones {
        let dir = sandbox("clones", name);
        let bin = match bin_dir {
            Some(b) => {
                let d = dir.join(b);
                std::fs::create_dir_all(&d).unwrap();
                let p = d.join("heimr");
                std::fs::copy(env!("CARGO_BIN_EXE_heimr"), &p).unwrap();
                p
            }
            None => std::env::var("HEIMR_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(env!("CARGO_BIN_EXE_heimr"))),
        };
        let w = Clones {
            dir,
            sub: sub.into(),
            macs: (macs.0.into(), macs.1.into()),
            bin,
        };
        w.seed(sub, config, [macs.0, macs.1]);
        w
    }

    fn clone_dir(&self, which: usize) -> PathBuf {
        let m = if which == 0 {
            &self.macs.0
        } else {
            &self.macs.1
        };
        self.dir.join(m)
    }
    fn repo(&self, which: usize) -> PathBuf {
        self.clone_dir(which).join(&self.sub)
    }

    fn remote_config(&self) -> String {
        let p = if self.sub.is_empty() {
            "main:heimr.toml".to_string()
        } else {
            format!("main:{}/heimr.toml", self.sub)
        };
        self.git(&self.dir.join("remote.git"), &["show", &p])
    }

    fn edit(&self, which: usize, rel: &str, from: &str, to: &str) {
        let path = self.repo(which).join(rel);
        let old = std::fs::read_to_string(&path).unwrap();
        assert!(old.contains(from), "{old}");
        std::fs::write(&path, old.replacen(from, to, 1)).unwrap();
    }
}

impl Harness for Clones {
    fn dir(&self) -> &Path {
        &self.dir
    }

    fn bin(&self) -> &Path {
        &self.bin
    }
}

impl Drop for Clones {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn catalog_only_local_commit_is_dropped() {
    let w = Clones::with("catalog-only", "", ("Air", "Pro"), CONFIG, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        1,
        "docs/catalog.md",
        "# Catalog\n",
        "# Catalog\n\nlocal note\n",
    );
    w.git(&pro, &["commit", "-qam", "catalog only"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    assert_eq!(w.git(&pro, &["status", "--porcelain"]), "", "{}", text(&o));
}

#[test]
fn a_commit_that_only_changed_the_catalog_is_not_called_upstream() {
    for (at, (from, to)) in [
        ("# Catalog\n", "# Catalog\n\nlocal note\n"),
        ("jq", "jq by hand"),
    ]
    .into_iter()
    .enumerate()
    {
        for shared in [false, true] {
            let name = format!("catalog-note-{at}-{shared}");
            let w = Clones::with(&name, "mac cfg", ("Air", "Pro"), CONFIG, None);
            let (air, pro) = (w.repo(0), w.repo(1));
            ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
            ok(w.heimr(&air, "Air", &["commit", "--push"]));
            if shared {
                w.edit(1, "heimr.toml", "  \"jq\",\n", "  \"jq\",\n  \"zsh\",\n");
                w.git(&pro, &["commit", "-qam", "the same on Pro"]);
            }
            w.edit(1, "docs/catalog.md", from, to);
            w.git(&pro, &["commit", "-qam", "catalog only"]);
            let said = ok(w.heimr(&pro, "Pro", &["sync", "--no-status"]));
            assert_eq!(w.git(&pro, &["status", "--porcelain"]), "", "{said}");
            assert_eq!(said.contains("already in them"), shared, "{said}");
            assert!(
                said.contains("only changed the generated catalog"),
                "{said}"
            );
        }
    }
}

#[test]
fn empty_message_commit_with_real_change() {
    let w = Clones::with("empty-message", "", ("Air", "Pro"), CONFIG, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "  \"jq\",\n", "  \"jq\",\n  \"zsh\",\n");
    w.git(&air, &["commit", "-qam", "air by hand"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.edit(1, "heimr.toml", "a = 1\n", "a = 1\nb = 2\n");
    ok(w.heimr(&pro, "Pro", &["docs"]));
    w.git(&pro, &["commit", "-qa", "--allow-empty-message", "-m", ""]);
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    let remote = w.remote_config();
    assert!(
        remote.contains("b = 2"),
        "the local change was not pushed; heimr said:\n{out}"
    );
}

#[test]
fn spaces_and_umlauts() {
    let w = Clones::with(
        "spaces and umlauts ä",
        "Mäcs Ä b",
        ("Air Mac é", "Pro Mac é"),
        CONFIG,
        Some("bin dir ü"),
    );
    let (air, pro) = (w.repo(0), w.repo(1));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let remote = w.remote_config();
    assert!(
        remote.contains("\"zsh\"") && remote.contains("\"zoxide\""),
        "{remote}"
    );
    std::fs::create_dir_all(air.join("files")).unwrap();
    std::fs::create_dir_all(pro.join("files")).unwrap();
    w.git(&air, &["pull", "-q", "--rebase"]);
    w.git(&pro, &["pull", "-q", "--rebase"]);
    std::fs::write(air.join("files/Ölüdeniz ä.txt"), "air\n").unwrap();
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    w.git(&air, &["add", "-A"]);
    w.git(&air, &["commit", "-qm", "air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    std::fs::write(pro.join("files/Ölüdeniz ä.txt"), "pro\n").unwrap();
    w.edit(1, "heimr.toml", "a = 1\n", "a = 1\nc = 1\n");
    w.git(&pro, &["add", "-A"]);
    w.git(&pro, &["commit", "-qm", "pro"]);
    let before = w.git(&pro, &["log", "--format=%H"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let out = text(&o);
    assert_eq!(before, w.git(&pro, &["log", "--format=%H"]));
    assert!(out.contains("Ölüdeniz ä.txt"), "{out}");
}

#[test]
fn a_catalog_conflict_in_a_subfolder_is_combined_with_relative_diffs() {
    let w = Clones::with("relative", "mac cfg", ("Air", "Pro"), CONFIG, None);
    let gitconfig = format!("{GITCONFIG}[diff]\n\trelative = true\n");
    std::fs::write(w.dir.join("gitconfig"), gitconfig).unwrap();
    let (air, pro) = (w.repo(0), w.repo(1));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let remote = w.remote_config();
    assert!(
        remote.contains("\"zsh\"") && remote.contains("\"zoxide\""),
        "{remote}"
    );
}

#[test]
fn squash_fallback_succeeds_and_notes_after() {
    let w = Clones::with("squash", "", ("Air", "Pro"), CONFIG, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "a = 2\n", "a = 3\nb = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    let remote = w.remote_config();
    assert!(o.status.success(), "{out}");
    assert!(
        remote.contains("a = 3") && remote.contains("b = 1"),
        "{remote}"
    );
}

#[test]
fn commit_message_with_umlaut_file() {
    let w = Clones::with("umlaut-message", "", ("Air", "Pro"), CONFIG, None);
    let air = w.repo(0);
    std::fs::create_dir_all(air.join("files")).unwrap();
    std::fs::write(air.join("files/Ölüdeniz.txt"), "x\n").unwrap();
    let o = w.heimr(&air, "Air", &["commit"]);
    let msg = w.git(&air, &["log", "-1", "--format=%s"]);
    assert!(
        !msg.contains("\\303"),
        "octal-escaped path in the commit message: {msg}\n{}",
        text(&o)
    );
}

#[test]
fn local_comment_block_survives_rebase() {
    let w = Clones::with("comment-block", "", ("Air", "Pro"), CONFIG, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        1,
        "heimr.toml",
        "  \"jq\",\n",
        "  # ------\n  # JSON\n  # ------\n  \"jq\",\n",
    );
    w.edit(
        1,
        "heimr.toml",
        "[packages]\n",
        "# shared by all Macs\n[packages] # keep short\n",
    );
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let remote = w.remote_config();
    assert!(
        remote.contains("[packages] # keep short"),
        "header comment lost:\n{remote}"
    );
    assert!(
        remote.contains("  # ------\n  # JSON\n  # ------\n  \"jq\","),
        "banner mangled:\n{remote}"
    );
}

const CONFIG_WITH_DOCK: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.synctest\"]\na = 1\n\n[packages]\nformulae = [\n  \"git\", # vcs\n  \"jq\",\n]\n\n[dock]\nleft = [\n  \"/Applications/Safari.app\",\n  \"spacer\",\n  \"/Applications/Mail.app\",\n]\n";

fn log(w: &Clones, repo: &Path) -> String {
    w.git(repo, &["log", "--format=%h [%s]", "-4"])
}

#[test]
fn a_local_comment_on_a_dock_spacer_survives_sync() {
    let w = Clones::with("spacer", "", ("Air", "Pro"), CONFIG_WITH_DOCK, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(
        1,
        "heimr.toml",
        "  \"spacer\",\n",
        "  # ---- mail and chat ----\n  \"spacer\",\n",
    );
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(
        now.contains("# ---- mail and chat ----") && now.contains("a = 2"),
        "{out}\n{now}\n{}",
        log(&w, &pro)
    );
    assert!(!out.contains("already in them"), "{out}");
    assert_eq!(
        w.git(&pro, &["rev-list", "--count", "origin/main..HEAD"])
            .trim(),
        "1",
        "{}",
        log(&w, &pro)
    );
}

#[test]
fn prefer_remote_says_that_this_macs_commits_gave_way() {
    let w = Clones::with("prefer", "", ("Air", "Pro"), CONFIG_WITH_DOCK, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 3"), "{now}");
    assert!(!out.contains("already in them"), "{out}");
    assert!(
        out.contains("--prefer remote kept") && out.contains("1 entry"),
        "{out}"
    );
}

#[test]
fn the_same_change_on_both_macs_is_already_in_them() {
    let w = Clones::with("same", "", ("Air", "Pro"), CONFIG_WITH_DOCK, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["docs"]));
    w.git(&pro, &["commit", "-qam", "the same on Pro"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("already in them"), "{out}\n{}", log(&w, &pro));
}

#[test]
fn a_repository_in_a_subfolder_with_spaces_and_umlauts_commits_and_syncs() {
    let w = Clones::with(
        "sub",
        "Mäcs Ä b",
        ("Air Mac é", "Pro Mac é"),
        CONFIG_WITH_DOCK,
        Some("bin dir ü"),
    );
    let (air, pro) = (w.repo(0), w.repo(1));
    std::fs::create_dir_all(pro.join("files")).unwrap();
    std::fs::write(pro.join("files/Ölüdeniz ä.txt"), "x\n").unwrap();
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let msg = w.git(&pro, &["log", "-1", "--format=%s"]);
    assert!(
        msg.contains("defaults.dev.heimr.synctest.a") && msg.contains("files/Ölüdeniz ä.txt"),
        "{msg}"
    );
    w.edit(0, "heimr.toml", "  \"jq\",\n", "  \"jq\",\n  \"zsh\",\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(
        now.contains("a = 2") && now.contains("\"zsh\""),
        "{out}\n{now}"
    );
    assert_eq!(w.git(&pro, &["status", "--porcelain"]), "", "{out}");
}

const CONFIG_AB: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\ndefaults = false\n\n[defaults.\"dev.heimr.synctest\"]\na = 1\nb = 1\n";

#[test]
fn prefer_remote_names_values_that_gave_way_even_when_other_commits_remain() {
    let w = Clones::with("partial", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "b = 1\n", "b = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 3") && now.contains("b = 2"), "{now}");
    assert!(
        out.contains("--prefer remote kept"),
        "a = 2 was dropped for origin/main's a = 3, sync does not report so:\n{out}\n{}",
        log(&w, &pro)
    );
}

#[test]
fn prefer_remote_reports_no_kept_value_when_the_commit_was_already_upstream() {
    let w = Clones::with("already", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    w.edit(0, "heimr.toml", "a = 2\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["docs"]));
    w.git(&pro, &["commit", "-qam", "the same on Pro"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    assert!(
        out.contains("already in them") && !out.contains("--prefer remote kept"),
        "{out}\n{}",
        log(&w, &pro)
    );
}

fn pushed_and_taken_back(w: &Clones, extra: Option<(&str, &str)>) {
    let air = w.repo(0);
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    std::fs::create_dir_all(air.join("files/home")).unwrap();
    std::fs::write(air.join("files/home/.zshrc"), "new\n").unwrap();
    ok(w.heimr(&air, "Air", &["commit"]));
    w.git(&air, &["revert", "--no-edit", "HEAD"]);
    if let Some((from, to)) = extra {
        w.edit(0, "heimr.toml", from, to);
        w.git(&air, &["commit", "-qam", "and more"]);
    }
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn a_value_that_was_pushed_and_taken_back_elsewhere_stays_on_this_mac() {
    let w = Clones::with("taken-back-value", "", ("Air", "Pro"), CONFIG_AB, None);
    let pro = w.repo(1);
    pushed_and_taken_back(&w, None);
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    std::fs::create_dir_all(pro.join("files/home")).unwrap();
    std::fs::write(pro.join("files/home/.zshrc"), "new\n").unwrap();
    ok(w.heimr(&pro, "Pro", &["commit", "-m", "Mine"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 2"), "{out}\n{now}");
    assert!(!out.contains("already in them"), "{out}");
    assert!(out.contains("1 local commit not pushed yet"), "{out}");
    let kept = std::fs::read_to_string(pro.join("files/home/.zshrc"));
    assert_eq!(kept.ok().as_deref(), Some("new\n"), "{out}");
    assert_eq!(w.git(&pro, &["log", "-1", "--format=%s"]).trim(), "Mine");
}

#[test]
fn a_dotfile_that_was_pushed_and_taken_back_elsewhere_stays_on_this_mac() {
    let w = Clones::with("taken-back-file", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    for (repo, machine) in [(&air, "Air"), (&pro, "Pro")] {
        std::fs::create_dir_all(repo.join("files/home")).unwrap();
        std::fs::write(repo.join("files/home/.zshrc"), "new\n").unwrap();
        ok(w.heimr(repo, machine, &["commit", "-m", machine]));
    }
    w.git(&air, &["revert", "--no-edit", "HEAD"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let kept = std::fs::read_to_string(pro.join("files/home/.zshrc"));
    assert_eq!(kept.ok().as_deref(), Some("new\n"), "{out}");
}

type Changes<'a> = &'a [(usize, &'a str)];
type Steps<'a> = &'a [Changes<'a>];

fn numbered(changes: Changes) -> String {
    (1..=20)
        .map(|n| match changes.iter().find(|(at, _)| *at == n) {
            Some((_, text)) => format!("{text}\n"),
            None => format!("line {n}\n"),
        })
        .collect()
}

fn dotfile_steps(w: &Clones, which: usize, steps: Steps) {
    let repo = w.repo(which);
    for (n, changes) in steps.iter().enumerate() {
        std::fs::write(repo.join("files/home/.zshrc"), numbered(changes)).unwrap();
        w.git(&repo, &["add", "files/home/.zshrc"]);
        w.git(&repo, &["commit", "-qm", &format!("step {which} {n}")]);
    }
}

fn dotfile_on_both(name: &str) -> Clones {
    let w = Clones::with(name, "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    std::fs::create_dir_all(air.join("files/home")).unwrap();
    dotfile_steps(&w, 0, &[&[]]);
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["sync"]));
    w
}

#[test]
fn a_line_taken_back_elsewhere_stays_in_a_file_with_other_changes() {
    let same: Changes = &[(2, "mine")];
    let pair: Changes = &[(2, "mine"), (17, "both")];
    let cases: [(&str, Steps, Steps, Changes); 3] = [
        (
            "own",
            &[same, &[]],
            &[same, &[(2, "mine"), (17, "own")]],
            &[(2, "mine"), (17, "own")],
        ),
        (
            "theirs",
            &[same, &[], &[(17, "theirs")]],
            &[same],
            &[(2, "mine"), (17, "theirs")],
        ),
        (
            "again",
            &[pair, &[(17, "theirs")]],
            &[pair],
            &[(2, "mine"), (17, "theirs")],
        ),
    ];
    for (name, theirs, own, expected) in cases {
        let w = dotfile_on_both(&format!("line-{name}"));
        let (air, pro) = (w.repo(0), w.repo(1));
        dotfile_steps(&w, 0, theirs);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        dotfile_steps(&w, 1, own);
        let out = ok(w.heimr(&pro, "Pro", &["sync"]));
        let now = std::fs::read_to_string(pro.join("files/home/.zshrc")).unwrap();
        assert_eq!(now, numbered(expected), "{name}: {out}");
        assert!(!out.contains("already in them"), "{name}: {out}");
        assert!(out.contains("not pushed yet"), "{name}: {out}");
    }
}

#[test]
fn a_line_changed_again_elsewhere_is_no_conflict() {
    let w = dotfile_on_both("line-changed-again");
    let (air, pro) = (w.repo(0), w.repo(1));
    for (which, text) in [(0, "mine"), (0, "newer"), (1, "mine")] {
        w.edit(which, "heimr.toml", "a = ", "a = 1");
        w.git(&w.repo(which), &["add", "heimr.toml"]);
        dotfile_steps(&w, which, &[&[(2, text)]]);
    }
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("already in them"), "{out}");
    let now = std::fs::read_to_string(pro.join("files/home/.zshrc")).unwrap();
    assert_eq!(now, numbered(&[(2, "newer")]), "{out}");
}

#[test]
fn a_file_taken_back_stays_next_to_a_line_changed_again() {
    let w = dotfile_on_both("file-and-line");
    let (air, pro) = (w.repo(0), w.repo(1));
    for (which, repo) in [(0, &air), (1, &pro)] {
        std::fs::write(repo.join("files/home/.vimrc"), "set nu\n").unwrap();
        w.git(repo, &["add", "files/home/.vimrc"]);
        dotfile_steps(&w, which, &[&[(2, "mine")]]);
    }
    w.git(&air, &["rm", "-q", "files/home/.vimrc"]);
    dotfile_steps(&w, 0, &[&[(2, "newer")]]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let read = |name: &str| std::fs::read_to_string(pro.join("files/home").join(name)).ok();
    assert_eq!(read(".vimrc").as_deref(), Some("set nu\n"), "{out}");
    assert_eq!(read(".zshrc"), Some(numbered(&[(2, "newer")])), "{out}");
}

#[test]
fn a_value_taken_back_next_to_one_changed_again_is_asked_about() {
    let w = Clones::with("taken-back-mixed", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    for (which, repo, machine) in [(0, &air, "Air"), (1, &pro, "Pro")] {
        w.edit(which, "heimr.toml", "a = 1\nb = 1\n", "a = 2\nb = 2\n");
        ok(w.heimr(repo, machine, &["commit", "-m", machine]));
    }
    w.edit(0, "heimr.toml", "a = 2\nb = 2\n", "a = 1\nb = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("has 3, this Mac's commit has 2"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
    ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 2\nb = 3\n"), "{now}");
}

#[test]
fn a_value_changed_again_elsewhere_is_no_conflict() {
    let w = Clones::with("changed-again", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    w.edit(0, "heimr.toml", "a = 2\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit", "-m", "Mine"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("already in them"), "{out}");
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 3"), "{now}");
}

#[test]
fn prefer_remote_message_in_a_subfolder_with_spaces() {
    let w = Clones::with(
        "subfolder-prefer",
        "Mäcs Ä b",
        ("Air Mac é", "Pro Mac é"),
        CONFIG_AB,
        Some("bin dir ü"),
    );
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    assert!(
        out.contains("--prefer remote kept") && out.contains("1 entry"),
        "{out}"
    );
}

#[test]
fn prefer_local_never_prints_the_remote_message() {
    let w = Clones::with("local", "", ("Air", "Pro"), CONFIG_AB, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(
        now.contains("a = 2") && !out.contains("--prefer remote"),
        "{out}"
    );
}

const CONFIG_ABC: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\ndefaults = false\n\n[defaults.\"dev.heimr.synctest\"]\na = 1\nb = 1\nc = 1\n";

#[test]
fn two_local_commits_on_the_same_entry_count_once_prefer_remote() {
    let w = Clones::with("same-entry-remote", "", ("Air", "Pro"), CONFIG_ABC, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "a = 2\n", "a = 3\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 5"), "{now}");
    assert!(out.contains("1 entry"), "only `a` was decided:\n{out}");
}

#[test]
fn two_local_commits_on_the_same_entry_count_once_prefer_local() {
    let w = Clones::with("same-entry-local", "", ("Air", "Pro"), CONFIG_ABC, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "a = 2\n", "a = 3\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 3"), "{now}");
    assert!(out.contains("1 entry"), "only `a` was decided:\n{out}");
}

#[test]
fn a_reverted_local_change_is_not_counted_as_decided() {
    let w = Clones::with("reverted", "", ("Air", "Pro"), CONFIG_ABC, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "a = 2\n", "a = 1\n");
    w.edit(1, "heimr.toml", "b = 1\n", "b = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 5") && now.contains("b = 2"), "{now}");
    assert!(
        !out.contains("2 entries"),
        "only `a` was decided, and this Mac's commits leave it unchanged:\n{out}"
    );
}

#[test]
fn local_commits_that_cancel_each_other_out_are_no_conflict() {
    let w = Clones::with("cancelled", "", ("Air", "Pro"), CONFIG_ABC, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit(1, "heimr.toml", "a = 2\n", "a = 1\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(now.contains("a = 5"), "{now}");
    assert!(out.contains("cancelled each other out"), "{out}");
    assert!(!out.contains("already in them"), "{out}");
    assert!(!out.contains("combined into one commit"), "{out}");
    let heads = [&air, &pro].map(|m| w.git(m, &["rev-parse", "HEAD"]));
    assert_eq!(heads[0], heads[1], "{out}");
}

#[test]
fn another_heimr_toml_in_the_same_git_repo_is_not_counted() {
    let w = Clones::with("twofiles", "cfg", ("Air", "Pro"), CONFIG_ABC, None);
    let pro = w.repo(1);
    for which in [0usize, 1] {
        let other = w.clone_dir(which).join("other");
        std::fs::create_dir_all(&other).unwrap();
    }
    let air_other = w.clone_dir(0).join("other/heimr.toml");
    std::fs::write(&air_other, "[defaults.\"x.y\"]\nk = 1\nl = 1\n").unwrap();
    w.git(&w.clone_dir(0), &["add", "-A"]);
    w.git(&w.clone_dir(0), &["commit", "-qm", "other config"]);
    w.git(&w.clone_dir(0), &["push", "-q", "origin", "HEAD"]);
    w.git(&w.clone_dir(1), &["pull", "-q", "--rebase"]);
    w.edit(0, "heimr.toml", "a = 1\n", "a = 5\n");
    std::fs::write(&air_other, "[defaults.\"x.y\"]\nk = 7\nl = 7\n").unwrap();
    w.git(&w.clone_dir(0), &["commit", "-qam", "air"]);
    w.git(&w.clone_dir(0), &["push", "-q", "origin", "HEAD"]);
    w.edit(1, "heimr.toml", "a = 1\n", "a = 2\n");
    let pro_other = w.clone_dir(1).join("other/heimr.toml");
    std::fs::write(&pro_other, "[defaults.\"x.y\"]\nk = 8\nl = 8\n").unwrap();
    w.git(&w.clone_dir(1), &["commit", "-qam", "pro"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    let other_now = std::fs::read_to_string(&pro_other).unwrap();
    assert!(other_now.contains("k = 7"), "{other_now}");
    assert!(
        out.contains("1 entry"),
        "only cfg/heimr.toml's `a` belongs to this repo:\n{out}"
    );
}

const CONFIG_PARAS: &str = "[machine.Air]\n\n[machine.Pro]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\ndefaults = false\n\n[defaults.\"dev.heimr.synctest\"]\n# Browsers: Firefox is the default.\n#\n# Mail: Mail.app.\n#\n# Editors: Zed for notes.\n#\n# Chat: Slack.\na = 1\nb = 1\n";

#[test]
fn sync_keeps_every_paragraph_separator() {
    let w = Clones::with("paras", "", ("Air", "Pro"), CONFIG_PARAS, None);
    let (air, pro) = (w.repo(0), w.repo(1));
    w.edit(0, "heimr.toml", "# Mail: Mail.app.\n#\n", "");
    w.edit(
        0,
        "heimr.toml",
        "# Chat: Slack.\n",
        "# Chat: Slack on work Macs only.\n",
    );
    w.git(&air, &["commit", "-qam", "air comments"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.edit(
        1,
        "heimr.toml",
        "# Browsers: Firefox is the default.\n#\n# Mail: Mail.app.\n#\n",
        "",
    );
    w.edit(
        1,
        "heimr.toml",
        "# Chat: Slack.\n",
        "# Chat: Slack.\n#\n# Browsers: Firefox is the default.\n",
    );
    w.git(&pro, &["commit", "-qam", "pro comments"]);
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = std::fs::read_to_string(pro.join("heimr.toml")).unwrap();
    assert!(!out.contains("already in them"), "{out}");
    let block: Vec<&str> = now
        .lines()
        .skip_while(|l| !l.starts_with("[defaults"))
        .skip(1)
        .take_while(|l| l.starts_with('#'))
        .collect();
    assert_eq!(
        block.iter().filter(|l| **l == "#").count(),
        2,
        "three paragraphs, two separators expected:\n{}",
        block.join("\n")
    );
}

#[test]
fn sync_takes_no_config_that_does_not_load() {
    let w = World::new("unloadable");
    w.put("Air", "heimr.toml", "[machine.Air\n");
    w.git(&w.mac("Air"), &["add", "heimr.toml"]);
    w.git(
        &w.mac("Air"),
        &["commit", "--quiet", "--no-verify", "-m", "broken"],
    );
    w.git(&w.mac("Air"), &["push", "--quiet", "origin", "HEAD"]);
    let before = w.file("Pro", "heimr.toml");
    let o = w.heimr(&w.mac("Pro"), "Pro", &["sync"]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("does not load"), "{said}");
    assert!(said.contains("took nothing from there"), "{said}");
    assert_eq!(w.file("Pro", "heimr.toml"), before);
    let o = w.heimr(&w.mac("Pro"), "Pro", &["check"]);
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn a_broken_file_on_the_remote_is_not_settled_by_prefer() {
    let w = World::new("unloadable-own");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit(
        "Air",
        "[machine.Air]\n",
        "[machine.Air]\nprofiles = [\"no\"]\n",
    );
    w.git(&air, &["commit", "-qam", "broken"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.put("Pro", "mine.txt", "mine\n");
    w.git(&pro, &["add", "mine.txt"]);
    w.git(&pro, &["commit", "-qm", "mine"]);
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(said.contains("does not load"), "{said}");
    assert!(said.contains("fixed on the Mac that pushed it"), "{said}");
    assert!(!said.contains("--prefer"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
}

#[test]
fn a_broken_file_of_this_mac_is_not_settled_by_prefer() {
    let w = World::new("unloadable-here");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.put("Air", "note.txt", "x\n");
    w.git(&air, &["add", "note.txt"]);
    w.git(&air, &["commit", "-qm", "note"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let good = w.file("Pro", "heimr.toml");
    w.put("Pro", "heimr.toml", "[machine.Pro\n");
    w.git(&pro, &["commit", "-qam", "broken"]);
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(said.contains("does not load"), "{said}");
    assert!(said.contains("correct it on this Mac"), "{said}");
    assert!(!said.contains("--prefer"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
    w.put("Pro", "heimr.toml", &good);
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["sync"]));
}

#[test]
fn sync_names_no_push_that_an_unusable_heimr_toml_refuses() {
    for broken in [false, true] {
        let w = World::new(&format!("no-push-{broken}"));
        let pro = w.mac("Pro");
        if broken {
            w.put("Pro", "heimr.toml", "[machine.Pro\n");
        } else {
            w.git(&pro, &["rm", "-q", "heimr.toml"]);
        }
        w.git(&pro, &["commit", "-qam", "unusable"]);
        let o = w.heimr(&pro, "Pro", &["sync"]);
        let said = text(&o);
        assert_eq!(o.status.code(), Some(1), "{said}");
        assert!(said.contains("1 local commit not pushed yet"), "{said}");
        assert!(!said.contains("commit --push"), "{said}");
    }
}

#[test]
fn uncommitted_files_next_to_an_unusable_heimr_toml_are_left_to_git() {
    let rc = "files/home/.zshrc";
    for own in [false, true] {
        let w = World::new(&format!("open-unusable-{own}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        std::fs::create_dir_all(air.join("files/home")).unwrap();
        w.put("Air", rc, "x\n");
        w.git(&air, &["add", rc]);
        removed_on_air(&w);
        w.git(&pro, &["pull", "-q"]);
        if own {
            w.git(&pro, &["commit", "-q", "--allow-empty", "-m", "own"]);
        }
        w.put("Air", rc, "y\n");
        w.git(&air, &["checkout", "-q", "HEAD~1", "--", "heimr.toml"]);
        w.git(&air, &["commit", "-qam", "back"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        w.put("Pro", rc, "mine\n");
        let said = text(&w.heimr(&pro, "Pro", &["sync"]));
        assert!(said.contains("commit or stash them with git"), "{said}");
        assert!(!said.contains(" commit`"), "{said}");
        w.git(&pro, &["stash", "-q"]);
        ok(w.heimr(&pro, "Pro", &["sync"]));
    }
}

fn latin1_on_air(w: &World) {
    let air = w.mac("Air");
    let mut bytes = b"# B\xfcro\n".to_vec();
    bytes.extend(w.file("Air", "heimr.toml").into_bytes());
    std::fs::write(air.join("heimr.toml"), bytes).unwrap();
    w.git(&air, &["commit", "-qam", "latin1"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn sync_takes_no_heimr_toml_that_is_not_utf8() {
    for own in ["", "note", "config"] {
        let w = World::new(&format!("latin1-{own}"));
        let pro = w.mac("Pro");
        latin1_on_air(&w);
        match own {
            "note" => {
                w.put("Pro", "mine.txt", "mine\n");
                w.git(&pro, &["add", "mine.txt"]);
                w.git(&pro, &["commit", "-qm", "mine"]);
            }
            "config" => {
                w.edit("Pro", "a = 1\n", "a = 2\n");
                ok(w.heimr(&pro, "Pro", &["commit"]));
            }
            _ => {}
        }
        let head = w.git(&pro, &["rev-parse", "HEAD"]);
        let o = w.heimr(&pro, "Pro", &["sync"]);
        let said = text(&o);
        assert_eq!(o.status.code(), Some(1), "{own}: {said}");
        assert!(said.contains("not UTF-8"), "{own}: {said}");
        assert!(!said.contains("--prefer"), "{own}: {said}");
        assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{own}: {said}");
        put_back_on_air(&w);
        ok(w.heimr(&pro, "Pro", &["sync"]));
        assert!(!w.file("Pro", "heimr.toml").contains("ro\n"), "{own}");
    }
}

fn removed_on_air(w: &World) {
    let air = w.mac("Air");
    w.git(&air, &["rm", "-q", "heimr.toml"]);
    w.git(&air, &["commit", "-qm", "gone"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
}

fn put_back_on_air(w: &World) {
    let air = w.mac("Air");
    w.git(&air, &["revert", "--no-edit", "HEAD"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn sync_takes_no_commit_that_removes_heimr_toml() {
    for own in [false, true] {
        let w = World::new(&format!("removed-{own}"));
        let pro = w.mac("Pro");
        removed_on_air(&w);
        if own {
            w.edit("Pro", "a = 1\n", "a = 2\n");
            ok(w.heimr(&pro, "Pro", &["commit"]));
        }
        let head = w.git(&pro, &["rev-parse", "HEAD"]);
        for args in [
            ["sync"].as_slice(),
            &["sync", "--prefer", "local"],
            &["sync", "--prefer", "remote"],
        ] {
            let o = w.heimr(&pro, "Pro", args);
            let said = text(&o);
            assert_eq!(o.status.code(), Some(1), "{said}");
            assert!(
                said.contains("heimr.toml is missing on origin/main"),
                "{said}"
            );
            assert!(!said.contains("--prefer"), "{said}");
            assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
            assert!(pro.join("heimr.toml").exists(), "{said}");
        }
        put_back_on_air(&w);
        ok(w.heimr(&pro, "Pro", &["sync"]));
    }
}

#[test]
fn a_repository_that_never_had_heimr_toml_can_still_be_followed() {
    let w = World::new("never-had");
    let (seed, new) = (w.mac("seed"), w.dir.join("New"));
    w.git(&w.dir, &["init", "--quiet", "--bare", "plain.git"]);
    let url = w.dir.join("plain.git").to_string_lossy().into_owned();
    w.git(&w.dir, &["clone", "--quiet", "plain.git", "other"]);
    let other = w.mac("other");
    for (n, name) in ["one.txt", "two.txt"].iter().enumerate() {
        w.put("other", name, "x\n");
        w.git(&other, &["add", name]);
        w.git(&other, &["commit", "-qm", name]);
        w.git(&other, &["push", "-q", "origin", "HEAD"]);
        if n == 0 {
            w.git(&w.dir, &["clone", "--quiet", &url, "New"]);
        }
    }
    std::fs::copy(seed.join("heimr.toml"), new.join("heimr.toml")).unwrap();
    let out = ok(w.heimr(&new, "Pro", &["sync"]));
    assert!(out.contains("Took 1 new commit from"), "{out}");
}

#[test]
fn a_mac_that_already_took_an_unusable_heimr_toml_gets_the_correction() {
    for how in ["removed", "broken", "latin1"] {
        let w = World::new(&format!("stuck-{how}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        match how {
            "broken" => {
                w.put("Air", "heimr.toml", "[machine.Air\n");
                w.git(&air, &["commit", "-qam", "broken"]);
                w.git(&air, &["push", "-q", "origin", "HEAD"]);
            }
            "latin1" => latin1_on_air(&w),
            _ => removed_on_air(&w),
        }
        w.git(&pro, &["pull", "-q"]);
        w.put("Pro", "mine.txt", "mine\n");
        w.git(&pro, &["add", "mine.txt"]);
        w.git(&pro, &["commit", "-qm", "mine"]);
        let o = w.heimr(&pro, "Pro", &["status"]);
        let said = text(&o);
        assert_eq!(o.status.code(), Some(1), "{said}");
        if how == "removed" {
            let way = "state-Pro.json sync` takes the commit of another Mac";
            assert!(said.contains(way), "{said}");
        }
        let o = w.heimr(&pro, "Pro", &["sync"]);
        assert_eq!(o.status.code(), Some(1), "{}", text(&o));
        put_back_on_air(&w);
        let out = ok(w.heimr(&pro, "Pro", &["sync"]));
        assert!(out.contains("put this Mac's commits on top"), "{out}");
        assert_eq!(w.file("Pro", "heimr.toml"), CONFIG);
        assert_eq!(w.file("Pro", "mine.txt"), "mine\n");
    }
}

#[test]
fn a_corrected_encoding_is_combined_with_a_change_made_before_it() {
    let w = World::new("latin1-corrected");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    latin1_on_air(&w);
    w.git(&pro, &["pull", "-q"]);
    let mut own = std::fs::read(pro.join("heimr.toml")).unwrap();
    let at = own.windows(5).position(|part| part == b"a = 1").unwrap();
    own[at + 4] = b'2';
    std::fs::write(pro.join("heimr.toml"), own).unwrap();
    w.git(&pro, &["commit", "-qam", "own"]);
    w.put("Air", "heimr.toml", &format!("# Büro\n{CONFIG}"));
    w.git(&air, &["commit", "-qam", "utf8"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = w.file("Pro", "heimr.toml");
    assert_eq!(now, format!("# Büro\n{CONFIG}").replace("a = 1", "a = 2"));
}

#[test]
fn a_missing_heimr_toml_does_not_switch_the_signature_check_off() {
    let config = format!("{CONFIG}\n[automation]\nrequire_signed = true\n");
    let w = World::with("stuck-signed", "", &config);
    let pro = w.mac("Pro");
    removed_on_air(&w);
    w.git(&pro, &["pull", "-q"]);
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    put_back_on_air(&w);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("not signed by an allowed key"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
}

#[test]
fn a_deleted_heimr_toml_is_named_with_the_way_back_without_repo_too() {
    for (name, folder) in [("usual", "home/.config/heimr/repo"), ("here", "here")] {
        let w = World::new(&format!("lost-{name}"));
        let place = w.dir.join(folder);
        let cwd = if name == "here" { &place } else { &w.dir };
        let run = |args: &[&str]| {
            let mut c = Command::new(w.bin());
            w.env(&mut c);
            c.current_dir(cwd).env("HEIMR_MACHINE", "Pro");
            c.args(args).output().unwrap()
        };
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::rename(w.mac("Pro"), &place).unwrap();
        std::fs::remove_file(place.join("heimr.toml")).unwrap();
        let said = text(&run(&["sync"]));
        assert!(said.contains("checkout HEAD -- heimr.toml"), "{said}");
        w.git(&place, &["checkout", "HEAD", "--", "heimr.toml"]);
        removed_on_air(&w);
        w.git(&place, &["pull", "-q"]);
        let said = text(&run(&["status"]));
        assert!(said.contains("heimr sync"), "{said}");
        put_back_on_air(&w);
        ok(run(&["sync"]));
        ok(run(&["status"]));
    }
}

#[test]
fn sync_fetches_the_section_of_this_mac_when_it_is_not_here() {
    let w = World::new("section");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "[machine.Pro]", "[machine.Studio]");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let typo = text(&w.heimr(&pro, "Tpyo", &["sync"]));
    assert!(typo.contains("check --machine"), "{typo}");
    let out = ok(w.heimr(&pro, "Studio", &["sync"]));
    for said in [typo, out] {
        assert!(!said.contains("shared layer"), "{said}");
        assert!(!said.contains("--to here"), "{said}");
    }
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("no [machine.Pro] section"), "{said}");
    w.edit("Air", "[machine.Studio]", "[machine.Pro]");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["sync"]));
}

#[test]
fn a_removal_on_this_mac_against_a_change_elsewhere_can_be_settled() {
    let w = World::new("removed-here");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.git(&pro, &["rm", "-q", "heimr.toml"]);
    w.git(&pro, &["commit", "-qm", "gone"]);
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(said.contains("sync --prefer remote"), "{said}");
    assert!(!said.contains("--prefer local"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
    let out = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
    assert!(out.contains("--prefer remote kept"), "{out}");
    assert!(w.file("Pro", "heimr.toml").contains("a = 2"));
}

#[test]
fn after_a_removal_on_this_mac_the_advice_works_as_printed() {
    for changed in [false, true] {
        let w = World::new(&format!("removed-advice-{changed}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        w.git(&pro, &["rm", "-q", "heimr.toml"]);
        w.git(&pro, &["commit", "-qm", "gone"]);
        if changed {
            w.edit("Air", "a = 1\n", "a = 2\n");
            ok(w.heimr(&air, "Air", &["commit", "--push"]));
        }
        for command in ["status", "sync"] {
            let said = text(&w.heimr(&pro, "Pro", &[command]));
            let shown: Vec<&str> = said
                .lines()
                .filter(|l| l.starts_with("    ") || l.starts_with("  git"))
                .map(str::trim)
                .collect();
            assert!(!shown.iter().any(|c| c.ends_with(" sync")), "{said}");
            assert!(said.contains("a commit of this Mac removed it"), "{said}");
            assert_eq!(shown.len(), 2, "{said}");
            assert!(shown[0].contains(" checkout "), "{said}");
            assert!(shown[1].ends_with(" commit"), "{said}");
            if command == "sync" {
                in_shell(&w, shown[0]);
            }
        }
        ok(w.heimr(&pro, "Pro", &["commit"]));
        ok(w.heimr(&pro, "Pro", &["sync"]));
        let value = if changed { "a = 2" } else { "a = 1" };
        assert!(w.file("Pro", "heimr.toml").contains(value));
    }
}

fn shown_commands(said: &str) -> Vec<String> {
    said.lines()
        .filter(|l| l.starts_with("    "))
        .map(|l| l.trim().to_string())
        .collect()
}

#[test]
fn a_removal_by_another_mac_is_not_blamed_on_a_mac_without_a_branch() {
    for branches in [1, 2] {
        let w = World::new(&format!("removed-detached-{branches}"));
        let pro = w.mac("Pro");
        removed_on_air(&w);
        w.git(&pro, &["pull", "-q"]);
        if branches == 2 {
            w.git(&pro, &["branch", "side"]);
        }
        w.git(&pro, &["checkout", "-q", "--detach"]);
        for command in ["status", "sync"] {
            let said = text(&w.heimr(&pro, "Pro", &[command]));
            assert!(said.contains("a commit removed it"), "{said}");
            assert!(said.contains("no branch is checked out here"), "{said}");
            assert!(!said.contains("heimr commit"), "{said}");
            let shown = shown_commands(&said);
            if branches == 2 {
                assert!(said.contains("switch <branch>`"), "{said}");
                assert!(shown.is_empty(), "{said}");
            } else {
                assert_eq!(shown.len(), 1, "{said}");
                assert!(shown[0].ends_with(" switch main"), "{said}");
            }
        }
        if branches == 1 {
            let said = text(&w.heimr(&pro, "Pro", &["status"]));
            in_shell(&w, &shown_commands(&said)[0]);
        } else {
            w.git(&pro, &["switch", "-q", "main"]);
        }
        let said = text(&w.heimr(&pro, "Pro", &["status"]));
        assert!(said.contains("a commit removed it; "), "{said}");
        let back = shown_commands(&said)
            .into_iter()
            .find(|c| c.contains(" checkout "))
            .unwrap_or_else(|| panic!("{said}"));
        in_shell(&w, &back);
        ok(w.heimr(&pro, "Pro", &["commit"]));
        w.git(&pro, &["cat-file", "-e", "main:heimr.toml"]);
    }
}

#[test]
fn a_removal_by_another_mac_is_not_blamed_on_a_mac_whose_branch_is_gone() {
    let w = World::new("removed-pruned");
    let pro = w.mac("Pro");
    removed_on_air(&w);
    w.git(&pro, &["pull", "-q"]);
    let remote = w.dir.join("remote.git");
    w.git(&remote, &["branch", "-m", "main", "trunk"]);
    w.git(&pro, &["fetch", "-q", "--prune"]);
    let said = text(&w.heimr(&pro, "Pro", &["status"]));
    assert!(said.contains("a commit removed it; "), "{said}");
    assert!(said.contains(" checkout "), "{said}");
}

#[test]
fn a_branch_without_an_upstream_tells_whose_commit_removed_heimr_toml() {
    for elsewhere in [true, false] {
        let w = World::new(&format!("removed-alone-{elsewhere}"));
        let pro = w.mac("Pro");
        if elsewhere {
            removed_on_air(&w);
            w.git(&pro, &["pull", "-q"]);
        }
        w.git(&pro, &["switch", "-q", "-c", "side"]);
        if !elsewhere {
            w.git(&pro, &["rm", "-q", "heimr.toml"]);
            w.git(&pro, &["commit", "-qm", "gone"]);
        }
        let said = text(&w.heimr(&pro, "Pro", &["status"]));
        assert_eq!(
            said.contains("a commit of this Mac removed it"),
            !elsewhere,
            "{said}"
        );
        assert!(!said.contains("heimr sync"), "{said}");
        let shown = shown_commands(&said);
        assert_eq!(shown.len(), 2, "{said}");
        in_shell(&w, &shown[0]);
        assert!(shown[1].ends_with(" commit"), "{said}");
        ok(w.heimr(&pro, "Pro", &["commit"]));
        ok(w.heimr(&pro, "Pro", &["status"]));
    }
}

#[test]
fn a_rebase_without_heimr_toml_is_not_sent_to_another_branch() {
    let w = World::new("removed-rebasing");
    let pro = w.mac("Pro");
    removed_on_air(&w);
    w.git(&pro, &["pull", "-q"]);
    w.put("Pro", "note.txt", "x\n");
    w.git(&pro, &["add", "note.txt"]);
    w.git(&pro, &["commit", "-qm", "note"]);
    let stops = ["rebase", "--exec", "false", "HEAD~1"];
    let mut c = Command::new("git");
    c.current_dir(&pro).args(stops);
    w.env(&mut c);
    assert!(!c.output().unwrap().status.success());
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(said.contains("rebase --abort"), "{said}");
    assert!(said.contains("a commit removed it; "), "{said}");
    assert!(!said.contains(" switch "), "{said}");
}

fn in_shell(w: &World, command: &str) {
    let mut c = Command::new("/bin/sh");
    c.current_dir(&w.dir).args(["-c", command]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{command}: {}", text(&o));
}

#[test]
fn a_removal_on_this_mac_alone_is_not_put_on_top() {
    let w = World::new("removed-here-only");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.put("Air", "note.txt", "x\n");
    w.git(&air, &["add", "note.txt"]);
    w.git(&air, &["commit", "-qm", "note"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["rm", "-q", "heimr.toml"]);
    w.git(&pro, &["commit", "-qm", "gone"]);
    let head = w.git(&pro, &["rev-parse", "HEAD"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head, "{said}");
    let shown = said
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("git -C ") && l.contains("checkout"))
        .unwrap_or_else(|| panic!("{said}"));
    let mut c = Command::new("/bin/sh");
    c.current_dir(&w.dir).args(["-c", shown]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{shown}: {}", text(&o));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["sync"]));
}

#[test]
fn a_conflicted_file_named_as_an_unusable_catalog_is_not_committed_with_markers() {
    let w = World::new("badcatalog");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let cfg = format!(
        "{}\n[settings]\ncatalog = \"notes.txt\"\n",
        w.file("Air", "heimr.toml")
    );
    w.put("Air", "heimr.toml", &cfg);
    w.put("Air", "notes.txt", "base\n");
    w.git(&air, &["add", "heimr.toml", "notes.txt"]);
    w.git(&air, &["commit", "-qm", "an old catalog setting"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["pull", "-q"]);
    w.put("Air", "notes.txt", "from air\n");
    w.git(&air, &["commit", "-qam", "notes on air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.put("Pro", "notes.txt", "from pro\n");
    w.git(&pro, &["commit", "-qam", "notes on pro"]);
    let _ = w.heimr(&pro, "Pro", &["sync"]);
    let log = w.git(&pro, &["log", "-p", "-2", "--format=%s"]);
    assert!(!log.contains("<<<<<<<"), "{log}");
}

#[test]
fn a_rebase_whose_signature_fails_names_the_signature() {
    let w = World::new("unsigned-rebase");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.git(&pro, &["config", "commit.gpgsign", "true"]);
    w.git(&pro, &["config", "gpg.program", "/usr/bin/false"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert!(said.contains("could not sign a commit"), "{said}");
    assert!(said.contains("failed to sign"), "{said}");
    assert!(!said.contains("git commit --amend"), "{said}");
}

#[test]
fn a_catalog_moved_on_the_other_side_is_no_catalog_in_the_rebase() {
    let w = World::new("moved-catalog");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let cfg = format!(
        "{}\n[settings]\ncatalog = \"other.md\"\n",
        w.file("Air", "heimr.toml")
    );
    w.put("Air", "heimr.toml", &cfg);
    w.put("Air", "docs/catalog.md", "notes kept by hand on air\n");
    w.git(&air, &["add", "heimr.toml", "docs/catalog.md"]);
    w.git(&air, &["commit", "-qm", "move the catalog"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.put("Pro", "docs/catalog.md", "edited on pro\n");
    w.git(&pro, &["commit", "-qam", "catalog by hand"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert!(
        said.contains("docs/catalog.md was edited here and on"),
        "{said}"
    );
}

fn with_program(w: &World, name: &str, script: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let bin = w.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display())
}

fn sync_with(w: &World, named: bool, path: &str) -> String {
    let mut c = Command::new(w.bin());
    c.arg("--repo").arg(w.mac("Pro"));
    if named {
        c.args(["--machine", "Pro"]);
    }
    c.arg("--state").arg(w.dir.join("state-Pro.json"));
    c.args(["sync", "--no-status"]);
    w.env(&mut c);
    text(&c.env("PATH", path).output().unwrap())
}

const UNLISTED: &str = "#!/bin/sh\necho Unlisted\n";

#[test]
fn a_mac_without_a_section_commits_no_markers_into_a_file_of_another_mac() {
    let w = World::new("moved-catalog-unlisted");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let cfg = format!(
        "{}\n[settings]\ncatalog = \"other.md\"\n",
        w.file("Air", "heimr.toml")
    );
    w.put("Air", "heimr.toml", &cfg);
    w.put("Air", "docs/catalog.md", "notes kept by hand on air\n");
    w.git(&air, &["add", "heimr.toml", "docs/catalog.md"]);
    w.git(&air, &["commit", "-qm", "move the catalog"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.put("Pro", "docs/catalog.md", "edited on pro\n");
    w.git(&pro, &["commit", "-qam", "catalog by hand"]);
    let before = w.git(&pro, &["rev-parse", "HEAD"]);
    let path = with_program(&w, "scutil", UNLISTED);
    let said = sync_with(&w, false, &path);
    assert!(
        said.contains("docs/catalog.md was edited here and on"),
        "{said}"
    );
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), before);
    assert_eq!(w.file("Pro", "docs/catalog.md"), "edited on pro\n");
}

#[test]
fn a_catalog_moved_on_one_mac_is_moved_in_the_rebase_too() {
    for (at, (mover, other)) in [("Air", "Pro"), ("Pro", "Air")].into_iter().enumerate() {
        for named in [true, false] {
            let w = World::new(&format!("catalog-moves-{at}-{named}"));
            let (from, to) = (w.mac(mover), w.mac(other));
            let cfg = format!(
                "{}\n[settings]\ncatalog = \"docs/list.md\"\n",
                w.file(mover, "heimr.toml")
            );
            w.put(mover, "heimr.toml", &cfg);
            w.git(&from, &["mv", "docs/catalog.md", "docs/list.md"]);
            ok(w.heimr(&from, mover, &["commit"]));
            ok(w.heimr(&to, other, &["add", "zsh", "--type", "formula"]));
            ok(w.heimr(&to, other, &["commit"]));
            w.git(&w.mac("Air"), &["push", "-q", "origin", "HEAD"]);
            let pro = w.mac("Pro");
            let path = with_program(&w, "scutil", UNLISTED);
            let said = sync_with(&w, named, &path);
            assert!(said.contains("put this Mac's commits on top"), "{said}");
            assert!(!pro.join("docs/catalog.md").exists(), "{said}");
            assert!(w.file("Pro", "docs/list.md").contains("zsh"), "{said}");
            assert_eq!(w.git(&pro, &["status", "--porcelain"]), "", "{said}");
        }
    }
}

#[test]
fn notes_put_in_place_of_a_moved_catalog_are_left_to_the_user() {
    let w = World::new("notes-for-catalog");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    for mac in ["Air", "Pro"] {
        let cfg = format!(
            "{}\n[settings]\ncatalog = \"docs/list.md\"\n",
            w.file(mac, "heimr.toml")
        );
        w.put(mac, "heimr.toml", &cfg);
    }
    w.git(&air, &["mv", "docs/catalog.md", "docs/list.md"]);
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.put("Pro", "docs/catalog.md", "notes of pro\n");
    ok(w.heimr(&pro, "Pro", &["docs"]));
    w.git(&pro, &["add", "docs"]);
    w.git(&pro, &["commit", "-qam", "notes"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(
        said.contains("docs/catalog.md was edited here and on"),
        "{said}"
    );
    assert_eq!(w.file("Pro", "docs/catalog.md"), "notes of pro\n");
}

#[test]
fn a_catalog_written_with_dot_slash_is_combined_and_not_named_in_the_message() {
    let config = format!("{CONFIG}\n[settings]\ncatalog = \"./other.md\"\n");
    let w = World::with("dot-slash-catalog", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit"]));
    let message = w.git(&pro, &["log", "-1", "--format=%s"]);
    assert_eq!(message.trim(), "heimr: packages.formulae");
    let said = text(&w.heimr(&pro, "Pro", &["sync", "--no-status"]));
    assert!(said.contains("put this Mac's commits on top"), "{said}");
}

#[test]
fn a_heimr_toml_that_cannot_be_written_ends_the_rebase() {
    for stuck in [false, true] {
        let w = World::new(&format!("unwritable-{stuck}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        ok(w.heimr(&air, "Air", &["add", "zsh", "--type", "formula"]));
        ok(w.heimr(&air, "Air", &["commit", "--push"]));
        ok(w.heimr(&pro, "Pro", &["add", "zoxide", "--type", "formula"]));
        ok(w.heimr(&pro, "Pro", &["commit"]));
        let before = w.git(&pro, &["rev-parse", "HEAD"]);
        let config = pro.join("heimr.toml");
        let free = if stuck { "true" } else { "chflags nouchg" };
        let script = format!(
            "#!/bin/sh\nfile='{}'\nfor a; do\n  shift\n  case \"$a\" in\n    merge.heimr.driver=*) a='merge.heimr.driver=false' ;;\n    :3:./heimr.toml) chflags uchg \"$file\" ;;\n    --abort) {free} \"$file\" ;;\n  esac\n  set -- \"$@\" \"$a\"\ndone\nexec /usr/bin/git \"$@\"\n",
            config.display()
        );
        let path = with_program(&w, "git", &script);
        let said = sync_with(&w, true, &path);
        let unlocked = Command::new("chflags").arg("nouchg").arg(&config).status();
        assert!(unlocked.unwrap().success());
        assert!(said.contains("cannot write"), "{said}");
        let status = w.git(&pro, &["status"]);
        if stuck {
            assert!(status.contains("rebase in progress"), "{status}");
            assert!(!said.contains("nothing was changed"), "{said}");
            assert!(said.contains("rebase --abort` returns"), "{said}");
        } else {
            assert!(!status.contains("rebase in progress"), "{status}");
            assert!(said.contains("nothing was changed"), "{said}");
            assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), before);
            assert!(w.file("Pro", "heimr.toml").contains("zoxide"));
        }
    }
}

fn merged_by_hand(w: &World) -> String {
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "  \"jq\",\n", "  \"jq\",\n  \"fd\",\n");
    w.git(&air, &["commit", "-qam", "fd on air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.edit("Pro", "  \"jq\",\n", "  \"jq\",\n  \"htop\",\n");
    w.git(&pro, &["commit", "-qam", "htop on pro"]);
    w.git(&pro, &["fetch", "-q"]);
    let o = plain_git(w, &pro, &["merge", "-q", "origin/main"]);
    assert!(!o.status.success(), "{}", text(&o));
    let merged = CONFIG.replace("  \"jq\",\n", "  \"jq\",\n  \"htop\",\n  \"rg\",\n");
    w.put("Pro", "heimr.toml", &merged);
    w.git(&pro, &["add", "heimr.toml"]);
    ok(w.heimr(&pro, "Pro", &["commit"]));
    assert_eq!(
        w.git(&pro, &["log", "--merges", "--format=%h"])
            .lines()
            .count(),
        1
    );
    merged
}

fn plain_git(w: &World, cwd: &Path, args: &[&str]) -> Output {
    let mut c = Command::new("git");
    c.current_dir(cwd).args(args);
    w.env(&mut c);
    c.output().unwrap()
}

#[test]
fn a_merge_resolved_by_hand_survives_the_next_push() {
    let w = World::new("hand-merge");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let merged = merged_by_hand(&w);
    w.put("Air", "note.txt", "hi\n");
    w.git(&air, &["add", "note.txt"]);
    w.git(&air, &["commit", "-qm", "a note"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    assert!(out.contains("contain a merge"), "{out}");
    assert_eq!(w.remote_config(), merged, "{out}");
    assert_eq!(w.file("Pro", "heimr.toml"), merged);
    assert_eq!(w.file("Pro", "note.txt"), "hi\n");
    assert!(w.git(&pro, &["status", "--porcelain"]).trim().is_empty());
}

#[test]
fn a_merge_that_cannot_go_on_top_stays_as_it_was() {
    let w = World::new("hand-merge-remains");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    merged_by_hand(&w);
    w.edit("Pro", "a = 1\n", "a = 3\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit("Air", "a = 1\n", "a = 2\n");
    w.git(&air, &["commit", "-qam", "a on air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let before = w.git(&pro, &["rev-parse", "HEAD"]);
    let unchanged = |said: &str| {
        assert_eq!(before, w.git(&pro, &["rev-parse", "HEAD"]), "{said}");
        let status = w.git(&pro, &["status", "--porcelain"]);
        assert!(status.trim().is_empty(), "{status}\n{said}");
    };
    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(said.contains("defaults.dev.heimr.synctest.a"), "{said}");
    unchanged(&said);
    w.git(&pro, &["config", "commit.gpgsign", "true"]);
    w.git(&pro, &["config", "gpg.program", "/usr/bin/false"]);
    let said = text(&w.heimr(&pro, "Pro", &["sync", "--prefer", "local"]));
    assert!(said.contains("failed to sign"), "{said}");
    unchanged(&said);
}

#[test]
fn commit_ends_a_merge_that_keeps_this_side() {
    let w = World::new("merge-keeps-ours");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    w.git(&air, &["commit", "-qam", "a on air"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.edit("Pro", "a = 1\n", "a = 3\n");
    let ours = w.file("Pro", "heimr.toml");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.git(&pro, &["fetch", "-q"]);
    let o = plain_git(&w, &pro, &["merge", "-q", "origin/main"]);
    assert!(!o.status.success(), "{}", text(&o));
    w.put("Pro", "heimr.toml", &ours);
    w.git(&pro, &["add", "heimr.toml"]);
    let out = ok(w.heimr(&pro, "Pro", &["commit"]));
    assert!(out.contains("Committed"), "{out}");
    assert!(!pro.join(".git/MERGE_HEAD").exists(), "{out}");
    assert_eq!(w.file("Pro", "heimr.toml"), ours);
}

fn both_change_a_dotfile(w: &World) {
    for (mac, line) in [("Air", "alias a=1\n"), ("Pro", "alias b=2\n")] {
        std::fs::create_dir_all(w.mac(mac).join("files/home")).unwrap();
        w.put(mac, "files/home/.my rc", line);
        w.git(&w.mac(mac), &["add", "files"]);
        w.git(&w.mac(mac), &["commit", "-qm", "a dotfile"]);
    }
    w.git(&w.mac("Air"), &["push", "-q", "origin", "HEAD"]);
}

#[test]
fn commit_refuses_files_git_could_not_merge() {
    for (how, finish) in [
        ("--no-rebase", "merge --abort"),
        ("--rebase", "rebase --continue"),
    ] {
        let w = World::new(&format!("unmerged{how}"));
        let pro = w.mac("Pro");
        both_change_a_dotfile(&w);
        let o = plain_git(&w, &pro, &["pull", "-q", how]);
        assert!(!o.status.success(), "{}", text(&o));
        let before = w.git(&pro, &["rev-parse", "HEAD"]);
        let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
        let said = text(&o);
        assert_eq!(o.status.code(), Some(1), "{said}");
        assert!(said.contains("add -- 'files/home/.my rc'"), "{said}");
        assert!(said.contains(finish), "{said}");
        assert_eq!(before, w.git(&pro, &["rev-parse", "HEAD"]));
        w.put("Pro", "files/home/.my rc", "alias both=3\n");
        w.git(&pro, &["add", "--", "files/home/.my rc"]);
        if how == "--rebase" {
            let said = text(&w.heimr(&pro, "Pro", &["commit"]));
            assert!(said.contains("rebase is already in progress"), "{said}");
            w.git(&pro, &["-c", "core.editor=true", "rebase", "--continue"]);
        }
        ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
        let there = w.git(
            &w.dir.join("remote.git"),
            &["show", "main:files/home/.my rc"],
        );
        assert_eq!(there, "alias both=3\n");
    }
}

#[test]
fn an_autostash_setting_does_not_hide_a_conflict() {
    let w = World::new("own-setting");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.git(&pro, &["config", "merge.autoStash", "true"]);
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1\n", "a = 3\n");
    let before = w.file("Pro", "heimr.toml");
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("cannot take 1 new commit"), "{said}");
    let told = "because uncommitted changes here are in heimr.toml; commit them with `heimr ";
    assert!(said.contains(told), "{said}");
    assert!(
        !said.contains("stash") && !said.contains("error:"),
        "{said}"
    );
    let said = text(&w.heimr(&pro, "Pro", &["sync", "--verbose"]));
    assert!(said.contains("would be overwritten by merge"), "{said}");
    assert_eq!(before, w.file("Pro", "heimr.toml"), "{said}");
    assert!(w.git(&pro, &["stash", "list"]).is_empty());
}

#[test]
fn a_file_of_the_user_in_the_way_of_a_sync_is_named() {
    let w = World::new("own-in-the-way");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.put("Air", "my note.txt", "air\n");
    w.git(&air, &["add", "my note.txt"]);
    w.git(&air, &["commit", "-qm", "note"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.put("Pro", "my note.txt", "pro\n");
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    let told = "uncommitted changes here are in my note.txt; `heimr ";
    assert!(said.contains(told), "{said}");
    let why = "commit` does not take files heimr does not manage";
    assert!(said.contains(why), "{said}");
    assert_eq!(w.file("Pro", "my note.txt"), "pro\n");
}

#[test]
fn commit_takes_the_deletion_of_whole_folders_and_pictures() {
    let w = World::new("whole-folder");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    std::fs::create_dir_all(air.join("files/home")).unwrap();
    w.put("Air", "files/home/.foorc", "x\n");
    w.put("Air", "wall.png", "png\n");
    let picture = "\n[wallpaper]\nsource = \"file\"\npath = \"wall.png\"\n";
    w.put("Air", "heimr.toml", &format!("{CONFIG}{picture}"));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.git(&pro, &["pull", "-q"]);
    w.put("Pro", "note.txt", "hi\n");
    w.git(&pro, &["add", "note.txt"]);
    w.git(&pro, &["commit", "-qm", "a note"]);
    w.git(&pro, &["push", "-q", "origin", "HEAD"]);
    std::fs::remove_dir_all(air.join("files")).unwrap();
    ok(w.heimr(&air, "Air", &["commit"]));
    let status = w.git(&air, &["status", "--porcelain"]);
    assert!(status.trim().is_empty(), "{status}");
    std::fs::remove_file(air.join("wall.png")).unwrap();
    w.put("Air", "heimr.toml", CONFIG);
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let status = w.git(&air, &["status", "--porcelain"]);
    assert!(status.trim().is_empty(), "{status}");
    let there = w.git(
        &w.dir.join("remote.git"),
        &["ls-tree", "-r", "--name-only", "main"],
    );
    assert_eq!(there, "docs/catalog.md\nheimr.toml\nnote.txt\n");
}

fn taken_back(w: &World, replacement: bool) -> String {
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.put("Air", "token.txt", "secret\n");
    w.git(&air, &["add", "token.txt"]);
    w.git(&air, &["commit", "-qm", "a token"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["pull", "-q"]);
    let tip = w.git(&pro, &["rev-parse", "HEAD"]);
    w.git(&air, &["reset", "-q", "--hard", "HEAD~1"]);
    if replacement {
        w.put("Air", "note.txt", "hi\n");
        w.git(&air, &["add", "note.txt"]);
        w.git(&air, &["commit", "-qm", "a note"]);
    }
    w.git(&air, &["push", "-q", "--force", "origin", "HEAD"]);
    tip.trim().to_string()
}

#[test]
fn a_commit_taken_off_the_remote_does_not_come_back() {
    for replacement in [true, false] {
        let w = World::new(&format!("taken-back-{replacement}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        let tip = taken_back(&w, replacement);
        let out = ok(w.heimr(&pro, "Pro", &["sync"]));
        assert!(
            out.contains(&format!(
                "commit {} was removed from origin/main",
                &tip[..10]
            )),
            "{out}"
        );
        assert!(!out.contains("not pushed yet"), "{out}");
        assert!(!out.contains("this Mac's commits"), "{out}");
        let heads = [&air, &pro].map(|m| w.git(m, &["rev-parse", "HEAD"]));
        assert_eq!(heads[0], heads[1]);
    }
}

#[test]
fn a_mac_that_requires_signed_commits_does_not_follow_the_remote_back() {
    let config = format!("{CONFIG}\n[automation]\nrequire_signed = true\n");
    let w = World::with("signed-taken-back", "", &config);
    let pro = w.mac("Pro");
    let tip = taken_back(&w, false);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("moved back"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]).trim(), tip);
}

fn signed_pair(name: &str) -> World {
    let config = format!("{CONFIG}\n[automation]\nrequire_signed = true\n");
    let w = World::with(name, "", &config);
    let key = w.dir.join("key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    let line = std::fs::read_to_string(w.dir.join("key.pub")).unwrap();
    let signers = w.dir.join("signers");
    std::fs::write(&signers, format!("test@example.invalid {line}")).unwrap();
    for (name, value) in [
        ("gpg.format", "ssh"),
        ("user.signingkey", key.to_str().unwrap()),
        ("commit.gpgsign", "true"),
    ] {
        w.git(&w.mac("Air"), &["config", name, value]);
    }
    let signers = signers.to_str().unwrap();
    w.git(
        &w.mac("Pro"),
        &["config", "gpg.ssh.allowedSignersFile", signers],
    );
    w
}

#[test]
fn a_newer_signed_commit_leads_out_of_a_rewritten_branch() {
    let w = signed_pair("signed-rewrite");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let old = taken_back(&w, true);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    w.put("Air", "more.txt", "more\n");
    w.git(&air, &["add", "more.txt"]);
    w.git(&air, &["commit", "-qm", "more"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    ok(w.heimr(&pro, "Pro", &["sync"]));
    let now = w.git(&air, &["rev-parse", "HEAD"]);
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), now);
    let target = format!("{old}:refs/heads/main");
    w.git(&air, &["push", "-q", "--force", "origin", &target]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("moved back"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), now);
}

#[test]
fn a_mac_with_a_commit_of_its_own_takes_no_unsigned_commit_either() {
    let w = signed_pair("unsigned-diverged");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.put("Pro", "own.txt", "own\n");
    w.git(&pro, &["add", "own.txt"]);
    w.git(&pro, &["commit", "-qm", "own"]);
    let own = w.git(&pro, &["rev-parse", "HEAD"]);
    w.git(&air, &["config", "commit.gpgsign", "false"]);
    w.put("Air", "foreign.txt", "foreign\n");
    w.git(&air, &["add", "foreign.txt"]);
    w.git(&air, &["commit", "-qm", "foreign"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("not signed by an allowed key"), "{said}");
    assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), own);
    assert!(!pro.join("foreign.txt").exists());
}

#[test]
fn a_controlling_mac_checks_against_its_fleet_key_and_leaves_no_file_behind() {
    let w = signed_pair("control-key");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.git(&pro, &["config", "--unset", "gpg.ssh.allowedSignersFile"]);
    let config = CONFIG.replace("[machine.Pro]\n", "[machine.Pro]\ncontrol = true\n");
    for name in ["Air", "Pro"] {
        w.put(name, "heimr.toml", &config);
    }
    w.git(&air, &["commit", "-qam", "control"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["checkout", "-q", "heimr.toml"]);
    w.git(&pro, &["pull", "-q"]);
    let key = w.dir.join("key.pub");
    ok(w.heimr(
        &pro,
        "Pro",
        &["fleet", "key", "--key", key.to_str().unwrap()],
    ));
    for (note, signed) in [("one.txt", "true"), ("two.txt", "false")] {
        w.git(&air, &["config", "commit.gpgsign", signed]);
        w.put("Air", note, "x\n");
        w.git(&air, &["add", note]);
        w.git(&air, &["commit", "-qm", note]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        let said = text(&w.heimr(&pro, "Pro", &["sync"]));
        assert_eq!(pro.join(note).exists(), signed == "true", "{said}");
    }
    let left: Vec<String> = std::fs::read_dir(w.dir.join("tmp"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("allowed-signers"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

fn heimr_with_brew(w: &World, repo: &Path, args: &[&str]) -> Output {
    use std::os::unix::fs::PermissionsExt;
    let bin = w.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let brew = bin.join("brew");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --repository ] && echo '{}' && exit 0\nexit 1\n",
        w.dir.join("brew").display()
    );
    std::fs::write(&brew, script).unwrap();
    std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut c = Command::new(w.bin());
    c.arg("--repo").arg(repo).args(["--machine", "Pro"]);
    c.arg("--state")
        .arg(w.dir.join("state-Pro.json"))
        .args(args);
    w.env(&mut c);
    c.env("PATH", path).output().unwrap()
}

fn tap_with_other_commits(name: &str, sub: &str) -> (World, PathBuf, String) {
    let config = format!("{CONFIG}\n[tap]\nname = \"me/mac\"\n");
    let w = World::with(name, sub, &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let tap = w.dir.join("brew/Library/Taps/me/homebrew-mac");
    std::fs::create_dir_all(tap.parent().unwrap()).unwrap();
    let place = tap.to_str().unwrap();
    w.git(&w.dir, &["clone", "-q", "remote.git", place]);
    let checked = w.git(&pro, &["rev-parse", "HEAD"]);
    w.put("Air", "other.txt", "other\n");
    w.git(&air, &["add", "other.txt"]);
    w.git(&air, &["commit", "-qm", "other"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&tap, &["pull", "-q"]);
    assert_ne!(w.git(&tap, &["rev-parse", "HEAD"]), checked);
    w.git(&air, &["push", "-q", "--force", "origin", "HEAD~1:main"]);
    (w, tap, checked)
}

#[test]
fn a_tap_that_holds_other_commits_is_set_to_the_checked_copy() {
    let (w, tap, checked) = tap_with_other_commits("tap", "");
    let said = text(&heimr_with_brew(&w, &w.mac("Pro"), &["sync"]));
    assert_eq!(w.git(&tap, &["rev-parse", "HEAD"]), checked, "{said}");
    assert!(!tap.join("other.txt").exists());
    assert!(said.contains("held commits that are not in"), "{said}");
    let again = text(&heimr_with_brew(&w, &w.mac("Pro"), &["sync"]));
    assert!(!again.contains("the tap me/mac"), "{again}");
}

#[test]
fn a_tap_edited_by_hand_is_named_and_not_overwritten() {
    let (w, tap, checked) = tap_with_other_commits("tap-edited", "");
    std::fs::write(tap.join("other.txt"), "by hand\n").unwrap();
    let said = text(&heimr_with_brew(&w, &w.mac("Pro"), &["sync"]));
    assert!(said.contains("edited by hand"), "{said}");
    assert_ne!(w.git(&tap, &["rev-parse", "HEAD"]), checked);
    let kept = std::fs::read_to_string(tap.join("other.txt")).unwrap();
    assert_eq!(kept, "by hand\n");
    w.git(&tap, &["reset", "-q", "--hard", checked.trim()]);
    let own = tap.join("heimr.toml");
    let before = std::fs::read_to_string(&own).unwrap();
    std::fs::write(&own, format!("{before}# by hand\n")).unwrap();
    let said = text(&heimr_with_brew(&w, &w.mac("Pro"), &["sync"]));
    assert!(said.contains("edited by hand"), "{said}");
}

#[test]
fn a_tap_follows_the_top_of_a_repository_with_a_subfolder() {
    let (w, tap, _) = tap_with_other_commits("tap-sub", "mac");
    let pro = w.mac("Pro");
    let said = text(&heimr_with_brew(&w, &pro.join("mac"), &["sync"]));
    let from = w.git(&tap, &["remote", "get-url", "origin"]);
    assert_eq!(
        std::fs::canonicalize(from.trim()).unwrap(),
        std::fs::canonicalize(&pro).unwrap(),
        "{said}"
    );
}

#[test]
fn own_commits_stay_when_the_remote_took_one_back() {
    for replacement in [true, false] {
        let w = World::new(&format!("own-remain-{replacement}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        w.put("Pro", "mine.txt", "0\n");
        taken_back(&w, replacement);
        for n in ["1\n", "2\n"] {
            w.put("Pro", "mine.txt", n);
            w.git(&pro, &["add", "mine.txt"]);
            w.git(&pro, &["commit", "-qm", "mine"]);
        }
        let out = ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
        assert!(out.contains("was removed from origin/main"), "{out}");
        assert!(out.contains("Pushed 2 commits to origin/main"), "{out}");
        w.git(&air, &["pull", "-q"]);
        assert_eq!(w.file("Air", "mine.txt"), "2\n");
        let log = w.git(&air, &["log", "--format=%s"]);
        assert!(!log.contains("a token"), "{log}");
    }
}

#[test]
fn without_a_reflog_every_commit_stays() {
    let w = World::new("no-reflog");
    let pro = w.mac("Pro");
    taken_back(&w, true);
    w.git(&pro, &["fetch", "-q"]);
    std::fs::remove_file(pro.join(".git/logs/refs/remotes/origin/main")).unwrap();
    let out = ok(w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("1 local commit not pushed yet"), "{out}");
    assert_eq!(w.file("Pro", "token.txt"), "secret\n");
}

#[test]
fn the_command_to_unstage_files_outside_works() {
    let w = World::with("unstage", "mac", CONFIG);
    let (top, air) = (w.mac("Air"), w.mac("Air").join("mac"));
    std::fs::write(top.join("my notes.txt"), "mine\n").unwrap();
    w.git(&top, &["add", "my notes.txt"]);
    w.edit("Air", "a = 1\n", "a = 2\n");
    let said = text(&w.heimr(&air, "Air", &["commit"]));
    let shown = said
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("git -C ") && l.contains("restore --staged"))
        .unwrap_or_else(|| panic!("{said}"));
    let mut c = Command::new("/bin/sh");
    c.current_dir(&w.dir).args(["-c", shown]);
    w.env(&mut c);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{shown}: {}", text(&o));
    ok(w.heimr(&air, "Air", &["commit"]));
    assert_eq!(
        w.git(&top, &["status", "--porcelain"]).trim(),
        "?? \"my notes.txt\""
    );
}

fn merge_that_stopped(name: &str, sub: &str) -> World {
    let w = World::with(name, sub, CONFIG);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    for (mac, value) in [("Air", "a = 2"), ("Pro", "a = 3")] {
        let path = w.mac(mac).join(sub).join("heimr.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("a = 1", value)).unwrap();
        std::fs::write(w.mac(mac).join(format!("code-{mac}.txt")), "code\n").unwrap();
        w.git(&w.mac(mac), &["add", "-A"]);
        w.git(&w.mac(mac), &["commit", "-qm", mac]);
    }
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    let mut pull = Command::new("git");
    pull.current_dir(&pro).args(["pull", "-q", "--no-rebase"]);
    w.env(&mut pull);
    assert!(!pull.output().unwrap().status.success());
    let path = pro.join(sub).join("heimr.toml");
    std::fs::write(&path, CONFIG.replace("a = 1", "a = 4")).unwrap();
    w.git(&pro, &["add", "-A"]);
    w
}

#[test]
fn a_merge_keeps_what_the_other_side_changed_outside_the_folder() {
    let w = merge_that_stopped("merge-outside", "mac");
    let pro = w.mac("Pro");
    ok(w.heimr(&pro.join("mac"), "Pro", &["commit"]));
    let files = w.git(&pro, &["ls-tree", "--name-only", "HEAD"]);
    assert!(files.contains("code-Air.txt"), "{files}");
    let parents = w.git(&pro, &["log", "-1", "--format=%P"]);
    assert_eq!(parents.split_whitespace().count(), 2, "{parents}");
}

#[test]
fn a_refused_commit_leaves_the_merge_and_the_index_as_they_were() {
    let w = merge_that_stopped("merge-refused", "");
    let pro = w.mac("Pro");
    std::fs::write(pro.join(".gitignore"), "*.secret\n").unwrap();
    std::fs::create_dir_all(pro.join("files/home")).unwrap();
    std::fs::write(pro.join("files/home/x.secret"), "x\n").unwrap();
    std::fs::write(pro.join("staged.txt"), "one\n").unwrap();
    w.git(&pro, &["add", "staged.txt"]);
    std::fs::write(pro.join("staged.txt"), "two\n").unwrap();
    let before = w.git(&pro, &["write-tree"]);
    let o = w.heimr(&pro, "Pro", &["commit"]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("x.secret"), "{}", text(&o));
    assert_eq!(w.git(&pro, &["write-tree"]), before);
    assert!(pro.join(".git/MERGE_HEAD").exists());
}

#[test]
fn folders_of_a_removed_mac_leave_the_repository_with_an_own_files_folder() {
    let config = CONFIG.replace("files = false", "files = true");
    let config = format!("{config}\n[files]\ndir = \"dotfiles\"\n\n[machine.Old]\n");
    let w = World::with("old-folder", "", &config);
    let air = w.mac("Air");
    std::fs::create_dir_all(air.join("machines/Old")).unwrap();
    std::fs::write(air.join("machines/Old/.rc"), "x\n").unwrap();
    w.git(&air, &["add", "-A"]);
    w.git(&air, &["commit", "-qm", "old"]);
    std::fs::remove_dir_all(air.join("machines")).unwrap();
    w.edit("Air", "\n[machine.Old]\n", "");
    ok(w.heimr(&air, "Air", &["commit"]));
    let left = w.git(&air, &["ls-files", "machines"]);
    assert_eq!(left, "");
}

#[test]
fn a_submodule_named_above_the_folder_can_be_committed() {
    let w = World::with("submodule", "mac", CONFIG);
    let air = w.mac("Air");
    let module = air.join("mac/files/home/plugin");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("x"), "x\n").unwrap();
    w.git(&module, &["init", "-q"]);
    w.git(&module, &["add", "x"]);
    w.git(&module, &["commit", "-qm", "x"]);
    std::fs::write(
        air.join(".gitmodules"),
        "[submodule \"plugin\"]\n\tpath = mac/files/home/plugin\n\turl = ../plugin\n",
    )
    .unwrap();
    w.git(&air, &["add", ".gitmodules"]);
    w.git(&air, &["commit", "-qm", "modules"]);
    ok(w.heimr(&air.join("mac"), "Air", &["commit"]));
    let listed = w.git(&air, &["ls-tree", "-r", "HEAD", "mac/files"]);
    assert!(listed.starts_with("160000 "), "{listed}");
}

#[test]
fn a_push_goes_where_the_branch_follows_whatever_git_would_pick() {
    let w = World::new("push-target");
    let air = w.mac("Air");
    w.git(&w.dir, &["init", "--quiet", "--bare", "fork.git"]);
    let fork = w.dir.join("fork.git").to_string_lossy().into_owned();
    w.git(&air, &["remote", "add", "fork", &fork]);
    w.git(&air, &["config", "remote.pushDefault", "fork"]);
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    assert!(w.remote_config().contains("a = 2"));
    let refs = w.git(&w.dir.join("fork.git"), &["for-each-ref"]);
    assert_eq!(refs, "");
    w.git(&air, &["config", "--unset", "remote.pushDefault"]);
    w.git(&air, &["config", "push.default", "current"]);
    w.git(&air, &["branch", "-m", "mine"]);
    w.edit("Air", "a = 2\n", "a = 3\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    assert!(w.remote_config().contains("a = 3"));
    let refs = w.git(&w.dir.join("remote.git"), &["branch"]);
    assert_eq!(refs.trim(), "* main");
}

#[test]
fn a_rebase_keeps_message_lines_that_start_with_a_hash() {
    let w = World::new("hash-message");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    ok(w.heimr(&air, "Air", &["add", "ripgrep", "--type", "formula"]));
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    ok(w.heimr(&pro, "Pro", &["add", "fzf", "--type", "formula"]));
    ok(w.heimr(&pro, "Pro", &["commit", "-m", "#12 fzf"]));
    ok(w.heimr(&pro, "Pro", &["add", "tree", "--type", "formula"]));
    ok(w.heimr(
        &pro,
        "Pro",
        &["commit", "-m", "Add tree\n\n#13 asked for it"],
    ));
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let log = w.git(&pro, &["log", "-2", "--format=%B%x00"]);
    let messages: Vec<&str> = log
        .split('\0')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .collect();
    assert_eq!(messages, ["Add tree\n\n#13 asked for it", "#12 fzf"]);
}

#[test]
fn files_heimr_does_not_manage_are_left_to_git() {
    let w = World::new("dirty-foreign");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    std::fs::write(w.mac("seed").join("README.md"), "a\n").unwrap();
    w.git(&w.mac("seed"), &["add", "README.md"]);
    w.git(&w.mac("seed"), &["commit", "-qm", "readme"]);
    w.git(&w.mac("seed"), &["push", "-q", "origin", "HEAD"]);
    for mac in [&air, &pro] {
        w.git(mac, &["pull", "-q"]);
    }
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.edit("Pro", "a = 1\n", "a = 1\nc = 1\n");
    w.put("Pro", "README.md", "b\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("uncommitted changes in README.md"), "{out}");
    assert!(out.contains("commit or stash them with git"), "{out}");
    w.edit("Pro", "c = 1\n", "c = 2\n");
    let out = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(out.contains("commit or stash README.md with git"), "{out}");
}

#[test]
fn a_managed_file_with_a_space_in_its_path_is_left_to_heimr_commit() {
    let w = World::new("dirty-space");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let rel = "files/home/Library/Application Support/x/c \"d\".conf";
    std::fs::create_dir_all(pro.join(rel).parent().unwrap()).unwrap();
    w.put("Pro", rel, "a\n");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    w.edit("Air", "a = 1\n", "a = 1\nb = 1\n");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    w.put("Pro", rel, "b\n");
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains(&format!("changes in {rel};")), "{said}");
    assert!(said.contains("commit them with"), "{said}");
    assert!(!said.contains("does not take"), "{said}");
    ok(w.heimr(&pro, "Pro", &["commit"]));
    ok(w.heimr(&pro, "Pro", &["sync"]));
}

#[test]
fn a_branch_that_is_gone_from_the_server_is_named_with_the_way_out() {
    let w = World::new("branch-gone");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&air, "Air", &["commit"]));
    w.git(&air, &["push", "-q", "origin", "HEAD:trunk"]);
    let remote = w.dir.join("remote.git");
    w.git(&remote, &["update-ref", "-d", "refs/heads/main"]);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(
        said.contains("the branch main is no longer on origin"),
        "{said}"
    );
    let shown: Vec<&str> = said
        .split('`')
        .filter(|c| c.starts_with("git -C "))
        .collect();
    assert_eq!(shown.len(), 3, "{said}");
    for command in shown {
        let joined = command.replace("\n  ", " ").replace("<new name>", "trunk");
        let mut c = Command::new("/bin/sh");
        c.current_dir(&w.dir).args(["-c", &joined]);
        w.env(&mut c);
        let o = c.output().unwrap();
        assert!(o.status.success(), "{joined}: {}", text(&o));
    }
    ok(w.heimr(&pro, "Pro", &["sync"]));
    assert!(w.file("Pro", "heimr.toml").contains("a = 2"));
}

fn reached_only_with_the_agent_key(w: &World) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = w.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ssh = "#!/bin/sh\ncase \" $* \" in *\"/agent key \"*) ;; *) echo 'git@git.example: Permission denied (publickey).' >&2; exit 255 ;; esac\nfor last; do :; done\nexec /bin/sh -c \"$last\"\n";
    std::fs::write(bin.join("ssh"), ssh).unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let key = w.dir.join("agent key");
    let policy = serde_json::json!({ "git_key": key });
    std::fs::write(w.dir.join("agent-Pro.json"), policy.to_string()).unwrap();
    let url = format!("ssh://git@git.example{}/remote.git", w.dir.display());
    w.git(&w.mac("Pro"), &["remote", "set-url", "origin", &url]);
    bin
}

#[test]
fn the_way_out_of_a_gone_branch_works_with_the_key_of_the_agent_alone() {
    for renamed in [true, false] {
        let w = World::new(&format!("branch-gone-key-{renamed}"));
        let pro = w.mac("Pro");
        let bin = reached_only_with_the_agent_key(&w);
        let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display());
        let run = |c: &mut Command| {
            w.env(c);
            c.env("PATH", &path).env_remove("GIT_SSH_COMMAND");
            c.output().unwrap()
        };
        let sync = || at_home(&w, "Pro", &["sync", "--no-status"]);
        assert!(sync().contains("Up to date"), "{}", sync());
        let remote = w.dir.join("remote.git");
        w.git(&remote, &["branch", "-m", "main", "trunk"]);
        let said = sync();
        let commands: Vec<&str> = said.split('`').filter(|c| c.contains("git -C ")).collect();
        assert_eq!(commands.len(), 3, "{said}");
        let chosen = if renamed {
            &commands[..2]
        } else {
            &commands[2..]
        };
        for command in chosen {
            let command = command.replace("<new name>", "trunk");
            let o = run(Command::new("/bin/sh").args(["-c", &command]));
            assert!(o.status.success(), "{command}: {}", text(&o));
        }
        let said = sync();
        assert!(said.contains("Up to date with"), "{said}");
        let up = w.git(&pro, &["rev-parse", "--abbrev-ref", "@{u}"]);
        let wanted = if renamed {
            "origin/trunk"
        } else {
            "origin/main"
        };
        assert_eq!(up.trim(), wanted);
    }
}

#[test]
fn a_host_that_does_not_answer_is_asked_once() {
    for (at, (answer, calls)) in [
        (
            "connect to host git.example port 22: Operation timed out",
            1,
        ),
        (
            "Could not resolve hostname git.example: nodename nor servname provided, or not known",
            1,
        ),
        ("connect to host git.example port 22: No route to host", 1),
        ("connect to host git.example port 22: Connection refused", 1),
        ("git@git.example: Permission denied (publickey).", 2),
        ("Host key verification failed.", 2),
        (
            "Control socket connect(/tmp/cm-git): Connection refused\ngit@git.example: Permission denied (publickey).",
            2,
        ),
        (
            "Control socket connect(/tmp/cm-git): Connection refused\nHost key verification failed.",
            2,
        ),
        (
            "connect to host git-a.example port 22: Connection refused\ngit@git.example: Permission denied (publickey).",
            2,
        ),
        (
            "Control socket connect(/tmp/cm-git): Connection refused\nssh: connect to host git.example port 22: Operation timed out",
            1,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let w = World::new(&format!("asked-once-{at}"));
        reached_only_with_the_agent_key(&w);
        let log = w.dir.join("calls");
        let ssh = format!(
            "#!/bin/sh\necho call >> '{}'\necho 'ssh: {answer}' >&2\nexit 255\n",
            log.display()
        );
        let path = with_program(&w, "ssh", &ssh);
        let said = sync_with(&w, true, &path);
        assert!(answer.lines().all(|line| said.contains(line)), "{said}");
        let made = std::fs::read_to_string(&log).unwrap().lines().count();
        assert_eq!(made, calls, "{answer}: {said}");
    }
}

#[test]
fn the_agent_run_by_hand_fetches_with_its_own_key() {
    let w = World::new("agent-by-hand-key");
    reached_only_with_the_agent_key(&w);
    w.edit("Air", "a = 1\n", "a = 2\n");
    ok(w.heimr(&w.mac("Air"), "Air", &["commit", "--push"]));
    let said = at_home(&w, "Pro", &["agent", "run", "--no-apply"]);
    assert!(!said.contains("git fetch failed"), "{said}");
    assert!(w.file("Pro", "heimr.toml").contains("a = 2"), "{said}");
}

#[test]
fn the_way_out_of_a_gone_branch_leaves_out_the_key_of_the_agent_when_it_is_not_needed() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("branch-gone-own-key");
    let bin = reached_only_with_the_agent_key(&w);
    let ssh = "#!/bin/sh\nfor last; do :; done\ncase \" $* \" in *\"/agent key \"*git-receive-pack*) echo 'The key you are authenticating with has been marked as read only.' >&2; exit 1 ;; esac\nexec /bin/sh -c \"$last\"\n";
    std::fs::write(bin.join("ssh"), ssh).unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let remote = w.dir.join("remote.git");
    w.git(&remote, &["branch", "-m", "main", "trunk"]);
    let said = at_home(&w, "Pro", &["sync", "--no-status"]);
    assert!(said.contains("the branch main is no longer on"), "{said}");
    assert!(!said.contains("GIT_SSH_COMMAND"), "{said}");
    let push = said
        .split('`')
        .find(|c| c.contains(" push "))
        .unwrap_or_else(|| panic!("{said}"));
    let mut c = Command::new("/bin/sh");
    c.args(["-c", push]);
    w.env(&mut c);
    c.env(
        "PATH",
        format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
    );
    c.env_remove("GIT_SSH_COMMAND");
    let o = c.output().unwrap();
    assert!(o.status.success(), "{push}: {}", text(&o));
    let said = at_home(&w, "Pro", &["sync", "--no-status"]);
    assert!(said.contains("Up to date with"), "{said}");
}

#[test]
fn a_gone_branch_shows_no_commands_that_belong_to_different_cases() {
    let w = World::new("branch-gone-push");
    let pro = w.mac("Pro");
    let remote = w.dir.join("remote.git");
    w.git(&remote, &["branch", "-m", "main", "trunk"]);
    w.edit("Pro", "a = 1\n", "a = 2\n");
    let o = w.heimr(&pro, "Pro", &["commit", "--push"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    assert!(said.contains("branch -u origin/<new name>"), "{said}");
    let block: Vec<&str> = said.lines().filter(|l| l.starts_with("    git ")).collect();
    assert!(block.is_empty(), "{said}");
}

#[test]
fn a_sync_before_the_first_commit_says_what_is_missing() {
    let w = World::new("unborn");
    let new = w.dir.join("New");
    w.git(&w.dir, &["init", "--quiet", "New"]);
    std::fs::write(new.join("heimr.toml"), CONFIG).unwrap();
    let url = w.dir.join("remote.git").to_string_lossy().into_owned();
    w.git(&new, &["remote", "add", "origin", &url]);
    w.git(&new, &["fetch", "-q"]);
    w.git(&new, &["config", "branch.main.remote", "origin"]);
    w.git(&new, &["config", "branch.main.merge", "refs/heads/main"]);
    let out = text(&w.heimr(&new, "Air", &["sync"]));
    assert!(out.contains("nothing is committed here yet"), "{out}");
    assert!(!out.contains("ambiguous argument"), "{out}");
    ok(w.heimr(&new, "Air", &["commit"]));
    ok(w.heimr(&new, "Air", &["sync"]));
}

fn with_hook(w: &World, repo: &Path) {
    let bin = w.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\nexport HEIMR_MACHINE=Air HEIMR_STATE='{}'\nexec '{}' \"$@\"\n",
        w.dir.join("state-hook.json").display(),
        w.bin().display()
    );
    let file = bin.join("heimr");
    std::fs::write(&file, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    ok(w.heimr(repo, "Air", &["hook", "install"]));
}

fn git_hooked(w: &World, cwd: &Path, args: &[&str]) -> Output {
    let mut c = Command::new("git");
    c.current_dir(cwd).args(args);
    w.env(&mut c);
    let path = std::env::var("PATH").unwrap_or_default();
    c.env("PATH", format!("{}:{path}", w.dir.join("bin").display()));
    c.output().unwrap()
}

#[test]
fn the_hook_checks_a_linked_worktree_with_the_config_in_a_subfolder() {
    let w = World::with("hook-worktree", "mac", CONFIG);
    let air = w.mac("Air");
    with_hook(&w, &air.join("mac"));
    let side = w.dir.join("side");
    w.git(
        &air,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    for top in [&air, &side] {
        let file = top.join("mac/heimr.toml");
        let good = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{good}broken = [\n")).unwrap();
        w.git(top, &["add", "mac/heimr.toml"]);
        std::fs::write(&file, &good).unwrap();
        let o = git_hooked(&w, top, &["commit", "-qm", "broken"]);
        assert!(!o.status.success(), "{}", text(&o));
        assert!(text(&o).contains("staged heimr.toml"), "{}", text(&o));
        std::fs::write(&file, good.replace("a = 1", "a = 2")).unwrap();
        let o = git_hooked(&w, top, &["commit", "-qm", "good", "mac/heimr.toml"]);
        assert!(o.status.success(), "{}", text(&o));
    }
}

#[test]
fn the_hook_lets_a_branch_without_heimr_toml_commit() {
    let w = World::new("hook-branch");
    let air = w.mac("Air");
    with_hook(&w, &air);
    w.git(&air, &["checkout", "-q", "--orphan", "pages"]);
    w.git(&air, &["rm", "-rfq", "."]);
    std::fs::write(air.join("index.html"), "x\n").unwrap();
    w.git(&air, &["add", "index.html"]);
    let o = git_hooked(&w, &air, &["commit", "-qm", "page"]);
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn signatures_in_the_log_stay_out_of_a_combined_commit_message() {
    let w = World::new("signed-log");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.edit("Air", "a = 1", "a = 2");
    ok(w.heimr(&air, "Air", &["commit", "--push"]));
    let key = w.dir.join("sign");
    let made = Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    let key = format!("{}.pub", key.display());
    for (name, value) in [
        ("gpg.format", "ssh"),
        ("gpg.ssh.program", "/usr/bin/ssh-keygen"),
        ("user.signingkey", key.as_str()),
        ("log.showSignature", "true"),
    ] {
        w.git(&pro, &["config", name, value]);
    }
    w.edit("Pro", "a = 1", "a = 3");
    w.git(&pro, &["commit", "-q", "-S", "-am", "first"]);
    w.edit("Pro", "a = 3", "a = 2\nb = 1");
    w.git(&pro, &["commit", "-q", "-S", "-am", "second"]);
    ok(w.heimr(&pro, "Pro", &["sync"]));
    let said = w.git(&pro, &["log", "-1", "--no-show-signature", "--format=%B"]);
    assert_eq!(said.trim(), "heimr: combined first; second");
}

fn dotfile_pair(name: &str) -> World {
    let config = CONFIG.replace("files = false\n", "");
    let w = World::with(name, "", &config);
    let air = w.mac("Air");
    let home = air.join("files/home");
    std::fs::create_dir_all(&home).unwrap();
    let lines: String = (0..20).map(|n| format!("export V{n}={n}\n")).collect();
    std::fs::write(home.join(".zshrc"), lines).unwrap();
    w.git(&air, &["add", "-A"]);
    w.git(&air, &["commit", "-qm", "dotfile"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&w.mac("Pro"), &["pull", "-q"]);
    let own = air.join("files/machines/Air");
    std::fs::create_dir_all(&own).unwrap();
    w.git(
        &air,
        &["mv", "files/home/.zshrc", "files/machines/Air/.zshrc"],
    );
    w.git(&air, &["commit", "-qm", "move"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w
}

#[test]
fn an_edit_never_follows_a_dotfile_into_the_layer_of_another_mac() {
    let w = dotfile_pair("moved-dotfile");
    let pro = w.mac("Pro");
    let shared = pro.join("files/home/.zshrc");
    let edited = std::fs::read_to_string(&shared).unwrap() + "export FROM_PRO=1\n";
    std::fs::write(&shared, &edited).unwrap();
    w.git(&pro, &["commit", "-qam", "pro"]);
    let before = w.git(&pro, &["log", "--format=%H"]);
    let (config, trace) = (w.dir.join("gitconfig"), w.dir.join("trace"));
    let (config, target) = (config.to_str().unwrap(), trace.to_str().unwrap());
    let traced = ["config", "--file", config, "trace2.normalTarget", target];
    w.git(&pro, &traced);
    let o = w.heimr(&pro, "Pro", &["sync"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let ran = std::fs::read_to_string(&trace).unwrap();
    assert!(ran.contains(" rebase -s recursive "), "{ran}");
    let said = text(&o).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("files/home/.zshrc was edited here and on origin/main"),
        "{said}"
    );
    assert_eq!(before, w.git(&pro, &["log", "--format=%H"]));
    let hint = "-c merge.renames=false rebase -s recursive";
    assert!(said.contains(hint), "{said}");
    let mut c = Command::new("git");
    c.arg("-C").arg(&pro).args(hint.split(' '));
    w.env(&mut c);
    assert!(!c.output().unwrap().status.success());
    let open = w.git(&pro, &["diff", "--name-only", "--diff-filter=U"]);
    assert_eq!(open.trim(), "files/home/.zshrc");
}

fn quoted_command(said: &str, end: &str) -> Option<String> {
    let found = said.split('`').skip(1).step_by(2);
    let mut found = found.filter(|c| c.starts_with("git -C ") && c.ends_with(end));
    found.next().map(String::from)
}

fn by_the_shell(w: &World, command: &str) -> Output {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", command]).env("GIT_EDITOR", "true");
    w.env(&mut c);
    c.output().unwrap()
}

#[test]
fn combining_by_hand_stays_safe_after_the_first_conflict() {
    let config = CONFIG.replace("files = false\n", "");
    let w = World::with("by-hand", "", &config);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let lines = |of: &str| -> String { (0..40).map(|n| format!("{of} {n}\n")).collect() };
    std::fs::create_dir_all(air.join("files/home")).unwrap();
    w.put("Air", "files/home/.zshrc", &lines("z"));
    w.put("Air", "files/home/.vimrc", &lines("v"));
    w.git(&air, &["add", "-A"]);
    w.git(&air, &["commit", "-qm", "dotfiles"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["pull", "-q"]);
    let zshrc = |by: &str| lines("z").replace("z 3\n", &format!("z 3 {by}\n"));
    w.put("Pro", "files/home/.zshrc", &zshrc("pro"));
    w.git(&pro, &["commit", "-qam", "edit"]);
    std::fs::create_dir_all(pro.join("files/machines/Pro")).unwrap();
    let (shared, own) = ("files/home/.vimrc", "files/machines/Pro/.vimrc");
    w.git(&pro, &["mv", shared, own]);
    w.git(&pro, &["commit", "-qm", "move"]);
    w.put("Air", "files/home/.zshrc", &zshrc("air"));
    let edited = lines("v").replace("v 20\n", "v 20 air\n");
    w.put("Air", shared, &edited);
    w.git(&air, &["commit", "-qam", "both"]);
    w.git(&air, &["push", "-q", "origin", "HEAD"]);

    let said = text(&w.heimr(&pro, "Pro", &["sync"]));
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let start = quoted_command(&said, "rebase -s recursive").expect(&said);
    assert!(!by_the_shell(&w, &start).status.success());
    w.put("Pro", "files/home/.zshrc", &zshrc("both"));
    let stopped = text(&w.heimr(&pro, "Pro", &["commit"]));
    let stopped = stopped.split_whitespace().collect::<Vec<_>>().join(" ");
    w.git(&pro, &["add", "files/home/.zshrc"]);
    let staged = text(&w.heimr(&pro, "Pro", &["commit"]));
    let staged = staged.split_whitespace().collect::<Vec<_>>().join(" ");
    let go_on = quoted_command(&said, "rebase --continue").expect(&said);
    for other in [&stopped, &staged] {
        let named = quoted_command(other, "rebase --continue").expect(other);
        assert!(named.contains("-c merge.renames=false"), "{other}");
    }
    let o = by_the_shell(&w, &go_on);
    assert!(!o.status.success(), "{}", text(&o));
    let open = w.git(&pro, &["diff", "--name-only", "--diff-filter=U"]);
    assert_eq!(open.trim(), shared);
    let kept = std::fs::read_to_string(pro.join(own)).unwrap();
    assert!(!kept.contains("air"), "{kept}");
}

const GIT_NOTE: &str = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> main\n";

fn open_merge(name: &str, sub: &str) -> (World, PathBuf) {
    let config = CONFIG.replace("files = false\n", "");
    let w = World::with(name, sub, &config);
    let (air, pro) = (w.mac("Air").join(sub), w.mac("Pro").join(sub));
    let write = |repo: &Path, shell: &str| {
        let home = repo.join("files/home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".zshrc"), shell).unwrap();
        std::fs::write(home.join("git-notes"), GIT_NOTE).unwrap();
        w.git(repo, &["add", "-A"]);
        w.git(repo, &["commit", "-qm", "dotfiles"]);
    };
    write(&air, "export EDITOR=vi\n");
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    w.git(&pro, &["pull", "-q"]);
    write(&air, "export EDITOR=hx\n");
    w.git(&air, &["push", "-q", "origin", "HEAD"]);
    write(&pro, "export EDITOR=nano\n");
    let mut c = Command::new("git");
    c.arg("-C").arg(&pro).args(["pull", "-q", "--no-rebase"]);
    w.env(&mut c);
    assert!(!c.output().unwrap().status.success());
    let marked = std::fs::read_to_string(pro.join("files/home/.zshrc")).unwrap();
    assert!(marked.contains("<<<<<<<"), "{marked}");
    (w, pro)
}

fn apply_leaves_out_what_git_could_not_merge(name: &str, sub: &str) {
    let (w, pro) = open_merge(name, sub);
    let shell = w.dir.join("home/.zshrc");
    std::fs::write(&shell, "export EDITOR=vi\n").unwrap();
    let o = w.heimr(&pro, "Pro", &["apply", "files", "--all", "--yes"]);
    let said = text(&o);
    assert_eq!(o.status.code(), Some(1), "{said}");
    let here = std::fs::read_to_string(&shell).unwrap();
    assert_eq!(here, "export EDITOR=vi\n", "{said}");
    assert!(
        said.contains("Git could not merge a file in the repository"),
        "{said}"
    );
    let note = std::fs::read_to_string(w.dir.join("home/git-notes")).unwrap();
    assert_eq!(note, GIT_NOTE);
    std::fs::write(pro.join("files/home/.zshrc"), "export EDITOR=hx\n").unwrap();
    w.git(&pro, &["add", "files/home/.zshrc"]);
    ok(w.heimr(&pro, "Pro", &["apply", "files", "--all", "--yes"]));
    let here = std::fs::read_to_string(&shell).unwrap();
    assert_eq!(here, "export EDITOR=hx\n");
}

#[test]
fn apply_leaves_out_a_dotfile_git_could_not_merge_until_it_is_settled() {
    apply_leaves_out_what_git_could_not_merge("unmerged-apply", "");
}

#[test]
fn an_unmerged_dotfile_is_found_with_heimr_toml_in_a_folder_below() {
    apply_leaves_out_what_git_could_not_merge("unmerged-below", "Mäcs");
}

fn module_version(w: &World, module: &Path, text: &str) {
    std::fs::write(module.join("rc/env"), text).unwrap();
    w.git(module, &["add", "-A"]);
    w.git(module, &["commit", "-qm", "env"]);
}

fn open_merge_in_a_submodule(name: &str, place: &str) -> (World, PathBuf) {
    let config = CONFIG.replace("files = false\n", "");
    let w = World::with(name, "", &config);
    let air = w.mac("Air");
    let module = air.join(place);
    std::fs::create_dir_all(module.join("rc")).unwrap();
    w.git(&module, &["init", "-q"]);
    module_version(&w, &module, "vi\n");
    w.git(&module, &["checkout", "-qb", "other"]);
    module_version(&w, &module, "hx\n");
    w.git(&module, &["checkout", "-q", "main"]);
    module_version(&w, &module, "nano\n");
    let modules = format!("[submodule \"zsh\"]\n\tpath = {place}\n\turl = ../zsh\n");
    std::fs::write(air.join(".gitmodules"), modules).unwrap();
    w.git(&air, &["add", ".gitmodules", place]);
    w.git(&air, &["commit", "-qm", "module"]);
    let mut c = Command::new("git");
    c.arg("-C").arg(&module).args(["merge", "-q", "other"]);
    w.env(&mut c);
    assert!(!c.output().unwrap().status.success());
    (w, air)
}

fn apply_waits_for_the_submodule(w: &World, air: &Path, place: &str, dotfile: &str) {
    let here = w.dir.join("home").join(dotfile);
    let o = w.heimr(air, "Air", &["apply", "files", "--all", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("Git could not merge"), "{}", text(&o));
    assert!(!here.exists(), "{}", text(&o));
    module_version(w, &air.join(place), "hx\n");
    ok(w.heimr(air, "Air", &["apply", "files", "--all", "--yes"]));
    assert_eq!(std::fs::read_to_string(here).unwrap(), "hx\n");
}

#[test]
fn apply_leaves_out_a_dotfile_with_an_open_merge_in_a_submodule() {
    for (n, (place, dotfile)) in [("files/home", "rc/env"), ("files/home/.zsh", ".zsh/rc/env")]
        .into_iter()
        .enumerate()
    {
        let (w, air) = open_merge_in_a_submodule(&format!("unmerged-module{n}"), place);
        apply_waits_for_the_submodule(&w, &air, place, dotfile);
    }
}

#[test]
fn apply_leaves_out_a_dotfile_that_links_to_an_open_merge_in_a_submodule() {
    let place = "vendor/dots";
    let (w, air) = open_merge_in_a_submodule("unmerged-link", place);
    std::fs::create_dir_all(air.join("files/home")).unwrap();
    let target = Path::new("../../vendor/dots/rc/env");
    std::os::unix::fs::symlink(target, air.join("files/home/.env")).unwrap();
    apply_waits_for_the_submodule(&w, &air, place, ".env");
}

#[test]
fn an_unmerged_dotfile_is_left_out_of_status_diff_and_capture() {
    let (w, pro) = open_merge("unmerged-status", "");
    std::fs::write(w.dir.join("home/.zshrc"), "export EDITOR=vi\n").unwrap();
    let status = ok(w.heimr(&pro, "Pro", &["status", "files"]));
    let row = status.lines().find(|l| l.contains("~/.zshrc")).unwrap();
    assert!(row.contains("unreadable"), "{status}");
    assert!(
        row.contains("Git could not merge files/home/.zshrc"),
        "{status}"
    );
    let row = status.lines().find(|l| l.contains("git-notes")).unwrap();
    assert!(row.contains("new"), "{status}");
    let diff = ok(w.heimr(&pro, "Pro", &["diff", "files", "~/.zshrc"]));
    assert!(diff.contains("Git could not merge the file"), "{diff}");
    let marked = std::fs::read_to_string(pro.join("files/home/.zshrc")).unwrap();
    let args = ["capture", "files", "~/.zshrc", "--yes"];
    let o = w.heimr(&pro, "Pro", &args);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let added = w.dir.join("home/.zshrc");
    let o = w.heimr(&pro, "Pro", &["files", "add", added.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("Git could not merge it"), "{}", text(&o));
    let now = std::fs::read_to_string(pro.join("files/home/.zshrc")).unwrap();
    assert_eq!(now, marked);
}

#[test]
fn a_new_dotfile_stays_in_a_folder_that_another_mac_emptied() {
    let w = dotfile_pair("emptied-folder");
    let pro = w.mac("Pro");
    std::fs::write(pro.join("files/home/.vimrc"), "set number\n").unwrap();
    w.git(&pro, &["add", "files/home/.vimrc"]);
    w.git(&pro, &["commit", "-qm", "pro"]);
    ok(w.heimr(&pro, "Pro", &["commit", "--push"]));
    let files = w.git(
        &w.dir.join("remote.git"),
        &["ls-tree", "-r", "--name-only", "main"],
    );
    assert!(files.contains("files/home/.vimrc\n"), "{files}");
    assert!(files.contains("files/machines/Air/.zshrc\n"), "{files}");
    assert!(!files.contains("files/machines/Air/.vimrc"), "{files}");
}

#[test]
fn the_agent_leaves_open_edits_alone_and_runs_no_hook_of_the_repository() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("agent-plain-git");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    w.git(&pro, &["config", "merge.autoStash", "true"]);
    w.git(&pro, &["config", "core.hooksPath", "hooks"]);
    let ran = w.dir.join("hook-ran");
    let hook = format!("#!/bin/bash\ntouch '{}'\n", ran.display());
    std::fs::create_dir_all(air.join("hooks")).unwrap();
    for name in ["post-merge", "pre-push", "reference-transaction"] {
        w.put("Air", &format!("hooks/{name}"), &hook);
        let at = air.join("hooks").join(name);
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    w.git(&air, &["add", "hooks"]);
    w.git(&air, &["commit", "-qm", "hooks"]);
    w.git(&air, &["push", "-q"]);
    w.heimr(&pro, "Pro", &["agent", "run", "--no-apply"]);
    assert!(pro.join("hooks/post-merge").exists());
    assert!(!ran.exists());
    w.edit("Air", "a = 1\n", "a = 2\n");
    w.git(&air, &["commit", "-qam", "two"]);
    w.git(&air, &["push", "-q"]);
    w.edit("Pro", "a = 1\n", "a = 3\n");
    let before = w.file("Pro", "heimr.toml");
    w.heimr(&pro, "Pro", &["agent", "run", "--no-apply"]);
    assert_eq!(before, w.file("Pro", "heimr.toml"));
    assert!(!ran.exists());
    let plain = ["-c", "core.hooksPath=/dev/null", "stash", "list"];
    assert!(w.git(&pro, &plain).is_empty());
}

#[test]
fn heimr_toml_may_link_to_another_folder_of_the_same_repository() {
    let w = World::with("linked-inside", "mac", CONFIG);
    let top = w.mac("Air");
    let mac = top.join("mac");
    let own = mac.join("heimr.toml");
    std::fs::create_dir_all(top.join("shared")).unwrap();
    for there in ["shared/h.toml", ".git/h.toml"] {
        std::fs::write(top.join(there), CONFIG).unwrap();
    }
    std::fs::write(w.dir.join("h.toml"), CONFIG).unwrap();
    let link = |to: &str| {
        std::fs::remove_file(&own).unwrap();
        std::os::unix::fs::symlink(to, &own).unwrap();
        let o = w.heimr(&mac, "Air", &["status"]);
        let said = text(&o);
        let refused = said.contains("leads out of the repository");
        assert_eq!(refused, o.status.code() == Some(1), "{to}: {said}");
        refused
    };
    assert!(!link("../shared/h.toml"));
    assert!(link("../.git/h.toml"));
    assert!(link("../../h.toml"));
    std::fs::rename(top.join(".git"), top.join("no-git")).unwrap();
    assert!(link("../shared/h.toml"));
}

#[test]
fn looking_for_requests_runs_no_hook_of_the_repository() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("poll-hooks");
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let ran = w.dir.join("hook-ran");
    let script = |path: &Path, text: String| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let hook = format!("#!/bin/bash\ntouch '{}'\n", ran.display());
    script(&pro.join("hooks/reference-transaction"), hook);
    w.git(&air, &["push", "-q", "origin", "HEAD:refs/heads/requests"]);
    w.git(&pro, &["config", "core.hooksPath", "hooks"]);
    let grant = r#"{"mode":"settings","keys":["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ1mvlnI8ZKLzBZDzLZDcXSi1iFCOfYQYQdGqXnH4WPp probe"],"areas":[],"until":null,"poll":60,"granted":1}"#;
    std::fs::write(w.dir.join("remote-Pro.json"), grant).unwrap();
    script(&w.dir.join("bin/launchctl"), "#!/bin/bash\n".into());
    let path = format!("{}:/usr/bin:/bin", w.dir.join("bin").display());
    let mut c = Command::new(w.bin());
    c.arg("--repo").arg(&pro).args(["--machine", "Pro"]);
    c.arg("--state").arg(w.dir.join("state-Pro.json"));
    c.args(["agent", "poll"]);
    w.env(&mut c);
    let said = ok(c.env("PATH", path).output().unwrap());
    let plain = [
        "-c",
        "core.hooksPath=/dev/null",
        "for-each-ref",
        "refs/heimr",
    ];
    assert!(!w.git(&pro, &plain).is_empty(), "{said}");
    assert!(!ran.exists(), "{said}");
}

#[test]
fn a_commit_that_links_heimr_toml_is_refused_on_either_side() {
    for sub in ["", "mac"] {
        let w = World::with(&format!("linked-{sub}"), sub, CONFIG);
        std::fs::write(w.dir.join("outside.toml"), CONFIG).unwrap();
        let (air, pro) = (w.mac("Air").join(sub), w.mac("Pro").join(sub));
        let link = |mac: &Path| {
            std::fs::remove_file(mac.join("heimr.toml")).unwrap();
            std::os::unix::fs::symlink(w.dir.join("outside.toml"), mac.join("heimr.toml")).unwrap();
            w.git(mac, &["commit", "-qam", "link"]);
        };
        let refused = |mac: &Path, name: &str, why: &str| {
            let head = w.git(mac, &["rev-parse", "HEAD"]);
            let o = w.heimr(mac, name, &["sync"]);
            let said = text(&o);
            assert!(!o.status.success(), "{said}");
            assert!(said.contains(why), "{said}");
            assert_eq!(w.git(mac, &["rev-parse", "HEAD"]), head, "{said}");
            assert!(!w.git(mac, &["status"]).contains("rebas"), "{said}");
        };
        link(&pro);
        std::fs::write(air.join("note.txt"), "x\n").unwrap();
        w.git(&air, &["add", "note.txt"]);
        w.git(&air, &["commit", "-qm", "note"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        refused(&pro, "Pro", "leads out of the repository");
        w.git(&pro, &["reset", "-q", "--hard", "HEAD~1"]);
        link(&air);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        refused(&pro, "Pro", "it is a symbolic link");
        std::fs::write(pro.join("mine.txt"), "x\n").unwrap();
        w.git(&pro, &["add", "mine.txt"]);
        w.git(&pro, &["commit", "-qm", "mine"]);
        refused(&pro, "Pro", "it is a symbolic link");
    }
}

#[test]
fn a_commit_that_puts_something_in_place_of_a_folder_above_heimr_toml_is_refused() {
    let w = World::with("linked-above", "Büro/mac", CONFIG);
    let (air, pro) = (w.mac("Air"), w.mac("Pro"));
    let outside = w.dir.join("outside");
    std::fs::create_dir_all(outside.join("mac")).unwrap();
    std::fs::write(outside.join("heimr.toml"), CONFIG).unwrap();
    std::fs::write(outside.join("mac/heimr.toml"), CONFIG).unwrap();
    std::fs::write(air.join("to"), outside.display().to_string()).unwrap();
    let blob = w.git(&air, &["hash-object", "-w", "to"]).trim().to_string();
    let start = w.git(&air, &["rev-parse", "HEAD"]).trim().to_string();
    let folder = pro.join("Büro/mac");
    for (mode, name) in [
        ("120000", "Büro/MAC"),
        ("120000", "BÜRO"),
        ("120000", "Bu\u{308}ro"),
        ("100644", "büro/mac"),
        ("100644", "Büro/Mac/heimr.toml"),
        ("120000", "Büro/mac"),
    ] {
        w.git(&air, &["reset", "-q", "--mixed", &start]);
        if name == "Büro/mac" {
            w.git(&air, &["rm", "-rq", "--cached", "Büro/mac"]);
        }
        let entry = format!("{mode},{blob},{name}");
        let add = [
            "-c",
            "core.precomposeUnicode=false",
            "update-index",
            "--add",
        ];
        w.git(&air, &[&add[..], &["--cacheinfo", &entry]].concat());
        w.git(&air, &["commit", "-qm", "above"]);
        w.git(&air, &["push", "-qf", "origin", "HEAD"]);
        let o = w.heimr(&folder, "Pro", &["sync"]);
        let said = text(&o);
        println!("== {mode} {name}\n{said}");
        println!(
            "link: {}",
            folder.is_symlink() || pro.join("Büro").is_symlink()
        );
        println!("{}", w.git(&pro, &["log", "--oneline"]));
        assert!(!o.status.success(), "{name}: {said}");
        assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]).trim(), start, "{said}");
        assert!(!folder.is_symlink() && folder.join("heimr.toml").is_file());
    }
}

#[test]
fn a_report_quotes_nothing_of_a_heimr_toml_that_does_not_load() {
    let secret = "machine git.example.org login me password hunter2";
    for (name, broken) in [
        ("line", format!("{secret}\n")),
        ("value", format!("[manage]\ndock = \"{secret}\"\n")),
        ("linked", String::new()),
    ] {
        let w = World::new(&format!("quote-{name}"));
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        std::fs::write(w.dir.join("private"), format!("{secret}\n")).unwrap();
        if broken.is_empty() {
            std::fs::remove_file(air.join("heimr.toml")).unwrap();
            std::os::unix::fs::symlink(w.dir.join("private"), air.join("heimr.toml")).unwrap();
        } else {
            w.put("Air", "heimr.toml", &broken);
        }
        w.git(&air, &["commit", "-qam", "broken", "--no-verify"]);
        w.git(&air, &["push", "-q", "origin", "HEAD"]);
        let head = w.git(&pro, &["rev-parse", "HEAD"]);
        w.heimr(&pro, "Pro", &["agent", "run", "--no-apply"]);
        assert_eq!(w.git(&pro, &["rev-parse", "HEAD"]), head);
        let logs = w.dir.join("home/Library/Logs/heimr/report-Pro.json");
        let report = std::fs::read_to_string(&logs).unwrap();
        assert!(report.contains("does not load"), "{report}");
        assert!(!report.contains("hunter2"), "{report}");
    }
}

#[test]
fn a_missing_section_is_told_no_more_than_twice_in_a_sync() {
    let w = World::new("no-section");
    let named = w.dir.join("bin/scutil");
    std::fs::create_dir_all(w.dir.join("bin")).unwrap();
    std::fs::write(&named, "#!/bin/sh\necho Nobody\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&named, mode).unwrap();
    w.git(
        &w.mac("Air"),
        &["commit", "-q", "--allow-empty", "-m", "own"],
    );
    let mut c = Command::new(w.bin());
    c.arg("--repo").arg(w.mac("Air"));
    c.arg("--state").arg(w.dir.join("state-Air.json"));
    c.args(["sync", "--no-status"]);
    w.env(&mut c);
    c.env("HEIMR_HOME", home_of(&w, "Air"));
    c.env(
        "PATH",
        format!("{}:/usr/bin:/bin", w.dir.join("bin").display()),
    );
    let said = text(&c.output().unwrap());
    assert!(said.contains("1 local commit not pushed yet"), "{said}");
    let times = said.matches("no [machine.Nobody]").count();
    assert!((1..=2).contains(&times), "{times}: {said}");
}

const BY_FINDER: &str = ".ko\u{308}lnrc";
const BY_GIT: &str = ".k\u{f6}lnrc";

fn captured_and_pushed_as(w: &World, file: &str, value: &str) {
    std::fs::write(home_of(w, "Pro").join(file), value).unwrap();
    at_home(w, "Pro", &["capture", "--yes"]);
    let said = at_home(w, "Pro", &["commit", "--push"]);
    assert!(said.contains("Pushed 1 commit"), "{said}");
}

fn with_a_decomposed_name(name: &str) -> World {
    let w = World::with(name, "", DOTFILES);
    let own = home_of(&w, "Air").join(BY_FINDER);
    std::fs::write(&own, "first\n").unwrap();
    at_home(&w, "Air", &["files", "add", &format!("~/{BY_FINDER}")]);
    at_home(&w, "Air", &["commit", "--push"]);
    at_home(&w, "Pro", &["sync"]);
    at_home(&w, "Pro", &["apply", "--all", "--yes"]);
    captured_and_pushed_as(&w, BY_GIT, "second\n");
    w
}

#[test]
fn a_dotfile_stored_with_a_decomposed_umlaut_follows_the_other_mac() {
    for old_key in [false, true] {
        let w = with_a_decomposed_name(&format!("decomposed-{old_key}"));
        let state = w.dir.join("state-Air.json");
        if old_key {
            let kept = std::fs::read_to_string(&state).unwrap();
            let kept = kept.replace(BY_GIT, BY_FINDER);
            assert!(kept.contains(&format!("files/{BY_FINDER}")), "{kept}");
            std::fs::write(&state, kept).unwrap();
            w.git(&w.mac("Air"), &["pull", "-q"]);
        }
        let look = if old_key { "status" } else { "sync" };
        let said = at_home(&w, "Air", &[look]);
        assert!(said.contains("1 to apply"), "{old_key}: {said}");
        let named = format!("~/{BY_FINDER}");
        for args in [&["status", "files", &named][..], &["diff", "files", &named]] {
            let said = at_home(&w, "Air", args);
            assert!(!said.contains("Nothing matches"), "{args:?}: {said}");
        }
        at_home(&w, "Air", &["apply", "files", &named, "--yes"]);
        let here = std::fs::read_to_string(home_of(&w, "Air").join(BY_GIT)).unwrap();
        assert_eq!(here, "second\n");
        let kept = std::fs::read_to_string(&state).unwrap();
        assert!(kept.contains(&format!("files/{BY_GIT}")), "{kept}");
        assert!(!kept.contains(BY_FINDER), "{kept}");

        std::fs::write(home_of(&w, "Air").join(BY_GIT), "mine\n").unwrap();
        captured_and_pushed_as(&w, BY_GIT, "third\n");
        let said = at_home(&w, "Air", &["sync"]);
        assert!(said.contains("1 in conflict"), "{said}");
        at_home(&w, "Air", &["apply", "files", &named, "--yes"]);
        let here = std::fs::read_to_string(home_of(&w, "Air").join(BY_GIT)).unwrap();
        assert_eq!(here, "third\n");
    }
}

#[test]
fn a_renamed_section_whose_changes_lose_stands_under_one_name() {
    for (case, commits) in [("", 2), ("-together", 1), ("-edited", 2)] {
        let work = "[machine.Mini]\n\n[profile.work.defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
        let config = format!("{}\n{work}", CONFIG.replace("appearance = false\n", ""));
        let w = World::with(&format!("renamed-and-lost{case}"), "", &config);
        let (air, pro) = (w.mac("Air"), w.mac("Pro"));
        let blue = ["set", "appearance", "accent", "blue", "--to", "shared"];
        ok(w.heimr(&air, "Air", &blue));
        ok(w.heimr(&air, "Air", &["commit", "--push"]));
        let assign = ["profile", "assign", "work", "Mini"];
        ok(w.heimr(&pro, "Pro", &assign));
        if commits == 2 {
            ok(w.heimr(&pro, "Pro", &["commit"]));
        }
        let rename = ["machine", "rename", "Mini", "Studio", "--yes"];
        ok(w.heimr(&pro, "Pro", &rename));
        if case == "-edited" {
            let text = w.file("Pro", "heimr.toml");
            let text = text.replace("[machine.Studio]\n", "[machine.Studio]\nssh = \"me@s\"\n");
            w.put("Pro", "heimr.toml", &text);
        }
        ok(w.heimr(&pro, "Pro", &["commit"]));
        let said = ok(w.heimr(&pro, "Pro", &["sync", "--prefer", "remote"]));
        let text = w.file("Pro", "heimr.toml");
        assert!(text.contains("[machine.Studio]"), "{text}\n{said}");
        assert!(!text.contains("[machine.Mini]"), "{text}\n{said}");
        assert!(!text.contains("profiles ="), "{text}\n{said}");
    }
}
