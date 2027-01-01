use crate::support::*;
use heimr::commands::{self, ApplyOptions, CaptureOptions, StatusOptions};
use heimr::edit::{self, Setting};
use heimr::model::Status;
use heimr::plistutil::{
    canon, from_toml, parse, plist_to_toml_edit, short, shown_value_args, toml_to_plist,
    unstorable, write_value_args,
};
use heimr::record::{is_noise, Change};
use heimr::values::{self, LARGEST_DATA};
use plist::{Date, Value};
use std::path::Path;
use std::time::{Duration, SystemTime};

fn date(text: &str) -> Value {
    Value::Date(Date::from_xml_format(text).unwrap())
}

fn value(line: &str) -> toml::Value {
    let table: toml::Table = format!("k = {line}").parse().unwrap();
    table["k"].clone()
}

fn refusal(line: &str) -> String {
    from_toml(&value(line)).unwrap_err()
}

fn config(lines: &str) -> String {
    format!("[machine.Air]\n\n[defaults.\"dev.t\"]\n{lines}")
}

#[test]
fn base64_goes_both_ways_and_other_spellings_are_refused() {
    let all: Vec<u8> = (0..=255).collect();
    for len in [0, 1, 2, 3, 4, 255, 256] {
        let text = values::encode(&all[..len]);
        assert_eq!(values::decode(&text).as_deref(), Some(&all[..len]));
    }
    assert_eq!(values::encode(b"\x00\xff\x10"), "AP8Q");
    for wrong in [
        "AP8", "AP8Q=", "AA", "AB==", "A P8Q", "AP8Q\n", "_-8Q", "é", "=",
    ] {
        assert_eq!(values::decode(wrong), None, "{wrong:?}");
    }
}

#[test]
fn dates_and_data_are_read_from_the_config_at_any_depth() {
    assert_eq!(
        toml_to_plist(&value("2026-12-24T10:30:00+02:00")),
        Some(date("2026-12-24T08:30:00Z"))
    );
    assert_eq!(
        toml_to_plist(&value("2026-12-24T23:30:00-01:30")),
        Some(date("2026-12-25T01:00:00Z"))
    );
    assert_eq!(
        toml_to_plist(&value("{ base64 = \"\" }")),
        Some(Value::Data(Vec::new()))
    );
    assert_eq!(
        toml_to_plist(&value(
            "[{ base64 = \"AP8Q\" }, { seen = 1999-01-01T00:00:00Z }]"
        )),
        Some(Value::Array(vec![
            Value::Data(vec![0, 255, 16]),
            dict(&[("seen", date("1999-01-01T00:00:00Z"))]),
        ]))
    );
}

#[test]
fn a_table_with_more_than_the_text_stays_a_dictionary() {
    for (line, keys) in [
        ("{ base64 = \"AP8Q\", other = 1 }", 2),
        ("{ base64 = 5 }", 1),
        ("{ Base64 = \"AP8Q\" }", 1),
    ] {
        let read = toml_to_plist(&value(line)).unwrap();
        assert_eq!(read.as_dictionary().map(|d| d.len()), Some(keys), "{line}");
    }
}

#[test]
fn unclear_dates_and_broken_data_are_refused_with_the_reason() {
    for (line, reason) in [
        ("2026-12-24T08:30:00", "a date without a time zone"),
        ("2026-12-24", "a date without a time;"),
        ("08:30:00", "a time without a date"),
        ("2026-12-24T08:30:00.5Z", "fractions of a second"),
        ("2026-12-24T08:30:60Z", "a date that does not exist"),
        ("2016-12-31T23:59:60Z", "a date that does not exist"),
        ("2017-01-01T00:59:60+01:00", "a date that does not exist"),
        ("0000-01-01T00:00:00+01:00", "a date that does not exist"),
        ("9999-12-31T23:59:59-01:00", "a date that does not exist"),
        ("{ base64 = \"AP8\" }", "not valid Base64"),
        ("[1, { deep = { base64 = \"%\" } }]", "not valid Base64"),
    ] {
        assert!(refusal(line).contains(reason), "{line}: {}", refusal(line));
    }
}

#[test]
fn the_data_of_a_whole_value_has_one_limit() {
    let half = vec![7u8; LARGEST_DATA / 2];
    let fits = Value::Array(vec![Value::Data(half.clone()), Value::Data(half.clone())]);
    let toml = plist_to_toml_edit(&fits).unwrap().to_string();
    assert_eq!(toml_to_plist(&value(&toml)), Some(fits.clone()));
    let over = Value::Array(vec![fits, Value::Data(vec![1])]);
    assert!(plist_to_toml_edit(&over).is_none());
    assert_eq!(
        unstorable(&over),
        "holds more than 64 KiB of binary data, which heimr.toml cannot store"
    );
    let whole = values::encode(&half);
    let line = format!(
        "[{{ base64 = \"{whole}\" }}, {{ base64 = \"{whole}\" }}, {{ base64 = \"AA==\" }}]"
    );
    assert!(refusal(&line).contains("more than 64 KiB"));
    let huge = format!("{{ base64 = \"{}\" }}", "A".repeat(LARGEST_DATA * 2));
    assert!(refusal(&huge).contains("more than 64 KiB"));
}

#[test]
fn a_dictionary_that_would_read_as_data_is_not_stored() {
    let lookalike = dict(&[("base64", s("AP8Q"))]);
    assert!(plist_to_toml_edit(&lookalike).is_none());
    assert_eq!(
        unstorable(&lookalike),
        "is a dictionary whose only key is base64, which heimr.toml cannot store"
    );
    let nested = Value::Array(vec![lookalike]);
    assert!(plist_to_toml_edit(&nested).is_none());
    assert!(unstorable(&nested).starts_with("holds a dictionary whose only key"));
    let number = dict(&[("base64", int(4))]);
    let toml = plist_to_toml_edit(&number).unwrap().to_string();
    assert_eq!(toml_to_plist(&value(&toml)), Some(number));
}

#[test]
fn a_hostile_plist_date_makes_the_file_unreadable_and_nothing_else() {
    let xml = |text: &str| {
        format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>a</key>{text}</dict></plist>"
        )
    };
    for bad in [
        "<date>9999-12-31T23:59:59-01:00</date>",
        "<date>0000-01-01T00:00:00+01:00</date>",
        "<date note=\"x\">9999-12-31T23:59:59-01:00</date>",
        "<date\n>9999-12-31T23:59:59&#45;01:00</date>",
        "<date/>",
        "<p:date>9999-12-31T23:59:59-01:00</p:date>",
        "<date x=\">2000Z<\">9999-12-31T23:59:59-01:00</date>",
        "<date>9999-12-31T23:59:59<![CDATA[-01:00]]></date>",
    ] {
        assert_eq!(parse(xml(bad).as_bytes()), None, "{bad}");
    }
    let good = xml("<date>2026-12-24T08:30:00Z</date>");
    assert_eq!(
        parse(good.as_bytes()),
        Some(dict(&[("a", date("2026-12-24T08:30:00Z"))]))
    );
    for text in ["&lt;date&gt;tomorrow", "p:date>x", "update"] {
        assert!(parse(xml(&format!("<string>{text}</string>")).as_bytes()).is_some());
    }
}

#[test]
fn a_binary_plist_with_a_date_before_year_zero_is_unreadable() {
    let long_ago = SystemTime::UNIX_EPOCH - Duration::from_secs(80_000_000_000);
    let mut bytes = Vec::new();
    dict(&[("a", Value::Date(long_ago.into()))])
        .to_writer_binary(&mut bytes)
        .unwrap();
    assert_eq!(parse(&bytes), None);
}

#[test]
fn both_kinds_are_written_as_xml() {
    let written = write_value_args(&date("0001-01-01T00:00:00Z")).unwrap();
    assert_eq!(written, ["<date>0001-01-01T00:00:00Z</date>"]);
    let data = write_value_args(&Value::Data(vec![0, 255, 16])).unwrap();
    let flat: String = data[0].split_whitespace().collect();
    assert_eq!((data.len(), flat.as_str()), (1, "<data>AP8Q</data>"));
}

#[test]
fn long_data_is_shown_by_its_size_and_told_apart_by_its_checksum() {
    let (a, b) = (Value::Data(vec![1; 300]), Value::Data(vec![2; 300]));
    assert!(
        short(&a).starts_with("<300 bytes, sha256 "),
        "{}",
        short(&a)
    );
    assert_ne!(short(&a), short(&b));
    assert_eq!(short(&Value::Data(vec![0, 255])), "<2 bytes 00ff>");
    let nested = Value::Array(vec![a, s("<data>AP8Q</data>"), Value::Data(vec![3])]);
    let shown = shown_value_args(&nested).unwrap().join("");
    assert!(shown.contains("<data>300 bytes</data>"), "{shown}");
    assert!(shown.contains("&lt;data&gt;AP8Q&lt;/data&gt;"), "{shown}");
    assert!(shown.contains("<data>Aw==</data>"), "{shown}");
    assert_eq!(
        shown_value_args(&s("<data>x</data>")).unwrap()[1],
        "<data>x</data>"
    );
}

fn differing() -> heimr::fake::FakeSystem {
    let text = "blob = { base64 = \"AP8Q\" }\nlist = [{ at = 1999-01-01T00:00:00Z }]\nseen = 2026-12-24T10:30:00+02:00 # by hand\n";
    let sys = setup_as(
        "Air",
        &format!("{}\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\nkey = {{ base64 = \"AQ==\" }}\n\n[defaults_host.\"dev.h\"]\nseen = 1999-01-01T00:00:00Z\n", config(text)),
    );
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[
            ("blob", Value::Data(vec![1, 2])),
            ("list", Value::Array(Vec::new())),
            ("seen", date("2026-12-24T08:30:00Z")),
        ]),
    );
    sys.set_plist("defaults export dev.foo -", &dict(&[]));
    sys.set_plist("defaults -currentHost export dev.h -", &dict(&[]));
    sys.set_output_prefix("defaults write", 0, "");
    sys.set_output_prefix("defaults -currentHost write", 0, "");
    sys
}

#[test]
fn an_offset_is_the_same_moment_as_the_time_on_the_mac() {
    let sys = differing();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/dev.t/seen"), Status::InSync);
    assert_ne!(row_status(&rows, "defaults/dev.t/blob"), Status::InSync);
}

#[test]
fn apply_writes_dates_and_data_in_every_section() {
    let sys = differing();
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, None, None, options).unwrap();
    let calls: Vec<String> = sys
        .calls()
        .iter()
        .map(|c| c.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    for wanted in [
        "defaults write dev.t blob <data> AP8Q </data>",
        "defaults write dev.t list <array> <dict> <key>at</key> <date>1999-01-01T00:00:00Z</date> </dict> </array>",
        "defaults write dev.foo key <data> AQ== </data>",
        "defaults -currentHost write dev.h seen <date>1999-01-01T00:00:00Z</date>",
    ] {
        assert!(calls.iter().any(|c| c == wanted), "{wanted}\n{calls:#?}");
    }
    assert!(!calls.iter().any(|c| c.contains("write dev.t seen")));
}

#[test]
fn capture_keeps_the_lines_it_does_not_change() {
    let sys = differing();
    let before = format!("[heimr]\nrequires = \"0.4.0\"\n\n{}", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), before.as_bytes());
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    let filter = Some("dev.t/blob");
    commands::capture_to(&ctx, &mut state, Some("defaults"), filter, options).unwrap();
    assert_eq!(text(&sys), before.replace("\"AP8Q\"", "\"AQI=\""));
}

#[test]
fn capture_leaves_a_token_on_this_mac_and_takes_the_other_values() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let entries = dict(&[("used", Value::Array(vec![token.clone().into()]))]);
    let marked = format!("known = \"{token}\" # heimr: not a secret\n");
    let start = config(&format!("login = \"\"\nnested = 1\nsize = 1\n{marked}"));
    let sys = setup_as("Air", &start);
    let newer = token.replace("a1B2", "c3D4");
    let there = dict(&[
        ("login", token.clone().into()),
        ("nested", entries),
        ("size", int(2)),
        ("known", newer.clone().into()),
    ]);
    sys.set_plist("defaults export dev.t -", &there);
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    let kept = start.replace("size = 1", "size = 2");
    assert_eq!(text(&sys), kept.replace(&token, &newer));
}

#[test]
fn a_captured_value_is_in_sync_afterwards() {
    let sys = setup_as("Air", &config("blob = 1\nnested = 1\nseen = 1\n"));
    let nested = dict(&[
        ("data", Value::Data((0..200).collect())),
        ("when", Value::Array(vec![date("1970-01-01T00:00:00Z")])),
    ]);
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[
            ("blob", Value::Data(Vec::new())),
            ("nested", nested.clone()),
            ("seen", date("1999-12-31T23:59:59Z")),
        ]),
    );
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    assert!(
        text(&sys).contains("blob = { base64 = \"\" }"),
        "{}",
        text(&sys)
    );
    assert!(text(&sys).contains("seen = 1999-12-31T23:59:59Z"));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert!(rows.iter().all(|r| r.status == Status::InSync));
    let kept = resolved(&sys, "Air", "dev.t", "nested").unwrap();
    assert_eq!(canon(&toml_to_plist(&kept).unwrap()), canon(&nested));
}

fn set(sys: &heimr::fake::FakeSystem, setting: Setting, to: Option<&str>) -> Result<i32, String> {
    let (ctx, mut state) = load(sys);
    edit::set(&ctx, &mut state, setting, to).map_err(|e| format!("{e:#}"))
}

#[test]
fn set_writes_dates_and_data() {
    let sys = setup_as("Air", &config(""));
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[
            ("like", Value::Data(vec![1])),
            ("day", date("1999-01-01T00:00:00Z")),
        ]),
    );
    set(
        &sys,
        Setting::new("dev.t", "blob", "AP8Q").ty(Some("data")),
        None,
    )
    .unwrap();
    let noon = Setting::new("dev.t", "at", "2026-12-24T12:00:00+01:00");
    set(&sys, noon.ty(Some("date")), None).unwrap();
    set(&sys, Setting::new("dev.t", "like", "AQI="), None).unwrap();
    set(
        &sys,
        Setting::new("dev.t", "day", "2000-01-01T00:00:00Z"),
        None,
    )
    .unwrap();
    for line in [
        "blob = { base64 = \"AP8Q\" }",
        "at = 2026-12-24T11:00:00Z",
        "like = { base64 = \"AQI=\" }",
        "day = 2000-01-01T00:00:00Z",
    ] {
        assert!(text(&sys).contains(line), "{line}\n{}", text(&sys));
    }
}

fn requires(sys: &heimr::fake::FakeSystem) -> Option<String> {
    load(sys).0.config.requires().map(String::from)
}

#[test]
fn set_raises_the_required_version_for_values_an_older_heimr_cannot_read() {
    let app = "\n[apps.Foo]\ndomain = \"dev.foo\"\n";
    let new = || setup_as("Air", &format!("{}{app}", config("plain = 1\n")));
    let foo = Setting::new("-", "k", "AP8Q").app(Some("Foo"));
    for (setting, raised) in [
        (Setting::new("dev.t", "k", "AP8Q").ty(Some("data")), true),
        (
            Setting::new("dev.t", "k", "2026-12-24T08:30:00Z").ty(Some("date")),
            true,
        ),
        (foo.ty(Some("data")), true),
        (Setting::new("dev.t", "k", "AP8Q").ty(Some("string")), false),
        (Setting::new("dev.t", "k", "[1]").ty(Some("list")), false),
    ] {
        let sys = new();
        set(&sys, setting, None).unwrap();
        let want = raised.then(|| "0.4.0".to_string());
        assert_eq!(requires(&sys), want, "{}", text(&sys));
    }
    let newer = format!("[heimr]\nrequires = \"0.5.0\"\n\n{}", config(""));
    let sys = setup_as("Air", &newer);
    let data = Setting::new("dev.t", "k", "AP8Q").ty(Some("data"));
    set(&sys, data, None).unwrap();
    assert_eq!(requires(&sys).as_deref(), Some("0.5.0"));
}

#[test]
fn capture_raises_the_required_version_for_values_an_older_heimr_cannot_read() {
    let nested = Value::Array(vec![dict(&[("at", date("2000-01-01T00:00:00Z"))])]);
    for (value, raised) in [
        (Value::Data(vec![0, 255]), true),
        (nested, true),
        (int(2), false),
    ] {
        let app = "\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\nk = 1\n";
        let sys = setup_as("Air", &format!("{}{app}", config("k = 1\n")));
        for domain in ["dev.t", "dev.foo"] {
            let export = format!("defaults export {domain} -");
            sys.set_plist(&export, &dict(&[("k", value.clone())]));
        }
        let before = text(&sys);
        for area in ["defaults", "apps"] {
            sys.add_file(Path::new("/repo/heimr.toml"), before.as_bytes());
            let (ctx, mut state) = load(&sys);
            let options = CaptureOptions::default().all(true).yes(true);
            commands::capture_to(&ctx, &mut state, Some(area), None, options).unwrap();
            let want = raised.then(|| "0.4.0".to_string());
            assert_ne!(text(&sys), before);
            assert_eq!(requires(&sys), want, "{area}\n{}", text(&sys));
        }
    }
}

#[test]
fn binary_data_in_a_file_of_its_own_needs_no_newer_heimr() {
    let folder = dict(&[("Basic", dict(&[("Font", Value::Data(vec![1, 2]))]))]);
    for (config, domain) in [
        (
            "[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n",
            "dev.w",
        ),
        ("[machine.Air]\n", "com.apple.Terminal"),
    ] {
        let sys = setup_as("Air", config);
        let export = format!("defaults export {domain} -");
        sys.set_plist(&export, &dict(&[("Window Settings", folder.clone())]));
        let (ctx, mut state) = load(&sys);
        let area = if domain == "dev.w" {
            "defaults"
        } else {
            "terminal"
        };
        let options = CaptureOptions::default().all(true).yes(true);
        commands::capture_to(&ctx, &mut state, Some(area), None, options).unwrap();
        let toml = text(&sys);
        let rel = toml.split('"').find(|t| t.ends_with(".plist")).unwrap();
        assert!(
            sys.file(&Path::new("/repo").join(rel)).is_some(),
            "{domain}"
        );
        assert_eq!(requires(&sys), None, "{}", text(&sys));
    }
}

#[test]
fn raised_scenario() {
    if child() {
        let sys = setup_as("Air", &config(""));
        let data = Setting::new("dev.t", "k", "AP8Q").ty(Some("data"));
        set(&sys, data, None).unwrap();
    }
}

#[test]
fn a_raised_version_is_said_with_its_reason() {
    let out = printed!("raised_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("heimr.toml now contains requires = \"0.4.0\", because an older heimr cannot read dates and binary data"),
        "{out}"
    );
}

#[test]
fn set_takes_the_type_the_repository_has() {
    let sys = setup_as("Air", &config("blob = { base64 = \"AP8Q\" }\n"));
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    set(&sys, Setting::new("dev.t", "blob", "AQI="), None).unwrap();
    assert!(text(&sys).contains("blob = { base64 = \"AQI=\" }"));
}

#[test]
fn set_refuses_text_that_is_no_date_or_data() {
    let sys = setup_as("Air", &config(""));
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let before = text(&sys);
    for (value, kind, reason) in [
        ("0xff", "data", "looks like hexadecimal digits"),
        ("ff0", "data", "not valid Base64"),
        ("2026-12-24", "date", "a date without a time"),
        ("tomorrow", "date", "write it in UTC"),
        (
            "x",
            "blob",
            "bool, int, float, string, date, data, list or dict",
        ),
    ] {
        let setting = Setting::new("dev.t", "k", value).ty(Some(kind));
        let err = set(&sys, setting, None).unwrap_err();
        assert!(err.contains(reason), "{err}");
    }
    assert_eq!(text(&sys), before);
}

#[test]
fn set_does_not_turn_the_data_of_another_mac_into_text() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.defaults.\"dev.t\"]\nblob = { base64 = \"AP8Q\" }\nseen = 1999-01-01T00:00:00Z\n",
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    for (key, value, kind) in [
        ("blob", "AQI=", "--type data"),
        ("seen", "2000-01-01T00:00:00Z", "--type date"),
    ] {
        let err = set(
            &sys,
            Setting::new("dev.t", key, value),
            Some("machine:Mini"),
        );
        assert!(err.as_ref().unwrap_err().contains(kind), "{err:?}");
    }
}

#[test]
fn status_as_json_scenario() {
    if !child() {
        return;
    }
    let sys = differing();
    let (ctx, mut state) = load(&sys);
    let options = StatusOptions::default().json(true);
    commands::status(&ctx, &mut state, None, None, options).unwrap();
}

#[test]
fn json_names_dates_and_data_like_the_table() {
    let out = printed!("status_as_json_scenario");
    for part in [
        "\"repo\": \"<3 bytes 00ff10>\"",
        "\"mac\": \"<2 bytes 0102>\"",
        "\"repo\": \"1999-01-01T00:00:00Z\"",
    ] {
        assert!(out.contains(part), "{part}\n{out}");
    }
}

#[test]
fn an_unclear_value_is_skipped_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "Air",
        &config("day = 2026-12-24\nk = 1\nblob = { base64 = \"?\" }\n"),
    );
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    println!("{} row", rows.len());
}

#[test]
fn an_unclear_value_is_skipped_with_its_reason() {
    let out = printed!("an_unclear_value_is_skipped_scenario");
    assert!(
        out.contains("dev.t day holds a date without a time; "),
        "{out}"
    );
    assert!(
        out.contains("dev.t blob holds a text that is not valid Base64; skipped"),
        "{out}"
    );
    assert!(out.contains("1 row"), "{out}");
}

fn change(key: &str, new: Value) -> Change {
    Change {
        domain: "dev.t".into(),
        host: false,
        key: key.into(),
        old: None,
        new: Some(new),
    }
}

fn bookmark(len: usize) -> Vec<u8> {
    let mut data = vec![0; len];
    data[..4].copy_from_slice(b"book");
    data[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    data
}

#[test]
fn record_leaves_out_bookmarks_window_places_and_large_data() {
    let folder = Value::Array(vec![dict(&[("place", Value::Data(bookmark(200)))])]);
    for (key, value) in [
        ("folder", folder),
        ("libraryBookmark", Value::Data(vec![1; 9])),
        ("mainWindowFrame", Value::Data(vec![1; 9])),
        ("cloud", Value::Data(vec![1; 5000])),
        ("NSStatusItem Preferred Position Battery", int(204)),
    ] {
        assert!(is_noise(&change(key, value), &[]), "{key}");
    }
    for (key, value) in [
        ("color", Value::Data(vec![1; 300])),
        ("color", Value::Data(b"book of colors".to_vec())),
        ("windowFrameStyle", int(2)),
    ] {
        assert!(!is_noise(&change(key, value), &[]), "{key}");
    }
}

#[test]
fn record_leaves_out_the_time_of_something_that_just_happened() {
    let now = SystemTime::now();
    let at = |t: SystemTime| Value::Date(t.into());
    let hours = |n: u64| Duration::from_secs(n * 3600);
    assert!(is_noise(&change("synced", at(now)), &[]));
    assert!(!is_noise(&change("synced", at(now - hours(48))), &[]));
    assert!(!is_noise(&change("synced", at(now + hours(48))), &[]));
    assert!(values::changes_at("synced", &at(now + hours(1)), now));
}

#[test]
fn record_leaves_out_a_time_an_app_keeps_as_a_number() {
    const SECOND: f64 = 819_970_655.0;
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(978_307_200 + SECOND as u64);
    let checked = "report.LastSuccessfulCheckTime";
    let moves = |key: &str, v: Value| values::changes_at(key, &v, now);
    assert!(moves(checked, Value::Real(SECOND - 0.25)));
    assert!(moves(checked, int(SECOND as i64 - 80_000)));
    assert!(moves(checked, Value::Real(SECOND + 978_307_200.0)));
    for (key, value) in [
        ("startTime", int(9)),
        ("startTime", Value::Real(0.5)),
        (checked, Value::Real(SECOND - 200_000.0)),
        (checked, Value::Real(f64::NAN)),
        (checked, Value::String("819970655".into())),
        ("Timeout", Value::Real(SECOND)),
        ("size", Value::Real(SECOND)),
    ] {
        assert!(!moves(key, value.clone()), "{key} {value:?}");
    }
}

#[test]
fn check_names_what_cannot_be_written() {
    let sys = setup_as(
        "Air",
        &format!(
            "{}\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\nlate = 08:30:00\n",
            config("day = 2026-12-24\ngood = 2026-12-24T08:30:00Z\nblob = { base64 = \"AP8Q\" }\n")
        ),
    );
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap().join("\n");
    assert!(
        found.contains("defaults dev.t day holds a date without a time;"),
        "{found}"
    );
    assert!(
        found.contains("apps.Foo late holds a time without a date"),
        "{found}"
    );
    assert!(
        !found.contains("good") && !found.contains("blob"),
        "{found}"
    );
}

#[test]
fn check_looks_for_secrets_inside_data() {
    let key = values::encode(b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc");
    let login = values::encode(b"\x00\x01https://me:hunter2@example.com/x");
    let plain = values::encode(&[9; 30]);
    for (line, found) in [
        (format!("blob = {{ base64 = \"{key}\" }}"), true),
        (format!("blob = [1, {{ \"base64\" = '{key}' }}]"), true),
        (format!("blob = {{ base64 = \"{login}\" }}"), true),
        (format!("apiToken = {{ base64 = \"{plain}\" }}"), true),
        (format!("blob = {{ base64 = \"{plain}\" }}"), false),
        (
            format!("blob = {{ base64 = \"{key}\" }} # heimr: not a secret"),
            false,
        ),
    ] {
        let sys = setup_as("Air", &config(&format!("{line}\n")));
        let (ctx, _) = load(&sys);
        let problems = commands::problems(&ctx).unwrap().join("\n");
        assert_eq!(problems.contains("secret"), found, "{line}\n{problems}");
    }
}

fn in_a_plist(value: Value) -> Vec<u8> {
    let mut out = Vec::new();
    dict(&[("state", value)])
        .to_writer_binary(&mut out)
        .unwrap();
    out
}

#[test]
fn check_and_capture_look_into_a_plist_and_wide_text_kept_as_data() {
    let token = format!("xoxb-{}", "a1B2".repeat(13));
    let state = in_a_plist(token.clone().into());
    let quoted = format!("\u{feff}“{token}”");
    let wide: Vec<u8> = quoted.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for held in [&state, &wide] {
        let line = format!("blob = {{ base64 = \"{}\" }}\n", values::encode(held));
        let sys = setup_as("Air", &config(&line));
        let (ctx, _) = load(&sys);
        let problems = commands::problems(&ctx).unwrap().join("\n");
        assert!(problems.contains("holds binary data with what looks like a secret"));
    }

    let start = config("blob = 1\nsize = 1\nwide = 1\n");
    let sys = setup_as("Air", &start);
    let there = [("blob", state), ("wide", wide)];
    let mut there = dict(&there.map(|(name, held)| (name, Value::Data(held))));
    there
        .as_dictionary_mut()
        .unwrap()
        .insert("size".into(), int(2));
    sys.set_plist("defaults export dev.t -", &there);
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().all(true).yes(true);
    commands::capture_to(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    assert_eq!(text(&sys), start.replace("size = 1", "size = 2"));
}

fn many_places_for_one_text(size: usize) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    out.extend([0x4f, 0x12]);
    out.extend((size as u32).to_be_bytes());
    out.resize(14 + size, b'x');
    let table = out.len() as u64;
    out.extend([0, 0, 0, 8].repeat(size));
    out.extend([0, 0, 0, 0, 0, 0, 4, 4]);
    out.extend((size as u64).to_be_bytes());
    out.extend(0u64.to_be_bytes());
    out.extend(table.to_be_bytes());
    out
}

#[test]
fn data_made_to_mislead_is_read_without_a_crash_or_a_long_wait() {
    use heimr::areas::files::key_or_token_in_data as found;
    let began = std::time::Instant::now();
    assert_eq!(found(&many_places_for_one_text(400_000)), None);
    let nested = |levels: usize| {
        let token = format!("xoxb-{}", "a1B2".repeat(13)).into_bytes();
        (0..levels).fold(token, |held, _| in_a_plist(Value::Data(held)))
    };
    assert!(found(&nested(3)).is_some());
    assert_eq!(found(&nested(60)), None);
    let open = b"<plist><array><data>".repeat(100_000);
    assert_eq!(found(&open), None);
    assert!(began.elapsed() < Duration::from_secs(20));

    let whole = in_a_plist("für text".into());
    for at in 0..whole.len() {
        found(&whole[..at]);
        for byte in [0, 1, 0x4f, 0x5f, 0x6f, 0x7f, 0xff] {
            let mut damaged = whole.clone();
            damaged[at] = byte;
            found(&damaged);
        }
    }
}

#[test]
fn a_leap_second_is_refused_before_anything_is_written() {
    let sys = setup_as("Air", &config(""));
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    let setting = Setting::new("dev.t", "seen", "2016-12-31T23:59:60Z").ty(Some("date"));
    let said = set(&sys, setting, None).unwrap_err();
    assert!(said.contains("a date that does not exist"), "{said}");
    assert_eq!(text(&sys), config(""));
}

#[test]
fn a_whole_domain_with_fractions_of_a_second_is_in_sync() {
    let half = SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_500);
    let mut stored = Vec::new();
    dict(&[("seen", Value::Date(half.into()))])
        .to_writer_binary(&mut stored)
        .unwrap();
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"files/w.plist\"\n",
    );
    sys.add_file(std::path::Path::new("/repo/files/w.plist"), &stored);
    let status = |seen: &str| {
        sys.set_plist("defaults export dev.w -", &dict(&[("seen", date(seen))]));
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        row_status(&rows, "defaults/whole:dev.w")
    };
    assert_eq!(status("2023-11-14T22:13:20Z"), Status::InSync);
    assert_eq!(status("2023-11-14T22:13:21Z"), Status::New);
    assert_eq!(short(&Value::Date(half.into())), "2023-11-14T22:13:20Z");
}

#[test]
fn a_date_where_none_belongs_is_named_as_it_was_written() {
    let at = value("2026-12-24T08:30:00Z");
    let wrong = [
        heimr::areas::appearance::to_plist("dark", &at),
        heimr::areas::headless::to_val("sleep", &at),
        heimr::areas::headless::to_val("updates", &at),
        heimr::areas::headless::to_val("auto_login", &at),
    ];
    for refused in wrong {
        let said = format!("{:#}", refused.unwrap_err());
        assert!(said.contains(" 2026-12-24T08:30:00Z"), "{said}");
    }
}

fn arrays_in_text(levels: usize) -> Vec<u8> {
    let (open, close) = ("<array>".repeat(levels), "</array>".repeat(levels));
    let head = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>k</key>";
    format!("{head}{open}{close}</dict></plist>").into_bytes()
}

fn binary_plist(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    let mut places = Vec::new();
    for object in objects {
        places.push(out.len() as u32);
        out.extend(object);
    }
    let table = out.len() as u64;
    out.extend(places.iter().flat_map(|at| at.to_be_bytes()));
    out.extend([0, 0, 0, 0, 0, 0, 4, 4]);
    out.extend((objects.len() as u64).to_be_bytes());
    out.extend(0u64.to_be_bytes());
    out.extend(table.to_be_bytes());
    out
}

fn arrays_in_binary(levels: u32, each: u8, last: Vec<u8>) -> Vec<u8> {
    let named = |number: u32| number.to_be_bytes();
    let mut objects = vec![[vec![0xd1], named(1).to_vec(), named(2).to_vec()].concat()];
    objects.push(b"\x51k".to_vec());
    for level in 0..levels {
        let next = named(level + 3).repeat(usize::from(each));
        objects.push([vec![0xa0 | each], next].concat());
    }
    objects.push(last);
    binary_plist(&objects)
}

fn data_object(size: u32) -> Vec<u8> {
    let head = [&[0x4f, 0x12], size.to_be_bytes().as_slice()].concat();
    [head, vec![b'x'; size as usize]].concat()
}

#[test]
fn a_plist_made_to_crash_or_stall_heimr_is_refused_and_named() {
    let config = "[machine.Air]\n\n[defaults_whole]\n\"dev.w\" = \"files/w.plist\"\n\n[terminal]\nplist = \"files/w.plist\"\n";
    let long = data_object(40_000);
    let deep = "nests its values more than 128 levels deep, and heimr does not read such a file";
    let large = "unfolds to far more than it holds, and heimr does not read such a file";
    let old_style = [
        b"{k = ".to_vec(),
        b"(".repeat(200_000),
        b")".repeat(200_000),
        b";}".to_vec(),
    ];
    let began = std::time::Instant::now();
    for (plist, why) in [
        (arrays_in_text(200_000), deep),
        (arrays_in_text(128), deep),
        (arrays_in_binary(200_000, 1, vec![0xa0]), deep),
        (old_style.concat(), deep),
        (arrays_in_binary(10, 10, vec![0xa0]), large),
        (arrays_in_binary(4, 10, long), large),
        (b"broken".to_vec(), "is not a readable plist"),
    ] {
        assert!(heimr::plistutil::parse_dict(&plist).is_empty(), "{why}");
        let sys = setup_as("Air", config);
        sys.add_file(Path::new("/repo/files/w.plist"), &plist);
        let (ctx, state) = load(&sys);
        let problems = commands::problems(&ctx).unwrap();
        for place in ["shared: defaults_whole dev.w:", "shared: terminal plist"] {
            let line = format!("{place} files/w.plist {why}");
            assert!(problems.contains(&line), "{line}: {problems:?}");
        }
        let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
        let note = rows[0].entry.note.clone().unwrap();
        assert_eq!(note, format!("files/w.plist {why}"));
    }
    assert!(began.elapsed() < Duration::from_secs(120));
}

#[test]
fn a_large_or_nested_plist_of_a_mac_is_read_whole() {
    let read = |bytes: &[u8]| heimr::plistutil::try_parse_dict(bytes).map(|d| d.len());
    assert_eq!(read(&arrays_in_text(127)), Some(1));
    assert_eq!(read(&arrays_in_binary(127, 1, vec![0x09])), Some(1));
    assert_eq!(read(&arrays_in_binary(5, 10, vec![0x09])), Some(1));
    assert_eq!(read(&arrays_in_binary(3, 10, data_object(9_000))), Some(1));
    let text = "x".repeat(2_000);
    let many = (0..60_000).map(|n| {
        let held = [
            int(n),
            Value::String(format!("{n}{text}")),
            Value::Data(vec![7; 9]),
        ];
        (format!("key {n}"), Value::Array(held.to_vec()))
    });
    let many = Value::Dictionary(many.collect());
    let (mut xml, mut binary) = (Vec::new(), Vec::new());
    many.to_writer_xml(&mut xml).unwrap();
    many.to_writer_binary(&mut binary).unwrap();
    for bytes in [xml, binary] {
        assert!(heimr::plistutil::parse(&bytes).as_ref() == Some(&many));
    }
}

#[test]
fn a_token_is_found_in_a_plist_heimr_cannot_read() {
    use heimr::areas::files::{key_or_token_in_data, key_or_token_in_plist};
    let token = format!("xoxb-{}", "a1B2".repeat(13));
    let text = format!(
        "<plist version=\"1.0\"><dict><key>a</key><data>{}</data><key>b</key><date>2026-01-01T00:00:00+01:00</date></dict></plist>",
        values::encode(token.as_bytes())
    );
    let wide: Vec<u8> = token.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let wide = [&[0x6f, 0x10, token.len() as u8], wide.as_slice()].concat();
    let both = [&[0xa2], 1u32.to_be_bytes().as_slice(), &2u32.to_be_bytes()].concat();
    let year = [&[0x33], (-80_000_000_000f64).to_be_bytes().as_slice()].concat();
    let long_ago = binary_plist(&[both, wide, year]);
    for unread in [text.as_bytes(), &long_ago] {
        assert_eq!(heimr::plistutil::parse(unread), None);
        assert!(key_or_token_in_plist(unread).is_some());
    }
    for kind in ["bplist16", "bplist01", "bplist  "] {
        let mut other = binary_plist(&[b"\x09".to_vec()]);
        other.splice(
            ..8,
            [kind.as_bytes(), b" ", token.as_bytes(), b" "].concat(),
        );
        let table = other.len() as u64 - 36;
        let end = other.len() - 8;
        other[end..].copy_from_slice(&table.to_be_bytes());
        assert!(key_or_token_in_data(&other).is_some(), "{kind}");
        assert!(key_or_token_in_plist(&other).is_some(), "{kind}");
    }
}
