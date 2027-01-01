use heimr::base::stamped;
use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const OFF: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n";

const DOMAIN: &str = "dev.heimr.baselivetest";

struct Room {
    dir: PathBuf,
}

fn values(k: usize) -> String {
    format!("[defaults.\"{DOMAIN}\"]\nk = {k}\n")
}

fn config() -> String {
    format!("[machine.Boss]\ncontrol = true\n\n[machine.Air]\n\n[machine.Mini]\n\n{OFF}")
}

fn read(o: Output) -> (i32, String) {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code().unwrap_or(-1), text)
}

impl Room {
    fn new(name: &str) -> Room {
        let dir = std::env::temp_dir().join(format!("heimr-base-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["bin", "home", "common"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = std::fs::canonicalize(dir).unwrap();
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n",
        )
        .unwrap();
        let room = Room { dir };
        room.is_called("Boss");
        room.git("common", &["init", "--quiet"]);
        room
    }

    fn is_called(&self, name: &str) {
        let scutil = self.dir.join("bin/scutil");
        std::fs::write(&scutil, format!("#!/bin/sh\necho {name}\n")).unwrap();
        std::fs::set_permissions(&scutil, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn stub_defaults(&self) {
        let (stub, kept) = (self.dir.join("bin/defaults"), self.at("value"));
        std::fs::write(&kept, "1").unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n'export {DOMAIN}') echo \"<plist version=\\\"1.0\\\"><dict><key>k</key><integer>$(cat '{kept}')</integer></dict></plist>\" ;;\n'write {DOMAIN}') echo \"$5\" > '{kept}' ;;\n*) exit 1 ;;\nesac\n"
        );
        std::fs::write(&stub, script).unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn with_project(name: &str) -> Room {
        let room = Room::new(name);
        room.write_base(&values(1));
        room.project("office");
        room.ok(&["projects", "base", "office", &room.at("common")]);
        room
    }

    fn updated(name: &str) -> Room {
        let room = Room::with_project(name);
        room.ok(&["projects", "update-base", "--yes"]);
        room
    }

    fn project(&self, name: &str) {
        std::fs::create_dir_all(self.dir.join(name)).unwrap();
        self.git(name, &["init", "--quiet"]);
        self.commit(name, "heimr.toml", &config());
        self.ok(&["projects", "add", &self.at(name)]);
    }

    fn at(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        let bin = self.dir.join("bin");
        c.current_dir(self.dir.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
            )
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env("LC_ALL", "en_US.UTF-8")
            .env("TERM", "xterm-256color")
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        c
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let mut c = self.command("git");
        let (code, said) = read(
            c.arg("-C")
                .arg(self.dir.join(cwd))
                .args(args)
                .output()
                .unwrap(),
        );
        assert_eq!(code, 0, "git {args:?}: {said}");
        said.trim().to_string()
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let mut c = self.command(env!("CARGO_BIN_EXE_heimr"));
        read(c.args(args).output().unwrap())
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, said) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {said}");
        said
    }

    fn on(&self, repo: &str, machine: &str, args: &[&str]) -> (i32, String) {
        let (repo, state) = (self.at(repo), self.at(&format!("{repo}-state/state.json")));
        let mut all = vec!["--repo", &repo, "--machine", machine, "--state", &state];
        all.extend(args);
        self.run(&all)
    }

    fn in_terminal(&self, args: &[&str], answers: &[(&str, &str)]) -> (i32, String) {
        self.while_asked(args, answers, &|| ())
    }

    fn while_asked(
        &self,
        args: &[&str],
        answers: &[(&str, &str)],
        act: &dyn Fn(),
    ) -> (i32, String) {
        let mut child = self
            .command("/usr/bin/script")
            .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_heimr")])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let mut said = Vec::new();
        for (shown, answer) in answers {
            let mut byte = [0];
            while !String::from_utf8_lossy(&said).contains(shown) {
                let read = output.read(&mut byte).unwrap();
                assert_eq!(read, 1, "{shown}: {}", String::from_utf8_lossy(&said));
                said.push(byte[0]);
            }
            act();
            input.write_all(answer.as_bytes()).unwrap();
        }
        output.read_to_end(&mut said).unwrap();
        let code = child.wait().unwrap().code().unwrap_or(-1);
        drop(input);
        (code, String::from_utf8_lossy(&said).into_owned())
    }

    fn commit(&self, repo: &str, file: &str, text: &str) -> String {
        std::fs::write(self.dir.join(repo).join(file), text).unwrap();
        self.git(repo, &["add", "--", file]);
        self.git(repo, &["commit", "--quiet", "-m", file]);
        self.head(repo)
    }

    fn write_base(&self, text: &str) -> String {
        self.commit("common", "base.toml", text)
    }

    fn head(&self, repo: &str) -> String {
        self.git(repo, &["rev-parse", "HEAD"])
    }

    fn file(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.join(path)).unwrap()
    }

    fn update(&self) -> (i32, String) {
        self.run(&["projects", "update-base", "--yes"])
    }

    fn origin(&self) {
        self.git("", &["init", "--quiet", "--bare", "origin.git"]);
        self.git(
            "office",
            &["remote", "add", "origin", &self.at("origin.git")],
        );
        self.git("office", &["push", "--quiet", "-u", "origin", "main"]);
        let there = self.at("origin.git");
        self.git("", &["clone", "--quiet", &there, "air"]);
        self.git("", &["clone", "--quiet", &there, "other"]);
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_base_is_copied_from_its_commit_into_one_commit_of_the_project() {
    let room = Room::with_project("copy");
    let source = room.head("common");
    std::fs::write(room.dir.join("common/other.txt"), "x").unwrap();
    std::fs::write(room.dir.join("office/notes.txt"), "x").unwrap();
    room.git("office", &["add", "notes.txt"]);
    let before = room.head("office");
    let said = room.ok(&["projects", "update-base", "--yes"]);
    let short = &source[..10];
    assert!(
        said.contains("PROJECT  BASE        CHANGE\noffice   "),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "{short}  first copy; defaults; requires heimr 0.4.0"
        )),
        "{said}"
    );
    assert!(said.contains("an older heimr ignores base.toml"), "{said}");
    assert!(said.contains("nothing was pushed or applied"), "{said}");
    assert_eq!(room.file("office/base.toml"), stamped(&source, &values(1)));
    assert!(room
        .file("office/heimr.toml")
        .contains("[heimr]\nrequires = \"0.4.0\"\n"));
    assert_eq!(room.git("office", &["rev-parse", "HEAD^"]), before);
    assert_eq!(
        room.git("office", &["show", "--name-only", "--format=%s", "HEAD"]),
        format!("heimr: add base.toml from commit {short}\n\nbase.toml\nheimr.toml")
    );
    assert_eq!(
        room.git("office", &["status", "--porcelain"]),
        "A  notes.txt",
        "what else was staged remains staged"
    );
    let (code, said) = room.on("office", "Air", &["check"]);
    assert_eq!(code, 0, "{said}");
    let after = room.head("office");
    let said = room.ok(&["projects", "update-base", "--yes"]);
    assert!(said.contains("1 project is up to date"), "{said}");
    assert_eq!(room.head("office"), after);
}

#[test]
fn a_later_commit_that_leaves_the_base_alone_changes_nothing() {
    let room = Room::updated("later");
    let after = room.head("office");
    room.commit("common", "other.txt", "x");
    let said = room.ok(&["projects", "update-base", "--yes"]);
    assert!(said.contains("up to date"), "{said}");
    assert_eq!(room.head("office"), after);
    let list = room.ok(&["projects", "list"]);
    assert!(!list.contains("base is at"), "{list}");
}

#[test]
fn nothing_is_written_without_a_yes() {
    let room = Room::with_project("ask");
    let before = room.head("office");
    let (code, said) = room.run(&["projects", "update-base", "office"]);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("heimr projects update-base office --yes"),
        "{said}"
    );
    let (code, said) = room.in_terminal(&["projects", "update-base"], &[("n no", "n\n")]);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("Commit this into 1 project? y yes, n no"),
        "{said}"
    );
    assert_eq!(room.head("office"), before);
    assert_eq!(room.git("office", &["status", "--porcelain"]), "");
    let (code, said) = room.in_terminal(&["projects", "update-base"], &[("n no", "y\n")]);
    assert_eq!(code, 0, "{said}");
    assert_ne!(room.head("office"), before);
}

#[test]
fn each_project_can_have_a_base_of_its_own_and_pick_chooses_among_them() {
    let room = Room::with_project("several");
    room.project("film");
    room.project("alone");
    std::fs::create_dir_all(room.dir.join("common/film")).unwrap();
    room.commit("common", "film/base.toml", &values(5));
    room.ok(&["projects", "base", "film", &room.at("common/film")]);
    let before = room.head("film");
    let (code, said) = room.in_terminal(
        &["projects", "update-base"],
        &[("n no", "p\n"), ("esc cancel", " \r")],
    );
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("2 projects? y yes, p pick, n no"), "{said}");
    assert_eq!(room.head("film"), before, "{said}");
    assert!(room.file("office/base.toml").contains("k = 1"));
    room.ok(&["projects", "update-base", "film", "--yes"]);
    assert!(room.file("film/base.toml").contains("k = 5"));
    assert!(!room.dir.join("alone/base.toml").exists());
    let (code, said) = room.run(&["projects", "update-base", "alone"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("alone has no base"), "{said}");
}

#[test]
fn an_unknown_project_is_not_found_wherever_it_is_named() {
    let room = Room::with_project("unknown");
    let common = room.at("common");
    for (args, wants) in [
        (&["projects", "remove", "nope"][..], 4),
        (&["projects", "base", "nope", &common], 4),
        (&["projects", "base", "nope", "--none"], 4),
        (&["projects", "update-base", "nope"], 4),
        (&["--project", "nope", "status"], 2),
    ] {
        let (code, said) = room.run(args);
        assert_eq!(code, wants, "{args:?}: {said}");
        assert!(said.contains("there is no project nope"), "{said}");
    }
}

#[test]
fn only_a_committed_and_clean_base_in_a_folder_of_its_own_is_taken() {
    let room = Room::new("source");
    room.project("office");
    let refused = |folder: &str, why: &str| {
        let (code, said) = room.run(&["projects", "base", "office", &room.at(folder)]);
        assert_ne!(code, 0, "{said}");
        assert!(said.contains(why), "{why}: {said}");
        assert!(!room
            .file("home/Library/Application Support/heimr/projects.json")
            .contains("bases"));
    };
    refused("nowhere", "there is no folder");
    refused("home", "is not in a Git repository with a commit");
    refused("common", "is not in a Git repository with a commit");
    room.commit("common", "other.txt", "x");
    refused("common", "no base.toml is committed");
    std::fs::write(room.dir.join("common/base.toml"), values(1)).unwrap();
    refused("common", "no base.toml is committed");
    room.write_base("[files]\ndir = \"x\"\n");
    refused("common", "base.toml contains [files]");
    room.write_base("[dock]\nautohide = true\n");
    refused("common", "dock.autohide: unknown key");
    room.write_base(&format!(
        "[defaults.x]\ntoken = \"ghp_{}\"\n",
        "a1B2".repeat(9)
    ));
    refused("common", "base.toml:2: ");
    room.write_base("[appearance]\naccent = \"turquoise\"\n");
    refused("common", "base: appearance accent \"turquoise\"");
    let odd = "[apps.Stats]\ndomain = \"dev.stats\"\nprocess = \"../Stats\"\n";
    room.write_base(odd);
    refused("common", "base: apps.Stats process \"../Stats\"");
    room.write_base("[packages]\nformulae = [\"JQ\"]\n");
    refused("common", "base: package name \"JQ\" has capital letters");
    room.write_base("[dock]\nleft = [\"Safari\"]\n");
    refused("common", "base: dock entry \"Safari\"");
    room.write_base(&stamped(&room.head("common"), &values(1)));
    refused("common", "is a copy that heimr projects update-base wrote");
    room.write_base(&values(1));
    std::fs::write(room.dir.join("common/base.toml"), values(2)).unwrap();
    refused("common", "has changes that are not committed");
    room.commit("common", "heimr.toml", &config());
    refused(
        "common",
        "heimr would take the base.toml next to it for a copy",
    );
    std::fs::create_dir_all(room.dir.join("common/linked")).unwrap();
    symlink("../base.toml", room.dir.join("common/linked/base.toml")).unwrap();
    room.git("common", &["add", "linked"]);
    room.git("common", &["commit", "--quiet", "-m", "link"]);
    refused("common/linked", "symbolic link");
}

#[test]
fn a_base_that_becomes_dirty_after_its_assignment_is_not_copied() {
    let room = Room::with_project("dirty-source");
    std::fs::write(room.dir.join("common/base.toml"), values(9)).unwrap();
    let before = room.head("office");
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("office is left out: base.toml in"), "{said}");
    assert_eq!(room.head("office"), before);
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains("no copy yet"), "{list}");
    assert!(list.contains("changes that are not committed"), "{list}");
}

#[test]
fn a_project_that_is_not_ready_is_left_out_with_the_reason() {
    let room = Room::updated("busy");
    room.write_base(&values(2));
    let left = |why: &str| {
        let before = room.git("office", &["status", "--porcelain"]);
        let head = room.head("office");
        let (code, said) = room.update();
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("office is left out: "), "{said}");
        assert!(said.contains(why), "{why}: {said}");
        assert_eq!(room.head("office"), head);
        assert_eq!(room.git("office", &["status", "--porcelain"]), before);
    };
    let copy = room.file("office/base.toml");
    std::fs::write(room.dir.join("office/base.toml"), format!("{copy}# x\n")).unwrap();
    left("base.toml has changes there that are not committed");
    room.git("office", &["add", "base.toml"]);
    left("base.toml has changes there that are not committed");
    room.git("office", &["rm", "--quiet", "--cached", "base.toml"]);
    room.git("office", &["reset", "--quiet", "--hard"]);

    room.git("office", &["checkout", "--quiet", "-b", "side", "HEAD^"]);
    room.commit("office", "side.txt", "x");
    room.git("office", &["checkout", "--quiet", "main"]);
    room.git(
        "office",
        &["merge", "--quiet", "--no-commit", "--no-ff", "side"],
    );
    left("a merge is not finished there");
    room.git("office", &["merge", "--abort"]);
    room.git("office", &["checkout", "--quiet", "--detach"]);
    left("HEAD is detached there");
    room.git("office", &["checkout", "--quiet", "main"]);
    std::fs::create_dir_all(room.dir.join("office/.git/rebase-merge")).unwrap();
    left("a rebase is not finished there");
    std::fs::remove_dir(room.dir.join("office/.git/rebase-merge")).unwrap();

    let named = room.file("gitconfig");
    std::fs::write(room.dir.join("gitconfig"), "").unwrap();
    left("no user.name or user.email");
    std::fs::write(room.dir.join("gitconfig"), named).unwrap();

    std::fs::remove_file(room.dir.join("office/base.toml")).unwrap();
    symlink("heimr.toml", room.dir.join("office/base.toml")).unwrap();
    room.git("office", &["add", "base.toml"]);
    room.git("office", &["commit", "--quiet", "-m", "link"]);
    left("a symbolic link or not a plain file");
    assert!(!room.file("office/heimr.toml").contains("k = 2"));
    room.git("office", &["reset", "--quiet", "--hard", "HEAD^"]);
    for name in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        room.git("office", &["tag", name]);
    }
    assert_eq!(room.update().0, 0);
}

#[test]
fn requires_is_only_written_where_it_is_missing_or_older() {
    for (has, wants) in [
        (Some("0.2.0"), "requires = \"0.4.0\""),
        (Some("0.4.0"), "requires = \"0.4.0\""),
        (Some("99.0.0"), "requires = \"99.0.0\""),
        (None, "requires = \"0.4.0\""),
    ] {
        let room = Room::with_project(&format!("requires-{}", has.unwrap_or("none")));
        if let Some(has) = has {
            let text = format!("[heimr]\nrequires = \"{has}\" # why\n\n{}", config());
            room.commit("office", "heimr.toml", &text);
        }
        let (code, said) = room.update();
        assert_eq!(code, 0, "{said}");
        let raises = matches!(has, None | Some("0.2.0"));
        assert_eq!(said.contains("[heimr] requires becomes"), raises, "{said}");
        let now = room.file("office/heimr.toml");
        assert!(now.contains(wants), "{now}");
        assert_eq!(now.contains("# why"), has.is_some(), "{now}");
        assert_eq!(now.matches("requires").count(), 1, "{now}");
    }
    let room = Room::with_project("requires-bad");
    let text = format!("[heimr]\nrequires = \"soon\"\n\n{}", config());
    room.commit("office", "heimr.toml", &text);
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("requires = \"soon\" is not a version"),
        "{said}"
    );
}

#[test]
fn uncommitted_changes_in_heimr_toml_only_matter_when_requires_is_raised() {
    let room = Room::with_project("open-config");
    let open = format!("{}\n{}", config(), values(3));
    std::fs::write(room.dir.join("office/heimr.toml"), &open).unwrap();
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("heimr.toml needs requires = \"0.4.0\""),
        "{said}"
    );
    assert_eq!(room.file("office/heimr.toml"), open);
    room.git("office", &["checkout", "--quiet", "heimr.toml"]);
    assert_eq!(room.update().0, 0);
    room.write_base(&values(2));
    let open = format!("{}\n{}", room.file("office/heimr.toml"), values(3));
    std::fs::write(room.dir.join("office/heimr.toml"), &open).unwrap();
    let (code, said) = room.update();
    assert_eq!(code, 0, "{said}");
    assert_eq!(room.file("office/heimr.toml"), open);
    assert_eq!(
        room.git("office", &["status", "--porcelain"]),
        "M heimr.toml",
        "only base.toml is in the commit"
    );
}

#[test]
fn a_commit_that_a_hook_refuses_leaves_the_project_as_it_was() {
    let room = Room::with_project("hook");
    let hook = room.dir.join("office/.git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho not today >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let before = (room.head("office"), room.file("office/heimr.toml"));
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("not today"), "{said}");
    assert_eq!(
        (room.head("office"), room.file("office/heimr.toml")),
        before
    );
    assert!(!room.dir.join("office/base.toml").exists());
    assert_eq!(room.git("office", &["status", "--porcelain"]), "");
}

#[test]
fn a_base_git_was_told_not_to_mention_is_never_replaced() {
    let room = Room::with_project("hidden");
    room.git("office", &["config", "status.showUntrackedFiles", "no"]);
    std::fs::write(room.dir.join("office/base.toml"), "# mine\n").unwrap();
    let before = room.head("office");
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("base.toml has changes there that are not committed"),
        "{said}"
    );
    assert!(!said.contains("checkout"), "{said}");
    assert_eq!(room.file("office/base.toml"), "# mine\n");
    assert_eq!(room.head("office"), before);
}

#[test]
fn a_copy_checked_out_with_other_line_ends_is_the_same_copy() {
    let room = Room::updated("line-ends");
    room.commit("office", ".gitattributes", "* text=auto eol=crlf\n");
    let fresh = || {
        for file in ["base.toml", "heimr.toml"] {
            std::fs::remove_file(room.dir.join("office").join(file)).unwrap();
        }
        room.git("office", &["checkout", "--", "."]);
        assert!(room.file("office/base.toml").contains("\r\n"));
    };
    let clean = || assert_eq!(room.git("office", &["status", "--porcelain"]), "");
    fresh();
    let head = room.head("office");
    for _ in 0..2 {
        let (code, said) = room.update();
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("office already has the base from"), "{said}");
        assert_eq!(room.head("office"), head);
        clean();
    }

    room.commit("office", "heimr.toml", &config());
    fresh();
    let hook = room.dir.join("office/.git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(room.file("office/base.toml").contains("\r\n"));
    clean();
    std::fs::remove_file(&hook).unwrap();
    room.write_base(&values(2));
    let (code, said) = room.update();
    assert_eq!(code, 0, "{said}");
    assert!(room.file("office/base.toml").contains("k = 2"));
    clean();
}

#[test]
fn a_base_with_a_package_homebrew_does_not_know_is_refused() {
    let room = Room::with_project("unknown-package");
    let index = room
        .dir
        .join("home/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let payload =
        r#"{"formulae":{"jq":{},"ripgrep":{}},"casks":{},"formula_aliases":{"rg":"ripgrep"}}"#;
    let text = serde_json::json!({ "payload": payload }).to_string();
    std::fs::write(index, text).unwrap();
    room.write_base("[packages]\nformulae = [\"jqq\", \"rg\"]\n");
    let head = room.head("office");
    let common = room.at("common");
    for args in [
        &["projects", "update-base", "--yes"][..],
        &["projects", "base", "office", &common][..],
    ] {
        let (code, said) = room.run(args);
        assert_ne!(code, 0, "{said}");
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        let why = "base: formula jqq is not in the Homebrew index";
        assert!(said.contains(why), "{said}");
        assert!(!said.contains("formula rg"), "{said}");
    }
    assert_eq!(room.head("office"), head);
    room.write_base("[packages]\nformulae = [\"jq\", \"rg\", \"someone/tap/tool\"]\n");
    let (code, said) = room.update();
    assert_eq!(code, 0, "{said}");
}

#[test]
fn an_edit_of_the_copy_that_is_not_committed_comes_with_the_way_back() {
    let room = Room::updated("way-back");
    let copy = room.file("office/base.toml");
    let edited = copy.replace("k = 1", "k = 7");
    let way = format!(
        "`git -C {} checkout HEAD -- base.toml` restores the committed file",
        room.at("office")
    );
    let commands = [
        &["--project", "office", "check"][..],
        &["--project", "office", "commit"][..],
        &["projects", "update-base", "--yes"][..],
        &["projects", "base", "office", "--none", "--yes"][..],
    ];
    let told = |args: &[&str]| {
        let (code, said) = room.run(args);
        assert_ne!(code, 0, "{args:?}: {said}");
        said.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains(&way)
    };
    std::fs::write(room.dir.join("office/base.toml"), &edited).unwrap();
    for args in commands {
        assert!(told(args), "{args:?}");
    }
    room.git("office", &["add", "base.toml"]);
    assert!(told(commands[0]));
    room.git("office", &["checkout", "HEAD", "--", "base.toml"]);
    assert_eq!(room.file("office/base.toml"), copy);
    room.ok(commands[0]);
    room.commit("office", "base.toml", &edited);
    assert!(!told(commands[0]));
}

#[test]
fn a_project_that_changes_while_heimr_asks_is_left_alone() {
    let room = Room::with_project("meanwhile");
    let args = ["projects", "update-base"];
    let answer = [("n no", "y\n")];
    let (code, said) = room.while_asked(&args, &answer, &|| {
        room.commit(
            "office",
            "heimr.toml",
            &format!("{}\n{}", config(), values(4)),
        );
    });
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("changed while this command was"), "{said}");
    assert!(!room.dir.join("office/base.toml").exists());
    assert!(!room.file("office/heimr.toml").contains("requires"));
}

#[test]
fn this_version_still_writes_where_requires_names_the_one_the_base_needs() {
    let room = Room::updated("writes");
    room.is_called("Air");
    room.stub_defaults();
    let (code, said) = room.on("office", "Air", &["capture", "--yes"]);
    assert_eq!(code, 0, "{said}");
    let newer = room.file("office/heimr.toml").replace("0.4.0", "99.0.0");
    room.commit("office", "heimr.toml", &newer);
    let (code, said) = room.on("office", "Air", &["capture", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("needs heimr 99.0.0 or newer"), "{said}");
}

#[test]
fn a_base_the_project_cannot_load_is_not_copied() {
    let room = Room::with_project("clash");
    let app = |domain: &str| format!("[apps.Notes]\ndomain = \"{domain}\"\n");
    room.commit(
        "office",
        "heimr.toml",
        &format!("{}\n[apps.Notes.values]\nk = 1\n", config()),
    );
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("with this base the configuration of"),
        "{said}"
    );
    room.write_base(&app("dev.notes"));
    assert_eq!(room.update().0, 0);
    room.write_base(&values(1));
    let before = room.head("office");
    assert_eq!(room.update().0, 1);
    assert_eq!(room.head("office"), before);
}

#[test]
fn a_base_that_resets_what_it_sets_is_not_copied() {
    let room = Room::with_project("resets");
    let look = "[appearance]\naccent = \"red\"\n";
    let reset = "[defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n";
    let managed = config().replace("appearance = false\n", "");
    room.commit("office", "heimr.toml", &managed);
    room.write_base(look);
    assert_eq!(room.update().0, 0);
    let before = room.head("office");
    room.write_base(&format!("{look}\n{reset}"));
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("NSGlobalDomain AppleAccentColor is reset in base and set by"),
        "{said}"
    );
    assert_eq!(room.head("office"), before);
    room.write_base(reset);
    assert_eq!(room.update().0, 0);
}

#[test]
fn a_copy_newer_than_the_base_on_this_mac_is_kept() {
    let room = Room::updated("older");
    room.write_base(&values(2));
    assert_eq!(room.update().0, 0);
    room.git("common", &["reset", "--quiet", "--hard", "HEAD^"]);
    let head = room.head("office");
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("newer than the base here"), "{said}");
    assert_eq!(room.head("office"), head);
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains("newer than the base here"), "{list}");
}

const UPDATE_ALL: [&str; 3] = ["projects", "update-base", "--yes"];

#[test]
fn a_copy_from_a_commit_the_base_here_does_not_have_is_replaced_only_after_a_question() {
    let room = Room::with_project("unpulled");
    let common = room.at("common");
    room.git("", &["clone", "--quiet", &common, "unpulled"]);
    let newer = room.write_base(&values(2));
    assert_eq!(room.update().0, 0);
    room.ok(&["projects", "base", "office", &room.at("unpulled")]);
    let head = room.head("office");
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains(", not known to the base here"), "{list}");
    assert!(!list.contains("copies the current base"), "{list}");
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    let why = format!(
        "office is left out: its copy comes from commit {}, which the repository of the base does not have on this Mac",
        &newer[..10]
    );
    assert!(said.contains(&why), "{said}");
    assert!(said.contains("up to date first"), "{said}");
    for answer in ["\n", "n\n"] {
        let (code, said) = room.in_terminal(&UPDATE_ALL, &[("n no", answer)]);
        assert_eq!(code, 2, "{said}");
        assert!(said.contains("office keeps its copy"), "{said}");
        assert_eq!(room.head("office"), head);
    }
    room.git("unpulled", &["pull", "--quiet"]);
    let said = room.ok(&UPDATE_ALL);
    assert!(said.contains("already has the base from"), "{said}");

    room.git("unpulled", &["reset", "--quiet", "--hard", "HEAD^"]);
    let (code, said) = room.in_terminal(&UPDATE_ALL, &[("n no", "y\n")]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("newer than the base here"), "{said}");
    assert!(room.file("office/base.toml").ends_with(&values(1)));
}

#[test]
fn a_rewritten_base_and_another_base_ask_and_a_merge_does_not() {
    let room = Room::updated("rewritten");
    std::fs::write(room.dir.join("common/base.toml"), values(5)).unwrap();
    room.git(
        "common",
        &["commit", "--quiet", "--amend", "-a", "-m", "new"],
    );
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("which is not in the history of the base here, because that history was rewritten or the copy comes from another branch; run `heimr projects update-base` in a terminal"),
        "{said}"
    );
    assert!(!said.contains("up to date first"), "{said}");
    let list = room.ok(&["projects", "list"]);
    assert!(
        list.contains(", not in the history of the base here"),
        "{list}"
    );
    let asks = [("Commit this into", "n\n"), ("anyway?", "y\n")];
    room.project("film");
    room.ok(&["projects", "base", "film", &room.at("common")]);
    let (code, said) = room.in_terminal(&["projects", "update-base"], &asks);
    assert_eq!(code, 0, "{said}");
    assert!(room.file("office/base.toml").ends_with(&values(5)));
    assert!(!room.dir.join("film/base.toml").exists());

    room.git("common", &["checkout", "--quiet", "-b", "side"]);
    room.write_base(&values(6));
    assert_eq!(room.update().0, 0);
    room.git("common", &["checkout", "--quiet", "main"]);
    room.commit("common", "other.txt", "x");
    room.git("common", &["merge", "--quiet", "--no-edit", "side"]);
    room.git("common", &["mv", "base.toml", "old.toml"]);
    std::fs::create_dir_all(room.dir.join("common/shared")).unwrap();
    room.git("common", &["mv", "old.toml", "shared/base.toml"]);
    room.git("common", &["commit", "--quiet", "-m", "moved"]);
    room.ok(&["projects", "base", "office", &room.at("common/shared")]);
    let said = room.ok(&["projects", "update-base", "--yes", "office"]);
    assert!(said.contains("same contents, another commit"), "{said}");
}

#[test]
fn a_copy_with_the_lines_of_the_base_is_updated_after_a_rebase_of_the_base() {
    let room = Room::updated("rebased");
    room.commit("office", "base.toml", &{
        let copy = room.file("office/base.toml");
        copy.replace(&room.head("common"), &"b".repeat(40))
    });
    let windows = format!("\u{feff}{}", values(1).replace('\n', "\r\n"));
    std::fs::write(room.dir.join("common/base.toml"), windows).unwrap();
    room.git(
        "common",
        &["commit", "--quiet", "--amend", "-a", "-m", "new"],
    );
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains("copies the current base"), "{list}");
    assert!(!list.contains("base here"), "{list}");
    let said = room.ok(&UPDATE_ALL);
    assert!(said.contains("same contents, another commit"), "{said}");
    let copy = room.file("office/base.toml");
    assert_eq!(copy, stamped(&room.head("common"), &values(1)));
    let said = room.ok(&UPDATE_ALL);
    assert!(said.contains("already has the base from"), "{said}");

    let by_hand = copy
        .replace("k = 1", "k = 8")
        .replace(&room.head("common"), &"b".repeat(40));
    room.commit("office", "base.toml", &by_hand);
    std::fs::write(room.dir.join("common/base.toml"), values(8)).unwrap();
    room.git("common", &["commit", "--quiet", "-a", "-m", "same"]);
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
}

#[test]
fn a_shallow_clone_of_the_base_is_told_how_to_get_its_history() {
    let room = Room::updated("shallow");
    room.write_base(&values(2));
    let from = format!("file://{}", room.at("common"));
    room.git("", &["clone", "--quiet", "--depth", "1", &from, "flat"]);
    let flat = room.at("flat");
    room.ok(&["projects", "base", "office", &flat]);
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    let way = format!("`git -C {flat} fetch --unshallow` brings the whole history");
    assert!(said.contains(&way), "{said}");
    assert!(!said.contains("up to date first"), "{said}");
    room.git("flat", &["fetch", "--quiet", "--unshallow"]);
    room.ok(&UPDATE_ALL);
    assert!(room.file("office/base.toml").ends_with(&values(2)));
}

#[test]
fn a_copy_that_does_not_load_keeps_its_commit() {
    let room = Room::updated("unread");
    let copy = room.file("office/base.toml");
    let later = copy.replace(&room.head("common"), &"b".repeat(40));
    assert_ne!(copy, later);
    room.commit("office", "base.toml", &format!("{later}[later]\nx = 1\n"));
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("its copy comes from commit bbbbbbbbbb"),
        "{said}"
    );
}

#[test]
fn a_signed_commit_of_the_base_is_found_when_git_shows_signatures() {
    let room = Room::with_project("signed");
    let key = room.at("key");
    let made = room
        .command("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f", &key])
        .output()
        .unwrap();
    assert!(made.status.success());
    let config = format!(
        "{}[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {key}.pub\n[commit]\n\tgpgsign = true\n[log]\n\tshowSignature = true\n",
        room.file("gitconfig")
    );
    std::fs::write(room.dir.join("gitconfig"), config).unwrap();
    let head = room.write_base(&values(2));
    assert!(room
        .git("common", &["cat-file", "commit", "HEAD"])
        .contains("SSH SIGNATURE"));
    room.ok(&["projects", "base", "office", &room.at("common")]);
    let said = room.ok(&UPDATE_ALL);
    assert!(said.contains(&head[..10]), "{said}");
}

#[test]
fn a_copy_changed_by_hand_is_replaced_and_the_table_says_so() {
    let room = Room::updated("hand");
    let copy = room.file("office/base.toml");
    room.commit("office", "base.toml", &copy.replace("k = 1", "k = 8"));
    let (code, said) = room.on("office", "Air", &["check"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("was changed after"), "{said}");
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains(", changed by hand"), "{list}");
    let said = room.ok(&["projects", "update-base", "--yes"]);
    assert!(said.contains("replaces a copy changed by hand"), "{said}");
    assert_eq!(room.file("office/base.toml"), copy);
    room.commit("office", "base.toml", "[packages\n");
    let list = room.ok(&["projects", "list"]);
    assert!(list.contains("does not load"), "{list}");
    let said = room.ok(&["projects", "update-base", "--yes"]);
    assert!(
        said.contains("replaces a copy that does not load"),
        "{said}"
    );
    assert_eq!(room.file("office/base.toml"), copy);
}

#[test]
fn the_list_shows_the_commit_of_the_copy_and_a_newer_base() {
    let room = Room::with_project("list");
    room.project("film");
    let list = room.ok(&["projects", "list"]);
    let row = |list: &str, name: &str| {
        let line = list.lines().find(|l| l.starts_with(name));
        line.unwrap().to_string()
    };
    assert!(
        list.lines()
            .next()
            .unwrap()
            .ends_with("THIS MAC       BASE"),
        "{list}"
    );
    assert!(row(&list, "film").ends_with("  none"), "{list}");
    assert!(row(&list, "office").ends_with("  no copy yet"), "{list}");
    room.ok(&["projects", "update-base", "--yes"]);
    let old = room.head("common")[..10].to_string();
    let list = room.ok(&["projects", "list"]);
    assert!(
        row(&list, "office").ends_with(&format!("  {old}")),
        "{list}"
    );
    let new = room.write_base(&values(2))[..10].to_string();
    let list = room.ok(&["projects", "list"]);
    assert!(
        row(&list, "office").ends_with(&format!("{old}, base is at {new}")),
        "{list}"
    );
    assert!(list.contains("heimr projects update-base office"), "{list}");
    room.ok(&["projects", "base", "office", "--none", "--yes"]);
    let list = room.ok(&["projects", "list"]);
    assert!(row(&list, "office").ends_with("  none"), "{list}");
    room.ok(&["projects", "base", "film", &room.at("common")]);
    room.ok(&["projects", "remove", "film"]);
    assert!(!room
        .file("home/Library/Application Support/heimr/projects.json")
        .contains("common"));
}

#[test]
fn the_list_suggests_no_base_for_a_project_whose_folder_is_gone() {
    let room = Room::with_project("list-gone");
    room.project("film");
    room.ok(&["projects", "base", "film", &room.at("common")]);
    std::fs::remove_dir_all(room.dir.join("office")).unwrap();
    let list = room.ok(&["projects", "list"]);
    let row = |name: &str| list.lines().find(|l| l.starts_with(name)).unwrap();
    assert!(row("office").contains("folder no longer exists"), "{list}");
    assert!(row("office").ends_with("  -"), "{list}");
    assert!(row("film").ends_with("  no copy yet"), "{list}");
    assert!(list.contains("heimr projects update-base film"), "{list}");
    assert!(!list.contains("update-base office"), "{list}");
}

#[test]
fn a_project_whose_folder_is_gone_is_named_with_the_way_to_take_it_off() {
    let room = Room::with_project("update-gone");
    room.project("film");
    room.ok(&["projects", "base", "film", &room.at("common")]);
    std::fs::remove_dir_all(room.dir.join("office")).unwrap();
    let (code, said) = room.run(&["projects", "update-base", "--yes"]);
    assert_eq!(code, 1, "{said}");
    let shown = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "no longer exists; `heimr projects remove office` removes the project from the list";
    assert!(shown.contains("office is left out: its folder"), "{said}");
    assert!(shown.contains(why), "{said}");
    assert!(room.dir.join("film/base.toml").exists(), "{said}");
    std::fs::remove_file(room.dir.join("film/heimr.toml")).unwrap();
    let (_, said) = room.run(&["projects", "update-base", "film", "--yes"]);
    assert!(said.contains("there is no heimr.toml in"), "{said}");
}

#[test]
fn taking_the_base_away_ends_its_settings_with_one_commit() {
    let room = Room::updated("none");
    room.is_called("Air");
    room.stub_defaults();
    let shows = |wanted: bool| {
        let (_, said) = room.on("office", "Air", &["status", "--all"]);
        assert_eq!(said.contains(DOMAIN), wanted, "{said}");
    };
    shows(true);
    std::fs::write(room.dir.join("office/notes.txt"), "x").unwrap();
    room.git("office", &["add", "notes.txt"]);
    let before = room.head("office");
    let none = ["projects", "base", "office", "--none"];
    let assigned = || {
        room.file("home/Library/Application Support/heimr/projects.json")
            .contains("common")
    };

    let (code, said) = room.run(&none);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("heimr projects base office --none --yes"),
        "{said}"
    );
    let (code, said) = room.in_terminal(&none, &[("n no", "n\n")]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("removes base.toml; defaults"), "{said}");
    assert!(assigned());
    assert_eq!(room.head("office"), before);
    assert!(room.dir.join("office/base.toml").exists());

    let (code, said) = room.in_terminal(&none, &[("n no", "y\n")]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("office has no base any more"), "{said}");
    assert!(
        said.contains("heimr --project office commit --push"),
        "{said}"
    );
    assert!(!assigned());
    assert_eq!(room.git("office", &["rev-parse", "HEAD^"]), before);
    assert_eq!(
        room.git("office", &["show", "--name-only", "--format=%s", "HEAD"]),
        "heimr: remove base.toml\n\nbase.toml"
    );
    assert_eq!(
        room.git("office", &["status", "--porcelain"]),
        "A  notes.txt"
    );
    shows(false);
    assert!(room.ok(&none).contains("office has no base."));
}

#[test]
fn a_base_that_cannot_be_removed_stays_assigned() {
    let room = Room::updated("none-kept");
    let kept = |why: &str| {
        let head = room.head("office");
        let before = room.git("office", &["status", "--porcelain"]);
        let (code, said) = room.run(&["projects", "base", "office", "--none", "--yes"]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("office keeps its base"), "{said}");
        assert!(said.contains(why), "{why}: {said}");
        assert_eq!(room.head("office"), head);
        assert_eq!(room.git("office", &["status", "--porcelain"]), before);
        assert!(room.dir.join("office/base.toml").exists());
        let listed = room.file("home/Library/Application Support/heimr/projects.json");
        assert!(listed.contains("common"), "{listed}");
    };
    let copy = room.file("office/base.toml");
    std::fs::write(room.dir.join("office/base.toml"), format!("{copy}# x\n")).unwrap();
    kept("base.toml has changes there that are not committed");
    std::fs::write(room.dir.join("office/base.toml"), &copy).unwrap();

    let hook = room.dir.join("office/.git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho not today >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    kept("not today");
    std::fs::remove_file(&hook).unwrap();

    room.write_base("[apps.Notes]\ndomain = \"dev.notes\"\n");
    assert_eq!(room.update().0, 0);
    let config = room.file("office/heimr.toml");
    let values = format!("{config}\n[apps.Notes.values]\nk = 1\n");
    room.commit("office", "heimr.toml", &values);
    kept("without its base the configuration of");
    room.commit("office", "heimr.toml", &config);

    room.commit("office", "base.toml", "[packages\n");
    room.ok(&["projects", "base", "office", "--none", "--yes"]);
    assert!(!room.dir.join("office/base.toml").exists());
}

#[test]
fn a_base_that_is_gone_on_the_disk_but_not_in_the_commit_stays_assigned() {
    let room = Room::updated("none-rm");
    let none = ["projects", "base", "office", "--none", "--yes"];
    let refused = |why: &str| {
        let (code, said) = room.run(&none);
        assert_eq!(code, 1, "{said}");
        assert!(!said.contains("no base any more"), "{said}");
        assert!(said.contains(why), "{why}: {said}");
        let listed = room.file("home/Library/Application Support/heimr/projects.json");
        assert!(listed.contains("common"), "{listed}");
    };
    std::fs::remove_file(room.dir.join("office/base.toml")).unwrap();
    refused("`heimr --project office commit` commits the removal");
    room.git("office", &["add", "base.toml"]);
    refused("still in its last commit");
    std::fs::rename(room.dir.join("office"), room.dir.join("away")).unwrap();
    refused("`heimr projects remove office` removes the project from the list");
    std::fs::rename(room.dir.join("away"), room.dir.join("office")).unwrap();
    room.ok(&["--project", "office", "commit"]);
    let said = room.ok(&none);
    assert!(said.contains("office has no base any more"), "{said}");
}

#[test]
fn a_base_renamed_only_on_the_disk_is_told_to_rename_it_in_git() {
    let room = Room::new("renamed");
    room.commit("common", "Base.toml", &values(1));
    room.project("office");
    let base = ["projects", "base", "office", &room.at("common")];
    std::fs::rename(room.dir.join("common/Base.toml"), room.dir.join("common/x")).unwrap();
    std::fs::rename(room.dir.join("common/x"), room.dir.join("common/base.toml")).unwrap();
    let (code, said) = room.run(&base);
    assert_eq!(code, 1, "{said}");
    let way = "Git has the file as Base.toml, so rename it with `git mv Base.toml base.toml`";
    assert!(said.contains(way), "{said}");
    room.git("common", &["mv", "Base.toml", "base.toml"]);
    room.git("common", &["commit", "--quiet", "-m", "small"]);
    room.ok(&base);
}

#[test]
fn a_base_never_copied_is_taken_away_without_a_question() {
    let room = Room::with_project("none-early");
    let before = room.head("office");
    room.ok(&["projects", "base", "office", "--none"]);
    assert_eq!(room.head("office"), before);
    let (code, said) = room.run(&["projects", "base", "office", &room.at("common"), "--yes"]);
    assert_eq!(code, 2, "{said}");
}

#[test]
fn heimr_commit_takes_the_base_along_and_records_its_removal() {
    let room = Room::updated("removal");
    std::fs::remove_file(room.dir.join("office/base.toml")).unwrap();
    let (code, said) = room.on("office", "Boss", &["commit"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(
        room.git("office", &["show", "--name-only", "--format=", "HEAD"]),
        "base.toml"
    );
    assert_eq!(room.git("office", &["status", "--porcelain"]), "");
}

#[test]
fn the_staged_base_is_what_check_staged_reads() {
    let room = Room::updated("staged");
    let copy = room.file("office/base.toml");
    let path = room.dir.join("office/base.toml");
    for (bad, why) in [
        ("[sudo]\ntouch_id = true\n", "base.toml contains [sudo]"),
        ("[packages\n", "staged base.toml: "),
        (
            &copy.replace("k = 1", "k = 2"),
            "staged: base.toml was changed",
        ),
    ] {
        std::fs::write(&path, bad).unwrap();
        room.git("office", &["add", "base.toml"]);
        std::fs::write(&path, &copy).unwrap();
        let (code, said) = room.on("office", "Air", &["check", "--staged"]);
        assert_eq!(code, 1, "{bad}: {said}");
        assert!(said.contains(why), "{bad}: {said}");
        let (code, said) = room.on("office", "Air", &["check"]);
        assert_eq!(code, 0, "{said}");
    }
    room.git("office", &["add", "base.toml"]);
    let (code, said) = room.on("office", "Air", &["check", "--staged"]);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn sync_brings_a_new_base_and_settles_two_of_them_as_a_whole() {
    for (prefer, kept) in [("remote", 2), ("local", 3)] {
        let room = Room::updated(&format!("sync-{prefer}"));
        room.origin();
        let copy = |k: usize| stamped(&"a".repeat(40), &values(k));
        room.commit("office", "base.toml", &copy(2));
        room.git("office", &["push", "--quiet"]);
        let (code, said) = room.on("other", "Mini", &["sync"]);
        assert_eq!(code, 0, "{said}");
        assert_eq!(room.file("other/base.toml"), copy(2));

        let head = room.commit("air", "base.toml", &copy(3));
        let (code, said) = room.on("air", "Air", &["sync"]);
        assert_eq!(code, 1, "{said}");
        assert!(
            said.contains("base.toml was replaced here and on"),
            "{said}"
        );
        assert_eq!(room.head("air"), head);
        assert_eq!(room.git("air", &["status", "--porcelain"]), "");
        let (code, said) = room.on("air", "Air", &["sync", "--prefer", prefer]);
        assert_eq!(code, 0, "{prefer}: {said}");
        assert_eq!(room.file("air/base.toml"), copy(kept), "{said}");
        assert_eq!(room.git("air", &["status", "--porcelain"]), "");
    }
}

#[test]
fn sync_says_which_side_removed_the_base() {
    let copy = |k: usize| stamped(&"a".repeat(40), &values(k));
    for (there, takes, keeps) in [(true, "remote", "local"), (false, "local", "remote")] {
        for prefer in [takes, keeps] {
            let room = Room::updated(&format!("gone-{there}-{prefer}"));
            room.origin();
            let (gone, new) = if there {
                ("office", "air")
            } else {
                ("air", "office")
            };
            room.git(gone, &["rm", "--quiet", "base.toml"]);
            room.git(gone, &["commit", "--quiet", "-m", "gone"]);
            room.commit(new, "base.toml", &copy(3));
            room.git("office", &["push", "--quiet"]);
            let head = room.head("air");
            let (code, said) = room.on("air", "Air", &["sync"]);
            assert_eq!(code, 1, "{said}");
            let by = if there {
                "origin/main removed base.toml, and this Mac has a new copy"
            } else {
                "this Mac removed base.toml, and origin/main has a new copy"
            };
            assert!(said.contains(by), "{said}");
            assert!(
                said.contains(&format!("--prefer {takes}` removes the base")),
                "{said}"
            );
            assert!(!said.contains("was replaced here and on"), "{said}");
            assert_eq!(room.head("air"), head);
            let (code, said) = room.on("air", "Air", &["sync", "--prefer", prefer]);
            assert_eq!(code, 0, "{said}");
            let left = std::fs::read_to_string(room.dir.join("air/base.toml")).ok();
            assert_eq!(left, (prefer == keeps).then(|| copy(3)), "{said}");
        }
    }
}

#[test]
fn sync_still_combines_other_files_called_base_toml() {
    let lines = |first: &str, last: &str| format!("{first}\n2\n3\n4\n5\n6\n7\n{last}\n");
    for folder in ["", "a b/[x]*\\\"y"] {
        let room = Room::new("others");
        room.git("", &["init", "--quiet", "office"]);
        let place = |repo: &str| room.dir.join(repo).join(folder);
        let write = |repo: &str, file: &str, text: &str| {
            let path = place(repo).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            room.git(repo, &["add", "."]);
            room.git(repo, &["commit", "--quiet", "-m", file]);
        };
        let copy = |k: usize| stamped(&"a".repeat(40), &values(k));
        let others = ["files/home/.config/app/base.toml", "common/base.toml"];
        let config = config().replace("files = false\n", "");
        write("office", "heimr.toml", &config);
        write("office", "base.toml", &copy(1));
        for other in others {
            write("office", other, &lines("1", "8"));
        }
        room.origin();
        for other in others {
            write("office", other, &lines("one", "8"));
            write("air", other, &lines("1", "eight"));
        }
        room.git("office", &["push", "--quiet"]);
        let air = place("air").strip_prefix(&room.dir).unwrap().to_owned();
        let sync = || {
            let repo = room.at(air.to_str().unwrap());
            let state = room.at("state.json");
            room.run(&[
                "--repo",
                &repo,
                "--machine",
                "Air",
                "--state",
                &state,
                "sync",
            ])
        };
        let (code, said) = sync();
        assert_eq!(code, 0, "{folder}: {said}");
        for other in others {
            let now = std::fs::read_to_string(place("air").join(other)).unwrap();
            assert_eq!(now, lines("one", "eight"));
        }
        room.git("air", &["push", "--quiet", "origin", "HEAD:main"]);
        room.git("office", &["pull", "--quiet"]);
        let two = |k: usize, j: usize| {
            let far = "# x\n".repeat(9);
            format!("{}{far}j = {j}\n", values(k))
        };
        write("office", "base.toml", &two(1, 1));
        room.git("office", &["push", "--quiet"]);
        assert_eq!(sync().0, 0);
        write("office", "base.toml", &two(2, 1));
        room.git("office", &["push", "--quiet"]);
        write("air", "base.toml", &two(1, 2));
        let (code, said) = sync();
        assert_eq!(code, 1, "{folder}: {said}");
        assert!(
            said.contains("base.toml was replaced here and on"),
            "{said}"
        );
    }
}

#[test]
fn a_base_with_other_capitals_is_refused_from_git_and_from_the_disk() {
    let room = Room::updated("capitals");
    room.origin();
    let good = room.head("air");
    room.commit("office", "base.toml", "[packages\n");
    room.git("office", &["mv", "base.toml", "Base.toml"]);
    room.git("office", &["commit", "--quiet", "-m", "other"]);
    room.git("office", &["push", "--quiet"]);
    let (code, said) = room.on("air", "Air", &["sync"]);
    assert_eq!(code, 1, "{said}");
    let why = "Base.toml has to be called base.toml";
    assert!(said.contains(why), "{said}");
    assert_eq!(room.head("air"), good, "{said}");
    let (code, said) = room.on("office", "Air", &["status"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(why), "{said}");
    let (code, said) = room.update();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(why), "{said}");
    room.git("air", &["mv", "base.toml", "Base.toml"]);
    std::fs::rename(room.dir.join("air/Base.toml"), room.dir.join("air/x")).unwrap();
    std::fs::rename(room.dir.join("air/x"), room.dir.join("air/base.toml")).unwrap();
    let (code, said) = room.on("air", "Air", &["check", "--staged"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(why), "{said}");
}

#[test]
fn sync_refuses_a_base_that_would_not_load() {
    let room = Room::updated("bad-sync");
    room.origin();
    let good = room.head("air");
    for bad in ["[automation]\nauto_apply = [\"files\"]\n", "[packages\n"] {
        room.commit("office", "base.toml", bad);
        room.git("office", &["push", "--quiet", "--force"]);
        let (code, said) = room.on("air", "Air", &["sync"]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("base.toml"), "{said}");
        assert_eq!(room.head("air"), good, "{said}");
    }
}

#[test]
fn the_agent_checks_the_base_at_the_commit_it_takes() {
    let room = Room::updated("agent");
    let auto = "\n[automation]\nauto_apply = [\"defaults\"]\n";
    let with_auto = format!("{}{auto}", room.file("office/heimr.toml"));
    room.commit("office", "heimr.toml", &with_auto);
    room.origin();
    room.is_called("Air");
    room.stub_defaults();
    let good = room.head("air");
    let allow = |rest: &str| {
        let policy = format!("{{\"allow\":[\"defaults\"]{rest}}}");
        std::fs::write(room.dir.join("air-state/agent.json"), policy).unwrap();
    };
    std::fs::create_dir_all(room.dir.join("air-state")).unwrap();
    allow("");
    let agent = || room.on("air", "Air", &["agent", "run"]);
    let (code, said) = agent();
    assert_eq!(code, 0, "{said}");
    room.commit("office", "base.toml", "[machine.Air]\ncontrol = true\n");
    room.git("office", &["push", "--quiet"]);
    let (_, said) = agent();
    assert!(said.contains("base.toml contains [machine]"), "{said}");
    assert_eq!(room.head("air"), good, "{said}");

    let new = room.commit("office", "base.toml", &stamped(&"a".repeat(40), &values(2)));
    room.git("office", &["push", "--quiet"]);
    let (code, said) = agent();
    assert_eq!(code, 0, "{said}");
    assert_eq!(room.head("air"), new, "{said}");
    assert_eq!(room.file("value"), "1", "the domain is not allowed: {said}");
    allow(&format!(",\"domains\":[\"{DOMAIN}\"]"));
    let (code, said) = agent();
    assert_eq!(code, 0, "{said}");
    assert_eq!(room.file("value").trim(), "2", "{said}");

    let changed = room.file("office/base.toml").replace("k = 2", "k = 3");
    room.commit("office", "base.toml", &changed);
    room.git("office", &["push", "--quiet"]);
    let (code, said) = agent();
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("nothing applied: base.toml was changed"),
        "{said}"
    );
    assert_eq!(room.file("value").trim(), "2", "{said}");
    let named = "base.toml was changed after";
    assert_eq!(said.matches(named).count(), 1, "{said}");
    std::fs::write(room.dir.join("air-state/agent.json"), "{}").unwrap();
    let (code, said) = agent();
    assert_eq!(code, 0, "{said}");
    assert!(said.contains(named), "{said}");
    let (_, said) = room.on("air", "Air", &["agent", "status"]);
    assert!(said.contains(named), "{said}");
}

#[test]
fn a_mac_whose_repository_links_base_toml_elsewhere_reads_nothing_through_it() {
    let room = Room::updated("link");
    std::fs::write(room.dir.join("secret.toml"), values(7)).unwrap();
    std::fs::remove_file(room.dir.join("office/base.toml")).unwrap();
    symlink("../secret.toml", room.dir.join("office/base.toml")).unwrap();
    let (code, said) = room.on("office", "Air", &["plan", "--all"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("base.toml is a symbolic link"), "{said}");
    assert!(!said.contains("k = 7"), "{said}");
    assert!(Path::new(&room.at("office/base.toml")).is_symlink());
}

#[test]
fn two_macs_can_change_values_of_a_program_only_the_base_names() {
    let room = Room::with_project("merge");
    room.write_base("[apps.Notes]\ndomain = \"dev.heimr.notes\"\n");
    room.ok(&["projects", "update-base", "--yes"]);
    let with = |values: &str| format!("{}\n[apps.Notes.values]\n{values}", config());
    let start = room.file("office/heimr.toml");
    let edit = |values: &str| with(values) + &start[config().len()..];
    room.commit("office", "heimr.toml", &edit("a = 1\nb = 1\n"));
    room.origin();
    room.commit("office", "heimr.toml", &edit("a = 2\nb = 1\n"));
    room.git("office", &["push", "--quiet"]);
    room.commit("air", "heimr.toml", &edit("a = 1\nb = 2\n"));
    let (code, said) = room.on("air", "Air", &["sync"]);
    assert_eq!(code, 0, "{said}");
    let now = room.file("air/heimr.toml");
    assert!(now.contains("a = 2\nb = 2\n"), "{now}");
}

fn page(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn the_page_about_projects_shows_what_remove_prints() {
    let room = Room::new("page");
    room.is_called("Laptop");
    room.write_base("[packages]\nformulae = [\"jq\"]\n");
    std::fs::create_dir_all(room.dir.join("office")).unwrap();
    room.git("office", &["init", "--quiet"]);
    let config = "[machine.Laptop]\ncontrol = true\n\n[machine.desk-01]\n";
    room.commit("office", "heimr.toml", config);
    room.ok(&["projects", "add", &room.at("office")]);
    room.ok(&["projects", "base", "office", &room.at("common")]);
    room.ok(&["projects", "update-base", "--yes"]);
    let said = room.ok(&["--project", "office", "remove", "jq"]);
    let shown = format!("$ heimr --project office remove jq\n{said}```");
    assert!(page("projects.md").contains(&shown), "{shown}");
}

#[test]
fn the_page_about_upgrades_names_every_command_that_needs_the_newer_heimr() {
    let room = Room::updated("page-requires");
    room.is_called("Air");
    let newer = room.file("office/heimr.toml").replace("0.4.0", "99.0.0");
    room.commit("office", "heimr.toml", &newer);
    let (code, said) = room.on("office", "Air", &["undo"]);
    assert_eq!(code, 1, "{said}");
    let named = said
        .split("support yet, so ")
        .nth(1)
        .unwrap()
        .split(" stop;")
        .next();
    let commands = named.unwrap().split_whitespace().collect::<Vec<_>>();
    let commands = commands.join(" ").replace(" and ", ", ");
    assert_eq!(commands.split(", ").count(), 12, "{commands}");
    let page = page("upgrading.md");
    let from = page.find("An older heimr then stops at").unwrap();
    let sentence = page[from..].split(" and shows how").next().unwrap();
    assert_eq!(sentence.matches('`').count() / 2, 12, "{sentence}");
    for command in commands.split(", ") {
        assert!(
            sentence.contains(&format!("`{command}`")),
            "{command}: {sentence}"
        );
    }
}
