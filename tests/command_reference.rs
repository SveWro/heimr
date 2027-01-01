use std::process::Command;

const PAGE: &str = "docs/commands.md";
const HEADER: &str = "# Commands

This page lists every command and flag, as shown by the help pages of heimr.
Examples of the common ones are given in [Everyday use](everyday.md).

";
const SHARED_FROM: &str = "  --repo <DIR>";

fn help(path: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_heimr"))
        .args(path)
        .arg("--help")
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "heimr {} --help failed",
        path.join(" ")
    );
    String::from_utf8(out.stdout).unwrap()
}

fn section<'a>(help: &'a str, name: &str) -> Vec<&'a str> {
    help.lines()
        .skip_while(|line| *line != name)
        .skip(1)
        .take_while(|line| !line.is_empty())
        .collect()
}

fn subcommands(help: &str) -> Vec<&str> {
    section(help, "COMMANDS")
        .into_iter()
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .filter_map(|line| line.split_whitespace().next())
        .collect()
}

fn shared_options(top: &str) -> String {
    let lines: Vec<&str> = section(top, "OPTIONS")
        .into_iter()
        .skip_while(|line| !line.starts_with(SHARED_FROM))
        .collect();
    assert!(!lines.is_empty(), "heimr --help lists no {SHARED_FROM}");
    lines.join("\n")
}

fn without_shared_options(help: &str) -> String {
    let mut kept = Vec::new();
    let mut shared = false;
    for line in help.lines() {
        shared = (shared || line.starts_with(SHARED_FROM)) && !line.is_empty();
        if !shared {
            kept.push(line);
        }
    }
    kept.join("\n").trim().to_string()
}

fn describe(path: &[&str], page: &mut String) {
    let help = help(path);
    let level = "#".repeat(path.len() + 1);
    page.push_str(&format!(
        "{level} heimr {}\n\n```text\n{}\n```\n\n",
        path.join(" "),
        without_shared_options(&help)
    ));
    for name in subcommands(&help) {
        describe(&[path, &[name]].concat(), page);
    }
}

fn reference() -> String {
    let top = help(&[]);
    let mut page = format!(
        "{HEADER}Every command accepts these options. The exceptions for `--project` and `--json`\nare stated in their descriptions:\n\n```text\n{}\n```\n\n",
        shared_options(&top)
    );
    for name in subcommands(&top) {
        describe(&[name], &mut page);
    }
    page.trim_end().to_string() + "\n"
}

#[test]
fn the_command_reference_matches_the_help_pages() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(PAGE);
    let wanted = reference();
    if std::env::var_os("HEIMR_WRITE_COMMANDS").is_some() {
        std::fs::write(&path, &wanted).unwrap();
    }
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        current == wanted,
        "{PAGE} is out of date; HEIMR_WRITE_COMMANDS=1 cargo test --test command_reference writes it again"
    );
}

fn pages() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let docs = std::fs::read_dir(root.join("docs")).unwrap();
    docs.map(|e| e.unwrap().path())
        .chain([root.join("README.md")])
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .map(|p| (p.display().to_string(), std::fs::read_to_string(p).unwrap()))
        .collect()
}

fn commands_shown(page: &str) -> Vec<&str> {
    let mut block = None;
    let mut found = Vec::new();
    let mut examples = false;
    for line in page.lines() {
        examples = line == "EXAMPLES" || (examples && line.starts_with("  "));
        match (line.strip_prefix("```"), block) {
            (Some(kind), None) => block = Some(kind),
            (Some(_), Some(_)) => block = None,
            (None, Some("bash")) => found.push(line),
            (None, Some("console")) => found.extend(line.strip_prefix("$ ")),
            _ => found.extend(line.strip_prefix("  ").filter(|_| examples)),
        }
    }
    found
}

fn outside_quotes(line: &str) -> String {
    let mut open = None;
    let mut bare = String::new();
    for c in line.chars() {
        match open {
            Some(quote) if quote == c => open = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"') => open = Some(c),
            None => bare.push(c),
        }
    }
    bare
}

#[test]
fn every_command_in_the_docs_can_be_pasted_into_zsh() {
    let mut seen = 0;
    for (page, text) in pages() {
        for line in commands_shown(&text) {
            let bare = outside_quotes(line);
            let comment = bare.starts_with('#') || bare.contains(" #");
            assert!(
                !comment,
                "zsh takes the comment as arguments: {page}: {line}"
            );
            let pattern = bare.contains(['*', '?', '[']);
            assert!(!pattern, "zsh looks for files that match: {page}: {line}");
            seen += 1;
        }
    }
    assert!(seen > 200, "{seen}");
}
