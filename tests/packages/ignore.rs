use crate::support::{child, copy_base, load, printed, text, ONLY_PACKAGES};
use heimr::commands;
use heimr::fake::FakeSystem;
use heimr::ignore::{ignore, unignore};
use heimr::prune::PruneOptions;
use heimr::tomlutil::Layer;
use heimr::ui::{NotFound, WrongUse};
use serde_json::json;
use std::path::Path;

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn installed() -> String {
    let formula = |full: &str, more: &[&str]| {
        json!({
            "name": full.rsplit('/').next().unwrap(),
            "full_name": full,
            "aliases": more,
            "versions": {"stable": "1.0"},
            "installed": [{"version": "1.0", "installed_on_request": true}]
        })
    };
    let cask = |token: &str| json!({"token": token, "full_token": token, "version": "1.0", "installed": "1.0"});
    json!({
        "formulae": [
            formula("jq", &[]),
            formula("docker", &[]),
            formula("python@3.13", &["python3"]),
            formula("me/tap/tool", &[]),
        ],
        "casks": [cask("docker"), cask("stats")]
    })
    .to_string()
}

fn mac(rest: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let config = format!("{ONLY_PACKAGES}{rest}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let payload = json!({"formulae": {}, "casks": {
        "texshop": {"names": ["TeXShop"], "version": "5", "raw_artifacts": [[":app", ["TeX Shop.app"]]]},
    }});
    let index = json!({"payload": payload.to_string(), "signatures": []}).to_string();
    sys.add_file(Path::new(INDEX), index.as_bytes());
    sys.add_dir(Path::new("/Applications/TeX Shop.app"));
    sys.set_output("brew --version", 0, "Homebrew 7.0.21\n");
    sys.set_output("brew info --json=v2 --installed", 0, installed());
    sys.set_output("brew tap", 0, "me/tap\n");
    sys.set_output(
        "mas list",
        0,
        "497799835  Xcode  (26.0)\n1  Stats  (1.0)\n2  Größe  (1.0)\n3  Twin  (1.0)\n4  Twin  (1.0)\n",
    );
    sys.set_output("code --list-extensions", 0, "rust-lang.Rust-Analyzer\n");
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"@me/tool":{"version":"1.0"}}}"#,
    );
    sys.set_output("uv tool list", 0, "my-tool v1.0\n- my-tool\n");
    sys
}

fn hide(sys: &FakeSystem, names: &[&str], to: &str) -> anyhow::Result<i32> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    ignore(&load(sys).0, &names, to)
}

fn show(sys: &FakeSystem, names: &[&str], to: Option<&str>) -> anyhow::Result<i32> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    unignore(&load(sys).0, &names, to)
}

fn list(sys: &FakeSystem) -> Vec<String> {
    load(sys).0.desired.ignore
}

fn seen(sys: &FakeSystem) -> Vec<String> {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    rows.iter().map(|r| r.entry.id.to_string()).collect()
}

fn rest(sys: &FakeSystem) -> String {
    let now = text(sys);
    let rest = now.strip_prefix(ONLY_PACKAGES).unwrap();
    rest.trim_end_matches("\n\n").to_string()
}

#[test]
fn every_kind_of_package_is_understood_and_disappears_from_status() {
    for (typed, written, gone) in [
        ("jq", "jq", "formula/jq"),
        ("JQ", "jq", "formula/jq"),
        ("homebrew/core/jq", "jq", "formula/jq"),
        ("python3", "python@3.13", "formula/python@3.13"),
        ("tool", "tool", "formula/me/tap/tool"),
        ("me/tap/tool", "me/tap/tool", "formula/me/tap/tool"),
        ("xcode", "497799835", "mas/497799835"),
        ("497799835", "497799835", "mas/497799835"),
        ("mas Xcode (497799835)", "497799835", "mas/497799835"),
        ("Größe", "2", "mas/2"),
        ("TeX Shop", "texshop", "cask/texshop"),
        ("tex shop", "texshop", "cask/texshop"),
        ("GRÖßE", "2", "mas/2"),
        (
            "rust-lang.rust-analyzer",
            "rust-lang.rust-analyzer",
            "vscode/rust-lang.rust-analyzer",
        ),
        ("@me/tool", "@me/tool", "npm/@me/tool"),
        ("my_tool", "my_tool", "uv/my-tool"),
        ("npm @me/tool", "@me/tool", "npm/@me/tool"),
    ] {
        let sys = mac("");
        let before = seen(&sys);
        let hit = |ids: &[String]| ids.iter().any(|id| id.eq_ignore_ascii_case(gone));
        assert!(hit(&before), "{gone} in {before:?}");
        assert_eq!(hide(&sys, &[typed], "shared").unwrap(), 0);
        assert_eq!(list(&sys), [written], "{typed}");
        let after = seen(&sys);
        assert!(!hit(&after), "{typed}: {after:?}");
        assert_eq!(after.len() + 1, before.len(), "{typed}");
        assert_eq!(show(&sys, &[typed], None).unwrap(), 0, "{typed}");
        assert_eq!(seen(&sys), before);
        assert_eq!(rest(&sys), "", "{typed}");
    }
}

#[test]
fn an_ignored_package_stays_when_prune_runs() {
    let sys = mac("[packages]\ncasks = [\"stats\", \"docker\"]\n");
    hide(&sys, &["jq", "docker", "python3", "tool"], "here").unwrap();
    sys.set_output(
        "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile",
        0,
        "",
    );
    commands::prune(&load(&sys).0, PruneOptions::default()).unwrap();
    let kept = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    for line in [
        "brew \"jq\"",
        "cask \"docker\"",
        "brew \"python@3.13\"",
        "brew \"me/tap/tool\"",
    ] {
        assert!(kept.lines().any(|l| l == line), "{line}\n{kept}");
    }
}

#[test]
fn the_list_stays_sorted_and_keeps_its_comments() {
    let old = "[packages]\nignore = [\n  \"htop\", # by hand\n  # company\n  \"zoom\",\n]\n";
    let sys = mac(old);
    hide(&sys, &["jq", "wget", "jq"], "shared").unwrap();
    assert_eq!(
        rest(&sys),
        "[packages]\nignore = [\n  \"htop\", # by hand\n  \"jq\",\n  \"wget\",\n  # company\n  \"zoom\",\n]\n"
    );
    show(&sys, &["wget", "jq"], None).unwrap();
    assert_eq!(rest(&sys), old);
}

#[test]
fn a_name_of_two_packages_that_need_different_entries_is_refused() {
    let sys = mac("");
    let why = hide(&sys, &["jq", "Twin"], "shared").unwrap_err();
    assert!(why.downcast_ref::<WrongUse>().is_some(), "{why}");
    let said = why.to_string();
    assert!(said.contains("mas/3") && said.contains("mas/4"), "{why}");
    assert_eq!(rest(&sys), "", "nothing of the command is written");
    hide(&sys, &["mas/Stats"], "shared").unwrap();
    assert_eq!(list(&sys), ["1"]);
    for name in ["cask stats", "Stats"] {
        let sys = mac("");
        hide(&sys, &[name], "shared").unwrap();
        assert_eq!(list(&sys), ["stats"]);
        let left = seen(&sys);
        assert!(!left.iter().any(|id| id == "cask/stats" || id == "mas/1"));
    }
}

#[test]
fn a_bad_name_or_layer_changes_nothing() {
    let sys = mac("");
    for name in ["", " ", "-jq", "cask/", "a\nb"] {
        let why = hide(&sys, &[name], "shared").unwrap_err();
        assert!(why.downcast_ref::<WrongUse>().is_some(), "{name:?}: {why}");
    }
    assert!(hide(&sys, &["jq"], "base").is_err());
    let why = show(&sys, &["jq"], None).unwrap_err();
    assert!(why.downcast_ref::<NotFound>().is_some(), "{why}");
    assert!(show(&sys, &["jq"], Some("machine:Nope")).is_err());
    assert_eq!(rest(&sys), "");
}

#[test]
fn a_name_of_the_base_is_taken_off_and_put_back() {
    let sys = mac("");
    copy_base(&sys, "[packages]\nignore = [\"jq\", \"wget\"]\n");
    hide(&sys, &["jq"], "shared").unwrap();
    assert_eq!(rest(&sys), "");
    show(&sys, &["jq"], None).unwrap();
    assert_eq!(rest(&sys), "[packages]\nignore = [\"-jq\"]");
    assert_eq!(list(&sys), ["wget"]);
    show(&sys, &["jq"], None).unwrap();
    assert_eq!(rest(&sys), "[packages]\nignore = [\"-jq\"]");
    hide(&sys, &["jq"], "shared").unwrap();
    assert_eq!(rest(&sys), "");
    assert_eq!(list(&sys), ["jq", "wget"]);
}

#[test]
fn one_mac_can_stop_ignoring_what_all_others_ignore() {
    let shared = "[packages]\nignore = [\"jq\"]\n\n[machine.Mini]\n";
    let sys = mac(shared);
    show(&sys, &["jq"], Some("here")).unwrap();
    assert!(list(&sys).is_empty());
    let mini = |sys: &FakeSystem| load(sys).0.config.desired_for("Mini").unwrap().ignore;
    assert_eq!(mini(&sys), ["jq"]);
    show(&sys, &["jq"], None).unwrap();
    assert!(mini(&sys).is_empty());
    assert!(!text(&sys).contains("jq"), "{}", text(&sys));
}

#[test]
fn a_name_only_another_mac_ignores_needs_its_layer() {
    let config = "[machine.Mini.packages]\nignore = [\"jq\"]\n";
    let sys = mac(config);
    let why = show(&sys, &["jq"], None).unwrap_err();
    assert!(why.to_string().contains("machine:Mini"), "{why}");
    assert_eq!(rest(&sys), config);
    show(&sys, &["jq"], Some("machine:Mini")).unwrap();
    assert!(!text(&sys).contains("jq"), "{}", text(&sys));
}

#[test]
fn a_short_name_that_fits_two_entries_is_refused() {
    let config = "[packages]\nignore = [\"a/tap/foo\", \"b/tap/foo\"]\n";
    let sys = mac(config);
    let why = show(&sys, &["foo"], None).unwrap_err();
    assert!(why.downcast_ref::<WrongUse>().is_some(), "{why}");
    assert_eq!(rest(&sys), config);
    show(&sys, &["b/tap/foo"], None).unwrap();
    assert_eq!(list(&sys), ["a/tap/foo"]);
    let sys = mac("[packages]\nignore = [\"a/tap/foo\", \"foo\"]\n");
    show(&sys, &["foo"], None).unwrap();
    assert_eq!(list(&sys), ["a/tap/foo"]);
}

#[test]
fn a_profile_that_takes_the_name_off_does_not_count_as_ignoring_it() {
    let config = "[packages]\nignore = [\"jq\"]\n\n[profile.dev.packages]\nignore = [\"-jq\"]\n";
    let sys = mac(config);
    let own = text(&sys).replacen(
        "[machine.TestMac]\n",
        "[machine.TestMac]\nprofiles = [\"dev\"]\n",
        1,
    );
    sys.add_file(Path::new("/repo/heimr.toml"), own.as_bytes());
    assert!(list(&sys).is_empty());
    hide(&sys, &["jq"], "here").unwrap();
    assert_eq!(list(&sys), ["jq"]);
}

#[test]
fn without_a_readable_mac_the_names_are_taken_as_typed() {
    let sys = mac("");
    sys.set_output("brew info --json=v2 --installed", 1, "");
    hide(&sys, &["Xcode"], "shared").unwrap();
    assert_eq!(list(&sys), ["Xcode"]);
    let sys = mac("");
    let off = format!("{}[manage]\npackages = false\n", "[machine.TestMac]\n\n");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    hide(&sys, &["cask/jq", "mas Xcode (497799835)"], "here").unwrap();
    assert_eq!(list(&sys), ["497799835", "jq"]);
    show(&sys, &["mas Xcode (497799835)"], None).unwrap();
    assert_eq!(list(&sys), ["jq"]);
}

#[test]
fn an_app_store_title_that_ends_in_a_number_is_no_id() {
    let sys = mac("");
    sys.set_output("mas list", 0, "7  Planner (2019)  (1.0)\n");
    let entry = seen(&sys).into_iter().find(|id| id.starts_with("mas/"));
    assert_eq!(entry.as_deref(), Some("mas/7"));
    hide(&sys, &["mas Planner (2019)"], "shared").unwrap();
    assert_eq!(list(&sys), ["7"]);
}

#[test]
fn unignore_takes_the_name_that_ignore_took() {
    for (typed, written) in [("Homebrew app docker", "docker"), ("go toml", TOML)] {
        let sys = mac_with_go("");
        hide(&sys, &[typed], "shared").unwrap();
        assert_eq!(list(&sys), [written], "{typed}");
        assert_eq!(show(&sys, &[typed], None).unwrap(), 0, "{typed}");
        assert_eq!(rest(&sys), "", "{typed}");
    }
}

#[test]
fn said_child() {
    if !child() {
        return;
    }
    let sys = mac(
        "[packages]\nformulae = [\"jq\"]\n\n[machine.TestMac.packages]\nignore = [\"-wget\"]\n",
    );
    hide(&sys, &["jq", "docker", "wget"], "shared").unwrap();
    hide(&sys, &["jq"], "shared").unwrap();
    show(&sys, &["wget"], None).unwrap();
    show(&sys, &["jq"], Some("here")).unwrap();
}

#[test]
fn a_declaration_other_kinds_and_layers_above_are_named() {
    let out = printed!("said_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "formula jq is listed in shared, and a Mac that has it from there continues to manage it; `heimr remove jq --type formula` removes it from the list",
        "docker covers all of these here: formula docker, cask docker",
        "machine:TestMac has \"-wget\", so this Mac still shows it; `heimr ignore wget --to machine:TestMac` changes that",
        "not installed on this Mac under this name: wget",
        "shared now ignores formula jq, docker, wget",
        "jq is already ignored in shared",
        "Nothing to change in heimr.toml.",
        "Removed wget from the ignore list in shared.",
        "removed \"-wget\" from machine:TestMac, which has nothing left to leave out",
        "machine:TestMac removes jq from the ignore list with \"-jq\"",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn packages_already_ignored_get_the_same_entries_on_a_wider_layer() {
    let sys = mac("");
    hide(&sys, &["Xcode", "tool", "docker"], "here").unwrap();
    let narrow = list(&sys);
    assert_eq!(narrow, ["497799835", "docker", "tool"]);
    hide(&sys, &["Xcode", "tool", "docker"], "shared").unwrap();
    let mini = shared_list(&sys);
    assert_eq!(mini, narrow, "{}", text(&sys));
    let why = {
        hide(&sys, &["mas/3", "mas/4"], "shared").unwrap();
        hide(&sys, &["Twin"], "shared").unwrap_err().to_string()
    };
    assert!(why.contains("mas/3") && why.contains("mas/4"), "{why}");
}

#[test]
fn widened_child() {
    if !child() {
        return;
    }
    let sys = mac("");
    hide(&sys, &["Xcode", "tool", "docker"], "here").unwrap();
    hide(&sys, &["Xcode", "tool", "docker"], "shared").unwrap();
    hide(&sys, &["wget"], "shared").unwrap();
}

#[test]
fn an_ignored_package_is_not_called_missing() {
    let out = printed!("widened_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let missing = flat.matches("not installed on this Mac").count();
    assert_eq!(missing, 1, "{out}");
    let covers = "docker covers all of these here: formula docker, cask docker";
    assert_eq!(flat.matches(covers).count(), 2, "{out}");
}

fn shared_list(sys: &FakeSystem) -> Vec<String> {
    let config = load(sys).0.config;
    let shared = config.desired_along("TestMac", &[Layer::Shared]);
    shared.unwrap().ignore
}

const TOML: &str = "github.com/BurntSushi/toml/cmd/toml";

fn mac_with_go(rest: &str) -> FakeSystem {
    let sys = mac(rest);
    sys.set_output("go env GOBIN", 0, "\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.add_file(Path::new("/Users/test/go/bin/tomlv"), b"binary");
    sys.set_output(
        "go version -m /Users/test/go/bin/tomlv",
        0,
        format!("/Users/test/go/bin/tomlv: go1.27.4\n\tpath\t{TOML}\n\tmod\tgithub.com/BurntSushi/toml\tv1.4.0\th1:abc=\n"),
    );
    sys
}

#[test]
fn an_entry_in_another_case_does_not_count_where_case_matters() {
    let low = TOML.to_lowercase();
    let id = format!("go/{TOML}");
    for layer in ["shared", "here"] {
        let sys = mac_with_go(&format!("[packages]\nignore = [\"{low}\"]\n"));
        assert!(seen(&sys).contains(&id), "{:?}", seen(&sys));
        hide(&sys, &[TOML], layer).unwrap();
        assert!(!seen(&sys).contains(&id), "{layer}: {}", text(&sys));
        let done = text(&sys);
        hide(&sys, &[TOML], layer).unwrap();
        assert_eq!(text(&sys), done, "the second call has nothing to do");
        show(&sys, &[TOML], None).unwrap();
        assert!(seen(&sys).contains(&id), "{layer}: {}", text(&sys));
    }
    let sys = mac("[packages]\nignore = [\"JQ\", \"My_Tool\"]\n");
    let before = text(&sys);
    hide(&sys, &["jq", "my-tool"], "shared").unwrap();
    assert_eq!(text(&sys), before);
}

#[test]
fn covered_child() {
    if !child() {
        return;
    }
    for (shared, own, typed) in [
        ("me/tap/tool", "tool", "tool"),
        ("my_tool", "my-tool", "my-tool"),
        ("Xcode", "497799835", "Xcode"),
        ("jq", "jq", "jq"),
    ] {
        let sys = mac(&format!(
            "[packages]\nignore = [\"{shared}\", \"docker\"]\n\n[machine.TestMac.packages]\nignore = [\"{own}\"]\n"
        ));
        println!("== {typed}");
        show(&sys, &[typed], None).unwrap();
        println!("-- both");
        let sys = mac(&format!(
            "[packages]\nignore = [\"{shared}\", \"docker\"]\n\n[machine.TestMac.packages]\nignore = [\"{own}\"]\n"
        ));
        show(&sys, &[shared, own], None).unwrap();
    }
    println!("== layer");
    let both = "[packages]\nignore = [\"jq\"]\n\n[machine.TestMac.packages]\nignore = [\"jq\"]\n";
    show(&mac(both), &["jq"], Some("shared")).unwrap();
}

#[test]
fn another_spelling_that_still_hides_the_package_is_named() {
    let out = printed!("covered_child");
    let parts: Vec<String> = out
        .split("== ")
        .skip(1)
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    for (part, needle) in parts.iter().zip([
        "shared still ignores formula me/tap/tool on this Mac with \"me/tap/tool\"; `heimr unignore me/tap/tool` removes that entry",
        "shared still ignores uv my-tool on this Mac with \"my_tool\"; `heimr unignore my_tool` removes that entry",
        "machine:TestMac still ignores App Store Xcode (497799835) on this Mac with \"497799835\"; `heimr unignore 497799835` removes that entry",
        "",
    ]) {
        let (one, both) = part.split_once("-- both").unwrap();
        assert!(one.contains(needle), "{needle}\n{out}");
        assert_eq!(one.contains("still ignores"), !needle.is_empty(), "{one}");
        assert!(both.contains("Removed"), "{both}");
        assert!(!both.contains("still ignores"), "{both}");
    }
    assert_eq!(parts.len(), 5, "{out}");
    assert_eq!(parts[4].matches("still ignores").count(), 1, "{out}");
    let once = "machine:TestMac still ignores jq";
    assert!(parts[4].contains(once), "{out}");
}

#[test]
fn removed_base_entry_scenario() {
    if !child() {
        return;
    }
    let base = "[packages]\nformulae = [\"jq\"]\n";
    for lists in [
        "",
        "formulae = [\"-jq\"]\n",
        "[machine.TestMac.packages]\nformulae = [\"-jq\"]\n",
        "formulae = [\"-jq\"]\n[profile.work.packages]\nformulae = [\"jq\"]\n",
    ] {
        let sys = FakeSystem::new("TestMac");
        let config = format!("[packages]\n{lists}");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        copy_base(&sys, base);
        hide(&sys, &["jq"], "shared").unwrap();
    }
}

#[test]
fn a_package_shared_leaves_out_is_not_called_managed() {
    let out = printed!("removed_base_entry_scenario");
    let note = "continues to manage it";
    assert_eq!(out.matches(note).count(), 3, "{out}");
    assert_eq!(out.matches("listed in base, and").count(), 2, "{out}");
    assert_eq!(
        out.matches("listed in profile:work, and").count(),
        1,
        "{out}"
    );
}
