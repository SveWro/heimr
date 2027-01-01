use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const CONFIG: &str = "[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.trustlivetest\"]\nk = 1\n";
const UNCHECKED: &str = "came into the agent's repository without a check";

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-trust-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["home", "seed", "state"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        let w = World { dir };
        w.git("", &["init", "--quiet", "--bare", "origin.git"]);
        w.git("seed", &["init", "--quiet"]);
        w.git("seed", &["remote", "add", "origin", "../origin.git"]);
        w
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        c
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let mut c = self.command("git");
        let o = c.current_dir(self.dir.join(cwd)).args(args);
        let o = o.output().unwrap();
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "git {args:?}: {said}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn heimr(&self, args: &[&str]) -> String {
        let o = self
            .command(env!("CARGO_BIN_EXE_heimr"))
            .arg("--repo")
            .arg(self.dir.join("t"))
            .args(["--machine", "T", "--state"])
            .arg(self.state("json"))
            .args(args)
            .output()
            .unwrap();
        let said = [o.stdout, o.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        said.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn agent_run(&self) -> String {
        self.heimr(&["agent", "run"])
    }

    fn state(&self, kind: &str) -> PathBuf {
        self.dir.join(format!("state/state.{kind}"))
    }

    fn checked(&self) -> String {
        std::fs::read_to_string(self.state("verified")).unwrap()
    }

    fn head(&self, repo: &str) -> String {
        self.git(repo, &["rev-parse", "HEAD"])
    }

    fn set(&self, repo: &str, value: u32) {
        let text = CONFIG.replace("k = 1", &format!("k = {value}"));
        std::fs::write(self.dir.join(repo).join("heimr.toml"), text).unwrap();
        self.git(repo, &["add", "heimr.toml"]);
    }

    fn plain(&self, repo: &str, value: u32) -> String {
        self.set(repo, value);
        self.git(repo, &["commit", "--quiet", "-m", "plain"]);
        self.head(repo)
    }

    fn signed(&self, value: u32) -> String {
        self.set("seed", value);
        let key = format!("user.signingkey={}", self.dir.join("key").display());
        let sign = ["-c", "gpg.format=ssh", "-c", &key];
        let commit = ["commit", "--quiet", "-S", "-m", "signed"];
        self.git("seed", &[&sign[..], &commit].concat());
        self.head("seed")
    }

    fn push(&self) {
        self.git("seed", &["push", "--quiet", "-u", "origin", "HEAD:main"]);
    }

    fn joins(&self) {
        self.git("", &["clone", "--quiet", "origin.git", "t"]);
    }

    fn asks_for_signatures(&self) {
        let key = self.dir.join("key");
        let mut made = self.command("ssh-keygen");
        made.args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key);
        assert!(made.status().unwrap().success());
        let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let signers = self.dir.join("signers");
        std::fs::write(&signers, format!("test@example.invalid {public}")).unwrap();
        let policy = serde_json::json!({ "require_signed": true, "signers": signers });
        std::fs::write(self.dir.join("state/agent.json"), policy.to_string()).unwrap();
    }

    fn tag_on_the_mac(&self, name: &str, commit: &str) {
        self.git("t", &["tag", name, commit]);
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_tag_named_like_the_last_checked_commit_does_not_stop_the_agent() {
    let w = World::new("stop");
    w.asks_for_signatures();
    let first = w.plain("seed", 1);
    w.plain("seed", 2);
    let checked = w.signed(3);
    w.push();
    w.joins();
    for kept in [&checked[..7], &checked] {
        std::fs::write(w.state("verified"), format!("{kept}\n")).unwrap();
        w.git("t", &["tag", "--force", kept, &first]);
        let said = w.agent_run();
        assert!(!said.contains(UNCHECKED), "{said}");
        assert_eq!(w.checked(), format!("{checked}\n"), "{said}");
    }
    let next = w.signed(4);
    w.push();
    let said = w.agent_run();
    assert_eq!(w.head("t"), next, "{said}");
    assert_eq!(w.checked(), format!("{next}\n"), "{said}");
}

#[test]
fn a_tag_named_like_the_last_checked_commit_lets_no_unsigned_commit_in() {
    let w = World::new("in");
    w.asks_for_signatures();
    let checked = w.signed(1);
    w.push();
    w.joins();
    let unsigned = w.plain("seed", 666);
    w.signed(666_666);
    w.push();
    w.git("t", &["pull", "--quiet", "--no-tags"]);
    for kept in [&checked[..7], &checked] {
        std::fs::write(w.state("verified"), format!("{kept}\n")).unwrap();
        w.tag_on_the_mac(kept, &unsigned);
        let said = w.agent_run();
        assert!(said.contains(UNCHECKED), "{said}");
        assert_eq!(w.checked(), format!("{kept}\n"), "{said}");
    }
}

#[test]
fn a_checked_commit_the_repository_lost_still_stops_the_agent() {
    let w = World::new("lost");
    w.asks_for_signatures();
    let known = w.signed(1);
    w.push();
    w.joins();
    std::fs::write(w.state("verified"), "0123456\n").unwrap();
    w.tag_on_the_mac("0123456", &known);
    let said = w.agent_run();
    assert!(
        said.contains("no longer in the agent's repository"),
        "{said}"
    );
    assert!(said.contains("last checked commit 0123456 "), "{said}");
}

#[test]
fn the_way_back_to_a_removed_heimr_toml_names_the_whole_commit() {
    let w = World::new("back");
    let last = w.plain("seed", 1);
    w.push();
    w.joins();
    w.git("t", &["rm", "--quiet", "heimr.toml"]);
    w.git("t", &["commit", "--quiet", "-m", "gone"]);
    let said = w.heimr(&["status"]);
    let back = format!("checkout {last} -- heimr.toml` takes the last version");
    assert!(said.contains(&back), "{said}");
}

#[test]
fn heimr_brings_no_tags_along() {
    let w = World::new("tags");
    w.plain("seed", 1);
    w.push();
    w.joins();
    for (value, way) in [(2, &["agent", "run"][..]), (3, &["sync"])] {
        let new = w.plain("seed", value);
        w.git("seed", &["tag", &format!("v{value}")]);
        w.push();
        w.git("seed", &["push", "--quiet", "--tags", "origin"]);
        let said = w.heimr(way);
        assert_eq!(w.head("t"), new, "{said}");
        assert_eq!(w.git("t", &["tag"]), "", "{said}");
    }
}

#[test]
fn tags_named_like_the_followed_branch_keep_no_commit_out() {
    let w = World::new("follow");
    let old = w.plain("seed", 1);
    w.push();
    w.joins();
    for name in ["origin/main", "remotes/origin/main"] {
        w.tag_on_the_mac(name, &old);
    }
    for (value, way) in [(2, &["agent", "run"][..]), (3, &["sync"])] {
        let new = w.plain("seed", value);
        w.push();
        let said = w.heimr(way);
        assert_eq!(w.head("t"), new, "{said}");
    }
}

#[test]
fn a_tag_is_not_taken_for_an_open_merge() {
    let w = World::new("merge");
    w.plain("seed", 1);
    w.push();
    w.joins();
    w.tag_on_the_mac("MERGE_HEAD", "HEAD");
    let said = w.heimr(&["commit"]);
    assert!(said.contains("Nothing to commit."), "{said}");
}

fn breaks_off(w: &World) {
    let script = w.dir.join("breaks-off");
    let some = "my ($n, $b) = 0; while ($n < 200000 and my $r = sysread STDIN, $b, 65536) { syswrite STDOUT, $b; $n += $r } kill 9, getppid";
    let text = format!("#!/bin/sh\ngit-upload-pack \"$@\" | perl -e '{some}'\n");
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = script.to_string_lossy();
    w.git("t", &["config", "remote.origin.uploadpack", &path]);
    w.git("t", &["config", "fetch.unpackLimit", "1"]);
}

fn noise(w: &World) {
    let mut random = vec![0; 300_000];
    let mut source = std::fs::File::open("/dev/urandom").unwrap();
    source.read_exact(&mut random).unwrap();
    std::fs::write(w.dir.join("seed/noise"), random).unwrap();
    w.git("seed", &["add", "noise"]);
}

fn parts(w: &World) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(w.dir.join("t/.git/objects/pack"))
        .unwrap()
        .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("tmp_"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_fetch_that_breaks_off_leaves_nothing_behind() {
    let w = World::new("parts");
    w.plain("seed", 1);
    w.push();
    w.joins();
    breaks_off(&w);
    std::fs::write(w.dir.join("t/.git/objects/pack/tmp_pack_older"), "x").unwrap();
    noise(&w);
    let new = w.plain("seed", 2);
    w.push();
    let was = w.head("t");
    for way in [&["agent", "run"][..], &["sync"]] {
        let said = w.heimr(way);
        assert_eq!(w.head("t"), was, "{said}");
        assert_eq!(parts(&w), ["tmp_pack_older"], "{way:?}: {said}");
    }
    w.git("t", &["config", "--unset", "remote.origin.uploadpack"]);
    let said = w.agent_run();
    assert_eq!(w.head("t"), new, "{said}");
}

#[test]
fn parts_of_a_fetch_stay_while_another_git_works_there() {
    let w = World::new("busy");
    w.plain("seed", 1);
    w.push();
    w.joins();
    breaks_off(&w);
    noise(&w);
    w.plain("seed", 2);
    w.push();
    let mut other = w.command("git");
    other
        .current_dir(w.dir.join("t"))
        .args(["cat-file", "--batch"]);
    let mut other = other.stdin(Stdio::piped()).spawn().unwrap();
    let said = w.agent_run();
    let left = parts(&w);
    drop(other.stdin.take());
    other.wait().unwrap();
    assert_eq!(left.len(), 1, "{left:?}: {said}");
}

const ENCODED: &str = "heimr.toml text working-tree-encoding=UTF-16\n";

fn attributes(w: &World, repo: &str, name: &str, text: &str) {
    std::fs::write(w.dir.join(repo).join(name), text).unwrap();
    w.git(repo, &["add", name]);
}

#[test]
fn a_commit_that_gives_heimr_toml_another_encoding_stays_out() {
    let w = World::new("encoding");
    w.plain("seed", 1);
    let plain = "heimr.toml !working-tree-encoding\n";
    std::fs::write(w.dir.join("seed/.git/info/attributes"), plain).unwrap();
    w.push();
    w.joins();
    let was = w.head("t");
    let why = "sets working-tree-encoding of heimr.toml to UTF-16";
    let named = "the file .GitAttributes has to be called .gitattributes";
    for (value, name, why) in [(2, ".gitattributes", why), (3, ".GitAttributes", named)] {
        attributes(&w, "seed", name, ENCODED);
        w.plain("seed", value);
        w.push();
        for way in [&["agent", "run"][..], &["sync"]] {
            let said = w.heimr(way);
            assert!(said.contains(why), "{said}");
            assert_eq!(w.head("t"), was, "{said}");
        }
        w.git("seed", &["rm", "--quiet", "--cached", name]);
        std::fs::remove_file(w.dir.join("seed").join(name)).unwrap();
    }
    attributes(
        &w,
        "seed",
        ".gitattributes",
        "*.ps1 working-tree-encoding=UTF-16\n",
    );
    let new = w.plain("seed", 4);
    w.push();
    let said = w.agent_run();
    assert_eq!(w.head("t"), new, "{said}");
}

#[test]
fn a_commit_that_gives_the_base_another_encoding_stays_out() {
    let w = World::new("base-encoding");
    w.plain("seed", 1);
    w.push();
    w.joins();
    let was = w.head("t");
    let rule = "base.toml text working-tree-encoding=UTF-16\n";
    let why = "sets working-tree-encoding of base.toml to UTF-16";
    attributes(&w, "seed", ".gitattributes", rule);
    w.plain("seed", 2);
    w.push();
    for way in [&["agent", "run"][..], &["sync"]] {
        let said = w.heimr(way);
        assert!(said.contains(why), "{said}");
        assert_eq!(w.head("t"), was, "{said}");
    }
    attributes(&w, "t", ".gitattributes", rule);
    let said = w.heimr(&["check", "--staged"]);
    assert!(said.contains(why), "{said}");
}

#[test]
fn a_mac_with_heimr_toml_in_another_encoding_takes_the_repair() {
    let w = World::new("repair");
    w.plain("seed", 1);
    let plain = "heimr.toml !working-tree-encoding\n";
    std::fs::write(w.dir.join("seed/.git/info/attributes"), plain).unwrap();
    w.push();
    w.joins();
    for (value, way) in [(2, &["agent", "run"][..]), (4, &["sync"])] {
        attributes(&w, "seed", ".gitattributes", ENCODED);
        w.plain("seed", value);
        w.push();
        w.git("t", &["pull", "--quiet"]);
        let disk = std::fs::read(w.dir.join("t/heimr.toml")).unwrap();
        assert!(String::from_utf8(disk).is_err());
        w.git("seed", &["rm", "--quiet", "-f", ".gitattributes"]);
        let new = w.plain("seed", value + 1);
        w.push();
        let said = w.heimr(way);
        assert_eq!(w.head("t"), new, "{said}");
        let text = std::fs::read_to_string(w.dir.join("t/heimr.toml")).unwrap();
        assert!(text.contains(&format!("k = {}", value + 1)), "{said}");
    }
}

#[test]
fn a_change_here_cannot_give_heimr_toml_another_encoding() {
    let w = World::new("staged");
    w.plain("seed", 1);
    w.push();
    w.joins();
    attributes(&w, "t", ".gitattributes", ENCODED);
    let was = w.head("t");
    let said = w.heimr(&["check", "--staged"]);
    assert!(said.contains("to UTF-16, and heimr reads"), "{said}");
    w.heimr(&["commit"]);
    assert_eq!(w.head("t"), was);
}

#[test]
fn a_heimr_toml_left_in_another_encoding_is_named_with_the_way_back() {
    let w = World::new("stuck");
    w.plain("seed", 1);
    let plain = "heimr.toml !working-tree-encoding\n";
    std::fs::write(w.dir.join("seed/.git/info/attributes"), plain).unwrap();
    w.push();
    w.joins();
    attributes(&w, "seed", ".gitattributes", ENCODED);
    w.plain("seed", 2);
    w.push();
    w.git("t", &["pull", "--quiet"]);
    let said = w.heimr(&["status"]);
    assert!(said.contains("heimr.toml is not UTF-8"), "{said}");
    assert!(!said.contains("checkout"), "{said}");

    w.git("seed", &["rm", "--quiet", "-f", ".gitattributes"]);
    w.git("seed", &["commit", "--quiet", "-m", "repair"]);
    w.push();
    let said = w.heimr(&["sync"]);
    assert_eq!(w.head("t"), w.head("seed"), "{said}");
    let way = said
        .split('`')
        .find(|part| part.contains("checkout -- heimr.toml"));
    let way = way.unwrap_or_else(|| panic!("{said}")).to_string();
    assert!(
        said.contains("discards the local changes to the file"),
        "{said}"
    );
    let kept = said.find("saving it as UTF-8 in an editor keeps the local changes");
    assert!(kept < said.find("checkout") && kept.is_some(), "{said}");
    assert!(said.contains("invalid utf-8 sequence"), "{said}");
    let done = std::process::Command::new("/bin/sh")
        .args(["-c", &way])
        .status();
    assert!(done.unwrap().success(), "{way}");
    let said = w.heimr(&["sync"]);
    assert!(
        said.contains("Up to date") && !said.contains("UTF-8"),
        "{said}"
    );
}

#[test]
fn the_first_push_names_the_branch_although_tags_are_called_like_it() {
    for tagged in [false, true] {
        let w = World::new(&format!("first-push-{tagged}"));
        w.git("", &["init", "--quiet", "t"]);
        w.git("t", &["remote", "add", "origin", "../origin.git"]);
        w.plain("t", 1);
        for name in ["origin/main", "remotes/origin/main"] {
            if tagged {
                w.tag_on_the_mac(name, "HEAD");
            }
        }
        w.set("t", 2);
        let said = w.heimr(&["commit", "--push"]);
        let told = "Pushed to origin/main; heimr sync follows it from now on.";
        assert!(said.contains(told), "{said}");
    }
}
