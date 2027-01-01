use crate::support::{child, load, load_as, printed, text};
use heimr::fake::FakeSystem;
use heimr::import::{import, ImportOptions};
use heimr::state::State;
use std::path::Path;

const CACHE: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";
const FILE: &str = "/Users/test/Brewfile";
const TAPS: &str = "/opt/homebrew/Library/Taps";

const CONFIG: &str = r#"[packages]
formulae = [
  # for scripts
  "jq",
]
casks = [{ name = "firefox", appdir = "~/Apps" }]
taps = [{ name = "acme/own", url = "https://git.example.com/own.git" }]

[profile.work.packages]
formulae = ["-wget"]

[machine.Other]

[machine.TestMac]
profiles = ["work"]
"#;

fn index() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {
            "jq": {}, "wget": {}, "ripgrep": {}, "python@3.14": {},
            "redis": {"service": {"run": ["x"]}},
            "old": {"deprecate_args": {"date": "2020-01-01"}},
            "dead": {"disable_args": {"date": "2020-01-01"}}
        },
        "casks": {"firefox": {}, "iterm2": {}, "firefox@developer-edition": {}, "font-x": {}},
        "formula_aliases": {"python": "python@3.14"},
        "formula_renames": {"ripgrip": "ripgrep"},
        "cask_renames": {"firefox-dev": "firefox@developer-edition"}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn mac(brewfile: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    sys.add_file(Path::new(CACHE), index().as_bytes());
    sys.add_file(Path::new(FILE), brewfile.as_bytes());
    sys.set_output("brew --repository", 0, "/opt/homebrew\n");
    sys.set_output("brew trust --json=v1", 0, "{}");
    sys.set_output("brew tap", 0, "");
    let installed = r#"{"formulae":[{"name":"ripgrep","full_name":"ripgrep","installed":[{"version":"1","installed_on_request":true}]}],"casks":[]}"#;
    sys.set_output("brew info --json=v2 --installed", 0, installed);
    sys.set_output("brew services list --json", 0, "[]");
    sys
}

fn run_to(sys: &FakeSystem, to: &str, yes: bool) -> (i32, State) {
    let (ctx, mut state) = load(sys);
    let file = Some(FILE);
    let code = import(&ctx, &mut state, ImportOptions { file, to, yes }).unwrap();
    (code, state)
}

fn after(brewfile: &str) -> String {
    let sys = mac(brewfile);
    assert_eq!(run_to(&sys, "shared", true).0, 0);
    text(&sys)
}

fn unchanged(brewfile: &str) {
    assert_eq!(after(brewfile), CONFIG, "{brewfile}");
}

fn said(sys: &FakeSystem) -> i32 {
    run_to(sys, "shared", true).0
}

#[test]
fn everything_new_goes_into_its_list_and_the_rest_stays() {
    let text = after(
        "tap \"b/tools\"\nbrew \"wget\"\nbrew \"jq\"\ncask \"iterm2\", args: { appdir: \"/Users/test/Applications\" }\nmas \"Xcode\", id: 497799835\nvscode \"a.b\"\ngo \"example.com/x@v1.2\"\ncargo \"eza\"\nuv \"ruff\"\nnpm \"@s/p@latest\"\nbrew \"redis\", restart_service: :changed\n",
    );
    assert!(
        text.starts_with(
            "[packages]\nformulae = [\n  # for scripts\n  \"jq\",\n  \"redis\",\n  \"wget\",\n]\n"
        ),
        "{text}"
    );
    for line in [
        "{ name = \"firefox\", appdir = \"~/Apps\" }, { name = \"iterm2\", appdir = \"~/Applications\" }",
        "{ name = \"acme/own\", url = \"https://git.example.com/own.git\" }, \"b/tools\"",
        "appstore = [{ name = \"Xcode\", id = 497799835 }]",
        "vscode = [\"a.b\"]",
        "go = [\"example.com/x\"]",
        "cargo = [\"eza\"]",
        "uv = [\"ruff\"]",
        "npm = [\"@s/p\"]",
        "[services]\nbrew = [\"redis\"]",
        "[profile.work.packages]\nformulae = [\"-wget\"]",
    ] {
        assert!(text.contains(line), "{line} is not in\n{text}");
    }
}

#[test]
fn a_second_import_changes_nothing() {
    let lines = "tap \"b/tools\"\nbrew \"redis\", restart_service: true\ncask \"iterm2\"\nmas \"Xcode\", id: 497799835\n";
    let sys = mac(lines);
    run_to(&sys, "shared", true);
    let first = text(&sys);
    assert_ne!(first, CONFIG);
    assert_eq!(run_to(&sys, "shared", true).0, 0);
    assert_eq!(text(&sys), first);
}

#[test]
fn no_answer_or_a_no_writes_nothing() {
    for (answers, code) in [(&[][..], 2), (&["n"][..], 2), (&[""][..], 2)] {
        let sys = mac("brew \"wget\"\n");
        sys.set_answers(answers);
        assert_eq!(run_to(&sys, "shared", false).0, code);
        assert_eq!(text(&sys), CONFIG);
    }
    let sys = mac("brew \"wget\"\n");
    sys.set_answers(&["y"]);
    assert_eq!(run_to(&sys, "shared", false).0, 0);
    assert_eq!(sys.questions(), ["Write 1 entry to shared? y yes, n no"]);
    assert!(text(&sys).contains("\"wget\""));
}

#[test]
fn a_heimr_toml_changed_during_the_question_stops_the_import() {
    let sys = mac("brew \"wget\"\n");
    let edited = CONFIG.replace("\"jq\",\n", "\"jq\",\n  \"tree\",\n");
    let question = "Write 1 entry to shared? y yes, n no";
    sys.set_file_after(question, Path::new("/repo/heimr.toml"), edited.as_bytes());
    sys.set_answers(&["y"]);
    let (ctx, mut state) = load(&sys);
    let options = ImportOptions {
        file: Some(FILE),
        to: "shared",
        yes: false,
    };
    let stopped = import(&ctx, &mut state, options).unwrap_err().to_string();
    assert!(stopped.contains("changed while"), "{stopped}");
    assert_eq!(sys.questions(), [question]);
    assert_eq!(text(&sys), edited);
}

#[test]
fn names_are_brought_up_to_date() {
    let text = after("brew \"Python\"\nbrew \"ripgrip\"\ncask \"firefox-dev\"\nbrew \"homebrew/core/wget\"\ncask \"homebrew/cask-fonts/font-x\"\n");
    for name in [
        "\"python@3.14\"",
        "\"ripgrep\"",
        "\"firefox@developer-edition\"",
        "\"wget\"",
        "\"font-x\"",
    ] {
        assert!(text.contains(name), "{name} is not in\n{text}");
    }
    assert!(!text.contains("homebrew/"), "{text}");
}

#[test]
fn what_heimr_cannot_take_over_stays_out() {
    for line in [
        "brew \"dead\"",
        "brew \"nosuch\"",
        "brew \"-wget\"",
        "brew \"--force\"",
        "brew \"-a/b/c\"",
        "brew \"a/b\"",
        "brew \"../../x/y\"",
        "brew \"wget; rm\"",
        "tap \"homebrew/services\"",
        "tap \"homebrew/cask\"",
        "tap \"one\"",
        "tap \"-a/b\"",
        "tap \"a/b\", \"-uhttps://x\"",
        "mas \"Xcode\"",
        "mas \"Xcode\", id: 0",
        "mas \"-e\", id: 497799835",
        "cargo \"heimr\"",
        "cargo \"x\", source: \"https://example.com/x\"",
        "cargo \"--git=x\"",
        "npm \"git+https://example.com/x\"",
        "npm \"user/repo\"",
        "npm \"-g\"",
        "uv \"git+https://example.com/x\"",
        "go \"../x\"",
        "go \"-x\"",
        "vscode \"--force\"",
        "vscode \"/tmp/x.vsix\"",
        "flatpak \"org.x.y\"",
        "krew \"x\"",
    ] {
        unchanged(&format!("{line}\n"));
    }
}

#[test]
fn a_package_brings_its_tap_along() {
    let text = after("brew \"x/y/tool\"\n");
    assert!(text.contains("\"x/y/tool\""), "{text}");
    assert!(text.contains("\"x/y\"]"), "{text}");
    let text = after("brew \"acme/own/tool\"\n");
    assert!(text.contains("\"acme/own/tool\""), "{text}");
    assert_eq!(text.matches("acme/own").count(), 2, "{text}");
    let sys = mac("brew \"acme/own/tool\"\n");
    run_to(&sys, "machine:TestMac", true);
    let text = self::text(&sys);
    assert!(text.contains("\"acme/own/tool\""), "{text}");
    assert_eq!(text.matches("acme/own").count(), 2, "{text}");
}

#[test]
fn a_package_of_a_tap_with_an_unknown_address_stays_out() {
    let lines = "tap \"sec/ret\", \"https://#{ENV[\"T\"]}@example.com/x\"\nbrew \"sec/ret/thing\"\ncask \"sec/ret/app\"\n";
    unchanged(lines);
    unchanged("tap \"a/b\", \"not an address\"\nbrew \"a/b/thing\"\n");
    let sys = mac(lines);
    sys.add_file(
        &Path::new(TAPS).join("sec/homebrew-ret/Formula/thing.rb"),
        b"class Thing\n",
    );
    run_to(&sys, "shared", true);
    assert!(text(&sys).contains("\"sec/ret/thing\""), "{}", text(&sys));
}

#[test]
fn a_tap_under_a_condition_is_never_given_its_usual_address() {
    for line in [
        "tap(\"a/b\", \"https://git.example/x\") if OS.mac?",
        "tap \"a/b\", \"https://git.example/x\" if OS.mac?",
        "[1].each do |x| tap(\"a/b\", \"https://git.example/x\") end",
        "x ? tap(\"c/d\", \"https://y\") : tap(\"a/b\", \"https://git.example/x\")",
    ] {
        unchanged(&format!("{line}\nbrew \"a/b/tool\"\n"));
    }
}

#[test]
fn a_short_name_from_a_tap_is_found_there() {
    let sys = mac("tap \"acme/tools\"\nbrew \"widget\"\n");
    let file = Path::new(TAPS).join("acme/homebrew-tools/Formula/widget.rb");
    sys.add_file(&file, b"class Widget\n");
    run_to(&sys, "shared", true);
    assert!(
        text(&sys).contains("\"acme/tools/widget\""),
        "{}",
        text(&sys)
    );
    let sys = mac("brew \"widget\"\n");
    sys.add_file(&file, b"class Widget\n");
    run_to(&sys, "shared", true);
    assert_eq!(text(&sys), CONFIG);
}

#[test]
fn a_login_never_reaches_the_repo() {
    let text = after("tap \"a/b\", \"https://me:s3cret@git.example.com/b.git\"\n");
    assert!(
        text.contains("url = \"https://git.example.com/b.git\""),
        "{text}"
    );
    assert!(!text.contains("s3cret"), "{text}");
}

#[test]
fn the_usual_address_of_a_tap_is_not_written_out() {
    let text = after("tap \"a/b\", \"https://github.com/a/homebrew-b.git\", trusted: true\n");
    assert!(text.contains("taps = [\"a/b\", "), "{text}");
    assert!(!text.contains("trusted"), "{text}");
}

#[test]
fn cask_args_count_for_the_casks_below() {
    let text = after("cask \"iterm2\"\ncask_args appdir: \"~/Applications\"\ncask \"font-x\"\ncask \"firefox@developer-edition\", args: { appdir: \"/Applications\" }\n");
    assert!(text.contains("\"iterm2\""), "{text}");
    assert!(
        text.contains("{ name = \"font-x\", appdir = \"~/Applications\" }"),
        "{text}"
    );
    assert!(text.contains("\"firefox@developer-edition\""), "{text}");
    assert!(
        !text.contains("name = \"firefox@developer-edition\""),
        "{text}"
    );
}

#[test]
fn a_folder_that_leads_elsewhere_is_dropped() {
    for dir in ["Applications", "~/../x", "-x"] {
        let text = after(&format!("cask \"iterm2\", args: {{ appdir: \"{dir}\" }}\n"));
        assert!(text.contains("\"iterm2\"]"), "{dir}: {text}");
    }
}

#[test]
fn a_dropped_folder_leaves_the_one_of_cask_args() {
    for dir in ["Applications", "", "~/../x"] {
        let text = after(&format!(
            "cask_args appdir: \"~/Applications\"\ncask \"iterm2\", args: {{ appdir: \"{dir}\" }}\ncask_args appdir: \"{dir}\"\ncask \"font-x\"\n"
        ));
        for name in ["iterm2", "font-x"] {
            let entry = format!("{{ name = \"{name}\", appdir = \"~/Applications\" }}");
            assert!(text.contains(&entry), "{dir}: {text}");
        }
    }
}

#[test]
fn an_exclusion_in_the_layer_stays() {
    let sys = mac("brew \"wget\"\nbrew \"ripgrep\"\n");
    assert_eq!(run_to(&sys, "profile:work", true).0, 0);
    let text = text(&sys);
    assert!(
        text.contains("formulae = [\"-wget\", \"ripgrep\"]"),
        "{text}"
    );
    let config = CONFIG.replace("-wget", "-redis");
    let sys = mac("brew \"redis\", restart_service: true\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    run_to(&sys, "profile:work", true);
    assert_eq!(self::text(&sys), config);
}

#[test]
fn a_machine_gets_only_what_no_layer_below_gives_it() {
    let sys = mac("brew \"jq\"\nbrew \"ripgrep\"\n");
    run_to(&sys, "machine:Other", true);
    let text = text(&sys);
    assert!(
        text.contains("[machine.Other.packages]\nformulae = [\"ripgrep\"]"),
        "{text}"
    );
    assert_eq!(text.matches("\"jq\"").count(), 1, "{text}");
}

#[test]
fn a_service_needs_its_formula() {
    let with = |line: &str| after(&format!("{line}\n")).contains("[services]");
    assert!(with("brew \"redis\", restart_service: :changed"));
    assert!(with("brew \"redis\", start_service: true"));
    assert!(!with("brew \"redis\", restart_service: false"));
    assert!(!with("brew \"wget\", restart_service: true"));
    assert!(!with("brew \"dead\", restart_service: true"));
    let listed = after("brew \"x/y/tool\", start_service: true\n");
    assert!(listed.contains("brew = [\"tool\"]"), "{listed}");
}

#[test]
fn the_service_of_a_formula_in_the_repo_is_added_too() {
    let sys = mac("brew \"redis\", restart_service: true\n");
    let config = CONFIG.replace("\"jq\"", "\"redis\"");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    run_to(&sys, "shared", true);
    assert_eq!(
        text(&sys),
        format!("{config}\n[services]\nbrew = [\"redis\"]\n")
    );
    let without = format!("{config}\n[services]\nbrew = [\"-redis\"]\n");
    let sys = mac("brew \"redis\", restart_service: true\n");
    sys.add_file(Path::new("/repo/heimr.toml"), without.as_bytes());
    run_to(&sys, "shared", true);
    assert_eq!(text(&sys), without);
}

#[test]
fn a_line_whose_service_is_taken_is_not_called_left_out() {
    if child() {
        let sys = mac("brew \"redis\"\nbrew \"redis\", restart_service: true\nbrew \"redis\", restart_service: true\n");
        std::process::exit(said(&sys));
    }
    let text = printed!("a_line_whose_service_is_taken_is_not_called_left_out");
    for part in [
        "   2  service  redis",
        "line 2: line 1 names redis already, so only its service is new",
        "line 3 is left out: brew \"redis\"",
        "Wrote 2 entries to shared in heimr.toml; 1 line is left out.",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
    assert!(!text.contains("line 2 is left out"), "{text}");
}

#[test]
fn state_holds_what_this_mac_has() {
    let sys = mac("brew \"ripgrep\"\nbrew \"redis\", restart_service: true\nbrew \"wget\"\n");
    let (_, state) = run_to(&sys, "shared", true);
    assert_eq!(state.get("packages/formula/ripgrep"), Some("present"));
    assert_eq!(state.get("packages/formula/redis"), Some("<absent>"));
    assert_eq!(state.get("packages/formula/wget"), None);
    assert!(state.get("services/brew/redis").is_some());
    let sys = mac("brew \"ripgrep\"\n");
    let (_, state) = run_to(&sys, "machine:Other", true);
    assert_eq!(state.get("packages/formula/ripgrep"), None);
    let sys = mac("brew \"ripgrep\"\n");
    let mine = format!("{CONFIG}[machine.TestMac.packages]\nformulae = [\"ripgrep\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), mine.as_bytes());
    let (_, state) = run_to(&sys, "machine:Other", true);
    assert_eq!(text(&sys).matches("\"ripgrep\"").count(), 2);
    assert_eq!(state.get("packages/formula/ripgrep"), None);
}

#[test]
fn a_brewfile_can_come_through_a_pipe_or_a_folder() {
    let sys = mac("");
    sys.set_input(b"brew 'ripgrep'\n");
    let (ctx, mut state) = load_as(&sys, "TestMac");
    let mut go = |file: &str| {
        let options = ImportOptions {
            file: Some(file),
            to: "shared",
            yes: true,
        };
        import(&ctx, &mut state, options)
    };
    assert_eq!(go("-").unwrap(), 0);
    assert!(text(&sys).contains("\"ripgrep\""));
    sys.add_file(Path::new(FILE), b"brew 'redis'\n");
    assert_eq!(go("~/").unwrap(), 0);
    assert!(text(&sys).contains("\"redis\""));
    assert!(go("~/nothing").is_err());
    let mut long = b"brew 'wget'\n".to_vec();
    long.resize(2 * 1024 * 1024 + 1, b'#');
    sys.set_input(&long);
    assert!(go("-").is_err());
    assert!(!text(&sys).contains("\"wget\""));
    sys.add_file(Path::new(FILE), b"brew '\xff'\n");
    assert!(go("~/Brewfile").is_err());
    sys.add_file(Path::new(FILE), &vec![b'#'; 2 * 1024 * 1024 + 1]);
    assert!(go("~/Brewfile").is_err());
}

#[test]
fn without_a_name_the_usual_places_count_in_order() {
    let go = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        let options = ImportOptions {
            file: None,
            to: "shared",
            yes: true,
        };
        import(&ctx, &mut state, options)
    };
    let sys = mac("");
    assert!(go(&sys).is_err());
    let home = Path::new("/Users/test");
    sys.add_file(&home.join(".config/homebrew/Brewfile"), b"brew 'redis'\n");
    assert_eq!(go(&sys).unwrap(), 0);
    assert!(text(&sys).contains("\"redis\""));
    sys.add_file(&home.join(".Brewfile"), b"brew 'ripgrep'\n");
    assert_eq!(go(&sys).unwrap(), 0);
    assert!(text(&sys).contains("\"ripgrep\""));
}

fn import_usual(sys: &FakeSystem) -> String {
    let (ctx, mut state) = load(sys);
    let options = ImportOptions {
        file: None,
        to: "shared",
        yes: true,
    };
    assert_eq!(import(&ctx, &mut state, options).unwrap(), 0);
    text(sys)
}

#[test]
fn a_brewfile_is_found_where_the_variables_of_homebrew_point() {
    let home = Path::new("/Users/test");
    for (name, value, file) in [
        (
            "HOMEBREW_BUNDLE_FILE",
            "/Users/test/lists/mine",
            "lists/mine",
        ),
        ("HOMEBREW_BUNDLE_FILE", "~/lists/mine", "lists/mine"),
        ("HOMEBREW_BUNDLE_FILE_GLOBAL", "/Users/test/all", "all"),
        (
            "XDG_CONFIG_HOME",
            "/Users/test/etc",
            "etc/homebrew/Brewfile",
        ),
        ("XDG_CONFIG_HOME", "", ".homebrew/Brewfile"),
    ] {
        let sys = mac("");
        sys.add_file(&home.join(".Brewfile"), b"brew 'ripgrep'\n");
        sys.add_file(&home.join(file), b"brew 'redis'\n");
        if !value.is_empty() {
            assert!(!import_usual(&sys).contains("\"redis\""), "{name}");
        }
        sys.set_variable(name, value);
        assert!(import_usual(&sys).contains("\"redis\""), "{name}");
    }
}

#[test]
fn the_variable_for_the_current_folder_counts_before_the_global_one() {
    let sys = mac("");
    let home = Path::new("/Users/test");
    sys.add_file(&home.join("one"), b"brew 'redis'\n");
    sys.add_file(&home.join("two"), b"brew 'ripgrep'\n");
    sys.set_variable("HOMEBREW_BUNDLE_FILE_GLOBAL", "/Users/test/two");
    sys.set_variable("HOMEBREW_BUNDLE_FILE", "/Users/test/one");
    let text = import_usual(&sys);
    assert!(
        text.contains("\"redis\"") && !text.contains("\"ripgrep\""),
        "{text}"
    );
}

#[test]
fn a_variable_that_names_no_file_stops_the_import() {
    let sys = mac("");
    sys.add_file(Path::new("/Users/test/.Brewfile"), b"brew 'redis'\n");
    let usual = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        let options = ImportOptions {
            file: None,
            to: "shared",
            yes: true,
        };
        let error = import(&ctx, &mut state, options).unwrap_err();
        assert_eq!(text(sys), CONFIG);
        format!("{error:#}")
    };
    sys.set_variable("HOMEBREW_BUNDLE_FILE", "~/gone");
    let error = usual(&sys);
    let why = "HOMEBREW_BUNDLE_FILE names ~/gone, and there is no such file";
    assert!(error.contains(why), "{error}");
    let error = usual(&mac(""));
    for name in [
        "HOMEBREW_BUNDLE_FILE,",
        "HOMEBREW_BUNDLE_FILE_GLOBAL",
        "XDG_CONFIG_HOME",
        "~/.homebrew",
    ] {
        assert!(error.contains(name), "{name}: {error}");
    }
}

#[test]
fn a_file_a_variable_names_is_not_called_another_one() {
    if child() {
        let sys = mac("");
        sys.add_file(Path::new("/Users/test/.Brewfile"), b"brew 'redis'\n");
        let more = Path::new("/Users/test/.config/homebrew/Brewfile");
        sys.add_file(more, b"brew 'ripgrep'\n");
        sys.set_variable("HOMEBREW_BUNDLE_FILE", "~/.config/homebrew/Brewfile");
        sys.set_variable("XDG_CONFIG_HOME", "/Users/test/.config");
        import_usual(&sys);
        std::process::exit(0);
    }
    let out = printed!("a_file_a_variable_names_is_not_called_another_one");
    assert!(
        out.contains("heimr reads ~/.config/homebrew/Brewfile"),
        "{out}"
    );
    assert_eq!(out.matches("exists as well").count(), 1, "{out}");
    assert!(out.contains("~/.Brewfile exists as well"), "{out}");
}

#[test]
fn a_line_left_out_gets_no_note_about_what_heimr_lists() {
    if child() {
        let sys = mac("brew \"old\"\nbrew \"old\", link: false\n");
        std::process::exit(said(&sys));
    }
    let text = printed!("a_line_left_out_gets_no_note_about_what_heimr_lists");
    assert!(text.contains("line 2 is left out"), "{text}");
    assert!(
        text.contains("line 1: old is deprecated in Homebrew"),
        "{text}"
    );
    assert!(!text.contains("line 2: old"), "{text}");
    assert!(!text.contains("heimr has no setting"), "{text}");
}

#[test]
fn the_preview_names_lines_taps_and_what_is_left_out() {
    if child() {
        let sys = mac("tap \"b/t\", \"https://me:s3cret@git.example.com/t\"\nbrew \"b/t/x\", link: false\nbrew \"jq\"\nbrew \"python\"\nbrew \"old\"\ncask \"firefox\", args: { appdir: \"/Applications\" }\ntap \"acme/own\"\ntap \"c/d\", \"https://me:pw12xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx@example.com/y\" if x\nbrew \"ripgrep\", args: [\"HEAD\"]\nbrew \"ripgrep\"\nbrew \"wget\"\nbrew \"redis\", restart_service: true\n");
        std::process::exit(said(&sys));
    }
    let text = printed!("the_preview_names_lines_taps_and_what_is_left_out");
    for part in [
        "   1  tap      b/t          from https://git.example.com/t  not installed",
        "   9  formula  ripgrep      -                               installed",
        "  12  service  redis        starts at login",
        "already in the repo for shared: acme/own, jq, firefox",
        "line 1: heimr stores the address of b/t without the login in it",
        "line 4: python is called python@3.14 today",
        "line 5: old is deprecated in Homebrew",
        "line 6: the repo installs firefox into ~/Apps, and that remains",
        "line 7: the repo takes the tap acme/own from https://git.example.com/own.git",
        "line 2: heimr has no setting for \"link\"",
        "line 9: heimr has no setting for \"args\"",
        "line 8 is left out: tap \"c/d\"",
        "line 10 is left out: brew \"ripgrep\"",
        "line 9 names it already",
        "Homebrew runs code from the tap b/t when it installs from there",
        "a heimr older than",
        "a layer above shared leaves out on this Mac: wget",
        "Homebrew installs nothing from the tap b/t until it is trusted on this Mac",
        "Wrote 8 entries to shared in heimr.toml; 2 lines are left out.",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
    assert!(!text.contains("s3cret") && !text.contains("pw12"), "{text}");
}

#[test]
fn a_new_profile_gets_what_shared_does_not_list() {
    let config = CONFIG.replace("profiles = [\"work\"]", "");
    for config in [CONFIG, config.as_str()] {
        let sys = mac("brew \"jq\"\nbrew \"redis\", restart_service: true\n");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        assert_eq!(run_to(&sys, "profile:home", true).0, 0);
        let new = "[profile.home.packages]\nformulae = [\"redis\"]\n\n[profile.home.services]\nbrew = [\"redis\"]\n";
        assert!(text(&sys).contains(new), "{}", text(&sys));
    }
}

#[test]
fn a_tap_over_ssh_keeps_its_address() {
    for url in [
        "git@github.com:a/homebrew-b.git",
        "ssh://git@github.com/a/homebrew-b.git",
    ] {
        let text = after(&format!("tap \"a/b\", \"{url}\"\n"));
        let entry = format!("{{ name = \"a/b\", url = \"{url}\" }}");
        assert!(text.contains(&entry), "{text}");
    }
}

#[test]
fn a_tap_the_repo_takes_over_https_is_named_when_the_file_has_ssh() {
    if child() {
        let sys = mac("tap \"a/b\", \"git@github.com:a/homebrew-b.git\"\ntap \"c/d\", \"git@github.com:c/homebrew-d.git\"\n");
        let config = CONFIG.replace(
            "taps = [",
            "taps = [\"a/b\", { name = \"c/d\", url = \"git@github.com:c/homebrew-d\" }, ",
        );
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        std::process::exit(said(&sys));
    }
    let text = printed!("a_tap_the_repo_takes_over_https_is_named_when_the_file_has_ssh");
    let told = "line 1: the repo takes the tap a/b from its usual address on GitHub, and that remains; the file has git@github.com:a/homebrew-b.git";
    assert!(text.contains(told), "{text}");
    assert!(!text.contains("takes the tap c/d"), "{text}");
}

#[test]
fn the_login_in_an_address_of_a_tap_never_gets_into_the_repo() {
    for (address, wanted) in [
        (
            "HTTPS://me:pw@git.example.com/t",
            "HTTPS://git.example.com/t",
        ),
        ("git://me:pw@git.example.com/t", "git://git.example.com/t"),
        ("ftp://pw@git.example.com/t", "ftp://git.example.com/t"),
        (
            "SSH://git:pw@git.example.com/t",
            "SSH://git@git.example.com/t",
        ),
        (
            "https://git.example.com/t?private_token=k3-long-one",
            "https://git.example.com/t",
        ),
        (
            "https://git.example.com/t?a=1&Password=k3-long-one&b=2#c",
            "https://git.example.com/t?a=1&b=2#c",
        ),
        (
            "https://git.example.com/t?token=k3-long-one&b=2#access_token=k3-long-one",
            "https://git.example.com/t?b=2",
        ),
        (
            "https://git.example.com/t?a=1&show_password=false&token=%s#top",
            "https://git.example.com/t?a=1&show_password=false&token=%s#top",
        ),
    ] {
        let sys = mac(&format!("tap \"b/t\", \"{address}\"\n"));
        assert_eq!(said(&sys), 0, "{address}");
        let listed = format!("{{ name = \"b/t\", url = \"{wanted}\" }}");
        assert!(text(&sys).contains(&listed), "{address}: {}", text(&sys));
    }
}

#[test]
fn a_tap_whose_address_holds_a_token_stays_out() {
    let address = "https://git.example.com/npm_abcdefghijklmnopqrstuvwxyz0123456789/own.git";
    let sys = mac(&format!(
        "tap \"acme/own\", \"{address}\"\nbrew \"acme/own/mine\"\nbrew \"b/tools/theirs\", restart_service: true\nbrew \"wget\"\n"
    ));
    let place = format!("{TAPS}/b/homebrew-tools");
    sys.set_output("brew tap", 0, "b/tools\n");
    sys.add_dir(Path::new(&place));
    let remote = format!("git -C {place} remote get-url origin");
    sys.set_output(&remote, 0, format!("{address}\n"));
    assert_eq!(said(&sys), 0);
    assert!(sys.called(&remote), "{:?}", sys.calls());
    let text = text(&sys);
    assert!(!text.contains("npm_"), "{text}");
    assert!(text.contains("\"acme/own/mine\""), "{text}");
    assert!(text.contains("\"wget\""), "{text}");
    assert!(
        !text.contains("theirs"),
        "another Mac would take it from another address: {text}"
    );
    let own = "taps = [{ name = \"acme/own\", url = \"https://git.example.com/own.git\" }]";
    assert!(text.contains(own), "{text}");
}
