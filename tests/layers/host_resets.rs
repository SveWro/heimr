use crate::support::{child, copy_base, dict, int, load, printed, row_status, setup_as, text};
use heimr::areas::{entry_value, ABSENT};
use heimr::commands::{self, ApplyOptions, CaptureOptions, UndoOptions};
use heimr::config::Config;
use heimr::edit::{self, Setting, Unsetting};
use heimr::fake::FakeSystem;
use heimr::model::{EntryId, Status};
use std::path::Path;

const EXPORT: &str = "defaults -currentHost export dev.t -";
const ID: &str = "defaults/host:dev.t/k";
const TWO: &str = "[machine.Air]\n\n[machine.Mini]\n";
const KEY: Unsetting = Unsetting {
    domain: "dev.t",
    key: "k",
    host: true,
    app: None,
};

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("Air", config);
    sys.set_plist(EXPORT, &dict(&[("k", int(7)), ("other", int(3))]));
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    sys
}

fn reset(sys: &FakeSystem, to: Option<&str>) {
    let (ctx, mut state) = load(sys);
    assert_eq!(edit::reset_key(&ctx, &mut state, &KEY, to).unwrap(), 0);
}

fn status(sys: &FakeSystem) -> Status {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    row_status(&rows, ID)
}

fn host_values(sys: &FakeSystem, machine: &str) -> (Option<i64>, bool) {
    let d = load(sys).0.config.desired_for(machine).unwrap();
    let value = d
        .defaults
        .get(&("dev.t".to_string(), true))
        .and_then(|keys| keys.get("k")?.as_integer());
    let gone = d.defaults_host_reset.get("dev.t");
    (value, gone.is_some_and(|keys| keys.contains(&"k".into())))
}

#[test]
fn a_reset_for_this_computer_replaces_the_value_and_deletes_the_key() {
    let config = format!("# mine\n[defaults_host.\"dev.t\"]\nother = 3 # three\nk = 1\n\n{TWO}");
    let sys = mac(&config);
    reset(&sys, None);
    let now = text(&sys);
    assert!(now.contains("# mine\n[defaults_host.\"dev.t\"]\nother = 3 # three\n"));
    assert!(
        now.contains("[defaults_host_reset]\n\"dev.t\" = [\"k\"]"),
        "{now}"
    );
    assert!(now.contains("requires = \"0.4.0\""), "{now}");
    assert!(!now.contains("k = 1"), "{now}");
    assert_eq!(status(&sys), Status::Apply);
    let (ctx, mut state) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    assert!(
        sys.called("defaults -currentHost delete dev.t k"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.called("defaults delete dev.t"), "{:?}", sys.calls());
    assert_eq!(status(&sys), Status::InSync);
    let (ctx, mut state) = load(&sys);
    commands::undo(
        &ctx,
        &mut state,
        None,
        None,
        UndoOptions::default().yes(true),
    )
    .unwrap();
    assert!(
        sys.called("defaults -currentHost write dev.t k -int 7"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(status(&sys), Status::Capture);
}

#[test]
fn a_reset_for_this_computer_follows_the_layers() {
    let sys = mac(&format!("[defaults_host.\"dev.t\"]\nk = 1\n\n{TWO}"));
    reset(&sys, Some("here"));
    assert_eq!(host_values(&sys, "Air"), (None, true));
    assert_eq!(host_values(&sys, "Mini"), (Some(1), false));
    let undone = text(&sys).replace("[\"k\"]", "[\"-k\"]");
    let d = Config::parse(&undone).unwrap().desired_for("Air").unwrap();
    assert_eq!(
        d.defaults[&("dev.t".to_string(), true)]["k"].as_integer(),
        Some(1)
    );
    let (ctx, mut state) = load(&sys);
    let left = edit::unset_in(&ctx, &mut state, KEY, Some("here"));
    assert_eq!(left.unwrap(), 0);
    assert!(
        !text(&sys).contains("defaults_host_reset"),
        "{}",
        text(&sys)
    );
    assert_eq!(host_values(&sys, "Air"), (Some(1), false));
}

#[test]
fn a_plain_reset_and_one_for_this_computer_stay_apart() {
    let config =
        format!("[defaults.\"dev.t\"]\nk = 5\n\n[defaults_reset]\n\"dev.z\" = [\"k\"]\n\n{TWO}");
    let sys = mac(&config);
    reset(&sys, None);
    let d = load(&sys).0.desired;
    assert_eq!(
        d.defaults[&("dev.t".to_string(), false)]["k"].as_integer(),
        Some(5)
    );
    assert!(!d.defaults_reset.contains_key("dev.t"));
    let (ctx, mut state) = load(&sys);
    let plain = Unsetting { host: false, ..KEY };
    edit::reset_key(&ctx, &mut state, &plain, None).unwrap();
    let (ctx, mut state) = load(&sys);
    let setting = Setting::new("dev.t", "k", "4").host(true);
    edit::set(&ctx, &mut state, setting, None).unwrap();
    let d = load(&sys).0.desired;
    assert_eq!(
        d.defaults[&("dev.t".to_string(), true)]["k"].as_integer(),
        Some(4)
    );
    assert!(d.defaults_host_reset.is_empty(), "{d:?}");
    assert_eq!(d.defaults_reset["dev.t"], ["k"]);
}

#[test]
fn a_captured_value_ends_the_reset_for_this_computer() {
    let sys = mac(&format!(
        "[defaults_host_reset]\n\"dev.t\" = [\"k\"]\n\n{TWO}"
    ));
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("host:dev.t/k"),
        options,
    )
    .unwrap();
    assert_eq!(host_values(&sys, "Air"), (Some(7), false), "{}", text(&sys));
    assert!(!text(&sys).contains("reset"), "{}", text(&sys));
}

#[test]
fn a_value_of_the_base_is_reset_for_this_computer_in_the_project() {
    let sys = mac(TWO);
    copy_base(&sys, "[defaults_host.\"dev.t\"]\nk = 1\n");
    let base = sys.file_text(Path::new("/repo/base.toml"));
    reset(&sys, None);
    assert_eq!(host_values(&sys, "Mini"), (None, true));
    assert_eq!(sys.file_text(Path::new("/repo/base.toml")), base);
    copy_base(&sys, "[defaults_host_reset]\n\"dev.t\" = [\"k\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), TWO.as_bytes());
    assert_eq!(host_values(&sys, "Mini"), (None, true));
}

#[test]
fn check_looks_at_the_domains_of_such_resets() {
    let sys = mac(&format!("[defaults_host_reset]\n\"-x\" = [\"k\"]\n\n{TWO}"));
    let problems = commands::problems(&load(&sys).0).unwrap();
    assert!(
        problems[0].contains("\"-x\" is not a preference domain"),
        "{problems:?}"
    );
    let sys = mac(&format!(
        "[defaults_host_rest]\n\"dev.t\" = [\"k\"]\n\n{TWO}"
    ));
    assert!(!commands::problems(&load(&sys).0).unwrap().is_empty());
}

#[test]
fn told_child() {
    if !child() {
        return;
    }
    let sys = mac(
        &format!("[machine.Air.defaults_host.\"dev.t\"]\nk = 1\n\n{TWO}")
            .replace("\n[machine.Air]\n", ""),
    );
    reset(&sys, Some("shared"));
    reset(&sys, Some("machine:Mini"));
    let sys = mac(TWO);
    copy_base(&sys, "[defaults_host.\"dev.t\"]\nk = 1\n");
    let (ctx, mut state) = load(&sys);
    assert_eq!(edit::unset(&ctx, &mut state, KEY).unwrap(), 4);
    reset(&sys, None);
    sys.set_plist(EXPORT, &dict(&[]));
    let shared = "[defaults_host.\"dev.t\"]\nk = 1\n\n[machine.Air]\n";
    let sys = mac(shared);
    sys.set_plist(EXPORT, &dict(&[("k", int(1))]));
    let (ctx, mut state) = load(&sys);
    commands::status(&ctx, &mut state, None, None, Default::default()).unwrap();
    sys.set_plist(EXPORT, &dict(&[]));
    let options = CaptureOptions::default()
        .all(true)
        .yes(true)
        .to(Some("here"));
    let (ctx, mut state) = load(&sys);
    commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap();
}

#[test]
fn the_messages_name_the_layer_and_the_command() {
    let out = printed!("told_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "machine:Air decides this key for this Mac, so the reset does not reach it and it keeps 1",
        "this Mac does not use that layer; the Macs that use it delete the key",
        "heimr.toml now contains requires = \"0.4.0\", because an older heimr does not support [defaults_host_reset]",
        "`heimr reset dev.t k --host` lets this repository delete the key",
        "the Mac has a value",
        "`heimr reset dev.t k --host` records that it has to remain absent",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn a_higher_layer_can_end_the_reset_for_this_computer() {
    let layered = |own: &str| {
        let config = format!("[defaults_host.\"dev.t\"]\nk = 1\n\n[profile.dev.defaults_host_reset]\n\"dev.t\" = [\"k\"]\n\n[machine.Air]\nprofiles = [\"dev\"]\n{own}\n[machine.Mini]\nprofiles = [\"dev\"]\n");
        mac(&config)
    };
    let sys = layered("defaults_host_reset = { \"dev.t\" = [\"-k\"] }\n");
    assert_eq!(host_values(&sys, "Air"), (Some(1), false));
    assert_eq!(host_values(&sys, "Mini"), (None, true));
    let sys = layered("defaults_host = { \"dev.t\" = { k = 2 } }\n");
    assert_eq!(host_values(&sys, "Air"), (Some(2), false));
    let id = |host| EntryId::Default {
        host,
        domain: "dev.t".into(),
        key: "k".into(),
    };
    let mini = load(&sys).0.config.desired_for("Mini").unwrap();
    assert_eq!(entry_value(&mini, &id(true)).as_deref(), Some(ABSENT));
    assert_eq!(entry_value(&mini, &id(false)), None);
}
