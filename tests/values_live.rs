use heimr::plistutil::{canon, parse, write_value_args};
use plist::{Date, Dictionary, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let dir = std::env::temp_dir().join(format!("heimr-values-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn plist(&self) -> PathBuf {
        self.0.join("values.plist")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.plist());
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn defaults(args: &[&str]) -> Vec<u8> {
    let out = Command::new("/usr/bin/defaults")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "defaults {}: {}",
        args[0],
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn write(file: &Path, key: &str, v: &Value) {
    let file = file.to_str().unwrap();
    let mut args = vec!["write".to_string(), file.into(), key.into()];
    args.extend(write_value_args(v).unwrap());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    defaults(&args);
}

fn date(text: &str) -> Value {
    Value::Date(Date::from_xml_format(text).unwrap())
}

#[test]
fn the_defaults_tool_gives_back_what_heimr_wrote() {
    let folder = Folder::new();
    let mut nested = Dictionary::new();
    nested.insert("a & <b>".into(), Value::Data(vec![0, 255, 16]));
    nested.insert("when".into(), date("2001-01-01T00:00:00Z"));
    let values = [
        ("empty", Value::Data(Vec::new())),
        ("all", Value::Data((0..=255).collect())),
        (
            "largest",
            Value::Data(vec![0xa5; heimr::values::LARGEST_DATA]),
        ),
        ("first", date("0000-01-01T00:00:00Z")),
        ("one", date("0001-01-01T00:00:00Z")),
        ("epoch", date("1970-01-01T00:00:00Z")),
        ("leap", date("2024-02-29T23:59:59Z")),
        ("last", date("9999-12-31T23:59:59Z")),
        (
            "nested",
            Value::Array(vec![Value::Dictionary(nested), Value::Data(vec![1])]),
        ),
    ];
    let file = folder.plist();
    for (key, v) in &values {
        write(&file, key, v);
    }
    let read = parse(&defaults(&["export", file.to_str().unwrap(), "-"])).unwrap();
    let read = read.as_dictionary().unwrap();
    for (key, v) in &values {
        assert_eq!(read.get(key).map(canon), Some(canon(v)), "{key}");
    }
}
