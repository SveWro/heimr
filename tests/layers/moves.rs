use crate::support::{dict, int, load, s, setup_as, text};
use heimr::commands::{self, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use plist::Value;

const OFF: &str = "[machine.Air.appearance]\ndark = false\nauto_switch = false\naccent = \"purple\"\nscrollbars = \"default\"\n\n[machine.Mini]\n";
const HIDDEN: &str = "[machine.Air.menubar]\nhide_extras = [\"VPN\"]\n\n[machine.Mini]\n";
const RESETS: &str = "[machine.Air.defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[machine.Air.defaults_host_reset]\n\"dev.t\" = [\"k\"]\n\n[machine.Air.defaults.\"dev.t\"]\nb = 1\n\n[machine.Mini]\n";

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("Air", config);
    let global = dict(&[("AppleAccentColor", int(5))]);
    sys.set_plist("defaults export NSGlobalDomain -", &global);
    sys.set_plist("defaults export dev.t -", &dict(&[("b", int(1))]));
    sys.set_plist(
        "defaults -currentHost export dev.t -",
        &dict(&[("other", int(1))]),
    );
    let bar = dict(&[("menuExtras", Value::Array(vec![s("Other.menu")]))]);
    sys.set_plist("defaults export com.apple.systemuiserver -", &bar);
    sys
}

fn moved(sys: &FakeSystem, area: &str, entry: Option<&str>, to: &str) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().yes(true).to(Some(to));
    let options = options.move_in_sync(true);
    commands::capture_to(&ctx, &mut state, Some(area), entry, options).unwrap()
}

fn open_entries(sys: &FakeSystem, area: &str) -> Vec<String> {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    assert!(!rows.is_empty(), "{}", text(sys));
    let open = rows.iter().filter(|r| r.status != Status::InSync);
    open.map(|r| r.entry.key()).collect()
}

#[test]
fn a_move_takes_what_is_switched_off_or_reset_along() {
    for (config, area, wanted) in [
        (
            OFF,
            "appearance",
            "[appearance]\naccent = \"purple\"\nauto_switch = false\ndark = false\nscrollbars = \"default\"\n",
        ),
        (HIDDEN, "menubar", "[menubar]\nhide_extras = [\"VPN\"]\n"),
        (RESETS, "defaults", "[defaults_reset]\n\"dev.t\" = [\"k\"]\n"),
        (
            RESETS,
            "defaults",
            "[defaults_host_reset]\n\"dev.t\" = [\"k\"]\n",
        ),
    ] {
        let sys = mac(config);
        assert!(open_entries(&sys, area).is_empty(), "{area}");
        assert_eq!(moved(&sys, area, None, "shared"), 0);
        let now = text(&sys);
        assert!(now.contains(&format!("\n{wanted}")), "{area}: {now}");
        assert!(!now.contains("[machine.Air."), "{area}: {now}");
        assert!(open_entries(&sys, area).is_empty(), "{area}: {now}");
    }
}

#[test]
fn a_single_entry_that_is_switched_off_moves_by_name() {
    let sys = mac(OFF);
    assert_eq!(moved(&sys, "appearance", Some("dark"), "shared"), 0);
    let now = text(&sys);
    assert!(now.contains("\n[appearance]\ndark = false\n"), "{now}");
    assert!(now.contains("accent = \"purple\""), "{now}");
    assert_eq!(now.matches("dark").count(), 1, "{now}");
}

#[test]
fn a_reset_moved_to_one_mac_is_recorded_there() {
    let sys = mac("[machine.Air]\n\n[machine.Mini]\n\n[defaults_reset]\n\"dev.t\" = [\"k\"]\n");
    assert_eq!(moved(&sys, "defaults", None, "here"), 0);
    let now = text(&sys);
    assert!(
        now.contains("[machine.Air.defaults_reset]\n\"dev.t\" = [\"k\"]"),
        "{now}"
    );
    assert!(now.contains("\n[defaults_reset]\n"), "{now}");
    assert!(open_entries(&sys, "defaults").is_empty(), "{now}");
}
