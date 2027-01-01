use crate::support::{child, dict, load, printed, quiet, rerun, setup_as, xml, ONLY_PACKAGES};
use heimr::areas::Area;
use heimr::commands::{self, Row};
use heimr::commands::{ApplyOptions, CaptureOptions, PlanOptions};
use heimr::fake::FakeSystem;
use heimr::model::{Entry, Status, Val};
use heimr::ui::{Key, PickItem, Picker};
use plist::Value;
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const ZED: &str = r#"{"token":"zed","full_token":"zed","installed":"1.0","version":"1.0","outdated":false,"pinned":false,"auto_updates":true,"bundle_short_version":"1.0"}"#;

fn mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"font-jetbrains-mono\", \"zed\"]\nformulae = [\"gh\"]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(
        INFO_CALL,
        0,
        format!(r#"{{"formulae":[],"casks":[{ZED}]}}"#),
    );
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"packages/cask/zed":{"value":"present","at":1}}}"#,
    );
    sys
}

fn row(area: &str, id: &str, status: Status) -> Row {
    Row {
        entry: Entry {
            id: heimr::model::EntryId::parse(heimr::areas::AreaKind::parse(area).unwrap(), id)
                .unwrap(),
            label: id.replace('/', " "),
            display: None,
            repo: Some(Val::Present),
            mac: None,
            needs_root: false,
            note: None,
            unreadable: None,
            versions: None,
        },
        status,
    }
}

#[test]
fn plan_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn plan_names_the_new_entries_it_leaves_out() {
    let out = printed!("plan_scenario");
    assert!(
        out.contains("2 entries differ and are left out\n  new in the repo  "),
        "{out}"
    );
    assert!(
        out.contains("new in the repo  packages: formula gh, Homebrew font font-jetbrains-mono"),
        "{out}"
    );
    assert!(!out.contains("can be selected with p"), "{out}");
    assert!(!out.contains("lists all of them"), "{out}");
    assert!(
        out.contains(
            "Nothing to apply yet; 2 entries are new or in conflict and wait for a decision."
        ),
        "{out}"
    );
    assert!(out.contains("exit 2"), "{out}");
}

#[test]
fn mixed_scenario() {
    if !child() {
        return;
    }
    let sys = mixed_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn a_planned_change_is_not_listed_as_left_out() {
    let out = printed!("mixed_scenario");
    assert!(
        out.contains("\n\n1 more entry differs and is left out\n  new in the repo  "),
        "{out}"
    );
    assert!(
        out.contains("new in the repo  packages: Homebrew font font-jetbrains-mono\n"),
        "{out}"
    );
    assert!(out.contains("formula gh  install from Homebrew\n"), "{out}");
    assert!(out.contains("\n\n1 change to apply.\n"), "{out}");
    assert!(
        out.contains("\"heimr apply --all\" takes the repo's side for that entry too"),
        "{out}"
    );
    assert!(!out.contains("all of them"), "{out}");
    assert!(out.contains("exit 2"), "{out}");
}

#[test]
fn change_words_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ntaps = [{{ name = \"acme/tools\", url = \"https://git.example/tools\" }}, \"acme/plain\"]\nformulae = [\"acme/tools/widget\"]\ncasks = [{{ name = \"element\", appdir = \"~/Apps\" }}]\ncargo = [\"just\"]\n").as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let options = PlanOptions {
        all: true,
        json: false,
    };
    commands::plan(&ctx, &mut state, None, None, options).unwrap();
    for id in [
        "tap/acme/tools",
        "tap/acme/plain",
        "vscode/acme.ext",
        "mas/497799835",
    ] {
        let entry = row("packages", id, Status::New).entry;
        let words = heimr::areas::packages::Packages.describe(&ctx, &entry);
        println!("{id}: {words}");
    }
}

#[test]
fn the_plan_says_in_words_where_a_package_comes_from() {
    let out = printed!("change_words_scenario");
    for words in [
        "add to Homebrew from https://git.example/tools\n",
        "tap/acme/plain: add to Homebrew\n",
        "install from the tap acme/tools\n",
        "install from Homebrew into ~/Apps\n",
        "install in Visual Studio Code\n",
        "install with cargo\n",
        "install from the Apple App Store (needs root)\n",
    ] {
        assert!(out.contains(words), "{words}: {out}");
    }
    assert!(!out.contains("brew bundle"), "{out}");
}

fn mixed_mac() -> FakeSystem {
    let sys = mac();
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"packages/cask/zed":{"value":"present","at":1},"packages/formula/gh":{"value":"<absent>","at":1}}}"#,
    );
    sys
}

#[test]
fn filtered_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::plan(
        &ctx,
        &mut state,
        Some("packages"),
        Some("font-jetbrains-mono"),
        PlanOptions::default(),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn a_new_entry_the_filter_names_is_planned_and_not_left_out() {
    let out = printed!("filtered_scenario");
    assert!(out.contains("Homebrew font font-jetbrains-mono"), "{out}");
    assert!(!out.contains("left out"), "{out}");
    assert!(out.contains("exit 2"), "{out}");
}

#[test]
fn many_scenario() {
    if !child() {
        return;
    }
    let sys = FakeSystem::new("TestMac");
    let casks: Vec<String> = (0..14).map(|i| format!("\"app{i:02}\"")).collect();
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!(
            "{ONLY_PACKAGES}[packages]\ncasks = [{}]\n",
            casks.join(", ")
        )
        .as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, r#"{"formulae":[],"casks":[]}"#);
    let (ctx, mut state) = load(&sys);
    let _ = commands::plan(&ctx, &mut state, None, None, PlanOptions::default());
}

#[test]
fn a_pipe_gets_every_name() {
    let out = printed!("many_scenario");
    assert!(out.contains("Homebrew app app13"), "{out}");
    assert!(!out.contains("more"), "{out}");
    assert!(!out.contains("lists all of them"), "{out}");
}

#[test]
fn apply_mixed_scenario() {
    if !child() {
        return;
    }
    let sys = mixed_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(&ctx, &mut state, None, None, ApplyOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn apply_without_a_terminal_names_what_it_leaves_out_next_to_its_plan() {
    let out = printed!("apply_mixed_scenario");
    assert!(out.contains("formula gh"), "{out}");
    assert!(
        out.contains("new in the repo  packages: Homebrew font font-jetbrains-mono\n"),
        "{out}"
    );
    assert!(out.contains("Nothing applied"), "{out}");
    assert!(out.contains("exit 2"), "{out}");
}

#[test]
fn apply_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(&ctx, &mut state, None, None, ApplyOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn apply_without_a_terminal_names_them_too_and_installs_nothing() {
    let out = printed!("apply_scenario");
    assert!(
        out.contains("new in the repo  packages: formula gh, Homebrew font font-jetbrains-mono"),
        "{out}"
    );
    assert!(
        out.contains("Nothing applied; 2 entries are new or in conflict and wait for a decision."),
        "{out}"
    );
    assert!(out.contains("exit 2"), "{out}");
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let _ = commands::apply(&ctx, &mut state, None, None, ApplyOptions::default()).unwrap();
    assert!(
        !sys.calls()
            .iter()
            .any(|c| c.starts_with("brew bundle install")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn the_listing_groups_by_kind_and_area_and_counts_the_rest() {
    let mut rows: Vec<Row> = (0..15)
        .map(|i| row("packages", &format!("cask/app{i:02}"), Status::New))
        .collect();
    rows.push(row("files", "~/.zshrc", Status::Capture));
    rows.push(row("defaults", "com.apple.dock/autohide", Status::Conflict));
    rows.push(row("files", "~/.gitconfig", Status::New));
    let refs: Vec<&Row> = rows.iter().collect();
    let (short, cut) = commands::left_out_facts(&refs, false);
    assert!(cut);
    assert_eq!(short[0].0, "new in the repo");
    assert!(
        short[0]
            .1
            .starts_with("files: ~ .gitconfig; packages: cask app00, cask app01"),
        "{:?}",
        short[0]
    );
    assert!(
        short[0].1.ends_with("cask app10; and 4 more"),
        "{:?}",
        short[0]
    );
    assert_eq!(
        short[1],
        (
            "in conflict".to_string(),
            "defaults: com.apple.dock autohide".to_string()
        )
    );
    assert_eq!(
        short[2],
        (
            "changed on this Mac".to_string(),
            "files: ~ .zshrc".to_string()
        )
    );
    let (full, cut) = commands::left_out_facts(&refs, true);
    assert!(!cut);
    assert!(full[0].1.ends_with("cask app14"), "{:?}", full[0]);
}

fn items(n: usize) -> Vec<PickItem> {
    (0..n)
        .map(|i| PickItem {
            label: format!("packages  cask app{i}"),
            detail: String::new(),
        })
        .collect()
}

#[test]
fn the_pick_list_can_start_with_entries_left_out() {
    let mut p = Picker::starting(&items(3), &[true, false, false]);
    assert_eq!(p.count(), 1, "only the planned change starts chosen");
    p.press(Key::Down);
    p.press(Key::Space);
    assert_eq!(p.result(), vec![true, true, false]);
    let p = Picker::new(&items(2));
    assert_eq!(
        p.count(),
        2,
        "a plain list still starts with everything chosen"
    );
}

#[test]
fn capture_scenario() {
    if child() {
        capture_yes(&[]);
    }
}

#[test]
fn quiet_capture_scenario() {
    if !child() {
        return;
    }
    quiet();
    capture_yes(&[]);
    capture_yes(br#"{"entries":{"defaults/dev.t/size":{"value":"i:12","at":1}}}"#);
    capture_yes(br#"{"entries":{"defaults/dev.t/size":{"value":"i:36","at":1}}}"#);
}

fn capture_yes(state: &[u8]) {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"dev.t\"]\nsize = 36\n",
    );
    if !state.is_empty() {
        sys.add_file(Path::new("/state.json"), state);
    }
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("size", Value::Integer(64.into()))]),
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    println!("exit {code}");
    println!(
        "repo now: {}",
        sys.file_text(Path::new("/repo/heimr.toml")).unwrap()
    );
}

#[test]
fn capture_with_a_domain_filter_names_the_new_entry_it_leaves_out() {
    let out = printed!("capture_scenario");
    assert!(
        out.contains("1 entry is new in the repo and is left out"),
        "capture with a domain filter skipped a new entry and said only:\n{out}"
    );
}

#[test]
fn a_quiet_capture_still_names_what_it_leaves_out() {
    let out = printed!("quiet_capture_scenario");
    let runs: Vec<&str> = out.split("exit 0\n").collect();
    assert_eq!(runs.len(), 4, "{out}");
    assert!(
        runs[0].ends_with("warning: 1 entry is new in the repo and is left out\n"),
        "{out}"
    );
    assert!(
        runs[1].ends_with("warning: 1 entry is in conflict\n"),
        "{out}"
    );
    assert!(!runs[2].contains("warning"), "{out}");
    assert!(runs[3].contains("size = 64"), "{out}");
}

fn apply_yes() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults.\"dev.t\"]\nnew = 1\nchanged = 2\n",
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[
            ("new", Value::Integer(5.into())),
            ("changed", Value::Integer(1.into())),
        ]),
    );
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"defaults/dev.t/changed":{"value":"i:1","at":1}}}"#,
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        None,
        None,
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    println!("exit {code}");
}

#[test]
fn apply_yes_scenario() {
    if child() {
        apply_yes();
    }
}

#[test]
fn quiet_apply_scenario() {
    if !child() {
        return;
    }
    quiet();
    apply_yes();
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let yes = ApplyOptions::default().yes(true);
    let code = commands::apply(&ctx, &mut state, None, None, yes).unwrap();
    println!("exit {code}");
}

#[test]
fn a_quiet_apply_still_names_what_it_leaves_out() {
    let out = printed!("quiet_apply_scenario");
    let left =
        "warning: 1 more entry differs and is left out\n  new in the repo  defaults: dev.t new\n";
    assert!(out.contains(left), "{out}");
    let nothing =
        "Nothing applied; 2 entries are new or in conflict and wait for a decision.\nexit 2\n";
    assert!(out.contains(nothing), "{out}");
    assert!(!out.contains("Applied"), "{out}");
}

#[test]
fn apply_yes_names_what_it_leaves_out() {
    let out = printed!("apply_yes_scenario");
    assert!(out.contains("Applied 1 of 1"), "{out}");
    assert!(
        out.contains("1 more entry differs and is left out"),
        "apply --yes applied one change and never named the new entry it left out"
    );
}

#[test]
fn plan_as_json_says_with_its_exit_code_that_entries_wait() {
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let options = PlanOptions {
        all: false,
        json: true,
    };
    let code = commands::plan(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(code, 2, "two new entries wait for a decision");
}

fn changed_here_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"zed\"]\n").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, r#"{"formulae":[],"casks":[]}"#);
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"packages/cask/zed":{"value":"present","at":1}}}"#,
    );
    sys
}

#[test]
fn changed_here_scenario() {
    if !child() {
        return;
    }
    let sys = changed_here_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
    println!("plan exit {code}");
    let code = commands::apply(&ctx, &mut state, None, None, ApplyOptions::default()).unwrap();
    println!("apply exit {code}");
}

#[test]
fn an_entry_changed_only_on_this_mac_does_not_wait_for_a_decision() {
    let out = printed!("changed_here_scenario");
    assert!(
        out.contains("changed on this Mac  packages: Homebrew app zed"),
        "{out}"
    );
    assert!(out.contains("Nothing to apply."), "{out}");
    assert!(!out.contains("wait for a decision"), "{out}");
    assert!(out.contains("plan exit 0"), "{out}");
    assert!(out.contains("apply exit 0"), "{out}");
}

#[test]
fn switched_off_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let code =
        commands::plan(&ctx, &mut state, Some("dock"), None, PlanOptions::default()).unwrap();
    println!("exit {code}");
}

#[test]
fn plan_for_an_area_that_is_switched_off_says_so() {
    let out = printed!("switched_off_scenario");
    assert!(
        out.contains("dock is switched off for TestMac with [manage] dock = false"),
        "{out}"
    );
    assert!(out.contains("exit 0"), "{out}");
}

const ONLY_DEFAULTS: &str = "[machine.TestMac]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n";

#[test]
fn switched_off_with_a_filter_scenario() {
    if !child() {
        return;
    }
    let sys = mac();
    let (ctx, mut state) = load(&sys);
    let state = &mut state;
    let (dock, foo) = (Some("dock"), Some("foo"));
    commands::plan(&ctx, state, dock, foo, PlanOptions::default()).unwrap();
    commands::apply(&ctx, state, dock, foo, ApplyOptions::default()).unwrap();
    commands::capture(&ctx, state, dock, foo, false).unwrap();
    commands::status(&ctx, state, dock, foo, Default::default()).unwrap();
    commands::status(&ctx, state, dock, None, Default::default()).unwrap();
    commands::diff(&ctx, state, dock, foo).unwrap();
    commands::diff(&ctx, state, dock, None).unwrap();
}

#[test]
fn every_command_names_an_area_that_is_switched_off() {
    let out = printed!("switched_off_with_a_filter_scenario");
    let said = "dock is switched off for TestMac with [manage] dock = false";
    assert_eq!(out.matches(said).count(), 7, "{out}");
    assert!(!out.contains("Nothing matches"), "{out}");
    assert!(!out.contains("searches more loosely"), "{out}");
    assert!(!out.contains("No differences"), "{out}");
}

fn defaults_mac(config: &str, domain: &str) -> FakeSystem {
    let sys = setup_as("TestMac", &format!("{ONLY_DEFAULTS}{config}"));
    sys.set_plist(
        &format!("defaults export {domain} -"),
        &dict(&[("k", Value::Integer(1.into()))]),
    );
    sys
}

#[test]
fn restart_scenario() {
    if !child() {
        return;
    }
    for (domain, title) in [
        ("NSGlobalDomain", "GLOBAL"),
        ("com.apple.dock", "DOCK"),
        ("dev.test", "PLAIN"),
    ] {
        println!("{title}");
        let sys = defaults_mac(&format!("[defaults.\"{domain}\"]\nk = 2\n"), domain);
        let (ctx, mut state) = load(&sys);
        let options = PlanOptions {
            all: true,
            json: false,
        };
        commands::plan(&ctx, &mut state, None, None, options).unwrap();
    }
}

#[test]
fn the_plan_names_what_apply_restarts() {
    let out = printed!("restart_scenario");
    let part = |from: &str, to: &str| {
        let start = out.find(from).unwrap_or_else(|| panic!("{out}"));
        let end = out[start..].find(to).map_or(out.len(), |e| start + e);
        out[start..end].to_string()
    };
    let global = part("GLOBAL", "DOCK");
    assert!(
        global.contains(
            "heimr apply restarts Finder, SystemUIServer and Control Center, so that these values take effect"
        ),
        "{global}"
    );
    assert!(!global.contains("the Dock"), "{global}");
    let dock = part("DOCK", "PLAIN");
    assert!(dock.contains("restarts the Dock, so that"), "{dock}");
    assert!(!dock.contains("Finder"), "{dock}");
    let plain = part("PLAIN", "\u{0}");
    assert!(!plain.contains("restarts"), "{plain}");
}

#[test]
fn restart_of_whole_domains_scenario() {
    if !child() {
        return;
    }
    let options = PlanOptions::default().all(true);
    for (title, domain, file) in [
        ("DOCK", "com.apple.dock", Some(2)),
        ("FINDER", "com.apple.finder", Some(2)),
        ("PLAIN", "dev.test", Some(2)),
        ("MISSING", "com.apple.dock", None),
    ] {
        println!("{title}");
        let config = format!("[defaults_whole]\n\"{domain}\" = \"w.plist\"\n");
        let sys = defaults_mac(&config, domain);
        if let Some(value) = file {
            let kept = xml(&dict(&[("k", Value::Integer(value.into()))]));
            sys.add_file(Path::new("/repo/w.plist"), &kept);
        }
        let (ctx, mut state) = load(&sys);
        let code = commands::plan(&ctx, &mut state, None, None, options).unwrap();
        println!("exit {code}");
    }
    println!("DARK");
    let config = "[machine.TestMac]\n\n[appearance]\ndark = true\n";
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export NSGlobalDomain -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    commands::plan(&ctx, &mut state, Some("appearance"), None, options).unwrap();
}

#[test]
fn the_plan_names_restarts_for_whole_domains_and_none_for_dark_mode() {
    let out = printed!("restart_of_whole_domains_scenario");
    let part = |from: &str, to: &str| {
        let start = out.find(from).unwrap_or_else(|| panic!("{out}"));
        let end = out[start..].find(to).map_or(out.len(), |e| start + e);
        out[start..end].to_string()
    };
    let dock = part("DOCK", "FINDER");
    assert!(dock.contains("restarts the Dock, so that"), "{dock}");
    let finder = part("FINDER", "PLAIN");
    assert!(
        finder.contains("restarts Finder, SystemUIServer"),
        "{finder}"
    );
    for (from, to) in [("PLAIN", "MISSING"), ("MISSING", "DARK"), ("DARK", "\u{0}")] {
        let plain = part(from, to);
        assert!(!plain.contains("restarts"), "{plain}");
    }
}

#[test]
fn a_whole_domain_without_its_file_is_no_change_to_apply() {
    let out = printed!("restart_of_whole_domains_scenario");
    let start = out.find("MISSING").unwrap();
    let missing = &out[start..start + out[start..].find("DARK").unwrap()];
    assert!(
        missing.contains("nothing, because w.plist is missing"),
        "{missing}"
    );
    assert!(!missing.contains("1 change to apply"), "{missing}");
    assert!(
        missing.contains("Nothing to apply; the repository has no values for 1 entry."),
        "{missing}"
    );
    assert!(missing.contains("exit 1"), "{missing}");
}

#[test]
fn apply_of_an_empty_domain_file_scenario() {
    if !child() {
        return;
    }
    let config = "[defaults_whole]\n\"dev.test\" = \"w.plist\"\n";
    for (title, more) in [("ALONE", ""), ("BESIDE", "[defaults.\"dev.two\"]\nk = 2\n")] {
        println!("{title}");
        let sys = defaults_mac(&format!("{config}{more}"), "dev.test");
        sys.set_plist(
            "defaults export dev.two -",
            &dict(&[("k", Value::Integer(1.into()))]),
        );
        sys.add_file(Path::new("/repo/w.plist"), &xml(&dict(&[])));
        let (ctx, mut state) = load(&sys);
        let all = ApplyOptions::default().all(true);
        let code = commands::apply(&ctx, &mut state, Some("defaults"), None, all).unwrap();
        println!("exit {code}");
    }
}

#[test]
fn apply_offers_only_what_plan_counts_as_a_change() {
    let run = rerun!("apply_of_an_empty_domain_file_scenario");
    let out = String::from_utf8_lossy(&run.stdout).into_owned();
    let err = String::from_utf8_lossy(&run.stderr).into_owned();
    let (alone, beside) = out.split_once("BESIDE").unwrap();
    assert!(
        alone.contains("Nothing to apply; the repository has no values for 1 entry."),
        "{out}{err}"
    );
    assert!(alone.contains("exit 1"), "{out}{err}");
    assert!(beside.contains("exit 2"), "{out}{err}");
    assert_eq!(err.matches("--yes applies").count(), 1, "{err}");
    assert!(err.contains("--yes applies this change"), "{err}");
}

#[test]
fn another_login_scenario() {
    if !child() {
        return;
    }
    let config = "[defaults.\"dev.test\"]\nurl = \"https://me:new@reg.example/x\"\nlist = [\"https://me:new@reg.example/y\"]\nother = \"https://me:same@reg.example/z\"\n";
    let sys = setup_as("TestMac", &format!("{ONLY_DEFAULTS}{config}"));
    let text = |s: &str| Value::String(s.into());
    let there = dict(&[
        ("url", text("https://you:old@reg.example/x")),
        (
            "list",
            Value::Array(vec![text("https://me:old@reg.example/y")]),
        ),
        ("other", text("https://me:same@reg.example/zz")),
    ]);
    sys.set_plist("defaults export dev.test -", &there);
    let (ctx, mut state) = load(&sys);
    let all = PlanOptions::default().all(true);
    println!("DIFF");
    commands::diff(&ctx, &mut state, None, None).unwrap();
    println!("STATUS");
    commands::status(&ctx, &mut state, None, None, Default::default()).unwrap();
    println!("PLAN");
    commands::plan(&ctx, &mut state, None, None, all).unwrap();
    println!("JSON");
    commands::plan(&ctx, &mut state, None, None, all.json(true)).unwrap();
}

#[test]
fn a_difference_only_in_the_login_is_named_without_the_login() {
    let out = printed!("another_login_scenario");
    for secret in ["me:", "you:", "old@", "new@", "same@"] {
        assert!(!out.contains(secret), "{secret}: {out}");
    }
    let parts = ["DIFF", "STATUS", "PLAN", "JSON"];
    for (i, name) in parts.iter().enumerate() {
        let from = out.find(&format!("{name}\n")).unwrap();
        let to = parts
            .get(i + 1)
            .map_or(out.len(), |n| out.find(&format!("{n}\n")).unwrap());
        let part = &out[from..to];
        for path in ["x", "y"] {
            let note = format!("the login in https://***@reg.example/{path} differs");
            assert_eq!(part.matches(&note).count(), 1, "{name} {path}: {out}");
            if ["STATUS", "PLAN"].contains(name) {
                let line = part.lines().find(|l| l.contains(&note)).unwrap();
                let (before, after) = line.split_once(&note).unwrap();
                assert!(!before.contains("***"), "{name} {path}: {line}");
                assert!(path == "y" || after.contains("***"), "{name}: {line}");
            }
        }
        assert_eq!(part.matches("the login in").count(), 2, "{name}: {out}");
    }
}

#[test]
fn unknown_key_scenario() {
    if !child() {
        return;
    }
    let sys = defaults_mac("[pakages]\nformulae = [\"jq\"]\n", "dev.test");
    let (ctx, mut state) = load(&sys);
    commands::status(&ctx, &mut state, None, None, Default::default()).unwrap();
    println!("PLAN");
    commands::plan(&ctx, &mut state, None, None, PlanOptions::default()).unwrap();
}

#[test]
fn status_and_plan_say_when_part_of_the_config_is_not_read() {
    let out = printed!("unknown_key_scenario");
    assert_eq!(
        out.matches(
            "heimr.toml has 1 key heimr does not recognize, so part of it is not read (pakages)"
        )
        .count(),
        2,
        "{out}"
    );
}

#[test]
fn a_cask_is_shown_as_a_homebrew_app_and_filtered_as_a_cask() {
    let sys = mac();
    let (ctx, state) = load(&sys);
    let found = |filter: &str| -> Vec<String> {
        let rows = commands::collect(&ctx, &state, Some("packages"), Some(filter)).unwrap();
        rows.iter().map(|r| r.entry.label.clone()).collect()
    };
    for filter in ["zed", "cask zed", "cask/zed", "Homebrew app zed"] {
        assert_eq!(found(filter), ["Homebrew app zed"], "{filter}");
    }
    assert_eq!(
        found("cask"),
        ["Homebrew font font-jetbrains-mono", "Homebrew app zed"]
    );
    for filter in ["app", "Homebrew", "font"] {
        assert!(found(filter).is_empty(), "{filter}: {:?}", found(filter));
    }
    let (rows, _) = commands::search(&ctx, &state, Some("packages"), Some("app")).unwrap();
    assert!(rows.is_empty(), "a loose search for app takes no cask");
}
