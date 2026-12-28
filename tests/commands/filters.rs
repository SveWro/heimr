use crate::support::{dict, int, load, load_as, setup_as, text};
use heimr::commands;
use heimr::commands::{CaptureOptions, Side};
use heimr::model::{Entry, Status, Val};
use plist::Value;

fn status(rows: &[commands::Row], id: &str) -> Status {
    rows.iter()
        .find(|r| r.entry.id == id)
        .map(|r| r.status)
        .unwrap_or_else(|| panic!("no row {id}"))
}

#[test]
fn a_filter_matches_whole_path_segments() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nauto = 1\n\"auto-delay\" = 1\n\n[defaults.\"dev.tx\"]\nz = 1\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("auto", int(1)), ("auto-delay", int(1))]),
    );
    sys.set_plist("defaults export dev.tx -", &dict(&[("z", int(1))]));
    let (ctx, state) = load(&sys);
    let ids = |f: &str| -> Vec<String> {
        commands::collect(&ctx, &state, Some("defaults"), Some(f))
            .unwrap()
            .into_iter()
            .map(|r| r.entry.id.to_string())
            .collect()
    };
    assert_eq!(ids("dev.t/auto"), vec!["dev.t/auto"]);
    assert_eq!(ids("dev.t"), vec!["dev.t/auto", "dev.t/auto-delay"]);
    assert_eq!(ids("dev.t/"), vec!["dev.t/auto", "dev.t/auto-delay"]);
    assert_eq!(ids("auto-delay"), vec!["dev.t/auto-delay"]);
    assert!(ids("dev.").is_empty());
}

#[test]
fn a_domain_filter_never_decides_the_other_direction() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"dev.t\"]\nmine = 1\ntheirs = 2\nboth = 3\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("mine", int(5)), ("theirs", int(1)), ("both", int(9))]),
    );
    let (ctx, mut state) = load(&sys);
    for k in ["mine", "theirs", "both"] {
        state.set(&format!("defaults/dev.t/{k}"), "i:1".into());
    }
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(status(&rows, "dev.t/mine"), Status::Capture);
    assert_eq!(status(&rows, "dev.t/theirs"), Status::Apply);
    assert_eq!(status(&rows, "dev.t/both"), Status::Conflict);
    let ids = |side: Side, f: &str| -> Vec<String> {
        let rows = commands::collect(&ctx, &state, Some("defaults"), Some(f)).unwrap();
        commands::selection(&rows, side, false, Some(f))
            .into_iter()
            .map(|r| r.entry.id.to_string())
            .collect()
    };
    assert_eq!(ids(Side::Repo, "dev.t"), vec!["dev.t/theirs"]);
    assert_eq!(ids(Side::Mac, "dev.t"), vec!["dev.t/mine"]);
    assert_eq!(ids(Side::Repo, "dev.t/mine"), vec!["dev.t/mine"]);
    assert_eq!(ids(Side::Mac, "dev.t/theirs"), vec!["dev.t/theirs"]);
    assert_eq!(ids(Side::Repo, "dev.t/both"), vec!["dev.t/both"]);
}

fn entry(area: &str, id: &str, label: &str) -> Entry {
    Entry {
        id: heimr::model::EntryId::parse(heimr::areas::AreaKind::parse(area).unwrap(), id).unwrap(),
        label: label.into(),
        display: None,
        repo: Some(Val::Present),
        mac: None,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

#[test]
fn filters_find_packages_and_names_with_spaces() {
    use commands::{filter_matches, names_entry};
    let tf = entry(
        "packages",
        "formula/hashicorp/tap/terraform",
        "formula hashicorp/tap/terraform",
    );
    assert!(filter_matches(&tf, "terraform"));
    assert!(names_entry(&tf, "terraform"));
    assert!(names_entry(&tf, "hashicorp/tap/terraform"));
    let tap = entry("packages", "tap/hashicorp/tap", "tap hashicorp/tap");
    assert!(filter_matches(&tap, "tap"), "the kind word still filters");
    assert!(
        !names_entry(&tap, "tap"),
        "a tap is not named by its last part"
    );
    let mut fcp = entry("packages", "mas/424389933", "mas Final Cut Pro (424389933)");
    fcp.display = Some("Final Cut Pro".into());
    assert!(filter_matches(&fcp, "Final Cut Pro"));
    assert!(filter_matches(&fcp, "Cut Pro"));
    assert!(!filter_matches(&fcp, "Final Pro"));
    assert!(names_entry(&fcp, "Final Cut Pro"));
    assert!(names_entry(&fcp, "424389933"));
    let whole = entry(
        "defaults",
        "whole:com.apple.dock",
        "com.apple.dock (whole domain)",
    );
    assert!(names_entry(&whole, "com.apple.dock"));
    let file = entry("files", ".config/git/config", "~/.config/git/config");
    assert!(
        !filter_matches(&file, "config"),
        "the file name alone does not match a file entry"
    );
    let key = entry(
        "defaults",
        "com.apple.dock/autohide",
        "com.apple.dock autohide",
    );
    assert!(filter_matches(&key, " com.apple.dock autohide "));
}

#[test]
fn status_searches_loosely_when_nothing_is_named() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"dev.t\"]\nautohide = 1\nother = 2\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("autohide", int(1)), ("other", int(2))]),
    );
    let (ctx, state) = load(&sys);
    let (rows, loose) = commands::search(&ctx, &state, None, Some("auto")).unwrap();
    assert!(loose);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry.id, "dev.t/autohide");
    let (rows, loose) = commands::search(&ctx, &state, None, Some("autohide")).unwrap();
    assert!(!loose);
    assert_eq!(rows.len(), 1);
    assert!(commands::collect(&ctx, &state, None, Some("auto"))
        .unwrap()
        .is_empty());
    let (rows, loose) = commands::search(&ctx, &state, None, Some("nothing-like-it")).unwrap();
    assert!(rows.is_empty() && !loose);
}

#[test]
fn a_word_that_is_not_an_area_is_taken_as_the_filter() {
    let dir = std::env::temp_dir().join(format!("heimr-filter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.T]\n\n[manage]\nfiles = false\nsudo = false\npackages = false\napps = false\nappearance = false\nmenubar = false\nterminal = false\ndock = false\nwallpaper = false\n\n[defaults.\"dev.heimr.filtertest\"]\nk = 1\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["--repo", dir.to_str().unwrap(), "--machine", "T"])
            .arg("--state")
            .arg(dir.join("state.json"))
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["status", "k"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("dev.heimr.filtertest k"), "{text}");
    let out = run(&["status", "no-such-thing"]);
    let text = String::from_utf8_lossy(&out.stdout);
    let hint = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("Nothing matches \"no-such-thing\""), "{text}");
    assert!(
        hint.contains("search no-such-thing\" looks for it in Homebrew and the App Store)"),
        "{hint}"
    );
    let out = run(&["status", "defaults", "k"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("dev.heimr.filtertest k"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filters_through_capture_and_apply() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[packages]\nformulae = [\"hashicorp/tap/terraform\"]\n",
    );
    sys.set_output("brew info --json=v2 --installed", 0, "{\"formulae\":[{\"name\":\"jq\",\"full_name\":\"jq\",\"installed\":[{\"installed_on_request\":true}]}],\"casks\":[]}");
    sys.set_output("brew tap", 0, "");
    sys.set_output(
        "mas list",
        0,
        "424389933  Final Cut Pro  (10.8)\n497799835  Xcode  (16.0)\n",
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("packages/formula/hashicorp/tap/terraform", "present".into());
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("terraform")).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "{:?}",
        rows.iter()
            .map(|r| r.entry.id.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(rows[0].status, Status::Capture);
    assert_eq!(
        commands::selection(&rows, Side::Repo, false, Some("terraform")).len(),
        1,
        "the package name decides the other direction"
    );
    assert_eq!(
        commands::selection(&rows, Side::Repo, false, Some("hashicorp/tap")).len(),
        0,
        "a folder-like prefix does not"
    );
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        Some("Final Cut Pro"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("{ name = \"Final Cut Pro\", id = 424389933 }"),
        "{t}"
    );
    assert!(!t.contains("Xcode"), "{t}");
}

#[test]
fn a_domain_filter_decides_first_contact_entries() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"dev.t\"]\nsize = 36\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("size", Value::Integer(64.into()))]),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t")).unwrap();
    assert_eq!(rows[0].status, Status::New);
    let apply = commands::selection(&rows, Side::Repo, false, Some("dev.t"));
    let capture = commands::selection(&rows, Side::Mac, false, Some("dev.t"));
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        apply.is_empty() && capture.is_empty(),
        "a domain filter decided a first-contact entry; shared now: {t}"
    );
}

#[test]
fn a_written_out_path_names_the_file_and_its_folder() {
    use std::path::Path;
    let sys = setup_as("Air", "[machine.Air]\n");
    for rel in [".zshenv", ".config/tool/rc", ".config/other"] {
        sys.add_file(Path::new(&format!("/repo/files/home/{rel}")), b"a\n");
        sys.add_file(Path::new(&format!("/Users/test/{rel}")), b"a\n");
    }
    let (ctx, state) = load(&sys);
    let labels = |f: &str| -> Vec<String> {
        let mut found: Vec<String> = commands::collect(&ctx, &state, Some("files"), Some(f))
            .unwrap()
            .into_iter()
            .map(|r| r.entry.label)
            .collect();
        found.sort();
        found
    };
    assert_eq!(labels("/Users/test/.zshenv"), ["~/.zshenv"]);
    assert_eq!(labels("~/.zshenv"), ["~/.zshenv"]);
    assert_eq!(labels("/Users/test/.config/tool"), ["~/.config/tool/rc"]);
    assert_eq!(
        labels("~/.config"),
        ["~/.config/other", "~/.config/tool/rc"]
    );
    assert!(labels("/Users/testing/.zshenv").is_empty());
    assert!(labels("~/.zsh").is_empty());
    let (rows, loose) =
        commands::search(&ctx, &state, Some("files"), Some("/Users/test/.zshenv")).unwrap();
    assert!(!loose);
    assert_eq!(rows.len(), 1);
}

#[test]
fn the_words_after_a_command_name_its_area_and_filter() {
    assert_eq!(commands::scope_words(None, None), "");
    assert_eq!(commands::scope_words(Some("dock"), None), " dock");
    assert_eq!(
        commands::scope_words(Some("packages"), Some("Final Cut")),
        " packages 'Final Cut'"
    );
    assert_eq!(commands::scope_words(None, Some(" firefox ")), " firefox");
    assert_eq!(commands::scope_words(Some("dock"), Some("  ")), " dock");
}

#[test]
fn several_words_are_one_filter_and_wrong_use_ends_with_two() {
    let dir = std::env::temp_dir().join(format!("heimr-words-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.T]\n\n[manage]\nfiles = false\nsudo = false\npackages = false\napps = false\nappearance = false\nmenubar = false\nterminal = false\ndock = false\nwallpaper = false\n\n[defaults.\"dev.heimr.filtertest\"]\nk = 1\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["--repo", dir.to_str().unwrap(), "--machine", "T"])
            .arg("--state")
            .arg(dir.join("state.json"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let (code, text) = run(&["status", "defaults", "no", "such", "thing"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("Nothing matches \"no such thing\""), "{text}");
    let (code, text) = run(&["status", "no", "such"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("Nothing matches \"no such\""), "{text}");
    let wrong: [(&[&str], &str); 6] = [
        (&["--json", "diff"], "--json is available"),
        (&["capture", "--to", "nowhere"], "is none of them"),
        (&["capture", "--move"], "--move needs an area and --to"),
        (
            &["sync", "--prefer", "both"],
            "--prefer takes remote or local",
        ),
        (
            &["set", "dev.heimr.filtertest", "k", "1", "--type", "strng"],
            "--type takes bool, int, float, string, date, data, list or dict",
        ),
        (&["add", "thing", "--mas", "0"], "--mas"),
    ];
    for (args, said) in wrong {
        let (code, text) = run(args);
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains(said), "{args:?}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_suggested_command_quotes_the_filter_for_the_shell() {
    assert_eq!(commands::scope_words(None, None), "");
    assert_eq!(
        commands::scope_words(Some("packages"), Some("cask/pinta")),
        " packages cask/pinta"
    );
    assert_eq!(
        commands::scope_words(Some("defaults"), Some("dark mode")),
        " defaults 'dark mode'"
    );
    assert_eq!(
        commands::scope_words(None, Some("it's $HOME \"x\"")),
        " 'it'\\''s $HOME \"x\"'"
    );
    assert_eq!(commands::scope_words(None, Some("~/.zshrc")), " '~/.zshrc'");
}

#[test]
fn a_mac_without_its_section_changes_nothing_and_capture_asks_for_yes() {
    let dir = std::env::temp_dir().join(format!("heimr-name-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.Elsewhere]\n\n[manage]\nfiles = false\nsudo = false\npackages = false\napps = false\nappearance = false\nmenubar = false\nterminal = false\ndock = false\nwallpaper = false\n\n[defaults.\"dev.heimr.filtertest\"]\nk = 1\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(["--repo", dir.to_str().unwrap()])
            .arg("--state")
            .arg(dir.join("state.json"))
            .args(args)
            .env_remove("HEIMR_MACHINE")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let (code, said) = run(&["capture", "defaults", "--all", "--yes"]);
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("has no [machine] section of that name"),
        "{said}"
    );
    let (code, said) = run(&["status", "defaults"]);
    assert_eq!(code, Some(0), "{said}");
    let (code, said) = run(&["--machine", "Elsewhere", "capture", "defaults", "--all"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("--yes writes"), "{said}");
    let config = std::fs::read_to_string(dir.join("heimr.toml")).unwrap();
    assert!(config.contains("k = 1"), "{config}");
    let _ = std::fs::remove_dir_all(&dir);
}
