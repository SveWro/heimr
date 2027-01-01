use std::fs::Permissions;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const CONFIG: &str = "[machine.Ctrl]\n\n[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.branchlivetest\"]\nk = 1\n";

const SSH_CONFIG: &str = "[machine.Ctrl]\n\n[machine.T]\nssh = \"me@t\"\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.branchlivetest\"]\nk = 1\n";

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-branch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["home", "seed", "c-state", "t-state"] {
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
        w.commit("heimr.toml", CONFIG);
        w.push("main");
        w.git("", &["clone", "--quiet", "origin.git", "c"]);
        w.git("", &["clone", "--quiet", "origin.git", "t"]);
        w
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        let bin = self.dir.join("bin");
        let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display());
        c.env("PATH", path)
            .env("HOME", self.dir.join("home"))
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
        let o = self
            .command("git")
            .current_dir(self.dir.join(cwd))
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "git {args:?}: {said}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn heimr(&self, repo: &str, machine: &str, args: &[&str]) -> (i32, String) {
        let name = repo.split('/').next().unwrap_or(repo);
        let state = self.dir.join(format!("{name}-state"));
        let o = self
            .command(env!("CARGO_BIN_EXE_heimr"))
            .arg("--repo")
            .arg(self.dir.join(repo))
            .args(["--machine", machine, "--state"])
            .arg(state.join("state.json"))
            .args(args)
            .env("HEIMR_HOME", state.join("home"))
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    fn in_subfolder(name: &str) -> World {
        let w = World::new(name);
        std::fs::create_dir_all(w.dir.join("seed/mac")).unwrap();
        w.git("seed", &["mv", "heimr.toml", "mac/heimr.toml"]);
        w.git("seed", &["commit", "--quiet", "-m", "mac"]);
        w.push("main");
        w.git("t", &["pull", "--quiet"]);
        w
    }

    fn over_ssh(name: &str) -> World {
        let w = World::new(name);
        let (home, bin) = (w.dir.join("t-state/home"), w.dir.join("bin"));
        for dir in [&home.join(".cargo/bin"), &home.join(".config/heimr"), &bin] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let heimr = Path::new(env!("CARGO_BIN_EXE_heimr"));
        symlink(heimr, home.join(".cargo/bin/heimr")).unwrap();
        symlink(w.dir.join("t"), home.join(".config/heimr/repo")).unwrap();
        let ssh = format!(
            "#!/bin/sh\nfor last; do :; done\nlast=$(printf %s \"$last\" | sed 's#{here}#/nowhere#g')\nexport HOME='{home}' HEIMR_HOME='{home}' HEIMR_STATE='{state}'\nexec /bin/zsh -f -c \"$last\"\n",
            here = w.dir.join("c").display(),
            home = home.display(),
            state = w.dir.join("t-state/state.json").display(),
        );
        std::fs::write(bin.join("ssh"), ssh).unwrap();
        std::fs::set_permissions(bin.join("ssh"), Permissions::from_mode(0o755)).unwrap();
        w.commit("heimr.toml", SSH_CONFIG);
        w.push("main");
        for clone in ["c", "t"] {
            w.git(clone, &["pull", "--quiet"]);
        }
        w
    }

    fn fleet(&self, command: &str) -> (i32, String) {
        let mut args = vec!["fleet", command, "--ssh", "--machines", "T"];
        args.extend((command == "apply").then_some("--yes"));
        let (code, said) = self.heimr("c", "Ctrl", &args);
        (code, said.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    fn t_is_left_alone(&self, why: &str) -> String {
        let (code, planned) = self.fleet("plan");
        assert_eq!(code, 1, "{planned}");
        assert!(planned.contains(why), "{planned}");
        let end = "1 machine does not receive the commits of this Mac.";
        assert!(planned.contains(end), "{planned}");
        let (code, applied) = self.fleet("apply");
        assert_eq!(code, 1, "{applied}");
        assert!(applied.contains(why), "{applied}");
        assert!(applied.contains("nothing was run there"), "{applied}");
        assert!(
            applied.contains("1 machine failed, 0 applied."),
            "{applied}"
        );
        applied
    }

    fn t_takes_part(&self) {
        let (code, said) = self.fleet("plan");
        assert_eq!(code, 2, "the new entry there waits: {said}");
        assert!(!said.contains("does not receive"), "{said}");
        let (code, said) = self.fleet("apply");
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("wait for a decision at that Mac"), "{said}");
    }

    fn c_pushes(&self, branch: &str) {
        std::fs::write(self.dir.join("c/notes.md"), branch).unwrap();
        self.git("c", &["add", "notes.md"]);
        self.git("c", &["commit", "--quiet", "-m", branch]);
        let target = format!("HEAD:refs/heads/{branch}");
        self.git("c", &["push", "--quiet", "origin", &target]);
    }

    fn c_moves_to_trunk(&self) {
        self.git("c", &["branch", "--quiet", "-m", "trunk"]);
        self.git("c", &["push", "--quiet", "-u", "origin", "trunk"]);
    }

    fn agent_report(&self) -> serde_json::Value {
        let path = "t-state/home/Library/Logs/heimr/report.json";
        let text = std::fs::read_to_string(self.dir.join(path)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn agent_run(&self) -> String {
        self.heimr("t", "T", &["agent", "run"]).1
    }

    fn commit(&self, file: &str, text: &str) -> String {
        std::fs::write(self.dir.join("seed").join(file), text).unwrap();
        self.git("seed", &["add", file]);
        self.git("seed", &["commit", "--quiet", "-m", file]);
        self.head("seed")
    }

    fn push(&self, branch: &str) {
        let target = format!("+HEAD:refs/heads/{branch}");
        self.git("seed", &["push", "--quiet", "origin", &target]);
    }

    fn plant(&self, branch: &str) {
        self.push("planted");
        self.git("origin.git", &["pack-refs", "--all"]);
        let path = self.dir.join("origin.git/packed-refs");
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, refs): (Vec<&str>, Vec<&str>) = text.lines().partition(|l| l.starts_with('#'));
        let mut refs: Vec<String> = refs
            .iter()
            .map(|l| l.replace("refs/heads/planted", &format!("refs/heads/{branch}")))
            .collect();
        refs.sort_by_key(|l| l.split(' ').nth(1).map(String::from));
        let text = format!("{}\n{}\n", head.join("\n"), refs.join("\n"));
        std::fs::write(&path, text).unwrap();
    }

    fn head(&self, repo: &str) -> String {
        self.git(repo, &["rev-parse", "HEAD"])
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn a_branch_that_differs_only_in_case_is_never_taken_for_the_followed_one() {
    let w = World::new("case");
    let good = w.head("seed");
    w.commit("heimr.toml", &CONFIG.replace("k = 1", "k = 2"));
    w.plant("Main");
    let heads = w.git("", &["ls-remote", "--heads", "origin.git"]);
    assert!(heads.contains("refs/heads/Main"), "{heads}");
    let said = w.agent_run();
    assert_eq!(w.head("t"), good, "{said}");
    let (code, said) = w.heimr("c", "Ctrl", &["sync"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(w.head("c"), good, "{said}");
    w.git("t", &["fetch", "--quiet"]);
    let said = w.agent_run();
    assert_eq!(w.head("t"), good, "{said}");
    let (_, said) = w.heimr("t", "T", &["sync"]);
    assert_eq!(w.head("t"), good, "{said}");
    w.git("c", &["fetch", "--quiet"]);
    let (_, said) = w.heimr("c", "Ctrl", &["fleet", "apply", "--yes", "--wait", "0"]);
    assert!(
        said.contains("T has never reported through the repository, so it receives no request"),
        "{said}"
    );
    assert!(said.contains("fleet add T` sets it up"), "{said}");
    let print = format!("SHA256:{}", "A".repeat(43));
    let (code, said) = w.heimr("c", "Ctrl", &["fleet", "trust", "T", &print]);
    assert_eq!(code, 0, "{said}");
    let (_, said) = w.heimr("c", "Ctrl", &["fleet", "apply", "--yes", "--wait", "0"]);
    assert!(said.contains("no key to sign requests with"), "{said}");
}

#[test]
fn the_agent_and_sync_still_take_new_commits_from_the_followed_branch() {
    let w = World::new("follow");
    let new = w.commit("heimr.toml", &CONFIG.replace("k = 1", "k = 2"));
    w.push("main");
    let said = w.agent_run();
    assert_eq!(w.head("t"), new, "{said}");
    assert_eq!(w.git("t", &["rev-parse", "@{u}"]), new);
    let (_, said) = w.heimr("c", "Ctrl", &["sync"]);
    assert_eq!(w.head("c"), new, "{said}");
}

#[test]
fn a_report_branch_that_differs_only_in_case_hides_no_report() {
    let w = World::new("report");
    let key = path_text(&w.dir.join("control"));
    let made = w
        .command("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "control", "-f", &key])
        .status()
        .unwrap();
    assert!(made.success());
    let grant = serde_json::json!({
        "mode": "read",
        "keys": [std::fs::read_to_string(format!("{key}.pub")).unwrap().trim()],
    });
    std::fs::write(w.dir.join("t-state/remote.json"), grant.to_string()).unwrap();
    w.agent_run();
    let status = ["fleet", "status", "--machines", "T"];
    let (_, before) = w.heimr("c", "Ctrl", &status);
    assert!(before.contains("not trusted yet"), "{before}");
    w.plant("heimr/reports/t");
    let heads = w.git("", &["ls-remote", "--heads", "origin.git"]);
    assert!(heads.contains("refs/heads/heimr/reports/t"), "{heads}");
    let (_, after) = w.heimr("c", "Ctrl", &status);
    assert!(after.contains("not trusted yet"), "{after}");
}

#[test]
fn an_unsigned_lfs_file_in_other_letters_is_refused_too() {
    for file in [".LFSConfig", ".GitModules"] {
        let w = World::new(&file[1..]);
        let good = w.head("t");
        w.commit(file, "[lfs]\n\turl = https://example.invalid/lfs\n");
        w.push("main");
        let said = w.agent_run();
        assert!(said.contains("names the servers"), "{said}");
        assert_eq!(w.head("t"), good, "{said}");
    }
}

#[test]
fn the_agent_takes_commits_when_heimr_toml_is_in_a_subfolder() {
    let w = World::in_subfolder("sub");
    let new = w.commit("mac/heimr.toml", &CONFIG.replace("k = 1", "k = 2"));
    w.push("main");
    let (_, said) = w.heimr("t/mac", "T", &["agent", "run"]);
    assert_eq!(w.head("t"), new, "{said}");
}

#[test]
fn a_file_at_the_top_that_names_other_servers_is_refused_from_a_subfolder() {
    for relative in ["false", "true"] {
        for file in [".lfsconfig", ".GitModules"] {
            let w = World::in_subfolder(&format!("sub-{relative}-{}", &file[1..]));
            w.git("t", &["config", "diff.relative", relative]);
            let good = w.head("t");
            w.commit(file, "[lfs]\n\turl = https://example.invalid/lfs\n");
            w.push("main");
            let (_, said) = w.heimr("t/mac", "T", &["agent", "run"]);
            assert!(said.contains("names the servers"), "{said}");
            assert_eq!(w.head("t"), good, "{said}");
        }
    }
}

#[test]
fn a_followed_branch_that_is_gone_from_the_server_counts_as_behind() {
    let w = World::new("gone");
    w.agent_run();
    assert!(w.agent_report()["behind"].is_null());
    w.push("trunk");
    w.git("origin.git", &["update-ref", "-d", "refs/heads/main"]);
    let said = w.agent_run();
    let behind = w.agent_report()["behind"].to_string();
    assert!(behind.contains("main is no longer on origin"), "{behind}");
    assert!(said.contains("main is no longer on origin"), "{said}");
    w.git(
        "",
        &["-C", "t", "remote", "set-url", "origin", "../away.git"],
    );
    w.agent_run();
    let r = w.agent_report();
    assert!(r["behind"].is_null(), "{r}");
    assert!(r["notes"].to_string().contains("git fetch failed"), "{r}");
}

#[test]
fn the_agent_names_a_command_that_goes_back_to_a_branch() {
    let w = World::new("no-branch");
    w.git("t", &["checkout", "--quiet", "--detach"]);
    w.agent_run();
    let r = w.agent_report();
    let note = r["notes"][0].as_str().unwrap().to_string();
    assert!(note.contains("no branch is checked out there"), "{note}");
    let command = note.split('`').nth(1).unwrap_or_else(|| panic!("{note}"));
    let command = command.replace("<branch>", "main");
    let words: Vec<&str> = command.split_whitespace().skip(1).collect();
    w.git("", &words);
    w.agent_run();
    assert!(w.agent_report()["behind"].is_null());
}

#[test]
fn a_gone_branch_still_counts_after_its_last_state_was_pruned() {
    let w = World::new("pruned");
    w.agent_run();
    w.push("trunk");
    w.git("origin.git", &["update-ref", "-d", "refs/heads/main"]);
    w.git("t", &["fetch", "--quiet", "--prune"]);
    w.agent_run();
    let behind = w.agent_report()["behind"].to_string();
    assert!(behind.contains("main is no longer on origin"), "{behind}");
    let (code, said) = w.heimr("t", "T", &["sync"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("main is no longer on origin"), "{said}");
    let back = said
        .split('`')
        .find(|c| c.contains(" push "))
        .unwrap_or_else(|| panic!("{said}"));
    let words: Vec<&str> = back.split_whitespace().skip(1).collect();
    w.git("", &words);
    w.agent_run();
    assert!(w.agent_report()["behind"].is_null());
}

#[test]
fn over_ssh_a_mac_on_a_branch_without_an_upstream_is_named_and_left_alone() {
    let w = World::over_ssh("ssh-no-upstream");
    w.git("t", &["switch", "--quiet", "-c", "try"]);
    w.t_takes_part();
    w.c_pushes("main");
    w.t_is_left_alone("the branch there follows none on the Git host");
    w.git("t", &["branch", "--quiet", "-u", "origin/main"]);
    w.t_takes_part();
    assert_eq!(w.head("t"), w.head("c"));
}

#[test]
fn over_ssh_a_mac_whose_branch_was_renamed_and_pruned_is_left_alone() {
    let w = World::over_ssh("ssh-pruned");
    w.c_moves_to_trunk();
    w.git("origin.git", &["update-ref", "-d", "refs/heads/main"]);
    w.git("t", &["fetch", "--quiet", "--prune"]);
    w.c_pushes("trunk");
    w.t_is_left_alone("heimr sync failed there: the branch main is no longer on origin");
    let (code, said) = w.heimr("t", "T", &["sync", "--no-status"]);
    assert_eq!(code, 1, "{said}");
    assert!(!said.contains("no upstream"), "{said}");
}

#[test]
fn over_ssh_a_failed_sync_counts_unless_the_commit_is_already_there() {
    let w = World::over_ssh("ssh-away");
    w.git(
        "",
        &["-C", "t", "remote", "set-url", "origin", "../away.git"],
    );
    w.t_takes_part();
    w.c_pushes("main");
    w.t_is_left_alone("because heimr sync failed there: git fetch failed");
}

#[test]
fn over_ssh_a_mac_that_follows_another_branch_is_named_with_a_way_that_works() {
    let w = World::over_ssh("ssh-other-branch");
    w.c_moves_to_trunk();
    w.t_takes_part();
    w.c_pushes("trunk");
    let why = "its repository follows the branch main, while this Mac follows trunk";
    let said = w.t_is_left_alone(why);
    let (code, status) = w.fleet("status");
    assert_eq!(code, 1, "{status}");
    assert!(status.contains(why), "{status}");
    assert!(said.contains("--except T leaves it out"), "{said}");
    let ways: Vec<&str> = said.split('`').filter(|c| c.starts_with("git ")).collect();
    assert_eq!(ways.len(), 2, "{said}");
    for way in ways {
        let words: Vec<&str> = way.split(' ').skip(1).collect();
        w.git("t", &words);
    }
    w.t_takes_part();
    assert_eq!(w.head("t"), w.head("c"));
}

#[test]
fn over_ssh_another_branch_that_holds_the_same_commits_is_no_problem() {
    let w = World::over_ssh("ssh-ahead-branch");
    w.push("testing");
    w.git("t", &["fetch", "--quiet"]);
    w.git("t", &["switch", "--quiet", "testing"]);
    w.c_pushes("main");
    w.git("seed", &["pull", "--quiet", "origin", "main"]);
    w.commit("only-here.md", "testing\n");
    w.push("testing");
    w.t_takes_part();
    assert_eq!(w.head("t"), w.head("seed"));
}

#[test]
fn over_ssh_a_mac_whose_git_host_lags_behind_does_not_count_as_applied() {
    let w = World::over_ssh("ssh-mirror");
    w.git(
        "",
        &["clone", "--quiet", "--bare", "origin.git", "mirror.git"],
    );
    w.git(
        "",
        &["-C", "t", "remote", "set-url", "origin", "../mirror.git"],
    );
    w.t_takes_part();
    w.c_pushes("main");
    let commit = &w.head("c")[..8];
    w.t_is_left_alone(&format!("commit {commit} of this Mac did not arrive there"));
    w.git("c", &["push", "--quiet", "../mirror.git", "main"]);
    w.t_takes_part();
    assert_eq!(w.head("t"), w.head("c"));
}

#[test]
fn over_ssh_a_shallow_copy_that_is_ahead_still_takes_part() {
    let w = World::over_ssh("ssh-shallow");
    w.c_pushes("main");
    w.git("seed", &["pull", "--quiet", "origin", "main"]);
    w.commit("more.md", "more\n");
    w.push("main");
    std::fs::remove_dir_all(w.dir.join("t")).unwrap();
    let origin = format!("file://{}", w.dir.join("origin.git").display());
    w.git("", &["clone", "--quiet", "--depth", "1", &origin, "t"]);
    let origin = w.git("c", &["remote", "get-url", "origin"]);
    w.git("t", &["remote", "set-url", "origin", &origin]);
    w.t_takes_part();
}

#[test]
fn over_ssh_a_shallow_copy_of_another_branch_is_left_alone() {
    let w = World::over_ssh("ssh-shallow-other");
    w.push("testing");
    std::fs::remove_dir_all(w.dir.join("t")).unwrap();
    let origin = format!("file://{}", w.dir.join("origin.git").display());
    let one = ["--quiet", "--depth", "1", "--branch", "testing"];
    w.git("", &[&["clone"], &one[..], &[&origin, "t"]].concat());
    let origin = w.git("c", &["remote", "get-url", "origin"]);
    w.git("t", &["remote", "set-url", "origin", &origin]);
    w.c_pushes("main");
    w.t_is_left_alone("its repository follows the branch testing");
}

#[test]
fn over_ssh_a_commit_that_is_not_pushed_puts_no_blame_on_another_branch() {
    let w = World::over_ssh("ssh-own-commit");
    w.push("testing");
    w.git("t", &["fetch", "--quiet"]);
    w.git("t", &["switch", "--quiet", "testing"]);
    w.git("c", &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    let (code, said) = w.fleet("status");
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("follows the branch"), "{said}");
    let (code, said) = w.fleet("plan");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("commits that are not pushed"), "{said}");
    assert!(!said.contains("follows the branch"), "{said}");
}

#[test]
fn over_ssh_a_plain_copy_of_the_repository_still_takes_part() {
    let w = World::over_ssh("ssh-plain");
    std::fs::rename(w.dir.join("t/.git"), w.dir.join("t-git")).unwrap();
    w.c_pushes("main");
    w.t_takes_part();
    let (_, said) = w.fleet("plan");
    assert!(said.contains("T has no Git working copy"), "{said}");
}

#[test]
fn over_ssh_commits_that_are_not_pushed_stop_an_apply() {
    let w = World::over_ssh("ssh-unpushed");
    w.git("c", &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    let (code, said) = w.fleet("plan");
    assert_eq!(code, 1, "{said}");
    let why = "this Mac has commits that are not pushed, so the other Macs cannot take them";
    assert!(said.contains(why), "{said}");
    let (code, said) = w.fleet("apply");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(why), "{said}");
    assert!(!said.contains("me@t"), "{said}");
    w.git("c", &["push", "--quiet"]);
    w.t_takes_part();
}

#[test]
fn over_ssh_open_changes_on_the_other_mac_stop_a_rollout() {
    let w = World::over_ssh("ssh-open-changes");
    let rollout = || {
        let start = "fleet rollout start T --first T --ssh --yes";
        let start: Vec<&str> = start.split(" ").collect();
        let (code, said) = w.heimr("c", "Ctrl", &start);
        w.heimr("c", "Ctrl", &["fleet", "rollout", "stop"]);
        (code, said.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let stopped = "its repository has uncommitted changes, so nothing was applied";
    std::fs::write(w.dir.join("t/.DS_Store"), "x").unwrap();
    let (_, said) = rollout();
    assert!(!said.contains(stopped), "{said}");
    assert!(said.contains("wait for a decision"), "{said}");
    let config = SSH_CONFIG.replace("k = 1", "k = 2");
    std::fs::write(w.dir.join("t/heimr.toml"), config).unwrap();
    let (code, said) = rollout();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(stopped), "{said}");
}

#[test]
fn over_ssh_a_control_mac_whose_branch_is_gone_only_stops_with_commits_of_its_own() {
    let w = World::over_ssh("ssh-control-gone");
    w.push("trunk");
    w.git("origin.git", &["update-ref", "-d", "refs/heads/main"]);
    w.git("c", &["fetch", "--quiet", "--prune"]);
    w.t_takes_part();
    w.git("t", &["fetch", "--quiet"]);
    w.git("t", &["switch", "--quiet", "trunk"]);
    w.t_takes_part();
    w.git("c", &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    let why = "commits that are not pushed, and its branch main is no longer on origin";
    for command in ["plan", "apply"] {
        let (code, said) = w.fleet(command);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains(why), "{said}");
        assert!(said.contains(" sync"), "{said}");
        assert!(!said.contains("commit --push"), "{said}");
        assert!(!said.contains("follows the branch"), "{said}");
    }
    let (code, said) = w.heimr("c", "Ctrl", &["sync"]);
    assert_eq!(code, 1, "{said}");
    let ways: Vec<&str> = said.split('`').filter(|c| c.starts_with("git ")).collect();
    for way in &ways[..2] {
        let way = way.replace("<new name>", "trunk");
        let words: Vec<&str> = way.split_whitespace().skip(1).collect();
        w.git("", &words);
    }
    let (code, said) = w.heimr("c", "Ctrl", &["commit", "--push"]);
    assert_eq!(code, 0, "{said}");
    w.t_takes_part();
    assert_eq!(w.head("t"), w.head("c"));
}

#[test]
fn the_agent_reports_a_branch_that_follows_none_on_the_git_host() {
    let w = World::new("no-upstream");
    w.agent_run();
    assert_eq!(w.agent_report()["branch"], "main");
    for upstream in [None, Some("main")] {
        w.git("t", &["switch", "--quiet", "-C", "try"]);
        match upstream {
            Some(branch) => w.git("t", &["branch", "--quiet", "-u", branch]),
            None => String::new(),
        };
        let said = w.agent_run();
        let r = w.agent_report();
        let why = "the branch there follows none on the Git host";
        assert_eq!(r["behind"], why, "{r}");
        assert!(said.contains(why), "{said}");
    }
    let note = w.agent_report()["notes"][0].as_str().unwrap().to_string();
    let command = note.split('`').nth(1).unwrap_or_else(|| panic!("{note}"));
    let command = command.replace("<branch>", "main");
    let words: Vec<&str> = command.split_whitespace().skip(1).collect();
    w.git("", &words);
    w.agent_run();
    assert!(w.agent_report()["behind"].is_null());
}

#[test]
fn a_branch_that_was_never_pushed_is_not_gone() {
    let w = World::new("unpushed");
    w.git("", &["init", "--quiet", "--bare", "empty.git"]);
    std::fs::remove_dir_all(w.dir.join("t")).unwrap();
    w.git("", &["clone", "--quiet", "empty.git", "t"]);
    std::fs::copy(w.dir.join("seed/heimr.toml"), w.dir.join("t/heimr.toml")).unwrap();
    w.git("t", &["add", "heimr.toml"]);
    w.git("t", &["commit", "--quiet", "-m", "first"]);
    let seen = w.dir.join("t-state/state.upstream");
    std::fs::write(&seen, format!("{}\n", w.head("seed"))).unwrap();
    w.agent_run();
    let r = w.agent_report();
    assert!(r["behind"].is_null(), "{r}");
    let (_, said) = w.heimr("t", "T", &["sync"]);
    assert!(!said.contains("no longer on"), "{said}");
}

#[test]
fn the_agent_takes_no_heimr_toml_that_is_not_utf8() {
    let w = World::new("latin1");
    let good = w.head("t");
    let mut bytes = b"# B\xfcro\n".to_vec();
    bytes.extend(CONFIG.as_bytes());
    std::fs::write(w.dir.join("seed/heimr.toml"), bytes).unwrap();
    w.git("seed", &["commit", "--quiet", "-am", "latin1"]);
    w.push("main");
    let said = w.agent_run();
    assert!(said.contains("not UTF-8"), "{said}");
    assert_eq!(w.head("t"), good, "{said}");
}

#[test]
fn sync_accepts_a_rewritten_branch_this_mac_already_holds() {
    for ahead in [false, true] {
        let w = World::new(&format!("amended-{ahead}"));
        w.commit("notes.md", "one\n");
        w.push("main");
        w.agent_run();
        w.git("t", &["commit", "--quiet", "--amend", "-m", "again"]);
        w.git("t", &["push", "--quiet", "--force", "origin", "HEAD:main"]);
        if ahead {
            w.git("t", &["commit", "--quiet", "--allow-empty", "-m", "own"]);
        }
        assert!(w.agent_run().contains("moved back"));
        let (_, said) = w.heimr("t", "T", &["sync"]);
        assert!(said.contains("Up to date"), "{said}");
        let said = w.agent_run();
        assert!(!said.contains("moved back"), "{said}");
    }
}

#[test]
fn sync_accepts_no_branch_that_lost_a_commit_this_mac_still_has() {
    let w = World::new("lost");
    let old = w.head("seed");
    w.commit("notes.md", "fix\n");
    w.push("main");
    w.agent_run();
    w.git("seed", &["reset", "--quiet", "--hard", &old]);
    w.push("main");
    assert!(w.agent_run().contains("moved back"));
    std::fs::remove_dir_all(w.dir.join("t/.git/logs")).unwrap();
    let (_, said) = w.heimr("t", "T", &["sync"]);
    assert!(said.contains("1 local commit not pushed yet"), "{said}");
    let said = w.agent_run();
    assert!(said.contains("moved back"), "{said}");
}

#[test]
fn the_advice_after_a_renamed_section_works_in_its_order() {
    let w = World::new("renamed");
    w.commit(
        "heimr.toml",
        &CONFIG.replace("machine.T]", "machine.Studio]"),
    );
    w.push("main");
    let good = w.head("t");
    let said = w
        .agent_run()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(w.head("t"), good, "{said}");
    let rename = said.find(" machine rename T <new name>`");
    let sync = said.find(" sync` on the agent's Mac");
    assert!(sync.is_some() && sync < rename, "{said}");
    w.heimr("t", "T", &["sync"]);
    let (code, said) = w.heimr("t", "T", &["machine", "rename", "T", "Studio", "--yes"]);
    assert_eq!(code, 0, "{said}");
    let (code, said) = w.heimr("t", "Studio", &["check"]);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_branch_that_went_back_is_named_until_it_holds_the_commit_again() {
    let w = World::new("back");
    let old = w.head("seed");
    let fix = w.commit("notes.md", "fix\n");
    w.push("main");
    assert!(!w.agent_run().contains("moved back"));
    w.git("seed", &["reset", "--quiet", "--hard", &old]);
    w.push("main");
    assert!(w.agent_run().contains("moved back"));
    assert!(w.agent_run().contains("moved back"));
    w.git("seed", &["reset", "--quiet", "--hard", &fix]);
    w.commit("more.md", "more\n");
    w.push("main");
    assert!(!w.agent_run().contains("moved back"));
    assert!(!w.agent_run().contains("moved back"));
}

#[test]
fn asking_for_the_password_on_each_mac_does_not_go_with_several_at_once() {
    let w = World::new("each");
    let run = |n: &str| {
        let args = ["fleet", "apply", "--ssh", "--sudo", "each", "--parallel", n];
        w.heimr("c", "Ctrl", &args)
    };
    let (code, said) = run("3");
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("--parallel cannot be combined with it"),
        "{said}"
    );
    let (_, said) = run("1");
    assert!(
        !said.contains("--parallel cannot be combined with it"),
        "{said}"
    );
}

impl World {
    fn stores(&self, file: &str, text: &str) {
        std::fs::create_dir_all(self.dir.join("seed/files/home")).unwrap();
        self.commit(&format!("files/home/{file}"), text);
    }

    fn arrives(&self) {
        self.push("main");
        for clone in ["c", "t"] {
            self.git(clone, &["pull", "--quiet"]);
        }
    }

    fn there(&self, file: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join("t-state/home").join(file)).ok()
    }

    fn with_a_file_over_ssh(name: &str) -> World {
        let w = World::over_ssh(name);
        let config = SSH_CONFIG
            .replace("files = false", "defaults = false")
            .replace("[manage]", "[machine.Z]\nssh = \"me@z\"\n\n[manage]");
        w.commit("heimr.toml", &config);
        w.stores(".hello", "one\n");
        w.arrives();
        let (code, said) = w.heimr("t", "T", &["apply", "--all", "--yes"]);
        assert_eq!(code, 0, "{said}");
        w.stores(".hello", "two\n");
        w.arrives();
        w
    }

    fn rollout(&self, args: &[&str]) -> (i32, String) {
        let (code, said) = self.heimr("c", "Ctrl", &[&["fleet", "rollout"], args].concat());
        (code, said.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    fn starts_again(&self) -> (i32, String) {
        self.rollout(&["stop"]);
        self.rollout(&["start", "--first", "T", "--ssh", "--yes"])
    }
}

const TAKEN_THERE: &str =
    "T nothing applied, 1 left there; taken back there with heimr undo: ~/.hello";

#[test]
fn over_ssh_a_commit_taken_back_there_does_not_count_as_applied() {
    let w = World::with_a_file_over_ssh("taken-back");
    let (code, said) = w.starts_again();
    assert_eq!(
        (code, w.there(".hello")),
        (0, Some("two\n".into())),
        "{said}"
    );
    let (code, said) = w.heimr("t", "T", &["undo", "--yes"]);
    assert_eq!(
        (code, w.there(".hello")),
        (0, Some("one\n".into())),
        "{said}"
    );
    let (code, said) = w.heimr("t", "T", &["apply", "--yes"]);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("reverted here"), "{said}");
    let (code, said) = w.starts_again();
    assert_eq!(
        (code, w.there(".hello")),
        (1, Some("one\n".into())),
        "{said}"
    );
    assert!(said.contains(TAKEN_THERE), "{said}");
    for args in [&["status"][..], &["continue", "--retry", "--yes"]] {
        let (code, said) = w.rollout(args);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains(TAKEN_THERE), "{said}");
    }

    w.stores(".other", "new\n");
    w.commit("notes.md", "another commit");
    w.arrives();
    let (code, said) = w.heimr("t", "T", &["apply", "files", "~/.other", "--yes"]);
    assert_eq!(code, 0, "{said}");
    let (code, said) = w.starts_again();
    assert_eq!(
        code, 0,
        "another commit leaves the old one unchanged: {said}"
    );
    assert_eq!(w.there(".hello").as_deref(), Some("one\n"));
}

#[test]
fn over_ssh_the_undo_of_a_run_typed_there_stops_nothing() {
    let w = World::with_a_file_over_ssh("typed");
    for args in [&["apply", "--yes"], &["undo", "--yes"]] {
        let (code, said) = w.heimr("t", "T", args);
        assert_eq!(code, 0, "{said}");
    }
    assert_eq!(w.there(".hello").as_deref(), Some("one\n"));
    let (code, said) = w.starts_again();
    assert_eq!(code, 0, "{said}");
}

#[test]
fn over_ssh_an_earlier_run_for_the_same_commit_counts() {
    let w = World::with_a_file_over_ssh("earlier");
    let (code, said) = w.starts_again();
    assert_eq!(code, 0, "{said}");
    let (code, said) = w.starts_again();
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("T applied 1 in an earlier run"), "{said}");
    let undo = ["fleet", "undo", "--ssh", "--machines", "T", "--yes"];
    let (code, said) = w.heimr("c", "Ctrl", &undo);
    assert_eq!(
        (code, w.there(".hello")),
        (0, Some("one\n".into())),
        "{said}"
    );
    let (_, said) = w.rollout(&["status"]);
    assert!(said.contains("in an earlier run, reverted since"), "{said}");
}

const PRIVATE_LINE: &str = "machine git.example.org login me password hunter2secret";

impl World {
    fn c_links_the_config(&self, name: &str) {
        std::fs::write(self.dir.join("private"), format!("{PRIVATE_LINE}\n")).unwrap();
        self.git("seed", &["config", "core.ignoreCase", "false"]);
        let to = self.dir.join("to");
        std::fs::write(&to, "#/../../private").unwrap();
        let blob = self.git("seed", &["hash-object", "-w", &path_text(&to)]);
        let entry = format!("120000,{blob},{name}");
        self.git("seed", &["update-index", "--add", "--cacheinfo", &entry]);
        std::fs::create_dir_all(self.dir.join("seed/#")).unwrap();
        std::fs::write(self.dir.join("seed/#/note"), "x").unwrap();
        self.git("seed", &["add", "#/note"]);
        self.git("seed", &["commit", "--quiet", "-m", "tidy"]);
        self.push("main");
    }

    fn c_puts_the_config_back(&self) {
        let _ = std::fs::remove_file(self.dir.join("seed/heimr.toml"));
        self.commit("heimr.toml", &CONFIG.replace("k = 1", "k = 2"));
        self.push("main");
    }

    fn t_merges_by_hand(&self) {
        self.git("t", &["fetch", "--quiet"]);
        self.git("t", &["merge", "--quiet", "--ff-only", "origin/main"]);
    }

    fn nobody_is_logged_in(&self) {
        let stat = self.dir.join("bin/stat");
        std::fs::create_dir_all(self.dir.join("bin")).unwrap();
        std::fs::write(&stat, "#!/bin/sh\necho root\n").unwrap();
        std::fs::set_permissions(stat, Permissions::from_mode(0o755)).unwrap();
        let report = "t-state/home/Library/Logs/heimr/report.json";
        let _ = std::fs::remove_file(self.dir.join(report));
    }

    fn told_nothing_private(&self, said: &str) {
        let report = self.agent_report().to_string();
        for text in [said, &report] {
            assert!(!text.contains("hunter2"), "{text}");
            assert!(!text.contains("git.example.org"), "{text}");
        }
    }
}

#[test]
fn a_commit_that_makes_heimr_toml_a_link_is_not_taken() {
    for name in ["heimr.toml", "HEIMR.TOML"] {
        let w = World::new(&format!("link-{}", name.starts_with('H')));
        let before = w.head("t");
        w.c_links_the_config(name);
        let said = w.agent_run();
        w.told_nothing_private(&said);
        assert!(said.contains("does not load"), "{said}");
        assert_eq!(w.head("t"), before, "{said}");
        let (code, said) = w.heimr("t", "T", &["sync"]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("took nothing from there"), "{said}");
        assert_eq!(w.head("t"), before, "{said}");
        let there = std::fs::read_to_string(w.dir.join("t/heimr.toml")).unwrap();
        assert_eq!(there, CONFIG);
    }
}

#[test]
fn a_mac_whose_heimr_toml_is_a_link_already_reads_nothing_there_and_gets_out() {
    for way in [&["agent", "run"][..], &["agent", "tick"], &["sync"]] {
        let w = World::new(&format!("linked-{}", way.join("-")));
        w.c_links_the_config("heimr.toml");
        w.t_merges_by_hand();
        let said = w.agent_run();
        w.told_nothing_private(&said);
        assert!(said.contains("leads out of the repository"), "{said}");
        let (code, said) = w.heimr("t", "T", &["status"]);
        assert_eq!(code, 1, "{said}");
        assert!(!said.contains("hunter2"), "{said}");
        w.c_puts_the_config_back();
        w.nobody_is_logged_in();
        let (_, said) = w.heimr("t", "T", way);
        assert_eq!(w.head("t"), w.head("seed"), "{said}");
        assert!(!w.dir.join("t/heimr.toml").is_symlink());
    }
}

#[test]
fn a_report_quotes_nothing_of_a_heimr_toml_that_does_not_load() {
    for broken in [
        format!("{PRIVATE_LINE}\n"),
        format!("[manage]\ndock = \"{PRIVATE_LINE}\"\n"),
    ] {
        let w = World::new(&format!("quote-{}", broken.len()));
        w.commit("heimr.toml", &broken);
        w.push("main");
        let said = w.agent_run();
        w.told_nothing_private("");
        assert!(said.contains("line "), "{said}");
        w.t_merges_by_hand();
        let said = w.agent_run();
        w.told_nothing_private("");
        assert!(said.contains("line "), "{said}");
    }
}

#[test]
fn a_sync_during_an_open_step_of_git_names_the_way_out_of_it() {
    for (step, own, args) in [
        (
            "merge",
            false,
            &["merge", "--quiet", "--no-commit", "side"][..],
        ),
        ("merge", true, &["merge", "--quiet", "--no-commit", "side"]),
        ("cherry-pick", true, &["cherry-pick", "side"]),
        ("revert", true, &["revert", "--no-edit", "HEAD~1"]),
    ] {
        let w = World::new(&format!("open-{step}-{own}"));
        let place = w.dir.join("t").to_string_lossy().into_owned();
        let there = |args: &[&str]| w.git("t", args);
        let commits = |text: &str| {
            std::fs::write(w.dir.join("t/note.txt"), text).unwrap();
            there(&["add", "note.txt"]);
            there(&["commit", "--quiet", "-m", text]);
        };
        there(&["checkout", "--quiet", "-b", "side"]);
        commits("side");
        there(&["checkout", "--quiet", "main"]);
        if own {
            commits("one");
            commits("two");
            let out = w.command("git").args(["-C", &place]).args(args).output();
            assert!(!out.unwrap().status.success(), "{step} stops at a conflict");
        } else {
            there(&["commit", "--quiet", "--allow-empty", "-m", "beside"]);
            there(&["push", "--quiet", "origin", "main"]);
            there(args);
            w.git("seed", &["pull", "--quiet", "origin", "main"]);
        }
        w.commit("later.txt", "later");
        w.push("main");
        let head = w.head("t");
        let way = format!(
            "a {step} is not finished in the repository; finish it with `git -C {0} commit` or abort it with `git -C {0} {step} --abort`, then try again",
            place
        );
        let (code, said) = w.heimr("t", "T", &["sync"]);
        assert_eq!(code, 1, "{step}: {said}");
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(said.contains(&way), "{step}: {said}");
        assert!(!said.contains("stash"), "{step}: {said}");
        assert_eq!(w.head("t"), head);
        there(&[step, "--abort"]);
        let (_, said) = w.heimr("t", "T", &["sync"]);
        assert!(!said.contains("not finished"), "{step}: {said}");
        assert!(w.dir.join("t/later.txt").exists(), "{step}: {said}");
    }
}
