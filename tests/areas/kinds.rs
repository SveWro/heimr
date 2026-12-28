use heimr::agent::{self, Policy};
use heimr::areas::packages::PackageKind;
use heimr::areas::{self, AreaKind};
use heimr::config::Config;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::{DockSide, EntryId};
use heimr::remote::{mode_areas, Mode};
use heimr::search::AddOptions;
use heimr::state::State;

#[test]
fn every_area_has_its_kind_in_the_order_heimr_works_through() {
    let kinds: Vec<AreaKind> = areas::all().iter().map(|a| a.kind()).collect();
    assert_eq!(kinds, AreaKind::ALL.to_vec());
    for k in AreaKind::ALL {
        assert_eq!(AreaKind::parse(k.name()), Some(k));
        assert_eq!(k.to_string(), k.name());
    }
    assert_eq!(AreaKind::parse("Files"), None);
    assert_eq!(AreaKind::parse("default"), None);
    assert_eq!(format!("{:<9}|", AreaKind::Dock), "dock     |");
}

#[test]
fn only_settings_run_without_a_person_and_sudo_never_from_afar() {
    let names = |m: Mode| areas::names(&mode_areas(m));
    assert_eq!(names(Mode::Off), "");
    assert_eq!(names(Mode::Read), "");
    assert_eq!(
        names(Mode::Settings),
        "defaults, apps, appearance, menubar, dock, wallpaper"
    );
    assert_eq!(
        names(Mode::Manage),
        "files, packages, services, default_apps, defaults, apps, appearance, menubar, terminal, dock, wallpaper"
    );
    let err = agent::validate_allow(&["terminal".into()]).unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "the agent never applies terminal unattended (files, sudo, packages, services, default_apps, terminal, headless, system stay with a person)"
    );
    let err = agent::validate_allow(&["headless".into()]).unwrap_err();
    assert!(
        format!("{err:#}").contains("never applies headless"),
        "{err:#}"
    );
    assert!(!AreaKind::Headless.unattended());
    assert!(!AreaKind::Headless.from_afar());
}

#[test]
fn the_agent_leaves_areas_for_a_person_out_even_when_both_sides_list_them() {
    let config =
        Config::parse("[automation]\nauto_apply = [\"files\", \"dock\", \"sudo\"]\n").unwrap();
    let policy = Policy {
        allow: vec![
            "files".into(),
            "dock".into(),
            "sudo".into(),
            "nonsense".into(),
        ],
        ..Policy::default()
    };
    assert_eq!(
        agent::effective_areas(&policy, &config),
        vec!["dock".to_string()]
    );
}

#[test]
fn touch_id_for_sudo_resolves_through_the_layers() {
    let config = Config::parse(
        "[sudo]\ntouch_id = true\n\n[profile.work.sudo]\ntouch_id = false\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\n",
    )
    .unwrap();
    let value = |m: &str| areas::entry_value(&config.desired_for(m).unwrap(), &EntryId::TouchId);
    assert_eq!(value("Air"), None);
    assert_eq!(value("Pro").as_deref(), Some("present"));
}

#[test]
fn every_package_kind_has_its_word_and_its_list_in_heimr_toml() {
    let words: Vec<&str> = PackageKind::ALL.iter().map(|k| k.name()).collect();
    assert_eq!(
        words,
        ["tap", "formula", "cask", "mas", "vscode", "cargo", "go", "npm", "uv"]
    );
    let lists: Vec<&str> = PackageKind::ALL.iter().map(|k| k.list_key()).collect();
    assert_eq!(
        lists,
        ["taps", "formulae", "casks", "appstore", "vscode", "cargo", "go", "npm", "uv"]
    );
    for k in PackageKind::ALL {
        assert_eq!(PackageKind::parse(k.name()), Some(k));
        assert_eq!(k.to_string(), k.name());
    }
    assert_eq!(PackageKind::parse("rustup"), None);
    assert_eq!(PackageKind::parse("Formula"), None);
    assert_eq!(
        EntryId::parse(AreaKind::Packages, "go/github.com/wjdp/htmltest"),
        Some(EntryId::Package(
            PackageKind::Go,
            "github.com/wjdp/htmltest".into()
        ))
    );
    assert_eq!(
        EntryId::parse(AreaKind::Packages, "rustup/stable"),
        Some(EntryId::Toolchain("stable".into()))
    );
    assert_eq!(EntryId::parse(AreaKind::Packages, "formula"), None);
    assert_eq!(EntryId::parse(AreaKind::Packages, "brew/jq"), None);
}

#[test]
fn add_checks_the_type_first_even_with_an_app_store_id() {
    let sys = FakeSystem::new("Air");
    sys.add_file(std::path::Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    let ctx = Ctx::load(
        &sys,
        Some("/repo".into()),
        Some("Air".into()),
        Some("/state.json".into()),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let add = |state: &mut State, kind: &str| {
        heimr::search::add(
            &ctx,
            state,
            "Keynote",
            AddOptions::default()
                .kind(Some(kind))
                .mas_id(Some(361285480)),
            "shared",
        )
        .map_err(|e| format!("{e:#}"))
    };
    assert_eq!(
        add(&mut state, "bogus"),
        Err("--type must be formula, cask, tap, vscode, cargo, go, npm or uv (App Store apps take --mas <id>)".into())
    );
    assert_eq!(add(&mut state, "mas"), Ok(0));
    let text = sys
        .file_text(std::path::Path::new("/repo/heimr.toml"))
        .unwrap();
    assert!(
        text.contains("appstore = [{ name = \"Keynote\", id = 361285480 }]"),
        "{text}"
    );
}

#[test]
fn every_entry_id_reads_back_from_its_own_text() {
    let cases = [
        (AreaKind::Files, ".config/tool/a.toml"),
        (
            AreaKind::Files,
            "Library/Application Support/Code/User/settings.json",
        ),
        (AreaKind::Sudo, "touch_id"),
        (AreaKind::Packages, "formula/hashicorp/tap/terraform"),
        (AreaKind::Packages, "cask/element"),
        (AreaKind::Packages, "mas/361285480"),
        (AreaKind::Packages, "go/github.com/wjdp/htmltest"),
        (AreaKind::Packages, "rustup/stable-aarch64-apple-darwin"),
        (AreaKind::Defaults, "com.apple.dock/tilesize"),
        (AreaKind::Defaults, "host:com.apple.screensaver/idleTime"),
        (AreaKind::Defaults, "com.apple.finder/a/b"),
        (AreaKind::Defaults, "whole:com.apple.symbolichotkeys"),
        (AreaKind::Apps, "Stats/CPU_state"),
        (AreaKind::Appearance, "accent"),
        (AreaKind::Menubar, "extra/TimeMachine"),
        (AreaKind::Terminal, "profile/Basic"),
        (AreaKind::Terminal, "key/Default Window Settings"),
        (AreaKind::Dock, "left"),
        (AreaKind::Dock, "right"),
        (AreaKind::Wallpaper, "desktop"),
    ];
    for (area, text) in cases {
        let id = EntryId::parse(area, text).unwrap_or_else(|| panic!("{area} {text}"));
        assert_eq!(id.to_string(), text);
        assert_eq!(id.area(), area);
        assert_eq!(id.key(), format!("{area}/{text}"));
    }
    for (area, text) in [
        (AreaKind::Sudo, "touch"),
        (AreaKind::Defaults, "com.apple.dock"),
        (AreaKind::Apps, "Stats"),
        (AreaKind::Menubar, "TimeMachine"),
        (AreaKind::Terminal, "Basic"),
        (AreaKind::Dock, "middle"),
        (AreaKind::Wallpaper, "screen"),
        (AreaKind::Packages, "brew/jq"),
    ] {
        assert_eq!(EntryId::parse(area, text), None, "{area} {text}");
    }
    assert_eq!(
        format!("{:<10}|", EntryId::Dock(DockSide::Left)),
        "left      |"
    );
}

#[test]
fn each_dock_side_resolves_to_its_own_list() {
    let config =
        Config::parse("[dock]\nleft = [\"/Applications/Safari.app\"]\nright = [\"~/Downloads\"]\n")
            .unwrap();
    let d = config.desired_for("Air").unwrap();
    assert_eq!(
        areas::entry_value(&d, &EntryId::Dock(DockSide::Left)).as_deref(),
        Some("/Applications/Safari.app")
    );
    assert_eq!(
        areas::entry_value(&d, &EntryId::Dock(DockSide::Right)).as_deref(),
        Some("~/Downloads")
    );
}

#[test]
fn an_app_store_app_is_listed_by_its_id_and_excluded_by_id_or_name() {
    use heimr::areas::packages::{add_package, exclusion_matches};
    use toml_edit::{InlineTable, Value};
    let by_name = Value::from("-Keynote");
    let by_id = Value::from("-361285480");
    assert!(exclusion_matches(
        PackageKind::Mas,
        &by_name,
        "361285480",
        "Keynote"
    ));
    assert!(exclusion_matches(
        PackageKind::Mas,
        &by_id,
        "361285480",
        "Keynote"
    ));
    assert!(!exclusion_matches(
        PackageKind::Cask,
        &by_name,
        "361285480",
        "Keynote"
    ));
    let mut doc: toml_edit::DocumentMut = "[packages]\n".parse().unwrap();
    let mut app = InlineTable::new();
    app.insert("name", Value::from("Keynote"));
    app.insert("id", Value::from(361285480));
    let layer = heimr::tomlutil::Layer::Shared;
    assert!(add_package(
        &mut doc,
        &layer,
        PackageKind::Mas,
        Value::InlineTable(app.clone())
    )
    .unwrap());
    assert!(!add_package(&mut doc, &layer, PackageKind::Mas, Value::InlineTable(app)).unwrap());
    assert_eq!(doc.to_string().matches("361285480").count(), 1, "{doc}");
}
