use crate::support::{copy_base, dict, load, load_as, printed, s, setup_as, text, TRIO};
use heimr::areas::AreaKind;
use heimr::by_area::named;
use heimr::edit::{self, Setting, Unsetting};
use heimr::fake::FakeSystem;
use heimr::model::{EntryId, Status};
use heimr::{commands, config::Config};
use plist::Value;
use std::path::Path;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nharbor";
const SUM: &str = "9977147900000000000000000000000000000000000000000000000000000000";

fn set(sys: &FakeSystem, words: [&str; 3], to: Option<&str>) -> Result<(), String> {
    let (ctx, mut state) = load(sys);
    let setting = Setting::new(words[0], words[1], words[2]);
    edit::set(&ctx, &mut state, setting, to)
        .map(|code| assert_eq!(code, 0))
        .map_err(|e| format!("{e:#}"))
}

fn unset(sys: &FakeSystem, area: &str, key: &str, to: Option<&str>) -> Result<i32, String> {
    let (ctx, mut state) = load(sys);
    let what = Unsetting {
        domain: area,
        key,
        host: false,
        app: None,
    };
    edit::unset_in(&ctx, &mut state, what, to).map_err(|e| format!("{e:#}"))
}

fn status_of(sys: &FakeSystem, id: &EntryId) -> Option<Status> {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(id.area().name()), None).unwrap();
    rows.iter().find(|r| r.entry.id == *id).map(|r| r.status)
}

fn notes(sys: &FakeSystem) -> String {
    commands::config_notes(&load(sys).0).join("\n")
}

fn plain_mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    sys.set_plist("defaults export com.apple.systemuiserver -", &dict(&[]));
    sys.set_program("osascript", |args| {
        let said = match args.last() {
            Some(&"Europe/Berlin") => r#"[{"known":true}]"#,
            Some(&"europe/berlin") => r#"[{"spelled":"Europe/Berlin"}]"#,
            Some(&"UTC") => r#"[{"same":["GMT"]}]"#,
            _ => r#"[{"same":[]}]"#,
        };
        heimr::system::Output {
            code: 0,
            stdout: said.into(),
            stderr: String::new(),
        }
    });
    sys
}

#[test]
fn an_area_in_place_of_the_domain_means_the_area() {
    let config = "# mine\n[appearance] # colors\naccent = \"red\" # for now\n\n[machine.TestMac]\n";
    let sys = plain_mac(config);
    set(&sys, ["appearance", "dark", "true"], None).unwrap();
    set(&sys, ["Appearance", "accent", "Purple"], None).unwrap();
    assert_eq!(
        text(&sys),
        "# mine\n[appearance] # colors\naccent = \"Purple\" # for now\ndark = true\n\n[machine.TestMac]\n"
    );
    let id = EntryId::Appearance("dark".into());
    assert_eq!(status_of(&sys, &id), Some(Status::Apply));
}

#[test]
fn every_area_name_is_known_in_any_spelling() {
    for area in AreaKind::ALL {
        assert!(named(area.name()).is_some(), "{area}");
        assert!(named(&area.name().to_uppercase()).is_some(), "{area}");
    }
    assert!(named("manage").is_some());
    for domain in ["com.apple.dock", "NSGlobalDomain", "appearances", ""] {
        assert!(named(domain).is_none(), "{domain}");
    }
}

#[test]
fn an_area_refuses_what_check_would_refuse_and_names_what_it_takes() {
    let config = "[machine.TestMac]\n";
    let sys = plain_mac(config);
    for (words, needle) in [
        (["appearance", "dark", "maybe"], "takes true or false"),
        (["appearance", "dark", "1"], "takes true or false"),
        (
            ["appearance", "drak", "true"],
            "it takes dark, auto_switch, accent",
        ),
        (
            ["appearance", "accent", "teal"],
            "multicolor, graphite, red",
        ),
        (
            ["appearance", "scrollbars", "always"],
            "WhenScrolling, Automatic, Always",
        ),
        (["appearance", "icon_theme", ""], "the name of a style"),
        (["appearance", "icon_tint", "a\u{7}"], "the name of a tint"),
        (
            ["headless", "sleep", "-1"],
            "minutes from 0 (never) to 1440",
        ),
        (
            ["headless", "sleep", "1441"],
            "minutes from 0 (never) to 1440",
        ),
        (
            ["headless", "sleep", "never"],
            "minutes from 0 (never) to 1440",
        ),
        (
            ["headless", "updates", "on"],
            "install, download, notify or off",
        ),
        (
            ["headless", "auto_login", "true"],
            "short name of an account",
        ),
        (["headless", "auto_login", "-x"], "short name of an account"),
        (["sudo", "touch_id", "maybe"], "takes true or false"),
        (["system", "firewall", "maybe"], "takes true or false"),
        (["system", "battery_sleep", "1441"], "to 1440"),
        (["system", "low_power", "on"], "never, always, battery"),
        (["system", "local_hostname", "a b"], "letters, digits"),
        (["system", "shell", "zsh"], "the path of a shell"),
        (["system", "timezone", "auto"], "System Settings"),
        (["system", "timezone", "Europe/Belin"], "not a time zone"),
        (["system", "timezone", "UTC"], "called GMT"),
        (["system", "timezone", "europe/berlin"], "\"Europe/Berlin\""),
        (["system", "hostname", "x"], "it takes computer_name"),
        (
            ["system", "computer_name", "Other"],
            "`heimr machine rename TestMac Other`",
        ),
        (["sudo", "touchid", "true"], "it takes touch_id"),
        (
            ["manage", "docks", "true"],
            "it takes files, sudo, packages",
        ),
        (["manage", "dock", "maybe"], "takes true or false"),
        (["menubar", "TimeMachine", "true"], "takes show or hide"),
        (["menubar", "../x", "show"], "not the name of a menu extra"),
        (["menubar", "-VPN", "hide"], "not the name of a menu extra"),
        (["menubar", "show", "VPN"], "`heimr set menubar VPN show`"),
        (
            ["wallpaper", "picture", "x"],
            "it takes file, url, system, path",
        ),
        (["dock", "autohide", "true"], "domain com.apple.dock"),
        (["packages", "formulae", "jq"], "`heimr add`"),
        (["files", "dir", "x"], "`heimr files add`"),
        (["terminal", "plist", "x"], "`heimr capture terminal`"),
        (["apps", "x", "y"], "--app Stats"),
        (["defaults", "x", "y"], "com.apple.finder"),
    ] {
        let why = set(&sys, words, None).expect_err(&words.join(" "));
        assert!(why.contains(needle), "{words:?}: {why}");
        assert_eq!(text(&sys), config, "{words:?}");
    }
}

#[test]
fn an_area_takes_neither_a_type_nor_a_host() {
    let sys = plain_mac("[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    let dark = Setting::new("appearance", "dark", "true");
    let sum = Some(SUM);
    for (setting, flag) in [
        (dark.host(true), "--host"),
        (dark.ty(Some("string")), "--type"),
        (dark.sha256(sum), "--sha256"),
        (Setting::new("dev.t", "k", "1").sha256(sum), "--sha256"),
        (
            Setting::new("wallpaper", "file", "x").sha256(sum),
            "--sha256",
        ),
    ] {
        let e = edit::set(&ctx, &mut state, setting, None).unwrap_err();
        assert!(format!("{e:#}").contains(flag), "{e:#}");
    }
    let what = Unsetting {
        domain: "appearance",
        key: "dark",
        host: true,
        app: None,
    };
    let e = edit::unset(&ctx, &mut state, what).unwrap_err();
    assert!(format!("{e:#}").contains("--host"), "{e:#}");
    assert_eq!(text(&sys), "[machine.TestMac]\n");
}

#[test]
fn an_app_with_the_name_of_an_area_is_still_an_app() {
    let config = "[apps.Files]\ndomain = \"com.example.files\"\n";
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export com.example.files -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    let setting = Setting::new("Files", "k", "true").app(Some("Files"));
    edit::set(&ctx, &mut state, setting, None).unwrap();
    assert!(text(&sys).contains("[apps.Files.values]\nk = true"));
    let what = Unsetting {
        domain: "Files",
        key: "k",
        host: false,
        app: Some("Files"),
    };
    assert_eq!(edit::unset(&ctx, &mut state, what).unwrap(), 0);
}

#[test]
fn words_for_on_and_off_become_what_the_setting_needs() {
    let sys = plain_mac("[machine.TestMac]\n");
    for words in [
        ["headless", "updates", "off"],
        ["headless", "wake_on_network", "on"],
        ["headless", "auto_login", "no"],
        ["headless", "sleep", "0"],
        ["sudo", "touch_id", "yes"],
        ["system", "firewall", "on"],
        ["system", "low_power", "never"],
        ["system", "local_hostname", "7"],
        ["manage", "dock", "off"],
    ] {
        set(&sys, words, Some("here")).unwrap();
    }
    let config = Config::parse(&text(&sys)).unwrap();
    let d = config.desired_for("TestMac").unwrap();
    assert_eq!(d.headless["updates"].as_str(), Some("off"));
    assert_eq!(d.headless["wake_on_network"].as_bool(), Some(true));
    assert_eq!(d.headless["auto_login"].as_bool(), Some(false));
    assert_eq!(d.headless["sleep"].as_integer(), Some(0));
    assert!(d.sudo_touch_id);
    assert_eq!(d.system["firewall"].as_bool(), Some(true));
    assert_eq!(d.system["low_power"].as_str(), Some("never"));
    assert_eq!(d.system["local_hostname"].as_str(), Some("7"));
    assert!(!d.manage["dock"]);
}

#[test]
fn a_key_that_reads_as_an_option_is_printed_behind_the_options() {
    let sys = plain_mac("[machine.TestMac.defaults.menubar]\n\"--to=shared\" = true\n");
    let shown = notes(&sys);
    let wanted = "`heimr unset menubar --to machine:TestMac -- --to=shared` takes it out";
    assert!(shown.contains(wanted), "{shown}");
}

#[test]
fn the_line_an_earlier_call_left_is_found_and_taken_out() {
    let config = "[defaults.appearance]\ndark = true\naccent = \"red\"\n\n[machine.TestMac.defaults.Dock]\nautohide = true\n\n[defaults_reset]\nmenubar = [\"VPN\"]\n";
    let sys = plain_mac(config);
    let shown = notes(&sys);
    for needle in [
        "shared: [defaults] has accent, dark under appearance",
        "`heimr unset appearance accent --to shared` takes the first out",
        "machine:TestMac: [defaults] has autohide under Dock",
        "`heimr unset dock autohide --to machine:TestMac` takes it out",
        "[defaults_reset] has VPN under menubar",
    ] {
        assert!(shown.contains(needle), "{needle}\n{shown}");
    }
    set(&sys, ["appearance", "dark", "true"], None).unwrap();
    assert_eq!(unset(&sys, "appearance", "accent", None), Ok(0));
    assert_eq!(unset(&sys, "dock", "autohide", Some("here")), Ok(0));
    assert_eq!(unset(&sys, "menubar", "VPN", None), Ok(0));
    assert_eq!(
        text(&sys).trim(),
        "[machine.TestMac]\n\n[appearance]\ndark = true"
    );
    assert!(!notes(&sys).contains("name of an area"));
    let why = unset(&sys, "dock", "autohide", None).unwrap_err();
    assert!(why.contains("com.apple.dock"), "{why}");
}

#[test]
fn a_domain_with_another_name_gives_no_note() {
    let sys = plain_mac("[defaults.loginwindow]\nk = 1\n\n[defaults.\"com.apple.dock\"]\nk = 1\n");
    assert!(!notes(&sys).contains("name of an area"), "{}", notes(&sys));
}

#[test]
fn reset_does_not_take_an_area() {
    let sys = plain_mac("[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    let e = edit::reset(&ctx, &mut state, "appearance", "dark", None).unwrap_err();
    assert!(
        format!("{e:#}").contains("`heimr unset appearance dark`"),
        "{e:#}"
    );
    assert_eq!(text(&sys), "[machine.TestMac]\n");
}

#[test]
fn a_menu_extra_moves_between_the_two_lists() {
    let config = "[menubar]\nhide_extras = [\n  # not here\n  \"VPN\",\n  \"TimeMachine\",\n]\nshow_extras = [\"-TimeMachine\"]\n";
    let sys = plain_mac(config);
    set(&sys, ["menubar", "TimeMachine", "show"], None).unwrap();
    assert_eq!(
        text(&sys),
        "[menubar]\nhide_extras = [\n  # not here\n  \"VPN\",\n]\nshow_extras = [\"TimeMachine\"]\n"
    );
    set(&sys, ["menubar", "TimeMachine", "show"], None).unwrap();
    assert_eq!(text(&sys).matches("TimeMachine").count(), 1);
    set(&sys, ["menubar", "TimeMachine", "hide"], None).unwrap();
    let d = Config::parse(&text(&sys))
        .unwrap()
        .desired_for("TestMac")
        .unwrap();
    assert_eq!(d.hide_extras, ["VPN", "TimeMachine"]);
    assert!(d.show_extras.is_empty());
    assert_eq!(unset(&sys, "menubar", "TimeMachine", None), Ok(0));
    assert_eq!(unset(&sys, "menubar", "VPN", None), Ok(0));
    assert!(!text(&sys).contains("VPN"), "{}", text(&sys));
    assert_eq!(unset(&sys, "menubar", "VPN", None), Ok(4));
}

#[test]
fn a_picture_goes_into_the_repository() {
    let sys = plain_mac("[machine.TestMac]\n");
    sys.add_file(Path::new("/Users/test/Pictures/harbor.png"), PNG);
    set(
        &sys,
        ["wallpaper", "file", "~/Pictures/harbor.png"],
        Some("here"),
    )
    .unwrap();
    assert_eq!(
        text(&sys),
        "[machine.TestMac]\nwallpaper = { source = \"file\", path = \"files/wallpaper/harbor.png\" }\n"
    );
    let copy = Path::new("/repo/files/wallpaper/harbor.png");
    assert_eq!(sys.file(copy).as_deref(), Some(PNG));
    sys.add_file(
        Path::new("/Users/test/Desktop/harbor.png"),
        b"\x89PNG\r\n\x1a\nother",
    );
    set(&sys, ["wallpaper", "file", "~/Desktop/harbor.png"], None).unwrap();
    assert_eq!(sys.file(copy).as_deref(), Some(PNG));
    let stored = load(&sys).0.desired.wallpaper.unwrap().path.unwrap();
    assert_ne!(stored, "files/wallpaper/harbor.png");
    let other = sys.file(&Path::new("/repo").join(&stored));
    assert_eq!(other.as_deref(), Some(&b"\x89PNG\r\n\x1a\nother"[..]));
    sys.add_file(Path::new("/repo/art/sea.png"), PNG);
    set(&sys, ["wallpaper", "file", "art/sea.png"], None).unwrap();
    set(&sys, ["wallpaper", "file", "/repo/art/sea.png"], None).unwrap();
    assert!(
        text(&sys).contains("path = \"art/sea.png\""),
        "{}",
        text(&sys)
    );
    assert!(sys.file(copy).is_some());
    assert_eq!(unset(&sys, "wallpaper", "url", None), Ok(4));
    assert_eq!(unset(&sys, "wallpaper", "", None), Ok(0));
    assert_eq!(text(&sys), "[machine.TestMac]\n");
}

#[test]
fn a_picture_heimr_cannot_keep_is_refused() {
    let config = "[settings]\nwallpaper_max_repo_size = 20\n";
    let sys = plain_mac(config);
    sys.add_file(
        Path::new("/Users/test/large.png"),
        &[PNG, &[0; 40]].concat(),
    );
    sys.add_file(Path::new("/Users/test/notes.png"), b"text");
    sys.add_file(Path::new("/Users/test/ok.png"), PNG);
    for (given, needle) in [
        ("~/large.png", "larger than the 20 bytes"),
        ("~/notes.png", "not a kind of picture"),
        ("~/missing.png", "does not exist"),
        ("", "is not the name or address"),
        ("~/a\nb.png", "is not the name or address"),
        (
            "/System/Library/Desktop Pictures/Sky.heic",
            "heimr set wallpaper system",
        ),
    ] {
        let why = set(&sys, ["wallpaper", "file", given], None).unwrap_err();
        assert!(why.contains(needle), "{given}: {why}");
        assert_eq!(text(&sys), config);
    }
    sys.add_dir_link(Path::new("/repo/files"), Path::new("/Users/test/elsewhere"));
    let why = set(&sys, ["wallpaper", "file", "~/ok.png"], None).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    assert_eq!(text(&sys), config);
    assert!(sys
        .file(Path::new("/Users/test/elsewhere/wallpaper/ok.png"))
        .is_none());
}

#[test]
fn a_picture_from_macos_the_web_or_this_mac_is_only_named() {
    let sys = plain_mac("[machine.TestMac]\n");
    set(
        &sys,
        ["wallpaper", "system", "Solid Colors/Black.png"],
        None,
    )
    .unwrap();
    assert!(
        text(&sys).contains("path = \"/System/Library/Desktop Pictures/Solid Colors/Black.png\"")
    );
    set(&sys, ["wallpaper", "path", "/Users/test/a b.png"], None).unwrap();
    assert!(text(&sys).contains("{ source = \"path\", path = \"~/a b.png\" }"));
    let url = "https://example.com/sea.jpg";
    let web = |url: &str, sum: Option<&str>| {
        let (ctx, mut state) = load(&sys);
        let setting = Setting::new("wallpaper", "url", url).sha256(sum);
        edit::set(&ctx, &mut state, setting, None).map_err(|e| format!("{e:#}"))
    };
    web(url, Some(&SUM.to_uppercase())).unwrap();
    let line = format!("wallpaper = {{ source = \"url\", url = \"{url}\", sha256 = \"{SUM}\" }}");
    assert!(text(&sys).contains(&line), "{}", text(&sys));
    let before = text(&sys);
    for (url, sum, needle) in [
        (url, None, "needs --sha256"),
        (url, Some("12"), "64 hexadecimal digits"),
        ("http://example.com/sea.jpg", Some(SUM), "https"),
        (
            "https://example.com/sea.html",
            Some(SUM),
            "not an image file",
        ),
        ("https://example.com/\"sea.jpg", Some(SUM), "quotes"),
    ] {
        let why = web(url, sum).unwrap_err();
        assert!(why.contains(needle), "{url}: {why}");
    }
    let why = set(&sys, ["wallpaper", "system", "../../x.png"], None).unwrap_err();
    assert!(why.contains("is not in /System/Library"), "{why}");
    assert_eq!(text(&sys), before);
}

fn layers_scenario() -> FakeSystem {
    let config = format!("{TRIO}\n[machine.Air.appearance]\ndark = false\n");
    let sys = setup_as("Air", &config);
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    sys
}

#[test]
fn an_area_goes_to_the_layer_that_decides_or_the_one_named() {
    let sys = layers_scenario();
    set(&sys, ["appearance", "dark", "true"], None).unwrap();
    assert!(text(&sys).contains("[machine.Air.appearance]\ndark = true"));
    set(&sys, ["appearance", "dark", "false"], Some("profile:dev")).unwrap();
    set(&sys, ["appearance", "accent", "blue"], Some("machine:Mini")).unwrap();
    let config = Config::parse(&text(&sys)).unwrap();
    let dark = |m: &str| {
        config
            .desired_for(m)
            .unwrap()
            .appearance
            .get("dark")
            .cloned()
    };
    assert_eq!(dark("Air"), Some(toml::Value::Boolean(true)));
    assert_eq!(dark("Mini"), Some(toml::Value::Boolean(false)));
    assert_eq!(dark("Pro"), None);
    assert_eq!(unset(&sys, "appearance", "accent", None), Ok(4));
    assert_eq!(
        unset(&sys, "appearance", "accent", Some("machine:Mini")),
        Ok(0)
    );
    assert_eq!(unset(&sys, "appearance", "dark", None), Ok(0));
    assert!(!text(&sys).contains("dark"), "{}", text(&sys));
}

#[test]
fn hidden_child() {
    if !crate::support::child() {
        return;
    }
    let sys = layers_scenario();
    set(&sys, ["appearance", "dark", "true"], Some("shared")).unwrap();
    set(&sys, ["appearance", "accent", "red"], Some("machine:Mini")).unwrap();
    assert_eq!(unset(&sys, "appearance", "accent", None), Ok(4));
    assert_eq!(unset(&sys, "appearance", "dark", Some("here")), Ok(0));
}

#[test]
fn the_notes_name_who_decides_and_where_else_it_is() {
    let out = printed!("hidden_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "machine:Air decides appearance dark for this Mac, so nothing changes here",
        "this Mac does not use machine:Mini",
        "it is set in machine:Mini",
        "heimr unset appearance accent --to machine:Mini",
        "shared still sets it for this Mac (true)",
        "Removed appearance dark from machine:Air.",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn root_child() {
    if !crate::support::child() {
        return;
    }
    let sys = plain_mac("[machine.TestMac]\n");
    sys.set_output("pmset -g custom", 0, "AC Power:\n sleep 10\n");
    set(&sys, ["sudo", "touch_id", "true"], None).unwrap();
    set(&sys, ["headless", "sleep", "0"], None).unwrap();
    set(&sys, ["sudo", "touch_id", "false"], None).unwrap();
    let id = EntryId::Headless("sleep".into());
    assert_eq!(status_of(&sys, &id), Some(Status::Apply));
    assert!(!sys.called("/usr/bin/sudo"), "{:?}", sys.calls());
}

#[test]
fn an_area_that_needs_root_is_only_written_down() {
    let out = printed!("root_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "heimr apply sudo",
        "heimr apply headless",
        "in a terminal writes it to this Mac, with administrator rights",
        "the Mac has 10",
        "heimr sudo off turns it off",
        "this Mac does not have it yet",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
    assert!(!flat.contains("absent"), "{out}");
}

#[test]
fn an_area_from_the_base_is_overridden_and_never_removed_there() {
    let sys = plain_mac("[machine.TestMac]\n");
    copy_base(
        &sys,
        "[appearance]\ndark = true\n\n[menubar]\nhide_extras = [\"VPN\"]\n",
    );
    let base = sys.file_text(Path::new("/repo/base.toml"));
    set(&sys, ["appearance", "dark", "false"], None).unwrap();
    set(&sys, ["menubar", "VPN", "show"], None).unwrap();
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.desired.appearance["dark"].as_bool(), Some(false));
    assert_eq!(ctx.desired.show_extras, ["VPN"]);
    assert!(ctx.desired.hide_extras.is_empty());
    assert!(text(&sys).contains("[appearance]\ndark = false"));
    assert_eq!(sys.file_text(Path::new("/repo/base.toml")), base);
}

#[test]
fn base_child() {
    if !crate::support::child() {
        return;
    }
    let sys = plain_mac("[machine.TestMac]\n");
    copy_base(
        &sys,
        "[appearance]\ndark = true\n\n[menubar]\nhide_extras = [\"VPN\"]\n",
    );
    assert_eq!(unset(&sys, "appearance", "dark", None), Ok(4));
    assert_eq!(unset(&sys, "menubar", "VPN", None), Ok(4));
}

#[test]
fn what_comes_from_the_base_is_said_when_it_cannot_be_unset() {
    let out = printed!("base_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "base.toml is a copy of another repository",
        "`heimr set appearance dark <value>` gives it another value here",
        "`heimr set menubar VPN show` or `hide` decides it here",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn a_setting_that_is_taken_out_and_comes_back_counts_as_new() {
    let sys = plain_mac("[appearance]\ndark = true\n");
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[
            ("AppleInterfaceStyle", s("Dark")),
            ("x", Value::Boolean(true)),
        ]),
    );
    set(&sys, ["appearance", "dark", "true"], None).unwrap();
    let id = EntryId::Appearance("dark".into());
    assert_eq!(status_of(&sys, &id), Some(Status::InSync));
    assert_eq!(unset(&sys, "appearance", "dark", None), Ok(0));
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[appearance]\ndark = false\n",
    );
    assert_eq!(status_of(&sys, &id), Some(Status::New));
}

#[test]
fn a_mac_that_only_controls_writes_and_reads_nothing_here() {
    let sys = plain_mac("[machine.TestMac]\ncontrol = true\n\n[machine.Mini]\n");
    let (ctx, mut state) = load_as(&sys, "TestMac");
    let setting = Setting::new("appearance", "dark", "true");
    edit::set(&ctx, &mut state, setting, None).unwrap();
    assert!(text(&sys).contains("[appearance]\ndark = true"));
    assert!(!sys.called("defaults"), "{:?}", sys.calls());
}

#[test]
fn the_names_of_a_mac_go_only_into_its_own_section() {
    let config = "[system]\nfirewall = true\n\n[machine.TestMac]\n\n[profile.desk]\n";
    let sys = plain_mac(config);
    for (key, value) in [("computer_name", "TestMac"), ("local_hostname", "test-mac")] {
        for layer in ["shared", "profile:desk"] {
            let why = set(&sys, ["system", key, value], Some(layer)).unwrap_err();
            assert!(why.contains("a name of its own"), "{layer}: {why}");
        }
        assert_eq!(text(&sys), config);
    }
    set(&sys, ["system", "computer_name", "TestMac"], None).unwrap();
    set(&sys, ["system", "local_hostname", "test-mac"], None).unwrap();
    set(&sys, ["system", "firewall", "false"], None).unwrap();
    let after = text(&sys);
    assert!(after.contains("[system]\nfirewall = false\n"), "{after}");
    let own =
        "[machine.TestMac.system]\ncomputer_name = \"TestMac\"\nlocal_hostname = \"test-mac\"\n";
    assert!(after.contains(own), "{after}");
    assert_eq!(unset(&sys, "system", "computer_name", None), Ok(0));
    assert_eq!(unset(&sys, "system", "local_hostname", None), Ok(0));
    assert!(!text(&sys).contains("test-mac"), "{}", text(&sys));
}

#[test]
fn a_computer_name_for_another_mac_is_the_name_of_its_section() {
    let config = "[machine.TestMac]\n\n[machine.Air]\n";
    let sys = plain_mac(config);
    let why = set(
        &sys,
        ["system", "computer_name", "TestMac"],
        Some("machine:Air"),
    );
    assert!(why
        .unwrap_err()
        .contains("`heimr machine rename Air TestMac`"));
    set(
        &sys,
        ["system", "computer_name", "Air"],
        Some("machine:Air"),
    )
    .unwrap();
    assert!(
        text(&sys).contains("computer_name = \"Air\""),
        "{}",
        text(&sys)
    );
}

const TAKEN_OUT: &str = "[machine.TestMac.menubar]\nshow_extras = [\"-VPN\"]\n\n[machine.Other.menubar]\nhide_extras = [\"-TimeMachine\"]\n";

#[test]
fn taken_out_above_child() {
    if !crate::support::child() {
        return;
    }
    let sys = plain_mac(TAKEN_OUT);
    set(&sys, ["menubar", "VPN", "show"], Some("shared")).unwrap();
    println!("== hidden");
    set(&sys, ["menubar", "VPN", "hide"], Some("shared")).unwrap();
    println!("== elsewhere");
    assert_eq!(unset(&sys, "menubar", "TimeMachine", None), Ok(4));
}

#[test]
fn a_layer_that_takes_a_menu_extra_out_is_named() {
    let out = printed!("taken_out_above_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let above = "machine:TestMac decides menubar VPN for this Mac, so nothing changes here";
    let (show, rest) = flat.split_once("== hidden").unwrap();
    let (hide, elsewhere) = rest.split_once("== elsewhere").unwrap();
    assert!(show.contains(above), "{out}");
    assert!(!hide.contains(above), "{out}");
    assert!(elsewhere.contains("it is set in machine:Other"), "{out}");
}

#[test]
fn from_a_folder_child() {
    if !crate::support::child() {
        return;
    }
    std::env::set_current_dir("/System/Library/Desktop Pictures/Solid Colors").unwrap();
    let sys = plain_mac("[machine.TestMac]\n");
    println!(
        "{}",
        set(&sys, ["wallpaper", "file", "Black.png"], None).unwrap_err()
    );
}

#[test]
fn a_picture_of_macos_is_named_by_its_full_path() {
    let out = printed!("from_a_folder_child");
    let command =
        "heimr set wallpaper system '/System/Library/Desktop Pictures/Solid Colors/Black.png'";
    assert!(out.contains(command), "{out}");
}

#[test]
fn a_menu_extra_a_mac_takes_out_is_set_on_that_mac_alone() {
    let shared = "[menubar]\nshow_extras = [\"VPN\"]\n\n[machine.Other]\n\n";
    let sys = plain_mac(&format!(
        "{shared}[machine.TestMac.menubar]\nshow_extras = [\"-TimeMachine\"]\n"
    ));
    set(&sys, ["menubar", "TimeMachine", "show"], None).unwrap();
    assert_eq!(
        text(&sys),
        format!("{shared}[machine.TestMac.menubar]\nshow_extras = [\"TimeMachine\"]\n")
    );
    let sys = plain_mac(&format!(
        "{shared}[machine.TestMac.menubar]\nshow_extras = [\"-VPN\"]\n"
    ));
    set(&sys, ["menubar", "VPN", "hide"], None).unwrap();
    let now = text(&sys);
    assert!(now.starts_with(shared), "{now}");
    assert!(now.contains("hide_extras = [\"VPN\"]"), "{now}");
}
