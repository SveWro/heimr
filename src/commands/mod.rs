use crate::areas::{self, dock, files, packages, Area, AreaKind, FollowUp};
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{classify, short_opt, Entry, EntryId, Status, Unreadable, Val};
use crate::output::n;
use crate::plistutil;
use crate::precedence::remembered_elsewhere;
use crate::release;
use crate::runner;
use crate::search;
use crate::secrets::{self, veil::Veil};
use crate::state::State;
use crate::tomlutil::Layer;
use crate::ui::{self, Mark};
use crate::unicode::{composed, same};
use anyhow::{bail, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod apply;
mod capture;
mod check;
mod cleanup;
mod diff;
mod headless_forget;
mod info;
mod notes;
mod staged;
mod status;
mod switch;
mod toolchains;
mod tools;
mod touch_id;
pub(crate) mod undo;
mod upgrade;

pub use apply::*;
pub use capture::*;
pub use check::*;
pub use cleanup::*;
pub use diff::*;
pub use headless_forget::*;
pub use info::*;
pub use notes::*;
pub use staged::*;
pub use status::*;
pub use switch::*;
pub use toolchains::*;
use tools::*;
pub use touch_id::*;
pub use undo::*;
pub use upgrade::*;

pub struct Row {
    pub entry: Entry,
    pub status: Status,
}

#[derive(Serialize)]
struct JsonRow<'a> {
    area: &'a str,
    id: String,
    label: &'a str,
    status: Status,
    unreadable: bool,
    repo: Option<String>,
    mac: Option<String>,
    hidden: bool,
    needs_root: bool,
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    versions: Option<&'a crate::model::Versions>,
}

fn json_text(ctx: &Ctx, rows: &[&Row]) -> Result<String> {
    let veil = Veil::over(ctx);
    let shown: Vec<Row> = rows.iter().map(|r| veil.row(r)).collect();
    let pairs: Vec<(&Row, &Row)> = shown.iter().zip(rows.iter().copied()).collect();
    Ok(serde_json::to_string_pretty(&json_rows(&pairs))?)
}

fn is_hidden(shown: &Entry, held: &Entry) -> bool {
    let short = |side: &Option<Val>| side.as_ref().map(Val::short);
    let differs = |a, b| short(a) != short(b);
    differs(&shown.repo, &held.repo) || differs(&shown.mac, &held.mac)
}

fn json_rows<'a>(rows: &[(&'a Row, &Row)]) -> Vec<JsonRow<'a>> {
    rows.iter()
        .map(|(r, held)| JsonRow {
            area: r.entry.area().name(),
            id: r.entry.id.to_string(),
            label: &r.entry.label,
            status: r.status,
            unreadable: unreadable(r),
            repo: r.entry.repo.as_ref().map(|v| v.short()),
            mac: if unreadable(r) {
                None
            } else {
                r.entry.mac.as_ref().map(|v| v.short())
            },
            hidden: is_hidden(&r.entry, &held.entry),
            needs_root: r.entry.needs_root,
            note: json_note(&r.entry),
            versions: r.entry.versions.as_ref(),
        })
        .collect()
}

fn json_note(e: &Entry) -> Option<String> {
    let notes: Vec<String> = e.note.clone().into_iter().chain(login_note(e)).collect();
    (!notes.is_empty()).then(|| ui::local(&notes.join("; ")))
}

pub fn check_area(area: Option<&str>) -> Result<()> {
    if let Some(a) = area {
        if AreaKind::parse(a).is_none() {
            return Err(crate::ui::wrong_use(format!(
                "unknown area {a:?}; areas are {}",
                areas::names(&AreaKind::ALL)
            )));
        }
    }
    Ok(())
}

pub fn collect(
    ctx: &Ctx,
    state: &State,
    area: Option<&str>,
    filter: Option<&str>,
) -> Result<Vec<Row>> {
    let rows = collect_rows(ctx, state, area)?;
    Ok(match filter.map(|f| home_short(ctx, f)) {
        Some(f) => {
            let hit = rows
                .into_iter()
                .filter(|r| held_by(ctx, &r.entry, &f))
                .collect();
            only_that_key(hit, &f)
        }
        None => rows,
    })
}

fn held_by(ctx: &Ctx, e: &Entry, filter: &str) -> bool {
    let domain = match &e.id {
        EntryId::AppValue { app, .. } => ctx.desired.apps.get(app).map(|a| a.domain.as_str()),
        _ => None,
    };
    filter_matches(e, filter) || domain == Some(filter.trim())
}

fn is_key(r: &Row, filter: &str) -> bool {
    let id = r.entry.id.to_string();
    matches!(r.entry.id, EntryId::Default { .. }) && id == filter.trim().trim_end_matches('/')
}

fn only_that_key(mut rows: Vec<Row>, filter: &str) -> Vec<Row> {
    if rows.iter().any(|r| is_key(r, filter)) {
        rows.retain(|r| is_key(r, filter));
    }
    rows
}

pub fn undeclared(ctx: &Ctx, rows: &[Row], area: Option<&str>, filter: Option<&str>) -> Vec<Row> {
    let filter = filter.map(|f| home_short(ctx, f));
    let listed: HashSet<String> = rows.iter().map(|r| r.entry.key()).collect();
    areas::all()
        .iter()
        .filter(|a| Some(a.kind().name()) == area && ctx.is_managed(a.kind()))
        .flat_map(|a| a.undeclared(ctx))
        .filter(|e| !listed.contains(&e.key()))
        .filter(|e| filter.as_deref().is_none_or(|f| filter_matches(e, f)))
        .map(|entry| Row {
            status: classify(&entry, None),
            entry,
        })
        .collect()
}

pub fn scope_words(area: Option<&str>, filter: Option<&str>) -> String {
    let mut words = String::new();
    if let Some(a) = area {
        words.push_str(&format!(" {a}"));
    }
    if let Some(f) = filter.map(str::trim).filter(|f| !f.is_empty()) {
        words.push_str(&format!(" {}", crate::output::shell_quote(f)));
    }
    words
}

pub fn home_short(ctx: &Ctx, filter: &str) -> String {
    let home = ctx.home.to_string_lossy();
    match filter.trim().strip_prefix(home.as_ref()) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => filter.to_string(),
    }
}

pub fn search(
    ctx: &Ctx,
    state: &State,
    area: Option<&str>,
    filter: Option<&str>,
) -> Result<(Vec<Row>, bool)> {
    let rows = collect_rows(ctx, state, area)?;
    let Some(f) = filter.map(|f| home_short(ctx, f)) else {
        return Ok((rows, false));
    };
    let f = f.as_str();
    let (hit, rest): (Vec<Row>, Vec<Row>) =
        rows.into_iter().partition(|r| held_by(ctx, &r.entry, f));
    if !hit.is_empty() {
        return Ok((only_that_key(hit, f), false));
    }
    if f.trim().is_empty() {
        return Ok((rest, false));
    }
    let loose: Vec<Row> = rest
        .into_iter()
        .filter(|r| contains_name(&r.entry, f))
        .collect();
    let found = !loose.is_empty();
    Ok((loose, found))
}

fn contains_name(e: &Entry, part: &str) -> bool {
    let needle = part.trim().to_lowercase();
    e.id.to_string().to_lowercase().contains(&needle)
        || search_label(e).to_lowercase().contains(&needle)
}

thread_local! {
    static UNREAD: std::cell::RefCell<Vec<AreaKind>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn unread_areas() -> Vec<AreaKind> {
    UNREAD.with(|u| u.borrow().clone())
}

pub(crate) fn unread_code(code: i32) -> i32 {
    if unread_areas().is_empty() {
        code
    } else {
        1
    }
}

pub(crate) fn left_unread(code: i32) -> i32 {
    let unread = unread_areas();
    if unread.is_empty() {
        return code;
    }
    ui::done(
        Mark::Warn,
        &format!(
            "{} could not be read and {} left out; the warning above shows the reason.",
            areas::names(&unread),
            if unread.len() == 1 { "is" } else { "are" }
        ),
    );
    1
}

fn collect_rows(ctx: &Ctx, state: &State, area: Option<&str>) -> Result<Vec<Row>> {
    check_area(area)?;
    UNREAD.with(|u| u.borrow_mut().clear());
    let reading = ui::Spinner::start(match area {
        Some("packages") => "reading what is installed",
        _ => "reading this Mac",
    });
    let rows = read_rows(ctx, state, area, &mut |kind, e| skip_area(kind, &e));
    reading.stop();
    Ok(rows)
}

fn skip_area(kind: AreaKind, e: &anyhow::Error) {
    ui::warn(&format!("{kind}: {e:#} (area skipped)"));
    UNREAD.with(|u| u.borrow_mut().push(kind));
}

fn collect_packages(ctx: &Ctx, state: &State) -> (Vec<Row>, Result<Vec<String>>) {
    UNREAD.with(|u| u.borrow_mut().clear());
    if !ctx.is_managed(AreaKind::Packages) {
        return (Vec::new(), Ok(Vec::new()));
    }
    let reading = ui::Spinner::start("reading what is installed");
    let found = packages::entries_and_dependencies(ctx);
    let read = match found {
        Ok((entries, deps)) => {
            let rows = entries.into_iter().map(|e| row_of(ctx, e, state)).collect();
            (rows, Ok(deps))
        }
        Err(e) => {
            skip_area(AreaKind::Packages, &e);
            (Vec::new(), Err(e))
        }
    };
    reading.stop();
    read
}

fn row_of(ctx: &Ctx, e: Entry, state: &State) -> Row {
    let own = migrate_last(&e, state.last_seen(&e.key(), &e.repo_canon()));
    let own_mark = state.taken_back(&e.key()).map(String::from);
    let (last, wrote) = match own {
        Some(last) => (Some(last), own_mark),
        None => match remembered_elsewhere(ctx, state, &e) {
            Some((last, mark)) => (Some(last), own_mark.or(mark)),
            None => (None, own_mark),
        },
    };
    let status = match classify(&e, last.as_deref()) {
        Status::Apply => unless_taken_back(&e, wrote.as_deref()),
        Status::Capture if wrote.is_none() && has_stopped(&e) => Status::Apply,
        status => status,
    };
    Row { entry: e, status }
}

pub fn taken_back<'a>(state: &'a State, rows: &'a [Row]) -> impl Iterator<Item = &'a Row> {
    rows.iter()
        .filter(|r| r.status == Status::Capture && state.taken_back(&r.entry.key()).is_some())
}

fn has_stopped(e: &Entry) -> bool {
    e.area() == AreaKind::Services && e.repo == Some(Val::Present)
}

fn unless_taken_back(e: &Entry, wrote: Option<&str>) -> Status {
    let Some(wrote) = migrate_last(e, wrote) else {
        return Status::Apply;
    };
    match classify(e, Some(&wrote)) {
        Status::Capture => Status::Capture,
        _ => Status::Conflict,
    }
}

fn read_rows(
    ctx: &Ctx,
    state: &State,
    area: Option<&str>,
    skipped: &mut dyn FnMut(AreaKind, anyhow::Error),
) -> Vec<Row> {
    let mut rows = Vec::new();
    for a in areas::all() {
        if let Some(want) = area {
            if a.kind().name() != want {
                continue;
            }
        }
        if !ctx.is_managed(a.kind()) || (ctx.no_session && a.kind().needs_session()) {
            continue;
        }
        let entries = match a.entries(ctx) {
            Ok(v) => v,
            Err(e) => {
                skipped(a.kind(), e);
                continue;
            }
        };
        rows.extend(entries.into_iter().map(|e| row_of(ctx, e, state)));
    }
    rows
}

fn attention(r: &Row) -> bool {
    unreadable(r)
        || r.entry
            .note
            .as_deref()
            .map(|n| n.contains(files::LINK_ON_MAC) || n == areas::headless::VAULT_ON)
            .unwrap_or(false)
}

fn left_alone(rows: &[Row]) -> Vec<String> {
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for e in rows.iter().map(|r| &r.entry) {
        if e.unreadable != Some(Unreadable::LeftAlone) {
            continue;
        }
        let why = e.note.as_deref().unwrap_or_default();
        match reasons.iter_mut().find(|(known, _)| *known == why) {
            Some((_, labels)) => labels.push(&e.label),
            None => reasons.push((why, vec![&e.label])),
        }
    }
    let words = |(why, labels): (&str, Vec<&str>)| {
        let verb = if labels.len() == 1 { "is" } else { "are" };
        format!("{} {verb} left unchanged: {why}", labels.join(", "))
    };
    reasons.into_iter().map(words).collect()
}

fn unreadable_note(rows: &[Row]) -> String {
    let tagged = |kind: Unreadable| rows.iter().any(|r| r.entry.unreadable == Some(kind));
    let mut why = Vec::new();
    if tagged(Unreadable::Domain) {
        why.push("macOS keeps these settings from the terminal; Full Disk Access for it, in System Settings under Privacy & Security, opens them");
    }
    if tagged(Unreadable::File) {
        why.push("a file in the home folder could not be read");
    }
    if tagged(Unreadable::Repo) {
        why.push("a file in the repository could not be read, and heimr check names it");
    }
    if tagged(Unreadable::Unmerged) {
        why.push("Git could not merge a file in the repository, and heimr commit names the way to settle that, or git status in the submodule that holds it");
    }
    if tagged(Unreadable::Link) {
        why.push("a file in the repository lies behind a symbolic link heimr does not follow, and heimr check names it");
    }
    if tagged(Unreadable::List) {
        why.push("a package tool is installed but gave no list");
    }
    let setting_in = |area: AreaKind| {
        rows.iter()
            .any(|r| r.entry.unreadable == Some(Unreadable::Setting) && r.entry.area() == area)
    };
    if setting_in(AreaKind::Headless) {
        why.push("pmset, launchctl or a file under /Library/Preferences gave no value for a headless setting, or this Mac does not have it");
    }
    if setting_in(AreaKind::System) {
        why.push(
            "a tool of macOS gave no value for a system setting, and heimr status system names it",
        );
    }
    if setting_in(AreaKind::Wallpaper) {
        why.push("macOS did not report which desktop picture is set; System Settings under Privacy & Security, Automation, lets the terminal ask System Events for it");
    }
    let alone = left_alone(rows);
    if why.is_empty() && !alone.is_empty() {
        return alone.join("; ");
    }
    let others = match alone.is_empty() {
        true => String::new(),
        false => format!("; {}", alone.join("; ")),
    };
    format!(
        "not readable: {}{others}; heimr compares and remembers nothing there, and apply and capture leave these entries out",
        why.join("; ")
    )
}

fn note_unreadable(rows: &[Row]) {
    if rows.iter().any(unreadable) {
        ui::left_out_note(&unreadable_note(rows));
    }
}

fn unreadable_code(rows: &[Row], code: i32) -> i32 {
    let missed = |r: &Row| {
        matches!(
            r.entry.unreadable,
            Some(Unreadable::File | Unreadable::Repo | Unreadable::Unmerged | Unreadable::Link)
        )
    };
    let failed = rows.iter().any(missed) || (!rows.is_empty() && rows.iter().all(unreadable));
    if code == 0 && failed {
        1
    } else {
        code
    }
}

pub const ONLY_UNREADABLE: i32 = 5;

pub const REASONS_ABOVE: [&str; 2] = [", and the reason is above", ", and the reasons are above"];

fn for_a_reason(r: &Row) -> bool {
    r.entry.unreadable == Some(Unreadable::LeftAlone)
}

fn not_readable(rows: &[Row]) -> Option<String> {
    let count = count(rows, Status::Unreadable);
    let alone = rows.iter().filter(|r| for_a_reason(r)).count();
    let entries = n(count, "entry", "entries");
    let [reason, reasons] = REASONS_ABOVE;
    if alone > 0 && alone < count {
        let one = |n: usize, one: &'static str, more| if n == 1 { one } else { more };
        let unread = count - alone;
        return Some(format!(
            "{} {} not readable and {alone} more {} left out{reasons}",
            n(unread, "entry", "entries"),
            one(unread, "is", "are"),
            one(alone, "was", "were")
        ));
    }
    match (count, alone > 0) {
        (0, _) => None,
        (1, true) => Some(format!("{entries} was left out{reason}")),
        (_, true) => Some(format!("{entries} were left out{reasons}")),
        (1, false) => Some(format!("{entries} is not readable")),
        (_, false) => Some(format!("{entries} are not readable")),
    }
}

pub fn unreadable(r: &Row) -> bool {
    r.entry.unreadable.is_some()
}

fn migrate_last(e: &Entry, last: Option<&str>) -> Option<String> {
    let l = last?;
    if matches!(e.area(), AreaKind::Dock | AreaKind::Wallpaper) {
        return Some(composed(l));
    }
    if e.area() != AreaKind::Files {
        return Some(l.to_string());
    }
    let mode = |c: &str| c.rsplit_once(' ').map(|(_, m)| m.to_string());
    let (mac, repo) = (e.mac_canon(), e.repo_canon());
    if let Some((hash, form)) = l.rsplit_once(' ') {
        return Some(in_form_of(mode(&repo).as_deref(), mode(&mac), (hash, form)));
    }
    let with = format!("{l} ");
    if mac.starts_with(&with) && (mode(&mac) != Some("+x".into()) || mode(&repo) == mode(&mac)) {
        Some(mac)
    } else if repo.starts_with(&with) && mode(&mac) == mode(&repo) {
        Some(repo)
    } else {
        Some(l.to_string())
    }
}

fn runs(form: Option<&str>) -> bool {
    form == Some("+x")
        || form
            .and_then(|f| u32::from_str_radix(f, 8).ok())
            .is_some_and(|m| m & 0o111 != 0)
}

fn in_form_of(repo: Option<&str>, mac: Option<String>, (hash, form): (&str, &str)) -> String {
    let declared = |form: &str| form != "+x";
    match (repo.is_some_and(declared), declared(form)) {
        (false, true) if runs(Some(form)) => format!("{hash} +x"),
        (false, true) => hash.to_string(),
        (true, false) => match mac.filter(|m| runs(Some(m))) {
            Some(mac) => format!("{hash} {mac}"),
            None => format!("{hash} {form}"),
        },
        _ => format!("{hash} {form}"),
    }
}

fn bare_id(id: &str) -> &str {
    let id = id.strip_prefix("host:").unwrap_or(id);
    id.strip_prefix("whole:").unwrap_or(id)
}

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace()
        .map(|w| w.trim_matches(|c: char| ",()".contains(c)))
        .filter(|w| !w.is_empty())
        .collect()
}

fn search_label(e: &Entry) -> std::borrow::Cow<'_, str> {
    match e.id.package_of(packages::PackageKind::Cask) {
        Some(name) => format!("cask {name}").into(),
        None => e.label.as_str().into(),
    }
}

fn package_names(e: &Entry) -> Vec<&str> {
    let mut out = Vec::new();
    match &e.id {
        EntryId::Package(packages::PackageKind::Tap, _) => return out,
        EntryId::Package(_, name) => out.extend(name.rsplit('/').next()),
        EntryId::Toolchain(name) => {
            out.extend(name.rsplit('/').next());
            if name != "rustup" {
                out.push("rust");
            }
        }
        _ => return out,
    }
    if let Some(app) = &e.display {
        out.push(app);
    }
    out
}

fn has_package_name(e: &Entry, filter: &str) -> bool {
    package_names(e).iter().any(|n| same(n, filter))
}

pub fn filter_matches(e: &Entry, filter: &str) -> bool {
    let f = composed(filter.trim().trim_end_matches('/'));
    let f = f.as_str();
    if f.is_empty() {
        return true;
    }
    let under = format!("{f}/");
    let (id, name) = (composed(&e.id.to_string()), composed(&e.label));
    if [id.as_str(), bare_id(&id)]
        .iter()
        .any(|id| *id == f || id.starts_with(&under))
    {
        return true;
    }
    if name == f || name.starts_with(&under) || has_package_name(e, f) {
        return true;
    }
    let want = words(f);
    let label = composed(&search_label(e));
    let label = words(&label);
    match want.len() {
        0 => false,
        1 => label.contains(&f),
        n => label.windows(n).any(|w| w == want.as_slice()),
    }
}

pub fn names_entry(e: &Entry, filter: &str) -> bool {
    let filter = composed(filter.trim().trim_end_matches('/'));
    let filter = filter.as_str();
    let id = composed(&e.id.to_string());
    let short = matches!(
        e.area(),
        AreaKind::Packages | AreaKind::Services | AreaKind::Menubar | AreaKind::Terminal
    )
    .then(|| id.split_once('/').map(|(_, n)| n))
    .flatten();
    id == filter
        || bare_id(&id) == filter
        || composed(&e.label) == filter
        || short == Some(filter)
        || has_package_name(e, filter)
}

pub fn named<'a>(rows: &'a [Row], filter: Option<&'a str>) -> impl Fn(&Row) -> bool + 'a {
    let one_key = filter.is_some_and(|f| rows.iter().any(|r| is_key(r, f)));
    move |r| filter.is_some_and(|f| names_entry(&r.entry, f) && (!one_key || is_key(r, f)))
}

pub fn remember_here(ctx: &Ctx, rows: &[Row], state: &mut State) {
    if !ctx.has_no_section() {
        remember_in_sync(rows, state);
    }
}

pub fn remember_in_sync(rows: &[Row], state: &mut State) {
    for r in rows.iter().filter(|r| !unreadable(r)) {
        remember_row(r, state);
    }
}

fn remember_row(r: &Row, state: &mut State) {
    let (key, repo) = (r.entry.key(), r.entry.repo_canon());
    let agreed = r.status == Status::InSync && state.get(&key) != Some(repo.as_str());
    if agreed || still_captured(r, state) {
        state.set(&key, repo);
    } else {
        state.drop_captured(&key);
    }
    if r.status == Status::InSync {
        state.decide(&key);
        let alias = r.entry.versions.as_ref().and_then(|v| v.alias.as_ref());
        state.know_as(&key, alias.map(|a| a.real.as_str()));
    }
}

fn still_captured(r: &Row, state: &State) -> bool {
    r.entry.repo.is_some() && state.captured(&r.entry.key()) == Some(r.entry.repo_canon().as_str())
}

fn remember_before_capture(rows: &[Row], state: &mut State) {
    for r in rows.iter().filter(|r| !unreadable(r)) {
        if !still_captured(r, state) {
            remember_row(r, state);
        }
    }
}

fn not_for_this_mac(ctx: &Ctx, state: &State) -> bool {
    let others = state.owner().is_some_and(|owner| owner != ctx.machine);
    others || ctx.has_no_section() || crate::machines::held(ctx, state).is_some()
}

pub fn settle(ctx: &Ctx, state: &mut State, coming: Option<&Config>) -> Result<()> {
    if not_for_this_mac(ctx, state) {
        return Ok(());
    }
    let left_out =
        |kind, state: &State| kind == AreaKind::Packages && packages_settled(ctx, state, coming);
    let open = captured_but_open(ctx, &state.captured_keys());
    settle_areas(ctx, state, &left_out, &open)
}

fn captured_but_open(ctx: &Ctx, captured: &[String]) -> Vec<String> {
    let files = captured.iter().filter(|key| key.starts_with("files/"));
    let mut files: Vec<String> = files.cloned().collect();
    if files.is_empty() {
        return files;
    }
    let Ok(sources) = crate::copies::sources(ctx) else {
        return files;
    };
    let committed = |key: &String| {
        let mut of_key = sources
            .iter()
            .filter(|(rel, _)| EntryId::File(rel.to_string()).key() == *key);
        of_key.all(|(rel, layer)| {
            let copy = crate::copies::layer_dir(ctx, layer).join(rel);
            crate::repo::is_committed(ctx, &copy)
        })
    };
    files.retain(|key| !committed(key));
    files
}

pub fn settle_committed(ctx: &Ctx, state: &mut State) -> Result<()> {
    let captured = state.captured_keys();
    if captured.is_empty() || not_for_this_mac(ctx, state) {
        return Ok(());
    }
    settle_captured_packages(ctx, state, &captured);
    let touched = |kind: AreaKind| {
        let area = format!("{kind}/");
        captured.iter().any(|key| key.starts_with(&area))
    };
    let left_out = |kind, _: &State| kind == AreaKind::Packages || !touched(kind);
    let open = captured_but_open(ctx, &captured);
    settle_areas(ctx, state, &left_out, &open)
}

fn settle_captured_packages(ctx: &Ctx, state: &mut State, captured: &[String]) {
    let Ok(listed) = packages::listed_keys(&ctx.config, &ctx.machine) else {
        return;
    };
    let (present, absent) = (Val::Present.canon(), Val::Absent.canon());
    for key in captured.iter().filter(|k| k.starts_with("packages/")) {
        let value = state.captured(key).map(String::from);
        if listed.contains(key) && value.as_ref() == Some(&present) {
            state.set(key, present.clone());
        } else if !listed.contains(key) && value.as_ref() == Some(&absent) {
            state.forget(key);
        }
    }
}

fn settle_areas(
    ctx: &Ctx,
    state: &mut State,
    left_out: &dyn Fn(AreaKind, &State) -> bool,
    open: &[String],
) -> Result<()> {
    let reading = ui::Spinner::start("reading this Mac");
    let mut unread = Vec::new();
    let mut rows = Vec::new();
    for kind in AreaKind::ALL {
        if left_out(kind, state) {
            unread.push(kind);
            continue;
        }
        let area = Some(kind.name());
        rows.extend(read_rows(ctx, state, area, &mut |k, _| unread.push(k)));
    }
    reading.stop();
    let settled = rows.iter().filter(|r| !unreadable(r));
    for r in settled.filter(|r| !open.contains(&r.entry.key())) {
        remember_row(r, state);
    }
    forget_unlisted(ctx, &rows, &unread, state);
    state.save(ctx.sys)
}

fn keep_under_new_names(ctx: &Ctx, rows: &[Row], state: &mut State) {
    for e in rows.iter().map(|r| &r.entry).filter(|e| e.repo.is_some()) {
        let key = e.key();
        if state.last_seen(&key, &e.repo_canon()).is_some() {
            continue;
        }
        if let Some((value, mark)) = remembered_elsewhere(ctx, state, e) {
            state.set(&key, value);
            if let Some(wrote) = mark {
                state.take_back(&key, wrote);
            }
        }
    }
}

fn packages_settled(ctx: &Ctx, state: &State, coming: Option<&Config>) -> bool {
    let listed = |c: &Config| packages::listed_keys(c, &ctx.machine).ok();
    let (Some(now), Some(then)) = (listed(&ctx.config), coming.and_then(listed)) else {
        return false;
    };
    let present = Val::Present.canon();
    now.symmetric_difference(&then).all(|key| {
        if now.contains(key) {
            state.get(key) == Some(present.as_str()) && state.captured(key).is_none()
        } else {
            !state.knows(key)
        }
    })
}

fn forget_unlisted(ctx: &Ctx, rows: &[Row], unread: &[AreaKind], state: &mut State) {
    keep_under_new_names(ctx, rows, state);
    let spared: Vec<String> = areas::all()
        .iter()
        .map(|a| a.kind())
        .filter(|k| {
            !ctx.is_managed(*k) || (ctx.no_session && k.needs_session()) || unread.contains(k)
        })
        .map(|k| format!("{k}/"))
        .collect();
    let listed = rows.iter().map(|r| &r.entry).filter(|e| in_repository(e));
    state.keep_only(&listed.map(Entry::key).collect(), &spared);
}

fn forget_unlisted_settings(ctx: &Ctx, state: &mut State) {
    if not_for_this_mac(ctx, state) {
        return;
    }
    let settings = [
        AreaKind::Defaults,
        AreaKind::Apps,
        AreaKind::Appearance,
        AreaKind::Menubar,
        AreaKind::Terminal,
        AreaKind::Dock,
    ];
    let mut spared = AreaKind::ALL.to_vec();
    spared.retain(|kind| !settings.contains(kind));
    let mut rows = Vec::new();
    for kind in settings {
        let area = Some(kind.name());
        rows.extend(read_rows(ctx, state, area, &mut |k, _| spared.push(k)));
    }
    forget_unlisted(ctx, &rows, &spared, state);
}

fn in_repository(e: &Entry) -> bool {
    e.repo.is_some() || e.unreadable == Some(Unreadable::Repo)
}

pub fn settle_capture(ctx: &Ctx, state: &mut State, id: &EntryId) {
    if state.captured(&id.key()).is_none() {
        return;
    }
    let rows = read_rows(ctx, state, Some(id.area().name()), &mut |_, _| {});
    if let Some(row) = rows
        .iter()
        .find(|r| r.entry.id == *id && still_captured(r, state))
    {
        state.set(&id.key(), row.entry.repo_canon());
    }
}

pub fn settle_entry(ctx: &Ctx, state: &mut State, id: &EntryId) -> Result<Option<Status>> {
    let fresh = crate::repo::reload(ctx)?;
    if !fresh.is_managed(id.area()) {
        return Ok(None);
    }
    let rows = read_rows(&fresh, state, Some(id.area().name()), &mut |_, _| {});
    let Some(row) = rows.into_iter().find(|r| r.entry.id == *id) else {
        return Ok(None);
    };
    let status = row.status;
    if status == Status::InSync {
        remember_row(&row, state);
    }
    Ok(Some(status))
}

pub fn settle_files(ctx: &Ctx, state: &mut State, ids: &[EntryId]) -> Result<()> {
    if !ids
        .iter()
        .any(|id| matches!(id, EntryId::File(rel) if crate::copies::deciding(ctx, rel).is_some()))
    {
        return Ok(());
    }
    let fresh = crate::repo::reload(ctx)?;
    if !fresh.is_managed(AreaKind::Files) {
        return Ok(());
    }
    let rows = read_rows(&fresh, state, Some(AreaKind::Files.name()), &mut |_, _| {});
    for row in rows.iter().filter(|r| ids.contains(&r.entry.id)) {
        if row.status == Status::InSync {
            remember_row(row, state);
        }
    }
    Ok(())
}

pub(crate) fn shown(e: &Entry, v: &Option<Val>) -> String {
    if e.area() == AreaKind::Menubar {
        return match v {
            Some(Val::Present) => "shown".into(),
            _ => "hidden".into(),
        };
    }
    if e.area() == AreaKind::Services {
        return areas::services::state_words(&e.id, v.as_ref());
    }
    if e.area() == AreaKind::DefaultApps && v.is_none() {
        return "no app".into();
    }
    if let EntryId::Appearance(friendly) = &e.id {
        let p = match v {
            Some(Val::Plist(p)) => Some(p),
            _ => None,
        };
        if let Some(f) = crate::areas::appearance::to_friendly(friendly, p) {
            return f.to_string().trim().to_string();
        }
    }
    short_opt(v)
}

fn login_note(e: &Entry) -> Option<String> {
    let (repo, mac) = (e.repo.as_ref()?, e.mac.as_ref()?);
    crate::agent::login_note(&repo.canon(), &mac.canon())
}

fn values(e: &Entry, mac_first: bool) -> String {
    let extra = match (&e.repo, &e.mac) {
        (Some(Val::List(r)), Some(Val::List(m))) => dock::first_difference(r, m),
        _ => String::new(),
    };
    let hidden = login_note(e).map(|n| n + "; ").unwrap_or_default();
    let o = ui::out();
    let repo = format!("{} {}", o.repo(), shown(e, &e.repo));
    let mac = format!("{} {}", o.mac(), shown(e, &e.mac));
    if mac_first {
        format!("{hidden}{mac}, {repo}{extra}")
    } else {
        format!("{hidden}{repo}, {mac}{extra}")
    }
}

fn detail(veil: &Veil, r: &Row) -> String {
    let r = &veil.row(r);
    if unreadable(r) {
        return r.entry.note.clone().unwrap_or_default();
    }
    let mut d = match r.status {
        Status::InSync => String::new(),
        Status::Capture => values(&r.entry, true),
        Status::Unmanaged if matches!(r.entry.mac, Some(Val::Manual(_))) => {
            "installed by hand and not in the repo".into()
        }
        Status::Apply | Status::New | Status::Conflict
            if matches!(r.entry.mac, Some(Val::Manual(_))) =>
        {
            if r.entry
                .note
                .as_deref()
                .is_some_and(|n| n.contains(packages::OTHER_FOLDER))
            {
                "installed by hand".into()
            } else {
                "installed by hand; apply lets Homebrew take it over".into()
            }
        }
        Status::Unmanaged if r.entry.area() == AreaKind::Packages => {
            "installed but not in the repo".into()
        }
        Status::Unmanaged
            if matches!(r.entry.area(), AreaKind::Services | AreaKind::DefaultApps) =>
        {
            format!("{}, but not in the repo", shown(&r.entry, &r.entry.mac))
        }
        Status::Unmanaged => "on this Mac but not in the repo".into(),
        _ => values(&r.entry, false),
    };
    if let Some(n) = &r.entry.note {
        if !d.is_empty() {
            d.push_str("; ");
        }
        d.push_str(n);
    }
    if r.entry.needs_root && r.status == Status::Apply {
        d.push_str("; needs root");
    }
    if let Some(v) = r.entry.versions.as_ref().and_then(|v| v.newer()) {
        if !d.is_empty() {
            d.push_str("; ");
        }
        d.push_str(&v);
    }
    d
}

fn the(count: usize, one: &str) -> String {
    if count == 1 {
        one.to_string()
    } else {
        format!("the {count}")
    }
}

fn newer_version(r: &Row) -> Option<String> {
    r.entry.versions.as_ref().and_then(|v| v.newer())
}

pub fn updates_waiting(ctx: &Ctx, rows: &[Row]) -> Option<usize> {
    let packages = |r: &&Row| r.entry.area() == AreaKind::Packages;
    let unread = unread_areas().contains(&AreaKind::Packages)
        || rows.iter().any(|r| packages(&r) && unreadable(r));
    if unread || !ctx.is_managed(AreaKind::Packages) {
        return None;
    }
    let behind = |r: &&Row| {
        let versions = r.entry.versions.as_ref();
        versions.is_some_and(|v| v.outdated && !v.held)
    };
    Some(rows.iter().filter(behind).count())
}

fn version_tag(ctx: &Ctx, r: &Row) -> &'static str {
    let Some(v) = r.entry.versions.as_ref() else {
        return "";
    };
    match (&r.entry.mac, v.held) {
        (Some(Val::Manual(_)), _) => "installed by hand",
        (_, true) if v.brew_pinned => "pinned with brew pin",
        (_, true) if packages::pinned_in_repo(ctx, &r.entry.id, &v.installed) => {
            "pinned in the repo"
        }
        (_, true) if tool_kind(r).is_some() => "pinned in uv",
        (_, true) => "pinned with brew pin",
        _ if v.updates_itself => "updates itself",
        _ => "",
    }
}

fn brew_pinned(r: &Row, kind: packages::PackageKind) -> bool {
    r.entry.id.package_of(kind).is_some()
        && r.entry.versions.as_ref().is_some_and(|v| v.brew_pinned)
}

fn count(rows: &[Row], s: Status) -> usize {
    rows.iter().filter(|r| r.status == s).count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Repo,
    Mac,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PlanOptions {
    pub all: bool,
    pub json: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ApplyOptions {
    pub all: bool,
    pub yes: bool,
    pub for_fleet: bool,
    pub name_run: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StatusOptions {
    pub show_all: bool,
    pub json: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureOptions<'a> {
    pub all: bool,
    pub to: Option<&'a str>,
    pub move_in_sync: bool,
    pub yes: bool,
    pub asks_first: bool,
    pub allow_text: bool,
}

impl PlanOptions {
    pub fn all(self, all: bool) -> Self {
        PlanOptions { all, ..self }
    }

    pub fn json(self, json: bool) -> Self {
        PlanOptions { json, ..self }
    }
}

impl ApplyOptions {
    pub fn all(self, all: bool) -> Self {
        ApplyOptions { all, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        ApplyOptions { yes, ..self }
    }

    pub fn for_fleet(self, for_fleet: bool) -> Self {
        ApplyOptions { for_fleet, ..self }
    }

    pub fn name_run(self, name_run: bool) -> Self {
        ApplyOptions { name_run, ..self }
    }
}

impl StatusOptions {
    pub fn show_all(self, show_all: bool) -> Self {
        StatusOptions { show_all, ..self }
    }

    pub fn json(self, json: bool) -> Self {
        StatusOptions { json, ..self }
    }
}

impl<'a> CaptureOptions<'a> {
    pub fn all(self, all: bool) -> Self {
        CaptureOptions { all, ..self }
    }

    pub fn allow_text(self, allow_text: bool) -> Self {
        CaptureOptions { allow_text, ..self }
    }

    pub fn asks_first(self, asks_first: bool) -> Self {
        CaptureOptions { asks_first, ..self }
    }

    pub fn to(self, to: Option<&'a str>) -> Self {
        CaptureOptions { to, ..self }
    }

    pub fn move_in_sync(self, move_in_sync: bool) -> Self {
        CaptureOptions {
            move_in_sync,
            ..self
        }
    }

    pub fn yes(self, yes: bool) -> Self {
        CaptureOptions { yes, ..self }
    }
}

pub fn selection<'a>(rows: &'a [Row], side: Side, all: bool, filter: Option<&str>) -> Vec<&'a Row> {
    let named = named(rows, filter);
    rows.iter()
        .filter(|r| takes(r, side, all || named(r)))
        .collect()
}

pub fn takes(r: &Row, side: Side, asked: bool) -> bool {
    match r.status {
        Status::Apply => side == Side::Repo || asked,
        Status::Capture => side == Side::Mac || asked,
        Status::New | Status::Conflict => asked,
        Status::InSync | Status::Unmanaged | Status::Unreadable => false,
    }
}

fn area_by_kind(areas: &[Box<dyn Area>], kind: AreaKind) -> &dyn Area {
    areas
        .iter()
        .find(|a| a.kind() == kind)
        .map(|a| a.as_ref())
        .expect("known area")
}

fn pick_rows<'a>(
    question: &str,
    sel: Vec<&'a Row>,
    start: &[bool],
    detail_of: &dyn Fn(usize, &Row) -> String,
) -> Result<Option<Vec<usize>>> {
    let width = sel
        .iter()
        .map(|r| r.entry.area().name().len())
        .max()
        .unwrap_or(0);
    let items: Vec<ui::PickItem> = sel
        .iter()
        .enumerate()
        .map(|(i, r)| ui::PickItem {
            label: format!("{:<width$}  {}", r.entry.area(), r.entry.label),
            detail: detail_of(i, r),
        })
        .collect();
    Ok(ui::pick_from(question, &items, start)?.map(|chosen| {
        chosen
            .iter()
            .enumerate()
            .filter(|(_, c)| **c)
            .map(|(i, _)| i)
            .collect()
    }))
}

fn nothing(ctx: &Ctx, rows: &[Row], area: Option<&str>, filter: Option<&str>, otherwise: &str) {
    if ctx.only_controls() {
        ui::done(Mark::Skip, &controls_only(ctx));
        return;
    }
    if let Some(off) = named_area_off(ctx, area) {
        ui::done(Mark::Skip, &off);
        return;
    }
    match filter {
        Some(f) if rows.is_empty() => {
            ui::hint(
                &format!(
                    "heimr status {}{}",
                    area.map(|a| format!("{a} ")).unwrap_or_default(),
                    crate::output::shell_quote(f)
                ),
                "searches more loosely",
            );
            ui::done(
                Mark::Skip,
                &format!("Nothing matches {f:?} on {}.", ctx.machine),
            );
        }
        _ if rows.iter().any(unreadable) => ui::done(Mark::Warn, otherwise),
        None if rows.is_empty() && area.is_none() => {
            ui::done(Mark::Skip, areas_off(ctx).as_deref().unwrap_or(otherwise));
        }
        _ => ui::done(Mark::Skip, otherwise),
    }
}

fn note_unseen_services(ctx: &Ctx, area: Option<&str>, filter: Option<&str>) {
    let asked = area == Some(AreaKind::Services.name()) && filter.is_none();
    if let Some(text) = asked.then(|| areas::services::unseen_note(ctx)).flatten() {
        ui::note(&text);
    }
}

fn areas_off(ctx: &Ctx) -> Option<String> {
    let mut off = AreaKind::ALL.to_vec();
    off.retain(|a| !ctx.is_managed(*a));
    if off.is_empty() {
        return None;
    }
    let what = match off.len() == AreaKind::ALL.len() {
        true => "every area, so heimr leaves this Mac unchanged".into(),
        false => format!(
            "{}, and {CONFIG_FILE} has nothing for the other areas",
            areas::names(&off)
        ),
    };
    let who = &ctx.machine;
    Some(format!(
        "Nothing is managed for {who}: [manage] switches off {what}."
    ))
}

fn named_area_off(ctx: &Ctx, area: Option<&str>) -> Option<String> {
    switched_off(ctx, area.and_then(AreaKind::parse)?)
}

pub(crate) fn switched_off(ctx: &Ctx, area: AreaKind) -> Option<String> {
    if ctx.only_controls() {
        return Some(controls_text(ctx));
    }
    (!ctx.is_managed(area)).then(|| {
        format!(
            "{area} is switched off for {} with [manage] {area} = false, so heimr leaves it unchanged.",
            ctx.machine
        )
    })
}

fn controls_only(ctx: &Ctx) -> String {
    ui::hint("heimr fleet status", "shows the others");
    controls_text(ctx)
}

fn controls_text(ctx: &Ctx) -> String {
    format!(
        "{} only controls the other Macs of this repository, so heimr leaves it unchanged.",
        ctx.machine
    )
}

pub(crate) fn config_warning(ctx: &Ctx) {
    if let Some(problem) = base_problems_here(ctx).first() {
        ui::warn(&format!("{problem}. heimr apply stops until that is fixed"));
    }
    let Ok(doc) = ctx.load_doc() else {
        return;
    };
    let unknown = unknown_config_keys(&doc);
    let Some(first) = unknown.first() else {
        return;
    };
    ui::warn(&format!(
        "{CONFIG_FILE} has {} heimr does not recognize, so part of it is not read ({}); heimr check lists them, and heimr apply stops until they are fixed",
        n(unknown.len(), "key", "keys"),
        first.split(':').next().unwrap_or(first)
    ));
}
