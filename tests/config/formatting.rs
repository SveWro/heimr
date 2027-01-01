use crate::support::{dict, int, load, setup_as, text};
use heimr::commands;
use heimr::commands::CaptureOptions;
use heimr::ctx::Ctx;
use heimr::edit::DockPlace;
use heimr::edit::Setting;
use heimr::search::AddOptions;
use heimr::tomlutil::DefaultsKey;
use heimr::tomlutil::Layer;
use plist::Value;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

#[test]
fn a_comment_after_the_last_list_element_stays_readable() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[packages]\nformulae = [\n  \"aa\",\n  \"bb\" # the last one\n]\n",
    );
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "zoxide",
        AddOptions::default().kind(Some("formula")),
        "shared",
    )
    .unwrap();
    let t = text(&sys);
    let cfg = heimr::config::Config::parse(&t).expect(&t);
    assert_eq!(
        cfg.desired_for("Air").unwrap().formulae,
        vec!["aa", "bb", "zoxide"]
    );
    assert!(t.contains("# the last one"), "{t}");
}

#[test]
fn writes_into_inline_tables_really_happen() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\ndefaults = { \"com.apple.dock\" = { tilesize = 42 } }\n",
    );
    sys.set_plist("defaults export com.apple.finder -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("com.apple.finder", "ShowPathbar", "true"),
        Some("here"),
    )
    .unwrap();
    let t = text(&sys);
    let d = heimr::config::Config::parse(&t)
        .unwrap()
        .desired_for("Air")
        .unwrap();
    assert_eq!(
        d.defaults[&("com.apple.finder".to_string(), false)]["ShowPathbar"].as_bool(),
        Some(true),
        "{t}"
    );
    let sys = setup_as("Air", "machine = { Air = { profiles = [] } }\n");
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "bat",
        AddOptions::default().kind(Some("formula")),
        "here",
    )
    .unwrap();
    let d = heimr::config::Config::parse(&text(&sys))
        .unwrap()
        .desired_for("Air")
        .unwrap();
    assert_eq!(d.formulae, vec!["bat"], "{}", text(&sys));
}

#[test]
fn dock_edits_keep_element_comments() {
    let sys = setup_as("Air", "[machine.Air]\n\n[dock]\nleft = [\n  \"/Applications/Safari.app\", # browser\n  \"/Applications/Mail.app\",\n]\n");
    sys.add_dir(Path::new("/Applications/Notes.app"));
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("persistent-apps", Value::Array(vec![]))]),
    );
    let (ctx, mut state) = load(&sys);
    heimr::edit::dock_add(
        &ctx,
        &mut state,
        "/Applications/Notes.app",
        DockPlace::default(),
        None,
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("# browser"), "{t}");
    assert!(heimr::config::Config::parse(&t).is_ok(), "{t}");
}

#[test]
fn pinning_survives_an_end_with_a_comment() {
    use heimr::casks::pin_text;
    let src = "cask \"foo\" do\n  version \"2.0\"\n  sha256 \"aaa\"\n\n  url \"https://x/#{version}.dmg\"\n  homepage \"https://x\"\n\n  livecheck do\n    url :homepage\n    regex(/foo[._-]v?(\\d+(?:\\.\\d+)+)\\.dmg/i)\n  end # livecheck\n\n  app \"Foo.app\"\nend\n";
    let out = pin_text(src, "foo", "foo@1", "1.0", Some("bbb")).unwrap();
    assert!(out.contains("app \"Foo.app\""), "{out}");
    assert!(out.trim_end().ends_with("end"), "{out}");
    assert!(out.contains("skip \"pinned to 1.0\""), "{out}");
    let broken = "cask \"foo\" do\n  version \"2.0\"\n  livecheck do\n    url :homepage\n";
    assert!(pin_text(broken, "foo", "foo@1", "1.0", None).is_err());
}

#[test]
fn end_of_line_comments_stay_with_their_entry() {
    use heimr::tomlutil::{format_array, insert_sorted, remove_where, set_string_array};
    use toml_edit::{DocumentMut, Value};
    let src = "formulae = [\n  \"git\", # vcs\n  \"jq\", # json\n]\n";
    let mut doc: DocumentMut = src.parse().unwrap();
    format_array(doc["formulae"].as_array_mut().unwrap());
    assert_eq!(doc.to_string(), src);
    insert_sorted(doc["formulae"].as_array_mut().unwrap(), Value::from("gh"));
    assert_eq!(
        doc.to_string(),
        "formulae = [\n  \"gh\",\n  \"git\", # vcs\n  \"jq\", # json\n]\n"
    );
    remove_where(doc["formulae"].as_array_mut().unwrap(), &|v| {
        v.as_str() == Some("gh")
    });
    assert_eq!(doc.to_string(), src);
    remove_where(doc["formulae"].as_array_mut().unwrap(), &|v| {
        v.as_str() == Some("jq")
    });
    assert_eq!(doc.to_string(), "formulae = [\n  \"git\", # vcs\n]\n");
    let mut doc: DocumentMut =
        "x = [\n  # editors\n  \"vim\", # one\n  \"gh\", # two\n  \"jq\",\n]\n"
            .parse()
            .unwrap();
    remove_where(doc["x"].as_array_mut().unwrap(), &|v| {
        v.as_str() == Some("vim")
    });
    assert_eq!(
        doc.to_string(),
        "x = [\n  # editors\n  \"gh\", # two\n  \"jq\",\n]\n"
    );
    let mut doc: DocumentMut = "[dock]\nleft = [\n  \"a\", # A\n  \"b\", # B\n]\n"
        .parse()
        .unwrap();
    let t = doc["dock"].as_table_like_mut().unwrap();
    set_string_array(t, "left", &["b".to_string(), "a".to_string()]);
    assert_eq!(
        doc.to_string(),
        "[dock]\nleft = [\n  \"b\", # B\n  \"a\", # A\n]\n"
    );
}

#[test]
fn array_formatting_is_stable_and_keeps_every_comment() {
    use heimr::tomlutil::{format_array, remove_where};
    use toml_edit::{Array, DocumentMut, Value};
    let names = |doc: &DocumentMut| -> Vec<String> {
        doc["x"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    let mut cases = 0;
    for n in 1..=4usize {
        for mask in 0..(1usize << (3 * n)) {
            for trailing in 0..3 {
                let mut arr = Array::new();
                let mut comments: Vec<String> = Vec::new();
                for i in 0..n {
                    let mut v = Value::from(format!("v{i}"));
                    let bits = (mask >> (3 * i)) & 7;
                    let mut prefix = String::new();
                    if bits & 1 != 0 {
                        prefix.push_str(&format!(" # lead{i}"));
                        comments.push(format!("# lead{i}"));
                    }
                    prefix.push_str("\n  ");
                    if bits & 2 != 0 {
                        prefix.push_str(&format!("# own{i}\n  "));
                        comments.push(format!("# own{i}"));
                    }
                    v.decor_mut().set_prefix(prefix);
                    if bits & 4 != 0 {
                        v.decor_mut().set_suffix(format!(" # tail{i}"));
                        comments.push(format!("# tail{i}"));
                    }
                    arr.push_formatted(v);
                }
                match trailing {
                    1 => {
                        arr.set_trailing(" # last\n");
                        comments.push("# last".into());
                    }
                    2 => {
                        arr.set_trailing("\n  # end\n");
                        comments.push("# end".into());
                    }
                    _ => {}
                }
                let mut doc = DocumentMut::new();
                doc["x"] = toml_edit::value(Value::Array(arr));
                format_array(doc["x"].as_array_mut().unwrap());
                let once = doc.to_string();
                let parsed: DocumentMut = once.parse().unwrap_or_else(|e| panic!("{once}\n{e}"));
                let want: Vec<String> = (0..n).map(|i| format!("v{i}")).collect();
                assert_eq!(names(&parsed), want, "{once}");
                for c in &comments {
                    assert!(once.contains(c.as_str()), "{c} lost in\n{once}");
                }
                format_array(doc["x"].as_array_mut().unwrap());
                assert_eq!(doc.to_string(), once, "second pass changed the text");
                if n <= 3 {
                    for gone in 0..n {
                        let mut d2 = parsed.clone();
                        let name = format!("v{gone}");
                        remove_where(d2["x"].as_array_mut().unwrap(), &|v| {
                            v.as_str() == Some(name.as_str())
                        });
                        let after = d2.to_string();
                        let re: DocumentMut =
                            after.parse().unwrap_or_else(|e| panic!("{after}\n{e}"));
                        let left = names(&re);
                        assert_eq!(left.len(), n - 1, "{after}");
                        assert!(!left.contains(&name), "{after}");
                        format_array(d2["x"].as_array_mut().unwrap());
                        assert_eq!(d2.to_string(), after, "removal output not stable");
                    }
                }
                cases += 1;
            }
        }
    }
    assert!(cases > 10_000);
}

#[test]
fn comments_before_the_closing_bracket_survive_without_a_trailing_comma() {
    use heimr::tomlutil::{format_array, insert_sorted, remove_where, set_string_array};
    use toml_edit::{DocumentMut, Value};
    let src = "formulae = [\n  \"git\", # vcs\n  \"jq\" # json\n  # more later\n]\n";
    let mut doc: DocumentMut = src.parse().unwrap();
    format_array(doc["formulae"].as_array_mut().unwrap());
    let once = doc.to_string();
    assert!(
        once.contains("# json") && once.contains("# more later"),
        "{once}"
    );
    format_array(doc["formulae"].as_array_mut().unwrap());
    assert_eq!(doc.to_string(), once);
    let mut doc: DocumentMut = src.parse().unwrap();
    remove_where(doc["formulae"].as_array_mut().unwrap(), &|v| {
        v.as_str() == Some("jq")
    });
    assert_eq!(
        doc.to_string(),
        "formulae = [\n  \"git\", # vcs\n  # more later\n]\n"
    );
    let mut doc: DocumentMut = "[dock]\nright = [ # folders\n  \"~/Downloads\",\n]\n"
        .parse()
        .unwrap();
    set_string_array(doc["dock"].as_table_like_mut().unwrap(), "right", &[]);
    assert_eq!(doc.to_string(), "[dock]\nright = [ # folders\n]\n");
    let mut doc: DocumentMut = "x = [\n  \"git\", # vcs\n]\n".parse().unwrap();
    let mut b = Value::from("b");
    b.decor_mut().set_prefix(" # eol of x\n  # about b\n  ");
    b.decor_mut().set_suffix(" # tail b");
    insert_sorted(doc["x"].as_array_mut().unwrap(), b);
    assert_eq!(
        doc.to_string(),
        "x = [\n  # about b\n  \"b\", # tail b\n  \"git\", # vcs\n]\n"
    );
}

#[test]
fn comments_around_a_key_survive_rewrites() {
    use heimr::tomlutil::{set_default, set_string_array, Layer};
    use toml_edit::{DocumentMut, Value};
    let mut doc: DocumentMut = "[dock]\n# my dock list\nleft = [\"a\"] # eol\n"
        .parse()
        .unwrap();
    set_string_array(
        doc["dock"].as_table_like_mut().unwrap(),
        "left",
        &["a".into(), "b".into()],
    );
    assert_eq!(
        doc.to_string(),
        "[dock]\n# my dock list\nleft = [\"a\", \"b\"] # eol\n"
    );
    let mut doc: DocumentMut = "[defaults.\"com.apple.dock\"]\n# how big\ntilesize = 40 # small\n"
        .parse()
        .unwrap();
    set_default(
        &mut doc,
        &Layer::Shared,
        DefaultsKey {
            section: "defaults",
            domain: "com.apple.dock",
            key: "tilesize",
        },
        Value::from(48),
    )
    .unwrap();
    assert_eq!(
        doc.to_string(),
        "[defaults.\"com.apple.dock\"]\n# how big\ntilesize = 48 # small\n"
    );
    let mut doc: DocumentMut = "x = [\n  # about a\n  \"a\",\n  \"b\",\n]\n"
        .parse()
        .unwrap();
    set_string_array(doc.as_table_mut(), "x", &["b".into()]);
    assert_eq!(doc.to_string(), "x = [\n  # about a\n  \"b\",\n]\n");
}

#[test]
fn rewrites_of_app_values_keep_their_comments() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\n# above\ntheme = \"dark\" # eol\n",
    );
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("theme", Value::String("light".into()))]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("shared"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("# above\ntheme = \"light\" # eol"), "{t}");
}

#[test]
fn emptied_lists_and_tables_keep_their_comments() {
    use heimr::tomlutil::{insert_sorted, remove_from_array, remove_key};
    use toml_edit::{DocumentMut, Value};
    let mut doc: DocumentMut = "[packages]\nformulae = [ # tools\n  \"rust\",\n]\n"
        .parse()
        .unwrap();
    assert!(remove_from_array(
        doc.as_table_mut(),
        &["packages"],
        "formulae",
        "rust"
    ));
    assert_eq!(doc.to_string(), "[packages]\nformulae = [ # tools\n]\n");
    insert_sorted(
        doc["packages"]["formulae"].as_array_mut().unwrap(),
        Value::from("jq"),
    );
    assert_eq!(
        doc.to_string(),
        "[packages]\nformulae = [ # tools\n  \"jq\",\n]\n"
    );
    let mut doc: DocumentMut = "[packages]\nformulae = [\"rust\"]\n".parse().unwrap();
    assert!(remove_from_array(
        doc.as_table_mut(),
        &["packages"],
        "formulae",
        "rust"
    ));
    assert_eq!(doc.to_string(), "");
    let mut doc: DocumentMut = "# values of Stats\n[apps.Stats.values]\nk = 1\n"
        .parse()
        .unwrap();
    assert!(remove_key(
        doc.as_table_mut(),
        &["apps", "Stats", "values"],
        "k"
    ));
    assert_eq!(doc.to_string(), "# values of Stats\n[apps.Stats.values]\n");
    let mut doc: DocumentMut = "[apps.Stats.values]\nk = 1\n".parse().unwrap();
    assert!(remove_key(
        doc.as_table_mut(),
        &["apps", "Stats", "values"],
        "k"
    ));
    assert_eq!(doc.to_string(), "");
    let sys = setup_as(
        "Air",
        "[packages]\nformulae = [ # tools\n  \"rust\",\n]\n\n[machine.Air]\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"jq","full_name":"jq","installed":[{"installed_on_request":true}]}],"casks":[]}"#,
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("shared"))
            .yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(t.contains("formulae = [ # tools\n  \"jq\",\n]"), "{t}");
}

#[test]
fn a_comment_behind_an_emptied_list_or_table_stays() {
    for (config, kept) in [
        (
            "[machine.Air.packages]\nformulae = [\"rust\"] # tools\n",
            "formulae = [] # tools",
        ),
        (
            "[machine.Air.packages] # tools\nformulae = [\"rust\"]\n",
            "[machine.Air.packages] # tools",
        ),
        (
            "[machine.Air]\npackages = { formulae = [\"rust\"] } # tools\n",
            "# tools",
        ),
    ] {
        let mut doc: toml_edit::DocumentMut = config.parse().unwrap();
        let air = heimr::tomlutil::Layer::Machine("Air".into());
        let table = heimr::tomlutil::layer_table_mut(&mut doc, &air, false).unwrap();
        assert!(heimr::tomlutil::remove_from_array(
            table,
            &["packages"],
            "formulae",
            "rust"
        ));
        let left = doc.to_string();
        assert!(left.contains(kept) && !left.contains("rust"), "{left}");
    }
    let mut doc: toml_edit::DocumentMut = "[defaults.\"dev.t\"] # keep\nk = 1\n".parse().unwrap();
    let shared = heimr::tomlutil::Layer::Shared;
    assert!(heimr::tomlutil::remove_default(
        &mut doc, &shared, "defaults", "dev.t", "k"
    ));
    assert_eq!(doc.to_string(), "[defaults.\"dev.t\"] # keep\n");
}

#[test]
fn duplicate_spacers_keep_their_comments() {
    use heimr::tomlutil::set_string_array;
    use toml_edit::DocumentMut;
    let mut doc: DocumentMut =
        "x = [\n  \"a\",\n  \"spacer\",\n  # tools\n  \"spacer\",\n  \"b\",\n]\n"
            .parse()
            .unwrap();
    set_string_array(
        doc.as_table_mut(),
        "x",
        &["a".into(), "spacer".into(), "b".into()],
    );
    assert!(doc.to_string().contains("# tools"), "{doc}");
}

#[test]
fn a_table_replaced_by_a_value_is_formatted() {
    use heimr::tomlutil::put;
    use toml_edit::DocumentMut;
    let mut doc: DocumentMut = "[a]\n[a.k]\nx = 1\n".parse().unwrap();
    put(
        doc["a"].as_table_like_mut().unwrap(),
        "k",
        toml_edit::value(5),
    );
    assert!(doc.to_string().contains("k = 5"), "{doc}");
}

#[test]
fn an_emptied_required_table_goes_even_with_a_comment() {
    use heimr::tomlutil::{layer_table_mut, remove_key};
    let mut doc: DocumentMut = "[machine.Air]\n\n# Touch ID on this Mac\n[machine.Air.sudo]\ntouch_id = true\n\n# keep this domain\n[machine.Air.defaults.\"dev.t\"]\nk = 1\n"
        .parse()
        .unwrap();
    let lt = layer_table_mut(&mut doc, &Layer::Machine("Air".into()), false).unwrap();
    assert!(remove_key(lt, &["sudo"], "touch_id"));
    assert!(remove_key(lt, &["defaults", "dev.t"], "k"));
    let t = doc.to_string();
    assert!(!t.contains("[machine.Air.sudo]"), "{t}");
    assert!(t.contains("# keep this domain"), "{t}");
    let parsed = heimr::config::Config::parse(&t).unwrap();
    parsed.desired_for("Air").unwrap();
}

#[test]
fn an_appended_menu_extra_keeps_the_last_comment_in_place() {
    let sys = setup_as("Air", "[machine.Air]\n\n[menubar]\nhide_extras = [\"Volume\"]\nshow_extras = [\n  \"Bluetooth\", # headphones\n]\n");
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![
                Value::String("/System/Library/CoreServices/Menu Extras/Bluetooth.menu".into()),
                Value::String("/System/Library/CoreServices/Menu Extras/Volume.menu".into()),
            ]),
        )]),
    );
    let (ctx, mut state) = load(&sys);
    commands::capture_to(
        &ctx,
        &mut state,
        Some("menubar"),
        Some("Volume"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let t = text(&sys);
    assert!(
        t.contains("show_extras = [\n  \"Bluetooth\", # headphones\n  \"Volume\",\n]"),
        "{t}"
    );
    assert!(!t.contains("hide_extras"), "{t}");
}

#[test]
fn put_fields_keeps_inline_tables_tidy() {
    let mut doc: toml_edit::DocumentMut =
        "wallpaper = { source = \"file\", path = \"a.jpg\", title = \"T\" }\n"
            .parse()
            .unwrap();
    let mut t = toml_edit::InlineTable::new();
    t.insert("source", toml_edit::Value::from("system"));
    t.insert("path", toml_edit::Value::from("/x.heic"));
    heimr::tomlutil::put_fields(doc.as_table_mut(), "wallpaper", t);
    assert_eq!(
        doc.to_string(),
        "wallpaper = { source = \"system\", path = \"/x.heic\" }\n"
    );
}

#[test]
fn a_machine_header_survives_set_and_unset() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 40\n",
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("tilesize", int(40))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        heimr::edit::set(
            &ctx,
            &mut state,
            Setting::new("com.apple.dock", "tilesize", "48"),
            Some("here"),
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(t.contains("[machine.Air]\n"), "the header remains: {t}");
    assert!(
        t.contains("[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48"),
        "{t}"
    );
    {
        let (ctx, mut state) = load(&sys);
        heimr::edit::unset(
            &ctx,
            &mut state,
            heimr::edit::Unsetting {
                domain: "com.apple.dock",
                key: "tilesize",
                host: false,
                app: None,
            },
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(
        t.contains("[machine.Air]\n"),
        "still known after unset: {t}"
    );
    assert!(!t.contains("machine.Air.defaults"), "{t}");
    assert!(Ctx::load(&sys, Some(PathBuf::from("/repo")), Some("Air".into()), None).is_ok());
}

#[test]
fn a_new_section_goes_below_the_dotted_keys_of_its_machine() {
    for above in [
        "[machine.Mini.defaults.\"com.apple.dock\"]\nautohide = true\n",
        "[[machine.Mini.packages.appstore]]\nname = \"A\"\nid = 1\n\n[[machine.Mini.packages.appstore]]\nname = \"B\"\nid = 2\n",
    ] {
        new_sections_for_air(&format!("{above}\n[machine]\nAir.ssh = \"air.local\"\n"));
    }
}

fn new_sections_for_air(config: &str) {
    let sys = setup_as("Air", config);
    sys.set_plist("defaults export com.apple.dock -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("com.apple.dock", "tilesize", "48"),
        Some("machine:Air"),
    )
    .unwrap();
    assert_eq!(
        text(&sys),
        format!("{config}\n[machine.Air.defaults.\"com.apple.dock\"]\ntilesize = 48\n")
    );

    let sys = setup_as("Air", config);
    let (ctx, mut state) = load(&sys);
    heimr::search::add(
        &ctx,
        &mut state,
        "iina",
        AddOptions::default().kind(Some("cask")),
        "machine:Air",
    )
    .unwrap();
    assert_eq!(
        text(&sys),
        format!("{config}\n[machine.Air.packages]\ncasks = [\"iina\"]\n")
    );

    let mut doc: DocumentMut = config.parse().unwrap();
    let air = Layer::Machine("Air".into());
    heimr::tomlutil::push_reset(&mut doc, &air, "com.apple.dock", "tilesize").unwrap();
    assert_eq!(
        heimr::tomlutil::written(config, &doc),
        format!("{config}\n[machine.Air.defaults_reset]\n\"com.apple.dock\" = [\"tilesize\"]\n")
    );
}

#[test]
fn adding_a_package_keeps_comments_in_the_list() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[packages]\nformulae = [\n  # editors\n  \"vim\",\n  \"zsh\", # shell\n]\ncasks = [\"stats\"] # monitor\n",
    );
    {
        let (ctx, mut state) = load(&sys);
        heimr::search::add(
            &ctx,
            &mut state,
            "gh",
            AddOptions::default().kind(Some("formula")),
            "shared",
        )
        .unwrap();
        heimr::search::add(
            &ctx,
            &mut state,
            "iterm2",
            AddOptions::default().kind(Some("cask")),
            "shared",
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(t.contains("# editors"), "{t}");
    assert!(t.contains("# shell"), "{t}");
    assert!(t.contains("# monitor"), "{t}");
    assert!(t.contains("\"gh\""), "{t}");
    let cfg = heimr::config::Config::parse(&t).unwrap();
    let d = cfg.desired_for("Air").unwrap();
    assert_eq!(d.formulae, vec!["gh", "vim", "zsh"]);
    assert_eq!(d.casks.len(), 2);
}

#[test]
fn adding_a_package_to_a_machine_that_lists_it_in_another_spelling_adds_nothing() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[packages]\ncasks = [\"Stats\"]\nuv = [\"Black\"]\n",
    );
    let (ctx, mut state) = load(&sys);
    for (name, kind) in [("stats", "cask"), ("black", "uv")] {
        let _ = heimr::search::add(
            &ctx,
            &mut state,
            name,
            AddOptions::default().kind(Some(kind)),
            "machine:Air",
        );
    }
    let t = text(&sys);
    assert_eq!(t.matches("tats").count(), 1, "{t}");
    assert_eq!(t.matches("lack").count(), 1, "{t}");
}

#[test]
fn an_exclusion_does_not_count_as_listing_the_package() {
    let config =
        heimr::config::Config::parse("[profile.p]\n\n[profile.p.packages]\nuv = [\"-ruff\"]\n")
            .unwrap();
    assert!(config
        .layers_with_package(heimr::areas::packages::PackageKind::Uv, "ruff")
        .is_empty());
    assert!(!heimr::areas::packages::same_package(
        heimr::areas::packages::PackageKind::Uv,
        "-ruff",
        "ruff"
    ));
}

#[test]
fn adding_a_package_listed_in_another_spelling_adds_no_second_line() {
    let sys = setup_as("Air", "[machine.Air]\n\n[packages]\ncasks = [\"Stats\"]\n");
    let (ctx, mut state) = load(&sys);
    let _ = heimr::search::add(
        &ctx,
        &mut state,
        "stats",
        AddOptions::default().kind(Some("cask")),
        "shared",
    );
    let t = text(&sys);
    assert_eq!(t.matches("tats").count(), 1, "{t}");
    let d = heimr::config::Config::parse("[packages]\nignore = [\"Stats\"]\n")
        .unwrap()
        .desired_for("")
        .unwrap();
    assert!(heimr::areas::packages::ignores(
        &d,
        heimr::areas::packages::PackageKind::Cask,
        "stats"
    ));
}
