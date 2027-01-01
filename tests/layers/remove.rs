use crate::support::{child, load_as, printed, setup_as, text};
use heimr::fake::FakeSystem;
use heimr::remove::{remove, Removal};
use heimr::ui::{NotFound, WrongUse};

const CONFIG: &str = "[packages]\nformulae = [\n  \"jq\", # json\n  \"ripgrep\",\n  \"hashicorp/tap/terraform\",\n]\ncasks = [\"docker\", \"jq\"]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"-ripgrep\", \"wget\"]\n\n[machine.Mini]\n\n[machine.Mini.packages]\nformulae = [\"htop\"]\n";

fn take(sys: &FakeSystem, name: &str, kind: Option<&str>, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load_as(sys, "Air");
    remove(&ctx, &mut state, Removal { name, kind, to })
}

#[test]
fn a_name_listed_as_formula_and_cask_needs_the_type() {
    let sys = setup_as("Air", CONFIG);
    let err = take(&sys, "jq", None, None).unwrap_err();
    assert!(err.downcast_ref::<WrongUse>().is_some(), "{err}");
    assert!(
        err.to_string()
            .contains("formula jq in shared; cask jq in shared"),
        "{err}"
    );
    assert_eq!(text(&sys), CONFIG);
    assert_eq!(take(&sys, "jq", Some("cask"), None).unwrap(), 0);
    let now = text(&sys);
    assert!(now.contains("casks = [\"docker\"]"), "{now}");
    assert!(now.contains("\"jq\", # json"), "{now}");
    let err = take(&sys, "jq", Some("nope"), None).unwrap_err();
    assert!(err.downcast_ref::<WrongUse>().is_some(), "{err}");
}

#[test]
fn a_tap_formula_goes_by_its_short_name_and_an_app_by_its_name() {
    let sys = setup_as("Air", CONFIG);
    assert_eq!(take(&sys, "Terraform", None, None).unwrap(), 0);
    assert!(!text(&sys).contains("terraform"), "{}", text(&sys));
    assert_eq!(take(&sys, "xcode", None, None).unwrap(), 0);
    assert!(!text(&sys).contains("appstore"), "{}", text(&sys));
    let err = take(&sys, "nothere", None, None).unwrap_err();
    assert!(err.downcast_ref::<NotFound>().is_some(), "{err}");
}

#[test]
fn an_unknown_name_gets_a_command_that_lists_every_name() {
    let sys = setup_as("Air", CONFIG);
    for kind in [None, Some("cask")] {
        let err = take(&sys, "nothere", kind, None).unwrap_err().to_string();
        assert!(err.contains("`heimr status packages --all`"), "{err}");
        assert!(
            err.contains("/repo/heimr.toml has those of every Mac"),
            "{err}"
        );
    }
}

#[test]
fn an_unknown_name_points_to_the_file_where_status_shows_no_package() {
    let config = "[machine.Boss]\ncontrol = true\n\n[machine.Off]\nmanage = { packages = false }\n\n[machine.Bare]\n\n[machine.Mini.packages]\nformulae = [\"htop\"]\n";
    for (mac, shared) in [
        ("Boss", "[packages]\nformulae = [\"jq\"]\n\n"),
        ("Off", "[packages]\nformulae = [\"jq\"]\n\n"),
        ("Bare", ""),
    ] {
        let sys = setup_as(mac, &format!("{shared}{config}"));
        let (ctx, mut state) = load_as(&sys, mac);
        for (kind, what) in [(None, "package"), (Some("cask"), "cask")] {
            let removal = Removal {
                name: "nope",
                kind,
                to: None,
            };
            let err = remove(&ctx, &mut state, removal).unwrap_err().to_string();
            assert_eq!(
                err,
                format!("heimr.toml lists no {what} named \"nope\"; /repo/heimr.toml has the names of all listed packages"),
                "{mac}"
            );
        }
    }
}

const BREW: &str = r#"{"formulae": [
    {"name": "jq", "full_name": "jq", "installed": [{"version": "1", "installed_on_request": true}]},
    {"name": "node", "full_name": "node", "aliases": ["nodejs"], "installed": [{"version": "1", "installed_on_request": true}]},
    {"name": "xz", "full_name": "xz", "installed": [{"version": "1", "installed_on_request": false}]}
], "casks": [{"token": "stats", "full_token": "stats", "installed": "1"}]}"#;

#[test]
fn installed_or_not_scenario() {
    if !child() {
        return;
    }
    let packages = "[packages]\nformulae = [\"fd\", \"jq\", \"nodejs\", \"xz\"]\ncasks = [\"rectangle\", \"stats\"]\nnpm = [\"cowsay\"]\n";
    let sys = setup_as(
        "Air",
        &format!("{packages}\n[machine.Air.packages]\ncasks = [\"-rectangle\"]\n\n[machine.Boss]\ncontrol = true\n\n[machine.Off]\nmanage = {{ packages = false }}\n"),
    );
    sys.set_output("brew info --json=v2 --installed", 0, BREW);
    sys.set_output("npm ls -g --json --depth=0", 0, "{\"dependencies\": {}}");
    let config = text(&sys);
    let take_as = |mac: &str, name: &str| {
        println!("== {mac} {name}");
        let (ctx, mut state) = load_as(&sys, mac);
        let removal = Removal {
            name,
            kind: None,
            to: None,
        };
        remove(&ctx, &mut state, removal).unwrap();
        heimr::ui::flush_hints();
        sys.add_file(&ctx.config_path(), config.as_bytes());
    };
    for name in ["fd", "rectangle", "jq", "stats", "nodejs", "xz", "cowsay"] {
        take_as("Air", name);
    }
    take_as("Boss", "jq");
    take_as("Off", "jq");
}

#[test]
fn remove_suggests_prune_only_for_what_is_installed_here() {
    let out = printed!("installed_or_not_scenario");
    let part = |name: &str| -> String {
        let from = out.split(&format!("== {name}\n")).nth(1).unwrap();
        from.split("\n== ").next().unwrap().to_string()
    };
    for name in ["fd", "rectangle", "cowsay"] {
        let part = part(&format!("Air {name}"));
        assert!(part.contains("it is not installed on this Mac"), "{part}");
    }
    for (name, real) in [("jq", "jq"), ("stats", "stats"), ("nodejs", "node")] {
        let part = part(&format!("Air {name}"));
        assert!(part.contains("shows it as not in the repo"), "{part}");
        assert!(out.contains(&format!("\"heimr prune {real}\"")), "{out}");
    }
    let needed = part("Air xz");
    assert!(
        needed.contains("what is installed remains installed"),
        "{needed}"
    );
    assert!(!needed.contains("heimr status shows"), "{needed}");
    assert_eq!(out.matches("\"heimr prune ").count(), 3, "{out}");
    for (name, why) in [
        ("Boss jq", "Boss only controls the other Macs"),
        ("Off jq", "packages is switched off for Off"),
    ] {
        let part = part(name);
        assert!(part.contains(why), "{part}");
        assert!(!part.contains("heimr status shows"), "{part}");
    }
}

#[test]
fn a_package_of_another_mac_needs_its_layer() {
    let sys = setup_as("Air", CONFIG);
    let err = take(&sys, "htop", None, None).unwrap_err();
    assert!(err.downcast_ref::<NotFound>().is_some(), "{err}");
    assert!(
        err.to_string()
            .contains("is listed in machine:Mini, which this Mac does not use"),
        "{err}"
    );
    assert_eq!(text(&sys), CONFIG);
    let err = take(&sys, "wget", None, Some("shared")).unwrap_err();
    assert!(err.downcast_ref::<NotFound>().is_some(), "{err}");
    let err = take(&sys, "wget", None, Some("machine:Nope")).unwrap_err();
    assert!(err.downcast_ref::<WrongUse>().is_some(), "{err}");
    assert_eq!(text(&sys), CONFIG);
    assert_eq!(take(&sys, "htop", None, Some("machine:Mini")).unwrap(), 0);
    assert!(!text(&sys).contains("htop"), "{}", text(&sys));
}

#[test]
fn removing_the_last_listing_drops_the_exclusion_too() {
    let sys = setup_as("Air", CONFIG);
    assert_eq!(take(&sys, "ripgrep", None, None).unwrap(), 0);
    let now = text(&sys);
    assert!(!now.contains("ripgrep"), "{now}");
    assert!(now.contains("formulae = [\"wget\"]"), "{now}");
}

#[test]
fn remove_takes_every_layer_of_this_mac_or_the_one_named() {
    let config = "[packages]\nformulae = [\"wget\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"wget\"]\n\n[machine.Mini]\n\n[machine.Mini.packages]\nformulae = [\"-wget\"]\n";
    let sys = setup_as("Air", config);
    assert_eq!(take(&sys, "wget", None, Some("here")).unwrap(), 0);
    let now = text(&sys);
    assert!(
        now.starts_with("[packages]\nformulae = [\"wget\"]\n"),
        "{now}"
    );
    assert!(
        now.contains("\"-wget\""),
        "Mini's \"-wget\" has been removed although shared still lists wget: {now}"
    );
    assert_eq!(now.matches("wget").count(), 2, "{now}");
    let sys = setup_as("Air", config);
    assert_eq!(take(&sys, "wget", None, None).unwrap(), 0);
    assert!(!text(&sys).contains("wget"), "{}", text(&sys));
}

#[test]
fn a_name_written_with_capitals_in_the_repo_is_found_in_any_spelling() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[packages]\nformulae = [\"Wget\"]\n",
    );
    assert_eq!(take(&sys, "wget", None, None).unwrap(), 0);
    assert!(!text(&sys).contains("Wget"), "{}", text(&sys));
}

#[test]
fn uv_and_cargo_tools_are_found_in_any_spelling() {
    let sys = setup_as(
        "Air",
        "[packages]\nuv = [\"Black\"]\ncargo = [\"cargo_edit\"]\n\n[machine.Air]\n",
    );
    assert_eq!(take(&sys, "black", None, None).unwrap(), 0);
    assert_eq!(take(&sys, "cargo-edit", None, None).unwrap(), 0);
    let now = text(&sys);
    assert!(
        !now.contains("Black") && !now.contains("cargo_edit"),
        "{now}"
    );
}

#[test]
fn an_exclusion_in_a_layer_removes_another_spelling() {
    let config = heimr::config::Config::parse(
        "[packages]\nformulae = [\"Ripgrep\"]\ncasks = [\"Stats\"]\nuv = [\"Black\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"-ripgrep\"]\ncasks = [\"-stats\"]\nuv = [\"-black\"]\n",
    )
    .unwrap();
    let d = config.desired_for("Air").unwrap();
    assert!(d.formulae.is_empty(), "{:?}", d.formulae);
    assert!(d.casks.is_empty());
    assert!(d.uv.is_empty(), "{:?}", d.uv);
}

#[test]
fn removing_the_last_listing_drops_an_exclusion_in_another_spelling() {
    let config = "[packages]\nformulae = [\"Ripgrep\"]\nvscode = [\"Ms.Python\"]\nuv = [\"Black\"]\ncargo = [\"cargo_edit\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"-ripgrep\"]\nvscode = [\"-ms.python\"]\nuv = [\"-black\"]\ncargo = [\"-cargo-edit\"]\n";
    let sys = setup_as("Air", config);
    for name in ["ripgrep", "ms.python", "black", "cargo-edit"] {
        assert_eq!(take(&sys, name, None, None).unwrap(), 0);
        assert!(
            !text(&sys).contains(&format!("\"-{name}\"")),
            "{}",
            text(&sys)
        );
    }
}

#[test]
fn an_exclusion_of_another_npm_package_stays() {
    let sys = setup_as(
        "Air",
        "[packages]\nnpm = [\"JSONStream\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nnpm = [\"-jsonstream\"]\n",
    );
    assert_eq!(take(&sys, "JSONStream", None, None).unwrap(), 0);
    assert!(text(&sys).contains("\"-jsonstream\""), "{}", text(&sys));
}

#[test]
fn remove_takes_every_spelling_from_the_layers_of_this_mac() {
    let config = "[packages]\nuv = [\"Black\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nuv = [\"black\"]\n\n[machine.Mini]\n\n[machine.Mini.packages]\nuv = [\"BLACK\"]\n";
    for name in ["black", "Black", "BLACK"] {
        let sys = setup_as("Air", config);
        let (ctx, mut state) = load_as(&sys, "Air");
        state.set("packages/uv/Black", "present".into());
        state.set("packages/uv/black", "present".into());
        let removal = Removal {
            name,
            kind: None,
            to: None,
        };
        assert_eq!(remove(&ctx, &mut state, removal).unwrap(), 0);
        let now = text(&sys);
        assert!(!now.contains("Black") && !now.contains("black"), "{now}");
        assert!(now.contains("BLACK"), "{now}");
        assert_eq!(state.get("packages/uv/Black"), None);
        assert_eq!(state.get("packages/uv/black"), None);
    }
    let sys = setup_as("Air", config);
    assert_eq!(take(&sys, "black", None, Some("shared")).unwrap(), 0);
    let now = text(&sys);
    assert!(!now.contains("Black") && now.contains("\"black\""), "{now}");
}

#[test]
fn removed_exclusions_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[packages]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n\n[machine.Air]\n\n[machine.Air.packages]\nappstore = [\"-Xcode\"]\n\n[machine.Mini]\n\n[machine.Mini.packages]\nappstore = [\"-497799835\"]\n",
    );
    take(&sys, "Xcode", None, None).unwrap();
    assert!(!text(&sys).contains("497799835"), "{}", text(&sys));
}

#[test]
fn remove_names_an_exclusion_as_the_file_had_it() {
    let out = printed!("removed_exclusions_scenario");
    for note in [
        "removed the exclusion -Xcode from machine:Air, which has nothing left to exclude",
        "removed the exclusion -497799835 from machine:Mini, which has nothing left to exclude",
    ] {
        assert!(out.contains(note), "{note}: {out}");
    }
}

#[test]
fn a_removed_package_is_forgotten_once_no_layer_of_this_mac_lists_it() {
    let sys = setup_as(
        "Air",
        "[packages]\nformulae = [\"jq\"]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"jq\"]\n",
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("packages/formula/jq", "present".into());
    let take = |state: &mut heimr::state::State, ctx: &heimr::ctx::Ctx, to: &str| {
        let removal = Removal {
            name: "jq",
            kind: None,
            to: Some(to),
        };
        remove(ctx, state, removal).unwrap();
    };
    take(&mut state, &ctx, "here");
    assert!(state.get("packages/formula/jq").is_some());
    take(&mut state, &ctx, "shared");
    assert!(state.get("packages/formula/jq").is_none());
}
