use crate::areas::{self, dock, files, packages, Area, AreaKind, FollowUp};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{classify, short_opt, Entry, EntryId, Status, Unreadable, Val};
use crate::output::n;
use crate::plistutil;
use crate::release;
use crate::runner;
use crate::search;
use crate::state::State;
use crate::tomlutil::Layer;
use crate::ui::{self, Mark};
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
mod info;
mod notes;
mod status;
mod switch;
mod toolchains;
mod upgrade;

pub use apply::*;
pub use capture::*;
pub use check::*;
pub use cleanup::*;
pub use diff::*;
pub use info::*;
pub use notes::*;
pub use status::*;
pub use switch::*;
pub use toolchains::*;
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
    needs_root: bool,
    note: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    versions: Option<&'a crate::model::Versions>,
}

fn json_rows<'a>(rows: &'a [&'a Row]) -> Vec<JsonRow<'a>> {
    rows.iter()
        .map(|r| JsonRow {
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
            needs_root: r.entry.needs_root,
            note: r.entry.note.as_deref(),
            versions: r.entry.versions.as_ref(),
        })
        .collect()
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
        Some(f) => rows
            .into_iter()
            .filter(|r| filter_matches(&r.entry, &f))
            .collect(),
        None => rows,
    })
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
            entry,
            status: Status::Unmanaged,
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
        rows.into_iter().partition(|r| filter_matches(&r.entry, f));
    if !hit.is_empty() {
        return Ok((hit, false));
    }
    let needle = f.trim().to_lowercase();
    if needle.is_empty() {
        return Ok((rest, false));
    }
    let loose: Vec<Row> = rest
        .into_iter()
        .filter(|r| {
            r.entry.id.to_string().to_lowercase().contains(&needle)
                || search_label(&r.entry).to_lowercase().contains(&needle)
        })
        .collect();
    let found = !loose.is_empty();
    Ok((loose, found))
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
            "{} could not be read and {} left out; the warning above says why.",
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
                ui::warn(&format!("{}: {e:#} (area skipped)", a.kind()));
                UNREAD.with(|u| u.borrow_mut().push(a.kind()));
                continue;
            }
        };
        for e in entries {
            let last = migrate_last(&e, state.get(&e.key()));
            let status = classify(&e, last.as_deref());
            rows.push(Row { entry: e, status });
        }
    }
    reading.stop();
    Ok(rows)
}

fn attention(r: &Row) -> bool {
    unreadable(r)
        || r.entry
            .note
            .as_deref()
            .map(|n| n.contains(files::LINK_ON_MAC))
            .unwrap_or(false)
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
    if setting_in(AreaKind::Wallpaper) {
        why.push("macOS did not say which desktop picture is set");
    }
    format!(
        "not readable: {}; heimr compares and remembers nothing there, and apply and capture leave these entries out",
        why.join("; ")
    )
}

pub fn unreadable(r: &Row) -> bool {
    r.entry.unreadable.is_some()
}

fn migrate_last(e: &Entry, last: Option<&str>) -> Option<String> {
    let l = last?;
    if e.area() != AreaKind::Files || l.contains(' ') {
        return Some(l.to_string());
    }
    let with = format!("{l} ");
    let mode = |c: &str| c.rsplit_once(' ').map(|(_, m)| m.to_string());
    let (mac, repo) = (e.mac_canon(), e.repo_canon());
    if mac.starts_with(&with) && (mode(&mac) != Some("+x".into()) || mode(&repo) == mode(&mac)) {
        Some(mac)
    } else if repo.starts_with(&with) && mode(&mac) == mode(&repo) {
        Some(repo)
    } else {
        Some(l.to_string())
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

pub fn filter_matches(e: &Entry, filter: &str) -> bool {
    let f = filter.trim().trim_end_matches('/');
    if f.is_empty() {
        return true;
    }
    let under = format!("{f}/");
    let id = e.id.to_string();
    if [id.as_str(), bare_id(&id)]
        .iter()
        .any(|id| *id == f || id.starts_with(&under))
    {
        return true;
    }
    if e.label == f || e.label.starts_with(&under) || package_names(e).contains(&f) {
        return true;
    }
    let want = words(f);
    let label = search_label(e);
    let label = words(&label);
    match want.len() {
        0 => false,
        1 => label.contains(&f),
        n => label.windows(n).any(|w| w == want.as_slice()),
    }
}

pub fn names_entry(e: &Entry, filter: &str) -> bool {
    let filter = filter.trim().trim_end_matches('/');
    let id = e.id.to_string();
    let short = matches!(
        e.area(),
        AreaKind::Packages | AreaKind::Menubar | AreaKind::Terminal
    )
    .then(|| id.split_once('/').map(|(_, n)| n))
    .flatten();
    id == filter
        || bare_id(&id) == filter
        || e.label == filter
        || short == Some(filter)
        || package_names(e).contains(&filter)
}

pub fn remember_in_sync(rows: &[Row], state: &mut State) {
    for r in rows {
        if r.status == Status::InSync
            && state.get(&r.entry.key()) != Some(r.entry.repo_canon().as_str())
        {
            state.set(&r.entry.key(), r.entry.repo_canon());
        }
    }
}

fn shown(e: &Entry, v: &Option<Val>) -> String {
    if e.area() == AreaKind::Menubar {
        return match v {
            Some(Val::Present) => "shown".into(),
            _ => "hidden".into(),
        };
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

fn values(e: &Entry, mac_first: bool) -> String {
    let extra = match (&e.repo, &e.mac) {
        (Some(Val::List(r)), Some(Val::List(m))) => dock::first_difference(r, m),
        _ => String::new(),
    };
    let o = ui::out();
    let repo = format!("{} {}", o.repo(), shown(e, &e.repo));
    let mac = format!("{} {}", o.mac(), shown(e, &e.mac));
    if mac_first {
        format!("{mac}, {repo}{extra}")
    } else {
        format!("{repo}, {mac}{extra}")
    }
}

fn detail(r: &Row) -> String {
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
                .is_some_and(|n| n.contains(packages::FOLDER_FIRST))
            {
                "installed by hand".into()
            } else {
                "installed by hand; apply lets Homebrew take it over".into()
            }
        }
        Status::Unmanaged if r.entry.area() == AreaKind::Packages => {
            "installed but not in the repo".into()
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
    let named = |r: &Row| filter.map(|f| names_entry(&r.entry, f)).unwrap_or(false);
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
        _ => match area.and_then(AreaKind::parse).filter(|a| !ctx.is_managed(*a)) {
            Some(a) => ui::done(
                Mark::Skip,
                &format!(
                    "{a} is switched off for {} with [manage] {a} = false, so heimr leaves it alone.",
                    ctx.machine
                ),
            ),
            None => ui::done(Mark::Skip, otherwise),
        },
    }
}

pub(crate) fn config_warning(ctx: &Ctx) {
    let Ok(doc) = ctx.load_doc() else {
        return;
    };
    let unknown = unknown_config_keys(&doc);
    let Some(first) = unknown.first() else {
        return;
    };
    ui::warn(&format!(
        "{CONFIG_FILE} has {} heimr does not know, so part of it is not read ({}); heimr check lists them, and heimr apply stops until they are fixed",
        n(unknown.len(), "key", "keys"),
        first.split(':').next().unwrap_or(first)
    ));
}
