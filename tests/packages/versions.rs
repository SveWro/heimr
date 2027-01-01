use crate::support::{load, ONLY_PACKAGES};
use heimr::areas::packages::{behind, older, parse_brew_info, same_version, Installed};
use heimr::commands::StatusOptions;
use heimr::commands::UpgradeOptions;
use heimr::commands::{self, Row};
use heimr::fake::FakeSystem;
use heimr::model::{Entry, Status, Val, Versions};
use std::path::Path;

const INFO: &str = r#"{"formulae":[
  {"name":"node","full_name":"node","linked_keg":"25.6.1_1","installed":[{"version":"25.6.1_1","installed_on_request":true}],"versions":{"stable":"26.10.0"},"revision":1,"outdated":true,"pinned":false},
  {"name":"iperf3","full_name":"iperf3","linked_keg":null,"installed":[{"version":"3.20","installed_on_request":true},{"version":"3.21","installed_on_request":true}],"versions":{"stable":"3.21"},"revision":1,"outdated":true,"pinned":true},
  {"name":"jq","full_name":"jq","linked_keg":"1.8.1","installed":[{"version":"1.8.1","installed_on_request":true}],"versions":{"stable":"1.8.1"},"revision":0,"outdated":false,"pinned":false},
  {"name":"c-ares","full_name":"c-ares","linked_keg":"1.34.6","installed":[{"version":"1.34.6","installed_on_request":false}],"versions":{"stable":"1.34.8"},"revision":0,"outdated":true,"pinned":false}
],"casks":[
  {"token":"zed","full_token":"zed","installed":"1.19.2","version":"1.22.0","outdated":true,"auto_updates":true,"bundle_short_version":"1.20.1"},
  {"token":"secretive","full_token":"secretive","installed":"3.0.3","version":"4.0.0","outdated":true,"auto_updates":null,"bundle_short_version":"4.0.0"},
  {"token":"ahead","full_token":"ahead","installed":"4.9","version":"5.0","outdated":true,"auto_updates":null,"bundle_short_version":"5.1"},
  {"token":"tools","full_token":"tools","installed":"36.0.0","version":"37.0.1,abc","outdated":true,"auto_updates":null,"bundle_short_version":null},
  {"token":"blank","full_token":"blank","installed":"2.0","version":"2.1","outdated":true,"auto_updates":null,"bundle_short_version":"0.0"},
  {"token":"nova@12","full_token":"me/mac/nova@12","installed":"12.4","version":"12.4","outdated":false,"auto_updates":true,"bundle_short_version":"12.4"},
  {"token":"tool@beta","full_token":"me/mac/tool@beta","installed":"2.0","version":"2.0","outdated":false,"auto_updates":null,"bundle_short_version":null}
]}"#;

fn index_json() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {"node": {"desc": "JavaScript runtime"}, "iperf3": {"desc": "Bandwidth"}, "jq": {"desc": "JSON"}},
        "casks": {
            "zed": {"desc": "Editor", "names": ["Zed"], "version": "1.22.0", "auto_updates": true, "raw_artifacts": [[":app", ["Zed.app"]]]},
            "secretive": {"desc": "Keys", "names": ["Secretive"], "version": "4.0.0", "raw_artifacts": [[":app", ["Secretive.app"]]]},
            "nova": {"desc": "Editor", "names": ["Nova"], "version": "14.1", "auto_updates": true, "raw_artifacts": [[":app", ["Nova.app"]]]},
            "pinta": {"desc": "Image editor", "names": ["Pinta"], "version": "3.1.2,a1b2", "raw_artifacts": [[":app", ["Pinta.app"]]]},
            "nightly": {"desc": "Always new", "names": ["Nightly"], "version": "latest", "raw_artifacts": [[":app", ["Nightly.app"]]]},
            "tool": {"desc": "A tool", "names": ["Tool"], "version": "3.0", "raw_artifacts": [[":app", ["Tool.app"]]]}
        }
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

fn app(sys: &FakeSystem, path: &str, version: &str) {
    sys.add_dir(Path::new(path));
    let mut info = Vec::new();
    plist::Value::Dictionary({
        let mut d = plist::Dictionary::new();
        d.insert(
            "CFBundleShortVersionString".into(),
            plist::Value::String(version.into()),
        );
        d
    })
    .to_writer_xml(&mut info)
    .unwrap();
    sys.add_file(&Path::new(path).join("Contents/Info.plist"), &info);
}

fn config(extra: &str) -> String {
    format!(
        "{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[packages]\nformulae = [\"node\", \"iperf3\", \"jq\"]\ncasks = [\"zed\", \"secretive\", \"me/mac/nova@12\", \"me/mac/tool@beta\", \"pinta\", \"nightly\"]\n{extra}"
    )
}

fn mac(pinta: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config("").as_bytes());
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys.set_output("brew info --json=v2 --installed", 0, INFO);
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    app(&sys, "/Applications/Pinta.app", pinta);
    app(&sys, "/Applications/Nightly.app", "1.0");
    sys
}

fn versions(inst: &Installed, key: &str) -> Versions {
    let id = heimr::model::EntryId::parse(heimr::areas::AreaKind::Packages, key).unwrap();
    inst.versions
        .get(&id)
        .cloned()
        .unwrap_or_else(|| panic!("no versions for {key}"))
}

#[test]
fn versions_compare_by_their_numbers() {
    assert_eq!(older("1.2", "1.10"), Some(true));
    assert_eq!(older("2026.6", "2026.09.29"), Some(true));
    assert_eq!(older("3.6.4.86641", "3.8.1"), Some(true));
    assert_eq!(older("4.0.0", "4.0"), Some(false));
    assert_eq!(older("5.1", "5.0"), Some(false));
    assert_eq!(older("beta", "1.0"), None);
    assert_eq!(
        older("2.0 (1234)", "2.0.1"),
        Some(true),
        "a build number in parentheses is not part of the comparison"
    );
    assert_eq!(older("v2.0", "2.1"), Some(true));
    assert_eq!(older("1.2.3-beta1", "1.2.3"), Some(true));
    assert_eq!(older("1.2.3b1", "1.2.3"), Some(true));
    assert_eq!(older("3.0.0-rc.1", "3.0.0"), Some(true));
    assert_eq!(older("1.2.3", "1.2.3-beta1"), Some(false));
    assert_eq!(
        older("1.1.1w", "1.1.1"),
        Some(false),
        "a letter alone is a later release"
    );
    assert_eq!(older("2026-05-01", "2026-07-23"), Some(true));
    assert_eq!(older("8.37.2", "8.37.2-2"), Some(true));
    assert_eq!(older("2026.07", "2026.07-1"), Some(true));
    assert_eq!(older("1.2.0", "1.2.0_1"), Some(true));
    assert_eq!(older("5.2 Developer Edition", "5.2"), Some(false));
    assert_eq!(
        older("1.0-developer", "1.0"),
        Some(false),
        "only whole words mark a pre-release"
    );
    assert_eq!(older("2.61", "2.61-2057"), Some(true));
    assert_eq!(
        behind("2.61", Some("2057"), "2.61-2057"),
        Some(false),
        "Homebrew splits such a version across the short and the long bundle version"
    );
    assert_eq!(
        behind("17.2", Some("556"), "17.2,556,af9bb6c5"),
        Some(false)
    );
    assert_eq!(behind("17.2", Some("556"), "17.3,558,d611d30c"), Some(true));
    assert_eq!(behind("4.0.0", Some("0"), "4.0.1"), Some(true));
    assert_eq!(older("1.2.3 beta 4", "1.2.3"), Some(true));
    assert_eq!(older("2.0 Beta", "2.0"), Some(true));
    assert_eq!(older("3.1 RC2", "3.1"), Some(true));
    assert_eq!(older("5.0 Preview", "5.0"), Some(true));
    assert_eq!(older("1.2.3 beta 4", "1.2.3 beta 5"), Some(true));
    assert_eq!(
        older("2.0 1234", "2.0.1"),
        Some(true),
        "a bare number after a space is a build"
    );
    assert_eq!(
        behind("1.9.5", Some("2"), "2.0"),
        Some(true),
        "a build number counts only where it extends the short version"
    );
    assert_eq!(behind("0.9", Some("1"), "1.0.0"), Some(true));
    assert_eq!(behind("1.2", Some("1.3"), "1.3"), Some(true));
    assert_eq!(
        behind("16.113", Some("16.113.26092012"), "16.113.26092012"),
        Some(false)
    );
    assert_eq!(behind("8.37.2", Some("1"), "8.37.2-1"), Some(false));
    assert_eq!(behind("8.37.2", Some("1"), "8.37.2-2"), Some(true));
    assert_eq!(
        behind("2.4", Some("57"), "2.4.1"),
        Some(true),
        "a build number is no patch level"
    );
    assert_eq!(behind("1.0", Some("1"), "1.0.1"), Some(true));
    assert_eq!(behind("2.4", Some("2.4"), "2.4.1"), Some(true));
    assert_eq!(behind("2.4", Some("57"), "2.4-56"), Some(false));
    assert_eq!(older("1.2.99999999999999999999999", "1.3"), Some(true));
    assert!(same_version("4.0.0", "4.0"));
}

#[test]
fn homebrew_reports_what_is_installed_and_what_is_offered() {
    let mut inst = Installed::default();
    parse_brew_info(INFO.as_bytes(), &mut inst).unwrap();
    assert_eq!(
        versions(&inst, "formula/node"),
        Versions {
            installed: "25.6.1_1".into(),
            available: "26.10.0_1".into(),
            outdated: true,
            held: false,
            updates_itself: false,
            brew_pinned: false,
            needs: None,
            alias: None,
        }
    );
    let iperf = versions(&inst, "formula/iperf3");
    assert_eq!(
        iperf.newer().as_deref(),
        Some("pinned at 3.21, 3.21_1 available"),
        "{iperf:?}"
    );
    let zed = versions(&inst, "cask/zed");
    assert!(zed.updates_itself);
    assert_eq!(
        zed.newer().as_deref(),
        Some("1.20.1 installed, 1.22.0 available"),
        "the app is behind although it updates itself, so brew upgrade takes it"
    );
    assert_eq!(
        versions(&inst, "cask/secretive").newer(),
        None,
        "Homebrew's record is old, the app on disk already has the offered version"
    );
    assert_eq!(versions(&inst, "cask/ahead").newer(), None);
    assert_eq!(
        versions(&inst, "cask/tools").newer().as_deref(),
        Some("36.0.0 installed, 37.0.1 available")
    );
    assert_eq!(
        versions(&inst, "cask/blank").newer().as_deref(),
        Some("2.0 installed, 2.1 available"),
        "a placeholder bundle version shows nothing"
    );
    assert_eq!(versions(&inst, "formula/jq").newer(), None);
    assert_eq!(versions(&inst, "cask/me/mac/nova@12").newer(), None);
}

#[test]
fn status_rows_carry_versions_from_homebrew_the_app_and_the_pin() {
    let sys = mac("3.1.1");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let newer = |id: &str| {
        rows.iter()
            .find(|r| r.entry.id == id)
            .unwrap_or_else(|| {
                panic!(
                    "{id} missing: {:?}",
                    rows.iter().map(|r| &r.entry.id).collect::<Vec<_>>()
                )
            })
            .entry
            .versions
            .as_ref()
            .and_then(|v| v.newer())
    };
    assert_eq!(
        newer("cask/me/mac/nova@12").as_deref(),
        Some("pinned at 12.4, 14.1 available"),
        "a cask pinned in the repo is compared with the official one"
    );
    assert_eq!(
        newer("cask/pinta").as_deref(),
        Some("3.1.1 installed, 3.1.2 available"),
        "an app installed by hand is compared with the version Homebrew offers"
    );
    assert_eq!(
        newer("cask/me/mac/tool@beta"),
        None,
        "a cask from the repo's own tap named with @ is a pin only when the part after @ is its major version"
    );
    assert_eq!(
        newer("cask/nightly"),
        None,
        "latest has no number to compare"
    );
    assert_eq!(newer("formula/jq"), None);
    let pinta = rows.iter().find(|r| r.entry.id == "cask/pinta").unwrap();
    assert!(matches!(pinta.entry.mac, Some(Val::Manual(_))));
}

#[test]
fn an_app_installed_by_hand_that_is_ahead_is_not_outdated() {
    let sys = mac("3.2.0");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/pinta")).unwrap();
    let v = rows[0].entry.versions.clone().expect("versions");
    assert_eq!(v.installed, "3.2.0");
    assert_eq!(v.newer(), None, "{v:?}");
}

#[test]
fn a_placeholder_version_in_an_app_installed_by_hand_says_nothing() {
    let sys = mac("0.0");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/pinta")).unwrap();
    assert_eq!(rows[0].entry.versions, None);
}

fn row(id: &str, mac: Val, status: Status, installed: &str, held: bool) -> Row {
    Row {
        entry: Entry {
            id: heimr::model::EntryId::parse(heimr::areas::AreaKind::Packages, id).unwrap(),
            label: id.replace('/', " "),
            display: None,
            repo: Some(Val::Present),
            mac: Some(mac),
            needs_root: false,
            note: None,
            unreadable: None,
            versions: Some(Versions {
                installed: installed.into(),
                available: "9.0".into(),
                outdated: installed != "9.0",
                held,
                updates_itself: false,
                brew_pinned: held,
                needs: None,
                alias: None,
            }),
        },
        status,
    }
}

fn hand(id: &str, status: Status) -> Row {
    row(id, Val::Manual(None), status, "1.0", false)
}

fn brew(id: &str) -> Row {
    row(id, Val::Present, Status::InSync, "1.0", false)
}

#[test]
fn hints_offer_only_commands_that_do_what_they_say() {
    let sys = mac("3.1.1");
    let (ctx, _) = load(&sys);
    let hints = |rows: &[Row], filter: Option<&str>, loose: bool| -> Vec<String> {
        let newer: Vec<&Row> = rows
            .iter()
            .filter(|r| r.entry.versions.as_ref().and_then(|v| v.newer()).is_some())
            .collect();
        commands::version_hints(&ctx, rows, &newer, filter, loose)
            .into_iter()
            .map(|(c, t)| format!("{c} | {t}"))
            .collect()
    };
    assert_eq!(
        hints(
            &[
                hand("cask/pinta", Status::Apply),
                hand("cask/utm", Status::Apply),
                brew("formula/node"),
            ],
            None,
            false
        ),
        [
            "heimr upgrade | updates the one from Homebrew",
            "heimr apply packages | lets Homebrew take over the 2 apps installed by hand and offers their newer versions",
        ],
        "the apps are every pending package change, so the plain command is exact"
    );
    assert_eq!(
        hints(
            &[
                hand("cask/pinta", Status::Apply),
                hand("cask/utm", Status::Apply),
                row("formula/jq", Val::Present, Status::Apply, "9.0", false),
            ],
            None,
            false
        ),
        ["heimr apply packages <entry> | lets Homebrew take over one app installed by hand and offers its newer version"],
        "another pending change would ride along"
    );
    assert_eq!(
        hints(
            &[
                hand("cask/pinta", Status::New),
                hand("cask/utm", Status::New)
            ],
            None,
            false
        ),
        ["heimr apply packages --all | lets Homebrew take over the 2 apps installed by hand and offers their newer versions"],
    );
    assert_eq!(
        hints(&[hand("cask/pinta", Status::New)], None, false),
        ["heimr apply packages cask/pinta | lets Homebrew take over the app installed by hand and offers its newer version"],
    );
    assert_eq!(
        hints(&[brew("formula/node")], Some("node"), false),
        ["heimr upgrade node | updates the one listed"],
        "heimr upgrade takes the same filter as the view"
    );
    assert_eq!(
        hints(&[brew("formula/node")], Some("nod"), true),
        ["heimr upgrade formula/node | updates the one listed"],
    );
    assert_eq!(
        hints(&[brew("formula/node"), brew("cask/zed")], Some("o"), true),
        ["heimr upgrade <entry> | updates one of them"],
        "heimr upgrade does not take a loose match as a filter"
    );
    assert_eq!(
        hints(
            &[
                brew("formula/node"),
                row("formula/iperf3", Val::Present, Status::InSync, "1.0", true),
            ],
            None,
            false
        ),
        [
            "heimr upgrade | updates the one from Homebrew",
            "brew unpin <formula> | lets heimr upgrade update a pinned formula",
        ],
    );
    assert_eq!(
        hints(
            &[
                hand("cask/a", Status::Unmanaged),
                hand("cask/b", Status::Unmanaged),
            ],
            None,
            false
        ),
        ["heimr capture packages <entry> | adds one app installed by hand to the repo first"],
        "capture with only the area would take every unmanaged package"
    );
    assert_eq!(
        hints(
            &[row(
                "cask/pinta",
                Val::Manual(Some("~/Applications".into())),
                Status::Apply,
                "1.0",
                false
            )],
            None,
            false
        ),
        ["heimr capture packages cask/pinta | records the folder the app is in, so apply can offer Homebrew's version"],
        "apply leaves an app unchanged when it is located in a different folder from its entry"
    );
}

#[test]
fn the_outdated_view_takes_packages_only() {
    let sys = mac("3.1.1");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::outdated(&ctx, &mut state, None, None, false).unwrap(),
        0
    );
    assert_eq!(
        commands::outdated(&ctx, &mut state, Some("packages"), Some("pinta"), true).unwrap(),
        0
    );
    assert_eq!(
        commands::outdated(&ctx, &mut state, Some("dock"), None, false).unwrap(),
        2,
        "an area without versions is wrong usage"
    );
    assert_eq!(
        commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap(),
        0
    );
}

#[test]
fn outdated_and_all_exclude_each_other() {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .args(["status", "--all", "--outdated"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("cannot be used with"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn upgraded(names: &[&str]) -> String {
    let mut v: serde_json::Value = serde_json::from_str(INFO).unwrap();
    for f in v["formulae"].as_array_mut().unwrap() {
        if names.contains(&f["name"].as_str().unwrap()) {
            f["outdated"] = false.into();
            f["linked_keg"] = f["versions"]["stable"].clone();
        }
    }
    for c in v["casks"].as_array_mut().unwrap() {
        if names.contains(&c["token"].as_str().unwrap()) {
            let first = c["version"]
                .as_str()
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .to_string();
            c["outdated"] = false.into();
            c["installed"] = c["version"].clone();
            if !c["bundle_short_version"].is_null() {
                c["bundle_short_version"] = first.into();
            }
        }
    }
    v.to_string()
}

const FORMULAE: &str = "brew upgrade --formula node c-ares";

const CASKS: &str = "brew upgrade --cask blank tools zed";

const INFO_CALL: &str = "brew info --json=v2 --installed";

#[test]
fn upgrade_asks_first_and_names_the_flag_without_a_terminal() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default()).unwrap(),
        2
    );
    assert!(sys.called("brew update --quiet"), "{:?}", sys.calls());
    assert!(!sys.called("brew upgrade"), "{:?}", sys.calls());
}

#[test]
fn upgrade_takes_what_is_behind_with_its_dependencies_and_checks_the_result() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(FORMULAE, 0, "");
    sys.set_output(CASKS, 0, "");
    sys.set_output_after(
        CASKS,
        INFO_CALL,
        0,
        upgraded(&["node", "c-ares", "zed", "tools", "blank"]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    let upgrades: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("brew upgrade"))
        .collect();
    assert_eq!(
        upgrades,
        [FORMULAE, CASKS],
        "the app installed by hand, the pinned cask and the held formula remain"
    );
}

#[test]
fn a_package_still_behind_after_homebrew_ran_fails_the_upgrade() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(FORMULAE, 0, "");
    sys.set_output(CASKS, 1, "");
    sys.set_output_after(FORMULAE, INFO_CALL, 0, upgraded(&["node", "c-ares"]));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        1
    );
}

#[test]
fn homebrew_failing_although_all_is_current_still_fails() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(FORMULAE, 0, "");
    sys.set_output(CASKS, 1, "");
    sys.set_output_after(
        CASKS,
        INFO_CALL,
        0,
        upgraded(&["node", "c-ares", "zed", "tools", "blank"]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        1
    );
}

#[test]
fn a_filter_upgrades_only_what_it_names_and_no_quit_reaches_homebrew() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    let one = "brew upgrade --cask --no-quit zed";
    sys.set_output(one, 0, "");
    sys.set_output_after(one, INFO_CALL, 0, upgraded(&["zed"]));
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(
            &ctx,
            &mut state,
            Some("zed"),
            UpgradeOptions::default().yes(true).no_quit(true)
        )
        .unwrap(),
        0
    );
    let upgrades: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("brew upgrade"))
        .collect();
    assert_eq!(
        upgrades,
        [one],
        "a filter leaves the dependencies unchanged"
    );
}

#[test]
fn nothing_behind_runs_nothing_and_a_failed_update_is_no_success() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 1, "");
    sys.set_output(
        INFO_CALL,
        0,
        upgraded(&["node", "c-ares", "zed", "tools", "blank"]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default()).unwrap(),
        1
    );
    assert!(!sys.called("brew upgrade"), "{:?}", sys.calls());
}

#[test]
fn a_pinned_cask_still_gets_the_update_within_its_pin() {
    let sys = mac("3.1.1");
    let mut v: serde_json::Value = serde_json::from_str(INFO).unwrap();
    for c in v["casks"].as_array_mut().unwrap() {
        if c["token"] == "nova@12" {
            c["installed"] = "12.3".into();
            c["bundle_short_version"] = "12.3".into();
            c["outdated"] = true.into();
        }
    }
    sys.set_output(INFO_CALL, 0, v.to_string());
    let (ctx, state) = load(&sys);
    let rows =
        commands::collect(&ctx, &state, Some("packages"), Some("cask/me/mac/nova@12")).unwrap();
    let v = rows[0].entry.versions.clone().expect("versions");
    assert!(!v.held, "{v:?}");
    assert_eq!(
        v.newer().as_deref(),
        Some("12.3 installed, 12.4 available"),
        "the update inside the pin comes first, the official version shows once it is in"
    );
}

#[test]
fn an_ignored_dependency_stays_out_of_the_upgrade() {
    let sys = mac("3.1.1");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        config("ignore = [\"c-ares\"]\n").as_bytes(),
    );
    sys.set_output("brew update --quiet", 0, "");
    let formula = "brew upgrade --formula node";
    sys.set_output(formula, 0, "");
    sys.set_output(CASKS, 0, "");
    sys.set_output_after(
        CASKS,
        INFO_CALL,
        0,
        upgraded(&["node", "zed", "tools", "blank"]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade(&ctx, &mut state, None, UpgradeOptions::default().yes(true)).unwrap(),
        0
    );
    let upgrades: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("brew upgrade"))
        .collect();
    assert_eq!(upgrades, [formula, CASKS]);
}

#[test]
fn an_unknown_brew_info_format_is_an_error_not_an_empty_mac() {
    let mut inst = Installed::default();
    let err = parse_brew_info(br#"{"packages":[]}"#, &mut inst).unwrap_err();
    assert!(err.to_string().contains("changed its format"), "{err}");
}

#[test]
fn upgrade_takes_several_names_and_leaves_out_what_except_names() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output("brew upgrade --formula node", 0, "");
    sys.set_output("brew upgrade --cask zed", 0, "");
    sys.set_output_after(
        "brew upgrade --cask zed",
        INFO_CALL,
        0,
        upgraded(&["node", "zed"]),
    );
    let (ctx, mut state) = load(&sys);
    let names = vec!["node".to_string(), "zed".to_string()];
    assert_eq!(
        commands::upgrade_named(
            &ctx,
            &mut state,
            &names,
            &[],
            UpgradeOptions::default().yes(true)
        )
        .unwrap(),
        0
    );
    let upgrades: Vec<String> = sys
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("brew upgrade"))
        .collect();
    assert_eq!(
        upgrades,
        ["brew upgrade --formula node", "brew upgrade --cask zed"],
        "two names, and no dependencies without being asked"
    );
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    sys.set_output(FORMULAE, 0, "");
    let rest = "brew upgrade --cask blank tools";
    sys.set_output(rest, 0, "");
    sys.set_output_after(
        rest,
        INFO_CALL,
        0,
        upgraded(&["node", "c-ares", "tools", "blank"]),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade_named(
            &ctx,
            &mut state,
            &[],
            &["zed".into()],
            UpgradeOptions::default().yes(true)
        )
        .unwrap(),
        0
    );
    assert!(sys.called(rest), "{:?}", sys.calls());
    assert!(!sys.called("brew upgrade --cask blank tools zed"));
}

#[test]
fn an_area_word_that_names_no_package_is_wrong_usage() {
    let sys = mac("3.1.1");
    sys.set_output("brew update --quiet", 0, "");
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        commands::upgrade_named(
            &ctx,
            &mut state,
            &["dock".into()],
            &[],
            UpgradeOptions::default().yes(true)
        )
        .unwrap(),
        2
    );
    assert!(!sys.called("brew upgrade"), "{:?}", sys.calls());
}

fn upgrade_code(sys: &FakeSystem, names: &[&str], except: &[&str]) -> i32 {
    sys.set_output("brew update --quiet", 0, "");
    let (ctx, mut state) = load(sys);
    let own = |l: &[&str]| -> Vec<String> { l.iter().map(|n| n.to_string()).collect() };
    let options = UpgradeOptions::default().yes(true);
    commands::upgrade_named(&ctx, &mut state, &own(names), &own(except), options).unwrap()
}

#[test]
fn an_empty_name_never_means_everything() {
    let sys = mac("3.1.1");
    assert_eq!(upgrade_code(&sys, &[""], &[]), 2);
    assert!(!sys.called("brew upgrade"), "{:?}", sys.calls());
    let sys = mac("3.1.1");
    let _ = upgrade_code(&sys, &[], &[""]);
    assert!(sys.called("brew upgrade"), "{:?}", sys.calls());
}

#[test]
fn a_package_without_an_update_can_be_excepted() {
    let sys = mac("3.1.1");
    let _ = upgrade_code(&sys, &[], &["heimr"]);
    assert!(sys.called("brew upgrade"), "{:?}", sys.calls());
    let sys = mac("3.1.1");
    assert_eq!(upgrade_code(&sys, &[], &["mistyped"]), 2);
    assert!(!sys.called("brew upgrade"));
}

#[test]
fn an_area_that_cannot_be_read_is_no_success() {
    let sys = mac("3.1.1");
    sys.set_output(INFO_CALL, 1, "");
    assert_eq!(upgrade_code(&sys, &["jq"], &[]), 1);
    let (ctx, mut state) = load(&sys);
    let listed = commands::outdated(&ctx, &mut state, None, None, false);
    assert_eq!(listed.unwrap(), 1);
}
