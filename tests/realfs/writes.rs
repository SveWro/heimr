use crate::support::apart;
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
fn a_home_folder_with_a_slash_at_the_end_is_the_same_folder() {
    if std::env::var(crate::support::CHILD).is_ok() {
        println!("home {:?}", RealSystem.home());
        return;
    }
    for name in ["HOME", "HEIMR_HOME"] {
        let test = "writes::a_home_folder_with_a_slash_at_the_end_is_the_same_folder";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture"])
            .env_remove("HEIMR_HOME")
            .env(crate::support::CHILD, "1")
            .env(name, "/Users/me/")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("home \"/Users/me\""), "{name}: {text}");
    }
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

#[test]
fn a_failed_write_in_place_keeps_the_old_content() {
    apart!("a_failed_write_in_place_keeps_the_old_content");
    const ROOM: usize = 10_240;
    let dir = scratch("full");
    let linked = dir.join("linked");
    let shut = dir.join("shut");
    let inside = shut.join("file");
    std::fs::create_dir(&shut).unwrap();
    std::fs::write(&linked, b"").unwrap();
    std::fs::hard_link(&linked, dir.join("second")).unwrap();
    let limit = |bytes: libc::rlim_t| unsafe {
        let mut now: libc::rlimit = std::mem::zeroed();
        libc::getrlimit(libc::RLIMIT_FSIZE, &mut now);
        now.rlim_cur = bytes.min(now.rlim_max);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &now), 0);
    };
    unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    for old in [100, ROOM, ROOM + 3_000] {
        let before = vec![b'o'; old];
        std::fs::write(&linked, &before).unwrap();
        std::fs::write(&inside, &before).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
        limit(ROOM as libc::rlim_t);
        let failed = [&linked, &inside].map(|p| RealSystem.write(p, &[b'n'; ROOM + 3_000], None));
        limit(libc::RLIM_INFINITY);
        let kept = [&linked, &inside].map(|p| std::fs::read(p).unwrap());
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(failed.iter().all(|f| f.is_err()), "{failed:?}");
        for data in kept {
            assert_eq!(data.len(), old);
            assert!(data == before, "{old} bytes are not the old ones");
        }
    }
    RealSystem.write(&linked, b"short", None).unwrap();
    assert_eq!(std::fs::read(dir.join("second")).unwrap(), b"short");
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
fn a_set_user_bit_is_seen_and_an_ordinary_write_drops_it() {
    let dir = scratch("special-bits");
    let file = dir.join("tool");
    std::fs::write(&file, b"x").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o4755)).unwrap();
    let sys = RealSystem;
    let seen = sys.mode_of(&file);
    sys.write(&file, b"x", Some(0o755)).unwrap();
    let after = std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(seen, Some(0o4755));
    assert_eq!(after, 0o755);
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

#[test]
fn a_pipe_is_refused_instead_of_waited_for() {
    let dir = scratch("pipe");
    let path = dir.join("env");
    let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send(RealSystem.read(&path)));
    let answer = told.recv_timeout(std::time::Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
    let err = answer.expect("the read hangs").expect_err("a pipe");
    assert!(err.to_string().contains("not a regular file"), "{err}");
}

#[test]
fn a_write_keeps_extended_attributes_and_access_lists() {
    let dir = scratch("xattr");
    let path = dir.join("notes");
    let run = |cmd: &str, args: &[&str]| {
        let o = std::process::Command::new(cmd)
            .args(args)
            .arg(&path)
            .output()
            .unwrap();
        assert!(o.status.success(), "{cmd}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    std::fs::write(&path, b"a").unwrap();
    run("/usr/bin/xattr", &["-w", "dev.heimr.test", "red"]);
    run("/bin/chmod", &["+a", "everyone deny execute"]);
    RealSystem.write(&path, b"b", Some(0o640)).unwrap();
    let tag = run("/usr/bin/xattr", &["-p", "dev.heimr.test"]);
    let list = run("/bin/ls", &["-le"]);
    let data = std::fs::read(&path).unwrap();
    let kept = mode(&path);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(tag.trim(), "red");
    assert!(list.contains("deny execute"), "{list}");
    assert_eq!((data.as_slice(), kept), (&b"b"[..], 0o640));
}

#[test]
fn what_a_killed_write_left_is_not_listed_and_goes_with_the_next_write() {
    let dir = scratch("killed");
    let mut done = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = done.id();
    done.wait().unwrap();
    let dead = format!(".notes.heimr-{pid}-0");
    let alive = format!(".notes.heimr-{}-7", std::process::id());
    for name in [dead.as_str(), alive.as_str(), ".heimr-notes"] {
        std::fs::write(dir.join(name), b"half").unwrap();
    }
    let listed = RealSystem.list_files(&dir).unwrap();
    RealSystem
        .write(&dir.join("notes"), b"whole", None)
        .unwrap();
    let left = names(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(listed, [PathBuf::from(".heimr-notes")]);
    assert!(!left.contains(&dead), "{left:?}");
    assert!(left.contains(&alive), "{left:?}");
}

#[test]
fn a_command_that_ran_out_of_time_is_named_without_secrets() {
    heimr::ui::never_show("value-4711");
    let args = [
        "-c",
        "sleep 20",
        "value-4711",
        "https://me:pw@example.org/x",
    ];
    let slow = RealSystem.run_timeout("sh", &args, 1);
    let said = format!("{:#}", slow.unwrap_err());
    let told = "sh -c sleep 20 (holds a secret, not shown) https://***@example.org/x did not answer within 1 s";
    assert_eq!(said, told);
}

#[test]
fn a_command_fed_from_here_ends_after_its_time() {
    let started = std::time::Instant::now();
    let slow = RealSystem.run_input_timeout("sh", &["-c", "cat; sleep 20"], b"in", 1);
    let said = format!("{:#}", slow.unwrap_err());
    assert!(said.contains("did not answer within 1 s"), "{said}");
    assert!(started.elapsed().as_secs() < 10);
    let quick = RealSystem.run_input_timeout("cat", &[], b"in", 10).unwrap();
    assert_eq!((quick.code, quick.stdout), (0, b"in".to_vec()));
}

#[test]
fn a_file_and_a_link_take_each_others_place() {
    let dir = scratch("links");
    let (link, file) = (dir.join(".zshrc"), dir.join("dots/zshrc"));
    std::fs::create_dir(dir.join("dots")).unwrap();
    std::fs::write(&file, b"old").unwrap();
    std::os::unix::fs::symlink("dots/zshrc", &link).unwrap();
    assert_eq!(RealSystem.read_link(&link), Some("dots/zshrc".into()));
    assert_eq!(RealSystem.read_link(&file), None);
    assert!(RealSystem.over_link(&file, b"new", None).is_err());
    RealSystem.over_link(&link, b"new", Some(0o600)).unwrap();
    assert!(!RealSystem.is_symlink(&link));
    assert_eq!(std::fs::read(&link).unwrap(), b"new");
    assert_eq!(std::fs::read(&file).unwrap(), b"old");
    assert_eq!(mode(&link), 0o600);
    RealSystem.link(&link, Path::new("dots/zshrc")).unwrap();
    assert_eq!(RealSystem.read_link(&link), Some("dots/zshrc".into()));
    assert_eq!(std::fs::read(&file).unwrap(), b"old");
    assert_eq!(names(&dir), [".zshrc", "dots"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_socket_is_neither_a_file_nor_a_folder() {
    let dir = std::path::PathBuf::from(format!("/tmp/heimr-odd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(dir.join("s")).unwrap();
    std::fs::write(dir.join("f"), b"").unwrap();
    std::os::unix::fs::symlink("nowhere", dir.join("l")).unwrap();
    let odd = |name: &str| RealSystem.is_odd(&dir.join(name));
    assert_eq!(
        [odd("s"), odd("f"), odd("l"), odd("")],
        [true, false, false, false]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
