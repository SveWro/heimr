use crate::support::{load, setup_as};
use anyhow::Result;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::system::{Lock, Output, RealSystem, System};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct GitThrough {
    fake: FakeSystem,
    gitconfig: PathBuf,
}

impl GitThrough {
    fn real_git(&self, args: &[&str]) -> Result<Output> {
        self.fed_git(args, b"")
    }

    fn fed_git(&self, args: &[&str], input: &[u8]) -> Result<Output> {
        let mut child = Command::new("git")
            .args(args)
            .env("GIT_CONFIG_GLOBAL", &self.gitconfig)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let _ = child.stdin.take().unwrap().write_all(input);
        let o = child.wait_with_output()?;
        Ok(Output {
            code: o.status.code().unwrap_or(1),
            stdout: o.stdout,
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }
}

impl System for GitThrough {
    fn run(&self, cmd: &str, args: &[&str]) -> Result<Output> {
        if cmd == "git" {
            return self.real_git(args);
        }
        self.fake.run(cmd, args)
    }
    fn run_timeout(&self, cmd: &str, args: &[&str], secs: u64) -> Result<Output> {
        if cmd == "git" {
            return self.real_git(args);
        }
        self.fake.run_timeout(cmd, args, secs)
    }
    fn run_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
        if cmd == "git" {
            return self.real_git(args);
        }
        self.fake.run_env(cmd, args, env)
    }
    fn run_env_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        secs: u64,
    ) -> Result<Output> {
        if cmd == "git" {
            return self.real_git(args);
        }
        self.fake.run_env_timeout(cmd, args, env, secs)
    }
    fn run_inherit(&self, cmd: &str, args: &[&str]) -> Result<i32> {
        self.fake.run_inherit(cmd, args)
    }
    fn run_input(&self, cmd: &str, args: &[&str], input: &[u8]) -> Result<Output> {
        if cmd == "git" {
            return self.fed_git(args, input);
        }
        self.fake.run_input(cmd, args, input)
    }
    fn run_lines(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        each: &mut dyn FnMut(Option<&str>),
    ) -> Result<i32> {
        self.fake.run_lines(cmd, args, env, each)
    }
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        self.fake.read(path)
    }
    fn write(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        self.fake.write(path, data, mode)
    }
    fn append(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.fake.append(path, data)
    }
    fn remove(&self, path: &Path) -> Result<bool> {
        self.fake.remove(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        self.fake.rename(from, to)
    }
    fn try_lock(&self, path: &Path) -> Result<Option<Lock>> {
        self.fake.try_lock(path)
    }
    fn temp_file(&self, name: &str, data: &[u8], mode: u32) -> Result<PathBuf> {
        self.fake.temp_file(name, data, mode)
    }
    fn private_dir(&self, _base: &Path, name: &str) -> Result<PathBuf> {
        RealSystem.private_dir(&std::env::temp_dir(), name)
    }
    fn remove_private_dir(&self, path: &Path) -> Result<()> {
        RealSystem.remove_private_dir(path)
    }
    fn resolve(&self, path: &Path) -> PathBuf {
        self.fake.resolve(path)
    }
    fn mode_of(&self, path: &Path) -> Option<u32> {
        self.fake.mode_of(path)
    }
    fn exists(&self, path: &Path) -> bool {
        self.fake.exists(path)
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.fake.is_dir(path)
    }
    fn is_symlink(&self, path: &Path) -> bool {
        self.fake.is_symlink(path)
    }
    fn list_files(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        self.fake.list_files(dir)
    }
    fn list_dir(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        self.fake.list_dir(dir)
    }
    fn home(&self) -> PathBuf {
        self.fake.home()
    }
    fn cargo_home(&self) -> PathBuf {
        self.fake.cargo_home()
    }
    fn computer_name(&self) -> Result<String> {
        self.fake.computer_name()
    }
    fn temp_dir(&self) -> PathBuf {
        self.fake.temp_dir()
    }
}

fn git(dir: &Path, gitconfig: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", gitconfig)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn write_gitconfig(base: &Path) -> PathBuf {
    let path = base.join("gitconfig");
    std::fs::write(
        &path,
        "[user]\n\tname = T\n\temail = t@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
    )
    .unwrap();
    path
}

#[test]
fn check_staged_reads_the_staged_file_in_a_subfolder() {
    let base = std::env::temp_dir().join(format!("heimr-staged-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("root/mac")).unwrap();
    let gitconfig = write_gitconfig(&base);
    let root = base.join("root");
    let repo = root.join("mac");
    let good = "[machine.TestMac]\n\n[machine.Other]\n";
    let broken = "[machine.TestMac]\n\n[machine.Other]\nprofiles = [\"gone\"]\n";
    git(&root, &gitconfig, &["init", "--quiet"]);
    std::fs::write(repo.join("heimr.toml"), broken).unwrap();
    git(&root, &gitconfig, &["add", "mac/heimr.toml"]);
    std::fs::write(repo.join("heimr.toml"), good).unwrap();

    let fake = FakeSystem::new("TestMac");
    fake.add_file(&repo.join("heimr.toml"), good.as_bytes());
    let sys = GitThrough { fake, gitconfig };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let staged_text = sys
        .run(
            "git",
            &["-C", &repo.to_string_lossy(), "show", ":./heimr.toml"],
        )
        .unwrap();
    assert!(
        staged_text.stdout_str().contains("gone"),
        "the index holds the broken file"
    );
    let code = heimr::commands::check(&ctx, true).unwrap();
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(
        code, 1,
        "the staged heimr.toml names a missing profile, yet check --staged passes"
    );
}

#[test]
fn a_sync_that_brings_nothing_new_reads_the_mac_once() {
    let base = std::env::temp_dir().join(format!("heimr-once-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let gitconfig = write_gitconfig(&base);
    let config = "[machine.Air]\n\n[manage]\npackages = false\n\n[defaults.\"dev.t\"]\nk = 1\n";
    git(
        &base,
        &gitconfig,
        &["init", "--quiet", "--bare", "remote.git"],
    );
    git(
        &base,
        &gitconfig,
        &["clone", "--quiet", "remote.git", "repo"],
    );
    let repo = base.join("repo");
    std::fs::write(repo.join("heimr.toml"), config).unwrap();
    git(&repo, &gitconfig, &["add", "heimr.toml"]);
    git(&repo, &gitconfig, &["commit", "--quiet", "-m", "start"]);
    git(&repo, &gitconfig, &["push", "--quiet", "origin", "HEAD"]);
    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), config.as_bytes());
    let export = "defaults export dev.t -";
    fake.set_plist(
        export,
        &crate::support::dict(&[("k", crate::support::int(1))]),
    );
    let sys = GitThrough { fake, gitconfig };
    let ctx = Ctx::load(
        &sys,
        Some(repo),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let mut state = heimr::state::State::load(&sys, &ctx.state_path).unwrap();
    let code = heimr::repo::sync(&ctx, &mut state, heimr::merge::Prefer::Neither);
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(code.unwrap(), 0);
    let read = sys.fake.calls().iter().filter(|c| *c == export).count();
    assert_eq!(read, 1, "{:?}", sys.fake.calls());
}

#[test]
fn commit_stages_the_deletion_of_a_dropped_plist() {
    let base = std::env::temp_dir().join(format!("heimr-commit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("repo/terminal")).unwrap();
    let gitconfig = write_gitconfig(&base);
    let repo = base.join("repo");
    let before = "[machine.Air]\n\n[machine.Air.terminal]\nplist = \"terminal/Terminal.Air.plist\"\n\n[machine.Mini]\n\n[manage]\npackages = false\n\n[terminal]\nplist = \"terminal/Terminal.plist\"\n";
    let after = "[machine.Air]\n\n[machine.Mini]\n\n[manage]\npackages = false\n\n[terminal]\nplist = \"terminal/Terminal.plist\"\n";
    let plist =
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict/></plist>\n";
    std::fs::write(repo.join("heimr.toml"), before).unwrap();
    std::fs::write(repo.join("terminal/Terminal.plist"), plist).unwrap();
    std::fs::write(repo.join("terminal/Terminal.Air.plist"), plist).unwrap();
    git(&repo, &gitconfig, &["init", "--quiet"]);
    git(&repo, &gitconfig, &["add", "-A"]);
    git(&repo, &gitconfig, &["commit", "--quiet", "-m", "start"]);
    std::fs::write(repo.join("heimr.toml"), after).unwrap();
    std::fs::remove_file(repo.join("terminal/Terminal.Air.plist")).unwrap();

    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), after.as_bytes());
    fake.add_file(&repo.join("terminal/Terminal.plist"), plist);
    let sys = GitThrough {
        fake,
        gitconfig: gitconfig.clone(),
    };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither).unwrap();
    let status = git_out(&repo, &gitconfig, &["status", "--porcelain"]);
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        status.trim().is_empty(),
        "heimr commit left the repository dirty:\n{status}"
    );
}

#[test]
fn commit_refuses_an_identity_git_would_have_to_guess() {
    let base = std::env::temp_dir().join(format!("heimr-commit-ident-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("repo")).unwrap();
    let known = write_gitconfig(&base);
    let repo = base.join("repo");
    let after = "[machine.Air]\n\n[defaults.NSGlobalDomain]\nKeyRepeat = 2\n";
    std::fs::write(repo.join("heimr.toml"), "[machine.Air]\n").unwrap();
    git(&repo, &known, &["init", "--quiet"]);
    git(&repo, &known, &["add", "-A"]);
    git(&repo, &known, &["commit", "--quiet", "-m", "start"]);
    std::fs::write(repo.join("heimr.toml"), after).unwrap();
    let nameless = base.join("nameless");
    std::fs::write(
        &nameless,
        "[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
    )
    .unwrap();

    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), after.as_bytes());
    let sys = GitThrough {
        fake,
        gitconfig: nameless,
    };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let err = heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither).unwrap_err();
    let commits = git_out(&repo, &known, &["rev-list", "--count", "HEAD"]);
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        format!("{err:#}").contains("user.name or user.email"),
        "{err:#}"
    );
    assert_eq!(commits.trim(), "1");
}

fn git_out(dir: &Path, gitconfig: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", gitconfig)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn dropped_plist_case(tag: &str, machine: &str, written: &str, on_disk: &str) -> String {
    let base = std::env::temp_dir().join(format!("heimr-commit-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("repo/terminal")).unwrap();
    let gitconfig = write_gitconfig(&base);
    let repo = base.join("repo");
    let before = format!(
        "[machine.Air]\n\n[machine.\"{machine}\"]\n\n[machine.\"{machine}\".terminal]\nplist = \"{written}\"\n\n[manage]\npackages = false\n\n[terminal]\nplist = \"terminal/Terminal.plist\"\n"
    );
    let after = format!(
        "[machine.Air]\n\n[machine.\"{machine}\"]\n\n[manage]\npackages = false\n\n[terminal]\nplist = \"terminal/Terminal.plist\"\n"
    );
    let plist =
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict/></plist>\n";
    std::fs::write(repo.join("heimr.toml"), &before).unwrap();
    std::fs::write(repo.join("terminal/Terminal.plist"), plist).unwrap();
    std::fs::write(repo.join(on_disk), plist).unwrap();
    git(&repo, &gitconfig, &["init", "--quiet"]);
    git(&repo, &gitconfig, &["add", "-A"]);
    git(&repo, &gitconfig, &["commit", "--quiet", "-m", "start"]);
    std::fs::write(repo.join("heimr.toml"), &after).unwrap();
    std::fs::remove_file(repo.join(on_disk)).unwrap();

    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), after.as_bytes());
    fake.add_file(&repo.join("terminal/Terminal.plist"), plist);
    let sys = GitThrough {
        fake,
        gitconfig: gitconfig.clone(),
    };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither).unwrap();
    let status = git_out(&repo, &gitconfig, &["status", "--porcelain"]);
    let _ = std::fs::remove_dir_all(&base);
    status
}

#[test]
fn commit_stages_a_dropped_plist_of_a_machine_with_an_umlaut() {
    let status = dropped_plist_case(
        "umlaut",
        "Zürich",
        "terminal/Terminal.Zürich.plist",
        "terminal/Terminal.Zürich.plist",
    );
    assert!(
        status.trim().is_empty(),
        "heimr commit left the repository dirty:\n{status}"
    );
}

#[test]
fn commit_stages_a_dropped_plist_written_with_dot_slash() {
    let status = dropped_plist_case(
        "dotslash",
        "Mini",
        "./terminal/Terminal.Mini.plist",
        "terminal/Terminal.Mini.plist",
    );
    assert!(
        status.trim().is_empty(),
        "heimr commit left the repository dirty:\n{status}"
    );
}

#[test]
fn commit_stages_a_dropped_plist_with_a_plain_name_and_path() {
    let status = dropped_plist_case(
        "plain",
        "Mini",
        "terminal/Terminal.Mini.plist",
        "terminal/Terminal.Mini.plist",
    );
    assert!(
        status.trim().is_empty(),
        "heimr commit left the repository dirty:\n{status}"
    );
}

#[test]
fn commit_stages_the_casks_folder() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[tap]\nname = \"me/mac\"\nurl = \"ssh://x/y.git\"\n",
    );
    sys.add_file(
        Path::new("/repo/Casks/nova@12.rb"),
        b"cask \"nova@12\" do\nend\n",
    );
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output(
        "git -C /repo -c rebase.autoStash=false -c core.quotePath=false write-tree",
        0,
        "4b825dc\n",
    );
    sys.set_output("git -C /repo ls-files -- heimr.toml", 0, "");
    sys.set_output_prefix("git -C /repo diff --cached --raw", 0, "");
    sys.set_output("git -C /repo diff --cached --name-only", 0, "");
    sys.set_output(
        "git -C /repo add -- heimr.toml :(literal)Casks :(exclude,glob)**/.DS_Store",
        0,
        "",
    );
    let (ctx, _) = load(&sys);
    heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither).unwrap();
    let add = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("git -C /repo add --"))
        .expect("git add");
    assert!(add.contains(" :(literal)Casks"), "{add}");
}

#[test]
fn commit_message_from_toml_diff() {
    use heimr::repo::{commit_message, ensure_machine, toml_diff};
    let old: toml::Value = "a = 1\n[p]\nx = [1]\n".parse().unwrap();
    let new: toml::Value = "a = 2\n[p]\nx = [1, 2]\ny = 3\n".parse().unwrap();
    let mut out = Vec::new();
    toml_diff(&old, &new, "", &mut out);
    assert_eq!(out, vec!["a", "p.x", "p.y"]);
    let sys = setup_as("TestMac", "a = 2\n[p]\nx = [1, 2]\ny = 3\n");
    sys.set_output(
        "git -C /repo show HEAD:./heimr.toml",
        0,
        "a = 1\n[p]\nx = [1]\n",
    );
    let msg = commit_message(
        &sys,
        Path::new("/repo"),
        &[
            "heimr.toml".to_string(),
            "files/home/.zshrc".to_string(),
            "docs/catalog.md".to_string(),
        ],
        "docs/catalog.md",
    );
    assert_eq!(msg, "heimr: a, p.x, p.y, files/home/.zshrc");
    let staged = ["docs/home/.zshrc", "other.md"].map(String::from);
    let msg = commit_message(&sys, Path::new("/repo"), &staged, "other.md");
    assert_eq!(msg, "heimr: docs/home/.zshrc");
    let mut doc: toml_edit::DocumentMut = "[machine.A]\n".parse().unwrap();
    assert!(ensure_machine(&mut doc, "B"));
    assert!(doc.to_string().contains("[machine.B]"));
    assert!(!ensure_machine(&mut doc, "B"));
    let mut doc: toml_edit::DocumentMut = "[packages]\n".parse().unwrap();
    assert!(
        !ensure_machine(&mut doc, "B"),
        "no machines means shared only"
    );
}

#[test]
fn commit_takes_the_wallpaper_file_and_leaves_notes_and_finder_files() {
    let sys = setup_as(
        "Air",
        "wallpaper = { source = \"file\", path = \"wallpapers/hill.heic\" }\n\n[machine.Air]\n",
    );
    sys.add_file(Path::new("/repo/wallpapers/hill.heic"), b"picture");
    sys.add_file(Path::new("/repo/docs/notes.md"), b"mine\n");
    sys.add_file(Path::new("/repo/docs/catalog.md"), b"old\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x\n");
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output(
        "git -C /repo -c rebase.autoStash=false -c core.quotePath=false write-tree",
        0,
        "4b825dc\n",
    );
    sys.set_output("git -C /repo diff --cached --name-only", 0, "");
    let (ctx, _) = load(&sys);
    let _ = heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither);
    let add = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("git -C /repo add --"))
        .expect("git add");
    let words: Vec<&str> = add.split(' ').collect();
    assert!(words.contains(&":(literal)wallpapers/hill.heic"), "{add}");
    assert!(words.contains(&":(literal)docs/catalog.md"), "{add}");
    assert!(!words.contains(&":(literal)docs"), "{add}");
    assert!(add.ends_with(":(exclude,glob)**/.DS_Store"), "{add}");
}

#[test]
fn what_an_interrupted_write_left_is_no_uncommitted_change() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_output(
        "git -C /repo -c core.quotePath=false status --porcelain -z --no-renames --ignore-submodules=dirty --untracked-files=all -- :(literal)heimr.toml :(exclude,glob)**/.DS_Store",
        0,
        "?? files/home/..f1.heimr-67986-0\0?? .heimr.toml.tmp.heimr-67986-0\0?? files/home/.a b.heimr-67986-0\0?? files/home/.heimr-notes\0 D files/home/..f2.heimr-67986-0\0",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        heimr::repo::uncommitted(&ctx),
        ["files/home/.heimr-notes", "files/home/..f2.heimr-67986-0"]
    );
}

fn commit_managed(
    tag: &str,
    prepare: impl Fn(&Path, &Path, &FakeSystem),
) -> (anyhow::Result<i32>, String) {
    let base = std::env::temp_dir().join(format!("heimr-managed-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join("files/home/.vscode")).unwrap();
    let gitconfig = write_gitconfig(&base);
    let config = "[machine.Air]\n\n[manage]\npackages = false\n";
    std::fs::write(repo.join("heimr.toml"), config).unwrap();
    git(&repo, &gitconfig, &["init", "--quiet"]);
    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), config.as_bytes());
    for (rel, data) in [
        (".gitignore", "*.local\n.vscode/\n"),
        (".zshrc.local", "x\n"),
        (".vscode/settings.json", "{}\n"),
    ] {
        let path = repo.join("files/home").join(rel);
        std::fs::write(&path, data).unwrap();
        fake.add_file(&path, data.as_bytes());
    }
    prepare(&repo, &gitconfig, &fake);
    let sys = GitThrough {
        fake,
        gitconfig: gitconfig.clone(),
    };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let code = heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither);
    let held = git_out(&repo, &gitconfig, &["ls-tree", "-r", "--name-only", "HEAD"]);
    let _ = std::fs::remove_dir_all(&base);
    (code, held)
}

#[test]
fn commit_takes_managed_files_that_git_would_ignore() {
    let (code, held) = commit_managed("ignored", |repo, _, _| {
        std::fs::write(repo.join("files/home/.DS_Store"), b"finder").unwrap();
        std::fs::write(repo.join("notes.local"), b"mine").unwrap();
    });
    assert_eq!(code.unwrap(), 0);
    let held: Vec<&str> = held.lines().collect();
    assert_eq!(
        held,
        [
            "files/home/.gitignore",
            "files/home/.vscode/settings.json",
            "files/home/.zshrc.local",
            "heimr.toml"
        ]
    );
}

#[test]
fn commit_refuses_a_managed_file_a_root_gitignore_hides() {
    let (code, held) = commit_managed("rootignore", |repo, _, fake| {
        std::fs::write(repo.join(".gitignore"), "*.secret\n").unwrap();
        let p = repo.join("files/home/.token.secret");
        std::fs::write(&p, "TOKEN\n").unwrap();
        fake.add_file(&p, b"TOKEN\n");
    });
    let err = code.expect_err("a root-ignored managed file is not force-committed");
    assert!(err.to_string().contains(".token.secret"), "{err}");
    let rule = "the rule *.secret in .gitignore";
    assert!(err.to_string().contains(rule), "{err}");
    assert!(!err.to_string().contains("a .git of its own"), "{err}");
    assert!(!held.contains(".token.secret"), "{held}");
}

#[test]
fn commit_names_managed_files_that_git_leaves_out() {
    let (code, held) = commit_managed("nested", |repo, gitconfig, fake| {
        let inner = repo.join("files/home/.plugin");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("init.lua"), b"x\n").unwrap();
        fake.add_file(&inner.join("init.lua"), b"x\n");
        git(&inner, gitconfig, &["init", "--quiet"]);
        git(&inner, gitconfig, &["add", "-A"]);
        git(&inner, gitconfig, &["commit", "--quiet", "-m", "start"]);
    });
    let err = code.expect_err("the folder is missing from the commit");
    assert!(err.to_string().contains("files/home/.plugin"), "{err}");
    assert_eq!(held, "");
}

#[test]
fn commit_takes_the_last_dotfile_along_when_its_folder_is_gone() {
    let base = std::env::temp_dir().join(format!("heimr-commit-gone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join("files/home")).unwrap();
    let gitconfig = write_gitconfig(&base);
    let config = "[machine.Air]\n\n[manage]\npackages = false\n";
    std::fs::write(repo.join("heimr.toml"), config).unwrap();
    std::fs::write(repo.join("files/home/.zshrc"), "x\n").unwrap();
    git(&repo, &gitconfig, &["init", "--quiet"]);
    git(&repo, &gitconfig, &["add", "-A"]);
    git(&repo, &gitconfig, &["commit", "--quiet", "-m", "start"]);
    std::fs::remove_dir_all(repo.join("files")).unwrap();

    let fake = FakeSystem::new("Air");
    fake.add_file(&repo.join("heimr.toml"), config.as_bytes());
    let sys = GitThrough {
        fake,
        gitconfig: gitconfig.clone(),
    };
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let open = heimr::repo::uncommitted(&ctx);
    heimr::repo::commit(&ctx, None, false, heimr::merge::Prefer::Neither).unwrap();
    let status = git_out(&repo, &gitconfig, &["status", "--porcelain"]);
    let left = git_out(&repo, &gitconfig, &["ls-files"]);
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(open, ["files/home/.zshrc"]);
    assert_eq!(status, "");
    assert_eq!(left, "heimr.toml\n");
}
