use crate::support::{area, child, committed, load, printed, quiet, setup_as};
use heimr::commands::{self, ApplyOptions, CaptureOptions};
use heimr::edit::{self, FileOptions};
use heimr::fake::FakeSystem;
use heimr::secrets::question::{while_text_is, Text};
use heimr::secrets::ALLOW_TEXT;
use heimr::state::State;
use std::path::Path;

const CONFIG: &str = "[machine.Air]\n\n[files]\nsecrets = [\".toolrc\", \".otherrc\"]\n";
const COPY: &str = "password={{secret op://v/i/a}}\nx=1\n";
const VALUE: &str = "alpha-value-1111";
const OTHER: &str = "bravo-value-2222";
const TOKEN: &str = "ghp_16C7e42F292c6912E7710c838347Ae178B4a";
const QUESTION: &str = "Store this line as it is? y yes, n no";
const WAY: &str = "`heimr files add ~/.toolrc --secret <reference>`";

fn with_line(name: &str, line: &str) -> FakeSystem {
    let sys = setup_as("Air", CONFIG);
    sys.set_output("op read --no-newline op://v/i/a", 0, VALUE);
    edited(&sys, name, line);
    sys
}

fn edited(sys: &FakeSystem, name: &str, line: &str) {
    let copy = format!("/repo/files/home/{name}");
    sys.add_file(Path::new(&copy), COPY.as_bytes());
    let mac = format!("password={VALUE}\nx=1\n{line}\n");
    let home = format!("/Users/test/{name}");
    sys.add_file(Path::new(&home), mac.as_bytes());
}

fn copy_of(sys: &FakeSystem, name: &str) -> String {
    let copy = format!("/repo/files/home/{name}");
    sys.file_text(Path::new(&copy)).unwrap()
}

fn capture(sys: &FakeSystem, answers: &[&str], options: CaptureOptions) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    sys.set_answers(answers);
    let name = Some("~/.toolrc");
    commands::capture_to(&ctx, &mut state, Some("files"), name, options).unwrap()
}

fn notes_kept(sys: &FakeSystem) -> bool {
    let (ctx, _) = load(sys);
    let kept = sys.file_text(&ctx.state_path.with_extension("secrets"));
    kept.is_some_and(|text| text.contains(".toolrc"))
}

fn add(sys: &FakeSystem, answers: &[&str], options: FileOptions) -> Result<i32, String> {
    committed(sys, &["files/home/.toolrc"]);
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    sys.set_answers(answers);
    let done = edit::files_add(&ctx, &mut state, "~/.toolrc", options, None);
    done.map_err(|e| format!("{e:#}"))
}

#[test]
fn a_yes_stores_the_line_and_a_no_stores_nothing_of_the_file() {
    quiet();
    let stored = format!("{COPY}password=winter\n");
    let last = "spare";
    for (answer, code) in [("y", 0), ("yes", 0), ("n", 1), ("", 1), ("what", 1)] {
        let options = CaptureOptions::default();
        let sys = with_line(".toolrc", "password=winter");
        assert_eq!(capture(&sys, &[answer, last], options), code, "{answer}");
        assert_eq!(notes_kept(&sys), code == 0, "{answer}");
        let expected = if code == 0 { &stored } else { COPY };
        assert_eq!(copy_of(&sys, ".toolrc"), expected, "{answer}");
        assert_eq!(sys.questions(), [QUESTION], "{answer}");
        let sys = with_line(".toolrc", "password=winter");
        let done = add(&sys, &[answer, last], FileOptions::default());
        assert_eq!(done.is_ok(), code == 0, "{answer}: {done:?}");
        assert_eq!(copy_of(&sys, ".toolrc"), expected, "{answer}");
        assert_eq!(sys.questions(), [QUESTION], "{answer}");
        let why = done.err().unwrap_or(WAY.into());
        assert!(why.contains(WAY), "{why}");
    }
}

#[test]
fn yes_alone_never_answers_and_the_flag_does() {
    quiet();
    let line = "password=winter";
    let options = CaptureOptions::default().yes(true);
    let sys = with_line(".toolrc", line);
    assert_eq!(capture(&sys, &["y"], options), 1);
    assert_eq!(copy_of(&sys, ".toolrc"), COPY);
    let sys = with_line(".toolrc", line);
    let why = add(&sys, &["y"], FileOptions::default().yes(true)).unwrap_err();
    assert!(
        why.contains("the same command with `--allow-text`"),
        "{why}"
    );
    assert!(why.contains(WAY) && why.contains("line 3 is new"), "{why}");
    assert_eq!(copy_of(&sys, ".toolrc"), COPY);
    assert!(sys.questions().is_empty());
    for yes in [false, true] {
        let options = CaptureOptions::default().yes(yes).allow_text(true);
        let sys = with_line(".toolrc", line);
        assert_eq!(capture(&sys, &["n"], options), 0);
        assert_eq!(copy_of(&sys, ".toolrc"), format!("{COPY}{line}\n"));
        assert!(sys.questions().is_empty());
        let options = FileOptions::default().yes(yes).allow_text(true);
        let sys = with_line(".toolrc", line);
        assert_eq!(add(&sys, &["n"], options), Ok(0));
        assert_eq!(copy_of(&sys, ".toolrc"), format!("{COPY}{line}\n"));
        assert!(sys.questions().is_empty());
    }
}

#[test]
fn without_a_person_nothing_is_asked_and_the_flag_opens_nothing() {
    quiet();
    for allow in [false, true] {
        for interactive in [false, true] {
            let sys = with_line(".toolrc", "password=winter");
            let (mut ctx, mut state) = load(&sys);
            ctx.interactive = interactive;
            let answers: &[&str] = if interactive { &[] } else { &["y"] };
            sys.set_answers(answers);
            let options = CaptureOptions::default().yes(true).allow_text(allow);
            let name = Some("~/.toolrc");
            let done = commands::capture_to(&ctx, &mut state, Some("files"), name, options);
            assert_eq!(done.unwrap(), 1);
            let options = FileOptions::default().allow_text(allow);
            let done = edit::files_add(&ctx, &mut state, "~/.toolrc", options, None);
            let why = format!("{:#}", done.unwrap_err());
            assert!(why.contains("only for a user at a terminal"), "{why}");
            assert_eq!(copy_of(&sys, ".toolrc"), COPY);
            assert!(sys.questions().is_empty());
        }
    }
}

#[test]
fn neither_answer_lets_a_known_value_or_a_token_through() {
    quiet();
    let known = format!("password=winter\npassword={OTHER}");
    let token = format!("password=winter\nother={TOKEN}");
    for (line, why) in [(known, "op://v/i/b"), (token, "GitHub token")] {
        for allow in [false, true] {
            let sys = after_an_apply();
            edited(&sys, ".toolrc", &line);
            let options = CaptureOptions::default().allow_text(allow);
            assert_eq!(capture(&sys, &["y", "y"], options), 1, "{line}");
            assert_eq!(copy_of(&sys, ".toolrc"), COPY, "{line}");
            let options = FileOptions::default().allow_text(allow);
            let said = add(&sys, &["y", "y"], options).unwrap_err();
            assert!(said.contains(why) && !said.contains(ALLOW_TEXT), "{said}");
            assert_eq!(copy_of(&sys, ".toolrc"), COPY, "{line}");
            assert!(sys.questions().is_empty(), "{line}");
        }
    }
}

fn after_an_apply() -> FakeSystem {
    let sys = with_line(".toolrc", "");
    let copies = [(".toolrc", COPY), (".otherrc", "t={{secret op://v/i/b}}\n")];
    for (name, copy) in copies {
        let path = format!("/repo/files/home/{name}");
        sys.add_file(Path::new(&path), copy.as_bytes());
    }
    sys.set_output("op read --no-newline op://v/i/b", 0, OTHER);
    sys.set_answers(&["y"; 9]);
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = ApplyOptions::default().yes(true).all(true);
    let done = commands::apply(&ctx, &mut state, Some("files"), None, options);
    assert_eq!(done.unwrap(), 0);
    assert!(sys.questions().is_empty());
    sys
}

#[test]
fn every_file_has_a_question_of_its_own() {
    quiet();
    for (answers, stored) in [
        (["y", "n", "-"], [true, false]),
        (["n", "y", "-"], [false, true]),
    ] {
        let sys = with_line(".otherrc", "password=winter");
        edited(&sys, ".toolrc", "password=summer\npassword=autumn");
        let (mut ctx, _) = load(&sys);
        ctx.interactive = true;
        sys.set_answers(&answers);
        let state = State::load(ctx.sys, &ctx.state_path).unwrap();
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let entries: Vec<_> = rows.iter().map(|r| &r.entry).collect();
        let mut doc = ctx.load_doc().unwrap();
        let run = || area("files").capture(&ctx, &mut doc, &entries, None);
        let done = while_text_is(&ctx, Text::Asked, run).unwrap();
        let taken = |name: &str| done.writes.iter().any(|(rel, _)| rel.ends_with(name));
        assert_eq!([taken(".otherrc"), taken(".toolrc")], stored);
        let several = "Store these lines as they are? y yes, n no";
        assert_eq!(sys.questions(), [QUESTION, several]);
    }
}

#[test]
fn an_edit_that_leaves_the_references_alone_asks_nothing() {
    quiet();
    for line in ["x=1", "", "password=$OTHER", "password=${OTHER}"] {
        let sys = with_line(".toolrc", line);
        assert_eq!(capture(&sys, &["n"], CaptureOptions::default()), 0);
        assert_eq!(copy_of(&sys, ".toolrc"), format!("{COPY}{line}\n"));
        assert!(sys.questions().is_empty(), "{line}");
    }
}

#[test]
fn the_question_shows_the_lines_and_hides_known_values() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let line = "url=https://eva:winter@b.c/x\r\npassword=\u{1b}[8mwin\tter # {V}\nz=1";
        let sys = with_line(".toolrc", &line.replace("{V}", VALUE));
        assert_eq!(capture(&sys, &["n", "-"], CaptureOptions::default()), 1);
        return;
    }
    let out = printed!("the_question_shows_the_lines_and_hides_known_values");
    let why =
        "~/.toolrc: lines 3, 4 and 5 are new, and heimr cannot determine whether a secret is in there";
    assert!(out.replace("\n  ", " ").contains(why), "{out}");
    assert!(out.contains("winter@b.c/x\n"), "{out}");
    let shown = "  4  password=?[8mwin ter # {{secret op://v/i/a}}\n";
    assert!(out.contains(shown), "{out}");
    assert!(!out.contains(VALUE) && !out.contains("x=1"), "{out}");
    let said = out.replace("\n  ", " ");
    assert!(said.contains("the text was left out"), "{out}");
    assert!(said.contains(WAY), "{out}");
}

#[test]
fn a_password_in_an_address_is_shown_as_it_stands() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let sys = with_line(".toolrc", "");
        let copy = "url=https://me:{{secret op://v/i/a}}@a.b.c\n";
        sys.add_file(Path::new("/repo/files/home/.toolrc"), copy.as_bytes());
        let mac = format!("url=https://me:{VALUE}@a.b.c\nurl=https://eva:winter@b.c\n");
        sys.add_file(Path::new("/Users/test/.toolrc"), mac.as_bytes());
        assert_eq!(capture(&sys, &["y", "-"], CaptureOptions::default()), 0);
        return;
    }
    let out = printed!("a_password_in_an_address_is_shown_as_it_stands");
    assert!(out.contains("  2  url=https://eva:winter@b.c\n"), "{out}");
    assert!(!out.contains(VALUE), "{out}");
}

#[test]
fn a_folder_does_not_take_the_flag() {
    quiet();
    let sys = with_line(".toolrc", "x=1");
    sys.add_file(Path::new("/Users/test/.config/tool/a.conf"), b"x=1\n");
    let (ctx, mut state) = load(&sys);
    let options = FileOptions::default().yes(true).allow_text(true);
    let done = edit::files_add(&ctx, &mut state, "~/.config/tool", options, None);
    let why = format!("{:#}", done.unwrap_err());
    assert!(why.contains("--allow-text counts for one file"), "{why}");
}

#[test]
fn the_question_shows_every_text_it_stores() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let many: String = (0..25).map(|i| format!("password=w{i}\n")).collect();
        let long = format!("{}password: winter, end", "x: 1, ".repeat(900));
        let sys = with_line(".toolrc", &format!("{long}\n{many}"));
        assert_eq!(capture(&sys, &["y", "-"], CaptureOptions::default()), 0);
        assert!(copy_of(&sys, ".toolrc").contains("password: winter, "));
        return;
    }
    let out = printed!("the_question_shows_every_text_it_stores");
    assert!(out.contains("x: 1, password: winter, end\n"), "{out}");
    assert!(out.contains("and so are 6 more lines"), "{out}");
    for i in 0..25 {
        assert!(out.contains(&format!("  password=w{i}\n")), "{i}: {out}");
    }
}
