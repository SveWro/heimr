use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    None,
    Basic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Repo,
    Mac,
    Ok,
    Error,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Warn,
    Fail,
    Step,
    Skip,
    Bullet,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub struct Stream {
    pub level: Level,
    pub utf8: bool,
    pub tty: bool,
}

impl Stream {
    pub fn links(&self) -> bool {
        self.tty && self.level != Level::None
    }

    fn code(&self, role: Role) -> &'static str {
        match (self.level, role) {
            (Level::None, _) => "",
            (Level::Basic, Role::Repo) => "\x1b[34m",
            (Level::Basic, Role::Mac) => "\x1b[33m",
            (Level::Basic, Role::Ok) => "\x1b[32m",
            (Level::Basic, Role::Error) => "\x1b[1;31m",
            (Level::Basic, Role::Muted) => "\x1b[2m",
        }
    }

    pub fn paint(&self, role: Role, text: &str) -> String {
        let code = self.code(role);
        if code.is_empty() || text.is_empty() {
            text.to_string()
        } else {
            format!("{code}{text}\x1b[0m")
        }
    }

    pub fn bold(&self, text: &str) -> String {
        if self.level == Level::None || text.is_empty() {
            text.to_string()
        } else {
            format!("\x1b[1m{text}\x1b[0m")
        }
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint(Role::Muted, text)
    }

    pub fn repo(&self) -> String {
        self.paint(Role::Repo, "repo")
    }

    pub fn mac(&self) -> String {
        self.paint(Role::Mac, "mac")
    }

    pub fn glyph(&self, mark: Mark) -> &'static str {
        match (mark, self.utf8) {
            (Mark::Ok, true) => "✓",
            (Mark::Ok, false) => "[ok]",
            (Mark::Fail, true) => "×",
            (Mark::Fail, false) => "[x]",
            (Mark::Warn, _) => "warning:",
            (Mark::Prompt, _) => "~",
            (Mark::Step | Mark::Skip | Mark::Bullet, _) => "",
        }
    }

    pub fn mark(&self, mark: Mark) -> String {
        match mark {
            Mark::Fail => format!("{} ", self.paint(Role::Error, self.glyph(mark))),
            Mark::Warn => format!("{} ", self.bold(self.glyph(mark))),
            Mark::Prompt => format!("{} ", self.glyph(mark)),
            Mark::Ok | Mark::Step | Mark::Skip | Mark::Bullet => String::new(),
        }
    }

    pub fn conclusion(&self, mark: Mark) -> String {
        match mark {
            Mark::Ok => format!("{} ", self.paint(Role::Ok, self.glyph(mark))),
            Mark::Fail => format!("{} ", self.paint(Role::Error, self.glyph(mark))),
            _ => String::new(),
        }
    }

    pub fn pointer(&self) -> &'static str {
        ">"
    }

    pub fn placeholder(&self) -> &'static str {
        if self.utf8 {
            "—"
        } else {
            "-"
        }
    }
}

pub struct Ui {
    pub out: Stream,
    pub err: Stream,
    pub quiet: bool,
    pub wide: bool,
    pub verbose: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    pub quiet: bool,
    pub wide: bool,
    pub verbose: bool,
}

#[derive(Debug)]
pub struct NotFound(pub String);

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotFound {}

pub fn not_found(text: impl Into<String>) -> anyhow::Error {
    NotFound(text.into()).into()
}

#[derive(Debug)]
pub struct WrongUse(pub String);

impl std::fmt::Display for WrongUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WrongUse {}

pub fn wrong_use(text: impl Into<String>) -> anyhow::Error {
    WrongUse(text.into()).into()
}

#[derive(Debug)]
pub struct EitherWay(pub String);

impl std::fmt::Display for EitherWay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EitherWay {}

pub const WIDTH: usize = 80;
pub const LIMIT: usize = 100;

static UI: OnceLock<Ui> = OnceLock::new();
static CLEARING: AtomicBool = AtomicBool::new(false);
static FORCED: AtomicBool = AtomicBool::new(false);
static PREFIX: OnceLock<String> = OnceLock::new();
static PROJECT: OnceLock<String> = OnceLock::new();

pub struct Forced {
    before: bool,
}

pub fn force() -> Forced {
    Forced {
        before: FORCED.swap(true, Ordering::Relaxed),
    }
}

impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.store(self.before, Ordering::Relaxed);
    }
}

fn silent() -> bool {
    ui().quiet && !FORCED.load(Ordering::Relaxed)
}

pub fn set_prefix(prefix: String) {
    let _ = PREFIX.set(prefix);
}

pub fn set_project(name: String) {
    let _ = PROJECT.set(name);
}

pub fn in_project(text: &str) -> String {
    match PROJECT.get() {
        Some(name) => format!("{name}: {text}"),
        None => text.to_string(),
    }
}

pub fn as_typed(text: &str, command: &str) -> String {
    text.replace(command, &with_prefix(command))
}

pub fn with_prefix(command: &str) -> String {
    let Some(prefix) = PREFIX.get().filter(|p| p.as_str() != "heimr") else {
        return command.to_string();
    };
    let names = |option: &str| {
        command
            .split_whitespace()
            .any(|w| w == option || w.starts_with(&format!("{option}=")))
    };
    let own = names("--repo") || names("--project");
    let without_project = prefix.contains(" --project ")
        && ["heimr projects", "heimr init", "heimr bootstrap"]
            .iter()
            .any(|c| command == *c || command.starts_with(&format!("{c} ")));
    if own || without_project {
        return command.to_string();
    }
    let each_its_own = names("--all-projects");
    let one_only = |o: &str| {
        ["repo ", "project ", "state "]
            .iter()
            .any(|n| o.starts_with(n))
    };
    let prefix: String = prefix
        .split(" --")
        .enumerate()
        .filter(|(_, o)| !(each_its_own && one_only(o)))
        .filter(|(_, o)| {
            !["machine ", "state "]
                .iter()
                .any(|n| o.starts_with(n) && names(&format!("--{}", n.trim())))
        })
        .map(|(i, o)| {
            if i == 0 {
                o.to_string()
            } else {
                format!(" --{o}")
            }
        })
        .collect();
    match command.strip_prefix("heimr") {
        Some("") => prefix,
        Some(rest) if rest.starts_with(' ') => format!("{prefix}{rest}"),
        _ => command.to_string(),
    }
}

pub fn local(text: &str) -> String {
    let named = ["`heimr", " && heimr "].iter().any(|c| text.contains(c));
    if PREFIX.get().is_none_or(|p| p.as_str() == "heimr") || !named {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        out.push_str(&rest[..=start]);
        let steps: Vec<String> = after[..end].split(" && ").map(with_prefix).collect();
        out.push_str(&steps.join(" && "));
        out.push('`');
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn no_question() -> &'static str {
    if ui().quiet {
        "--quiet asks nothing"
    } else if std::io::stdin().is_terminal() && !err().tty {
        "stderr, where the question is shown, is not a terminal"
    } else if std::io::stdin().is_terminal() && !out().tty {
        "the plan is written to a pipe, where it cannot be read before answering"
    } else {
        "there is no terminal to ask"
    }
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name)
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

fn terminal_level() -> Level {
    let term = std::env::var("TERM").unwrap_or_default();
    if term.is_empty() || term == "dumb" {
        Level::None
    } else {
        Level::Basic
    }
}

fn level_for(choice: Choice, tty: bool) -> Level {
    match choice {
        Choice::Never => Level::None,
        Choice::Always => Level::Basic,
        Choice::Auto if env_set("NO_COLOR") || !tty => Level::None,
        Choice::Auto => terminal_level(),
    }
}

fn utf8() -> bool {
    for key in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            if value.is_empty() {
                continue;
            }
            let lowered = value.to_ascii_lowercase();
            return lowered.contains("utf-8") || lowered.contains("utf8");
        }
    }
    false
}

impl Ui {
    pub fn detect(choice: Choice, flags: Flags) -> Ui {
        let (out_tty, err_tty) = (
            std::io::stdout().is_terminal(),
            std::io::stderr().is_terminal(),
        );
        let utf8 = utf8();
        Ui {
            out: Stream {
                level: level_for(choice, out_tty),
                utf8,
                tty: out_tty,
            },
            err: Stream {
                level: level_for(choice, err_tty),
                utf8,
                tty: err_tty,
            },
            quiet: flags.quiet,
            wide: flags.wide,
            verbose: flags.verbose,
        }
    }
}

pub fn init(choice: Choice, flags: Flags) {
    let _ = UI.set(Ui::detect(choice, flags));
    install_interrupt();
}

pub fn ui() -> &'static Ui {
    UI.get_or_init(|| Ui::detect(Choice::Auto, Flags::default()))
}

pub fn out() -> Stream {
    ui().out
}

pub fn err() -> Stream {
    ui().err
}

static FRESH: AtomicBool = AtomicBool::new(true);

static ONLY_JSON: AtomicBool = AtomicBool::new(false);

pub struct Alone;

pub fn json_alone() -> Alone {
    ONLY_JSON.store(true, Ordering::Relaxed);
    Alone
}

impl Drop for Alone {
    fn drop(&mut self) {
        ONLY_JSON.store(false, Ordering::Relaxed);
    }
}

fn write_out(text: &str) {
    if ONLY_JSON.load(Ordering::Relaxed) {
        return;
    }
    FRESH.store(text.is_empty(), Ordering::Relaxed);
    let _drawing = above_spinner();
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{text}");
}

fn write_err(text: &str) {
    let _drawing = above_spinner();
    let mut e = std::io::stderr();
    let _ = writeln!(e, "{text}");
}

fn above_spinner() -> Option<std::sync::MutexGuard<'static, ()>> {
    if !CLEARING.load(Ordering::Relaxed) {
        return None;
    }
    let drawing = DRAW.lock().ok();
    let mut e = std::io::stderr();
    let _ = e.write_all(b"\r\x1b[2K");
    let _ = e.flush();
    drawing
}

pub fn line(text: &str) {
    if !silent() {
        write_out(&sanitize(text));
    }
}

pub fn own_text(text: &str) {
    if !silent() {
        let shown = |c: char| if unprintable(c) { '?' } else { c };
        write_out(
            &text
                .replace('\t', " ")
                .chars()
                .map(shown)
                .collect::<String>(),
        );
    }
}

pub fn text(text: &str) {
    let text = &sanitize(text);
    if !silent() && !ONLY_JSON.load(Ordering::Relaxed) {
        if !text.is_empty() {
            FRESH.store(false, Ordering::Relaxed);
        }
        let mut o = std::io::stdout();
        let _ = write!(o, "{text}");
    }
}

pub fn reply(text: &str) -> bool {
    let mut o = std::io::stdout();
    o.write_all(text.as_bytes())
        .and_then(|()| o.flush())
        .is_ok()
}

pub fn json(text: &str) {
    println!("{}", crate::agent::without_secrets(text));
}

pub fn blank() {
    if !silent() && !FRESH.load(Ordering::Relaxed) {
        write_out("");
    }
}

fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    let mut left = text.matches('`').count();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(last) if open => {
                last.push(' ');
                last.push_str(word);
            }
            _ => out.push(word.to_string()),
        }
        let ticks = word.matches('`').count();
        left -= ticks;
        if ticks % 2 == 1 {
            open = !open && left > 0;
        }
    }
    out
}

fn greedy(tokens: Vec<String>, width: usize, out: &mut Vec<String>) {
    let mut line = String::new();
    let mut used = 0usize;
    for token in tokens {
        let w = visible_width(&token);
        if used > 0 && used + 1 + w > width {
            out.push(std::mem::take(&mut line));
            used = 0;
        }
        if used > 0 {
            line.push(' ');
            used += 1;
        }
        line.push_str(&token);
        used += w;
    }
    out.push(line);
}

pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if visible_width(para) <= width {
            out.push(para.to_string());
        } else {
            greedy(words(para), width, &mut out);
        }
    }
    out
}

pub fn pack(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if visible_width(para) <= width {
            out.push(para.to_string());
            continue;
        }
        let parts: Vec<&str> = para.split(", ").collect();
        let mut tokens = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let item = if i + 1 < parts.len() {
                format!("{part},")
            } else {
                part.to_string()
            };
            if visible_width(&item) > width {
                tokens.extend(words(&item));
            } else {
                tokens.push(item);
            }
        }
        greedy(tokens, width, &mut out);
    }
    out
}

fn room(tty: bool, used: usize) -> usize {
    if tty {
        WIDTH.saturating_sub(used).max(24)
    } else {
        usize::MAX
    }
}

fn hang(prefix: &str, text: &str, tty: bool) -> Vec<String> {
    hang_with(prefix, text, wrap, tty)
}

fn under(prefix: &str) -> usize {
    match visible_width(prefix) {
        0 => 2,
        w => w,
    }
}

fn hang_with(
    prefix: &str,
    text: &str,
    fold: fn(&str, usize) -> Vec<String>,
    tty: bool,
) -> Vec<String> {
    let indent = " ".repeat(under(prefix));
    fold(&sanitize(&local(text)), room(tty, under(prefix)))
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                format!("{prefix}{l}")
            } else if l.is_empty() {
                String::new()
            } else {
                format!("{indent}{l}")
            }
        })
        .collect()
}

fn shown_when_quiet(mark: Mark) -> bool {
    matches!(mark, Mark::Warn | Mark::Fail)
}

fn one_line(text: &str) -> String {
    let ends = |c: char| c.is_alphanumeric() || matches!(c, '`' | '"' | ')' | ']');
    let starts = |c: char| c.is_alphanumeric() || matches!(c, '`' | '"');
    let mut out = String::new();
    for l in text.split(['\n', '\r']).filter(|l| !l.is_empty()) {
        if out.ends_with(ends) && l.starts_with(starts) {
            out.push(';');
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(l);
    }
    out
}

pub fn mark(mark: Mark, text: &str) {
    let _forced = shown_when_quiet(mark).then(force);
    let o = out();
    for l in hang(&o.mark(mark), &one_line(text), o.tty) {
        line(&l);
    }
}

pub fn mark_verbatim(mark: Mark, text: &str) {
    let o = out();
    let prefix = o.mark(mark);
    let indent = " ".repeat(under(&prefix));
    for (i, l) in wrap(&sanitize(text), room(o.tty, under(&prefix)))
        .into_iter()
        .enumerate()
    {
        if i == 0 {
            line(&format!("{prefix}{l}"));
        } else {
            line(&format!("{indent}{l}"));
        }
    }
}

fn below(under_: Mark) -> String {
    " ".repeat(under(&out().mark(under_)))
}

pub fn explain(under_: Mark, text: &str) {
    let o = out();
    for l in hang(&below(under_), text, o.tty) {
        line(&l);
    }
}

pub fn items(under_: Mark, list: &[String]) {
    if list.is_empty() {
        return;
    }
    let o = out();
    for l in hang_with(&below(under_), &list.join(", "), pack, o.tty) {
        line(&l);
    }
}

pub fn note(text: &str) {
    mark(Mark::Bullet, text);
}

pub fn left_out_note(text: &str) {
    let quiet = ui().quiet;
    mark(if quiet { Mark::Warn } else { Mark::Bullet }, text);
}

static ADVICE: AtomicBool = AtomicBool::new(true);
static HINTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub const MOST_HINTS: usize = 2;

pub fn set_advice(on: bool) {
    ADVICE.store(on, Ordering::Relaxed);
}

pub fn hint(command: &str, what: &str) {
    hints(&[(command.to_string(), what.to_string())]);
}

pub fn hint_there(command: &str, what: &str) {
    queue_hints(&[(command.to_string(), what.to_string())]);
}

pub fn hints(rows: &[(String, String)]) {
    let rows: Vec<(String, String)> = rows
        .iter()
        .map(|(command, what)| (with_prefix(command), what.clone()))
        .collect();
    queue_hints(&rows);
}

fn queue_hints(rows: &[(String, String)]) {
    if ui().quiet || !ADVICE.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut queued) = HINTS.lock() else {
        return;
    };
    for (command, what) in rows {
        let row = (sanitize(command), sanitize(&local(what)));
        if queued.len() >= MOST_HINTS {
            break;
        }
        if !queued.contains(&row) {
            queued.push(row);
        }
    }
}

pub fn hint_text(command: &str, what: &str) -> String {
    if what.is_empty() {
        format!("(run \"{command}\")")
    } else {
        format!("(\"{command}\" {what})")
    }
}

pub fn flush_hints() {
    let rows = HINTS
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    let e = err();
    for (command, what) in rows {
        for (i, l) in wrap(&hint_text(&command, &what), room(e.tty, 3))
            .into_iter()
            .enumerate()
        {
            let lead = if i == 0 { "  " } else { "   " };
            write_err(&e.dim(&format!("{lead}{l}")));
        }
    }
}

pub fn finish() {
    flush_hints();
}

pub fn commands(under_: Mark, rows: &[(String, String)]) {
    command_rows(under(&out().mark(under_)) + 2, rows);
}

pub fn next_steps(rows: &[(String, String)]) {
    if rows.is_empty() || silent() {
        return;
    }
    heading("next steps");
    command_rows(2, rows);
}

fn command_rows(indent: usize, rows: &[(String, String)]) {
    let o = out();
    let rows: Vec<(String, String)> = rows
        .iter()
        .map(|(c, w)| (sanitize(&with_prefix(c)), sanitize(&local(w))))
        .collect();
    let width = rows
        .iter()
        .map(|(c, _)| c.chars().count())
        .max()
        .unwrap_or(0);
    let lead = " ".repeat(indent);
    for (command, what) in &rows {
        let pad = " ".repeat(width - command.chars().count());
        let shown = format!("{lead}{command}{pad}");
        if what.is_empty() {
            line(shown.trim_end());
            continue;
        }
        let column = indent + width + 2;
        let space = if o.tty {
            WIDTH.saturating_sub(column)
        } else {
            usize::MAX
        };
        if space < 24 {
            line(shown.trim_end());
            for l in wrap(what, WIDTH.saturating_sub(indent + 2)) {
                line(&format!("{lead}  {}", o.dim(&l)));
            }
            continue;
        }
        for (i, l) in wrap(what, space).into_iter().enumerate() {
            if i == 0 {
                line(&format!("{shown}  {}", o.dim(&l)));
            } else {
                line(&format!("{}{}", " ".repeat(column), o.dim(&l)));
            }
        }
    }
}

pub fn facts(rows: &[(String, String)]) {
    facts_at(0, rows);
}

pub fn facts_under(rows: &[(String, String)]) {
    facts_at(2, rows);
}

fn facts_at(indent: usize, rows: &[(String, String)]) {
    if silent() || rows.is_empty() {
        return;
    }
    let o = out();
    let width = rows
        .iter()
        .map(|(k, _)| k.chars().count())
        .max()
        .unwrap_or(0);
    let lead = " ".repeat(indent);
    let space = room(o.tty, indent + width + 2);
    for (key, value) in rows {
        let pad = " ".repeat(width - key.chars().count());
        let value = if value.is_empty() {
            o.placeholder().to_string()
        } else {
            sanitize(&local(value))
        };
        for (i, l) in pack(&value, space).into_iter().enumerate() {
            if i == 0 {
                write_out(format!("{lead}{}{pad}  {l}", o.dim(&sanitize(key))).trim_end());
            } else {
                write_out(&format!("{lead}{}  {l}", " ".repeat(width)));
            }
        }
    }
}

pub fn tilde(home: &std::path::Path, path: &std::path::Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".to_string(),
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn done(mark_: Mark, text: &str) {
    if ui().quiet && !shown_when_quiet(mark_) {
        return;
    }
    let o = out();
    if !FRESH.load(Ordering::Relaxed) {
        write_out("");
    }
    let prefix = o.conclusion(mark_);
    let indent = " ".repeat(visible_width(&prefix));
    for (i, l) in wrap(&sanitize(&local(text)), room(o.tty, indent.len()))
        .into_iter()
        .enumerate()
    {
        if i == 0 {
            write_out(&format!("{prefix}{}", o.bold(&l)));
        } else {
            write_out(&format!("{indent}{}", o.bold(&l)));
        }
    }
    let _ = std::io::stdout().flush();
    flush_hints();
}

pub fn heading(title: &str) {
    let o = out();
    line(&o.dim(&title.to_uppercase()));
}

pub fn iso_now() -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    iso(since.map(|d| d.as_secs()).unwrap_or(0))
}

pub fn iso(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

fn event(kind: &str, text: &str) {
    let text = local(text)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    write_err(&format!("{} {kind:<5} {}", iso_now(), sanitize(&text)));
}

pub fn progress(text: &str) {
    if ui().quiet {
        return;
    }
    let e = err();
    if e.tty {
        for l in hang("", &sanitize(text), true) {
            write_err(&e.dim(&l));
        }
    } else {
        event("INFO", text);
    }
}

static UNSHOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub fn never_show(arg: &str) {
    let mut unshown = UNSHOWN.lock().unwrap_or_else(|e| e.into_inner());
    unshown.insert(arg.to_string());
}

fn shown_args(args: &[&str]) -> Vec<String> {
    let unshown = UNSHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let shown = args.iter().map(|arg| match unshown.contains(*arg) {
        true => crate::plistutil::NOT_SHOWN.to_string(),
        false => arg.to_string(),
    });
    shown.collect()
}

pub fn command_line(command: &str, args: &[&str]) -> String {
    let line = format!("{command} {}", shown_args(args).join(" "));
    crate::agent::without_credentials(&line)
}

pub fn detail(text: &str) {
    if ui().verbose {
        progress(text);
    }
}

pub fn trace(command: &str, args: &[&str]) {
    if !ui().verbose {
        return;
    }
    let mut shown = vec![crate::output::shell_quote(command)];
    let args = shown_args(args);
    shown.extend(args.iter().map(|a| crate::output::shell_quote(a)));
    progress(&crate::agent::without_credentials(&shown.join(" ")));
}

pub fn warn(text: &str) {
    let e = err();
    if !e.tty {
        event("WARN", text);
        return;
    }
    for l in hang(&e.mark(Mark::Warn), &sanitize(&one_line(text)), true) {
        write_err(&l);
    }
}

#[derive(Debug, Clone, Default)]
pub struct Failure {
    pub what: String,
    pub why: Vec<String>,
    pub commands: Vec<String>,
}

pub fn backticked(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        let inner = after[..end].trim();
        let command = inner.starts_with("heimr ")
            || inner.starts_with("git ")
            || inner.starts_with("brew ")
            || inner.starts_with("sudo ")
            || inner.starts_with("tccutil ")
            || inner.starts_with("xcode-select ")
            || inner.starts_with("ln ")
            || inner.starts_with("defaults ");
        if command && !inner.contains('<') && !out.iter().any(|c| c == inner) {
            out.push(inner.to_string());
        }
        rest = &after[end + 1..];
    }
    out
}

fn split_point(line: &str) -> Option<(usize, usize)> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for (i, c) in line.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth <= 0 && i > 0 => return Some((i, 1)),
            ':' if depth <= 0 && i > 0 && line[i + 1..].starts_with(' ') => return Some((i, 2)),
            _ => {}
        }
    }
    None
}

impl Failure {
    pub fn from_error(e: &anyhow::Error) -> Failure {
        let mut failure = Failure::from_message(&format!("{e:#}"));
        if e.downcast_ref::<EitherWay>().is_some() {
            failure.commands.clear();
        }
        failure
    }

    pub fn from_message(message: &str) -> Failure {
        let mut lines = message.lines();
        let first = lines.next().unwrap_or("").trim();
        let cut = split_point(first);
        let (what, head) = match cut {
            Some((i, len)) if i > 0 => (first[..i].trim(), first[i + len..].trim()),
            _ => (first, ""),
        };
        let mut why = Vec::new();
        if !head.is_empty() {
            why.push(head.to_string());
        }
        why.extend(
            lines
                .map(|l| l.trim_end().to_string())
                .filter(|l| !l.trim().is_empty()),
        );
        Failure {
            what: what.to_string(),
            commands: backticked(message),
            why,
        }
    }
}

pub fn failure(f: &Failure) {
    let e = err();
    let commands: Vec<String> = f.commands.iter().map(|c| with_prefix(c)).collect();
    let _ = std::io::stdout().flush();
    let what = format!("{} {}", e.glyph(Mark::Fail), sanitize(&local(&f.what)));
    for (i, l) in wrap(&what, room(e.tty, 2)).into_iter().enumerate() {
        let indent = if i == 0 { "" } else { "  " };
        write_err(&format!("{indent}{}", e.paint(Role::Error, &l)));
    }
    for w in f.why.iter().map(|w| sanitize(&local(w))) {
        if w.starts_with("  ") {
            write_err(&w);
            continue;
        }
        for l in wrap(&w, room(e.tty, 2)) {
            write_err(&format!("  {l}"));
        }
    }
    for c in &commands {
        write_err("");
        write_err(&format!("    {}", sanitize(c)));
    }
}

const OWN_STYLES: [&str; 7] = [
    "\x1b[0m",
    "\x1b[1m",
    "\x1b[2m",
    "\x1b[32m",
    "\x1b[33m",
    "\x1b[34m",
    "\x1b[1;31m",
];

fn own_style(text: &str) -> Option<usize> {
    OWN_STYLES
        .iter()
        .find(|code| text.starts_with(**code))
        .map(|code| code.len())
}

fn bidi(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

pub fn unprintable(c: char) -> bool {
    c.is_control() || bidi(c) || matches!(c, '\u{2028}' | '\u{2029}')
}

pub fn foreign(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .take(max)
        .map(|c| if c.is_control() || bidi(c) { ' ' } else { c })
        .collect();
    if text.chars().nth(max).is_some() {
        out.push_str("...");
    }
    out
}

pub fn sanitize(text: &str) -> String {
    let text = &crate::agent::without_secrets(text);
    let clean = !text
        .chars()
        .any(|c| (c.is_control() && c != '\n') || bidi(c));
    if clean {
        return text.clone();
    }
    let mut out = String::with_capacity(text.len());
    let mut skip_to = 0usize;
    for (i, c) in text.char_indices() {
        if i < skip_to {
            continue;
        }
        match c {
            '\x1b' => match own_style(&text[i..]) {
                Some(len) => {
                    out.push_str(&text[i..i + len]);
                    skip_to = i + len;
                }
                None => out.push('?'),
            },
            '\t' => out.push(' '),
            '\n' => out.push('\n'),
            c if c.is_control() || bidi(c) => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

pub fn char_width(c: char) -> usize {
    let u = c as u32;
    let zero = matches!(u,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A
        | 0x064B..=0x065F | 0x0E31 | 0x0E34..=0x0E3A | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F | 0xE0100..=0xE01EF);
    if zero {
        return 0;
    }
    let wide = matches!(u,
        0x1100..=0x115F | 0x231A..=0x231B | 0x2329..=0x232A | 0x23E9..=0x23EC
        | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653
        | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5
        | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E
        | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF
        | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x2E80..=0x303E | 0x3041..=0x33FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xA960..=0xA97F
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE10..=0xFE19 | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F004 | 0x1F0CF | 0x1F18E
        | 0x1F191..=0x1F19A | 0x1F200..=0x1F251 | 0x1F300..=0x1F64F
        | 0x1F680..=0x1F6FF | 0x1F7E0..=0x1F7EB | 0x1F90C..=0x1F9FF
        | 0x1FA70..=0x1FAFF | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

pub fn visible_width(text: &str) -> usize {
    let mut width = 0usize;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        width += char_width(c);
    }
    width
}

pub fn truncate(text: &str, max: usize) -> String {
    if ui().wide || !out().tty {
        return text.to_string();
    }
    shorten(text, max, out().utf8)
}

pub fn shorten(text: &str, max: usize, utf8: bool) -> String {
    if visible_width(text) <= max {
        return text.to_string();
    }
    let ellipsis = if utf8 { "…" } else { "..." };
    let keep = max.saturating_sub(ellipsis.chars().count());
    let mut out = String::new();
    let mut seen = 0usize;
    let mut styled = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            styled = true;
            out.push(c);
            for next in chars.by_ref() {
                out.push(next);
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let w = char_width(c);
        if seen + w > keep {
            break;
        }
        out.push(c);
        seen += w;
    }
    out.push_str(ellipsis);
    if styled {
        out.push_str("\x1b[0m");
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct Table {
    headers: Vec<String>,
    aligns: Vec<Align>,
    rows: Vec<Vec<String>>,
    links: Vec<Option<String>>,
    link: Option<usize>,
    fit: Vec<(usize, usize)>,
    wide: bool,
}

impl Table {
    pub fn new(headers: &[&str]) -> Table {
        Table {
            headers: headers.iter().map(|h| h.to_uppercase()).collect(),
            aligns: vec![Align::Left; headers.len()],
            rows: Vec::new(),
            links: Vec::new(),
            link: None,
            fit: Vec::new(),
            wide: false,
        }
    }

    pub fn link(mut self, column: usize) -> Table {
        self.link = Some(column);
        self
    }

    pub fn fit(self, column: usize) -> Table {
        self.fit_from(column, 12)
    }

    pub fn fit_from(mut self, column: usize, least: usize) -> Table {
        self.fit.push((column, least));
        self
    }

    pub fn wide(mut self, wide: bool) -> Table {
        self.wide = wide;
        self
    }

    pub fn align(mut self, column: usize, align: Align) -> Table {
        if column < self.aligns.len() {
            self.aligns[column] = align;
        }
        self
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
        self.links.push(None);
    }

    pub fn linked_row(&mut self, cells: Vec<String>, url: Option<String>) {
        self.rows.push(cells);
        self.links.push(url.filter(|u| safe_url(u)));
    }

    pub fn shortens(&self, stream: &Stream) -> bool {
        let columns = self.columns();
        let filled = self.filled_rows(stream, columns);
        !self
            .shrink_at(stream, &self.widths(&filled, columns))
            .is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn render(&self, stream: &Stream) -> Vec<String> {
        let columns = self.columns();
        let mut filled = self.filled_rows(stream, columns);
        let mut widths = self.widths(&filled, columns);
        self.shrink_to_fit(stream, &mut widths, &mut filled);
        let mut lines = Vec::with_capacity(filled.len() + 1);
        if !self.headers.is_empty() {
            let mut headers = self.headers.clone();
            headers.resize(columns, String::new());
            lines.push(stream.dim(&self.join_cells(&widths, &headers, None)));
        }
        for (n, r) in filled.iter().enumerate() {
            let url = self.links.get(n).and_then(|u| u.as_deref());
            let link = self.link.zip(url).filter(|_| stream.links());
            lines.push(self.join_cells(&widths, r, link));
        }
        lines
    }

    fn columns(&self) -> usize {
        self.headers
            .len()
            .max(self.rows.iter().map(Vec::len).max().unwrap_or(0))
    }

    fn widths(&self, filled: &[Vec<String>], columns: usize) -> Vec<usize> {
        let mut widths = vec![0usize; columns];
        for (i, h) in self.headers.iter().enumerate() {
            widths[i] = visible_width(h);
        }
        for r in filled {
            for (i, c) in r.iter().enumerate() {
                widths[i] = widths[i].max(visible_width(c));
            }
        }
        widths
    }

    fn filled_rows(&self, stream: &Stream, columns: usize) -> Vec<Vec<String>> {
        let marks_only = |i: usize| self.headers.get(i).is_some_and(|h| h.is_empty());
        let cell = |row: &[String], i: usize| -> String {
            match row.get(i).map(String::as_str) {
                Some("") | None if i + 1 < columns && !marks_only(i) => {
                    stream.placeholder().to_string()
                }
                Some(c) => sanitize(&local(c)).replace('\n', " "),
                None => String::new(),
            }
        };
        self.rows
            .iter()
            .map(|r| (0..columns).map(|i| cell(r, i)).collect())
            .collect()
    }

    fn shrink_at(&self, stream: &Stream, widths: &[usize]) -> Vec<(usize, usize)> {
        if self.wide || !stream.tty {
            return Vec::new();
        }
        let columns = widths.len();
        let mut total: usize = widths.iter().sum::<usize>() + 2 * columns.saturating_sub(1);
        let mut shrunk = Vec::new();
        for &(f, least) in self.fit.iter().filter(|(f, _)| *f < columns) {
            let room = LIMIT.saturating_sub(total - widths[f]).max(least);
            if total > LIMIT && room < widths[f] {
                total -= widths[f] - room;
                shrunk.push((f, room));
            }
        }
        shrunk
    }

    fn shrink_to_fit(&self, stream: &Stream, widths: &mut [usize], filled: &mut [Vec<String>]) {
        for (f, room) in self.shrink_at(stream, widths) {
            widths[f] = room;
            for r in filled.iter_mut() {
                r[f] = shorten(&r[f], room, stream.utf8);
            }
        }
    }

    fn join_cells(
        &self,
        widths: &[usize],
        cells: &[String],
        link: Option<(usize, &str)>,
    ) -> String {
        let mut out = String::new();
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            let pad = widths[i].saturating_sub(visible_width(c));
            let shown = match link {
                Some((column, url)) if column == i && !c.is_empty() => hyperlink(url, c),
                _ => c.clone(),
            };
            match self.aligns.get(i).copied().unwrap_or(Align::Left) {
                Align::Left => {
                    out.push_str(&shown);
                    if i + 1 < cells.len() {
                        out.push_str(&" ".repeat(pad));
                    }
                }
                Align::Right => {
                    out.push_str(&" ".repeat(pad));
                    out.push_str(&shown);
                }
            }
        }
        out.trim_end().to_string()
    }
}

fn safe_url(url: &str) -> bool {
    url.starts_with("https://")
        && url.bytes().all(|b| b.is_ascii_graphic())
        && crate::agent::without_secrets(url) == url
}

fn hyperlink(url: &str, text: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

pub fn table(t: &Table) -> bool {
    if t.is_empty() || silent() {
        return false;
    }
    let t = t.clone().wide(ui().wide);
    let stream = out();
    for l in t.render(&stream) {
        write_out(&l);
    }
    t.shortens(&stream)
}

pub fn input(most: usize) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(wrong_use(
            "nothing is piped into heimr; put a command such as `brew bundle dump --file=-` and a pipe in front of it",
        ));
    }
    let mut bytes = Vec::new();
    stdin.lock().take(most as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn read_answer() -> std::io::Result<Option<String>> {
    let mut s = String::new();
    crate::answers::forget();
    if std::io::stdin().read_line(&mut s)? == 0 {
        return Ok(None);
    }
    Ok(Some(s.trim().to_string()))
}

pub fn ask(question: &str, default: &str) -> std::io::Result<Option<String>> {
    let _ = std::io::stdout().flush();
    flush_hints();
    let e = err();
    let mut w = std::io::stderr();
    let shown = if default.is_empty() {
        String::new()
    } else {
        format!(" {}", e.dim(&format!("({})", sanitize(default))))
    };
    let question = sanitize(&in_project(&local(question)));
    let _ = write!(w, "{}{question}{shown} ", e.mark(Mark::Prompt));
    let _ = w.flush();
    Ok(read_answer()?.map(|a| if a.is_empty() { default.to_string() } else { a }))
}

pub fn secret(question: &str) -> std::io::Result<Option<String>> {
    let _ = std::io::stdout().flush();
    let e = err();
    let mut w = std::io::stderr();
    if !ui().quiet {
        let question = sanitize(&in_project(question));
        let _ = write!(w, "{}{question} ", e.mark(Mark::Prompt));
        let _ = w.flush();
    }
    let hidden = Raw::with(|t| t.c_lflag &= !libc::ECHO);
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    drop(hidden);
    crate::answers::forget();
    if !ui().quiet {
        let _ = writeln!(w);
    }
    if read? == 0 {
        return Ok(None);
    }
    Ok(Some(line.trim_end_matches(['\n', '\r']).to_string()))
}

pub fn is_yes(answer: &str) -> bool {
    matches!(
        answer.to_ascii_lowercase().as_str(),
        "y" | "yes" | "j" | "ja"
    )
}

pub fn is_no(answer: &str) -> bool {
    matches!(answer.to_ascii_lowercase().as_str(), "n" | "no" | "nein")
}

pub fn confirm(question: &str, default: &str) -> std::io::Result<bool> {
    Ok(ask(&format!("{question} y yes, n no"), default)?.is_some_and(|a| is_yes(&a)))
}

#[derive(Debug, Clone, Default)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Space,
    All,
    Enter,
    Esc,
    Interrupt,
    Backspace,
    Char(char),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Continue,
    Done,
    Cancel,
    Interrupt,
}

pub const FILTER_FROM: usize = 9;

#[derive(Debug, Clone)]
pub struct Picker {
    pub chosen: Vec<bool>,
    pub cursor: usize,
    pub filter: String,
    top: usize,
    haystack: Vec<String>,
    again: Option<Instant>,
    single: bool,
}

impl Picker {
    pub fn new(items: &[PickItem]) -> Picker {
        Picker::starting(items, &vec![true; items.len()])
    }

    pub fn starting(items: &[PickItem], chosen: &[bool]) -> Picker {
        Picker {
            chosen: (0..items.len())
                .map(|i| chosen.get(i).copied().unwrap_or(true))
                .collect(),
            cursor: 0,
            filter: String::new(),
            top: 0,
            haystack: items
                .iter()
                .map(|i| format!("{} {}", i.label, i.detail).to_lowercase())
                .collect(),
            again: None,
            single: false,
        }
    }

    pub fn one_of(items: &[PickItem]) -> Picker {
        Picker {
            single: true,
            ..Picker::starting(items, &vec![false; items.len()])
        }
    }

    pub fn pointed(&self) -> Option<usize> {
        self.visible().get(self.cursor).copied()
    }

    pub fn waiting_again(&self) -> bool {
        self.again.is_some()
    }

    pub fn filtering(&self) -> bool {
        self.chosen.len() >= FILTER_FROM
    }

    pub fn visible(&self) -> Vec<usize> {
        let needle = self.filter.to_lowercase();
        (0..self.chosen.len())
            .filter(|i| needle.is_empty() || self.haystack[*i].contains(&needle))
            .collect()
    }

    pub fn result(&self) -> Vec<bool> {
        self.chosen.clone()
    }

    pub fn count(&self) -> usize {
        self.chosen.iter().filter(|c| **c).count()
    }

    pub fn hidden(&self) -> usize {
        let shown = self.visible();
        (0..self.chosen.len())
            .filter(|i| self.chosen[*i] && !shown.contains(i))
            .count()
    }

    pub fn press(&mut self, key: Key) -> Step {
        let visible = self.visible();
        let again = self.again.take();
        match key {
            Key::Space if self.single && self.filtering() => {
                self.filter.push(' ');
                self.cursor = 0;
            }
            Key::Space | Key::All if self.single => {}
            Key::Enter if self.single => {
                if self.pointed().is_some() {
                    return Step::Done;
                }
            }
            Key::Up => self.cursor = self.cursor.saturating_sub(1),
            Key::Down => {
                if self.cursor + 1 < visible.len() {
                    self.cursor += 1;
                }
            }
            Key::Space => {
                if let Some(i) = visible.get(self.cursor) {
                    self.chosen[*i] = !self.chosen[*i];
                }
            }
            Key::All => {
                let all = visible.iter().all(|i| self.chosen[*i]);
                for i in &visible {
                    self.chosen[*i] = !all;
                }
            }
            Key::Enter if !self.filter.is_empty() && self.hidden() > 0 && again.is_none() => {
                self.filter.clear();
                self.cursor = 0;
                self.top = 0;
                self.again = Some(Instant::now());
                return Step::Continue;
            }
            Key::Enter if again.is_some_and(|at| at.elapsed() < Duration::from_millis(400)) => {
                self.again = again;
                return Step::Continue;
            }
            Key::Enter => return Step::Done,
            Key::Esc => return Step::Cancel,
            Key::Interrupt => return Step::Interrupt,
            Key::Backspace if self.filtering() => {
                self.filter.pop();
                self.cursor = 0;
            }
            Key::Char(c) if self.filtering() && !c.is_control() => {
                self.filter.push(c);
                self.cursor = 0;
            }
            _ => {}
        }
        let shown = self.visible().len();
        if self.cursor >= shown {
            self.cursor = shown.saturating_sub(1);
        }
        Step::Continue
    }

    pub fn lines(
        &mut self,
        question: &str,
        items: &[PickItem],
        s: &Stream,
        size: (usize, usize),
    ) -> Vec<String> {
        let (width, height) = size;
        let visible = self.visible();
        let rows = visible.len().min(12).min(height.saturating_sub(5).max(3));
        self.scroll(rows, visible.len());
        let mut out = vec![self.title_line(question, s)];
        out.extend(self.row_lines(items, s, &visible, rows));
        out.extend(self.footer_lines(s, visible.len() - rows));
        out.into_iter()
            .map(|l| shorten(&l, width.saturating_sub(1).max(20), s.utf8))
            .collect()
    }

    fn scroll(&mut self, rows: usize, shown: usize) {
        if self.cursor < self.top {
            self.top = self.cursor;
        }
        if self.cursor >= self.top + rows {
            self.top = self.cursor + 1 - rows;
        }
        if self.top + rows > shown {
            self.top = shown.saturating_sub(rows);
        }
    }

    fn title_line(&self, question: &str, s: &Stream) -> String {
        if self.single {
            return format!("{}{question}", s.mark(Mark::Prompt));
        }
        let hidden_chosen = self.hidden();
        format!(
            "{}{question} {}",
            s.mark(Mark::Prompt),
            s.dim(&if hidden_chosen > 0 {
                format!(
                    "{} of {}, {hidden_chosen} of them hidden by the filter",
                    self.count(),
                    self.chosen.len()
                )
            } else {
                format!("{} of {}", self.count(), self.chosen.len())
            })
        )
    }

    fn row_lines(
        &self,
        items: &[PickItem],
        s: &Stream,
        visible: &[usize],
        rows: usize,
    ) -> Vec<String> {
        let label_width = visible
            .iter()
            .map(|i| visible_width(&sanitize(&items[*i].label)))
            .max()
            .unwrap_or(0);
        let mut out = Vec::new();
        for (row, i) in visible.iter().enumerate().skip(self.top).take(rows) {
            let active = row == self.cursor;
            let lead = if active { s.pointer() } else { " " };
            let state = match (self.single, self.chosen[*i]) {
                (true, _) => String::new(),
                (false, true) => "on   ".to_string(),
                (false, false) => format!("{}  ", s.dim("off")),
            };
            let label = sanitize(&items[*i].label);
            let label_pad = " ".repeat(label_width - visible_width(&label));
            let shown = if active {
                s.bold(&label)
            } else {
                label.clone()
            };
            let detail = if items[*i].detail.is_empty() {
                String::new()
            } else {
                format!("  {}", s.dim(&sanitize(&items[*i].detail)))
            };
            let lead = if active {
                s.bold(lead)
            } else {
                lead.to_string()
            };
            out.push(format!("{lead} {state}{shown}{label_pad}{detail}"));
        }
        out
    }

    fn footer_lines(&self, s: &Stream, hidden: usize) -> Vec<String> {
        let mut out = Vec::new();
        if hidden > 0 {
            let dots = if s.utf8 { "…" } else { "..." };
            out.push(s.dim(&format!("  {dots} {hidden} more")));
        }
        if self.again.is_some() {
            out.push(s.dim(&format!(
                "  {} again takes all {} chosen",
                if s.utf8 { "↵" } else { "return" },
                self.count()
            )));
        } else if self.filtering() {
            out.push(if self.filter.is_empty() {
                s.dim("  type to filter")
            } else {
                format!("  {} {}", s.dim("filter"), self.filter)
            });
        }
        out.push(s.dim(match (self.single, s.utf8) {
            (true, true) => "↑↓ move · ↵ choose · esc cancel",
            (true, false) => "up/down move, return choose, esc cancel",
            (false, true) => "↑↓ move · space on/off · ctrl-a all · ↵ confirm · esc cancel",
            (false, false) => "up/down move, space on/off, ctrl-a all, return confirm, esc cancel",
        }));
        out
    }
}

pub fn decode(bytes: &[u8]) -> Key {
    match bytes {
        [0x1b] => Key::Esc,
        [0x1b, b'[' | b'O', b'A'] => Key::Up,
        [0x1b, b'[' | b'O', b'B'] => Key::Down,
        [0x1b, ..] => Key::Other,
        [0x10] => Key::Up,
        [0x0e] => Key::Down,
        [b' '] => Key::Space,
        [0x01] => Key::All,
        [b'\r'] | [b'\n'] => Key::Enter,
        [0x03] => Key::Interrupt,
        [0x7f] | [0x08] => Key::Backspace,
        _ => match std::str::from_utf8(bytes)
            .ok()
            .and_then(|t| t.chars().next())
        {
            Some(c) if !c.is_control() => Key::Char(c),
            _ => Key::Other,
        },
    }
}

static SAVED: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());

type Restore = Vec<(std::ffi::CString, std::ffi::CString, Vec<u8>)>;

static ASIDES: AtomicPtr<Restore> = AtomicPtr::new(std::ptr::null_mut());

pub struct Asides;

pub fn protect_asides(pairs: &[(std::path::PathBuf, std::path::PathBuf)]) -> Asides {
    use std::os::unix::ffi::OsStrExt;
    let list: Restore = pairs
        .iter()
        .filter_map(|(original, aside)| {
            Some((
                std::ffi::CString::new(aside.as_os_str().as_bytes()).ok()?,
                std::ffi::CString::new(original.as_os_str().as_bytes()).ok()?,
                format!(
                    "\nheimr: stopped; the old copy is still at {}\n",
                    aside.display()
                )
                .into_bytes(),
            ))
        })
        .collect();
    let old = ASIDES.swap(Box::into_raw(Box::new(list)), Ordering::SeqCst);
    if !old.is_null() {
        drop(unsafe { Box::from_raw(old) });
    }
    Asides
}

impl Drop for Asides {
    fn drop(&mut self) {
        let list = ASIDES.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if list.is_null() {
            return;
        }
        let list = unsafe { Box::from_raw(list) };
        if std::thread::panicking() {
            for (aside, original, message) in list.iter() {
                if unsafe { libc::rename(aside.as_ptr(), original.as_ptr()) } != 0 {
                    let mut e = std::io::stderr();
                    let _ = e.write_all(message);
                }
            }
        }
    }
}

struct LastCall {
    words: Vec<std::ffi::CString>,
    args: Vec<*mut libc::c_char>,
    socket: std::ffi::CString,
    dir: std::ffi::CString,
}

static LAST_CALL: AtomicPtr<LastCall> = AtomicPtr::new(std::ptr::null_mut());

const LAST_CALL_ROUNDS: u32 = 200;

fn replace_last_call(new: *mut LastCall) {
    let old = LAST_CALL.swap(new, Ordering::SeqCst);
    if !old.is_null() {
        drop(unsafe { Box::from_raw(old) });
    }
}

pub struct Closing;

pub fn close_on_interrupt(words: &[&str], socket: &std::path::Path) -> Option<Closing> {
    use std::os::unix::ffi::OsStrExt;
    let path = |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_bytes()).ok();
    let words: Vec<std::ffi::CString> = words
        .iter()
        .map(|w| std::ffi::CString::new(*w).ok())
        .collect::<Option<_>>()?;
    let args = words
        .iter()
        .map(|w| w.as_ptr().cast_mut())
        .chain([std::ptr::null_mut()])
        .collect();
    replace_last_call(Box::into_raw(Box::new(LastCall {
        args,
        words,
        socket: path(socket)?,
        dir: path(socket.parent()?)?,
    })));
    Some(Closing)
}

impl Drop for Closing {
    fn drop(&mut self) {
        replace_last_call(std::ptr::null_mut());
    }
}

fn make_last_call() {
    let call = LAST_CALL.swap(std::ptr::null_mut(), Ordering::SeqCst);
    let Some(call) = (unsafe { call.as_ref() }) else {
        return;
    };
    let Some(program) = call.words.first() else {
        return;
    };
    unsafe {
        let mut child: libc::pid_t = 0;
        let started = libc::posix_spawnp(
            &mut child,
            program.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            call.args.as_ptr(),
            *libc::_NSGetEnviron(),
        );
        if started == 0 {
            for _ in 0..LAST_CALL_ROUNDS {
                if libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) != 0 {
                    break;
                }
                libc::poll(std::ptr::null_mut(), 0, 10);
            }
        }
        libc::unlink(call.socket.as_ptr());
        libc::rmdir(call.dir.as_ptr());
    }
}

struct Raw;

impl Raw {
    fn enter() -> std::io::Result<Raw> {
        Raw::with(|t| {
            t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            t.c_iflag &= !(libc::IXON | libc::ICRNL);
            t.c_cc[libc::VMIN] = 1;
            t.c_cc[libc::VTIME] = 0;
        })
    }

    fn with(change: impl FnOnce(&mut libc::termios)) -> std::io::Result<Raw> {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(0, &mut t) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let old = SAVED.swap(Box::into_raw(Box::new(t)), Ordering::SeqCst);
        if !old.is_null() {
            drop(unsafe { Box::from_raw(old) });
        }
        change(&mut t);
        if unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &t) } != 0 {
            let err = std::io::Error::last_os_error();
            drop(Raw);
            return Err(err);
        }
        Ok(Raw)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let saved = SAVED.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !saved.is_null() {
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, saved);
                drop(Box::from_raw(saved));
            }
        }
    }
}

fn read_key() -> std::io::Result<Key> {
    let mut first = [0u8; 1];
    if unsafe { libc::read(0, first.as_mut_ptr().cast(), 1) } != 1 {
        return Ok(Key::Esc);
    }
    let mut bytes = vec![first[0]];
    let more = |wait: i32| -> Option<u8> {
        let mut fd = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, wait) } <= 0 {
            return None;
        }
        let mut b = [0u8; 1];
        (unsafe { libc::read(0, b.as_mut_ptr().cast(), 1) } == 1).then_some(b[0])
    };
    if first[0] == 0x1b {
        while let Some(b) = more(30) {
            bytes.push(b);
            if bytes.len() >= 3 && (b.is_ascii_alphabetic() || b == b'~') {
                break;
            }
        }
    } else if first[0] >= 0xc0 {
        let need = if first[0] >= 0xf0 {
            3
        } else if first[0] >= 0xe0 {
            2
        } else {
            1
        };
        for _ in 0..need {
            match more(30) {
                Some(b) => bytes.push(b),
                None => break,
            }
        }
    }
    Ok(decode(&bytes))
}

fn size() -> (usize, usize) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(2, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 {
        (usize::from(ws.ws_col), usize::from(ws.ws_row.max(8)))
    } else {
        (80, 24)
    }
}

fn clear_drawn(w: &mut impl Write, drawn: usize) {
    if drawn == 0 {
        return;
    }
    let up = if drawn > 1 {
        format!("\x1b[{}A", drawn - 1)
    } else {
        String::new()
    };
    let _ = write!(w, "\r{up}\x1b[J");
}

pub fn pick(question: &str, items: &[PickItem]) -> std::io::Result<Option<Vec<bool>>> {
    pick_from(question, items, &vec![true; items.len()])
}

pub fn pick_from(
    question: &str,
    items: &[PickItem],
    chosen: &[bool],
) -> std::io::Result<Option<Vec<bool>>> {
    let question = sanitize(&in_project(question));
    let e = err();
    let mut picker = Picker::starting(items, chosen);
    match drive_picker(&question, items, &mut picker)? {
        Step::Done => {
            write_err(&format!(
                "{}{question} {}",
                e.mark(Mark::Prompt),
                e.dim(&format!("{} of {}", picker.count(), items.len()))
            ));
            Ok(Some(picker.result()))
        }
        _ => Ok(None),
    }
}

pub fn pick_one(question: &str, items: &[PickItem]) -> std::io::Result<Option<usize>> {
    let question = sanitize(&in_project(question));
    let e = err();
    let mut picker = Picker::one_of(items);
    match drive_picker(&question, items, &mut picker)? {
        Step::Done => {
            let at = picker.pointed();
            let label = at.map(|i| sanitize(&items[i].label)).unwrap_or_default();
            write_err(&format!(
                "{}{question} {}",
                e.mark(Mark::Prompt),
                e.dim(&label)
            ));
            Ok(at)
        }
        _ => Ok(None),
    }
}

fn drive_picker(question: &str, items: &[PickItem], picker: &mut Picker) -> std::io::Result<Step> {
    let _ = std::io::stdout().flush();
    flush_hints();
    crate::answers::forget();
    let e = err();
    let raw = Raw::enter()?;
    let mut w = std::io::stderr();
    let _ = write!(w, "\x1b[?25l");
    let mut drawn = 0;
    let outcome = loop {
        let (width, height) = size();
        let lines = picker.lines(question, items, &e, (width, height));
        clear_drawn(&mut w, drawn);
        let _ = write!(w, "{}", lines.join("\r\n"));
        let _ = w.flush();
        drawn = lines
            .iter()
            .map(|l| visible_width(l).max(1).div_ceil(width.max(1)))
            .sum();
        let was = picker.waiting_again();
        match picker.press(read_key()?) {
            Step::Continue => {
                if !was && picker.waiting_again() {
                    unsafe {
                        libc::tcflush(0, libc::TCIFLUSH);
                    }
                }
                continue;
            }
            other => break other,
        }
    };
    clear_drawn(&mut w, drawn);
    let _ = write!(w, "\x1b[?25h");
    let _ = w.flush();
    drop(raw);
    if outcome == Step::Interrupt {
        unsafe {
            libc::raise(libc::SIGINT);
        }
    }
    Ok(outcome)
}

const TICK: Duration = Duration::from_millis(80);
const SHOW_AFTER: Duration = Duration::from_millis(200);
const SHOW_ELAPSED_AFTER: Duration = Duration::from_secs(2);
const SHOW_DETAIL_AFTER: Duration = Duration::from_secs(10);

type Texts = Arc<Mutex<(String, String)>>;
type Running = (Arc<AtomicBool>, JoinHandle<()>);

static EPOCH: OnceLock<Instant> = OnceLock::new();
static SPINNING: Mutex<Option<Texts>> = Mutex::new(None);

fn frame(e: &Stream) -> &'static str {
    let frames: &'static [&'static str] = if e.utf8 {
        &["▘", "▀", "▝", "▐", "▗", "▄", "▖", "▌"]
    } else {
        &["|", "/", "-", "\\"]
    };
    let ticks = EPOCH.get_or_init(Instant::now).elapsed().as_millis() / TICK.as_millis();
    frames[ticks as usize % frames.len()]
}

fn next_tick() {
    let into = EPOCH.get_or_init(Instant::now).elapsed().as_nanos() % TICK.as_nanos();
    thread::sleep(TICK.saturating_sub(Duration::from_nanos(into as u64)));
}

fn draws(e: &Stream) -> bool {
    e.tty && terminal_level() != Level::None
}

pub struct Spinner {
    texts: Option<Texts>,
    running: Option<Running>,
    before: Option<(String, String)>,
}

impl Spinner {
    pub fn start(label: &str) -> Spinner {
        let mut spinner = Spinner {
            texts: None,
            running: None,
            before: None,
        };
        let e = err();
        if !draws(&e) || ui().quiet {
            return spinner;
        }
        let texts = (sanitize(label), String::new());
        let shown = SPINNING
            .lock()
            .ok()
            .and_then(|s| s.as_ref().map(Arc::clone));
        if let Some(shared) = shown {
            spinner.before = shared
                .lock()
                .ok()
                .map(|mut t| std::mem::replace(&mut *t, texts));
            spinner.texts = Some(shared);
            return spinner;
        }
        if CLEARING.load(Ordering::Relaxed) {
            return spinner;
        }
        let shared: Texts = Arc::new(Mutex::new(texts));
        if let Ok(mut s) = SPINNING.lock() {
            *s = Some(Arc::clone(&shared));
        }
        CLEARING.store(true, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spin(e, Arc::clone(&stop), Arc::clone(&shared));
        spinner.texts = Some(shared);
        spinner.running = Some((stop, handle));
        spinner
    }

    pub fn detail(&self, text: &str) {
        if let Some(shared) = &self.texts {
            if let Ok(mut t) = shared.lock() {
                t.1 = sanitize(text);
            }
        }
    }

    pub fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        if let (Some(shared), Some(before)) = (&self.texts, self.before.take()) {
            if let Ok(mut t) = shared.lock() {
                *t = before;
            }
        }
        if let Some((stop, handle)) = self.running.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = handle.join();
            if let Ok(mut s) = SPINNING.lock() {
                *s = None;
            }
            let _guard = DRAW.lock();
            CLEARING.store(false, Ordering::Relaxed);
            let mut w = std::io::stderr();
            let _ = w.write_all(b"\r\x1b[2K");
            let _ = w.flush();
        }
        self.texts = None;
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.finish();
    }
}

fn spin(e: Stream, stop: Arc<AtomicBool>, shared: Texts) -> JoinHandle<()> {
    thread::spawn(move || {
        let start = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let elapsed = start.elapsed();
            if elapsed >= SHOW_AFTER {
                let line = spinner_line(&e, &shared, elapsed, size().0);
                let _guard = DRAW.lock();
                let mut w = std::io::stderr();
                let _ = w.write_all(line.as_bytes());
                let _ = w.flush();
            }
            next_tick();
        }
    })
}

fn spinner_line(e: &Stream, shared: &Texts, elapsed: Duration, width: usize) -> String {
    let (label, detail) = shared
        .lock()
        .map(|t| (t.0.clone(), t.1.clone()))
        .unwrap_or_default();
    let time = if elapsed >= SHOW_ELAPSED_AFTER {
        format!("{}s", elapsed.as_secs())
    } else {
        String::new()
    };
    let label = shorten(&label, width.saturating_sub(time.len() + 4).max(8), e.utf8);
    let mut line = format!("{} {label}", frame(e));
    if !time.is_empty() {
        line.push_str(&format!(" {}", e.dim(&time)));
    }
    let room = width.saturating_sub(visible_width(&line) + 4);
    if elapsed >= SHOW_DETAIL_AFTER && !detail.is_empty() && room >= 8 {
        let detail = shorten(&detail, room, e.utf8);
        line.push_str(&format!(" {}", e.dim(&format!("{} {detail}", dot(e)))));
    }
    format!("\r\x1b[2K{line}")
}

static DRAW: Mutex<()> = Mutex::new(());

struct Board {
    title: String,
    done: usize,
    total: usize,
    detail: String,
}

fn elapsed_text(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

fn board_line(e: &Stream, b: &Board, elapsed: Duration, width: usize) -> String {
    if b.total == 0 {
        busy_line(e, b, elapsed, width)
    } else {
        bar_line(e, b, elapsed, width)
    }
}

fn busy_line(e: &Stream, b: &Board, elapsed: Duration, width: usize) -> String {
    let time = if elapsed >= SHOW_ELAPSED_AFTER {
        format!(" {}", elapsed_text(elapsed))
    } else {
        String::new()
    };
    let title = shorten(
        &b.title,
        width.saturating_sub(time.chars().count() + 6).max(8),
        e.utf8,
    );
    let room = width.saturating_sub(visible_width(&title) + time.chars().count() + 8);
    let detail = if b.detail.is_empty() || room < 8 {
        String::new()
    } else {
        format!(" {} {}", dot(e), shorten(&b.detail, room, e.utf8))
    };
    format!(
        "{} {}{}",
        frame(e),
        title,
        e.dim(&format!("{time}{detail}"))
    )
}

fn dot(e: &Stream) -> &'static str {
    if e.utf8 {
        "·"
    } else {
        "-"
    }
}

fn bar_line(e: &Stream, b: &Board, elapsed: Duration, width: usize) -> String {
    let (full, empty) = if e.utf8 { ("█", "░") } else { ("#", ".") };
    let filled = b.done.min(b.total) * 20 / b.total;
    let count = format!("{}/{}", b.done.min(b.total), b.total);
    let time = if elapsed >= SHOW_ELAPSED_AFTER {
        format!(" {} {}", dot(e), elapsed_text(elapsed))
    } else {
        String::new()
    };
    let title = shorten(
        &b.title,
        width
            .saturating_sub(2 + 2 + 20 + 2 + count.chars().count() + time.chars().count() + 2)
            .max(8),
        e.utf8,
    );
    let fixed =
        2 + visible_width(&title) + 2 + 20 + 2 + count.chars().count() + time.chars().count();
    let room = width.saturating_sub(fixed + 4);
    let detail = if b.detail.is_empty() || room < 8 {
        String::new()
    } else {
        format!(" {} {}", dot(e), shorten(&b.detail, room, e.utf8))
    };
    format!(
        "{} {}  {}{}  {}{}",
        frame(e),
        title,
        full.repeat(filled),
        e.dim(&empty.repeat(20 - filled)),
        count,
        e.dim(&format!("{detail}{time}"))
    )
}

pub fn progress_line(
    e: &Stream,
    title: &str,
    (done, total): (usize, usize),
    detail: &str,
    width: usize,
) -> String {
    let board = Board {
        title: title.to_string(),
        done,
        total,
        detail: detail.to_string(),
    };
    board_line(e, &board, Duration::ZERO, width)
}

type Drawing = (Arc<AtomicBool>, Arc<Mutex<Board>>, JoinHandle<()>);

pub struct Progress {
    running: Option<Drawing>,
}

impl Progress {
    pub fn start(title: &str, total: usize) -> Progress {
        let e = err();
        if !draws(&e) || ui().quiet {
            return Progress { running: None };
        }
        let board = Arc::new(Mutex::new(Board {
            title: sanitize(title),
            done: 0,
            total,
            detail: String::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, b) = (Arc::clone(&stop), Arc::clone(&board));
        CLEARING.store(true, Ordering::Relaxed);
        let handle = thread::spawn(move || {
            let start = Instant::now();
            while !s.load(Ordering::Relaxed) {
                let elapsed = start.elapsed();
                if elapsed >= SHOW_AFTER {
                    let (width, _) = size();
                    let line = match b.lock() {
                        Ok(b) => board_line(&e, &b, elapsed, width),
                        Err(_) => break,
                    };
                    let _guard = DRAW.lock();
                    let mut w = std::io::stderr();
                    let _ = w.write_all(format!("\r\x1b[2K{line}").as_bytes());
                    let _ = w.flush();
                }
                next_tick();
            }
        });
        Progress {
            running: Some((stop, board, handle)),
        }
    }

    pub fn set(&self, done: usize, detail: &str) {
        if let Some((_, b, _)) = &self.running {
            if let Ok(mut b) = b.lock() {
                b.done = done;
                b.detail = sanitize(detail);
            }
        }
    }

    fn clear(&self) {
        if self.running.is_some() {
            let mut w = std::io::stderr();
            let _ = w.write_all(b"\r\x1b[2K");
            let _ = w.flush();
        }
    }

    pub fn result(&self, mark: Mark, text: &str) {
        if silent() && !shown_when_quiet(mark) {
            return;
        }
        let _guard = DRAW.lock();
        self.clear();
        let o = out();
        FRESH.store(false, Ordering::Relaxed);
        let mut w = std::io::stdout();
        let _ = writeln!(w, "{}{}", o.mark(mark), sanitize(text));
        let _ = w.flush();
    }

    pub fn trace(&self, text: &str) {
        if !ui().verbose || ui().quiet {
            return;
        }
        let _guard = DRAW.lock();
        self.clear();
        let e = err();
        let mut w = std::io::stderr();
        let _ = writeln!(w, "{}", e.dim(&format!("  {}", sanitize(text))));
        let _ = w.flush();
    }

    pub fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        if let Some((stop, _, handle)) = self.running.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = handle.join();
            let _guard = DRAW.lock();
            CLEARING.store(false, Ordering::Relaxed);
            let mut w = std::io::stderr();
            let _ = w.write_all(b"\r\x1b[2K");
            let _ = w.flush();
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.finish();
    }
}

pub fn asking(text: &str) -> bool {
    if silent() {
        return false;
    }
    let _ = std::io::stdout().flush();
    flush_hints();
    let e = err();
    if !e.tty {
        event("INFO", text);
        return false;
    }
    for l in hang(&e.mark(Mark::Prompt), &sanitize(text), true) {
        write_err(&l);
    }
    true
}

static TITLED: AtomicBool = AtomicBool::new(false);
static TITLE: Mutex<String> = Mutex::new(String::new());
const TITLE_RESET: &str = "\x1b]0;\x07\x1b[23;0t";

pub fn flat(text: &str) -> String {
    text.chars()
        .filter(|c| !bidi(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn title_sequence(text: &str) -> String {
    let shown: String = flat(&crate::agent::without_secrets(text))
        .chars()
        .take(120)
        .collect();
    format!("\x1b]0;{shown}\x07")
}

pub fn title_start(text: &str) {
    if silent() || !draws(&err()) {
        return;
    }
    let text = in_project(text);
    if let Ok(mut title) = TITLE.lock() {
        title.clone_from(&text);
    }
    TITLED.store(true, Ordering::SeqCst);
    write_title(&format!("\x1b[22;0t{}", title_sequence(&text)));
}

pub fn title_show(text: &str) {
    if TITLED.load(Ordering::SeqCst) {
        write_title(&title_sequence(&in_project(text)));
    }
}

pub fn title_back() {
    if TITLED.load(Ordering::SeqCst) {
        let text = TITLE.lock().map(|t| t.clone()).unwrap_or_default();
        write_title(&title_sequence(&text));
    }
}

pub fn title_end() {
    if TITLED.swap(false, Ordering::SeqCst) {
        write_title(TITLE_RESET);
    }
}

fn write_title(sequence: &str) {
    let _drawing = DRAW.lock();
    let mut e = std::io::stderr();
    let _ = e.write_all(sequence.as_bytes());
    let _ = e.flush();
}

extern "C" fn on_interrupt(signal: libc::c_int) {
    let asides = ASIDES.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !asides.is_null() {
        for (aside, original, message) in unsafe { (*asides).iter() } {
            if unsafe { libc::rename(aside.as_ptr(), original.as_ptr()) } != 0 {
                unsafe {
                    libc::write(2, message.as_ptr().cast(), message.len());
                }
            }
        }
    }
    let saved = SAVED.load(Ordering::SeqCst);
    if !saved.is_null() {
        let show = b"\x1b[?25h";
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, saved);
            libc::write(2, show.as_ptr().cast(), show.len());
        }
    }
    if CLEARING.load(Ordering::Relaxed) {
        let clear = b"\r\x1b[2K";
        unsafe {
            libc::write(2, clear.as_ptr().cast(), clear.len());
        }
    }
    if TITLED.load(Ordering::SeqCst) {
        unsafe {
            libc::write(2, TITLE_RESET.as_ptr().cast(), TITLE_RESET.len());
        }
    }
    make_last_call();
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

fn install_interrupt() {
    for signal in [
        libc::SIGINT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGQUIT,
        libc::SIGPIPE,
    ] {
        unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0
                || current.sa_sigaction == libc::SIG_IGN
            {
                continue;
            }
            libc::signal(
                signal,
                on_interrupt as extern "C" fn(libc::c_int) as libc::sighandler_t,
            );
        }
    }
}
