use crate::support::{child, copy_base, dict, int, load, printed, row_status, s, setup_as, text};
use heimr::commands::{self, ApplyOptions};
use heimr::edit::{self, parse_value, Setting};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::plistutil::{canon, toml_to_plist};
use plist::{Dictionary, Value};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

fn mac(config: &str) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.set_plist("defaults export dev.t -", &dict(&[]));
    sys
}

fn set(sys: &FakeSystem, value: &str, ty: Option<&str>) -> Result<(), String> {
    let (ctx, mut state) = load(sys);
    let setting = Setting::new("dev.t", "k", value).ty(ty);
    edit::set(&ctx, &mut state, setting, None)
        .map(|code| assert_eq!(code, 0))
        .map_err(|e| format!("{e:#}"))
}

fn stored(sys: &FakeSystem) -> Value {
    let d = load(sys).0.desired;
    toml_to_plist(&d.defaults[&("dev.t".to_string(), false)]["k"]).unwrap()
}

#[test]
fn a_list_in_json_is_written_as_toml_and_applied() {
    let sys = mac("[machine.TestMac]\n");
    set(&sys, r#"["a", "it's \"b\"", 3, 1.0, true]"#, Some("list")).unwrap();
    let now = text(&sys);
    assert!(now.contains("k = [\n  \"a\",\n"), "{now}");
    assert!(now.contains("  3,\n  1.0,\n  true,\n]\n"), "{now}");
    let list = Value::Array(vec![
        s("a"),
        s("it's \"b\""),
        int(3),
        Value::Real(1.0),
        Value::Boolean(true),
    ]);
    assert_eq!(canon(&stored(&sys)), canon(&list));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(row_status(&rows, "defaults/dev.t/k"), Status::InSync);
    set(&sys, "[]", Some("array")).unwrap();
    assert!(text(&sys).contains("k = []"), "{}", text(&sys));
}

#[test]
fn a_dictionary_in_json_keeps_its_order_dates_and_data() {
    let sys = mac("[machine.TestMac]\n");
    let given = r#"{"z": 1, "a b": [{"base64": "AP8Q"}, {"date": "2026-12-24T09:30:00+01:00"}], "in": {"date": "soon"}}"#;
    set(&sys, given, Some("dict")).unwrap();
    let line = "k = { z = 1, \"a b\" = [{ base64 = \"AP8Q\" }, 2026-12-24T08:30:00Z], in = { date = \"soon\" } }\n";
    assert!(text(&sys).contains(line), "{}", text(&sys));
    let Value::Dictionary(d) = stored(&sys) else {
        panic!("{}", text(&sys));
    };
    let parts = d["a b"].as_array().unwrap();
    assert_eq!(parts[0], Value::Data(vec![0, 255, 16]));
    assert!(parts[1].as_date().is_some());
}

#[test]
fn a_changed_list_or_table_keeps_the_comments_of_what_stays() {
    let sys = mac("[defaults.\"dev.t\"]\nk = [\n  # first\n  \"a\", # always\n  \"b\",\n] # list\nother = 0x10 # hex\n");
    set(&sys, r#"["a", "c"]"#, Some("list")).unwrap();
    assert_eq!(
        text(&sys),
        "[defaults.\"dev.t\"]\nk = [\n  # first\n  \"a\", # always\n  \"c\",\n] # list\nother = 0x10 # hex\n"
    );
    let sys = mac("[defaults.\"dev.t\".k] # table\n# one\na = 0x01 # hex\nb = 2\n\n[defaults.\"dev.t\".k.in]\nx = 1 # deep\ny = 2\n");
    set(&sys, r#"{"a": 1, "in": {"x": 1}, "c": [1]}"#, Some("dict")).unwrap();
    assert_eq!(
        text(&sys),
        "[defaults.\"dev.t\".k] # table\n# one\na = 0x01 # hex\nc = [1]\n\n[defaults.\"dev.t\".k.in]\nx = 1 # deep\n"
    );
    set(&sys, "[2]", Some("list")).unwrap();
    assert_eq!(canon(&stored(&sys)), canon(&Value::Array(vec![int(2)])));
}

#[test]
fn what_heimr_toml_cannot_hold_is_refused_with_the_reason() {
    let config = "[defaults.\"dev.t\"]\nk = [1]\n";
    let sys = mac(config);
    let large = format!("[{{\"base64\": \"{}\"}}]", "AAAA".repeat(22000));
    let part = format!("{{\"base64\": \"{}\"}}", "AAAA".repeat(14000));
    let both = format!("[{part}, {part}]");
    for (ty, value, needle) in [
        ("list", both.as_str(), "the value holds more than 64 KiB"),
        ("list", "[null]", "cannot hold null"),
        ("list", "[18446744073709551615]", "too large for a number"),
        ("list", "[184467440737095516160]", "too large for a number"),
        ("dict", "[1]", "it is a list"),
        ("list", "{\"a\": 1}", "it is a dictionary"),
        ("list", "7", "it is a number"),
        ("list", "", "takes a list in JSON"),
        ("list", "a, b", "takes a list in JSON"),
        ("list", "[1] x", "trailing characters"),
        ("dict", "{a: 1}", "takes a dictionary in JSON"),
        ("dict", "{\"a\": 1, \"a\": 2}", "\"a\" is there twice"),
        ("dict", "{\"base64\": \"AP8Q\"}", "--type data"),
        (
            "dict",
            "{\"date\": \"2026-12-24T08:30:00Z\"}",
            "--type date",
        ),
        ("list", "[{\"base64\": \"0xFF\"}]", "hexadecimal digits"),
        ("list", "[{\"base64\": \"AP8\"}]", "not valid Base64"),
        ("list", large.as_str(), "64 KiB"),
        ("lst", "[1]", "data, list or dict"),
    ] {
        let why = set(&sys, value, Some(ty)).expect_err(value);
        assert!(why.contains(needle), "{ty} {needle}: {why}");
        assert_eq!(text(&sys), config, "{needle}");
    }
}

#[test]
fn a_key_that_holds_a_list_on_the_mac_takes_json_without_a_type() {
    let sys = mac("[machine.TestMac]\n");
    let mut table = Dictionary::new();
    table.insert("k".into(), Value::Array(vec![s("a")]));
    sys.set_plist("defaults export dev.t -", &Value::Dictionary(table));
    let why = set(&sys, "b", None).unwrap_err();
    assert!(
        why.contains("holds an array") && why.contains("as in '[\"a\", \"b\"]'"),
        "{why}"
    );
    set(&sys, "[\"b\"]", None).unwrap();
    assert!(text(&sys).contains("k = [\"b\"]"), "{}", text(&sys));
    let table = parse_value("{\"a\": 1}", None, Some(&dict(&[])));
    assert_eq!(table.unwrap(), dict(&[("a", int(1))]));
}

#[test]
fn a_list_in_the_repository_needs_the_type_to_be_replaced() {
    let config = "[defaults.\"dev.t\"]\nk = [1]\n";
    let sys = mac(config);
    let why = set(&sys, "[2]", None).unwrap_err();
    assert!(why.contains("--type list"), "{why}");
    assert_eq!(text(&sys), config);
    let sys = mac("[machine.TestMac]\n");
    copy_base(&sys, config);
    let why = set(&sys, "[2]", None).unwrap_err();
    assert!(
        why.contains("--type list") && why.contains("base.toml"),
        "{why}"
    );
    set(&sys, "[2]", Some("list")).unwrap();
    assert!(
        text(&sys).contains("[defaults.\"dev.t\"]\nk = [2]"),
        "{}",
        text(&sys)
    );
}

#[test]
fn an_app_and_a_key_of_this_computer_take_lists_too() {
    let sys = mac("[apps.Tee]\ndomain = \"dev.t\"\n");
    sys.set_plist("defaults -currentHost export dev.t -", &dict(&[]));
    let (ctx, mut state) = load(&sys);
    let app = Setting::new("Tee", "k", "{\"a\": 1}").ty(Some("dict"));
    edit::set(&ctx, &mut state, app.app(Some("Tee")), None).unwrap();
    let (ctx, mut state) = load(&sys);
    let host = Setting::new("dev.t", "h", "[1]")
        .ty(Some("list"))
        .host(true);
    edit::set(&ctx, &mut state, host, None).unwrap();
    let now = text(&sys);
    assert!(now.contains("[apps.Tee.values]\nk = { a = 1 }"), "{now}");
    assert!(now.contains("[defaults_host.\"dev.t\"]\nh = [1]"), "{now}");
}

#[test]
fn text_dates_child() {
    if child() {
        let sys = mac("[machine.TestMac]\n");
        set(&sys, "[\"2026-12-24T08:30:00Z\"]", Some("list")).unwrap();
        assert!(text(&sys).contains("k = [\"2026-12-24T08:30:00Z\"]"));
    }
}

#[test]
fn a_date_in_a_list_that_stays_text_is_named() {
    let out = printed!("text_dates_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("is kept as text; {\"date\": \"2026-12-24T08:30:00Z\"}"),
        "{out}"
    );
}

#[test]
fn an_emptied_dictionary_stays_in_the_file() {
    let config = "[defaults.\"dev.t\".k.inner]\nx = 1\n\n[defaults.\"dev.t\".other]\ny = 1\n";
    let sys = mac(config);
    set(&sys, "{}", Some("dict")).unwrap();
    assert_eq!(stored(&sys), dict(&[]));
    for config in [
        "[defaults.\"dev.t\".k]\nsize.width = 800\nsize.height = 600\n",
        "[defaults.\"dev.t\"]\nk = { size.width = 800, size.height = 600 }\n",
        "[defaults.\"dev.t\".k.size.deep]\nwidth = 800\n",
    ] {
        let sys = mac(config);
        set(&sys, r#"{"size": {}, "zoom": 2}"#, Some("dict")).unwrap();
        let wanted = dict(&[("size", dict(&[])), ("zoom", int(2))]);
        assert_eq!(canon(&stored(&sys)), canon(&wanted), "{}", text(&sys));
    }
}

const ENTRIES: &str = "[machine.TestMac]\n\n# the list\n[[defaults.\"dev.t\".k]]\nq = 1 # first\n\n# about two\n[[defaults.\"dev.t\".k]]\nq = 2\n\n[defaults.\"dev.t\".k.in]\nx = 0x01 # deep\n\n[settings]\nadvice = true\n";

#[test]
fn the_tables_of_a_list_keep_their_comments() {
    let two = "# about two\n[[defaults.\"dev.t\".k]]\nq = 2\n\n[defaults.\"dev.t\".k.in]\nx = 0x01 # deep\n";
    let one = "# the list\n[[defaults.\"dev.t\".k]]\nq = 1 # first\n";
    let new = |n: u8| format!("[[defaults.\"dev.t\".k]]\nq = {n}\n");
    let (json_one, json_two) = (r#"{"q": 1}"#, r#"{"q": 2, "in": {"x": 1}}"#);
    for (value, blocks) in [
        (
            format!("[{json_one}, {json_two}]"),
            vec![one.into(), two.into()],
        ),
        (
            format!("[{json_one}, {json_two}, {{\"q\": 3}}]"),
            vec![one.into(), two.into(), new(3)],
        ),
        (
            format!("[{{\"q\": 3}}, {json_one}, {{\"q\": 4}}, {json_two}]"),
            vec![new(3), one.into(), new(4), two.to_string()],
        ),
        (
            format!("[{json_two}, {json_one}]"),
            vec![two.into(), one.into()],
        ),
        (format!("[{json_two}]"), vec![two.to_string()]),
        (r#"[{"q": 3}]"#.to_string(), vec![new(3)]),
    ] {
        let sys = mac(ENTRIES);
        set(&sys, &value, Some("list")).unwrap();
        let wanted = format!(
            "[machine.TestMac]\n\n{}\n[settings]\nadvice = true\n",
            blocks.join("\n")
        );
        assert_eq!(text(&sys), wanted, "{value}");
    }
    for (value, line) in [("[]", "k = []\n"), ("[1]", "k = [1]\n")] {
        let sys = mac(ENTRIES);
        set(&sys, value, Some("list")).unwrap();
        assert!(text(&sys).contains(line), "{}", text(&sys));
        assert!(!text(&sys).contains("[["), "{}", text(&sys));
    }
}

#[test]
fn lists_inside_a_moved_table_move_with_it() {
    let one = "[[defaults.\"dev.t\".k]]\nq = 1\n\n[[defaults.\"dev.t\".k.in]]\nx = 1 # one\n";
    let two = "[[defaults.\"dev.t\".k]]\nq = 2\n\n[[defaults.\"dev.t\".k.in]]\nx = 2 # two\n";
    let sys = mac(&format!("[machine.TestMac]\n\n{one}\n{two}"));
    let value = r#"[{"q": 2, "in": [{"x": 2}]}, {"q": 1, "in": [{"x": 1}]}]"#;
    set(&sys, value, Some("list")).unwrap();
    assert_eq!(text(&sys), format!("[machine.TestMac]\n\n{two}\n{one}"));
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % sides
    }

    fn value(&mut self, depth: u64) -> serde_json::Value {
        match self.roll(if depth == 0 { 2 } else { 6 }) {
            0 => serde_json::json!(self.roll(3)),
            1 => serde_json::json!("it's \"b\""),
            2 | 3 => {
                let tables = self.roll(2) == 0;
                let count = self.roll(4);
                let one = |dice: &mut Dice| match tables {
                    true => dice.table(depth - 1),
                    false => dice.value(depth - 1),
                };
                (0..count).map(|_| one(self)).collect()
            }
            _ => self.table(depth - 1),
        }
    }

    fn table(&mut self, depth: u64) -> serde_json::Value {
        let mut out = serde_json::Map::new();
        for key in ["a", "b c", "d"] {
            if self.roll(2) == 0 {
                out.insert(key.into(), self.value(depth));
            }
        }
        out.into()
    }

    fn written(&mut self, v: &serde_json::Value, inline: bool) -> Item {
        let tables = |list: &[serde_json::Value]| {
            !list.is_empty() && list.iter().all(serde_json::Value::is_object)
        };
        match v {
            serde_json::Value::Object(fields) => {
                let mut table = Table::new();
                let form = if inline { 0 } else { self.roll(4) };
                for (key, v) in fields {
                    let v = self.written(v, form == 0 || form == 1);
                    table.insert(key, v);
                }
                table.set_dotted(form == 1);
                table.set_implicit(form == 2);
                match form {
                    0 => Item::Value(table.into_inline_table().into()),
                    _ => Item::Table(table),
                }
            }
            serde_json::Value::Array(list) if !inline && tables(list) => {
                let mut all = ArrayOfTables::new();
                for one in list {
                    let mut table = self.written(one, false).into_table().unwrap();
                    table.set_dotted(false);
                    table.set_implicit(false);
                    all.push(table);
                }
                Item::ArrayOfTables(all)
            }
            serde_json::Value::Array(list) => {
                let one = |v| self.written(v, true).into_value().unwrap();
                Item::Value(list.iter().map(one).collect::<toml_edit::Array>().into())
            }
            serde_json::Value::String(text) => toml_edit::value(text),
            other => toml_edit::value(other.as_i64().unwrap()),
        }
    }
}

#[test]
fn whatever_was_there_before_the_new_value_is_what_the_file_holds() {
    let mut dice = Dice(7);
    for round in 0..400 {
        let old = dice.table(3);
        let mut doc: DocumentMut = "[machine.TestMac]\n\n[defaults.\"dev.t\"]\n"
            .parse()
            .unwrap();
        doc["defaults"]["dev.t"]["k"] = dice.written(&old, false);
        doc["settings"]["advice"] = toml_edit::value(true);
        if let Some(table) = doc["defaults"]["dev.t"]["k"].as_table_mut() {
            table.set_dotted(false);
        }
        let config = doc.to_string();
        let new = match dice.roll(2) {
            0 => dice.table(3),
            _ => {
                let mut near = old.clone();
                for (_, v) in near.as_object_mut().unwrap() {
                    if dice.roll(3) == 0 {
                        *v = dice.value(2);
                    }
                }
                near
            }
        };
        let sys = mac(&config);
        set(&sys, &new.to_string(), Some("dict")).unwrap();
        let fresh = mac("[machine.TestMac]\n");
        set(&fresh, &new.to_string(), Some("dict")).unwrap();
        assert_eq!(
            canon(&stored(&sys)),
            canon(&stored(&fresh)),
            "round {round}: {new}\n{config}\n{}",
            text(&sys)
        );
    }
}
