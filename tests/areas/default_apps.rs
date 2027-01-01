use crate::support::desk::{
    Desk, Person, CHOICES, CODE, EDIT, MAIL, MARKDOWN, ORION, SAFARI, TERMINAL,
};
use crate::support::{area, child, copy_base, load, printed, row_status, setup_as, text, xml};
use heimr::areas::default_apps::seconds_left;
use heimr::areas::Done;
use heimr::commands::{self, ApplyOptions, CaptureOptions, Row, UndoOptions};
use heimr::default_app_commands;
use heimr::edit::{self, Setting};
use heimr::fake::FakeSystem;
use heimr::handlers::{App, Kind};
use heimr::journal;
use heimr::model::{Entry, EntryId, Status};
use heimr::system::System;
use plist::{Dictionary, Value};
use std::path::Path;
use std::time::Duration;

fn mac(lines: &str) -> (FakeSystem, Desk) {
    let config = format!("[machine.TestMac]\n\n[default_apps]\n{lines}");
    let sys = setup_as("TestMac", &config);
    let desk = Desk::on(&sys);
    (sys, desk)
}

fn rewrite(sys: &FakeSystem, lines: &str) {
    let config = format!("[machine.TestMac]\n\n[default_apps]\n{lines}");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

fn rows(sys: &FakeSystem) -> Vec<Row> {
    let (ctx, state) = load(sys);
    commands::collect(&ctx, &state, Some("default_apps"), None).unwrap()
}

fn entry(sys: &FakeSystem, kind: &str) -> Entry {
    let id = EntryId::DefaultApp(kind.into());
    let mut rows = rows(sys);
    rows.retain(|r| r.entry.id == id);
    rows.pop().unwrap().entry
}

fn status(sys: &FakeSystem, kind: &str) -> Status {
    row_status(&rows(sys), &format!("default_apps/{kind}"))
}

fn apply(sys: &FakeSystem, terminal: bool, filter: Option<&str>) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("default_apps"), filter, options).unwrap()
}

fn written(sys: &FakeSystem, terminal: bool) -> Done {
    let (mut ctx, _) = load(sys);
    ctx.terminal = terminal;
    let all = area("default_apps");
    let entries = all.entries(&ctx).unwrap();
    let sel: Vec<&Entry> = entries.iter().filter(|e| e.unreadable.is_none()).collect();
    all.apply(&ctx, &sel).unwrap()
}

fn undo(sys: &FakeSystem, terminal: bool) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    let options = UndoOptions::default().yes(true);
    commands::undo(&ctx, &mut state, None, None, options).unwrap()
}

fn capture(sys: &FakeSystem, filter: Option<&str>, to: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = CaptureOptions::default().all(true).yes(true).to(to);
    commands::capture_to(&ctx, &mut state, Some("default_apps"), filter, options).unwrap()
}

fn set(sys: &FakeSystem, kind: &str, app: &str) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    default_app_commands::set(&ctx, &mut state, kind, app, None)
}

fn choices(sys: &FakeSystem, list: &[&[(&str, &str)]]) {
    let handlers = list.iter().map(|pairs| {
        let mut d = Dictionary::new();
        for (k, v) in *pairs {
            d.insert(k.to_string(), Value::String(v.to_string()));
        }
        Value::Dictionary(d)
    });
    let mut file = Dictionary::new();
    file.insert("LSHandlers".into(), Value::Array(handlers.collect()));
    sys.add_file(Path::new(CHOICES), &xml(&Value::Dictionary(file)));
}

fn scripts(sys: &FakeSystem) -> usize {
    sys.calls()
        .iter()
        .filter(|c| c.starts_with("osascript"))
        .count()
}

#[test]
fn capture_of_the_whole_area_starts_an_empty_section() {
    let (sys, desk) = mac("");
    choices(&sys, &[]);
    desk.opens("http", ORION);
    assert_eq!(capture(&sys, None, None), 0);
    let toml = text(&sys);
    assert!(
        toml.contains(&format!("browser = \"{ORION}\"")) && toml.contains("mail = "),
        "{toml}"
    );
}

#[test]
fn a_question_that_undo_asked_is_asked_again_by_undo() {
    if child() {
        for person in [Person::Keeps, Person::Away] {
            let (sys, desk) = mac("browser = \"Orion\"\n");
            assert_eq!(apply(&sys, true, None), 0);
            desk.person(&[person]);
            assert_ne!(undo(&sys, true), 0);
            println!("<<<");
            desk.change(|w| w.sets.clear());
            desk.person(&[Person::Agrees]);
            assert_eq!(undo(&sys, true), 0);
            assert_eq!(desk.app_for("http"), SAFARI);
        }
        return;
    }
    let said = printed!("a_question_that_undo_asked_is_asked_again_by_undo");
    let again = "heimr undo default_apps browser asks again";
    assert_eq!(said.matches(again).count(), 2, "{said}");
    assert!(!said.contains("heimr apply default_apps browser"), "{said}");
}

#[test]
fn capture_says_that_an_entry_without_an_app_stays() {
    let said = |lines: &str| {
        let (sys, _) = mac(lines);
        let (ctx, _) = load(&sys);
        let all = area("default_apps");
        let mut e = entry(&sys, ".md");
        e.id = EntryId::DefaultApp(".zzz".into());
        e.mac = None;
        let mut doc = ctx.load_doc().unwrap();
        let done = all.capture(&ctx, &mut doc, &[&e], None).unwrap();
        done.notes.join("\n")
    };
    let listed = said("\".md\" = \"Mail\"\n\".zzz\" = \"Mail\"\n");
    assert!(
        listed.contains("no app opens it on this Mac; the entry in heimr.toml is kept"),
        "{listed}"
    );
    let free = said("\".md\" = \"Mail\"\n");
    assert!(free.contains("has no word for that"), "{free}");
}

#[test]
fn unset_finds_a_key_in_another_spelling() {
    for (key, typed) in [
        (".MD", ".md"),
        (".MD", ".Md"),
        ("https:", "browser"),
        ("http:", "https:"),
        ("MailTo:", "mail"),
    ] {
        let (sys, _) = mac(&format!("{key:?} = \"Mail\"\n\"ssh:\" = \"Terminal\"\n"));
        let (ctx, mut state) = load(&sys);
        let code = default_app_commands::unset(&ctx, &mut state, typed, None).unwrap();
        assert_eq!(code, 0, "{key} by {typed}");
        let toml = text(&sys);
        assert!(!toml.contains(key) && toml.contains("ssh:"), "{toml}");
    }
}

#[test]
fn what_macos_writes_along_is_no_kind_of_its_own() {
    let (sys, desk) = mac("\".md\" = \"TextEdit\"\n");
    let along = [
        ("com.apple.default-app.mail-client", ORION),
        ("com.apple.default-app.web-browser", ORION),
        ("com.example.data", CODE),
    ];
    desk.change(|w| {
        for (kind, app) in along {
            w.types.insert(kind.replace('.', "-"), kind.into());
            w.opens.insert(kind.into(), app.into());
        }
    });
    let picks =
        along.map(|(kind, app)| [("LSHandlerContentType", kind), ("LSHandlerRoleAll", app)]);
    choices(&sys, &[&picks[0], &picks[1], &picks[2]]);
    let kinds: Vec<String> = rows(&sys).iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert!(
        !kinds.iter().any(|k| k.contains("default-app")),
        "{kinds:?}"
    );
}

#[test]
fn the_question_says_which_button_leaves_a_kind_without_an_app() {
    if child() {
        let (sys, desk) = mac("\".zzz\" = \"TextEdit\"\n\".md\" = \"Mail\"\n");
        assert_eq!(apply(&sys, true, None), 0);
        assert_eq!(desk.app_for("dyn.zzz"), EDIT);
        return;
    }
    let said = printed!("the_question_says_which_button_leaves_a_kind_without_an_app");
    assert!(
        said.contains(".zzz files: macOS asks at the screen; the button with TextEdit changes it, the other one, Don't Change, leaves it"),
        "{said}"
    );
    assert!(said.contains("the one with TextEdit leaves it"), "{said}");
}

#[test]
fn kinds_are_read_in_one_spelling() {
    for (typed, kind) in [
        ("browser", "browser"),
        ("Browser", "browser"),
        ("http:", "browser"),
        ("https://", "browser"),
        ("mail", "mail"),
        ("mailto:", "mail"),
        (".MD", ".md"),
        (".c++", ".c++"),
        ("SSH:", "ssh:"),
        ("ssh://", "ssh:"),
        ("web+app:", "web+app:"),
        ("public.plain-text", "public.plain-text"),
        ("Public.HTML", "public.html"),
        ("com.example.data", "com.example.data"),
    ] {
        assert_eq!(Kind::parse(typed).unwrap().to_string(), kind, "{typed}");
    }
    for typed in [
        "",
        ".",
        ":",
        "md",
        ".tar.gz",
        ".a b",
        ".a/b",
        "../x",
        "-x:",
        "9p:",
        "a b:",
        "a..b",
        "a.b/c",
        "dyn.ah62d4",
        "-a.b",
        "public.ü",
        ".ü",
    ] {
        assert!(Kind::parse(typed).is_err(), "{typed:?}");
    }
    let why = Kind::parse("md").unwrap_err();
    assert!(why.contains("for files write .md, for links md:"), "{why}");
}

#[test]
fn an_unused_area_asks_macos_nothing() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let desk = Desk::on(&sys);
    choices(
        &sys,
        &[&[
            ("LSHandlerURLScheme", "ssh"),
            ("LSHandlerRoleAll", TERMINAL),
        ]],
    );
    assert!(rows(&sys).is_empty());
    assert_eq!((scripts(&sys), desk.change(|w| w.reads)), (0, 0));
}

#[test]
fn one_call_reads_every_kind_and_names_go_as_an_argument() {
    let lines = "browser = \"com.apple.safari\"\nmail = \"Mail\"\n\".md\" = \"Visual Studio Code\"\n\"ssh:\" = \"Terminal\"\n\"public.plain-text\" = \"com.apple.TextEdit\"\n";
    let (sys, _) = mac(lines);
    let found = rows(&sys);
    assert_eq!(scripts(&sys), 1);
    let call = sys.calls().into_iter().find(|c| c.starts_with("osascript"));
    let call = call.unwrap();
    assert!(call.contains("Visual Studio Code"), "{call}");
    let script = String::from_utf8(sys.input_of(&call).unwrap()).unwrap();
    assert!(!script.contains("Visual Studio Code") && script.contains("JSON.parse(argv[1])"));
    for kind in ["browser", "mail", "ssh:", "public.plain-text"] {
        let key = format!("default_apps/{kind}");
        assert_eq!(row_status(&found, &key), Status::InSync, "{kind}");
    }
    assert_eq!(row_status(&found, "default_apps/.md"), Status::New);
    let md = entry(&sys, ".md");
    assert_eq!(md.label, ".md files");
    let shown = |v: &Option<heimr::model::Val>| v.as_ref().unwrap().short();
    assert_eq!(shown(&md.repo), format!("Visual Studio Code ({CODE})"));
    assert_eq!(shown(&md.mac), format!("TextEdit ({EDIT})"));
}

#[test]
fn a_machine_decides_over_the_shared_layer_and_the_base() {
    let config = "[machine.TestMac.default_apps]\n\".md\" = \"TextEdit\"\n\n[default_apps]\n\".md\" = \"com.microsoft.VSCode\"\n";
    let sys = setup_as("TestMac", config);
    copy_base(
        &sys,
        "[default_apps]\n\".md\" = \"Mail\"\nmail = \"Mail\"\n",
    );
    Desk::on(&sys);
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.desired.default_apps[".md"], "TextEdit");
    assert_eq!(ctx.desired.default_apps["mail"], "Mail");
    assert_eq!(status(&sys, ".md"), Status::InSync);
}

#[test]
fn links_change_at_once_and_files_after_an_answer() {
    let (sys, desk) = mac("\"ssh:\" = \"Orion\"\n\".md\" = \"com.microsoft.VSCode\"\n");
    desk.person(&[Person::AgreesAfter(5)]);
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(desk.app_for("ssh"), ORION);
    assert_eq!(desk.app_for(MARKDOWN), CODE);
    let order = [format!("ssh {ORION}"), format!("{MARKDOWN} {CODE}")];
    assert_eq!(desk.sets(), order);
    assert_eq!(status(&sys, ".md"), Status::InSync);
    let (_, state) = load(&sys);
    assert_eq!(
        state.get("default_apps/.md"),
        Some("app:com.microsoft.vscode")
    );
}

#[test]
fn what_is_already_the_default_is_not_written_again() {
    let (sys, desk) = mac("browser = \"Safari\"\n\".md\" = \"TextEdit\"\nmail = \"Mail\"\n");
    assert_eq!(written(&sys, true).keys.len(), 3);
    assert!(desk.sets().is_empty());
}

#[test]
fn a_kept_app_is_reported_and_the_others_go_on() {
    for keeps in [Person::Keeps, Person::KeepsAtOnce] {
        let (sys, desk) = mac("browser = \"Orion\"\n\".txt\" = \"com.microsoft.VSCode\"\n");
        desk.person(&[keeps, Person::Agrees]);
        let done = written(&sys, true);
        assert_eq!(done.keys, ["default_apps/.txt"]);
        assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
        let note = &done.notes[0];
        assert!(
            note.starts_with(
                "browser: Safari remains the default app, because the question of macOS was closed"
            ),
            "{note}"
        );
        assert!(note.contains("heimr apply default_apps browser"), "{note}");
        assert_eq!(desk.app_for("http"), SAFARI);
        assert!(desk.change(|w| w.reads) < 20);
    }
}

#[test]
fn an_apply_that_was_answered_with_no_ends_with_1_and_asks_again_next_time() {
    let (sys, desk) = mac("browser = \"Orion\"\n");
    desk.person(&[Person::Keeps, Person::Agrees]);
    assert_eq!(apply(&sys, true, None), 1);
    assert_ne!(status(&sys, "browser"), Status::InSync);
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(desk.app_for("http"), ORION);
}

#[test]
fn nobody_at_the_screen_ends_the_questions_after_two_and_links_still_change() {
    let lines =
        "browser = \"Orion\"\n\".md\" = \"Mail\"\n\".txt\" = \"Mail\"\n\"ssh:\" = \"Orion\"\n";
    let (sys, desk) = mac(lines);
    desk.person(&[Person::Away]);
    let done = written(&sys, true);
    assert_eq!(done.keys, ["default_apps/ssh:"]);
    assert_eq!(desk.sets().len(), 3, "{:?}", desk.sets());
    let pauses = sys.calls().iter().filter(|c| *c == "pause 1000").count();
    assert_eq!(pauses, 240);
    let notes = done.notes.join("\n");
    assert!(
        notes.contains(
            "browser: Safari remains the default app, because Orion was not chosen within two minutes"
        ),
        "{notes}"
    );
    assert!(notes.contains(".txt files: not asked for"), "{notes}");
}

#[test]
fn one_type_is_asked_for_once() {
    let lines = "\".md\" = \"Mail\"\n\".markdown\" = \"com.apple.mail\"\n";
    let (sys, desk) = mac(lines);
    assert_eq!(written(&sys, true).keys.len(), 2);
    assert_eq!(desk.sets().len(), 1);
    let (sys, desk) = mac(lines);
    desk.person(&[Person::Keeps]);
    let done = written(&sys, true);
    assert!(done.keys.is_empty());
    assert_eq!(desk.sets().len(), 1);
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
}

#[test]
fn without_a_person_at_the_screen_only_links_change() {
    let lines = "browser = \"Orion\"\n\"ssh:\" = \"Orion\"\n\"public.plain-text\" = \"Mail\"\n";
    let ssh = |sys: &FakeSystem| sys.set_variable("SSH_CONNECTION", "10.0.0.2 1 10.0.0.1 22");
    for (terminal, over_ssh, word) in [(false, false, "in a terminal"), (true, true, "over SSH")] {
        let (sys, desk) = mac(lines);
        if over_ssh {
            ssh(&sys);
        }
        let done = written(&sys, terminal);
        assert_eq!(done.keys, ["default_apps/ssh:"]);
        assert_eq!(desk.sets(), [format!("ssh {ORION}")]);
        assert_eq!(done.notes.len(), 2);
        assert!(
            done.notes.iter().all(|n| n.contains(word)),
            "{:?}",
            done.notes
        );
        assert!(done.notes[0].starts_with("browser: left out; macOS asks"));
    }
    let (sys, _) = mac(lines);
    assert_eq!(apply(&sys, false, None), 1);
}

#[test]
fn a_file_type_that_went_along_with_the_browser_is_named() {
    let (sys, desk) = mac("browser = \"Orion\"\n\".html\" = \"Safari\"\n");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let all = area("default_apps");
    let entries = all.entries(&ctx).unwrap();
    let browser: Vec<&Entry> = entries.iter().filter(|e| e.label == "browser").collect();
    let done = all.apply(&ctx, &browser).unwrap();
    assert_eq!(done.keys, ["default_apps/browser"]);
    assert_eq!(done.notes.len(), 1);
    assert!(done.notes[0].starts_with(".html files changed as well and now open with Orion instead of Safari; heimr apply default_apps .html"), "{:?}", done.notes);
    desk.opens("http", SAFARI);
    desk.opens("public.html", EDIT);
    let done = written(&sys, true);
    assert_eq!(done.keys, ["default_apps/browser", "default_apps/.html"]);
    assert_eq!(
        (desk.app_for("http"), desk.app_for("public.html")),
        (ORION.into(), SAFARI.into())
    );
    assert!(done.notes.is_empty(), "{:?}", done.notes);
}

fn one_choice(lines: &str) -> (FakeSystem, Desk) {
    let (sys, desk) = mac(lines);
    desk.change(|w| w.one_choice = true);
    (sys, desk)
}

const ONE_CHOICE: &str = "because macOS keeps one app for it and .html files here";

#[test]
fn a_browser_that_went_along_with_html_files_is_named() {
    let (sys, desk) = one_choice("\".html\" = \"Orion\"\n\".md\" = \"Mail\"\n");
    let done = written(&sys, true);
    assert_eq!(done.keys, ["default_apps/.html", "default_apps/.md"]);
    assert_eq!(desk.app_for("http"), ORION);
    assert_eq!(
        done.notes,
        [format!(
            "the browser changed as well and is now Orion instead of Safari, {ONE_CHOICE}; heimr undo default_apps .html changes both back"
        )]
    );

    let (sys, desk) = one_choice("\".html\" = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(undo(&sys, true), 0);
    assert_eq!(desk.app_for("http"), SAFARI);
    assert_eq!(desk.app_for("public.html"), SAFARI);

    for lines in ["\".html\" = \"Orion\"\n", "\".md\" = \"Mail\"\n"] {
        let (sys, _) = mac(lines);
        let done = written(&sys, true);
        assert!(done.notes.is_empty(), "{lines}: {:?}", done.notes);
    }
}

#[test]
fn a_browser_and_html_files_that_contradict_each_other_do_not_both_count_as_applied() {
    let lines = "browser = \"Orion\"\n\".html\" = \"Safari\"\n";
    let same = format!("{ONE_CHOICE}; name the same app for both in heimr.toml");
    let (sys, desk) = one_choice(lines);
    desk.opens("public.html", EDIT);
    let done = written(&sys, true);
    assert_eq!(done.keys, ["default_apps/.html"]);
    assert_eq!(
        done.notes,
        [format!(
            "the browser changed as well and is now Safari instead of Orion, {same}"
        )]
    );

    let (sys, desk) = one_choice(lines);
    desk.opens("http", ORION);
    desk.opens("public.html", ORION);
    let done = written(&sys, true);
    assert_eq!(done.keys, ["default_apps/.html"]);
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    assert!(done.notes[0].ends_with(&same), "{:?}", done.notes);
}

#[test]
fn undo_says_that_the_browser_went_along() {
    let out = printed!("undo_with_browser_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let said =
        format!("the browser changed as well and is now TextEdit instead of Orion, {ONE_CHOICE}");
    assert!(flat.contains(&said), "{out}");
}

#[test]
fn undo_with_browser_scenario() {
    if child() {
        let (sys, desk) = one_choice("\".html\" = \"Orion\"\n");
        desk.opens("public.html", EDIT);
        assert_eq!(apply(&sys, true, None), 0);
        assert_eq!(undo(&sys, true), 0);
    }
}

fn check_notes(lines: &str, apart: bool) -> Vec<String> {
    let (sys, desk) = mac(lines);
    if apart {
        desk.opens("http", ORION);
    }
    let (ctx, _) = load(&sys);
    let machines = heimr::commands::machines_or_this(&ctx.config, &ctx);
    heimr::areas::default_apps::type_notes(&ctx, &machines)
}

#[test]
fn check_names_a_browser_and_html_files_with_different_apps() {
    let both = "browser = \"Orion\"\n\".html\" = \"Safari\"\n";
    assert_eq!(
        check_notes(both, false),
        ["default_apps: the repo names Orion for the browser and Safari for .html files; newer versions of macOS keep one app for both, and there each of the two entries changes the other, so name the same app for both"]
    );
    assert!(
        check_notes(both, true).is_empty(),
        "this Mac keeps them apart"
    );
    for apart in [
        "browser = \"Firefox\"\n\".html\" = \"Brave Browser\"\n",
        "browser = \"org.mozilla.firefox\"\n\".html\" = \"com.brave.Browser\"\n",
        "browser = \"Safari\"\n\".html\" = \"org.mozilla.firefox\"\n",
        "browser = \"Firefox\"\n\".html\" = \"com.apple.Safari\"\n",
        "browser = \"Firefox\"\n\".html\" = \"Zen 1.0.2\"\n",
    ] {
        assert_eq!(check_notes(apart, false).len(), 1, "{apart}");
    }
    let elsewhere = format!("{both}\n[machine.Mini]\n");
    assert_eq!(check_notes(&elsewhere, true).len(), 1);
    for fine in [
        "browser = \"Orion\"\n\".html\" = \"com.kagi.kagimacOS\"\n",
        "browser = \"Firefox\"\n\".html\" = \"org.mozilla.firefox\"\n",
        "browser = \"org.mozilla.firefox\"\n\".html\" = \"Firefox\"\n",
        "browser = \"Firefox\"\n\".html\" = \"Firefox.app\"\n",
        "\".md\" = \"Firefox\"\n\".markdown\" = \"org.mozilla.firefox\"\n",
        "browser = \"Orion\"\n\".md\" = \"Safari\"\n",
        "browser = \"Orion\"\n",
    ] {
        assert!(check_notes(fine, false).is_empty(), "{fine}");
    }
}

#[test]
fn a_name_and_a_bundle_id_with_one_dot_may_be_the_same_app() {
    for fine in [
        "\".md\" = \"md.obsidian\"\n\".markdown\" = \"Obsidian\"\n",
        "\".md\" = \"Obsidian.app\"\n\".markdown\" = \"md.obsidian\"\n",
        "browser = \"Zen 1.0.2\"\n\".html\" = \"app.zen\"\n",
        "browser = \"zen.browser\"\n\".html\" = \"org.example.zen\"\n",
        "browser = \"zen.browser.app\"\n\".html\" = \"org.example.zen\"\n",
        "browser = \"Zen\"\n\".html\" = \"org.zen.app\"\n",
    ] {
        assert!(check_notes(fine, false).is_empty(), "{fine}");
    }
    for apart in [
        "\".md\" = \"Obsidian\"\n\".markdown\" = \"Typora\"\n",
        "\".md\" = \"Obsidian.app\"\n\".markdown\" = \"Typora\"\n",
    ] {
        assert_eq!(check_notes(apart, false).len(), 1, "{apart}");
    }
}

#[test]
fn an_app_that_is_not_installed_is_named_and_left() {
    let (sys, desk) = mac("browser = \"Firefox\"\n\"ssh:\" = \"Orion\"\n");
    let e = entry(&sys, "browser");
    assert_eq!(
        e.note.as_deref(),
        Some("Firefox is not installed on this Mac")
    );
    assert_eq!(e.repo.as_ref().unwrap().short(), "Firefox");
    let done = written(&sys, true);
    assert_eq!(
        done.notes,
        ["browser: Firefox is not installed on this Mac"]
    );
    assert_eq!(done.keys, ["default_apps/ssh:"]);
    desk.change(|w| {
        w.apps.insert(
            "org.mozilla.firefox".into(),
            "/Applications/Firefox.app".into(),
        )
    });
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(desk.app_for("http"), "org.mozilla.firefox");
    let (_, state) = load(&sys);
    assert_eq!(
        state.get("default_apps/browser"),
        Some("app:org.mozilla.firefox")
    );
}

#[test]
fn an_app_macos_has_not_noticed_yet_is_found_in_its_folder() {
    let (sys, desk) = mac("mail = \"Über Mail\"\n");
    let app = Path::new("/Applications/Über Mail.app");
    sys.add_file(
        &app.join("Contents/Info.plist"),
        &info_plist("com.example.Über"),
    );
    let e = entry(&sys, "mail");
    assert_eq!(
        (e.note.as_deref(), e.repo.unwrap().short().as_str()),
        (None, "Über Mail (com.example.Über)")
    );
    desk.change(|w| {
        w.apps
            .insert("com.example.Über".into(), app.to_string_lossy().into())
    });
    assert_eq!(apply(&sys, false, None), 0);
    assert_eq!(desk.app_for("mailto"), "com.example.Über");
}

#[test]
fn a_type_nobody_declares_is_named_and_left() {
    let (sys, desk) = mac("\"com.example.nothing\" = \"Mail\"\n");
    let done = written(&sys, true);
    assert_eq!(done.notes, ["com.example.nothing files: no app on this Mac declares support for the type com.example.nothing"]);
    assert!(desk.sets().is_empty());
}

#[test]
fn links_macos_does_not_change_are_reported_without_a_long_wait() {
    let (sys, desk) = mac("\"ssh:\" = \"Orion\"\n");
    desk.change(|w| w.stubborn = true);
    let done = written(&sys, true);
    assert_eq!(
        done.notes,
        ["ssh links: macOS did not take Orion, Terminal remains the default app"]
    );
    let pauses = sys.calls().iter().filter(|c| *c == "pause 1000").count();
    assert_eq!(pauses, 10);
}

#[test]
fn two_apps_for_one_type_stop_both() {
    let (sys, desk) = mac("\".md\" = \"Mail\"\n\".markdown\" = \"Orion\"\nmail = \"Orion\"\n");
    assert_eq!(status(&sys, ".md"), Status::Unreadable);
    assert_eq!(status(&sys, ".markdown"), Status::Unreadable);
    let why = entry(&sys, ".md").note.unwrap();
    assert_eq!(
        why,
        ".markdown and .md are one type for macOS, and the repo names a different app for each"
    );
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(desk.sets(), [format!("mailto {ORION}")]);
    let (ctx, _) = load(&sys);
    let notes = heimr::areas::default_apps::type_notes(&ctx, &["TestMac".into()]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("names Orion and Mail"), "{notes:?}");
    rewrite(
        &sys,
        "\".md\" = \"Mail\"\n\".markdown\" = \"com.apple.mail\"\n",
    );
    let (ctx, _) = load(&sys);
    let notes = heimr::areas::default_apps::type_notes(&ctx, &["TestMac".into()]);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn check_refuses_kinds_and_apps_heimr_cannot_use() {
    let lines = "\".MD\" = \"Mail\"\n\"https:\" = \"Safari\"\nmd = \"Mail\"\nmail = \"/Applications/Mail.app\"\nbrowser = \"-x\"\n\".txt\" = \"\"\n\".a\" = \"x\\u0007\"\n";
    let (sys, desk) = mac(lines);
    let (ctx, mut state) = load(&sys);
    let problems = commands::problems(&ctx).unwrap().join("\n");
    for part in [
        "shared: default_apps \".MD\" has to be written \".md\"",
        "shared: default_apps \"https:\" has to be written \"browser\"",
        "shared: default_apps \"md\" is neither browser nor mail",
        "shared: default_apps mail = \"/Applications/Mail.app\" is a path",
        "shared: default_apps browser = \"-x\" is neither the name",
        "shared: default_apps .txt = \"\" names no app",
        "shared: default_apps .a = \"x\\u{7}\" contains control characters",
    ] {
        assert!(problems.contains(part), "{part}\n{problems}");
    }
    let options = ApplyOptions::default().all(true).yes(true);
    assert!(commands::apply(&ctx, &mut state, None, None, options).is_err());
    assert!(desk.sets().is_empty());
    assert_eq!(status(&sys, "mail"), Status::Unreadable);
    let (sys, _) = mac("browser = \"Safari\"\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap().join("\n");
    assert!(!problems.contains("default_apps"), "{problems}");
}

#[test]
fn a_mac_that_gives_no_answer_leaves_the_entries_alone() {
    let (sys, desk) = mac("browser = \"Orion\"\nmail = \"Mail\"\n");
    desk.change(|w| w.broken = true);
    assert_eq!(status(&sys, "browser"), Status::Unreadable);
    let why = entry(&sys, "mail").note.unwrap();
    assert!(
        why.starts_with("macOS did not report which app opens what: execution error"),
        "{why}"
    );
    let (sys, _) = mac("browser = \"Orion\"\n");
    sys.without_tool("osascript");
    assert_eq!(status(&sys, "browser"), Status::Unreadable);
    let (sys, desk) = mac("browser = \"Orion\"\n");
    let (mut ctx, state) = load(&sys);
    ctx.no_session = true;
    let rows = commands::collect(&ctx, &state, Some("default_apps"), None).unwrap();
    assert!(rows.is_empty());
    let left = area("default_apps").entries(&ctx).unwrap();
    assert_eq!(
        left[0].note.as_deref(),
        Some(heimr::areas::default_apps::NO_SESSION)
    );
    assert_eq!(desk.change(|w| w.reads), 0);
}

#[test]
fn undo_gives_the_earlier_app_back() {
    let (sys, desk) = mac("browser = \"Orion\"\nmail = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(
        (desk.app_for("http"), desk.app_for("mailto")),
        (ORION.into(), ORION.into())
    );
    assert_eq!(undo(&sys, false), 0);
    assert_eq!(
        (desk.app_for("http"), desk.app_for("mailto")),
        (ORION.into(), MAIL.into())
    );
    assert_eq!(undo(&sys, true), 0);
    assert_eq!(desk.app_for("http"), SAFARI);
    assert_eq!(status(&sys, "browser"), Status::Capture);
}

#[test]
fn undo_without_a_person_leaves_what_macos_asks_about_and_goes_on() {
    for over_ssh in [false, true] {
        let (sys, desk) = mac("mail = \"Orion\"\n");
        apply(&sys, true, None);
        rewrite(&sys, "mail = \"Orion\"\nbrowser = \"Orion\"\n");
        apply(&sys, true, None);
        assert_eq!(desk.sets().len(), 2, "{:?}", desk.sets());
        if over_ssh {
            sys.set_variable("SSH_CONNECTION", "10.0.0.2 1 10.0.0.1 22");
        }
        assert_eq!(undo(&sys, over_ssh), 0);
        assert_eq!(desk.app_for("mailto"), MAIL, "the older run goes back");
        assert_eq!(desk.app_for("http"), ORION);
    }
}

#[test]
fn undo_says_when_there_is_no_way_back() {
    let (sys, desk) = mac("\".zzz\" = \"Mail\"\n\"ssh:\" = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    assert_eq!(desk.app_for("dyn.zzz"), MAIL);
    desk.change(|w| w.apps.remove(TERMINAL));
    assert_eq!(undo(&sys, true), 1);
    assert_eq!(
        (desk.app_for("dyn.zzz"), desk.app_for("ssh")),
        (MAIL.into(), ORION.into())
    );
}

#[test]
fn undo_goes_on_to_the_older_run_when_the_earlier_app_is_gone() {
    let (sys, desk) = mac("mail = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    rewrite(&sys, "mail = \"Orion\"\n\"ssh:\" = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    desk.change(|w| w.apps.remove(TERMINAL));
    let sets = desk.sets().len();
    assert_eq!(undo(&sys, true), 0);
    assert_eq!(desk.app_for("mailto"), MAIL);
    assert_eq!(desk.app_for("ssh"), ORION);
    assert_eq!(desk.sets().len(), sets + 1);
}

#[test]
fn undo_does_not_wait_for_a_type_macos_no_longer_knows() {
    let (sys, desk) = mac("\"public.plain-text\" = \"Mail\"\n");
    let (mut ctx, _) = load(&sys);
    ctx.terminal = true;
    let entry = entry(&sys, "public.plain-text");
    desk.change(|w| w.types.remove("txt"));
    let old = Some(Value::String(EDIT.into()));
    let put = heimr::areas::PutBack {
        entry,
        old,
        keys: Vec::new(),
        app: None,
    };
    let done = heimr::areas::default_apps::put_back(&ctx, &[&put]).unwrap();
    let why = "no app on this Mac declares support for the type public.plain-text";
    assert_eq!(done.notes, [format!("public.plain-text files: {why}")]);
    assert!(desk.sets().is_empty());
}

#[test]
fn undo_leaves_an_app_chosen_since() {
    let (sys, desk) = mac("mail = \"Orion\"\n");
    assert_eq!(apply(&sys, true, None), 0);
    desk.opens("mailto", CODE);
    assert_eq!(undo(&sys, true), 1);
    assert_eq!(desk.app_for("mailto"), CODE);
}

#[test]
fn capture_writes_the_id_of_the_app_of_this_mac() {
    let (sys, desk) = mac("browser = \"Safari\" # work\n\".md\" = \"TextEdit\"\n");
    let (ctx, mut state) = load(&sys);
    commands::remember_in_sync(&rows(&sys), &mut state);
    state.save(ctx.sys).unwrap();
    desk.opens("http", ORION);
    assert_eq!(status(&sys, "browser"), Status::Capture);
    assert_eq!(capture(&sys, None, None), 0);
    assert_eq!(
        text(&sys),
        "[machine.TestMac]\n\n[default_apps]\nbrowser = \"com.kagi.kagimacOS\" # work\n\".md\" = \"TextEdit\"\n"
    );
    assert_eq!(status(&sys, "browser"), Status::InSync);
}

#[test]
fn capture_names_a_kind_without_an_app() {
    let (sys, _) = mac("\".zzz\" = \"Mail\"\n");
    let before = text(&sys);
    capture(&sys, Some(".zzz"), None);
    assert_eq!(text(&sys), before);
}

#[test]
fn what_was_chosen_on_this_mac_shows_as_unmanaged() {
    let (sys, desk) = mac("mail = \"Mail\"\n");
    desk.opens("http", ORION);
    desk.opens("public.html", ORION);
    desk.opens(MARKDOWN, CODE);
    let all = |id: &'static str| ("LSHandlerRoleAll", id);
    choices(
        &sys,
        &[
            &[("LSHandlerURLScheme", "http"), all("com.kagi.kagimacos")],
            &[("LSHandlerURLScheme", "https"), all("com.kagi.kagimacos")],
            &[
                ("LSHandlerContentType", "public.html"),
                all("com.kagi.kagimacos"),
            ],
            &[
                ("LSHandlerContentType", MARKDOWN),
                all("com.microsoft.vscode"),
            ],
            &[
                ("LSHandlerContentType", "public.plain-text"),
                all("com.example.gone"),
            ],
            &[
                ("LSHandlerContentType", "com.example.nothing"),
                all("com.apple.mail"),
            ],
            &[("LSHandlerURLScheme", "mailto"), all("com.apple.mail")],
            &[("LSHandlerURLScheme", "ssh"), ("LSHandlerRoleAll", "-")],
        ],
    );
    let found = rows(&sys);
    let mut kinds: Vec<(String, Status)> = found
        .iter()
        .map(|r| (r.entry.id.to_string(), r.status))
        .collect();
    kinds.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        kinds,
        [
            (".md".to_string(), Status::Unmanaged),
            ("browser".to_string(), Status::Unmanaged),
            ("mail".to_string(), Status::InSync),
        ]
    );
    rewrite(&sys, "\".markdown\" = \"Mail\"\nbrowser = \"Safari\"\n");
    let mut found = rows(&sys);
    found.retain(|r| r.status == Status::Unmanaged);
    let left: Vec<String> = found.iter().map(|r| r.entry.id.to_string()).collect();
    assert_eq!(left, ["mail"]);
    assert_eq!(scripts(&sys), 2);
}

#[test]
fn capture_takes_the_browser_of_a_mac_that_lists_none() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    Desk::on(&sys);
    let (ctx, mut state) = load(&sys);
    let options = CaptureOptions::default().yes(true).to(Some("here"));
    let (area, kind) = (Some("default_apps"), Some("browser"));
    assert_eq!(
        commands::capture_to(&ctx, &mut state, area, kind, options).unwrap(),
        0
    );
    assert_eq!(
        text(&sys),
        "[machine.TestMac]\n\n[machine.TestMac.default_apps]\nbrowser = \"com.apple.Safari\"\n"
    );
}

#[test]
fn set_stores_the_id_and_the_next_apply_writes_it() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let desk = Desk::on(&sys);
    assert_eq!(set(&sys, ".MD", "visual studio code").unwrap(), 0);
    assert_eq!(
        text(&sys),
        format!("[machine.TestMac]\n\n[default_apps]\n\".md\" = \"{CODE}\"\n")
    );
    assert_eq!(status(&sys, ".md"), Status::Apply);
    assert!(desk.sets().is_empty());
    set(&sys, "https:", "Firefox").unwrap();
    assert!(
        text(&sys).contains("browser = \"Firefox\"\n"),
        "{}",
        text(&sys)
    );
    let (ctx, mut state) = load(&sys);
    edit::set(
        &ctx,
        &mut state,
        Setting::new("default_apps", "ssh://", "Orion"),
        Some("here"),
    )
    .unwrap();
    assert!(
        text(&sys).contains("[machine.TestMac.default_apps]\n\"ssh:\" = \"com.kagi.kagimacOS\"\n"),
        "{}",
        text(&sys)
    );
    for (kind, app) in [
        ("md", "Mail"),
        (".md", "/x/Mail.app"),
        (".md", "-a"),
        (".md", ""),
        ("a b:", "Mail"),
    ] {
        let before = text(&sys);
        assert!(set(&sys, kind, app).is_err(), "{kind} {app}");
        assert_eq!(text(&sys), before);
    }
}

#[test]
fn unset_takes_the_kind_out_in_any_spelling() {
    let (sys, desk) = mac("browser = \"Safari\"\n\".md\" = \"Mail\"\n\".TXT\" = \"Mail\"\n");
    let (ctx, mut state) = load(&sys);
    for kind in [".MD", "http:", ".TXT"] {
        assert_eq!(
            default_app_commands::unset(&ctx, &mut state, kind, None).unwrap(),
            0,
            "{kind}"
        );
    }
    assert!(!text(&sys).contains('='), "{}", text(&sys));
    assert_eq!(
        default_app_commands::unset(&ctx, &mut state, ".md", None).unwrap(),
        4
    );
    assert!(desk.sets().is_empty());
}

#[test]
fn apps_are_compared_by_their_id_whatever_its_case() {
    let at = |id: &str, path: &str| App {
        id: id.into(),
        path: path.into(),
    };
    assert!(at("com.apple.safari", "/a/Safari.app").is(&at("com.apple.Safari", "/b/Safari.app")));
    assert!(!at("com.apple.safari", "/a/Safari.app").is(&at("com.apple.mail", "/a/Safari.app")));
}

#[test]
fn an_app_that_changed_after_the_plan_is_not_overwritten() {
    let (sys, desk) = mac("mail = \"Orion\"\n");
    let (ctx, mut state) = load(&sys);
    let planned = commands::collect(&ctx, &state, Some("default_apps"), None).unwrap();
    let sel: Vec<&Row> = planned.iter().collect();
    desk.opens("mailto", CODE);
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(applied.keys.is_empty());
    assert!(desk.sets().is_empty());
}

fn info_plist(id: &str) -> Vec<u8> {
    let mut info = Dictionary::new();
    info.insert("CFBundleIdentifier".into(), Value::String(id.into()));
    xml(&Value::Dictionary(info))
}

fn mail_goes_to_an_app_the_run_brings() -> (FakeSystem, Desk) {
    let config = "[machine.TestMac]\n\n[packages]\ncasks = [\"firefox\"]\n\n[default_apps]\nmail = \"Firefox\"\n";
    let sys = setup_as("TestMac", config);
    let desk = Desk::on(&sys);
    let (id, app) = ("org.mozilla.firefox", "/Applications/Firefox.app");
    desk.change(|w| w.unnoticed.insert(id.into(), app.into()));
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    let list = "brew info --json=v2 --installed";
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(list, 0, r#"{"formulae":[],"casks":[]}"#);
    sys.set_output(bundle, 0, "");
    let installed = r#"{"formulae":[],"casks":[{"token":"firefox","full_token":"firefox"}]}"#;
    sys.set_output_after(bundle, list, 0, installed);
    let info = Path::new(app).join("Contents/Info.plist");
    sys.set_file_after(bundle, &info, &info_plist(id));
    let missing = entry(&sys, "mail").note;
    assert_eq!(
        missing.as_deref(),
        Some("Firefox is not installed on this Mac")
    );
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    assert_eq!(
        commands::apply(&ctx, &mut state, None, None, options).unwrap(),
        0
    );
    assert_eq!(desk.app_for("mailto"), id);
    (sys, desk)
}

#[test]
fn an_app_that_comes_with_the_same_apply_is_found_and_taken_back() {
    let (sys, desk) = mail_goes_to_an_app_the_run_brings();
    let (_, state) = load(&sys);
    assert_eq!(
        state.get("default_apps/mail"),
        Some("app:org.mozilla.firefox")
    );
    undo(&sys, false);
    assert_eq!(desk.app_for("mailto"), MAIL);
}

#[test]
fn an_app_that_comes_with_a_run_that_was_cut_off_is_taken_back() {
    let (sys, desk) = mail_goes_to_an_app_the_run_brings();
    let (ctx, _) = load(&sys);
    let mut recorded = journal::runs(&ctx).0.remove(0);
    recorded.run.ended = false;
    for change in &mut recorded.run.changes {
        change.after = None;
    }
    journal::save(&ctx, &recorded.path, &recorded.run).unwrap();
    sys.remove(Path::new("/state.json")).unwrap();
    assert_eq!(undo(&sys, false), 0);
    assert_eq!(desk.app_for("mailto"), MAIL);
    assert_eq!(status(&sys, "mail"), Status::Capture);
}

#[test]
fn the_plan_says_that_macos_asks_about_an_app_the_run_brings() {
    if child() {
        let apps = "[default_apps]\n\".md\" = \"Firefox\"\n";
        for packages in ["[packages]\ncasks = [\"firefox\"]\n\n", ""] {
            let config = format!("[machine.TestMac]\n\n{packages}{apps}");
            let sys = setup_as("TestMac", &config);
            let _desk = Desk::on(&sys);
            sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
            let list = "brew info --json=v2 --installed";
            sys.set_output(list, 0, r#"{"formulae":[],"casks":[]}"#);
            let (mut ctx, mut state) = load(&sys);
            ctx.terminal = true;
            let options = commands::PlanOptions::default().all(true);
            commands::plan(&ctx, &mut state, None, None, options).unwrap();
            println!("====");
        }
        return;
    }
    let out = printed!("the_plan_says_that_macos_asks_about_an_app_the_run_brings");
    let parts: Vec<&str> = out.split("====").collect();
    let asks = "macOS asks at the screen before it changes the app for .md files";
    assert!(parts[0].contains(asks), "{out}");
    assert!(!parts[1].contains(asks), "{out}");
}

#[test]
fn the_time_left_goes_by_the_clock_and_not_by_the_rounds() {
    let left = |rounds: u64, secs: u64| {
        seconds_left(120, rounds, Duration::from_millis(secs * 1000 + 400))
    };
    assert_eq!(left(0, 0), Some(120));
    assert_eq!(left(40, 52), Some(68));
    assert_eq!(left(95, 119), Some(1));
    assert_eq!(left(95, 120), None);
    assert_eq!(left(120, 0), None, "a clock that stands still ends too");
}

#[test]
fn no_way_back_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = mac("\".zzz\" = \"Mail\"\n");
    apply(&sys, true, None);
    println!("====");
    undo(&sys, true);
}

#[test]
fn undo_says_that_a_kind_had_no_app_before() {
    let out = printed!("no_way_back_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, undone) = flat.split_once("====").unwrap();
    let why = ".zzz files: no app opened it before, and macOS has no way back to that";
    assert!(undone.contains(why), "{out}");
}

#[test]
fn plan_scenario() {
    if !child() {
        return;
    }
    let (sys, _) = mac("browser = \"Orion\"\n\".md\" = \"Mail\"\nmail = \"Orion\"\n");
    for terminal in [true, false] {
        let (mut ctx, mut state) = load(&sys);
        ctx.terminal = terminal;
        let options = commands::PlanOptions::default().all(true);
        commands::plan(&ctx, &mut state, None, None, options).unwrap();
        println!("====");
    }
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("default_apps"), Some(".md")).unwrap();
}

#[test]
fn the_plan_says_that_macos_will_ask() {
    let out = printed!("plan_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (there, rest) = flat.split_once("====").unwrap();
    let (without, diff) = rest.split_once("====").unwrap();
    assert!(
        there.contains("Orion (com.kagi.kagimacOS) instead of Safari (com.apple.Safari)"),
        "{out}"
    );
    assert!(there.contains("macOS asks at the screen before it changes the app for .md files, browser, one question after the other; click the button that names the new app"), "{out}");
    assert!(
        without.contains(".md files, browser: left out here; macOS asks about it at the screen"),
        "{out}"
    );
    assert!(
        diff.contains("Mail (com.apple.mail)") && diff.contains("TextEdit (com.apple.TextEdit)"),
        "{out}"
    );
}

#[test]
fn capture_leaves_an_app_without_a_bundle_id() {
    let (sys, desk) = mac("mail = \"Mail\"\n");
    let odd = "/Applications/Odd.app";
    desk.change(|w| w.apps.insert(odd.into(), odd.into()));
    desk.opens("mailto", odd);
    let before = text(&sys);
    capture(&sys, Some("mail"), None);
    assert_eq!(text(&sys), before);
}

#[test]
fn capture_keeps_the_word_of_the_repo_for_the_same_app() {
    let (sys, _) = mac("mail = \"Mail\"\n");
    let (ctx, _) = load(&sys);
    let mail = entry(&sys, "mail");
    let mut doc = ctx.load_doc().unwrap();
    let here = heimr::tomlutil::Layer::Machine("TestMac".into());
    let area = area("default_apps");
    area.capture(&ctx, &mut doc, &[&mail], Some(&here)).unwrap();
    assert_eq!(
        doc["machine"]["TestMac"]["default_apps"]["mail"].as_str(),
        Some("Mail")
    );
}

#[test]
fn nobody_at_the_screen_means_nothing_is_asked() {
    let (sys, desk) = mac("mail = \"Orion\"\n");
    sys.set_output("stat -f %Su /dev/console", 0, "root\n");
    sys.set_output("id -un", 0, "test\n");
    let e = entry(&sys, "mail");
    assert_eq!(
        e.note.as_deref(),
        Some(heimr::areas::default_apps::NO_SESSION)
    );
    assert_eq!(desk.change(|w| w.reads), 0);
}

#[test]
fn talking_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    Desk::on(&sys);
    set(&sys, "mail", "Orion").unwrap();
    println!("====");
    set(&sys, "browser", "Firefox").unwrap();
    println!("====");
    set(&sys, ".md", "Mail").unwrap();
    set(&sys, ".markdown", "Orion").unwrap();
    println!("====");
    let (ctx, _) = load(&sys);
    default_app_commands::list(&ctx, false).unwrap();
}

fn list_with(more: &str) {
    if child() {
        let (sys, _) = mac(&format!("mail = \"Orion\"\n{more}"));
        default_app_commands::list(&load(&sys).0, false).unwrap();
        heimr::ui::finish();
    }
}

#[test]
fn list_while_on_scenario() {
    list_with("");
}

#[test]
fn list_while_off_scenario() {
    list_with("\n[manage]\ndefault_apps = false\n");
}

#[test]
fn list_suggests_no_apply_while_the_area_is_switched_off() {
    let on = printed!("list_while_on_scenario");
    assert!(on.contains("heimr apply default_apps --all"), "{on}");
    let off = printed!("list_while_off_scenario");
    assert!(off.contains("default_apps is switched off"), "{off}");
    assert!(off.contains("1 different here"), "{off}");
    assert!(!off.contains("heimr apply"), "{off}");
}

#[test]
fn set_and_list_say_what_the_mac_has_and_what_is_missing() {
    let out = printed!("talking_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts: Vec<&str> = flat.split("====").collect();
    let older = "a heimr older than 0.4.0 does not support [default_apps]";
    assert!(parts[0].contains(older), "{out}");
    assert!(
        parts[0].contains("the Mac has Mail (com.apple.mail)"),
        "{out}"
    );
    assert!(
        parts[0].contains("Set default_apps mail = \"com.kagi.kagimacOS\""),
        "{out}"
    );
    assert!(!parts[1].contains(older), "{out}");
    assert!(
        parts[1].contains("Firefox is not installed on this Mac"),
        "{out}"
    );
    assert!(
        parts[2].contains(".markdown and .md are one type for macOS"),
        "{out}"
    );
    for row in [
        "browser shared Firefox Safari (com.apple.Safari) Firefox is not installed on this Mac",
        "mail shared Orion (com.kagi.kagimacOS) Mail (com.apple.mail)",
        "4 default apps listed for this Mac, 2 different here, 2 left unchanged because the repo names different apps for one type.",
    ] {
        assert!(parts[3].contains(row), "{row}\n{out}");
    }
}
