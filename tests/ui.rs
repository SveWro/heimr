use heimr::output;
use heimr::ui::{self, Align, Failure, Level, Mark, Role, Stream, Table};

fn stream(level: Level, utf8: bool) -> Stream {
    Stream {
        level,
        utf8,
        tty: true,
    }
}

const SEVEN: [Mark; 7] = [
    Mark::Ok,
    Mark::Warn,
    Mark::Fail,
    Mark::Step,
    Mark::Prompt,
    Mark::Skip,
    Mark::Bullet,
];

#[test]
fn a_printed_name_is_never_read_as_an_option() {
    let command = |names: &[&str]| output::named_command("heimr fleet remove", names, " --web x");
    assert_eq!(command(&["Air"]), "heimr fleet remove Air --web x");
    assert_eq!(command(&["A b", "c"]), "heimr fleet remove 'A b' c --web x");
    let dash = command(&["Air", "--keep-section"]);
    assert_eq!(dash, "heimr fleet remove --web x -- Air --keep-section");
    assert_eq!(output::quoted_names(&["-a b"]), "-- '-a b'");
    let yes = "heimr fleet remove --web x --yes -- Air --keep-section";
    assert_eq!(output::with_yes(&dash), yes);
    for plain in ["heimr fleet remove 'a -- b'", "heimr x 'it'\\''s -- b'"] {
        assert_eq!(output::with_yes(plain), format!("{plain} --yes"));
    }
}

#[test]
fn signs_appear_only_in_the_conclusion_and_in_errors() {
    let s = stream(Level::Basic, true);
    assert_eq!(
        SEVEN.map(|m| s.glyph(m)),
        ["✓", "warning:", "×", "", "~", "", ""]
    );
    let a = stream(Level::Basic, false);
    assert_eq!(
        SEVEN.map(|m| a.glyph(m)),
        ["[ok]", "warning:", "[x]", "", "~", "", ""]
    );
    let plain = stream(Level::None, true);
    for m in [Mark::Ok, Mark::Step, Mark::Skip, Mark::Bullet] {
        assert_eq!(plain.mark(m), "", "{m:?} carries no sign before a line");
    }
    assert_eq!(plain.mark(Mark::Warn), "warning: ");
    assert_eq!(plain.mark(Mark::Fail), "× ");
    assert_eq!(plain.mark(Mark::Prompt), "~ ");
    assert_eq!(plain.conclusion(Mark::Ok), "✓ ");
    assert_eq!(plain.conclusion(Mark::Fail), "× ");
    for m in [Mark::Warn, Mark::Step, Mark::Skip, Mark::Bullet] {
        assert_eq!(plain.conclusion(m), "", "{m:?}");
    }
    assert_eq!(stream(Level::None, false).conclusion(Mark::Ok), "[ok] ");
}

#[test]
fn without_color_only_the_codes_go() {
    let s = stream(Level::None, true);
    for text in [
        s.bold("x"),
        s.dim("x"),
        s.paint(Role::Repo, "x"),
        s.paint(Role::Mac, "x"),
        s.paint(Role::Error, "x"),
    ] {
        assert_eq!(text, "x");
    }
    assert_eq!(s.repo(), "repo");
    assert_eq!(s.mac(), "mac");
}

#[test]
fn colors_come_from_the_sixteen_base_colors() {
    let b = stream(Level::Basic, true);
    for (role, code) in [
        (Role::Repo, "34"),
        (Role::Mac, "33"),
        (Role::Ok, "32"),
        (Role::Error, "1;31"),
        (Role::Muted, "2"),
    ] {
        assert_eq!(b.paint(role, "a"), format!("\x1b[{code}ma\x1b[0m"));
    }
    assert_eq!(b.repo(), "\x1b[34mrepo\x1b[0m");
    assert_eq!(b.mac(), "\x1b[33mmac\x1b[0m");
    assert_eq!(b.mark(Mark::Warn), "\x1b[1mwarning:\x1b[0m ");
    assert_eq!(b.mark(Mark::Fail), "\x1b[1;31m×\x1b[0m ");
    assert_eq!(b.conclusion(Mark::Ok), "\x1b[32m✓\x1b[0m ");
    assert_eq!(b.bold("a"), "\x1b[1ma\x1b[0m");
}

#[test]
fn tables_align_numbers_right_and_mark_gaps() {
    let s = stream(Level::None, true);
    let mut t = Table::new(&["name", "count", "note"]).align(1, Align::Right);
    t.row(vec!["a".into(), "7".into(), String::new()]);
    t.row(vec!["long name".into(), "12".into(), "x".into()]);
    t.row(vec!["b".into(), String::new(), String::new()]);
    assert_eq!(
        t.render(&s),
        vec![
            "NAME       COUNT  NOTE",
            "a              7",
            "long name     12  x",
            "b              —",
        ]
    );
    let ascii = stream(Level::None, false);
    assert_eq!(t.render(&ascii)[3], "b              -");
}

#[test]
fn a_column_without_a_header_holds_marks_and_stays_blank() {
    let s = stream(Level::None, true);
    let mut t = Table::new(&["", "entry", "target"]);
    t.row(vec![String::new(), "k".into(), "shared".into()]);
    assert_eq!(t.render(&s)[1], "  k      shared");
}

#[test]
fn a_fitted_column_keeps_a_terminal_line_within_the_hard_limit() {
    let s = stream(Level::None, true);
    let long = "x".repeat(150);
    let mut t = Table::new(&["key", "value"]).fit(1);
    t.row(vec!["k".into(), long.clone()]);
    let lines = t.render(&s);
    assert!(
        lines.iter().all(|l| l.chars().count() <= ui::LIMIT),
        "{lines:?}"
    );
    assert!(lines[1].ends_with('…'), "{lines:?}");
    assert!(t.clone().wide(true).render(&s)[1].ends_with(&long));
    let piped = Stream { tty: false, ..s };
    assert!(
        t.render(&piped)[1].ends_with(&long),
        "a pipe receives the whole value"
    );
}

#[test]
fn wrapping_keeps_a_command_in_one_piece() {
    let text = "run `heimr capture --to here` to add a section for this Mac, then commit";
    let lines = ui::wrap(text, 24);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("`heimr capture --to here`")),
        "{lines:?}"
    );
    assert_eq!(lines.join(" "), text);
    assert_eq!(ui::wrap("short", 24), vec!["short"]);
}

#[test]
fn packing_breaks_between_items_only() {
    let items = "Autodesk Fusion, Bridge Constructor Portal, Cities Skylines, Poly Bridge 2";
    let lines = ui::pack(items, 40);
    assert!(lines.iter().all(|l| l.chars().count() <= 40), "{lines:?}");
    assert_eq!(lines.join(" "), items);
    assert!(
        lines
            .iter()
            .all(|l| !l.starts_with("Constructor") && !l.starts_with("Bridge 2")),
        "{lines:?}"
    );
}

#[test]
fn shortening_counts_what_is_visible() {
    let painted = stream(Level::Basic, true).paint(Role::Repo, "abcdefghij");
    let short = ui::shorten(&painted, 5, true);
    assert_eq!(ui::visible_width(&short), 5);
    assert!(short.ends_with("…\x1b[0m"), "{short:?}");
    assert_eq!(ui::shorten("abcdefghij", 6, false), "abc...");
    assert_eq!(ui::shorten("abc", 6, true), "abc");
}

#[test]
fn an_error_message_becomes_what_why_and_a_command() {
    let f = Failure::from_message(
        "no repository found: pass --repo, or run `heimr init <url>` or `heimr bootstrap`",
    );
    assert_eq!(f.what, "no repository found");
    assert_eq!(
        f.why,
        vec!["pass --repo, or run `heimr init <url>` or `heimr bootstrap`"]
    );
    assert_eq!(
        f.commands,
        vec!["heimr bootstrap"],
        "a command with a placeholder cannot be copied as it is"
    );
    let plain = Failure::from_message("something broke");
    assert_eq!(plain.what, "something broke");
    assert!(plain.why.is_empty() && plain.commands.is_empty());
}

#[test]
fn a_home_path_is_shown_with_a_tilde() {
    let home = std::path::Path::new("/Users/me");
    assert_eq!(
        ui::tilde(home, std::path::Path::new("/Users/me/Library/x.json")),
        "~/Library/x.json"
    );
    assert_eq!(ui::tilde(home, home), "~");
    assert_eq!(
        ui::tilde(home, std::path::Path::new("/Applications/A.app")),
        "/Applications/A.app"
    );
}

fn heimr(args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"));
    c.args(args)
        .env_remove("HEIMR_REPO")
        .env_remove("HEIMR_MACHINE")
        .env_remove("NO_COLOR")
        .env_remove("COLORTERM")
        .env_remove("LC_ALL")
        .env_remove("LC_CTYPE")
        .env("LANG", "de_DE.UTF-8")
        .env("TERM", "xterm-256color");
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn help_goes_to_stdout_with_its_sections_in_order() {
    let (code, out, err) = heimr(&["apply", "--help"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty(), "{err}");
    let at = |title: &str| {
        out.find(&format!("\n{title}\n"))
            .unwrap_or_else(|| panic!("{title} missing:\n{out}"))
    };
    assert!(at("USAGE") < at("ARGUMENTS"), "{out}");
    assert!(at("ARGUMENTS") < at("OPTIONS"), "{out}");
    assert!(at("OPTIONS") < at("EXAMPLES"), "{out}");
    assert!(at("EXAMPLES") < at("SEE ALSO"), "{out}");
    assert!(!out.contains('\x1b'), "no color in a pipe:\n{out}");
    assert!(out.lines().all(|l| l.chars().count() <= ui::WIDTH), "{out}");
    let (code, root, _) = heimr(&["--help"], &[]);
    assert_eq!(code, 0);
    assert!(
        root.lines().all(|l| l.chars().count() <= ui::WIDTH),
        "{root}"
    );
    assert!(root.contains("\nCOMMANDS\n"), "{root}");
}

#[test]
fn version_is_only_the_number() {
    let (code, out, _) = heimr(&["--version"], &[]);
    assert_eq!(code, 0);
    assert_eq!(out, format!("{}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn wrong_usage_exits_2_with_the_error_and_its_help_command_on_stderr() {
    let (code, out, err) = heimr(&["frobnicate"], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out}");
    assert!(err.starts_with("× unrecognized subcommand"), "{err}");
    assert!(err.contains("\n    heimr --help"), "{err}");
    let (code, _, err) = heimr(&["set"], &[]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("× heimr set is missing <DOMAIN> <KEY> <VALUE>"),
        "{err}"
    );
    assert!(err.contains("\n    heimr set --help"), "{err}");
}

fn suggested(args: &[&str]) -> (String, Vec<String>) {
    let (code, _, err) = heimr(args, &[]);
    assert_eq!(code, 2, "{args:?}: {err}");
    let commands = err.lines().filter_map(|l| l.strip_prefix("    "));
    let commands = commands.map(String::from).collect();
    (err.lines().next().unwrap_or_default().to_string(), commands)
}

#[test]
fn a_mistyped_command_is_suggested_with_the_options_in_front_of_it() {
    for (args, wanted) in [
        (
            &["--project", "work", "synk"][..],
            "heimr --project work sync",
        ),
        (&["synk", "--project=work"], "heimr --project work sync"),
        (
            &[
                "--repo",
                "/a b",
                "--machine",
                "Here",
                "--state=/s",
                "statsu",
            ],
            "heimr --repo '/a b' --machine Here --state /s status",
        ),
        (&["statsu", "--", "--repo", "/r"], "heimr status"),
        (&["synk"], "heimr sync"),
    ] {
        let (_, commands) = suggested(args);
        assert_eq!(commands[0], wanted, "{args:?}");
    }
    let (_, commands) = suggested(&["--machine", "Here", "set"]);
    assert_eq!(commands, ["heimr --machine Here set --help"]);
}

#[test]
fn an_option_in_front_of_its_command_is_sent_behind_it() {
    for (args, what, wanted) in [
        (
            &["--yes", "apply"][..],
            "× --yes has to follow apply",
            "heimr apply --yes",
        ),
        (
            &["-y", "prune", "jq"],
            "× -y has to follow prune",
            "heimr prune -y jq",
        ),
        (
            &["--all", "-q", "status", "dock"],
            "× --all has to follow status",
            "heimr -q status --all dock",
        ),
        (
            &["--to", "here", "capture", "--yes"],
            "× --to has to follow capture",
            "heimr capture --to here --yes",
        ),
        (
            &["--machine", "Here", "fleet", "--ssh", "apply", "--yes"],
            "× --ssh has to follow fleet apply",
            "heimr --machine Here fleet apply --ssh --yes",
        ),
    ] {
        let (first, commands) = suggested(args);
        assert_eq!(first, what, "{args:?}");
        assert_eq!(commands, [wanted], "{args:?}");
    }
    for (args, what) in [
        (&["--bogus", "status"][..], "× heimr has no option --bogus"),
        (&["-z", "status"], "× heimr has no option -z"),
        (
            &["fleet", "--bogus", "status"],
            "× heimr fleet has no option --bogus",
        ),
        (
            &["status", "--bogus"],
            "× heimr status has no option --bogus",
        ),
        (&["--yes", "status"], "× heimr has no option --yes"),
    ] {
        assert_eq!(suggested(args).0, what, "{args:?}");
    }
}

#[test]
fn color_is_chosen_by_flag_then_no_color_then_terminal() {
    let (_, out, _) = heimr(
        &["apply", "--help", "--color", "always"],
        &[("COLORTERM", "truecolor")],
    );
    assert!(out.contains("\x1b[2mUSAGE"), "{out}");
    assert!(
        !out.contains("\x1b[38;"),
        "only the 16 base colors, whatever the terminal offers: {out}"
    );
    let (_, out, _) = heimr(&["apply", "--help", "--color=always"], &[]);
    assert!(out.contains("\x1b[2mUSAGE"), "{out}");
    let (_, out, _) = heimr(
        &["apply", "--help", "--color", "always", "--no-color"],
        &[("COLORTERM", "truecolor")],
    );
    assert!(!out.contains('\x1b'), "{out}");
    let (_, out, _) = heimr(&["apply", "--help"], &[("NO_COLOR", "1")]);
    assert!(!out.contains('\x1b'), "{out}");
    let (_, _, err) = heimr(&["frobnicate", "--color", "always"], &[]);
    assert!(
        err.starts_with("\x1b[1;31m× unrecognized subcommand"),
        "the first line of an error is red and bold: {err:?}"
    );
    assert!(err.contains("\n    heimr --help\n"), "{err:?}");
    let (_, _, err) = heimr(&["frobnicate", "--color", "always"], &[("LANG", "C")]);
    assert!(err.contains("[x]"), "ASCII without UTF-8: {err}");
}

fn section(page: &str, title: &str) -> Vec<String> {
    page.lines()
        .skip_while(|l| *l != title)
        .skip(1)
        .take_while(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn subcommands(page: &str) -> Vec<String> {
    section(page, "COMMANDS")
        .iter()
        .filter_map(|l| l.strip_prefix("  "))
        .filter(|l| !l.starts_with(' '))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

#[test]
fn every_help_page_has_at_least_two_examples() {
    let (_, root, _) = heimr(&["--help"], &[]);
    let mut paths: Vec<Vec<String>> = subcommands(&root).into_iter().map(|c| vec![c]).collect();
    assert!(paths.len() > 20, "{root}");
    let mut i = 0;
    while i < paths.len() {
        let mut args: Vec<&str> = paths[i].iter().map(String::as_str).collect();
        args.push("--help");
        let (code, page, err) = heimr(&args, &[]);
        assert_eq!(code, 0, "{args:?}: {err}");
        assert!(
            section(&page, "EXAMPLES").len() >= 2,
            "{args:?} needs two examples:\n{page}"
        );
        assert!(
            page.lines().all(|l| l.chars().count() <= ui::WIDTH),
            "{args:?}:\n{page}"
        );
        for sub in subcommands(&page) {
            let mut deeper = paths[i].clone();
            deeper.push(sub);
            paths.push(deeper);
        }
        i += 1;
    }
}

#[test]
fn verbose_names_each_command_and_a_missing_entry_exits_4() {
    let dir = std::env::temp_dir().join(format!("heimr-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.uitest\"]\nk = 1\n",
    )
    .unwrap();
    let repo = dir.to_string_lossy().into_owned();
    let state = dir.join("state.json").to_string_lossy().into_owned();
    let base = ["--repo", &repo, "--state", &state, "--machine", "T"];
    let with = |more: &[&'static str]| -> Vec<String> {
        base.iter().chain(more).map(|a| a.to_string()).collect()
    };
    let run = |more: &[&'static str]| {
        let args = with(more);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        heimr(&refs, &[])
    };
    let (code, _, err) = run(&["status", "-v"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        err.lines()
            .any(|l| l.contains(" INFO  defaults export dev.heimr.uitest")),
        "{err}"
    );
    let (_, _, quiet) = run(&["status"]);
    assert!(!quiet.contains("defaults export"), "{quiet}");
    let (code, _, err) = run(&["unset", "dev.heimr.uitest", "nokey"]);
    assert_eq!(code, 4, "{err}");
    let (code, _, err) = run(&["files", "remove", "~/.nothing-here"]);
    assert_eq!(code, 4, "{err}");
    assert!(err.starts_with("× "), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn line_breaks_survive_and_control_characters_do_not() {
    assert_eq!(ui::sanitize("a\nb\tc\x07"), "a\nb c?");
    assert_eq!(ui::wrap("first\nsecond", 80), vec!["first", "second"]);
}

#[test]
fn an_error_is_not_cut_inside_parentheses() {
    let f = Failure::from_message(
        "no [machine.Nope] section in heimr.toml (known: A, B); check --machine or HEIMR_MACHINE",
    );
    assert_eq!(
        f.what,
        "no [machine.Nope] section in heimr.toml (known: A, B)"
    );
    assert_eq!(f.why, vec!["check --machine or HEIMR_MACHINE"]);
    let g = Failure::from_message(
        "git fetch failed (fatal: unable to access 'x': Could not resolve host)",
    );
    assert_eq!(
        g.what,
        "git fetch failed (fatal: unable to access 'x': Could not resolve host)"
    );
}

#[test]
fn a_remote_error_keeps_its_reason() {
    let stderr = "FAIL  no [machine.Remote] section in heimr.toml (known: Other)\n  check --machine or HEIMR_MACHINE, or add the section first\n\n    heimr --help\n";
    assert_eq!(
        heimr::fleet::remote_error(stderr),
        "no [machine.Remote] section in heimr.toml (known: Other); check --machine or HEIMR_MACHINE, or add the section first"
    );
    assert_eq!(
        heimr::fleet::remote_error("ssh: connect to host b port 22: timed out\n"),
        "ssh: connect to host b port 22: timed out"
    );
}

#[test]
fn help_finds_the_page_behind_global_options_and_help_words() {
    let first = |args: &[&str]| {
        let (code, out, err) = heimr(args, &[]);
        assert_eq!(code, 0, "{args:?}: {err}");
        out.lines().next().unwrap_or_default().to_string()
    };
    let status = first(&["status", "--help"]);
    assert!(
        status.starts_with("Repo, Mac and last-synced value"),
        "{status}"
    );
    assert_eq!(first(&["--repo", "/nowhere", "status", "--help"]), status);
    assert_eq!(first(&["--no-color", "help", "status"]), status);
    assert_eq!(first(&["help", "status"]), status);
    let add = first(&["dock", "add", "--help"]);
    assert_eq!(first(&["dock", "help", "add"]), add);
    assert_eq!(first(&["--machine", "Mini", "dock", "add", "--help"]), add);
    let (_, page, _) = heimr(&["status", "--help"], &[]);
    assert!(page.contains("--json"), "{page}");
    assert!(page.contains("--repo <DIR>"), "{page}");
}

#[test]
fn quiet_keeps_failures_and_short_flags_combine() {
    let dir = std::env::temp_dir().join(format!("heimr-quiet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.T]\nbogus = 1\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.quiet\"]\nk = 1\n",
    )
    .unwrap();
    let repo = dir.to_string_lossy().into_owned();
    let state = dir.join("state.json").to_string_lossy().into_owned();
    let run = |more: &[&str]| {
        let mut args = vec!["--repo", &repo, "--state", &state, "--machine", "T"];
        args.extend_from_slice(more);
        heimr(&args, &[])
    };
    let (code, out, _) = run(&["check", "-q"]);
    assert_eq!(code, 1);
    assert!(out.contains("× machine.T.bogus"), "{out}");
    assert!(out.contains("× 1 problem."), "{out}");
    let (_, out, _) = run(&["status", "-aq"]);
    assert!(out.is_empty(), "-a and -q together: {out}");
    let (code, _, err) = run(&["record", "--domain", "dev.heimr.quiet"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains(&format!(
            "heimr --repo {repo} --machine T --state {state} record --domain dev.heimr.quiet --wait 30"
        )),
        "the suggestion keeps the options it ran with: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_argument_that_is_not_utf8_does_not_crash() {
    use std::os::unix::ffi::OsStrExt;
    let odd = std::ffi::OsStr::from_bytes(b"\xff\xfe");
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
        .arg("status")
        .arg(odd)
        .env("HEIMR_REPO", "/nonexistent-heimr-repo")
        .output()
        .unwrap();
    assert_ne!(o.status.code(), Some(101), "{o:?}");
    assert!(
        !String::from_utf8_lossy(&o.stderr).contains("panicked"),
        "{o:?}"
    );
}

#[test]
fn a_command_that_names_its_own_repository_keeps_it() {
    ui::set_prefix("heimr --repo /r --machine M".into());
    assert_eq!(
        ui::with_prefix("heimr status"),
        "heimr --repo /r --machine M status"
    );
    assert_eq!(ui::with_prefix("heimr"), "heimr --repo /r --machine M");
    let hook = "heimr --repo \"$(git rev-parse --show-toplevel)\" check --staged";
    assert_eq!(ui::with_prefix(hook), hook);
    assert_eq!(
        ui::with_prefix("heimr --machine Other status"),
        "heimr --repo /r --machine Other status"
    );
    assert_eq!(ui::with_prefix("git diff"), "git diff");
    assert_eq!(ui::with_prefix("heimrx status"), "heimrx status");
    let once = ui::local("run `heimr sync` or `git pull`");
    assert_eq!(once, "run `heimr --repo /r --machine M sync` or `git pull`");
    assert_eq!(ui::local(&once), once);
}

#[test]
fn a_refusal_names_quiet_when_quiet_is_the_reason() {
    let dir = std::env::temp_dir().join(format!("heimr-why-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[machine.T]\n\n[manage]\npackages = false\n",
    )
    .unwrap();
    let repo = dir.to_string_lossy().into_owned();
    let state = dir.join("s.json").to_string_lossy().into_owned();
    let base = [
        "--repo",
        repo.as_str(),
        "--state",
        state.as_str(),
        "--machine",
        "T",
    ];
    let run = |more: &[&str]| {
        let args: Vec<&str> = base.iter().chain(more).copied().collect();
        heimr(&args, &[])
    };
    let (code, _, err) = run(&["record", "--domain", "dev.x", "-q"]);
    assert_eq!(code, 2);
    assert!(err.contains("--quiet asks nothing"), "{err}");
    let (_, _, err) = run(&["record", "--domain", "dev.x", "--to", "here", "--no-prompt"]);
    assert!(err.contains("there is no terminal to ask"), "{err}");
    assert!(err.contains("--to here --no-prompt --wait 30"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn items(n: usize) -> Vec<ui::PickItem> {
    (0..n)
        .map(|i| ui::PickItem {
            label: format!("packages  cask app{i}"),
            detail: if i == 1 {
                "installed by hand".into()
            } else {
                "installed".into()
            },
        })
        .collect()
}

#[test]
fn the_picker_moves_toggles_and_confirms() {
    use ui::{Key, Picker, Step};
    let mut p = Picker::new(&items(3));
    assert_eq!(p.count(), 3, "everything starts chosen");
    assert_eq!(p.press(Key::Up), Step::Continue);
    assert_eq!(p.cursor, 0);
    p.press(Key::Down);
    p.press(Key::Down);
    p.press(Key::Down);
    assert_eq!(p.cursor, 2, "the cursor stops at the last entry");
    p.press(Key::Space);
    assert_eq!(p.chosen, vec![true, true, false]);
    p.press(Key::All);
    assert_eq!(p.chosen, vec![true, true, true], "all on when one was off");
    p.press(Key::All);
    assert_eq!(
        p.chosen,
        vec![false, false, false],
        "all off when all were on"
    );
    p.press(Key::Char('x'));
    assert!(
        p.filter.is_empty(),
        "fewer than nine entries: typing does not filter"
    );
    assert_eq!(p.press(Key::Enter), Step::Done);
    assert_eq!(p.press(Key::Esc), Step::Cancel);
    assert_eq!(p.press(Key::Interrupt), Step::Interrupt);
}

#[test]
fn from_nine_entries_typing_filters_and_all_means_the_shown_ones() {
    use ui::{Key, Picker};
    let mut p = Picker::new(&items(12));
    assert!(p.filtering());
    for c in "app1".chars() {
        p.press(Key::Char(c));
    }
    assert_eq!(p.visible(), vec![1, 10, 11]);
    p.press(Key::All);
    assert_eq!(
        p.chosen.iter().filter(|c| **c).count(),
        9,
        "only the three shown ones went off"
    );
    assert_eq!(
        p.count(),
        9,
        "Return takes every chosen entry, shown or not"
    );
    p.press(Key::Backspace);
    assert_eq!(p.filter, "app");
    for _ in 0..3 {
        p.press(Key::Backspace);
    }
    for c in "by hand".chars() {
        p.press(Key::Char(c));
    }
    assert_eq!(p.visible(), vec![1], "the detail is searched too");
}

#[test]
fn a_list_for_one_choice_takes_the_active_line() {
    use ui::{Key, Picker, Step};
    let list = items(3);
    let mut p = Picker::one_of(&list);
    assert_eq!(p.pointed(), Some(0));
    p.press(Key::Down);
    assert_eq!(p.press(Key::Space), Step::Continue);
    assert_eq!(p.press(Key::All), Step::Continue);
    assert_eq!(p.count(), 0, "nothing receives chosen on the side");
    assert_eq!(p.pointed(), Some(1));
    assert_eq!(p.press(Key::Enter), Step::Done);
    assert_eq!(p.press(Key::Esc), Step::Cancel);
    assert_eq!(p.press(Key::Interrupt), Step::Interrupt);
}

#[test]
fn a_filter_narrows_a_list_for_one_choice_and_return_takes_the_hit_at_once() {
    use ui::{Key, Picker, Step};
    let list = items(12);
    let mut p = Picker::one_of(&list);
    for c in "app11".chars() {
        p.press(Key::Char(c));
    }
    assert_eq!(p.pointed(), Some(11));
    assert_eq!(p.press(Key::Enter), Step::Done, "no second Return");
    let mut spaced = Picker::one_of(&list);
    for key in [
        Key::Char('c'),
        Key::Char('a'),
        Key::Char('s'),
        Key::Char('k'),
        Key::Space,
        Key::Char('a'),
        Key::Char('p'),
        Key::Char('p'),
        Key::Char('3'),
    ] {
        spaced.press(key);
    }
    assert_eq!(spaced.filter, "cask app3");
    assert_eq!(spaced.pointed(), Some(3));
    let mut none = Picker::one_of(&list);
    for c in "nothing".chars() {
        none.press(Key::Char(c));
    }
    assert_eq!(none.pointed(), None);
    assert_eq!(none.press(Key::Enter), Step::Continue);
}

#[test]
fn a_list_for_one_choice_has_no_marks_and_no_count() {
    use ui::{Key, Picker};
    let list = items(3);
    let mut p = Picker::one_of(&list);
    p.press(Key::Down);
    let plain = stream(Level::None, true);
    let lines = p.lines("Which key?", &list, &plain, (100, 30));
    assert_eq!(lines[0], "~ Which key?");
    assert_eq!(lines[1], "  packages  cask app0  installed");
    assert_eq!(lines[2], "> packages  cask app1  installed by hand");
    assert!(
        lines.last().unwrap().contains("return choose")
            || lines.last().unwrap().contains("↵ choose"),
        "{lines:?}"
    );
    assert!(!lines.last().unwrap().contains("on/off"), "{lines:?}");
}

#[test]
fn picker_lines_mark_the_active_line_and_each_choice() {
    use ui::{Key, Picker};
    let list = items(3);
    let mut p = Picker::new(&list);
    p.press(Key::Down);
    p.press(Key::Space);
    let plain = stream(Level::None, true);
    let lines = p.lines("Capture which?", &list, &plain, (100, 30));
    assert_eq!(lines[0], "~ Capture which? 2 of 3");
    assert_eq!(lines[1], "  on   packages  cask app0  installed");
    assert_eq!(lines[2], "> off  packages  cask app1  installed by hand");
    assert!(
        lines.last().unwrap().contains("return confirm")
            || lines.last().unwrap().contains("↵ confirm")
    );
    let color = stream(Level::Basic, true);
    let lines = p.lines("Capture which?", &list, &color, (100, 30));
    assert!(
        lines[2].starts_with("\x1b[1m>\x1b[0m \x1b[2moff\x1b[0m  "),
        "{:?}",
        lines[2]
    );
    assert!(
        lines[2].contains("\x1b[1mpackages  cask app1\x1b[0m"),
        "the active line is bold"
    );
    let narrow = p.lines("Capture which?", &list, &plain, (30, 30));
    assert!(
        narrow.iter().all(|l| ui::visible_width(l) < 30),
        "{narrow:?}"
    );
    let many = items(40);
    let mut q = Picker::new(&many);
    let short = q.lines("Capture which?", &many, &plain, (100, 12));
    assert!(short.len() <= 12, "{}", short.len());
    assert!(short.iter().any(|l| l.contains("more")), "{short:?}");
}

#[test]
fn keys_decode_from_terminal_bytes() {
    use ui::{decode, Key};
    assert_eq!(decode(&[0x1b]), Key::Esc);
    assert_eq!(decode(b"\x1b[A"), Key::Up);
    assert_eq!(decode(b"\x1bOB"), Key::Down);
    assert_eq!(decode(b"\x1b[5~"), Key::Other);
    assert_eq!(decode(&[0x01]), Key::All);
    assert_eq!(decode(b" "), Key::Space);
    assert_eq!(decode(b"\r"), Key::Enter);
    assert_eq!(decode(&[0x7f]), Key::Backspace);
    assert_eq!(decode(&[0x03]), Key::Interrupt);
    assert_eq!(decode("ä".as_bytes()), Key::Char('ä'));
}

#[test]
fn enter_never_takes_less_than_is_chosen() {
    use ui::{Key, Picker, Step};
    let list = items(12);
    let mut p = Picker::new(&list);
    for c in "app1".chars() {
        p.press(Key::Char(c));
    }
    p.press(Key::Space);
    assert_eq!(p.hidden(), 9, "the filter hides nine chosen entries");
    assert_eq!(
        p.press(Key::Enter),
        Step::Continue,
        "the first Return clears the filter and shows what would be taken"
    );
    assert!(p.filter.is_empty());
    assert_eq!(p.count(), 11);
    assert_eq!(
        p.press(Key::Enter),
        Step::Continue,
        "a second Return right away is a double press and does not count"
    );
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert_eq!(
        p.press(Key::Enter),
        Step::Done,
        "a deliberate second one takes it"
    );
    let mut q = Picker::new(&list);
    q.press(Key::All);
    for c in "app1".chars() {
        q.press(Key::Char(c));
    }
    q.press(Key::Space);
    assert_eq!(
        q.press(Key::Enter),
        Step::Done,
        "nothing chosen is hidden, so one Return is enough"
    );
    let taken: Vec<usize> = q
        .result()
        .iter()
        .enumerate()
        .filter(|(_, c)| **c)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(taken, vec![1]);
}

#[test]
fn wide_characters_count_two_columns() {
    assert_eq!(ui::visible_width("中文"), 4);
    assert_eq!(ui::visible_width("e\u{301}"), 1);
    assert_eq!(ui::visible_width("✓ → · •"), 7);
    let short = ui::shorten("中文中文中文", 7, true);
    assert!(ui::visible_width(&short) <= 7, "{short}");
    let s = stream(Level::None, true);
    let list = vec![ui::PickItem {
        label: "中文中文中文中文中文中文中文中文".into(),
        detail: "说明说明说明说明".into(),
    }];
    let mut p = ui::Picker::new(&list);
    let lines = p.lines("Capture which?", &list, &s, (40, 20));
    assert!(lines.iter().all(|l| ui::visible_width(l) < 40), "{lines:?}");
}

#[test]
fn every_style_heimr_writes_passes_the_filter_unchanged() {
    for level in [Level::None, Level::Basic] {
        let s = stream(level, true);
        for role in [Role::Repo, Role::Mac, Role::Ok, Role::Error, Role::Muted] {
            let painted = s.paint(role, "x");
            assert_eq!(ui::sanitize(&painted), painted, "{level:?} {role:?}");
        }
        for text in [s.bold("x"), s.dim("x")] {
            assert_eq!(ui::sanitize(&text), text);
        }
    }
    assert_eq!(
        ui::sanitize("\x1b[38;2;0;0;0mhidden"),
        "?[38;2;0;0;0mhidden"
    );
    let long = "\x1b[".repeat(200_000);
    let started = std::time::Instant::now();
    let _ = ui::sanitize(&long);
    assert!(
        started.elapsed().as_secs() < 2,
        "sanitize should run in linear time on a long run of unfinished escape sequences"
    );
}

#[test]
fn foreign_escape_sequences_are_neutralized_and_own_colors_pass() {
    assert_eq!(ui::sanitize("\x1b[2mdim\x1b[0m"), "\x1b[2mdim\x1b[0m");
    assert_eq!(ui::sanitize("\x1b[34ma\x1b[0m"), "\x1b[34ma\x1b[0m");
    assert_eq!(
        ui::sanitize("\x1b[38;2;184;67;30ma\x1b[0m"),
        "?[38;2;184;67;30ma\x1b[0m"
    );
    assert_eq!(ui::sanitize("a\x1b]0;title\x07b"), "a?]0;title?b");
    assert_eq!(ui::sanitize("\x1b[8mhidden"), "?[8mhidden");
    assert_eq!(ui::sanitize("\x1b[2J\x1b[H"), "?[2J?[H");
    assert_eq!(ui::sanitize("x\u{9b}31my"), "x?31my");
    assert_eq!(ui::sanitize("abc\u{202E}def"), "abc?def");
    assert_eq!(ui::sanitize("tab\there\nnext"), "tab here\nnext");
    for (text, shown) in [
        (
            "from https://me:s3cret@git.example/x.git",
            "from https://***@git.example/x.git",
        ),
        ("ssh://me:s3cret@host/x.git", "ssh://***@host/x.git"),
        ("ssh://git@host/x.git", "ssh://git@host/x.git"),
        ("git+ssh://git@host/x.git", "git+ssh://git@host/x.git"),
    ] {
        assert_eq!(ui::sanitize(text), shown);
    }
    let s = stream(Level::None, true);
    let mut t = Table::new(&["entry"]);
    t.row(vec!["dev.evil\x1b]52;c;aGk=\x07".into()]);
    assert!(!t.render(&s)[1].contains('\x1b'), "{:?}", t.render(&s));
}

#[test]
fn an_argument_called_version_keeps_its_own_help() {
    let (code, page, _) = heimr(&["cask", "pin", "--help"], &[]);
    assert_eq!(code, 0);
    let args = section(&page, "ARGUMENTS");
    assert!(
        args.iter()
            .all(|l| !l.contains("VERSION") || !l.contains("Show the version number")),
        "{page}"
    );
}

#[test]
fn the_terminal_title_carries_no_control_characters() {
    assert_eq!(
        ui::title_sequence("heimr upgrade"),
        "\u{1b}]0;heimr upgrade\u{7}"
    );
    let title = ui::title_sequence("heimr: Evil\u{7}\u{1b}]0;owned\nApp");
    assert_eq!(title.matches('\u{1b}').count(), 1, "{title:?}");
    assert_eq!(title.matches('\u{7}').count(), 1, "{title:?}");
    assert!(title.starts_with("\u{1b}]0;heimr: Evil"), "{title:?}");
    assert!(title.ends_with("App\u{7}"), "{title:?}");
}

#[test]
fn a_progress_line_fits_its_terminal_whatever_stdout_is() {
    let e = Stream {
        level: Level::None,
        utf8: true,
        tty: true,
    };
    let long = "a long name ".repeat(12);
    for total in [0, 12] {
        let line = ui::progress_line(&e, &long, (3, total), &long, 60);
        assert!(ui::visible_width(&line) <= 60, "{total}: {line}");
        assert!(line.contains('…'), "{total}: {line}");
    }
    for total in [0, 12] {
        let line = ui::progress_line(&e, "short", (3, total), &long, 60);
        assert!(ui::visible_width(&line) <= 60, "{total}: {line}");
        assert!(line.contains("· a long name"), "{total}: {line}");
    }
    let line = ui::progress_line(&e, "short", (3, 12), "detail", 60);
    assert!(line.contains("short") && line.contains("3/12"), "{line}");
    assert!(line.contains("· detail"), "{line}");
}

#[test]
fn small_usage_cases_end_the_way_the_rest_does() {
    let (code, _, err) = heimr(&["unset", "a", "-x"], &[]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("a value that starts with - has to follow --"),
        "{err}"
    );
    let (code, _, err) = heimr(
        &[
            "dock",
            "add",
            "/Applications/Safari.app",
            "--after",
            "A",
            "--before",
            "B",
        ],
        &[],
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("cannot be used with"), "{err}");
    let (code, page, _) = heimr(&["status", "--help"], &[]);
    assert_eq!(code, 0);
    let words = page.split_whitespace().collect::<Vec<_>>().join(" ");
    let json =
        "Machine-readable output, for status, plan, login-items, services list, default-app list, machine list, profile list, fleet status, fleet plan and fleet doctor";
    assert!(words.contains(json), "{page}");
    assert!(page.contains("Only warnings and errors"), "{page}");
}

#[test]
fn a_hint_names_the_command_in_quotes_inside_parentheses() {
    assert_eq!(
        ui::hint_text("heimr apply", "takes the repo's side"),
        "(\"heimr apply\" takes the repo's side)"
    );
    assert_eq!(ui::hint_text("heimr check", ""), "(run \"heimr check\")");
}

#[test]
fn hints_go_to_stderr_at_most_two_and_advice_switches_them_off() {
    let dir = std::env::temp_dir().join(format!("heimr-advice-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config = "[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.advice\"]\nk = 1\n";
    std::fs::write(dir.join("heimr.toml"), config).unwrap();
    let repo = dir.to_string_lossy().into_owned();
    let state = dir.join("state.json").to_string_lossy().into_owned();
    let run = |more: &[&str]| {
        let mut args = vec!["--repo", &repo, "--state", &state, "--machine", "T"];
        args.extend_from_slice(more);
        heimr(&args, &[])
    };
    let (_, out, err) = run(&["status"]);
    let hinted = |text: &str| text.lines().filter(|l| l.starts_with("  (\"heimr")).count();
    assert_eq!(hinted(&out), 0, "{out}");
    assert!((1..=ui::MOST_HINTS).contains(&hinted(&err)), "{err}");
    assert!(!out.contains('\x1b') && !err.contains('\x1b'), "{out}{err}");
    std::fs::write(
        dir.join("heimr.toml"),
        format!("[settings]\nadvice = false\n\n{config}"),
    )
    .unwrap();
    let (_, out, err) = run(&["status"]);
    assert_eq!(hinted(&out) + hinted(&err), 0, "{out}{err}");
    let (code, out, _) = run(&["check"]);
    assert_eq!(code, 0, "advice is a known key: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_prompt_reads_yes_the_same_way() {
    for yes in ["y", "Y", "yes", "YES", "Yes", "j", "J", "ja", "Ja"] {
        assert!(ui::is_yes(yes), "{yes:?}");
    }
    for other in [
        "",
        "n",
        "no",
        "nein",
        "p",
        "pick",
        "yess",
        " y",
        "yes please",
    ] {
        assert!(!ui::is_yes(other), "{other:?}");
    }
}

fn without_links(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("\x1b]8;;") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 5..];
        let end = after.find("\x1b\\").map_or(after.len(), |e| e + 2);
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn a_linked_name_is_a_terminal_link_only_in_a_colored_terminal() {
    let url = "https://formulae.brew.sh/formula/jq";
    let mut t = Table::new(&["source", "name", "note"]).link(1);
    t.linked_row(
        vec!["Homebrew tool".into(), "jq".into(), "x".into()],
        Some(url.into()),
    );
    t.row(vec!["Apple App Store".into(), "Other".into(), "y".into()]);
    let colored = t.render(&stream(Level::Basic, true));
    let link = format!("\x1b]8;;{url}\x1b\\jq\x1b]8;;\x1b\\");
    assert!(colored[1].contains(&link), "{colored:?}");
    assert!(!colored[2].contains("\x1b]8"), "{colored:?}");
    let plain = t.render(&stream(Level::None, true));
    assert!(plain.iter().all(|l| !l.contains("\x1b]8")), "{plain:?}");
    assert_eq!(without_links(&colored[1]), plain[1]);
    let piped = Stream {
        tty: false,
        ..stream(Level::Basic, true)
    };
    assert!(t.render(&piped).iter().all(|l| !l.contains("\x1b]8")));
}

#[test]
fn a_link_that_is_not_plain_https_is_dropped() {
    let s = stream(Level::Basic, true);
    for url in [
        "http://example.com/x",
        "https://example.com/\x1b]8;;evil",
        "https://a b",
    ] {
        let mut t = Table::new(&["name"]).link(0);
        t.linked_row(vec!["thing".into()], Some(url.into()));
        let lines = t.render(&s);
        assert!(
            lines.iter().all(|l| !l.contains("\x1b]8")),
            "{url:?}: {lines:?}"
        );
    }
}

#[test]
fn a_table_shortens_its_fitted_columns_one_after_the_other() {
    let s = stream(Level::None, true);
    let table = |first: usize, second: usize| {
        let mut t = Table::new(&["key", "first", "second"])
            .fit_from(2, 20)
            .fit_from(1, 10);
        t.row(vec!["key".into(), "a".repeat(first), "b".repeat(second)]);
        t.render(&s)[1].clone()
    };
    let only_second = table(50, 60);
    assert!(only_second.contains(&"a".repeat(50)), "{only_second}");
    assert_eq!(only_second.chars().count(), 100, "{only_second}");
    let both = table(90, 60);
    assert!(!both.contains(&"a".repeat(90)), "{both}");
    assert_eq!(both.matches('b').count(), 19, "{both}");
    assert_eq!(both.chars().count(), 100, "{both}");
}

#[test]
fn a_table_says_when_it_shortened_its_fitted_column() {
    let s = stream(Level::None, true);
    let mut long = Table::new(&["key", "value"]).fit(1);
    long.row(vec!["k".into(), "x".repeat(150)]);
    assert!(long.shortens(&s));
    assert!(!long.clone().wide(true).shortens(&s));
    assert!(!long.shortens(&Stream { tty: false, ..s }));
    let mut short = Table::new(&["key", "value"]).fit(1);
    short.row(vec!["k".into(), "fits".into()]);
    assert!(!short.shortens(&s));
}

#[test]
fn a_lone_backtick_does_not_stop_the_wrapping() {
    let text = "Error: cannot read `config, so the next words are just ordinary words that need to wrap like any other text";
    let lines = ui::wrap(text, 24);
    assert!(lines.len() > 3, "{lines:?}");
    assert!(lines.iter().all(|l| l.chars().count() <= 24), "{lines:?}");
    let code = ui::wrap(
        "run `heimr apply --all` and then the rest of this sentence",
        24,
    );
    assert!(
        code.iter().any(|l| l.contains("`heimr apply --all`")),
        "{code:?}"
    );
}
