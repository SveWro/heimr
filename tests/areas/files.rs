use crate::support::{
    capture_notes, child, committed, load, printed, quiet, rerun, row_status, setup_as, text,
};
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::edit::{FileOptions, FileRemoval};
use heimr::fake::FakeSystem;
use heimr::file_delete::Delete;
use heimr::model::Status;
use heimr::system::System;
use heimr::{commands, edit};
use std::path::Path;

#[test]
fn files_dir_outside_the_repository_is_refused() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\ndir = \"/Users/test/.ssh\"\n",
    );
    sys.add_file(Path::new("/Users/test/.ssh/id_ed25519"), b"key");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert!(
        rows.is_empty(),
        "{:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("files.dir")),
        "{problems:?}"
    );
    let sys = setup_as("Air", "[machine.Air]\n\n[files]\ndir = \"files/home\"\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x");
    let (ctx, state) = load(&sys);
    assert_eq!(
        commands::collect(&ctx, &state, Some("files"), None)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_private_file_that_becomes_a_program_stays_unreadable_for_others() {
    let mac = Path::new("/Users/test/bin/backup");
    for (before, after) in [(0o600, 0o700), (0o700, 0o700), (0o640, 0o750)] {
        let sys = setup_as("Air", "[machine.Air]\n");
        sys.add_file_mode(Path::new("/repo/files/home/bin/backup"), b"new\n", 0o755);
        sys.add_file_mode(mac, b"old\n", before);
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(true).yes(true);
        let code = commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap();
        assert_eq!(code, 0);
        assert_eq!(sys.file_text(mac).unwrap(), "new\n");
        let mode = sys.mode_of(mac).unwrap();
        assert_eq!(mode, after, "{before:o} became {mode:o}");
    }
}

#[test]
fn files_add_and_remove_touch_nothing_when_files_dir_is_no_folder_of_the_repository() {
    for (dir, there) in [
        ("/Users/test", "/Users/test"),
        ("/Users/test/", "/Users/test"),
        ("../outside", "/repo/../outside"),
        (".git", "/repo/.git"),
        ("sub/.GIT/x", "/repo/sub/.GIT/x"),
        (".", "/repo"),
        ("./.", "/repo"),
        ("././", "/repo"),
        ("./files/", "/repo/files"),
        ("", "/repo"),
    ] {
        let config = format!("[machine.Air]\n\n[files]\ndir = \"{dir}\"\n");
        let sys = setup_as("Air", &config);
        let held = Path::new(there).join(".zshrc");
        sys.add_file(&held, b"mine\n");
        sys.add_file(Path::new("/Users/test/.zshrc"), b"mine\n");
        sys.add_file(Path::new("/Users/test/new"), b"new\n");
        let (ctx, mut state) = load(&sys);
        for to in [None, Some("shared"), Some("here")] {
            let removed = edit::files_remove(&ctx, &mut state, "~/.zshrc", to);
            let why = format!("{:#}", removed.expect_err(dir));
            assert!(why.contains("files.dir"), "{dir}: {why}");
            let added = edit::files_add(&ctx, &mut state, "~/new", FileOptions::default(), to);
            let why = format!("{:#}", added.expect_err(dir));
            assert!(why.contains("files.dir"), "{dir}: {why}");
        }
        assert!(sys.file(&held).is_some(), "{dir}");
        assert!(sys.file(Path::new("/Users/test/.zshrc")).is_some(), "{dir}");
        assert!(!sys.called("write "), "{dir}: {:?}", sys.calls());
        assert!(!sys.called("remove "), "{dir}: {:?}", sys.calls());
    }
}

#[test]
fn the_folder_of_git_is_never_a_source_of_dotfiles() {
    let sys = setup_as("Air", "[machine.Air]\n\n[files]\ndir = \".git\"\n");
    sys.add_file(Path::new("/repo/.git/config"), b"[core]\n");
    let (ctx, state) = load(&sys);
    assert!(commands::collect(&ctx, &state, Some("files"), None)
        .unwrap()
        .is_empty());
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("shared: files.dir \".git\" lies in .git")),
        "{problems:?}"
    );
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zsh/theme/.git/config"), b"g\n");
    sys.add_file(Path::new("/repo/files/home/.zsh/theme/main.zsh"), b"t\n");
    sys.add_file(Path::new("/Users/test/.zsh/theme/.git/config"), b"g\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let ids: Vec<String> = rows.iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(ids, [".zsh/theme/main.zsh"]);
    let err = edit::files_add(
        &ctx,
        &mut state,
        "~/.zsh/theme/.git/config",
        FileOptions::default(),
        None,
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("belongs to a Git repository of its own"),
        "{err:#}"
    );
}

#[test]
fn capture_creates_no_hook_through_a_terminal_plist_in_git() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[terminal]\nplist = \".git/hooks/post-merge\"\n",
    );
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &crate::support::dict(&[("Default Window Settings", crate::support::s("Basic"))]),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        None,
        CaptureOptions::default().all(true).yes(true),
    );
    assert!(sys.file(Path::new("/repo/.git/hooks/post-merge")).is_none());
}

#[test]
fn early_files_are_written_first() {
    let sys = setup_as("Air", "[machine.Air]\n\n[files]\nearly = [\".zshrc\"]\n");
    sys.add_file(Path::new("/repo/files/home/.aaa"), b"a");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"z");
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let writes: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("write /Users/test/"))
        .collect();
    assert_eq!(writes[0], "write /Users/test/.zshrc", "{writes:?}");
}

#[test]
fn file_modes_are_compared_applied_and_captured() {
    let sys = setup_as(
        "Air",
        "[files]\nmode = { \".ssh/config\" = \"600\" }\n\n[machine.Air]\n",
    );
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), b"Host x\n");
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host x\n",
        Some(0o777),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, Status::New, "{:?}", rows[0].entry.note);
    assert!(rows[0]
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("the file has 777"));
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert_eq!(
        sys.mode_of(Path::new("/Users/test/.ssh/config")),
        Some(0o600)
    );
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync);
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host x\n",
        Some(0o644),
    )
    .unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("here"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("\"644\""), "{t}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry.note);
}

#[test]
fn files_add_remembers_the_mode_it_found() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(
        Path::new("/Users/test/.zshrc"),
        b"export X=1\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.zshrc",
        FileOptions::default().mode(Some("600")),
        None,
    )
    .unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, Status::Apply, "{:?}", rows[0].entry.note);
    assert!(rows[0]
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("the file has 644"));
}

#[test]
fn a_captured_mode_replaces_the_one_declared_above() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Air.files]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), b"Host x\n");
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host x\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        Some("~/.ssh/config"),
        CaptureOptions::default()
            .all(true)
            .to(Some("shared"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert_eq!(t.matches("\".ssh/config\" = ").count(), 1, "{t}");
    assert!(t.contains("\"644\""), "{t}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry.note);
    assert!(commands::problems(&ctx).unwrap().is_empty());
}

#[test]
fn files_add_refuses_a_symbolic_link() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_symlink(Path::new("/Users/test/.linked"), b"x\n");
    let (ctx, mut state) = load(&sys);
    let err = heimr::edit::files_add(&ctx, &mut state, "~/.linked", FileOptions::default(), None)
        .expect_err("a link is refused");
    assert!(err.to_string().contains("symbolic link"), "{err}");
    assert!(sys.file(Path::new("/repo/files/home/.linked")).is_none());
    sys.add_file(Path::new("/repo/files/home/.linked"), b"x\n");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert!(rows[0]
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("symbolic link"));
}

#[test]
fn linked_in_sync_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_symlink(Path::new("/Users/test/.linked"), b"x\n");
    sys.add_file(Path::new("/repo/files/home/.linked"), b"x\n");
    sys.add_file(Path::new("/repo/files/home/.plain"), b"y\n");
    sys.add_file(Path::new("/Users/test/.plain"), b"y\n");
    let (ctx, mut state) = load(&sys);
    commands::status(
        &ctx,
        &mut state,
        Some("files"),
        None,
        commands::StatusOptions::default(),
    )
    .unwrap();
}

#[test]
fn status_lists_a_file_in_sync_that_is_a_symbolic_link_on_this_mac() {
    let out = printed!("linked_in_sync_scenario");
    let line = out
        .lines()
        .find(|l| l.contains(".linked"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("apply will refuse it"), "{out}");
    assert!(!out.contains(".plain"), "{out}");
}

fn status(rows: &[commands::Row], id: &str) -> Status {
    rows.iter()
        .find(|r| r.entry.id == id)
        .map(|r| r.status)
        .unwrap_or_else(|| panic!("no row {id}"))
}

#[test]
fn a_copy_behind_a_link_out_of_the_repository_is_never_read() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_symlink(Path::new("/repo/files/home/key"), b"SECRET\n");
    sys.add_link(
        Path::new("/repo/files/home/key"),
        Path::new("/Users/test/.ssh/id_ed25519"),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let row = rows.iter().find(|r| r.entry.id == "key").unwrap();
    assert!(row
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("symbolic link"));
    let read = format!("{:?}", row.entry.repo);
    assert!(
        !read.contains(&heimr::areas::files::sha256(b"SECRET\n")),
        "{read}"
    );
}

#[test]
fn a_copy_that_links_into_the_git_folder_is_never_read() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_symlink(Path::new("/repo/files/home/.zshrc"), b"SECRET\n");
    sys.add_link(
        Path::new("/repo/files/home/.zshrc"),
        Path::new("/repo/.git/config"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.file(Path::new("/Users/test/.zshrc")).is_none());
    let notes = commands::config_notes(&ctx);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("files/home/.zshrc is a symbolic link that leads out")),
        "{notes:?}"
    );
}

#[test]
fn a_link_into_the_git_folder_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_symlink(Path::new("/repo/files/home/.gitcfg"), b"SECRET\n");
    sys.add_link(
        Path::new("/repo/files/home/.gitcfg"),
        Path::new("/repo/.git/config"),
    );
    let (ctx, mut state) = load(&sys);
    let files = Some("files");
    let yes = ApplyOptions::default().all(true).yes(true);
    commands::status(&ctx, &mut state, files, None, Default::default()).unwrap();
    commands::plan(&ctx, &mut state, files, None, Default::default()).unwrap();
    let code = commands::apply(&ctx, &mut state, files, None, yes).unwrap();
    println!("apply {code}");
    commands::diff(&ctx, &mut state, files, None).unwrap();
    let code = commands::capture(&ctx, &mut state, files, None, false).unwrap();
    println!("capture {code}");
}

#[test]
fn a_copy_behind_a_link_is_explained_as_a_file_in_the_repository() {
    let out = printed!("a_link_into_the_git_folder_scenario");
    assert!(!out.contains("a file in the home folder"), "{out}");
    assert!(!out.contains("could not be read on this Mac"), "{out}");
    let note = "a file in the repository lies behind a symbolic link heimr does not follow, and heimr check names it";
    assert_eq!(out.matches(note).count(), 4, "{out}");
    assert!(
        out.contains(
            "the file in the repository lies behind a symbolic link; nothing was compared"
        ),
        "{out}"
    );
    assert!(out.contains("apply 1"), "{out}");
    assert!(out.contains("capture 0"), "{out}");
}

#[test]
fn one_bad_dotfile_does_not_stop_the_others() {
    let sys = setup_as("Air", "[machine.Air]\n\n[files]\nearly = [\"a\"]\n");
    sys.add_file(Path::new("/repo/files/home/a"), b"A\n");
    sys.add_file(Path::new("/repo/files/home/b/c"), b"C\n");
    sys.add_file(Path::new("/repo/files/home/d"), b"D\n");
    sys.add_dir(Path::new("/Users/test/elsewhere"));
    sys.add_dir_link(
        Path::new("/Users/test/b"),
        Path::new("/Users/test/elsewhere"),
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_ne!(code, 0);
    assert_eq!(
        sys.file_text(Path::new("/Users/test/a")).as_deref(),
        Some("A\n")
    );
    assert_eq!(
        sys.file_text(Path::new("/Users/test/d")).as_deref(),
        Some("D\n")
    );
    assert!(sys.file(Path::new("/Users/test/b/c")).is_none());
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let c = rows.iter().find(|r| r.entry.id == "b/c").unwrap();
    assert!(c
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("symbolic link"));
}

#[test]
fn files_remove_stops_managing_a_file() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nmode = { \".netrc\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.netrc"), b"x\n");
    sys.add_file(Path::new("/Users/test/.netrc"), b"x\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_remove(&ctx, &mut state, "~/.netrc", None).unwrap();
    assert!(sys.file(Path::new("/repo/files/home/.netrc")).is_none());
    assert!(sys.file(Path::new("/Users/test/.netrc")).is_some());
    assert!(!text(&sys).contains(".netrc"), "{}", text(&sys));
}

#[test]
fn a_set_user_bit_on_this_mac_never_reaches_a_mode_heimr_writes() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file_mode(Path::new("/repo/files/home/tool"), b"new\n", 0o755);
    sys.add_file_mode(Path::new("/Users/test/tool"), b"old\n", 0o4755);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.mode_of(Path::new("/Users/test/tool")),
        Some(0o755),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn a_captured_mode_stays_with_a_file_that_belongs_to_this_mac() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(
        Path::new("/repo/files/machines/Air/.ssh/config"),
        b"Host x\n",
    );
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host x\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("files"), Some("~/.ssh/config"), true).unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[files]\nmode = { \".ssh/config\" = \"600\" }"),
        "{t}"
    );
    assert!(t.contains("\".ssh/config\" = \"644\""), "{t}");
    assert!(!t.contains("\"644\" ,"), "{t}");
    let machine = t.find("[machine.Air.files").expect("machine files table");
    assert!(t[machine..].contains("\"644\""), "{t}");
}

#[test]
fn a_new_mode_declaration_upstream_is_not_captured_over() {
    use heimr::areas::files::sha256;
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), b"old\n");
    sys.write(Path::new("/Users/test/.ssh/config"), b"new\n", Some(0o644))
        .unwrap();
    let (ctx, mut state) = load(&sys);
    state.set("files/.ssh/config", format!("sha256:{}", sha256(b"old\n")));
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(status(&rows, ".ssh/config"), Status::Conflict);
}

#[test]
fn dotfile_paths_stay_inside_home() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/Users/other/.zshrc"), b"x\n");
    let (ctx, mut state) = load(&sys);
    let err = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/../other/.zshrc",
        FileOptions::default(),
        None,
    )
    .expect_err("outside home");
    assert!(err.to_string().contains("is not under"), "{err}");
    let err = heimr::edit::files_add(&ctx, &mut state, "~/", FileOptions::default(), None)
        .expect_err("home itself");
    assert!(
        err.to_string().contains("is the home folder itself"),
        "{err}"
    );
    heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/sub/../.zshrc",
        FileOptions::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.zshrc")),
        Some(b"export A=1\n".to_vec())
    );
    assert!(!sys.exists(Path::new("/repo/files/other/.zshrc")));
    let err =
        heimr::edit::files_remove(&ctx, &mut state, "../other/.zshrc", None).expect_err("outside");
    assert!(err.to_string().contains("is not under"), "{err}");
}

#[test]
fn files_add_for_a_layer_keeps_mode_and_early_in_that_layer() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n");
    sys.add_file(Path::new("/Users/test/.ssh/config"), b"Host x\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.ssh/config",
        FileOptions::default().mode(Some("600")).early(true),
        Some("here"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("[machine.Air.files]"), "{t}");
    assert!(!t.starts_with("[files]"), "{t}");
    let cfg = heimr::config::Config::parse(&t).unwrap();
    assert!(cfg.desired_for("Mini").unwrap().files_mode.is_empty());
    assert_eq!(
        cfg.desired_for("Air")
            .unwrap()
            .files_mode
            .get(".ssh/config")
            .map(String::as_str),
        Some("600")
    );
}

#[test]
fn an_executable_repo_file_stays_executable_on_this_mac() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(
        Path::new("/repo/files/home/bin/tool"),
        b"#!/bin/sh\necho hi\n",
        Some(0o755),
    )
    .unwrap();
    sys.write(
        Path::new("/repo/files/home/bin/same"),
        b"#!/bin/sh\necho same\n",
        Some(0o755),
    )
    .unwrap();
    sys.write(
        Path::new("/Users/test/bin/same"),
        b"#!/bin/sh\necho same\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let same = rows
        .iter()
        .find(|r| r.entry.id.to_string().ends_with("bin/same"))
        .unwrap();
    assert_ne!(same.status, Status::InSync, "{:?}", same.entry);
    assert!(
        same.entry
            .note
            .as_deref()
            .unwrap_or("")
            .contains("executable in the repo, not on this Mac"),
        "{:?}",
        same.entry
    );
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    for path in ["/Users/test/bin/tool", "/Users/test/bin/same"] {
        let mode = sys.mode_of(Path::new(path)).unwrap_or(0);
        assert_eq!(mode & 0o111, 0o111, "{path}: {mode:o}");
    }
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert!(
        rows.iter().all(|r| r.status == Status::InSync),
        "{:?}",
        rows.iter()
            .map(|r| (&r.entry.id, r.status))
            .collect::<Vec<_>>()
    );
}

#[test]
fn capture_takes_the_missing_exec_bit_into_the_repo_copy() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let script = b"#!/bin/sh\necho hi\n";
    sys.write(Path::new("/repo/files/home/bin/tool"), script, Some(0o755))
        .unwrap();
    sys.write(Path::new("/Users/test/bin/tool"), script, Some(0o644))
        .unwrap();
    let (ctx, mut state) = load(&sys);
    state.set(
        "files/bin/tool",
        format!("sha256:{} +x", heimr::areas::files::sha256(script)),
    );
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::Capture, "{:?}", rows[0].entry);
    assert_eq!(
        commands::capture(&ctx, &mut state, Some("files"), None, false).unwrap(),
        0
    );
    assert_eq!(
        sys.mode_of(Path::new("/repo/files/home/bin/tool")),
        Some(0o644)
    );
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn capture_of_a_changed_script_carries_its_exec_bit() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(
        Path::new("/repo/files/home/bin/tool"),
        b"#!/bin/sh\necho old\n",
        Some(0o644),
    )
    .unwrap();
    sys.write(
        Path::new("/Users/test/bin/tool"),
        b"#!/bin/sh\necho new\n",
        Some(0o755),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    state.set(
        "files/bin/tool",
        format!(
            "sha256:{}",
            heimr::areas::files::sha256(b"#!/bin/sh\necho old\n")
        ),
    );
    commands::capture(&ctx, &mut state, Some("files"), None, false).unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/bin/tool")).as_deref(),
        Some(&b"#!/bin/sh\necho new\n"[..])
    );
    assert_eq!(
        sys.mode_of(Path::new("/repo/files/home/bin/tool")),
        Some(0o755)
    );
}

#[test]
fn files_add_and_refuse_keys() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.add_file(Path::new("/Users/test/.gitconfig"), b"[user]\n\tname = x\n");
    sys.add_file(
        Path::new("/Users/test/.ssh/id_ed25519"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n",
    );
    let (ctx, mut state) = load(&sys);
    edit::files_add(
        &ctx,
        &mut state,
        "~/.gitconfig",
        FileOptions::default().mode(Some("600")).early(true),
        None,
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.gitconfig"))
            .as_deref(),
        Some(&b"[user]\n\tname = x\n"[..])
    );
    let written = text(&sys);
    assert!(written.contains("[files]"), "{written}");
    assert!(written.contains("early = [\".gitconfig\"]"), "{written}");
    assert!(written.contains("\".gitconfig\" = \"600\""), "{written}");
    assert!(edit::files_add(
        &ctx,
        &mut state,
        "~/.ssh/id_ed25519",
        FileOptions::default(),
        None
    )
    .is_err());
    assert!(
        edit::files_add(&ctx, &mut state, "/etc/hosts", FileOptions::default(), None).is_err(),
        "outside home"
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(row_status(&rows, "files/.gitconfig"), Status::InSync);
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[files]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/Users/test/.zsh_private"), b"machine x\n");
    let (ctx, mut state) = load(&sys);
    edit::files_add(
        &ctx,
        &mut state,
        ".zsh_private",
        FileOptions::default().mode(Some("600")),
        None,
    )
    .unwrap();
    let written = text(&sys);
    assert!(
        written.contains("\".ssh/config\" = \"600\"")
            && written.contains("\".zsh_private\" = \"600\""),
        "{written}"
    );
}

#[test]
fn exec_only_diff_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    let script = b"#!/bin/sh\necho hi\n";
    sys.write(Path::new("/repo/files/home/bin/tool"), script, Some(0o755))
        .unwrap();
    sys.write(Path::new("/Users/test/bin/tool"), script, Some(0o644))
        .unwrap();
    sys.set_output(
        "diff -u -L repo -L mac /repo/files/home/bin/tool /Users/test/bin/tool",
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
}

#[test]
fn diff_explains_an_exec_bit_difference() {
    let out = printed!("exec_only_diff_scenario");
    assert!(
        out.contains("mode: the repo copy is executable, the file on this Mac is not"),
        "{out}"
    );
    assert!(
        !out.contains("the file is missing on one side"),
        "diff blames a missing file for a lost exec bit"
    );
}

fn row<'a>(rows: &'a [commands::Row], key: &str) -> &'a commands::Row {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

#[test]
fn files_add_to_a_lower_layer_leaves_the_state_alone() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Other]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"shared v1\n");
    sys.add_file(
        Path::new("/repo/files/machines/TestMac/.zshrc"),
        b"machine v1\n",
    );
    sys.add_file(Path::new("/Users/test/.zshrc"), b"my new edit\n");
    committed(&sys, &["files/home/.zshrc"]);
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.zshrc",
        FileOptions::default(),
        Some("shared"),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zshrc")).unwrap(),
        "my new edit\n",
        "a plain apply must not revert the edit to this Mac's own copy"
    );
}

fn capture_with_a_mode(mac: &[u8]) {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nprofiles = [\"work\"]\n\n[profile.work.files]\nmode = { \".foorc\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.foorc"), b"x=1\n");
    sys.add_file_mode(Path::new("/Users/test/.foorc"), mac, 0o644);
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("files"), None, true).unwrap();
}

#[test]
fn captured_mode_scenario() {
    if child() {
        capture_with_a_mode(b"x=1\n");
    }
}

#[test]
fn captured_mode_and_content_scenario() {
    if child() {
        capture_with_a_mode(b"x=2\n");
    }
}

#[test]
fn capture_names_the_layer_a_mode_went_to() {
    let line = |out: &str| {
        let found = out
            .lines()
            .find(|l| l.starts_with("files ") && l.contains("~/.foorc"));
        found.unwrap_or_else(|| panic!("{out}")).to_string()
    };
    let mode = line(&printed!("captured_mode_scenario"));
    assert!(mode.contains("profile:work"), "{mode}");
    assert!(!mode.contains("shared"), "{mode}");
    let both = line(&printed!("captured_mode_and_content_scenario"));
    assert!(both.contains("shared"), "{both}");
    assert!(both.contains("mode in profile:work"), "{both}");
}

#[test]
fn one_unreadable_dotfile_hides_no_other_difference() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/repo/files/home/.npmrc"), b"x=1\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=2\n");
    sys.add_file(Path::new("/Users/test/.npmrc"), b"x=1\n");
    sys.set_unreadable(Path::new("/Users/test/.npmrc"));
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert!(
        rows.iter().any(|r| r.entry.key() == "files/.zshrc"),
        "{}",
        rows.len()
    );
    let npmrc = row(&rows, "files/.npmrc");
    assert!(commands::unreadable(npmrc), "{:?}", npmrc.entry.note);
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zshrc")).unwrap(),
        "export A=1\n"
    );
    assert!(!sys.calls().iter().any(|c| c == "write /Users/test/.npmrc"));
}

fn unreadable_files_mac(others: &str) -> heimr::fake::FakeSystem {
    let sys = setup_as("TestMac", &format!("[machine.TestMac]\n{others}"));
    sys.add_file(Path::new("/repo/files/home/.foorc"), b"x=1\n");
    sys.add_file(Path::new("/Users/test/.foorc"), b"x=2\n");
    sys.set_unreadable(Path::new("/Users/test/.foorc"));
    sys
}

#[test]
fn unreadable_file_apply_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_files_mac("");
    let (ctx, mut state) = load(&sys);
    let all = ApplyOptions::default().all(true).yes(true);
    let one = ApplyOptions::default().yes(true);
    let files = Some("files");
    println!("PART plan");
    let plan = commands::PlanOptions::default();
    let code = commands::plan(&ctx, &mut state, files, None, plan).unwrap();
    println!("exit {code}\nPART json");
    let code = commands::plan(&ctx, &mut state, files, None, plan.json(true)).unwrap();
    println!("exit {code}\nPART all");
    let code = commands::apply(&ctx, &mut state, files, None, all).unwrap();
    println!("exit {code}\nPART named");
    let code = commands::apply(&ctx, &mut state, files, Some(".foorc"), one).unwrap();
    println!("exit {code}\nPART capture");
    let code = commands::capture(&ctx, &mut state, files, Some(".foorc"), false).unwrap();
    println!("exit {code}");
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_apply_does_not_end_with_success() {
    let run = rerun!("unreadable_file_apply_scenario");
    let (out, err) = (
        String::from_utf8_lossy(&run.stdout).into_owned(),
        String::from_utf8_lossy(&run.stderr).into_owned(),
    );
    assert_eq!(out.matches("exit 1").count(), 4, "{out}{err}");
    let all = format!("{out}{err}");
    let notes = "a file in the home folder could not be read";
    assert_eq!(all.matches(notes).count(), 4, "{all}");
    let applied = "Nothing to apply; 1 entry is not readable.";
    assert_eq!(all.matches(applied).count(), 3, "{all}");
    assert!(all.contains("Nothing to capture."), "{all}");
}

#[test]
fn unreadable_file_beside_others_scenario() {
    if !child() {
        return;
    }
    let sys = unreadable_files_mac("");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=2\n");
    let (ctx, mut state) = load(&sys);
    let plan = commands::PlanOptions::default().all(true);
    let code = commands::plan(&ctx, &mut state, Some("files"), None, plan).unwrap();
    println!("plan {code}");
    let all = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("files"), None, all).unwrap();
    println!("apply {code}");
}

#[test]
fn a_file_that_cannot_be_read_beside_an_applied_one_is_no_success() {
    let out = printed!("unreadable_file_beside_others_scenario");
    assert!(out.contains("plan 2"), "{out}");
    assert!(out.contains("Applied 1 of 1."), "{out}");
    assert!(
        out.contains("1 entry is not readable and was left out."),
        "{out}"
    );
    assert!(out.contains("apply 1"), "{out}");
    let notes = "a file in the home folder could not be read";
    assert_eq!(out.matches(notes).count(), 2, "{out}");
}

#[test]
fn unreadable_file_diff_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.add_file(Path::new("/repo/files/home/.npmrc"), b"x=1\n");
    sys.add_file(Path::new("/Users/test/.npmrc"), b"x=1\n");
    sys.set_unreadable(Path::new("/Users/test/.npmrc"));
    let (ctx, mut state) = load(&sys);
    let _ = commands::diff(&ctx, &mut state, Some("files"), None);
}

#[test]
fn diff_says_a_file_could_not_be_read_not_a_domain() {
    let text = printed!("unreadable_file_diff_scenario");
    assert!(text.contains("the file could not be read"), "{text}");
    assert!(!text.contains("the domain could not be read"), "{text}");
}

#[test]
fn files_apply_and_capture() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[files]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), b"Host x\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=1\n");
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        assert_eq!(row_status(&rows, "files/.zshrc"), Status::InSync);
        assert_eq!(row_status(&rows, "files/.ssh/config"), Status::New);
        let code = commands::apply(
            &ctx,
            &mut state,
            Some("files"),
            None,
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            sys.file(Path::new("/Users/test/.ssh/config")).as_deref(),
            Some(&b"Host x\n"[..])
        );
    }
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=2\n");
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        assert_eq!(
            row_status(&rows, "files/.zshrc"),
            Status::Capture,
            "the in-sync value was remembered, so the edit is attributed to the Mac"
        );
        commands::capture(&ctx, &mut state, Some("files"), None, false).unwrap();
        assert_eq!(
            sys.file(Path::new("/repo/files/home/.zshrc")).as_deref(),
            Some(&b"export A=2\n"[..])
        );
    }
}

#[test]
fn file_modes_that_open_a_file_to_others_are_a_problem() {
    let sys = crate::support::setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[files.mode]\n\".zshrc\" = \"666\"\n\"bin/tool\" = \"4755\"\n\"bin/run\" = \"10755\"\n\".ssh/config\" = \"600\"\n",
    );
    let (ctx, _) = crate::support::load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("files mode 666 for .zshrc")),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("files mode 4755 for bin/tool")),
        "{problems:?}"
    );
    assert!(
        !problems.iter().any(|p| p.contains(".ssh/config")),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("files mode 10755 for bin/run is not a file mode")),
        "{problems:?}"
    );
    assert_eq!(heimr::areas::files::parse_mode("4755"), None);
    assert_eq!(heimr::areas::files::parse_mode("10644"), None);
    assert_eq!(heimr::areas::files::parse_mode("0o600"), Some(0o600));
}

#[test]
fn a_cargo_entry_named_heimr_with_a_version_is_a_problem_too() {
    for entry in ["heimr@0.2.0", "-heimr@0.2.0", "Heimr"] {
        let sys = setup_as(
            "Air",
            &format!("[machine.Air]\n\n[packages]\ncargo = [\"{entry}\", \"heimr-extra@1\"]\n"),
        );
        let (ctx, _) = load(&sys);
        let problems = commands::problems(&ctx).unwrap();
        let named: Vec<&String> = problems
            .iter()
            .filter(|p| p.contains("names heimr itself"))
            .collect();
        assert_eq!(named.len(), 1, "{entry}: {problems:?}");
        assert!(named[0].contains(entry), "{named:?}");
        let notes = commands::config_notes(&ctx);
        assert!(
            notes
                .iter()
                .filter(|n| n.contains("carries a version"))
                .all(|n| n.ends_with("List it as heimr-extra")),
            "{entry}: {notes:?}"
        );
    }
}

#[test]
fn a_cargo_entry_named_heimr_is_a_problem() {
    let sys = crate::support::setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[packages]\ncargo = [\"heimr\", \"trunk\"]\n",
    );
    let (ctx, _) = crate::support::load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("\"heimr\" names heimr itself")),
        "{problems:?}"
    );
    assert!(
        !problems.iter().any(|p| p.contains("\"trunk\"")),
        "{problems:?}"
    );
}

#[test]
fn a_file_that_runs_only_on_this_mac_differs_and_both_ways_settle_it() {
    let script = b"#!/bin/sh\necho hi\n";
    for capture in [true, false] {
        let sys = setup_as("Air", "[machine.Air]\n");
        sys.write(Path::new("/repo/files/home/bin/tool"), script, Some(0o644))
            .unwrap();
        sys.write(Path::new("/Users/test/bin/tool"), script, Some(0o755))
            .unwrap();
        let (ctx, mut state) = load(&sys);
        state.set(
            "files/bin/tool",
            format!("sha256:{}", heimr::areas::files::sha256(script)),
        );
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        assert_eq!(rows[0].status, Status::Capture, "{:?}", rows[0].entry);
        assert!(
            rows[0]
                .entry
                .note
                .as_deref()
                .unwrap_or("")
                .contains("executable on this Mac, not in the repo"),
            "{:?}",
            rows[0].entry
        );
        if capture {
            assert_eq!(
                commands::capture(&ctx, &mut state, Some("files"), None, false).unwrap(),
                0
            );
            assert_eq!(
                sys.mode_of(Path::new("/repo/files/home/bin/tool")),
                Some(0o755)
            );
        } else {
            commands::apply(
                &ctx,
                &mut state,
                Some("files"),
                None,
                ApplyOptions::default().all(true).yes(true),
            )
            .unwrap();
            assert_eq!(sys.mode_of(Path::new("/Users/test/bin/tool")), Some(0o644));
        }
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
    }
}

#[test]
fn apply_leaves_the_mode_of_a_plain_file_alone() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(Path::new("/repo/files/home/.rc"), b"new\n", Some(0o644))
        .unwrap();
    sys.write(Path::new("/Users/test/.rc"), b"old\n", Some(0o600))
        .unwrap();
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(sys.mode_of(Path::new("/Users/test/.rc")), Some(0o600));
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.rc")).as_deref(),
        Some("new\n")
    );
}

#[test]
fn mac_exec_diff_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    let script = b"#!/bin/sh\necho hi\n";
    sys.write(Path::new("/repo/files/home/bin/tool"), script, Some(0o644))
        .unwrap();
    sys.write(Path::new("/Users/test/bin/tool"), script, Some(0o755))
        .unwrap();
    sys.set_output(
        "diff -u -L repo -L mac /repo/files/home/bin/tool /Users/test/bin/tool",
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
}

#[test]
fn diff_names_a_file_that_runs_only_on_this_mac() {
    let out = printed!("mac_exec_diff_scenario");
    assert!(
        out.contains("the file on this Mac is executable, the repo copy is not"),
        "{out}"
    );
    assert!(!out.contains("the file is missing on one side"), "{out}");
}

#[test]
fn files_add_refuses_a_mode_heimr_does_not_set() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.zsh_private"), b"secret\n");
    let (ctx, mut state) = load(&sys);
    for mode in ["664", "4755", "rw"] {
        let err = edit::files_add(
            &ctx,
            &mut state,
            "~/.zsh_private",
            FileOptions::default().mode(Some(mode)),
            None,
        )
        .expect_err(mode);
        assert!(err.to_string().contains(&format!("--mode {mode}")), "{err}");
        assert!(
            err.downcast_ref::<heimr::ui::WrongUse>().is_some(),
            "{err:?}"
        );
    }
    assert!(sys
        .file(Path::new("/repo/files/home/.zsh_private"))
        .is_none());
    assert!(!text(&sys).contains(".zsh_private"), "{}", text(&sys));
    edit::files_add(
        &ctx,
        &mut state,
        "~/.zsh_private",
        FileOptions::default().mode(Some("600")),
        None,
    )
    .unwrap();
    assert!(
        text(&sys).contains("\".zsh_private\" = \"600\""),
        "{}",
        text(&sys)
    );
}

#[test]
fn readd_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"from another Mac\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"here\n");
    committed(&sys, &["files/home/.zshrc"]);
    let (ctx, mut state) = load(&sys);
    edit::files_add(&ctx, &mut state, "~/.zshrc", FileOptions::default(), None).unwrap();
    println!("SECOND");
    edit::files_add(&ctx, &mut state, "~/.zshrc", FileOptions::default(), None).unwrap();
}

#[test]
fn files_add_says_when_it_replaces_a_copy_that_differed() {
    let out = printed!("readd_scenario");
    let (first, second) = out.split_once("SECOND").expect("two runs");
    assert!(
        first.contains("the copy in shared differed and now holds this Mac's version"),
        "{out}"
    );
    assert!(!second.contains("differed"), "{out}");
}

#[test]
fn files_list_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nearly = [\".ssh/config\"]\nmode = { \".ssh/config\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"a\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"a\n");
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), b"b\n");
    sys.add_file(Path::new("/Users/test/.ssh/config"), b"other\n");
    sys.add_file(Path::new("/repo/files/machines/Air/.gitconfig"), b"c\n");
    let (ctx, _) = load(&sys);
    let code = edit::files_list(&ctx).unwrap();
    println!("exit {code}");
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    edit::files_list(&ctx).unwrap();
}

#[test]
fn files_list_shows_layer_copy_settings_and_state() {
    let out = printed!("files_list_scenario");
    let row = |file: &str| {
        out.lines()
            .find(|l| l.starts_with(file))
            .unwrap_or_else(|| panic!("{out}"))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(row("~/.zshrc"), "~/.zshrc shared files/home/.zshrc - same");
    assert_eq!(
        row("~/.ssh/config"),
        "~/.ssh/config shared files/home/.ssh/config mode 600, early differs"
    );
    assert_eq!(
        row("~/.gitconfig"),
        "~/.gitconfig machine:Air files/machines/Air/.gitconfig - not on this Mac"
    );
    assert!(out.contains("3 files managed for this Mac."), "{out}");
    assert!(out.contains("exit 0"), "{out}");
    assert!(out.contains("No files are managed for this Mac."), "{out}");
}

#[test]
fn files_add_refuses_a_file_that_holds_logins() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.netrc"), b"machine x login y\n");
    sys.add_file(Path::new("/Users/test/.npmrc"), b"registry=https://r\n");
    let (ctx, mut state) = load(&sys);
    let err =
        edit::files_add(&ctx, &mut state, ".netrc", FileOptions::default(), None).unwrap_err();
    assert!(
        format!("{err:#}").contains(".netrc holds logins for servers (netrc)"),
        "{err:#}"
    );
    assert!(sys.file(Path::new("/repo/files/home/.netrc")).is_none());
    edit::files_add(&ctx, &mut state, ".npmrc", FileOptions::default(), None).unwrap();
    assert!(sys.file(Path::new("/repo/files/home/.npmrc")).is_some());
}

#[test]
fn capture_hint_scenario() {
    if !child() {
        return;
    }
    for (name, to, known) in [
        ("new", Some("here"), true),
        ("changed", None, true),
        ("mode", Some("here"), true),
        ("again", Some("shared"), false),
    ] {
        let sys = setup_as("Air", "[machine.Air]\n");
        sys.add_file(Path::new("/repo/files/home/.vimrc"), b"old\n");
        sys.add_file_mode(Path::new("/Users/test/.vimrc"), b"new\n", 0o644);
        if name == "mode" {
            let config = "[machine.Air]\n\n[files]\nmode = { \".vimrc\" = \"600\" }\n";
            sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        }
        let (ctx, mut state) = load(&sys);
        let tree: &[&str] = if known { &["files/home/.vimrc"] } else { &[] };
        committed(&sys, tree);
        if !known {
            let old = heimr::model::Val::Hash(heimr::areas::files::sha256(b"old\n"));
            state.mark_copied("files/.vimrc", old.canon());
        }
        let options = CaptureOptions::default().yes(true).to(to);
        eprintln!("case {name}");
        let file = Some("~/.vimrc");
        commands::capture_to(&ctx, &mut state, Some("files"), file, options).unwrap();
    }
}

#[test]
fn capture_names_a_command_that_shows_the_new_files() {
    let out = printed!("capture_hint_scenario");
    let cases: Vec<&str> = out.split("case ").skip(1).collect();
    assert_eq!(cases.len(), 4, "{out}");
    for (case, status) in cases.iter().zip([true, false, false, true]) {
        let named = case.contains("/repo status\" lists the new files");
        assert_eq!(named, status, "{out}");
        assert_eq!(case.contains("/repo diff\" shows"), !status, "{out}");
    }
}

const VARIABLES: [(&str, &str); 4] = [
    (".npmrc", "//r/:_authToken=${NPM_TOKEN}\n"),
    (".pypirc", "[pypi]\npassword = $PYPI\n"),
    (
        ".config/gh/hosts.yml",
        "github.com:\n  oauth_token: $GH_TOKEN\n",
    ),
    (".zshrc", "password=$PASSWORD\n"),
];

fn mac_with_variable(rel: &str, held: &str) -> FakeSystem {
    let config = "[heimr]\nrequires = \"0.3.0\"\n\n[machine.Air]\n";
    let sys = setup_as("Air", config);
    sys.add_file(&Path::new("/Users/test").join(rel), held.as_bytes());
    sys
}

#[test]
fn variable_scenario() {
    if !child() {
        return;
    }
    for (rel, held) in VARIABLES {
        println!("add {rel}");
        let sys = mac_with_variable(rel, held);
        let (ctx, mut state) = load(&sys);
        edit::files_add(&ctx, &mut state, rel, FileOptions::default(), None).unwrap();
        println!("wrote {}", text(&sys));
        println!("capture {rel}");
        let sys = mac_with_variable(rel, held);
        sys.add_file(&Path::new("/repo/files/home").join(rel), b"a=1\n");
        let (ctx, mut state) = load(&sys);
        let named = format!("~/{rel}");
        commands::capture(&ctx, &mut state, Some("files"), Some(&named), true).unwrap();
        println!("wrote {}", text(&sys));
    }
}

#[test]
fn a_login_file_with_a_variable_asks_for_a_new_heimr() {
    let out = printed!("variable_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (rel, _) in VARIABLES {
        for command in ["add", "capture"] {
            let from = flat.split_once(&format!("{command} {rel} ")).unwrap().1;
            let (told, config) = from.split_once("wrote ").unwrap();
            let raised = config.starts_with("[heimr] requires = \"0.4.0\"");
            let why = format!("heimr.toml now contains requires = \"0.4.0\", because an older heimr takes the variable or command in ~/{rel} for a login and refuses the file");
            let login = rel != ".zshrc";
            assert_eq!((raised, told.contains(&why)), (login, login), "{out}");
        }
    }
}

#[test]
fn check_asks_for_a_new_heimr_when_a_copy_has_a_variable_for_a_login() {
    for (rel, held) in VARIABLES {
        let sys = mac_with_variable(rel, held);
        sys.add_file(&Path::new("/repo/files/home").join(rel), held.as_bytes());
        let notes = commands::config_notes(&load(&sys).0).join("\n");
        let why = format!("files/home/{rel} has a variable or command where a login would be");
        assert_eq!(notes.contains(&why), rel != ".zshrc", "{notes}");
        let config = "[heimr]\nrequires = \"0.4.0\"\n\n[machine.Air]\n";
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        let notes = commands::config_notes(&load(&sys).0).join("\n");
        assert!(!notes.contains(rel), "{notes}");
    }
}

#[test]
fn files_add_records_the_mode_of_a_file_only_its_owner_reads() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file_mode(Path::new("/Users/test/.private"), b"k\n", 0o600);
    sys.add_file_mode(Path::new("/Users/test/.public"), b"k\n", 0o644);
    sys.add_file_mode(Path::new("/Users/test/.given"), b"k\n", 0o600);
    let (ctx, mut state) = load(&sys);
    edit::files_add(&ctx, &mut state, ".private", FileOptions::default(), None).unwrap();
    edit::files_add(&ctx, &mut state, ".public", FileOptions::default(), None).unwrap();
    let options = FileOptions::default().mode(Some("644"));
    edit::files_add(&ctx, &mut state, ".given", options, None).unwrap();
    let now = text(&sys);
    assert!(now.contains("\".private\" = \"600\""), "{now}");
    assert!(!now.contains(".public"), "{now}");
    assert!(now.contains("\".given\" = \"644\""), "{now}");
}

#[test]
fn apply_creates_the_folder_of_a_private_file_for_its_owner_alone() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nmode = { \".gnupg/gpg.conf\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.gnupg/gpg.conf"), b"a\n");
    sys.add_file(Path::new("/repo/files/home/.config/tool/open.conf"), b"b\n");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap();
    assert!(
        sys.called("mkdir -p -m 700 /Users/test/.gnupg"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(
        sys.calls()
            .iter()
            .filter(|c| c.starts_with("mkdir -p -m 700 /Users/test/"))
            .count(),
        1,
        "{:?}",
        sys.calls()
    );
    assert!(sys.exists(Path::new("/Users/test/.gnupg/gpg.conf")));
}

#[test]
fn files_leave_no_empty_files_table_behind() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"a\n");
    let (ctx, mut state) = load(&sys);
    edit::files_add(&ctx, &mut state, ".zshrc", FileOptions::default(), None).unwrap();
    assert!(!text(&sys).contains("[files]"), "{}", text(&sys));
    let options = FileOptions::default().mode(Some("600")).early(true);
    edit::files_add(&ctx, &mut state, ".zshrc", options, None).unwrap();
    assert!(text(&sys).contains("[files]"), "{}", text(&sys));
    let (ctx, mut state) = load(&sys);
    edit::files_remove(&ctx, &mut state, ".zshrc", None).unwrap();
    assert!(!text(&sys).contains("[files]"), "{}", text(&sys));
}

#[test]
fn changed_file_diff_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(
        Path::new("/repo/files/home/bin/tool"),
        b"#!/bin/sh\necho hi\n",
        Some(0o755),
    )
    .unwrap();
    sys.write(
        Path::new("/Users/test/bin/tool"),
        b"#!/bin/sh\necho bye\n",
        Some(0o755),
    )
    .unwrap();
    sys.set_output(
        "diff -u -L repo -L mac /repo/files/home/bin/tool /Users/test/bin/tool",
        1,
        "--- repo\n+++ mac\n@@ -1,2 +1,2 @@\n #!/bin/sh\n-echo hi\n+echo bye\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
}

#[test]
fn a_file_diff_names_the_side_at_the_start_of_each_line() {
    let out = printed!("changed_file_diff_scenario");
    for line in [
        "  repo  files/home/bin/tool",
        "  mac   ~/bin/tool",
        "        #!/bin/sh",
        "  repo  echo hi",
        "  mac   echo bye",
    ] {
        assert!(out.lines().any(|l| l == line), "{line:?}\n{out}");
    }
    assert!(
        !out.lines()
            .any(|l| l.starts_with("  -") || l.starts_with("  +")),
        "{out}"
    );
}

#[test]
fn an_absolute_path_names_the_file_for_capture() {
    let sys = crate::support::setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.write(Path::new("/Users/test/.zshrc"), b"export A=2\n", None)
        .unwrap();
    let (ctx, mut state) = crate::support::load(&sys);
    heimr::commands::capture(
        &ctx,
        &mut state,
        Some("files"),
        Some("/Users/test/.zshrc"),
        false,
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.zshrc")).as_deref(),
        Some(&b"export A=2\n"[..])
    );
}

#[test]
fn a_file_only_you_may_read_keeps_its_mode_and_a_linked_folder_outside_home_is_refused() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.write(Path::new("/Users/test/.token"), b"secret\n", Some(0o400))
        .unwrap();
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(&ctx, &mut state, "~/.token", FileOptions::default(), None).unwrap();
    let t = text(&sys);
    assert!(t.contains("\".token\" = \"400\""), "{t}");

    sys.write(
        Path::new("/etc/hosts"),
        b"127.0.0.1 localhost\n",
        Some(0o644),
    )
    .unwrap();
    sys.add_dir_link(Path::new("/Users/test/etc"), Path::new("/etc"));
    let (ctx, mut state) = load(&sys);
    let err = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/etc/hosts",
        FileOptions::default(),
        None,
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("outside the home folder"),
        "{err:#}"
    );
    assert!(!sys.exists(Path::new("/repo/files/home/etc/hosts")));
}

#[test]
fn capture_refuses_a_managed_file_that_picked_up_a_token() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(
        Path::new("/repo/files/home/.npmrc"),
        b"registry=https://r\n",
    );
    sys.add_file(
        Path::new("/Users/test/.npmrc"),
        b"registry=https://r\n//registry.npmjs.org/:_authToken=abc\n",
    );
    let notes = capture_notes(&sys, "Air", "files", None, None);
    assert!(
        notes.contains(".npmrc holds an npm token, nothing captured"),
        "{notes}"
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("files"), None, true).unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.npmrc")).as_deref(),
        Some(&b"registry=https://r\n"[..])
    );
}

#[test]
fn capture_all_leaves_new_entries_in_key_folders_out() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.aws/config"), b"planted\n");
    sys.add_file(Path::new("/repo/files/home/.vimrc"), b"set nu\n");
    sys.add_file(Path::new("/Users/test/.aws/config"), b"region = eu\n");
    sys.add_file(Path::new("/Users/test/.vimrc"), b"set rnu\n");
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("files"), None, true).unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.vimrc")).as_deref(),
        Some(&b"set rnu\n"[..])
    );
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.aws/config"))
            .as_deref(),
        Some(&b"planted\n"[..])
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(
        &ctx,
        &mut state,
        Some("files"),
        Some("~/.aws/config"),
        false,
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.aws/config"))
            .as_deref(),
        Some(&b"region = eu\n"[..])
    );
}

#[test]
fn quiet_capture_of_keys_scenario() {
    if !child() {
        return;
    }
    quiet();
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.aws/config"), b"planted\n");
    sys.add_file(Path::new("/Users/test/.aws/config"), b"region = eu\n");
    let (ctx, mut state) = load(&sys);
    let code = commands::capture(&ctx, &mut state, Some("files"), None, true).unwrap();
    println!("exit {code}");
    let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
    sys.add_file(Path::new("/repo/files/home/.netrc"), b"x\n");
    sys.add_file(Path::new("/Users/test/.netrc"), key);
    let (ctx, mut state) = load(&sys);
    let only = Some("~/.netrc");
    let code = commands::capture(&ctx, &mut state, Some("files"), only, false).unwrap();
    println!("exit {code}");
}

#[test]
fn a_quiet_capture_says_which_files_it_did_not_take() {
    let out = printed!("quiet_capture_of_keys_scenario");
    assert!(
        out.contains("warning: ~/.aws/config is new in the repo and lies in a folder for keys"),
        "{out}"
    );
    assert!(out.contains("warning: ~/.netrc"), "{out}");
    assert!(out.contains("the notes above show the reason"), "{out}");
}

#[test]
fn capture_never_copies_a_private_key_into_a_planted_entry() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.ssh/id_ed25519"), b"x\n");
    sys.add_file(
        Path::new("/Users/test/.ssh/id_ed25519"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::capture(
        &ctx,
        &mut state,
        Some("files"),
        Some("~/.ssh/id_ed25519"),
        false,
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.ssh/id_ed25519"))
            .as_deref(),
        Some(&b"x\n"[..])
    );
}

#[test]
fn check_finds_logins_and_tokens_in_repository_files() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(
        Path::new("/repo/files/home/.aws/credentials"),
        b"[default]\naws_secret_access_key = s\n",
    );
    let token = format!("export GH_TOKEN=ghp_{}\n", "a1".repeat(18));
    sys.add_file(Path::new("/repo/files/home/.zshrc"), token.as_bytes());
    sys.add_file(
        Path::new("/repo/files/home/.bashrc"),
        b"# ghp_short and xghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
    );
    let npm = format!("export NPM=npm_{}\n", "a1".repeat(18));
    sys.add_file(Path::new("/repo/files/home/.profile"), npm.as_bytes());
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap().join("\n");
    assert!(
        problems.contains(".aws/credentials holds AWS access keys"),
        "{problems}"
    );
    assert!(
        problems.contains(".zshrc holds what looks like a GitHub token"),
        "{problems}"
    );
    assert!(
        problems.contains(".profile holds what looks like an npm token"),
        "{problems}"
    );
    assert!(!problems.contains(".bashrc"), "{problems}");
}

#[test]
fn missing_file_with_a_space_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/Library/My App/a.txt"), b"a");
    let (ctx, mut state) = load(&sys);
    let options = heimr::commands::CaptureOptions::default()
        .all(true)
        .yes(true);
    heimr::commands::capture_to(&ctx, &mut state, Some("files"), None, options).unwrap();
}

#[test]
fn the_command_for_a_file_with_a_space_can_be_pasted() {
    let out = crate::support::printed!("missing_file_with_a_space_scenario");
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squeezed.contains("heimr files remove ~/'Library/My App/a.txt'"),
        "{out}"
    );
}

#[test]
fn refused_key_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file_mode(
        Path::new("/Users/test/.ssh/demo"),
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n",
        0o600,
    );
    let (ctx, mut state) = load(&sys);
    let added = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.ssh/demo",
        FileOptions::default(),
        None,
    );
    assert!(added.is_err());
    println!("REFUSED");
}

#[test]
fn a_refused_key_is_not_announced_first() {
    let out = printed!("refused_key_scenario");
    assert!(out.contains("REFUSED"), "{out}");
    assert!(!out.contains("records mode"), "{out}");
}

#[test]
fn a_file_taken_out_of_the_repo_counts_as_new_when_it_comes_back() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.aliases"), b"my own\n");
    let (ctx, mut state) = load(&sys);
    edit::files_add(&ctx, &mut state, ".aliases", FileOptions::default(), None).unwrap();
    edit::files_remove(&ctx, &mut state, ".aliases", None).unwrap();
    sys.add_file(
        Path::new("/repo/files/home/.aliases"),
        b"from another Mac\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(row_status(&rows, "files/.aliases"), Status::New);
}

#[test]
fn removing_the_copy_of_this_mac_leaves_the_decision_about_the_shared_one() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"shared\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"local work\n");
    let (ctx, mut state) = load(&sys);
    let here = Some("here");
    edit::files_add(&ctx, &mut state, ".zshrc", FileOptions::default(), here).unwrap();
    edit::files_remove(&ctx, &mut state, ".zshrc", here).unwrap();
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/Users/test/.zshrc")).as_deref(),
        Some(&b"local work\n"[..])
    );
}

#[test]
fn removing_a_copy_equal_to_the_one_below_keeps_the_file_in_step() {
    for changed in ["/repo/files/home/.toolrc", "/Users/test/.toolrc"] {
        let sys = setup_as("Air", "[machine.Air]\n");
        sys.add_file(Path::new("/Users/test/.toolrc"), b"one\n");
        let (ctx, mut state) = load(&sys);
        for to in ["shared", "here"] {
            let options = FileOptions::default();
            edit::files_add(&ctx, &mut state, ".toolrc", options, Some(to)).unwrap();
        }
        edit::files_remove(&ctx, &mut state, ".toolrc", Some("here")).unwrap();
        sys.add_file(Path::new(changed), b"two\n");
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let expected = if changed.starts_with("/repo") {
            Status::Apply
        } else {
            Status::Capture
        };
        assert_eq!(row_status(&rows, "files/.toolrc"), expected);
    }
}

#[test]
fn login_files_are_refused_in_any_spelling() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(
        Path::new("/Users/test/.NETRC"),
        b"machine x login me password y\n",
    );
    let (ctx, mut state) = load(&sys);
    let err = edit::files_add(&ctx, &mut state, ".NETRC", FileOptions::default(), None)
        .expect_err("a login file");
    assert!(err.to_string().contains("holds logins"), "{err}");
    assert!(heimr::areas::files::in_key_folder(".SSH/config"));
    assert!(heimr::areas::files::in_key_folder("library/keychains/x"));
}

#[test]
fn files_add_keeps_a_copy_that_was_edited_and_not_committed() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let copy = Path::new("/repo/files/home/.zshrc");
    sys.add_file(copy, b"edited by hand\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac\n");
    committed(&sys, &[""; 0]);
    let (ctx, mut state) = load(&sys);
    let add = |state: &mut heimr::state::State| {
        edit::files_add(&ctx, state, ".zshrc", FileOptions::default(), None)
    };
    let err = add(&mut state).expect_err("an open edit");
    assert!(
        err.to_string().contains("heimr capture files ~/.zshrc"),
        "{err}"
    );
    assert_eq!(sys.file(copy).as_deref(), Some(&b"edited by hand\n"[..]));
    committed(&sys, &["files/home/.zshrc"]);
    add(&mut state).unwrap();
    assert_eq!(sys.file(copy).as_deref(), Some(&b"mac\n"[..]));
    committed(&sys, &[""; 0]);
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac, newer\n");
    add(&mut state).unwrap();
    assert_eq!(sys.file(copy).as_deref(), Some(&b"mac, newer\n"[..]));
}

#[test]
fn files_add_takes_every_edit_of_a_file_with_a_mode() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let copy = Path::new("/repo/files/home/.zshrc");
    let mac = Path::new("/Users/test/.zshrc");
    committed(&sys, &[""; 0]);
    for text in ["one\n", "two\n", "three\n", "four\n"] {
        sys.add_file_mode(mac, text.as_bytes(), 0o600);
        let (ctx, mut state) = load(&sys);
        edit::files_add(&ctx, &mut state, ".zshrc", FileOptions::default(), None).unwrap();
        assert_eq!(sys.file_text(copy).as_deref(), Some(text));
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
    }
}

#[test]
fn files_add_keeps_an_edited_copy_that_apply_brought_to_this_mac() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let copy = Path::new("/repo/files/home/.zshrc");
    let mac = Path::new("/Users/test/.zshrc");
    let add = || {
        let (ctx, mut state) = load(&sys);
        edit::files_add(&ctx, &mut state, ".zshrc", FileOptions::default(), None)
    };
    let run = |what: fn(&heimr::ctx::Ctx, &mut heimr::state::State) -> anyhow::Result<i32>| {
        let (ctx, mut state) = load(&sys);
        what(&ctx, &mut state).unwrap();
        state.save(&sys).unwrap();
    };
    let look = || {
        run(|ctx, state| {
            let rows = commands::collect(ctx, state, Some("files"), None)?;
            commands::remember_in_sync(&rows, state);
            Ok(0)
        })
    };
    let apply = |ctx: &heimr::ctx::Ctx, state: &mut heimr::state::State| {
        let options = ApplyOptions::default().all(true).yes(true);
        commands::apply(ctx, state, Some("files"), None, options)
    };
    committed(&sys, &[""; 0]);
    sys.add_file(mac, b"one\n");
    add().unwrap();
    look();
    sys.add_file(mac, b"two\n");
    look();
    add().unwrap();
    assert_eq!(sys.file_text(copy).as_deref(), Some("two\n"));
    look();
    sys.add_file(mac, b"three\n");
    run(|ctx, state| {
        let options = CaptureOptions::default().yes(true);
        commands::capture_to(ctx, state, Some("files"), None, options)
    });
    look();
    sys.add_file(mac, b"four\n");
    add().unwrap();
    assert_eq!(sys.file_text(copy).as_deref(), Some("four\n"));

    sys.add_file(copy, b"by hand\n");
    run(apply);
    sys.add_file(mac, b"five\n");
    let err = add().expect_err("an edit nobody else has").to_string();
    assert!(err.contains("nothing was changed"), "{err}");
    for way in ["heimr capture files ~/.zshrc", "heimr apply files ~/.zshrc"] {
        assert!(err.contains(way), "{err}");
    }
    assert_eq!(sys.file_text(copy).as_deref(), Some("by hand\n"));
    look();
    sys.add_file(copy, b"four\n");
    add().expect_err("a copy that is on no Mac any more");
    assert_eq!(sys.file_text(copy).as_deref(), Some("four\n"));
}

#[test]
fn files_add_keeps_an_edited_copy_in_a_folder_without_git() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let copy = Path::new("/repo/files/home/.zshrc");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac\n");
    let (ctx, mut state) = load(&sys);
    let add = |state: &mut heimr::state::State, to| {
        edit::files_add(&ctx, state, ".zshrc", FileOptions::default(), to)
    };
    add(&mut state, None).unwrap();
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac, newer\n");
    add(&mut state, None).unwrap();
    assert_eq!(sys.file(copy).as_deref(), Some(&b"mac, newer\n"[..]));
    sys.add_file(copy, b"edited by hand\n");
    let err = add(&mut state, None).expect_err("an edit nobody else has");
    assert!(err.to_string().contains("nothing was changed"), "{err}");
    assert_eq!(sys.file(copy).as_deref(), Some(&b"edited by hand\n"[..]));
    sys.add_file(Path::new("/repo/files/machines/Air/.zshrc"), b"air\n");
    let err = add(&mut state, Some("shared")).expect_err("an edit nobody else has");
    assert!(err.to_string().contains("no Git repository"), "{err}");
}

const THREE: [&str; 3] = [
    "files/home/.x",
    "files/profiles/work/.x",
    "files/machines/Air/.x",
];

fn three_copies(saved: &[&str], shared: &[u8]) -> FakeSystem {
    let config =
        "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    let texts = [shared, b"work\n", b"air\n"];
    for (rel, text) in THREE.iter().zip(texts) {
        sys.add_file(&Path::new("/repo").join(rel), text);
    }
    sys.add_file(Path::new("/Users/test/.x"), b"newer\n");
    committed(&sys, saved);
    sys
}

fn capture_x(sys: &FakeSystem, to: &str) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let air = heimr::model::Val::Hash(heimr::areas::files::sha256(b"air\n")).canon();
    state.set("files/.x", air.clone());
    state.mark_copied("files/.x", air);
    let options = CaptureOptions::default().to(Some(to)).yes(true);
    commands::capture_to(&ctx, &mut state, Some("files"), Some(".x"), options)
}

#[test]
fn capture_keeps_a_copy_that_only_the_repository_folder_has() {
    quiet();
    let texts = |sys: &FakeSystem| THREE.map(|rel| sys.file_text(&Path::new("/repo").join(rel)));
    for (saved, to, named) in [
        (&THREE[..1], "shared", THREE[1]),
        (&THREE[1..], "shared", THREE[0]),
        (&THREE[..1], "profile:work", THREE[1]),
    ] {
        let sys = three_copies(saved, b"everyone\n");
        let before = texts(&sys);
        let err = capture_x(&sys, to).expect_err(named).to_string();
        assert!(err.contains(&format!("has, in {named}; ")), "{err}");
        assert!(err.contains("heimr commit"), "{err}");
        assert_eq!(texts(&sys), before);
    }
    for (saved, shared) in [(&THREE[..2], "everyone\n"), (&THREE[1..2], "newer\n")] {
        let sys = three_copies(saved, shared.as_bytes());
        assert_eq!(capture_x(&sys, "shared").unwrap(), 0);
        assert_eq!(texts(&sys), [Some("newer\n".to_string()), None, None]);
    }
    let sys = three_copies(&[], b"everyone\n");
    sys.add_file(&Path::new("/repo").join(THREE[2]), b"by hand\n");
    assert_eq!(capture_x(&sys, "here").unwrap(), 0);
    assert_eq!(texts(&sys)[2].as_deref(), Some("newer\n"));
}

#[test]
fn capture_keeps_a_copy_edited_in_the_repository_and_applied_here() {
    quiet();
    let sys = three_copies(&THREE[..2], b"everyone\n");
    let (ctx, mut state) = load(&sys);
    let air = heimr::model::Val::Hash(heimr::areas::files::sha256(b"air\n")).canon();
    state.set("files/.x", air);
    let options = CaptureOptions::default().to(Some("shared")).yes(true);
    let taken = commands::capture_to(&ctx, &mut state, Some("files"), Some(".x"), options);
    let err = taken.expect_err("a copy nobody else has").to_string();
    assert!(err.contains(&format!("has, in {}; ", THREE[2])), "{err}");
    let kept = sys.file_text(&Path::new("/repo").join(THREE[2]));
    assert_eq!(kept.as_deref(), Some("air\n"));
}

#[test]
fn capture_keeps_a_copy_that_undo_took_off_this_mac() {
    quiet();
    let sys = three_copies(&THREE[..2], b"everyone\n");
    let (ctx, mut state) = load(&sys);
    let hash = |text: &[u8]| heimr::model::Val::Hash(heimr::areas::files::sha256(text)).canon();
    state.set("files/.x", hash(b"air\n"));
    state.take_back("files/.x", hash(b"air\n"));
    let options = CaptureOptions::default().to(Some("shared")).yes(true);
    let taken = commands::capture_to(&ctx, &mut state, Some("files"), Some(".x"), options);
    let err = taken.expect_err("a copy nobody else has").to_string();
    assert!(err.contains(&format!("has, in {}; ", THREE[2])), "{err}");
    let kept = sys.file_text(&Path::new("/repo").join(THREE[2]));
    assert_eq!(kept.as_deref(), Some("air\n"));
}

#[test]
fn writable_by_others_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n\n[files.mode]\n\".rc\" = \"644\"\n");
    sys.add_file(Path::new("/repo/files/home/.rc"), b"x\n");
    sys.add_file_mode(Path::new("/Users/test/.rc"), b"x\n", 0o664);
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("files"), Some("~/.rc"), true).unwrap();
}

#[test]
fn a_mode_others_can_write_is_not_reported_as_captured() {
    let out = printed!("writable_by_others_scenario");
    assert!(out.contains("0 entries written"), "{out}");
    assert!(out.contains("heimr apply files ~/.rc"), "{out}");
}

fn private_note(mode: u32) -> heimr::fake::FakeSystem {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[machine.Air.files]\nmode = { \".note\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/machines/Air/.note"), b"old\n");
    sys.add_file_mode(Path::new("/Users/test/.note"), b"new\n", mode);
    committed(&sys, &["files/machines/Air/.note"]);
    sys
}

fn mode_at_the_other_mac(sys: &heimr::fake::FakeSystem) -> Option<String> {
    let config = heimr::config::Config::parse(&text(sys)).unwrap();
    let mini = config.desired_for("Mini").unwrap();
    mini.files_mode.get(".note").cloned()
}

#[test]
fn a_file_captured_for_every_mac_takes_its_mode_along() {
    let sys = private_note(0o600);
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default()
        .all(true)
        .to(Some("shared"))
        .yes(true);
    commands::capture_to(&ctx, &mut state, Some("files"), None, options).unwrap();
    assert_eq!(mode_at_the_other_mac(&sys).as_deref(), Some("600"));
}

#[test]
fn a_file_added_for_every_mac_takes_its_mode_along() {
    let sys = private_note(0o644);
    let (ctx, mut state) = load(&sys);
    let options = FileOptions::default();
    edit::files_add(&ctx, &mut state, "~/.note", options, Some("shared")).unwrap();
    assert_eq!(mode_at_the_other_mac(&sys).as_deref(), Some("600"));
}

#[test]
fn dashes_in_a_file_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.sql"), b"-- old\n");
    sys.add_file(Path::new("/Users/test/.sql"), b"++ new\n");
    sys.set_output(
        "diff -u -L repo -L mac /repo/files/home/.sql /Users/test/.sql",
        1,
        "--- repo\n+++ mac\n@@ -1 +1 @@\n--- old\n+++ new\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
}

#[test]
fn another_login_in_a_file_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.add_file(Path::new("/repo/files/home/.toolrc"), b"new\n");
    sys.add_file(Path::new("/Users/test/.toolrc"), b"old\n");
    for lines in [
        "-registry=https://me:new@reg.example/\n+registry=https://me:old@reg.example/\n",
        "-registry=https://me:new@reg.example/ a\n+registry=https://me:new@reg.example/ b\n",
    ] {
        sys.set_output(
            "diff -u -L repo -L mac /repo/files/home/.toolrc /Users/test/.toolrc",
            1,
            format!(
                "--- repo\n+++ mac\n@@ -1,2 +1,2 @@\n index=https://me:both@reg.example/i\n{lines}"
            ),
        );
        let (ctx, mut state) = load(&sys);
        commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
        println!("NEXT");
    }
}

#[test]
fn diff_names_an_address_in_a_file_whose_login_differs() {
    let out = printed!("another_login_in_a_file_scenario");
    let (first, second) = out.split_once("NEXT").unwrap();
    assert!(
        first.contains("  the login in https://***@reg.example/ differs\n"),
        "{out}"
    );
    assert!(!second.contains("the login in"), "{out}");
    assert!(!out.contains("me:"), "{out}");
}

#[test]
fn diff_shows_changed_lines_that_begin_with_two_dashes_or_pluses() {
    let out = printed!("dashes_in_a_file_scenario");
    assert!(out.contains("repo  -- old"), "{out}");
    assert!(out.contains("mac   ++ new"), "{out}");
}

const OLDRC: &str = "/Users/test/.oldrc";

fn with_oldrc(config: &str, mine: Option<&[u8]>) -> FakeSystem {
    let sys = setup_as("Air", config);
    sys.add_file(Path::new("/repo/files/home/.oldrc"), b"x\n");
    if let Some(mine) = mine {
        sys.add_file(Path::new(OLDRC), mine);
    }
    sys
}

fn delete(sys: &FakeSystem, to: Option<&str>, force: bool) -> i32 {
    let (ctx, mut state) = load(sys);
    let wish = FileRemoval {
        to,
        delete: Some(Delete { force }),
        yes: true,
    };
    edit::files_remove_and(&ctx, &mut state, "~/.oldrc", wish).unwrap()
}

#[test]
fn a_copy_that_exists_nowhere_else_goes_only_after_a_yes_and_to_the_trash() {
    quiet();
    let stored = Path::new("/repo/files/home/.oldrc");
    for (mine, asks) in [
        (None, true),
        (Some(&b"mine\n"[..]), true),
        (Some(b"x\n"), false),
    ] {
        let sys = with_oldrc("[machine.Air]\n", mine);
        let (mut ctx, mut state) = load(&sys);
        let mut remove = |yes: bool, person: bool| {
            ctx.interactive = person;
            let wish = FileRemoval {
                yes,
                ..Default::default()
            };
            edit::files_remove_and(&ctx, &mut state, "~/.oldrc", wish).unwrap()
        };
        if asks {
            assert_eq!(remove(false, false), 2, "{mine:?}");
            sys.set_answers(&["n"]);
            assert_eq!(remove(false, true), 2, "{mine:?}");
            assert!(sys.file(stored).is_some(), "{mine:?}");
        }
        assert_eq!(remove(asks, false), 0, "{mine:?}");
        assert!(sys.file(stored).is_none(), "{mine:?}");
        let trashed = sys.called("/usr/bin/trash -s /repo/files/home/.oldrc");
        assert_eq!(trashed, asks, "{mine:?}");
        assert_eq!(sys.file(Path::new(OLDRC)).as_deref(), mine);
    }
}

#[test]
fn a_link_into_the_repository_is_no_second_copy() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", None);
    sys.add_symlink(Path::new(OLDRC), b"x\n");
    sys.add_link(Path::new(OLDRC), Path::new("/repo/files/home/.oldrc"));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        edit::files_remove(&ctx, &mut state, "~/.oldrc", None).unwrap(),
        2
    );
    assert!(sys.file(Path::new("/repo/files/home/.oldrc")).is_some());
}

fn oldrc(sys: &FakeSystem) -> (bool, bool) {
    let there = |path: &str| sys.file(Path::new(path)).is_some();
    (there("/repo/files/home/.oldrc"), there(OLDRC))
}

#[test]
fn a_file_goes_to_the_trash_with_its_copy() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", Some(b"x\n"));
    assert_eq!(delete(&sys, None, false), 0);
    assert_eq!(oldrc(&sys), (false, false));
    assert!(sys.called(&format!("/usr/bin/trash -s {OLDRC}")));
}

#[test]
fn a_file_with_changes_of_its_own_goes_only_by_force() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", Some(b"mine\n"));
    assert_eq!(delete(&sys, None, false), 2);
    assert_eq!(oldrc(&sys), (true, true));
    assert_eq!(delete(&sys, None, true), 0);
    assert_eq!(oldrc(&sys), (false, false));
}

#[test]
fn a_refusal_of_the_trash_is_told_with_its_reason_only() {
    let sys = with_oldrc("[machine.Air]\n", Some(b"x\n"));
    let (ctx, _) = load(&sys);
    let mac = Path::new("/Users/test/.oldrc");
    heimr::trash::put_copy(&ctx, mac, b"x\n").unwrap();
    let mut calls = sys.calls();
    calls.retain(|c| c.starts_with("/usr/bin/trash"));
    let copy = calls[0].trim_start_matches("/usr/bin/trash -s ");
    let raw = |sentence: &str| {
        format!("2026-12-27 01:57:59.341 trash[43056:397808634] # Error attempting to move {copy} to the trash folder, Error Domain=NSCocoaErrorDomain Code=513 \"{sentence}\" UserInfo={{NSURL=file://{copy}, NSUserStringVariant=Trash, NSUnderlyingError=0x7c0a848900 {{Error Domain=NSOSStatusErrorDomain Code=-5000 \"afpAccessDenied: Insufficient access privileges for operation\"}}}}\nTerminating due to errors.\n")
    };
    let cases = [
        (
            raw("“.oldrc” couldn’t be moved to the trash because you don’t have permission to access it."),
            ": you don’t have permission to access it",
        ),
        (
            raw("„.oldrc“ konnte nicht in den Papierkorb gelegt werden."),
            ": „.oldrc“ konnte nicht in den Papierkorb gelegt werden",
        ),
        (
            format!("trash: {copy}: no room\n"),
            ": trash: a copy of ~/.oldrc: no room",
        ),
        (String::new(), ""),
    ];
    for (said, why) in cases {
        sys.set_output_full(&calls[0], 5, "", &said);
        let told = heimr::trash::put_copy(&ctx, mac, b"x\n").unwrap_err();
        assert_eq!(
            format!("{told:#}"),
            format!("a copy of ~/.oldrc was not moved to the Trash{why}")
        );
    }
}

#[test]
fn a_file_that_does_not_reach_the_trash_keeps_its_copy() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", Some(b"x\n"));
    sys.set_output(&format!("/usr/bin/trash -s {OLDRC}"), 1, "");
    let (ctx, mut state) = load(&sys);
    let wish = FileRemoval {
        delete: Some(Delete::default()),
        ..Default::default()
    };
    let why = edit::files_remove_and(&ctx, &mut state, "~/.oldrc", wish);
    assert!(format!("{:#}", why.unwrap_err()).contains("was not moved to the Trash"));
    assert_eq!(oldrc(&sys), (true, true));
}

#[test]
fn a_file_another_layer_provides_or_this_mac_does_not_use_stays() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n[machine.Mini]\n", Some(b"x\n"));
    for layer in ["Air", "Mini"] {
        let copy = format!("/repo/files/machines/{layer}/.oldrc");
        sys.add_file(Path::new(&copy), b"x\n");
    }
    assert_eq!(delete(&sys, Some("here"), true), 2);
    assert_eq!(oldrc(&sys), (true, true));
    sys.remove(Path::new("/repo/files/home/.oldrc")).unwrap();
    sys.remove(Path::new("/repo/files/machines/Air/.oldrc"))
        .unwrap();
    assert_eq!(delete(&sys, Some("machine:Mini"), true), 2);
    assert_eq!(oldrc(&sys), (false, true));
    let sys = with_oldrc(
        "[machine.Air]\ncontrol = true\n[machine.Mini]\n",
        Some(b"x\n"),
    );
    assert_eq!(delete(&sys, None, true), 2);
    assert_eq!(oldrc(&sys), (true, true));
}

#[test]
fn delete_scenario() {
    if !child() {
        return;
    }
    let sys = with_oldrc(
        "[machine.Air]\n[machine.Mini]\n[machine.Studio]\n[machine.Own]\n",
        None,
    );
    let own = Path::new("/repo/files/machines/Own/.oldrc");
    sys.add_file(own, b"own\n");
    println!("exit {}", delete(&sys, None, false));
    println!("{:?}", oldrc(&sys));
}

#[test]
fn deleting_says_what_happens_on_the_other_macs() {
    let out = printed!("delete_scenario");
    assert!(out.contains("this Mac has no ~/.oldrc"), "{out}");
    assert!(out.contains("Mini and Studio keep the file"), "{out}");
    assert!(!out.contains("Own"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
    assert!(out.contains("(false, false)"), "{out}");
}

#[test]
fn a_folder_in_the_place_of_a_managed_file_never_goes_to_the_trash() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", None);
    let inside = Path::new("/Users/test/.oldrc/mine");
    sys.add_file(inside, b"mine\n");
    for force in [false, true] {
        assert_eq!(delete(&sys, None, force), 2);
    }
    assert!(!sys.called("/usr/bin/trash"));
    assert!(sys.file(inside).is_some() && oldrc(&sys).0);
}

#[test]
fn a_copy_that_turns_up_during_the_question_stops_the_removal() {
    quiet();
    let sys = with_oldrc("[machine.Air]\n", Some(b"mine\n"));
    let question = "Remove files/home/.oldrc? y yes, n no";
    let own = Path::new("/repo/files/machines/Air/.oldrc");
    sys.set_file_after(question, own, b"air\n");
    sys.set_answers(&["y"]);
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let wish = FileRemoval {
        delete: Some(Delete { force: true }),
        ..Default::default()
    };
    let code = edit::files_remove_and(&ctx, &mut state, "~/.oldrc", wish).unwrap();
    assert_eq!(sys.questions(), [question]);
    assert_eq!(code, 2);
    assert_eq!(oldrc(&sys), (true, true));
}

#[test]
fn a_file_linked_to_its_copy_keeps_the_copy() {
    quiet();
    let copy = Path::new("/repo/files/home/.oldrc");
    let sys = with_oldrc("[machine.Air]\n", None);
    sys.add_symlink(Path::new(OLDRC), b"x\n");
    sys.add_link(Path::new(OLDRC), copy);
    committed(&sys, &["files/home/.oldrc", "files/machines/Air/.oldrc"]);
    let (ctx, mut state) = load(&sys);
    let mut remove = |to| edit::files_remove(&ctx, &mut state, "~/.oldrc", to).unwrap();
    assert_eq!(remove(None), 2);
    assert!(sys.file(copy).is_some());
    let own = Path::new("/repo/files/machines/Air/.oldrc");
    sys.add_file(own, b"air\n");
    assert_eq!(remove(Some("here")), 0);
    assert!(sys.file(own).is_none() && sys.file(copy).is_some());
}

#[test]
fn another_spelling_names_the_same_managed_file() {
    quiet();
    let sys = setup_as("Air", "[machine.Air]\n");
    let mac = Path::new("/Users/test/.toolrc");
    sys.add_file_mode(mac, b"one\n", 0o600);
    let (ctx, mut state) = load(&sys);
    let options = FileOptions::default();
    edit::files_add(&ctx, &mut state, "~/.toolrc", options, None).unwrap();
    sys.add_file(mac, b"two\n");
    let (ctx, mut state) = load(&sys);
    edit::files_add(&ctx, &mut state, "~/.TOOLRC", options, None).unwrap();
    assert!(state.get("files/.TOOLRC").is_none());
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(row_status(&rows, "files/.toolrc"), Status::InSync);
    edit::files_remove(&ctx, &mut state, "~/.TOOLRC", None).unwrap();
    assert!(state.get("files/.toolrc").is_none());
    assert_eq!(text(&sys), "[machine.Air]\n");
    sys.remove(mac).unwrap();
    sys.add_file(Path::new("/repo/files/home/.toolrc"), b"x\n");
    sys.add_file(Path::new("/Users/test/.ToolRC"), b"x\n");
    edit::files_add(&ctx, &mut state, "~/.toolrc", options, None).unwrap();
    assert!(state.get("files/.toolrc").is_some());
}

fn left_with_a_mode(config: &str, holders: &[&str], removed: &str) -> heimr::config::Config {
    let sys = setup_as("Air", config);
    for layer in ["home"].iter().chain(holders) {
        let copy = format!("/repo/files/{layer}/.key");
        sys.add_file(Path::new(&copy), b"k\n");
    }
    sys.add_file(Path::new("/Users/test/.key"), b"k\n");
    let (ctx, mut state) = load(&sys);
    edit::files_remove(&ctx, &mut state, "~/.key", Some(removed)).unwrap();
    heimr::config::Config::parse(&text(&sys)).unwrap()
}

#[test]
fn a_mode_stays_with_the_copies_that_are_left() {
    quiet();
    let macs = "[machine.Air]\nprofiles = [\"work\"]\n[machine.Mini]\nprofiles = [\"work\"]\n[machine.Pro]\n[profile.work]\n";
    let shared = "[files]\nmode = { \".key\" = \"600\" }\nearly = [\".key\"]\n";
    let set = |config: &heimr::config::Config, mac: &str| {
        let desired = config.desired_for(mac).unwrap();
        let mode = desired.files_mode.get(".key").cloned();
        (mode.unwrap_or_default(), desired.files_early.len())
    };
    let kept = ("600".to_string(), 1);
    let none = (String::new(), 0);
    let both = format!("{shared}{macs}");
    let config = left_with_a_mode(&both, &["machines/Air", "machines/Pro"], "shared");
    assert_eq!(set(&config, "Air"), kept);
    assert_eq!(set(&config, "Pro"), kept);
    assert_eq!(set(&config, "Mini"), none);
    let config = left_with_a_mode(&both, &["profiles/work"], "shared");
    assert_eq!(set(&config, "Air"), kept);
    assert_eq!(set(&config, "Mini"), kept);
    assert_eq!(set(&config, "Pro"), none);
    let own = format!("{both}[machine.Air.files]\nmode = {{ \".key\" = \"644\" }}\n");
    let config = left_with_a_mode(&own, &["machines/Air"], "shared");
    assert_eq!(set(&config, "Air"), ("644".to_string(), 1));
    let own = format!("{macs}[machine.Air.files]\nmode = {{ \".key\" = \"600\" }}\n");
    let config = left_with_a_mode(&own, &["machines/Air"], "here");
    assert_eq!(set(&config, "Air"), none);
    let two = "[machine.Air]\nprofiles = [\"a\", \"b\"]\n[machine.Mini]\nprofiles = [\"b\"]\n[profile.b]\n[profile.a.files]\nmode = { \".key\" = \"600\" }\n";
    let holders = ["profiles/a", "profiles/b"];
    let config = left_with_a_mode(two, &holders, "profile:a");
    assert_eq!(set(&config, "Air").0, "600");
    assert_eq!(set(&config, "Mini"), none);
    let spare = format!("{both}[profile.spare]\n[profile.empty]\n");
    let config = left_with_a_mode(&spare, &["machines/Air", "profiles/spare"], "shared");
    assert_eq!(set(&config, "Air"), kept);
    let of = |name: &str| config.root.profile[name].layer.files.clone();
    let files = of("spare").unwrap();
    assert_eq!((files.mode[".key"].as_str(), files.early.len()), ("600", 1));
    assert!(of("empty").is_none());
}
