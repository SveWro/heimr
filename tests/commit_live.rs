use std::path::PathBuf;
use std::process::Command;

const OFF: &str = "[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\napps = false\n";

const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

const AIR: &str = "[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"dots/air\"\n";

struct World {
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl World {
    fn new(name: &str, config: &str) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-commit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let identity = "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n";
        std::fs::write(dir.join("gitconfig"), identity).unwrap();
        let w = World { dir };
        w.git("", &["init", "--quiet"]);
        w.put("heimr.toml", &format!("{config}\n{OFF}"));
        w
    }

    fn put(&self, rel: &str, text: &str) {
        let path = self.dir.join("repo").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("PATH", PATH)
            .env("HOME", self.dir.join("home"))
            .env("HEIMR_HOME", self.dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        c
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let at = self.dir.join("repo").join(cwd);
        let o = self
            .command("git")
            .current_dir(at)
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "git {args:?}: {said}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn start(&self) {
        self.git("", &["add", "-A"]);
        self.git("", &["commit", "--quiet", "-m", "start"]);
    }

    fn heimr_in(&self, repo: &str, path: &str, what: &[&str]) -> (i32, String) {
        let o = self
            .command(env!("CARGO_BIN_EXE_heimr"))
            .env("PATH", path)
            .arg("--repo")
            .arg(self.dir.join(repo))
            .args(["--machine", "Desk", "--state"])
            .arg(self.dir.join("state.json"))
            .args(what)
            .output()
            .unwrap();
        let said = [o.stdout, o.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        (o.status.code().unwrap_or(-1), said)
    }

    fn commit_in(&self, repo: &str, path: &str) -> (i32, String) {
        self.heimr_in(repo, path, &["commit"])
    }

    fn refused_everywhere(&self, repo: &str, staged: &str, why: &str) {
        let before = self.git("", &["rev-parse", "HEAD"]);
        for (what, why) in [
            (&["check"][..], why),
            (&["check", "--staged"], staged),
            (&["commit"], why),
        ] {
            let (code, said) = self.heimr_in(repo, PATH, what);
            assert_eq!(code, 1, "{what:?} {said}");
            assert!(said.contains(why), "{what:?} {said}");
        }
        assert_eq!(self.git("", &["rev-parse", "HEAD"]), before);
    }

    fn commit(&self) -> (i32, String) {
        self.commit_in("repo", PATH)
    }

    fn commits(&self) -> String {
        let (code, said) = self.commit();
        assert_eq!(code, 0, "{said}");
        said
    }

    fn held(&self) -> Vec<String> {
        let listed = self.git("", &["ls-tree", "-r", "--name-only", "HEAD"]);
        let mut held: Vec<String> = listed.lines().map(String::from).collect();
        held.retain(|name| name != "heimr.toml" && name != ".gitignore");
        held
    }

    fn held_here(&self, name: &str) -> bool {
        self.dir.join("repo/files/home").join(name).exists()
    }

    fn nested(&self, rel: &str) {
        self.put(&format!("{rel}/vimrc"), "x\n");
        self.git(rel, &["init", "--quiet"]);
        self.git(rel, &["add", "-A"]);
        self.git(rel, &["commit", "--quiet", "-m", "plugin"]);
    }

    fn no_longer_nested(&self, rel: &str) {
        std::fs::remove_dir_all(self.dir.join("repo").join(rel).join(".git")).unwrap();
    }
}

#[test]
fn a_rule_of_the_repository_that_names_a_managed_path_is_respected() {
    for (n, rule) in [
        "files/home/.notes",
        "/files/home/.notes",
        "files/home/.n*",
        "files/home/.gitignore\nfiles/home/.notes",
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("rule{n}"), "[machine.Desk]\n");
        w.put(".gitignore", &format!("{rule}\n"));
        w.put("files/home/.zshrc", "1\n");
        w.start();
        w.put("files/home/.zshrc", "2\n");
        w.put("files/home/.notes", "mine\n");
        let (code, said) = w.commit();
        assert_ne!(code, 0, "{said}");
        let named = rule.lines().last().unwrap();
        let why = format!("files/home/.notes; the rule {named} in .gitignore hides them");
        assert!(said.contains(&why), "{said}");
        assert_eq!(w.held(), ["files/home/.zshrc"]);
    }
}

#[test]
fn a_rule_that_names_the_folder_of_another_mac_is_respected() {
    let w = World::new("air", AIR);
    w.put(".gitignore", "dots/air/\n");
    w.put("files/home/.zshrc", "1\n");
    w.put("dots/air/.zshrc", "1\n");
    let said = w.commits();
    assert!(said.contains("the rule dots/air/ in .gitignore"), "{said}");
    assert_eq!(w.held(), ["files/home/.zshrc"]);
}

#[test]
fn rules_of_a_managed_gitignore_are_overridden_in_a_subfolder_and_for_odd_names() {
    let w = World::new("sub", "[machine.Desk]\n");
    std::fs::rename(w.dir.join("repo"), w.dir.join("inner")).unwrap();
    std::fs::create_dir_all(w.dir.join("repo")).unwrap();
    std::fs::rename(w.dir.join("inner/.git"), w.dir.join("repo/.git")).unwrap();
    std::fs::rename(w.dir.join("inner"), w.dir.join("repo/my mac")).unwrap();
    w.put("my mac/files/home/.gitignore", "*.local\n");
    for name in ["ä b", "[c]*", ":d", "-e"] {
        w.put(&format!("my mac/files/home/{name}.local"), "x\n");
    }
    let (code, said) = w.commit_in("repo/my mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.git("", &["ls-tree", "-r", "-z", "--name-only", "HEAD"]);
    let held: Vec<&str> = held.split('\0').filter(|n| n.contains(".local")).collect();
    assert_eq!(held.len(), 4, "{held:?}");
}

#[test]
fn finder_files_stay_out_although_a_managed_gitignore_names_them() {
    let w = World::new("finder", "[machine.Desk]\n");
    w.put("files/home/.gitignore", ".DS_Store\n*.swp\n");
    w.put("files/home/.DS_Store", "x");
    w.put("files/home/.config/.DS_Store", "x");
    w.put("files/home/.a.swp", "x");
    w.commits();
    assert_eq!(w.held(), ["files/home/.a.swp", "files/home/.gitignore"]);
    w.put("files/home/.DS_Store", "y");
    let said = w.commits();
    assert!(said.contains("Nothing to commit"), "{said}");
}

#[test]
fn many_ignored_files_of_another_mac_take_one_question_to_git() {
    let w = World::new("many", AIR);
    w.put(".gitignore", "plugged/\n");
    w.put("dots/air/.zshrc", "1\n");
    for n in 0..300 {
        w.put(&format!("dots/air/.vim/plugged/{n}"), "x\n");
    }
    let bin = w.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let count = w.dir.join("count");
    let stub = format!(
        "#!/bin/sh\necho x >> '{}'\nexec /usr/bin/git \"$@\"\n",
        count.display()
    );
    std::fs::write(bin.join("git"), stub).unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(bin.join("git"), executable).unwrap();
    let (code, said) = w.commit_in("repo", &format!("{}:{PATH}", bin.display()));
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("the rule plugged/ in .gitignore"), "{said}");
    assert_eq!(w.held(), ["dots/air/.zshrc"]);
    let calls = std::fs::read_to_string(count).unwrap().lines().count();
    assert!(calls < 100, "{calls} calls of git");
}

#[test]
fn a_folder_that_was_a_repository_is_committed_as_files_once_its_git_is_gone() {
    let w = World::new("link", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.nested("files/home/.vim");
    w.start();
    assert_eq!(w.held(), ["files/home/.vim", "files/home/.zshrc"]);
    let (code, said) = w.commit();
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("after that .git is removed"), "{said}");
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
    w.no_longer_nested("files/home/.vim");
    w.commits();
    assert_eq!(w.held(), ["files/home/.vim/vimrc", "files/home/.zshrc"]);
}

#[test]
fn a_repository_that_was_only_staged_is_committed_as_files_once_its_git_is_gone() {
    let w = World::new("staged", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.nested("files/home/.vim");
    w.git("", &["add", "files/home/.vim"]);
    w.no_longer_nested("files/home/.vim");
    w.commits();
    assert_eq!(w.held(), ["files/home/.vim/vimrc", "files/home/.zshrc"]);
}

#[test]
fn a_former_repository_of_another_mac_becomes_files_or_stays_as_it_is() {
    let w = World::new("airlink", AIR);
    w.nested("dots/air/.vim");
    w.start();
    w.no_longer_nested("dots/air/.vim");
    w.put(".git/info/exclude", ".vim\n");
    let said = w.commits();
    assert!(said.contains("Nothing to commit"), "{said}");
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
    assert_eq!(w.held(), ["dots/air/.vim"]);
    w.put(".git/info/exclude", "");
    w.commits();
    assert_eq!(w.held(), ["dots/air/.vim/vimrc"]);
}

#[test]
fn a_submodule_without_its_git_stays_a_link() {
    let w = World::new("submodule", "[machine.Desk]\n");
    w.nested("files/home/.vim");
    w.put(
        ".gitmodules",
        "[submodule \"vim\"]\n\tpath = files/home/.vim\n",
    );
    w.start();
    w.no_longer_nested("files/home/.vim");
    w.put("files/home/.zshrc", "1\n");
    w.commits();
    let held = w.git("", &["ls-tree", "-r", "HEAD", "files/home/.vim"]);
    assert!(held.starts_with("160000 "), "{held}");
}

#[test]
fn a_folder_written_in_another_case_is_committed() {
    for (n, config) in [
        "[files]\ndir = \"Dotfiles\"\n\n[machine.Desk]\n",
        "[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"Dotfiles\"\n",
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("case{n}"), config);
        if w.git("", &["config", "core.ignorecase"]) != "true" {
            return;
        }
        w.put("dotfiles/.zshrc", "1\n");
        w.commits();
        assert_eq!(w.held(), ["dotfiles/.zshrc"]);
        w.put("dotfiles/.zshrc", "2\n");
        w.put("dotfiles/.zprofile", "2\n");
        w.put("dotfiles2/notes", "mine\n");
        w.commits();
        assert_eq!(w.held(), ["dotfiles/.zprofile", "dotfiles/.zshrc"]);
        let left = w.git("", &["status", "--porcelain"]);
        assert_eq!(left, "?? dotfiles2/");
    }
}

#[test]
fn a_picture_written_in_another_case_is_committed() {
    let config =
        "[machine.Desk]\nwallpaper = { source = \"file\", path = \"Pictures/wall.jpg\" }\n";
    let w = World::new("picture", config);
    if w.git("", &["config", "core.ignorecase"]) != "true" {
        return;
    }
    w.put("pictures/wall.jpg", "x");
    w.put("pictures/other.jpg", "x");
    w.commits();
    assert_eq!(w.held(), ["pictures/wall.jpg"]);
}

#[test]
fn a_token_below_files_is_found_without_a_mac_that_uses_the_folder() {
    let w = World::new("token", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.put("files/gone/.b", "key = \"AKIAIOSFODNN7EXAMPLQ\"\n");
    let (code, said) = w.commit();
    assert_ne!(code, 0, "{said}");
    let why = "staged files/gone/.b holds what looks like an AWS token";
    assert!(said.contains(why), "{said}");
    assert_eq!(w.held(), ["files/home/.zshrc"]);
    w.put("files/gone/.b", "key = \"none\"\n");
    w.commits();
    assert_eq!(w.held(), ["files/gone/.b", "files/home/.zshrc"]);
}

#[test]
fn a_folder_of_the_user_in_the_spelling_of_a_heimr_folder_stays_out() {
    let elsewhere = "[files]\ndir = \"dotfiles\"\n\n[machine.Desk]\n";
    let here = "[machine.Desk]\nfiles.dir = \"dotfiles\"\n";
    let tap = "[tap]\nname = \"me/mac\"\n\n[machine.Desk]\n";
    for (n, (config, own, rule, dir)) in [
        ("[machine.Desk]\n", "casks/x", "casks/", "files/home"),
        ("[machine.Desk]\n", "casks/x", "", "files/home"),
        (elsewhere, "Files/x", "Files/", "dotfiles"),
        (elsewhere, "Files/x", "", "dotfiles"),
        (here, "Files/x", "", "dotfiles"),
        (tap, "casks/x", "casks/", "files/home"),
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("own{n}"), config);
        if w.git("", &["config", "core.ignorecase"]) != "true" {
            return;
        }
        w.put(".git/info/exclude", &format!("{rule}\n"));
        w.put(own, "mine\n");
        w.put(&format!("{dir}/.zshrc"), "1\n");
        w.commits();
        assert_eq!(w.held(), [format!("{dir}/.zshrc")], "{n}");
        if *config == tap {
            continue;
        }
        w.git("", &["add", "-f", own]);
        w.git("", &["commit", "--quiet", "-m", "mine"]);
        w.put(own, "mine 2\n");
        w.put(&format!("{dir}/.zshrc"), "2\n");
        let said = w.commits();
        assert!(!said.contains(own), "{n} {said}");
        let left = w.git("", &["status", "--porcelain"]);
        assert_eq!(left, format!("M {own}"), "{n}");
    }
}

#[test]
fn what_heimr_toml_no_longer_names_is_deleted_in_the_spelling_git_has() {
    let desk = "[machine.Desk]\n";
    let moved = "[files]\ndir = \"new\"\n\n[machine.Desk]\n";
    let dots = "[files]\ndir = \"dots/a\"\n\n[machine.Desk]\n";
    let tap = "[tap]\nname = \"me/mac\"\n\n[machine.Desk]\n";
    let picture = "[machine.Desk]\nwallpaper = { source = \"file\", path = \"Pics/a.png\" }\n";
    for (n, (before, after, gone)) in [
        (tap, desk, "casks/zed.rb"),
        (desk, moved, "Files/home/.zshrc"),
        (desk, moved, "Files/attic/.zshrc"),
        (dots, moved, "Dots/a/.zshrc"),
        (picture, desk, "pics/a.png"),
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("unnamed{n}"), before);
        if w.git("", &["config", "core.ignorecase"]) != "true" {
            return;
        }
        w.put(gone, "1\n");
        w.start();
        let top = gone.split('/').next().unwrap();
        std::fs::remove_dir_all(w.dir.join("repo").join(top)).unwrap();
        w.put("heimr.toml", &format!("{after}\n{OFF}"));
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{gone}");
        assert!(w.held().is_empty(), "{gone}");
    }
}

#[test]
fn a_rule_does_not_hide_changes_to_files_git_tracks() {
    let desk = "[machine.Desk]\n";
    let tap = "[tap]\nname = \"me/mac\"\n\n[machine.Desk]\n";
    let picture = "[machine.Desk]\nwallpaper = { source = \"file\", path = \"Pics/a.png\" }\n";
    for (n, (config, rule, changed, gone)) in [
        (desk, "*", "files/home/.a", "files/home/.b"),
        (desk, "*", "Files/home/.a", "Files/home/.b"),
        (desk, "Files/", "Files/home/.a", "Files/home/.b"),
        (tap, "casks/", "casks/notes", "casks/old"),
        (picture, "*.png", "pics/a.png", "files/home/.b"),
        (picture, "pics/", "pics/a.png", "files/home/.b"),
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("tracked{n}"), config);
        if w.git("", &["config", "core.ignorecase"]) != "true" {
            return;
        }
        w.put(changed, "1\n");
        w.put(gone, "1\n");
        w.start();
        w.put(".git/info/exclude", &format!("{rule}\n"));
        w.put(changed, "2\n");
        std::fs::remove_file(w.dir.join("repo").join(gone)).unwrap();
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{n}");
        assert_eq!(w.held(), [*changed], "{n}");
    }
}

#[test]
fn a_tracked_file_of_another_mac_is_not_called_left_out_for_its_spelling() {
    let air = "[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"files/air\"\n";
    let w = World::new("airspelled", air);
    if w.git("", &["config", "core.ignorecase"]) != "true" {
        return;
    }
    w.put("Files/home/.a", "1\n");
    w.put("Files/air/.a", "1\n");
    w.start();
    w.put(".git/info/exclude", "Files/\n");
    w.put("Files/air/.a", "2\n");
    let said = w.commits();
    assert!(!said.contains("left out"), "{said}");
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
    w.put("Files/air/.new", "1\n");
    let said = w.commits();
    let why = "left out of the commit: Files/air/.new; the rule Files/ in";
    assert_eq!(said.matches("left out").count(), 1, "{said}");
    assert!(said.contains(why), "{said}");
}

#[test]
fn everything_below_files_is_committed_in_the_spelling_git_has() {
    let w = World::new("spelled", "[machine.Desk]\n");
    if w.git("", &["config", "core.ignorecase"]) != "true" {
        return;
    }
    w.put("Files/home/.zshrc", "1\n");
    w.put("Files/gone/.zshrc", "1\n");
    w.start();
    w.put("Files/home/.zshrc", "2\n");
    w.put("Files/gone/.zshrc", "2\n");
    w.commits();
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
}

#[test]
fn a_new_folder_of_the_user_that_differs_from_files_in_case_stays_out() {
    let picture = "[machine.Desk]\nwallpaper = { source = \"file\", path = \"wall.jpg\" }\n";
    let w = World::new("letters", picture);
    if w.git("", &["config", "core.ignorecase"]) != "true" {
        return;
    }
    w.put("wall.jpg", "x");
    w.put("Files/letter.txt", "mine\n");
    w.commits();
    assert_eq!(w.held(), ["wall.jpg"]);
    w.put("Files/home/.zshrc", "1\n");
    w.commits();
    assert_eq!(w.held(), ["Files/home/.zshrc", "wall.jpg"]);
    assert_eq!(w.git("", &["status", "--porcelain"]), "?? Files/letter.txt");
}

#[test]
fn a_rule_of_the_repository_counts_although_a_managed_gitignore_hides_the_file_too() {
    let mine = "files/home/.notes";
    let cases = [
        ("*", ".gitignore", "/files/home/.notes"),
        (".notes", ".gitignore", "files/home/.n*"),
        (".notes", ".git/info/exclude", "files/home/.notes"),
        (".notes", "files/.gitignore", "/home/.notes"),
    ];
    for (n, (managed, file, rule)) in cases.iter().enumerate() {
        let w = World::new(&format!("both{n}"), "[machine.Desk]\n");
        w.put("files/home/.gitignore", &format!("{managed}\n"));
        w.put(file, &format!("{rule}\n"));
        w.put("files/home/.zshrc", "1\n");
        w.git("", &["add", "-f", "files/home/.zshrc"]);
        w.commits();
        let before = w.held();
        w.put(mine, "customers\n");
        w.put("files/home/.zshrc", "2\n");
        let (code, said) = w.commit();
        assert_ne!(code, 0, "{n} {said}");
        let why = format!("{mine}; the rule {rule} in {file} hides them");
        assert!(said.contains(&why), "{n} {said}");
        assert_eq!(w.held(), before);
    }
}

fn hides(name: &str, rule: &str, file: &str) -> String {
    format!("{name}; the rule {rule} in {file} hides them from git")
}

fn with_tap(casks: &str) -> String {
    let tap = "[tap]\nname = \"me/mac\"\nurl = \"https://example.invalid/r.git\"";
    format!("{tap}\n\n[packages]\ncasks = [{casks}]\n\n[machine.Desk]\n")
}

const FOO: &str = "cask \"foo\" do\nend\n";

const PICTURE: &str = "[machine.Desk]\nwallpaper = { source = \"file\", path = \"Pics/a.png\" }\n";

#[test]
fn a_rule_that_hides_a_new_file_of_heimr_stops_the_commit_in_every_place() {
    let both = with_tap("\"me/mac/foo\", \"me/mac/bar\"");
    let plist = "[machine.Desk]\ndefaults_whole = { \"com.a.b\" = \"Apps/b.plist\" }\n";
    let empty = "<plist version=\"1.0\"><dict/></plist>\n";
    for (n, (config, new, text, rule, file)) in [
        (&*both, "Casks/bar.rb", FOO, "Casks/", ".git/info/exclude"),
        (&*both, "Casks/bar.rb", FOO, "*", ".git/info/exclude"),
        (&*both, "Casks/bar.rb", FOO, "*.rb", ".gitignore"),
        (&*both, "Casks/bar.rb", FOO, "bar.rb", "Casks/.gitignore"),
        (PICTURE, "Pics/a.png", "x", "*.png", ".gitignore"),
        (PICTURE, "Pics/a.png", "x", "Pics/", ".git/info/exclude"),
        (plist, "Apps/b.plist", empty, "Apps/", ".gitignore"),
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("place{n}"), &with_tap("\"me/mac/foo\""));
        w.put("Casks/foo.rb", FOO);
        w.put("files/home/.zshrc", "1\n");
        w.start();
        let before = w.git("", &["rev-parse", "HEAD"]);
        w.put(file, &format!("{rule}\n"));
        w.put("heimr.toml", &format!("{config}\n{OFF}"));
        if !config.contains("[tap]") {
            std::fs::remove_dir_all(w.dir.join("repo/Casks")).unwrap();
        }
        w.put(new, text);
        w.put("files/home/.zshrc", "2\n");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{n} {said}");
        assert!(said.contains(&hides(new, rule, file)), "{n} {said}");
        assert_eq!(w.git("", &["rev-parse", "HEAD"]), before, "{n}");
        let staged = w.git("", &["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "", "{n}");
    }
}

#[test]
fn a_repository_above_new_files_of_heimr_stops_the_commit_until_its_git_is_gone() {
    let own_git = "a folder with a .git of its own can only be committed";
    let tapped = with_tap("\"me/mac/foo\"");
    let places = [
        ("Casks", "Casks/foo.rb", &*tapped),
        ("Pics", "Pics/a.png", PICTURE),
        ("files", "files/home/.zshrc", "[machine.Desk]\n"),
    ];
    for (folder, file, config) in places {
        for (n, with_rule) in [false, true, false, true].iter().enumerate() {
            let w = World::new(&format!("above{folder}{n}"), "[machine.Desk]\n");
            w.start();
            w.put("heimr.toml", &format!("{config}\n{OFF}"));
            w.put(file, FOO);
            w.git(folder, &["init", "--quiet"]);
            if n > 1 {
                w.git(folder, &["add", "-A"]);
                w.git(folder, &["commit", "--quiet", "-m", "own"]);
            }
            let (rule, name) = (format!("{folder}/"), format!("{folder}/"));
            let mut why = hides(&name, &rule, ".git/info/exclude");
            match with_rule {
                true => w.put(".git/info/exclude", &rule),
                false if folder == "Casks" && n == 0 => why = name,
                false => why = own_git.to_string(),
            }
            let (code, said) = w.commit();
            assert_eq!(code, 1, "{folder} {n} {said}");
            assert!(said.contains(&why), "{folder} {n} {said}");
            assert!(said.contains(folder), "{folder} {n} {said}");
            assert!(w.held().is_empty(), "{folder} {n}");
            let staged = w.git("", &["diff", "--cached", "--name-only"]);
            assert_eq!(staged, "", "{folder} {n}");
            w.put(".git/info/exclude", "");
            if n > 1 {
                w.git("", &["add", folder]);
                w.git("", &["commit", "--quiet", "-m", "link"]);
                assert_eq!(w.held(), [folder]);
            }
            w.no_longer_nested(folder);
            w.commits();
            assert_eq!(w.held(), [file], "{n}");
        }
    }
}

#[test]
fn a_repository_above_new_files_stops_the_commit_in_the_spelling_on_the_disk() {
    let tapped = with_tap("\"me/mac/foo\"");
    let places = [
        ("casks", "casks/foo.rb", &*tapped),
        ("pics", "pics/a.png", PICTURE),
        ("Files", "Files/home/.zshrc", "[machine.Desk]\n"),
    ];
    for (folder, file, config) in places {
        let w = World::new(&format!("spelled{folder}"), "[machine.Desk]\n");
        if w.git("", &["config", "core.ignorecase"]) != "true" {
            return;
        }
        w.start();
        w.put("heimr.toml", &format!("{config}\n{OFF}"));
        w.put(file, FOO);
        w.git(folder, &["init", "--quiet"]);
        let (rule, name) = (format!("{folder}/"), format!("{folder}/"));
        w.put(".git/info/exclude", &rule);
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{folder} {said}");
        let why = hides(&name, &rule, ".git/info/exclude");
        assert!(said.contains(&why), "{folder} {said}");
        assert!(w.held().is_empty(), "{folder}");
        w.put(".git/info/exclude", "");
        w.git(folder, &["add", "-A"]);
        w.git(folder, &["commit", "--quiet", "-m", "own"]);
        w.git("", &["add", folder]);
        w.git("", &["commit", "--quiet", "-m", "link"]);
        assert_eq!(w.held(), [folder]);
        w.put(file, "new\n");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{folder} {said}");
        assert!(said.contains("a folder with a .git of its own"), "{said}");
        w.no_longer_nested(folder);
        w.commits();
        assert_eq!(w.held(), [file]);
    }
}

#[test]
fn a_repository_above_managed_files_stops_nothing_once_git_tracks_them() {
    let w = World::new("abovetracked", &with_tap("\"me/mac/foo\""));
    w.put("Casks/foo.rb", FOO);
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.git("Casks", &["init", "--quiet"]);
    w.git("files", &["init", "--quiet"]);
    w.put(".git/info/exclude", "draft.rb\n");
    w.put("Casks/draft.rb", FOO);
    w.put("files/home/.zshrc", "2\n");
    w.put("files/home/.new", "1\n");
    w.commits();
    let held = ["Casks/foo.rb", "files/home/.new", "files/home/.zshrc"];
    assert_eq!(w.held(), held);
    assert_eq!(w.git("", &["show", "HEAD:files/home/.zshrc"]), "2");
}

#[test]
fn a_submodule_that_holds_managed_files_does_not_stop_the_commit() {
    let w = World::new("modulecasks", &with_tap("\"me/mac/foo\""));
    w.put("Casks/foo.rb", FOO);
    w.nested("Casks");
    w.put(".gitmodules", "[submodule \"tap\"]\n\tpath = Casks\n");
    w.start();
    w.put("files/home/.zshrc", "1\n");
    w.commits();
    assert_eq!(w.held(), [".gitmodules", "Casks", "files/home/.zshrc"]);
}

#[test]
fn a_repository_that_a_managed_gitignore_hides_too_is_named_for_its_git() {
    let w = World::new("bothreasons", "[machine.Desk]\n");
    w.put("files/home/.gitignore", ".vim\n");
    w.nested("files/home/.vim");
    let own_git = "files/home/.vim/; a folder with a .git of its own";
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(own_git), "{said}");
    w.put(".git/info/exclude", ".vim/\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let why = hides("files/home/.vim/", ".vim/", ".git/info/exclude");
    assert!(said.contains(&why), "{said}");
    w.put(".git/info/exclude", "");
    w.no_longer_nested("files/home/.vim");
    w.commits();
    let held = ["files/home/.gitignore", "files/home/.vim/vimrc"];
    assert_eq!(w.held(), held);
}

#[test]
fn a_repository_above_heimr_files_does_not_keep_a_deletion_out() {
    let w = World::new("abovegone", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    std::fs::remove_file(w.dir.join("repo/files/home/.zshrc")).unwrap();
    w.put("files/home/.DS_Store", "x");
    w.git("files", &["init", "--quiet"]);
    w.commits();
    assert!(w.held().is_empty(), "{:?}", w.held());
}

#[test]
fn an_ignored_link_to_the_folder_of_the_casks_stops_the_commit() {
    let w = World::new("casklink", &with_tap("\"me/mac/foo\""));
    w.put("tap/foo.rb", FOO);
    std::os::unix::fs::symlink("tap", w.dir.join("repo/Casks")).unwrap();
    w.put(".git/info/exclude", "Casks\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let why = hides("Casks", "Casks", ".git/info/exclude");
    assert!(said.contains(&why), "{said}");
    w.put(".git/info/exclude", "");
    w.commits();
    assert_eq!(w.held(), ["Casks"]);
}

#[test]
fn a_repository_above_the_folder_of_another_mac_is_named_and_left_out() {
    let config =
        "files.dir = \"dots/desk\"\n\n[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"apart/air\"\n";
    let w = World::new("aboveother", config);
    w.put("dots/desk/.zshrc", "1\n");
    w.put("apart/air/.zshrc", "1\n");
    w.git("apart", &["init", "--quiet"]);
    let said = w.commits();
    assert!(
        said.contains("left out of the commit: apart/; a folder with a .git"),
        "{said}"
    );
    assert_eq!(w.held(), ["dots/desk/.zshrc"]);
    w.git("apart", &["add", "-A"]);
    w.git("apart", &["commit", "--quiet", "-m", "own"]);
    let said = w.commits();
    assert!(said.contains("left out of the commit: apart"), "{said}");
    assert_eq!(w.held(), ["dots/desk/.zshrc"]);
    w.git("", &["add", "apart"]);
    w.git("", &["commit", "--quiet", "-m", "link"]);
    w.no_longer_nested("apart");
    w.commits();
    assert_eq!(w.held(), ["apart/air/.zshrc", "dots/desk/.zshrc"]);
}

#[test]
fn a_change_of_another_mac_inside_a_submodule_is_named_until_it_is_committed_there() {
    let config = "[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"macs/air\"\n";
    let left = |files: &str| {
        format!("left out of the commit: {files}; changes inside a submodule have to be committed there first")
    };
    let w = World::new("airmodule", config);
    w.put("files/home/.zshrc", "1\n");
    w.put("macs/air/.zshrc", "1\n");
    w.nested("macs");
    w.put(".gitmodules", "[submodule \"macs\"]\n\tpath = macs\n");
    w.start();
    w.put("macs/vimrc", "not of a Mac\n");
    w.put("macs/air/.DS_Store", "x");
    let said = w.commits();
    assert!(said.contains("Nothing to commit"), "{said}");
    assert!(!said.contains("left out"), "{said}");
    w.put("macs/air/.new file", "1\n");
    let said = w.commits();
    assert!(said.contains(&left("macs/air/.new file")), "{said}");
    w.git("macs", &["add", "air/.new file"]);
    w.git("macs", &["commit", "--quiet", "-m", "new"]);
    w.put("macs/air/.zshrc", "2\n");
    let said = w.commits();
    assert!(said.contains(&left("macs/air/.zshrc")), "{said}");
    w.git("macs", &["add", "air/.zshrc"]);
    w.git("macs", &["commit", "--quiet", "-m", "changed"]);
    let said = w.commits();
    assert!(!said.contains("left out"), "{said}");
    w.no_longer_nested("macs");
    let said = w.commits();
    let files = "left out of the commit: macs/air/.new file, macs/air/.zshrc; macs is a submodule without its Git repository here";
    assert!(said.contains(files), "{said}");
    let held = w.git("", &["ls-tree", "HEAD", "macs"]);
    assert!(held.starts_with("160000 "), "{held}");
    w.git("", &["rm", "--quiet", "--cached", "macs"]);
    w.commits();
    let said = w.commits();
    assert!(!said.contains("left out"), "{said}");
    assert!(w.held().contains(&"macs/air/.zshrc".to_string()));
}

#[test]
fn a_rule_does_not_keep_a_deleted_folder_in_the_repository() {
    for (n, rule) in ["files/", "files/home/", "*"].iter().enumerate() {
        let w = World::new(&format!("folder{n}"), &with_tap("\"me/mac/foo\""));
        w.put("Casks/foo.rb", FOO);
        w.put("files/home/.zshrc", "1\n");
        w.put("files/home/.config/a", "1\n");
        w.start();
        w.put(".git/info/exclude", &format!("{rule}\nCasks/\n"));
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}"));
        for gone in ["repo/files", "repo/Casks"] {
            std::fs::remove_dir_all(w.dir.join(gone)).unwrap();
        }
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{n}");
        assert!(w.held().is_empty(), "{n} {:?}", w.held());
    }
}

#[test]
fn a_deleted_file_is_committed_when_only_finder_files_are_left_in_an_ignored_folder() {
    let w = World::new("finderleft", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.put(".git/info/exclude", "files/home/\n");
    std::fs::remove_file(w.dir.join("repo/files/home/.zshrc")).unwrap();
    w.put("files/home/.DS_Store", "x");
    w.commits();
    assert!(w.held().is_empty(), "{:?}", w.held());
}

#[test]
fn every_rule_is_named_with_the_files_it_hides() {
    let w = World::new("rules", &with_tap("\"me/mac/foo\""));
    w.put(".gitignore", "*.rb\n*.x\n");
    w.put("Casks/foo.rb", FOO);
    w.put("files/home/a\"b.x", "1\n");
    w.put("files/home/c.x", "1\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let cask = hides("Casks/foo.rb", "*.rb", ".gitignore");
    assert!(said.contains(&cask), "{said}");
    let files = "files/home/a\"b.x, files/home/c.x";
    assert!(said.contains(&hides(files, "*.x", ".gitignore")), "{said}");
}

#[test]
fn a_rule_that_hides_a_new_heimr_toml_is_named() {
    let w = World::new("config", "[machine.Desk]\n");
    w.put(".git/info/exclude", "*\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let why = hides("heimr.toml", "*", ".git/info/exclude");
    assert!(said.contains(&why), "{said}");
}

#[test]
fn hidden_files_heimr_does_not_manage_neither_stop_a_commit_nor_get_into_it() {
    let config = with_tap("\"me/mac/foo\"").replace("[tap]", "files.dir = \"dots\"\n\n[tap]");
    let w = World::new("unmanaged", &config);
    w.put(".git/info/exclude", "files/\ndraft.rb\nnotes\n");
    w.put("files/mine", "1\n");
    w.put("Casks/foo.rb", FOO);
    w.put("Casks/draft.rb", FOO);
    w.put("Casks/notes", "1\n");
    w.put("dots/.zshrc", "1\n");
    w.commits();
    assert_eq!(w.held(), ["Casks/foo.rb", "dots/.zshrc"]);
}

fn with_global_rules(name: &str, set: Option<&str>, on_mac: &str) -> World {
    let w = World::new(name, PICTURE);
    if let Some(set) = set {
        w.git("", &["config", "--global", "core.excludesFile", set]);
    }
    w.put(&format!("../home/{on_mac}"), "*.local\n*.png\n");
    w.put("Pics/a.png", "x");
    w.put("files/home/.zshrc.local", "1\n");
    w
}

#[test]
fn a_managed_file_that_is_the_global_ignore_file_hides_nothing_from_heimr_commit() {
    let ignore = ".config/git/ignore";
    for (n, (set, on_mac)) in [
        (Some("~/.gitignore"), ".gitignore"),
        (Some("~/.ignored"), ".ignored"),
        (None, ignore),
    ]
    .iter()
    .enumerate()
    {
        let w = with_global_rules(&format!("global{n}"), *set, on_mac);
        let copy = format!("files/home/{on_mac}");
        w.put(&copy, "*.local\n");
        let rules = "*.local\n*.png\nheimr.toml\n";
        w.put(&format!("../home/{on_mac}"), rules);
        w.commits();
        let mut held = vec!["Pics/a.png", "files/home/.zshrc.local", &*copy];
        held.sort_unstable();
        assert_eq!(w.held(), held, "{n}");
        w.put(".git/info/exclude", "/files/home/.b.local\n");
        w.put("files/home/.b.local", "1\n");
        w.put("files/home/.c.local", "1\n");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{n} {said}");
        let rule = "/files/home/.b.local";
        let why = hides("files/home/.b.local", rule, ".git/info/exclude");
        assert!(said.contains(&why), "{n} {said}");
        assert_eq!(w.held(), held, "{n}");
    }
}

#[test]
fn a_global_ignore_file_that_links_to_a_managed_copy_hides_nothing_either() {
    let w = with_global_rules("globallink", Some("~/.rules"), ".other");
    w.put("files/home/.ignored", "*.local\n*.png\n");
    let copy = w.dir.join("repo/files/home/.ignored");
    std::os::unix::fs::symlink(copy, w.dir.join("home/.rules")).unwrap();
    w.commits();
    let held = [
        "Pics/a.png",
        "files/home/.ignored",
        "files/home/.zshrc.local",
    ];
    assert_eq!(w.held(), held);
}

#[test]
fn a_global_ignore_file_heimr_does_not_manage_stops_the_commit() {
    let w = with_global_rules("globalown", Some("~/.ignored"), ".ignored");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let rule = |name, rule| format!("{name}; the rule {rule} in ");
    let picture = rule("Pics/a.png", "*.png");
    let file = rule("files/home/.zshrc.local", "*.local");
    assert!(said.contains(&picture), "{said}");
    assert!(said.contains(&file), "{said}");
    assert!(said.contains("home/.ignored hides them"), "{said}");
    std::fs::remove_file(w.dir.join("repo/Pics/a.png")).unwrap();
    w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}"));
    w.put("files/home/.gitignore", "*.local\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(&file), "{said}");
    assert!(said.contains("home/.ignored hides them"), "{said}");
}

#[test]
fn a_rule_the_repository_takes_back_leaves_the_managed_gitignore_overridden() {
    let w = World::new("back", "[machine.Desk]\n");
    w.put(".gitignore", "*.log\n!files/home/keep.log\n/other\n");
    w.put("files/home/.gitignore", "*.log\nother\n");
    w.put("files/home/keep.log", "1\n");
    w.put("files/home/other", "1\n");
    w.commits();
    let held = ["files/home/.gitignore", "files/home/keep.log"];
    assert_eq!(w.held(), [&held[..], &["files/home/other"]].concat());
}

#[test]
fn a_rule_above_a_subfolder_counts_beside_a_managed_gitignore() {
    let w = World::new("above", "[machine.Desk]\n");
    std::fs::rename(w.dir.join("repo"), w.dir.join("inner")).unwrap();
    std::fs::create_dir_all(w.dir.join("repo")).unwrap();
    std::fs::rename(w.dir.join("inner/.git"), w.dir.join("repo/.git")).unwrap();
    std::fs::rename(w.dir.join("inner"), w.dir.join("repo/my mac")).unwrap();
    w.put(".gitignore", "/my mac/files/home/.notes\n");
    w.put("my mac/files/home/.gitignore", ".notes\n.other\n");
    w.put("my mac/files/home/.other", "1\n");
    let (code, said) = w.commit_in("repo/my mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.held();
    assert!(
        held.contains(&"my mac/files/home/.other".to_string()),
        "{held:?}"
    );
    w.put("my mac/files/home/.notes", "customers\n");
    let (code, said) = w.commit_in("repo/my mac", PATH);
    assert_ne!(code, 0, "{said}");
    assert!(
        said.contains("the rule /my mac/files/home/.notes in .gitignore"),
        "{said}"
    );
    assert_eq!(w.held(), held);
}

#[test]
fn a_submodule_elsewhere_does_not_hide_a_nested_repository() {
    let w = World::new("elsewhere", AIR);
    w.nested("vendor/theme");
    w.put(
        ".gitmodules",
        "[submodule \"theme\"]\n\tpath = vendor/theme\n\turl = ../theme\n",
    );
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.nested("files/home/.vim");
    w.nested("dots/air/.vim");
    let (code, said) = w.commit();
    assert_ne!(code, 0, "{said}");
    assert!(
        said.contains("files/home/.vim; a folder with a .git"),
        "{said}"
    );
    w.git("", &["add", "files", "dots"]);
    w.git("", &["commit", "--quiet", "-m", "links"]);
    w.no_longer_nested("files/home/.vim");
    w.no_longer_nested("dots/air/.vim");
    w.put("files/home/.vim/new", "1\n");
    w.commits();
    let held = w.held();
    for file in [
        "dots/air/.vim/vimrc",
        "files/home/.vim/new",
        "files/home/.vim/vimrc",
    ] {
        assert!(held.contains(&file.to_string()), "{held:?}");
    }
    let theme = w.git("", &["ls-tree", "HEAD", "vendor/theme"]);
    assert!(theme.starts_with("160000 "), "{theme}");
}

#[test]
fn a_nested_repository_is_left_out_however_deep_the_folder_of_another_mac_is() {
    for folder in ["air", "machines/air/home"] {
        let config = format!("[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"{folder}\"\n");
        let w = World::new("deepnested", &config);
        w.put(&format!("{folder}/.zshrc"), "1\n");
        w.put(&format!("{folder}/.DS_Store"), "x");
        w.nested(&format!("{folder}/.vim"));
        let said = w.commits();
        let left =
            format!("left out of the commit: {folder}/.vim; a folder with a .git of its own");
        assert!(said.contains(&left), "{folder} {said}");
        assert!(!said.contains(".DS_Store"), "{folder} {said}");
        assert_eq!(w.held(), [format!("{folder}/.zshrc")]);
    }
}

#[test]
fn files_that_were_a_nested_repository_are_committed_however_deep_they_are() {
    for folder in ["air", "machines/air/home"] {
        let config = format!("[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"{folder}\"\n");
        let w = World::new("deepformer", &config);
        let nested = format!("{folder}/.config/nvim");
        w.put(&format!("{folder}/.zshrc"), "1\n");
        w.nested(&nested);
        w.start();
        w.no_longer_nested(&nested);
        w.commits();
        let held = [format!("{nested}/vimrc"), format!("{folder}/.zshrc")];
        assert_eq!(w.held(), held);
    }
}

#[test]
fn a_submodule_below_a_subfolder_stays_a_link() {
    let w = World::new("below", "[machine.Desk]\n");
    std::fs::rename(w.dir.join("repo"), w.dir.join("inner")).unwrap();
    std::fs::create_dir_all(w.dir.join("repo")).unwrap();
    std::fs::rename(w.dir.join("inner/.git"), w.dir.join("repo/.git")).unwrap();
    std::fs::rename(w.dir.join("inner"), w.dir.join("repo/mac")).unwrap();
    w.nested("mac/files/home/.vim");
    w.put(
        ".gitmodules",
        "[submodule \"vim\"]\n\tpath = mac/files/home/.vim\n",
    );
    w.start();
    w.put("mac/files/home/.zshrc", "1\n");
    let (code, said) = w.commit_in("repo/mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.git("", &["ls-tree", "-r", "HEAD", "mac/files/home/.vim"]);
    assert!(held.starts_with("160000 "), "{held}");
}

#[test]
fn a_gitmodules_git_cannot_read_stops_the_commit() {
    let w = World::new("broken", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    w.put("files/home/.zshrc", "2\n");
    w.put(".gitmodules", "[submodule\n");
    let (code, said) = w.commit();
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("git could not read .gitmodules"), "{said}");
}

#[test]
fn a_heimr_toml_that_is_a_link_is_not_committed() {
    let w = World::new("linked", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    let (config, main) = (w.dir.join("repo/heimr.toml"), w.dir.join("repo/main.toml"));
    std::fs::rename(&config, &main).unwrap();
    std::os::unix::fs::symlink("main.toml", &config).unwrap();
    let (code, said) = w.heimr_in("repo", PATH, &["check"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("heimr.toml is a symbolic link"), "{said}");
    w.git("", &["add", "heimr.toml"]);
    let staged = "staged heimr.toml: it is a symbolic link";
    w.refused_everywhere("repo", staged, "heimr.toml is a symbolic link");
    std::fs::remove_file(&config).unwrap();
    std::fs::rename(&main, &config).unwrap();
    w.git("", &["config", "core.symlinks", "false"]);
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(staged), "{said}");
    w.git("", &["config", "core.symlinks", "true"]);
    w.put("files/home/.zshrc", "2\n");
    w.commits();
    let held = w.git("", &["ls-tree", "HEAD", "heimr.toml"]);
    assert!(held.starts_with("100644 "), "{held}");
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
}

#[test]
fn a_heimr_toml_git_has_in_other_letters_is_named_with_the_way_out() {
    let w = World::new("letter", "[machine.Desk]\n");
    w.put("files/home/.zshrc", "1\n");
    w.start();
    let top = std::fs::canonicalize(w.dir.join("repo")).unwrap();
    let top = top.display();
    w.git("", &["mv", "heimr.toml", "Heimr.toml"]);
    w.git("", &["commit", "--quiet", "-m", "letters"]);
    let wrong = "file Heimr.toml has to be called heimr.toml";
    let staged = format!("staged heimr.toml: the {wrong}");
    let way = format!("`git -C {top} mv -- Heimr.toml heimr.toml` renames it");
    w.refused_everywhere("repo", &staged, wrong);
    w.refused_everywhere("repo", &staged, &way);
    w.git("", &["mv", "--", "Heimr.toml", "heimr.toml"]);
    w.commits();
    assert!(w.git("", &["ls-files"]).contains("heimr.toml"));

    let id = w.git("", &["rev-parse", "HEAD:heimr.toml"]);
    let second = format!("100644,{id},HEIMR.toml");
    w.git("", &["update-index", "--add", "--cacheinfo", &second]);
    let way = format!("`git -C {top} rm --cached -- HEIMR.toml` removes it from Git");
    let staged = "staged heimr.toml: the file HEIMR.toml has to be called";
    w.refused_everywhere("repo", staged, &way);
    w.git("", &["rm", "--quiet", "--cached", "--", "HEIMR.toml"]);
    let (code, said) = w.heimr_in("repo", PATH, &["check"]);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn something_in_place_of_the_folder_of_heimr_toml_is_named_unless_the_commit_replaces_it() {
    let w = World::new("folder", "[machine.Desk]\n");
    w.start();
    w.git("", &["mv", "heimr.toml", "aside"]);
    w.put("mac/heimr.toml", &format!("[machine.Desk]\n{OFF}"));
    w.git("", &["commit", "--quiet", "-m", "moved"]);
    let id = w.git("", &["rev-parse", "HEAD:aside"]);
    let other = format!("120000,{id},MAC");
    w.git("", &["update-index", "--add", "--cacheinfo", &other]);
    let wrong = "MAC is a link or a file where the folder of heimr.toml belongs";
    let staged = format!("staged heimr.toml: {wrong}");
    w.refused_everywhere("repo/mac", &staged, wrong);
    w.git("", &["update-index", "--force-remove", "MAC"]);
    let same = format!("120000,{id},mac");
    w.git("", &["update-index", "--add", "--cacheinfo", &same]);
    w.git("", &["commit", "--quiet", "-m", "link"]);
    let (code, said) = w.commit_in("repo/mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.git("", &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(held, "aside\nmac/heimr.toml");
}

#[test]
fn a_new_repository_without_a_commit_is_named_and_stops_the_commit() {
    for folder in ["files/home/.nest", "Casks/own"] {
        let w = World::new("nocommit", &with_tap("\"me/mac/foo\""));
        w.put("Casks/foo.rb", FOO);
        w.start();
        let before = w.held();
        w.put("files/home/.zshrc", "2\n");
        w.put(&format!("{folder}/n.txt"), "n\n");
        w.git(folder, &["init", "--quiet"]);
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{folder} {said}");
        let why = format!("{folder}/; a folder with a .git of its own");
        assert!(said.contains(&why), "{folder} {said}");
        assert!(!said.contains("git add failed"), "{folder} {said}");
        assert_eq!(w.held(), before, "{folder}");
    }
}

fn hidden_by_the_user(set: Option<&str>, on_mac: &str) -> World {
    let w = World::new("userrule", "[machine.Desk]\n");
    if let Some(set) = set {
        w.git("", &["config", "--global", "core.excludesFile", set]);
    }
    w.put(&format!("../home/{on_mac}"), "/files/home/.env.*\n");
    w.put("files/home/.gitignore", ".env.local\n");
    w.put("files/home/.zshrc", "1\n");
    w
}

#[test]
fn a_rule_of_the_user_counts_although_a_managed_gitignore_hides_the_file_too() {
    let cases = [
        (None, ".config/git/ignore"),
        (Some("~/.ignored"), ".ignored"),
        (Some("~/my rules [1]"), "my rules [1]"),
    ];
    for (set, on_mac) in cases {
        let w = hidden_by_the_user(set, on_mac);
        w.commits();
        let before = w.held();
        assert_eq!(before, ["files/home/.gitignore", "files/home/.zshrc"]);
        w.put("files/home/.env.local", "DB_HOST=db.internal\n");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{on_mac} {said}");
        let why = "files/home/.env.local; the rule /files/home/.env.* in ";
        assert!(said.contains(why), "{on_mac} {said}");
        assert!(
            said.contains(&format!("home/{on_mac} hides them")),
            "{said}"
        );
        assert_eq!(w.held(), before, "{on_mac}");
    }
}

#[test]
fn a_rule_of_the_user_counts_also_when_git_gets_a_relative_path_to_it() {
    let w = World::new("userrelative", "[machine.Desk]\n");
    w.git("", &["config", "core.excludesFile", "my rules"]);
    w.put("my rules", "/files/home/.env.*\n");
    w.put("files/home/.gitignore", ".env.local\n");
    w.commits();
    w.put("files/home/.env.local", "DB_HOST=db.internal\n");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let why = hides("files/home/.env.local", "/files/home/.env.*", "my rules");
    assert!(said.contains(&why), "{said}");
    w.git(
        "",
        &["config", "core.excludesFile", "files/home/.gitignore"],
    );
    w.commits();
    let held = ["files/home/.env.local", "files/home/.gitignore"];
    assert_eq!(w.held(), held);
}

const ODD_NAMES: [&str; 13] = [
    "notes ", " notes", "a\"b", "a\\b", "a\nb", "a\n", "a\tb", "\u{e4}", "o\u{308}", "[c]*?", "-e",
    ":d", ":(top)f",
];

#[test]
fn a_deleted_file_is_committed_whatever_its_name_looks_like() {
    let with = "[profile.work]\n\n[machine.Desk]\nprofiles = [\"work\"]\n";
    let names = ODD_NAMES.map(|name| vec![name]);
    for names in names.into_iter().chain([ODD_NAMES.to_vec()]) {
        let w = World::new("odd", with);
        w.put("files/home/.zshrc", "1\n");
        for name in &names {
            w.put(&format!("files/profiles/work/{name}"), "1\n");
        }
        w.start();
        std::fs::remove_dir_all(w.dir.join("repo/files/profiles")).unwrap();
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}"));
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{names:?}");
        assert_eq!(w.held(), ["files/home/.zshrc"], "{names:?}");
    }
}

#[test]
fn a_deleted_picture_with_an_odd_name_is_committed() {
    let allowed = |name: &&str| !name.contains(char::is_control);
    for name in ODD_NAMES.into_iter().filter(allowed) {
        let name = format!("{name}.png");
        let quoted = format!("{name:?}").replace("\\u{308}", "\u{308}");
        let picture = format!(
            "[machine.Desk]\nwallpaper = {{ source = \"file\", path = {} }}\n",
            quoted.replacen('"', "\"Pics/", 1)
        );
        let w = World::new("oddpicture", &picture);
        w.put("files/home/.zshrc", "1\n");
        w.put(&format!("Pics/{name}"), "x");
        w.commits();
        assert_eq!(w.held().len(), 2, "{name:?}");
        std::fs::remove_dir_all(w.dir.join("repo/Pics")).unwrap();
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}"));
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{name:?}");
    }
}

#[test]
fn a_repository_whose_folder_starts_with_a_space_can_be_committed() {
    let w = World::new("spaced", "[machine.Desk]\n");
    let config = std::fs::read_to_string(w.dir.join("repo/heimr.toml")).unwrap();
    w.put(" mac/heimr.toml", &config);
    w.put(" mac/files/home/.zshrc", "1\n");
    w.git(" mac", &["add", "heimr.toml"]);
    let (code, said) = w.commit_in("repo/ mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.git("", &["ls-tree", "-r", "-z", "--name-only", "HEAD"]);
    assert_eq!(held, "mac/files/home/.zshrc\0 mac/heimr.toml\0");
}

#[test]
fn a_submodule_is_known_in_a_repository_whose_folder_ends_with_a_space() {
    let w = with_submodule("spaceafter", "[machine.Desk]\n", "files/home/.vim");
    std::fs::rename(w.dir.join("repo"), w.dir.join("repo ")).unwrap();
    let (code, said) = w.commit_in("repo ", PATH);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Nothing to commit"), "{said}");
}

#[test]
fn a_path_from_heimr_toml_names_no_other_file() {
    let picture = "[machine.Desk]\nwallpaper = { source = \"file\", path = \"Pics/w[1].jpg\" }\n";
    let air = "[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"macs/a[i]*\"\n";
    let plain = "[machine.Desk]\n";
    for (n, (before, after, own, mine)) in [
        (plain, picture, "Pics/w[1].jpg", "Pics/w1.jpg"),
        (plain, air, "macs/a[i]*/.zshrc", "macs/air/.zshrc"),
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("pattern{n}"), before);
        w.start();
        w.put("heimr.toml", &format!("{after}\n{OFF}"));
        w.put(own, "1\n");
        w.put(mine, "private\n");
        w.commits();
        assert_eq!(w.held(), [*own], "{n}");
        w.git("", &["add", mine]);
        w.git("", &["commit", "--quiet", "-m", "mine"]);
        w.put(mine, "private too\n");
        w.put(own, "2\n");
        w.commits();
        assert_eq!(w.git("", &["diff", "--name-only"]), *mine, "{n}");
        let own = w.dir.join("repo").join(own);
        std::fs::remove_file(&own).unwrap();
        let _ = std::fs::remove_dir(own.parent().unwrap());
        w.put("heimr.toml", &format!("{before}\n{OFF}"));
        w.commits();
        assert_eq!(w.held(), [*mine], "{n}");
        assert_eq!(w.git("", &["diff", "--name-only"]), *mine, "{n}");
    }
}

fn with_submodule(name: &str, config: &str, folder: &str) -> World {
    let w = World::new(name, config);
    w.put("files/home/.zshrc", "1\n");
    w.nested(folder);
    let modules = format!("[submodule \"dots\"]\n\tpath = {folder}\n\turl = ./dots\n");
    w.put(".gitmodules", &modules);
    w.start();
    w
}

const MODULE_PLACES: [&str; 4] = [
    "files",
    "files/home",
    "files/home/.vim",
    "files/home/.config/nvim",
];

fn managed_in(folder: &str) -> String {
    match folder {
        "files" => "files/home/.zshrc".to_string(),
        _ => format!("{folder}/vimrc"),
    }
}

fn in_a_submodule(files: &str) -> String {
    format!("left out of the commit: {files}; changes inside a submodule have to be committed there first")
}

#[test]
fn a_change_in_a_managed_folder_that_is_a_submodule_is_named_until_it_is_committed_there() {
    for (n, folder) in MODULE_PLACES.iter().enumerate() {
        let w = with_submodule(&format!("ownmodule{n}"), "[machine.Desk]\n", folder);
        let said = w.commits();
        assert!(said.contains("Nothing to commit"), "{folder} {said}");
        assert!(!said.contains("left out"), "{folder} {said}");
        let changed = managed_in(folder);
        w.put(&changed, "changed\n");
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
        let said = w.commits();
        assert!(said.contains(&in_a_submodule(&changed)), "{folder} {said}");
        assert!(said.contains("Committed"), "{folder} {said}");
        w.git(folder, &["commit", "--quiet", "-am", "changed"]);
        let said = w.commits();
        assert!(!said.contains("left out"), "{folder} {said}");
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{folder}");
    }
}

#[test]
fn a_capture_that_the_commit_left_out_is_not_taken_for_committed() {
    for committed_there in [false, true] {
        let w = with_submodule("captured-module", "[machine.Desk]\n", "files/home/.vim");
        let own = w.dir.join("home/.vim/vimrc");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "x\n").unwrap();
        std::fs::write(w.dir.join("home/.zshrc"), "1\n").unwrap();
        let heimr = |what: &[&str]| w.heimr_in("repo", PATH, what);
        let (code, said) = heimr(&["apply", "--all", "--yes"]);
        assert_eq!(code, 0, "{said}");
        std::fs::write(&own, "mine\n").unwrap();
        let (code, said) = heimr(&["capture", "--yes"]);
        assert_eq!(code, 0, "{said}");
        let module = "files/home/.vim";
        if committed_there {
            w.git(module, &["commit", "--quiet", "-am", "mine"]);
        }
        let said = w.commits();
        assert_eq!(said.contains("left out"), !committed_there, "{said}");
        match committed_there {
            true => w.git(module, &["checkout", "--quiet", "HEAD~1", "--", "vimrc"]),
            false => w.git(module, &["checkout", "--quiet", "--", "vimrc"]),
        };
        let (_, said) = heimr(&["status", "files"]);
        let expected = if committed_there {
            "1 to apply"
        } else {
            "1 to capture"
        };
        assert!(said.contains(expected), "{said}");
    }
}

fn captured_in_a_submodule(name: &str) -> World {
    let w = with_submodule(name, "[machine.Desk]\n", "files/home/.vim");
    let own = w.dir.join("home/.vim/vimrc");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "x\n").unwrap();
    std::fs::write(w.dir.join("home/.zshrc"), "1\n").unwrap();
    let (code, said) = w.heimr_in("repo", PATH, &["apply", "--all", "--yes"]);
    assert_eq!(code, 0, "{said}");
    std::fs::write(&own, "mine\n").unwrap();
    let (code, said) = w.heimr_in("repo", PATH, &["capture", "--yes"]);
    assert_eq!(code, 0, "{said}");
    w
}

fn capture_is_open(w: &World) {
    let undo = ["checkout", "--quiet", "--", "vimrc"];
    w.git("files/home/.vim", &undo);
    let (_, said) = w.heimr_in("repo", PATH, &["status", "files"]);
    assert!(said.contains("1 to capture"), "{said}");
}

#[test]
fn a_capture_left_out_of_a_submodule_without_its_git_stays_open() {
    let w = captured_in_a_submodule("captured-nogit");
    let git = w.dir.join("repo/files/home/.vim/.git");
    let kept = w.dir.join("kept.git");
    std::fs::rename(&git, &kept).unwrap();
    let said = w.commits();
    assert!(said.contains("is a submodule without its Git"), "{said}");
    std::fs::rename(&kept, &git).unwrap();
    capture_is_open(&w);
}

#[test]
fn a_capture_left_out_of_the_commit_stays_open_when_the_remote_has_new_commits() {
    let w = captured_in_a_submodule("captured-behind");
    let origin = w.dir.join("origin.git").to_string_lossy().into_owned();
    let pro = w.dir.join("pro").to_string_lossy().into_owned();
    w.git("", &["init", "--quiet", "--bare", &origin]);
    w.git("", &["remote", "add", "origin", &origin]);
    w.git("", &["push", "--quiet", "-u", "origin", "main"]);
    w.git("", &["clone", "--quiet", &origin, &pro]);
    std::fs::write(w.dir.join("pro/other.txt"), "x\n").unwrap();
    w.git("../pro", &["add", "other.txt"]);
    w.git("../pro", &["commit", "--quiet", "-m", "other"]);
    w.git("../pro", &["push", "--quiet"]);
    let (code, said) = w.heimr_in("repo", PATH, &["commit", "--push"]);
    assert_eq!(code, 0, "{said}");
    assert!(w.dir.join("repo/other.txt").exists(), "{said}");
    capture_is_open(&w);
}

#[test]
fn files_in_a_submodule_are_not_named_when_git_is_told_to_ignore_them() {
    let folder = "files/home/dots";
    let rule = |file: &str, what: &str| {
        let key = "submodule.dots.ignore".to_string();
        let file = file.split(' ').map(String::from);
        let args = ["config".to_string()].into_iter().chain(file);
        args.chain([key, what.to_string()]).collect::<Vec<_>>()
    };
    let list = "-f .gitmodules";
    for (n, (rules, changed, new)) in [
        (vec![], true, true),
        (vec![rule(list, "none")], true, true),
        (vec![rule(list, "untracked")], true, false),
        (vec![rule(list, "dirty")], false, false),
        (vec![rule(list, "all")], false, false),
        (vec![rule("--local", "dirty")], false, false),
        (vec![rule(list, "all"), rule("--local", "none")], true, true),
    ]
    .into_iter()
    .enumerate()
    {
        let w = with_submodule(&format!("ignoredmodule{n}"), "[machine.Desk]\n", folder);
        for rule in &rules {
            let args: Vec<&str> = rule.iter().map(String::as_str).collect();
            w.git("", &args);
        }
        w.put(&managed_in(folder), "changed\n");
        w.put(&format!("{folder}/newrc"), "new\n");
        let said = w.commits();
        let names = |file: &str| said.contains(file);
        assert_eq!(names(&managed_in(folder)), changed, "{rules:?} {said}");
        assert_eq!(names(&format!("{folder}/newrc")), new, "{rules:?} {said}");
        assert_eq!(names("left out"), changed, "{rules:?} {said}");
    }
}

#[test]
fn an_empty_folder_of_a_submodule_neither_stops_a_commit_nor_is_named() {
    for folder in MODULE_PLACES {
        let w = with_submodule("emptymodule", "[machine.Desk]\n", folder);
        std::fs::remove_dir_all(w.dir.join("repo").join(folder)).unwrap();
        std::fs::create_dir_all(w.dir.join("repo").join(folder)).unwrap();
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
        let said = w.commits();
        assert!(!said.contains("left out"), "{folder} {said}");
        let link = w.git("", &["ls-tree", "HEAD", folder]);
        assert!(link.starts_with("160000 "), "{folder} {link}");
    }
}

#[test]
fn folders_in_a_submodule_do_not_stop_the_commit_whatever_they_hold() {
    let config = "files.dir = \"./files/home\"\n\n[machine.Desk]\n\n[machine.Air]\nfiles.dir = \"files/air\"\n";
    let w = with_submodule("emptyinside", config, "files");
    std::fs::remove_dir_all(w.dir.join("repo/files/home")).unwrap();
    std::fs::create_dir_all(w.dir.join("repo/files/home")).unwrap();
    std::fs::create_dir_all(w.dir.join("repo/files/air")).unwrap();
    w.put("files/readme", "not of a Mac\n");
    w.put("heimr.toml", &format!("{config}\n{OFF}\n"));
    let said = w.commits();
    assert!(said.contains("Committed"), "{said}");
    assert!(
        said.contains(&in_a_submodule("files/home/.zshrc")),
        "{said}"
    );
    w.put("files/air/.zshrc", "1\n");
    let said = w.commits();
    let both = "files/home/.zshrc, files/air/.zshrc";
    assert!(said.contains(&in_a_submodule(both)), "{said}");
}

#[test]
fn a_change_inside_a_submodule_does_not_stop_the_push() {
    for folder in ["files", "files/home"] {
        let w = with_submodule("modulepush", "[machine.Desk]\n", folder);
        w.git("..", &["init", "--quiet", "--bare", "remote.git"]);
        w.git("", &["remote", "add", "origin", "../remote.git"]);
        w.git("", &["push", "--quiet", "-u", "origin", "main"]);
        w.git("..", &["clone", "--quiet", "remote.git", "other"]);
        w.put("../other/note", "1\n");
        w.git("../other", &["add", "note"]);
        w.git("../other", &["commit", "--quiet", "-m", "note"]);
        w.git("../other", &["push", "--quiet"]);
        let changed = managed_in(folder);
        w.put(&changed, "changed\n");
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
        let (code, said) = w.heimr_in("repo", PATH, &["commit", "--push"]);
        assert_eq!(code, 0, "{folder} {said}");
        assert!(said.contains(&in_a_submodule(&changed)), "{folder} {said}");
        let ahead = w.git("", &["rev-list", "--count", "origin/main..HEAD"]);
        assert_eq!(ahead, "0", "{folder}");
        let kept = std::fs::read_to_string(w.dir.join("repo").join(&changed)).unwrap();
        assert_eq!(kept, "changed\n", "{folder}");
    }
}

fn shared_with_another_mac(name: &str, folder: &str) -> World {
    let w = with_submodule(name, "[machine.Desk]\n", folder);
    w.git("", &["config", "--global", "protocol.file.allow", "always"]);
    w.git("..", &["init", "--quiet", "--bare", "dots.git"]);
    let dots = w.dir.join("dots.git").to_string_lossy().into_owned();
    w.git(folder, &["remote", "add", "origin", &dots]);
    w.git(folder, &["push", "--quiet", "-u", "origin", "main"]);
    let set = ["config", "-f", ".gitmodules", "submodule.dots.url", &dots];
    w.git("", &set);
    w.git("", &["commit", "--quiet", "-am", "url"]);
    w.git("..", &["init", "--quiet", "--bare", "remote.git"]);
    w.git("", &["remote", "add", "origin", "../remote.git"]);
    w.git("", &["push", "--quiet", "-u", "origin", "main"]);
    let clone = ["clone", "--quiet", "--recurse-submodules", "remote.git"];
    w.git("..", &[&clone[..], &["other"]].concat());
    w
}

fn recorded_by_another_mac(w: &World, folder: &str, file: &str) -> String {
    let there = format!("../other/{folder}");
    w.git(&there, &["checkout", "--quiet", "-B", "main"]);
    w.put(&format!("{there}/{file}"), "theirs\n");
    w.git(&there, &["add", "-A"]);
    w.git(&there, &["commit", "--quiet", "-m", "theirs"]);
    w.git(&there, &["push", "--quiet", "origin", "main"]);
    w.git("../other", &["pull", "--quiet", "--rebase"]);
    w.git("../other", &["commit", "--quiet", "-am", "newer dots"]);
    w.git("../other", &["push", "--quiet"]);
    w.git(&there, &["rev-parse", "HEAD"])
}

fn commit_and_push(w: &World) -> String {
    let (code, said) = w.heimr_in("repo", PATH, &["commit", "--push"]);
    assert_eq!(code, 0, "{said}");
    said
}

fn older_commit(w: &World, folder: &str) -> String {
    let repo = w.dir.join("repo").to_string_lossy().into_owned();
    format!("left out of the commit: {folder}; the commit checked out in this submodule does not contain the one the repository records for it; `git -C {repo} submodule update --init --merge -- {folder}` brings that one in, `git -C {repo} add -- {folder}` records the one checked out here instead")
}

const BRING_IN: [&str; 5] = ["submodule", "update", "--init", "--merge", "--"];

#[test]
fn the_commit_another_mac_recorded_for_a_submodule_is_not_taken_back() {
    for (n, folder) in MODULE_PLACES.iter().enumerate() {
        let w = shared_with_another_mac(&format!("newerdots{n}"), folder);
        let there = |w: &World| w.git("", &["rev-parse", &format!("origin/main:{folder}")]);
        let theirs = recorded_by_another_mac(&w, folder, "theirs");
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
        commit_and_push(&w);
        assert_eq!(there(&w), theirs, "{folder}");
        let said = commit_and_push(&w);
        assert!(said.contains(&older_commit(&w, folder)), "{folder} {said}");
        assert!(said.contains("nothing to commit"), "{folder} {said}");
        assert_eq!(there(&w), theirs, "{folder}");
        let theirs = recorded_by_another_mac(&w, folder, "more");
        w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n\n"));
        let said = commit_and_push(&w);
        assert!(said.contains("committed: "), "{folder} {said}");
        assert_eq!(there(&w), theirs, "{folder}");
        assert_eq!(
            w.git("", &["rev-list", "--count", "origin/main..HEAD"]),
            "0"
        );
        w.git("", &[&BRING_IN[..], &[*folder]].concat());
        let said = commit_and_push(&w);
        assert!(!said.contains("left out"), "{folder} {said}");
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{folder}");
        assert_eq!(there(&w), theirs, "{folder}");
    }
}

#[test]
fn sync_and_status_name_a_submodule_another_mac_recorded_a_newer_commit_for() {
    let folder = "files/home/dots";
    let w = shared_with_another_mac("newerdots-told", folder);
    let run = |args: &[&str]| w.heimr_in("repo", PATH, args).1;
    let repo = w.dir.join("repo").to_string_lossy().into_owned();
    let told = format!("{folder}: the commit checked out in this submodule does not contain the one the repository records for it; `git -C {repo} submodule update --init --merge -- {folder}` brings that one in");
    let ways = [&["sync"][..], &["sync", "--no-status"], &["status"]];
    for way in ways {
        let said = run(way);
        assert!(!said.contains("submodule"), "{way:?} {said}");
    }
    recorded_by_another_mac(&w, folder, "theirs");
    for way in ways {
        let said = run(way);
        assert_eq!(said.matches(&told).count(), 1, "{way:?} {said}");
    }
    for way in [
        &["status", "files"][..],
        &["status", "vimrc"],
        &["status", "--json"],
    ] {
        let said = run(way);
        assert!(!said.contains("submodule"), "{way:?} {said}");
    }
    w.git("", &[&BRING_IN[..], &[folder]].concat());
    for way in ways {
        let said = run(way);
        assert!(!said.contains("submodule"), "{way:?} {said}");
    }
}

#[test]
fn an_own_commit_in_a_submodule_is_recorded_once_it_contains_the_one_of_another_mac() {
    let w = shared_with_another_mac("bothdots", "files/home");
    w.git("", &["config", "fetch.recurseSubmodules", "false"]);
    let theirs = recorded_by_another_mac(&w, "files/home", "theirs");
    w.put("files/home/vimrc", "mine\n");
    w.git("files/home", &["commit", "--quiet", "-am", "mine"]);
    let (code, said) = w.heimr_in("repo", PATH, &["sync"]);
    assert_eq!(code, 0, "{said}");
    let said = commit_and_push(&w);
    assert!(said.contains(&older_commit(&w, "files/home")), "{said}");
    let recorded = |w: &World| w.git("", &["rev-parse", "origin/main:files/home"]);
    assert_eq!(recorded(&w), theirs);
    w.git("", &[&BRING_IN[..], &["files/home"]].concat());
    let said = commit_and_push(&w);
    assert!(!said.contains("left out"), "{said}");
    let mine = w.git("files/home", &["rev-parse", "HEAD"]);
    assert_eq!(recorded(&w), mine);
    for file in ["theirs", "vimrc"] {
        assert!(w.dir.join("repo/files/home").join(file).exists(), "{file}");
    }
}

#[test]
fn a_shallow_submodule_is_left_out_until_its_history_tells_which_commit_is_newer() {
    let folder = "files/home/.config/nvim";
    let w = shared_with_another_mac("shallowdots", folder);
    let there = format!("../other/{folder}");
    w.git(&there, &["checkout", "--quiet", "-B", "main"]);
    for n in ["1", "2", "3"] {
        w.put(&format!("{there}/vimrc"), n);
        w.git(&there, &["commit", "--quiet", "-am", n]);
    }
    w.git(&there, &["push", "--quiet", "origin", "main"]);
    let newest = w.git(&there, &["rev-parse", "HEAD"]);
    let path = w.dir.to_string_lossy().into_owned();
    let url = format!("file://{path}/dots.git");
    std::fs::remove_dir_all(w.dir.join("repo").join(folder)).unwrap();
    let set = ["config", "-f", ".gitmodules", "submodule.dots.url", &url];
    w.git("", &set);
    let update = ["submodule", "--quiet", "update", "--depth", "1"];
    w.git("", &[&update[..], &["--init"]].concat());
    w.git("", &["commit", "--quiet", "-am", "url"]);
    let recorded = |w: &World| w.git("", &["rev-parse", &format!("HEAD:{folder}")]);
    let before = recorded(&w);
    w.git("", &[&update[..], &["--remote"]].concat());
    assert_eq!(w.git(folder, &["rev-parse", "HEAD"]), newest);
    let said = w.commits();
    let left = format!("left out of the commit: {folder}; this submodule is a shallow clone, so Git cannot determine whether the commit checked out here contains the one the repository records for it; `git -C {path}/repo/{folder} fetch --unshallow` fetches the missing history, `git -C {path}/repo add -- {folder}` records the one checked out here as it is");
    assert!(said.contains(&left), "{said}");
    assert_eq!(recorded(&w), before);
    w.git(folder, &["fetch", "--quiet", "--unshallow"]);
    let said = w.commits();
    assert!(!said.contains("left out"), "{said}");
    assert_eq!(recorded(&w), newest);
}

#[test]
fn a_shallow_submodule_known_to_be_older_is_named_as_older() {
    let folder = "files/home";
    let w = shared_with_another_mac("shallowolder", folder);
    let older = w.git(folder, &["rev-parse", "HEAD"]);
    w.put(&format!("{folder}/vimrc"), "newer\n");
    w.git(folder, &["commit", "--quiet", "-am", "newer"]);
    w.commits();
    let shallow = w.git(folder, &["rev-parse", "--git-path", "shallow"]);
    let shallow = w.dir.join("repo").join(folder).join(shallow);
    std::fs::write(shallow, format!("{older}\n")).unwrap();
    w.git(folder, &["reset", "--quiet", "--hard", &older]);
    let said = w.commits();
    assert!(said.contains(&older_commit(&w, folder)), "{said}");
}

#[test]
fn an_older_commit_of_a_submodule_is_recorded_when_it_is_staged_by_hand() {
    let w = shared_with_another_mac("olderdots", "files/home");
    let older = w.git("files/home", &["rev-parse", "HEAD"]);
    recorded_by_another_mac(&w, "files/home", "theirs");
    let (code, said) = w.heimr_in("repo", PATH, &["sync"]);
    assert_eq!(code, 0, "{said}");
    w.git("", &["add", "--", "files/home"]);
    let said = commit_and_push(&w);
    assert!(!said.contains("left out"), "{said}");
    let recorded = w.git("", &["rev-parse", "origin/main:files/home"]);
    assert_eq!(recorded, older);
}

#[test]
fn a_submodule_with_a_new_commit_is_named_as_a_file_heimr_commit_takes() {
    let config = "[machine.Desk]\nfiles.dir = \"dots/desk\"\n";
    let w = with_submodule("aheadmodule", config, "dots");
    w.put("dots/desk/.zshrc", "1\n");
    w.git("dots", &["add", "-A"]);
    w.git("dots", &["commit", "--quiet", "-m", "desk"]);
    w.commits();
    w.git("..", &["init", "--quiet", "--bare", "remote.git"]);
    w.git("", &["remote", "add", "origin", "../remote.git"]);
    w.git("", &["push", "--quiet", "-u", "origin", "main"]);
    w.git("..", &["clone", "--quiet", "remote.git", "other"]);
    w.put("../other/note", "1\n");
    w.git("../other", &["add", "note"]);
    w.git("../other", &["commit", "--quiet", "-m", "note"]);
    w.git("../other", &["push", "--quiet"]);
    w.put("heimr.toml", &format!("{config}{OFF}\n"));
    w.commits();
    w.put("dots/desk/.zshrc", "2\n");
    w.git("dots", &["commit", "--quiet", "-am", "changed"]);
    let (code, said) = w.heimr_in("repo", PATH, &["sync"]);
    assert_ne!(code, 0, "{said}");
    let way = "uncommitted changes in dots; commit them with `heimr ";
    assert!(said.contains(way), "{said}");
    commit_and_push(&w);
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
}

#[test]
fn files_in_a_submodule_without_its_git_are_named_with_a_way_out() {
    for folder in ["files", "files/home", "files/home/.config/nvim"] {
        let w = shared_with_another_mac("bareclone", folder);
        w.git(
            "..",
            &[
                "clone",
                "--quiet",
                "--no-recurse-submodules",
                "remote.git",
                "new",
            ],
        );
        let new = managed_in(folder).replace("vimrc", ".zshrc");
        w.put(&format!("../new/{new}"), "changed\n");
        w.put("../new/heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
        let (code, said) = w.commit_in("new", PATH);
        assert_eq!(code, 0, "{folder} {said}");
        let repo = w.dir.join("new").to_string_lossy().into_owned();
        let way = format!("left out of the commit: {new}; {folder} is a submodule without its Git repository here; move the folder elsewhere, run `git -C {repo} submodule update --init -- {folder}` and move the files back, or remove the submodule from .gitmodules and run `git -C {repo} add .gitmodules` to commit them here");
        assert!(said.contains(&way), "{folder} {said}");
        let there = w.dir.join("new").join(folder);
        std::fs::rename(there, w.dir.join("elsewhere")).unwrap();
        w.git("../new", &["submodule", "update", "--init", "--", folder]);
        w.put(&format!("../new/{new}"), "changed\n");
        let (code, said) = w.commit_in("new", PATH);
        assert_eq!(code, 0, "{folder} {said}");
        assert!(said.contains(&in_a_submodule(&new)), "{folder} {said}");
        std::fs::remove_file(w.dir.join("new").join(folder).join(".git")).unwrap();
        w.put("../new/.gitmodules", "");
        w.git("..", &["-C", &repo, "add", ".gitmodules"]);
        let (code, said) = w.commit_in("new", PATH);
        assert_eq!(code, 0, "{folder} {said}");
        assert!(!said.contains("left out"), "{folder} {said}");
        let held = w.git("../new", &["show", &format!("HEAD:{new}")]);
        assert_eq!(held, "changed", "{folder}");
        assert_eq!(w.git("../new", &["status", "--porcelain"]), "", "{folder}");
    }
}

#[test]
fn the_way_out_for_a_submodule_without_its_git_works_below_a_folder() {
    let w = World::new("lowbare", "[machine.Desk]\n");
    let folder = "mac/files/home/dots";
    w.put("mac/heimr.toml", &format!("[machine.Desk]\n{OFF}"));
    w.nested(folder);
    let modules = format!("[submodule \"dots\"]\n\tpath = {folder}\n\turl = ./dots\n");
    w.put(".gitmodules", &modules);
    w.start();
    std::fs::remove_dir_all(w.dir.join("repo").join(folder).join(".git")).unwrap();
    w.put(&format!("{folder}/vimrc"), "changed\n");
    let (code, said) = w.commit_in("repo/mac", PATH);
    assert_eq!(code, 0, "{said}");
    let top = std::fs::canonicalize(w.dir.join("repo")).unwrap();
    let record = "commit -m 'Remove a submodule' -- .gitmodules";
    let way = format!("run `git -C {} {record}`", top.display());
    assert!(said.contains(&way), "{said}");
    w.put(".gitmodules", "");
    let top = top.to_string_lossy();
    let record = ["commit", "-m", "Remove a submodule", "--", ".gitmodules"];
    w.git("..", &[&["-C", &*top][..], &record].concat());
    let (code, said) = w.commit_in("repo/mac", PATH);
    assert_eq!(code, 0, "{said}");
    let held = w.git("", &["show", &format!("HEAD:{folder}/vimrc")]);
    assert_eq!(held, "changed");
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
}

#[test]
fn an_older_submodule_in_a_repository_below_a_folder_is_left_out_and_does_not_stop_the_push() {
    let w = World::new("lowmodule", "[machine.Desk]\n");
    let folder = "mac/files/home";
    let config = format!("[machine.Desk]\n{OFF}");
    w.put("mac/heimr.toml", &config);
    w.nested(folder);
    let modules = format!("[submodule \"dots\"]\n\tpath = {folder}\n\turl = ./dots\n");
    w.put(".gitmodules", &modules);
    w.start();
    w.put("mac/files/home/vimrc", "newer\n");
    w.git(folder, &["commit", "--quiet", "-am", "newer"]);
    w.git("", &["commit", "--quiet", "-am", "newer dots"]);
    let recorded = w.git(folder, &["rev-parse", "HEAD"]);
    w.git(folder, &["reset", "--quiet", "--hard", "HEAD~1"]);
    w.git("..", &["init", "--quiet", "--bare", "remote.git"]);
    w.git("", &["remote", "add", "origin", "../remote.git"]);
    w.git("", &["push", "--quiet", "-u", "origin", "main"]);
    w.git("..", &["clone", "--quiet", "remote.git", "other"]);
    w.put("../other/note", "1\n");
    w.git("../other", &["add", "note"]);
    w.git("../other", &["commit", "--quiet", "-m", "note"]);
    w.git("../other", &["push", "--quiet"]);
    w.put("mac/heimr.toml", &format!("{config}\n"));
    let (code, said) = w.heimr_in("repo/mac", PATH, &["commit", "--push"]);
    assert_eq!(code, 0, "{said}");
    let left = "left out of the commit: files/home; the commit checked out in this submodule does not contain";
    assert!(said.contains(left), "{said}");
    let here = w.git("", &["rev-parse", &format!("origin/main:{folder}")]);
    assert_eq!(here, recorded);
    let ahead = w.git("", &["rev-list", "--count", "origin/main..HEAD"]);
    assert_eq!(ahead, "0");
}

#[test]
fn a_newer_commit_of_a_submodule_staged_by_hand_still_stops_a_sync() {
    let w = shared_with_another_mac("stagedlink", "files/home");
    w.put("files/home/vimrc", "mine\n");
    w.git("files/home", &["commit", "--quiet", "-am", "mine"]);
    w.git("", &["add", "--", "files/home"]);
    w.git("files/home", &["reset", "--quiet", "--hard", "HEAD~1"]);
    w.put("heimr.toml", &format!("[machine.Desk]\n{OFF}\n"));
    w.git("", &["commit", "--quiet", "-m", "own", "--", "heimr.toml"]);
    w.put("../other/note", "1\n");
    w.git("../other", &["add", "note"]);
    w.git("../other", &["commit", "--quiet", "-m", "note"]);
    w.git("../other", &["push", "--quiet"]);
    let staged = w.git("", &["rev-parse", ":files/home"]);
    let (code, said) = w.heimr_in("repo", PATH, &["sync"]);
    assert_ne!(code, 0, "{said}");
    assert!(
        said.contains("uncommitted changes in files/home; "),
        "{said}"
    );
    assert_eq!(w.git("", &["rev-parse", ":files/home"]), staged);
}

#[test]
fn a_commit_that_fails_leaves_the_index_as_it_was() {
    for born in [true, false] {
        let w = World::new("refusedhook", "[machine.Desk]\n");
        w.put("files/home/.zshrc", "1\n");
        if born {
            w.start();
        }
        w.put("files/home/.zshrc", "2\n");
        w.put("files/home/.mine", "1\n");
        w.git("", &["add", "files/home/.mine"]);
        w.put("files/home/.mine", "2\n");
        w.put("files/home/.new", "1\n");
        let state = |w: &World| {
            let status = w.git("", &["status", "--porcelain", "-uall"]);
            [status, w.git("", &["diff", "--cached"])]
        };
        let before = state(&w);
        w.put(".git/hooks/pre-commit", "#!/bin/sh\necho no >&2\nexit 1\n");
        let hook = w.dir.join("repo/.git/hooks/pre-commit");
        let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&hook, runs).unwrap();
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("git commit failed"), "{said}");
        assert_eq!(state(&w), before, "{born}");
        std::fs::remove_file(&hook).unwrap();
        w.git("", &["config", "user.name", ""]);
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{said}");
        assert_eq!(state(&w), before, "{born} {said}");
        w.git("", &["config", "--unset", "user.name"]);
        w.commits();
        assert_eq!(w.git("", &["status", "--porcelain"]), "", "{born}");
    }
}

#[test]
fn a_commit_that_fails_keeps_files_announced_with_git_add() {
    for born in [true, false] {
        let w = World::new("announced", "[machine.Desk]\n");
        w.put("files/home/.zshrc", "1\n");
        w.put(".gitignore", "ignored\n");
        if born {
            w.start();
        }
        w.put("files/home/.zshrc", "2\n");
        let announced = ["files/home/.new", "mine [1]", "ignored"];
        for name in announced {
            w.put(name, "1\n");
        }
        w.git("", &[&["add", "-N", "-f", "--"][..], &announced].concat());
        let before = w.git("", &["status", "--porcelain", "-uall"]);
        let new = before.lines().filter(|l| l.trim_start().starts_with("A "));
        assert_eq!(new.count(), 3, "{before}");
        w.put(".git/info/exclude", "/files/home/.hidden\n");
        w.put("files/home/.hidden", "1\n");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("so nothing was committed"), "{said}");
        assert_eq!(w.git("", &["status", "--porcelain", "-uall"]), before);
        std::fs::remove_file(w.dir.join("repo/files/home/.hidden")).unwrap();
        w.git("", &["config", "user.name", ""]);
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{said}");
        assert_eq!(w.git("", &["status", "--porcelain", "-uall"]), before);
    }
}

#[test]
fn a_commit_refused_for_the_encoding_leaves_no_converted_heimr_toml_behind() {
    let w = World::new("encoding", "[machine.Desk]\n");
    w.start();
    let config = format!("# B\u{fc}ro\n[machine.Desk]\n\n{OFF}");
    w.put("heimr.toml", &config);
    w.put(
        ".gitattributes",
        "*.toml working-tree-encoding=ISO-8859-1\n",
    );
    w.git("", &["add", ".gitattributes"]);
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("staged heimr.toml"), "{said}");
    w.put(".gitattributes", "");
    w.git("", &["add", ".gitattributes"]);
    w.commits();
    assert_eq!(w.git("", &["show", "HEAD:heimr.toml"]), config.trim());
}

#[test]
fn an_outdated_catalog_is_named_with_the_command_that_writes_it_again() {
    let w = World::new("catalog-check", "[machine.Desk]\n");
    w.start();
    w.put("docs/catalog.md", "mine\n");
    let check = |w: &World| w.heimr_in("repo", PATH, &["docs", "--check"]);
    let (code, said) = check(&w);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("docs\" writes it again"), "{said}");
    w.commits();
    let (code, said) = check(&w);
    assert_eq!(code, 0, "{said}");
}

#[test]
fn heimr_commit_says_that_it_wrote_the_catalog_only_when_it_changed() {
    let w = World::new("catalog-told", "[machine.Desk]\n");
    w.start();
    for text in ["", "mine\n"] {
        w.put("docs/catalog.md", text);
        let said = w.commits();
        assert!(said.contains("Wrote"), "{said}");
        let said = w.commits();
        assert!(!said.contains("Wrote"), "{said}");
        assert!(said.contains("Nothing to commit"), "{said}");
    }
}

#[test]
fn a_heimr_toml_staged_by_hand_in_another_encoding_is_not_committed_later() {
    let w = World::new("encoding-by-hand", "[machine.Desk]\n");
    w.start();
    let config = format!("# B\u{fc}ro\n[machine.Desk]\n\n{OFF}");
    w.put("heimr.toml", &config);
    let rule = "*.toml working-tree-encoding=ISO-8859-1\n";
    w.put(".gitattributes", rule);
    w.put("notes.txt", "mine\n");
    w.git("", &["add", ".gitattributes", "heimr.toml", "notes.txt"]);
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    let told =
        "heimr.toml was staged in another encoding than UTF-8, so heimr took it back out of the next commit";
    assert!(said.contains(told), "{said}");
    let staged = w.git("", &["diff", "--cached", "--name-only"]);
    assert_eq!(staged, ".gitattributes\nnotes.txt");
    let (code, said) = w.commit();
    assert_eq!(code, 1, "{said}");
    assert!(!said.contains(told), "{said}");
    w.put(".gitattributes", "");
    w.git("", &["add", ".gitattributes"]);
    w.commits();
    assert_eq!(w.git("", &["show", "HEAD:heimr.toml"]), config.trim());
}

#[test]
fn only_what_is_staged_in_another_encoding_is_taken_out_and_named() {
    let plain = format!("[machine.Desk]\n\n{OFF}\n# B\u{fc}ro\n");
    let base = "# heimr projects update-base wrote this copy from commit cccccccccccccccccccccccccccccccccccccccc; sha256 of the lines below: 767c77690da082fc85e26d5eb46705da91d1751d46d46f81147980ca865666a6\n[defaults.\"dev.t\"]\nk = 1\n";
    for (name, rule, own_encoded) in [
        (
            "attribute-later",
            "*.toml working-tree-encoding=ISO-8859-1\n",
            false,
        ),
        (
            "beside-base",
            "heimr.toml working-tree-encoding=ISO-8859-1\n",
            true,
        ),
    ] {
        let w = World::new(name, "[machine.Desk]\n");
        w.start();
        w.put("heimr.toml", &plain);
        w.put("base.toml", base);
        if own_encoded {
            w.put(".gitattributes", rule);
        }
        w.git("", &["add", "heimr.toml", "base.toml"]);
        w.put("heimr.toml", &format!("{plain}# more\n"));
        w.put(".gitattributes", rule);
        w.git("", &["add", ".gitattributes"]);
        let before = w.git("", &["diff", "--cached", "--name-only"]);
        assert_eq!(before, ".gitattributes\nbase.toml\nheimr.toml", "{name}");
        let (code, said) = w.commit();
        assert_eq!(code, 1, "{name}: {said}");
        assert!(!said.contains("base.toml was staged"), "{name}: {said}");
        let named = said.contains("heimr.toml was staged in another encoding");
        assert_eq!(named, own_encoded, "{name}: {said}");
        let staged = w.git("", &["diff", "--cached", "--name-only"]);
        let own = if own_encoded { "" } else { "\nheimr.toml" };
        assert_eq!(staged, format!(".gitattributes\nbase.toml{own}"), "{name}");
    }
}

const KEY: &str =
    "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNz\n-----END OPENSSH PRIVATE KEY-----\n";

fn whole_domain(value: plist::Value, binary: bool) -> Vec<u8> {
    let mut inner = plist::Dictionary::new();
    inner.insert("session".into(), value);
    let mut domain = plist::Dictionary::new();
    domain.insert("n".into(), 1.into());
    domain.insert("list".into(), plist::Value::Array(vec![inner.into()]));
    let mut out = Vec::new();
    let domain = plist::Value::Dictionary(domain);
    match binary {
        true => domain.to_writer_binary(&mut out).unwrap(),
        false => domain.to_writer_xml(&mut out).unwrap(),
    }
    out
}

#[test]
fn a_key_or_token_in_the_file_of_a_whole_domain_stops_the_commit() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let slack = format!("xoxb-{}", "a1B2".repeat(13));
    let (is_key, is_token) = ("looks like a private key", "holds what looks like a GitHub");
    let is_slack = "holds what looks like a Slack";
    let umlaut = format!("für {token}");
    let hidden = plist::Value::Data(token.clone().into_bytes());
    let inner = |binary| plist::Value::Data(whole_domain(slack.as_str().into(), binary));
    let twice = plist::Value::Data(whole_domain(inner(true), false));
    let wide = plist::Value::Data(whole_domain(umlaut.as_str().into(), true));
    let units = |unit: fn(u16) -> [u8; 2]| umlaut.encode_utf16().flat_map(unit).collect();
    let little = plist::Value::Data(units(u16::to_le_bytes));
    let big = plist::Value::Data(units(u16::to_be_bytes));
    let mut n = 0;
    for place in ["plists/a.plist", "a.plist", "files/defaults/a.plist"] {
        for binary in [false, true] {
            for (value, why) in [
                (KEY.into(), is_key),
                (token.as_str().into(), is_token),
                (slack.as_str().into(), is_slack),
                (umlaut.as_str().into(), is_token),
                (hidden.clone(), is_token),
                (inner(true), is_slack),
                (twice.clone(), is_slack),
                (wide.clone(), is_token),
                (little.clone(), is_token),
                (big.clone(), is_token),
            ] {
                if place != "plists/a.plist" && why != is_key {
                    continue;
                }
                n += 1;
                let w = World::new(&format!("whole{n}"), "[machine.Desk]\n");
                w.start();
                let config = format!(
                    "[machine.Desk]\n\n[defaults_whole]\n\"com.a.b\" = \"./{place}\"\n{OFF}"
                );
                w.put("heimr.toml", &config);
                w.put(place, "");
                let file = w.dir.join("repo").join(place);
                std::fs::write(&file, whole_domain(value, binary)).unwrap();
                w.git("", &["add", "-A"]);
                let told = format!("defaults_whole com.a.b: ./{place} {why}");
                w.refused_everywhere("repo", &told, &told);
                let (_, first) = w.heimr_in("repo", PATH, &["check", "--staged"]);
                assert_eq!(first.matches(why).count(), 1, "{first}");

                std::fs::write(&file, whole_domain("ghp_short".into(), binary)).unwrap();
                let (code, said) = w.heimr_in("repo", PATH, &["check", "--staged"]);
                assert_eq!(code, 1, "{place} {binary} {said}");
                let staged = format!("staged {place} {why}");
                assert!(said.contains(&staged), "{said}");
                for secret in [&token, &slack, "b3BlbnNz"] {
                    assert!(!said.contains(secret), "{said}");
                    assert!(!first.contains(secret), "{first}");
                }
                w.commits();
                assert_eq!(w.held(), [place]);
            }
        }
    }
}

#[test]
fn files_remove_asks_when_git_lost_the_content_of_the_last_commit() {
    let w = World::new("lost", "[machine.Desk]\n");
    for name in [".gone", ".broken", ".kept", ".sound", ".d/a", ".d/b"] {
        w.put(&format!("files/home/{name}"), &format!("{name}\n"));
    }
    w.start();
    let object = |name: &str| {
        let sum = w.git("", &["rev-parse", &format!("HEAD:files/home/{name}")]);
        w.dir
            .join("repo/.git/objects")
            .join(&sum[..2])
            .join(&sum[2..])
    };
    std::fs::remove_file(object(".gone")).unwrap();
    std::fs::remove_file(object(".d/a")).unwrap();
    std::fs::remove_file(object(".broken")).unwrap();
    std::fs::write(object(".broken"), "no object").unwrap();
    for name in [".gone", ".broken"] {
        let (code, said) = w.heimr_in("repo", PATH, &["files", "remove", &format!("~/{name}")]);
        let why = "Git does not report whether the last commit has it";
        assert!(code == 2 && said.contains(why), "{name} {code} {said}");
        assert!(w.held_here(name), "{name}");
    }
    let (code, said) = w.heimr_in("repo", PATH, &["files", "remove", "~/.kept"]);
    assert_eq!(code, 0, "{said}");
    assert!(!w.held_here(".kept") && w.held_here(".sound"));
    let (code, said) = w.heimr_in("repo", PATH, &["files", "remove", "~/.d"]);
    let only = "files/home/.d/a is not the same on this Mac";
    assert!(code == 2 && said.contains(only), "{code} {said}");
}

#[test]
fn a_whole_domain_without_a_key_is_committed_and_a_false_alarm_has_a_way_out() {
    let w = World::new("harmless", "[machine.Desk]\n");
    let config = "[machine.Desk]\n\n[defaults_whole]\n\"com.a.b\" = \"p/a.plist\"\n";
    w.put("heimr.toml", &format!("{config}{OFF}"));
    w.put("p/a.plist", "");
    let file = w.dir.join("repo/p/a.plist");
    let parts = [
        "starts with npm_",
        "a1B2a1B2a1",
        "b1B2a1B2a1",
        "c1B2a1B2a1",
        "d1B2a1B2a1",
    ];
    let split: Vec<plist::Value> = parts.into_iter().map(plist::Value::from).collect();
    std::fs::write(&file, whole_domain(split.into(), true)).unwrap();
    w.commits();
    assert_eq!(w.held(), ["p/a.plist"]);
    std::fs::write(&file, whole_domain(KEY.into(), true)).unwrap();
    assert_eq!(w.commit().0, 1);
    w.git("", &["add", "p/a.plist"]);
    w.git("", &["commit", "--quiet", "--no-verify", "-m", "by hand"]);
    assert_eq!(w.git("", &["status", "--porcelain"]), "");
}

fn terminal_profile(command: &str, binary: bool) -> Vec<u8> {
    let mut profile = plist::Dictionary::new();
    profile.insert("name".into(), "work".into());
    profile.insert("type".into(), "Window Settings".into());
    profile.insert("CommandString".into(), command.into());
    let mut out = Vec::new();
    let profile = plist::Value::Dictionary(profile);
    match binary {
        true => profile.to_writer_binary(&mut out).unwrap(),
        false => profile.to_writer_xml(&mut out).unwrap(),
    }
    out
}

#[test]
fn a_token_in_the_terminal_profile_stops_the_commit() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let why = "holds what looks like a GitHub";
    let places = ["term/work.terminal", "files/defaults/t.plist"];
    for (n, place) in places.into_iter().enumerate() {
        for binary in [false, true] {
            let w = World::new(&format!("terminal{n}{binary}"), "[machine.Desk]\n");
            w.start();
            let config = format!("[machine.Desk]\n\n[terminal]\nplist = \"./{place}\"\n{OFF}");
            w.put("heimr.toml", &config);
            w.put(place, "");
            let file = w.dir.join("repo").join(place);
            let command = format!("TOKEN={token} zsh");
            std::fs::write(&file, terminal_profile(&command, binary)).unwrap();
            w.git("", &["add", "-A"]);
            let told = format!("terminal plist ./{place} {why}");
            w.refused_everywhere("repo", &told, &told);
            let (_, first) = w.heimr_in("repo", PATH, &["check", "--staged"]);
            assert_eq!(first.matches(why).count(), 1, "{first}");
            assert!(
                first.contains("remove it from the file, or remove [terminal] from"),
                "{first}"
            );
            assert!(!first.contains(&token), "{first}");

            std::fs::write(&file, terminal_profile("zsh", binary)).unwrap();
            let (code, said) = w.heimr_in("repo", PATH, &["check", "--staged"]);
            let staged = format!("staged {place} {why}");
            assert!(code == 1 && said.contains(&staged), "{said}");
            w.commits();
            assert_eq!(w.held(), [place]);
        }
    }
}

#[test]
fn a_staged_file_whose_line_is_gone_from_the_config_still_stops_the_commit() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let why = "staged p/a.plist holds what looks like a GitHub token";
    for (name, named) in [
        ("whole", "[defaults_whole]\n\"com.a.b\" = \"p/a.plist\"\n"),
        ("terminal", "[terminal]\nplist = \"./p/a.plist\"\n"),
    ] {
        let w = World::new(
            &format!("gone-{name}"),
            &format!("[machine.Desk]\n\n{named}"),
        );
        w.put("p/a.plist", "");
        let file = w.dir.join("repo/p/a.plist");
        std::fs::write(&file, terminal_profile("zsh", true)).unwrap();
        w.start();
        std::fs::write(&file, terminal_profile(&token, true)).unwrap();
        w.git("", &["add", "p/a.plist"]);
        w.put("heimr.toml", &format!("[machine.Desk]\n\n{OFF}"));
        let before = w.git("", &["rev-parse", "HEAD"]);
        let (code, said) = w.commit();
        assert!(code == 1 && said.contains(why), "{name} {said}");
        assert!(!said.contains(&token), "{said}");
        assert_eq!(w.git("", &["rev-parse", "HEAD"]), before);
        let way = "rm --cached p/a.plist` removes the file from the repository";
        assert!(said.contains(way), "{said}");

        w.git("", &["rm", "--quiet", "--cached", "p/a.plist"]);
        w.commits();
        assert!(w.held().is_empty(), "{:?}", w.held());
        assert!(file.exists());
    }
}

#[test]
fn a_staged_file_below_files_stops_the_commit_until_its_token_is_gone() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let place = "files/defaults/a.plist";
    let config = format!("[machine.Desk]\n\n[defaults_whole]\n\"com.a.b\" = \"{place}\"\n");
    let w = World::new("gone-files", &config);
    w.put(place, "");
    let file = w.dir.join("repo").join(place);
    std::fs::write(&file, terminal_profile("zsh", true)).unwrap();
    w.start();
    std::fs::write(&file, terminal_profile(&token, true)).unwrap();
    w.git("", &["add", place]);
    w.put("heimr.toml", &format!("[machine.Desk]\n\n{OFF}"));
    let (code, said) = w.commit();
    let why = format!(
        "staged {place} holds what looks like a GitHub token; remove it from the file, then run"
    );
    assert!(code == 1 && said.contains(&why), "{said}");
    std::fs::write(&file, terminal_profile("bash", true)).unwrap();
    w.git("", &["add", place]);
    w.commits();
    assert_eq!(w.held(), [place]);
}

#[test]
fn a_file_whose_line_endings_git_changes_is_named() {
    let changed = "Git changed the line endings from CRLF to LF in what it commits of ";
    let rule = "files/home/.gitattributes";
    for (n, (auto, rules, told)) in [
        (Some("input"), None, true),
        (Some("true"), None, true),
        (None, Some("* text eol=lf\n"), true),
        (None, None, false),
        (None, Some("* text eol=crlf\n"), false),
        (None, Some("* text eol=lf filter=none\n"), false),
    ]
    .into_iter()
    .enumerate()
    {
        let w = World::new(&format!("line-ends{n}"), "[machine.Desk]\n");
        w.start();
        if let Some(auto) = auto {
            w.git("", &["config", "core.autocrlf", auto]);
        }
        if let Some(rules) = rules {
            w.put(rule, rules);
        }
        w.put("files/home/.tool r\u{e4}c", "a\r\nb\r\n");
        w.put("files/home/.plain", "a\nb\n");
        let said = w.commits();
        let named = format!("{changed}files/home/.tool r\u{e4}c, so the other Macs get LF");
        assert_eq!(said.contains(&named), told, "{auto:?} {rules:?} {said}");
        assert_eq!(said.contains("line endings"), told, "{said}");
        assert!(w.held().contains(&"files/home/.plain".to_string()));
        assert!(!w.commits().contains("line endings"));
    }
}
