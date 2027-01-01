use crate::support::{child, committed, load, printed, setup_as, text};
use heimr::edit::{self, FileOptions, FileRemoval};
use heimr::fake::FakeSystem;
use heimr::state::State;
use heimr::system::System;
use std::path::{Path, PathBuf};

const FOLDER: &str = "~/.config/nvim";
const CONFIG: &str = "# mine\n[machine.Air]\n\n[machine.Mini]\n";

fn there(name: &str) -> PathBuf {
    Path::new("/Users/test/.config/nvim").join(name)
}

fn copy(name: &str) -> PathBuf {
    Path::new("/repo/files/home/.config/nvim").join(name)
}

fn mac(files: &[(&str, &str)]) -> FakeSystem {
    let sys = setup_as("Air", CONFIG);
    for (name, data) in files {
        sys.add_file(&there(name), data.as_bytes());
    }
    sys
}

fn run(sys: &FakeSystem, path: &str, options: FileOptions, to: Option<&str>) -> (i32, State) {
    let (ctx, mut state) = load(sys);
    let code = edit::files_add(&ctx, &mut state, path, options, to).unwrap();
    (code, state)
}

fn add(sys: &FakeSystem) -> i32 {
    run(sys, FOLDER, FileOptions::default().yes(true), None).0
}

fn refused(sys: &FakeSystem, path: &str, options: FileOptions) -> String {
    let (ctx, mut state) = load(sys);
    let err = edit::files_add(&ctx, &mut state, path, options, None).unwrap_err();
    format!("{err:#}")
}

fn copies(sys: &FakeSystem) -> Vec<String> {
    let found = sys.list_files(Path::new("/repo/files")).unwrap();
    found.iter().map(|p| p.display().to_string()).collect()
}

fn two() -> FakeSystem {
    mac(&[("init.lua", "a\n"), ("lua/Über mich.lua", "b\n")])
}

#[test]
fn files_add_takes_no_file_and_folder_of_the_same_name() {
    let shared = "/repo/files/home/conf";
    for (stored, held, path) in [
        (shared, "conf/a", "~/conf"),
        (shared, "conf/a", "~/conf/a"),
        (shared, "Conf/b/a", "~/Conf/b"),
        ("/repo/files/home/conf/a", "conf", "~/conf"),
    ] {
        for to in ["here", "machine:Mini"] {
            let sys = setup_as("Air", CONFIG);
            sys.add_file(Path::new(stored), b"a\n");
            sys.add_file(&Path::new("/Users/test").join(held), b"b\n");
            let (ctx, mut state) = load(&sys);
            let options = FileOptions::default().yes(true);
            let added = edit::files_add(&ctx, &mut state, path, options, Some(to));
            let why = format!("{:#}", added.expect_err(path));
            let other = stored.trim_start_matches("/repo/");
            assert!(why.contains(other), "{path} {why}");
            assert!(
                why.contains("cannot have a file and a folder at once"),
                "{why}"
            );
            assert_eq!(copies(&sys).len(), 1, "{path}");
        }
    }
    let sys = setup_as("Air", CONFIG);
    sys.add_file(Path::new("/repo/files/machines/Mini/conf"), b"a\n");
    sys.add_file(Path::new("/Users/test/conf/a"), b"b\n");
    let options = FileOptions::default().yes(true);
    assert_eq!(run(&sys, "~/conf", options, Some("here")).0, 0);
    for mini in ["manage = { files = false }", "control = true"] {
        let sys = setup_as("Air", &format!("[machine.Air]\n\n[machine.Mini]\n{mini}\n"));
        sys.add_file(Path::new("/repo/files/machines/Mini/conf"), b"a\n");
        sys.add_file(Path::new("/Users/test/conf/a"), b"b\n");
        assert_eq!(run(&sys, "~/conf", options, Some("shared")).0, 0, "{mini}");
    }
    let sys = mac(&[("a", "a\n"), ("b/c", "c\n")]);
    sys.add_file(&copy("b"), b"b\n");
    let (code, _) = run(&sys, FOLDER, options, Some("here"));
    assert_eq!((code, copies(&sys).len()), (1, 1), "one file in the folder");
}

#[test]
fn files_add_names_a_way_that_takes_the_other_copy_out() {
    let mini = "files/machines/Mini";
    let add = |sys: &FakeSystem, held: &str| {
        let (ctx, mut state) = load(sys);
        let options = FileOptions::default().yes(true);
        let to = Some("machine:Mini");
        edit::files_add(&ctx, &mut state, &format!("~/{held}"), options, to)
    };
    let world = |stored: &str, held: &str| {
        let sys = setup_as("Air", CONFIG);
        committed(&sys, &[stored]);
        sys.add_file(&Path::new("/repo").join(stored), b"a\n");
        sys.add_file(&Path::new("/Users/test").join(held), b"b\n");
        sys
    };
    for (stored, held, path, layer) in [
        (format!("{mini}/conf"), "conf/a", "~/conf", "machine:Mini"),
        (format!("{mini}/Conf/a"), "conf", "~/Conf", "machine:Mini"),
        (format!("{mini}/conf/b/c"), "conf", "~/conf", "machine:Mini"),
        (
            "files/home/con f/b".into(),
            "con f/b/a",
            "~/'con f/b'",
            "shared",
        ),
    ] {
        let sys = world(&stored, held);
        let why = add(&sys, held).expect_err(held).to_string();
        let way = format!("`heimr files remove {path} --to {layer}` removes it");
        assert!(why.contains(&way), "{why}");
        let (ctx, mut state) = load(&sys);
        let path = path.replace('\'', "");
        let removal = FileRemoval {
            to: Some(layer),
            yes: true,
            ..Default::default()
        };
        let removed = edit::files_remove_and(&ctx, &mut state, &path, removal);
        assert_eq!(removed.unwrap(), 0);
        assert_eq!(add(&sys, held).unwrap(), 0, "{held}");
    }
    let sys = world("files/home/conf", "conf/a");
    let link = Path::new("/repo/files/home/conf");
    sys.add_symlink(link, b"a\n");
    sys.add_link(link, Path::new("/elsewhere/conf"));
    let why = add(&sys, "conf/a").expect_err("a link").to_string();
    let way = "move files/home/conf out of the repository by hand first";
    assert!(why.contains(way), "{why}");
}

#[test]
fn every_file_of_a_folder_gets_its_copy() {
    let sys = two();
    sys.add_file_mode(&there("run"), b"#!/bin/sh\n", 0o755);
    sys.add_file_mode(&there("own"), b"x\n", 0o600);
    let (code, state) = run(&sys, FOLDER, FileOptions::default().yes(true), None);
    assert_eq!(code, 0);
    let all = [
        "home/.config/nvim/init.lua",
        "home/.config/nvim/lua/Über mich.lua",
        "home/.config/nvim/own",
        "home/.config/nvim/run",
    ];
    assert_eq!(copies(&sys), all);
    assert_eq!(sys.mode_of(&copy("run")), Some(0o755));
    assert_eq!(
        text(&sys),
        "# mine\n[machine.Air]\n\n[machine.Mini]\n\n[files]\nmode = { \".config/nvim/own\" = \"600\" }\n"
    );
    let (ctx, _) = load(&sys);
    let rows = heimr::commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows.len(), 4);
    for r in rows {
        assert_eq!(
            state.get(&r.entry.key()),
            Some(r.entry.repo_canon()).as_deref()
        );
        assert_eq!(r.entry.repo_canon(), r.entry.mac_canon());
    }
}

#[test]
fn a_folder_is_added_only_after_a_yes() {
    let sys = two();
    assert_eq!(run(&sys, FOLDER, FileOptions::default(), None).0, 2);
    assert!(copies(&sys).is_empty());
    sys.set_answers(&["n"]);
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = FileOptions::default();
    assert_eq!(
        edit::files_add(&ctx, &mut state, FOLDER, options, None).unwrap(),
        2
    );
    assert!(copies(&sys).is_empty());
    sys.set_answers(&["y"]);
    edit::files_add(&ctx, &mut state, FOLDER, options, None).unwrap();
    assert_eq!(copies(&sys).len(), 2);
}

#[test]
fn one_secret_keeps_the_whole_folder_out() {
    let token = format!("t = \"ghp_{}\"\n", "a1B2".repeat(9));
    for (name, data) in [
        ("lua/key.lua", token.as_str()),
        ("id", "-----BEGIN OPENSSH PRIVATE KEY-----\n"),
        ("deep/.netrc", "machine x login y password z\n"),
        (".aws/credentials", "aws_secret_access_key = x\n"),
    ] {
        let sys = two();
        sys.add_file(&there(name), data.as_bytes());
        assert_eq!(add(&sys), 1, "{name}");
        assert!(copies(&sys).is_empty(), "{name}");
        assert_eq!(text(&sys), CONFIG);
        let out = [name.to_string()];
        let options = FileOptions::default().yes(true).exclude(&out);
        assert_eq!(run(&sys, FOLDER, options, None).0, 0, "{name}");
        assert_eq!(copies(&sys).len(), 2, "{name}");
    }
}

#[test]
fn a_file_or_folder_heimr_cannot_read_keeps_the_folder_out() {
    let sys = two();
    sys.set_unreadable(&there("init.lua"));
    assert_eq!(add(&sys), 1);
    let sys = two();
    sys.set_unreadable(&there("lua"));
    assert_eq!(add(&sys), 1);
    assert!(copies(&sys).is_empty());
}

#[test]
fn a_folder_heimr_cannot_open_at_all_gets_no_command() {
    let sys = two();
    sys.set_unreadable(Path::new("/Users/test/.config/nvim"));
    let out = ["lua".to_string()];
    let yes = FileOptions::default().yes(true);
    for options in [yes, yes.exclude(&out)] {
        let said = refused(&sys, FOLDER, options);
        assert!(
            said.contains("cannot read the folder ~/.config/nvim"),
            "{said}"
        );
        assert!(!said.contains("--exclude"), "{said}");
    }
}

#[test]
fn a_copy_heimr_cannot_read_is_not_replaced() {
    let sys = two();
    sys.add_file(&copy("init.lua"), b"other\n");
    sys.set_unreadable(&copy("init.lua"));
    assert_eq!(add(&sys), 1);
    assert_eq!(copies(&sys), ["home/.config/nvim/init.lua"]);
}

#[test]
fn what_belongs_to_others_stays_out() {
    let sys = two();
    for name in [
        ".git/HEAD",
        "node_modules/x/index.js",
        "sub/Cache/data",
        "marked/CACHEDIR.TAG",
        "marked/data",
        "pack/plugin/.git/HEAD",
        "pack/plugin/init.lua",
        "worktree/.git",
        "worktree/a",
        ".DS_Store",
        "._init.lua",
        ".init.lua.heimr-12-0",
        "odd\nname",
    ] {
        sys.add_file(&there(name), b"x");
    }
    sys.add_socket(&there("nvim.sock"));
    sys.add_symlink(&there("link.lua"), b"x");
    assert_eq!(add(&sys), 0);
    assert_eq!(
        copies(&sys),
        [
            "home/.config/nvim/init.lua",
            "home/.config/nvim/lua/Über mich.lua"
        ]
    );
}

#[test]
fn a_folder_above_leaves_out_keys_the_repo_and_the_notes_of_heimr() {
    let sys = two();
    for name in [
        ".config/gh/config.yml",
        ".config/heimr/x",
        ".config/mac-config/heimr.toml",
    ] {
        sys.add_file(&Path::new("/Users/test").join(name), CONFIG.as_bytes());
    }
    let notes = Path::new("/Users/test/.config/state/state.json");
    sys.add_file(notes, b"{}");
    let ctx = heimr::ctx::Ctx::load(
        &sys,
        Some("/Users/test/.config/mac-config".into()),
        Some("Air".into()),
        Some(notes.into()),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let config = Path::new("/Users/test/.config/mac-config/heimr.toml");
    sys.add_dir_link(&there("toml"), config);
    let options = FileOptions::default().yes(true).follow(true);
    edit::files_add(&ctx, &mut state, "~/.config", options, None).unwrap();
    let home = Path::new("/Users/test/.config/mac-config/files/home");
    let found = sys.list_files(home).unwrap();
    let found: Vec<String> = found.iter().map(|p| p.display().to_string()).collect();
    assert_eq!(
        found,
        [".config/nvim/init.lua", ".config/nvim/lua/Über mich.lua"]
    );
}

#[test]
fn some_folders_are_never_taken_whole() {
    let sys = two();
    for name in [
        ".ssh/config",
        ".SSH/known",
        ".gnupg/x",
        ".cache/x/y",
        "Library/Preferences/com.example.app.plist",
        "Library/Containers/x/y",
        "Library/Application Support/heimr/state.json",
        "Library/Application Support/Tool/rc",
        "Library/LaunchAgents/x.plist",
    ] {
        sys.add_file(&Path::new("/Users/test").join(name), b"x\n");
    }
    let yes = FileOptions::default().yes(true);
    for (path, why) in [
        ("~", "the home folder itself"),
        ("~/.", "the home folder itself"),
        ("~/.ssh", "keys and logins"),
        ("~/.SSH/", "keys and logins"),
        ("~/.gnupg", "keys and logins"),
        ("~/.cache/x", "thrown away"),
        ("~/Library", "keep their own data"),
        ("~/library/preferences", "heimr set"),
        ("~/Library/Containers/x", "keep their own data"),
        ("~/Library/Application Support", "one app"),
        ("~/Library/Application Support/heimr", "its own files"),
    ] {
        let said = refused(&sys, path, yes);
        assert!(said.contains(why), "{path}: {said}");
    }
    sys.add_dir_link(
        Path::new("/Users/test/keys"),
        Path::new("/Users/test/.gnupg"),
    );
    let said = refused(&sys, "~/keys", yes.follow(true));
    assert!(said.contains("keys and logins"), "{said}");
    assert!(copies(&sys).is_empty());
    for path in [
        "~/Library/Application Support/Tool",
        "~/Library/LaunchAgents",
        "~/.ssh/config",
    ] {
        assert_eq!(run(&sys, path, yes, None).0, 0, "{path}");
    }
}

#[test]
fn what_heimr_keeps_about_this_mac_is_never_taken() {
    let sys = two();
    let home = Path::new("/Users/test");
    let state = home.join("Library/Application Support/heimr/state-12ab34cd.json");
    let undo = state.with_extension("undo");
    sys.add_file(&state, b"{}\n");
    sys.add_file(&undo.join("00000001.json"), b"{}\n");
    sys.add_file(&home.join(".config/heimr/sub/x"), b"x\n");
    sys.add_dir_link(&home.join("back"), &undo);
    let yes = FileOptions::default().yes(true).follow(true);
    sys.add_dir(&home.join("Library/Application Support/heimr/logs"));
    for path in [
        undo.to_str().unwrap(),
        state.to_str().unwrap(),
        "~/library/APPLICATION support/heimr/logs",
        "~/.config/heimr/sub",
        "~/back",
        "~/back/00000001.json",
    ] {
        let said = refused(&sys, path, yes);
        assert!(said.contains("its own files"), "{path}: {said}");
    }
    assert!(copies(&sys).is_empty());
}

#[test]
fn a_state_kept_elsewhere_stays_out_wherever_it_lies() {
    let sys = two();
    let home = Path::new("/Users/test");
    let state = home.join(".config/state.json");
    for name in ["state.json", "state.undo/00000001.json", "state.trust"] {
        sys.add_file(&home.join(".config").join(name), b"{}\n");
    }
    let go = |path: &str| {
        let ctx = heimr::ctx::Ctx::load(
            &sys,
            Some("/repo".into()),
            Some("Air".into()),
            Some(state.clone()),
        )
        .unwrap();
        let mut state = State::empty(&ctx.state_path);
        let options = FileOptions::default().yes(true);
        edit::files_add(&ctx, &mut state, path, options, None).map_err(|e| format!("{e:#}"))
    };
    assert!(go("~/.config/state.undo")
        .unwrap_err()
        .contains("its own files"));
    assert!(go("~/.config/state.json")
        .unwrap_err()
        .contains("its own files"));
    assert_eq!(go(FOLDER).unwrap(), 0);
    assert_eq!(go("~/.config").unwrap(), 0);
    assert_eq!(
        copies(&sys),
        [
            "home/.config/nvim/init.lua",
            "home/.config/nvim/lua/Über mich.lua"
        ]
    );
}

#[test]
fn a_cache_is_not_taken_by_its_own_name_either() {
    let sys = two();
    let home = Path::new("/Users/test");
    sys.add_file(&home.join("node_modules/x/index.js"), b"x\n");
    sys.add_file(&there("Cache/data"), b"x\n");
    sys.add_file(&home.join("built/CACHEDIR.TAG"), b"x\n");
    sys.add_dir_link(&home.join("link"), &home.join("node_modules"));
    let yes = FileOptions::default().yes(true).follow(true);
    for path in [
        "~/node_modules",
        "~/.config/nvim/Cache",
        "~/built",
        "~/link",
    ] {
        let said = refused(&sys, path, yes);
        assert!(said.contains("thrown away"), "{path}: {said}");
    }
    assert!(copies(&sys).is_empty());
    assert_eq!(run(&sys, "~/node_modules/x", yes, None).0, 0);
}

#[test]
fn exclude_takes_names_paths_and_patterns() {
    let files = [
        ("init.lua", "a"),
        ("lua/init.lua", "b"),
        ("lua/x.log", "c"),
        ("x.log", "d"),
        ("old/a", "e"),
    ];
    for (given, rest) in [
        (vec!["init.lua"], vec!["lua/x.log", "old/a", "x.log"]),
        (
            vec!["./init.lua", "old/"],
            vec!["lua/init.lua", "lua/x.log", "x.log"],
        ),
        (vec!["*.log", "lua/init.lua"], vec!["init.lua", "old/a"]),
        (vec!["lua", "./*.log"], vec!["init.lua", "old/a"]),
        (vec!["lua/", "*.log/"], vec!["init.lua", "old/a"]),
        (vec!["init.lua/"], vec!["lua/x.log", "old/a", "x.log"]),
    ] {
        let sys = mac(&files);
        let given: Vec<String> = given.iter().map(|s| s.to_string()).collect();
        let options = FileOptions::default().yes(true).exclude(&given);
        run(&sys, FOLDER, options, None);
        let want: Vec<String> = rest
            .iter()
            .map(|r| format!("home/.config/nvim/{r}"))
            .collect();
        assert_eq!(copies(&sys), want, "{given:?}");
    }
    let sys = mac(&files);
    for (wrong, why) in [
        ("lazy-lock.json", "nothing in ~/.config/nvim is called"),
        ("/", "no name in the folder"),
        ("", "no name in the folder"),
        ("/Users/test/.config/nvim/old", "no name in the folder"),
    ] {
        let given = [wrong.to_string()];
        let options = FileOptions::default().yes(true).exclude(&given);
        let said = refused(&sys, FOLDER, options);
        assert!(said.contains(why), "{wrong}: {said}");
    }
    let given = ["x".to_string()];
    let options = FileOptions::default().exclude(&given);
    assert!(refused(&sys, "~/.config/nvim/init.lua", options).contains("is no folder"));
    assert!(copies(&sys).is_empty());
}

#[test]
fn flags_for_one_file_do_not_go_with_a_folder() {
    let sys = two();
    let secrets = ["op://a/b/c".to_string()];
    let plain = FileOptions::default();
    for (flag, options) in [
        ("--mode", plain.mode(Some("600"))),
        ("--early", plain.early(true)),
        ("--secret", plain.secrets(&secrets)),
        ("--plain", plain.plain(true)),
    ] {
        let said = refused(&sys, FOLDER, options.yes(true));
        assert!(said.starts_with(flag), "{said}");
    }
    assert!(copies(&sys).is_empty());
}

#[test]
fn copies_that_are_there_stay_as_they_are() {
    let sys = two();
    sys.add_file(&copy("init.lua"), b"other\n");
    sys.add_file(&copy("lua/Über mich.lua"), b"b\n");
    assert_eq!(add(&sys), 0);
    assert_eq!(sys.file_text(&copy("init.lua")).unwrap(), "other\n");
    sys.add_file(&there("new"), b"n\n");
    assert_eq!(add(&sys), 0);
    assert_eq!(sys.file_text(&copy("init.lua")).unwrap(), "other\n");
    assert_eq!(copies(&sys).len(), 3);
}

#[test]
fn a_layer_gets_only_what_differs_from_the_layers_below() {
    let sys = two();
    sys.add_file(&copy("init.lua"), b"other\n");
    sys.add_file(&copy("lua/Über mich.lua"), b"b\n");
    let yes = FileOptions::default().yes(true);
    let (_, state) = run(&sys, FOLDER, yes, Some("here"));
    let own = "machines/Air/.config/nvim/init.lua";
    assert!(
        copies(&sys).contains(&own.to_string()),
        "{:?}",
        copies(&sys)
    );
    assert_eq!(copies(&sys).len(), 3);
    assert!(state.get("files/.config/nvim/init.lua").is_some());
    let (_, state) = run(&sys, FOLDER, yes, Some("machine:Mini"));
    assert_eq!(copies(&sys).len(), 5);
    let before = state.get("files/.config/nvim/lua/Über mich.lua");
    assert_eq!(before, None);
}

#[test]
fn files_with_references_are_left_alone() {
    let sys = two();
    let config = format!("[files]\nsecrets = [\".config/nvim/init.lua\"]\n\n{CONFIG}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.add_file(&copy("init.lua"), b"{{secret op://a/b/c}}\n");
    assert_eq!(add(&sys), 0);
    assert_eq!(
        sys.file_text(&copy("init.lua")).unwrap(),
        "{{secret op://a/b/c}}\n"
    );
    assert_eq!(copies(&sys).len(), 2);
    run(&sys, FOLDER, FileOptions::default().yes(true), Some("here"));
    assert_eq!(copies(&sys).len(), 2, "{:?}", copies(&sys));
}

#[test]
fn a_failed_write_leaves_nothing_behind() {
    let sys = two();
    sys.add_file(&copy("kept"), b"k\n");
    sys.fail_once(&format!("write {}", copy("lua/Über mich.lua").display()));
    let said = refused(&sys, FOLDER, FileOptions::default().yes(true));
    assert!(said.contains("was not added"), "{said}");
    assert_eq!(copies(&sys), ["home/.config/nvim/kept"]);
    assert_eq!(text(&sys), CONFIG);
    let (_, state) = load(&sys);
    assert_eq!(state.get("files/.config/nvim/init.lua"), None);
}

#[test]
fn too_many_bytes_are_refused() {
    let sys = mac(&[]);
    sys.add_file(&there("a"), &vec![b'a'; 30 * 1024 * 1024]);
    sys.add_file(&there("b"), &vec![b'b'; 30 * 1024 * 1024]);
    assert_eq!(add(&sys), 1);
    assert!(copies(&sys).is_empty());
}

#[test]
fn only_what_is_new_counts_toward_the_size() {
    let sys = mac(&[("b", "new\n")]);
    let big = vec![b'a'; 50_000_000];
    sys.add_file(&there("a"), &big);
    sys.add_file(&copy("a"), &big);
    assert_eq!(add(&sys), 0);
    assert_eq!(copies(&sys).len(), 2);
    sys.add_file(&there("a"), &vec![b'c'; 50_000_001]);
    sys.add_file(&there("c"), b"new\n");
    assert_eq!(add(&sys), 0);
    assert_eq!(copies(&sys).len(), 3);
    let yes = FileOptions::default().yes(true);
    assert_eq!(run(&sys, FOLDER, yes, Some("here")).0, 1);
    assert_eq!(copies(&sys).len(), 3);
}

#[test]
fn follow_takes_links_to_files_and_a_linked_folder() {
    let home = Path::new("/Users/test");
    let sys = two();
    sys.add_file(&home.join(".dots/x.lua"), b"x\n");
    sys.add_file(&home.join(".dots/sub/y.lua"), b"y\n");
    sys.add_file(Path::new("/etc/hosts"), b"h\n");
    sys.add_file(&home.join(".ssh/config"), b"h\n");
    sys.add_dir_link(&there("x.lua"), &home.join(".dots/x.lua"));
    sys.add_dir_link(&there("sub"), &home.join(".dots/sub"));
    sys.add_dir_link(&there("hosts"), Path::new("/etc/hosts"));
    sys.add_dir_link(&there("ssh"), &home.join(".ssh/config"));
    sys.add_dir_link(&there("lost"), &home.join(".nothing"));
    let yes = FileOptions::default().yes(true);
    run(&sys, FOLDER, yes.follow(true), None);
    assert_eq!(sys.file_text(&copy("x.lua")).unwrap(), "x\n");
    assert_eq!(copies(&sys).len(), 3, "{:?}", copies(&sys));
    sys.add_dir_link(&home.join(".tool"), &home.join(".dots/sub"));
    let said = refused(&sys, "~/.tool", yes);
    assert!(said.contains("--follow"), "{said}");
    run(&sys, "~/.tool", yes.follow(true), None);
    assert!(copies(&sys).contains(&"home/.tool/y.lua".to_string()));
}

#[test]
fn an_empty_folder_adds_nothing() {
    let sys = mac(&[]);
    sys.add_dir(&there("sub"));
    assert_eq!(add(&sys), 0);
    assert_eq!(text(&sys), CONFIG);
}

#[test]
fn the_preview_names_files_sizes_and_what_stays_out() {
    if child() {
        let sys = two();
        for at in 0..22 {
            sys.add_file(&there(&format!("more/{at:02}")), &[b'x'; 1500]);
        }
        sys.add_file_mode(&there("own"), b"x\n", 0o600);
        sys.add_file(&there(".DS_Store"), b"x\n");
        sys.add_symlink(&there("link.lua"), b"x");
        sys.add_file(&copy("init.lua"), b"other\n");
        sys.add_file(&there("pack/a/.git/HEAD"), b"x");
        sys.add_file(&there(".git/HEAD"), b"x");
        sys.add_dir_link(&there("lost"), Path::new("/Users/test/.nothing"));
        std::process::exit(run(&sys, FOLDER, FileOptions::default(), None).0);
    }
    let text = printed!("the_preview_names_files_sizes_and_what_stays_out");
    for part in [
        "lua/Über mich.lua  2 bytes",
        "more/00               2 kB",
        "and 4 more; --wide shows all of them",
        "left out: .DS_Store (macOS keeps it for itself)",
        "left out: link.lua (a link",
        "left out: .git (Git keeps it for itself)",
        "left out: lost (a link that leads nowhere)",
        "left out: pack/a (a Git repository of its own)",
        "leaves the copies unchanged: init.lua",
        "--yes does what is shown above",
        "heimr files add ~/.config/nvim --yes",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
}

#[test]
fn a_refusal_names_every_file_and_the_command_that_goes_on() {
    if child() {
        let sys = two();
        sys.add_file(&there("id"), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
        sys.add_file(&there("lua/.netrc"), b"x\n");
        std::process::exit(add(&sys));
    }
    let text = printed!("a_refusal_names_every_file_and_the_command_that_goes_on");
    for part in [
        "~/.config/nvim was not added",
        "~/.config/nvim/id ",
        "~/.config/nvim/lua/.netrc holds logins for servers",
        "heimr files add ~/.config/nvim --exclude ./id --exclude lua/.netrc",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
}

#[test]
fn the_command_that_goes_on_takes_names_with_a_dash() {
    if child() {
        let sys = two();
        let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\n";
        sys.add_file(&there("-d/my key"), key);
        sys.add_file(&there("-e"), key);
        let given = ["-*.log".to_string()];
        sys.add_file(&there("-x.log"), b"x\n");
        let options = FileOptions::default().yes(true).exclude(&given);
        std::process::exit(run(&sys, FOLDER, options, None).0);
    }
    let text = printed!("the_command_that_goes_on_takes_names_with_a_dash");
    let part =
        "heimr files add ~/.config/nvim --exclude='-*.log' --exclude='-d/my key' --exclude ./-e";
    assert!(text.contains(part), "{part} is not in\n{text}");
}

const ODD: [(&str, &str); 4] = [
    ("a*.key", "abc.key"),
    ("what?", "whats"),
    ("sub/b\\*", "sub/b\\c"),
    ("sub/[x]", "sub/x"),
];

#[test]
fn the_command_that_goes_on_leaves_out_only_the_named_file() {
    if child() {
        let sys = mac(&ODD.map(|(_, beside)| (beside, "x\n")));
        for (odd, _) in ODD {
            sys.add_file(&there(odd), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
        }
        std::process::exit(add(&sys));
    }
    let text = printed!("the_command_that_goes_on_leaves_out_only_the_named_file");
    let command = text.lines().find(|l| l.contains("--exclude")).unwrap();
    let given: Vec<String> = command
        .split(" --exclude ")
        .skip(1)
        .map(|word| word.trim().trim_matches('\'').to_string())
        .collect();
    assert_eq!(given.len(), 4, "{text}");
    let sys = mac(&ODD.map(|(_, beside)| (beside, "x\n")));
    for (odd, _) in ODD {
        sys.add_file(&there(odd), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
    }
    let options = FileOptions::default().yes(true).exclude(&given);
    assert_eq!(run(&sys, FOLDER, options, None).0, 0, "{given:?}");
    for (odd, beside) in ODD {
        assert!(sys.exists(&copy(beside)), "{beside} {given:?}");
        assert!(!sys.exists(&copy(odd)), "{odd} {given:?}");
    }
}

fn take_out(sys: &FakeSystem, path: &str, wish: FileRemoval) -> i32 {
    let (ctx, mut state) = load(sys);
    edit::files_remove_and(&ctx, &mut state, path, wish).unwrap()
}

fn noted(sys: &FakeSystem) -> bool {
    let id = heimr::model::EntryId::File(".config/nvim/init.lua".into());
    load(sys).1.get(&id.key()).is_some()
}

fn agreed<'a>() -> FileRemoval<'a> {
    FileRemoval {
        yes: true,
        ..Default::default()
    }
}

#[test]
fn a_folder_is_taken_out_with_everything_heimr_noted_about_it() {
    let sys = two();
    sys.add_file_mode(&there("own"), b"x\n", 0o600);
    sys.add_file(Path::new("/Users/test/.config/nvimrc"), b"y\n");
    assert_eq!(add(&sys), 0);
    let beside = run(&sys, "~/.config/nvimrc", FileOptions::default(), None);
    assert_eq!(beside.0, 0);
    assert_eq!(take_out(&sys, FOLDER, FileRemoval::default()), 2);
    assert_eq!(copies(&sys).len(), 4);
    assert!(noted(&sys));
    assert_eq!(take_out(&sys, FOLDER, agreed()), 0);
    assert!(!noted(&sys));
    assert_eq!(copies(&sys), ["home/.config/nvimrc"]);
    assert_eq!(text(&sys), CONFIG);
    assert!(sys.exists(&there("init.lua")) && sys.exists(&there("own")));
    let (ctx, mut state) = load(&sys);
    let again = edit::files_remove_and(&ctx, &mut state, FOLDER, agreed());
    assert!(again.unwrap_err().is::<heimr::ui::NotFound>());
}

#[test]
fn a_no_keeps_the_folder_in_the_repository() {
    let sys = two();
    add(&sys);
    for (answer, left) in [("n", 2), ("y", 0)] {
        sys.set_answers(&[answer]);
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = true;
        edit::files_remove_and(&ctx, &mut state, FOLDER, FileRemoval::default()).unwrap();
        assert_eq!(copies(&sys).len(), left, "{answer}");
    }
}

#[test]
fn one_layer_of_a_folder_goes_and_the_one_below_counts_again() {
    let sys = two();
    add(&sys);
    let own = Path::new("/repo/files/machines/Air/.config/nvim/init.lua");
    sys.add_file(own, b"mine\n");
    let here = FileRemoval {
        to: Some("here"),
        ..agreed()
    };
    assert_eq!(take_out(&sys, FOLDER, here), 0);
    assert!(!sys.exists(own));
    assert_eq!(copies(&sys).len(), 2);
    assert!(noted(&sys));
}

#[test]
fn a_folder_reaches_the_trash_whole_or_not_at_all() {
    let delete = |force| FileRemoval {
        delete: Some(heimr::file_delete::Delete { force }),
        ..agreed()
    };
    let sys = two();
    add(&sys);
    sys.add_file(&there("init.lua"), b"changed\n");
    sys.add_file(&there("untracked"), b"keep\n");
    assert_eq!(take_out(&sys, FOLDER, delete(false)), 2);
    assert_eq!(copies(&sys).len(), 2);
    assert!(!sys.called("/usr/bin/trash"));
    assert_eq!(take_out(&sys, FOLDER, delete(true)), 0);
    assert!(copies(&sys).is_empty());
    assert!(!sys.exists(&there("init.lua")) && !sys.exists(&there("lua/Über mich.lua")));
    assert!(sys.exists(&there("untracked")));
}

#[test]
fn a_linked_copy_keeps_the_folder_in_the_repository() {
    let sys = two();
    add(&sys);
    sys.add_symlink(&copy("away"), b"x\n");
    sys.add_link(&copy("away"), Path::new("/etc/hosts"));
    let (ctx, mut state) = load(&sys);
    let e = edit::files_remove_and(&ctx, &mut state, FOLDER, agreed());
    assert!(format!("{:#}", e.unwrap_err()).contains("removes nothing through it"));
    assert!(sys.exists(&copy("init.lua")));
}

#[test]
fn folder_removal_scenario() {
    if !child() {
        return;
    }
    let sys = two();
    add(&sys);
    sys.add_file(&there("init.lua"), b"changed\n");
    println!("PLAIN");
    take_out(&sys, "~/.config", FileRemoval::default());
    println!("DELETE");
    let delete = FileRemoval {
        delete: Some(Default::default()),
        ..agreed()
    };
    take_out(&sys, FOLDER, delete);
    println!("DONE");
    take_out(&sys, FOLDER, agreed());
}

#[test]
fn the_files_of_a_folder_are_shown_before_they_go() {
    let out = printed!("folder_removal_scenario");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "~/.config/nvim/lua/Über mich.lua",
        "heimr files remove ~/.config --yes",
        "~/.config/nvim/init.lua on this Mac is not the stored copy",
        "heimr files remove ~/.config/nvim --delete --force",
        "Mini keeps the files; they are no longer managed there",
        "Removed 2 files of ~/.config/nvim from the repository.",
    ] {
        assert!(words.contains(part), "{part}: {out}");
    }
    assert!(!words.contains("Über mich.lua on this Mac"), "{out}");
}

const STATUS: &str = "git -C /repo status --porcelain -z --no-renames --untracked-files=all --ignored -- :(literal)files/";

fn trashed(sys: &FakeSystem) -> Vec<String> {
    let calls = sys.calls().into_iter();
    calls
        .filter_map(|c| Some(c.strip_prefix("/usr/bin/trash -s ")?.to_string()))
        .collect()
}

fn edited() -> FakeSystem {
    let sys = two();
    add(&sys);
    sys.add_file(&copy("init.lua"), b"more\n");
    sys.add_file(&copy("new.lua"), b"new\n");
    sys
}

fn in_git(sys: &FakeSystem, layer: &str, listed: &str, held: &[String]) {
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output("git -C /repo rev-parse --show-prefix", 0, "\n");
    sys.set_output(&format!("{STATUS}{layer}"), 0, listed);
    let tree: String = held
        .iter()
        .map(|path| format!("100644 blob aa\t{path}\0"))
        .collect();
    sys.set_output("git -C /repo ls-tree -r -z --full-tree HEAD", 0, tree);
    sys.set_output("git -C /repo cat-file --batch", 0, "aa blob 0\n\n");
    let sums = "aa\n".repeat(held.len());
    let ask = format!(
        "git -C /repo hash-object --no-filters -- {}",
        held.join(" ")
    );
    sys.set_output(&ask, 0, sums);
}

#[test]
fn copies_that_exist_nowhere_else_go_to_the_trash() {
    const AT: &str = "files/home/.config/nvim";
    let both = format!("/repo/{AT}/init.lua /repo/{AT}/new.lua");
    let new = format!("/repo/{AT}/new.lua");
    let held = |names: &[&str]| -> Vec<String> {
        names.iter().map(|name| format!("{AT}/{name}")).collect()
    };
    for (listed, held, gone) in [
        (None, vec![], vec![both.clone()]),
        (Some(format!("?? {AT}/\0")), vec![], vec![both.clone()]),
        (Some(String::new()), vec![], vec![both.clone()]),
        (
            Some(format!("!! {AT}/new.lua\0")),
            held(&["init.lua"]),
            vec![new],
        ),
        (Some(String::new()), held(&["init.lua", "new.lua"]), vec![]),
    ] {
        let sys = edited();
        if let Some(listed) = &listed {
            in_git(&sys, "home", listed, &held);
        }
        assert_eq!(take_out(&sys, FOLDER, agreed()), 0);
        assert!(copies(&sys).is_empty(), "{listed:?}");
        assert_eq!(trashed(&sys), gone, "{listed:?}");
        assert_eq!(sys.read(&there("init.lua")).unwrap().unwrap(), b"a\n");
    }
    let sys = edited();
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    assert_eq!(take_out(&sys, FOLDER, agreed()), 0);
    assert_eq!(trashed(&sys), [both], "git gives no answer");
}

#[test]
fn a_copy_that_changes_during_the_question_goes_to_the_trash() {
    const AT: &str = "files/home/.config/nvim";
    let both = ["init.lua", "new.lua"].map(|name| format!("{AT}/{name}"));
    let sys = edited();
    in_git(&sys, "home", "", &both);
    let ask = format!(
        "git -C /repo hash-object --no-filters -- {}",
        both.join(" ")
    );
    let question = "Stop managing 3 files of ~/.config/nvim? y yes, n no";
    sys.set_output_after(question, &ask, 0, "aa\nbb\n");
    sys.set_output(
        &format!("git -C /repo hash-object -- {}", both[1]),
        0,
        "bb\n",
    );
    sys.set_answers(&["y"]);
    let asked = FileRemoval {
        yes: false,
        ..agreed()
    };
    assert_eq!(take_out(&sys, FOLDER, asked), 0);
    assert_eq!(sys.questions(), [question]);
    assert!(copies(&sys).is_empty());
    assert_eq!(trashed(&sys), [format!("/repo/{}", both[1])]);
}

#[test]
fn copies_of_another_layer_and_with_delete_go_to_the_trash_too() {
    let sys = two();
    let other = "/repo/files/machines/Mini/.config/nvim/mini.lua";
    sys.add_file(Path::new(other), b"mini\n");
    let listed = "?? files/machines/Mini/.config/\0";
    in_git(&sys, "machines/Mini", listed, &[]);
    let mini = FileRemoval {
        to: Some("machine:Mini"),
        ..agreed()
    };
    assert_eq!(take_out(&sys, FOLDER, mini), 0);
    assert_eq!(trashed(&sys), [other]);

    let sys = edited();
    let delete = FileRemoval {
        delete: Some(heimr::file_delete::Delete { force: true }),
        ..agreed()
    };
    assert_eq!(take_out(&sys, FOLDER, delete), 0);
    let all = trashed(&sys).join(" ");
    for path in [there("init.lua"), copy("init.lua"), copy("new.lua")] {
        assert!(all.contains(&path.display().to_string()), "{all}");
    }
    assert!(copies(&sys).is_empty());
}

#[test]
fn copies_the_trash_does_not_take_stay_with_the_rest() {
    let sys = edited();
    let paths = format!(
        "{} {}",
        copy("init.lua").display(),
        copy("new.lua").display()
    );
    sys.set_output(&format!("/usr/bin/trash -s {paths}"), 1, "");
    let (ctx, mut state) = load(&sys);
    let e = edit::files_remove_and(&ctx, &mut state, FOLDER, agreed()).unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.contains("3 files of ~/.config/nvim remain in the repository"),
        "{e}"
    );
    assert_eq!(copies(&sys).len(), 3);
    assert!(noted(&sys));
}

#[test]
fn partly_managed_scenario() {
    if !child() {
        return;
    }
    let config = "[machine.Air]\n\n[machine.Mini]\n\n[machine.Pro]\n\n[machine.Studio]\n";
    let sys = setup_as("Air", config);
    for name in ["a", "b", "c"] {
        sys.add_file(Path::new(&format!("/Users/test/d/{name}")), b"x\n");
        sys.add_file(Path::new(&format!("/repo/files/home/d/{name}")), b"x\n");
    }
    for own in [
        "Mini/d/a",
        "Studio/d/a",
        "Studio/d/b",
        "Studio/d/c",
        "Pro/e",
    ] {
        sys.add_file(Path::new(&format!("/repo/files/machines/{own}")), b"own\n");
    }
    assert_eq!(take_out(&sys, "~/d", agreed()), 0);
}

#[test]
fn a_mac_that_goes_on_managing_some_of_the_files_is_told_apart() {
    let out = printed!("partly_managed_scenario");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "Pro keeps the files; they are no longer managed there once",
        "2 files are no longer managed on Mini once the new heimr.toml arrives; they remain there",
    ] {
        assert!(words.contains(part), "{part}: {out}");
    }
    assert!(!words.contains("Studio"), "{out}");
}

fn here_and_shared(sys: &FakeSystem) -> i32 {
    let yes = FileOptions::default().yes(true);
    assert_eq!(run(sys, FOLDER, yes, Some("here")).0, 0);
    run(sys, FOLDER, yes, Some("shared")).0
}

#[test]
fn a_copy_of_this_mac_does_not_keep_the_folder_out_of_the_shared_layer() {
    let sys = two();
    assert_eq!(here_and_shared(&sys), 0);
    let shared = sys.list_files(Path::new("/repo/files/home")).unwrap();
    assert_eq!(shared.len(), 2);
    let sys = two();
    sys.add_file(&copy("init.lua"), b"a\n");
    let yes = FileOptions::default().yes(true);
    assert_eq!(run(&sys, FOLDER, yes, Some("here")).0, 0);
    let own = sys.list_files(Path::new("/repo/files/machines/Air"));
    assert_eq!(own.unwrap().len(), 1);
}

#[test]
fn a_folder_moved_to_the_shared_layer_takes_its_modes_along() {
    let sys = two();
    sys.add_file_mode(&there("own"), b"x\n", 0o600);
    assert_eq!(here_and_shared(&sys), 0);
    let config = heimr::config::Config::parse(&text(&sys)).unwrap();
    let mini = config.desired_for("Mini").unwrap();
    let mode = mini.files_mode.get(".config/nvim/own");
    assert_eq!(mode.map(String::as_str), Some("600"));
    assert_eq!(mini.files_mode.len(), 1);
}

#[test]
fn a_file_edited_during_the_question_keeps_the_folder_where_it_is() {
    let sys = two();
    add(&sys);
    let question = "Stop managing 2 files of ~/.config/nvim? y yes, n no";
    sys.set_file_after(question, &there("init.lua"), b"edited\n");
    sys.set_answers(&["y"]);
    let wish = FileRemoval {
        delete: Some(Default::default()),
        ..Default::default()
    };
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let code = edit::files_remove_and(&ctx, &mut state, FOLDER, wish).unwrap();
    assert_eq!(sys.questions(), [question]);
    assert_eq!(code, 2);
    assert!(trashed(&sys).is_empty());
    assert_eq!(copies(&sys).len(), 2);
}

#[test]
fn a_folder_linked_into_the_repository_stays_managed() {
    let sys = setup_as("Air", CONFIG);
    sys.add_file(&copy("init.lua"), b"a\n");
    let mac = Path::new("/Users/test/.config/nvim");
    sys.add_dir_link(mac, copy("").as_path());
    assert_eq!(take_out(&sys, FOLDER, agreed()), 2);
    assert_eq!(copies(&sys).len(), 1);
}

#[test]
fn exclude_matches_a_name_in_either_form_of_an_umlaut() {
    for (name, given) in [("Pra\u{308}s", "Pr\u{e4}s"), ("Pr\u{e4}s", "Pra\u{308}s")] {
        for sign in ["", "./"] {
            let sys = mac(&[(name, "a"), ("b", "b")]);
            let given = [format!("{sign}{given}")];
            let options = FileOptions::default().yes(true).exclude(&given);
            assert_eq!(run(&sys, FOLDER, options, None).0, 0);
            assert_eq!(copies(&sys), ["home/.config/nvim/b"]);
        }
    }
}
