use crate::support::{
    area, child, dict, dock_export, int, load, load_as, printed, row_status, s, setup_as, text,
    TRIO,
};
use heimr::areas::Area;
use heimr::commands::{ApplyOptions, CaptureOptions, Side, StatusOptions};
use heimr::edit::DockPlace;
use heimr::fake::FakeSystem;
use heimr::model::DockSide;
use heimr::model::{Status, Val};
use heimr::system::System;
use heimr::{commands, edit};
use plist::{Dictionary, Value};
use std::path::Path;

fn status_of(sys: &FakeSystem, area: &str, key: &str) -> (Status, String) {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    let r = rows
        .iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"));
    (
        r.status,
        format!(
            "repo {:?} mac {:?} last {:?}",
            r.entry.repo,
            r.entry.mac,
            state.get(key)
        ),
    )
}

#[test]
fn dock_add_right_after_a_capture_still_plans_the_addition() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n",
    );
    for a in [
        "/Applications/Safari.app",
        "/Applications/Mail.app",
        "/Applications/Notes.app",
    ] {
        sys.add_dir(Path::new(a));
    }
    dock_export(&sys, &["/Applications/Safari.app"]);
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("dock"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::capture_to(
            &ctx,
            &mut state,
            Some("dock"),
            None,
            CaptureOptions::default().yes(true),
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(t.contains("Mail.app"), "capture wrote the Mac's Dock: {t}");
    {
        let (ctx, mut state) = load(&sys);
        heimr::edit::dock_add(
            &ctx,
            &mut state,
            "/Applications/Notes.app",
            DockPlace::default(),
            None,
        )
        .unwrap();
    }
    let (after, detail) = status_of(&sys, "dock", "dock/left");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let plain_apply = commands::selection(&rows, Side::Repo, false, None);
    assert_eq!(
        after,
        Status::Apply,
        "dock add right after a capture: {detail}; a plain `heimr apply dock` takes {} entries",
        plain_apply.len()
    );
}

#[test]
fn dock_add_and_remove_remember_a_list_the_mac_already_has() {
    let [safari, mail, notes] =
        ["Safari", "Mail", "Notes"].map(|a| format!("/Applications/{a}.app"));
    let (one, two) = (vec![safari.as_str()], vec![safari.as_str(), mail.as_str()]);
    for (before, after) in [(&one, &two), (&two, &one)] {
        let sys = setup_as(
            "Air",
            &format!("[machine.Air]\n\n[dock]\nleft = {before:?}\n"),
        );
        for app in [&safari, &mail, &notes] {
            sys.add_dir(Path::new(app));
        }
        dock_export(&sys, before);
        let (ctx, mut state) = load(&sys);
        let options = StatusOptions::default();
        commands::status(&ctx, &mut state, Some("dock"), None, options).unwrap();
        dock_export(&sys, after);
        if after.len() > before.len() {
            heimr::edit::dock_add(&ctx, &mut state, &mail, DockPlace::default(), None).unwrap();
        } else {
            heimr::edit::dock_remove(&ctx, &mut state, "Mail", None).unwrap();
        }
        assert_eq!(status_of(&sys, "dock", "dock/left").0, Status::InSync);
        let mut next = after.clone();
        next.push(&notes);
        dock_export(&sys, &next);
        let (now, detail) = status_of(&sys, "dock", "dock/left");
        assert_eq!(now, Status::Capture, "{detail}");
    }
}

fn url_tile(url: &str, tile_type: &str) -> Value {
    dict(&[
        ("tile-type", Value::String(tile_type.into())),
        (
            "tile-data",
            dict(&[(
                "file-data",
                dict(&[
                    ("_CFURLString", Value::String(url.into())),
                    ("_CFURLStringType", Value::Integer(15.into())),
                ]),
            )]),
        ),
    ])
}

fn imported(sys: &FakeSystem) -> Vec<(String, String)> {
    let written = sys
        .removed_file(Path::new("/tmp/heimr-dock.plist"))
        .expect("the dock plist heimr imported");
    Value::from_reader(std::io::Cursor::new(written))
        .unwrap()
        .into_dictionary()
        .unwrap()
        .get("persistent-others")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|t| {
            let d = t.as_dictionary().unwrap();
            let url = d
                .get("tile-data")
                .and_then(Value::as_dictionary)
                .and_then(|d| d.get("file-data"))
                .and_then(Value::as_dictionary)
                .and_then(|d| d.get("_CFURLString"))
                .and_then(Value::as_string)
                .unwrap_or("?")
                .to_string();
            let kind = d
                .get("tile-type")
                .and_then(Value::as_string)
                .unwrap_or("?")
                .to_string();
            (kind, url)
        })
        .collect()
}

#[test]
fn a_folder_tile_on_an_unmounted_share_keeps_its_folder_url() {
    let sys = FakeSystem::new("Air");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[dock]\nright = [\"/Volumes/NAS/Projects\", \"~/Downloads\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            (
                "persistent-others",
                Value::Array(vec![url_tile(
                    "file:///Volumes/NAS/Projects/",
                    "directory-tile",
                )]),
            ),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let tiles = imported(&sys);
    assert_eq!(
        tiles[0],
        (
            "directory-tile".to_string(),
            "file:///Volumes/NAS/Projects/".to_string()
        ),
        "the reused folder tile was rewritten: {tiles:?}"
    );
}

#[test]
fn the_home_folder_is_a_valid_dock_entry() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/Downloads\", \"~\"]\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().all(|p| !p.contains("dock entry")),
        "{problems:?}"
    );
}

#[test]
fn a_dock_path_with_a_second_slash_stays_in_the_home_folder() {
    use heimr::areas::dock::{build_tile, tile_to_spec};
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_dir(Path::new("/Users/test/Shots"));
    let home = Path::new("/Users/test");
    let tile = build_tile("~//Shots", true, &sys, home).unwrap();
    assert_eq!(tile_to_spec(&tile, home), "~/Shots");
}

#[test]
fn a_dock_tile_on_an_unmounted_volume_is_kept() {
    use heimr::areas::dock::build_tile;
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/Downloads\", \"/Volumes/Backup/notes\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let tiles: Vec<Value> = ["~/Downloads", "/Volumes/Backup/notes"]
        .iter()
        .map(|s| build_tile(s, true, &sys, Path::new("/Users/test")).unwrap())
        .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            ("persistent-others", Value::Array(tiles)),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(
        rows[0].status,
        heimr::model::Status::InSync,
        "{:?}",
        rows[0].entry
    );
    state.set("dock/right", rows[0].entry.repo_canon());
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(
        !sys.called("defaults import"),
        "nothing to rebuild: {:?}",
        sys.calls()
    );
}

#[test]
fn an_adopted_dock_remembers_what_the_mac_had() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            (
                "persistent-apps",
                Value::Array(vec![url_tile(
                    "file:///Applications/Safari.app/",
                    "file-tile",
                )]),
            ),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        CaptureOptions::default().to(Some("here")).yes(true),
    )
    .unwrap();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert!(rows.iter().all(|r| r.status == Status::InSync));
    commands::remember_in_sync(&rows, &mut state);
    assert_eq!(
        state.get("dock/left"),
        Some("list:/Applications/Safari.app")
    );
    assert_eq!(state.get("dock/right"), Some("list:"));
}

#[test]
fn dock_remove_takes_one_entry_at_a_time() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[dock]\nleft = [\"spacer:small\", \"/Applications/A.app\", \"spacer:small\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_remove(&ctx, &mut state, "spacer:small", None).unwrap();
    let t = text(&sys);
    assert!(
        t.contains("left = [\"spacer:small\", \"/Applications/A.app\"]"),
        "{t}"
    );
}

#[test]
fn dock_remove_tells_paths_with_a_slash_at_the_end_apart() {
    for needle in ["~/Movies", "~/Movies/", "Movies"] {
        let sys = setup_as(
            "Air",
            "[machine.Air]\n\n[dock]\nright = [\"/Volumes/Data/Downloads/\", \"/Volumes/Data/Movies/\"]\n",
        );
        let (ctx, mut state) = load(&sys);
        heimr::edit::dock_remove(&ctx, &mut state, needle, None).unwrap();
        let t = text(&sys);
        assert!(
            t.contains("right = [\"/Volumes/Data/Downloads/\"]"),
            "{needle}: {t}"
        );
    }
}

#[test]
fn a_dock_override_that_matches_the_layer_below_disappears() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/A.app\"]\n",
    );
    sys.set_plist("defaults export com.apple.dock -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/B.app",
        DockPlace::default(),
        Some("here"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air.dock]\nleft = [\"/Applications/A.app\", \"/Applications/B.app\"]"),
        "{t}"
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_remove(&ctx, &mut state, "B", Some("here")).unwrap();
    let t = text(&sys);
    assert!(!t.contains("[machine.Air.dock]"), "{t}");
    assert!(
        t.contains("[dock]\nleft = [\"/Applications/A.app\"]"),
        "{t}"
    );
}

const DOCK: &str = "defaults export com.apple.dock -";

#[test]
fn dock_edits_start_from_the_target_layer() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Air.dock]\nleft = [\"/Applications/Mine.app\"]\n\n[dock]\nleft = [\"/Applications/A.app\"]\nright = [\"~/Downloads\", \"/Volumes/Data/Downloads\"]\n");
    sys.set_plist(DOCK, &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/B.app",
        DockPlace::default(),
        Some("shared"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[dock]\nleft = [\"/Applications/A.app\", \"/Applications/B.app\"]"),
        "{t}"
    );
    assert!(
        t.contains("[machine.Air.dock]\nleft = [\"/Applications/Mine.app\"]"),
        "{t}"
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_remove(&ctx, &mut state, "~/Downloads", Some("shared")).unwrap();
    assert!(
        text(&sys).contains("right = [\"/Volumes/Data/Downloads\"]"),
        "{}",
        text(&sys)
    );
}

#[test]
fn a_profile_dock_list_is_never_collapsed_for_other_macs() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"dev\", \"work\"]\n\n[profile.dev.dock]\nleft = [\"/B.app\"]\n\n[profile.work.dock]\nleft = [\"/A.app\", \"/X.app\"]\n\n[dock]\nleft = [\"/A.app\"]\n");
    sys.set_plist(DOCK, &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_remove(&ctx, &mut state, "/X.app", Some("profile:work")).unwrap();
    assert!(
        text(&sys).contains("[profile.work.dock]\nleft = [\"/A.app\"]"),
        "{}",
        text(&sys)
    );
}

#[test]
fn an_emptied_commented_machine_dock_is_not_an_override() {
    let sys = setup_as("Air", "[machine.Air]\n\n# Air keeps its own Dock\n[machine.Air.dock]\n\n[dock]\nleft = [\"/A.app\"]\n");
    assert_eq!(
        dock_of(&sys, "Air"),
        (vec!["/A.app".to_string()], Vec::new())
    );
}

#[test]
fn dock_edits_go_to_the_layer_that_decides_the_side() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"work\"]\n\n[profile.work.dock]\nleft = [\"/W.app\"]\n\n[dock]\nleft = [\"/A.app\"]\nright = [\"~/Downloads\"]\n");
    sys.set_plist("defaults export com.apple.dock -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(&ctx, &mut state, "/B.app", DockPlace::default(), None).unwrap();
    let t = text(&sys);
    assert!(
        t.contains("[profile.work.dock]\nleft = [\"/W.app\", \"/B.app\"]"),
        "the profile decides the left side here: {t}"
    );
    assert!(t.contains("[dock]\nleft = [\"/A.app\"]"), "{t}");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "~/Documents",
        DockPlace::default().side(DockSide::Right),
        None,
    )
    .unwrap();
    assert!(
        text(&sys).contains("right = [\"~/Downloads\", \"~/Documents\"]"),
        "only the shared layer sets the right side: {}",
        text(&sys)
    );
}

#[test]
fn dock_remove_only_edits_the_layer_that_decides_the_side() {
    let config = format!("{TRIO}\n[dock]\nleft = [\"/Applications/A.app\", \"/Applications/Safari.app\"]\nright = [\"~/Downloads\"]\n\n[machine.Air.dock]\nleft = [\"/Applications/A.app\"]\n");
    let sys = setup_as("Air", &config);
    sys.set_plist("defaults export com.apple.dock -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    let r = heimr::edit::dock_remove(&ctx, &mut state, "Safari", None);
    let t = text(&sys);
    assert!(
        r.is_err() && t.contains("left = [\"/Applications/A.app\", \"/Applications/Safari.app\"]"),
        "the left side of this Mac is decided by machine:Air, which has no Safari; dock remove went to {:?} and edited shared's left side, which Mini and Pro use:\n{t}",
        r
    );
}

fn dock_of(sys: &FakeSystem, m: &str) -> (Vec<String>, Vec<String>) {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap().dock.unwrap_or_default();
    (d.left.unwrap_or_default(), d.right.unwrap_or_default())
}

#[test]
fn dock_remove_prefers_an_exact_match_on_either_side() {
    let config = "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Downloads.app\"]\nright = [\"~/Downloads\"]\n";
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export com.apple.dock -", &dict(&[]));
    let (ctx, mut state) = load_as(&sys, "Air");
    let _ = heimr::edit::dock_remove(&ctx, &mut state, "~/Downloads", None);
    let (left, right) = dock_of(&sys, "Air");
    assert!(
        left == vec!["/Applications/Downloads.app".to_string()] && right.is_empty(),
        "asked to remove ~/Downloads (exact on the right); left {left:?} right {right:?}"
    );
}

#[test]
fn percent_decoding_never_panics() {
    use heimr::areas::dock::percent_decode;
    assert_eq!(percent_decode("a%20b"), "a b");
    assert_eq!(percent_decode("%C3%A4"), "ä");
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("%é"), "%é");
    assert_eq!(percent_decode("%zz"), "%zz");
}

#[test]
fn percent_decoding_with_multibyte_neighbors() {
    use heimr::areas::dock::percent_decode;
    assert_eq!(percent_decode("%aé"), "%aé");
    assert_eq!(percent_decode("é%"), "é%");
}

#[test]
fn names_have_one_composed_and_one_decomposed_form() {
    use heimr::unicode::{composed, decomposed, same};
    for (short, long) in [
        ("", ""),
        ("Mail", "Mail"),
        ("B\u{fc}ro \u{fc}", "Bu\u{308}ro u\u{308}"),
        ("Gr\u{f6}\u{df}e.app", "Gro\u{308}\u{df}e.app"),
        ("\u{1ead}c", "a\u{323}\u{302}c"),
        (
            "\u{d55c}\u{ae00}",
            "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}",
        ),
        ("\u{e9}\0\u{65e5}\u{672c}", "e\u{301}\0\u{65e5}\u{672c}"),
    ] {
        assert_eq!(composed(long), short);
        assert_eq!(composed(short), short);
        assert_eq!(decomposed(short), long);
        assert!(same(short, long));
    }
    assert!(!same("Bu\u{308}ro", "Buro"));
}

#[test]
fn dock_add_for_this_mac_writes_only_the_changed_side() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\nright = [\"~/Downloads\"]\n");
    sys.add_dir(Path::new("/Applications/Mail.app"));
    dock_export(&sys, &["/Applications/Safari.app"]);
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Mail.app",
        DockPlace::default(),
        Some("here"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("[machine.Air.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n"), "{t}");
    assert!(!t.contains("[machine.Air.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\nright"), "{t}");
    let d = heimr::config::Config::parse(&t)
        .unwrap()
        .desired_for("Air")
        .unwrap();
    assert_eq!(d.dock.unwrap().right, Some(vec!["~/Downloads".to_string()]));
}

#[test]
fn dock_apply_keeps_tiles_it_cannot_rebuild() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"other:url-tile\", \"~/Downloads\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let mut url_tile = Dictionary::new();
    url_tile.insert("tile-type".into(), Value::String("url-tile".into()));
    url_tile.insert(
        "tile-data".into(),
        dict(&[("url", Value::String("https://x".into()))]),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            (
                "persistent-others",
                Value::Array(vec![Value::Dictionary(url_tile)]),
            ),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "only the declared side is managed: {:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    let written = sys
        .removed_file(Path::new("/tmp/heimr-dock.plist"))
        .unwrap();
    let v = Value::from_reader(std::io::Cursor::new(written)).unwrap();
    let others = v
        .as_dictionary()
        .unwrap()
        .get("persistent-others")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(others.len(), 2);
    assert_eq!(
        others[0]
            .as_dictionary()
            .unwrap()
            .get("tile-type")
            .unwrap()
            .as_string(),
        Some("url-tile")
    );
}

fn folder_tile(url: &str, view: &[(&str, i64)]) -> Value {
    let mut data = vec![(
        "file-data",
        dict(&[("_CFURLString", s(url)), ("_CFURLStringType", int(15))]),
    )];
    data.extend(view.iter().map(|(k, v)| (*k, int(*v))));
    dict(&[
        ("tile-type", s("directory-tile")),
        ("tile-data", dict(&data)),
    ])
}

fn dock_with_others(sys: &FakeSystem, others: Vec<Value>) {
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            ("persistent-others", Value::Array(others)),
        ]),
    );
}

fn imported_others(sys: &FakeSystem) -> Vec<Dictionary> {
    let written = sys
        .removed_file(Path::new("/tmp/heimr-dock.plist"))
        .expect("the dock plist heimr imported");
    Value::from_reader(std::io::Cursor::new(written))
        .unwrap()
        .into_dictionary()
        .unwrap()
        .get("persistent-others")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|t| t.as_dictionary().unwrap().clone())
        .collect()
}

fn tile_data(tile: &Dictionary) -> &Dictionary {
    tile.get("tile-data")
        .and_then(Value::as_dictionary)
        .unwrap()
}

fn tile_url(tile: &Dictionary) -> String {
    tile_data(tile)
        .get("file-data")
        .and_then(Value::as_dictionary)
        .and_then(|f| f.get("_CFURLString"))
        .and_then(Value::as_string)
        .unwrap()
        .to_string()
}

#[test]
fn rebuilding_the_right_side_keeps_how_a_folder_is_shown() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/Downloads\", \"~/Documents\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    sys.add_dir(Path::new("/Users/test/Documents"));
    dock_with_others(
        &sys,
        vec![folder_tile(
            "file:///Users/test/Downloads/",
            &[("displayas", 1), ("showas", 2), ("arrangement", 2)],
        )],
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::apply(
            &ctx,
            &mut state,
            Some("dock"),
            None,
            ApplyOptions::default().all(true).yes(true)
        )
        .unwrap(),
        0
    );
    let others = imported_others(&sys);
    assert_eq!(others.len(), 2);
    let kept = tile_data(&others[0]);
    for (key, want) in [("displayas", 1), ("showas", 2), ("arrangement", 2)] {
        assert_eq!(
            kept.get(key).and_then(Value::as_signed_integer),
            Some(want),
            "{key}: {kept:?}"
        );
    }
    assert_eq!(tile_url(&others[1]), "file:///Users/test/Documents/");
}

#[test]
fn a_document_on_the_right_side_gets_a_file_url() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/Documents/notes.txt\", \"~/Documents\"]\n",
    );
    sys.add_file(Path::new("/Users/test/Documents/notes.txt"), b"hello");
    sys.add_dir(Path::new("/Users/test/Documents"));
    dock_with_others(&sys, vec![]);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let others = imported_others(&sys);
    assert_eq!(
        tile_url(&others[0]),
        "file:///Users/test/Documents/notes.txt"
    );
    assert_eq!(tile_url(&others[1]), "file:///Users/test/Documents/");
}

#[test]
fn an_absolute_home_path_in_the_dock_list_matches_the_dock() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"/Users/test/Downloads\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    dock_with_others(
        &sys,
        vec![folder_tile("file:///Users/test/Downloads/", &[])],
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn dock_add_turns_a_pending_gui_change_into_its_removal() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n",
    );
    for a in [
        "/Applications/Safari.app",
        "/Applications/Mail.app",
        "/Applications/Notes.app",
    ] {
        sys.add_dir(Path::new(a));
    }
    dock_export(&sys, &["/Applications/Safari.app"]);
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("dock"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    let (before, _) = status_of(&sys, "dock", "dock/left");
    assert_eq!(before, Status::Capture, "the drag is pending capture");
    {
        let (ctx, mut state) = load(&sys);
        heimr::edit::dock_add(
            &ctx,
            &mut state,
            "/Applications/Notes.app",
            DockPlace::default(),
            None,
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(t.contains("Notes.app"), "{t}");
    let (after, _) = status_of(&sys, "dock", "dock/left");
    assert_eq!(after, Status::Conflict);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    let mac = heimr::areas::defaults::read_domain(&sys, "com.apple.dock", false);
    let tiles =
        heimr::areas::dock::parse_tiles(mac.get("persistent-apps"), Path::new("/Users/test"));
    assert!(
        tiles.iter().any(|t| t.contains("Mail.app")),
        "the dragged Mail tile was removed: {tiles:?}"
    );
}

#[test]
fn dock_add_on_first_contact_still_plans_the_addition() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n",
    );
    for a in ["/Applications/Safari.app", "/Applications/Notes.app"] {
        sys.add_dir(Path::new(a));
    }
    dock_export(&sys, &["/Applications/Safari.app"]);
    {
        let (ctx, mut state) = load(&sys);
        heimr::edit::dock_add(
            &ctx,
            &mut state,
            "/Applications/Notes.app",
            DockPlace::default(),
            None,
        )
        .unwrap();
    }
    let (after, detail) = status_of(&sys, "dock", "dock/left");
    assert_eq!(after, Status::Apply, "{detail}");
}

#[test]
fn dock_editing() {
    use heimr::areas::dock::build_tile;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\nright = []\n",
    );
    for d in [
        "/Applications/Safari.app",
        "/Applications/Notes.app",
        "/Users/test/Downloads",
    ] {
        sys.add_dir(Path::new(d));
    }
    let tiles = vec![build_tile(
        "/Applications/Safari.app",
        false,
        &sys,
        Path::new("/Users/test"),
    )
    .unwrap()];
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(tiles)),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    {
        let (ctx, mut state) = load(&sys);
        edit::dock_add(
            &ctx,
            &mut state,
            "/Applications/Notes.app",
            DockPlace::default().after(Some("Safari")),
            None,
        )
        .unwrap();
        assert!(
            text(&sys)
                .contains("left = [\"/Applications/Safari.app\", \"/Applications/Notes.app\"]"),
            "{}",
            text(&sys)
        );
        assert_eq!(
            state.get("dock/left"),
            Some("list:/Applications/Safari.app")
        );
    }
    {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
        assert_eq!(row_status(&rows, "dock/left"), Status::Apply);
        edit::dock_spacer(
            &ctx,
            &mut state,
            "spacer:small",
            DockPlace::default().after(Some("notes")),
            None,
        )
        .unwrap();
    }
    {
        let (ctx, mut state) = load(&sys);
        edit::dock_remove(&ctx, &mut state, "notes", None).unwrap();
        assert!(
            text(&sys).contains("left = [\"/Applications/Safari.app\", \"spacer:small\"]"),
            "{}",
            text(&sys)
        );
    }
    {
        let (ctx, mut state) = load(&sys);
        edit::dock_add(
            &ctx,
            &mut state,
            "/Users/test/Downloads",
            DockPlace::default().side(DockSide::Right),
            None,
        )
        .unwrap();
        assert!(
            text(&sys).contains("right = [\"~/Downloads\"]"),
            "{}",
            text(&sys)
        );
        assert!(edit::dock_remove(&ctx, &mut state, "Nope", None).is_err());
    }
}

#[test]
fn an_old_document_url_with_an_umlaut_loses_its_trailing_slash() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/B\u{fc}ro.txt\", \"~/Downloads\"]\n",
    );
    sys.add_file(Path::new("/Users/test/B\u{fc}ro.txt"), b"hello");
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let old = url_tile("file:///Users/test/Bu%CC%88ro.txt/", "file-tile");
    dock_with_others(&sys, vec![old]);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("dock"), None, options).unwrap();
    let urls: Vec<String> = imported_others(&sys).iter().map(tile_url).collect();
    assert_eq!(urls[0], "file:///Users/test/B%C3%BCro.txt", "{urls:?}");
}

#[test]
fn rebuilding_keeps_an_old_document_url_with_a_trailing_slash() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/Documents/notes.txt\", \"~/Downloads\"]\n",
    );
    sys.add_file(Path::new("/Users/test/Documents/notes.txt"), b"hello");
    sys.add_dir(Path::new("/Users/test/Downloads"));
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            (
                "persistent-others",
                Value::Array(vec![url_tile(
                    "file:///Users/test/Documents/notes.txt/",
                    "file-tile",
                )]),
            ),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let urls: Vec<String> = imported_others(&sys).iter().map(tile_url).collect();
    assert_eq!(
        urls[0], "file:///Users/test/Documents/notes.txt",
        "{urls:?}"
    );
}

fn row<'a>(rows: &'a [commands::Row], key: &str) -> &'a commands::Row {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

fn downloads_mac(config: &str, with_tile: bool) -> FakeSystem {
    use heimr::areas::dock::build_tile;
    let sys = setup_as("TestMac", config);
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let others = if with_tile {
        vec![build_tile("~/Downloads", true, &sys, Path::new("/Users/test")).unwrap()]
    } else {
        vec![]
    };
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(vec![])),
            ("persistent-others", Value::Array(others)),
        ]),
    );
    sys
}

#[test]
fn dock_add_drops_a_trailing_slash() {
    let sys = downloads_mac("[machine.TestMac]\n\n[dock]\nright = []\n", true);
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Users/test/Downloads/",
        DockPlace::default().side(DockSide::Right),
        None,
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("\"~/Downloads\""), "{text}");
    assert!(!text.contains("\"~/Downloads/\""), "{text}");
}

#[test]
fn a_dock_entry_with_a_trailing_slash_matches_the_mac_and_can_be_removed() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[dock]\nright = [\"~/Downloads/\"]\n",
        true,
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let right = row(&rows, "dock/right");
    assert_eq!(right.entry.repo, right.entry.mac);
    assert!(heimr::edit::dock_remove(&ctx, &mut state, "~/Downloads", None).is_ok());
}

#[test]
fn a_dock_entry_with_repeated_slashes_matches_the_mac_and_can_be_removed() {
    for spec in [
        "~//Downloads",
        "~///Downloads//",
        "//Users/test//Downloads",
        "/Users//test/Downloads",
    ] {
        let config = format!("[machine.TestMac]\n\n[dock]\nright = [\"{spec}\"]\n");
        let sys = downloads_mac(&config, true);
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
        let right = row(&rows, "dock/right");
        assert_eq!(right.entry.repo, right.entry.mac, "{spec}");
        heimr::edit::dock_remove(&ctx, &mut state, "~/Downloads", None).unwrap();
        assert!(!text(&sys).contains("Downloads"), "{}", text(&sys));
    }
    assert_eq!(heimr::areas::dock::tidy_spec("//"), "/");
}

fn double_slash_mac(config: &str, installed: bool) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    if installed {
        sys.add_dir(Path::new("/Applications/Foo.app"));
    }
    sys.add_dir(Path::new("/Applications/Mail.app"));
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            (
                "persistent-apps",
                Value::Array(vec![
                    url_tile("file:///Applications//Foo.app/", "file-tile"),
                    url_tile("file:///Applications/Mail.app/", "file-tile"),
                ]),
            ),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    sys
}

fn capture_dock(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("dock"), None, options).unwrap();
}

#[test]
fn a_dock_tile_with_repeated_slashes_matches_the_repo() {
    for spec in ["/Applications/Foo.app", "/Applications//Foo.app"] {
        let config = format!(
            "[machine.TestMac]\n\n[dock]\nleft = [\"{spec}\", \"/Applications/Mail.app\"]\n"
        );
        let sys = double_slash_mac(&config, true);
        let (status, detail) = status_of(&sys, "dock", "dock/left");
        assert_eq!(status, Status::InSync, "{spec}: {detail}");
    }
}

#[test]
fn capture_writes_a_dock_tile_with_repeated_slashes_in_its_short_form() {
    let sys = double_slash_mac("[machine.TestMac]\n", true);
    capture_dock(&sys);
    let written = text(&sys);
    assert!(written.contains("\"/Applications/Foo.app\""), "{written}");
    assert!(!written.contains("//"), "{written}");
    let (status, detail) = status_of(&sys, "dock", "dock/left");
    assert_eq!(status, Status::InSync, "{detail}");
}

#[test]
fn capture_lists_a_missing_app_with_repeated_slashes_once() {
    let config = "[machine.TestMac]\n\n[dock]\nleft = [\"/Applications//Foo.app\"]\n";
    let sys = double_slash_mac(config, false);
    capture_dock(&sys);
    let written = text(&sys);
    assert_eq!(written.matches("Foo.app").count(), 1, "{written}");
    assert!(written.contains("Mail.app"), "{written}");
}

#[test]
fn rebuilding_repairs_an_old_document_url_with_repeated_slashes() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"~/notes.txt\", \"~/Downloads\"]\n",
    );
    sys.add_file(Path::new("/Users/test/notes.txt"), b"hello");
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let old = url_tile("file:///Users/test//notes.txt/", "file-tile");
    dock_with_others(&sys, vec![old]);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("dock"), None, options).unwrap();
    let urls: Vec<String> = imported_others(&sys).iter().map(tile_url).collect();
    assert_eq!(urls[0], "file:///Users/test/notes.txt", "{urls:?}");
}

#[test]
fn a_dock_path_with_an_umlaut_is_in_sync_after_one_apply() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[dock]\nleft = []\nright = []\n",
    );
    sys.add_dir(Path::new("/Users/test/B\u{fc}ro \u{fc}"));
    sys.add_dir(Path::new("/Users/test/Applications/Gr\u{f6}\u{df}e.app"));
    dock_export(&sys, &[]);
    let (ctx, mut state) = load(&sys);
    let place = DockPlace::default();
    let folder = "~/B\u{fc}ro \u{fc}";
    edit::dock_add(&ctx, &mut state, folder, place.side(DockSide::Right), None).unwrap();
    let app = "~/Applications/Gr\u{f6}\u{df}e.app";
    let (ctx, mut state) = load(&sys);
    edit::dock_add(&ctx, &mut state, app, place, None).unwrap();
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("dock"), None, options).unwrap();
    assert_eq!(code, 0);
    let restarts = sys.calls().iter().filter(|c| *c == "killall Dock").count();
    assert_eq!(restarts, 1, "{:?}", sys.calls());
    for side in ["dock/left", "dock/right"] {
        let (status, why) = status_of(&sys, "dock", side);
        assert_eq!(status, Status::InSync, "{why}");
    }
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("dock"), None, true).unwrap();
    assert!(text(&sys).contains(folder), "{}", text(&sys));
}

fn office_mac() -> FakeSystem {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Other]\n\n[dock]\nright = [\n  # papers\n  \"~/Bu\u{308}ro\",\n  \"~/Downloads\",\n]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    dock_with_others(
        &sys,
        vec![
            folder_tile("file:///Users/test/Bu%CC%88ro/", &[]),
            folder_tile("file:///Users/test/Downloads/", &[]),
        ],
    );
    sys
}

#[test]
fn a_dock_list_stored_with_decomposed_umlauts_is_found_by_its_typed_name() {
    let sys = office_mac();
    let (ctx, mut state) = load(&sys);
    let place = DockPlace::default()
        .side(DockSide::Right)
        .after(Some("~/B\u{fc}ro"));
    edit::dock_spacer(&ctx, &mut state, "spacer", place, None).unwrap();
    let now = text(&sys);
    assert!(now.contains("ro\",\n  \"spacer\",\n  \"~/Down"), "{now}");
    let (ctx, mut state) = load(&sys);
    edit::dock_remove(&ctx, &mut state, "B\u{fc}ro", None).unwrap();
    assert!(!text(&sys).contains("ro\""), "{}", text(&sys));
}

#[test]
fn a_dock_remembered_with_decomposed_umlauts_is_no_conflict() {
    let sys = office_mac();
    let (_, mut state) = load(&sys);
    state.set(
        "dock/right",
        "list:~/Bu\u{308}ro\u{1f}~/Downloads".to_string(),
    );
    state.save(&sys).unwrap();
    assert_eq!(status_of(&sys, "dock", "dock/right").0, Status::InSync);
    dock_with_others(
        &sys,
        vec![folder_tile("file:///Users/test/Bu%CC%88ro/", &[])],
    );
    let (status, why) = status_of(&sys, "dock", "dock/right");
    assert_eq!(status, Status::Capture, "{why}");
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("dock"), None, false).unwrap();
    let now = text(&sys);
    assert_eq!(now.matches("ro\"").count(), 1, "{now}");
    assert!(
        now.contains("# papers\n  \"~/Bu\u{308}ro\""),
        "the entry keeps its comment and its spelling: {now}"
    );
}

#[test]
fn an_other_tile_this_mac_lacks_is_skipped_like_a_missing_app() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[dock]\nright = [\"other:recents-tile\", \"~/Downloads\"]\n",
        true,
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let right = row(&rows, "dock/right");
    assert_eq!(right.entry.repo, right.entry.mac);
    assert!(
        right
            .entry
            .note
            .as_deref()
            .is_some_and(|n| n.contains("other:recents-tile")),
        "{:?}",
        right.entry.note
    );
}

#[test]
fn capture_keeps_an_other_tile_this_mac_lacks_in_the_shared_dock() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[machine.Other]\n\n[dock]\nright = [\"other:recents-tile\", \"~/Downloads\", \"/Applications/Missing.app\"]\n",
        true,
    );
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("other:recents-tile"), "{text}");
}

#[test]
fn dock_add_finds_an_anchor_given_with_a_trailing_slash() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[dock]\nright = [\"~/Downloads\"]\n",
        true,
    );
    sys.add_dir(Path::new("/Users/test/Documents"));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "~/Documents",
        DockPlace::default()
            .after(Some("~/Downloads/"))
            .side(DockSide::Right),
        None,
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("\"~/Downloads\", \"~/Documents\""), "{text}");
}

#[test]
fn removing_an_other_tile_on_this_mac_shows_and_can_be_captured() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[machine.Other]\n\n[dock]\nright = [\"~/Downloads\", \"other:recents-tile\"]\n",
        true,
    );
    let (_, mut state) = load(&sys);
    state.set(
        "dock/right",
        "list:~/Downloads\u{1f}other:recents-tile".into(),
    );
    state.save(&sys).unwrap();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(row(&rows, "dock/right").status, Status::Capture);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(!text.contains("other:recents-tile"), "{text}");
}

#[test]
fn applying_a_dock_side_whose_only_difference_is_a_removed_other_tile_finishes_at_once() {
    let sys = downloads_mac(
        "[machine.TestMac]\n\n[dock]\nright = [\"~/Downloads\", \"other:recents-tile\"]\n",
        true,
    );
    let (_, mut state) = load(&sys);
    state.set(
        "dock/right",
        "list:~/Downloads\u{1f}other:recents-tile".into(),
    );
    state.save(&sys).unwrap();
    let (ctx, mut state) = load(&sys);
    let started = std::time::Instant::now();
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(!sys.called("killall Dock"), "{:?}", sys.calls());
}

fn real(f: f64) -> Value {
    Value::Real(f)
}

#[test]
fn dock_tiles_roundtrip() {
    use heimr::areas::dock::{build_tile, parse_tiles, path_to_url, url_to_path};
    let home = Path::new("/Users/test");
    assert_eq!(
        url_to_path("file:///Applications/Visual%20Studio%20Code.app/"),
        "/Applications/Visual Studio Code.app"
    );
    assert_eq!(
        path_to_url("/Applications/Visual Studio Code.app"),
        "file:///Applications/Visual%20Studio%20Code.app/"
    );
    let sys = FakeSystem::new("TestMac");
    sys.add_dir(Path::new("/Applications/Safari.app"));
    sys.add_dir(Path::new("/Users/test/Downloads"));
    let specs = ["/Applications/Safari.app", "spacer:small", "~/Downloads"];
    let tiles: Vec<Value> = specs
        .iter()
        .enumerate()
        .map(|(i, s)| build_tile(s, i == 2, &sys, home).unwrap())
        .collect();
    assert_eq!(parse_tiles(Some(&Value::Array(tiles.clone())), home), specs);
    assert_eq!(
        tiles[2]
            .as_dictionary()
            .unwrap()
            .get("tile-type")
            .unwrap()
            .as_string(),
        Some("directory-tile")
    );
    assert_eq!(
        tiles[0]
            .as_dictionary()
            .unwrap()
            .get("tile-type")
            .unwrap()
            .as_string(),
        Some("file-tile")
    );
}

#[test]
fn dock_status_and_apply() {
    use heimr::areas::dock::build_tile;
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"spacer:small\", \"/Applications/Missing.app\"]\nright = []\n",
    );
    sys.add_dir(Path::new("/Applications/Safari.app"));
    let mac_tiles = vec![build_tile(
        "/Applications/Safari.app",
        false,
        &sys,
        Path::new("/Users/test"),
    )
    .unwrap()];
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(mac_tiles)),
            ("persistent-others", Value::Array(vec![])),
            ("tilesize", real(33.0)),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let left = rows.iter().find(|r| r.entry.id == "left").unwrap();
    assert_eq!(left.status, Status::New);
    assert!(left
        .entry
        .note
        .as_deref()
        .unwrap_or("")
        .contains("Missing.app"));
    assert_eq!(
        left.entry.repo,
        Some(Val::List(vec![
            "/Applications/Safari.app".into(),
            "spacer:small".into()
        ]))
    );
    assert_eq!(
        rows.iter().find(|r| r.entry.id == "right").unwrap().status,
        Status::InSync
    );
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("dock"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(
        code, 0,
        "the simulated import makes the check after apply pass"
    );
    assert!(
        sys.called("defaults import com.apple.dock "),
        "{:?}",
        sys.calls()
    );
    assert!(sys.called("killall Dock"), "{:?}", sys.calls());
    let written = sys
        .removed_file(Path::new("/tmp/heimr-dock.plist"))
        .expect("plist written");
    let v = Value::from_reader(std::io::Cursor::new(written)).unwrap();
    let d = v.as_dictionary().unwrap();
    assert_eq!(
        d.get("persistent-apps").unwrap().as_array().unwrap().len(),
        2
    );
    assert_eq!(
        d.get("tilesize"),
        Some(&real(33.0)),
        "other keys survive the rebuild"
    );
    assert_eq!(
        state.get("dock/left"),
        Some("list:/Applications/Safari.app\u{1f}spacer:small")
    );
    let dragged: Vec<Value> = [
        "/Applications/Safari.app",
        "spacer:small",
        "/Applications/Notes.app",
    ]
    .iter()
    .map(|s| build_tile(s, false, &sys, Path::new("/Users/test")).unwrap())
    .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(dragged)),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(
        rows.iter().find(|r| r.entry.id == "left").unwrap().status,
        Status::Capture
    );
    commands::capture(&ctx, &mut state, Some("dock"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains(
            "left = [\n  \"/Applications/Safari.app\",\n  \"/Applications/Missing.app\",\n  \"spacer:small\",\n  \"/Applications/Notes.app\",\n]"
        ),
        "{text}"
    );
    assert!(text.contains("right = []"), "{text}");
}

#[test]
fn dock_add_knows_a_folder_written_out_in_full() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nright = [\"/Users/test/Downloads\"]\n",
    );
    sys.set_plist(DOCK, &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "~/Downloads",
        DockPlace::default().side(DockSide::Right),
        None,
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("right = [\"/Users/test/Downloads\"]"), "{t}");
    assert!(!t.contains("~/Downloads"), "{t}");
}

#[test]
fn dock_list_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Gone.app\", \"/Applications/Safari.app/\"]\nright = []\n",
    );
    sys.add_dir(Path::new("/Applications/Safari.app"));
    dock_export(&sys, &["/Applications/Safari.app"]);
    let (ctx, _) = load(&sys);
    heimr::edit::dock_list(&ctx).unwrap();
}

#[test]
fn dock_list_compares_the_way_status_does() {
    let out = printed!("dock_list_scenario");
    assert!(
        out.contains("The Dock on this Mac matches the repo."),
        "{out}"
    );
    assert!(
        out.contains("not on this Mac, skipped: /Applications/Gone.app"),
        "{out}"
    );
}

#[test]
fn dock_diff_scenario() {
    if !child() {
        return;
    }
    let long = "/Applications/A Folder With A Rather Long Name Indeed/Another Long App Name.app";
    let sys = setup_as(
        "Air",
        &format!("[machine.Air]\n\n[dock]\nleft = [\"{long}\", \"/Applications/Safari.app\"]\n"),
    );
    for app in [long, "/Applications/Safari.app", "/Applications/Mail.app"] {
        sys.add_dir(Path::new(app));
    }
    dock_export(
        &sys,
        &["/Applications/Mail.app", "/Applications/Safari.app"],
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("dock"), None).unwrap();
}

#[test]
fn the_columns_of_a_dock_diff_stay_in_line() {
    let out = printed!("dock_diff_scenario");
    let starts: Vec<usize> = out
        .lines()
        .filter_map(|l| l.find("/Applications/"))
        .collect();
    assert_eq!(starts.len(), 3, "{out}");
    assert!(starts.iter().all(|s| *s == starts[0]), "{out}");
    assert!(
        out.lines()
            .any(|l| l.contains("  repo  /Applications/A Folder")),
        "{out}"
    );
    assert!(
        out.lines()
            .any(|l| l.contains("  mac   /Applications/Mail.app")),
        "{out}"
    );
}

fn left_of(sys: &FakeSystem) -> Vec<String> {
    heimr::config::Config::parse(&text(sys))
        .unwrap()
        .desired_for("Air")
        .unwrap()
        .dock
        .and_then(|d| d.left)
        .unwrap_or_default()
}

fn two_apps_in_the_dock(config: &str) -> FakeSystem {
    let sys = setup_as("Air", config);
    for app in ["Safari", "Mail", "Notes"] {
        sys.add_dir(Path::new(&format!("/Applications/{app}.app")));
    }
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    sys
}

#[test]
fn dock_add_on_a_side_the_repo_does_not_have_starts_from_this_dock() {
    let sys = two_apps_in_the_dock("[machine.Air]\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Notes.app",
        DockPlace::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        left_of(&sys),
        [
            "/Applications/Safari.app",
            "/Applications/Mail.app",
            "/Applications/Notes.app"
        ]
    );
    let sys = two_apps_in_the_dock("[machine.Air]\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_spacer(&ctx, &mut state, "spacer", DockPlace::default(), None).unwrap();
    assert_eq!(left_of(&sys).len(), 3, "{}", text(&sys));
    let sys = two_apps_in_the_dock("[machine.Air]\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Mail.app",
        DockPlace::default(),
        None,
    )
    .unwrap();
    assert_eq!(left_of(&sys).len(), 2, "{}", text(&sys));
}

#[test]
fn dock_add_keeps_a_list_the_repo_set_to_empty_and_one_of_another_mac() {
    let sys = two_apps_in_the_dock("[machine.Air]\n\n[dock]\nleft = []\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Notes.app",
        DockPlace::default(),
        None,
    )
    .unwrap();
    assert_eq!(left_of(&sys), ["/Applications/Notes.app"]);
    let sys = two_apps_in_the_dock("[machine.Air]\n\n[machine.Mini]\n");
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Notes.app",
        DockPlace::default(),
        Some("machine:Mini"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("left = [\"/Applications/Notes.app\"]"), "{t}");
    assert!(!t.contains("Safari"), "{t}");
}

#[test]
fn dock_add_refuses_a_name_that_is_not_a_path() {
    let sys = two_apps_in_the_dock("[machine.Air]\n");
    let (ctx, mut state) = load(&sys);
    let err = heimr::edit::dock_add(&ctx, &mut state, "Safari", DockPlace::default(), None)
        .expect_err("a bare name");
    assert!(
        err.downcast_ref::<heimr::ui::WrongUse>().is_some(),
        "{err:?}"
    );
    assert!(!text(&sys).contains("dock"), "{}", text(&sys));
}

#[test]
fn a_full_path_after_after_picks_that_entry_among_two_with_the_same_name() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Notes.app\", \"~/Apps/Notes.app\", \"/Applications/Mail.app\"]\n",
    );
    sys.set_plist(DOCK, &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/B.app",
        DockPlace::default().after(Some("~/Apps/Notes.app")),
        Some("shared"),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("left = [\n  \"/Applications/Notes.app\",\n  \"~/Apps/Notes.app\",\n  \"/Applications/B.app\",\n  \"/Applications/Mail.app\","),
        "{t}"
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/C.app",
        DockPlace::default().before(Some("Notes")),
        Some("shared"),
    )
    .unwrap();
    assert!(
        text(&sys).contains("left = [\n  \"/Applications/C.app\",\n  \"/Applications/Notes.app\","),
        "{}",
        text(&sys)
    );
}

#[test]
fn a_failing_dock_after_an_install_scenario() {
    if !child() {
        return;
    }
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    let sys = two_apps_in_the_dock(
        "[machine.Air]\n\n[packages]\ncasks = [\"rectangle\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Rectangle.app\"]\n",
    );
    dock_export(&sys, &["/Applications/Safari.app"]);
    let list = "brew info --json=v2 --installed";
    sys.set_output(list, 0, r#"{"formulae":[],"casks":[]}"#);
    sys.set_output(bundle, 0, "");
    let installed = r#"{"formulae":[],"casks":[{"token":"rectangle","full_token":"rectangle"}]}"#;
    sys.set_output_after(bundle, list, 0, installed);
    let app = Path::new("/Applications/Rectangle.app/Contents/Info.plist");
    sys.set_file_after(bundle, app, b"");
    sys.set_output(
        "defaults import com.apple.dock /tmp/heimr-dock.plist",
        1,
        "",
    );
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let why = commands::apply(&ctx, &mut state, None, None, options).unwrap_err();
    println!("why {why:#}");
}

#[test]
fn an_apply_whose_dock_fails_after_the_install_is_not_marked_as_done() {
    let out = printed!("a_failing_dock_after_an_install_scenario");
    assert!(
        out.contains("defaults import com.apple.dock failed"),
        "{out}"
    );
    assert!(out.contains("[x] Applied 1 of 1."), "{out}");
}

#[test]
fn a_dock_that_keeps_its_old_list_does_not_count_as_applied() {
    let sys = two_apps_in_the_dock(
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Mail.app\"]\nright = []\n",
    );
    let old = sys
        .run("defaults", &["export", "com.apple.dock", "-"])
        .unwrap();
    sys.set_program("defaults", move |args| match args {
        ["export", ..] => old.clone(),
        _ => heimr::system::Output::text(0, "", ""),
    });
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let entries: Vec<_> = rows.iter().map(|r| &r.entry).collect();
    let done = heimr::areas::dock::Dock.apply(&ctx, &entries).unwrap();
    assert_eq!(done.keys, ["dock/right"]);
    assert!(
        done.notes[0].contains("has not settled"),
        "{:?}",
        done.notes
    );
}

#[test]
fn undo_counts_only_the_side_of_the_dock_that_took_its_list() {
    let sys = two_apps_in_the_dock(
        "[machine.Air]\n\n[dock]\nleft = [\"/Applications/Mail.app\"]\nright = []\n",
    );
    let now = sys
        .run("defaults", &["export", "com.apple.dock", "-"])
        .unwrap();
    let held: Dictionary = plist::from_bytes(&now.stdout).unwrap();
    let tiles = held["persistent-apps"].as_array().unwrap();
    let one = Value::Array(tiles[..1].to_vec());
    sys.set_program("defaults", move |args| match args {
        ["export", ..] => now.clone(),
        _ => heimr::system::Output::text(0, "", ""),
    });
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let put: Vec<_> = rows
        .into_iter()
        .map(|r| heimr::areas::PutBack {
            old: (r.entry.id == "left").then(|| one.clone()),
            entry: r.entry,
            keys: Vec::new(),
            app: None,
        })
        .collect();
    let all: Vec<_> = put.iter().collect();
    let done = heimr::areas::dock::put_back(&ctx, &all).unwrap();
    assert_eq!(done.keys, ["dock/right"]);
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
}

fn rectangle_after_one_apply(dock_now: &[&str]) {
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    let sys = two_apps_in_the_dock(
        "[machine.Air]\n\n[packages]\ncasks = [\"rectangle\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Rectangle.app\"]\n",
    );
    dock_export(&sys, dock_now);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output(bundle, 0, "");
    sys.set_output_after(
        bundle,
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"rectangle","full_token":"rectangle"}]}"#,
    );
    sys.set_file_after(
        bundle,
        Path::new("/Applications/Rectangle.app/Contents/Info.plist"),
        b"",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        None,
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(sys.called(bundle), "{:?}", sys.calls());
    let (status, lists) = status_of(&sys, "dock", "dock/left");
    assert_eq!(status, Status::InSync, "{lists}");
    assert_eq!(
        lists.matches("/Applications/Rectangle.app").count(),
        3,
        "{lists}"
    );
    assert_eq!(code, 0);
    assert_eq!(
        state.get("dock/left"),
        Some("list:/Applications/Safari.app\u{1f}/Applications/Rectangle.app")
    );
}

#[test]
fn an_app_installed_in_the_same_run_goes_into_the_dock_at_once() {
    rectangle_after_one_apply(&["/Applications/Safari.app", "/Applications/Mail.app"]);
}

#[test]
fn an_installed_app_joins_a_dock_that_was_in_sync_before() {
    rectangle_after_one_apply(&["/Applications/Safari.app"]);
}

#[test]
fn plan_names_the_app_that_joins_the_dock_scenario() {
    if !child() {
        return;
    }
    let sys = two_apps_in_the_dock(
        "[machine.Air]\n\n[packages]\ncasks = [\"rectangle\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Rectangle.app\", \"/Applications/Mail.app\"]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    let (ctx, mut state) = load(&sys);
    commands::plan(
        &ctx,
        &mut state,
        None,
        None,
        commands::PlanOptions::default().all(true),
    )
    .unwrap();
}

#[test]
fn plan_names_the_app_that_joins_the_dock() {
    let out = printed!("plan_names_the_app_that_joins_the_dock_scenario");
    assert!(
        out.contains("/Applications/Rectangle.app is added to the Dock as soon as it is installed"),
        "{out}"
    );
}

#[test]
fn a_controlling_mac_never_gives_its_own_dock_to_the_others() {
    let sys = setup_as("Boss", "[machine.Boss]\ncontrol = true\n\n[machine.Air]\n");
    sys.add_dir(Path::new("/Applications/Private.app"));
    sys.add_dir(Path::new("/Applications/B.app"));
    dock_export(&sys, &["/Applications/Private.app"]);
    let (ctx, mut state) = load(&sys);
    let place = DockPlace::default();
    heimr::edit::dock_add(&ctx, &mut state, "/Applications/B.app", place, None).unwrap();
    let t = text(&sys);
    assert!(t.contains("B.app"), "{t}");
    assert!(!t.contains("Private.app"), "{t}");
}

#[test]
fn a_second_web_link_this_mac_lacks_is_skipped_and_stays_in_the_shared_dock() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[machine.Other]\n\n[dock]\nright = [\"other:url-tile\", \"~/Downloads\", \"other:url-tile\"]\n",
    );
    sys.add_dir(Path::new("/Users/test/Downloads"));
    sys.add_dir(Path::new("/Users/test/Docs"));
    let link = || {
        dict(&[
            ("tile-type", s("url-tile")),
            ("tile-data", dict(&[("label", s("one"))])),
        ])
    };
    let folder = |name: &str| folder_tile(&format!("file:///Users/test/{name}/"), &[]);
    dock_with_others(&sys, vec![link(), folder("Downloads")]);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    assert_eq!(row(&rows, "dock/right").status, Status::InSync);

    dock_with_others(&sys, vec![link(), folder("Downloads"), folder("Docs")]);
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("dock"), None, options).unwrap();
    let text = text(&sys);
    assert_eq!(text.matches("other:url-tile").count(), 2, "{text}");
    assert!(text.contains("~/Docs"), "{text}");
}

#[test]
fn capturing_an_own_dock_names_an_app_it_drops() {
    let sys = downloads_mac(
        "[machine.TestMac.dock]\nright = [\"~/Downloads\", \"/Applications/Later.app\"]\n",
        false,
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("dock"), None).unwrap();
    let e = &row(&rows, "dock/right").entry;
    let mut doc = ctx.load_doc().unwrap();
    let done = area("dock").capture(&ctx, &mut doc, &[e], None).unwrap();
    assert!(
        done.notes.iter().any(|n| n
            .contains("`heimr dock add /Applications/Later.app --right --to here` adds it again")),
        "{:?}",
        done.notes
    );
}

#[test]
fn an_app_this_mac_lacks_keeps_its_place_after_a_path_written_out_in_full() {
    for first in ["~/Applications/A.app", "/Users/test/Applications/A.app"] {
        let sys = setup_as(
            "Air",
            &format!("[machine.Air]\n\n[machine.Mini]\n\n[dock]\nleft = [\"{first}\", \"/Applications/Gone.app\"]\n"),
        );
        let here = ["/Users/test/Applications/A.app", "/Applications/B.app"];
        for app in here {
            sys.add_dir(Path::new(app));
        }
        dock_export(&sys, &here);
        let (ctx, mut state) = load(&sys);
        let to = CaptureOptions::default()
            .all(true)
            .to(Some("shared"))
            .yes(true);
        commands::capture_to(&ctx, &mut state, Some("dock"), Some("left"), to).unwrap();
        let (ctx, _) = load(&sys);
        let left = ctx.config.root.shared.dock.as_ref().unwrap().left.clone();
        assert_eq!(
            left.unwrap(),
            [
                "~/Applications/A.app",
                "/Applications/Gone.app",
                "/Applications/B.app"
            ],
            "{first}"
        );
    }
}

#[test]
fn a_first_list_for_a_profile_keeps_what_this_mac_lacks() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.work]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Other.app\"]\n";
    let sys = setup_as("Air", config);
    for a in ["/Applications/Safari.app", "/Applications/Mail.app"] {
        sys.add_dir(Path::new(a));
    }
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    let (ctx, mut state) = load(&sys);
    let to = CaptureOptions::default()
        .all(true)
        .to(Some("profile:work"))
        .yes(true);
    commands::capture_to(&ctx, &mut state, Some("dock"), Some("left"), to).unwrap();
    let (ctx, _) = load(&sys);
    let mini = ctx.config.desired_for("Mini").unwrap().dock.unwrap();
    let left = mini.left.unwrap();
    assert!(left.iter().any(|a| a.ends_with("Mail.app")), "{left:?}");
    assert!(left.iter().any(|a| a.ends_with("Other.app")), "{left:?}");
}

#[test]
fn a_dock_changed_during_the_question_stays_although_something_else_was_applied() {
    let config = "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n";
    let sys = setup_as("Air", config);
    for a in ["Safari", "Mail", "Notes"] {
        sys.add_dir(Path::new(&format!("/Applications/{a}.app")));
    }
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(2))]));
    dock_export(&sys, &["/Applications/Mail.app"]);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, None, None).unwrap();
    let sel: Vec<&commands::Row> = rows
        .iter()
        .filter(|r| r.status != Status::Unmanaged)
        .collect();
    assert_eq!(sel.len(), 2);
    dock_export(&sys, &["/Applications/Notes.app"]);
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(sys.called("defaults write dev.t"), "{:?}", sys.calls());
    assert!(
        !applied.keys.iter().any(|k| k.starts_with("dock/")),
        "{:?}",
        applied.keys
    );
}

#[test]
fn an_app_reached_through_another_path_is_not_added_twice() {
    let real = "/System/Cryptexes/App/System/Applications/Safari.app";
    let toml = format!("[machine.Air]\n\n[dock]\nleft = [\"{real}\"]\n");
    let sys = setup_as("Air", &toml);
    sys.add_dir(Path::new(real));
    sys.add_link(Path::new("/Applications/Safari.app"), Path::new(real));
    dock_export(&sys, &[real]);
    let (ctx, mut state) = load(&sys);
    let place = DockPlace::default();
    heimr::edit::dock_add(&ctx, &mut state, "/Applications/Safari.app", place, None).unwrap();
    assert_eq!(text(&sys), toml);
}
