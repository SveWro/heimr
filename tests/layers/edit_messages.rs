use crate::support::{child, dict, int, load_as, printed, setup_as, text};
use heimr::edit::{self, FileOptions, Setting, Unsetting};
use heimr::fake::FakeSystem;
use heimr::remove::{remove, Removal};
use heimr::search::AddOptions;
use heimr::ui;
use std::path::Path;

fn unset(sys: &FakeSystem, app: Option<&str>, to: &str) {
    let (ctx, mut state) = load_as(sys, "Air");
    let what = Unsetting {
        domain: app.unwrap_or("dev.t"),
        key: "k",
        host: false,
        app,
    };
    assert_eq!(edit::unset_in(&ctx, &mut state, what, Some(to)).unwrap(), 0);
    ui::finish();
}

#[test]
fn unset_below_another_layer_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[defaults.\"dev.t\"]\nk = 2\n\n[machine.Air.defaults.\"dev.t\"]\nk = 3\n\n[machine.Mini.defaults.\"dev.t\"]\nk = 7\n",
    );
    unset(&sys, None, "machine:Mini");
    unset(&sys, None, "here");
}

#[test]
fn unset_names_the_layer_that_still_sets_the_key() {
    let out = printed!("unset_below_another_layer_scenario");
    assert!(
        out.contains("shared still sets it, so this Mac gets 2"),
        "{out}"
    );
    assert!(out.contains("heimr plan"), "{out}");
    assert!(
        out.contains("this Mac did not use that layer, so nothing changes here"),
        "{out}"
    );
    assert!(!out.contains("no longer managed"), "{out}");
}

#[test]
fn unset_app_and_reset_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[apps.Foo]\ndomain = \"com.foo\"\nvalues = { k = 4 }\n\n[machine.Air.apps.Foo.values]\nk = 5\n\n[defaults_reset]\n\"dev.t\" = [\"k\"]\n\n[machine.Air.defaults.\"dev.t\"]\nk = 3\n",
    );
    unset(&sys, Some("Foo"), "here");
    unset(&sys, None, "here");
    unset(&sys, None, "shared");
}

#[test]
fn unset_speaks_of_app_values_and_resets_that_remain() {
    let out = printed!("unset_app_and_reset_scenario");
    assert!(
        out.contains("shared still sets it, so this Mac gets 4"),
        "{out}"
    );
    assert!(
        out.contains("shared still resets it, so the key must be absent on this Mac"),
        "{out}"
    );
    assert_eq!(out.matches("no longer managed").count(), 1, "{out}");
}

fn add(sys: &FakeSystem, name: &str, kind: &str, to: &str) -> Option<String> {
    let (ctx, mut state) = load_as(sys, "Air");
    let options = AddOptions::default().kind(Some(kind));
    heimr::search::add(&ctx, &mut state, name, options, to).unwrap();
    ui::finish();
    state
        .get(&format!("packages/{kind}/{name}"))
        .map(str::to_string)
}

#[test]
fn add_excluded_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[packages]\nformulae = [\"git\"]\n\n[machine.Air.packages]\nformulae = [\"-tree\"]\nuv = [\"-my-pkg\"]\n",
    );
    assert_eq!(add(&sys, "tree", "formula", "shared"), None);
    println!("SECOND");
    add(&sys, "tree", "formula", "shared");
    println!("THIRD");
    add(&sys, "My_Pkg", "uv", "shared");
    println!("FOURTH");
    add(&sys, "tree", "formula", "here");
}

#[test]
fn add_back_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[packages]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\nuv = [\"Black\"]\nnpm = [\"JSONStream\"]\n\n[machine.Air.packages]\nappstore = [\"-Xcode\"]\nuv = [\"-black\"]\nnpm = [\"-jsonstream\"]\n",
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    let xcode = AddOptions::default().mas_id(Some(497799835));
    heimr::search::add(&ctx, &mut state, "Xcode", xcode, "here").unwrap();
    add(&sys, "Black", "uv", "here");
    println!("{}", text(&sys));
}

#[test]
fn add_drops_an_exclusion_in_another_spelling_and_names_it_as_written() {
    let out = printed!("add_back_scenario");
    for note in [
        "removed the exclusion -Xcode from machine:Air",
        "removed the exclusion -black from machine:Air",
        "npm = [\"-jsonstream\"]",
    ] {
        assert!(out.contains(note), "{note}: {out}");
    }
    assert!(!out.contains("uv = [\"-black\"]"), "{out}");
}

#[test]
fn add_says_when_this_mac_excludes_the_package() {
    let out = printed!("add_excluded_scenario");
    let parts: Vec<&str> = out.split("THIRD").collect();
    assert_eq!(
        out.matches("machine:Air excludes it, so this Mac does not receive it")
            .count(),
        3,
        "{out}"
    );
    assert!(
        out.contains("heimr add tree --type formula --to machine:Air"),
        "{out}"
    );
    assert!(
        out.contains("heimr add My_Pkg --type uv --to machine:Air"),
        "{out}"
    );
    assert!(!parts[0].contains("heimr apply packages"), "{out}");
    assert!(
        out.contains("reaches machine:Air again from shared"),
        "{out}"
    );
}

#[test]
fn add_an_exclusion_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[packages]\nformulae = [\"jq\"]\n\n[machine.Air]\n");
    assert_eq!(add(&sys, "-jq", "formula", "here"), None);
}

#[test]
fn adding_an_exclusion_promises_no_install() {
    let out = printed!("add_an_exclusion_scenario");
    assert!(
        out.contains("machine:Air leaves jq out, so heimr apply installs nothing"),
        "{out}"
    );
    assert!(!out.contains("heimr apply packages"), "{out}");
}

#[test]
fn remove_one_of_two_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        "[packages]\nformulae = [\"jq\"]\n\n[machine.Air.packages]\nformulae = [\"jq\"]\n",
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    let removal = Removal {
        name: "jq",
        kind: None,
        to: Some("here"),
    };
    assert_eq!(remove(&ctx, &mut state, removal).unwrap(), 0);
    ui::finish();
}

#[test]
fn remove_says_when_this_mac_still_uses_the_package() {
    let out = printed!("remove_one_of_two_scenario");
    assert!(out.contains("shared still lists it"), "{out}");
    assert!(
        out.contains("this Mac still uses it, so nothing changes here"),
        "{out}"
    );
    assert!(!out.contains("not in the repo from now on"), "{out}");
    assert!(!out.contains("heimr prune"), "{out}");
}

#[test]
fn a_mode_of_another_layer_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", "[machine.Air.files.mode]\n\".zshrc\" = \"644\"\n");
    sys.add_file(Path::new("/Users/test/.zshrc"), b"hello\n");
    let (ctx, mut state) = load_as(&sys, "Air");
    edit::files_add(
        &ctx,
        &mut state,
        "~/.zshrc",
        FileOptions::default().mode(Some("600")),
        Some("shared"),
    )
    .unwrap();
}

#[test]
fn files_add_names_the_layer_that_sets_another_mode() {
    let out = printed!("a_mode_of_another_layer_scenario");
    assert!(
        out.contains("machine:Air sets mode 644 for ~/.zshrc, so this Mac uses that one"),
        "{out}"
    );
}

#[test]
fn set_refuses_to_replace_a_list_or_table_in_the_repo() {
    let config = "[defaults.\"dev.t\"]\nk = [\n  \"a\", # first\n]\nt = { a = 1 }\n\n[machine.Air]\n\n[machine.Mini.defaults.\"dev.m\"]\nk = [1]\n";
    let sys = setup_as("Air", config);
    let (ctx, mut state) = load_as(&sys, "Air");
    for (domain, key, to) in [
        ("dev.t", "k", None),
        ("dev.t", "t", None),
        ("dev.m", "k", Some("machine:Mini")),
    ] {
        let err = edit::set(&ctx, &mut state, Setting::new(domain, key, "5"), to).unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("holds a list or a table for {key}")),
            "{err}"
        );
        assert!(err.is::<heimr::ui::WrongUse>(), "{err}");
        assert_eq!(text(&sys), config);
    }
    let typed = Setting::new("dev.t", "k", "5").ty(Some("int"));
    assert_eq!(edit::set(&ctx, &mut state, typed, None).unwrap(), 0);
    assert!(text(&sys).contains("k = 5\n"), "{}", text(&sys));
}

#[test]
fn set_to_a_layer_in_the_chain_is_allowed_when_another_layer_holds_a_list() {
    let config = "[defaults.\"dev.t\"]\nk = 1\n\n[machine.Air.defaults.\"dev.t\"]\nk = [1, 2]\n\n[machine.Mini]\n";
    let sys = setup_as("Air", config);
    let (ctx, mut state) = load_as(&sys, "Air");
    assert_eq!(
        edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "5"), Some("shared")).unwrap(),
        0,
        "shared holds a scalar, so writing a scalar there is allowed even though machine:Air holds a list"
    );
    assert!(
        text(&sys).contains("[machine.Air.defaults.\"dev.t\"]"),
        "{}",
        text(&sys)
    );
    let err = edit::set(
        &ctx,
        &mut state,
        Setting::new("dev.t", "k", "9"),
        Some("here"),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("holds a list or a table for k"),
        "the target layer itself holds a list, so it is refused: {err}"
    );
}

#[test]
fn a_scalar_of_the_mac_still_types_the_value() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(3))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    assert_eq!(
        edit::set(&ctx, &mut state, Setting::new("dev.t", "k", "5"), None).unwrap(),
        0
    );
    assert!(text(&sys).contains("k = 5\n"), "{}", text(&sys));
}

fn added_to(config: &str, to: &str) -> String {
    let sys = setup_as("Air", config);
    add(&sys, "jq", "formula", to);
    text(&sys)
}

#[test]
fn comments_at_the_end_of_the_file_stay_where_they_are() {
    for (config, to, end) in [
        (
            "# Our Macs\n\n# [packages]\n",
            "shared",
            "\n[packages]\nformulae = [\"jq\"]\n",
        ),
        (
            "[machine.Air]\n# about Air\n",
            "here",
            "\n[machine.Air.packages]\nformulae = [\"jq\"]\n",
        ),
        (
            "[machine.Air]\n\n# the end",
            "shared",
            "\n\n[packages]\nformulae = [\"jq\"]\n",
        ),
        (
            "[profile.dev]\n# about dev\n",
            "profile:new",
            "\n[profile.new]\n\n[profile.new.packages]\nformulae = [\"jq\"]\n",
        ),
    ] {
        assert_eq!(added_to(config, to), format!("{config}{end}"));
    }
}

#[test]
fn a_section_in_the_middle_leaves_the_end_of_the_file_alone() {
    assert_eq!(
        added_to("[machine.Air]\n\n[manage]\ndock = false\n# the end\n", "here"),
        "[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"jq\"]\n\n[manage]\ndock = false\n# the end\n"
    );
}

#[test]
fn an_edit_keeps_crlf_and_the_byte_order_mark() {
    let config = "\u{feff}[packages]\r\n# tools\r\nformulae = [\"a\"]\r\n\r\n[machine.Air]\r\n";
    let sys = setup_as("Air", config);
    add(&sys, "jq", "formula", "shared");
    assert_eq!(text(&sys), config.replace("[\"a\"]", "[\"a\", \"jq\"]"));
    let (ctx, mut state) = load_as(&sys, "Air");
    let removal = Removal {
        name: "jq",
        kind: None,
        to: None,
    };
    remove(&ctx, &mut state, removal).unwrap();
    assert_eq!(text(&sys), config);
}
