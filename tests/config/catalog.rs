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
fn the_catalog_marks_a_file_with_references() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[files]\nsecrets = [\".npmrc\"]\nearly = [\".npmrc\"]\n",
    );
    sys.add_file(
        Path::new("/repo/files/home/.npmrc"),
        b"x={{secret op://a/b/c}}\n",
    );
    let (ctx, _) = load(&sys);
    let catalog = heimr::docs::generate(&ctx).unwrap();
    assert!(catalog.contains("early, references"), "{catalog}");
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
        "[machine.TestMac]\n\n[profile.build.headless]\nsleep = 0\nupdates = \"download\"\n\n[system]\nfirewall = true\n",
    );
    let (ctx, _state) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    for needle in [
        "## Without a display (profile:build)",
        "| `sleep` | `0` |",
        "| `updates` | `\"download\"` |",
        "## System (shared)",
        "| `firewall` | `true` |",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in\n{text}");
    }
}

#[test]
fn the_catalog_shows_dates_as_heimr_toml_has_them() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.t\"]\noff = 2026-12-24T08:30:00Z\nplain = [1, { a = \"b\" }]\nlist = [{ at = 2026-12-24T08:30:00Z }, 1]\n\n[apps.Ed]\ndomain = \"dev.ed\"\n\n[apps.Ed.values]\ncolors = [\"red\", { at = 2026-12-24T08:30:00Z }, 2026-12-24T08:30:00Z, { base64 = \"AP8Q\" }]\n",
    );
    let (ctx, _state) = load(&sys);
    let text = heimr::docs::generate(&ctx).unwrap();
    for needle in [
        "| `off` | date | `2026-12-24T08:30:00Z` |",
        "| `list` | other | `[{ at = 2026-12-24T08:30:00Z }, 1]` |",
        "| `plain` | other | `[1, { a = \"b\" }]` |",
        "| `colors` | `[\"red\", { at = 2026-12-24T08:30:00Z }, 2026-12-24T08:30:00Z, <3 bytes 00ff10>]` |",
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
fn the_catalog_names_the_macs_that_read_another_shared_folder() {
    let config = "[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.dev]\n\n[machine.Air.files]\ndir = \"dot/home\"\n";
    for name in ["Air", "Mini"] {
        let text = catalog(name, config);
        assert!(
            text.contains("| `~/.zshrc` | shared, read by Air |"),
            "{name}: {text}"
        );
        assert!(text.contains("| `~/.vimrc` | shared |"), "{name}: {text}");
    }
    let outside = catalog(
        "Air",
        "[machine.Air]\n\n[files]\ndir = \"../repo/files/home\"\n",
    );
    assert!(!outside.contains(".vimrc"), "{outside}");
}

#[test]
fn a_folder_that_two_files_dirs_share_is_listed_once() {
    let machines =
        "[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n";
    for (dirs, label) in [
        ("[machine.Air.files]\ndir = \"files/air\"\n", "profile:dev"),
        ("[machine.Air.files]\ndir = \"Files/air\"\n", "profile:dev"),
        (
            "[machine.Air.files]\ndir = \"dot/a\"\n\n[machine.Mini.files]\ndir = \"dot/b\"\n",
            "profile:dev, read by Air, Mini",
        ),
    ] {
        for name in ["Air", "Mini"] {
            let sys = setup_as(name, &format!("{machines}[profile.dev]\n\n{dirs}"));
            let place = if dirs.contains("dot/") {
                "dot"
            } else {
                "files"
            };
            sys.add_file(Path::new(&format!("/repo/{place}/profiles/dev/.c")), b"c\n");
            let (ctx, _) = load(&sys);
            let text = heimr::docs::generate(&ctx).unwrap();
            let rows: Vec<&str> = text.lines().filter(|l| l.contains("~/.c")).collect();
            assert_eq!(rows.len(), 1, "{name} {dirs}: {rows:?}");
            assert!(
                rows[0].starts_with(&format!("| `~/.c` | {label} |")),
                "{name} {dirs}: {rows:?}"
            );
        }
    }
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

#[test]
fn the_catalog_shows_binary_data_by_its_size_at_any_depth() {
    let data = format!("{{ base64 = \"{}\" }}", heimr::values::encode(&[7; 3000]));
    let text = catalog(
        "Air",
        &format!(
            "[machine.Air]\n\n[defaults.\"dev.t\"]\none = {data}\nlist = [1, {data}]\n\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\ndeep = {{ \"a b\" = {data}, n = [\"x\"] }}\n"
        ),
    );
    let row = |key: &str| {
        let start = format!("| `{key}` |");
        text.lines().find(|l| l.starts_with(&start)).unwrap()
    };
    assert!(row("one").contains("`<3000 bytes, sha256 "), "{text}");
    assert!(
        row("list").contains("`[1, <3000 bytes, sha256 "),
        "{}",
        row("list")
    );
    assert!(
        row("deep").contains("`{ \"a b\" = <3000 bytes, sha256 ")
            && row("deep").contains(", n = [\"x\"] }`"),
        "{}",
        row("deep")
    );
    assert!(!text.contains("BwcH"), "{text}");
}

#[test]
fn the_catalog_lists_the_services_of_each_layer() {
    let config = "[machine.Air]\n\n[machine.Air.services]\nagents = [\"com.example.backup\"]\n\n[services]\nbrew = [\"redis\"]\n";
    let text = catalog("Air", config);
    assert!(
        text.contains("## Services (shared)\n\nHomebrew: `redis`\n"),
        "{text}"
    );
    assert!(
        text.contains("## Services (machine:Air)\n\nLaunch agents: `com.example.backup`\n"),
        "{text}"
    );
    assert!(!catalog("Air", "[machine.Air]\n").contains("Services"));
}
