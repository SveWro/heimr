use crate::support::{child, committed, load, printed, setup_as};
use heimr::areas::files::{sha256, Files};
use heimr::areas::Area;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::copies::{self, Folder};
use heimr::edit::FileOptions;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::state::State;
use heimr::system::System;
use heimr::tomlutil::Layer;
use std::path::{Path, PathBuf};

const WORK: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[profile.work]\n";

fn mac(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("Air");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys
}

fn linked_machine() -> FakeSystem {
    let sys = mac(WORK);
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_dir_link(
        Path::new("/repo/files/machines/Air"),
        Path::new("/elsewhere/Air"),
    );
    sys.add_file(
        Path::new("/repo/files/machines/Air/app.toml"),
        b"air only\n",
    );
    sys.add_file(Path::new("/Users/test/app.toml"), b"air only\n");
    sys
}

fn linked_profile() -> FakeSystem {
    let sys = mac(WORK);
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_dir_link(
        Path::new("/repo/files/profiles/work"),
        Path::new("/elsewhere/work"),
    );
    sys.add_file(Path::new("/repo/files/profiles/work/app.toml"), b"work\n");
    sys.add_file(Path::new("/repo/files/machines/Air/app.toml"), b"air\n");
    sys.add_file(Path::new("/Users/test/app.toml"), b"mine\n");
    sys
}

#[test]
fn the_most_specific_copy_decides() {
    let sys = mac(WORK);
    let (ctx, _) = load(&sys);
    assert!(copies::deciding(&ctx, "app.toml").is_none());
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_file(Path::new("/repo/files/profiles/work/app.toml"), b"work\n");
    let c = copies::deciding(&ctx, "app.toml").unwrap();
    assert_eq!(c.layer, Layer::Profile("work".into()));
    assert_eq!(c.path, Path::new("/repo/files/profiles/work/app.toml"));
    assert_eq!(c.link, None);
    sys.add_dir(Path::new("/repo/files/machines/Air/app.toml"));
    let c = copies::deciding(&ctx, "app.toml").unwrap();
    assert_eq!(c.layer, Layer::Profile("work".into()));
    sys.add_file(Path::new("/repo/files/machines/Mini/app.toml"), b"mini\n");
    let c = copies::deciding(&ctx, "app.toml").unwrap();
    assert_eq!(c.layer, Layer::Profile("work".into()));
}

#[test]
fn check_reads_nothing_behind_a_link_and_names_the_link() {
    let sys = mac("[machine.Air]\n\n[machine.Mini]\n");
    let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\n";
    sys.add_dir_link(
        Path::new("/repo/files/machines/Air"),
        Path::new("/elsewhere/keys"),
    );
    sys.add_file(Path::new("/elsewhere/keys/deep/id_work"), key);
    sys.add_symlink(Path::new("/repo/files/home/key"), key);
    sys.add_link(
        Path::new("/repo/files/home/key"),
        Path::new("/Users/test/.ssh/id_work"),
    );
    sys.add_dir_link(
        Path::new("/repo/files/home/.config"),
        Path::new("/elsewhere/config"),
    );
    sys.add_file(Path::new("/elsewhere/config/a.toml"), b"a\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"z\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let notes = commands::config_notes(&ctx);
    for expected in [
        "/repo/files/machines/Air is a symbolic link inside the repository, so heimr skips the files of machine:Air",
        "files/home/.config is a symbolic link to a folder, so heimr skips the files in it",
        "files/home/key is a symbolic link that leads out of the repository",
    ] {
        assert_eq!(
            notes.iter().filter(|n| n.starts_with(expected)).count(),
            1,
            "{expected}: {notes:?}"
        );
    }
    assert_eq!(notes.len(), 3, "{notes:?}");
}

#[test]
fn a_link_that_two_files_dirs_lead_to_is_named_once() {
    for (dir, link, skipped) in [
        (
            "files/air",
            "files/profiles/dev/key",
            "files/profiles/dev/key is",
        ),
        (
            "files/home/sub",
            "files/home/sub/key",
            "files/home/sub/key is",
        ),
        (
            "files/air",
            "files/profiles/dev",
            "/repo/files/profiles/dev is",
        ),
    ] {
        let sys = mac(&format!("[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.dev]\n\n[machine.Air.files]\ndir = \"{dir}\"\n"));
        let at = format!("/repo/{link}");
        if link.ends_with("key") {
            sys.add_symlink(Path::new(&at), b"k\n");
            sys.add_link(Path::new(&at), Path::new("/Users/test/.ssh/id_work"));
        } else {
            sys.add_dir_link(Path::new(&at), Path::new("/elsewhere/dev"));
            sys.add_file(Path::new("/elsewhere/dev/.c"), b"c\n");
        }
        let (ctx, _) = load(&sys);
        let notes = commands::config_notes(&ctx);
        let named = notes.iter().filter(|n| n.starts_with(skipped)).count();
        assert_eq!(named, 1, "{dir} {link}: {notes:?}");
    }
}

#[test]
fn a_link_along_the_path_is_reported_with_the_copy() {
    let sys = linked_machine();
    let (ctx, _) = load(&sys);
    let c = copies::deciding(&ctx, "app.toml").unwrap();
    assert_eq!(c.layer, Layer::Machine("Air".into()));
    assert_eq!(
        c.link.as_deref(),
        Some(Path::new("/repo/files/machines/Air"))
    );
    sys.add_dir_link(
        Path::new("/repo/files/home/.config"),
        Path::new("/elsewhere/config"),
    );
    sys.add_file(Path::new("/repo/files/home/.config/tool/a.toml"), b"a\n");
    let c = copies::copy_in(&ctx, &Layer::Shared, ".config/tool/a.toml");
    assert_eq!(c.path, Path::new("/repo/files/home/.config/tool/a.toml"));
    assert_eq!(
        c.link.as_deref(),
        Some(Path::new("/repo/files/home/.config"))
    );
    sys.add_symlink(Path::new("/repo/files/home/.zshrc"), b"x\n");
    assert_eq!(copies::copy_in(&ctx, &Layer::Shared, ".zshrc").link, None);
}

#[test]
fn the_repository_counts_folders_and_the_mac_counts_the_file_too() {
    let sys = mac(WORK);
    sys.add_dir_link(Path::new("/repo/files/home/b"), Path::new("/elsewhere/b"));
    sys.add_symlink(Path::new("/repo/files/home/b/c"), b"");
    sys.add_symlink(Path::new("/Users/test/.zshrc"), b"x\n");
    sys.add_dir_link(Path::new("/Users/test/d"), Path::new("/Users/test/real-d"));
    let (ctx, _) = load(&sys);
    assert_eq!(copies::repo_link(&ctx, "files/home/a"), None);
    assert_eq!(
        copies::repo_link(&ctx, "files/home/b/c/d"),
        Some(PathBuf::from("/repo/files/home/b"))
    );
    assert_eq!(
        copies::repo_link(&ctx, "files/home/b"),
        Some(PathBuf::from("/repo/files/home/b"))
    );
    assert_eq!(
        copies::mac_link(&ctx, ".zshrc"),
        Some(PathBuf::from("/Users/test/.zshrc"))
    );
    assert_eq!(
        copies::mac_link(&ctx, "d/e/f"),
        Some(PathBuf::from("/Users/test/d"))
    );
    assert_eq!(copies::mac_link(&ctx, ".gitconfig"), None);
}

#[test]
fn a_layer_folder_is_missing_linked_or_lists_its_files() {
    let sys = linked_machine();
    sys.add_file(Path::new("/repo/files/home/.config/a.toml"), b"a\n");
    let (ctx, _) = load(&sys);
    let dir = "files/home";
    match copies::folder(&ctx, dir, &Layer::Shared).unwrap() {
        Folder::Files(f) => assert_eq!(f, [".config/a.toml", "app.toml"]),
        _ => panic!("shared is a plain folder"),
    }
    match copies::folder(&ctx, dir, &Layer::Machine("Air".into())).unwrap() {
        Folder::Linked(l) => assert_eq!(l, Path::new("/repo/files/machines/Air")),
        _ => panic!("machine:Air is a link"),
    }
    assert!(matches!(
        copies::folder(&ctx, dir, &Layer::Profile("work".into())).unwrap(),
        Folder::Missing
    ));
    match copies::folder(&ctx, "dotfiles/home", &Layer::Machine("Air".into())).unwrap() {
        Folder::Missing => {}
        _ => panic!("dotfiles/machines/Air does not exist"),
    }
}

#[test]
fn capture_move_leaves_an_unreadable_file_where_it_is() {
    let sys = linked_machine();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, heimr::model::Status::Unreadable);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("profile:work"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(!sys.called("write /repo/files"), "{:?}", sys.calls());
    assert!(sys
        .file(Path::new("/repo/files/profiles/work/app.toml"))
        .is_none());
}

#[test]
fn move_scenario() {
    if !child() {
        return;
    }
    let sys = linked_machine();
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default()
            .to(Some("profile:work"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn capture_move_does_not_pick_an_unreadable_file() {
    let out = printed!("move_scenario");
    assert!(out.contains("Nothing to capture."), "{out}");
    assert!(!out.contains("nothing captured"), "{out}");
}

#[test]
fn files_capture_takes_nothing_from_behind_a_link() {
    let sys = linked_machine();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let done = Files
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    assert!(done.writes.is_empty(), "{:?}", done.writes);
    assert!(done.keys.is_empty());
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("behind the symbolic link /repo/files/machines/Air")),
        "{:?}",
        done.notes
    );
}

fn middle_scenario_rows(sys: &FakeSystem) -> Vec<(String, Status)> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("files"), None)
        .unwrap()
        .iter()
        .map(|r| (r.entry.id.to_string(), r.status))
        .collect()
}

#[test]
fn capture_middle_scenario() {
    if !child() {
        return;
    }
    let sys = linked_profile();
    let (ctx, mut state) = load(&sys);
    state.set("files/app.toml", format!("sha256:{}", sha256(b"air\n")));
    state.save(&sys).unwrap();
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    println!("exit {code}");
    println!(
        "shared {:?} air {:?}",
        sys.file_text(Path::new("/repo/files/home/app.toml")),
        sys.file_text(Path::new("/repo/files/machines/Air/app.toml"))
    );
    println!("rows {:?}", middle_scenario_rows(&sys));
}

#[test]
fn capture_refuses_when_a_copy_that_would_go_lies_behind_a_link() {
    let out = printed!("capture_middle_scenario");
    assert!(
        out.contains(
            "the copy in profile:work lies behind the symbolic link /repo/files/profiles/work, nothing captured"
        ),
        "{out}"
    );
    assert!(!out.contains("has been removed"), "{out}");
    assert!(
        out.contains("shared Some(\"everyone\\n\") air Some(\"air\\n\")"),
        "{out}"
    );
    assert!(out.contains("rows [(\"app.toml\", Capture)]"), "{out}");
}

#[test]
fn apply_writes_nothing_when_the_deciding_copy_lies_behind_a_link() {
    let sys = linked_machine();
    sys.remove(Path::new("/Users/test/app.toml")).unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let done = Files.apply(&ctx, &[&rows[0].entry]).unwrap();
    assert!(done.keys.is_empty());
    assert!(sys.file(Path::new("/Users/test/app.toml")).is_none());
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("behind the symbolic link /repo/files/machines/Air")),
        "{:?}",
        done.notes
    );
    assert!(Files
        .describe(&ctx, &rows[0].entry)
        .contains("files/machines/Air/app.toml"));
}

#[test]
fn apply_writes_nothing_into_a_home_file_that_is_a_link() {
    let sys = mac("[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"new\n");
    sys.add_symlink(Path::new("/Users/test/.zshrc"), b"old\n");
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
        sys.file_text(Path::new("/Users/test/.zshrc")).as_deref(),
        Some("old\n")
    );
}

#[test]
fn the_catalog_leaves_a_linked_layer_out() {
    let sys = linked_machine();
    sys.add_file(Path::new("/repo/files/machines/Air/only-here.toml"), b"x\n");
    let (ctx, _) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    assert!(text.contains("`~/app.toml`"), "{text}");
    assert!(!text.contains("only-here.toml"), "{text}");
}

#[test]
fn hint_scenario() {
    if !child() {
        return;
    }
    let sys = linked_machine();
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn an_unreadable_file_is_not_offered_for_a_move() {
    let out = printed!("hint_scenario");
    assert!(out.contains("Nothing to capture."), "{out}");
    assert!(!out.contains("in sync but"), "{out}");
    assert!(!out.contains("--move"), "{out}");
}

#[test]
fn add_scenario() {
    if !child() {
        return;
    }
    let sys = linked_machine();
    sys.add_file(Path::new("/Users/test/app.toml"), b"edited\n");
    committed(&sys, &["files/home/app.toml"]);
    let (ctx, mut state) = load(&sys);
    let code = heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/app.toml",
        FileOptions::default(),
        Some("shared"),
    )
    .unwrap();
    println!("exit {code}");
    println!(
        "remembered {:?}",
        State::load(&sys, &ctx.state_path)
            .unwrap()
            .get("files/app.toml")
    );
}

#[test]
fn files_add_says_when_the_copy_that_decides_lies_behind_a_link() {
    let out = printed!("add_scenario");
    assert!(
        out.contains(
            "the copy that decides ~/app.toml for this Mac lies behind the symbolic link /repo/files/machines/Air"
        ),
        "{out}"
    );
    assert!(out.contains("remembered None"), "{out}");
}

#[test]
fn remove_scenario() {
    if !child() {
        return;
    }
    let sys = linked_machine();
    sys.add_file(Path::new("/repo/files/profiles/work/app.toml"), b"work\n");
    let (ctx, mut state) = load(&sys);
    let wish = heimr::edit::FileRemoval {
        to: Some("profile:work"),
        yes: true,
        ..Default::default()
    };
    let code = heimr::edit::files_remove_and(&ctx, &mut state, "~/app.toml", wish).unwrap();
    println!("exit {code}");
}

#[test]
fn files_remove_names_a_remaining_copy_behind_a_link() {
    let out = printed!("remove_scenario");
    assert!(
        out.contains(
            "machine:Air still provides ~/app.toml, behind the symbolic link /repo/files/machines/Air"
        ),
        "{out}"
    );
}

#[test]
fn diff_compares_the_copy_that_decides() {
    let sys = mac("[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"everyone\n");
    sys.add_file(Path::new("/repo/files/machines/Air/.zshrc"), b"air\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mine\n");
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
    assert!(
        sys.called("diff -u -L repo -L mac /repo/files/machines/Air/.zshrc /Users/test/.zshrc"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn capture_keeps_a_layer_whose_removal_would_hand_another_mac_a_linked_copy() {
    let sys = mac(
        "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"p\", \"work\"]\n\n[profile.work]\n\n[profile.p]\n",
    );
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_file(Path::new("/repo/files/profiles/work/app.toml"), b"x\n");
    sys.add_dir_link(
        Path::new("/repo/files/profiles/p"),
        Path::new("/elsewhere/p"),
    );
    sys.add_file(Path::new("/repo/files/profiles/p/app.toml"), b"x\n");
    sys.add_file(Path::new("/Users/test/app.toml"), b"mine\n");
    let (ctx, mut state) = load(&sys);
    state.set("files/app.toml", format!("sha256:{}", sha256(b"x\n")));
    let _ = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    );
    assert_eq!(
        sys.file_text(Path::new("/repo/files/profiles/work/app.toml"))
            .as_deref(),
        Some("x\n"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn an_orphan_behind_a_link_stays_in_place() {
    let basic = plist::Value::Dictionary(
        [("name".to_string(), plist::Value::String("Basic".into()))]
            .into_iter()
            .collect(),
    );
    let settings = plist::Value::Dictionary(
        [(
            "Window Settings".to_string(),
            plist::Value::Dictionary([("Basic".to_string(), basic)].into_iter().collect()),
        )]
        .into_iter()
        .collect(),
    );
    let mut own = Vec::new();
    settings.to_writer_xml(&mut own).unwrap();
    let sys = mac("[terminal]\nplist = \"files/terminal.plist\"\n\n[machine.Air.terminal]\nplist = \"linked/terminal.Air.plist\"\n\n[machine.Mini]\n");
    sys.add_file(Path::new("/repo/files/terminal.plist"), &own);
    sys.add_dir_link(Path::new("/repo/linked"), Path::new("/elsewhere/linked"));
    sys.add_file(Path::new("/repo/linked/terminal.Air.plist"), &own);
    sys.set_plist("defaults export com.apple.Terminal -", &settings);
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        None,
        CaptureOptions::default()
            .to(Some("shared"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    assert!(sys.file(Path::new("/repo/files/terminal.plist")).is_some());
    assert!(
        sys.file(Path::new("/repo/linked/terminal.Air.plist"))
            .is_some(),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn layer_folders_never_escape() {
    use heimr::ctx::{safe_name, safe_rel};
    assert_eq!(safe_name(".."), "_");
    assert_eq!(safe_name("a/b"), "a-b");
    assert_eq!(safe_name("Laptop"), "Laptop");
    assert!(safe_rel("files/home") && safe_rel("files/x.plist"));
    assert!(
        !safe_rel("/etc")
            && !safe_rel("../x")
            && !safe_rel("a/../../x")
            && !safe_rel("~/x")
            && !safe_rel("")
    );
}

#[test]
fn capture_through_a_folder_link_in_the_repo_saves_nothing() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"a\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"b\n");
    sys.add_dir(Path::new("/elsewhere/Air"));
    sys.add_dir_link(
        Path::new("/repo/files/machines/Air"),
        Path::new("/elsewhere/Air"),
    );
    let (ctx, mut state) = load(&sys);
    state.set(
        "files/.zshrc",
        format!("sha256:{}", heimr::areas::files::sha256(b"a\n")),
    );
    let before = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    let refused = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("machine:Air")).yes(true),
    );
    let Err(err) = refused else {
        panic!("captured through the link: {:?}", sys.calls());
    };
    assert!(format!("{err:#}").contains("symbolic link"), "{err:#}");
    assert_eq!(
        sys.file_text(Path::new("/repo/heimr.toml")).unwrap(),
        before
    );
    assert!(!sys.called("write /repo/"), "{:?}", sys.calls());
}

#[test]
fn files_remove_refuses_a_repo_copy_behind_a_folder_link() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.config/app.toml"), b"mine\n");
    sys.add_dir_link(
        Path::new("/repo/files/home/.config"),
        Path::new("/elsewhere/config"),
    );
    sys.add_file(Path::new("/Users/test/.config/app.toml"), b"mine\n");
    let (ctx, mut state) = load(&sys);
    let Err(err) = heimr::edit::files_remove(&ctx, &mut state, "~/.config/app.toml", None) else {
        panic!("removed through the link: {:?}", sys.calls());
    };
    assert!(format!("{err:#}").contains("symbolic link"), "{err:#}");
    let Err(err) =
        heimr::edit::files_remove(&ctx, &mut state, "~/.config/app.toml", Some("shared"))
    else {
        panic!("removed through the link: {:?}", sys.calls());
    };
    assert!(format!("{err:#}").contains("symbolic link"), "{err:#}");
    assert!(!sys.called("remove /repo/"), "{:?}", sys.calls());
}

#[test]
fn files_add_under_this_macs_copy_writes_that_copy_and_apply_keeps_the_edit() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[machine.Other]\n");
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"shared v1\n");
    sys.add_file(
        Path::new("/repo/files/machines/TestMac/.zshrc"),
        b"machine v1\n",
    );
    sys.add_file(Path::new("/Users/test/.zshrc"), b"my new edit\n");
    committed(&sys, &["files/machines/TestMac/.zshrc"]);
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(&ctx, &mut state, "~/.zshrc", FileOptions::default(), None).unwrap();
    assert_eq!(
        sys.file_text(Path::new("/repo/files/machines/TestMac/.zshrc"))
            .unwrap(),
        "my new edit\n"
    );
    assert_eq!(
        sys.file_text(Path::new("/repo/files/home/.zshrc")).unwrap(),
        "shared v1\n"
    );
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
        "my new edit\n"
    );
}

#[test]
fn a_file_link_out_of_the_repository_counts_as_a_link() {
    let sys = mac(WORK);
    sys.add_symlink(Path::new("/repo/files/home/.notes"), b"SECRET\n");
    sys.add_link(
        Path::new("/repo/files/home/.notes"),
        Path::new("/Users/test/.ssh/id_ed25519"),
    );
    sys.add_symlink(Path::new("/repo/files/home/.inside"), b"x\n");
    sys.add_link(
        Path::new("/repo/files/home/.inside"),
        Path::new("/repo/files/shared/inside"),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        copies::repo_link(&ctx, "files/home/.notes"),
        Some(PathBuf::from("/repo/files/home/.notes"))
    );
    assert_eq!(copies::repo_link(&ctx, "files/home/.inside"), None);
    assert_eq!(
        copies::copy_in(&ctx, &Layer::Shared, ".notes").link,
        Some(PathBuf::from("/repo/files/home/.notes"))
    );
}
