#![allow(dead_code, unused_imports, unused_macros)]

pub mod desk;

use heimr::areas::Area;
use heimr::commands::{self, Row};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::{Entry, Status};
use heimr::state::State;
use heimr::system::{Output, System};
use heimr::tomlutil::Layer;
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

pub const CHILD: &str = "HEIMR_TEST_CHILD";

pub const ONLY_PACKAGES: &str = "[machine.TestMac]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n";

pub const TRIO: &str = "[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[machine.Pro]\nprofiles = [\"work\"]\n\n[profile.work]\n\n[profile.dev]\n";

pub fn setup_as(me: &str, config: &str) -> FakeSystem {
    let sys = FakeSystem::new(me);
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys
}

pub fn committed<T: AsRef<str>>(sys: &FakeSystem, paths: &[T]) {
    let entry = |path: &T| format!("100644 blob aa\t{}\0", path.as_ref());
    let tree: String = paths.iter().map(entry).collect();
    sys.set_program("git", move |args| {
        let given = args.iter().position(|a| *a == "--").unwrap_or(args.len());
        let stdout = match args.get(2) {
            Some(&"rev-parse") if args.contains(&"--show-prefix") => Some("\n".to_string()),
            Some(&"rev-parse") => Some("true\n".to_string()),
            Some(&"ls-tree") => Some(tree.clone()),
            Some(&"hash-object") => Some("aa\n".repeat(args.len() - given - 1)),
            Some(&"cat-file") if args.contains(&"--batch") => Some("aa blob 0\n\n".to_string()),
            Some(&"status") => Some(String::new()),
            _ => None,
        };
        Output {
            code: stdout.is_none().into(),
            stdout: stdout.unwrap_or_default().into_bytes(),
            stderr: String::new(),
        }
    });
}

pub fn load(sys: &FakeSystem) -> (Ctx<'_>, State) {
    let machine = sys.computer_name().unwrap();
    let ctx = Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some(machine),
        Some(PathBuf::from("/state.json")),
    )
    .expect("ctx");
    let state = State::load(sys, &ctx.state_path).unwrap();
    (ctx, state)
}

pub fn load_as<'a>(sys: &'a FakeSystem, m: &str) -> (Ctx<'a>, State) {
    let ctx = Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some(m.into()),
        Some(PathBuf::from(format!("/state-{m}.json"))),
    )
    .expect("ctx");
    let state = State::load(sys, &ctx.state_path).unwrap();
    (ctx, state)
}

pub fn text(sys: &FakeSystem) -> String {
    sys.file_text(Path::new("/repo/heimr.toml")).unwrap()
}

pub fn copy_base(sys: &FakeSystem, base: &str) {
    let copy = heimr::base::stamped(&"0a1b2c3d".repeat(5), base);
    sys.add_file(Path::new("/repo/base.toml"), copy.as_bytes());
}

pub fn row_status(rows: &[Row], key: &str) -> Status {
    rows.iter()
        .find(|r| r.entry.key() == key)
        .map(|r| r.status)
        .unwrap_or_else(|| {
            panic!(
                "no row {key}; have {:?}",
                rows.iter().map(|r| r.entry.key()).collect::<Vec<_>>()
            )
        })
}

pub fn resolved(sys: &FakeSystem, m: &str, domain: &str, key: &str) -> Option<toml::Value> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap();
    d.defaults
        .get(&(domain.to_string(), false))
        .and_then(|k| k.get(key))
        .cloned()
}

pub fn capture_notes(
    sys: &FakeSystem,
    me: &str,
    area_name: &str,
    filter: Option<&str>,
    to: Option<Layer>,
) -> String {
    let (ctx, state) = load_as(sys, me);
    let rows = commands::collect(&ctx, &state, Some(area_name), filter).unwrap();
    let mut doc = ctx.load_doc().unwrap();
    let sel: Vec<&Entry> = rows.iter().map(|r| &r.entry).collect();
    let done = area(area_name)
        .capture(&ctx, &mut doc, &sel, to.as_ref())
        .unwrap();
    done.notes.join("\n")
}

pub fn dock_export(sys: &FakeSystem, apps: &[&str]) {
    use heimr::areas::dock::build_tile;
    let tiles: Vec<Value> = apps
        .iter()
        .map(|a| build_tile(a, false, sys, Path::new("/Users/test")).unwrap())
        .collect();
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[
            ("persistent-apps", Value::Array(tiles)),
            ("persistent-others", Value::Array(vec![])),
        ]),
    );
}

pub fn dict(pairs: &[(&str, Value)]) -> Value {
    let mut d = Dictionary::new();
    for (k, v) in pairs {
        d.insert(k.to_string(), v.clone());
    }
    Value::Dictionary(d)
}

pub fn int(i: i64) -> Value {
    Value::Integer(i.into())
}

pub fn s(x: &str) -> Value {
    Value::String(x.into())
}

pub fn xml(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    v.to_writer_xml(&mut out).unwrap();
    out
}

pub fn area(name: &str) -> Box<dyn Area> {
    heimr::areas::all()
        .into_iter()
        .find(|a| a.kind().name() == name)
        .unwrap()
}

pub fn quiet() {
    let flags = heimr::ui::Flags {
        quiet: true,
        ..Default::default()
    };
    heimr::ui::init(heimr::ui::Choice::Never, flags);
}

pub fn child() -> bool {
    std::env::var(CHILD).is_ok()
}

pub fn scenario_path(module: &str, scenario: &str) -> String {
    match module.split_once("::") {
        Some((_, inner)) => format!("{inner}::{scenario}"),
        None => scenario.to_string(),
    }
}

pub fn rerun_in(module: &str, scenario: &str) -> std::process::Output {
    rerun_from(&std::env::current_exe().unwrap(), module, scenario)
}

pub fn rerun_from(program: &Path, module: &str, scenario: &str) -> std::process::Output {
    let path = scenario_path(module, scenario);
    let out = std::process::Command::new(program)
        .args([path.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("running 1 test"),
        "no test is named {path}"
    );
    assert_ne!(
        out.status.code(),
        Some(101),
        "{path} failed: {}",
        all_of(&out)
    );
    out
}

fn all_of(out: &std::process::Output) -> String {
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    text(&out.stdout) + &text(&out.stderr)
}

pub fn printed_in(module: &str, scenario: &str) -> String {
    all_of(&rerun_in(module, scenario))
}

macro_rules! scenario {
    ($scenario:expr) => {
        $crate::support::scenario_path(module_path!(), $scenario)
    };
}

macro_rules! rerun {
    ($scenario:expr) => {
        $crate::support::rerun_in(module_path!(), $scenario)
    };
}

macro_rules! apart {
    ($test:expr) => {
        if !$crate::support::child() {
            let out = $crate::support::rerun_in(module_path!(), $test);
            assert!(
                out.status.success(),
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
    };
}

macro_rules! printed {
    ($scenario:expr) => {
        $crate::support::printed_in(module_path!(), $scenario)
    };
}

pub(crate) use apart;
pub(crate) use printed;
pub(crate) use rerun;
pub(crate) use scenario;
