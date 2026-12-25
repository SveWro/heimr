#![allow(dead_code, unused_imports, unused_macros)]

use heimr::areas::Area;
use heimr::commands::{self, Row};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::{Entry, Status};
use heimr::state::State;
use heimr::system::System;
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

pub fn committed(sys: &FakeSystem, paths: &[&str]) {
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    for path in paths {
        let kept = format!("git -C /repo rev-parse --verify --quiet HEAD:./{path}");
        sys.set_output(&kept, 0, "aa\n");
        sys.set_output(&format!("git -C /repo hash-object -- {path}"), 0, "aa\n");
    }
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
    let path = scenario_path(module, scenario);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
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
    out
}

pub fn printed_in(module: &str, scenario: &str) -> String {
    let out = rerun_in(module, scenario);
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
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
