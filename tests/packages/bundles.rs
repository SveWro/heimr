use crate::support::{child, rerun};
use heimr::bundles::{file_name, from_artifacts, from_cask_file, from_raw_artifacts};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::search::Kind;
use heimr::search::SearchOptions;
use serde_json::json;
use std::path::{Path, PathBuf};

struct Stanza {
    sources: &'static [&'static str],
    target: Option<&'static str>,
}

const STANZAS: [Stanza; 6] = [
    Stanza {
        sources: &["Pinta.app"],
        target: None,
    },
    Stanza {
        sources: &["chrome-mac/Chromium.app"],
        target: None,
    },
    Stanza {
        sources: &["Bitcoin-Qt.app"],
        target: Some("Bitcoin Core.app"),
    },
    Stanza {
        sources: &["qbittorrent.app"],
        target: Some("qBittorrent.app"),
    },
    Stanza {
        sources: &["dist/Tool.app"],
        target: Some("Tools/Tool Pro.app"),
    },
    Stanza {
        sources: &["Pinta.app"],
        target: None,
    },
];

const WANT: [&str; 5] = [
    "Pinta.app",
    "Chromium.app",
    "Bitcoin Core.app",
    "qBittorrent.app",
    "Tool Pro.app",
];

fn raw() -> Vec<serde_json::Value> {
    let mut out = vec![json!([":binary", ["tool"]])];
    for s in &STANZAS {
        out.push(match s.target {
            Some(t) => json!([":app", s.sources, {":target": t}]),
            None => json!([":app", s.sources]),
        });
    }
    out
}

fn artifacts() -> Vec<serde_json::Value> {
    let mut out = vec![json!({"binary": ["tool"]})];
    for s in &STANZAS {
        let mut list: Vec<serde_json::Value> = s.sources.iter().map(|x| json!(x)).collect();
        if let Some(t) = s.target {
            list.push(json!({"target": t}));
        }
        out.push(json!({ "app": list }));
    }
    out
}

fn cask_file() -> String {
    let mut text = String::from("cask \"tool\" do\n  version \"1.0\"\n");
    for (i, s) in STANZAS.iter().enumerate() {
        match (s.target, i % 2) {
            (Some(t), 0) => {
                text.push_str(&format!("  app \"{}\", target: \"{t}\"\n", s.sources[0]))
            }
            (Some(t), _) => text.push_str(&format!(
                "  app \"{}\", # renamed\n      target: \"{t}\"\n",
                s.sources[0]
            )),
            (None, _) => text.push_str(&format!("  app \"{}\"\n", s.sources[0])),
        }
    }
    text.push_str("  binary \"tool\"\nend\n");
    text
}

#[test]
fn the_three_formats_name_the_same_apps() {
    assert_eq!(from_raw_artifacts(&raw()), WANT);
    assert_eq!(from_artifacts(&artifacts()), WANT);
    assert_eq!(from_cask_file(&cask_file()), WANT);
}

#[test]
fn a_target_renames_the_last_source_of_its_stanza() {
    let raw = [json!([":app", ["One.app", "Two.app"], {":target": "Second.app"}])];
    assert_eq!(from_raw_artifacts(&raw), ["One.app", "Second.app"]);
    let artifacts = [json!({"app": ["One.app", "Two.app", {"target": "Second.app"}]})];
    assert_eq!(from_artifacts(&artifacts), ["One.app", "Second.app"]);
}

#[test]
fn a_target_on_a_later_line_counts_only_after_a_comma() {
    let text = "cask \"tool\" do\n  app \"Tool.app\"\n  target: \"Elsewhere.app\"\nend\n";
    assert_eq!(from_cask_file(text), ["Tool.app"]);
}

#[test]
fn lines_that_only_look_like_an_app_stanza_are_ignored() {
    let text = "cask \"tool\" do\n  # app \"Old.app\"\n  appdir \"/Applications\"\n  app_name = \"x\"\nend\n";
    assert!(from_cask_file(text).is_empty());
}

#[test]
fn file_name_keeps_only_the_last_part() {
    assert_eq!(file_name("a/b/Tool.app"), "Tool.app");
    assert_eq!(file_name("Tool.app"), "Tool.app");
}

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn index() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {
            "foo": {"desc": "Installer only", "names": ["Foo"], "version": "1.0",
                    "raw_artifacts": [[":pkg", ["Foo.pkg"]], [":uninstall", {":pkgutil": "com.foo"}]]},
            "toolbox": {"desc": "Tools", "names": ["Toolbox"], "version": "1.2",
                        "raw_artifacts": [[":app", ["tool-1.2.app"], {":target": "Tool Pro.app"}]]}
        }
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn mac(installed: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.TestMac]\n");
    sys.add_file(Path::new(INDEX), index().as_bytes());
    sys.set_output("brew info --json=v2 --installed", 0, installed);
    sys.add_dir(Path::new("/Applications/Foo.app"));
    sys
}

fn ctx(sys: &FakeSystem) -> Ctx<'_> {
    Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .expect("ctx")
}

fn scan(sys: &FakeSystem) -> heimr::by_hand::Scan {
    let ctx = ctx(sys);
    let inst = heimr::areas::packages::read_installed(sys).unwrap();
    let idx = heimr::search::load_index(sys).unwrap();
    heimr::by_hand::scan(&ctx, Some(&inst), idx.as_ref())
}

#[test]
fn an_app_named_like_an_installed_casks_display_name_counts_as_that_cask() {
    let sys = mac(
        r#"{"formulae":[],"casks":[{"token":"foo","full_token":"foo","installed":"1.0","version":"1.0","artifacts":[{"pkg":["Foo.pkg"]}]}]}"#,
    );
    let s = scan(&sys);
    let foo = Path::new("/Applications/Foo.app");
    assert!(
        s.apps.iter().all(|a| a.path != foo),
        "{:?}",
        s.apps.iter().map(|a| &a.cask).collect::<Vec<_>>()
    );
    assert!(!s.no_cask.iter().any(|p| p == foo), "{:?}", s.no_cask);
}

#[test]
fn an_app_named_like_a_casks_display_name_is_offered_as_that_cask() {
    let sys = mac(r#"{"formulae":[],"casks":[]}"#);
    let s = scan(&sys);
    let found: Vec<(&str, bool)> = s
        .apps
        .iter()
        .filter(|a| a.path == Path::new("/Applications/Foo.app"))
        .map(|a| (a.cask.as_str(), a.listed))
        .collect();
    assert_eq!(found, [("foo", false)], "{:?}", s.no_cask);
}

#[test]
fn search_finds_a_cask_by_the_app_it_installs() {
    let idx = heimr::search::parse_index(index().as_bytes()).unwrap();
    let p = idx.get(Kind::Cask, "toolbox").unwrap();
    assert_eq!(heimr::search::score(p, "tool pro"), 90);
}

#[test]
fn search_scenario() {
    if !child() {
        return;
    }
    let sys = mac(r#"{"formulae":[],"casks":[]}"#);
    let ctx = ctx(&sys);
    let code = heimr::search::search(
        &ctx,
        "toolbox",
        SearchOptions {
            kinds: vec![Kind::Cask],
            with_mas: false,
            offline: true,
            limit: 10,
        },
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn search_names_the_app_a_cask_installs() {
    let out = rerun!("search_scenario");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .find(|l| l.contains("toolbox"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("Tool Pro.app"), "{text}");
}

#[test]
fn a_listed_casks_display_name_does_not_claim_an_app_that_differs_in_case() {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {
            "font-input": {"desc": "Font", "names": ["Input"], "version": "1.0",
                           "raw_artifacts": [[":font", ["Input.ttf"]]]}
        }
    });
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.TestMac]\n\n[packages]\ncasks = [\"font-input\"]\n",
    );
    sys.add_file(
        Path::new(INDEX),
        serde_json::json!({"payload": payload.to_string(), "signatures": []})
            .to_string()
            .as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.add_dir(Path::new("/Applications/input.app"));
    let s = scan(&sys);
    assert!(
        s.apps.iter().all(|a| a.cask != "font-input"),
        "{:?}",
        s.apps
            .iter()
            .map(|a| (&a.cask, &a.path))
            .collect::<Vec<_>>()
    );
}

#[test]
fn names_that_are_not_app_bundles_never_count_as_apps() {
    let text = "cask \"x\" do\n  app \"Slack.app\"\n  app \"Other.app\", target: \"Sub/\"\n  app \"Tool.app\", target: \"..\"\n  app \".app\"\nend\n";
    assert_eq!(heimr::bundles::from_cask_file(text), ["Slack.app"]);
}
