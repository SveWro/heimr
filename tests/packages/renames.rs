use crate::support::{child, copy_base, load, printed, row_status, text, ONLY_PACKAGES};
use heimr::commands::{self, ApplyOptions, UpgradeOptions};
use heimr::fake::FakeSystem;
use heimr::model::{Status, Val};
use heimr::prune::{self, PruneOptions};
use heimr::remove::Removal;
use heimr::search::AddOptions;
use serde_json::{json, Value};
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";

const MOVED_CALL: &str = "brew info --json=v2 --formula me/tap/moved";

fn formula(full: &str, more: Value) -> Value {
    let mut f = json!({
        "name": full.rsplit('/').next().unwrap(),
        "full_name": full,
        "versions": {"stable": "1.0"},
        "installed": [{"version": "1.0", "installed_on_request": true}]
    });
    for (key, value) in more.as_object().unwrap() {
        f[key] = value.clone();
    }
    f
}

fn cask(full: &str, old: &[&str]) -> Value {
    json!({
        "token": full.rsplit('/').next().unwrap(),
        "full_token": full,
        "old_tokens": old,
        "version": "1.0",
        "installed": "1.0"
    })
}

fn mac(packages: &str, formulae: &[Value], casks: &[Value]) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\n{packages}").as_bytes(),
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.21\n");
    sys.set_output(
        INFO_CALL,
        0,
        json!({"formulae": formulae, "casks": casks}).to_string(),
    );
    sys.set_output("brew tap", 0, "me/tap\n");
    sys.set_output(CLEANUP, 0, "");
    sys
}

fn moved_to_core() -> FakeSystem {
    let sys = mac(
        "formulae = [\"me/tap/moved\"]\n",
        &[formula("moved", json!({}))],
        &[],
    );
    sys.set_output(
        MOVED_CALL,
        0,
        json!({"formulae": [{"name": "moved", "full_name": "moved"}], "casks": []}).to_string(),
    );
    sys
}

fn status_and_note(sys: &FakeSystem, id: &str) -> (Status, String) {
    let (ctx, mut state) = load(sys);
    state.set(&format!("packages/{id}"), "present".into());
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let status = row_status(&rows, &format!("packages/{id}"));
    assert_eq!(rows.len(), 1, "the new name is not a second entry");
    (status, rows[0].entry.note.clone().unwrap_or_default())
}

fn text_after_capture(sys: &FakeSystem, id: &str) -> String {
    let (ctx, mut state) = load(sys);
    state.set(&format!("packages/{id}"), "present".into());
    commands::capture(&ctx, &mut state, Some("packages"), None, true).unwrap();
    text(sys)
}

fn prune_brewfile(sys: &FakeSystem) -> String {
    let (ctx, _) = load(sys);
    let _ = commands::prune(&ctx, PruneOptions::default()).unwrap();
    sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap()
}

fn has_line(text: &str, line: &str) {
    assert!(text.lines().any(|l| l == line), "{line}:\n{text}");
}

#[test]
fn a_name_with_a_default_tap_is_the_plain_name() {
    let sys = mac(
        "taps = [\"homebrew/core\"]\nformulae = [\"homebrew/core/jq\"]\ncasks = [\"Homebrew/cask/stats\"]\nignore = [\"homebrew/core/wget\"]\n",
        &[formula("jq", json!({})), formula("wget", json!({}))],
        &[cask("stats", &[])],
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(rows.len(), 2);
    for key in ["packages/formula/jq", "packages/cask/stats"] {
        assert_eq!(row_status(&rows, key), Status::InSync, "{key}");
    }
}

#[test]
fn prune_keeps_a_formula_listed_with_homebrew_core_in_front() {
    let sys = mac(
        "formulae = [\"homebrew/core/jq\"]\n",
        &[formula("jq", json!({}))],
        &[],
    );
    has_line(&prune_brewfile(&sys), "brew \"jq\"");
}

#[test]
fn an_exclusion_with_a_default_tap_excludes_the_plain_name() {
    let sys = mac(
        "formulae = [\"wget\"]\n\n[machine.TestMac.packages]\nformulae = [\"-homebrew/core/wget\"]\n",
        &[],
        &[],
    );
    let (ctx, _) = load(&sys);
    assert!(
        ctx.desired.formulae.is_empty(),
        "{:?}",
        ctx.desired.formulae
    );
}

#[test]
fn add_writes_the_plain_name_and_no_tap() {
    let sys = mac("", &[], &[]);
    for name in ["homebrew/core/jq", "homebrew/cask/stats"] {
        let (ctx, mut state) = load(&sys);
        heimr::search::add(&ctx, &mut state, name, AddOptions::default(), "shared").unwrap();
    }
    let toml = text(&sys);
    assert!(toml.contains("\"jq\"") && toml.contains("\"stats\""));
    assert!(!toml.contains("homebrew/"), "{toml}");
}

#[test]
fn capture_and_remove_find_an_entry_with_a_default_tap() {
    let listed = "formulae = [\"homebrew/core/jq\", \"wget\"]\n";
    let wget = [formula("wget", json!({}))];
    let captured = mac(listed, &wget, &[]);
    let toml = text_after_capture(&captured, "formula/jq");
    assert!(!toml.contains("jq"), "{toml}");
    let sys = mac(listed, &wget, &[]);
    let (ctx, mut state) = load(&sys);
    let removal = Removal {
        name: "homebrew/core/jq",
        kind: None,
        to: None,
    };
    heimr::remove::remove(&ctx, &mut state, removal).unwrap();
    assert!(!text(&sys).contains("jq"), "{}", text(&sys));
}

#[test]
fn remove_with_a_default_tap_does_not_touch_a_tap_of_the_same_short_name() {
    let listed = "formulae = [\"someone/tap/jq\"]\n";
    let sys = mac(listed, &[], &[]);
    let (ctx, mut state) = load(&sys);
    let removal = Removal {
        name: "homebrew/core/jq",
        kind: None,
        to: None,
    };
    let r = heimr::remove::remove(&ctx, &mut state, removal);
    assert!(r.is_err(), "homebrew/core/jq must not match someone/tap/jq");
    assert!(text(&sys).contains("someone/tap/jq"), "{}", text(&sys));
}

#[test]
fn apply_leaves_the_default_taps_out() {
    let sys = mac(
        "taps = [\"homebrew/core\", \"homebrew/cask\"]\nformulae = [\"jq\"]\n",
        &[],
        &[],
    );
    sys.set_output(BUNDLE, 0, "");
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let _ = commands::apply(&ctx, &mut state, Some("packages"), None, options);
    let text = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert_eq!(text, "brew \"jq\"\n");
}

#[test]
fn a_formula_its_tap_moved_to_homebrew_counts_as_present() {
    let (status, note) = status_and_note(&moved_to_core(), "formula/me/tap/moved");
    assert_eq!(status, Status::InSync);
    assert!(
        note.contains("now calls it moved; `heimr remove me/tap/moved --type formula`"),
        "{note}"
    );
}

fn answer_info(sys: &FakeSystem, tap: &str) {
    let formulae = [formula(&format!("{tap}/foo"), json!({}))];
    let casks = [cask(&format!("{tap}/bar"), &[])];
    let info = |f: &[Value], c: &[Value]| json!({"formulae": f, "casks": c}).to_string();
    sys.set_output(
        "brew info --json=v2 --formula me/tap/foo",
        0,
        info(&formulae, &[]),
    );
    sys.set_output(
        "brew info --json=v2 --cask me/tap/bar",
        0,
        info(&[], &casks),
    );
}

#[test]
fn a_package_moved_to_another_tap_is_asked_about_in_every_run() {
    let sys = mac(
        "formulae = [\"me/tap/foo\"]\ncasks = [\"me/tap/bar\"]\n",
        &[formula("other/tap/foo", json!({}))],
        &[cask("other/tap/bar", &[])],
    );
    let look = || {
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        commands::remember_in_sync(&rows, &mut state);
        state.save(&sys).unwrap();
        rows
    };
    answer_info(&sys, "other/tap");
    for run in 1..=2 {
        let rows = look();
        assert_eq!(rows.len(), 2, "run {run}");
        for (row, real) in rows.iter().zip(["other/tap/foo", "other/tap/bar"]) {
            assert_eq!(row.status, Status::InSync, "run {run}");
            let note = row.entry.note.clone().unwrap_or_default();
            let now = format!("Homebrew now calls it {real}; ");
            assert!(note.starts_with(&now), "run {run}: {note}");
        }
    }
    answer_info(&sys, "me/tap");
    let rows = look();
    for key in ["packages/formula/me/tap/foo", "packages/cask/me/tap/bar"] {
        assert_eq!(row_status(&rows, key), Status::Capture, "{key}");
    }
}

#[test]
fn capture_keeps_a_formula_its_tap_moved_to_homebrew() {
    let toml = text_after_capture(&moved_to_core(), "formula/me/tap/moved");
    assert!(toml.contains("formulae = [\"me/tap/moved\"]"), "{toml}");
}

#[test]
fn prune_keeps_a_formula_its_tap_moved_to_homebrew() {
    has_line(&prune_brewfile(&moved_to_core()), "brew \"moved\"");
}

#[test]
fn a_formula_renamed_inside_its_tap_counts_as_present() {
    let sys = mac(
        "formulae = [\"me/tap/oldterra\"]\n",
        &[formula("me/tap/terra", json!({"oldnames": ["oldterra"]}))],
        &[],
    );
    let (status, note) = status_and_note(&sys, "formula/me/tap/oldterra");
    assert_eq!(status, Status::InSync);
    assert!(note.contains("now calls it me/tap/terra"), "{note}");
    let toml = text_after_capture(&sys, "formula/me/tap/oldterra");
    assert!(toml.contains("formulae = [\"me/tap/oldterra\"]"), "{toml}");
    has_line(&prune_brewfile(&sys), "brew \"me/tap/terra\"");
}

#[test]
fn a_cask_renamed_inside_its_tap_counts_as_present() {
    let sys = mac(
        "casks = [\"me/tap/oldapp\"]\n",
        &[],
        &[cask("me/tap/newapp", &["oldapp"])],
    );
    let (status, note) = status_and_note(&sys, "cask/me/tap/oldapp");
    assert_eq!(status, Status::InSync);
    assert!(
        note.contains("`heimr add me/tap/newapp --type cask`"),
        "{note}"
    );
    let toml = text_after_capture(&sys, "cask/me/tap/oldapp");
    assert!(toml.contains("casks = [\"me/tap/oldapp\"]"), "{toml}");
    has_line(&prune_brewfile(&sys), "cask \"me/tap/newapp\"");
}

fn node(aliases: &[&str], stable: &str) -> Vec<u8> {
    let node = formula(
        "node",
        json!({"aliases": aliases, "versions": {"stable": stable}, "outdated": stable != "1.0"}),
    );
    json!({"formulae": [node], "casks": []})
        .to_string()
        .into_bytes()
}

fn moved_alias() -> FakeSystem {
    let sys = mac("formulae = [\"node@25\"]\n", &[], &[]);
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(INFO_CALL, 0, node(&["nodejs", "node@25"], "1.0"));
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    commands::remember_in_sync(&rows, &mut state);
    state.save(&sys).unwrap();
    sys.set_output(INFO_CALL, 0, node(&["nodejs", "node@26"], "2.0"));
    sys
}

#[test]
fn an_alias_that_moved_on_is_no_removal_on_this_mac() {
    let sys = moved_alias();
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(rows.len(), 1, "node is not a second entry");
    assert_eq!(rows[0].status, Status::InSync);
    let note = rows[0].entry.note.clone().unwrap_or_default();
    assert!(
        note.contains("no longer uses this name for node, which is installed; `heimr remove node@25 --type formula` and `heimr add node --type formula`"),
        "{note}"
    );
    commands::remember_in_sync(&rows, &mut state);
    state.save(&sys).unwrap();
    commands::capture(&ctx, &mut state, Some("packages"), None, true).unwrap();
    assert!(text(&sys).contains("formulae = [\"node@25\"]"));
    has_line(&prune_brewfile(&sys), "brew \"node\"");
    sys.set_output(INFO_CALL, 0, node(&["nodejs", "node@26"], "1.0"));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(rows[0].status, Status::InSync, "still known after a run");
}

#[test]
fn an_alias_that_moved_on_is_upgraded_under_the_name_homebrew_knows() {
    for name in [None, Some("node"), Some("node@25")] {
        let sys = moved_alias();
        let names: Vec<&str> = name.into_iter().collect();
        assert_eq!(upgrades(&sys, &names, &[]).1, ["node"], "{name:?}");
    }
    assert!(upgrades(&moved_alias(), &[], &["node"]).1.is_empty());
}

#[test]
fn an_upgrade_keeps_the_package_behind_an_old_alias() {
    for (code, stable) in [(0, "1.0"), (1, "2.0")] {
        let sys = moved_alias();
        let brew = "brew upgrade --formula node";
        sys.set_output(brew, code, "");
        sys.set_output_after(brew, INFO_CALL, 0, node(&["nodejs", "node@26"], stable));
        assert_eq!(upgrades(&sys, &[], &[]).1, ["node"]);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert_eq!(rows.len(), 1, "node is not a second entry");
        assert_eq!(rows[0].status, Status::InSync, "brew upgrade gave {code}");
        has_line(&prune_brewfile(&sys), "brew \"node\"");
    }
}

#[test]
fn removing_an_old_alias_scenario() {
    if !child() {
        return;
    }
    let sys = moved_alias();
    let (ctx, mut state) = load(&sys);
    let removal = Removal {
        name: "node@25",
        kind: None,
        to: None,
    };
    heimr::remove::remove(&ctx, &mut state, removal).unwrap();
    assert!(state.get("packages/formula/node@25").is_none());
    heimr::ui::flush_hints();
}

#[test]
fn removing_an_old_alias_names_the_package_that_stays() {
    let out = printed!("removing_an_old_alias_scenario");
    assert!(out.contains("heimr prune node\""), "{out}");
}

#[test]
fn removing_one_of_two_packages_with_the_same_name_scenario() {
    if !child() {
        return;
    }
    for list in [
        "formulae = [\"docker\"]\n",
        "formulae = [\"docker\"]\ncasks = [\"docker\"]\n",
    ] {
        let sys = mac(
            list,
            &[formula("docker", json!({}))],
            &[cask("docker", &[])],
        );
        let (ctx, mut state) = load(&sys);
        let removal = Removal {
            name: "docker",
            kind: Some("formula"),
            to: None,
        };
        heimr::remove::remove(&ctx, &mut state, removal).unwrap();
        heimr::ui::flush_hints();
        let (ctx, _) = load(&sys);
        let named = ["formula/docker".to_string()];
        let code = prune::named(&ctx, &named, PruneOptions::default()).unwrap();
        assert_eq!(code, 2);
    }
}

#[test]
fn heimr_remove_names_the_kind_when_two_packages_share_the_name() {
    let out = printed!("removing_one_of_two_packages_with_the_same_name_scenario");
    let command = "(\"heimr prune formula/docker\" previews";
    assert_eq!(out.matches(command).count(), 2, "{out}");
    assert!(!out.contains("heimr prune docker"), "{out}");
}

#[test]
fn a_rename_note_keeps_the_layer_that_lists_the_package() {
    let oldtool = || formula("newtool", json!({"oldnames": ["oldtool"]}));
    let machine = "formulae = [\"oldtool\"]\n\n[machine.TestMac.packages]\n";
    for (list, adds) in [
        (
            machine.replace("[\"oldtool\"]", "[]") + "formulae = [\"oldtool\"]\n",
            "`heimr add newtool --type formula --to machine:TestMac`",
        ),
        (machine.to_string(), "`heimr add newtool --type formula`"),
        (
            format!("{machine}formulae = [\"oldtool\"]\n"),
            "`heimr add newtool --type formula`",
        ),
    ] {
        let (_, note) = status_and_note(&mac(&list, &[oldtool()], &[]), "formula/oldtool");
        let want = format!("`heimr remove oldtool --type formula` and {adds} change the list");
        assert!(note.ends_with(&want), "{note}");
    }
}

#[test]
fn a_package_behind_an_old_alias_that_was_uninstalled_is_a_removal() {
    let sys = moved_alias();
    sys.set_output(INFO_CALL, 0, r#"{"formulae":[],"casks":[]}"#);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(
        row_status(&rows, "packages/formula/node@25"),
        Status::Capture
    );
}

#[test]
fn a_package_of_the_same_name_from_elsewhere_removes_nothing() {
    let sys = mac(
        "formulae = [\"other/tap/tool\"]\n",
        &[formula("tool", json!({}))],
        &[],
    );
    let (status, _) = status_and_note(&sys, "formula/other/tap/tool");
    assert_eq!(status, Status::Capture);
    let toml = text_after_capture(&sys, "formula/other/tap/tool");
    assert!(toml.contains("formulae = [\"other/tap/tool\"]"), "{toml}");
    has_line(&prune_brewfile(&sys), "brew \"tool\"");
}

fn untrusted_mac(packages: &str) -> FakeSystem {
    let sys = mac(packages, &[formula("jq", json!({}))], &[]);
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew list --formula", 0, "empty\njq\nold\ntool\n");
    sys.set_output("brew --cellar", 0, "/brew/Cellar\n");
    sys.add_dir(Path::new("/brew/Cellar/empty"));
    sys.add_dir_link(Path::new("/brew/Cellar/old"), Path::new("/brew/Cellar/jq"));
    for (version, requested) in [("1.9", true), ("1.10", false)] {
        let receipt = json!({
            "installed_on_request": requested,
            "aliases": ["tool@1"],
            "runtime_dependencies": [{"full_name": "jq", "version": "1.0"}],
            "source": {"tap": "me/tap", "versions": {"stable": version}}
        });
        let place = format!("/brew/Cellar/tool/{version}/INSTALL_RECEIPT.json");
        sys.add_file(Path::new(&place), receipt.to_string().as_bytes());
    }
    sys
}

#[test]
fn a_formula_from_an_untrusted_tap_still_counts_as_installed() {
    for name in ["me/tap/tool", "Me/tap/Tool", "tool", "tool@1"] {
        let list = format!("formulae = [\"jq\", \"{name}\"]\n");
        let sys = untrusted_mac(&list);
        let (ctx, mut state) = load(&sys);
        let key = format!("packages/formula/{name}");
        state.set(&key, "present".into());
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert_eq!(rows.len(), 2, "{name}");
        assert_eq!(row_status(&rows, &key), Status::InSync, "{name}");
        let row = rows.iter().find(|r| r.entry.key() == key).unwrap();
        let note = row.entry.note.as_deref().unwrap();
        assert!(
            note.contains("`brew trust --formula me/tap/tool`"),
            "{note}"
        );
        assert_eq!(row.entry.versions.as_ref().unwrap().installed, "1.10");
        assert!(text_after_capture(&sys, &format!("formula/{name}")).contains(&list));
    }
}

fn unread_mac(packages: &str) -> FakeSystem {
    let on_request =
        |yes: bool| json!({"installed": [{"version": "1.0", "installed_on_request": yes}]});
    let xz = json!({"aliases": ["lzma"], "installed": [{"version": "1.0", "installed_on_request": false}]});
    let sys = mac(
        packages,
        &[
            formula("jq", json!({})),
            formula("xz", xz),
            formula("pcre", on_request(false)),
            formula("wget", on_request(true)),
        ],
        &[],
    );
    sys.set_output("brew list --formula", 0, "jq\nxz\npcre\nwget\nfoo\nbar\n");
    sys.set_output("brew --cellar", 0, "/brew/Cellar\n");
    let needs = ["lzma", "wget", "me/tap/bar", "gone"].map(|n| json!({"full_name": n}));
    let receipt = json!({
        "installed_on_request": true,
        "runtime_dependencies": needs,
        "source": {"tap": "me/tap"}
    });
    sys.add_file(
        Path::new("/brew/Cellar/foo/1.0/INSTALL_RECEIPT.json"),
        receipt.to_string().as_bytes(),
    );
    add_receipt(&sys, "bar", "other/tools");
    sys
}

#[test]
fn prune_keeps_what_a_formula_homebrew_does_not_read_needs() {
    for packages in [
        "formulae = [\"jq\"]\n",
        "formulae = [\"jq\"]\nignore = [\"me/tap/foo\"]\n",
        "formulae = [\"jq\", \"me/tap/foo\"]\n",
        "formulae = [\"jq\", \"foo\"]\n",
    ] {
        let brewfile = prune_brewfile(&unread_mac(packages));
        for line in [
            "brew \"jq\"",
            "brew \"xz\"",
            "brew \"wget\"",
            "tap \"me/tap\"",
            "tap \"other/tools\"",
        ] {
            has_line(&brewfile, line);
        }
        for name in ["foo", "bar", "pcre", "gone", "lzma"] {
            assert!(!brewfile.contains(&format!("{name}\"")), "{brewfile}");
        }
    }
}

#[test]
fn prune_leaves_a_listed_formula_homebrew_cannot_load_out_of_its_brewfile() {
    let sys = unread_mac(
        "taps = [{ name = \"third/x\", url = \"https://git.example/x\" }]\nformulae = [\"jq\", \"third/x/new\", \"fourth/y/new\", \"later\"]\n",
    );
    let brewfile = prune_brewfile(&sys);
    has_line(&brewfile, "tap \"third/x\", \"https://git.example/x\"");
    has_line(&brewfile, "tap \"fourth/y\"");
    has_line(&brewfile, "brew \"later\"");
    assert_eq!(brewfile.matches("tap \"third/x\"").count(), 1);
    assert!(!brewfile.contains("/new"), "{brewfile}");
}

#[test]
fn prune_leaves_a_listed_cask_that_is_not_installed_out_of_its_brewfile() {
    let sys = mac(
        "taps = [{ name = \"third/x\", url = \"https://git.example/x\" }]\ncasks = [\"third/x/fine\", \"Third/x/Here\", \"third/x/old\", \"fourth/y/new\", \"stats\"]\n",
        &[],
        &[cask("third/x/here", &[]), cask("third/x/now", &["old"])],
    );
    let brewfile = prune_brewfile(&sys);
    has_line(&brewfile, "tap \"third/x\", \"https://git.example/x\"");
    has_line(&brewfile, "tap \"fourth/y\"");
    has_line(&brewfile, "cask \"third/x/now\"");
    has_line(&brewfile, "cask \"stats\"");
    assert!(brewfile.to_lowercase().contains("cask \"third/x/here\""));
    for name in ["fine", "old", "new"] {
        assert!(!brewfile.contains(&format!("/{name}\"")), "{brewfile}");
    }
}

#[test]
fn prune_gives_a_kept_dependency_its_mark_back() {
    let back = "brew tab --no-installed-on-request --formula xz";
    for (packages, borrowed) in [
        ("formulae = [\"jq\"]\n", true),
        ("formulae = [\"jq\", \"lzma\"]\n", false),
    ] {
        let sys = unread_mac(packages);
        let removes = "Would uninstall formulae:\npcre\nRun `brew bundle cleanup --force` to make these changes.\n";
        let force = format!("{CLEANUP} --force");
        sys.set_output(CLEANUP, 1, removes);
        sys.set_output(&force, 0, "");
        sys.set_output_after(&force, CLEANUP, 0, "");
        sys.set_output(back, 0, "");
        let (ctx, _) = load(&sys);
        let code = commands::prune(&ctx, PruneOptions::default().yes(true)).unwrap();
        assert_eq!(code, 0);
        let calls = sys.calls();
        let forced = calls.iter().position(|c| *c == force);
        let marked = calls.iter().position(|c| c == back);
        assert_eq!(marked.is_some(), borrowed, "{calls:?}");
        assert!(!borrowed || forced < marked, "{calls:?}");
    }
}

#[test]
fn needed_by_unread_scenario() {
    if child() {
        prune_brewfile(&unread_mac("formulae = [\"jq\"]\n"));
    }
}

#[test]
fn prune_says_which_formula_keeps_the_dependencies() {
    let out = printed!("needed_by_unread_scenario");
    assert!(
        out.contains("kept because me/tap/foo needs them: wget, xz"),
        "{out}"
    );
}

#[test]
fn a_formula_without_a_readable_receipt_never_looks_uninstalled() {
    let sys = untrusted_mac("formulae = [\"jq\", \"me/tap/tool\"]\n");
    for version in ["1.9", "1.10"] {
        let place = format!("/brew/Cellar/tool/{version}/INSTALL_RECEIPT.json");
        sys.add_file(Path::new(&place), b"{");
    }
    let toml = text_after_capture(&sys, "formula/me/tap/tool");
    assert!(toml.contains("\"me/tap/tool\""), "{toml}");
    sys.set_output("brew list --formula", 1, "");
    let (ctx, _) = load(&sys);
    assert!(heimr::areas::packages::read_installed(ctx.sys).is_err());
}

fn add_receipt(sys: &FakeSystem, name: &str, tap: &str) {
    let receipt = json!({"installed_on_request": true, "source": {"tap": tap}});
    let place = format!("/brew/Cellar/{name}/1.0/INSTALL_RECEIPT.json");
    sys.add_file(Path::new(&place), receipt.to_string().as_bytes());
}

#[test]
fn an_untrusted_formula_named_like_an_alias_of_another_one_still_counts_as_installed() {
    let list = "formulae = [\"node\", \"me/tap/nodejs\"]\n";
    for names in [
        json!({"aliases": ["nodejs"]}),
        json!({"oldnames": ["nodejs"]}),
    ] {
        let sys = mac(list, &[formula("node", names)], &[]);
        sys.set_output("brew list --formula", 0, "node\nnodejs\n");
        sys.set_output("brew --cellar", 0, "/brew/Cellar\n");
        add_receipt(&sys, "nodejs", "me/tap");
        let (ctx, mut state) = load(&sys);
        for name in ["node", "me/tap/nodejs"] {
            state.set(&format!("packages/formula/{name}"), "present".into());
        }
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert_eq!(row.status, Status::InSync, "{}", row.entry.label);
            let noted = row.entry.note.is_some();
            assert_eq!(noted, row.entry.label.contains("nodejs"));
        }
        assert!(text_after_capture(&sys, "formula/me/tap/nodejs").contains(list));
    }
}

#[test]
fn a_folder_that_keeps_the_old_name_of_a_formula_is_no_second_formula() {
    for (tap, full) in [("homebrew/core", "newtool"), ("me/tap", "me/tap/newtool")] {
        let list = format!("formulae = [\"{full}\"]\n");
        let renamed = formula(full, json!({"oldnames": ["oldtool"]}));
        let sys = mac(&list, &[renamed], &[]);
        sys.set_output("brew list --formula", 0, "oldtool\n");
        sys.set_output("brew --cellar", 0, "/brew/Cellar\n");
        add_receipt(&sys, "oldtool", tap);
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert_eq!(rows.len(), 1, "{tap}");
        assert_eq!(rows[0].status, Status::InSync, "{tap}");
        assert_eq!(rows[0].entry.note, None, "{tap}");
    }
}

#[test]
fn an_unlisted_formula_from_an_untrusted_tap_is_listed_and_kept_out_of_the_full_prune() {
    let sys = untrusted_mac("formulae = [\"jq\"]\nignore = [\"other\"]\n");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let status = row_status(&rows, "packages/formula/me/tap/tool");
    assert_eq!(status, Status::Unmanaged);
    let ignored = untrusted_mac("formulae = [\"jq\"]\nignore = [\"tool\"]\n");
    assert_eq!(prune_brewfile(&ignored), "brew \"jq\"\ntap \"me/tap\"\n");
}

#[test]
fn untrusted_formula_scenario() {
    if !child() {
        return;
    }
    let sys = untrusted_mac("formulae = [\"jq\"]\n");
    println!("{}", prune_brewfile(&sys));
    let sys = untrusted_mac("formulae = [\"jq\", \"me/tap/tool\"]\n");
    assert_eq!(upgrades(&sys, &[], &[]), (1, vec![]));
    assert_eq!(upgrades(&sys, &["jq"], &[]), (0, vec![]));
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    assert_eq!(code, 1);
}

#[test]
fn a_formula_homebrew_does_not_read_is_named_in_prune_and_upgrade() {
    let out = printed!("untrusted_formula_scenario");
    for (line, times) in [
        (
            "left unchanged: formula me/tap/tool; Homebrew does not read it",
            1,
        ),
        ("Nothing else to remove", 1),
        (
            "formula me/tap/tool: installed, but Homebrew does not read it",
            2,
        ),
        ("1 package could not be checked", 1),
        ("not checked: tool", 1),
    ] {
        assert_eq!(out.matches(line).count(), times, "{line}: {out}");
    }
}

#[test]
fn ignore_takes_an_alias_and_an_old_cask_name() {
    let sys = mac(
        "ignore = [\"python3\", \"docker\"]\n",
        &[formula("python@3.13", json!({"aliases": ["python3"]}))],
        &[cask("docker-desktop", &["docker"])],
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(rows.is_empty(), "status hides what ignore names");
    for name in ["python@3.13", "docker-desktop"] {
        let code = prune::named(&ctx, &[name.to_string()], PruneOptions::default()).unwrap();
        assert_eq!(code, 2, "{name}");
        assert!(!sys.called("brew uninstall"));
    }
}

#[test]
fn prune_keeps_versioned_node_and_go_and_rustup_for_listed_tools() {
    let tools = ["node@22", "go@1.24", "rustup"].map(|f| formula(f, json!({})));
    let sys = mac(
        "npm = [\"cowsay\"]\ngo = [\"github.com/rakyll/hey\"]\ncargo = [\"hexyl\"]\n",
        &tools,
        &[],
    );
    let kept = prune_brewfile(&sys);
    for line in ["brew \"node@22\"", "brew \"go@1.24\"", "brew \"rustup\""] {
        has_line(&kept, line);
    }
    let sys = mac("formulae = [\"jq\"]\n", &tools, &[]);
    assert_eq!(prune_brewfile(&sys), "brew \"jq\"\n");
}

fn behind(mut package: Value) -> Value {
    package["outdated"] = json!(true);
    if package["token"].is_string() {
        package["version"] = json!("2.0");
    } else {
        package["versions"]["stable"] = json!("2.0");
    }
    package
}

fn dependency(mut package: Value) -> Value {
    package["installed"][0]["installed_on_request"] = json!(false);
    package
}

fn upgrades(sys: &FakeSystem, names: &[&str], except: &[&str]) -> (i32, Vec<String>) {
    let (ctx, mut state) = load(sys);
    let owned = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let code = commands::upgrade_named(
        &ctx,
        &mut state,
        &owned(names),
        &owned(except),
        UpgradeOptions::default().yes(true),
    )
    .unwrap();
    let mut upgraded: Vec<String> = sys
        .calls()
        .iter()
        .filter_map(|c| c.strip_prefix("brew upgrade "))
        .flat_map(|c| c.split(' ').filter(|w| !w.starts_with('-')))
        .map(String::from)
        .collect();
    upgraded.sort();
    (code, upgraded)
}

fn renamed_mac() -> FakeSystem {
    let sys = mac(
        "formulae = [\"nodejs\"]\ncasks = [\"docker\"]\n",
        &[
            behind(formula("node", json!({"aliases": ["nodejs"]}))),
            behind(dependency(formula(
                "python@3.13",
                json!({"aliases": ["python"]}),
            ))),
        ],
        &[behind(cask("docker-desktop", &["docker"]))],
    );
    sys.set_output("brew update --quiet", 0, "");
    sys
}

#[test]
fn except_takes_every_name_homebrew_knows_a_package_by() {
    for (name, spared) in [
        ("docker", "docker"),
        ("docker-desktop", "docker"),
        ("cask/docker-desktop", "docker"),
        ("node", "nodejs"),
        ("Node", "nodejs"),
        ("nodejs", "nodejs"),
        ("formula/node", "nodejs"),
        ("python", "python@3.13"),
        ("Python@3.13", "python@3.13"),
    ] {
        let sys = renamed_mac();
        let (_, upgraded) = upgrades(&sys, &[], &[name]);
        let all = ["docker", "nodejs", "python@3.13"];
        let want: Vec<&str> = all.into_iter().filter(|n| *n != spared).collect();
        assert_eq!(upgraded, want, "--except {name}");
    }
}

#[test]
fn upgrade_takes_every_name_homebrew_knows_a_package_by() {
    for (name, wanted) in [
        ("docker-desktop", "docker"),
        ("node", "nodejs"),
        ("python", "python@3.13"),
    ] {
        let sys = renamed_mac();
        assert_eq!(upgrades(&sys, &[name], &[]).1, [wanted], "{name}");
    }
}

fn alias_mac() -> FakeSystem {
    let sys = mac(
        "formulae = [\"python3\", \"me/tap/moved\"]\n",
        &[
            behind(dependency(formula(
                "python@3.13",
                json!({"aliases": ["python", "python3"]}),
            ))),
            behind(dependency(formula("xz", json!({})))),
            behind(dependency(formula("moved", json!({})))),
        ],
        &[],
    );
    sys.set_output(
        MOVED_CALL,
        0,
        json!({"formulae": [{"name": "moved", "full_name": "moved"}], "casks": []}).to_string(),
    );
    sys.set_output("brew update --quiet", 0, "");
    sys
}

#[test]
fn a_formula_listed_by_an_alias_is_no_dependency_as_well() {
    let every = ["me/tap/moved", "python3", "xz"];
    assert_eq!(upgrades(&alias_mac(), &[], &[]).1, every);
    for name in ["python3", "python", "python@3.13", "homebrew/core/python3"] {
        let upgraded = upgrades(&alias_mac(), &[], &[name]).1;
        assert_eq!(upgraded, ["me/tap/moved", "xz"], "--except {name}");
        let upgraded = upgrades(&alias_mac(), &[name], &[]).1;
        assert_eq!(upgraded, ["python3"], "{name}");
    }
    let upgraded = upgrades(&alias_mac(), &[], &["me/tap/moved"]).1;
    assert_eq!(upgraded, ["python3", "xz"]);
}

fn needing_mac() -> FakeSystem {
    let sys = mac(
        "formulae = [\"python3\", \"me/tap/moved\", \"nodejs\"]\n",
        &[
            behind(formula("python@3.13", json!({"aliases": ["python3"]}))),
            behind(formula("moved", json!({}))),
            behind(formula("node", json!({"aliases": ["nodejs"]}))),
        ],
        &[],
    );
    sys.set_output(
        MOVED_CALL,
        0,
        json!({"formulae": [{"name": "moved", "full_name": "moved"}], "casks": []}).to_string(),
    );
    sys.set_output("brew update --quiet", 0, "");
    for chosen in ["me/tap/moved nodejs", "nodejs python3"] {
        let call = format!("brew deps --for-each {chosen}");
        sys.set_output(&call, 0, "node: moved python@3.13 xz\n");
        let current = format!("brew deps --installed --for-each {chosen}");
        sys.set_output(&current, 0, "node: xz\n");
    }
    sys
}

#[test]
fn needed_under_another_name_scenario() {
    if !child() {
        return;
    }
    for name in ["python3", "python@3.13", "me/tap/moved"] {
        println!("--except {name}");
        upgrades(&needing_mac(), &[], &[name]);
    }
}

#[test]
fn a_needed_formula_is_named_when_the_repo_lists_it_by_another_name() {
    let out = printed!("needed_under_another_name_scenario");
    for (needed, times) in [("python3", 2), ("moved", 1)] {
        let line = format!(
            "{needed} is left out, but node needs it, so Homebrew can still upgrade {needed} along with node; --except {needed},node leaves both"
        );
        assert_eq!(out.matches(&line).count(), times, "{line}\n{out}");
    }
    for (except, left) in [
        (["python3", "node"], "me/tap/moved"),
        (["moved", "node"], "python3"),
    ] {
        assert_eq!(upgrades(&needing_mac(), &[], &except).1, [left]);
    }
}

#[test]
fn a_default_tap_in_front_of_a_name_says_which_kind_is_meant() {
    for (name, spared) in [
        ("homebrew/cask/docker", "docker"),
        ("Homebrew/Cask/Docker-Desktop", "docker"),
        ("cask/homebrew/cask/docker-desktop", "docker"),
        ("homebrew/core/node", "nodejs"),
        ("homebrew/core/python", "python@3.13"),
    ] {
        let all = ["docker", "nodejs", "python@3.13"];
        let want: Vec<&str> = all.into_iter().filter(|n| *n != spared).collect();
        let upgraded = upgrades(&renamed_mac(), &[], &[name]).1;
        assert_eq!(upgraded, want, "--except {name}");
        assert_eq!(upgrades(&renamed_mac(), &[name], &[]).1, [spared], "{name}");
    }
}

#[test]
fn a_name_of_another_kind_or_tap_stops_the_upgrade() {
    for name in [
        "formula/docker",
        "cask/node",
        "other/tap/node",
        "homebrew/core/docker",
        "homebrew/cask/node",
        "cask/homebrew/core/node",
        "npm/node",
    ] {
        let stopped = (2, Vec::<String>::new());
        assert_eq!(upgrades(&renamed_mac(), &[], &[name]), stopped, "{name}");
        assert_eq!(upgrades(&renamed_mac(), &[name], &[]), stopped, "{name}");
    }
    assert_eq!(
        upgrades(&renamed_mac(), &["docker"], &["formula/docker"]),
        (2, vec![])
    );
}

#[test]
fn mas_names_the_app_store_and_the_tool() {
    let store_mac = || {
        let sys = mac(
            "formulae = [\"mas\"]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n",
            &[behind(formula("mas", json!({})))],
            &[],
        );
        sys.set_output("brew update --quiet", 0, "");
        sys.set_output("mas list", 0, "497799835  Xcode  (16.0)\n");
        sys.set_output(
            "mas outdated --json",
            0,
            r#"{"adamID":497799835,"name":"Xcode","version":"16.0","newVersion":"17.0"}"#,
        );
        sys
    };
    let run = |names: &[&str], except: &[&str]| -> (Vec<String>, usize) {
        let sys = store_mac();
        let (ctx, mut state) = load(&sys);
        let owned = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let options = UpgradeOptions::default().yes(true);
        let done =
            commands::upgrade_report(&ctx, &mut state, &owned(names), &owned(except), options)
                .unwrap();
        let brew = sys.calls().into_iter();
        (
            brew.filter(|c| c.starts_with("brew upgrade -")).collect(),
            done.password,
        )
    };
    let tool = "brew upgrade --formula mas".to_string();
    assert_eq!(run(&["mas"], &[]), (vec![tool.clone()], 1));
    assert_eq!(run(&["formula/mas"], &[]), (vec![tool.clone()], 0));
    assert_eq!(run(&[], &["mas"]), (vec![], 0));
    assert_eq!(run(&[], &["formula/mas"]), (vec![], 1));
    assert_eq!(run(&[], &[]), (vec![tool], 1));
}

#[test]
fn rustup_names_the_toolchains_and_the_formula() {
    const NIGHTLY: &str = "nightly-aarch64-apple-darwin";
    let run = |formulae: &[Value], names: &[&str], except: &[&str]| -> (Vec<String>, bool) {
        let sys = mac("formulae = [\"rustup\"]\n", formulae, &[]);
        sys.set_output("brew update --quiet", 0, "");
        sys.set_output("rustup --version", 0, "rustup 1.29.0 (2026-09-01)\n");
        sys.set_output("rustup toolchain list", 0, format!("{NIGHTLY}\n"));
        sys.set_output(
            "rustup check",
            100,
            format!("{NIGHTLY} - update available: 1.90.0-nightly (aaaaaaaaa 2026-01-01) -> 1.91.0-nightly (bbbbbbbbb 2026-02-01)\n"),
        );
        let (_, upgraded) = upgrades(&sys, names, except);
        let update = format!("rustup update --no-self-update {NIGHTLY}");
        (upgraded, sys.called(&update))
    };
    let tool = [behind(formula("rustup", json!({})))];
    let rustup = vec!["rustup".to_string()];
    assert_eq!(run(&tool, &["rustup"], &[]), (rustup.clone(), true));
    let formula = &["formula/rustup"];
    assert_eq!(run(&tool, formula, &[]), (rustup.clone(), false));
    assert_eq!(run(&tool, &[], &["rustup"]), (vec![], false));
    assert_eq!(run(&tool, &[], formula), (vec![], true));
    assert_eq!(run(&tool, &[], &[]), (rustup, true));
    assert_eq!(run(&[], &[], &["rustup"]), (vec![], false));
}

fn own_name_mac() -> FakeSystem {
    let sys = mac(
        "formulae = [\"mas\", \"rustup\"]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n",
        &[
            behind(formula("mas", json!({}))),
            behind(formula("rustup", json!({}))),
        ],
        &[],
    );
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("mas list", 0, "497799835  Xcode  (16.0)\n");
    sys.set_output(
        "mas outdated --json",
        0,
        r#"{"adamID":497799835,"name":"Xcode","version":"16.0","newVersion":"17.0"}"#,
    );
    sys.set_output("rustup --version", 0, "rustup 1.29.0 (2026-09-01)\n");
    sys.set_output(
        "rustup toolchain list",
        0,
        "stable-aarch64-apple-darwin\nnightly-aarch64-apple-darwin\n",
    );
    sys.set_output(
        "rustup check",
        100,
        "stable-aarch64-apple-darwin - update available: 1.90.0 (aaaaaaaaa 2026-01-01) -> 1.91.0 (bbbbbbbbb 2026-02-01)\nnightly-aarch64-apple-darwin - update available: 1.92.0-nightly (aaaaaaaaa 2026-01-01) -> 1.93.0-nightly (bbbbbbbbb 2026-02-01)\n",
    );
    sys
}

#[test]
fn own_name_scenario() {
    if !child() {
        return;
    }
    for filter in ["rustup", "mas", "formula/rustup"] {
        let sys = own_name_mac();
        let (ctx, mut state) = load(&sys);
        commands::outdated(&ctx, &mut state, None, Some(filter), false).unwrap();
        heimr::ui::flush_hints();
    }
}

fn upgrades_under(names: &str) -> usize {
    let sys = own_name_mac();
    let (ctx, mut state) = load(&sys);
    let names: Vec<String> = names.split(' ').map(String::from).collect();
    let options = UpgradeOptions::default().yes(true);
    let done = commands::upgrade_report(&ctx, &mut state, &names, &[], options).unwrap();
    let updated = |call: &String| {
        ["brew upgrade ", "rustup update "]
            .iter()
            .filter_map(|start| call.strip_prefix(start))
            .flat_map(|rest| rest.split(' '))
            .filter(|word| !word.starts_with('-'))
            .count()
    };
    sys.calls().iter().map(updated).sum::<usize>() + done.password
}

#[test]
fn the_upgrade_hint_under_a_filter_updates_all_it_lists() {
    let out = printed!("own_name_scenario");
    let hints: Vec<(&str, &str)> = out
        .lines()
        .filter_map(|l| l.trim().strip_prefix("(\"heimr upgrade "))
        .filter_map(|l| l.split_once("\" updates the "))
        .collect();
    assert_eq!(hints.len(), 3, "{out}");
    for ((names, listed), count) in hints.into_iter().zip([3, 2, 1]) {
        let said = match count {
            1 => "one listed)".to_string(),
            _ => format!("{count} listed)"),
        };
        assert_eq!(listed, said, "{out}");
        assert_eq!(upgrades_under(names), count, "{names}");
    }
}

#[test]
fn an_installed_formula_comes_before_a_cask_that_once_had_its_name() {
    let sys = mac(
        "formulae = [\"docker\"]\ncasks = [\"docker-desktop\"]\n",
        &[behind(formula("docker", json!({})))],
        &[behind(cask("docker-desktop", &["docker"]))],
    );
    sys.set_output("brew update --quiet", 0, "");
    assert_eq!(upgrades(&sys, &[], &["docker"]).1, ["docker-desktop"]);
}

#[test]
fn ignore_keeps_a_dependency_listed_under_another_name() {
    let sys = mac(
        "ignore = [\"python\"]\n",
        &[behind(dependency(formula(
            "python@3.13",
            json!({"aliases": ["python"]}),
        )))],
        &[],
    );
    sys.set_output("brew update --quiet", 0, "");
    assert_eq!(upgrades(&sys, &[], &[]), (0, vec![]));
}

fn missing_mac() -> FakeSystem {
    let sys = mac(
        "formulae = [\"node\", \"jq\"]\ncasks = [\"firefox\"]\n",
        &[behind(formula("node", json!({})))],
        &[],
    );
    sys.set_output("brew update --quiet", 0, "");
    sys
}

#[test]
fn listed_but_missing_scenario() {
    if !child() {
        return;
    }
    let stopped = (2, Vec::<String>::new());
    for names in [&["jq"][..], &["cask/firefox"], &["cask"], &["jq", "node"]] {
        assert_eq!(upgrades(&missing_mac(), names, &[]), stopped, "{names:?}");
    }
    let (_, upgraded) = upgrades(&missing_mac(), &["formula"], &["jq"]);
    assert_eq!(upgraded, ["node"]);
}

#[test]
fn a_listed_package_that_is_missing_is_not_called_current() {
    let out = printed!("listed_but_missing_scenario");
    for (line, times) in [
        ("jq is not installed on this Mac", 2),
        ("cask/firefox is not installed on this Mac", 1),
        ("cask is not installed on this Mac", 1),
        ("heimr apply packages formula/jq", 2),
        ("heimr apply packages cask/firefox", 2),
    ] {
        let found = out.lines().filter(|l| l.trim_end().ends_with(line));
        assert_eq!(found.count(), times, "{line}\n{out}");
    }
    assert!(!out.contains("Nothing to upgrade"), "{out}");
}

#[test]
fn an_unknown_name_stops_the_upgrade_and_a_current_one_does_not() {
    let sys = renamed_mac();
    assert_eq!(upgrades(&sys, &["node", "ndoe"], &[]), (2, vec![]));
    let sys = mac(
        "",
        &[dependency(formula(
            "openssl@3",
            json!({"aliases": ["openssl"]}),
        ))],
        &[],
    );
    sys.set_output("brew update --quiet", 0, "");
    assert_eq!(upgrades(&sys, &["openssl"], &[]), (0, vec![]));
    assert_eq!(upgrades(&sys, &["openssl@3"], &[]), (0, vec![]));
}

#[test]
fn names_that_change_nothing_scenario() {
    if !child() {
        return;
    }
    let mut pinned = behind(dependency(formula("icu4c", json!({}))));
    pinned["pinned"] = json!(true);
    let current = dependency(formula("openssl@3", json!({})));
    let ignored = behind(formula("wget", json!({})));
    let brew = [pinned, current, ignored];
    let sys = mac("ignore = [\"wget\"]\nnpm = [\"cowsay\"]\n", &brew, &[]);
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"cowsay":{"version":"1.0.0","resolved":"file:../cowsay"}}}"#,
    );
    for name in ["openssl@3", "wget", "icu4c", "cowsay"] {
        assert_eq!(upgrades(&sys, &[name], &[]), (0, vec![]), "{name}");
    }
    for name in ["openssl@3", "wget", "icu4c"] {
        assert_eq!(upgrades(&sys, &[], &[name]), (0, vec![]), "{name}");
    }
    assert_eq!(upgrades(&renamed_mac(), &["other/tap/node"], &[]).0, 2);
    assert_eq!(upgrades(&renamed_mac(), &[], &["formula/docker"]).0, 2);
    let off = text(&sys).replace("[manage]\n", "[manage]\npackages = false\n");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    assert_eq!(upgrades(&sys, &["icu4c"], &[]), (2, vec![]));
}

#[test]
fn a_name_the_base_ignores_scenario() {
    if !child() {
        return;
    }
    let sys = mac("", &[behind(formula("wget", json!({})))], &[]);
    copy_base(&sys, "[packages]\nignore = [\"wget\"]\n");
    sys.set_output("brew update --quiet", 0, "");
    assert_eq!(upgrades(&sys, &["wget"], &[]), (0, vec![]));
    assert_eq!(upgrades(&sys, &[], &["wget"]), (0, vec![]));
    let own = format!("{}ignore = [\"-wget\"]\n", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), own.as_bytes());
    let (ctx, _) = load(&sys);
    assert!(ctx.desired.ignore.is_empty());
}

#[test]
fn an_ignore_list_in_the_base_is_named_as_such() {
    let out = printed!("a_name_the_base_ignores_scenario");
    for line in [
        "wget is on the ignore list in base.toml, so heimr upgrade leaves it unchanged; the same entry with a - in front",
        "wget is on the ignore list in base.toml, so --except changes nothing",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
}

#[test]
fn a_name_that_changes_nothing_is_told_why() {
    let out = printed!("names_that_change_nothing_scenario");
    for line in [
        "openssl@3 has nothing newer",
        "openssl@3 has nothing newer, so --except changes nothing",
        "wget is on the ignore list in heimr.toml, so heimr upgrade leaves it unchanged",
        "wget is on the ignore list in heimr.toml, so --except changes nothing",
        "icu4c is pinned with brew pin, so heimr upgrade leaves it unchanged",
        "icu4c is pinned with brew pin, so --except changes nothing",
        "heimr upgrade leaves cowsay unchanged: npm installed it from a folder, a file or Git",
        "No package on this Mac is named \"other/tap/node\"",
        "this Mac has formula/nodejs",
        "--except formula/docker names no package on this Mac",
        "this Mac has cask/docker",
        "heimr upgrade does not update icu4c here",
    ] {
        assert!(out.lines().any(|l| l.contains(line)), "{line}\n{out}");
    }
    assert!(!out.contains("Nothing matches"), "{out}");
    assert!(!out.contains("wget has nothing newer"), "{out}");
    assert!(!out.contains("icu4c has nothing newer"), "{out}");
}

const MARK: &str = "brew tab --installed-on-request --formula";

fn along_mac(listed: &str) -> FakeSystem {
    let sys = mac(
        &format!("formulae = [{listed}]\n"),
        &[
            dependency(formula("node", json!({"aliases": ["nodejs"]}))),
            dependency(formula("c-ares", json!({}))),
            formula("wget", json!({})),
        ],
        &[],
    );
    sys.set_output(&format!("{MARK} node"), 0, "");
    sys
}

#[test]
fn a_listed_formula_that_came_as_a_dependency_is_marked_as_wanted() {
    let marks = |sys: &FakeSystem| -> Vec<String> {
        let calls = sys.calls();
        calls.into_iter().filter(|c| c.starts_with(MARK)).collect()
    };
    let apply = |sys: &FakeSystem, area: Option<&str>, yes: bool| {
        let (ctx, mut state) = load(sys);
        let options = ApplyOptions::default().yes(yes).all(yes);
        commands::apply(&ctx, &mut state, area, None, options).unwrap()
    };
    let sys = along_mac("\"nodejs\", \"wget\"");
    assert_eq!(apply(&sys, None, false), 0);
    assert_eq!(marks(&sys), [format!("{MARK} node")]);

    let sys = along_mac("\"nodejs\", \"wget\"");
    apply(&sys, Some("dock"), true);
    assert!(marks(&sys).is_empty());

    let sys = along_mac("\"nodejs\", \"jq\"");
    assert_eq!(apply(&sys, None, false), 2);
    assert!(marks(&sys).is_empty(), "nothing changes without --yes");
    apply(&sys, None, true);
    assert_eq!(marks(&sys), [format!("{MARK} node")]);

    let sys = along_mac("\"wget\"");
    let (ctx, mut state) = load(&sys);
    let options = AddOptions::default().kind(Some("formula"));
    heimr::search::add(&ctx, &mut state, "node", options, "shared").unwrap();
    assert_eq!(marks(&sys), [format!("{MARK} node")]);
}

#[test]
fn packages_switched_off_leave_the_marks_of_homebrew_alone() {
    let sys = along_mac("\"nodejs\"");
    let off = text(&sys).replace("[manage]\n", "[manage]\npackages = false\n");
    assert!(off.contains("packages = false"), "{off}");
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true).all(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let marked = sys.calls().iter().any(|c| c.starts_with(MARK));
    assert!(!marked, "{:?}", sys.calls());
}

fn elsewhere_mac(packages: &str, remote: &str) -> FakeSystem {
    let sys = mac(packages, &[formula("me/tap/terra", json!({}))], &[]);
    let dir = "/opt/homebrew/Library/Taps/me/homebrew-tap";
    sys.add_file(Path::new(&format!("{dir}/Formula/terra.rb")), b"");
    sys.set_output("brew --repository", 0, "/opt/homebrew\n");
    sys.set_output(
        &format!("git -C {dir} remote get-url origin"),
        0,
        format!("{remote}\n"),
    );
    sys
}

fn capture_all(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    let options = commands::CaptureOptions::default().yes(true);
    commands::capture_to(&ctx, &mut state, Some("packages"), None, options).unwrap();
}

#[test]
fn a_tap_that_is_not_on_github_keeps_its_address() {
    let want = "taps = [{ name = \"me/tap\", url = \"https://git.example/me/tap.git\" }]";
    let sys = elsewhere_mac("", "https://kim:secret@git.example/me/tap.git");
    capture_all(&sys);
    assert!(text(&sys).contains(want), "{}", text(&sys));
    assert!(text(&sys).contains("me/tap/terra"), "{}", text(&sys));

    let sys = elsewhere_mac("", "https://git.example/me/tap.git");
    let (ctx, mut state) = load(&sys);
    let options = AddOptions::default().kind(Some("tap"));
    heimr::search::add(&ctx, &mut state, "me/tap", options, "shared").unwrap();
    assert!(text(&sys).contains(want), "{}", text(&sys));

    let sys = elsewhere_mac("", "https://github.com/me/homebrew-tap");
    capture_all(&sys);
    assert!(!text(&sys).contains("taps ="), "{}", text(&sys));

    let listed = "taps = [\"Me/Tap\"]\n";
    let sys = elsewhere_mac(listed, "https://git.example/me/tap.git");
    capture_all(&sys);
    assert_eq!(text(&sys).matches("taps =").count(), 1, "{}", text(&sys));
    assert!(!text(&sys).contains("git.example"), "{}", text(&sys));
}

#[test]
fn a_token_in_the_address_of_a_tap_keeps_the_tap_and_its_packages_on_this_mac() {
    let address = "https://git.example/npm_abcdefghijklmnopqrstuvwxyz0123456789/tap.git";
    let sys = elsewhere_mac("", address);
    let before = text(&sys);
    for name in ["me/tap", "me/tap/terra"] {
        let (ctx, mut state) = load(&sys);
        let kind = Some(if name == "me/tap" { "tap" } else { "formula" });
        let options = AddOptions::default().kind(kind);
        let error = heimr::search::add(&ctx, &mut state, name, options, "shared").unwrap_err();
        let error = format!("{error:#}");
        let why =
            "the address of the tap me/tap on this Mac holds what looks like an npm token, so it remains on this Mac";
        assert!(error.contains(why), "{error}");
        assert!(!error.contains("npm_"), "{error}");
        assert_eq!(text(&sys), before, "{name}");
    }
    capture_all(&sys);
    assert!(!text(&sys).contains("me/tap"), "{}", text(&sys));

    let sys = elsewhere_mac("taps = [\"me/tap\"]\n", address);
    capture_all(&sys);
    assert!(text(&sys).contains("\"me/tap/terra\""), "{}", text(&sys));
}

#[test]
fn a_tap_over_ssh_keeps_its_address_on_github_too() {
    for url in [
        "git@github.com:me/homebrew-tap.git",
        "ssh://git@github.com/me/homebrew-tap.git",
        "https://notgithub.com/me/homebrew-tap",
    ] {
        let sys = elsewhere_mac("", url);
        let (ctx, mut state) = load(&sys);
        let options = AddOptions::default().kind(Some("tap"));
        heimr::search::add(&ctx, &mut state, "me/tap", options, "shared").unwrap();
        let want = format!("taps = [{{ name = \"me/tap\", url = \"{url}\" }}]");
        assert!(text(&sys).contains(&want), "{}", text(&sys));
    }
}

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

fn index_mac(packages: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let payload = json!({
        "formulae": {"dash-shell": {}, "ripgrep": {}, "wget": {}},
        "casks": {"handbrake-app": {}},
        "formula_aliases": {"rg": "ripgrep"},
        "formula_renames": {"dash": "dash-shell"},
        "cask_renames": {"handbrake": "handbrake-app"}
    });
    let index = json!({"payload": payload.to_string(), "signatures": []});
    sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
    let config =
        format!("[machine.TestMac]\n\n[packages]\n{packages}\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_plist(
        "defaults export dev.t -",
        &plist::Value::Dictionary(plist::Dictionary::new()),
    );
    sys.set_output("defaults write dev.t k -int 1", 0, "");
    sys.set_output("brew --version", 0, "Homebrew 7.0.21\n");
    let missing = json!({"formulae": [], "casks": []}).to_string();
    let formulae = [
        formula("dash-shell", json!({"oldnames": ["dash"]})),
        formula("ripgrep", json!({"aliases": ["rg"]})),
        formula("wget", json!({})),
    ];
    let casks = [cask("handbrake-app", &["handbrake"])];
    let there = json!({"formulae": formulae, "casks": casks}).to_string();
    sys.set_output(INFO_CALL, 0, missing);
    sys.set_output(BUNDLE, 0, "");
    sys.set_output_after(BUNDLE, INFO_CALL, 0, there);
    sys.set_output("brew tap", 0, "");
    sys
}

const OTHER_NAMES: &str = "formulae = [\"dash\", \"rg\", \"wget\"]\ncasks = [\"handbrake\"]\n";

#[test]
fn a_package_homebrew_renamed_stops_neither_settings_nor_other_packages() {
    let options = || ApplyOptions::default().yes(true).all(true);
    let sys = index_mac(OTHER_NAMES);
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(&ctx, &mut state, Some("defaults"), None, options()).unwrap();
    assert_eq!(code, 0);
    assert!(sys.called("defaults write dev.t k"), "{:?}", sys.calls());

    let (ctx, mut state) = load(&sys);
    let code = commands::apply(&ctx, &mut state, Some("packages"), None, options()).unwrap();
    let brewfile = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    for line in [
        "brew \"dash\"",
        "brew \"rg\"",
        "brew \"wget\"",
        "cask \"handbrake\"",
    ] {
        has_line(&brewfile, line);
    }
    assert_eq!(code, 0);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    for name in [
        "formula/dash",
        "formula/rg",
        "formula/wget",
        "cask/handbrake",
    ] {
        let key = format!("packages/{name}");
        assert_eq!(row_status(&rows, &key), Status::InSync, "{key}");
    }
}

#[test]
fn a_name_homebrew_does_not_know_still_stops() {
    let sys = index_mac("formulae = [\"dahs\"]\ncasks = [\"handbrak\"]\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert_eq!(
        problems,
        [
            "shared: formula dahs is not in the Homebrew index",
            "shared: cask handbrak is not in the Homebrew index"
        ]
    );
}

#[test]
fn check_other_names_scenario() {
    if child() {
        let sys = index_mac(OTHER_NAMES);
        let (ctx, _) = load(&sys);
        println!("check {}", commands::check(&ctx, false).unwrap());
    }
}

#[test]
fn check_names_a_renamed_package_without_failing() {
    let out = printed!("check_other_names_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "shared: Homebrew renamed formula dash to dash-shell; list it under that name",
        "shared: formula rg is another name for ripgrep; list it under that name",
        "shared: Homebrew renamed cask handbrake to handbrake-app; list it under that name",
        "check 0",
    ] {
        assert!(flat.contains(said), "{said}: {out}");
    }
    assert!(!flat.contains("wget"), "{out}");
}

#[test]
fn check_both_names_scenario() {
    if child() {
        let both = "formulae = [\"dash\", \"dash-shell\", \"rg\"]\ncasks = [\"handbrake-app\"]\n";
        let own =
            "\n[machine.TestMac.packages]\nformulae = [\"ripgrep\"]\ncasks = [\"handbrake\"]\n";
        let sys = index_mac(both);
        let config = format!("{}{own}", text(&sys));
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        let (ctx, _) = load(&sys);
        println!("check {}", commands::check(&ctx, false).unwrap());
    }
}

#[test]
fn check_says_when_the_old_name_of_a_package_can_go() {
    let out = printed!("check_both_names_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "shared: Homebrew renamed formula dash to dash-shell, which is listed too; take dash out",
        "shared: formula rg is another name for ripgrep; list it under that name",
        "machine:TestMac: Homebrew renamed cask handbrake to handbrake-app, which is listed too; take handbrake out",
        "check 0",
    ] {
        assert!(flat.contains(said), "{said}: {out}");
    }
}

fn renamed_cask_mac(listed: &[&str], artifacts: Value, app: &str) -> FakeSystem {
    let sys = index_mac(&format!("casks = {}\n", json!(listed)));
    let payload = json!({
        "formulae": {},
        "casks": {
            "handbrake-app": {"names": ["HandBrake"], "version": "1.0", "raw_artifacts": artifacts},
            "rival": {"version": "1.0", "conflicts_with_args": {":cask": ["handbrake-app"]}}
        },
        "formula_aliases": {},
        "formula_renames": {},
        "cask_renames": {"handbrake": "handbrake-app"}
    });
    let index = json!({"payload": payload.to_string(), "signatures": []});
    sys.add_file(Path::new(INDEX), index.to_string().as_bytes());
    if !app.is_empty() {
        sys.add_dir(Path::new(app));
        sys.set_output(&format!("test -w {app}"), 0, "");
    }
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    sys
}

fn package_ids(sys: &FakeSystem) -> Vec<(String, bool)> {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let by_hand = |mac: &Option<Val>| matches!(mac, Some(Val::Manual(_)));
    rows.iter()
        .map(|r| (r.entry.id.to_string(), by_hand(&r.entry.mac)))
        .collect()
}

#[test]
fn an_app_put_there_by_hand_belongs_to_the_cask_listed_under_its_old_name() {
    for (artifacts, app) in [
        (
            json!([[":app", ["HandBrake.app"]]]),
            "/Applications/HandBrake.app",
        ),
        (
            json!([[":uninstall", {":delete": "/Applications/HandBrake"}], [":pkg", ["x.pkg"]]]),
            "/Applications/HandBrake/Tool.app",
        ),
    ] {
        let sys = renamed_cask_mac(&["handbrake"], artifacts, app);
        assert_eq!(
            package_ids(&sys),
            [("cask/handbrake".to_string(), true)],
            "{app}"
        );
    }
}

#[test]
fn renamed_takeover_scenario() {
    if child() {
        let artifacts = json!([[":app", ["HandBrake.app"]]]);
        let sys = renamed_cask_mac(&["handbrake"], artifacts, "/Applications/HandBrake.app");
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().yes(true).all(true);
        let code = commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
        println!("apply {code} bundle {}", sys.called(BUNDLE));
    }
}

#[test]
fn homebrew_takes_over_an_app_for_a_cask_listed_under_its_old_name() {
    let out = printed!("renamed_takeover_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("apply 0 bundle true"), "{out}");
    assert!(
        flat.contains("took over /Applications/HandBrake.app"),
        "{out}"
    );
    assert!(!flat.contains("belongs to another"), "{out}");
}

#[test]
fn renamed_installer_scenario() {
    if child() {
        let sys = renamed_cask_mac(&["handbrake"], json!([[":pkg", ["x.pkg"]]]), "");
        let (mut ctx, mut state) = load(&sys);
        ctx.no_root = true;
        let options = ApplyOptions::default().yes(true).all(true);
        let code = commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
        println!("apply {code} bundle {}", sys.called(BUNDLE));
    }
}

#[test]
fn a_cask_with_an_installer_waits_for_a_terminal_under_its_old_name_too() {
    let out = printed!("renamed_installer_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("handbrake: its installer needs administrator rights"),
        "{out}"
    );
    assert!(flat.contains("bundle false"), "{out}");
}

#[test]
fn casks_that_exclude_each_other_are_found_under_an_old_name() {
    let listed = ["rival", "handbrake"];
    let sys = renamed_cask_mac(&listed, json!([[":app", ["HandBrake.app"]]]), "");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("casks handbrake and rival exclude each other"),
        "{problems:?}"
    );
}

#[test]
fn a_cask_of_another_tap_is_not_taken_for_one_homebrew_renamed() {
    let sys = renamed_cask_mac(&["handbrake"], json!([[":app", ["HandBrake.app"]]]), "");
    let index = heimr::search::load_index(&sys).unwrap().unwrap();
    let name = |listed: &str| index.listed_cask(listed).map(|p| p.name.clone());
    for listed in ["handbrake", "handbrake-app", "homebrew/cask/handbrake"] {
        assert_eq!(name(listed).as_deref(), Some("handbrake-app"), "{listed}");
    }
    assert_eq!(name("me/tap/handbrake"), None);
}

#[test]
fn a_cask_an_installed_one_excludes_is_not_taken_over_under_its_old_name() {
    let app = "/Applications/HandBrake.app";
    let sys = renamed_cask_mac(&["handbrake"], json!([[":app", ["HandBrake.app"]]]), app);
    let there = json!({"formulae": [], "casks": [cask("rival", &[])]});
    sys.set_output(INFO_CALL, 0, there.to_string());
    let ids = package_ids(&sys);
    assert!(
        ids.contains(&("cask/handbrake".to_string(), false)),
        "{ids:?}"
    );
}

#[test]
fn the_version_homebrew_offers_is_known_under_an_old_name() {
    let app = "/Applications/HandBrake.app";
    let sys = renamed_cask_mac(&["handbrake"], json!([[":app", ["HandBrake.app"]]]), app);
    let mut info = plist::Dictionary::new();
    info.insert("CFBundleShortVersionString".into(), "0.9".into());
    let mut bytes = Vec::new();
    let info = plist::Value::Dictionary(info);
    info.to_writer_xml(&mut bytes).unwrap();
    sys.add_file(Path::new(&format!("{app}/Contents/Info.plist")), &bytes);
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let versions = rows[0].entry.versions.as_ref().unwrap();
    assert_eq!(versions.installed, "0.9");
    assert_eq!(versions.available, "1.0");
    assert!(versions.outdated);
}

const BOTH_NAMES: [[&str; 2]; 2] = [
    ["handbrake", "handbrake-app"],
    ["handbrake-app", "handbrake"],
];

#[test]
fn both_names_scenario() {
    if child() {
        for listed in BOTH_NAMES {
            for only in [None, Some(format!("cask/{}", listed[1]))] {
                let apps = json!([[":app", ["HandBrake.app"]], [":app", ["Queue.app"]]]);
                let sys = renamed_cask_mac(&listed, apps, "/Applications/HandBrake.app");
                sys.add_dir(Path::new("/Applications/Queue.app"));
                sys.set_output("test -w /Applications/Queue.app", 0, "");
                let (ctx, mut state) = load(&sys);
                let options = ApplyOptions::default().yes(true).all(true);
                let only = only.as_deref();
                let code =
                    commands::apply(&ctx, &mut state, Some("packages"), only, options).unwrap();
                println!("apply {code} bundle {}", sys.called(BUNDLE));
            }
        }
    }
}

#[test]
fn homebrew_takes_over_an_app_for_a_cask_listed_under_both_names() {
    let out = printed!("both_names_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches("apply 0 bundle true").count(), 4, "{out}");
    assert!(!flat.contains("belongs to another"), "{out}");
    for app in ["HandBrake", "Queue"] {
        let said = format!("took over /Applications/{app}.app");
        assert_eq!(flat.matches(&said).count(), 4, "{app}: {out}");
    }
}

#[test]
fn both_names_of_a_cask_say_the_same_about_an_app_in_another_folder() {
    let home = "/Users/test/Applications";
    for listed in BOTH_NAMES {
        let apps = json!([[":app", ["HandBrake.app"]], [":app", ["Queue.app"]]]);
        let sys = renamed_cask_mac(&listed, apps, &format!("{home}/HandBrake.app"));
        sys.add_dir(Path::new(&format!("{home}/Tools/Queue.app")));
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
        assert_eq!(rows.len(), 2);
        let folder = Some(Val::Manual(Some("~/Applications".into())));
        for row in &rows {
            assert_eq!(row.entry.mac, folder, "{}", row.entry.id);
        }
        assert!(rows[0].entry.note.is_some());
        assert_eq!(rows[0].entry.note, rows[1].entry.note);
    }
}

#[test]
fn replace_both_names_scenario() {
    if child() {
        for listed in BOTH_NAMES {
            let artifacts = json!([[":app", ["HandBrake.app"]]]);
            let sys = renamed_cask_mac(&listed, artifacts, "/Applications/HandBrake.app");
            let missing = json!({"formulae": [], "casks": []}).to_string();
            sys.set_output_after(BUNDLE, INFO_CALL, 0, missing);
            sys.set_output_sequence(BUNDLE, &[1, 0]);
            for name in listed {
                let cached = "/Users/test/Library/Caches/Homebrew/downloads/abc--handbrake.dmg";
                sys.add_file(Path::new(cached), b"dmg");
                let call = format!("brew --cache --cask {name}");
                sys.set_output(&call, 0, format!("{cached}\n"));
            }
            let (mut ctx, mut state) = load(&sys);
            ctx.replace = true;
            let options = ApplyOptions::default().yes(true).all(true);
            commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
            let calls = sys.calls();
            let moved = calls.iter().filter(|c| c.starts_with("rename /App"));
            println!("moves {}", moved.count());
        }
    }
}

#[test]
fn an_app_of_a_cask_listed_under_both_names_is_replaced_once() {
    let out = printed!("replace_both_names_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches("moves 1").count(), 2, "{out}");
    let counted = "Applied 0 of 2, 2 still differ.";
    assert_eq!(flat.matches(counted).count(), 2, "{out}");
    assert!(!flat.contains("remains where it is"), "{out}");
}
