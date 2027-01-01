use crate::output::shell_quote;
use crate::repo;
use crate::system::System;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub const MARKER: &str = "HEIMR_HOOK=1";
pub const LINE: &str = "heimr check --staged";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookState {
    Missing,
    Ours,
    Foreign,
}

fn with_state(state: Option<&Path>) -> String {
    let quoted = state.map(|path| shell_quote(&path.to_string_lossy()));
    quoted.map_or_else(String::new, |path| format!(" --state {path}"))
}

pub fn script(binary: &str, prefix: &str, state: Option<&Path>) -> String {
    let prefix = prefix.trim_matches('/');
    let repo = if prefix.is_empty() {
        "\"$root\"".to_string()
    } else {
        format!("\"$root\"/{}", shell_quote(prefix))
    };
    format!(
        r#"#!/bin/sh
{MARKER}
heimr=$(command -v heimr 2>/dev/null)
if [ -z "$heimr" ]; then
  heimr={fallback}
fi
if [ ! -x "$heimr" ]; then
  echo "heimr is not installed here; this commit is not checked" >&2
  exit 0
fi
root=$(git rev-parse --show-toplevel) || exit 0
repo={repo}
out=$("$heimr" --repo "$repo"{state} check --staged 2>&1) || {{
  printf '%s\n' "$out" >&2
  echo "heimr check failed. Fix the problems above, or repeat the commit with --no-verify to skip the check." >&2
  exit 1
}}
"#,
        fallback = shell_quote(binary),
        state = with_state(state)
    )
}

fn has_the_state(text: &str, state: Option<&Path>) -> bool {
    text.contains(&format!("\"$repo\"{} check --staged", with_state(state)))
}

fn names_no_state(text: &str, state: Option<&Path>) -> bool {
    let named = ["--state", "HEIMR_STATE"].iter().any(|w| text.contains(w));
    state.is_some() && !named
}

fn new_line(sys: &dyn System, repo: &Path, state: Option<&Path>) -> String {
    format!(
        "without the state file of this Mac; put this line in place of that call: {}",
        own_line(&repo_prefix(sys, repo), state)
    )
}

fn git(sys: &dyn System, repo: &Path, args: &[&str]) -> Option<String> {
    let dir = repo.to_string_lossy().into_owned();
    let mut full = vec!["-C", dir.as_str()];
    full.extend(args);
    sys.run("git", &full)
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn own_line(prefix: &str, state: Option<&Path>) -> String {
    let sub = match prefix.trim_end_matches('/') {
        "" => String::new(),
        sub => format!("/{sub}"),
    };
    let state = with_state(state);
    format!("heimr --repo \"$(git rev-parse --show-toplevel){sub}\"{state} check --staged")
}

pub fn anchor_worktree(sys: &dyn System) {
    let unset = |name: &&str| sys.env_var(name).is_none();
    if ["GIT_DIR", "GIT_WORK_TREE"].iter().all(unset) {
        return;
    }
    let here = Path::new(".");
    let top = git(sys, here, &["rev-parse", "--show-toplevel"]);
    let folder = git(sys, here, &["rev-parse", "--absolute-git-dir"]);
    if let (Some(top), Some(folder)) = (top, folder) {
        sys.set_env("GIT_WORK_TREE", &top);
        sys.set_env("GIT_DIR", &folder);
        if let Some(index) = sys.env_var("GIT_INDEX_FILE") {
            let index = Path::new(&top).join(index);
            sys.set_env("GIT_INDEX_FILE", &index.to_string_lossy());
        }
    }
}

pub fn nothing_to_check(sys: &dyn System, repo: &Path) -> bool {
    let config = repo.join(crate::ctx::CONFIG_FILE);
    if sys.exists(&config) {
        return false;
    }
    sys.run("git", &["ls-files", "--", &config.to_string_lossy()])
        .is_ok_and(|o| o.ok() && o.stdout.is_empty())
}

fn repo_prefix(sys: &dyn System, repo: &Path) -> String {
    git(sys, repo, &["rev-parse", "--show-prefix"]).unwrap_or_default()
}

pub fn path(sys: &dyn System, repo: &Path) -> Result<PathBuf> {
    path_for(sys, repo, None)
}

fn path_for(sys: &dyn System, repo: &Path, state: Option<&Path>) -> Result<PathBuf> {
    if !repo::is_git(sys, repo) {
        bail!("{} is not a Git working copy", repo.display());
    }
    if let Some(shared) = git(sys, repo, &["config", "--get", "core.hooksPath"]) {
        bail!(
            "core.hooksPath is {shared}, a hooks folder other repositories may share; add `{}` to the pre-commit hook there, guarded so it only runs in this repository",
            own_line(&repo_prefix(sys, repo), state)
        );
    }
    let dir = git(sys, repo, &["rev-parse", "--git-path", "hooks"])
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".git/hooks"));
    let dir = if dir.is_absolute() {
        dir
    } else {
        repo.join(dir)
    };
    Ok(dir.join("pre-commit"))
}

type Values = Vec<(String, String)>;

#[derive(Default)]
struct Shell {
    words: Vec<String>,
    word: Option<String>,
    quote: Option<char>,
    closer: Option<char>,
    first: usize,
}

#[derive(Default)]
struct Reader {
    commands: Vec<Vec<String>>,
    outer: Vec<Shell>,
    now: Shell,
}

impl Reader {
    fn push(&mut self, c: char) {
        self.now.word.get_or_insert_with(String::new).push(c);
    }

    fn end_word(&mut self) {
        self.now.words.extend(self.now.word.take());
    }

    fn end_command(&mut self) {
        self.end_word();
        self.commands.push(std::mem::take(&mut self.now.words));
    }

    fn open(&mut self, closer: char) {
        let inner = Shell {
            closer: Some(closer),
            first: self.commands.len(),
            ..Default::default()
        };
        self.outer.push(std::mem::replace(&mut self.now, inner));
    }

    fn close(&mut self) {
        self.end_command();
        let found = self.commands[self.now.first..]
            .iter()
            .any(|words| looks_up_heimr(words));
        self.now = self.outer.pop().unwrap_or_default();
        let printed = if found { "heimr" } else { "$" };
        printed.chars().for_each(|c| self.push(c));
    }
}

fn commands_in(text: &str) -> Vec<Vec<String>> {
    let letters = |text: &str| text.chars().collect::<Vec<_>>().into_iter().peekable();
    let mut chars = letters(&text.replace("\\\n", " "));
    let mut read = Reader::default();
    while let Some(c) = chars.next() {
        match (read.now.quote, c) {
            (Some(q), _) if c == q => read.now.quote = None,
            (Some('\''), _) => read.push(c),
            (_, '\\') => read.push(chars.next().unwrap_or(c)),
            (_, '$') if chars.next_if_eq(&'(').is_some() => read.open(')'),
            (_, '`') if read.now.closer == Some('`') => read.close(),
            (_, '`') => read.open('`'),
            (Some(_), _) => read.push(c),
            (None, ')') if read.now.closer == Some(')') => read.close(),
            (None, '\'' | '"') => {
                read.now.word.get_or_insert_with(String::new);
                read.now.quote = Some(c);
            }
            (None, '#') if read.now.word.is_none() => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            (None, '<') if chars.next_if_eq(&'<').is_some() => {
                read.end_word();
                let rest: String = chars.by_ref().collect();
                let (body, left) = heredoc(&rest).unwrap_or((String::new(), rest));
                read.now.words.push(body);
                chars = letters(&left);
            }
            (None, '<' | '>') => {
                read.end_word();
                chars.next_if(|c| matches!(c, '&' | '|'));
            }
            (None, '&') if chars.next_if_eq(&'>').is_some() => read.end_word(),
            (None, ';' | '&' | '|' | '(' | ')' | '\n') => read.end_command(),
            (None, _) if c.is_whitespace() => read.end_word(),
            (None, _) => read.push(c),
        }
    }
    while !read.outer.is_empty() {
        read.close();
    }
    read.end_command();
    read.commands
}

fn heredoc(rest: &str) -> Option<(String, String)> {
    let indented = rest.starts_with('-');
    let named = rest
        .strip_prefix('-')
        .unwrap_or(rest)
        .trim_start_matches([' ', '\t']);
    let (word, after) = match named.chars().next()? {
        q @ ('\'' | '"') => named[1..].split_once(q)?,
        _ => named.split_at(named.find(|c: char| c.is_whitespace() || ";&|()<>".contains(c))?),
    };
    let word = word.trim_start_matches('\\');
    let (line, below) = after.split_once('\n')?;
    let mut lines = below.split_inclusive('\n');
    let mut body = String::new();
    for text in lines.by_ref() {
        let end = text.trim_end_matches('\n');
        let bare = end.trim_start_matches('\t');
        if !word.is_empty() && word == if indented { bare } else { end } {
            return Some((body, format!("{line}\n{}", lines.collect::<String>())));
        }
        body.push_str(text);
    }
    None
}

pub fn calls_heimr(text: &str) -> bool {
    runs_check(text, &Values::new())
}

fn runs_check(text: &str, known: &Values) -> bool {
    let commands = commands_in(text);
    let mut values = known.clone();
    values.extend(commands.iter().flatten().filter_map(|w| assigned(w)));
    commands.iter().any(|words| checks_staged(words, &values))
}

fn assigned(word: &str) -> Option<(String, String)> {
    let inner = word.strip_prefix("${").and_then(|w| w.strip_suffix('}'));
    let (name, value) = inner.unwrap_or(word).split_once('=')?;
    let name = name.trim_end_matches(':');
    let named = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    named.then(|| (name.to_string(), value.to_string()))
}

fn value_of<'a>(word: &str, values: &'a Values) -> Option<&'a str> {
    let name = word.strip_prefix('$')?;
    let name = name
        .strip_prefix('{')
        .and_then(|n| n.strip_suffix('}'))
        .unwrap_or(name);
    let held = values.iter().rev().filter(|(n, _)| n == name);
    let mut held = held.map(|(_, value)| value.as_str());
    let heimr = held.clone().find(|value| value.contains("heimr"));
    heimr.or_else(|| held.next())
}

fn program(word: &str) -> String {
    let default = word.starts_with("${") && word.ends_with('}');
    let word = word.trim_matches(['$', '{', '}']);
    let name = word.rsplit('/').next().unwrap_or_default();
    let name = match name.rsplit_once(['-', '=']) {
        Some((_, value)) if default => value,
        _ => name,
    };
    name.to_ascii_lowercase()
}

fn looks_up_heimr(words: &[String]) -> bool {
    let finds = match words.first().map(String::as_str) {
        Some("which") => true,
        Some("command" | "type") => words
            .iter()
            .any(|w| ["-v", "-p", "-P"].contains(&w.as_str())),
        _ => false,
    };
    finds && words[1..].iter().any(|w| program(w) == "heimr")
}

const BEFORE_A_COMMAND: [&str; 10] = [
    "if", "!", "then", "else", "elif", "do", "while", "until", "exec", "{",
];

fn checks_staged(words: &[String], values: &Values) -> bool {
    let words: Vec<&String> = words
        .iter()
        .filter(|w| w.starts_with('$') || assigned(w).is_none())
        .collect();
    let held = |word: &str| value_of(word, values);
    let runs = |names: &[&str]| {
        let named = |word: &str| names.contains(&program(word).as_str());
        words
            .iter()
            .position(|w| named(w) || held(w).is_some_and(named))
    };
    let inside = |word: &str| match held(word) {
        Some(value) => value.contains(' ') && runs_check(value, &Values::new()),
        None => word.contains(' ') && runs_check(word, values),
    };
    if runs(&["sh", "bash", "zsh", "eval"]).is_some() {
        return words.iter().any(|w| inside(w));
    }
    let command = words
        .iter()
        .find(|w| !BEFORE_A_COMMAND.contains(&w.as_str()));
    if command.is_some_and(|w| held(w).is_some() && inside(w)) {
        return true;
    }
    let Some(at) = runs(&["heimr"]) else {
        return false;
    };
    let given = words[at..].iter().map(|w| held(w).unwrap_or(w.as_str()));
    let given: Vec<&str> = given.flat_map(str::split_whitespace).collect();
    let printed = runs(&["echo", "printf", ":"]).is_some_and(|p| p < at);
    !printed && given.contains(&"check") && given.contains(&"--staged")
}

pub fn state(sys: &dyn System, file: &Path) -> Result<HookState> {
    Ok(match sys.read(file)? {
        None => HookState::Missing,
        Some(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            if text.lines().any(|l| l.trim() == MARKER) {
                HookState::Ours
            } else {
                HookState::Foreign
            }
        }
    })
}

pub fn install(
    sys: &dyn System,
    repo: &Path,
    binary: &str,
    state_file: Option<PathBuf>,
) -> Result<PathBuf> {
    let state_file = crate::ctx::other_state(sys, repo, state_file);
    let state_file = state_file.as_deref();
    let file = path_for(sys, repo, state_file)?;
    match state(sys, &file)? {
        HookState::Foreign => {
            let text = sys
                .read(&file)?
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            if calls_heimr(&text) && names_no_state(&text, state_file) {
                bail!(
                    "{} is a pre-commit hook that heimr did not install, so heimr leaves it unchanged; it calls heimr {}",
                    file.display(),
                    new_line(sys, repo, state_file)
                )
            }
            if calls_heimr(&text) {
                return Ok(file);
            }
            bail!(
                "{} is a pre-commit hook that heimr did not install, so heimr leaves it unchanged; add this line to it: {}",
                file.display(),
                own_line(&repo_prefix(sys, repo), state_file)
            )
        }
        HookState::Missing | HookState::Ours => {
            let text = script(binary, &repo_prefix(sys, repo), state_file);
            sys.write(&file, text.as_bytes(), Some(0o755))?;
            Ok(file)
        }
    }
}

pub fn install_command(ctx: &crate::ctx::Ctx, binary: &str) -> Result<i32> {
    let file = install(ctx.sys, &ctx.repo, binary, Some(ctx.state_path.clone()))?;
    crate::ui::note("Git does not copy hooks into a clone; heimr init installs this one on a new Mac, and heimr hook install adds it to an existing clone");
    crate::ui::done(
        crate::ui::Mark::Ok,
        &format!(
            "{} now runs {LINE} before every commit in this clone, including commits made with a Git client.",
            file.display()
        ),
    );
    Ok(0)
}

pub fn uninstall(sys: &dyn System, repo: &Path) -> Result<i32> {
    let file = path(sys, repo)?;
    match state(sys, &file)? {
        HookState::Ours => {
            sys.remove(&file)?;
            crate::ui::done(
                crate::ui::Mark::Ok,
                &format!("Hook removed: {}.", file.display()),
            );
            Ok(0)
        }
        HookState::Foreign => {
            crate::ui::done(
                crate::ui::Mark::Warn,
                &format!(
                    "{} is not heimr's hook and remains untouched.",
                    file.display()
                ),
            );
            Ok(1)
        }
        HookState::Missing => {
            crate::ui::done(crate::ui::Mark::Skip, "No hook installed.");
            Ok(0)
        }
    }
}

fn text_of(sys: &dyn System, file: &Path) -> String {
    let bytes = sys.read(file).ok().flatten().unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn call(sys: &dyn System, repo: &Path, (text, state): (&str, Option<&Path>)) -> String {
    match names_no_state(text, state) {
        true => format!("calls heimr {}", new_line(sys, repo, state)),
        false => "calls heimr".into(),
    }
}

pub fn describe(sys: &dyn System, repo: &Path, state_file: Option<PathBuf>) -> String {
    let other = crate::ctx::other_state(sys, repo, state_file);
    let other = other.as_deref();
    match path(sys, repo).and_then(|f| Ok((state(sys, &f)?, f))) {
        Ok((HookState::Ours, f)) if !has_the_state(&text_of(sys, &f), other) => format!(
            "installed, but not for the state file heimr uses here, so it has no record of some values heimr filled in; `{}` writes it again",
            crate::ui::with_prefix("heimr hook install")
        ),
        Ok((HookState::Ours, _)) => "installed, every commit in this clone is checked".into(),
        Ok((HookState::Missing, _)) => format!(
            "not installed (`{}`)",
            crate::ui::with_prefix("heimr hook install")
        ),
        Ok((HookState::Foreign, f)) => {
            let text = text_of(sys, &f);
            if calls_heimr(&text) {
                let call = call(sys, repo, (&text, other));
                format!("a pre-commit hook that heimr did not install, which {call}")
            } else {
                format!("a pre-commit hook that heimr did not install, without the line `{LINE}`")
            }
        }
        Err(e) => match shared_hook_that_calls_heimr(sys, repo) {
            Some((dir, text)) => {
                let call = call(sys, repo, (&text, other));
                format!("the pre-commit hook in the shared hooks folder {dir} {call}")
            }
            None => format!("not available: {e}"),
        },
    }
}

fn shared_hook_that_calls_heimr(sys: &dyn System, repo: &Path) -> Option<(String, String)> {
    let shared = git(sys, repo, &["config", "--get", "core.hooksPath"])?;
    let home = sys.home();
    let dir = match shared.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if Path::new(&shared).is_absolute() => PathBuf::from(&shared),
        None => repo.join(&shared),
    };
    let text = text_of(sys, &dir.join("pre-commit"));
    calls_heimr(&text).then_some((shared, text))
}

pub fn status(sys: &dyn System, repo: &Path, state_file: Option<PathBuf>) -> Result<i32> {
    crate::ui::done(
        crate::ui::Mark::Bullet,
        &format!("Hook: {}.", describe(sys, repo, state_file)),
    );
    Ok(0)
}
