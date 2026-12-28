use crate::support::{child, load, printed, setup_as, text};
use heimr::commands::{self, ApplyOptions, UndoOptions};
use heimr::ctx::Ctx;
use heimr::edit::{self, FileOptions, FileRemoval};
use heimr::fake::FakeSystem;
use heimr::state::State;
use heimr::system::System;
use std::path::Path;

const HOME: &str = "/Users/test";
const COPY: &str = "/repo/files/home/.zshrc";
const FILE: &str = "/Users/test/.zshrc";
const DOTS: &str = "/Users/test/.dots/zshrc";

fn mac(repo: &[u8], behind: Option<&[u8]>) -> FakeSystem {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new(COPY), repo);
    if let Some(data) = behind {
        sys.add_file_mode(Path::new(DOTS), data, 0o600);
    }
    sys.add_dir_link(Path::new(FILE), Path::new(DOTS));
    sys.set_answers(&["y"; 9]);
    sys
}

fn apply(sys: &FakeSystem, (filter, all, person): (Option<&str>, bool, bool)) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = person;
    let options = ApplyOptions::default().yes(true).all(all);
    commands::apply(&ctx, &mut state, Some("files"), filter, options).unwrap()
}

fn undo(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    commands::undo(
        &ctx,
        &mut state,
        None,
        None,
        UndoOptions::default().yes(true),
    )
    .unwrap()
}

fn linked(sys: &FakeSystem) -> bool {
    sys.read_link(Path::new(FILE)).as_deref() == Some(Path::new(DOTS))
}

fn plan(sys: &FakeSystem, filter: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    commands::plan(&ctx, &mut state, Some("files"), filter, Default::default()).unwrap()
}

#[test]
fn a_file_goes_where_a_link_was_and_the_linked_file_stays() {
    let sys = mac(b"new\n", Some(b"old\n"));
    assert_eq!(apply(&sys, (None, true, true)), 0);
    assert!(!sys.is_symlink(Path::new(FILE)));
    assert_eq!(sys.file_text(Path::new(FILE)).unwrap(), "new\n");
    assert_eq!(sys.mode_of(Path::new(FILE)), Some(0o600));
    assert_eq!(sys.file_text(Path::new(DOTS)).unwrap(), "old\n");
    assert_eq!(undo(&sys), 0);
    assert!(linked(&sys));
    assert_eq!(sys.file_text(Path::new(FILE)).unwrap(), "old\n");
}

#[test]
fn a_link_stays_while_nobody_is_at_the_mac() {
    let sys = mac(b"new\n", Some(b"old\n"));
    assert_eq!(apply(&sys, (None, true, false)), 1);
    assert!(linked(&sys));
    assert_eq!(sys.file_text(Path::new(DOTS)).unwrap(), "old\n");
}

#[test]
fn a_link_with_the_same_contents_goes_only_when_it_is_named() {
    let sys = mac(b"same\n", Some(b"same\n"));
    assert_eq!(plan(&sys, None), 0);
    assert_eq!(apply(&sys, (None, true, true)), 0);
    assert!(linked(&sys));
    sys.add_file(Path::new("/repo/files/home/.tool/a"), b"same\n");
    let inside = Path::new("/Users/test/.tool/a");
    sys.add_dir_link(inside, Path::new(DOTS));
    assert_eq!(apply(&sys, (Some("~/.tool"), false, true)), 0);
    assert!(sys.is_symlink(inside));
    assert_eq!(apply(&sys, (Some("~/.tool"), true, true)), 0);
    assert!(!sys.is_symlink(inside) && linked(&sys));
    assert_eq!(apply(&sys, (Some(".zshrc"), false, false)), 0);
    assert!(linked(&sys));
    assert_eq!(plan(&sys, Some(".zshrc")), 2);
    assert_eq!(apply(&sys, (Some(".zshrc"), false, true)), 0);
    assert!(!sys.is_symlink(Path::new(FILE)));
    assert_eq!(plan(&sys, Some(".zshrc")), 0);
    assert_eq!(undo(&sys), 0);
    assert!(linked(&sys));
}

#[test]
fn undo_leaves_a_link_somebody_made_since() {
    let sys = mac(b"new\n", Some(b"old\n"));
    apply(&sys, (None, true, true));
    sys.link(Path::new(FILE), Path::new("/Users/test/.other"))
        .unwrap();
    assert_eq!(undo(&sys), 1);
    assert!(!linked(&sys));
    sys.link(Path::new(FILE), Path::new(DOTS)).unwrap();
    assert_eq!(undo(&sys), 0);
    assert!(linked(&sys));
}

#[test]
fn a_link_that_leads_nowhere_is_replaced_and_comes_back() {
    let sys = mac(b"new\n", None);
    assert_eq!(apply(&sys, (None, true, true)), 0);
    assert_eq!(sys.file_text(Path::new(FILE)).unwrap(), "new\n");
    assert!(!sys.is_symlink(Path::new(FILE)));
    assert_eq!(undo(&sys), 0);
    assert!(linked(&sys));
}

#[test]
fn nothing_is_written_through_a_linked_folder_or_over_one() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let home = Path::new(HOME);
    sys.add_file(Path::new("/repo/files/home/.config/tool/rc"), b"new\n");
    sys.add_file(Path::new("/repo/files/home/.vim"), b"new\n");
    sys.add_file(&home.join(".dots/tool/rc"), b"old\n");
    sys.add_dir_link(&home.join(".config/tool"), &home.join(".dots/tool"));
    sys.add_dir_link(&home.join(".vim"), &home.join(".dots/tool"));
    sys.set_answers(&["y"; 9]);
    assert_eq!(apply(&sys, (None, true, true)), 1);
    assert_eq!(sys.file_text(&home.join(".dots/tool/rc")).unwrap(), "old\n");
    sys.add_dir_link(&home.join(".lost"), &home.join(".nothing"));
    let (ctx, _) = load(&sys);
    assert!(heimr::links::over(&ctx, ".lost").is_some());
    assert!(heimr::links::over(&ctx, ".lost/rc").is_none());
    assert!(sys.is_symlink(&home.join(".vim")));
    assert!(sys.is_symlink(&home.join(".config/tool")));
}

#[test]
fn a_failed_swap_leaves_the_link() {
    let sys = mac(b"new\n", Some(b"old\n"));
    sys.fail_once(&format!("over {FILE}"));
    assert_eq!(apply(&sys, (None, true, true)), 1);
    assert!(linked(&sys));
}

fn remove_beside_links(path: &str) {
    let sys = mac(b"new\n", Some(b"new\n"));
    for (name, to) in [(".bashrc", COPY), (".profile", "/repo/files/home/.d/a")] {
        sys.add_file(Path::new(to), b"new\n");
        sys.add_file(&Path::new("/repo/files/home").join(name), b"old\n");
        sys.add_dir_link(&Path::new(HOME).join(name), Path::new(to));
    }
    let (ctx, mut state) = load(&sys);
    let wish = FileRemoval {
        yes: true,
        ..Default::default()
    };
    edit::files_remove_and(&ctx, &mut state, path, wish).unwrap();
}

#[test]
fn other_links_scenario() {
    if child() {
        for path in ["~/.zshrc", "~/.d", "~/.profile"] {
            remove_beside_links(path);
        }
    }
}

#[test]
fn files_remove_names_another_link_to_the_copy() {
    let out = printed!("other_links_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "is a link to a copy that leaves the repository, and it leads nowhere without it";
    for link in ["~/.bashrc", "~/.profile"] {
        assert!(flat.contains(&format!("{link} {why}")), "{out}");
    }
    assert_eq!(flat.matches(why).count(), 2, "{out}");
}

fn add(sys: &FakeSystem, path: &str, follow: bool) -> Result<i32, String> {
    let (ctx, mut state) = load(sys);
    let options = FileOptions::default().follow(follow);
    let done = edit::files_add(&ctx, &mut state, path, options, None);
    done.map_err(|e| format!("{e:#}"))
}

#[test]
fn follow_stores_what_the_link_points_at() {
    let sys = mac(b"x", Some(b"mine\n"));
    sys.remove(Path::new(COPY)).unwrap();
    let why = add(&sys, "~/.zshrc", false).unwrap_err();
    assert!(
        why.contains("is a symbolic link to ~/.dots/zshrc")
            && why.contains("`heimr files add ~/.zshrc --follow`"),
        "{why}"
    );
    assert!(sys.file(Path::new(COPY)).is_none());
    assert_eq!(add(&sys, "~/.zshrc", true).unwrap(), 0);
    assert_eq!(sys.file_text(Path::new(COPY)).unwrap(), "mine\n");
    assert!(
        text(&sys).contains("\".zshrc\" = \"600\""),
        "{}",
        text(&sys)
    );
    assert!(linked(&sys));
    assert_eq!(plan(&sys, None), 0);
}

#[test]
fn follow_goes_neither_out_of_home_nor_to_a_secret() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let home = Path::new(HOME);
    sys.add_file(Path::new("/etc/hosts"), b"x\n");
    sys.add_file(Path::new("/repo/files/home/x"), b"x\n");
    sys.add_file(&home.join(".netrc"), b"machine x\n");
    let link = |name: &str, to: &str| sys.add_dir_link(&home.join(name), Path::new(to));
    link("out", "/etc/hosts");
    link("in", "/repo/files/home/x");
    link("net", "/Users/test/.netrc");
    link("gone", "/Users/test/.nothing");
    for (name, part) in [
        ("out", "outside the home folder"),
        ("in", "outside the home folder"),
        ("net", "holds logins for servers"),
        (
            "gone",
            "is a symbolic link to ~/.nothing, and there is nothing",
        ),
    ] {
        let why = add(&sys, name, true).unwrap_err();
        assert!(why.contains(part), "{name}: {why}");
        assert!(sys
            .file(&Path::new("/repo/files/home").join(name))
            .is_none());
    }
}

#[test]
fn files_add_takes_nothing_from_a_repo_in_the_home_folder() {
    let repo = Path::new(HOME).join(".config/heimr/repo");
    for (path, link) in [
        (".config/heimr/repo/files/home/.zshrc", None),
        ("rc", Some(("rc", "files/home/.zshrc"))),
        ("dots/.zshrc", Some(("dots", "files/home"))),
    ] {
        let sys = FakeSystem::new("Air");
        sys.add_file(&repo.join("heimr.toml"), b"[machine.Air]\n");
        sys.add_file(&repo.join("files/home/.zshrc"), b"x\n");
        if let Some((from, to)) = link {
            sys.add_dir_link(&Path::new(HOME).join(from), &repo.join(to));
        }
        let state_path = Path::new("/state.json").to_path_buf();
        let machine = Some("Air".to_string());
        let ctx = Ctx::load(&sys, Some(repo.clone()), machine, Some(state_path)).unwrap();
        let mut state = State::load(&sys, &ctx.state_path).unwrap();
        let options = FileOptions::default().follow(true);
        let why = edit::files_add(&ctx, &mut state, path, options, None).unwrap_err();
        assert!(
            format!("{why:#}").contains("lies inside the repository itself"),
            "{path}: {why:#}"
        );
        let copy = repo.join("files/home").join(path);
        assert!(sys.file(&copy).is_none(), "{path}");
    }
}

#[test]
fn a_file_with_references_goes_where_a_link_was() {
    let sys = setup_as("Air", "[files]\nsecrets = [\".npmrc\"]\n\n[machine.Air]\n");
    let home = Path::new(HOME);
    sys.add_file(
        Path::new("/repo/files/home/.npmrc"),
        b"token={{secret op://Private/npm/token}}\n",
    );
    sys.add_file(&home.join(".dots/npmrc"), b"token=old\n");
    sys.add_dir_link(&home.join(".npmrc"), &home.join(".dots/npmrc"));
    sys.set_output(
        "op read --no-newline op://Private/npm/token",
        0,
        "s3cret-value",
    );
    sys.set_answers(&["y"; 9]);
    assert_eq!(apply(&sys, (Some(".npmrc"), false, false)), 0);
    assert!(sys.is_symlink(&home.join(".npmrc")));
    assert_eq!(apply(&sys, (Some(".npmrc"), false, true)), 0);
    assert_eq!(
        sys.file_text(&home.join(".npmrc")).unwrap(),
        "token=s3cret-value\n"
    );
    assert_eq!(sys.mode_of(&home.join(".npmrc")), Some(0o600));
    assert_eq!(
        sys.file_text(&home.join(".dots/npmrc")).unwrap(),
        "token=old\n"
    );
    assert_eq!(undo(&sys), 0);
    assert!(sys.is_symlink(&home.join(".npmrc")));
    sys.add_file_mode(&home.join(".dots/npmrc"), b"token=s3cret-value\n", 0o600);
    assert_eq!(apply(&sys, (Some(".npmrc"), false, true)), 0);
    assert!(!sys.is_symlink(&home.join(".npmrc")));
}
