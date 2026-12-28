use crate::support::{load, printed, setup_as, text};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::machines::Rename;
use heimr::profiles::{self, Assign, Remove};
use std::path::Path;

const HOUSE: &str = "[machine.Desk]\nprofiles = [ \"office\" , \"loud\" ] # both\n\n[machine.Mini]\n\n[machine.Pro]\nprofiles = [\n  \"loud\", # music\n  \"office\",\n]\n\n# work\n[profile.office]\nssh = \"me@{machine}.local\"\n\n[profile.office.defaults.\"dev.t\"]\nk = 3\n\n[profile.loud]\n";

fn house() -> FakeSystem {
    let sys = setup_as("Mini", HOUSE);
    sys.add_file(Path::new("/repo/files/profiles/office/.vimrc"), b"o\n");
    sys
}

fn rename(ctx: &Ctx, old: &str, new: &str) -> anyhow::Result<i32> {
    let yes = true;
    profiles::rename(
        ctx,
        &Rename {
            old,
            new,
            yes,
            follow: false,
        },
    )
}

fn remove(ctx: &Ctx, name: &str, unassign: bool) -> anyhow::Result<i32> {
    let yes = true;
    profiles::remove(
        ctx,
        &Remove {
            name,
            unassign,
            yes,
        },
    )
}

fn message(result: anyhow::Result<i32>) -> String {
    match result {
        Ok(code) => format!("no error, exit {code}"),
        Err(e) => format!("{e:#}"),
    }
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_new_profile_starts_empty() {
    let sys = house();
    let (ctx, _) = load(&sys);
    assert_eq!(profiles::add(&ctx, "studio two").unwrap(), 0);
    let after = text(&sys);
    assert!(after.contains("\n[profile.\"studio two\"]\n"), "{after}");
    for name in ["office", "Office", "here", "machine:x"] {
        assert!(profiles::add(&ctx, name).is_err(), "{name}");
    }
    assert_eq!(text(&sys), after);
}

#[test]
fn a_rename_reaches_every_list_and_keeps_its_layout() {
    let sys = house();
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "office", "work").unwrap(), 0);
    let wanted = HOUSE
        .replace("\"office\"", "\"work\"")
        .replace("[profile.office", "[profile.work");
    assert_eq!(text(&sys), wanted);
    let moved = Path::new("/repo/files/profiles/work/.vimrc");
    assert_eq!(sys.file_text(moved).as_deref(), Some("o\n"));
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "office", "work").unwrap(), 0);
    assert_eq!(text(&sys), wanted);
}

#[test]
fn a_profile_rename_that_stopped_is_finished_by_the_next() {
    let sys = house();
    let (ctx, _) = load(&sys);
    let before = heimr::commands::before_path(&ctx);
    let kept = "{\"layers\":[\"profile:office\"],\"repo\":{\"profile:office\":{}}}";
    sys.add_file(&before, kept.as_bytes());
    sys.fail_once(&format!("write {}", before.display()));
    let said = message(rename(&ctx, "office", "work"));
    assert!(said.contains("stopped halfway"), "{said}");
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "office", "work").unwrap(), 0);
    let now = sys.file_text(&before).unwrap();
    assert!(!now.contains("office"), "{now}");
    assert!(now.contains("profile:work"), "{now}");
}

#[test]
fn a_profile_in_use_stays_until_it_is_taken_from_every_mac() {
    let sys = house();
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "office", false).unwrap(), 1);
    assert_eq!(text(&sys), HOUSE);
    assert_eq!(remove(&ctx, "office", true).unwrap(), 0);
    let after = text(&sys);
    assert!(!after.contains("office"), "{after}");
    assert!(after.contains("\"loud\", # music"), "{after}");
    assert!(sys.called("/usr/bin/trash -s /repo/files/profiles/office"));
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "loud", true).unwrap(), 0);
    let after = text(&sys);
    assert!(!after.contains("[profile"), "{after}");
}

#[test]
fn profiles_are_given_and_taken_and_the_last_one_wins() {
    let sys = house();
    let (ctx, _) = load(&sys);
    let machines = owned(&["Mini", "Desk"]);
    let machines = machines.as_slice();
    let profile = "loud";
    let assign = Assign { profile, machines };
    assert_eq!(profiles::assign(&ctx, &assign).unwrap(), 0);
    let after = text(&sys);
    assert!(
        after.contains("[machine.Mini]\nprofiles = [\"loud\"]\n"),
        "{after}"
    );
    assert!(
        after.contains("[ \"office\" , \"loud\" ] # both"),
        "{after}"
    );
    let profile = "office";
    let assign = Assign { profile, machines };
    profiles::assign(&ctx, &assign).unwrap();
    assert!(text(&sys).contains("profiles = [\"loud\", \"office\"]\n"));
    let again = text(&sys);
    assert_eq!(profiles::assign(&ctx, &assign).unwrap(), 0);
    assert_eq!(text(&sys), again);
    for profile in ["office", "loud"] {
        let assign = Assign { profile, machines };
        assert_eq!(profiles::unassign(&ctx, &assign).unwrap(), 0);
        assert_eq!(profiles::unassign(&ctx, &assign).unwrap(), 0);
    }
    let config = heimr::config::Config::parse(&text(&sys)).unwrap();
    for (name, count) in [("Mini", 0), ("Desk", 0), ("Pro", 2)] {
        assert_eq!(config.root.machine[name].profiles.len(), count, "{name}");
    }
}

#[test]
fn one_unknown_name_and_no_mac_changes() {
    let sys = house();
    let (ctx, _) = load(&sys);
    let machines = owned(&["Mini", "Nobody"]);
    let machines = machines.as_slice();
    let profile = "loud";
    let said = message(profiles::assign(&ctx, &Assign { profile, machines }));
    assert!(said.contains("there is no machine Nobody"), "{said}");
    let machines = &machines[..1];
    let profile = "lound";
    let said = message(profiles::assign(&ctx, &Assign { profile, machines }));
    assert!(said.contains("there is no profile lound"), "{said}");
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn unassign_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house();
    let (ctx, _) = load(&sys);
    remove(&ctx, "office", true).unwrap();
}

#[test]
fn a_removal_tells_which_macs_lose_the_profile_and_their_address() {
    let out = printed!("unassign_scenario");
    assert!(out.contains("Desk, Pro no longer use it"), "{out}");
    assert!(
        out.contains("Desk was reached at me@Desk.local and now has none any more"),
        "{out}"
    );
    assert!(out.contains("defaults dev.t k: 3"), "{out}");
}

#[test]
fn list_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house();
    let (ctx, _) = load(&sys);
    profiles::list(&ctx, true).unwrap();
}

#[test]
fn the_list_tells_who_uses_a_profile_and_what_it_sets() {
    let out = printed!("list_scenario");
    let from = out.find("[\n").unwrap();
    let upto = out.rfind("\n]").unwrap() + 2;
    let list: serde_json::Value = serde_json::from_str(&out[from..upto]).unwrap();
    let wanted = serde_json::json!([
        {"name": "loud", "machines": ["Desk", "Pro"], "ssh": null, "sets": [], "files": 0},
        {"name": "office", "machines": ["Desk", "Pro"], "ssh": "me@{machine}.local",
         "sets": ["defaults"], "files": 1}
    ]);
    assert_eq!(list, wanted);
}

#[test]
fn a_profile_renamed_at_the_end_of_the_file_keeps_the_comment_behind_it() {
    let config =
        "[machine.Mini]\nprofiles = [\"office\"]\n\n[profile.office]\nssh = \"a@b\"\n# later\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "office", "work").unwrap(), 0);
    assert_eq!(text(&sys), config.replace("office", "work"));
}

#[test]
fn a_folder_two_profiles_share_stays_with_the_other_one() {
    let config = "[machine.Mini]\n\n[profile.work]\n\n[profile.Work]\n";
    let file = Path::new("/repo/files/profiles/work/.vimrc");
    let world = || {
        let sys = setup_as("Mini", config);
        sys.add_file(file, b"w\n");
        sys
    };
    let sys = world();
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "work", "film").unwrap(), 0);
    assert!(sys.file(file).is_some());
    let sys = world();
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "work", false).unwrap(), 0);
    assert!(sys.file(file).is_some());
}

#[test]
fn a_profile_that_clashes_with_the_battery_values_of_a_mac_is_not_given_to_it() {
    let config = "[profile.server.headless]\nsleep = 0\n\n[machine.Desk.system]\nbattery_sleep = 10\n\n[machine.Mini]\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    let machines = owned(&["Mini", "Desk"]);
    let machines = machines.as_slice();
    let profile = "server";
    let said = message(profiles::assign(&ctx, &Assign { profile, machines }));
    assert!(
        said.contains("machine Desk: headless sleep also sets"),
        "{said}"
    );
    assert!(said.contains("nothing was changed"), "{said}");
    assert_eq!(text(&sys), config);
    let machines = &machines[..1];
    assert_eq!(
        profiles::assign(&ctx, &Assign { profile, machines }).unwrap(),
        0
    );
}
