use crate::support::{child, printed};
use heimr::areas::files::Files;
use heimr::areas::Area;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::copies::{self, Folder};
use heimr::ctx::Ctx;
use heimr::edit::FileOptions;
use heimr::last_commit;
use heimr::model::Status;
use heimr::state::State;
use heimr::system::{RealSystem, System};
use heimr::tomlutil::Layer;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

static HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heimr-copies-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(path: &Path, data: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

fn ctx_for<'a>(sys: &'a RealSystem, root: &Path, config: &str) -> Ctx<'a> {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("heimr.toml"), config).unwrap();
    std::env::set_var("HEIMR_HOME", root.join("home"));
    Ctx::load(
        sys,
        Some(repo),
        Some("Air".into()),
        Some(root.join("state.json")),
    )
    .unwrap()
}

#[test]
fn real_links_are_found_on_both_sides() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("links");
    let elsewhere = root.join("elsewhere");
    write_file(&elsewhere.join("app.toml"), b"air\n");
    write_file(&elsewhere.join("tool/a.toml"), b"a\n");
    write_file(&root.join("repo/files/home/app.toml"), b"everyone\n");
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/home/.config")).unwrap();
    std::fs::create_dir_all(root.join("home/real")).unwrap();
    std::os::unix::fs::symlink(root.join("home/real"), root.join("home/.config")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let decides = copies::deciding(&ctx, "app.toml").map(|c| (c.layer, c.link));
    let nested = copies::deciding(&ctx, ".config/tool/a.toml").map(|c| (c.layer, c.link));
    let air = copies::folder(&ctx, "files/home", &Layer::Machine("Air".into())).unwrap();
    let shared = copies::folder(&ctx, "files/home", &Layer::Shared).unwrap();
    let mac = copies::mac_link(&ctx, ".config/tool/a.toml");
    let (repo, home) = (ctx.repo.clone(), ctx.home.clone());
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        decides,
        Some((
            Layer::Machine("Air".into()),
            Some(repo.join("files/machines/Air"))
        ))
    );
    assert_eq!(
        nested,
        Some((Layer::Shared, Some(repo.join("files/home/.config"))))
    );
    assert!(matches!(air, Folder::Linked(l) if l == repo.join("files/machines/Air")));
    assert!(matches!(shared, Folder::Files(f) if f == ["app.toml"]));
    assert_eq!(mac, Some(home.join(".config")));
}

#[test]
fn apply_writes_nothing_into_a_real_home_file_that_is_a_link() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("home-link");
    write_file(&root.join("repo/files/home/.zshrc"), b"new\n");
    write_file(&root.join("home/dotfiles/zshrc"), b"old\n");
    std::os::unix::fs::symlink(root.join("home/dotfiles/zshrc"), root.join("home/.zshrc")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let target = std::fs::read(root.join("home/dotfiles/zshrc")).ok();
    let still_link = std::fs::symlink_metadata(root.join("home/.zshrc"))
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&root);
    assert!(matches!(code, Ok(c) if c != 0), "{code:?}");
    assert_eq!(target.as_deref(), Some(&b"old\n"[..]));
    assert!(still_link);
}

fn file_mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn unlock(paths: &[&Path]) {
    for p in paths {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
    }
}

#[test]
fn a_read_only_file_still_takes_a_new_version() {
    let dir = scratch("ro");
    let declared = dir.join("declared");
    let fixed = dir.join("fixed");
    let kept = dir.join("kept");
    let sys = RealSystem;
    sys.write(&declared, b"v1\n", Some(0o400)).unwrap();
    sys.write(&declared, b"v2\n", Some(0o400)).unwrap();
    std::fs::write(&fixed, b"same\n").unwrap();
    std::fs::set_permissions(&fixed, std::fs::Permissions::from_mode(0o444)).unwrap();
    sys.write(&fixed, b"same\n", Some(0o600)).unwrap();
    std::fs::write(&kept, b"old\n").unwrap();
    std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o444)).unwrap();
    sys.write(&kept, b"new\n", None).unwrap();
    let seen = (
        std::fs::read(&declared).unwrap(),
        file_mode(&declared),
        file_mode(&fixed),
        std::fs::read(&kept).unwrap(),
        file_mode(&kept),
    );
    unlock(&[&declared, &fixed, &kept]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        seen,
        (b"v2\n".to_vec(), 0o400, 0o600, b"new\n".to_vec(), 0o444)
    );
}

#[test]
fn listing_repo_files_skips_a_folder_link() {
    let dir = scratch("link");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), b"x").unwrap();
    let home_dir = dir.join("repo/files/home");
    std::fs::create_dir_all(home_dir.join("real")).unwrap();
    std::fs::write(home_dir.join("real/kept.txt"), b"y").unwrap();
    std::fs::write(outside.join("single.txt"), b"z").unwrap();
    std::os::unix::fs::symlink(&outside, home_dir.join(".config")).unwrap();
    std::os::unix::fs::symlink(outside.join("single.txt"), home_dir.join("single.txt")).unwrap();
    let listed = RealSystem.list_files(&home_dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut names: Vec<String> = listed
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["real/kept.txt", "single.txt"]);
}

#[test]
fn capture_move_leaves_a_home_file_behind_a_folder_link_alone() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("capture");
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::write(home.join(".config/app.toml"), b"mine\n").unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("files/machines/Air")).unwrap();
    std::fs::write(repo.join("heimr.toml"), b"[machine.Air]\n").unwrap();
    std::os::unix::fs::symlink(
        home.join(".config"),
        repo.join("files/machines/Air/.config"),
    )
    .unwrap();
    std::env::set_var("HEIMR_HOME", &home);
    let sys = RealSystem;
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(root.join("state.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let captured = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("shared"))
            .move_in_sync(true)
            .yes(true),
    );
    let still = std::fs::read(home.join(".config/app.toml")).ok();
    let copied = repo.join("files/home/.config/app.toml").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        rows.is_empty(),
        "{:?}",
        rows.iter().map(|r| &r.entry.id).collect::<Vec<_>>()
    );
    assert!(captured.is_ok(), "{captured:?}");
    assert_eq!(still.as_deref(), Some(&b"mine\n"[..]));
    assert!(!copied);
}

#[test]
fn a_linked_machine_folder_is_not_followed_by_capture() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("machine-link");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("app.toml"), b"same\n").unwrap();
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("app.toml"), b"same\n").unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("files/machines")).unwrap();
    std::fs::write(repo.join("heimr.toml"), b"[machine.Air]\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, repo.join("files/machines/Air")).unwrap();
    std::env::set_var("HEIMR_HOME", &home);
    let sys = RealSystem;
    let ctx = Ctx::load(
        &sys,
        Some(repo.clone()),
        Some("Air".into()),
        Some(root.join("state.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let found: Vec<String> = rows.iter().map(|r| r.entry.id.to_string()).collect();
    let captured = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("shared"))
            .move_in_sync(true)
            .yes(true),
    );
    let kept = std::fs::read(elsewhere.join("app.toml")).ok();
    let copied = repo.join("files/home/app.toml").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(found.is_empty(), "{found:?}");
    assert!(captured.is_ok(), "{captured:?}");
    assert_eq!(kept.as_deref(), Some(&b"same\n"[..]));
    assert!(!copied);
}

fn mode(path: &Path) -> Option<u32> {
    std::fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}

fn put(path: &Path, data: &[u8], m: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(m)).unwrap();
}

#[test]
fn files_remove_refuses_a_linked_machine_folder() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("rm-root-link");
    put(&root.join("home/app.toml"), b"mine\n", 0o644);
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"precious\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let removed = heimr::edit::files_remove(&ctx, &mut state, "~/app.toml", None);
    let named = heimr::edit::files_remove(&ctx, &mut state, "~/app.toml", Some("machine:Air"));
    let survived = elsewhere.join("app.toml").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        removed.is_err(),
        "files_remove was completed the link: {removed:?}"
    );
    let Err(err) = named else {
        panic!("files_remove --to machine:Air was completed the link");
    };
    assert!(format!("{err:#}").contains("symbolic link"), "{err:#}");
    assert!(survived, "the file outside the repository was deleted");
}

#[test]
fn files_add_refuses_a_folder_link_in_the_repo() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-link");
    put(&root.join("home/.config/new.toml"), b"new\n", 0o644);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(root.join("repo/files/home")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/home/.config")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let added = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.config/new.toml",
        FileOptions::default(),
        None,
    );
    let outside = std::fs::read(elsewhere.join("new.toml")).ok();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        added.is_err(),
        "files_add wrote through the link and said the file is managed"
    );
    assert!(
        outside.is_none(),
        "a file was written outside the repository"
    );
}

fn add_folder(root: &Path, path: &str) -> Result<i32, String> {
    let sys = RealSystem;
    let ctx = ctx_for(&sys, root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let options = FileOptions::default().yes(true).follow(true);
    heimr::edit::files_add(&ctx, &mut state, path, options, None).map_err(|e| format!("{e:#}"))
}

#[test]
fn a_folder_takes_two_thousand_new_files_at_once() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-many");
    let tool = root.join("home/.tool");
    write_file(&tool.join("z"), b"z\n");
    let first = add_folder(&root, "~/.tool");
    for at in 0..2000 {
        write_file(&tool.join(format!("a/{at}")), b"a\n");
    }
    write_file(&tool.join("a/one more"), b"a\n");
    let too_many = add_folder(&root, "~/.tool");
    std::fs::remove_file(tool.join("a/one more")).unwrap();
    let as_many = add_folder(&root, "~/.tool");
    let held = std::fs::read_dir(root.join("repo/files/home/.tool/a")).map(|d| d.count());
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((first, too_many, as_many), (Ok(0), Ok(1), Ok(0)));
    assert_eq!(held.unwrap(), 2000);
}

#[test]
fn the_notes_of_heimr_stay_out_behind_links_and_in_any_spelling() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-notes");
    let home = root.join("home");
    let notes = home.join("Library/Application Support/heimr/state-12ab34cd.undo");
    write_file(&notes.join("00000001.json"), b"{}\n");
    write_file(&home.join(".tool/rc"), b"x\n");
    std::os::unix::fs::symlink(&notes, home.join("back")).unwrap();
    std::os::unix::fs::symlink(notes.join("00000001.json"), home.join(".tool/run")).unwrap();
    let said = [
        "~/Library/Application Support/heimr/state-12ab34cd.undo",
        "~/library/application support/HEIMR/state-12ab34cd.undo/00000001.json",
        "~/back",
        "~/.tool/run",
    ]
    .map(|path| add_folder(&root, path));
    let folder = add_folder(&root, "~/.tool");
    let taken = RealSystem.list_files(&root.join("repo/files/home"));
    let _ = std::fs::remove_dir_all(&root);
    for said in said {
        let said = said.unwrap_err();
        assert!(said.contains("its own files"), "{said}");
    }
    assert_eq!(folder, Ok(0));
    assert_eq!(taken.unwrap(), [PathBuf::from(".tool/rc")]);
}

#[test]
fn a_folder_nobody_may_open_is_named_without_a_command() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-shut");
    let shut = root.join("home/shut");
    write_file(&shut.join("x"), b"x\n");
    let mode = |mode| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode));
    mode(0o000).unwrap();
    let said = add_folder(&root, "~/shut");
    mode(0o755).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let said = said.unwrap_err();
    assert!(said.contains("cannot read the folder ~/shut"), "{said}");
}

#[test]
fn capture_move_to_shared_keeps_the_exec_bit() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("move-exec");
    let script = b"#!/bin/sh\necho hi\n";
    put(&root.join("home/bin/tool"), script, 0o755);
    put(
        &root.join("repo/files/machines/Air/bin/tool"),
        script,
        0o755,
    );
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let captured = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("shared"))
            .move_in_sync(true)
            .yes(true),
    );
    let shared = mode(&root.join("repo/files/home/bin/tool"));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        shared.map(|m| m & 0o111),
        Some(0o111),
        "the shared copy lost the exec bit the Mac and the old repo copy had: {captured:?}"
    );
}

#[test]
fn capture_to_machine_of_a_changed_script_keeps_the_exec_bit() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("to-exec");
    put(&root.join("home/bin/tool"), b"#!/bin/sh\necho new\n", 0o755);
    put(
        &root.join("repo/files/home/bin/tool"),
        b"#!/bin/sh\necho old\n",
        0o755,
    );
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    state.set(
        "files/bin/tool",
        format!(
            "sha256:{} +x",
            heimr::areas::files::sha256(b"#!/bin/sh\necho old\n")
        ),
    );
    let captured = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("machine:Air")).yes(true),
    );
    let machine = mode(&root.join("repo/files/machines/Air/bin/tool"));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        machine.map(|m| m & 0o111),
        Some(0o111),
        "the new machine copy lost the exec bit: {captured:?}"
    );
}

#[test]
fn files_add_of_a_script_keeps_the_exec_bit_in_the_repo() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-exec");
    put(&root.join("home/bin/tool"), b"#!/bin/sh\necho hi\n", 0o755);
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    heimr::edit::files_add(&ctx, &mut state, "~/bin/tool", FileOptions::default(), None).unwrap();
    let repo_mode = mode(&root.join("repo/files/home/bin/tool"));
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let status = rows[0].status;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(status, Status::InSync);
    assert_eq!(
        repo_mode.map(|m| m & 0o111),
        Some(0o111),
        "files add dropped the exec bit"
    );
}

#[test]
fn status_lists_nothing_behind_a_linked_machine_folder() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("root-link-follow");
    std::fs::create_dir_all(root.join("home")).unwrap();
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("id_test"), b"SECRET\n", 0o600);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let listed: Vec<(String, Status)> = rows
        .iter()
        .map(|r| (r.entry.id.to_string(), r.status))
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        listed.is_empty(),
        "files behind the link are listed: {listed:?}"
    );
}

#[test]
fn skipped_drop_scenario() {
    if !child() {
        return;
    }
    let root = scratch("skipped-drop");
    put(&root.join("home/app.toml"), b"same\n", 0o644);
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"same\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("shared"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_linked_machine_folder_is_left_out_and_no_copy_is_said_to_be_gone() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let out = printed!("skipped_drop_scenario");
    assert!(
        out.contains("so heimr skips the files of machine:Air"),
        "{out}"
    );
    assert!(
        !out.contains("the copy in machine:Air has been removed"),
        "{out}"
    );
}

#[test]
fn apply_writes_nothing_when_the_deciding_copy_is_behind_a_folder_link() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("source-follows");
    std::fs::create_dir_all(root.join("home")).unwrap();
    put(
        &root.join("repo/files/home/.config/app.toml"),
        b"shared\n",
        0o644,
    );
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"outside\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines/Air")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air/.config")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let e = rows[0].entry.clone();
    let done = Files.apply(&ctx, &[&e]).unwrap();
    let written = std::fs::read(root.join("home/.config/app.toml")).ok();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        written.as_deref(),
        None,
        "apply wrote a file even though the deciding copy is behind a link"
    );
    assert!(done.keys.is_empty());
}

#[test]
fn files_remove_keeps_the_shared_copy_when_the_machine_folder_is_a_link() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("rm-fallthrough");
    put(&root.join("home/app.toml"), b"air\n", 0o644);
    put(&root.join("repo/files/home/app.toml"), b"everyone\n", 0o644);
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"air\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n\n[machine.Mini]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let removed = heimr::edit::files_remove(&ctx, &mut state, "~/app.toml", None);
    let shared_left = root.join("repo/files/home/app.toml").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        shared_left,
        "files remove for this Mac removed the shared copy the other Macs use: {removed:?}"
    );
}

#[test]
fn files_add_keeps_the_shared_copy_when_the_machine_folder_is_a_link() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-fallthrough");
    put(&root.join("home/app.toml"), b"air, edited\n", 0o644);
    put(&root.join("repo/files/home/app.toml"), b"everyone\n", 0o644);
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"air\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n\n[machine.Mini]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let added =
        heimr::edit::files_add(&ctx, &mut state, "~/app.toml", FileOptions::default(), None);
    let shared = std::fs::read_to_string(root.join("repo/files/home/app.toml")).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        shared, "everyone\n",
        "files add for this Mac overwrote the shared copy the other Macs use: {added:?}"
    );
}

#[test]
fn apply_leaves_the_file_alone_when_its_machine_layer_is_left_out() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("left-out-apply");
    put(&root.join("home/app.toml"), b"air only\n", 0o644);
    put(&root.join("repo/files/home/app.toml"), b"everyone\n", 0o644);
    let elsewhere = root.join("elsewhere");
    put(&elsewhere.join("app.toml"), b"air only\n", 0o644);
    std::fs::create_dir_all(root.join("repo/files/machines")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("repo/files/machines/Air")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n\n[machine.Mini]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    state.set(
        "files/app.toml",
        format!("sha256:{}", heimr::areas::files::sha256(b"air only\n")),
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let now = std::fs::read_to_string(root.join("home/app.toml")).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        now, "air only\n",
        "the Mac's own copy was replaced by the shared one: {code:?}"
    );
}

#[test]
fn files_add_of_a_missing_file_says_so_under_a_home_with_links_in_its_path() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("add-missing");
    std::fs::create_dir_all(root.join("home")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let added = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.missing.toml",
        FileOptions::default(),
        None,
    );
    let _ = std::fs::remove_dir_all(&root);
    let err = format!("{:#}", added.unwrap_err());
    assert!(err.contains("does not exist"), "{err}");
}

#[test]
fn a_mode_counts_for_a_name_spelled_with_combining_marks() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("nfd");
    put(
        &root.join("repo/files/home/caf\u{e9}.conf"),
        b"pin\n",
        0o644,
    );
    let sys = RealSystem;
    let ctx = ctx_for(
        &sys,
        &root,
        "[machine.Air]\n\n[files]\nmode = { \"cafe\u{301}.conf\" = \"600\" }\nearly = [\"cafe\u{301}.conf\"]\n",
    );
    let state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let done = Files.apply(&ctx, &[&rows[0].entry]).unwrap();
    let written = mode(&root.join("home/caf\u{e9}.conf"));
    let early = ctx.desired.files_early.clone();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(done.keys.len(), 1, "{:?}", done.notes);
    assert_eq!(written, Some(0o600));
    assert!(early.contains(&"caf\u{e9}.conf".to_string()), "{early:?}");
}

#[test]
fn a_real_folder_is_added_with_the_files_its_links_lead_to() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("folder");
    let tool = root.join("home/.config/tool");
    write_file(&tool.join("sub/a.toml"), b"a\n");
    write_file(&tool.join(".DS_Store"), b"x");
    write_file(&root.join("home/.dots/rc"), b"rc\n");
    write_file(&root.join("home/.dots/dir/b"), b"b\n");
    write_file(&root.join("outside"), b"o\n");
    let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, tool.join(at)).unwrap();
    link("../../.dots/rc", "rc");
    link("../../.dots/dir", "dir");
    link("../../../outside", "out");
    link("../../../repo/heimr.toml", "repo");
    link("nowhere", "lost");
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let yes = FileOptions::default().yes(true);
    let mut add = |path: &str, options| {
        heimr::edit::files_add(&ctx, &mut state, path, options, None).unwrap()
    };
    let list = || sys.list_files(&root.join("repo/files/home")).unwrap();
    assert_eq!(add("~/.Config/TOOL", yes), 0);
    assert_eq!(list(), [Path::new(".config/tool/sub/a.toml")]);
    assert_eq!(add("~/.config/tool", yes.follow(true)), 0);
    assert_eq!(
        list(),
        [
            Path::new(".config/tool/rc"),
            Path::new(".config/tool/sub/a.toml")
        ]
    );
    let many = root.join("home/many");
    for at in 0..2001 {
        write_file(&many.join(format!("f{at}")), b"x");
    }
    assert_eq!(add("~/many", yes), 1);
    assert_eq!(list().len(), 2);
    std::fs::remove_file(many.join("f0")).unwrap();
    assert_eq!(add("~/many", yes), 0);
    assert_eq!(list().len(), 2002);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn removed_copies_leave_no_empty_folder_behind() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("emptied");
    let home = root.join("home/.config/foo");
    write_file(&home.join("sub/a"), b"a\n");
    write_file(&home.join("b"), b"b\n");
    write_file(&root.join("home/.config/one/c"), b"c\n");
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let yes = FileOptions::default().yes(true);
    let at = |rel: &str| root.join("repo/files/home").join(rel);
    let add = |state: &mut State, path: &str| {
        heimr::edit::files_add(&ctx, state, path, yes, None).map_err(|e| format!("{e:#}"))
    };
    add(&mut state, "~/.config").unwrap();
    let wish = heimr::edit::FileRemoval {
        yes: true,
        ..Default::default()
    };
    let remove = |state: &mut State, path: &str| {
        heimr::edit::files_remove_and(&ctx, state, path, wish).unwrap()
    };
    remove(&mut state, "~/.config/foo");
    let first = (at(".config/foo").exists(), at(".config/one").exists());
    std::fs::remove_dir_all(&home).unwrap();
    write_file(&home, b"a file now\n");
    let added = add(&mut state, "~/.config/foo");
    remove(&mut state, "~/.config/one/c");
    let second = (at(".config/foo").is_file(), at(".config/one").exists());
    remove(&mut state, "~/.config/foo");
    let last = (at(".config").exists(), at("").exists());
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first, (false, true));
    assert_eq!(added, Ok(0));
    assert_eq!(second, (true, false));
    assert_eq!(last, (false, true));
}

#[test]
fn a_captured_file_that_moves_to_shared_leaves_no_empty_folder() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("moved-empty");
    let own = root.join("repo/files/machines/Air");
    for name in ["foo/a", "foo/sub/b", "bar/c"] {
        write_file(&own.join(".config").join(name), b"own\n");
        write_file(&root.join("home/.config").join(name), b"own\n");
    }
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let options = CaptureOptions::default()
        .to(Some("shared"))
        .move_in_sync(true)
        .yes(true);
    let mut take = |name: &str| {
        let only = Some(name);
        commands::capture_to(&ctx, &mut state, Some("files"), only, options).unwrap()
    };
    for path in ["foo/a", "foo/sub/b"] {
        take(&format!("~/.config/{path}"));
    }
    let foo = own.join(".config/foo").exists();
    let left = (foo, own.join(".config/bar/c").is_file());
    take("~/.config/bar/c");
    let last = (own.join(".config").exists(), own.exists());
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(left, (false, true));
    assert_eq!(last, (false, true));
}

#[test]
fn a_folder_with_only_a_finder_file_goes_with_its_last_copy() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("finder-file");
    let stored = root.join("repo/files/home/.config");
    for name in ["foo/a", "foo/.DS_Store", "bar/b", "bar/.DS_Store", "bar/c"] {
        write_file(&stored.join(name), b"one\n");
        write_file(&root.join("home/.config").join(name), b"one\n");
    }
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let copies = ["foo/a", "bar/b"].map(|name| {
        let copy = copies::copy_in(&ctx, &Layer::Shared, &format!(".config/{name}"));
        sys.remove(&copy.path).unwrap();
        copy
    });
    copies::clear_folders(&ctx, copies.iter());
    let left = [stored.join("foo").exists(), stored.join("bar/c").exists()];
    let finder = stored.join("bar/.DS_Store").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((left, finder), ([false, true], true));
}

#[test]
fn capture_keeps_a_copy_the_file_on_this_mac_links_to() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    let root = scratch("moved-linked");
    let own = root.join("repo/files/machines/Air/.x");
    write_file(&own, b"own\n");
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::os::unix::fs::symlink(&own, root.join("home/.x")).unwrap();
    let sys = RealSystem;
    let ctx = ctx_for(&sys, &root, "[machine.Air]\n");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let options = CaptureOptions::default()
        .to(Some("shared"))
        .move_in_sync(true)
        .yes(true);
    let done = commands::capture_to(&ctx, &mut state, Some("files"), Some("~/.x"), options);
    let kept = std::fs::read(root.join("home/.x")).ok();
    let shared = root.join("repo/files/home/.x").exists();
    let _ = std::fs::remove_dir_all(&root);
    let why = format!("{:#}", done.unwrap_err());
    assert!(why.contains("is a link to the copy"), "{why}");
    assert!(why.contains("`heimr apply files ~/.x`"), "{why}");
    assert_eq!((kept.as_deref(), shared), (Some(&b"own\n"[..]), false));
}

fn git(repo: &Path, args: &[&str]) {
    let own = ["-c", "user.name=T", "-c", "user.email=t@example.invalid"];
    let unsigned = ["-c", "commit.gpgsign=false", "-c", "core.autocrlf=input"];
    let mut command = std::process::Command::new("git");
    command.current_dir(repo).args(own).args(unsigned);
    let out = command.args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[test]
fn a_copy_counts_as_safe_only_when_the_last_commit_holds_it() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    for below in ["repo", "repo/mac"] {
        let root = scratch("last-commit");
        let repo = root.join(below);
        let copy = repo.join("files/home/my notes.txt");
        write_file(&copy, b"committed\n");
        std::fs::write(repo.join("heimr.toml"), "[machine.Air]\n").unwrap();
        write_file(&root.join("home/my notes.txt"), b"mac\n");
        std::env::set_var("HEIMR_HOME", root.join("home"));
        let sys = RealSystem;
        let state_path = root.join("state.json");
        let ctx = Ctx::load(
            &sys,
            Some(repo.clone()),
            Some("Air".into()),
            Some(state_path),
        )
        .unwrap();
        let only_there = || {
            let found = copies::copy_in(&ctx, &Layer::Shared, "my notes.txt");
            !heimr::only_copy::look(&ctx, std::iter::once(("my notes.txt", &found))).none()
        };
        assert!(only_there(), "no repository");
        git(&root.join("repo"), &["init", "--quiet"]);
        assert!(only_there(), "no commit");
        git(&repo, &["add", "files"]);
        assert!(only_there(), "only staged");
        git(&repo, &["commit", "--quiet", "-m", "start"]);
        assert!(!only_there(), "committed");
        std::fs::write(&copy, b"edited\n").unwrap();
        assert!(only_there(), "edited");
        git(&repo, &["add", "files"]);
        assert!(only_there(), "edited and staged");
        std::fs::write(&copy, b"mac\n").unwrap();
        assert!(!only_there(), "as on this Mac");
        std::fs::remove_file(&copy).unwrap();
        assert!(!only_there(), "gone");
        let holds = |rel: &str, text: &[u8]| last_commit::holds(&ctx, rel, &|then| then == text);
        assert!(holds("my notes.txt", b"committed\n"));
        assert!(!holds("my notes.txt", b"edited\n"), "only staged");
        assert!(!holds("notes.txt", b"committed\n"), "another name");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
