use crate::areas::defaults::try_read_domain;
use crate::areas::{
    appearance, dock, files, menubar, packages, services, system, terminal, wallpaper, AreaKind,
};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::plistutil;
use crate::secrets;
use crate::state::State;
use crate::system::{is_unfinished, System};
use crate::ui;
use crate::unicode::composed;
use anyhow::{bail, Result};
use plist::{Dictionary, Value};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const RUNS: usize = 10;
const FORMAT: u32 = 1;
const LARGEST_VALUE: usize = 1024 * 1024;
const LARGEST_SUM: usize = 4 * LARGEST_VALUE;
const LARGEST_RUN: usize = 16 * LARGEST_VALUE;
const LARGEST_NOTE: u64 = 64 * 1024;
pub const UNDOS_KEPT: usize = 32;
const LARGEST_FOLDER: u64 = 32 * LARGEST_VALUE as u64;

const NOTHING: &str = "absent";
const LINK: &str = "link";
const SEALED: &str = "sealed ";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Before {
    Absent,
    Value(String),
    Withheld(String),
}

impl Before {
    pub fn value(&self) -> Option<Option<Value>> {
        match self {
            Before::Absent => Some(None),
            Before::Value(xml) => plistutil::parse(xml.as_bytes()).map(Some),
            Before::Withheld(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppOf {
    pub domain: String,
    pub process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    pub wanted: String,
    pub expected: String,
    pub before: Before,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppOf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub begun: Option<Begun>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Begun {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reloads: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub found: BTreeMap<String, String>,
}

pub fn id_of(key: &str) -> Option<EntryId> {
    let (area, text) = key.split_once('/')?;
    EntryId::parse(AreaKind::parse(area)?, text)
}

impl Change {
    pub fn id(&self) -> Option<EntryId> {
        let app = self.app.as_ref().and_then(|a| a.name.as_deref());
        let key = app.and_then(|app| {
            let text = self.key.strip_prefix(AreaKind::Apps.name())?;
            let key = text.strip_prefix('/')?.strip_prefix(app)?;
            key.strip_prefix('/')
        });
        match (app, key) {
            (Some(app), Some(key)) => Some(EntryId::AppValue {
                app: app.to_string(),
                key: key.to_string(),
            }),
            _ if self.slashes() > 1 => self.app_by_label(),
            _ => id_of(&self.key),
        }
    }

    fn slashes(&self) -> usize {
        let text = self.key.strip_prefix(AreaKind::Apps.name());
        let text = text.and_then(|t| t.strip_prefix('/'));
        text.map_or(0, |t| t.matches('/').count())
    }

    fn app_by_label(&self) -> Option<EntryId> {
        let (_, text) = self.key.split_once('/')?;
        text.match_indices('/').find_map(|(at, _)| {
            let (app, key) = (&text[..at], &text[at + 1..]);
            (self.label == format!("{app} {key}")).then(|| EntryId::AppValue {
                app: app.to_string(),
                key: key.to_string(),
            })
        })
    }

    fn was_misread(&self) -> bool {
        let named = self.app.as_ref().is_some_and(|a| a.name.is_some());
        !named && self.slashes() > 1 && self.id() != id_of(&self.key)
    }

    pub fn wrote(&self, ctx: &Ctx, id: &EntryId, now: Option<&Value>) -> bool {
        match self.after.as_ref().filter(|_| !self.was_misread()) {
            Some(after) if after.starts_with(SEALED) => {
                now.and_then(|v| sealed(ctx, v)).as_ref() == Some(after)
            }
            Some(after) => *after == mark(ctx, id, now, &self.keys),
            None if matches!(id, EntryId::File(_)) => {
                file_is(now, &self.expected) || filled_from(ctx, id, now, &self.expected)
            }
            None => self.expected == mark(ctx, id, now, &self.keys),
        }
    }

    pub fn goes_back(&self, ctx: &Ctx, id: &EntryId, now: Option<&Value>) -> bool {
        self.wrote(ctx, id, now) || self.is_halfway(ctx, id, now)
    }

    fn is_halfway(&self, ctx: &Ctx, id: &EntryId, now: Option<&Value>) -> bool {
        let old = self.before.value().flatten();
        if let Some(was) = services::before_steps(ctx, id) {
            let was = was.as_ref();
            let same = mark(ctx, id, was, &self.keys) == mark(ctx, id, old.as_ref(), &self.keys);
            return same || self.wrote(ctx, id, was);
        }
        let Some(begun) = self.begun.as_ref().filter(|b| !b.found.is_empty()) else {
            return false;
        };
        let old = marks_of_keys(id, old.as_ref(), &self.keys);
        let now = marks_of_keys(id, now, &self.keys);
        now.iter().all(|(key, mark)| {
            [&begun.found, &old]
                .iter()
                .any(|m| m.get(key) == Some(mark))
        })
    }

    fn weight(&self) -> usize {
        let before = match &self.before {
            Before::Value(xml) => xml.len(),
            _ => 0,
        };
        before + self.wanted.len()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Terminal,
    Agent,
    Remote(Option<String>),
}

impl Origin {
    pub fn of(attended: bool) -> Origin {
        if attended {
            Origin::Terminal
        } else {
            Origin::Agent
        }
    }

    pub fn words(&self) -> String {
        match self {
            Origin::Terminal => "terminal".into(),
            Origin::Agent => "agent".into(),
            Origin::Remote(Some(by)) if !by.trim().is_empty() => {
                format!("another Mac ({})", ui::foreign(by.trim(), 64))
            }
            Origin::Remote(_) => "another Mac".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub heimr: u32,
    pub at: u64,
    pub by: Origin,
    #[serde(default)]
    pub ended: bool,
    #[serde(default)]
    pub undone: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub changes: Vec<Change>,
}

impl Run {
    fn written_in(&self, areas: &[String]) -> Option<Vec<String>> {
        let asked = |c: &&Change| {
            let area = c.key.split('/').next();
            areas.is_empty() || areas.iter().any(|a| Some(a.as_str()) == area)
        };
        let mine: Vec<&Change> = self.changes.iter().filter(asked).collect();
        let written = |c: &&&Change| self.ended || c.after.is_some();
        (!mine.is_empty()).then(|| {
            let written = mine.iter().filter(written);
            written.map(|c| c.key.clone()).collect()
        })
    }
}

pub struct Recorded {
    pub path: PathBuf,
    pub run: Run,
}

pub struct Damaged {
    pub path: PathBuf,
    pub why: String,
}

struct Open {
    path: PathBuf,
    run: Run,
    here: HashSet<String>,
    written: bool,
    warned: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

pub struct Recording<'a> {
    ctx: &'a Ctx<'a>,
    outer: bool,
}

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        if !self.outer {
            return;
        }
        let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
            return;
        };
        if open.written {
            close(self.ctx, open);
        }
    }
}

pub fn begin<'a>(ctx: &'a Ctx<'a>, by: Origin) -> Recording<'a> {
    begin_at(ctx, by, None)
}

pub fn begin_at<'a>(ctx: &'a Ctx<'a>, by: Origin, commit: Option<String>) -> Recording<'a> {
    let outer = OPEN.with(|o| {
        let mut open = o.borrow_mut();
        if open.is_some() {
            return false;
        }
        *open = Some(Open {
            path: next_path(ctx),
            run: Run {
                heimr: FORMAT,
                at: crate::agent::now(),
                by,
                ended: false,
                undone: 0,
                commit,
                changes: Vec::new(),
            },
            here: HashSet::new(),
            written: false,
            warned: false,
        });
        true
    });
    Recording { ctx, outer }
}

fn close(ctx: &Ctx, mut open: Open) {
    if open.run.changes.is_empty() {
        let _ = ctx.sys.remove(&open.path);
        return;
    }
    open.run.ended = true;
    if let Err(e) = save(ctx, &open.path, &open.run) {
        if !open.warned {
            cannot_record(&e);
        }
    }
    tidy(ctx);
}

fn cannot_record(why: &anyhow::Error) {
    ui::warn(&format!(
        "heimr could not record what this Mac had, so heimr undo cannot revert this run in full: {why:#}"
    ));
}

pub fn folder(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("undo")
}

fn numbered(path: &Path) -> Option<u64> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".json")?;
    let digits = stem.len() >= 8 && stem.len() <= 18 && stem.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| stem.parse().ok()).flatten()
}

fn paths(ctx: &Ctx) -> Vec<(u64, PathBuf)> {
    let dir = folder(ctx);
    if ctx.sys.is_symlink(&dir) || !ctx.sys.is_dir(&dir) {
        return Vec::new();
    }
    let mut out: Vec<(u64, PathBuf)> = ctx
        .sys
        .list_dir(&dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| numbered(&p).map(|n| (n, p)))
        .collect();
    out.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    out
}

fn next_path(ctx: &Ctx) -> PathBuf {
    let newest = paths(ctx).first().map_or(0, |(n, _)| *n);
    folder(ctx).join(format!("{:08}.json", newest + 1))
}

fn read(ctx: &Ctx, path: &Path) -> Result<Run> {
    if ctx.sys.is_symlink(path) {
        bail!("it is a symbolic link");
    }
    if ctx
        .sys
        .size_of(path)
        .is_some_and(|n| n > LARGEST_RUN as u64)
    {
        bail!("it is larger than heimr writes them");
    }
    let Some(bytes) = ctx.sys.read(path)? else {
        bail!("it no longer exists");
    };
    let format = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.get("heimr")?.as_u64());
    match format {
        None => bail!("it is damaged"),
        Some(n) if n != u64::from(FORMAT) => bail!("another version of heimr wrote it"),
        Some(_) => {}
    }
    match serde_json::from_slice(&bytes) {
        Ok(run) => Ok(run),
        Err(_) => bail!("it is damaged"),
    }
}

pub fn runs(ctx: &Ctx) -> (Vec<Recorded>, Vec<Damaged>) {
    let mut good = Vec::new();
    let mut bad = Vec::new();
    for found in newest_first(ctx) {
        match found {
            Ok(run) => good.push(run),
            Err(why) => bad.push(why),
        }
    }
    (good, bad)
}

pub fn newest_first<'a>(
    ctx: &'a Ctx,
) -> impl Iterator<Item = std::result::Result<Recorded, Damaged>> + 'a {
    let newest = paths(ctx).into_iter().take(RUNS);
    newest.map(|(_, path)| match read(ctx, &path) {
        Ok(run) => Ok(Recorded { path, run }),
        Err(e) => Err(Damaged {
            path,
            why: format!("{e:#}"),
        }),
    })
}

pub fn pictures(ctx: &Ctx) -> Vec<String> {
    let key = EntryId::Wallpaper.key();
    let (runs, _) = runs(ctx);
    runs.iter()
        .flat_map(|r| &r.run.changes)
        .filter(|c| c.key == key)
        .filter_map(|c| c.before.value()??.into_array())
        .flatten()
        .filter_map(Value::into_string)
        .collect()
}

fn tidy(ctx: &Ctx) {
    let mut held = 0u64;
    for (at, (_, path)) in paths(ctx).into_iter().enumerate() {
        held = held.saturating_add(ctx.sys.size_of(&path).unwrap_or(0));
        if at >= RUNS || (at > 0 && held > LARGEST_FOLDER) {
            let _ = ctx.sys.remove(&path);
        }
    }
}

fn own_folder(ctx: &Ctx) -> Result<()> {
    let dir = folder(ctx);
    if ctx.sys.is_symlink(&dir) {
        bail!("{} is a symbolic link", dir.display());
    }
    let text = dir.to_string_lossy().into_owned();
    if !ctx.sys.is_dir(&dir) {
        let _ = ctx.sys.run("mkdir", &["-p", "-m", "700", &text]);
    }
    if ctx.sys.mode_of(&dir).is_some_and(|m| m & 0o077 != 0) {
        let _ = ctx.sys.run("chmod", &["700", &text]);
    }
    Ok(())
}

pub fn save(ctx: &Ctx, path: &Path, run: &Run) -> Result<()> {
    let text = serde_json::to_vec(run)?;
    if text.len() > LARGEST_RUN {
        bail!("the record of this run would be too large");
    }
    ctx.sys.write(path, &text, Some(0o600))
}

pub fn keep_rest(ctx: &Ctx, recorded: &Recorded) -> Result<()> {
    if recorded.run.changes.is_empty() {
        return ctx.sys.remove(&recorded.path).map(|_| ());
    }
    save(ctx, &recorded.path, &recorded.run)
}

pub fn standing_at(ctx: &Ctx, commit: &str, areas: &[String]) -> BTreeMap<u64, Vec<String>> {
    let whole = newest_first(ctx)
        .flatten()
        .map(|recorded| recorded.run)
        .filter(|run| run.undone == 0 && run.commit.as_deref() == Some(commit));
    whole
        .filter_map(|run| Some((run.at, run.written_in(areas)?)))
        .collect()
}

const TAKEN: &str = "taken.json";
const TAKEN_COMMITS: &str = "taken-commits.json";
const STEPS: &str = "steps.json";

pub fn holds_only_records(sys: &dyn System, folder: &Path) -> bool {
    let noted = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        numbered(path).is_some()
            || [TAKEN, TAKEN_COMMITS, STEPS].contains(&&*name)
            || is_unfinished(&name)
    };
    sys.list_dir(folder)
        .is_ok_and(|held| held.iter().all(noted))
}

fn read_note<T: serde::de::DeserializeOwned + Default>(ctx: &Ctx, name: &str) -> T {
    let path = folder(ctx).join(name);
    let linked = [&folder(ctx), &path].iter().any(|p| ctx.sys.is_symlink(p));
    if linked || ctx.sys.size_of(&path).is_some_and(|n| n > LARGEST_NOTE) {
        return T::default();
    }
    let bytes = ctx.sys.read(&path).ok().flatten().unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_note<T: Serialize>(ctx: &Ctx, name: &str, note: &T) -> Result<()> {
    own_folder(ctx)?;
    let path = folder(ctx).join(name);
    if ctx.sys.is_symlink(&path) {
        bail!("{} is a symbolic link", path.display());
    }
    ctx.sys
        .write(&path, &serde_json::to_vec(note)?, Some(0o600))
}

pub fn taken(ctx: &Ctx) -> BTreeMap<u64, usize> {
    read_note(ctx, TAKEN)
}

pub fn commit_taken_back(ctx: &Ctx, commit: &str) -> bool {
    let commits: Vec<String> = read_note(ctx, TAKEN_COMMITS);
    commits.iter().any(|c| c == commit)
}

pub fn note_commit_taken(ctx: &Ctx, commit: &str) -> Result<()> {
    let mut commits: Vec<String> = read_note(ctx, TAKEN_COMMITS);
    commits.retain(|c| c != commit);
    commits.push(commit.to_string());
    commits.drain(..commits.len().saturating_sub(UNDOS_KEPT));
    save_note(ctx, TAKEN_COMMITS, &commits)
}

pub fn note_taken(ctx: &Ctx, run: u64, count: usize) {
    if count == 0 {
        return;
    }
    let mut runs = taken(ctx);
    let sum = runs.entry(run).or_default();
    *sum = sum.saturating_add(count);
    while runs.len() > UNDOS_KEPT {
        runs.pop_first();
    }
    if let Err(e) = save_note(ctx, TAKEN, &runs) {
        ui::warn(&format!(
            "heimr could not note that this run was reverted, so the reports of this Mac leave it out: {e:#}"
        ));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Steps {
    pub was: Before,
    pub to: Before,
}

pub fn begun_steps(ctx: &Ctx) -> BTreeMap<String, Steps> {
    read_note(ctx, STEPS)
}

pub fn begin_steps(ctx: &Ctx, key: &str, was: Option<&Value>, to: Option<&Value>) {
    let mut all = begun_steps(ctx);
    let kept = |v: Option<&Value>| v.map_or(Before::Absent, kept);
    let steps = Steps {
        was: kept(was),
        to: kept(to),
    };
    all.insert(key.to_string(), steps);
    note_steps(ctx, &all);
}

pub fn end_steps(ctx: &Ctx, key: &str) {
    let mut all = begun_steps(ctx);
    if all.remove(key).is_some() {
        note_steps(ctx, &all);
    }
}

fn note_steps(ctx: &Ctx, all: &BTreeMap<String, Steps>) {
    let noted = if all.is_empty() {
        ctx.sys.remove(&folder(ctx).join(STEPS)).map(|_| ())
    } else {
        save_note(ctx, STEPS, all)
    };
    if let Err(e) = noted {
        ui::warn(&format!(
            "heimr could not note which service it is changing, so heimr undo may not finish it if this is cut off: {e:#}"
        ));
    }
}

pub fn may_keep(ctx: &Ctx, rel: &str, bytes: &[u8]) -> bool {
    !secrets::holds(ctx, rel) && files::secret(rel, bytes).is_none()
}

pub type Seen = Option<Option<Value>>;

pub struct Look<'a> {
    ctx: &'a Ctx<'a>,
    domains: HashMap<(bool, String), Option<Dictionary>>,
    pictures: Option<Option<Vec<String>>>,
    services: Option<services::Reader<'a>>,
    system: Option<system::Reader<'a>>,
}

impl<'a> Look<'a> {
    pub fn new(ctx: &'a Ctx<'a>) -> Self {
        Look {
            ctx,
            domains: HashMap::new(),
            pictures: None,
            services: None,
            system: None,
        }
    }

    fn services(&mut self) -> &services::Reader<'a> {
        let ctx = self.ctx;
        self.services
            .get_or_insert_with(|| services::Reader::new(ctx))
    }

    fn system(&mut self) -> &system::Reader<'a> {
        let sys = self.ctx.sys;
        self.system.get_or_insert_with(|| system::Reader::new(sys))
    }

    fn domain(&mut self, host: bool, domain: &str) -> Option<&Dictionary> {
        let sys = self.ctx.sys;
        self.domains
            .entry((host, domain.to_string()))
            .or_insert_with(|| try_read_domain(sys, domain, host))
            .as_ref()
    }

    fn value(&mut self, host: bool, domain: &str, key: &str) -> Seen {
        Some(self.domain(host, domain)?.get(key).cloned())
    }

    fn profile(&mut self, name: &str) -> Seen {
        let all = self.value(false, terminal::DOMAIN, terminal::PROFILES)?;
        Some(all.and_then(|v| v.as_dictionary()?.get(name).cloned()))
    }

    fn extra(&mut self, name: &str) -> Seen {
        let shown = self.value(false, menubar::DOMAIN, menubar::LIST)?;
        let path = menubar::extra_path(name);
        let listed = shown.and_then(|v| v.into_array()).unwrap_or_default();
        let there = listed.iter().any(|p| p.as_string() == Some(&path));
        Some(there.then_some(Value::Boolean(true)))
    }

    fn picture(&mut self) -> Seen {
        let sys = self.ctx.sys;
        let shown = self
            .pictures
            .get_or_insert_with(|| wallpaper::current(sys))
            .as_ref()?;
        Some(Some(strings(shown)))
    }

    fn link(&self, at: &std::path::Path) -> Seen {
        let leads = self.ctx.sys.read_link(at)?.to_str()?.to_string();
        let mut link = Dictionary::new();
        link.insert(LINK.into(), Value::String(leads));
        Some(Some(Value::Dictionary(link)))
    }

    fn file(&self, rel: &str) -> Seen {
        if !crate::ctx::safe_in_home(rel) {
            return None;
        }
        let at = self.ctx.home.join(rel);
        if let Some(link) = crate::copies::mac_link(self.ctx, rel) {
            return (link == at).then(|| self.link(&at)).flatten();
        }
        let Some(bytes) = self.ctx.sys.read(&at).ok()? else {
            return Some(None);
        };
        let mode = self.ctx.sys.mode_of(&at).unwrap_or(0o644) & 0o777;
        let mut file = Dictionary::new();
        file.insert("data".into(), Value::Data(bytes));
        file.insert("mode".into(), Value::Integer(i64::from(mode).into()));
        Some(Some(Value::Dictionary(file)))
    }

    pub fn at(&mut self, id: &EntryId, app: Option<&AppOf>) -> Seen {
        match id {
            EntryId::File(rel) => self.file(rel),
            EntryId::Default { host, domain, key } => self.value(*host, domain, key),
            EntryId::Domain(domain) => {
                let whole = self.domain(false, domain)?.clone();
                Some(Some(Value::Dictionary(whole)))
            }
            EntryId::AppValue { key, .. } => self.value(false, &app?.domain, key),
            EntryId::Appearance(name) => {
                self.value(false, appearance::DOMAIN, appearance::domain_key(name)?)
            }
            EntryId::MenuExtra(name) => self.extra(name),
            EntryId::TerminalProfile(name) => self.profile(name),
            EntryId::TerminalKey(key) => self.value(false, terminal::DOMAIN, key),
            EntryId::Dock(side) => self.value(false, dock::DOMAIN, side.plist_key()),
            EntryId::Wallpaper => self.picture(),
            EntryId::Service(kind, name) => services::recorded(self.services(), *kind, name),
            EntryId::DefaultApp(key) => crate::areas::default_apps::recorded(self.ctx, key),
            EntryId::Package(..)
            | EntryId::Toolchain(_)
            | EntryId::TouchId
            | EntryId::Headless(_) => None,
            EntryId::System(key) => self.system().recorded(key),
        }
    }
}

fn strings(list: &[String]) -> Value {
    Value::Array(list.iter().map(|s| Value::String(s.clone())).collect())
}

fn listed(list: &[String]) -> String {
    let list: Vec<String> = list.iter().map(|s| composed(s)).collect();
    files::sha256(list.join("\u{1f}").as_bytes())
}

pub fn link_part(v: &Value) -> Option<&str> {
    v.as_dictionary()?.get(LINK)?.as_string()
}

pub fn file_parts(v: &Value) -> Option<(&[u8], u32)> {
    let file = v.as_dictionary()?;
    let mode = file.get("mode")?.as_unsigned_integer()?;
    Some((
        file.get("data")?.as_data()?,
        u32::try_from(mode).ok()? & 0o777,
    ))
}

fn sealed(ctx: &Ctx, v: &Value) -> Option<String> {
    let (data, mode) = file_parts(v)?;
    let seal = secrets::seal_of(ctx, data)?;
    Some(format!("{SEALED}{seal} {mode:o}"))
}

fn filled_from(ctx: &Ctx, id: &EntryId, now: Option<&Value>, expected: &str) -> bool {
    let (EntryId::File(rel), Some((data, mode))) = (id, now.and_then(file_parts)) else {
        return false;
    };
    let copy = secrets::seen::Seen::open(ctx).filled_from(rel, data);
    copy.is_some_and(|sha| written_as(&sha, mode, expected))
}

fn file_is(now: Option<&Value>, expected: &str) -> bool {
    let file = now.and_then(file_parts);
    file.is_some_and(|(data, mode)| written_as(&files::sha256(data), mode, expected))
}

fn written_as(written: &str, mode: u32, expected: &str) -> bool {
    let (sha, form) = expected.split_once(' ').unwrap_or((expected, ""));
    let fits = match form {
        "" => mode & 0o111 == 0,
        "+x" => mode & 0o111 != 0,
        octal => u32::from_str_radix(octal, 8) == Ok(mode),
    };
    fits && written == sha
}

fn only(dict: &Dictionary, keys: &[String]) -> Dictionary {
    dict.iter()
        .filter(|(k, _)| keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

pub fn mark(ctx: &Ctx, id: &EntryId, value: Option<&Value>, keys: &[String]) -> String {
    let Some(value) = value else {
        return match id {
            EntryId::Dock(_) => listed(&[]),
            _ => NOTHING.into(),
        };
    };
    let text = match (id, value) {
        (EntryId::Dock(_), v) => return listed(&dock::parse_tiles(Some(v), &ctx.home)),
        (EntryId::File(_), v) => match file_parts(v) {
            Some((data, mode)) => format!("{} {mode:o}", files::sha256(data)),
            None => match link_part(v) {
                Some(leads) => format!("link {leads}"),
                None => return String::new(),
            },
        },
        (EntryId::Wallpaper, Value::Array(a)) => {
            let shown: Vec<String> = a
                .iter()
                .filter_map(|v| v.as_string().map(String::from))
                .collect();
            return listed(&shown);
        }
        (EntryId::Domain(_), Value::Dictionary(d)) => {
            plistutil::canon(&Value::Dictionary(only(d, keys)))
        }
        (_, v) => plistutil::canon(v),
    };
    files::sha256(text.as_bytes())
}

pub fn marks_of_keys(
    id: &EntryId,
    value: Option<&Value>,
    keys: &[String],
) -> BTreeMap<String, String> {
    if !matches!(id, EntryId::Domain(_)) {
        return BTreeMap::new();
    }
    let held = value.and_then(Value::as_dictionary);
    let mark = |key: &String| {
        let value = held.and_then(|d| d.get(key));
        value.map_or_else(
            || NOTHING.to_string(),
            |v| files::sha256(plistutil::canon(v).as_bytes()),
        )
    };
    keys.iter().map(|key| (key.clone(), mark(key))).collect()
}

fn expected(ctx: &Ctx, e: &Entry, keys: &[String]) -> String {
    match (&e.id, &e.repo) {
        (_, Some(Val::Hash(h))) => h.clone(),
        (_, Some(Val::List(l))) => listed(l),
        (_, Some(Val::Present)) => mark(ctx, &e.id, Some(&Value::Boolean(true)), keys),
        (_, Some(Val::Plist(v))) => mark(ctx, &e.id, Some(v), keys),
        (_, Some(Val::App { id, .. })) => mark(ctx, &e.id, Some(&Value::String(id.clone())), keys),
        _ => NOTHING.into(),
    }
}

fn changed_keys(e: &Entry, now: &Dictionary) -> Vec<String> {
    let Some(Val::Plist(Value::Dictionary(repo))) = &e.repo else {
        return Vec::new();
    };
    let same = |k: &String| match (repo.get(k), now.get(k)) {
        (Some(a), Some(b)) => plistutil::canon(a) == plistutil::canon(b),
        (None, None) => true,
        _ => false,
    };
    let mut keys: Vec<String> = repo.keys().chain(now.keys()).cloned().collect();
    keys.sort();
    keys.dedup();
    keys.retain(|k| !same(k));
    keys
}

fn kept(v: &Value) -> Before {
    let xml = plistutil::to_xml(v)
        .ok()
        .and_then(|xml| String::from_utf8(xml).ok());
    let Some(xml) = xml else {
        return Before::Withheld("a plist cannot hold what this Mac had".into());
    };
    if xml.len() > 2 * LARGEST_VALUE {
        return Before::Withheld("what this Mac had is too large to keep".into());
    }
    let back = plistutil::parse(xml.as_bytes()).map(|b| plistutil::canon(&b));
    if back != Some(plistutil::canon(v)) {
        return Before::Withheld("a plist cannot hold what this Mac had".into());
    }
    Before::Value(xml)
}

fn setting(ctx: &Ctx, v: &Value) -> Before {
    if secrets::cannot_tell(ctx, v, None) {
        return Before::Withheld(
            "heimr cannot determine whether it holds a secret, so it kept no copy of it; `heimr check` shows the reason".into(),
        );
    }
    if secrets::in_setting(ctx, v, None).is_empty() {
        return kept(v);
    }
    Before::Withheld(
        "it holds a value heimr filled in for a reference, so heimr kept no copy of it".into(),
    )
}

fn file_before(ctx: &Ctx, rel: &str, v: &Value) -> Before {
    match file_parts(v) {
        Some((data, _)) if data.len() > LARGEST_VALUE => {
            Before::Withheld("the file was larger than 1 MB".into())
        }
        Some((data, _)) if !may_keep(ctx, rel, data) => Before::Withheld(
            "the file held what looks like a secret, so heimr kept no copy of it".into(),
        ),
        _ => kept(v),
    }
}

fn app_of(ctx: &Ctx, id: &EntryId) -> Option<AppOf> {
    let app = match id {
        EntryId::AppValue { app, .. } => ctx.desired.apps.get(app),
        EntryId::Default {
            host: false,
            domain,
            ..
        }
        | EntryId::Domain(domain) => crate::areas::apps::managed(ctx).find(|a| a.domain == *domain),
        _ => None,
    }?;
    Some(AppOf {
        domain: app.domain.clone(),
        process: app.process.clone(),
        name: matches!(id, EntryId::AppValue { .. }).then(|| app.name.clone()),
    })
}

fn has_references(ctx: &Ctx, id: &EntryId) -> bool {
    matches!(id, EntryId::File(rel) if secrets::holds(ctx, rel))
}

fn had(look: &mut Look, id: &EntryId, app: Option<&AppOf>) -> Seen {
    services::before_steps(look.ctx, id).or_else(|| look.at(id, app))
}

fn change_of(look: &mut Look, e: &Entry) -> Option<Change> {
    let ctx = look.ctx;
    let app = app_of(ctx, &e.id);
    let mut keys = Vec::new();
    let before = match e.area() {
        AreaKind::Packages if e.unreadable.is_some() => return None,
        AreaKind::Packages => Before::Absent,
        AreaKind::Sudo | AreaKind::Headless => {
            Before::Withheld("changing it back needs administrator rights".into())
        }
        AreaKind::Files if has_references(ctx, &e.id) => match look.at(&e.id, None) {
            Some(None) => Before::Absent,
            Some(Some(v)) if link_part(&v).is_some() => kept(&v),
            _ if secrets::trouble(ctx).is_some() => Before::Withheld(
                "heimr cannot determine whether the file holds secrets, so it kept no copy of it; `heimr check` shows the reason".into(),
            ),
            _ => Before::Withheld("the file holds secrets, so heimr kept no copy of it".into()),
        },
        _ => match (had(look, &e.id, app.as_ref()), &e.id) {
            (None, _) => Before::Withheld("heimr could not read what this Mac had".into()),
            (Some(None), _) => Before::Absent,
            (Some(Some(v)), EntryId::File(rel)) => file_before(ctx, rel, &v),
            (Some(Some(Value::Dictionary(d))), EntryId::Domain(_)) => {
                keys = changed_keys(e, &d);
                setting(ctx, &Value::Dictionary(only(&d, &keys)))
            }
            (Some(Some(v)), _) => setting(ctx, &v),
        },
    };
    Some(Change {
        key: e.key(),
        label: e.label.clone(),
        display: e.display.clone(),
        wanted: e.repo_canon(),
        expected: expected(ctx, e, &keys),
        before,
        after: None,
        keys,
        app,
        last: None,
        begun: None,
    })
}

fn along<'e>(mine: &[&'e Entry], now: &'e [Entry]) -> Vec<&'e Entry> {
    let named = |name: &str| {
        mine.iter().any(|e| match (&e.id, &e.repo) {
            (EntryId::TerminalKey(_), Some(Val::Plist(v))) => v.as_string() == Some(name),
            _ => false,
        })
    };
    now.iter()
        .filter(|e| match &e.id {
            EntryId::TerminalProfile(name) => {
                e.mac.is_none() && named(name) && !mine.iter().any(|m| m.id == e.id)
            }
            _ => false,
        })
        .collect()
}

fn add(open: &mut Open, mut change: Change) -> Option<String> {
    let known = open.run.changes.iter().position(|c| c.key == change.key);
    if let Some(at) = known {
        let earlier = &mut open.run.changes[at];
        earlier.wanted = change.wanted;
        earlier.expected = change.expected;
        earlier.after = None;
        earlier.last = change.last;
        if earlier.keys != change.keys {
            earlier.before = Before::Withheld("this run wrote the domain twice".into());
        }
        return None;
    }
    let held: usize = open.run.changes.iter().map(Change::weight).sum();
    if held + change.weight() > LARGEST_SUM {
        change.wanted = String::new();
        change.before = Before::Withheld("the record of this run was full".into());
    }
    let note = match &change.before {
        Before::Withheld(why) if !needs_root(&change.key) => Some(format!(
            "{}: heimr undo cannot restore the earlier value; {why}",
            change.label
        )),
        _ => None,
    };
    open.run.changes.push(change);
    note
}

fn needs_root(key: &str) -> bool {
    [AreaKind::Sudo, AreaKind::Headless]
        .iter()
        .any(|a| key.starts_with(&format!("{a}/")))
}

pub fn before(ctx: &Ctx, mine: &[&Entry], now: &[Entry]) -> Vec<String> {
    let mut look = Look::new(ctx);
    let mut changes: Vec<Change> = mine
        .iter()
        .copied()
        .chain(along(mine, now))
        .filter_map(|e| change_of(&mut look, e))
        .collect();
    if let Ok(state) = State::load(ctx.sys, &ctx.state_path) {
        for change in &mut changes {
            change.last = state.stamp(&change.key);
        }
    }
    let replaced = packages::versions_replaced(ctx.sys, mine);
    with_open(|open| {
        let here = mine
            .iter()
            .filter(|e| e.mac.is_some() || replaced.contains(&e.id));
        open.here.extend(here.map(|e| e.key()));
        let mut notes = Vec::new();
        for change in changes {
            let replaced = change.key.starts_with("packages/") && open.here.contains(&change.key);
            if !replaced {
                notes.extend(add(open, change));
            }
        }
        write(ctx, open);
        notes
    })
    .unwrap_or_default()
}

fn with_open<T>(act: impl FnOnce(&mut Open) -> T) -> Option<T> {
    OPEN.with(|o| o.borrow_mut().as_mut().map(act))
}

pub fn being_recorded() -> Option<u64> {
    with_open(|open| (open.written && !open.run.changes.is_empty()).then_some(open.run.at))?
}

const RUN_NAMED: &str = "this was run ";
const NO_RUN_NAMED: &str = "this was no run, nothing was recorded";

pub fn named(run: Option<u64>) -> String {
    run.map_or_else(|| NO_RUN_NAMED.to_string(), |at| format!("{RUN_NAMED}{at}"))
}

pub fn read_name(line: &str) -> Option<Option<u64>> {
    if line == NO_RUN_NAMED {
        return Some(None);
    }
    line.strip_prefix(RUN_NAMED)?.parse().ok().map(Some)
}

const APPLIED_BEFORE: &str = "this commit was applied before, in run ";
const LEFT_AS_IT_WAS: &str = "taken back here with heimr undo and left alone: ";

pub fn applied_before(run: u64, count: usize) -> String {
    format!("{APPLIED_BEFORE}{run}: {count}")
}

pub fn read_applied_before(line: &str) -> Option<(u64, usize)> {
    let (run, count) = line.strip_prefix(APPLIED_BEFORE)?.split_once(": ")?;
    Some((run.parse().ok()?, count.parse().ok()?))
}

pub fn left_as_it_was(label: &str) -> String {
    format!("{LEFT_AS_IT_WAS}{}", ui::flat(label))
}

pub fn read_left_as_it_was(line: &str) -> Option<&str> {
    line.strip_prefix(LEFT_AS_IT_WAS)
}

const STILL_DIFFERS: &str = "still differs after heimr wrote it: ";

pub fn still_differs(label: &str) -> String {
    format!("{STILL_DIFFERS}{}", ui::flat(label))
}

pub fn read_still_differs(line: &str) -> Option<&str> {
    line.strip_prefix(STILL_DIFFERS)
}

const LEFT_THERE: &str = "entries this run left out: ";

pub fn left_there(count: usize) -> String {
    format!("{LEFT_THERE}{count}")
}

pub fn read_left_there(line: &str) -> Option<usize> {
    line.strip_prefix(LEFT_THERE)?.parse().ok()
}

pub fn is_for_the_fleet(line: &str) -> bool {
    read_name(line).is_some()
        || read_left_there(line).is_some()
        || read_applied_before(line).is_some()
        || read_left_as_it_was(line).is_some()
        || read_still_differs(line).is_some()
}

fn write(ctx: &Ctx, open: &mut Open) {
    if open.run.changes.is_empty() && !open.written {
        return;
    }
    let ready = if open.written {
        Ok(())
    } else {
        own_folder(ctx)
    };
    match ready.and_then(|()| save(ctx, &open.path, &open.run)) {
        Ok(()) => open.written = true,
        Err(e) if !open.warned => {
            open.warned = true;
            cannot_record(&e);
        }
        Err(_) => {}
    }
}

pub fn after(ctx: &Ctx, applied: &HashSet<String>) {
    let mut look = Look::new(ctx);
    let _ = with_open(|open| {
        let waiting = open.run.changes.iter().any(|c| c.after.is_none());
        if !waiting {
            return;
        }
        open.run
            .changes
            .retain_mut(|c| c.after.is_some() || settle(&mut look, c, applied.contains(&c.key)));
        write(ctx, open);
    });
}

fn settle(look: &mut Look, c: &mut Change, applied: bool) -> bool {
    let Some(id) = c.id() else {
        return false;
    };
    let unmarked = matches!(
        id.area(),
        AreaKind::Packages | AreaKind::Sudo | AreaKind::Headless
    );
    let never_read = matches!(id, EntryId::Service(..)) && matches!(c.before, Before::Withheld(_));
    if never_read && !applied {
        return false;
    }
    if unmarked {
        c.after = Some(String::new());
        return applied;
    }
    if has_references(look.ctx, &id) {
        let now = look.at(&id, None).flatten();
        let linked = |old: &Value| link_part(old).is_some();
        let made = now.filter(|_| {
            c.before
                .value()
                .is_some_and(|v| v.as_ref().is_none_or(linked))
        });
        c.after = made
            .and_then(|v| sealed(look.ctx, &v))
            .or(Some(String::new()));
        return applied;
    }
    let Some(now) = look.at(&id, c.app.as_ref()) else {
        return true;
    };
    let mark_now = mark(look.ctx, &id, now.as_ref(), &c.keys);
    let same = match c.before.value() {
        Some(old) => mark(look.ctx, &id, old.as_ref(), &c.keys) == mark_now,
        None => !applied,
    };
    c.after = Some(mark_now);
    !same
}
