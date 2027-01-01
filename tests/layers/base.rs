use crate::support::{
    child, dict, dock_export, int, load, load_as, printed, row_status, s, setup_as, text,
};
use heimr::base::{self, stamped, BASE_FILE};
use heimr::commands::{self, CaptureOptions, PlanOptions, StatusOptions};
use heimr::config::Desired;
use heimr::ctx::Ctx;
use heimr::edit::{self, DockPlace, Setting, Unsetting};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::remove::{remove, Removal};
use heimr::search::{add, AddOptions};
use heimr::tomlutil::Layer;
use heimr::ui::WrongUse;
use plist::Value;
use std::path::{Path, PathBuf};

const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";

const BASE: &str = "[packages]\nformulae = [\"jq\", \"wget\"]\nignore = [\"node\"]\n\n[defaults.\"dev.x\"]\nk = 1\nj = 1\n\n[apps.Notes]\ndomain = \"dev.notes\"\n\n[apps.Notes.values]\nsize = 3\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n";

const UNSET: Unsetting = Unsetting {
    domain: "dev.x",
    key: "k",
    host: false,
    app: None,
};

const TWO: &str = "[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\n\n[profile.dev]\n";

fn with_base(config: &str, base: &str) -> FakeSystem {
    let sys = setup_as("Air", config);
    put_base(&sys, &stamped(COMMIT, base));
    sys
}

fn put_base(sys: &FakeSystem, text: &str) {
    sys.add_file(&base_path(), text.as_bytes());
}

fn base_path() -> PathBuf {
    Path::new("/repo").join(BASE_FILE)
}

fn base_text(sys: &FakeSystem) -> String {
    sys.file_text(&base_path()).unwrap()
}

fn loaded(sys: &FakeSystem) -> anyhow::Result<Ctx<'_>> {
    Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
}

fn refused(sys: &FakeSystem) -> String {
    match loaded(sys) {
        Ok(_) => panic!("the configuration loads"),
        Err(e) => format!("{e:#}"),
    }
}

fn desired(sys: &FakeSystem, machine: &str) -> Desired {
    let (ctx, _) = load_as(sys, machine);
    ctx.desired
}

fn formulae(sys: &FakeSystem, machine: &str) -> Vec<String> {
    let mut names = desired(sys, machine).formulae;
    names.sort();
    names
}

fn value(sys: &FakeSystem, machine: &str, key: &str) -> Option<i64> {
    desired(sys, machine).defaults[&("dev.x".to_string(), false)]
        .get(key)
        .and_then(toml::Value::as_integer)
}

fn take(sys: &FakeSystem, name: &str, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    let removal = Removal {
        name,
        kind: None,
        to,
    };
    remove(&ctx, &mut state, removal)
}

fn give(sys: &FakeSystem, name: &str, to: &str) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = AddOptions::default().kind(Some("formula"));
    add(&ctx, &mut state, name, options, to).unwrap()
}

fn brew(sys: &FakeSystem, formulae: &[&str]) {
    let installed: Vec<String> = formulae
        .iter()
        .map(|n| {
            format!("{{\"name\":\"{n}\",\"full_name\":\"{n}\",\"installed\":[{{\"installed_on_request\":true}}]}}")
        })
        .collect();
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        format!("{{\"formulae\":[{}],\"casks\":[]}}", installed.join(",")),
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
}

fn capture(sys: &FakeSystem, area: &str, to: Option<&str>, moving: bool) {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default()
        .all(!moving)
        .move_in_sync(moving)
        .to(to)
        .yes(true);
    commands::capture_to(&ctx, &mut state, Some(area), None, options).unwrap();
}

#[test]
fn every_layer_overrides_the_base_and_the_base_fills_the_gaps() {
    let config = format!(
        "[defaults.\"dev.x\"]\nk = 2\n\n[packages]\nformulae = [\"gh\"]\n\n{TWO}\n[profile.dev.defaults.\"dev.x\"]\nk = 3\n\n[profile.dev.packages]\nformulae = [\"-wget\"]\n"
    );
    let sys = with_base(&config, BASE);
    assert_eq!(value(&sys, "Air", "k"), Some(3));
    assert_eq!(value(&sys, "Mini", "k"), Some(2));
    assert_eq!(value(&sys, "Air", "j"), Some(1));
    assert_eq!(formulae(&sys, "Air"), ["gh", "jq"]);
    assert_eq!(formulae(&sys, "Mini"), ["gh", "jq", "wget"]);
    let (ctx, _) = load(&sys);
    let chain = ctx.chain();
    assert_eq!(chain.first(), Some(&Layer::Base));
    assert_eq!(chain.get(1), Some(&Layer::Shared));
}

#[test]
fn a_repository_without_a_base_has_no_base_layer() {
    let sys = setup_as("Air", TWO);
    let (ctx, _) = load(&sys);
    assert!(!ctx.chain().contains(&Layer::Base));
    assert!(ctx.config.all_layers().iter().all(|(l, _)| l != "base"));
}

#[test]
fn shared_leaves_out_a_package_of_the_base_without_a_note() {
    let sys = with_base(
        &format!("[packages]\nformulae = [\"-jq\", \"-nope\"]\n\n{TWO}"),
        BASE,
    );
    assert_eq!(formulae(&sys, "Air"), ["wget"]);
    let (ctx, _) = load(&sys);
    let notes = commands::config_notes(&ctx).join("\n");
    assert!(!notes.contains("-jq"), "{notes}");
    assert!(notes.contains("-nope excludes nothing"), "{notes}");
}

#[test]
fn an_exclusion_in_the_base_itself_has_no_effect_and_says_so() {
    let sys = with_base(TWO, "[packages]\nformulae = [\"-jq\"]\n");
    let (ctx, _) = load(&sys);
    let notes = commands::config_notes(&ctx).join("\n");
    assert!(
        notes.contains("base: formulae -jq has no effect, because base is the first layer; shared, a profile or a machine writes -jq"),
        "{notes}"
    );
}

#[test]
fn a_base_with_a_section_that_grants_rights_or_needs_files_is_refused_by_name() {
    for section in [
        "automation",
        "remote",
        "trust",
        "requires",
        "heimr",
        "machine.Air",
        "profile.dev",
        "files",
        "terminal",
        "wallpaper",
        "defaults_whole",
        "sudo",
        "headless",
        "system",
        "manage",
        "settings",
        "tap",
        "capture",
        "nonsense",
    ] {
        let sys = with_base(TWO, &format!("[{section}]\n"));
        let why = refused(&sys);
        let name = section.split('.').next().unwrap();
        assert!(
            why.contains(&format!("{BASE_FILE} contains [{name}]")),
            "{section}: {why}"
        );
    }
    let sys = with_base(TWO, "[\"evil\\u001b[2Jname\"]\n");
    let why = refused(&sys);
    assert!(why.contains("base.toml contains [\"evil"), "{why}");
    assert!(!why.contains('\u{1b}'), "{why}");
    let sys = with_base(TWO, "requires = \"9\"\n");
    assert!(refused(&sys).contains("[requires]"), "{}", refused(&sys));
}

#[test]
fn a_base_that_is_broken_too_large_or_not_text_is_refused() {
    for (bytes, why) in [
        (b"[packages\n".to_vec(), "cannot parse base.toml"),
        (vec![b'#'; 5_000_000], "larger than the"),
        (b"# \xff\xfe\n".to_vec(), "base.toml is not UTF-8"),
        (b"packages = 3\n".to_vec(), "base.toml"),
        (
            b"[packages]\nformulae = \"jq\"\n".to_vec(),
            "cannot parse base.toml",
        ),
    ] {
        let sys = setup_as("Air", TWO);
        sys.add_file(&base_path(), &bytes);
        let said = refused(&sys);
        assert!(said.contains(why), "{why}: {said}");
    }
}

#[test]
fn a_base_behind_a_symbolic_link_or_a_folder_is_refused() {
    let sys = setup_as("Air", TWO);
    sys.add_symlink(&base_path(), b"[packages]\nformulae = [\"jq\"]\n");
    assert!(refused(&sys).contains("base.toml is a symbolic link"));
    let sys = setup_as("Air", TWO);
    sys.add_dir(&base_path());
    assert!(refused(&sys).contains("not a plain file"));
}

#[test]
fn check_reports_a_base_changed_by_hand_and_one_without_its_first_line() {
    let whole = stamped(COMMIT, BASE);
    let problems = |text: &str| {
        let sys = setup_as("Air", TWO);
        put_base(&sys, text);
        let (ctx, mut state) = load(&sys);
        let found = commands::problems(&ctx).unwrap().join("\n");
        let options = commands::ApplyOptions::default().yes(true);
        let applied = commands::apply(&ctx, &mut state, None, None, options);
        assert_eq!(applied.is_err(), !found.is_empty(), "{found}");
        found
    };
    assert_eq!(problems(&whole.replace('\n', "\r\n")), "");
    let changed = whole.replace("k = 1", "k = 7");
    assert!(problems(&changed).contains(
        "base.toml was changed after heimr projects update-base copied it from commit 0a1b2c3d4e;"
    ));
    assert!(problems(&format!("{whole}# more\n")).contains("was changed after"));
    for text in [
        BASE.to_string(),
        whole.replacen("sha256", "sha512", 1),
        whole.replacen(COMMIT, "HEAD", 1),
        whole.replacen(COMMIT, &COMMIT.to_uppercase(), 1),
        format!("\n{whole}"),
    ] {
        assert!(
            problems(&text).contains("base.toml does not start with the line"),
            "{text}"
        );
    }
}

#[test]
fn check_looks_for_unknown_keys_and_secrets_in_the_base_as_well() {
    let sys = with_base(
        TWO,
        "[dock]\nautohide = true\n\n[defaults.\"dev.x\"]\ntoken = \"ghp_0123456789abcdefghijklmnopqrstuvwxyz\"\n",
    );
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap().join("\n");
    assert!(
        found.contains("base.toml: dock.autohide: unknown key"),
        "{found}"
    );
    assert!(found.contains("base.toml:6: "), "{found}");
}

#[test]
fn a_tap_trusted_through_the_base_counts_like_one_in_heimr_toml() {
    let taps = "[packages]\ntaps = [{ name = \"acme/tap\", trusted = true }]\n";
    let sys = with_base(TWO, taps);
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.config.trust_claims(), ["acme/tap"]);
    let sys = setup_as("Air", &format!("{taps}\n{TWO}"));
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.config.trust_claims(), ["acme/tap"]);
}

#[test]
fn removing_a_package_of_the_base_writes_the_exclusion_into_the_chosen_layer() {
    for (to, section) in [
        (None, "[packages]\nformulae = [\"-jq\"]"),
        (Some("here"), "[machine.Air.packages]\nformulae = [\"-jq\"]"),
        (
            Some("profile:dev"),
            "[profile.dev.packages]\nformulae = [\"-jq\"]",
        ),
    ] {
        let sys = with_base(TWO, BASE);
        let before = base_text(&sys);
        assert_eq!(take(&sys, "jq", to).unwrap(), 0);
        assert!(text(&sys).contains(section), "{to:?}: {}", text(&sys));
        assert_eq!(formulae(&sys, "Air"), ["wget"], "{to:?}");
        assert_eq!(
            formulae(&sys, "Mini").contains(&"jq".to_string()),
            to.is_some(),
            "{to:?}"
        );
        let once = text(&sys);
        assert_eq!(take(&sys, "jq", to).unwrap(), 0);
        assert_eq!(text(&sys), once, "{to:?}");
        assert_eq!(base_text(&sys), before);
    }
}

#[test]
fn removing_a_package_that_shared_and_the_base_list_does_both() {
    let sys = with_base(
        &format!("[packages]\nformulae = [\"gh\", \"jq\"]\n\n{TWO}"),
        BASE,
    );
    assert_eq!(take(&sys, "jq", None).unwrap(), 0);
    let now = text(&sys);
    assert!(now.contains("formulae = [\"-jq\", \"gh\"]"), "{now}");
    assert_eq!(formulae(&sys, "Mini"), ["gh", "wget"]);
    let err = take(&sys, "jq", Some("base")).unwrap_err();
    assert!(
        err.to_string().contains("heimr writes nothing there"),
        "{err}"
    );
}

#[test]
fn adding_a_package_the_base_lists_changes_nothing_or_lifts_the_exclusion() {
    let sys = with_base(TWO, BASE);
    assert_eq!(give(&sys, "jq", "shared"), 0);
    assert_eq!(text(&sys), TWO);
    let sys = with_base(&format!("[packages]\nformulae = [\"-jq\"]\n\n{TWO}"), BASE);
    assert_eq!(give(&sys, "jq", "shared"), 0);
    assert!(!text(&sys).contains("jq"), "{}", text(&sys));
    assert!(formulae(&sys, "Mini").contains(&"jq".to_string()));
}

#[test]
fn adding_to_a_profile_works_when_shared_leaves_the_package_of_the_base_out() {
    let sys = with_base(&format!("[packages]\nformulae = [\"-jq\"]\n\n{TWO}"), BASE);
    assert_eq!(give(&sys, "jq", "profile:dev"), 0);
    let now = text(&sys);
    assert!(
        now.contains("[profile.dev.packages]\nformulae = [\"jq\"]"),
        "{now}"
    );
    assert!(formulae(&sys, "Air").contains(&"jq".to_string()));
    assert!(!formulae(&sys, "Mini").contains(&"jq".to_string()));
}

#[test]
fn capture_writes_what_differs_from_the_base_into_shared() {
    let sys = with_base(TWO, BASE);
    let before = base_text(&sys);
    sys.set_plist(
        "defaults export dev.x -",
        &dict(&[("k", int(5)), ("j", int(1))]),
    );
    capture(&sys, "defaults", None, false);
    let now = text(&sys);
    assert!(now.contains("[defaults.\"dev.x\"]\nk = 5\n"), "{now}");
    assert!(!now.contains("j = 1"), "{now}");
    assert_eq!(base_text(&sys), before);
    assert_eq!(value(&sys, "Mini", "k"), Some(5));

    let sys = with_base(TWO, BASE);
    sys.set_plist(
        "defaults export dev.x -",
        &dict(&[("k", int(5)), ("j", int(1))]),
    );
    capture(&sys, "defaults", Some("here"), false);
    assert_eq!(value(&sys, "Air", "k"), Some(5));
    assert_eq!(value(&sys, "Mini", "k"), Some(1));
}

#[test]
fn capture_of_a_package_removed_here_leaves_it_out_of_shared() {
    let sys = with_base(TWO, BASE);
    brew(&sys, &["wget", "jq"]);
    let (ctx, mut state) = load(&sys);
    let options = StatusOptions::default();
    commands::status(&ctx, &mut state, Some("packages"), None, options).unwrap();
    brew(&sys, &["wget", "gh"]);
    capture(&sys, "packages", None, false);
    let now = text(&sys);
    assert!(
        now.contains("[packages]\nformulae = [\"-jq\", \"gh\"]"),
        "{now}"
    );
    assert_eq!(formulae(&sys, "Air"), ["gh", "wget"]);
    assert_eq!(formulae(&sys, "Mini"), ["gh", "wget"]);

    brew(&sys, &["wget", "gh", "jq"]);
    capture(&sys, "packages", None, false);
    assert!(!text(&sys).contains("jq"), "{}", text(&sys));
    assert_eq!(formulae(&sys, "Air"), ["gh", "jq", "wget"]);
}

#[test]
fn a_move_leaves_the_base_alone() {
    let sys = with_base(TWO, BASE);
    let before = base_text(&sys);
    brew(&sys, &["jq", "wget"]);
    capture(&sys, "packages", Some("here"), true);
    assert_eq!(base_text(&sys), before);
    assert_eq!(formulae(&sys, "Air"), ["jq", "wget"]);
    assert_eq!(formulae(&sys, "Mini"), ["jq", "wget"]);
}

#[test]
fn a_value_of_the_base_can_be_set_and_reset_but_not_unset() {
    let sys = with_base(TWO, BASE);
    let before = base_text(&sys);
    let (ctx, mut state) = load(&sys);
    assert_eq!(edit::unset(&ctx, &mut state, UNSET).unwrap(), 4);
    let err = edit::unset_in(&ctx, &mut state, UNSET, Some("base"));
    assert!(err.is_err());
    assert_eq!(text(&sys), TWO);
    edit::set(&ctx, &mut state, Setting::new("dev.x", "k", "9"), None).unwrap();
    assert_eq!(value(&sys, "Mini", "k"), Some(9));
    let (ctx, mut state) = load(&sys);
    edit::unset(&ctx, &mut state, UNSET).unwrap();
    assert_eq!(value(&sys, "Mini", "k"), Some(1));
    let (ctx, mut state) = load(&sys);
    edit::reset(&ctx, &mut state, "dev.x", "j", Some("shared")).unwrap();
    assert!(text(&sys).contains("[defaults_reset]"), "{}", text(&sys));
    assert_eq!(value(&sys, "Mini", "j"), None);
    assert_eq!(base_text(&sys), before);
}

#[test]
fn unsetting_a_value_of_the_base_says_so_a_scenario() {
    if !child() {
        return;
    }
    let sys = with_base(TWO, BASE);
    let (ctx, mut state) = load(&sys);
    edit::unset(&ctx, &mut state, UNSET).unwrap();
}

#[test]
fn unsetting_a_value_of_the_base_names_the_base() {
    let out = printed!("unsetting_a_value_of_the_base_says_so_a_scenario");
    assert!(out.contains("it comes from base;"), "{out}");
    assert!(out.contains("remove it from the base"), "{out}");
}

#[test]
fn a_program_of_the_base_takes_its_values_from_every_layer() {
    let sys = with_base(&format!("{TWO}\n[apps.Notes.values]\nsize = 4\n"), BASE);
    let app = &desired(&sys, "Air").apps["Notes"];
    assert_eq!(app.domain, "dev.notes");
    assert_eq!(app.values["size"].as_integer(), Some(4));
    sys.set_plist(
        "defaults export dev.notes -",
        &dict(&[("size", int(7)), ("other", int(1))]),
    );
    capture(&sys, "apps", None, false);
    let now = text(&sys);
    assert!(now.contains("size = 7"), "{now}");
    assert!(!now.contains("domain"), "{now}");
}

#[test]
fn a_program_added_to_the_dock_keeps_the_ones_of_the_base() {
    let sys = with_base(TWO, BASE);
    let before = base_text(&sys);
    for app in ["Safari", "Mail"] {
        sys.add_dir(Path::new(&format!("/Applications/{app}.app")));
    }
    dock_export(&sys, &["/Applications/Safari.app"]);
    let (ctx, mut state) = load(&sys);
    let place = DockPlace::default();
    edit::dock_add(&ctx, &mut state, "/Applications/Mail.app", place, None).unwrap();
    assert_eq!(base_text(&sys), before);
    let left = desired(&sys, "Mini").dock.unwrap().left.unwrap();
    assert_eq!(left, ["/Applications/Safari.app", "/Applications/Mail.app"]);
    let (ctx, mut state) = load(&sys);
    edit::dock_remove(&ctx, &mut state, "Safari", None).unwrap();
    let left = desired(&sys, "Mini").dock.unwrap().left.unwrap();
    assert_eq!(left, ["/Applications/Mail.app"]);
    assert_eq!(base_text(&sys), before);
}

#[test]
fn no_command_takes_the_base_as_its_target() {
    let sys = with_base(TWO, BASE);
    let before = (text(&sys), base_text(&sys));
    let (ctx, mut state) = load(&sys);
    let to = Some("base");
    let place = DockPlace::default();
    let app = "/Applications/Mail.app";
    let kind = AddOptions::default().kind(Some("formula"));
    let options = CaptureOptions::default().all(true).to(to).yes(true);
    let answers = [
        edit::set(&ctx, &mut state, Setting::new("dev.x", "k", "9"), to),
        edit::unset_in(&ctx, &mut state, UNSET, to),
        edit::reset(&ctx, &mut state, "dev.x", "k", to),
        edit::dock_add(&ctx, &mut state, app, place, to),
        edit::dock_remove(&ctx, &mut state, "Safari", to),
        edit::files_add(
            &ctx,
            &mut state,
            "~/.zshrc",
            edit::FileOptions::default(),
            to,
        ),
        add(&ctx, &mut state, "gh", kind, "base"),
        remove(
            &ctx,
            &mut state,
            Removal {
                name: "jq",
                kind: None,
                to,
            },
        ),
        commands::capture_to(&ctx, &mut state, Some("defaults"), None, options),
    ];
    for (i, answer) in answers.into_iter().enumerate() {
        let err = answer.unwrap_err();
        assert!(err.downcast_ref::<WrongUse>().is_some(), "{i}: {err}");
        assert!(
            err.to_string().contains("use --to shared for this one"),
            "{i}: {err}"
        );
    }
    assert_eq!((text(&sys), base_text(&sys)), before);
}

#[test]
fn a_profile_or_machine_called_base_stays_an_ordinary_one() {
    let config = "[machine.Air]\nprofiles = [\"base\"]\n\n[profile.base.defaults.\"dev.x\"]\nk = 6\n\n[machine.base]\n\n[machine.Mini]\n";
    let sys = with_base(config, BASE);
    assert_eq!(value(&sys, "Air", "k"), Some(6));
    let (ctx, mut state) = load(&sys);
    let setting = Setting::new("dev.x", "k", "8");
    edit::set(&ctx, &mut state, setting, Some("profile:base")).unwrap();
    assert_eq!(value(&sys, "Air", "k"), Some(8));
    assert_eq!(value(&sys, "Mini", "k"), Some(1));
}

#[test]
fn status_compares_the_values_of_the_base() {
    let sys = with_base(TWO, BASE);
    sys.set_plist(
        "defaults export dev.x -",
        &dict(&[("k", int(1)), ("j", int(2))]),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/dev.x/k"), Status::InSync);
    assert_eq!(row_status(&rows, "defaults/dev.x/j"), Status::New);
}

#[test]
fn diff_and_plan_name_the_base_a_scenario() {
    if !child() {
        return;
    }
    let changed = stamped(COMMIT, BASE).replace("j = 1", "j = 3");
    let sys = setup_as("Air", &format!("{TWO}\n[defaults.\"dev.x\"]\nk = 4\n"));
    put_base(&sys, &changed);
    sys.set_plist(
        "defaults export dev.x -",
        &Value::Dictionary(Default::default()),
    );
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("defaults"), None).unwrap();
    let options = PlanOptions::default().all(true);
    commands::plan(&ctx, &mut state, Some("defaults"), None, options).unwrap();
}

#[test]
fn diff_names_the_layer_a_value_comes_from_and_plan_warns_about_a_changed_base() {
    let out = printed!("diff_and_plan_name_the_base_a_scenario");
    let (j, k) = out.split_at(out.find("defaults dev.x k").unwrap());
    assert!(j.contains("layer  base all Macs"), "{out}");
    assert!(k.contains("layer  shared all Macs"), "{out}");
    assert!(out.contains("base.toml was changed after"), "{out}");
}

#[test]
fn the_first_line_of_a_copy_names_its_commit_and_covers_the_rest() {
    let copy = stamped(COMMIT, "\u{feff}[dock]\r\n");
    assert!(copy.ends_with("\n[dock]\n"), "{copy:?}");
    let parsed = base::Base::parse(&copy).unwrap();
    assert_eq!(parsed.commit(), Some(COMMIT));
    assert_eq!(parsed.problem(), None);
}

#[test]
fn the_example_of_a_base_uses_every_section_it_names_and_passes_check() {
    let example = include_str!("../../examples/base/base.toml");
    let sys = with_base(TWO, example);
    let (ctx, _) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
    let doc: toml_edit::DocumentMut = example.parse().unwrap();
    for section in base::SECTIONS {
        let left_out = matches!(
            section,
            "defaults_host" | "defaults_reset" | "defaults_host_reset"
        );
        assert_eq!(doc.contains_key(section), !left_out, "{section}");
    }
    assert!(!desired(&sys, "Mini").apps["Stats"].values.is_empty());
}

#[test]
fn every_kind_of_package_from_the_base_can_be_left_out() {
    let base = "[packages]\nformulae = [\"hashicorp/tap/terraform\"]\ncasks = [{ name = \"element\", appdir = \"/Applications/Chat\" }]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\ntaps = [\"acme/tap\"]\nuv = [\"ruff\"]\n";
    let sys = with_base(TWO, base);
    for name in ["terraform", "Element", "xcode", "acme/tap", "ruff"] {
        assert_eq!(take(&sys, name, None).unwrap(), 0, "{name}");
        let once = text(&sys);
        assert_eq!(take(&sys, name, None).unwrap(), 0, "{name}");
        assert_eq!(text(&sys), once, "{name}");
    }
    let d = desired(&sys, "Mini");
    assert!(d.formulae.is_empty() && d.casks.is_empty(), "{d:?}");
    assert!(d.appstore.is_empty() && d.uv.is_empty(), "{d:?}");
    assert!(d.taps.iter().all(|t| t.name != "acme/tap"), "{d:?}");
}

const STATS: &str = "[apps.Stats]\ndomain = \"dev.stats\"\n";

fn stats(value: &str) -> String {
    format!("{STATS}\n[apps.Stats.values]\nk = {value}\n")
}

const IN_DEFAULTS: &str = "[defaults.\"dev.stats\"]\nk = 1\n";

const IN_RESETS: &str = "[defaults_reset]\n\"dev.stats\" = [\"k\"]\n";

fn applied(sys: &FakeSystem) -> Vec<String> {
    let before = sys.calls().len();
    let (ctx, mut state) = load(sys);
    let options = commands::ApplyOptions::default().yes(true).all(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let changes = |c: &&String| c.starts_with("defaults write") || c.starts_with("defaults delete");
    sys.calls()[before..]
        .iter()
        .filter(changes)
        .cloned()
        .collect()
}

#[test]
fn the_project_decides_a_key_whatever_section_it_and_the_base_use() {
    let app = stats("7");
    let own = IN_DEFAULTS.replace("k = 1", "k = 7");
    for (project, base, wanted) in [
        (&app, IN_DEFAULTS, "defaults write dev.stats k -int 7"),
        (&app, IN_RESETS, "defaults write dev.stats k -int 7"),
        (&own, &stats("1"), "defaults write dev.stats k -int 7"),
        (&own, IN_RESETS, "defaults write dev.stats k -int 7"),
        (
            &IN_RESETS.to_string(),
            &stats("1"),
            "defaults delete dev.stats k",
        ),
        (
            &IN_RESETS.to_string(),
            IN_DEFAULTS,
            "defaults delete dev.stats k",
        ),
    ] {
        let config = format!("[machine.Air]\n\n[machine.Mini]\n\n{project}");
        let sys = with_base(&config, base);
        sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
        let (ctx, _) = load(&sys);
        assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
        assert_eq!(applied(&sys), [wanted], "{project}\n{base}");
        assert_eq!(applied(&sys), Vec::<String>::new(), "{project}\n{base}");
        let (ctx, mut state) = load(&sys);
        for area in ["defaults", "apps"] {
            let options = StatusOptions::default();
            let code = commands::status(&ctx, &mut state, Some(area), None, options).unwrap();
            assert_eq!(code, 0, "{project}\n{base}");
        }
    }
}

#[test]
fn a_profile_decides_over_the_base_only_on_the_macs_that_use_it() {
    let config = format!("{TWO}\n[profile.dev.apps.Stats]\ndomain = \"dev.stats\"\n\n[profile.dev.apps.Stats.values]\nk = 7\n");
    let sys = with_base(&config, IN_DEFAULTS);
    let key = ("dev.stats".to_string(), false);
    assert!(!desired(&sys, "Air").defaults.contains_key(&key));
    assert_eq!(
        desired(&sys, "Mini").defaults[&key]["k"].as_integer(),
        Some(1)
    );
}

#[test]
fn the_sections_for_look_dock_and_menu_bar_count_as_well() {
    let global = "[defaults.NSGlobalDomain]\nAppleAccentColor = 4\nother = 1\n";
    let look = "[appearance]\naccent = \"red\"\n";
    let d = desired(&with_base(&format!("{TWO}\n{look}"), global), "Mini");
    let single = &d.defaults[&("NSGlobalDomain".to_string(), false)];
    assert!(!single.contains_key("AppleAccentColor"), "{single:?}");
    assert!(single.contains_key("other"), "{single:?}");
    let d = desired(&with_base(&format!("{TWO}\n{global}"), look), "Mini");
    assert!(d.appearance.is_empty(), "{d:?}");

    let list = "[defaults.\"com.apple.dock\"]\npersistent-apps = []\ntilesize = 40\n";
    let dock = "[dock]\nleft = [\"/Applications/Safari.app\"]\n";
    let d = desired(&with_base(&format!("{TWO}\n{dock}"), list), "Mini");
    let single = &d.defaults[&("com.apple.dock".to_string(), false)];
    assert!(!single.contains_key("persistent-apps"), "{single:?}");
    assert!(single.contains_key("tilesize"), "{single:?}");
    let d = desired(&with_base(&format!("{TWO}\n{list}"), dock), "Mini");
    assert_eq!(d.dock, None);

    let extras = "[defaults.\"com.apple.systemuiserver\"]\nmenuExtras = []\n";
    let bar = "[menubar]\nhide_extras = [\"Clock\"]\n";
    let d = desired(&with_base(&format!("{TWO}\n{bar}"), extras), "Mini");
    assert!(d.defaults.is_empty(), "{d:?}");
    let d = desired(&with_base(&format!("{TWO}\n{extras}"), bar), "Mini");
    assert!(d.hide_extras.is_empty(), "{d:?}");
}

#[test]
fn a_project_that_switches_by_the_time_of_day_drops_the_look_of_the_base() {
    let auto = "[appearance]\nauto_switch = true\n";
    let style = "AppleInterfaceStyle";
    for base in [
        "[appearance]\ndark = true\naccent = \"red\"\n".to_string(),
        format!(
            "[appearance]\naccent = \"red\"\n\n[defaults.NSGlobalDomain]\n{style} = \"Dark\"\n"
        ),
        format!(
            "[appearance]\naccent = \"red\"\n\n[defaults_reset]\nNSGlobalDomain = [\"{style}\"]\n"
        ),
    ] {
        let look = |config: &str| {
            let d = desired(&with_base(config, &base), "Mini");
            assert!(d.appearance.contains_key("accent"), "{d:?}");
            let global = ("NSGlobalDomain".to_string(), false);
            d.appearance.contains_key("dark")
                || d.defaults
                    .get(&global)
                    .is_some_and(|v| v.contains_key(style))
                || d.defaults_reset.contains_key("NSGlobalDomain")
        };
        assert!(!look(&format!("{TWO}\n{auto}")), "{base}");
        assert!(look(&format!("{TWO}\n{auto}dark = false\n")), "{base}");
        assert!(look(&format!("{TWO}\n[appearance]\nauto_switch = false\n")));
        assert!(look(TWO), "{base}");
    }
}

#[test]
fn the_project_can_set_and_reset_a_key_the_base_has_in_another_section() {
    let config = format!("{TWO}\n{STATS}");
    let sys = with_base(&config, IN_RESETS);
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load(&sys);
    let setting = Setting::new("Stats", "k", "7").app(Some("Stats"));
    edit::set(&ctx, &mut state, setting, None).unwrap();
    assert_eq!(applied(&sys), ["defaults write dev.stats k -int 7"]);

    let sys = with_base(TWO, &stats("1"));
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load(&sys);
    edit::reset(&ctx, &mut state, "dev.stats", "k", None).unwrap();
    assert!(text(&sys).contains("[defaults_reset]"), "{}", text(&sys));
    assert_eq!(applied(&sys), ["defaults delete dev.stats k"]);
    assert_eq!(applied(&sys), Vec::<String>::new());
}

#[test]
fn a_value_and_a_reset_inside_heimr_toml_are_still_refused() {
    let config = format!("{TWO}\n[machine.Mini.apps.Stats.values]\nk = 2\n");
    let sys = with_base(&config, STATS);
    let (ctx, mut state) = load(&sys);
    let err = edit::reset(&ctx, &mut state, "dev.stats", "k", None).unwrap_err();
    assert!(format!("{err:#}").contains("--to machine:Mini"), "{err:#}");
}

const APP_VALUE: Unsetting = Unsetting {
    domain: "Stats",
    key: "k",
    host: false,
    app: Some("Stats"),
};

#[test]
fn what_the_base_says_after_an_unset_a_scenario() {
    if !child() {
        return;
    }
    let sys = with_base(&format!("{TWO}\n{}", stats("7")), IN_DEFAULTS);
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(7))]));
    applied(&sys);
    let (ctx, mut state) = load(&sys);
    edit::unset(&ctx, &mut state, APP_VALUE).unwrap();
    let (ctx, mut state) = load(&sys);
    let options = StatusOptions::default().show_all(true);
    commands::status(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    heimr::ui::flush_hints();
    let sys = with_base(&format!("{TWO}\n{IN_RESETS}"), &stats("1"));
    let (ctx, mut state) = load(&sys);
    edit::unset(&ctx, &mut state, APP_VALUE).unwrap();
    let sys = with_base(TWO, &stats("1"));
    let (ctx, mut state) = load(&sys);
    edit::unset(&ctx, &mut state, APP_VALUE).unwrap();
    let sys = with_base(TWO, "[defaults_host.\"dev.x\"]\nk = 1\n");
    let (ctx, mut state) = load(&sys);
    let host = Unsetting {
        host: true,
        ..UNSET
    };
    edit::unset(&ctx, &mut state, host).unwrap();
}

#[test]
fn unset_names_what_the_base_brings_back_and_only_ways_that_work() {
    let out = printed!("what_the_base_says_after_an_unset_a_scenario");
    for said in [
        "[defaults] in base still decides it, so this Mac gets 1",
        "because [defaults_reset] decides over it",
        "`heimr reset dev.stats k` lets this repository delete the key",
        "`heimr reset dev.x k --host` lets this repository delete the key",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
    assert!(!out.contains("no longer managed"), "{out}");
    assert!(!out.contains("heimr capture"), "{out}");
    assert_eq!(out.matches("it comes from base;").count(), 2, "{out}");
    assert_eq!(out.matches("heimr reset").count(), 2, "{out}");
}

#[test]
fn a_key_taken_back_by_undo_still_waits_after_an_unset() {
    let sys = with_base(&format!("{TWO}\n{}", stats("9")), IN_DEFAULTS);
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(7))]));
    let (ctx, mut state) = load(&sys);
    let key = |text: &str| {
        let rows = commands::collect(
            &ctx,
            &heimr::state::State::empty(&ctx.state_path),
            None,
            None,
        );
        let keys: Vec<String> = rows.unwrap().iter().map(|r| r.entry.key()).collect();
        assert!(keys.contains(&text.to_string()), "{keys:?}");
        text.to_string()
    };
    let from = key("apps/Stats/k");
    state.set(&from, "i:7".into());
    state.take_back(&from, "i:9".into());
    edit::unset(&ctx, &mut state, APP_VALUE).unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(state.get("defaults/dev.stats/k"), Some("i:7"));
    assert_eq!(rows[0].status, Status::Conflict);
    assert_eq!(state.taken_back(&from), None);
}

#[test]
fn a_value_taken_back_by_undo_waits_when_the_project_moves_it_to_another_section() {
    let sys = with_base(&format!("{TWO}\n{}", stats("1")), IN_DEFAULTS);
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(7))]));
    let (ctx, mut state) = load(&sys);
    state.set(SINGLE_KEY, "i:7".into());
    state.take_back(SINGLE_KEY, "i:1".into());
    state.save(ctx.sys).unwrap();
    for round in 1..=2 {
        assert_eq!(stats_status(&sys, APP_KEY), Status::Capture, "{round}");
        assert_eq!(applied_unasked(&sys), Vec::<String>::new(), "{round}");
        let (ctx, mut state) = load(&sys);
        commands::status(&ctx, &mut state, None, None, StatusOptions::default()).unwrap();
    }
    assert_eq!(load(&sys).1.taken_back(APP_KEY), Some("i:1"));
}

#[test]
fn notes_about_a_key_in_two_places_stay_within_one_file() {
    let doubled = |config: &str, base: &str| {
        let sys = with_base(&format!("{TWO}\n{config}"), base);
        let (ctx, _) = load(&sys);
        commands::config_notes(&ctx)
            .iter()
            .any(|n| n.contains("is also set under [apps.Stats.values]"))
    };
    assert!(!doubled(&stats("1"), IN_DEFAULTS));
    assert!(!doubled(IN_RESETS, &stats("1")));
    assert!(doubled(&format!("{}\n{IN_DEFAULTS}", stats("1")), ""));
    assert!(doubled("", &format!("{}\n{IN_RESETS}", stats("1"))));
}

#[test]
fn a_list_of_the_base_is_not_looked_for_in_heimr_toml() {
    let sys = with_base(TWO, "[defaults.\"dev.x\"]\nlist = [1, 2]\n");
    let (ctx, mut state) = load(&sys);
    let failure = |ty: Option<&'static str>| {
        let (ctx, mut state) = load(&sys);
        let setting = Setting::new("dev.x", "list", "5").ty(ty);
        edit::set(&ctx, &mut state, setting, None)
    };
    let err = failure(None).unwrap_err();
    assert!(err.is::<WrongUse>(), "{err}");
    let err = format!("{err:#}");
    assert!(
        err.contains("base.toml holds a list or a table for list"),
        "{err}"
    );
    assert!(
        err.contains("under [defaults.\"dev.x\"] in heimr.toml"),
        "{err}"
    );
    let held = dict(&[("list", Value::Array(vec![int(1)]))]);
    sys.set_plist("defaults export dev.x -", &held);
    let err = failure(None).unwrap_err();
    assert!(err.is::<WrongUse>(), "{err}");
    let way = "base.toml has `list`, so write one under [defaults.\"dev.x\"]";
    assert!(err.to_string().contains(way), "{err}");
    sys.set_plist("defaults export dev.x -", &dict(&[]));
    assert_eq!(failure(Some("int")).unwrap(), 0);
    let own = Setting::new("dev.x", "list", "6");
    edit::set(&ctx, &mut state, own, None).unwrap();
}

#[test]
fn a_base_with_other_capital_letters_in_its_name_is_refused() {
    let sys = setup_as("Air", TWO);
    let other = Path::new("/repo/Base.toml");
    sys.add_file(other, stamped(COMMIT, BASE).as_bytes());
    let why = refused(&sys);
    assert!(
        why.contains("Base.toml has to be called base.toml"),
        "{why}"
    );
}

const TERMINAL: &str = "defaults export com.apple.Terminal -";

fn terminal_file(sys: &FakeSystem, keys: &[(&str, &str)]) {
    let named: Vec<(&str, Value)> = keys.iter().map(|(k, v)| (*k, s(v))).collect();
    let xml = heimr::plistutil::to_xml(&dict(&named)).unwrap();
    sys.add_file(Path::new("/repo/files/t.plist"), &xml);
}

fn terminal_base(section: &str) -> String {
    let keys = "\"Startup Window Settings\" = \"Basic\"\n\"Default Window Settings\" = \"Basic\"\n";
    format!("{section}\n{keys}")
}

#[test]
fn a_terminal_file_of_the_project_decides_the_keys_it_has() {
    let config = format!("{TWO}\n[terminal]\nplist = \"files/t.plist\"\n");
    let app = "[apps.Terminal]\ndomain = \"com.apple.Terminal\"\n\n[apps.Terminal.values]";
    for section in ["[defaults.\"com.apple.Terminal\"]", app] {
        let sys = with_base(&config, &terminal_base(section));
        terminal_file(&sys, &[("Startup Window Settings", "Pro")]);
        sys.set_plist(TERMINAL, &dict(&[]));
        assert_eq!(
            applied(&sys),
            ["defaults write com.apple.Terminal Default Window Settings -string Basic"]
        );
        let mac = |key: &str| {
            heimr::areas::defaults::read_domain(&sys, "com.apple.Terminal", false)
                .get(key)
                .and_then(Value::as_string)
                .map(String::from)
        };
        assert_eq!(mac("Startup Window Settings").as_deref(), Some("Pro"));
        let (ctx, mut state) = load(&sys);
        for area in ["defaults", "apps", "terminal"] {
            let options = StatusOptions::default();
            let code = commands::status(&ctx, &mut state, Some(area), None, options).unwrap();
            assert_eq!(code, 0, "{section} {area}");
        }
    }
}

#[test]
fn a_terminal_file_that_cannot_be_read_decides_nothing() {
    for rel in ["files/t.plist", "../t.plist", ".git/t.plist"] {
        let config = format!("{TWO}\n[terminal]\nplist = \"{rel}\"\n");
        let sys = with_base(&config, &terminal_base("[defaults.\"com.apple.Terminal\"]"));
        sys.add_file(Path::new("/repo/files/t.plist"), b"no plist");
        terminal_at(&sys, rel);
        let single = &desired(&sys, "Air").defaults[&("com.apple.Terminal".to_string(), false)];
        assert_eq!(single.len(), 2, "{rel}: {single:?}");
    }
}

fn terminal_at(sys: &FakeSystem, rel: &str) {
    if rel != "files/t.plist" {
        let xml = heimr::plistutil::to_xml(&dict(&[("Startup Window Settings", s("Pro"))]));
        sys.add_file(&Path::new("/repo").join(rel), &xml.unwrap());
    }
}

#[test]
fn check_names_a_terminal_key_that_stands_in_two_places_of_heimr_toml() {
    let config = format!(
        "{TWO}\n[terminal]\nplist = \"files/t.plist\"\n\n{}",
        terminal_base("[defaults.\"com.apple.Terminal\"]")
    );
    let sys = setup_as("Air", &config);
    terminal_file(&sys, &[("Startup Window Settings", "Pro")]);
    let (ctx, _) = load(&sys);
    let notes = commands::config_notes(&ctx).join("\n");
    let named = |key: &str| {
        notes.contains(&format!(
            "com.apple.Terminal {key} is managed by [terminal] as well"
        ))
    };
    assert!(named("Startup Window Settings"), "{notes}");
    assert!(!named("Default Window Settings"), "{notes}");
}

fn stats_status(sys: &FakeSystem, key: &str) -> Status {
    let (ctx, state) = load(sys);
    row_status(&commands::collect(&ctx, &state, None, None).unwrap(), key)
}

fn applied_unasked(sys: &FakeSystem) -> Vec<String> {
    let before = sys.calls().len();
    let (ctx, mut state) = load(sys);
    let options = commands::ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let writes = |c: &&String| c.starts_with("defaults write") || c.starts_with("defaults delete");
    sys.calls()[before..]
        .iter()
        .filter(writes)
        .cloned()
        .collect()
}

const APP_KEY: &str = "apps/Stats/k";
const SINGLE_KEY: &str = "defaults/dev.stats/k";

#[test]
fn a_mac_takes_a_change_of_the_project_to_a_value_it_got_under_another_section() {
    let own = |k: &str| IN_DEFAULTS.replace("k = 1", k);
    for (base, before, after, key, wanted) in [
        (
            &stats("1"),
            "",
            IN_RESETS,
            SINGLE_KEY,
            "defaults delete dev.stats k",
        ),
        (
            &stats("1"),
            "",
            &own("k = 5"),
            SINGLE_KEY,
            "defaults write dev.stats k -int 5",
        ),
        (
            &IN_RESETS.to_string(),
            STATS,
            &stats("5"),
            APP_KEY,
            "defaults write dev.stats k -int 5",
        ),
        (
            &stats("1"),
            &own("k = 5"),
            "",
            APP_KEY,
            "defaults write dev.stats k -int 1",
        ),
    ] {
        for between in ["", "settle", "status"] {
            let sys = with_base(&format!("{TWO}\n{before}"), base);
            sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
            assert_eq!(applied(&sys).len(), 1, "{before}");
            let config = format!("{TWO}\n{after}");
            sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
            assert_eq!(stats_status(&sys, key), Status::Apply, "{after}\n{base}");
            let (ctx, mut state) = load(&sys);
            match between {
                "settle" => commands::settle(&ctx, &mut state, None).unwrap(),
                "status" => {
                    let options = StatusOptions::default();
                    commands::status(&ctx, &mut state, None, None, options).unwrap();
                }
                _ => {}
            }
            assert_eq!(stats_status(&sys, key), Status::Apply, "{after}\n{base}");
            assert_eq!(applied_unasked(&sys), [wanted], "{after}\n{base}");
            assert_eq!(stats_status(&sys, key), Status::InSync, "{after}\n{base}");
        }
    }
}

#[test]
fn a_value_changed_on_the_mac_is_no_plain_apply_after_a_change_of_section() {
    let sys = with_base(TWO, &stats("1"));
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
    applied(&sys);
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(9))]));
    let config = format!("{TWO}\n{}", IN_DEFAULTS.replace("k = 1", "k = 5"));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert_eq!(stats_status(&sys, SINGLE_KEY), Status::Conflict);
    assert_eq!(applied_unasked(&sys), Vec::<String>::new());
}

const LOOK_KEY: &str = "appearance/scrollbars";

fn scrollbars(sys: &FakeSystem, value: &str) {
    let look = dict(&[("AppleShowScrollBars", s(value))]);
    sys.set_plist("defaults export NSGlobalDomain -", &look);
}

fn pulled(sys: &FakeSystem, config: &str) {
    let (ctx, mut state) = load(sys);
    commands::settle(&ctx, &mut state, None).unwrap();
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

#[test]
fn a_look_of_the_base_comes_back_once_the_project_drops_its_own_value() {
    let sys = with_base(TWO, "[appearance]\nscrollbars = \"Always\"\n");
    scrollbars(&sys, "Always");
    let own = "[defaults.NSGlobalDomain]\nAppleShowScrollBars = \"WhenScrolling\"\n";
    let write = |v: &str| format!("defaults write NSGlobalDomain AppleShowScrollBars -string {v}");
    pulled(&sys, &format!("{TWO}\n{own}"));
    assert_eq!(applied_unasked(&sys), [write("WhenScrolling")]);
    pulled(&sys, TWO);
    assert_eq!(stats_status(&sys, LOOK_KEY), Status::Apply);
    assert_eq!(applied_unasked(&sys), [write("Always")]);
    assert_eq!(stats_status(&sys, LOOK_KEY), Status::InSync);
}

#[test]
fn a_value_set_again_after_a_capture_of_its_absence_stays() {
    for undone in [false, true] {
        let sys = with_base(TWO, &stats("1"));
        let on_mac = |k: Option<i64>| {
            let pairs: Vec<_> = k.map(|k| ("k", int(k))).into_iter().collect();
            sys.set_plist("defaults export dev.stats -", &dict(&pairs));
        };
        on_mac(None);
        applied(&sys);
        if undone {
            let (ctx, mut state) = load(&sys);
            let options = commands::UndoOptions::default().yes(true);
            commands::undo(&ctx, &mut state, None, None, options).unwrap();
        }
        on_mac(None);
        capture(&sys, "apps", None, false);
        assert_eq!(stats_status(&sys, SINGLE_KEY), Status::InSync);
        on_mac(Some(1));
        assert_eq!(stats_status(&sys, SINGLE_KEY), Status::Capture);
        assert_eq!(applied_unasked(&sys), Vec::<String>::new());
        pulled(&sys, &text(&sys));
        let (_, state) = load(&sys);
        assert_eq!(state.get(SINGLE_KEY), Some("<absent>"));
        assert_eq!(state.taken_back(SINGLE_KEY), None);
    }
}

#[test]
fn without_a_base_another_section_stays_a_new_entry() {
    let sys = setup_as("Air", &format!("{TWO}\n{}", stats("1")));
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
    applied(&sys);
    let config = format!("{TWO}\n{STATS}\n{}", IN_DEFAULTS.replace("k = 1", "k = 5"));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert_eq!(stats_status(&sys, SINGLE_KEY), Status::New);
}

const DECIDES_ONLY: &str = "[machine.Air]\ncontrol = true\n\n[machine.Mini]\n";

const SINGLE: Unsetting = Unsetting {
    domain: "dev.stats",
    key: "k",
    host: false,
    app: None,
};

#[test]
fn what_an_unset_says_on_a_mac_that_only_controls_a_scenario() {
    if !child() {
        return;
    }
    let own = IN_DEFAULTS.replace("k = 1", "k = 3");
    for (project, base) in [
        (&own, &stats("1")),
        (&own, &IN_DEFAULTS.to_string()),
        (&own, &IN_RESETS.to_string()),
        (&own, &String::new()),
        (&format!("{STATS}\n{IN_RESETS}"), &stats("1")),
    ] {
        let sys = with_base(&format!("{DECIDES_ONLY}\n{project}"), base);
        let (ctx, mut state) = load(&sys);
        let what = if project.contains("defaults_reset") {
            APP_VALUE
        } else {
            SINGLE
        };
        edit::unset(&ctx, &mut state, what).unwrap();
        heimr::ui::flush_hints();
    }
}

#[test]
fn an_unset_on_a_mac_that_only_controls_speaks_of_the_other_macs() {
    let out = printed!("what_an_unset_says_on_a_mac_that_only_controls_a_scenario");
    for said in [
        "[apps.Stats.values] in base still decides it, so the Macs that use it get 1",
        "base still sets it, so the Macs that use it get 1",
        "base still resets it, so the key must be absent on the Macs that use it",
        "the key is no longer managed; the Macs keep their values",
        "base sets it, but the Macs that use it do not receive that value",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }
    let why = "Air only controls the other Macs of this repository";
    assert_eq!(out.matches(why).count(), 3, "{out}");
    for wrong in ["this Mac receives", "this Mac does", "heimr plan"] {
        assert!(!out.contains(wrong), "{wrong}: {out}");
    }
}

#[test]
fn capture_records_a_reset_for_a_program_value_of_the_base() {
    for base in [&stats("1"), IN_DEFAULTS] {
        let own = if base == IN_DEFAULTS {
            stats("2")
        } else {
            String::new()
        };
        let sys = with_base(&format!("{TWO}\n{own}"), base);
        sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
        applied(&sys);
        sys.set_plist("defaults export dev.stats -", &dict(&[]));
        assert_eq!(stats_status(&sys, APP_KEY), Status::Capture);
        capture(&sys, "apps", None, false);
        let now = text(&sys);
        assert!(
            now.contains("[defaults_reset]\n\"dev.stats\" = [\"k\"]"),
            "{now}"
        );
        assert!(!now.contains("k = 2"), "{now}");
        assert_eq!(stats_status(&sys, SINGLE_KEY), Status::InSync);
        assert_eq!(applied(&sys), Vec::<String>::new());
        assert_eq!(base_text(&sys), stamped(COMMIT, base));
    }
}

#[test]
fn a_reset_that_would_undo_the_value_of_another_mac_goes_to_this_one_only() {
    let other = "[machine.Mini.apps.Stats.values]\nk = 5\n";
    let config = format!("{TWO}\n{other}");
    let sys = with_base(&config, &stats("1"));
    sys.set_plist("defaults export dev.stats -", &dict(&[("k", int(3))]));
    applied(&sys);
    sys.set_plist("defaults export dev.stats -", &dict(&[]));
    capture(&sys, "apps", None, false);
    assert_eq!(text(&sys), config);
    capture(&sys, "apps", Some("here"), false);
    let now = text(&sys);
    assert!(
        now.contains("[machine.Air.defaults_reset]\n\"dev.stats\" = [\"k\"]"),
        "{now}"
    );
    assert!(now.contains(other), "{now}");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
    assert_eq!(stats_status(&sys, SINGLE_KEY), Status::InSync);
}
