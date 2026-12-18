use crate::support::{load_as, setup_as, text};
use heimr::fake::FakeSystem;
use heimr::remove::{remove, Removal};
use heimr::ui::{NotFound, WrongUse};

const CONFIG: &str = "[packages]\nformulae = [\n  \"jq\", # json\n  \"ripgrep\",\n  \"hashicorp/tap/terraform\",\n]\ncasks = [\"docker\", \"jq\"]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"-ripgrep\", \"wget\"]\n\n[machine.Mini]\n\n[machine.Mini.packages]\nformulae = [\"htop\"]\n";

fn take(sys: &FakeSystem, name: &str, kind: Option<&str>, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, _) = load_as(sys, "Air");
    remove(&ctx, Removal { name, kind, to })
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
        "Mini's \"-wget\" is gone although shared still lists wget: {now}"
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
