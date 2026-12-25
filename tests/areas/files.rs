use crate::support::{capture_notes, child, committed, load, printed, row_status, setup_as, text};
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::edit::FileOptions;
use heimr::fake::FakeSystem;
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
    let (ctx, _) = load(&sys);
    heimr::edit::files_remove(&ctx, "~/.netrc", None).unwrap();
    assert!(sys.file(Path::new("/repo/files/home/.netrc")).is_none());
    assert!(sys.file(Path::new("/Users/test/.netrc")).is_some());
    assert!(!text(&sys).contains(".netrc"), "{}", text(&sys));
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
    assert!(err.to_string().contains("is not a file inside"), "{err}");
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
    let err = heimr::edit::files_remove(&ctx, "../other/.zshrc", None).expect_err("outside");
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
fn files_add_says_that_a_folder_is_not_a_file() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/Users/test/.config/tool/rc"), b"x\n");
    let (ctx, mut state) = load(&sys);
    let err = edit::files_add(
        &ctx,
        &mut state,
        "~/.config/tool",
        FileOptions::default(),
        None,
    )
    .expect_err("a folder");
    assert!(err.to_string().contains("is a folder"), "{err}");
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
            .filter(|c| c.starts_with("mkdir"))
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
    let (ctx, _) = load(&sys);
    edit::files_remove(&ctx, ".zshrc", None).unwrap();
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

const HASHED: &str = "git -C /repo hash-object -- files/home/.zshrc";

#[test]
fn files_add_keeps_a_copy_that_was_edited_and_not_committed() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let copy = Path::new("/repo/files/home/.zshrc");
    sys.add_file(copy, b"edited by hand\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac\n");
    sys.set_output(HASHED, 0, "bb\n");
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
    sys.set_output(HASHED, 0, "bb\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac, newer\n");
    add(&mut state).unwrap();
    assert_eq!(sys.file(copy).as_deref(), Some(&b"mac, newer\n"[..]));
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
    committed(&sys, &[]);
    committed(&sys, saved);
    sys
}

fn capture_x(sys: &FakeSystem, to: &str) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let air = heimr::model::Val::Hash(heimr::areas::files::sha256(b"air\n")).canon();
    state.set("files/.x", air);
    let options = CaptureOptions::default().to(Some(to)).yes(true);
    commands::capture_to(&ctx, &mut state, Some("files"), Some(".x"), options)
}

#[test]
fn capture_keeps_a_copy_that_only_the_repository_folder_has() {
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
