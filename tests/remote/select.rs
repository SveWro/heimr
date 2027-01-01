use crate::support::{load, setup_as};
use heimr::commands;
use heimr::config::Config;
use heimr::fleet;
use heimr::rollout::Rollout;
use heimr::select::{matches, resolve, with_profiles};

const CLUSTER: &str = "[profile.build]\nssh = \"admin@{machine}.local\"\n\n[profile.gpu]\nssh = \"ops@{machine}\"\n\n[profile.empty]\n\n[machine.Pro]\n\n[machine.node-01]\nprofiles = [\"build\"]\n\n[machine.node-02]\nprofiles = [\"build\", \"gpu\"]\n\n[machine.node-10]\nprofiles = [\"gpu\", \"build\"]\nssh = \"root@10.0.0.10\"\n\n[machine.Studio]\nssh = \"me@studio\"\n";

fn cluster() -> Config {
    Config::parse(CLUSTER).unwrap()
}

fn picked(machines: Option<&str>, except: Option<&str>) -> Vec<String> {
    resolve(&cluster(), machines, except).unwrap().unwrap()
}

#[test]
fn patterns_match_like_a_shell_glob() {
    for (pattern, name) in [
        ("node-*", "node-01"),
        ("*", "Pro"),
        ("node-0?", "node-02"),
        ("*-1*", "node-10"),
        ("a*b*c", "aXbYbZc"),
        ("node-01", "node-01"),
        ("**", ""),
    ] {
        assert!(matches(pattern, name), "{pattern} should match {name}");
    }
    for (pattern, name) in [
        ("node-?", "node-01"),
        ("node-*", "Node-01"),
        ("a*b*c", "aXbYbZ"),
        ("*.local", "node.locals"),
        ("?", ""),
    ] {
        assert!(!matches(pattern, name), "{pattern} should not match {name}");
    }
}

#[test]
fn machines_take_names_patterns_and_profiles() {
    assert_eq!(resolve(&cluster(), None, None).unwrap(), None);
    assert_eq!(
        picked(Some("node-*"), None),
        ["node-01", "node-02", "node-10"]
    );
    assert_eq!(picked(Some("@gpu"), None), ["node-02", "node-10"]);
    assert_eq!(
        picked(Some("Studio, @gpu,node-0?"), None),
        ["Studio", "node-02", "node-10", "node-01"]
    );
    assert_eq!(
        picked(Some("@build,node-01"), None),
        ["node-01", "node-02", "node-10"]
    );
    assert_eq!(
        picked(Some("Nope"), None),
        ["Nope"],
        "an unknown name passes through so the fleet commands can report it"
    );
}

#[test]
fn a_profile_picks_its_machines_and_adds_to_the_named_ones() {
    let chosen = |machines: Option<&str>, profiles: &[&str], except: Option<&str>| {
        let profiles: Vec<String> = profiles.iter().map(|p| p.to_string()).collect();
        let picked = with_profiles(machines, &profiles);
        resolve(&cluster(), picked.as_deref(), except)
    };
    let names = |found: Result<Option<Vec<String>>, String>| found.unwrap().unwrap();
    assert_eq!(chosen(None, &[], None).unwrap(), None);
    assert_eq!(names(chosen(None, &["gpu"], None)), ["node-02", "node-10"]);
    assert_eq!(names(chosen(None, &["@gpu"], None)), ["node-02", "node-10"]);
    assert_eq!(
        names(chosen(Some("Studio,node-02"), &["gpu"], None)),
        ["Studio", "node-02", "node-10"]
    );
    assert_eq!(
        names(chosen(None, &["gpu", "build"], Some("node-02"))),
        ["node-10", "node-01"]
    );
    for (profile, why) in [
        (
            "Gpu",
            "has no profile Gpu; it contains @build, @empty, @gpu",
        ),
        ("empty", "no [machine] section lists the profile empty"),
        ("", "a profile is given without its name"),
        (" ", "a profile is given without its name"),
        ("b*", "has no profile b*"),
    ] {
        let e = chosen(Some("Studio"), &[profile], None).unwrap_err();
        assert!(e.contains(why), "{profile:?}: {e}");
    }
}

#[test]
fn except_leaves_machines_out() {
    assert_eq!(
        picked(None, Some("Pro")),
        ["Studio", "node-01", "node-02", "node-10"]
    );
    assert_eq!(
        picked(Some("@build"), Some("node-10")),
        ["node-01", "node-02"]
    );
    assert_eq!(picked(Some("node-*"), Some("@gpu")), ["node-01"]);
}

#[test]
fn a_selection_that_finds_nothing_is_refused() {
    let cfg = cluster();
    for (machines, except, why) in [
        (
            Some("@nope"),
            None,
            "has no profile nope; it contains @build, @empty, @gpu",
        ),
        (
            Some("@empty"),
            None,
            "no [machine] section lists the profile empty",
        ),
        (Some("gpu-*"), None, "'gpu-*' matches no machine"),
        (
            None,
            Some("node-11"),
            "--except names node-11, which heimr.toml does not contain",
        ),
        (Some("@gpu"), Some("node-*"), "--except leaves no machine"),
        (Some(" , "), None, "--machines names no machine"),
    ] {
        let e = resolve(&cfg, machines, except).unwrap_err();
        assert!(e.contains(why), "{machines:?} {except:?}: {e}");
    }
    let bare = Config::parse("[machine.A]\n").unwrap();
    let e = resolve(&bare, Some("@x"), None).unwrap_err();
    assert!(e.contains("has no profiles"), "{e}");
}

#[test]
fn a_profile_can_carry_the_ssh_address_of_its_machines() {
    let cfg = cluster();
    assert_eq!(
        cfg.ssh_for("node-01").as_deref(),
        Some("admin@node-01.local")
    );
    assert_eq!(
        cfg.ssh_for("node-02").as_deref(),
        Some("ops@node-02"),
        "the profile listed last counts"
    );
    assert_eq!(
        cfg.ssh_for("node-10").as_deref(),
        Some("root@10.0.0.10"),
        "the machine's own address comes first"
    );
    assert_eq!(cfg.ssh_for("Studio").as_deref(), Some("me@studio"));
    assert_eq!(cfg.ssh_for("Pro"), None);
    assert_eq!(cfg.ssh_for("Nope"), None);
    assert_eq!(
        cfg.ssh_from_profiles("node-10").as_deref(),
        Some("admin@node-10.local")
    );
}

#[test]
fn check_takes_ssh_in_a_profile_and_nowhere_else() {
    let sys = setup_as(
        "Pro",
        &format!("{CLUSTER}\n[profile.build.defaults.\"dev.test\"]\na = 1\n"),
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(!problems.iter().any(|p| p.contains("ssh")), "{problems:?}");
    let doc: toml_edit::DocumentMut = "ssh = \"x\"\n[profile.a.dock]\nssh = 1\n".parse().unwrap();
    let unknown = commands::unknown_config_keys(&doc);
    assert!(unknown.iter().any(|p| p.starts_with("ssh")), "{unknown:?}");
    assert!(
        unknown.iter().any(|p| p.starts_with("profile.a.dock.ssh")),
        "{unknown:?}"
    );
}

#[test]
fn fleet_over_ssh_reaches_a_machine_at_its_profile_address() {
    let sys = setup_as("Pro", CLUSTER);
    let (ctx, mut state) = load(&sys);
    let command = format!(
        "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 -o StrictHostKeyChecking=yes admin@node-01.local -- {}",
        fleet::remote_command(&ctx, "node-01", "status --json")
    );
    sys.set_output(&command, 0, r#"[{"status":"in_sync"}]"#);
    assert_eq!(
        fleet::status_ssh(&ctx, &mut state, Some("node-01"), false, Rollout::default()).unwrap(),
        0
    );
    assert!(sys.called(&command), "{:?}", sys.calls());
}
