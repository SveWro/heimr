use heimr::commands;
use heimr::commands::CaptureOptions;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::state::State;
use heimr::system::{RealSystem, System};
use plist::{Dictionary, Value};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heimr-write-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_write_replaces_the_file_as_a_whole() {
    let dir = scratch("whole");
    let path = dir.join(".zshrc");
    std::fs::write(&path, b"old").unwrap();
    let mut open = std::fs::File::open(&path).unwrap();
    RealSystem.write(&path, b"new", None).unwrap();
    let mut seen = String::new();
    open.read_to_string(&mut seen).unwrap();
    assert_eq!(seen, "old");
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert_eq!(names(&dir), [".zshrc"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_overwrite_keeps_the_file_a_running_job_writes_to() {
    use std::io::Write;
    let dir = scratch("overwrite");
    let path = dir.join("agent.out");
    std::fs::write(&path, b"old old old\n").unwrap();
    let inode = std::fs::metadata(&path).unwrap().ino();
    let mut job = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    RealSystem.overwrite(&path, b"tail\n").unwrap();
    job.write_all(b"more\n").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"tail\nmore\n");
    assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_write_keeps_the_mode_unless_it_names_one() {
    let dir = scratch("mode");
    let path = dir.join("config");
    std::fs::write(&path, b"a").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    RealSystem.write(&path, b"b", None).unwrap();
    assert_eq!(mode(&path), 0o640);
    RealSystem.write(&path, b"c", Some(0o600)).unwrap();
    assert_eq!(mode(&path), 0o600);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664)).unwrap();
    RealSystem.write(&path, b"d", None).unwrap();
    assert_eq!(mode(&path), 0o664);
    let locked = dir.join("locked");
    std::fs::write(&locked, b"a").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).unwrap();
    RealSystem.write(&locked, b"b", None).unwrap();
    assert_eq!(std::fs::read(&locked).unwrap(), b"b");
    assert_eq!(mode(&locked), 0o444);
    let fresh = dir.join("sub/fresh");
    RealSystem.write(&fresh, b"x", Some(0o751)).unwrap();
    assert_eq!(mode(&fresh), 0o751);
    assert_eq!(names(&dir), ["config", "locked", "sub"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_write_keeps_the_group_of_the_file() {
    let dir = scratch("group");
    let path = dir.join("shared");
    std::fs::write(&path, b"a").unwrap();
    let first = std::fs::metadata(&path).unwrap().gid();
    let mut groups: Vec<libc::gid_t> = vec![0; 64];
    let count = unsafe { libc::getgroups(groups.len() as i32, groups.as_mut_ptr()) };
    groups.truncate(count.max(0) as usize);
    let other = groups.into_iter().find(|g| *g != first);
    if let Some(g) = other {
        std::os::unix::fs::chown(&path, None, Some(g)).unwrap();
        RealSystem.write(&path, b"b", None).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"b");
        assert_eq!(std::fs::metadata(&path).unwrap().gid(), g);
    }
    assert_eq!(names(&dir), ["shared"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_write_onto_a_link_leaves_link_and_target_alone() {
    let dir = scratch("link");
    let target = dir.join("target");
    std::fs::write(&target, b"kept").unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let err = RealSystem.write(&link, b"x", None).unwrap_err();
    assert!(format!("{err:#}").contains("is a symbolic link"), "{err:#}");
    assert_eq!(std::fs::read(&target).unwrap(), b"kept");
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(names(&dir), ["link", "target"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hard_links_and_folders_that_take_no_new_file_are_written_in_place() {
    let dir = scratch("inplace");
    let one = dir.join("one");
    let two = dir.join("two");
    std::fs::write(&one, b"old").unwrap();
    std::fs::hard_link(&one, &two).unwrap();
    RealSystem.write(&one, b"new", None).unwrap();
    assert_eq!(std::fs::read(&two).unwrap(), b"new");
    assert_eq!(
        std::fs::metadata(&one).unwrap().ino(),
        std::fs::metadata(&two).unwrap().ino()
    );
    let shut = dir.join("shut");
    std::fs::create_dir(&shut).unwrap();
    let inside = shut.join("file");
    std::fs::write(&inside, b"old").unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
    let written = RealSystem.write(&inside, b"new", None);
    let read = std::fs::read(&inside).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    written.unwrap();
    assert_eq!(read, b"new");
    assert_eq!(names(&shut), ["file"]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn domain(k: i64) -> Value {
    let mut d = Dictionary::new();
    d.insert("k".into(), Value::Integer(k.into()));
    Value::Dictionary(d)
}

#[test]
fn capture_writes_its_files_before_heimr_toml() {
    let config =
        "[machine.TestMac]\n\n[defaults_whole]\n\"dev.w\" = \"files/defaults/dev.w.plist\"\n";
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.add_file(
        Path::new("/repo/files/defaults/dev.w.plist"),
        &heimr::plistutil::to_xml(&domain(1)).unwrap(),
    );
    sys.set_plist("defaults export dev.w -", &domain(2));
    sys.add_symlink(
        Path::new("/repo/files/defaults/dev.w.TestMac.plist"),
        b"elsewhere",
    );
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let err = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.w"),
        CaptureOptions::default()
            .all(true)
            .to(Some("here"))
            .yes(true),
    )
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("heimr.toml was not saved"),
        "{err:#}"
    );
    assert_eq!(
        sys.file_text(Path::new("/repo/heimr.toml")).as_deref(),
        Some(config)
    );
}

#[test]
fn symlinks_are_not_written_through() {
    use heimr::system::RealSystem;
    let dir = std::env::temp_dir().join(format!("heimr-symlink-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("target.txt");
    std::fs::write(&target, b"original").unwrap();
    let link = dir.join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let sys = RealSystem;
    for mode in [None, Some(0o600)] {
        let err = sys.write(&link, b"changed", mode).expect_err("refused");
        assert!(err.to_string().contains("symbolic link"), "{err}");
    }
    assert_eq!(std::fs::read(&target).unwrap(), b"original");
    sys.write(&dir.join("plain.txt"), b"x", Some(0o600))
        .unwrap();
    assert_eq!(sys.mode_of(&dir.join("plain.txt")), Some(0o600));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn temporary_names_cannot_be_taken_in_advance() {
    let dir = scratch("temp-names");
    let pid = std::process::id();
    for attempt in 0..100 {
        std::fs::write(dir.join(format!("heimr-signers-{pid}-{attempt}")), b"taken").unwrap();
    }
    let path = heimr::system::create_temp(&dir, "signers", b"keys", 0o600).unwrap();
    assert_eq!(path.parent(), Some(dir.as_path()));
    assert_eq!(std::fs::read(&path).unwrap(), b"keys");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let again = heimr::system::create_temp(&dir, "signers", b"keys", 0o600).unwrap();
    assert_ne!(path, again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn control_folders_are_private_and_never_reused() {
    let dir = scratch("private-dirs");
    let sys = RealSystem;
    let first = sys.private_dir(&dir, "ssh").unwrap();
    let meta = std::fs::symlink_metadata(&first).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    assert_eq!(meta.uid(), unsafe { libc::getuid() });
    let second = sys.private_dir(&dir, "ssh").unwrap();
    assert_ne!(first, second);
    std::fs::write(first.join("s"), b"socket").unwrap();
    sys.remove_private_dir(&first).unwrap();
    assert!(!first.exists());
    sys.remove_private_dir(&first).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
