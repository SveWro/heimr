use crate::support::{child, printed};
use heimr::areas::files::Files;
use heimr::areas::Area;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::copies::{self, Folder};
use heimr::ctx::Ctx;
use heimr::edit::FileOptions;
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
    let removed = heimr::edit::files_remove(&ctx, "~/app.toml", None);
    let named = heimr::edit::files_remove(&ctx, "~/app.toml", Some("machine:Air"));
    let survived = elsewhere.join("app.toml").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        removed.is_err(),
        "files_remove went through the link: {removed:?}"
    );
    let Err(err) = named else {
        panic!("files_remove --to machine:Air went through the link");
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
    assert!(!out.contains("the copy in machine:Air is gone"), "{out}");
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
    let removed = heimr::edit::files_remove(&ctx, "~/app.toml", None);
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
            Some(state_path.clone()),
        )
        .unwrap();
        let state = State::load(&sys, &state_path).unwrap();
        let only_there = || {
            let found = copies::copy_in(&ctx, &Layer::Shared, "my notes.txt");
            heimr::only_copy::only_there(&ctx, &state, "my notes.txt", &found)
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
        std::fs::remove_dir_all(&root).unwrap();
    }
}
