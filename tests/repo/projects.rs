use heimr::config::Config;
use heimr::fake::FakeSystem;
use heimr::projects::{self, Add};
use heimr::system::System;
use std::path::{Path, PathBuf};

const UNLISTED: &str =
    "# Office Macs\n[packages]\nformulae = [\"jq\"] # everywhere\n\n[machine.Air]\n";

fn boss(repos: &[(&str, &str)]) -> FakeSystem {
    let sys = FakeSystem::new("Boss");
    for (dir, config) in repos {
        sys.add_file(&Path::new(dir).join("heimr.toml"), config.as_bytes());
    }
    sys
}

fn add(path: &str) -> Add<'_> {
    Add {
        path,
        name: None,
        control: false,
        machine: None,
        interactive: false,
    }
}

fn config_of(sys: &FakeSystem, dir: &str) -> String {
    sys.file_text(&Path::new(dir).join("heimr.toml")).unwrap()
}

#[test]
fn a_project_is_found_by_the_name_of_its_folder_or_the_one_given() {
    let sys = boss(&[("/work/office", UNLISTED), ("/work/lab", UNLISTED)]);
    projects::add(&sys, &add("/work/office")).unwrap();
    projects::add(
        &sys,
        &Add {
            name: Some("kunde-a"),
            ..add("/work/lab")
        },
    )
    .unwrap();
    let path = |name: &str| projects::path_of(&sys, name).unwrap();
    assert_eq!(path("office"), PathBuf::from("/work/office"));
    assert_eq!(path("kunde-a"), PathBuf::from("/work/lab"));
    let e = projects::path_of(&sys, "lab").unwrap_err();
    assert!(e.is::<heimr::ui::WrongUse>(), "{e:#}");
    assert!(format!("{e:#}").contains("kunde-a, office"), "{e:#}");
}

#[test]
fn the_list_stays_on_this_mac_and_only_its_owner_reads_it() {
    let sys = boss(&[("/work/office", UNLISTED)]);
    projects::add(&sys, &add("/work/office")).unwrap();
    let list = projects::list_path(&sys.home());
    assert!(list.starts_with(sys.home()), "{}", list.display());
    assert_eq!(sys.mode_of(&list), Some(0o600));
    assert_eq!(config_of(&sys, "/work/office"), UNLISTED);
}

#[test]
fn a_name_or_a_folder_is_listed_only_once() {
    let sys = boss(&[("/a/office", UNLISTED), ("/b/office", UNLISTED)]);
    projects::add(&sys, &add("/a/office")).unwrap();
    projects::add(&sys, &add("/a/office")).unwrap();
    for (path, name) in [("/b/office", None), ("/a/office", Some("other"))] {
        let e = projects::add(&sys, &Add { name, ..add(path) }).unwrap_err();
        assert!(e.is::<heimr::ui::WrongUse>(), "{path} {name:?}: {e:#}");
    }
    assert_eq!(
        projects::path_of(&sys, "office").unwrap(),
        PathBuf::from("/a/office")
    );
    assert!(projects::path_of(&sys, "other").is_err());
}

#[test]
fn control_without_the_name_reaches_the_project_listed_under_another() {
    let sys = boss(&[("/work/my office", UNLISTED)]);
    let named = Add {
        name: Some("fleet"),
        ..add("/work/my office")
    };
    projects::add(&sys, &named).unwrap();
    let control = Add {
        control: true,
        ..add("/work/my office")
    };
    projects::add(&sys, &control).unwrap();
    let config = Config::parse(&config_of(&sys, "/work/my office")).unwrap();
    assert!(config.controls("Boss"));
    assert!(projects::path_of(&sys, "fleet").is_ok());
}

#[test]
fn a_moved_folder_is_told_how_to_free_its_old_name() {
    let sys = boss(&[("/old/office", UNLISTED), ("/new/office", UNLISTED)]);
    projects::add(&sys, &add("/old/office")).unwrap();
    sys.remove(Path::new("/old/office/heimr.toml")).unwrap();
    let e = projects::add(&sys, &add("/new/office")).unwrap_err();
    let text = format!("{e:#}");
    assert!(text.contains("heimr projects remove office"), "{text}");
}

#[test]
fn names_that_would_need_quotes_are_refused() {
    let sys = boss(&[("/work/my office", UNLISTED)]);
    for name in [
        None,
        Some(""),
        Some("a b"),
        Some("-x"),
        Some("a/b"),
        Some("$x"),
    ] {
        let wish = Add {
            name,
            ..add("/work/my office")
        };
        assert!(projects::add(&sys, &wish).is_err(), "{name:?}");
    }
    let wish = Add {
        name: Some("büro_1.a-b"),
        ..add("/work/my office")
    };
    projects::add(&sys, &wish).unwrap();
}

#[test]
fn a_folder_without_a_working_config_is_not_listed() {
    let sys = boss(&[("/work/broken", "[machine.Air\n")]);
    assert!(projects::add(&sys, &add("/work/broken")).is_err());
    let e = projects::add(&sys, &add("/work/nothing")).unwrap_err();
    assert!(format!("{e:#}").contains("has no heimr.toml"), "{e:#}");
    assert!(!sys.exists(&projects::list_path(&sys.home())));
}

#[test]
fn a_yes_adds_the_section_and_keeps_the_rest_of_the_file() {
    let sys = boss(&[("/work/office", UNLISTED)]);
    sys.set_answers(&["y"]);
    let wish = Add {
        interactive: true,
        ..add("/work/office")
    };
    projects::add(&sys, &wish).unwrap();
    assert_eq!(sys.questions().len(), 1);
    let text = config_of(&sys, "/work/office");
    assert!(text.starts_with(UNLISTED), "{text}");
    assert!(text.contains("[machine.Boss]\ncontrol = true\n"), "{text}");
    assert!(Config::parse(&text).unwrap().controls("Boss"));
}

#[test]
fn without_a_yes_the_config_stays_as_it_is() {
    for answers in [&["n"][..], &[""], &[]] {
        let sys = boss(&[("/work/office", UNLISTED)]);
        sys.set_answers(answers);
        let wish = Add {
            interactive: true,
            ..add("/work/office")
        };
        projects::add(&sys, &wish).unwrap();
        assert_eq!(config_of(&sys, "/work/office"), UNLISTED, "{answers:?}");
        assert!(projects::path_of(&sys, "office").is_ok());
    }
}

#[test]
fn control_turns_an_own_section_into_one_that_only_controls() {
    let own = "[machine.Air]\n\n[machine.Boss]\nprofiles = [] # mine\n";
    let sys = boss(&[("/work/office", own)]);
    let wish = Add {
        control: true,
        ..add("/work/office")
    };
    projects::add(&sys, &wish).unwrap();
    let text = config_of(&sys, "/work/office");
    assert!(text.contains("profiles = [] # mine"), "{text}");
    assert!(Config::parse(&text).unwrap().controls("Boss"));
    projects::add(&sys, &wish).unwrap();
    assert_eq!(config_of(&sys, "/work/office"), text);
}

#[test]
fn control_is_refused_where_the_other_macs_have_no_sections() {
    let config = "[packages]\nformulae = [\"jq\"]\n";
    let sys = boss(&[("/work/office", config)]);
    let wish = Add {
        control: true,
        ..add("/work/office")
    };
    assert!(projects::add(&sys, &wish).is_err());
    assert_eq!(config_of(&sys, "/work/office"), config);
    assert!(projects::path_of(&sys, "office").is_err());
}

#[test]
fn remove_forgets_the_name_and_leaves_the_folder() {
    let sys = boss(&[("/work/office", UNLISTED)]);
    projects::add(&sys, &add("/work/office")).unwrap();
    projects::remove(&sys, "office").unwrap();
    assert_eq!(config_of(&sys, "/work/office"), UNLISTED);
    assert!(projects::path_of(&sys, "office").is_err());
    let e = projects::remove(&sys, "office").unwrap_err();
    assert!(e.is::<heimr::ui::NotFound>(), "{e:#}");
}

#[test]
fn the_project_is_recognized_by_its_folder_too() {
    let sys = boss(&[("/work/office", UNLISTED), ("/work/lab", UNLISTED)]);
    projects::add(&sys, &add("/work/office")).unwrap();
    let at = |repo: &str| projects::current(&sys, None, Some(PathBuf::from(repo)));
    assert_eq!(at("/work/office").as_deref(), Some("office"));
    assert_eq!(at("/work/lab"), None);
    assert_eq!(
        projects::current(&sys, Some("lab"), None).as_deref(),
        Some("lab")
    );
}

#[test]
fn an_unreadable_list_is_an_error_and_not_an_empty_one() {
    let sys = boss(&[("/work/office", UNLISTED)]);
    let list = projects::list_path(&sys.home());
    sys.add_file(&list, b"{ nonsense");
    assert!(projects::add(&sys, &add("/work/office")).is_err());
    assert!(projects::list(&sys, None).is_err());
    assert_eq!(sys.file_text(&list).unwrap(), "{ nonsense");
    let at = projects::current(&sys, None, Some(PathBuf::from("/work/office")));
    assert_eq!(at, None);
}

#[test]
fn control_keeps_crlf_line_ends() {
    let config = UNLISTED.replace('\n', "\r\n");
    let sys = boss(&[("/work/office", &config)]);
    let given = Add {
        control: true,
        ..add("/work/office")
    };
    projects::add(&sys, &given).unwrap();
    let now = config_of(&sys, "/work/office");
    assert!(now.starts_with(&config), "{now:?}");
    assert!(!now.replace("\r\n", "").contains('\n'), "{now:?}");
}

#[test]
fn names_that_differ_only_in_case_count_as_one() {
    let sys = boss(&[("/a/office", UNLISTED), ("/b/office", UNLISTED)]);
    let named = |path, name| {
        let name = Some(name);
        projects::add(&sys, &Add { name, ..add(path) })
    };
    named("/a/office", "Work").unwrap();
    let e = named("/b/office", "work").unwrap_err();
    assert!(e.is::<heimr::ui::WrongUse>(), "{e:#}");
    assert!(format!("{e:#}").starts_with("Work is already"), "{e:#}");
    assert!(projects::path_of(&sys, "work").is_err());
    named("/a/office", "Work").unwrap();
    named("/b/office", "ÜBUNG").unwrap();
    projects::remove(&sys, "Work").unwrap();
    assert!(named("/a/office", "übung").is_err());
}

#[test]
fn a_damaged_list_names_the_way_out() {
    let sys = boss(&[("/work/office", UNLISTED)]);
    sys.add_file(&projects::list_path(&sys.home()), b"{\"projects\": {");
    let e = format!("{:#}", projects::list(&sys, None).unwrap_err());
    for part in [
        "~/Library/Application Support/heimr/projects.json is damaged",
        "move this file to the Trash",
        "heimr projects add <folder>",
    ] {
        assert!(e.contains(part), "{e}");
    }
}
