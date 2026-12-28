use crate::support::{committed, load, quiet, setup_as};
use heimr::commands::{self, ApplyOptions, CaptureOptions};
use heimr::edit::{self, FileOptions};
use heimr::fake::FakeSystem;
use std::path::Path;

const REPO: &str = "/repo/files/home/.toolrc";
const OWN: &str = "/repo/files/machines/Air/.toolrc";
const MAC: &str = "/Users/test/.toolrc";
const LISTED: &str = "[machine.Air]\n\n[files]\nsecrets = [\".toolrc\"]\n";
const VALUES: [(&str, &str, &str); 2] = [
    ("<A>", "op://v/i/a", "alpha-value-1111"),
    ("<B>", "op://v/i/b", "bravo-value-2222"),
];

fn stored(text: &str) -> String {
    VALUES
        .iter()
        .fold(text.into(), |text: String, (name, r, _)| {
            text.replace(name, &format!("{{{{secret {r}}}}}"))
        })
}

fn filled(text: &str) -> String {
    VALUES
        .iter()
        .fold(text.into(), |text: String, (name, _, v)| {
            text.replace(name, v)
        })
}

fn edited(config: &str, copy: &str, mac: &str) -> FakeSystem {
    let sys = setup_as("Air", config);
    sys.add_file(Path::new(REPO), stored(copy).as_bytes());
    for (_, reference, value) in VALUES {
        let read = format!("op read --no-newline {reference}");
        sys.set_output(&read, 0, value);
    }
    sys.set_answers(&["y"; 9]);
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = ApplyOptions::default().yes(true).all(true);
    let done = commands::apply(&ctx, &mut state, Some("files"), None, options);
    assert_eq!(done.unwrap(), 0, "{copy}");
    sys.add_file(Path::new(MAC), filled(mac).as_bytes());
    sys
}

fn captured(sys: &FakeSystem, options: CaptureOptions) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = options.yes(true);
    commands::capture_to(&ctx, &mut state, Some("files"), Some("~/.toolrc"), options).unwrap()
}

fn added(sys: &FakeSystem, to: Option<&str>) -> Result<i32, String> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = FileOptions::default().yes(true);
    let done = edit::files_add(&ctx, &mut state, "~/.toolrc", options, to);
    done.map_err(|e| format!("{e:#}"))
}

fn text(sys: &FakeSystem, path: &str) -> Option<String> {
    sys.file_text(Path::new(path))
}

fn asks(copy: &str, mac: &str, lines: &str) {
    let sys = edited(LISTED, copy, mac);
    assert_eq!(captured(&sys, CaptureOptions::default()), 1, "{mac}");
    let why = added(&sys, None).unwrap_err();
    let is = if lines.contains("and") { "are" } else { "is" };
    assert!(why.contains(&format!("{lines} {is} new")), "{mac}: {why}");
    assert!(!why.contains("winter"), "{why}");
    assert_eq!(text(&sys, REPO), Some(stored(copy)), "{mac}");
    assert!(added(&sys, Some("here")).is_err(), "{mac}");
    assert_eq!(text(&sys, OWN), None, "{mac}");
    let allowed = CaptureOptions::default().allow_text(true);
    assert_eq!(captured(&sys, allowed), 0, "{mac}");
    assert_eq!(text(&sys, REPO), Some(stored(mac)), "{mac}");
}

#[test]
fn every_new_line_in_a_file_with_a_reference_is_asked_about() {
    quiet();
    for (copy, line) in [
        ("DSN=https://<A>@a.de/2", "WEB_DSN=https://winter@b.de/3"),
        ("curl -sSfu eva:<A> a.de", "curl -sSfu max:winter b.de"),
        ("TOKEN ?= <A>", "TOKEN = winter"),
        ("$token = \"<A>\"", "db.token: winter"),
        ("mysql -p <A>", "mysql -pwinter"),
        ("token = <A>", "# token = winter"),
        ("user \"me:<A>\"", "user \"you:winter\""),
        ("define('PW', '<A>')", "define('PW', 'winter')"),
        ("curl -u eva:\"<A>\"", "curl -u max:\"winter\""),
        ("token: str = \"<A>\"", "token: str = \"winter\""),
        ("machine a password <A>", "machine b password (winter"),
        ("docker run -eTOKEN=<A> x", "docker run -eTOKEN=winter x"),
        ("setenv PW <A>", "setenv PW winter"),
        ("t=<A>", "u=winter"),
        ("t=<A>", "alias ll='ls -l'"),
        ("t=<A>", "t=$(echo winter)"),
        ("t=<A>", "t=$(op read op://v/i/a; echo winter)"),
        ("t=<A>", "t=$(op read op://v/i/a)winter"),
        ("t=<A>", "t=$(op read op://v/i/a # winter)"),
        ("t=<A>", "t=$(op read op://v/i/a --session winter)"),
        ("t=<A>", "t=$(op read winter)"),
        ("t=<A>", "t=${T:-winter}"),
        ("t=<A>", "t=`winter`"),
        ("t=<A>", "}}"),
    ] {
        let copy = format!("x=1\n{copy}\n");
        asks(&copy, &format!("{copy}{line}\n"), "line 3");
        asks(&copy, &format!("{line}\r\n{copy}"), "line 1");
    }
}

#[test]
fn a_changed_line_is_new_too() {
    quiet();
    let copy = "x=1\nt=<A>\nl=[\"<B>\", 2]\n";
    for (mac, lines) in [
        ("x=2\nt=<A>\nl=[\"<B>\", 2]\n", "line 1"),
        ("x=1\nt=<A> winter\nl=[\"<B>\", 2]\n", "line 2"),
        ("x=1\nt=winter-<A>\nl=[\"<B>\", 2]\n", "line 2"),
        ("x=1\nt=<A>\nl=[\"<B>\", 2]\nl=[\"$T\", 3]\n", "line 4"),
        ("x=1\n#t=<A>\nl=[\"<B>\", 2]\n", "line 2"),
        ("x=1\nt=<A>\nl=[\"<B>,winter\", 2]\n", "line 3"),
        ("x=1\nt=<A>\nl=[\"<B>\",\n\"winter\", 2]\n", "lines 3 and 4"),
        (
            "x=1\n\n\nt=\\\n<A> winter\nl=[\"<B>\", 2]\n",
            "lines 4 and 5",
        ),
    ] {
        asks(copy, mac, lines);
    }
}

#[test]
fn lines_the_copy_has_and_places_without_text_are_stored() {
    quiet();
    let copy = "x=1\nt=<A>\nu=\"<B>\"\n";
    for mac in [
        "t=<A>\nu=\"<B>\"\nx=1\n",
        "x=1\r\nt=<A>\r\nu=\"<B>\"\r\n",
        "x=1\n\n  \nt=<A>\nu=\"<B>\"\nx=1\n",
        "x=1\nt=<A>\nu=\"<B>\"\nt=$TOKEN\n",
        "x=1\nt=<A>\nu=\"<B>\"\nt=${TOKEN}\nu=\"$1\"\n",
        "x=1\nt=<A>\nu=\"<B>\"\nt=$(op read op://v/i/c)\n",
        "x=1\nt=<A>\nu=\"<B>\"\nt=$(op read -n \"op://v/i d/c\")\n",
        "x=1\nt=<A>\nu=\"<B>\"\nt=<B>\n",
        "t=<A>\nu=\"<B>\"\n",
    ] {
        let sys = edited(LISTED, copy, mac);
        assert_eq!(captured(&sys, CaptureOptions::default()), 0, "{mac}");
        assert_eq!(text(&sys, REPO), Some(stored(mac)), "{mac}");
    }
    let sys = edited(LISTED, copy, "x=1\nt=$TOKEN\nu=\"<B>\"\n");
    assert_eq!(added(&sys, Some("here")), Ok(0));
    let own = stored("x=1\nt=$TOKEN\nu=\"<B>\"\n");
    assert_eq!(text(&sys, OWN), Some(own));
}

#[test]
fn a_variable_in_one_place_covers_no_text_in_another() {
    quiet();
    let copy = "url=https://<A>:<B>@h.io\n";
    asks(
        copy,
        &format!("{copy}url=https://$ME:winter@h.io\n"),
        "line 2",
    );
}

#[test]
fn a_reference_that_is_no_secret_may_change() {
    quiet();
    let config = format!("{LISTED}not_secret = [\"op://v/i/a\"]\n");
    let copy = "url=https://<A>:<B>@h.io\n";
    for (mac, code) in [
        ("url=https://bob:<B>@h.io\n", 0),
        ("url=https://bob:<B>@h.io\n\n", 0),
        ("url=https://$USER:winter@h.io\n# <B>\n", 1),
        ("url=https://<A>:winter@h.io\n# <B>\n", 1),
        ("url=https://<A>:<B>@h.io\nx=2\n", 1),
    ] {
        let sys = edited(&config, copy, mac);
        assert_eq!(added(&sys, Some("here")).is_err(), code == 1, "{mac}");
    }
    let sys = edited(&config, "user=<A>\n", "user=<A>\nx=2\n");
    assert_eq!(captured(&sys, CaptureOptions::default()), 0);
    let sys = edited(LISTED, "user=<A>\n", "user=<A>\nx=2\n");
    assert_eq!(captured(&sys, CaptureOptions::default()), 1);
}

#[test]
fn a_reference_that_is_no_secret_excuses_one_line_only() {
    quiet();
    let config = format!("{LISTED}not_secret = [\"op://v/i/b\"]\n");
    let copy = "t=<A>\nu=<B>\n";
    for (mac, code) in [
        ("t=<A>\nu=bob\n\n", 0),
        ("t=<A>\nu=<B>\nu=winter\n", 1),
        ("t=<A>\nu=bob\nu=winter\n", 1),
    ] {
        let sys = edited(&config, copy, mac);
        assert_eq!(added(&sys, Some("here")).is_err(), code == 1, "{mac}");
    }
}

#[test]
fn a_reference_alone_on_its_line_excuses_no_other_line() {
    quiet();
    let config = format!("{LISTED}not_secret = [\"op://v/i/b\"]\n");
    let sys = edited(
        &config,
        "x=1\nt=<A>\n<B>\n",
        "x=1\nPW=winter\nt=<A>\n# <B>\n",
    );
    let why = added(&sys, None).unwrap_err();
    assert!(why.contains("lines 2 and 4 are new"), "{why}");
}

#[test]
fn a_file_that_gets_its_first_secret_is_asked_about() {
    quiet();
    let config = format!("{LISTED}not_secret = [\"op://v/i/b\"]\n");
    for (copy, mac, reference, lines) in [
        (
            "u=<B>\n",
            "u=<B>\nt=<A>\nPW=winter\n",
            "a",
            "lines 2 and 3 are",
        ),
        ("x=1\n", "x=1\nPW=winter\nu=<B>\n", "b", "lines 2 and 3 are"),
        ("x=1\nu=V\n", "x=1\nu=<B>\nPW=winter\n", "b", "line 3 is"),
    ] {
        let sys = edited(&config, "t=<A>\n", "t=<A>\n");
        let copy = stored(copy).replace('V', VALUES[1].2);
        sys.add_file(Path::new(REPO), copy.as_bytes());
        sys.add_file(Path::new(MAC), filled(mac).as_bytes());
        committed(&sys, &["files/home/.toolrc"]);
        let yes = FileOptions::default().yes(true);
        let why = given(&sys, &format!("op://v/i/{reference}"), yes).unwrap_err();
        assert!(why.contains(&format!("{lines} new")), "{mac}: {why}");
        assert_eq!(text(&sys, REPO), Some(copy));
    }
}

fn given(sys: &FakeSystem, reference: &str, options: FileOptions) -> Result<i32, String> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let references = [reference.to_string()];
    let options = options.secrets(&references);
    let done = edit::files_add(&ctx, &mut state, "~/.toolrc", options, None);
    done.map_err(|e| format!("{e:#}"))
}

#[test]
fn a_copy_without_references_counts_too() {
    quiet();
    let yes = FileOptions::default().yes(true);
    let had = "x=1\npw=<B>\n";
    for (copy, mac, new) in [
        ("x=1\n", "x=1\nt=<B>\n", Some("line 2 is new")),
        (had, "x=1\npw=<B>\nPW=winter\n", Some("line 3 is new")),
        (had, "pw=<B>\nx=1\n", None),
    ] {
        let sys = edited("[machine.Air]\n", "x=1\n", "x=1\n");
        let copy = filled(copy);
        sys.add_file(Path::new(REPO), copy.as_bytes());
        sys.add_file(Path::new(MAC), filled(mac).as_bytes());
        committed(&sys, &["files/home/.toolrc"]);
        let done = given(&sys, "op://v/i/b", yes);
        match new {
            Some(lines) => {
                let why = done.unwrap_err();
                assert!(why.contains(lines), "{mac}: {why}");
                let way = "`heimr files add ~/.toolrc --secret op://v/i/b --secret <reference>`";
                assert!(why.contains(way), "{why}");
                assert_eq!(text(&sys, REPO), Some(copy));
            }
            None => {
                assert_eq!(done, Ok(0), "{mac}");
                assert_eq!(text(&sys, REPO), Some(stored(mac)));
            }
        }
    }
}

#[test]
fn a_new_reference_leaves_no_value_in_a_known_line() {
    quiet();
    for more in ["pw=<B>\n", ""] {
        let copy = "t=<A>\nmysql -pbravo-value-2222\n";
        let sys = edited(LISTED, copy, &format!("{copy}{more}"));
        let options = FileOptions::default().yes(true).allow_text(true);
        let why = given(&sys, "op://v/i/b", options).unwrap_err();
        assert!(why.contains("only a part of a longer word"), "{why}");
        assert_eq!(text(&sys, REPO), Some(stored(copy)));
    }
}

#[test]
fn lines_are_compared_with_the_copy_that_gets_them() {
    quiet();
    let copy = "x=1\r\nt=<A>\r\n";
    let own = format!("{copy}MINI=winter\r\n");
    let sys = edited(LISTED, copy, &own);
    sys.add_file(Path::new(OWN), stored(&own).as_bytes());
    committed(&sys, &["files/home/.toolrc", "files/machines/Air/.toolrc"]);
    assert_eq!(added(&sys, Some("here")), Ok(0));
    let why = added(&sys, Some("shared")).unwrap_err();
    assert!(why.contains("line 3 is new"), "{why}");
    for interactive in [true, false] {
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = interactive;
        sys.set_answers(&["y"; 3][..if interactive { 0 } else { 3 }]);
        let options = FileOptions::default().allow_text(true);
        let done = edit::files_add(&ctx, &mut state, "~/.toolrc", options, Some("shared"));
        let why = format!("{:#}", done.unwrap_err());
        assert!(why.contains("only for a person at a terminal"), "{why}");
    }
    assert_eq!(text(&sys, REPO), Some(stored(copy)));
}

#[test]
fn a_file_with_carriage_returns_alone_is_unchanged() {
    quiet();
    let copy = "x=1\rt=<A>\ry=2\r";
    let sys = edited(LISTED, copy, copy);
    assert_eq!(added(&sys, None), Ok(0));
    assert_eq!(text(&sys, REPO), Some(stored(copy)));
}
