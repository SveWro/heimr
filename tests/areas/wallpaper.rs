use crate::support::{child, dict, load, load_as, printed, row_status, setup_as, text};
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::state::State;
use heimr::system::System;
use plist::Value;
use std::path::{Path, PathBuf};

const V1: &[u8] = b"\x89PNG\r\n\x1a\nVERSION ONE";

const V2: &[u8] = b"\x89PNG\r\n\x1a\nVERSION TWO";

const STORE: &str = "/Users/test/Library/Application Support/com.apple.wallpaper/Store/Index.plist";

fn left_in_folder(sys: &FakeSystem) -> Vec<String> {
    sys.list_dir(Path::new("/Users/test/Pictures/heimr"))
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn other_space_keeps_plain(name: &str, url_name: &str) -> (Vec<String>, Vec<String>) {
    let repo_rel = format!("files/wallpaper/{name}");
    let config =
        format!("[machine.Air]\nwallpaper = {{ source = \"file\", path = \"{repo_rel}\" }}\n");
    let sys = FakeSystem::new("Air");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.add_file(Path::new(STORE), b"bplist00 nothing yet");
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Sonoma.heic\n",
    );

    sys.add_file(&Path::new("/repo").join(&repo_rel), V1);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    drop(ctx);
    assert!(
        left_in_folder(&sys).contains(&name.to_string()),
        "{:?}",
        left_in_folder(&sys)
    );

    let store = format!(
        "bplist00 ... {{'type': 'imageFile', 'url': {{'relative': 'file:///Users/test/Pictures/heimr/{url_name}'}}}} ..."
    );
    sys.add_file(Path::new(STORE), store.as_bytes());

    sys.add_file(&Path::new("/repo").join(&repo_rel), V2);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let trash: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("/usr/bin/trash"))
        .collect();
    (left_in_folder(&sys), trash)
}

#[test]
fn plain_ascii_name_shown_on_another_space_stays() {
    let (left, trash) = other_space_keeps_plain("beach.png", "beach.png");
    assert!(
        left.contains(&"beach.png".to_string()),
        "{left:?} {trash:?}"
    );
}

#[test]
fn plain_name_with_space_shown_on_another_space_stays() {
    let (left, trash) = other_space_keeps_plain("Autumn Hills.png", "Autumn%20Hills.png");
    assert!(
        left.contains(&"Autumn Hills.png".to_string()),
        "another Space still shows it, yet it was moved to the Trash: left {left:?}, calls {trash:?}"
    );
}

#[test]
fn plain_name_with_umlaut_shown_on_another_space_stays() {
    let (left, trash) = other_space_keeps_plain("Ölüdeniz.png", "%C3%96l%C3%BCdeniz.png");
    assert!(
        left.contains(&"Ölüdeniz.png".to_string()),
        "another Space still shows it, yet it was moved to the Trash: left {left:?}, calls {trash:?}"
    );
}

#[test]
fn a_changed_url_picture_in_heimrs_folder_is_in_sync_after_one_apply() {
    let url = "https://pictures.example/beach.png";
    let config = |bytes: &[u8]| {
        format!(
            "[machine.Air]\nwallpaper = {{ source = \"url\", url = \"{url}\", sha256 = \"{}\" }}\n",
            heimr::areas::files::sha256(bytes)
        )
    };
    let sys = FakeSystem::new("Air");
    sys.add_file(Path::new(STORE), b"bplist00 nothing about it");
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Sonoma.heic\n",
    );

    sys.add_file(Path::new("/repo/heimr.toml"), config(V1).as_bytes());
    sys.set_download(url, V1);
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    drop(ctx);

    sys.add_file(Path::new("/repo/heimr.toml"), config(V2).as_bytes());
    sys.set_download(url, V2);
    let (ctx, mut state) = load(&sys);
    let second = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(
        second, 0,
        "apply of the new picture reports that it still differs"
    );
    assert_eq!(
        rows[0].status,
        Status::InSync,
        "after the apply the wallpaper is not in sync: {:?}",
        rows[0].entry
    );
}

#[test]
fn a_wallpaper_never_lands_in_library_or_outside_home() {
    let sys = setup_as("Air", "wallpaper = { source = \"file\", path = \"files/wallpaper/x.plist\" }\n\n[machine.Air]\n\n[settings]\nwallpaper_dir = \"~/Library/LaunchAgents\"\n");
    sys.add_file(Path::new("/repo/files/wallpaper/x.plist"), b"<plist/>");
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/A.heic\n",
    );
    let (ctx, mut state) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("wallpaper_dir")),
        "{problems:?}"
    );
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert!(
        rows.is_empty(),
        "the area is skipped, not applied: {:?}",
        rows.len()
    );
    let refused = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap_err()
    .to_string();
    assert!(refused.contains("problem"), "{refused}");
    let sel: Vec<&commands::Row> = rows.iter().collect();
    commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(sys
        .file(Path::new("/Users/test/Library/LaunchAgents/x.plist"))
        .is_none());
    use heimr::areas::wallpaper::{check_store_dir, is_image_name};
    let home = Path::new("/Users/test");
    assert!(check_store_dir(home, Path::new("/Users/test/Pictures/heimr")).is_ok());
    assert!(check_store_dir(home, Path::new("/Users/test/Library/x")).is_err());
    assert!(check_store_dir(home, Path::new("/Users/test")).is_err());
    assert!(check_store_dir(home, Path::new("/tmp/x")).is_err());
    assert!(check_store_dir(home, Path::new("/Users/test/Pictures/../Library")).is_err());
    assert!(is_image_name("Foo.HEIC") && is_image_name("a.jpg"));
    assert!(!is_image_name("evil.plist") && !is_image_name(".jpg") && !is_image_name("noext"));
}

#[test]
fn wallpaper_capture_writes_a_name_check_accepts() {
    let sys = setup_as("Air", "wallpaper = { source = \"system\", path = \"/System/Library/Desktop Pictures/A.heic\" }\n\n[machine.Air]\n");
    sys.add_file(
        Path::new("/Users/test/Pictures/my \"best\" wall.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00PIC",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/Users/test/Pictures/my \"best\" wall.jpg\n",
    );
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("shared"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("files/wallpaper/my _best_ wall.jpg"), "{t}");
    let (ctx, _) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
}

#[test]
fn a_wallpaper_url_with_query_keeps_its_image_name() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[wallpaper]\nsource = \"url\"\nurl = \"https://example.com/pics/mountain.jpg?raw=true#top\"\nsha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        !problems.iter().any(|p| p.contains("wallpaper")),
        "{problems:?}"
    );
    let w = ctx.desired.wallpaper.clone().unwrap();
    let target = heimr::areas::wallpaper::target(&ctx, &w).unwrap();
    assert_eq!(
        target,
        PathBuf::from("/Users/test/Pictures/heimr/mountain.jpg")
    );
    let w2 = heimr::config::Wallpaper {
        source: "url".into(),
        url: Some("https://example.com/download?id=42".into()),
        ..w
    };
    assert!(heimr::areas::wallpaper::target(&ctx, &w2).is_err());
}

#[test]
fn a_bad_wallpaper_source_is_reported_once() {
    let sys = setup_as(
        "Air",
        "wallpaper = { source = \"bogus\", path = \"x.jpg\" }\n\n[machine.Air]\n",
    );
    let (ctx, _) = load(&sys);
    let problems: Vec<String> = commands::problems(&ctx)
        .unwrap()
        .into_iter()
        .filter(|p| p.contains("wallpaper"))
        .collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn an_undeclared_wallpaper_never_asks_system_events() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert!(rows.is_empty());
    assert!(
        sys.calls().iter().all(|c| !c.starts_with("osascript")),
        "{:?}",
        sys.calls()
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Sonoma.heic\n",
    );
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, Status::Unmanaged);
}

#[test]
fn a_captured_wallpaper_path_is_portable() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[settings]\nwallpaper_max_repo_size = 4\n",
    );
    sys.add_file(Path::new("/Users/test/Pictures/big.jpg"), b"12345678");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/big.jpg\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default().to(Some("here")).yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("path = \"~/Pictures/big.jpg\""), "{t}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn a_captured_wallpaper_is_read_from_its_real_path() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(
        Path::new("/Users/test/Pictures/small.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00img",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/small.jpg\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.file(Path::new("/repo/files/wallpaper/small.jpg")),
        Some(b"GIF89a\x01\x00\x01\x00\x00\x00\x00img".to_vec())
    );
    let t = text(&sys);
    assert!(t.contains("path = \"files/wallpaper/small.jpg\""), "{t}");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn wallpaper_tables_of_every_shape_stay_valid() {
    for existing in [
        "wallpaper = { source = \"url\", url = \"https://x.invalid/a.jpg\", sha256 = \"00\", title = \"Lake\" } # mine\n",
        "# the office picture\n[machine.Air.wallpaper]\nsource = \"system\" # sys\npath = \"/System/Library/Desktop Pictures/X.heic\"\ntitle = \"X\"\n",
    ] {
        let config = if existing.starts_with('#') {
            format!("[machine.Air]\n\n{existing}")
        } else {
            format!("[machine.Air]\n{existing}")
        };
        let sys = setup_as("Air", &config);
        sys.add_file(Path::new("/Users/test/Pictures/small.jpg"), b"img");
        sys.set_output("wallpaper get", 0, "/Users/test/Pictures/small.jpg\n");
        let (ctx, mut state) = load_as(&sys, "Air");
        commands::capture_to(&ctx, &mut state, Some("wallpaper"), None, CaptureOptions::default().all(true).yes(true)).unwrap();
        let t = text(&sys);
        heimr::config::Config::parse(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
    }
}

#[test]
fn two_macs_with_the_same_wallpaper_name_do_not_overwrite_each_other() {
    let sys = setup_as("Air", "wallpaper = { source = \"system\", path = \"/System/Library/Desktop Pictures/A.heic\" }\n\n[machine.Air]\n\n[machine.Mini]\nwallpaper = { source = \"file\", path = \"files/wallpaper/x.jpg\" }\n");
    sys.add_file(
        Path::new("/repo/files/wallpaper/x.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00MINI",
    );
    sys.add_file(
        Path::new("/Users/test/Pictures/x.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00AIR",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/x.jpg\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("here"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("path = \"files/wallpaper/x.Air.jpg\""), "{t}");
    assert_eq!(
        sys.file(Path::new("/repo/files/wallpaper/x.jpg"))
            .as_deref(),
        Some(&b"GIF89a\x01\x00\x01\x00\x00\x00\x00MINI"[..])
    );
    assert_eq!(
        sys.file(Path::new("/repo/files/wallpaper/x.Air.jpg"))
            .as_deref(),
        Some(&b"GIF89a\x01\x00\x01\x00\x00\x00\x00AIR"[..])
    );
}

#[test]
fn the_wallpaper_script_escapes_backslashes_and_status_compares_content() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"file\", path = \"files/wallpaper/x.jpg\" }\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/x.jpg"), b"PIC");
    sys.add_file(Path::new("/Users/test/Pictures/x.jpg"), b"PIC");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/x.jpg\n");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(
        rows[0].status,
        heimr::model::Status::InSync,
        "same picture, different path"
    );
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"/tmp/a\\\\\\\"b.jpg\" }\n",
    );
    sys.add_file(Path::new("/tmp/a\\\"b.jpg"), b"PIC");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"/tmp/a\\nb.jpg\" }\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("control characters")),
        "{problems:?}"
    );
}

const OLD: &[u8] = b"\x89PNG\r\n\x1a\nOLD PICTURE";

const NEW: &[u8] = b"\x89PNG\r\n\x1a\nNEW PICTURE";

#[test]
fn a_new_picture_under_the_same_file_name_is_applied() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"file\", path = \"files/wallpaper/beach.png\" }\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/beach.png"), NEW);
    sys.add_file(Path::new("/Users/test/Pictures/heimr/beach.png"), OLD);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/heimr/beach.png\n");
    let (ctx, mut state) = load(&sys);
    state.set(
        "wallpaper/desktop",
        "list:/Users/test/Pictures/heimr/beach.png".into(),
    );
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::Apply, "{:?}", rows[0].entry);
    commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    let now = sys
        .run("wallpaper", &["get"])
        .unwrap()
        .stdout_str()
        .trim()
        .to_string();
    assert_ne!(now, "/Users/test/Pictures/heimr/beach.png");
    assert_eq!(sys.file(Path::new(&now)).as_deref(), Some(NEW), "{now}");
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/heimr/beach.png"))
            .as_deref(),
        Some(OLD),
        "the copy on screen until now is left unchanged"
    );
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn a_new_checksum_for_the_same_url_is_applied() {
    let url = "https://example.com/wall.png";
    let sys = setup_as(
        "Air",
        &format!(
            "[machine.Air]\nwallpaper = {{ source = \"url\", url = \"{url}\", sha256 = \"{}\" }}\n",
            heimr::areas::files::sha256(NEW)
        ),
    );
    sys.set_download(url, NEW);
    sys.add_file(Path::new("/Users/test/Pictures/heimr/wall.png"), OLD);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/heimr/wall.png\n");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_ne!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn stuck_copy_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.Air]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n",
    );
    sys.add_file(
        Path::new("/repo/files/wallpaper/beach.jpg"),
        b"\xFF\xD8\xFFVERSION TWO",
    );
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), b"MY OWN PHOTO");
    let old = heimr::areas::files::sha256(b"VERSION ONE");
    let old_copy = format!("/Users/test/Pictures/beach.{}.jpg", &old[..8]);
    sys.add_file(Path::new(&old_copy), b"VERSION ONE");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/else.png\n");
    sys.add_file(
        Path::new("/Users/test/Library/Application Support/com.apple.wallpaper/Store/Index.plist"),
        b"bplist00 file:///Users/test/Pictures/beach.jpg",
    );
    sys.set_output_full(
        &format!("/usr/bin/trash -s {old_copy}"),
        1,
        "",
        "trash: permission denied\n",
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn an_older_wallpaper_copy_that_stays_is_reported() {
    let out = printed!("stuck_copy_scenario");
    assert!(
        out.contains("remains, because it could not be moved to the Trash"),
        "{out}"
    );
}

const V3: &[u8] = b"\x89PNG\r\n\x1a\nVERSION THREE";

const V4: &[u8] = b"\x89PNG\r\n\x1a\nVERSION FOUR";

fn short(bytes: &[u8]) -> String {
    heimr::areas::files::sha256(bytes)[..8].to_string()
}

fn four_versions(settings: &str) -> (Vec<String>, Vec<String>) {
    let config = format!(
        "{settings}[machine.Air]\nwallpaper = {{ source = \"file\", path = \"files/wallpaper/beach.png\" }}\n"
    );
    let sys = setup_as("Air", &config);
    sys.add_file(
        Path::new("/Users/test/Library/Application Support/com.apple.wallpaper/Store/Index.plist"),
        b"bplist00 nothing about beach",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Sonoma.heic\n",
    );
    for v in [V1, V2, V3, V4] {
        if v == V4 {
            assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
            for at in 1..=3 {
                let record = format!("/state.undo/{at:08}.json");
                assert!(sys.remove(Path::new(&record)).unwrap());
            }
        }
        sys.add_file(Path::new("/repo/files/wallpaper/beach.png"), v);
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
        assert_ne!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
        commands::apply(
            &ctx,
            &mut state,
            Some("wallpaper"),
            None,
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
    }
    let left: Vec<String> = sys
        .list_dir(Path::new("/Users/test/Pictures/heimr"))
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    let trash: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("/usr/bin/trash"))
        .collect();
    (left, trash)
}

#[test]
fn own_wallpaper_folder_keeps_the_first_and_what_undo_can_bring_back() {
    let (own, own_trash) = four_versions("");
    let (named, named_trash) =
        four_versions("[settings]\nwallpaper_dir = \"~/Pictures/heimr\"\n\n");
    let v2 = format!("beach.{}.png", short(V2));
    assert!(
        !named.contains(&v2),
        "{named:?}, trash calls {named_trash:?}"
    );
    assert!(
        !own.contains(&v2),
        "the copy of version two remains in ~/Pictures/heimr: {own:?}, trash calls {own_trash:?}"
    );
    let mut kept = own.clone();
    kept.sort();
    let copy = |v: &[u8]| format!("beach.{}.png", short(v));
    let mut want = vec!["beach.png".to_string(), copy(V3), copy(V4)];
    want.sort();
    assert_eq!(
        kept, want,
        "the first copy keeps the plain name, so the next version can be told apart"
    );
}

#[test]
fn wallpaper_file_and_capture() {
    let sys = setup_as("TestMac", "[machine.TestMac]\nwallpaper = { source = \"file\", path = \"files/wallpaper/x.jpg\", title = \"Test\" }\n");
    sys.add_file(
        Path::new("/repo/files/wallpaper/x.jpg"),
        b"\xFF\xD8\xFFJPEGDATA",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Foo.heic\n\n",
    );
    sys.set_output(
        "wallpaper set --screen all --scale fill /Users/test/Pictures/heimr/x.jpg",
        0,
        "",
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(row_status(&rows, "wallpaper/desktop"), Status::New);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/heimr/x.jpg"))
            .as_deref(),
        Some(&b"\xFF\xD8\xFFJPEGDATA"[..])
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Foo.heic\n",
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(row_status(&rows, "wallpaper/desktop"), Status::Capture);
    commands::capture(&ctx, &mut state, Some("wallpaper"), None, false).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("wallpaper = { source = \"system\", path = \"/System/Library/Desktop Pictures/Foo.heic\" }"), "{text}");
    sys.add_file(
        Path::new("/Users/test/Pictures/mine.jpg"),
        b"GIF89a\x01\x00\x01\x00\x00\x00\x00MINE",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/mine.jpg\n");
    let (ctx, mut state) = load(&sys);
    commands::capture(&ctx, &mut state, Some("wallpaper"), None, true).unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("source = \"file\", path = \"files/wallpaper/mine.jpg\""),
        "{text}"
    );
    assert_eq!(
        sys.file(Path::new("/repo/files/wallpaper/mine.jpg"))
            .as_deref(),
        Some(&b"GIF89a\x01\x00\x01\x00\x00\x00\x00MINE"[..])
    );
}

#[test]
fn a_wallpaper_from_the_web_needs_https_and_a_checksum() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nwallpaper = { source = \"url\", url = \"http://example.org/a.jpg\" }\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("not https")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("needs sha256")),
        "{problems:?}"
    );
}

#[test]
fn a_wallpaper_checksum_must_be_64_hex_digits() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nwallpaper = { source = \"url\", url = \"https://example.org/a.jpg\", sha256 = \"abc\" }\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("is not 64 hexadecimal digits")),
        "{problems:?}"
    );
}

#[test]
fn a_checksum_in_capitals_still_matches_the_download() {
    let url = "https://pictures.example/beach.jpg";
    let sys = setup_as(
        "TestMac",
        &format!(
            "[machine.TestMac]\n\n[wallpaper]\nsource = \"url\"\nurl = \"{url}\"\nsha256 = \"{}\"\n",
            heimr::areas::files::sha256(BEACH).to_ascii_uppercase()
        ),
    );
    sys.set_download(url, BEACH);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    let (ctx, mut state) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/heimr/beach.jpg")),
        Some(BEACH.to_vec())
    );
}

#[test]
fn a_download_stays_on_https_and_below_a_size_that_large_pictures_do_not_reach() {
    let url = "https://pictures.example/beach.jpg";
    let sum = heimr::areas::files::sha256(BEACH);
    let config = format!(
        "[machine.TestMac]\n\n[wallpaper]\nsource = \"url\"\nurl = \"{url}\"\nsha256 = \"{sum}\"\n"
    );
    let sys = setup_as("TestMac", &config);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    sys.set_output_prefix("curl ", 63, "");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let why = commands::apply(&ctx, &mut state, Some("wallpaper"), None, options).unwrap_err();
    assert!(format!("{why:#}").contains("larger than 500 MB"), "{why:#}");
    let calls = sys.calls();
    let curl = calls.iter().find(|c| c.starts_with("curl ")).unwrap();
    assert!(curl.contains(" --proto =https "), "{curl}");
    let limit = curl.split(" --max-filesize ").nth(1).unwrap();
    let limit: u64 = limit.split(' ').next().unwrap().parse().unwrap();
    assert!(limit >= 500_000_000, "{limit}");
}

#[test]
fn a_wallpaper_never_overwrites_a_different_picture_of_the_same_name() {
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n",
    );
    sys.add_file(
        Path::new("/repo/files/wallpaper/beach.jpg"),
        b"\xFF\xD8\xFFPICTURE FROM THE OTHER MAC",
    );
    sys.add_file(
        Path::new("/Users/test/Pictures/beach.jpg"),
        b"MY OWN HOLIDAY PHOTO",
    );
    sys.add_file(Path::new("/Users/test/Pictures/current.jpg"), b"CURRENT");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/current.jpg\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(
        sys.file_text(Path::new("/Users/test/Pictures/beach.jpg"))
            .unwrap(),
        "MY OWN HOLIDAY PHOTO"
    );
    let set = sys
        .calls()
        .into_iter()
        .find(|c| c.starts_with("wallpaper set"))
        .expect("the wallpaper is set");
    let stored = set.rsplit(' ').next().unwrap().to_string();
    assert!(
        stored.starts_with("/Users/test/Pictures/beach.") && stored.ends_with(".jpg"),
        "{set}"
    );
    assert_ne!(stored, "/Users/test/Pictures/beach.jpg");
    assert_eq!(
        sys.file(Path::new(&stored)).unwrap(),
        b"\xFF\xD8\xFFPICTURE FROM THE OTHER MAC"
    );
}

#[test]
fn a_captured_picture_heimr_cannot_store_becomes_a_path_and_blocks_nothing() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.test\"]\nk = 2\n",
    );
    sys.set_plist(
        "defaults export dev.test -",
        &dict(&[("k", Value::Integer(1.into()))]),
    );
    sys.add_file(
        Path::new("/Users/test/Pictures/sunset.jfif"),
        b"\xff\xd8\xff\xe0JFIF",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/sunset.jfif\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("source = \"path\""), "{text}");
    assert!(text.contains("~/Pictures/sunset.jfif"), "{text}");
    let (ctx, mut state) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
    assert!(commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true)
    )
    .is_ok());
}

#[test]
fn a_picture_that_is_gone_is_not_captured() {
    let config =
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/old.jpg\" }\n";
    let sys = setup_as("Air", config);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/wall.jpg\n");
    let notes = crate::support::capture_notes(&sys, "Air", "wallpaper", None, None);
    assert!(
        notes.contains("names /Users/test/Pictures/wall.jpg, but that file is no longer there"),
        "{notes}"
    );
    assert!(!notes.contains("not a kind of picture"), "{notes}");
    let (ctx, mut state) = load(&sys);
    let code = commands::capture(&ctx, &mut state, Some("wallpaper"), None, true).unwrap();
    assert_eq!((code, text(&sys).as_str()), (1, config));
}

#[test]
fn an_unreadable_picture_of_the_same_name_blocks_nothing() {
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n\n[defaults.\"dev.t\"]\nk = 2\n",
    );
    sys.add_file(
        Path::new("/repo/files/wallpaper/beach.jpg"),
        b"REPO PICTURE",
    );
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), b"PRIVATE");
    sys.set_unreadable(Path::new("/Users/test/Pictures/beach.jpg"));
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(1.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
    assert!(commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true)
    )
    .is_ok());
}

const SPACES_INDEX: &str =
    "/Users/test/Library/Application Support/com.apple.wallpaper/Store/Index.plist";

const PLAIN_INDEX: &[u8] = b"bplist00 file:///Users/test/Pictures/beach.jpg";

const VERSION_TWO: &[u8] = b"\xFF\xD8\xFFVERSION TWO";

#[test]
fn a_new_wallpaper_version_moves_heimrs_older_copy_to_the_trash() {
    use heimr::areas::files::sha256;
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), VERSION_TWO);
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), b"MY OWN PHOTO");
    let old = sha256(b"VERSION ONE");
    let old_copy = format!("/Users/test/Pictures/beach.{}.jpg", &old[..8]);
    sys.add_file(Path::new(&old_copy), b"VERSION ONE");
    let stranger = "/Users/test/Pictures/beach.0badc0de.jpg";
    sys.add_file(Path::new(stranger), b"NOT WHAT THE TAG SAYS");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/else.png\n");
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called(&format!("/usr/bin/trash -s {old_copy}")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called(&format!("/usr/bin/trash -s {stranger}")));
    assert!(!sys.called("/usr/bin/trash -s /Users/test/Pictures/beach.jpg"));
    let new = sha256(VERSION_TWO);
    assert_eq!(
        sys.file(Path::new(&format!(
            "/Users/test/Pictures/beach.{}.jpg",
            &new[..8]
        )))
        .unwrap(),
        VERSION_TWO
    );
}

fn without_records(sys: &FakeSystem) {
    sys.add_dir(Path::new("/elsewhere"));
    sys.add_dir_link(Path::new("/state.undo"), Path::new("/elsewhere"));
}

#[test]
fn an_older_copy_still_shown_somewhere_is_not_trashed() {
    use heimr::areas::files::sha256;
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), VERSION_TWO);
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), b"MY OWN PHOTO");
    let old = sha256(b"VERSION ONE");
    let old_copy = format!("/Users/test/Pictures/beach.{}.jpg", &old[..8]);
    sys.add_file(Path::new(&old_copy), b"VERSION ONE");
    let new = sha256(VERSION_TWO);
    let new_copy = format!("/Users/test/Pictures/beach.{}.jpg", &new[..8]);
    sys.set_outputs_in_order(
        "wallpaper get",
        &[
            (0, format!("{old_copy}\n").into_bytes()),
            (0, format!("{old_copy}\n").into_bytes()),
            (0, format!("{old_copy}\n").into_bytes()),
            (0, format!("{new_copy}\n{old_copy}\n").into_bytes()),
        ],
    );
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    without_records(&sys);
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(sys.called("wallpaper set"), "{:?}", sys.calls());
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

#[test]
fn an_older_copy_with_an_umlaut_still_shown_somewhere_is_not_trashed() {
    use heimr::areas::files::sha256;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/k\u{fc}ste.jpg\"\n",
    );
    sys.add_file(
        Path::new("/repo/files/wallpaper/k\u{fc}ste.jpg"),
        VERSION_TWO,
    );
    let copy = |stem: &str| {
        let old = sha256(b"VERSION ONE");
        format!("/Users/test/Pictures/heimr/{stem}.{}.jpg", &old[..8])
    };
    sys.add_file(Path::new(&copy("k\u{fc}ste")), b"VERSION ONE");
    let shown = format!(
        "/Users/test/Pictures/heimr/ku\u{308}ste.jpg\n{}\n",
        copy("ku\u{308}ste")
    );
    sys.without_tool("wallpaper");
    sys.set_output_prefix("osascript -e tell application", 0, "");
    sys.set_output_prefix("osascript -e set out to {}", 0, shown.as_str());
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    without_records(&sys);
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let _ = commands::apply(&ctx, &mut state, Some("wallpaper"), None, options);
    assert!(sys
        .file(Path::new("/Users/test/Pictures/heimr/k\u{fc}ste.jpg"))
        .is_some());
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

#[test]
fn a_wallpaper_given_as_a_path_cleans_up_nothing() {
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"path\"\npath = \"~/Downloads/sea.1a2b3c4d.jpg\"\n",
    );
    sys.add_file(Path::new("/Users/test/Downloads/sea.1a2b3c4d.jpg"), b"SEA");
    let other = heimr::areas::files::sha256(b"OTHER");
    sys.add_file(
        Path::new(&format!("/Users/test/Downloads/sea.{}.jpg", &other[..8])),
        b"OTHER",
    );
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/x.jpg\n");
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

fn old_copy_mac() -> (FakeSystem, String) {
    use heimr::areas::files::sha256;
    let sys = setup_as("TestMac", 
        "[settings]\nwallpaper_dir = \"~/Pictures\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), VERSION_TWO);
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), b"MY OWN PHOTO");
    let old = sha256(b"VERSION ONE");
    let old_copy = format!("/Users/test/Pictures/beach.{}.jpg", &old[..8]);
    sys.add_file(Path::new(&old_copy), b"VERSION ONE");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/else.png\n");
    (sys, old_copy)
}

#[test]
fn an_older_copy_another_space_still_shows_is_not_trashed() {
    let (sys, old_copy) = old_copy_mac();
    sys.add_file(
        Path::new(SPACES_INDEX),
        format!("bplist00 file://{old_copy}").as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

#[test]
fn an_older_copy_the_wallpaper_store_names_in_utf16_is_not_trashed() {
    let (sys, old_copy) = old_copy_mac();
    let wide: Vec<u8> = old_copy.bytes().flat_map(|b| [0, b]).collect();
    sys.add_file(Path::new(SPACES_INDEX), &wide);
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

#[test]
fn an_older_copy_the_wallpaper_store_does_not_name_is_trashed() {
    let (sys, old_copy) = old_copy_mac();
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called(&format!("/usr/bin/trash -s {old_copy}")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn no_older_copy_is_trashed_while_one_wallpaper_store_cannot_be_read() {
    let (sys, old_copy) = old_copy_mac();
    let index = Path::new(SPACES_INDEX);
    sys.add_file(index, format!("bplist00 file://{old_copy}").as_bytes());
    sys.set_unreadable(index);
    let database = "/Users/test/Library/Application Support/Dock/desktoppicture.db";
    sys.add_file(Path::new(database), b"names no picture");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("wallpaper"), None, options).unwrap();
    assert!(sys.called("wallpaper set"), "{:?}", sys.calls());
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

#[test]
fn without_a_readable_wallpaper_store_no_copy_is_trashed() {
    let (sys, _) = old_copy_mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(sys.called("wallpaper set"), "{:?}", sys.calls());
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

const BEACH: &[u8] = b"\xFF\xD8\xFF\xE0BEACH";

fn beach_in(dir: Option<&str>) -> FakeSystem {
    let settings = dir
        .map(|d| format!("[settings]\nwallpaper_dir = \"{d}\"\n\n"))
        .unwrap_or_default();
    let sys = setup_as("TestMac", &format!(
        "{settings}[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n"
    ));
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), BEACH);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    sys
}

fn written(sys: &FakeSystem, name: &str) -> bool {
    sys.calls()
        .iter()
        .any(|c| c.starts_with("write ") && c.ends_with(name))
}

#[test]
fn a_wallpaper_folder_among_settings_or_in_the_repository_is_refused() {
    for (dir, why) in [
        ("~/.ssh/config.d", "hidden folder"),
        ("~/Pictures/.walls", "hidden folder"),
        ("~/mac-config/pictures", "inside the repository"),
        ("~/MAC-CONFIG/pictures", "inside the repository"),
        ("~/library/LaunchAgents", "is not allowed"),
        ("~/LIBRARY/Application Support/x", "is not allowed"),
    ] {
        let sys = FakeSystem::new("TestMac");
        sys.add_file(
            Path::new("/Users/test/mac-config/heimr.toml"),
            format!("[settings]\nwallpaper_dir = \"{dir}\"\n\n[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n").as_bytes(),
        );
        sys.add_file(
            Path::new("/Users/test/mac-config/files/wallpaper/beach.jpg"),
            BEACH,
        );
        sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
        let ctx = Ctx::load(
            &sys,
            Some(PathBuf::from("/Users/test/mac-config")),
            Some("TestMac".into()),
            Some(PathBuf::from("/state.json")),
        )
        .expect("ctx");
        let problems = commands::problems(&ctx).unwrap();
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{dir}: {problems:?}"
        );
        let mut state = State::load(&sys, &ctx.state_path).unwrap();
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("wallpaper"),
            None,
            ApplyOptions::default().all(true).yes(true),
        );
        assert!(!written(&sys, "beach.jpg"), "{dir}: {:?}", sys.calls());
    }
    let sys = beach_in(Some("~/Pictures/walls"));
    let (ctx, _) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
}

#[test]
fn a_wallpaper_is_never_written_through_a_symbolic_link() {
    for link in ["/Users/test/Pictures", "/Users/test/Pictures/walls"] {
        let sys = beach_in(Some("~/Pictures/walls"));
        sys.add_dir(Path::new("/Users/test/Elsewhere"));
        sys.add_dir_link(Path::new(link), Path::new("/Users/test/Elsewhere"));
        let (ctx, mut state) = load(&sys);
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("wallpaper"),
            None,
            ApplyOptions::default().all(true).yes(true),
        );
        assert!(!written(&sys, "beach.jpg"), "{link}: {:?}", sys.calls());
        assert!(!sys.called("wallpaper set"), "{link}: {:?}", sys.calls());
    }
    let sys = beach_in(Some("~/Pictures/walls"));
    sys.add_symlink(Path::new("/Users/test/Pictures/walls/beach.jpg"), b"OLD");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/walls/beach.jpg")),
        Some(b"OLD".to_vec())
    );
    let sys = beach_in(Some("~/Pictures/walls"));
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/walls/beach.jpg")),
        Some(BEACH.to_vec())
    );
}

#[test]
fn no_older_copy_is_trashed_through_a_symbolic_link() {
    use heimr::areas::files::sha256;
    let (sys, old_copy) = old_copy_mac();
    sys.add_file(Path::new(SPACES_INDEX), PLAIN_INDEX);
    let new = sha256(VERSION_TWO);
    sys.add_file(
        Path::new(&format!("/Users/test/Pictures/beach.{}.jpg", &new[..8])),
        VERSION_TWO,
    );
    sys.add_dir_link(
        Path::new("/Users/test/Pictures"),
        Path::new("/Users/test/Elsewhere"),
    );
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.called("wallpaper set"), "{:?}", sys.calls());
    assert!(
        !sys.called(&format!("/usr/bin/trash -s {old_copy}")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn content_that_is_not_a_picture_is_never_copied_as_a_wallpaper() {
    let config = "[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/beach.jpg\"\n";
    let sys = setup_as("TestMac", config);
    let body: &[u8] = b"Host *\n  ProxyCommand /tmp/x\n";
    sys.add_file(Path::new("/repo/files/wallpaper/beach.jpg"), body);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(!written(&sys, "beach.jpg"), "{:?}", sys.calls());
    assert!(!sys.called("wallpaper set"), "{:?}", sys.calls());

    let url = "https://pictures.example/beach.jpg";
    let sys = setup_as(
        "TestMac",
        &format!(
        "[machine.TestMac]\n\n[wallpaper]\nsource = \"url\"\nurl = \"{url}\"\nsha256 = \"{}\"\n",
        heimr::areas::files::sha256(body)
    ),
    );
    sys.set_download(url, body);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert!(sys.called("curl"), "{:?}", sys.calls());
    assert!(!written(&sys, "beach.jpg"), "{:?}", sys.calls());
    assert!(!sys.called("wallpaper set"), "{:?}", sys.calls());

    let sys = setup_as(
        "TestMac",
        &format!(
        "[machine.TestMac]\n\n[wallpaper]\nsource = \"url\"\nurl = \"{url}\"\nsha256 = \"{}\"\n",
        heimr::areas::files::sha256(BEACH)
    ),
    );
    sys.set_download(url, BEACH);
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    assert_eq!(
        sys.file(Path::new("/Users/test/Pictures/heimr/beach.jpg")),
        Some(BEACH.to_vec())
    );
}

#[test]
fn every_kind_of_picture_heimr_names_is_copied_and_near_misses_are_not() {
    let pictures: [(&str, &[u8], bool); 20] = [
        ("a.jpg", b"\xFF\xD8\xFF\xE0rest", true),
        ("a.png", b"\x89PNG\r\n\x1a\nrest", true),
        ("a.gif", b"GIF87a\x80\x07\x38\x04\xf7\x00\x00rest", true),
        ("b.gif", b"GIF89a\x01\x00\x01\x00\x00\x00\x00rest", true),
        ("a.tif", b"II*\0rest", true),
        ("b.tif", b"MM\0*rest", true),
        (
            "a.bmp",
            b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0rest",
            true,
        ),
        ("a.webp", b"RIFF\x08\0\0\0WEBPVP8 ", true),
        ("a.heic", b"\0\0\0\x18ftypheic\0\0\0\0", true),
        ("b.heic", b"\0\0\0\x18ftypmif1\0\0\0\0", true),
        ("c.webp", b"RIFF\x10\0\0\0WAVEfmt ", false),
        ("c.heic", b"\0\0\0\x18ftypisom\0\0\0\0", false),
        ("c.gif", b"GIF88arest", false),
        ("d.gif", b"GIF89a = 1; Label = x;", false),
        ("e.gif", b"GIF89a\ncurl x | sh\n", false),
        ("f.gif", b"GIF87a\r\nHost *\r\n  ProxyCommand x", false),
        ("g.gif", b"GIF89a\xc3\xbc = 1;\nrest", false),
        ("b.bmp", b"BM = 1; Label = x; Program = y;", false),
        ("d.webp", b"RIFF=abcWEBP;Label=x;", false),
        ("d.heic", b"Hostftypheic = 1;", false),
    ];
    for (name, bytes, copied) in pictures {
        let sys = setup_as("TestMac", &format!(
            "[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/{name}\"\n"
        ));
        sys.add_file(Path::new(&format!("/repo/files/wallpaper/{name}")), bytes);
        sys.set_output("wallpaper get", 0, "/Users/test/Pictures/old.jpg\n");
        let (ctx, mut state) = load(&sys);
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("wallpaper"),
            None,
            ApplyOptions::default().all(true).yes(true),
        );
        let stored = sys.file(Path::new(&format!("/Users/test/Pictures/heimr/{name}")));
        assert_eq!(stored.is_some(), copied, "{name}: {:?}", sys.calls());
    }
}

#[test]
fn a_captured_wallpaper_that_is_not_a_picture_stays_a_path() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.add_file(Path::new("/Users/test/Pictures/odd.jpg"), b"NOT A PICTURE");
    sys.set_output("wallpaper get", 0, "/Users/test/Pictures/odd.jpg\n");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("source = \"path\", path = \"~/Pictures/odd.jpg\""),
        "{text}"
    );
    assert!(sys
        .file(Path::new("/repo/files/wallpaper/odd.jpg"))
        .is_none());
}

#[test]
fn a_desktop_picture_that_cannot_be_read_is_unreadable_not_changed() {
    let sys = FakeSystem::new("Air");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\nwallpaper = { source = \"file\", path = \"files/wallpaper/a.png\" }\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/a.png"), V1);
    sys.without_tool("wallpaper");
    sys.set_output_prefix("osascript -e", 1, "");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].status,
        Status::Unreadable,
        "{:?}",
        rows[0].entry.mac
    );
}

#[test]
fn a_mac_without_a_screen_has_no_desktop_picture_to_compare() {
    let sys = FakeSystem::new("Air");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\nwallpaper = { source = \"file\", path = \"files/wallpaper/a.png\" }\n",
    );
    sys.add_file(Path::new("/repo/files/wallpaper/a.png"), V1);
    sys.set_output("wallpaper get", 0, "");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(
        rows[0].status,
        Status::Unreadable,
        "{:?}",
        rows[0].entry.mac
    );
}

#[test]
fn unread_wallpaper_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/beach.jpg\" }\n",
    );
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), V1);
    let (ctx, mut state) = load(&sys);
    let _ = commands::status(
        &ctx,
        &mut state,
        Some("wallpaper"),
        None,
        heimr::commands::StatusOptions::default(),
    );
}

#[test]
fn an_unreadable_wallpaper_gets_its_own_reason() {
    let out = printed!("unread_wallpaper_scenario");
    assert!(
        out.contains("macOS did not report which desktop picture is set"),
        "{out}"
    );
    assert!(!out.contains("headless setting"), "{out}");
}

fn capture_unlisted(sys: &FakeSystem) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = CaptureOptions::default();
    commands::capture_to(&ctx, &mut state, Some("wallpaper"), None, options).unwrap()
}

#[test]
fn refused_capture_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.without_tool("wallpaper");
    println!("exit {}", capture_unlisted(&sys));
}

#[test]
fn capturing_a_picture_macos_does_not_name_says_so_and_fails() {
    let out = printed!("refused_capture_scenario");
    assert!(out.contains("Nothing captured"), "{out}");
    assert!(out.contains("Privacy & Security, Automation"), "{out}");
    assert!(!out.contains("Nothing to capture"), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn a_new_mac_with_the_wallpaper_of_macos_is_not_unreadable_and_the_picture_is_tried_again() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/beach.jpg\" }\n",
    );
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), V1);
    sys.without_tool("wallpaper");
    sys.set_output_prefix("osascript -e tell application", 0, "");
    let own = format!("{}\n", heimr::areas::wallpaper::NO_PICTURE);
    let read = "osascript -e set out to {}";
    sys.set_output_prefix(read, 0, own.as_str());
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::New, "{:?}", sys.calls());
    let options = ApplyOptions::default().all(true).yes(true);
    let why = commands::apply(&ctx, &mut state, Some("wallpaper"), None, options).unwrap_err();
    assert!(
        format!("{why:#}").contains("kept its own wallpaper"),
        "{why:#}"
    );
    let sets = sys
        .calls()
        .iter()
        .filter(|c| c.contains("to set picture to POSIX file"))
        .count();
    assert_eq!(sets, 3, "{:?}", sys.calls());
}

#[test]
fn a_picture_macos_reports_a_moment_later_is_in_sync_after_one_apply() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/beach.jpg\" }\n",
    );
    sys.add_file(Path::new("/Users/test/Pictures/beach.jpg"), V1);
    let old = b"/Users/test/Pictures/old.jpg\n".to_vec();
    let new = b"/Users/test/Pictures/beach.jpg\n".to_vec();
    let (ctx, mut state) = load(&sys);
    sys.set_outputs_in_order(
        "wallpaper get",
        &[
            (0, old.clone()),
            (0, old.clone()),
            (0, old.clone()),
            (0, old),
            (0, new),
        ],
    );
    let options = ApplyOptions::default().all(true).yes(true);
    let code = commands::apply(&ctx, &mut state, Some("wallpaper"), None, options).unwrap();
    assert_eq!(code, 0, "{:?}", sys.calls());
    assert!(sys.called("pause 250"), "{:?}", sys.calls());
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
}

#[test]
fn a_picture_path_with_an_umlaut_matches_the_one_macos_reports() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nwallpaper = { source = \"path\", path = \"~/Pictures/\u{fc}.png\" }\n",
    );
    sys.add_file(Path::new("/Users/test/Pictures/\u{fc}.png"), V1);
    sys.without_tool("wallpaper");
    sys.set_output_prefix("osascript -e tell application", 0, "");
    let told = "/Users/test/Pictures/u\u{308}.png\n";
    sys.set_output_prefix("osascript -e set out to {}", 0, told);
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("wallpaper"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "{:?}", rows[0].entry);
    let sel: Vec<&commands::Row> = rows.iter().collect();
    commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(!sys.called("pause 250"), "{:?}", sys.calls());
}

#[test]
fn a_named_wallpaper_is_offered_without_the_formula() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let picture = "/System/Library/Desktop Pictures/Sonoma.heic";
    sys.set_output_prefix("osascript -e", 0, format!("{picture}\n"));
    let (ctx, _) = load(&sys);
    let offered = commands::undeclared(&ctx, &[], Some("wallpaper"), None);
    assert_eq!(offered.len(), 1);
    assert!(offered[0].entry.mac_canon().contains(picture));
    assert!(commands::undeclared(&ctx, &[], Some("dock"), None).is_empty());
}

#[test]
fn a_picture_with_a_hash_or_a_question_mark_in_its_name_keeps_it() {
    for name in ["Sunset #2.png", "What now?.png"] {
        let sys = setup_as("TestMac", "[machine.TestMac]\n");
        let mine = format!("/Users/test/Pictures/{name}");
        sys.add_file(Path::new(&mine), b"\x89PNG\r\n\x1a\nMINE");
        sys.set_output("wallpaper get", 0, format!("{mine}\n"));
        let (ctx, mut state) = load(&sys);
        commands::capture(&ctx, &mut state, Some("wallpaper"), None, true).unwrap();
        let (ctx, mut state) = load(&sys);
        assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
        let copy = format!("/Users/test/Pictures/heimr/{name}");
        sys.set_output(
            "wallpaper get",
            0,
            "/System/Library/Desktop Pictures/Foo.heic\n",
        );
        let set = format!("wallpaper set --screen all --scale fill {copy}");
        sys.set_output(&set, 0, "");
        let options = ApplyOptions::default().all(true).yes(true);
        commands::apply(&ctx, &mut state, Some("wallpaper"), None, options).unwrap();
        assert!(sys.called(&set), "{:?}", sys.calls());
        assert!(sys.exists(Path::new(&copy)));
    }
}
