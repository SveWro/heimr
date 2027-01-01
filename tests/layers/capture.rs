use crate::support::{
    area, capture_notes, committed, dict, dock_export, int, load, load_as, resolved, s, setup_as,
    text, TRIO,
};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions, StatusOptions};
use heimr::config::Config;
use heimr::ctx::Ctx;
use heimr::edit::FileOptions;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::search::AddOptions;
use heimr::state::State;
use heimr::tomlutil::Layer;
use plist::{Dictionary, Value};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn capture(sys: &FakeSystem, area: &str, to: Option<&str>) {
    let (ctx, mut state) = load(sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some(area),
        None,
        CaptureOptions::default().all(true).to(to).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
}

fn all_in_sync(sys: &FakeSystem, area: &str) {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    for r in &rows {
        assert!(
            matches!(r.status, Status::InSync | Status::Unmanaged),
            "{} is {:?} after capture\n{}",
            r.entry.key(),
            r.status,
            text(sys)
        );
    }
}

fn desired(sys: &FakeSystem, machine: &str) -> heimr::config::Desired {
    Config::parse(&text(sys))
        .unwrap()
        .desired_for(machine)
        .unwrap()
}

const TWO: &str = "[machine.Air]\n\n[machine.Mini]\n\n";

#[test]
fn defaults_only_here() {
    let sys = setup_as(
        "Air",
        &format!("{TWO}[defaults.\"com.apple.dock\"]\ntilesize = 40\n"),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(48))]),
    );
    capture(&sys, "defaults", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48"),
        "{t}"
    );
    assert!(
        t.contains("[defaults.\"com.apple.dock\"]\ntilesize = 40"),
        "shared remains: {t}"
    );
    all_in_sync(&sys, "defaults");
    let mini = desired(&sys, "Mini");
    assert_eq!(
        mini.defaults[&("com.apple.dock".to_string(), false)]["tilesize"].as_integer(),
        Some(40)
    );
}

#[test]
fn defaults_for_all_clears_own_override() {
    let sys = setup_as("Air", 
        "[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48\n\n[machine.Mini.defaults.\"com.apple.dock\"]\ntilesize = 64\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(36))]),
    );
    capture(&sys, "defaults", Some("shared"));
    let t = text(&sys);
    assert!(
        t.contains("[defaults.\"com.apple.dock\"]\ntilesize = 36"),
        "{t}"
    );
    assert!(
        !t.contains("tilesize = 48"),
        "own override has been removed: {t}"
    );
    assert!(
        t.contains("[machine.Air]"),
        "the machine section remains: {t}"
    );
    assert!(t.contains("tilesize = 64"), "other Macs keep theirs: {t}");
    all_in_sync(&sys, "defaults");
}

#[test]
fn defaults_origin_without_target() {
    let sys = setup_as("Air", 
        "[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48\n\n[machine.Mini]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\nautohide = true\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(50)), ("autohide", Value::Boolean(false))]),
    );
    capture(&sys, "defaults", None);
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 50"),
        "{t}"
    );
    assert!(t.contains("tilesize = 40\nautohide = false"), "{t}");
    all_in_sync(&sys, "defaults");
}

#[test]
fn defaults_absent_only_here_becomes_reset() {
    let sys = setup_as(
        "Air",
        &format!("{TWO}[defaults.\"com.apple.finder\"]\nShowPathbar = true\n"),
    );
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("ShowPathbar", Value::Boolean(true))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist("defaults export com.apple.finder -", &dict(&[]));
    capture(&sys, "defaults", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.defaults_reset]\n\"com.apple.finder\" = [\"ShowPathbar\"]"),
        "{t}"
    );
    assert!(t.contains("ShowPathbar = true"), "shared remains: {t}");
    all_in_sync(&sys, "defaults");
    let air = desired(&sys, "Air");
    assert!(!air
        .defaults
        .contains_key(&("com.apple.finder".to_string(), false)));
    let mini = desired(&sys, "Mini");
    assert!(mini.defaults[&("com.apple.finder".to_string(), false)].contains_key("ShowPathbar"));
}

fn brew(sys: &FakeSystem, formulae: &[&str]) {
    let f: Vec<String> = formulae
        .iter()
        .map(|n| format!("{{\"name\":\"{}\",\"full_name\":\"{n}\",\"installed\":[{{\"installed_on_request\":true}}]}}", n.rsplit('/').next().unwrap()))
        .collect();
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        format!("{{\"formulae\":[{}],\"casks\":[]}}", f.join(",")),
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
}

#[test]
fn packages_add_and_remove_only_here() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[machine.Mini.packages]\nformulae = [\"gh\"]\n\n[packages]\nformulae = [\"gh\", \"wget\"]\n",
    );
    brew(&sys, &["gh", "wget", "rust"]);
    sys.set_output("mas list", 0, "");
    capture(&sys, "packages", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.packages]\nformulae = [\"rust\"]"),
        "{t}"
    );
    all_in_sync(&sys, "packages");

    brew(&sys, &["gh", "rust"]);
    capture(&sys, "packages", Some("here"));
    let t = text(&sys);
    assert!(t.contains("formulae = [\"-wget\", \"rust\"]"), "{t}");
    assert!(
        t.contains("[packages]\nformulae = [\"gh\", \"wget\"]"),
        "shared remains: {t}"
    );
    all_in_sync(&sys, "packages");
    assert!(desired(&sys, "Mini").formulae.contains(&"wget".to_string()));
    assert!(!desired(&sys, "Air").formulae.contains(&"wget".to_string()));

    brew(&sys, &["gh", "rust", "wget"]);
    capture(&sys, "packages", None);
    let t = text(&sys);
    assert!(!t.contains("-wget"), "the exclusion is lifted: {t}");
    assert!(desired(&sys, "Air").formulae.contains(&"wget".to_string()));

    brew(&sys, &["rust", "wget"]);
    capture(&sys, "packages", None);
    let t = text(&sys);
    assert!(
        t.contains("[machine.Mini.packages]\nformulae = [\"gh\"]"),
        "another Mac's own list is never touched: {t}"
    );
    assert!(t.contains("[packages]\nformulae = [\"wget\"]"), "{t}");
}

#[test]
fn a_package_only_a_profile_lists_still_goes_to_shared() {
    for to in [Some("shared"), None] {
        let sys = setup_as(
            "Air",
            "[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\n\n[profile.dev.packages]\nformulae = [\"gh\"]\n\n[machine.Air.packages]\nformulae = [\"-gh\"]\n",
        );
        brew(&sys, &["gh"]);
        let layer = to.map(|_| Layer::Shared);
        let notes = capture_notes(&sys, "Air", "packages", Some("formula/gh"), layer);
        assert!(notes.contains("added formula gh to shared"), "{notes}");
        assert!(!notes.contains("a lower layer already lists it"), "{notes}");
        capture(&sys, "packages", to);
        let t = text(&sys);
        assert!(t.contains("[packages]\nformulae = [\"gh\"]"), "{to:?}: {t}");
        assert!(!t.contains("\"-gh\""), "{to:?}: {t}");
        assert_eq!(desired(&sys, "Mini").formulae, ["gh"], "{to:?}: {t}");
        all_in_sync(&sys, "packages");
    }
}

#[test]
fn packages_app_store_removed_by_id() {
    let sys = setup_as("Air", &format!(
        "{TWO}[packages]\nappstore = [{{ name = \"Keynote\", id = 361285480 }}, {{ name = \"Pages\", id = 409201541 }}]\n"
    ));
    brew(&sys, &[]);
    sys.set_output(
        "mas list",
        0,
        "361285480  Keynote  (14.1)\n409201541  Pages  (14.1)\n",
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("packages"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_output("mas list", 0, "361285480  Keynote  (14.1)\n");
    capture(&sys, "packages", Some("here"));
    let t = text(&sys);
    assert!(t.contains("appstore = [\"-409201541\"]"), "{t}");
    assert_eq!(desired(&sys, "Air").appstore.len(), 1);
    assert_eq!(desired(&sys, "Mini").appstore.len(), 2);
    all_in_sync(&sys, "packages");
}

fn dock_export_with_downloads(sys: &FakeSystem, apps: &[&str]) {
    use heimr::areas::dock::build_tile;
    let tiles: Vec<Value> = apps
        .iter()
        .map(|a| build_tile(a, false, sys, Path::new("/Users/test")).unwrap())
        .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(tiles)),
            (
                "persistent-others",
                Value::Array(vec![build_tile(
                    "~/Downloads",
                    true,
                    sys,
                    Path::new("/Users/test"),
                )
                .unwrap()]),
            ),
        ]),
    );
}

#[test]
fn dock_per_side_and_back_to_shared() {
    let sys = setup_as("Air", &format!(
        "{TWO}[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Xcode.app\", \"/Applications/Notes.app\"]\nright = [\"~/Downloads\"]\n"
    ));
    for app in ["Safari", "Notes", "Mail"] {
        sys.add_dir(Path::new(&format!("/Applications/{app}.app")));
    }
    sys.add_dir(Path::new("/Users/test/Downloads"));
    dock_export_with_downloads(
        &sys,
        &["/Applications/Mail.app", "/Applications/Safari.app"],
    );
    capture(&sys, "dock", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains(
            "[machine.Air.dock]\nleft = [\"/Applications/Mail.app\", \"/Applications/Safari.app\"]"
        ),
        "{t}"
    );
    let air = desired(&sys, "Air").dock.unwrap();
    assert_eq!(
        air.right,
        Some(vec!["~/Downloads".to_string()]),
        "the other side is inherited"
    );
    assert_eq!(desired(&sys, "Mini").dock.unwrap().left.unwrap().len(), 3);

    dock_export_with_downloads(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    capture(&sys, "dock", Some("shared"));
    let t = text(&sys);
    assert!(!t.contains("[machine.Air.dock]"), "{t}");
    let shared = desired(&sys, "Mini").dock.unwrap().left.unwrap();
    assert_eq!(
        shared,
        vec![
            "/Applications/Safari.app",
            "/Applications/Xcode.app",
            "/Applications/Mail.app"
        ],
        "an app this Mac does not have keeps its place for the others"
    );
}

#[test]
fn dock_keeps_missing_entries_in_place() {
    use heimr::areas::dock::keep_missing;
    let old: Vec<String> = ["A", "X", "spacer", "B", "Y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut list: Vec<String> = ["B", "A", "spacer"].iter().map(|s| s.to_string()).collect();
    let kept = keep_missing(&old, &mut list, &|s, _| s == "X" || s == "Y");
    assert_eq!(kept, vec!["X", "Y"]);
    assert_eq!(list, vec!["B", "Y", "A", "X", "spacer"]);
}

#[test]
fn menubar_shown_only_here() {
    use heimr::areas::menubar::extra_path;
    let sys = setup_as(
        "Air",
        &format!("{TWO}[menubar]\nhide_extras = [\"Siri\"]\n"),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![]))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("menubar"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[("menuExtras", Value::Array(vec![s(&extra_path("Siri"))]))]),
    );
    capture(&sys, "menubar", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.menubar]\nshow_extras = [\"Siri\"]"),
        "{t}"
    );
    assert!(t.contains("[menubar]\nhide_extras = [\"Siri\"]"), "{t}");
    let air = desired(&sys, "Air");
    assert!(air.hide_extras.is_empty() && air.show_extras == vec!["Siri"]);
    all_in_sync(&sys, "menubar");
}

#[test]
fn files_layered_per_mac() {
    let sys = setup_as("Air", TWO);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"shared\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"air\n");
    capture(&sys, "files", Some("here"));
    assert_eq!(
        sys.file(Path::new("/repo/files/machines/Air/.zshrc"))
            .as_deref(),
        Some(&b"air\n"[..])
    );
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.zshrc")).as_deref(),
        Some(&b"shared\n"[..])
    );
    all_in_sync(&sys, "files");
    {
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry.note.as_deref(), Some("from machine:Air"));
    }
    sys.add_file(Path::new("/Users/test/.zshrc"), b"everyone\n");
    committed(&sys, &["files/home/.zshrc"]);
    capture(&sys, "files", Some("shared"));
    assert_eq!(
        sys.file(Path::new("/repo/files/home/.zshrc")).as_deref(),
        Some(&b"everyone\n"[..])
    );
    assert!(sys
        .file(Path::new("/repo/files/machines/Air/.zshrc"))
        .is_none());
    all_in_sync(&sys, "files");
}

#[test]
fn files_add_to_this_mac() {
    let sys = setup_as("Air", TWO);
    sys.add_file(Path::new("/Users/test/.gitconfig"), b"[user]\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::files_add(
        &ctx,
        &mut state,
        "~/.gitconfig",
        FileOptions::default(),
        Some("here"),
    )
    .unwrap();
    assert!(sys
        .file(Path::new("/repo/files/machines/Air/.gitconfig"))
        .is_some());
    assert!(sys.file(Path::new("/repo/files/home/.gitconfig")).is_none());
}

#[test]
fn terminal_gets_own_file_for_this_mac() {
    let basic = dict(&[("name", s("Basic")), ("Bell", Value::Boolean(false))]);
    let mut repo = Vec::new();
    dict(&[("Window Settings", dict(&[("Basic", basic)]))])
        .to_writer_xml(&mut repo)
        .unwrap();
    let sys = setup_as(
        "Air",
        &format!("{TWO}[terminal]\nplist = \"files/terminal.plist\"\n"),
    );
    sys.add_file(Path::new("/repo/files/terminal.plist"), &repo);
    let mac_basic = dict(&[("name", s("Basic")), ("Bell", Value::Boolean(true))]);
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &dict(&[("Window Settings", dict(&[("Basic", mac_basic)]))]),
    );
    capture(&sys, "terminal", Some("here"));
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.terminal]\nplist = \"files/terminal.Air.plist\""),
        "{t}"
    );
    assert_eq!(
        sys.file(Path::new("/repo/files/terminal.plist")).unwrap(),
        repo,
        "the shared file is untouched"
    );
    assert!(sys
        .file(Path::new("/repo/files/terminal.Air.plist"))
        .is_some());
    all_in_sync(&sys, "terminal");
}

#[test]
fn wallpaper_for_all_clears_own_override() {
    let sys = setup_as("Air", 
        "[machine.Air]\nwallpaper = { source = \"system\", path = \"/System/Library/Desktop Pictures/A.heic\" }\n\n[machine.Mini]\n",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/B.heic\n",
    );
    capture(&sys, "wallpaper", Some("shared"));
    let t = text(&sys);
    assert!(!t.contains("A.heic"), "{t}");
    assert_eq!(
        desired(&sys, "Mini").wallpaper.unwrap().path.as_deref(),
        Some("/System/Library/Desktop Pictures/B.heic")
    );
    all_in_sync(&sys, "wallpaper");
}

#[test]
fn target_must_apply_to_this_mac() {
    let sys = setup_as(
        "Air",
        &format!("{TWO}[profile.work]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n"),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(48))]),
    );
    let (ctx, mut state) = load(&sys);
    for bad in ["machine:Mini", "profile:work", "everywhere"] {
        let err = commands::capture_to(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            CaptureOptions::default().all(true).to(Some(bad)).yes(true),
        );
        assert!(err.is_err(), "{bad} must be refused");
    }
    assert!(text(&sys).contains("tilesize = 40"));
}

#[test]
fn configured_default_target_per_area() {
    let sys = setup_as("Air", &format!(
        "{TWO}[capture]\ndock = \"machine\"\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\nright = []\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n"
    ));
    for app in ["Safari", "Mail"] {
        sys.add_dir(Path::new(&format!("/Applications/{app}.app")));
    }
    use heimr::areas::dock::build_tile;
    let tiles: Vec<Value> = ["/Applications/Safari.app", "/Applications/Mail.app"]
        .iter()
        .map(|a| build_tile(a, false, &sys, Path::new("/Users/test")).unwrap())
        .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(tiles)),
            ("persistent-others", Value::Array(vec![])),
            ("tilesize", int(48)),
        ]),
    );
    capture(&sys, "dock", None);
    capture(&sys, "defaults", None);
    let t = text(&sys);
    assert!(t.contains("[machine.Air.dock]"), "{t}");
    assert!(
        t.contains("[defaults.\"com.apple.dock\"]\ntilesize = 48"),
        "{t}"
    );
    let bad = setup_as("Air", "[machine.Air]\n\n[capture]\ndock = \"sometimes\"\n");
    let (ctx, _) = load(&bad);
    assert!(ctx.config.capture_default("dock").is_err());
}

#[test]
fn add_for_this_mac_despite_another_macs_list() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.packages]\nformulae = [\"rust\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "rust",
        AddOptions::default().kind(Some("formula")),
        "here",
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.packages]\nformulae = [\"rust\"]"),
        "{t}"
    );
}

#[test]
fn move_in_sync_entries_between_layers() {
    let sys = setup_as("Air", &format!(
        "{TWO}[packages]\nformulae = [\"gh\", \"rust\"]\n\n[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48\n"
    ));
    brew(&sys, &["gh", "rust"]);
    sys.set_output("mas list", 0, "");
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(48))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        let code = commands::capture_to(
            &ctx,
            &mut state,
            Some("packages"),
            Some("formula/rust"),
            CaptureOptions::default()
                .to(Some("here"))
                .move_in_sync(true)
                .yes(true),
        )
        .unwrap();
        assert_eq!(code, 0);
    }
    let t = text(&sys);
    assert!(t.contains("[packages]\nformulae = [\"gh\"]"), "{t}");
    assert!(
        t.contains("[machine.Air.packages]\nformulae = [\"rust\"]"),
        "{t}"
    );
    assert!(!desired(&sys, "Mini").formulae.contains(&"rust".to_string()));
    all_in_sync(&sys, "packages");
    {
        let (ctx, mut state) = load(&sys);
        commands::capture_to(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            CaptureOptions::default()
                .to(Some("shared"))
                .move_in_sync(true)
                .yes(true),
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(
        t.contains("[defaults.\"com.apple.dock\"]\ntilesize = 48"),
        "{t}"
    );
    assert!(!t.contains("[machine.Air.defaults"), "{t}");
    all_in_sync(&sys, "defaults");
    let (ctx, mut state) = load(&sys);
    assert!(
        commands::capture_to(
            &ctx,
            &mut state,
            None,
            None,
            CaptureOptions::default().move_in_sync(true).yes(true)
        )
        .is_err(),
        "--move without a target is refused"
    );
}

fn term_plist(profiles: &[(&str, i64)]) -> Vec<u8> {
    let mut ws = Dictionary::new();
    for (n, v) in profiles {
        ws.insert(n.to_string(), dict(&[("FontSize", int(*v))]));
    }
    heimr::plistutil::to_xml(&dict(&[("Window Settings", Value::Dictionary(ws))])).unwrap()
}

fn term_names(sys: &FakeSystem, rel: &str) -> Vec<(String, String)> {
    let bytes = sys.file(&Path::new("/repo").join(rel)).unwrap_or_default();
    heimr::plistutil::parse_dict(&bytes)
        .get("Window Settings")
        .and_then(Value::as_dictionary)
        .map(|d| {
            d.iter()
                .map(|(k, v)| (k.clone(), heimr::plistutil::canon(v)))
                .collect()
        })
        .unwrap_or_default()
}

fn terminal_rel(sys: &FakeSystem, m: &str) -> Option<String> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    c.desired_for(m).unwrap().terminal_plist
}

fn mac_terminal(sys: &FakeSystem, profiles: &[(&str, i64)]) {
    let mut ws = Dictionary::new();
    for (n, v) in profiles {
        ws.insert(n.to_string(), dict(&[("FontSize", int(*v))]));
    }
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &dict(&[("Window Settings", Value::Dictionary(ws))]),
    );
}

fn remember(sys: &FakeSystem, m: &str, area_name: &str) {
    let (ctx, mut state) = load_as(sys, m);
    let rows = commands::collect(&ctx, &state, Some(area_name), None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.repo_canon());
    }
    state.save(sys).unwrap();
}

#[test]
fn a_dotted_pointer_never_makes_the_target_share_the_shared_file() {
    let config = "[terminal]\nplist = \"files/defaults/t.plist\"\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\n\n[profile.work]\n\n[profile.dev.terminal]\nplist = \"./files/defaults/t.plist\"\n";
    let sys = setup_as("Air", config);
    sys.add_file(
        Path::new("/repo/files/defaults/t.plist"),
        &term_plist(&[("Basic", 11)]),
    );
    mac_terminal(&sys, &[("Basic", 11)]);
    remember(&sys, "Air", "terminal");
    mac_terminal(&sys, &[("Basic", 14)]);
    let mini_before = terminal_rel(&sys, "Mini").unwrap();
    let before = term_names(&sys, &mini_before);
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let mini_after = terminal_rel(&sys, "Mini").unwrap();
    let after = term_names(&sys, &mini_after);
    assert_eq!(
        before, after,
        "Mini (no profiles, not using profile:work) had {mini_before} = {before:?}, now {mini_after} = {after:?}; capture result {res:?}\n{}",
        text(&sys)
    );
}

#[test]
fn a_pointer_spelled_with_dot_slash_counts_as_the_same_file() {
    let config = "[terminal]\nplist = \"files/defaults/t.plist\"\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\"]\n\n[profile.work.terminal]\nplist = \"files/defaults/t.work.plist\"\n\n[profile.dev.terminal]\nplist = \"./files/defaults/t.plist\"\n";
    let sys = setup_as("Air", config);
    sys.add_file(
        Path::new("/repo/files/defaults/t.plist"),
        &term_plist(&[("Basic", 11)]),
    );
    sys.add_file(
        Path::new("/repo/files/defaults/t.work.plist"),
        &term_plist(&[("Basic", 12)]),
    );
    mac_terminal(&sys, &[("Basic", 11)]);
    remember(&sys, "Air", "terminal");
    mac_terminal(&sys, &[("Basic", 14)]);
    let pro_before = term_names(&sys, &terminal_rel(&sys, "Pro").unwrap());
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let pro_after = term_names(&sys, &terminal_rel(&sys, "Pro").unwrap());
    assert!(
        res.is_ok(),
        "Pro keeps the same file (files/defaults/t.plist, only spelled ./ in profile:dev), yet the capture is refused: {:#}",
        res.unwrap_err()
    );
    assert_eq!(pro_before, pro_after);
}

fn move_packages(config: &str, to: &str) -> (FakeSystem, i32) {
    let sys = setup_as("Air", config);
    brew(&sys, &["gh", "jq"]);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]},{"name":"jq","full_name":"jq","installed":[{"installed_on_request":true}]}],"casks":[{"token":"element","full_token":"element","installed":"1.0","artifacts":[]}]}"#,
    );
    sys.set_output("uv tool list", 0, "black v1\n- black\n");
    sys.set_output("code --list-extensions", 0, "ms.python\n");
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default()
            .to(Some(to))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    (sys, code)
}

#[test]
fn a_move_keeps_the_name_the_mac_already_uses_for_a_package() {
    for (list, shared, here) in [
        ("uv", "\"Black\"", "\"black\""),
        ("uv", "\"black[d]\"", "\"black\""),
        ("vscode", "\"Ms.Python\"", "\"ms.python\""),
        (
            "casks",
            "{ name = \"Element\", appdir = \"/Applications/Chat\" }",
            "\"element\"",
        ),
    ] {
        let config = format!(
            "[packages]\n{list} = [{shared}]\nformulae = [\"gh\"]\n\n[machine.Air.packages]\n{list} = [{here}]\nformulae = [\"jq\"]\n\n[machine.Mini]\n"
        );
        let (sys, code) = move_packages(&config, "shared");
        let t = text(&sys);
        assert_eq!(code, 0, "{t}");
        let moved = t.split("\n[").next().unwrap();
        assert!(moved.contains(&format!("{list} = [{shared}]")), "{t}");
        assert!(moved.contains("formulae = [\"gh\", \"jq\"]"), "{t}");
        assert_eq!(t.matches(&format!("{list} = ")).count(), 1, "{t}");
        let (sys, code) = move_packages(&config, "here");
        let t = text(&sys);
        assert_eq!(code, 0, "{t}");
        assert_eq!(formulae_of(&sys, "Air"), ["gh", "jq"], "{t}");
        assert!(formulae_of(&sys, "Mini").is_empty(), "{t}");
    }
}

#[test]
fn a_move_takes_the_folder_of_the_layer_that_decides() {
    let (sys, code) = move_packages(
        "[packages]\ncasks = [{ name = \"Element\", appdir = \"/Applications/A\" }]\n\n[machine.Air.packages]\ncasks = [{ name = \"element\", appdir = \"/Applications/B\" }]\n",
        "shared",
    );
    let t = text(&sys);
    assert_eq!(code, 0, "{t}");
    assert!(
        t.contains("casks = [{ name = \"Element\", appdir = \"/Applications/B\" }]"),
        "{t}"
    );
    assert_eq!(t.matches("lement").count(), 1, "{t}");
}

fn formulae_of(sys: &FakeSystem, m: &str) -> Vec<String> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    c.desired_for(m).unwrap().formulae
}

#[test]
fn a_package_move_into_a_profile_names_the_macs_that_lose_it() {
    let config = "[packages]\nformulae = [\"jq\"]\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\nprofiles = [\"work\", \"home\"]\n\n[machine.Mini]\nprofiles = [\"dev\", \"work\"]\n\n[machine.Studio]\nprofiles = [\"dev\"]\n\n[profile.work]\n\n[profile.home]\n\n[profile.dev]\n";
    let sys = setup_as("Mini", config);
    brew(&sys, &["jq"]);
    let (ctx, mut state) = load_as(&sys, "Mini");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    assert_eq!(rows[0].status, Status::InSync);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("packages")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("dev".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default()
            .to(Some("profile:dev"))
            .move_in_sync(true)
            .yes(true),
    );
    let air = formulae_of(&sys, "Air");
    let pro = formulae_of(&sys, "Pro");
    assert!(res.is_ok(), "{res:?}");
    assert!(!air.contains(&"jq".to_string()) && !pro.contains(&"jq".to_string()));
    assert!(
        notes.contains("Air, Pro no longer receive it"),
        "the note has to name the Macs that lose jq:\n{notes}"
    );
}

#[test]
fn moving_an_absolute_home_path_does_not_count_as_a_change() {
    let config = "[defaults.\"com.apple.screencapture\"]\nlocation = \"/Users/test/Desktop\"\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Mini]\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export com.apple.screencapture -",
        &dict(&[("location", Value::String("/Users/test/Desktop".into()))]),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync);
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default()
            .to(Some("profile:work"))
            .move_in_sync(true)
            .yes(true),
    );
    assert!(
        res.is_ok(),
        "the value on this Mac remains /Users/test/Desktop; only its spelling in the repo changes: {:#}",
        res.unwrap_err()
    );
}

fn big_config(n: usize) -> String {
    let mut s = String::new();
    s.push_str("[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Studio]\nprofiles = [\"home\", \"work\"]\n\n[profile.work]\n\n[profile.home]\n\n");
    s.push_str("[defaults.\"dev.p\"]\n");
    for i in 0..n {
        s.push_str(&format!("k{i} = 1\n"));
    }
    s.push_str("\n[profile.dev.defaults.\"dev.p\"]\n");
    for i in 0..n {
        s.push_str(&format!("k{i} = 2\n"));
    }
    s
}

fn timed_capture(n: usize, to: Option<&str>) -> (std::time::Duration, Result<i32, String>) {
    let sys = setup_as("Air", &big_config(n));
    let mut d = Dictionary::new();
    for i in 0..n {
        d.insert(format!("k{i}"), int(2));
    }
    sys.set_plist("defaults export dev.p -", &Value::Dictionary(d.clone()));
    remember(&sys, "Air", "defaults");
    for i in 0..n {
        d.insert(format!("k{i}"), int(9));
    }
    sys.set_plist("defaults export dev.p -", &Value::Dictionary(d));
    let (ctx, mut state) = load_as(&sys, "Air");
    let t = cpu_seconds();
    let res = commands::capture_to(
        &ctx,
        &mut state,
        None,
        None,
        CaptureOptions::default().all(true).to(to).yes(true),
    )
    .map_err(|e| format!("{e:#}"));
    let spent = std::time::Duration::from_secs_f64(cpu_seconds() - t);
    (spent, res)
}

#[test]
fn capturing_many_entries_stays_fast() {
    let (el, res) = timed_capture(1000, Some("profile:work"));
    assert!(res.is_ok(), "{res:?}");
    assert!(
        el.as_secs_f64() < 30.0,
        "capture --all of 1000 entries took {:.1} s",
        el.as_secs_f64()
    );
}

fn wallpaper_bytes(sys: &FakeSystem, m: &str) -> Option<Vec<u8>> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let w = c.desired_for(m).unwrap().wallpaper?;
    sys.file(&Path::new("/repo").join(w.path?))
}

#[test]
fn a_wallpaper_capture_leaves_a_file_another_mac_pins_alone() {
    let config = "[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\n\n[machine.Pro.wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.work.jpg\"\n\n[profile.work.wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.work.jpg\"\n";
    let sys = setup_as("Air", config);
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), b"AAAA-shared");
    sys.add_file(
        Path::new("/repo/files/wallpaper/beach.work.jpg"),
        b"BBBB-work-and-pro",
    );
    sys.add_file(
        Path::new("/Users/test/Pictures/heimr/beach.work.jpg"),
        b"BBBB-work-and-pro",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/Users/test/Pictures/heimr/beach.work.jpg\n",
    );
    remember(&sys, "Air", "wallpaper");
    sys.add_file(
        Path::new("/Users/test/Downloads/beach.jpg"),
        b"CCCC-new-on-air",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Downloads/beach.jpg\n");
    let pro_before = wallpaper_bytes(&sys, "Pro");
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default().all(true).yes(true),
    );
    let pro_after = wallpaper_bytes(&sys, "Pro");
    assert_eq!(
        pro_before.as_deref().map(String::from_utf8_lossy),
        pro_after.as_deref().map(String::from_utf8_lossy),
        "Pro (no profiles, own [machine.Pro.wallpaper]) changed picture; capture {res:?}\n{}",
        text(&sys)
    );
}

#[test]
fn a_marker_kept_for_another_mac_does_not_shield_this_macs_override() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"work\", \"home\"]\n\n[machine.Air.defaults.\"dev.t\"]\nk = 7\n\n[machine.Mini]\nprofiles = [\"base\", \"home\"]\n\n[profile.work]\n\n[profile.base.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[profile.home.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(
        resolved(&sys, "Mini", "dev.t", "k"),
        Some(toml::Value::Integer(1))
    );
    assert_eq!(
        resolved(&sys, "Air", "dev.t", "k"),
        Some(toml::Value::Integer(7))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:7".into());
    state.save(&sys).unwrap();
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("work".into())),
    );
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let air = resolved(&sys, "Air", "dev.t", "k");
    let mini = resolved(&sys, "Mini", "dev.t", "k");
    assert_eq!(mini, Some(toml::Value::Integer(1)));
    assert_eq!(
        air,
        Some(toml::Value::Integer(9)),
        "profile:home's \"-k\" changes nothing on Air, and machine:Air's own k = 7 touches no other Mac, yet Air keeps {air:?}; capture {res:?}\nnotes:\n{notes}\n{}",
        text(&sys)
    );
}

#[test]
fn a_marker_kept_for_another_mac_is_not_said_to_win() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"work\", \"home\"]\n\n[machine.Mini]\nprofiles = [\"base\", \"home\"]\n\n[profile.work]\n\n[profile.base.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[profile.home.defaults_reset]\n\"dev.t\" = [\"-k\"]\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:1".into());
    state.save(&sys).unwrap();
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("work".into())),
    );
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    )
    .unwrap();
    let air = resolved(&sys, "Air", "dev.t", "k");
    assert!(
        !(air == Some(toml::Value::Integer(9)) && notes.contains("wins on this Mac")),
        "Air resolves {air:?} (the captured value) but the note says:\n{notes}"
    );
}

#[test]
fn a_deleted_key_above_a_reset_is_captured_as_a_reset() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\nprofiles = [\"base\", \"work\"]\n\n[machine.Mini]\n\n[profile.base.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[profile.work.defaults.\"dev.t\"]\nk = 5\n";
    let sys = setup_as("Air", config);
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(5))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:5".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().yes(true),
    );
    assert!(
        res.is_ok(),
        "k is deleted on Air; after the capture Pro deletes it as well (its own profile:base reset), yet: {:#}",
        res.unwrap_err()
    );
}

#[test]
fn an_app_capture_keeps_another_macs_app_domain() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Air.apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[machine.Air.apps.Stats.values]\nk = 1\n\n[machine.Pro]\nprofiles = [\"beta\", \"work\"]\n\n[profile.beta.apps.Stats]\ndomain = \"eu.exelban.Stats.beta\"\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("k", int(2))]),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:1".into());
    state.save(&sys).unwrap();
    let domain = |sys: &FakeSystem| {
        let c = heimr::config::Config::parse(&text(sys)).unwrap();
        c.desired_for("Pro")
            .unwrap()
            .apps
            .get("Stats")
            .map(|a| a.domain.clone())
    };
    let before = domain(&sys);
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let after = domain(&sys);
    assert_eq!(
        before,
        after,
        "Pro's Stats domain changed; capture {res:?}\n{}",
        text(&sys)
    );
}

fn plain_names(sys: &FakeSystem, rel: &str) -> Vec<String> {
    term_names(sys, rel).into_iter().map(|(k, _)| k).collect()
}

#[test]
fn a_terminal_file_built_from_a_layer_another_mac_does_not_use_is_refused() {
    let config = "[machine.Air]\nprofiles = [\"base\", \"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"prose\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.work]\n\n[profile.base.terminal]\nplist = \"files/defaults/t.base.plist\"\n\n[profile.prose.terminal]\nplist = \"files/defaults/t.prose.plist\"\n\n[profile.dev.terminal]\nplist = \"files/defaults/t.dev.plist\"\n";
    let sys = setup_as("Air", config);
    sys.add_file(
        Path::new("/repo/files/defaults/t.base.plist"),
        &term_plist(&[("BaseOnly", 10)]),
    );
    sys.add_file(
        Path::new("/repo/files/defaults/t.prose.plist"),
        &term_plist(&[("ProseOnly", 10)]),
    );
    sys.add_file(
        Path::new("/repo/files/defaults/t.dev.plist"),
        &term_plist(&[("Basic", 11), ("DevOnly", 20)]),
    );
    mac_terminal(&sys, &[("Basic", 11), ("DevOnly", 20)]);
    remember(&sys, "Air", "terminal");
    mac_terminal(&sys, &[("Basic", 12), ("DevOnly", 20)]);
    let pro_rel = terminal_rel(&sys, "Pro").unwrap();
    let before = plain_names(&sys, &pro_rel);
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        Some("profile/Basic"),
        CaptureOptions::default().to(Some("profile:work")).yes(true),
    );
    let pro_rel2 = terminal_rel(&sys, "Pro").unwrap();
    let after = plain_names(&sys, &pro_rel2);
    assert!(
        !after.contains(&"BaseOnly".to_string()) && after.contains(&"ProseOnly".to_string()),
        "Pro (prose, work) had {pro_rel} = {before:?}; now {pro_rel2} = {after:?}; capture {res:?}\n{}",
        text(&sys)
    );
}

#[test]
fn a_kept_layer_with_the_captured_value_does_not_shield_this_macs_override() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Air.defaults.\"dev.t\"]\nk = 7\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[profile.work]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 9\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:7".into());
    state.save(&sys).unwrap();
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("work".into())),
    );
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let air = resolved(&sys, "Air", "dev.t", "k");
    assert_eq!(
        resolved(&sys, "Mini", "dev.t", "k"),
        Some(toml::Value::Integer(9))
    );
    assert_eq!(
        air,
        Some(toml::Value::Integer(9)),
        "removing machine:Air's own k = 7 is safe and profile:dev already gives 9, yet Air keeps {air:?}; capture {res:?}\nnotes:\n{notes}\n{}",
        text(&sys)
    );
}

#[test]
fn capture_all_on_first_contact_without_a_machine_section_succeeds() {
    let config = "[defaults.\"dev.t\"]\na = 1\nb = 2\n\n[defaults_reset]\n\"dev.t\" = [\"z\"]\n\n[menubar]\nshow_extras = [\"Bluetooth\", \"Clock\"]\n\n[packages]\nformulae = [\"jq\", \"wget\"]\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.work.defaults.\"dev.t\"]\nb = 3\n\n[profile.work.menubar]\nhide_extras = [\"-Clock\"]\n\n[profile.dev.defaults_reset]\n\"dev.t\" = [\"-z\"]\n\n[profile.dev.packages]\nformulae = [\"-wget\"]\n";
    let sys = setup_as("New", config);
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("a", int(5)), ("z", int(4))]),
    );
    let mut d = Dictionary::new();
    d.insert(
        "menuExtras".into(),
        Value::Array(vec![Value::String(
            "/System/Library/CoreServices/Menu Extras/Clock.menu".into(),
        )]),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &Value::Dictionary(d),
    );
    brew(&sys, &["wget", "gh"]);
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/state-New.json")),
    )
    .expect("ctx");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let res = commands::capture_to(
        &ctx,
        &mut state,
        None,
        None,
        CaptureOptions::default().all(true).yes(true),
    );
    assert!(res.is_ok(), "{:#}", res.unwrap_err());
    let after = Config::parse(&text(&sys)).unwrap();
    for m in ["Air", "Pro", "Mini"] {
        after
            .desired_for(m)
            .unwrap_or_else(|e| panic!("{m}: {e:#}\n{}", text(&sys)));
    }
}

#[test]
fn a_refused_capture_saves_no_machine_section() {
    let config =
        "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"ghost\"]\n\n[machine.Pro]\n";
    let sys = setup_as("New", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(2))]));
    let before = text(&sys);
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/state-New.json")),
    )
    .expect("ctx");
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    state.set("defaults/dev.t/k", "i:1".into());
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().to(Some("here")).yes(true),
    );
    let err = format!(
        "{:#}",
        res.expect_err("Air uses a profile without a section, so no configuration loads")
    );
    assert!(err.contains("nothing was saved"), "{err}");
    assert_eq!(text(&sys), before, "{err}");
}

#[test]
fn a_dotted_tagged_pointer_never_lands_on_the_shared_file() {
    let config = "[terminal]\nplist = \"files/defaults/t.plist\"\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[profile.work]\n\n[profile.dev.terminal]\nplist = \"./files/defaults/t.dev.plist\"\n";
    let sys = setup_as("Air", config);
    sys.add_file(
        Path::new("/repo/files/defaults/t.plist"),
        &term_plist(&[("SharedOnly", 10)]),
    );
    sys.add_file(
        Path::new("/repo/files/defaults/t.dev.plist"),
        &term_plist(&[("Basic", 11)]),
    );
    mac_terminal(&sys, &[("Basic", 11)]);
    remember(&sys, "Air", "terminal");
    mac_terminal(&sys, &[("Basic", 14)]);
    let before = term_names(&sys, "files/defaults/t.plist");
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("terminal"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    );
    let mini = terminal_rel(&sys, "Mini").unwrap();
    let after = term_names(&sys, &mini);
    assert_eq!(
        before,
        after,
        "Mini (shared only) now reads {mini} = {after:?}; capture {res:?}\n{}",
        text(&sys)
    );
}

fn repo_files(sys: &FakeSystem) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in [
        "files/home",
        "files/profiles/work",
        "files/profiles/dev",
        "files/machines/Air",
    ] {
        let dir = Path::new("/repo").join(d);
        for rel in heimr::system::System::list_files(sys, &dir).unwrap_or_default() {
            out.push((
                format!("{d}/{}", rel.display()),
                sys.file_text(&dir.join(&rel)).unwrap_or_default(),
            ));
        }
    }
    out
}

#[test]
fn one_capture_reaches_what_a_second_one_would() {
    let config = "[profile.work]\n\n[profile.dev]\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\", \"work\"]\n";
    let sys = setup_as("Air", config);
    sys.add_dir(Path::new("/repo/files/home"));
    sys.add_file(
        Path::new("/repo/files/machines/Air/.gitconfig"),
        b"Air v2\n",
    );
    sys.add_file(
        Path::new("/repo/files/profiles/dev/.gitconfig"),
        b"dev v0\n",
    );
    sys.add_file(
        Path::new("/repo/files/profiles/work/.gitconfig"),
        b"work v1\n",
    );
    let copies = ["machines/Air", "profiles/dev", "profiles/work"];
    committed(&sys, &copies.map(|c| format!("files/{c}/.gitconfig")));
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::apply(
        &ctx,
        &mut state,
        Some("files"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let mut seen = Vec::new();
    for _ in 0..2 {
        let (ctx, mut state) = load_as(&sys, "Air");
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
        seen.push((repo_files(&sys), text(&sys)));
    }
    assert_eq!(
        seen[0], seen[1],
        "the second capture changed the repository again"
    );
    assert_eq!(
        seen[0].0,
        vec![("files/home/.gitconfig".to_string(), "Air v2\n".to_string())],
        "Pro uses the shared layer, so once the hidden copy in profile:dev has been removed, profile:work can go too"
    );
}

#[test]
fn a_second_wallpaper_capture_keeps_the_file_name() {
    let config = "[profile.work]\n\n[machine.Air]\nprofiles = [\"work\"]\nwallpaper = { source = \"file\", path = \"files/wallpaper/lake.jpg\" }\n";
    let sys = setup_as("Air", config);
    sys.add_file(Path::new("/repo/files/wallpaper/lake.jpg"), b"IMG v1");
    sys.add_file(
        Path::new("/Users/test/Pictures/heimr/lake.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00PIC v0",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/Users/test/Pictures/heimr/lake.jpg\n/Users/test/Pictures/heimr/peak.png\n",
    );
    let mut seen = Vec::new();
    for _ in 0..2 {
        let (ctx, mut state) = load_as(&sys, "Air");
        commands::capture_to(
            &ctx,
            &mut state,
            Some("wallpaper"),
            None,
            CaptureOptions::default()
                .all(true)
                .to(Some("profile:work"))
                .yes(true),
        )
        .unwrap();
        seen.push(text(&sys));
    }
    assert_eq!(seen[0], seen[1]);
    assert!(
        seen[0].contains("files/wallpaper/lake.work.jpg"),
        "{}",
        seen[0]
    );
}

fn app_of(sys: &FakeSystem, m: &str, app: &str) -> Option<(String, Vec<(String, String)>)> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).ok()?;
    d.apps.get(app).map(|a| {
        (
            a.domain.clone(),
            a.values
                .iter()
                .map(|(k, v)| (k.clone(), v.to_string()))
                .collect(),
        )
    })
}

fn capture_as(
    sys: &FakeSystem,
    me: &str,
    area: Option<&str>,
    filter: Option<&str>,
    options: CaptureOptions,
) -> Result<i32, String> {
    let (ctx, mut state) = load_as(sys, me);
    commands::capture_to(&ctx, &mut state, area, filter, options.yes(true))
        .map_err(|e| format!("{e:#}"))
}

#[test]
fn an_app_domain_written_for_a_third_mac_never_overrides_another_macs_domain() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Air.apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[machine.Air.apps.Stats.values]\nk = 1\n\n[machine.Pro]\nprofiles = [\"beta\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.beta.apps.Stats]\ndomain = \"eu.exelban.Stats.beta\"\n\n[profile.beta.apps.Stats.values]\nother = 5\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("k", int(2))]),
    );
    let (_, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:1".into());
    state.save(&sys).unwrap();
    let before = app_of(&sys, "Pro", "Stats");
    let res = capture_as(
        &sys,
        "Air",
        Some("apps"),
        None,
        CaptureOptions::default().all(true).to(Some("profile:work")),
    );
    let after = app_of(&sys, "Pro", "Stats");
    assert_eq!(
        before.as_ref().map(|b| b.0.clone()),
        after.as_ref().map(|a| a.0.clone()),
        "Pro's Stats domain changed (its value `other` now goes to another app); capture {res:?}\nPro before {before:?}\nPro after  {after:?}\n{}",
        text(&sys)
    );
}

#[test]
fn an_app_capture_into_a_profile_goes_through_when_another_mac_has_its_own_domain() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Air.apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[machine.Air.apps.Stats.values]\nk = 1\n\n[machine.Pro]\nprofiles = [\"beta\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[machine.Mini.apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[profile.beta.apps.Stats]\ndomain = \"eu.exelban.Stats.beta\"\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("k", int(2))]),
    );
    let (_, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:1".into());
    state.save(&sys).unwrap();
    let res = capture_as(
        &sys,
        "Air",
        Some("apps"),
        None,
        CaptureOptions::default().all(true).to(Some("profile:work")),
    );
    assert!(
        res.is_ok(),
        "Pro and Mini use profile:work; each receives k = 2 in the domain it already has, yet: {}",
        res.unwrap_err()
    );
    assert_eq!(
        app_of(&sys, "Pro", "Stats").unwrap().0,
        "eu.exelban.Stats.beta"
    );
}

#[test]
fn a_mode_captured_into_its_own_layer_is_not_refused() {
    use heimr::system::System;
    let config = "[profile.work]\n\n[profile.dev.files.mode]\n\".ssh/config\" = \"600\"\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n";
    let sys = setup_as("Air", config);
    sys.add_dir(Path::new("/repo/files/home"));
    sys.add_file(
        Path::new("/repo/files/profiles/work/.ssh/config"),
        b"Host work\n",
    );
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host work\n",
        Some(0o600),
    )
    .unwrap();
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.repo_canon());
    }
    state.save(&sys).unwrap();
    sys.write(
        Path::new("/Users/test/.ssh/config"),
        b"Host work\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].status, Status::Capture, "{:?}", rows[0].entry);
    let res = capture_as(&sys, "Air", Some("files"), None, CaptureOptions::default());
    assert!(
        res.is_ok(),
        "the mode came from profile:dev and goes back there; Mini uses profile:dev and receives this Mac's 644, yet: {}",
        res.unwrap_err()
    );
}

fn big_packages_config(n: usize, keys: usize) -> String {
    let mut s = String::new();
    s.push_str("[packages]\nformulae = [");
    for i in 0..n {
        s.push_str(&format!("\"f{i}\", "));
    }
    s.push_str("]\n\n[defaults.\"dev.big\"]\n");
    for i in 0..keys {
        s.push_str(&format!("k{i} = {i}\n"));
    }
    s.push_str("\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Studio]\nprofiles = [\"home\", \"work\"]\n\n[profile.work]\n\n[profile.dev]\n\n[profile.home]\n");
    s
}

#[test]
fn moving_many_packages_stays_fast() {
    let n: usize = 400;
    let k: usize = 3000;
    let sys = setup_as("Air", &big_packages_config(n, k));
    let names: Vec<String> = (0..n).map(|i| format!("f{i}")).collect();
    brew(&sys, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let t = cpu_seconds();
    let res = capture_as(
        &sys,
        "Air",
        Some("packages"),
        None,
        CaptureOptions::default()
            .to(Some("profile:dev"))
            .move_in_sync(true),
    );
    let el = cpu_seconds() - t;
    assert!(res.is_ok(), "{res:?}");
    assert!(el < 30.0, "moving {n} packages took {el:.1} s");
}

fn raw_value(sys: &FakeSystem, m: &str, domain: &str, key: &str) -> Option<String> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap();
    heimr::areas::entry_value(
        &d,
        &heimr::model::EntryId::Default {
            host: false,
            domain: domain.into(),
            key: key.into(),
        },
    )
}

#[test]
fn an_absent_key_does_not_start_deleting_it_on_a_mac_that_never_managed_it() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Air.defaults.\"dev.t\"]\nk = 5\n\n[machine.Pro]\nprofiles = [\"base\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.base.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (_, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:5".into());
    state.save(&sys).unwrap();
    let mini_before = raw_value(&sys, "Mini", "dev.t", "k");
    let pro_before = raw_value(&sys, "Pro", "dev.t", "k");
    let res = capture_as(
        &sys,
        "Air",
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().to(Some("profile:work")),
    );
    let mini_after = raw_value(&sys, "Mini", "dev.t", "k");
    let pro_after = raw_value(&sys, "Pro", "dev.t", "k");
    assert!(res.is_ok(), "{res:?}");
    assert_eq!(pro_before, pro_after);
    assert_eq!(
        mini_before, mini_after,
        "Mini never managed k; Pro already resets it in profile:base. Recording a reset in profile:work makes heimr delete k on Mini\n{}",
        text(&sys)
    );
}

#[test]
fn a_shield_that_passes_the_value_through_is_not_said_to_keep_the_old_value() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air]\nprofiles = [\"home\", \"dev\"]\n\n[machine.Air.defaults_reset]\n\"dev.t\" = [\"-k\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"home\"]\n\n[profile.home]\n\n[profile.dev.defaults_reset]\n\"dev.t\" = [\"k\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(raw_value(&sys, "Air", "dev.t", "k").as_deref(), Some("1"));
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (_, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:1".into());
    state.save(&sys).unwrap();
    let notes = capture_notes(
        &sys,
        "Air",
        "defaults",
        Some("dev.t/k"),
        Some(Layer::Profile("home".into())),
    );
    let res = capture_as(
        &sys,
        "Air",
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().to(Some("profile:home")),
    );
    assert!(res.is_ok(), "{res:?}");
    let air = raw_value(&sys, "Air", "dev.t", "k");
    assert!(
        !(air.as_deref() == Some("3") && notes.contains("so this Mac keeps its value")),
        "Air now resolves {air:?} (the captured value), yet the note says:\n{notes}"
    );
}

fn big_defaults_config(n: usize) -> String {
    let mut s = String::new();
    s.push_str("[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Studio]\nprofiles = [\"home\", \"work\"]\n\n[profile.work]\n\n[profile.home]\n\n");
    s.push_str("[packages]\nformulae = []\n\n[defaults.\"dev.p\"]\n");
    for i in 0..n {
        s.push_str(&format!("k{i} = 1\n"));
    }
    s.push_str("\n[profile.dev.defaults.\"dev.p\"]\n");
    for i in 0..n {
        s.push_str(&format!("k{i} = 2\n"));
    }
    s
}

#[test]
fn capturing_many_defaults_stays_fast() {
    let n: usize = 1000;
    let sys = setup_as("Air", &big_defaults_config(n));
    let mut d = Dictionary::new();
    for i in 0..n {
        d.insert(format!("k{i}"), int(2));
    }
    sys.set_plist("defaults export dev.p -", &Value::Dictionary(d.clone()));
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.repo_canon());
    }
    state.save(&sys).unwrap();
    for i in 0..n {
        d.insert(format!("k{i}"), int(9));
    }
    sys.set_plist("defaults export dev.p -", &Value::Dictionary(d));
    let t = cpu_seconds();
    let res = capture_as(
        &sys,
        "Air",
        Some("defaults"),
        None,
        CaptureOptions::default().all(true).to(Some("profile:work")),
    );
    let el = cpu_seconds() - t;
    assert!(res.is_ok(), "{res:?}");
    assert!(el < 30.0, "capture of {n} defaults took {el:.1} s");
}

#[test]
fn a_plain_app_capture_is_not_refused_because_one_mac_runs_a_beta() {
    let config = "[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\nk = 1\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Pro.apps.Stats]\ndomain = \"eu.exelban.Stats.beta\"\n\n[machine.Mini]\n\n[profile.work]\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("k", int(2))]),
    );
    let (_, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:1".into());
    state.save(&sys).unwrap();
    let res = capture_as(&sys, "Air", Some("apps"), None, CaptureOptions::default());
    assert!(
        res.is_ok(),
        "k = 2 goes to shared, where it came from; every Mac keeps its own Stats domain, yet: {}",
        res.unwrap_err()
    );
}

#[test]
fn capturing_many_app_values_stays_fast() {
    let apps: usize = 100;
    let keys: usize = 5;
    let mut s = String::from("[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Studio]\nprofiles = [\"home\", \"work\"]\n\n[profile.work]\n\n[profile.home]\n\n[profile.dev]\n");
    for a in 0..apps {
        s.push_str(&format!(
            "\n[apps.A{a}]\ndomain = \"dev.app{a}\"\n\n[apps.A{a}.values]\n"
        ));
        for k in 0..keys {
            s.push_str(&format!("k{k} = 1\n"));
        }
    }
    let sys = setup_as("Air", &s);
    for a in 0..apps {
        let mut d = Dictionary::new();
        for k in 0..keys {
            d.insert(format!("k{k}"), int(1));
        }
        sys.set_plist(
            &format!("defaults export dev.app{a} -"),
            &Value::Dictionary(d),
        );
    }
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.repo_canon());
    }
    state.save(&sys).unwrap();
    for a in 0..apps {
        let mut d = Dictionary::new();
        for k in 0..keys {
            d.insert(format!("k{k}"), int(2));
        }
        sys.set_plist(
            &format!("defaults export dev.app{a} -"),
            &Value::Dictionary(d),
        );
    }
    let t = cpu_seconds();
    let res = capture_as(
        &sys,
        "Air",
        Some("apps"),
        None,
        CaptureOptions::default().all(true).to(Some("profile:work")),
    );
    let el = cpu_seconds() - t;
    assert!(res.is_ok(), "{res:?}");
    assert!(
        el < 10.0,
        "capture of {} app values took {el:.1} s",
        apps * keys
    );
}

#[test]
fn an_app_override_another_mac_would_follow_is_not_kept_for_its_domain() {
    let config = "[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro.apps.Stats]\ndomain = \"eu.exelban.Stats.beta\"\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.work]\n\n[profile.dev.apps.Stats.values]\nk = 5\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("k", int(2))]),
    );
    let (_, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:5".into());
    state.save(&sys).unwrap();
    let notes = capture_notes(
        &sys,
        "Air",
        "apps",
        None,
        Some(Layer::Profile("work".into())),
    );
    let res = capture_as(
        &sys,
        "Air",
        Some("apps"),
        None,
        CaptureOptions::default().to(Some("profile:work")),
    );
    let air = app_of(&sys, "Air", "Stats");
    assert!(res.is_ok(), "{res:?}");
    assert_eq!(
        air.as_ref().and_then(|a| a.1.iter().find(|(k, _)| k == "k").map(|(_, v)| v.clone())).as_deref(),
        Some("2"),
        "profile:dev's k = 5 only matters to Pro, which uses profile:work and would get 2 there as well; notes:\n{notes}\n{}",
        text(&sys)
    );
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn chance(&mut self, p: u64) -> bool {
        self.next() % 100 < p
    }
}

const PROFILES: [&str; 3] = ["work", "dev", "home"];

const MACHINES: [&str; 4] = ["Air", "Pro", "Mini", "Studio"];

const DOMAINS: [&str; 2] = ["eu.a", "eu.b"];

fn layer(rng: &mut Rng, prefix: &str, out: &mut String, domain_bias: u64) {
    let dom = if rng.chance(domain_bias) {
        Some(DOMAINS[rng.below(2)])
    } else {
        None
    };
    let val = if rng.chance(35) {
        Some(1 + rng.below(3))
    } else {
        None
    };
    let other = if rng.chance(25) {
        Some(1 + rng.below(3))
    } else {
        None
    };
    if dom.is_some() || val.is_some() || other.is_some() {
        let _ = writeln!(out, "\n[{prefix}apps.Stats]");
        if let Some(d) = dom {
            let _ = writeln!(out, "domain = \"{d}\"");
        }
        if val.is_some() || other.is_some() {
            let _ = writeln!(out, "\n[{prefix}apps.Stats.values]");
            if let Some(v) = val {
                let _ = writeln!(out, "k = {v}");
            }
            if let Some(v) = other {
                let _ = writeln!(out, "o = {v}");
            }
        }
    }
}

fn gen(seed: u64) -> (String, i64, Option<String>) {
    let mut rng = Rng::new(seed);
    let mut out = String::new();
    layer(&mut rng, "", &mut out, 60);
    for p in PROFILES {
        let _ = writeln!(out, "\n[profile.{p}]");
        layer(&mut rng, &format!("profile.{p}."), &mut out, 30);
    }
    let n = 3 + rng.below(2);
    let mut air = Vec::new();
    for m in &MACHINES[..n] {
        let mut ps: Vec<&str> = PROFILES
            .iter()
            .copied()
            .filter(|_| rng.chance(55))
            .collect();
        for i in (1..ps.len()).rev() {
            let j = rng.below(i + 1);
            ps.swap(i, j);
        }
        if *m == "Air" {
            air = ps.clone();
        }
        let items: Vec<String> = ps.iter().map(|p| format!("\"{p}\"")).collect();
        let _ = writeln!(out, "\n[machine.{m}]\nprofiles = [{}]", items.join(", "));
        layer(&mut rng, &format!("machine.{m}."), &mut out, 30);
    }
    let mut chain = vec!["shared".to_string()];
    chain.extend(air.iter().map(|p| format!("profile:{p}")));
    chain.push("machine:Air".into());
    let to = if rng.chance(30) {
        None
    } else {
        Some(chain[rng.below(chain.len())].clone())
    };
    (out, 4 + rng.below(3) as i64, to)
}

fn app(text: &str, m: &str) -> Option<(String, Option<String>, Option<String>)> {
    let c = heimr::config::Config::parse(text).ok()?;
    let d = c.desired_for(m).ok()?;
    let a = d.apps.get("Stats")?;
    Some((
        a.domain.clone(),
        a.values.get("k").map(|v| v.to_string()),
        a.values.get("o").map(|v| v.to_string()),
    ))
}

#[test]
fn app_captures_keep_other_macs_domains_and_are_not_refused_for_domains_alone() {
    let cases: u64 = if cfg!(debug_assertions) { 2000 } else { 20000 };
    let mut changed_domain = Vec::new();
    let mut domain_only_refusals = Vec::new();
    for seed in 1..=cases {
        let (config, macv, to) = gen(seed);
        let Ok(c) = heimr::config::Config::parse(&config) else {
            continue;
        };
        if c.machine_names().iter().any(|m| c.desired_for(m).is_err()) {
            continue;
        }
        let Some((air_dom, air_k, _)) = app(&config, "Air") else {
            continue;
        };
        if air_k.is_none() {
            continue;
        }
        let sys = FakeSystem::new("Air");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        let mut d = Dictionary::new();
        d.insert("k".into(), Value::Integer(macv.into()));
        sys.set_plist(
            &format!("defaults export {air_dom} -"),
            &Value::Dictionary(d),
        );
        let ctx = Ctx::load(
            &sys,
            Some(PathBuf::from("/repo")),
            Some("Air".into()),
            Some(PathBuf::from("/state.json")),
        )
        .unwrap();
        let mut state = State::load(&sys, &ctx.state_path).unwrap();
        state.set("apps/Stats/k", format!("i:{}", air_k.unwrap()));
        state.save(&sys).unwrap();
        let before: Vec<_> = c
            .machine_names()
            .iter()
            .map(|m| (m.clone(), app(&config, m)))
            .collect();
        let res = commands::capture_to(
            &ctx,
            &mut state,
            Some("apps"),
            Some("Stats/k"),
            CaptureOptions::default().to(to.as_deref()).yes(true),
        );
        let after_text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
        match res {
            Ok(_) => {
                for (m, b) in &before {
                    if m == "Air" {
                        continue;
                    }
                    let a = app(&after_text, m);
                    if b.as_ref().map(|x| &x.0) != a.as_ref().map(|x| &x.0)
                        && b.is_some()
                        && changed_domain.len() < 3
                    {
                        changed_domain.push(format!("seed {seed} to {to:?}: {m} {b:?} -> {a:?}\n{config}\n--- after ---\n{after_text}"));
                    }
                }
            }
            Err(e) => {
                let msg = format!("{e:#}");
                let mine = format!("{macv} in ");
                let lines: Vec<&str> = msg.lines().filter(|l| l.contains(" would get ")).collect();
                if !lines.is_empty()
                    && lines.iter().all(|l| {
                        l.split(" would get ")
                            .nth(1)
                            .map(|r| r.starts_with(&mine))
                            .unwrap_or(false)
                    })
                    && domain_only_refusals.len() < 3
                {
                    domain_only_refusals.push(format!("seed {seed} to {to:?}: {msg}\n{config}"));
                }
            }
        }
    }
    assert!(
        changed_domain.is_empty() && domain_only_refusals.is_empty(),
        "{}\n{}",
        changed_domain.join("\n"),
        domain_only_refusals.join("\n")
    );
}

#[test]
fn a_mac_without_its_own_section_keeps_working_after_another_captured_here() {
    let sys = setup_as("Air", "[defaults.\"com.apple.dock\"]\ntilesize = 40\n");
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(48))]),
    );
    {
        let (ctx, mut state) = load_as(&sys, "Air");
        state.set("defaults/com.apple.dock/tilesize", "i:40".into());
        state.save(&sys).unwrap();
        commands::capture_to(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            CaptureOptions::default().to(Some("here")).yes(true),
        )
        .unwrap();
    }
    assert!(text(&sys).contains("[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48"));
    let mini = FakeSystem::new("Mini");
    mini.add_file(Path::new("/repo/heimr.toml"), text(&sys).as_bytes());
    mini.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(48))]),
    );
    let ctx = Ctx::load(
        &mini,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/state-Mini.json")),
    )
    .expect("ctx");
    let state = State::load(&mini, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows.len(), 1, "Mini still sees the shared layer");
    assert!(commands::problems(&ctx).unwrap().is_empty());
}

#[test]
fn to_shared_on_an_overridden_entry_points_at_move() {
    let sys = setup_as("Air", "[machine.Air.defaults.\"dev.test\"]\nk = 2\n\n[machine.Mini]\n\n[defaults.\"dev.test\"]\nk = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(
        text(&sys).contains("k = 2\n\n[machine.Mini]"),
        "nothing moved without --move"
    );
}

#[test]
fn clearing_a_profile_override_names_the_profile() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.work.defaults.\"dev.test\"]\nk = 2\n\n[defaults.\"dev.test\"]\nk = 1\n");
    sys.set_plist("defaults export dev.test -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.test/k", "i:2".into());
    let areas = heimr::areas::all();
    let defaults = areas
        .iter()
        .find(|a| a.kind() == heimr::areas::AreaKind::Defaults)
        .unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let entries: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
    let mut doc = ctx.load_doc().unwrap();
    let done = defaults
        .capture(
            &ctx,
            &mut doc,
            &entries,
            Some(&heimr::tomlutil::Layer::Shared),
        )
        .unwrap();
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("applies on this Mac and on Mini")),
        "{:?}",
        done.notes
    );
}

fn tile(path: &str) -> Value {
    dict(&[
        ("tile-type", Value::String("file-tile".into())),
        (
            "tile-data",
            dict(&[(
                "file-data",
                dict(&[
                    ("_CFURLString", Value::String(format!("file://{path}/"))),
                    ("_CFURLStringType", int(15)),
                ]),
            )]),
        ),
    ])
}

#[test]
fn capture_bootstraps_areas_the_repo_does_not_declare_yet() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            (
                "persistent-apps",
                Value::Array(vec![tile("/Applications/Safari.app")]),
            ),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[("AppleInterfaceStyle", Value::String("Dark".into()))]),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![Value::String(
                "/System/Library/CoreServices/Menu Extras/Bluetooth.menu".into(),
            )]),
        )]),
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Sonoma.heic\n",
    );
    sys.set_plist(
        "defaults export com.apple.Terminal -",
        &dict(&[
            (
                "Window Settings",
                dict(&[("Basic", dict(&[("name", Value::String("Basic".into()))]))]),
            ),
            ("Default Window Settings", Value::String("Basic".into())),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, None, None).unwrap();
    for area in ["dock", "appearance", "menubar", "wallpaper", "terminal"] {
        assert!(
            rows.iter()
                .any(|r| r.entry.area().name() == area && r.status == Status::Unmanaged),
            "{area} has no unmanaged rows: {:?}",
            rows.iter()
                .map(|r| (r.entry.area(), &r.entry.label))
                .collect::<Vec<_>>()
        );
        commands::capture_to(
            &ctx,
            &mut state,
            Some(area),
            None,
            CaptureOptions::default().to(Some("here")).yes(true),
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.dock]\nleft = [\"/Applications/Safari.app\"]\nright = []"),
        "{t}"
    );
    assert!(t.contains("[machine.Air.appearance]\ndark = true"), "{t}");
    assert!(t.contains("show_extras = [\"Bluetooth\"]"), "{t}");
    assert!(
        t.contains("wallpaper = { source = \"system\", path = \"/System/Library/Desktop Pictures/Sonoma.heic\" }"),
        "{t}"
    );
    assert!(
        t.contains(
            "[machine.Air.terminal]\nplist = \"files/defaults/com.apple.Terminal.Air.plist\""
        ),
        "{t}"
    );
    assert!(sys
        .file(Path::new(
            "/repo/files/defaults/com.apple.Terminal.Air.plist"
        ))
        .is_some());
    let (ctx, state) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
    let rows = commands::collect(&ctx, &state, None, None).unwrap();
    let left: Vec<(String, Status)> = rows
        .iter()
        .filter(|r| r.status != Status::InSync)
        .map(|r| (r.entry.label.clone(), r.status))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_named_new_mac_can_still_capture_to_here() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let err = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Nick".into()),
        Some(PathBuf::from("/s.json")),
    );
    assert!(err.is_err());
    let ctx = Ctx::load_with(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Nick".into()),
        Some(PathBuf::from("/s.json")),
        true,
    )
    .expect("capture --to here may introduce the name");
    assert_eq!(ctx.machine, "Nick");
    assert!(ctx.machine_explicit);
}

#[test]
fn the_layering_note_names_who_follows() {
    use heimr::areas::{layering_notes, Done};
    use heimr::tomlutil::Layer;
    let sys = setup_as("Air", 
        "[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\", \"dev\"]\n\n[profile.work]\n\n[profile.dev]\n",
    );
    let (ctx, _) = load(&sys);
    let mut done = Done::default();
    done.notes.extend(layering_notes(
        &ctx,
        "dev.test k",
        &Layer::Profile("work".into()),
        &heimr::layers::Cleared {
            gone: vec!["profile:dev".to_string()],
            follow: vec!["Pro".to_string()],
            ..Default::default()
        },
        &[],
    ));
    let note = done.notes.join("\n");
    assert!(
        note.contains("the value from profile:work applies on this Mac and on Pro"),
        "{note}"
    );
    let mut done = Done::default();
    done.notes.extend(layering_notes(
        &ctx,
        "dev.test k",
        &Layer::Shared,
        &heimr::layers::Cleared {
            gone: vec!["profile:dev".to_string()],
            kept: vec!["profile:work".to_string()],
            follow: vec!["Mini".to_string()],
            ..Default::default()
        },
        &[],
    ));
    let note = done.notes.join("\n");
    assert!(note.contains("applies on Mini"), "{note}");
    assert!(!note.contains("applies on this Mac"), "{note}");
    assert!(note.contains("profile:work also sets it"), "{note}");
}

#[test]
fn capture_to_here_adds_the_section_even_when_nothing_differs() {
    let sys = FakeSystem::new("Pro");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/s.json")),
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default().to(Some("here")).yes(true),
    )
    .unwrap();
    assert!(text(&sys).contains("[machine.Pro]"), "{}", text(&sys));
}

#[test]
fn a_profile_other_macs_use_alone_is_kept_and_named() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"base\", \"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.base.defaults.\"dev.t\"]\nk = 1\n\n[profile.work.defaults.\"dev.t\"]\nk = 2\n");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, state) = load(&sys);
    let base = Layer::Profile("base".into());
    assert_eq!(
        ctx.clearable_above(&base),
        vec![Layer::Machine("Air".into())],
        "Mini uses work without base, so work is not cleared"
    );
    assert_eq!(
        ctx.clearable_above(&Layer::Shared),
        vec![
            Layer::Profile("base".into()),
            Layer::Profile("work".into()),
            Layer::Machine("Air".into())
        ]
    );
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let done = area("defaults")
        .capture(&ctx, &mut doc, &[&rows[0].entry], Some(&base))
        .unwrap();
    let notes = done.notes.join("\n");
    assert!(
        notes.contains("profile:work also sets it and still wins on this Mac"),
        "{notes}"
    );
    let t = doc.to_string();
    assert!(
        t.contains("[profile.base.defaults.\"dev.t\"]\nk = 3"),
        "{t}"
    );
    assert!(
        t.contains("[profile.work.defaults.\"dev.t\"]\nk = 2"),
        "{t}"
    );
}

#[test]
fn capture_checks_its_arguments_before_touching_the_repo() {
    let sys = setup_as("Air", "[machine.Mini]\n");
    let ctx = Ctx::load_with(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
        true,
    )
    .unwrap();
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    assert!(commands::capture_to(
        &ctx,
        &mut state,
        None,
        None,
        CaptureOptions::default()
            .to(Some("here"))
            .move_in_sync(true)
            .yes(true)
    )
    .is_err());
    assert!(commands::capture_to(
        &ctx,
        &mut state,
        Some("nonsense"),
        None,
        CaptureOptions::default().to(Some("here")).yes(true)
    )
    .is_err());
    assert_eq!(text(&sys), "[machine.Mini]\n");
}

#[test]
fn a_mac_keeps_its_value_when_a_kept_profile_sits_between() {
    let config = "[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.work]\n\n[profile.dev.defaults.\"dev.t\"]\nk = 1\n\n[machine.Air.defaults.\"dev.t\"]\nk = 3\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default()
            .to(Some("profile:work"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[profile.work.defaults.\"dev.t\"]\nk = 3"),
        "{t}"
    );
    assert!(t.contains("[profile.dev.defaults.\"dev.t\"]\nk = 1"), "{t}");
    assert!(
        t.contains("[machine.Air.defaults.\"dev.t\"]\nk = 3"),
        "removing it would hand this Mac the value of profile:dev: {t}"
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);

    let sys = setup_as("Air", config);
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let done = area("defaults")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    assert!(
        notes.contains("machine:Air above it remains as well"),
        "{notes}"
    );
}

const BETWEEN: &str = "[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\", \"home\", \"dev\"]\n\n[profile.work]\n\n[profile.home.defaults.\"dev.t\"]\nk = 5\n\n[profile.dev.defaults.\"dev.t\"]\nk = 2\n";

#[test]
fn clearing_never_hands_another_mac_a_third_value() {
    let sys = setup_as("Air", BETWEEN);
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(2))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let done = area("defaults")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().to(Some("profile:work")).yes(true),
    )
    .unwrap();
    let pro = resolved(&sys, "Pro", "dev.t", "k");
    assert!(
        pro == Some(toml::Value::Integer(2)) || pro == Some(toml::Value::Integer(9)),
        "Pro had 2 (profile:dev) and now resolves {pro:?} (profile:home), neither its old nor the captured value\nnotes: {notes}\n{}",
        text(&sys)
    );
}

#[test]
fn a_mode_kept_in_a_profile_above_is_named() {
    let config = format!("{TRIO}\n[profile.dev.files]\nmode = {{ \".zshrc\" = \"600\" }}\n");
    let sys = setup_as("Air", &config);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"same\n");
    heimr::system::System::write(
        &sys,
        Path::new("/Users/test/.zshrc"),
        b"same\n",
        Some(0o644),
    )
    .unwrap();
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows.len(), 1);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("files")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        Some(".zshrc"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert!(
        rows[0].status == Status::InSync || notes.contains("profile:dev"),
        "status {:?}; notes say nothing about the mode that profile:dev keeps:\n{notes}\n{}",
        rows[0].status,
        text(&sys)
    );
}

#[test]
fn an_exclusion_kept_in_a_profile_above_is_named() {
    let config = format!("{TRIO}\n[profile.dev.packages]\nformulae = [\"-jq\"]\n");
    let sys = setup_as("Air", &config);
    brew(&sys, &["jq"]);
    let (ctx, mut state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    assert_eq!(rows[0].status, Status::Unmanaged);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("packages")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        Some("jq"),
        CaptureOptions::default().to(Some("profile:work")).yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    let st = rows.first().map(|r| r.status).unwrap_or(Status::InSync);
    assert!(
        st == Status::InSync || notes.contains("profile:dev"),
        "status {:?} after capture; notes: {notes}\n{}",
        st,
        text(&sys)
    );
}

#[test]
fn a_package_listed_in_a_kept_profile_above_is_named() {
    let config = format!("{TRIO}\n[profile.dev.packages]\nformulae = [\"jq\"]\n");
    let sys = setup_as("Air", &config);
    brew(&sys, &[]);
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("packages/formula/jq", "present".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("packages")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        Some("jq"),
        CaptureOptions::default().to(Some("profile:work")).yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    let st = rows.first().map(|r| r.status).unwrap_or(Status::InSync);
    assert!(
        st == Status::InSync || notes.contains("profile:dev"),
        "status {:?} after capture; notes: {notes}\n{}",
        st,
        text(&sys)
    );
}

#[test]
fn an_unsafe_pointer_in_the_target_layer_is_refused() {
    let config = format!("{TRIO}\n[profile.work.defaults_whole]\n\"dev.w\" = \"../outside.plist\"\n\n[profile.dev.defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n");
    let sys = setup_as("Air", &config);
    sys.add_file(
        Path::new("/repo/defaults/dev.w.plist"),
        &heimr::plistutil::to_xml(&dict(&[("k", int(1))])).unwrap(),
    );
    sys.set_plist("defaults export dev.w -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    let err = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.w"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    )
    .expect_err("unsafe pointer");
    assert!(
        err.to_string().contains("not a path inside the repository"),
        "{err:#}"
    );
    let escaped: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("write") && c.contains(".."))
        .collect();
    assert!(
        escaped.is_empty(),
        "pointer_file validates only the effective pointer; the target layer's own pointer is used as is: {escaped:?}"
    );
}

#[test]
fn a_refused_capture_writes_no_repo_files() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\nprofiles = [\"gone\"]\n",
    );
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"repo version\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"mac version\n");
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set(
        "files/.zshrc",
        format!("sha256:{}", heimr::areas::files::sha256(b"repo version\n")),
    );
    let err = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .expect_err("Mini does not load");
    assert!(err.to_string().contains("nothing was saved"), "{err:#}");
    assert_eq!(
        sys.file_text(Path::new("/repo/files/home/.zshrc")).unwrap(),
        "repo version\n",
        "the error shows nothing was saved, but the repo copy was already overwritten: {err:#}"
    );
}

#[test]
fn an_absent_key_below_a_kept_profile_is_named() {
    let config = format!("{TRIO}\n[profile.work.defaults.\"dev.t\"]\nk = 1\n\n[profile.dev.defaults.\"dev.t\"]\nk = 2\n");
    let sys = setup_as("Air", &config);
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("defaults/dev.t/k", "i:2".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("defaults")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().to(Some("profile:work")).yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    let st = rows.first().map(|r| r.status).unwrap_or(Status::InSync);
    assert!(
        st == Status::InSync || notes.contains("profile:dev"),
        "status {:?}; notes: {notes}\n{}",
        st,
        text(&sys)
    );
}

#[test]
fn an_absent_app_value_below_a_kept_profile_is_named() {
    let config = format!("{TRIO}\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[profile.work.apps.Stats.values]\nk = 1\n\n[profile.dev.apps.Stats.values]\nk = 2\n");
    let sys = setup_as("Air", &config);
    sys.set_plist("defaults export eu.exelban.Stats -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:2".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("apps")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    )
    .unwrap();
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("apps"), None).unwrap();
    let st = rows.first().map(|r| r.status).unwrap_or(Status::InSync);
    assert!(
        st == Status::InSync || notes.contains("profile:dev"),
        "status {:?}; notes: {notes}\n{}",
        st,
        text(&sys)
    );
}

#[test]
fn an_absent_key_never_changes_a_mac_without_the_target() {
    let sys = FakeSystem::new("Pro");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Pro]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Air]\nprofiles = [\"dev\"]\n\n[profile.work.defaults.\"dev.t\"]\nk = true\n\n[profile.dev.defaults.\"dev.t\"]\nk = true\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Pro");
    state.set("defaults/dev.t/k", "b:true".into());
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:work"))
            .yes(true),
    )
    .unwrap();
    assert_eq!(
        resolved(&sys, "Air", "dev.t", "k"),
        Some(toml::Value::Boolean(true)),
        "Air does not use profile:work and keeps its value:\n{}",
        text(&sys)
    );
}

#[test]
fn an_absent_key_reaches_every_mac_on_the_target() {
    let sys = FakeSystem::new("Pro");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Pro]\nprofiles = [\"dev\"]\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[profile.work.defaults.\"dev.t\"]\nk = 64\n\n[profile.dev.defaults.\"dev.t\"]\nk = 48\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Pro");
    state.set("defaults/dev.t/k", "i:48".into());
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:dev"))
            .yes(true),
    )
    .unwrap();
    assert_eq!(
        resolved(&sys, "Air", "dev.t", "k"),
        None,
        "Air follows profile:dev instead of falling back to profile:work:\n{}",
        text(&sys)
    );
    assert_eq!(resolved(&sys, "Pro", "dev.t", "k"), None);
}

#[test]
fn blocked_note_names_the_deciding_layer_and_what_it_does() {
    let config = "[machine.Air]\nprofiles = [\"work\", \"dev\", \"home\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"home\"]\n\n[profile.work]\n\n[packages]\nformulae = [\"jq\"]\n\n[profile.dev.packages]\nformulae = [\"-jq\"]\n\n[profile.home.packages]\nformulae = [\"jq\"]\n";
    let sys = setup_as("Air", config);
    brew(&sys, &[]);
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("packages/formula/jq", "present".into());
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("jq")).unwrap();
    assert_eq!(rows[0].status, Status::Capture);
    let mut doc = ctx.load_doc().unwrap();
    let done = area("packages")
        .capture(
            &ctx,
            &mut doc,
            &[&rows[0].entry],
            Some(&Layer::Profile("work".into())),
        )
        .unwrap();
    let notes = done.notes.join("\n");
    assert!(
        !notes.contains("profile:dev, profile:home still lists it"),
        "profile:dev excludes jq, it does not list it:\n{notes}"
    );
}

#[test]
fn move_ignores_the_configured_capture_default() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n\n[capture]\ndock = \"machine\"\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\nright = []\n");
    sys.add_dir(Path::new("/Applications/Safari.app"));
    dock_export(&sys, &["/Applications/Safari.app"]);
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("here"))
            .move_in_sync(true)
            .yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.dock]\nleft = [\"/Applications/Safari.app\"]"),
        "{t}"
    );
}

#[test]
fn the_rest_of_a_partly_described_area_is_only_offered_to_a_person() {
    let config = "[machine.Air]\n\n[dock]\nright = []\n\n[appearance]\nscrollbars = \"Always\"\n";
    let sys = setup_as("Air", config);
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            (
                "persistent-apps",
                Value::Array(vec![tile("/Applications/Safari.app")]),
            ),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[("AppleShowScrollBars", Value::String("Always".into()))]),
    );
    let (ctx, mut state) = load(&sys);
    for area in ["dock", "appearance"] {
        let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
        assert!(rows.iter().all(|r| r.status != Status::Unmanaged));
        let options = CaptureOptions::default().all(true).yes(true);
        commands::capture_to(&ctx, &mut state, Some(area), None, options).unwrap();
    }
    assert_eq!(
        text(&sys),
        config,
        "a capture without questions takes no more"
    );
    let more = |area: &str| -> Vec<String> {
        let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
        commands::undeclared(&ctx, &rows, Some(area), None)
            .iter()
            .map(|r| r.entry.label.clone())
            .collect()
    };
    assert_eq!(more("dock"), ["Dock, left (apps)"]);
    assert_eq!(more("appearance").len(), 6, "{:?}", more("appearance"));
    assert!(!more("appearance").contains(&"appearance scrollbars".to_string()));
}

fn cpu_seconds() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let answer = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert_eq!(answer, 0);
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}
