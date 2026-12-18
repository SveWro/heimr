use crate::support::{load, setup_as};
use heimr::commands;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use std::path::{Path, PathBuf};

fn catalog(name: &str, config: &str) -> String {
    let sys = FakeSystem::new(name);
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.add_file(Path::new("/repo/files/home/.vimrc"), b"set nu\n");
    sys.add_file(Path::new("/repo/dot/home/.zshrc"), b"export A=1\n");
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some(name.into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    heimr::docs::generate(&ctx).unwrap()
}

#[test]
fn the_files_section_is_the_same_on_two_macs() {
    let cfg = "[machine.Air]\n\n[machine.Air.files]\ndir = \"dot/home\"\n\n[machine.Mini]\n";
    let air = catalog("Air", cfg);
    let mini = catalog("Mini", cfg);
    if air != mini {
        let a: Vec<&str> = air.lines().filter(|l| l.contains('~')).collect();
        let m: Vec<&str> = mini.lines().filter(|l| l.contains('~')).collect();
        panic!("the catalog depends on the Mac that writes it:\nAir:  {a:?}\nMini: {m:?}");
    }
}

#[test]
fn a_catalog_path_stays_inside_the_repository() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[settings]\ncatalog = \"../../.zshrc\"\n",
    );
    let (ctx, _) = load(&sys);
    assert!(heimr::docs::docs(&ctx, false).is_err());
    assert!(sys.file(Path::new("/.zshrc")).is_none());
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("catalog")),
        "{problems:?}"
    );
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[settings]\ncatalog = \"/Users/test/.zshrc\"\n",
    );
    let (ctx, _) = load(&sys);
    assert!(heimr::docs::docs(&ctx, false).is_err());
    assert!(sys.file(Path::new("/Users/test/.zshrc")).is_none());
}

#[test]
fn the_catalog_does_not_depend_on_the_generating_mac() {
    let cfg = "[machine.Air.files]\nmode = { \".ssh/config\" = \"600\" }\nearly = [\".ssh/config\"]\n\n[machine.Mini]\n";
    let air = setup_as("Air", cfg);
    air.add_file(Path::new("/repo/files/home/.ssh/config"), b"x");
    let mini = FakeSystem::new("Mini");
    mini.add_file(Path::new("/repo/heimr.toml"), cfg.as_bytes());
    mini.add_file(Path::new("/repo/files/home/.ssh/config"), b"x");
    let (ctx_air, _) = load(&air);
    let ctx_mini = Ctx::load(
        &mini,
        Some(PathBuf::from("/repo")),
        Some("Mini".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    assert_eq!(
        heimr::docs::generate(&ctx_air).unwrap(),
        heimr::docs::generate(&ctx_mini).unwrap()
    );
}

#[test]
fn the_catalog_ignores_how_the_tap_origin_url_is_written() {
    let make = |name: &str, origin: &str| -> String {
        let sys = FakeSystem::new(name);
        sys.add_file(
            Path::new("/repo/heimr.toml"),
            b"[tap]\nname = \"me/mac\"\n\n[packages]\ncasks = [\"me/mac/nova@12\"]\n",
        );
        sys.add_file(
            Path::new("/repo/Casks/nova@12.rb"),
            b"cask \"nova@12\" do\n  version \"12.4\"\n  sha256 :no_check\n  url \"https://example.invalid/nova.zip\"\nend\n",
        );
        sys.set_output(
            "git -C /repo remote get-url origin",
            0,
            format!("{origin}\n"),
        );
        let ctx = Ctx::load(
            &sys,
            Some(PathBuf::from("/repo")),
            Some(name.into()),
            Some(PathBuf::from("/state.json")),
        )
        .unwrap();
        heimr::docs::generate(&ctx).unwrap()
    };
    let air = make("Air", "git@github.com:me/mac.git");
    let mini = make("Mini", "ssh://git@github.com/me/mac.git");
    assert_eq!(air, mini, "the catalog depends on which Mac wrote it");
}

#[test]
fn docs_catalog() {
    let sys = setup_as("TestMac", "[machine.TestMac]\nprofiles = [\"dev\"]\nwallpaper = { source = \"url\", url = \"https://x/y.jpg\", sha256 = \"abcdef0123456789\", title = \"Nebula\" }\n\n[packages]\nformulae = [\"gh\"]\n\n[profile.dev.packages]\ncasks = [\"zed\"]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40.0\n\n[dock]\nleft = [\"/Applications/Zed.app\"]\n\n[menubar]\nhide_extras = [\"TimeMachine\"]\n\n[appearance]\ndark = true\n\n[sudo]\ntouch_id = true\n");
    let (ctx, _state) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    for needle in [
        "| TestMac | dev | 0 | 1 | 1 | 0 | 0 | 0 | Nebula |",
        "### profile:dev",
        "`zed`",
        "### com.apple.dock (shared)",
        "| `tilesize` | float | `40.0` |",
        "## Dock (shared)",
        "Hidden: `TimeMachine`",
        "## Appearance (shared)",
        "Touch ID for sudo: on",
        "| TestMac | url | https://x/y.jpg | Nebula | abcdef012345… |",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in\n{text}");
    }
    assert_eq!(heimr::docs::docs(&ctx, false).unwrap(), 0);
    assert!(sys.file_text(Path::new("/repo/docs/catalog.md")).is_some());
    assert_eq!(heimr::docs::docs(&ctx, true).unwrap(), 0);
}

#[test]
fn the_catalog_lists_settings_for_a_mac_without_a_display() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[profile.build.headless]\nsleep = 0\nupdates = \"download\"\n",
    );
    let (ctx, _state) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    for needle in [
        "## Without a display (profile:build)",
        "| `sleep` | `0` |",
        "| `updates` | `\"download\"` |",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in\n{text}");
    }
}

#[test]
fn a_file_mode_of_one_mac_is_not_shown_as_the_shared_one() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[files]\nmode = { \".vimrc\" = \"644\" }\n\n[machine.Mini.files]\nmode = { \".vimrc\" = \"600\" }\n",
    );
    sys.add_file(Path::new("/repo/files/home/.vimrc"), b"set nu\n");
    let (ctx, _) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    let row = text
        .lines()
        .find(|l| l.contains("~/.vimrc"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(row.contains("| shared"), "{row}");
    assert!(row.contains("644; 600 on machine:Mini"), "{row}");
}

#[test]
fn a_catalog_path_never_lands_in_git_or_behind_a_link() {
    for catalog in [
        ".git/hooks/pre-commit",
        ".GIT/config.md",
        "docs/catalog.txt",
    ] {
        let sys = setup_as(
            "Air",
            &format!("[machine.Air]\n\n[settings]\ncatalog = \"{catalog}\"\n"),
        );
        sys.add_file(Path::new("/repo/.git/hooks/pre-commit"), b"#!/bin/sh\n");
        let (ctx, _) = load(&sys);
        assert!(heimr::docs::docs(&ctx, false).is_err(), "{catalog}");
        assert_eq!(
            sys.file_text(Path::new("/repo/.git/hooks/pre-commit"))
                .as_deref(),
            Some("#!/bin/sh\n")
        );
        let problems = commands::problems(&ctx).unwrap();
        assert!(
            problems.iter().any(|p| p.contains("outside .git")),
            "{catalog}: {problems:?}"
        );
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[settings]\ncatalog = \"lnk/catalog.md\"\n",
    );
    sys.add_dir_link(Path::new("/repo/lnk"), Path::new("/Users/test/.ssh"));
    let (ctx, _) = load(&sys);
    let err = heimr::docs::docs(&ctx, false).unwrap_err();
    assert!(format!("{err:#}").contains("through the link"), "{err:#}");
    assert!(sys.file(Path::new("/Users/test/.ssh/catalog.md")).is_none());
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("through the link")),
        "{problems:?}"
    );
}

#[test]
fn the_catalog_reads_no_file_outside_the_repository() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[terminal]\nplist = \"lnk/com.apple.Terminal.plist\"\n",
    );
    sys.add_file(
        Path::new("/Users/test/Library/Preferences/com.apple.Terminal.plist"),
        b"<plist><dict><key>Window Settings</key><dict><key>Secret Profile</key><dict/></dict></dict></plist>",
    );
    sys.add_dir_link(
        Path::new("/repo/lnk"),
        Path::new("/Users/test/Library/Preferences"),
    );
    let (ctx, _) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    assert!(!text.contains("Secret Profile"), "{text}");
}
