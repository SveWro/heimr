use crate::support::{area, capture_notes, load, setup_as, text};
use heimr::commands::{self, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::tomlutil::Layer;
use std::path::Path;

const AREAS: [&str; 2] = ["packages", "services"];

const WORK: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[machine.Pro]\n\n[profile.work.packages]\nformulae = [\"-redis\"]\n";

const HERE: &str = "\n[machine.Air.packages]\nformulae = [\"redis\"]\n";
const EVERYWHERE: &str = "\n[packages]\nformulae = [\"redis\"]\n";

fn worded(area: &str, config: &str) -> String {
    match area {
        "services" => config
            .replace("packages]", "services]")
            .replace("formulae =", "brew ="),
        _ => config.to_string(),
    }
}

fn mac(area: &str, config: &str) -> FakeSystem {
    let sys = setup_as("Air", &worded(area, config));
    let formula = "{\"name\":\"redis\",\"full_name\":\"redis\",\"installed\":[{\"installed_on_request\":true}]}";
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        format!("{{\"formulae\":[{formula}],\"casks\":[]}}"),
    );
    sys.set_output("brew list --formula", 0, "redis\n");
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
    sys.set_output("id -u", 0, "501\n");
    let agent = "/Users/test/Library/LaunchAgents/homebrew.mxcl.redis.plist";
    sys.add_file(Path::new(agent), b"");
    sys.set_output(
        "brew services list --json",
        0,
        "[{\"name\":\"redis\",\"status\":\"started\",\"user\":\"test\",\"file\":\"/Users/test/Library/LaunchAgents/homebrew.mxcl.redis.plist\"}]",
    );
    sys
}

fn gets(sys: &FakeSystem, area: &str, machine: &str) -> bool {
    let (ctx, _) = load(sys);
    let desired = ctx.config.desired_for(machine).unwrap();
    let list = match area {
        "services" => desired.services_brew,
        _ => desired.formulae,
    };
    list.contains(&"redis".to_string())
}

fn who(sys: &FakeSystem, area: &str) -> String {
    let mut all = vec!["Air", "Mini", "Pro"];
    all.retain(|m| gets(sys, area, m));
    all.join(" ")
}

fn take(sys: &FakeSystem, area: &str, to: Option<&str>, moving: bool) -> String {
    let layer = to.map(|to| match to {
        "here" => Layer::Machine("Air".into()),
        to => Layer::parse(to).unwrap(),
    });
    let notes = capture_notes(sys, "Air", area, Some("redis"), layer);
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().yes(true).to(to);
    let options = options.move_in_sync(moving);
    let code = commands::capture_to(&ctx, &mut state, Some(area), Some("redis"), options);
    assert_eq!(code.unwrap(), 0, "{area}: {notes}");
    notes
}

fn written(sys: &FakeSystem, name: &str) -> (usize, usize) {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(name), Some("redis")).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let sel: Vec<_> = rows.iter().map(|r| &r.entry).collect();
    let done = area(name).capture(&ctx, &mut doc, &sel, Some(&Layer::Shared));
    let done = done.unwrap();
    (done.keys.len(), done.left_out.len())
}

#[test]
fn an_entry_that_changes_nothing_does_not_count_as_written() {
    for area in AREAS {
        for config in [
            format!("{WORK}{HERE}{EVERYWHERE}"),
            format!("{WORK}{EVERYWHERE}"),
        ] {
            assert_eq!(written(&mac(area, &config), area), (0, 1), "{area}");
        }
        assert_eq!(written(&mac(area, WORK), area), (1, 0), "{area}");
    }
}

#[test]
fn a_move_keeps_an_exclusion_other_macs_use() {
    for area in AREAS {
        let sys = mac(area, &format!("{WORK}{HERE}{EVERYWHERE}"));
        let before = text(&sys);
        let notes = take(&sys, area, Some("shared"), true);
        assert!(
            notes.contains("profile:work also excludes it for other Macs and remains, and machine:Air continues listing it; this Mac still receives it"),
            "{area}: {notes}"
        );
        assert!(!notes.contains("moved"), "{area}: {notes}");
        assert_eq!(text(&sys), before, "{area}");

        let sys = mac(area, &format!("{WORK}{HERE}"));
        take(&sys, area, Some("shared"), true);
        assert_eq!(who(&sys, area), "Air Pro", "{area}: {}", text(&sys));
    }
}

#[test]
fn a_capture_for_every_mac_keeps_an_exclusion_other_macs_use() {
    for area in AREAS {
        for listed in ["", EVERYWHERE] {
            let sys = mac(area, &format!("{WORK}{listed}"));
            let before = text(&sys);
            let notes = take(&sys, area, Some("shared"), false);
            assert!(
                notes.contains("profile:work still excludes it and wins on this Mac; removing that would change what other Macs receive. `--to here` changes what this Mac uses"),
                "{area}: {notes}"
            );
            assert_eq!(who(&sys, area), "Pro", "{area}: {}", text(&sys));
            assert_eq!(text(&sys) == before, !listed.is_empty(), "{area}");
        }
    }
}

#[test]
fn without_a_layer_nothing_is_written_where_an_exclusion_still_wins() {
    let formula_in_work = "\n[profile.work.packages]\nformulae = [\"redis\"]\n";
    for area in AREAS {
        let sys = mac(area, WORK);
        let before = text(&sys);
        let notes = take(&sys, area, None, false);
        assert!(notes.contains("profile:work still excludes it"), "{notes}");
        assert_eq!(text(&sys), before, "{area}");
    }
    let sys = mac("services", WORK);
    let both = format!("{}{formula_in_work}", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    let notes = take(&sys, "services", None, false);
    assert!(notes.contains("profile:work still excludes it"), "{notes}");
    assert_eq!(text(&sys), both);
}

#[test]
fn an_exclusion_that_changes_nothing_for_the_others_now_stays_as_well() {
    let own = format!("{WORK}\n[machine.Mini.packages]\nformulae = [\"redis\"]\n");
    for area in AREAS {
        let sys = mac(area, &own);
        let notes = take(&sys, area, Some("shared"), false);
        assert!(notes.contains("profile:work still excludes it"), "{notes}");
        assert_eq!(who(&sys, area), "Mini Pro", "{area}: {}", text(&sys));
    }
}

#[test]
fn an_exclusion_goes_when_its_layer_is_named_or_no_other_mac_uses_it() {
    let alone = WORK.replace(
        "[machine.Mini]\nprofiles = [\"work\"]\n",
        "[machine.Mini]\n",
    );
    for area in AREAS {
        for (config, to, all) in [
            (WORK, "profile:work", "Air Mini"),
            (&alone, "shared", "Air Mini Pro"),
        ] {
            let sys = mac(area, config);
            let notes = take(&sys, area, Some(to), false);
            assert!(!text(&sys).contains("\"-redis\""), "{area}: {}", text(&sys));
            assert!(
                notes.contains("; the exclusion in profile:work has been removed"),
                "{area}: {notes}"
            );
            assert_eq!(who(&sys, area), all, "{area}: {}", text(&sys));
        }
        let sys = mac(area, WORK);
        take(&sys, area, Some("here"), false);
        assert_eq!(who(&sys, area), "Air", "{area}: {}", text(&sys));
    }
}

#[test]
fn a_move_out_of_a_profile_no_other_mac_uses_takes_its_line_along() {
    let config =
        "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\n\n[profile.work.packages]\nformulae = [\"redis\"]\n";
    for area in AREAS {
        let sys = mac(area, config);
        let notes = take(&sys, area, Some("shared"), true);
        assert!(notes.contains("from profile:work to shared"), "{notes}");
        assert_eq!(text(&sys).matches("redis").count(), 1, "{}", text(&sys));
    }
}
