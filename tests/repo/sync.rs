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
    let out = text(&w.heimr(&pro, "Pro", &["sync"]));
    assert!(
        out.contains("HEAD is detached; check out a branch to sync it"),
        "{out}"
    );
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
        "a = 2 was dropped for origin/main's a = 3, sync does not say so:\n{out}\n{}",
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
    let hint = "-c merge.renames=false pull --rebase -s recursive";
    assert!(said.contains(hint), "{said}");
    let mut c = Command::new("git");
    c.arg("-C").arg(&pro).args(hint.split(' '));
    w.env(&mut c);
    assert!(!c.output().unwrap().status.success());
    let open = w.git(&pro, &["diff", "--name-only", "--diff-filter=U"]);
    assert_eq!(open.trim(), "files/home/.zshrc");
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
fn an_autostash_setting_does_not_hide_a_conflict() {
    let w = World::new("autostash");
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
    assert_eq!(before, w.file("Pro", "heimr.toml"), "{said}");
    assert!(w.git(&pro, &["stash", "list"]).is_empty());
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
        let logs = w.dir.join("home/Library/Logs/heimr/report.json");
        let report = std::fs::read_to_string(&logs).unwrap();
        assert!(report.contains("does not load"), "{report}");
        assert!(!report.contains("hunter2"), "{report}");
    }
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
