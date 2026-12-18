use crate::support::{dict, int, load, s, setup_as, text, xml};
use heimr::areas::menubar::extra_path;
use heimr::commands;
use heimr::commands::{ApplyOptions, CaptureOptions, StatusOptions};
use heimr::ctx::Ctx;
use heimr::edit::Setting;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::state::State;
use heimr::system::System;
use plist::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CONFIG: &str = r#"wallpaper = { source = "file", path = "files/wallpaper/x.jpg", title = "Test" }

[machine.TestMac]

[sudo]
touch_id = true

[packages]
taps = [{ name = "me/mac", url = "ssh://git/me/mac.git", trusted = true }]
formulae = ["gh"]
casks = [{ name = "element", appdir = "/Applications/Messenger" }]
appstore = [{ name = "Keynote", id = 361285480 }]
vscode = ["ocamllabs.ocaml-platform"]
cargo = ["cargo-audit"]
go = ["github.com/wjdp/htmltest"]
npm = ["yarn"]
uv = ["ruff"]

[defaults."com.apple.finder"]
ShowPathbar = true

[defaults_host."com.apple.screensaver"]
idleTime = 600

[defaults_reset]
"com.apple.dock" = ["autohide"]

[defaults_whole]
"com.apple.symbolichotkeys" = "files/defaults/hotkeys.plist"

[apps.Stats]
domain = "eu.exelban.Stats"

[apps.Stats.values]
CPU_state = false

[appearance]
scrollbars = "WhenScrolling"

[menubar]
hide_extras = ["TimeMachine"]

[terminal]
plist = "files/defaults/com.apple.Terminal.plist"

[dock]
left = ["/Applications/Safari.app"]
right = ["~/Downloads"]
"#;

fn mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), CONFIG.as_bytes());
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"export A=1\n");
    sys.add_file(
        Path::new("/repo/files/home/.config/tool/a.toml"),
        b"x = 1\n",
    );
    sys.add_file(Path::new("/Users/test/.zshrc"), b"export A=1\n");
    sys.add_file(Path::new("/Users/test/.config/tool/a.toml"), b"x = 2\n");
    sys.add_file(
        Path::new("/etc/pam.d/sudo_local"),
        b"auth       sufficient     pam_tid.so\n",
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[{"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]}],"casks":[]}"#,
    );
    sys.set_output("brew tap", 0, "me/mac\n");
    sys.set_output("mas list", 0, "361285480  Keynote  (14.1)\n");
    sys.set_output("code --list-extensions", 0, "ocamllabs.ocaml-platform\n");
    sys.add_file(
        Path::new("/Users/test/.cargo/.crates2.json"),
        br#"{"installs":{"cargo-audit 0.21.0 (registry+https://github.com/rust-lang/crates.io-index)":{}}}"#,
    );
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.add_file(Path::new("/Users/test/go/bin/htmltest"), b"bin");
    sys.set_output(
        "go version -m /Users/test/go/bin/htmltest",
        0,
        "x: go1.26\n\tpath\tgithub.com/wjdp/htmltest\n",
    );
    sys.set_output(
        "npm ls -g --json --depth=0",
        0,
        r#"{"dependencies":{"npm":{},"yarn":{}}}"#,
    );
    sys.set_output("uv tool list", 0, "ruff v0.6.9\n- ruff\n");
    sys.set_plist(
        "defaults export com.apple.finder -",
        &dict(&[("ShowPathbar", Value::Boolean(false))]),
    );
    sys.set_plist(
        "defaults -currentHost export com.apple.screensaver -",
        &dict(&[("idleTime", Value::Integer(600.into()))]),
    );
    sys.set_plist(
        "defaults export com.apple.dock -",
        &dict(&[("autohide", Value::Boolean(true))]),
    );
    let hotkeys = dict(&[(
        "AppleSymbolicHotKeys",
        dict(&[("64", dict(&[("enabled", Value::Boolean(true))]))]),
    )]);
    sys.add_file(
        Path::new("/repo/files/defaults/hotkeys.plist"),
        &xml(&hotkeys),
    );
    sys.set_plist("defaults export com.apple.symbolichotkeys -", &hotkeys);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &dict(&[("CPU_state", Value::Boolean(false))]),
    );
    sys.add_dir(Path::new("/Applications/Stats.app"));
    sys.set_plist(
        "defaults export NSGlobalDomain -",
        &dict(&[("AppleShowScrollBars", s("WhenScrolling"))]),
    );
    sys.set_plist(
        "defaults export com.apple.systemuiserver -",
        &dict(&[(
            "menuExtras",
            Value::Array(vec![s(&extra_path("VPN")), s(&extra_path("TimeMachine"))]),
        )]),
    );
    sys.add_file(
        Path::new("/System/Library/CoreServices/Menu Extras/TimeMachine.menu/Contents/Info.plist"),
        &xml(&dict(&[(
            "CFBundleIdentifier",
            s("com.apple.menuextra.TimeMachine"),
        )])),
    );
    let basic = dict(&[("name", s("Basic")), ("Bell", Value::Boolean(false))]);
    let terminal = dict(&[
        ("Window Settings", dict(&[("Basic", basic)])),
        ("Default Window Settings", s("Basic")),
    ]);
    sys.add_file(
        Path::new("/repo/files/defaults/com.apple.Terminal.plist"),
        &xml(&terminal),
    );
    sys.set_plist("defaults export com.apple.Terminal -", &terminal);
    sys.add_dir(Path::new("/Applications/Safari.app"));
    sys.add_dir(Path::new("/Users/test/Downloads"));
    sys.add_file(
        Path::new("/repo/files/wallpaper/x.jpg"),
        b"\xFF\xD8\xFFJPEGDATA",
    );
    sys.set_output(
        "wallpaper get",
        0,
        "/System/Library/Desktop Pictures/Foo.heic\n\n",
    );
    sys
}

fn repo_values(sys: &FakeSystem) -> BTreeMap<String, String> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, None, None)
        .unwrap()
        .iter()
        .filter(|r| r.entry.repo.is_some())
        .map(|r| (r.entry.key(), r.entry.repo_canon()))
        .collect()
}

const STATE: &str = r#"{
  "entries": {
    "appearance/scrollbars": {
      "at": 1761955200,
      "value": "s:\"WhenScrolling\""
    },
    "apps/Stats/CPU_state": {
      "at": 1761955200,
      "value": "b:false"
    },
    "defaults/com.apple.dock/autohide": {
      "at": 1761955200,
      "value": "<absent>"
    },
    "defaults/com.apple.finder/ShowPathbar": {
      "at": 1761955200,
      "value": "b:true"
    },
    "defaults/host:com.apple.screensaver/idleTime": {
      "at": 1761955200,
      "value": "i:600"
    },
    "defaults/whole:com.apple.symbolichotkeys": {
      "at": 1761955200,
      "value": "{\"AppleSymbolicHotKeys\"={\"64\"={\"enabled\"=b:true}}}"
    },
    "dock/left": {
      "at": 1761955200,
      "value": "list:/Applications/Safari.app"
    },
    "dock/right": {
      "at": 1761955200,
      "value": "list:~/Downloads"
    },
    "files/.config/tool/a.toml": {
      "at": 1761955200,
      "value": "sha256:9e26bf369911c45c243c684147b23fc9e1dcfcf257d299a1c632016a6fcd33f4"
    },
    "files/.zshrc": {
      "at": 1761955200,
      "value": "sha256:8cb53e8a30d51d1b2556a8c82eda25b84a453949f542ca0cd91e5e079d63ec8c"
    },
    "menubar/extra/TimeMachine": {
      "at": 1761955200,
      "value": "<absent>"
    },
    "packages/cargo/cargo-audit": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/cask/element": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/formula/gh": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/go/github.com/wjdp/htmltest": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/mas/361285480": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/npm/yarn": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/tap/me/mac": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/uv/ruff": {
      "at": 1761955200,
      "value": "present"
    },
    "packages/vscode/ocamllabs.ocaml-platform": {
      "at": 1761955200,
      "value": "present"
    },
    "sudo/touch_id": {
      "at": 1761955200,
      "value": "present"
    },
    "terminal/key/Default Window Settings": {
      "at": 1761955200,
      "value": "s:\"Basic\""
    },
    "terminal/profile/Basic": {
      "at": 1761955200,
      "value": "{\"Bell\"=b:false,\"name\"=s:\"Basic\"}"
    },
    "wallpaper/desktop": {
      "at": 1761955200,
      "value": "list:/Users/test/Pictures/heimr/x.jpg"
    }
  }
}"#;

#[test]
fn a_state_file_from_an_earlier_heimr_still_names_every_entry() {
    let fixture: serde_json::Value = serde_json::from_str(STATE).unwrap();
    let recorded: BTreeMap<String, String> = fixture["entries"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v["value"].as_str().unwrap().to_string()))
        .collect();
    let sys = mac();
    assert_eq!(repo_values(&sys), recorded);
    sys.add_file(Path::new("/state.json"), STATE.as_bytes());
    let (ctx, state) = load(&sys);
    let changed: Vec<String> = commands::collect(&ctx, &state, None, None)
        .unwrap()
        .iter()
        .filter(|r| r.status != Status::InSync)
        .map(|r| format!("{} {:?}", r.entry.key(), r.status))
        .collect();
    assert_eq!(
        changed,
        vec![
            "files/.config/tool/a.toml Capture",
            "packages/cask/element Capture",
            "defaults/com.apple.finder/ShowPathbar Capture",
            "defaults/com.apple.dock/autohide Capture",
            "menubar/extra/TimeMachine Capture",
            "dock/left Capture",
            "dock/right Capture",
            "wallpaper/desktop Capture",
        ]
    );
}

#[test]
fn an_app_store_entry_carries_its_name_beside_the_label() {
    let sys = mac();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let store = "packages/mas/361285480";
    let r = rows.iter().find(|r| r.entry.key() == store).unwrap();
    assert_eq!(r.entry.display.as_deref(), Some("Keynote"));
    assert_eq!(r.entry.label, "mas Keynote (361285480)");
    assert!(commands::names_entry(&r.entry, "Keynote"));
    assert!(commands::filter_matches(&r.entry, "Keynote"));
    assert!(rows
        .iter()
        .filter(|r| r.entry.key() != store)
        .all(|r| r.entry.display.is_none()));
}

fn ctx_for<'a>(sys: &'a FakeSystem, machine: &str) -> (Ctx<'a>, State) {
    let ctx = Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some(machine.into()),
        Some(PathBuf::from(format!("/state-{machine}.json"))),
    )
    .expect("ctx");
    let state = State::load(sys, &ctx.state_path).unwrap();
    (ctx, state)
}

#[test]
fn first_contact_records_what_this_mac_lacks_for_this_mac_only() {
    let cfg = "[machine.Air]\n\n[machine.Mini]\n\n[packages]\nformulae = [\"gh\", \"wget\"]\n\n[defaults.\"dev.test\"]\nk = 1\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.Stats.values]\ntheme = \"dark\"\n";
    let sys = FakeSystem::new("Mini");
    sys.add_file(Path::new("/repo/heimr.toml"), cfg.as_bytes());
    sys.set_output("brew info --json=v2 --installed", 0, r#"{"formulae":[{"name":"gh","full_name":"gh","installed":[{"installed_on_request":true}]}],"casks":[]}"#);
    sys.set_output("brew tap", 0, "");
    sys.set_output("mas list", 0, "");
    sys.set_plist("defaults export dev.test -", &dict(&[]));
    sys.set_plist("defaults export eu.exelban.Stats -", &dict(&[]));
    let (ctx, mut state) = ctx_for(&sys, "Mini");
    for area in ["packages", "defaults", "apps"] {
        commands::capture_to(
            &ctx,
            &mut state,
            Some(area),
            None,
            CaptureOptions::default().all(true).yes(true),
        )
        .unwrap();
    }
    let t = text(&sys);
    assert!(
        t.contains("[packages]\nformulae = [\"gh\", \"wget\"]"),
        "shared list untouched: {t}"
    );
    assert!(
        t.contains("[machine.Mini.packages]\nformulae = [\"-wget\"]"),
        "{t}"
    );
    assert!(t.contains("[defaults.\"dev.test\"]\nk = 1"), "{t}");
    assert!(
        t.contains("[machine.Mini.defaults_reset]\n\"dev.test\" = [\"k\"]"),
        "{t}"
    );
    assert!(
        t.contains("theme = \"dark\""),
        "app values are never deleted by first contact: {t}"
    );
    let cfg = heimr::config::Config::parse(&t).unwrap();
    assert!(cfg
        .desired_for("Air")
        .unwrap()
        .formulae
        .contains(&"wget".to_string()));
}

#[test]
fn unreadable_domains_never_become_last_synced() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.locked\"]\nk = 1\n");
    sys.set_output("defaults export dev.locked -", 1, "");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, Status::Unreadable);
    commands::remember_in_sync(&rows, &mut state);
    assert!(state.get("defaults/dev.locked/k").is_none());
    sys.set_plist("defaults export dev.locked -", &dict(&[("k", int(99))]));
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(rows[0].status, Status::New);
}

fn files_case(repo: &[u8], mac: &[u8], mode: u32) -> FakeSystem {
    let sys = setup_as(
        "Air",
        "[files]\nmode = { \".ssh/config\" = \"600\" }\n\n[machine.Air]\n",
    );
    sys.add_file(Path::new("/repo/files/home/.ssh/config"), repo);
    sys.write(Path::new("/Users/test/.ssh/config"), mac, Some(mode))
        .unwrap();
    sys
}

#[test]
fn old_last_synced_hashes_migrate_to_the_mode_aware_form() {
    use heimr::areas::files::sha256;
    let old = format!("sha256:{}", sha256(b"Host x\n"));
    let status_with_old_state = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        state.set("files/.ssh/config", old.clone());
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        rows[0].status
    };
    assert_eq!(
        status_with_old_state(&files_case(b"Host x\n", b"Host x\n", 0o600)),
        Status::InSync
    );
    assert_eq!(
        status_with_old_state(&files_case(b"Host x\n", b"Host y\n", 0o600)),
        Status::Capture,
        "the Mac changed the content"
    );
    assert_eq!(
        status_with_old_state(&files_case(b"Host z\n", b"Host x\n", 0o600)),
        Status::Apply,
        "the repo changed the content"
    );
    assert_eq!(
        status_with_old_state(&files_case(b"Host x\n", b"Host x\n", 0o644)),
        Status::Apply,
        "only the mode drifted"
    );
}

fn status(rows: &[commands::Row], id: &str) -> Status {
    rows.iter()
        .find(|r| r.entry.id == id)
        .map(|r| r.status)
        .unwrap_or_else(|| panic!("no row {id}"))
}

#[test]
fn unreadable_domains_get_no_invented_last_synced_value() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[apps.Blocked]\ndomain = \"dev.blocked\"\n",
    );
    sys.set_output("defaults export dev.blocked -", 1, "");
    let (ctx, mut state) = load(&sys);
    heimr::edit::set(
        &ctx,
        &mut state,
        Setting::new("Blocked", "a", "5").app(Some("Blocked")),
        None,
    )
    .unwrap();
    assert!(state.get("apps/Blocked/a").is_none());
    heimr::edit::reset(&ctx, &mut state, "dev.blocked", "b", None).unwrap();
    assert!(state.get("defaults/dev.blocked/b").is_none());
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, None, None).unwrap();
    assert!(rows.iter().all(commands::unreadable));
    commands::remember_in_sync(&rows, &mut state);
    assert!(state.get("apps/Blocked/a").is_none());
}

#[test]
fn capture_leaves_the_last_synced_value_to_the_next_status() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.t/k", "i:1".into());
    state.save(&sys).unwrap();
    commands::capture(&ctx, &mut state, Some("defaults"), None, false).unwrap();
    assert!(text(&sys).contains("k = 2"));
    assert_eq!(state.get("defaults/dev.t/k"), Some("i:1"));
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    assert_eq!(
        status(&rows, "dev.t/k"),
        Status::Capture,
        "a thrown-away capture keeps the Mac's change pending"
    );
}

#[test]
fn a_linked_or_dotted_repository_path_keeps_the_same_state_file() {
    let sys = heimr::system::RealSystem;
    let dir = std::env::temp_dir().join(format!("heimr-statepath-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let real = dir.join("config");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("heimr.toml"), "[machine.Air]\n").unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let state = |repo: PathBuf| {
        Ctx::load(&sys, Some(repo), Some("Air".into()), None)
            .map(|c| c.state_path)
            .map_err(|e| format!("{e:#}"))
    };
    let canonical = std::fs::canonicalize(&real).unwrap();
    let want = state(canonical.clone());
    let got = [
        state(link.clone()),
        state(real.join(".")),
        state(canonical.join(".")),
    ];
    let _ = std::fs::remove_dir_all(&dir);
    assert!(want.is_ok(), "{want:?}");
    for g in got {
        assert_eq!(g, want);
    }
}

#[test]
fn the_lock_is_per_repo() {
    let sys = setup_as("Air", "[machine.Air]\n");
    let (ctx, _) = load(&sys);
    assert_eq!(
        ctx.state_path.with_extension("lock"),
        PathBuf::from("/state.lock")
    );
}

fn status_of(sys: &FakeSystem, area: &str, key: &str) -> (Status, String) {
    let (ctx, state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some(area), None).unwrap();
    let r = rows
        .iter()
        .find(|r| r.entry.key() == key)
        .unwrap_or_else(|| panic!("no row {key}"));
    (
        r.status,
        format!(
            "repo {:?} mac {:?} last {:?}",
            r.entry.repo,
            r.entry.mac,
            state.get(key)
        ),
    )
}

#[test]
fn a_value_that_did_not_stick_is_not_recorded_as_synced() {
    let sys = setup_as("Air", 
        "[machine.Air]\n\n[apps.Foo]\ndomain = \"dev.foo\"\nprocess = \"Foo\"\n\n[apps.Foo.values]\nk = 3\n",
    );
    sys.set_plist(
        "defaults export dev.foo -",
        &dict(&[("k", Value::Integer(3.into()))]),
    );
    {
        let (ctx, mut state) = load(&sys);
        commands::status(
            &ctx,
            &mut state,
            Some("apps"),
            None,
            StatusOptions::default(),
        )
        .unwrap();
    }
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\n\n[apps.Foo]\ndomain = \"dev.foo\"\nprocess = \"Foo\"\n\n[apps.Foo.values]\nk = 5\n",
    );
    let (st, _) = status_of(&sys, "apps", "apps/Foo/k");
    assert_eq!(st, Status::Apply);
    sys.set_output("pgrep -x Foo", 0, "123\n");
    sys.set_output("open -a Foo", 0, "");
    sys.set_output_after("open -a Foo", "defaults export dev.foo -", 0, {
        let mut out = Vec::new();
        dict(&[("k", Value::Integer(3.into()))])
            .to_writer_xml(&mut out)
            .unwrap();
        out
    });
    {
        let (ctx, mut state) = load(&sys);
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("apps"),
            None,
            ApplyOptions::default().yes(true),
        )
        .unwrap();
    }
    let (st, _) = status_of(&sys, "apps", "apps/Foo/k");
    assert_ne!(
        st,
        Status::Capture,
        "the value never reached the Mac, yet status calls it a change made on this Mac"
    );
}

#[test]
fn a_value_that_holds_is_recorded_as_synced() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 5\n");
    sys.set_plist(
        "defaults export dev.t -",
        &dict(&[("k", Value::Integer(3.into()))]),
    );
    sys.add_file(
        Path::new("/state.json"),
        br#"{"entries":{"defaults/dev.t/k":{"value":"i:3","at":1}}}"#,
    );
    {
        let (ctx, mut state) = load(&sys);
        let _ = commands::apply(
            &ctx,
            &mut state,
            Some("defaults"),
            None,
            ApplyOptions::default().yes(true),
        )
        .unwrap();
    }
    let (st, detail) = status_of(&sys, "defaults", "defaults/dev.t/k");
    assert_eq!(st, Status::InSync, "{detail}");
    let (_, state) = load(&sys);
    assert_eq!(state.get("defaults/dev.t/k"), Some("i:5"));
}

fn remembered(sys: &FakeSystem) -> Option<String> {
    let state = State::load(sys, Path::new("/state.json")).unwrap();
    state.get("defaults/dev.t/k").map(String::from)
}

fn written_as(sys: &FakeSystem, machine: &str, only_reads: bool, named_other: bool) -> bool {
    let mut state = State::load(sys, Path::new("/state.json")).unwrap();
    state.read_as(heimr::state::Reader {
        machine: machine.to_string(),
        only_reads,
        named_other,
    });
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let value = format!(
        "i:{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    state.set("defaults/dev.t/k", value.clone());
    state.save(sys).unwrap();
    remembered(sys) == Some(value)
}

#[test]
fn the_remembered_state_belongs_to_one_mac() {
    let sys = FakeSystem::new("Air");
    assert!(
        !written_as(&sys, "Mini", true, true),
        "another Mac's name, reading only"
    );
    assert!(written_as(&sys, "Air", true, false), "this Mac claims it");
    assert!(!written_as(&sys, "Mini", true, true));
    assert!(!written_as(&sys, "Mini", true, false));
    assert!(written_as(&sys, "Air", true, false));
    assert!(
        written_as(&sys, "Mini", false, true),
        "a command that writes takes it over"
    );
    assert!(!written_as(&sys, "Air", true, false));
    let state = State::load(&sys, Path::new("/state.json")).unwrap();
    assert_eq!(state.owner(), Some("Mini"));
}

#[test]
fn capture_that_asks_first_writes_nothing_without_a_terminal() {
    let sys = setup_as("Air", "[machine.Air]\n\n[defaults.\"dev.t\"]\nk = 1\n");
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(2))]));
    let (ctx, mut state) = load(&sys);
    state.set("defaults/dev.t/k", "i:1".into());
    let asked = CaptureOptions::default().asks_first(true);
    assert_eq!(
        commands::capture_to(&ctx, &mut state, Some("defaults"), None, asked).unwrap(),
        2
    );
    assert!(text(&sys).contains("k = 1"), "{}", text(&sys));
    assert_eq!(
        commands::capture_to(&ctx, &mut state, Some("defaults"), None, asked.yes(true)).unwrap(),
        0
    );
    assert!(text(&sys).contains("k = 2"), "{}", text(&sys));
}

const ONE_KEY: &str = "[machine.Air]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.test\"]\na = 1\n";

fn remembering_mac() -> FakeSystem {
    let sys = setup_as("Air", ONE_KEY);
    sys.set_plist("defaults export dev.test -", &dict(&[("a", int(1))]));
    sys.add_file(
        Path::new("/state.json"),
        br#"{"machine":"Air","entries":{"defaults/dev.test/a":{"value":"i:1","at":1},"defaults/dev.test/gone":{"value":"i:5","at":1}}}"#,
    );
    sys
}

#[test]
fn a_whole_status_forgets_what_the_repo_no_longer_lists() {
    let sys = remembering_mac();
    let (ctx, mut state) = load(&sys);
    let options = StatusOptions::default();
    commands::status(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    assert!(
        state.get("defaults/dev.test/gone").is_some(),
        "a status of one area leaves the rest alone"
    );
    commands::status(&ctx, &mut state, None, None, options).unwrap();
    assert_eq!(state.get("defaults/dev.test/gone"), None);
    assert!(state.get("defaults/dev.test/a").is_some());
    let saved = sys.file_text(Path::new("/state.json")).unwrap();
    assert!(!saved.contains("gone"), "{saved}");
    assert!(saved.contains("defaults/dev.test/a"), "{saved}");
}

#[test]
fn an_unreadable_state_file_says_that_it_can_go() {
    let sys = setup_as("Air", ONE_KEY);
    sys.add_file(Path::new("/state.json"), b"{ not json");
    let Err(err) = State::load(&sys, Path::new("/state.json")) else {
        panic!("the file is not JSON");
    };
    assert!(
        format!("{err:#}").contains("so you can delete it"),
        "{err:#}"
    );
}

#[test]
fn the_context_for_switching_off_needs_no_config_that_loads() {
    let sys = setup_as("Air", "[machine.Air\n");
    let repo = Some(PathBuf::from("/repo"));
    let named = Some("Air".to_string());
    let state = Some(PathBuf::from("/state.json"));
    assert!(Ctx::load(&sys, repo.clone(), named.clone(), state.clone()).is_err());
    let ctx = Ctx::without_config(&sys, repo, named, state).unwrap();
    assert_eq!(ctx.machine, "Air");
    assert_eq!(ctx.repo, PathBuf::from("/repo"));
    assert_eq!(ctx.state_path, PathBuf::from("/state.json"));
    assert!(ctx.config.machine_names().is_empty());
}

#[test]
fn a_state_file_that_broke_after_loading_is_not_overwritten() {
    let sys = remembering_mac();
    let (_, mut state) = load(&sys);
    state.set("defaults/dev.test/a", "i:2".into());
    sys.add_file(Path::new("/state.json"), b"{ broken");
    let err = state.save(&sys).unwrap_err();
    assert!(
        format!("{err:#}").contains("cannot parse state file"),
        "{err:#}"
    );
    assert_eq!(sys.file_text(Path::new("/state.json")).unwrap(), "{ broken");
}
