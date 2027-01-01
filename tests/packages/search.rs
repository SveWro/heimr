use crate::support::{child, load, printed, text};
use heimr::fake::FakeSystem;
use heimr::search::{AddOptions, Kind, SearchOptions};
use heimr::system::System;
use std::path::Path;

const CACHE: &str = "/Users/test/Library/Caches/Homebrew/api/internal";
const TAPS: &str = "/opt/homebrew/Library/Taps";

const CONFIG: &str = r#"[tap]
name = "me/mac"
url = "https://example.invalid/mac.git"

[packages]
formulae = ["acme/tools/widget", "other/tap/ghost", "rgbds"]
casks = ["me/mac/editor@2"]
appstore = [{ name = "Listed Only", id = 77 }, { name = "Xcode", id = 497 }]

[machine.TestMac]
"#;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn index(generated_at: u64, extra: &str) -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": generated_at},
        "formulae": {
            "ripgrep": {"desc": "Search tool", "homepage": "https://github.com/BurntSushi/ripgrep", "stable_version": "15.2.0", "executables": ["rg"]},
            "rgbds": {"desc": "Game Boy tools", "stable_version": "1.0.4",
                      "executables": ["rgbasm", "rgblink"]},
            "rgf": {"desc": "Forest library", "stable_version": "3.12.0", "executables": ["rgf"]},
            "faust": {"desc": "Signal processing", "stable_version": "2.88.0",
                      "executables": ["encoder", "faust2firefox", "faust2wasm"]},
            "simh": {"desc": "Simulator", "stable_version": "3.12", "executables": ["altair", "editor-old", "editor"]},
            extra: {"desc": "Only in this index", "stable_version": "1.0", "executables": []}
        },
        "casks": {
            "firefox": {"desc": "Web browser", "homepage": "https://www.mozilla.org/firefox/", "names": ["Firefox"], "version": "159.0",
                        "auto_updates": true, "raw_artifacts": [[":app", ["Firefox.app"]]]},
            "editor": {"desc": "Code editor", "names": ["Editor"], "version": "4.0",
                       "auto_updates": true, "raw_artifacts": [[":app", ["Editor.app"]]]},
            "font-sample": {"desc": "Sample", "names": ["Sample"], "version": "1.0",
                            "raw_artifacts": [[":font", ["Sample.ttf"]]]},
            "sample-driver": {"desc": "Driver", "names": ["Driver"], "version": "1.0",
                              "raw_artifacts": [[":pkg", ["Driver.pkg"]], [":binary", ["drv"]]]},
            "sample-cli": {"desc": "Command", "names": ["Command"], "version": "1.0",
                           "raw_artifacts": [[":binary", ["sample"]]]},
            "sample-saver": {"desc": "Saver", "names": ["Saver"], "version": "1.0",
                             "raw_artifacts": [[":screen_saver", ["Sample.saver"]]]}
        },
        "formula_aliases": {"rg": "ripgrep", "grepper": "ripgrep"},
        "formula_renames": {"oldgrep": "ripgrep"},
        "cask_renames": {"oldfox": "firefox"}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn tap_file(sys: &FakeSystem, path: &str, text: &str) {
    sys.add_file(&Path::new(TAPS).join(path), text.as_bytes());
}

fn mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    sys.add_file(
        &Path::new(CACHE).join("packages.arm64_test.jws.json"),
        index(now(), "fresh").as_bytes(),
    );
    sys.add_file(
        Path::new("/repo/Casks/editor@2.rb"),
        b"cask \"editor@2\" do\n  version \"2.9\"\n  name \"Editor\"\n  desc \"Code editor, version 2\"\n  app \"Editor.app\"\nend\n",
    );
    sys.set_output("brew --repository", 0, "/opt/homebrew\n");
    tap_file(
        &sys,
        "acme/homebrew-tools/Formula/widget.rb",
        "class Widget < Formula\n  desc \"Makes widgets\"\n  homepage \"https://widgets.example/\"\n  version \"2.1\"\nend\n",
    );
    tap_file(
        &sys,
        "acme/homebrew-tools/Casks/gadget.rb",
        "cask \"gadget\" do\n  version \"3.0\"\n  name \"Gadget\"\n  desc \"Widget viewer\"\n  homepage \"https://gitlab.com/acme/gadget\"\n  auto_updates true\n  app \"Gadget.app\"\nend\n",
    );
    tap_file(
        &sys,
        "plain/homebrew-root/widgetize.rb",
        "class Widgetize < Formula\n  desc \"Top level formula\"\nend\n",
    );
    tap_file(&sys, "plain/homebrew-root/README.md", "widget\n");
    tap_file(
        &sys,
        "homebrew/homebrew-core/Formula/widget-core.rb",
        "class WidgetCore < Formula\n  desc \"Indexed elsewhere\"\nend\n",
    );
    tap_file(
        &sys,
        "me/homebrew-mac/Casks/widget-stale.rb",
        "cask \"widget-stale\" do\n  version \"0.1\"\nend\n",
    );
    sys.set_output(
        "brew list --formula --full-name",
        0,
        "acme/tools/widget\nrgbds\n",
    );
    sys.set_output("brew list --cask --full-name", 0, "me/mac/editor@2\n");
    sys.set_output(
        "mas list",
        0,
        "497  Xcode  (26.0)\n500  Xcode Buddy  (1.0)\n",
    );
    sys.set_output(
        "mas search --json Xcode",
        0,
        concat!(
            "{\"adamID\":11,\"name\":\"DevCleaner for Xcode\",\"version\":\"2.8\",\"developerName\":\"One Minute Games\"}\n",
            "{\"adamID\":12,\"name\":\"Xcode Notes\",\"version\":\"1.1\",\"developerName\":\"Note Makers\"}\n",
            "{\"adamID\":500,\"name\":\"Xcode Buddy\",\"version\":\"1.2\",\"developerName\":\"Buddy GmbH\"}\n",
        ),
    );
    sys.set_output(
        "mas info --json 497",
        0,
        "{\"adamID\":497,\"name\":\"Xcode\",\"version\":\"26.1\",\"developerName\":\"Apple\"}\n",
    );
    sys
}

fn options() -> SearchOptions {
    SearchOptions {
        kinds: vec![Kind::Formula, Kind::Cask],
        with_mas: true,
        offline: false,
        limit: 10,
    }
}

fn run(sys: &FakeSystem, word: &str, options: SearchOptions) {
    let (ctx, _) = load(sys);
    println!("== {word}");
    let code = heimr::search::search(&ctx, word, options).unwrap();
    println!("exit {code}");
}

fn section(printed: &str, word: &str) -> String {
    let start = format!("== {word}\n");
    let from = printed
        .find(&start)
        .unwrap_or_else(|| panic!("no section {word}: {printed}"));
    let rest = &printed[from + start.len()..];
    rest.split("\n== ").next().unwrap_or(rest).to_string()
}

fn rows(section: &str) -> Vec<&str> {
    section
        .lines()
        .skip_while(|l| !l.starts_with("SOURCE"))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .collect()
}

fn row<'a>(section: &'a str, name: &str) -> &'a str {
    rows(section)
        .into_iter()
        .find(|l| l.split_whitespace().any(|w| w == name))
        .unwrap_or_else(|| panic!("no row {name}: {section}"))
}

fn position(section: &str, name: &str) -> usize {
    rows(section)
        .iter()
        .position(|l| l.split_whitespace().any(|w| w == name))
        .unwrap_or_else(|| panic!("no row {name}: {section}"))
}

#[test]
fn packages_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    for word in [
        "widget", "editor", "ghost", "rg", "RG", "firefox", "oldgrep", "OLDGREP", "grepper",
        "oldfox", "sample",
    ] {
        run(&sys, word, options());
    }
    let formulae = SearchOptions {
        kinds: vec![Kind::Formula],
        ..options()
    };
    run(&sys, "gadget", formulae);
    let few = SearchOptions {
        limit: 2,
        with_mas: false,
        ..options()
    };
    run(&sys, "wid", few);
}

#[test]
fn a_formula_from_a_tap_is_found_with_a_tap_as_the_source() {
    let out = section(&printed!("packages_scenario"), "widget");
    let line = row(&out, "acme/tools/widget");
    assert!(line.starts_with("Homebrew tap "), "{out}");
    assert!(line.contains("Makes widgets"), "{out}");
    assert!(line.contains("2.1"), "{out}");
    assert!(line.contains("repo (shared), installed"), "{out}");
}

#[test]
fn a_cask_from_a_tap_is_found_by_its_description() {
    let out = section(&printed!("packages_scenario"), "widget");
    let line = row(&out, "acme/tools/gadget");
    assert!(line.starts_with("Homebrew tap "), "{out}");
    assert!(line.contains("Gadget.app"), "{out}");
    assert!(!line.contains("no auto-updates"), "{out}");
}

#[test]
fn a_tap_without_a_formula_folder_keeps_its_formulae_at_the_top() {
    let out = section(&printed!("packages_scenario"), "widget");
    let line = row(&out, "plain/root/widgetize");
    assert!(line.starts_with("Homebrew tap "), "{out}");
    assert!(!out.contains("README"), "{out}");
}

#[test]
fn the_indexed_taps_and_the_stale_copy_of_the_repos_own_tap_are_not_read() {
    let out = section(&printed!("packages_scenario"), "widget");
    assert!(!out.contains("widget-core"), "{out}");
    assert!(!out.contains("widget-stale"), "{out}");
}

#[test]
fn a_cask_in_the_repository_is_found_with_the_repo_as_the_source() {
    let out = section(&printed!("packages_scenario"), "editor");
    let line = row(&out, "me/mac/editor@2");
    assert!(line.starts_with("repository "), "{out}");
    assert!(line.contains("2.9"), "{out}");
    assert!(line.contains("repo (shared), installed"), "{out}");
    assert!(line.contains("no auto-updates"), "{out}");
}

#[test]
fn a_name_with_a_version_comes_before_a_package_that_only_has_the_command() {
    let out = section(&printed!("packages_scenario"), "editor");
    assert_eq!(position(&out, "editor"), 0, "{out}");
    assert!(
        position(&out, "me/mac/editor@2") < position(&out, "simh"),
        "{out}"
    );
    assert!(row(&out, "simh").contains("editor +2"), "{out}");
}

#[test]
fn a_listed_tap_package_is_found_without_the_tap_on_this_mac() {
    let out = section(&printed!("packages_scenario"), "ghost");
    let line = row(&out, "other/tap/ghost");
    assert!(line.starts_with("Homebrew tap "), "{out}");
    assert!(line.contains("repo (shared)"), "{out}");
    assert!(!line.contains("installed"), "{out}");
}

#[test]
fn the_formula_behind_another_name_comes_first() {
    let printed = printed!("packages_scenario");
    for word in ["rg", "RG"] {
        let out = section(&printed, word);
        assert_eq!(position(&out, "ripgrep"), 0, "{out}");
        assert!(
            out.contains(&format!("{word:?} is another name for the formula ripgrep")),
            "{out}"
        );
    }
    for word in ["oldgrep", "OLDGREP"] {
        let out = section(&printed, word);
        assert_eq!(position(&out, "ripgrep"), 0, "{out}");
        assert!(out.contains("was renamed to ripgrep"), "{out}");
    }
    let out = section(&printed, "grepper");
    assert_eq!(position(&out, "ripgrep"), 0, "{out}");
    let out = section(&printed, "oldfox");
    assert_eq!(position(&out, "firefox"), 0, "{out}");
    assert!(
        out.contains("the cask \"oldfox\" was renamed to firefox"),
        "{out}"
    );
}

#[test]
fn packages_from_the_index_name_homebrew_as_their_source() {
    let printed = printed!("packages_scenario");
    let out = section(&printed, "rg");
    assert!(row(&out, "rgbds").starts_with("Homebrew tool "), "{out}");
    assert!(
        row(&out, "rgbds").contains("repo (shared), installed"),
        "{out}"
    );
    let out = section(&printed, "firefox");
    assert!(row(&out, "firefox").starts_with("Homebrew app "), "{out}");
    assert!(out.contains("SOURCE "), "{out}");
    assert!(!out.contains("TYPE "), "{out}");
}

#[test]
fn the_source_says_what_homebrew_ships_without_the_word_cask() {
    let out = section(&printed!("packages_scenario"), "sample");
    assert!(
        row(&out, "font-sample").starts_with("Homebrew font "),
        "{out}"
    );
    assert!(
        row(&out, "sample-driver").starts_with("Homebrew app "),
        "{out}"
    );
    assert!(
        row(&out, "sample-cli").starts_with("Homebrew tool "),
        "{out}"
    );
    assert!(
        row(&out, "sample-saver").starts_with("Homebrew       "),
        "{out}"
    );
    assert!(!out.contains("cask"), "{out}");
}

#[test]
fn every_source_names_its_publisher() {
    let printed = printed!("packages_scenario");
    let out = section(&printed, "firefox");
    assert!(out.contains("PUBLISHER "), "{out}");
    assert!(row(&out, "firefox").contains(" mozilla.org "), "{out}");
    let out = section(&printed, "rg");
    assert!(
        row(&out, "ripgrep").contains(" github.com/BurntSushi "),
        "{out}"
    );
    let out = section(&printed, "widget");
    assert!(
        row(&out, "acme/tools/widget").contains(" widgets.example "),
        "{out}"
    );
    assert!(
        row(&out, "acme/tools/gadget").contains(" gitlab.com/acme "),
        "{out}"
    );
}

#[test]
fn the_publisher_comes_from_the_homepage() {
    use heimr::search::publisher_of;
    for (page, publisher) in [
        ("", ""),
        ("https://iterm2.com/", "iterm2.com"),
        ("https://www.Mozilla.org/firefox/", "mozilla.org"),
        ("https://github.com/gnachman/gptline", "github.com/gnachman"),
        ("https://github.com", "github.com"),
        ("https://git.sr.ht/~who/tool", "git.sr.ht/~who"),
        (
            "https://fonts.google.com/specimen/Inter",
            "fonts.google.com",
        ),
        (
            "https://web.archive.org/web/20210314185159/https://www.gnome.org/fonts/",
            "gnome.org",
        ),
        ("https://apple.com@other.example:8443/x", "other.example"),
        ("https://other.example?at=github.com/apple", "other.example"),
    ] {
        assert_eq!(publisher_of(page), publisher, "{page}");
    }
}

#[test]
fn the_notes_name_the_command_that_matched() {
    let out = section(&printed!("packages_scenario"), "firefox");
    assert!(row(&out, "faust").contains("faust2firefox +2"), "{out}");
}

#[test]
fn a_fresh_index_gets_no_note_about_its_age() {
    let out = section(&printed!("packages_scenario"), "firefox");
    assert!(!out.contains("days old"), "{out}");
}

#[test]
fn formulae_only_leaves_out_the_casks_of_a_tap() {
    let out = section(&printed!("packages_scenario"), "gadget");
    assert!(out.contains("No match for \"gadget\""), "{out}");
}

#[test]
fn the_last_line_counts_the_matches_that_are_not_shown() {
    let out = section(&printed!("packages_scenario"), "wid");
    assert!(
        out.contains("2 matches for \"wid\", 1 more in Homebrew."),
        "{out}"
    );
    assert!(out.contains("heimr search wid --limit 3"), "{out}");
}

#[test]
fn store_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    run(&sys, "Xcode", options());
    let calls = sys.calls().len();
    run(
        &sys,
        "Xcode",
        SearchOptions {
            offline: true,
            ..options()
        },
    );
    let asked = sys.calls()[calls..]
        .iter()
        .any(|c| c.starts_with("mas search") || c.starts_with("mas info"));
    println!("asked the App Store offline: {asked}");
    run(&sys, "listed", options());
}

fn offline(printed: &str) -> String {
    let (_, second) = printed.split_at(printed.rfind("== Xcode").unwrap());
    section(second, "Xcode")
}

#[test]
fn an_installed_app_the_app_store_search_leaves_out_is_shown() {
    let out = section(&printed!("store_scenario"), "Xcode");
    let line = row(&out, "497");
    assert!(line.starts_with("Apple App Store "), "{out}");
    assert!(line.contains("26.0"), "{out}");
    assert!(line.contains("repo (shared), installed"), "{out}");
}

#[test]
fn an_app_store_app_names_its_developer() {
    let printed = printed!("store_scenario");
    let out = section(&printed, "Xcode");
    assert!(row(&out, "11").contains(" One Minute Games "), "{out}");
    assert!(row(&out, "497").contains(" Apple  "), "{out}");
    assert!(!offline(&printed).contains(" Apple  "), "{printed}");
}

#[test]
fn an_older_mas_without_json_is_asked_again_for_its_plain_list() {
    let sys = mac();
    sys.set_output_full(
        "mas search --json Xcode",
        64,
        "",
        "Error: Unknown option '--json'\n",
    );
    sys.set_output("mas search Xcode", 0, "  11  DevCleaner for Xcode  (2.8)\n");
    let hits = heimr::search::mas_search(&sys, "Xcode");
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].id, hits[0].version.as_str()), (11, "2.8"));
    sys.set_output_full(
        "mas search --json Xcode",
        1,
        "",
        "Error: No apps found in the App Store for search term: Xcode\n",
    );
    assert!(heimr::search::mas_search(&sys, "Xcode").is_empty());
}

#[test]
fn the_app_with_exactly_that_name_comes_first() {
    let out = section(&printed!("store_scenario"), "Xcode");
    assert!(position(&out, "497") < position(&out, "11"), "{out}");
    assert!(position(&out, "500") < position(&out, "11"), "{out}");
}

#[test]
fn an_app_from_the_search_that_is_installed_says_so() {
    let out = section(&printed!("store_scenario"), "Xcode");
    assert!(row(&out, "500").contains("installed"), "{out}");
    assert!(row(&out, "500").contains("1.2"), "{out}");
    assert!(!row(&out, "12").contains("installed"), "{out}");
    assert_eq!(out.matches("Xcode Buddy").count(), 1, "{out}");
}

#[test]
fn offline_shows_the_installed_apps_and_does_not_ask_the_app_store() {
    let printed = printed!("store_scenario");
    let out = offline(&printed);
    assert!(row(&out, "497").contains("installed"), "{out}");
    assert!(!out.contains("DevCleaner"), "{out}");
    assert!(
        printed.contains("asked the App Store offline: false"),
        "{printed}"
    );
}

#[test]
fn an_app_only_listed_in_the_repository_is_found() {
    let out = section(&printed!("store_scenario"), "listed");
    let line = row(&out, "77");
    assert!(line.contains("Listed Only"), "{out}");
    assert!(line.contains("repo (shared)"), "{out}");
    assert!(!line.contains("installed"), "{out}");
}

#[test]
fn stale_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.add_file(
        &Path::new(CACHE).join("packages.arm64_test.jws.json"),
        index(now() - 20 * 86_400, "stale").as_bytes(),
    );
    run(&sys, "firefox", options());
}

#[test]
fn an_index_older_than_two_weeks_is_named() {
    let out = section(&printed!("stale_scenario"), "firefox");
    assert!(
        out.contains("Homebrew's index is 20 days old; brew update fetches the current one"),
        "{out}"
    );
}

#[test]
fn the_newest_of_several_index_files_is_read() {
    let sys = mac();
    sys.add_file(
        &Path::new(CACHE).join("packages.arm64_zzz.jws.json"),
        index(1000, "older").as_bytes(),
    );
    sys.add_file(
        &Path::new(CACHE).join("packages.arm64_aaa.jws.json"),
        index(2000, "old").as_bytes(),
    );
    let idx = heimr::search::load_index(&sys).unwrap().unwrap();
    assert!(idx.has(Kind::Formula, "fresh"));
    assert!(!idx.has(Kind::Formula, "older"));
    assert!(idx.path.unwrap().ends_with("packages.arm64_test.jws.json"));
}

#[test]
fn the_index_for_the_chip_of_this_mac_is_read() {
    let sys = mac();
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"");
    let intel = Path::new(CACHE).join("packages.test.jws.json");
    sys.add_file(&intel, index(now() + 60, "intel").as_bytes());
    let read = |sys: &FakeSystem| heimr::search::load_index(sys).unwrap().unwrap();
    assert!(read(&sys).has(Kind::Formula, "fresh"));
    sys.remove(&Path::new(CACHE).join("packages.arm64_test.jws.json"))
        .unwrap();
    assert!(read(&sys).has(Kind::Formula, "intel"));

    let sys = mac();
    sys.add_file(Path::new("/usr/local/bin/brew"), b"");
    sys.add_file(&intel, index(1000, "intel").as_bytes());
    assert!(read(&sys).has(Kind::Formula, "intel"));
}

#[test]
fn no_index_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.remove(&Path::new(CACHE).join("packages.arm64_test.jws.json"))
        .unwrap();
    sys.set_output("brew search wget", 0, "wget\nwgetpaste\n\nnova\nwgetcask\n");
    sys.set_output("brew search --cask wget", 0, "nova\nwgetcask\nwgetmore\n");
    sys.set_output("brew search --formula wget", 0, "wget\nwgetpaste\n");
    let only = |kinds: &[Kind], limit: usize| SearchOptions {
        kinds: kinds.to_vec(),
        with_mas: false,
        offline: false,
        limit,
    };
    println!("== cask");
    run(&sys, "wget", only(&[Kind::Cask], 1));
    heimr::ui::flush_hints();
    println!("== formula");
    run(&sys, "wget", only(&[Kind::Formula], 15));
    println!("== both");
    run(&sys, "wget", only(&[Kind::Formula, Kind::Cask], 3));
}

#[test]
fn a_search_without_an_index_keeps_the_kind_and_the_limit() {
    let printed = printed!("no_index_scenario");
    let part = |name: &str| {
        let from = printed.split(&format!("== {name}\n")).nth(1).unwrap();
        section(from, "wget")
    };
    let cask = part("cask");
    assert_eq!(rows(&cask).len(), 1, "{cask}");
    assert!(row(&cask, "nova").starts_with("Homebrew "), "{cask}");
    assert!(cask.contains("1 match for \"wget\", 2 more"), "{cask}");
    assert!(
        printed.contains("heimr search wget --cask --limit 3"),
        "{printed}"
    );
    let formula = part("formula");
    assert_eq!(rows(&formula).len(), 2, "{formula}");
    assert!(
        row(&formula, "wget").starts_with("Homebrew tool"),
        "{formula}"
    );
    assert_eq!(rows(&part("both")).len(), 3, "{}", part("both"));
}

#[test]
fn a_brew_search_that_fails_is_no_empty_result() {
    let sys = mac();
    sys.remove(&Path::new(CACHE).join("packages.arm64_test.jws.json"))
        .unwrap();
    let search = |code: i32, stderr: &str| {
        sys.set_output_full("brew search foo", code, "", stderr);
        let (ctx, _) = load(&sys);
        heimr::search::search(&ctx, "foo", options())
    };
    let none = "Error: No formulae or casks found for \"foo\".\n";
    assert_eq!(search(1, none).unwrap(), 0);
    let err = search(
        1,
        "Warning: something else\nError: Failed to download https://formulae.brew.sh/x\n",
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "brew search failed: Failed to download https://formulae.brew.sh/x"
    );
}

#[test]
fn capitals_in_the_tap_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        CONFIG.replace("me/mac", "Me/Mac").as_bytes(),
    );
    run(&sys, "editor", options());
}

#[test]
fn an_own_cask_is_installed_although_the_tap_is_written_with_capitals() {
    let out = section(&printed!("capitals_in_the_tap_scenario"), "editor");
    let line = row(&out, "Me/Mac/editor@2");
    assert!(line.contains("repo (shared), installed"), "{out}");
}

#[test]
fn a_blank_search_text_is_refused() {
    let sys = mac();
    let (ctx, _) = load(&sys);
    for word in ["", "  "] {
        let err = heimr::search::search(&ctx, word, options()).unwrap_err();
        assert!(err.to_string().contains("needs a word"), "{err}");
    }
    assert!(!sys.called("brew list"), "{:?}", sys.calls());
}

#[test]
fn the_scores_put_names_before_commands_and_descriptions() {
    let idx = heimr::search::load_index(&mac()).unwrap().unwrap();
    let score =
        |kind, name: &str, word: &str| heimr::search::score(idx.get(kind, name).unwrap(), word);
    assert_eq!(score(Kind::Formula, "ripgrep", "ripgrep"), 100);
    assert_eq!(score(Kind::Cask, "firefox", "Firefox"), 100);
    assert_eq!(score(Kind::Formula, "simh", "editor"), 85);
    assert_eq!(score(Kind::Formula, "rgbds", "rg"), 80);
    assert_eq!(score(Kind::Formula, "faust", "firefox"), 74);
    assert_eq!(score(Kind::Formula, "ripgrep", "tool"), 40);
    assert_eq!(score(Kind::Formula, "ripgrep", "zzz"), 0);
    let own = heimr::taps::cask_from("editor@2", "cask \"editor@2\" do\nend\n");
    assert_eq!(heimr::search::score(&own, "editor"), 88);
}

#[test]
fn add_takes_the_kind_of_a_tap_package_from_the_tap() {
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code = heimr::search::add(
        &ctx,
        &mut state,
        "acme/tools/gadget",
        AddOptions::default(),
        "shared",
    )
    .unwrap();
    assert_eq!(code, 0);
    let config = text(&sys);
    assert!(config.contains("\"acme/tools/gadget\""), "{config}");
    let casks = config.split("casks = ").nth(1).unwrap();
    assert!(casks.contains("acme/tools/gadget"), "{config}");
}

#[test]
fn add_asks_for_the_type_of_an_unknown_tap_package() {
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let err = heimr::search::add(
        &ctx,
        &mut state,
        "acme/tools/nothing",
        AddOptions::default(),
        "shared",
    )
    .unwrap_err();
    assert!(err.to_string().contains("pass --type"), "{err}");
}

#[test]
fn the_tap_packages_carry_what_their_files_say() {
    let sys = mac();
    let (ctx, _) = load(&sys);
    let found = heimr::taps::tap_packages(&ctx);
    let names: Vec<String> = found.iter().map(|t| t.full_name()).collect();
    assert_eq!(
        names,
        [
            "me/mac/editor@2",
            "acme/tools/widget",
            "acme/tools/gadget",
            "plain/root/widgetize",
            "other/tap/ghost"
        ]
    );
    let gadget = &found[2].pkg;
    assert_eq!(gadget.kind, Kind::Cask);
    assert_eq!(gadget.names, ["Gadget"]);
    assert_eq!(gadget.apps, ["Gadget.app"]);
    assert!(gadget.auto_updates);
    assert!(!gadget.pkg);
}

#[test]
fn the_command_line_refuses_a_blank_text_and_a_limit_of_zero() {
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    for word in ["", "  "] {
        let (code, text) = run(&["search", word]);
        assert_eq!(code, Some(2), "{text}");
        assert!(text.contains("search needs a word to look for"), "{text}");
    }
    let (code, text) = run(&["search", "x", "--limit", "0"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("--limit takes a number from 1 up"), "{text}");
}

#[test]
fn add_notes_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code =
        heimr::search::add(&ctx, &mut state, "editor", AddOptions::default(), "shared").unwrap();
    println!("exit {code}");
}

#[test]
fn add_names_the_repos_own_cask_of_another_version() {
    let out = printed!("add_notes_scenario");
    assert!(
        out.contains("the repo has its own cask me/mac/editor@2"),
        "{out}"
    );
    assert!(
        out.contains("Added Homebrew app editor to shared in heimr.toml."),
        "{out}"
    );
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn add_writes_a_homebrew_name_in_lower_case() {
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "Acme/Tools/Gadget",
        AddOptions::default(),
        "shared",
    )
    .unwrap();
    let config = text(&sys);
    assert!(config.contains("\"acme/tools/gadget\""), "{config}");
    assert!(!config.contains("Acme"), "{config}");
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "MyCrate",
        AddOptions::default().kind(Some("cargo")),
        "shared",
    )
    .unwrap();
    assert!(text(&sys).contains("\"MyCrate\""), "{}", text(&sys));
}

#[test]
fn a_date_far_away_is_no_reason_to_warn() {
    use heimr::search::within_a_year;
    assert!(within_a_year("2027-11-14", "2026-11-14"));
    assert!(within_a_year("2027-01-01", "2026-11-14"));
    assert!(within_a_year("2020-01-01", "2026-11-14"));
    assert!(!within_a_year("2027-11-15", "2026-11-14"));
    assert!(!within_a_year("2032-10-01", "2026-11-14"));
}

fn dated_index(soon: &str, far: &str) -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": now()},
        "formulae": {
            "soon": {"desc": "", "stable_version": "1",
                     "disable_args": {":date": soon, ":because": ":x"}},
            "far": {"desc": "", "stable_version": "1",
                    "disable_args": {":date": far, ":because": ":x"}}
        },
        "casks": {},
        "formula_aliases": {},
        "formula_renames": {},
        "cask_renames": {}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

#[test]
fn disable_dates_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let year: i32 = heimr::search::today()[..4].parse().unwrap();
    sys.add_file(
        &Path::new(CACHE).join("packages.arm64_test.jws.json"),
        dated_index(
            &format!("{}-01-01", year + 1),
            &format!("{}-01-01", year + 6),
        )
        .as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    for name in ["soon", "far"] {
        heimr::search::add(&ctx, &mut state, name, AddOptions::default(), "shared").unwrap();
    }
}

#[test]
fn a_formula_that_goes_away_within_a_year_gets_a_warning() {
    let out = printed!("disable_dates_scenario");
    assert!(out.contains("Homebrew will disable soon on"), "{out}");
    assert!(!out.contains("Homebrew will disable far"), "{out}");
}

#[test]
fn check_names_capital_letters_and_accepts_another_name_of_a_formula() {
    let sys = mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[packages]\nformulae = [\"rg\", \"Acme/Tools/widget\", \"rgbds\"]\ntaps = [\"Acme/Tools\"]\n\n[machine.TestMac]\n",
    );
    let (ctx, _) = load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    let said = |part: &str| problems.iter().any(|p| p.contains(part));
    assert!(!said("formula rg"), "Homebrew knows it: {problems:?}");
    assert!(!said("would never find"), "heimr does find it");
    assert!(
        said("\"Acme/Tools/widget\" has capital letters; Homebrew lists it as acme/tools/widget"),
        "{problems:?}"
    );
    assert!(
        said("\"Acme/Tools\" has capital letters; Homebrew lists it as acme/tools"),
        "{problems:?}"
    );
    assert!(!said("rgbds"), "{problems:?}");
}

#[test]
fn homebrew_names_link_to_their_page_and_tap_packages_have_none() {
    assert_eq!(
        heimr::search::page_url(None, Kind::Formula, "iperf3").as_deref(),
        Some("https://formulae.brew.sh/formula/iperf3")
    );
    assert_eq!(
        heimr::search::page_url(None, Kind::Cask, "firefox").as_deref(),
        Some("https://formulae.brew.sh/cask/firefox")
    );
    assert_eq!(
        heimr::search::page_url(Some("me/mac"), Kind::Cask, "nova@12"),
        None
    );
    assert_eq!(
        heimr::search::store_url(497799835),
        "https://apps.apple.com/app/id497799835"
    );
}

#[test]
fn hints_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let some = |kinds: &[Kind], offline: bool, limit: usize| SearchOptions {
        kinds: kinds.to_vec(),
        with_mas: false,
        offline,
        limit,
    };
    run(&sys, "wid", some(&[Kind::Formula], false, 1));
    heimr::ui::flush_hints();
    run(&sys, "widg", some(&[Kind::Formula, Kind::Cask], true, 1));
    heimr::ui::flush_hints();
}

#[test]
fn the_hint_for_more_matches_keeps_the_other_options() {
    let out = printed!("hints_scenario");
    assert!(
        out.contains("heimr search wid --formula --limit 2"),
        "{out}"
    );
    assert!(
        out.contains("heimr search widg --offline --limit 3"),
        "{out}"
    );
}

fn service_index() -> String {
    let formula = |service: serde_json::Value| serde_json::json!({"desc": "", "stable_version": "1", "service_args": service});
    let payload = serde_json::json!({
        "metadata": {"generated_at": now()},
        "formulae": {
            "redis": formula(serde_json::json!([[":run", ["redis-server"]]])),
            "jq": formula(serde_json::json!([]))
        },
        "casks": {}, "formula_aliases": {}, "formula_renames": {}, "cask_renames": {}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn served(config: &str) -> FakeSystem {
    let sys = mac();
    let file = Path::new(CACHE).join("packages.arm64_test.jws.json");
    sys.add_file(&file, service_index().as_bytes());
    let config = format!("[machine.TestMac]\n\n{config}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys
}

#[test]
fn service_hint_scenario() {
    if !child() {
        return;
    }
    for (name, config) in [
        ("redis", ""),
        ("jq", ""),
        ("redis", "[manage]\nservices = false\n"),
    ] {
        println!("== {name} {config}");
        let sys = served(config);
        let (ctx, mut state) = load(&sys);
        heimr::search::add(&ctx, &mut state, name, AddOptions::default(), "shared").unwrap();
    }
}

#[test]
fn adding_a_formula_with_a_service_names_the_command_for_it() {
    let out = printed!("service_hint_scenario");
    assert_eq!(out.matches("heimr services add redis").count(), 1, "{out}");
    assert!(!out.contains("heimr services add jq"), "{out}");
}

#[test]
fn a_formula_without_a_service_is_not_listed_as_one() {
    use heimr::service_commands::{self, Named};
    let add = |sys: &FakeSystem, name: &str| {
        let (ctx, mut state) = load(sys);
        let names = [name.to_string()];
        let named = Named {
            names: &names,
            kind: None,
        };
        service_commands::add(&ctx, &mut state, named, None)
    };
    let sys = served("");
    let why = add(&sys, "jq").unwrap_err().to_string();
    assert!(why.contains("has no service"), "{why}");
    assert!(add(&sys, "nosuch").is_err());
    assert!(!text(&sys).contains("services"), "{}", text(&sys));
    assert_eq!(add(&sys, "redis").unwrap(), 0);
    assert!(text(&sys).contains("brew = [\"redis\"]"), "{}", text(&sys));
}
