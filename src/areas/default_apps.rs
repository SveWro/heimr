use crate::areas::{self, Area, AreaKind, Done, PutBack};
use crate::by_hand::{app_key, bare};
use crate::config::RawLayer;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::handlers::{self, app_problem, App, Kind, Seen};
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::plistutil;
use crate::tomlutil::{self, Layer};
use crate::ui;
use anyhow::{anyhow, Result};
use plist::Value;
use std::time::{Duration, Instant};
use toml_edit::{DocumentMut, TableLike};

pub struct DefaultApps;

pub const SECTION: &str = "default_apps";
pub const NO_SESSION: &str =
    "this account is not logged in at the screen, and macOS keeps default apps for the login session";
pub const AT_THE_SCREEN: &str = "macOS asks a user at the screen of that Mac first";
pub const OVER_SSH: &str = "macOS asks about it at the screen of this Mac, and this is a connection over SSH; run heimr apply default_apps in a terminal there";
const APPLY: &str = "heimr apply default_apps";
const UNDO: &str = "heimr undo default_apps";
const ALONG: &str = "com.apple.default-app.";
const ANSWER: u64 = 120;
const AT_ONCE: u64 = 10;
const GIVES_UP: usize = 2;

pub fn layer_problems(layer: &str, l: &RawLayer) -> Vec<String> {
    let mut out = Vec::new();
    for (key, app) in &l.default_apps {
        match Kind::parse(key) {
            Err(why) => out.push(format!("{layer}: {SECTION} {key:?} {why}")),
            Ok(kind) if kind.to_string() != *key => out.push(format!(
                "{layer}: {SECTION} {key:?} has to be written {:?}",
                kind.to_string()
            )),
            Ok(_) => {}
        }
        if let Some(why) = app_problem(app) {
            out.push(format!("{layer}: {SECTION} {key} = {app:?} {why}"));
        }
    }
    out
}

fn session(ctx: &Ctx) -> bool {
    !ctx.no_session && crate::background::session_here(ctx.sys) != Some(false)
}

fn may_be_asked(ctx: &Ctx) -> Result<(), &'static str> {
    let remote = ["SSH_CONNECTION", "SSH_TTY"];
    if remote.iter().any(|v| ctx.sys.env_var(v).is_some()) {
        return Err(OVER_SSH);
    }
    if !ctx.terminal {
        return Err("macOS asks about it at the screen, so it needs a user who runs heimr apply default_apps in a terminal");
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct Item {
    key: String,
    kind: Kind,
    raw: Option<String>,
    app: Option<App>,
    seen: Seen,
}

impl Item {
    fn is_set(&self) -> bool {
        match (&self.app, &self.seen.app) {
            (Some(wanted), Some(now)) => wanted.is(now),
            _ => false,
        }
    }

    fn missing(&self) -> Option<String> {
        if self.raw.is_some() && self.app.is_none() {
            let name = self.raw.as_deref().unwrap_or_default();
            return Some(format!("{name} is not installed on this Mac"));
        }
        (!self.seen.known).then(|| unknown_type(&self.kind))
    }

    fn same_type(&self, other: &Item) -> bool {
        self.seen.type_id.is_some() && self.seen.type_id == other.seen.type_id
    }

    fn agrees(&self, other: &Item) -> bool {
        match (&self.app, &other.app) {
            (Some(a), Some(b)) => a.is(b),
            (None, None) => match (&self.raw, &other.raw) {
                (Some(a), Some(b)) => may_be_one(a, b),
                _ => true,
            },
            _ => self.raw.is_none() || other.raw.is_none(),
        }
    }

    fn entry(&self) -> Entry {
        let repo = self.raw.as_ref().map(|raw| match &self.app {
            Some(app) => value(app),
            None => Val::App {
                id: raw.clone(),
                name: None,
            },
        });
        Entry {
            id: EntryId::DefaultApp(self.key.clone()),
            label: self.kind.label(),
            display: None,
            repo,
            mac: self.seen.app.as_ref().map(value),
            needs_root: false,
            note: self.missing(),
            unreadable: None,
            versions: None,
        }
    }
}

fn may_be_one(a: &str, b: &str) -> bool {
    let id = |raw: &str| bare(raw).contains('.') && !raw.contains(' ');
    let name = |raw: &str| !id(raw) || raw.ends_with(".app") || raw.matches('.').count() == 1;
    app_key(a) == app_key(b) || id(a) && name(b) || name(a) && id(b)
}

fn unknown_type(kind: &Kind) -> String {
    format!("no app on this Mac declares support for the type {kind}")
}

fn value(app: &App) -> Val {
    Val::App {
        id: app.id.clone(),
        name: Some(app.name()),
    }
}

fn survey(ctx: &Ctx, listed: &[Listing]) -> Result<Vec<Item>, String> {
    let kinds: Vec<Kind> = listed.iter().map(|(_, kind, _)| kind.clone()).collect();
    let mut names: Vec<String> = Vec::new();
    for name in listed.iter().filter_map(|(_, _, raw)| raw.as_ref()) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let reading = handlers::read(ctx, &kinds, &names)?;
    let app_of = |raw: &String| {
        let at = names.iter().position(|n| n == raw)?;
        reading.apps.get(at).cloned().flatten()
    };
    let items = listed.iter().zip(&reading.kinds);
    Ok(items
        .map(|((key, kind, raw), seen)| Item {
            key: key.clone(),
            kind: kind.clone(),
            raw: raw.clone(),
            app: raw.as_ref().and_then(app_of),
            seen: seen.clone(),
        })
        .collect())
}

fn unusable(key: &str, raw: &str) -> Option<String> {
    let why = match Kind::parse(key) {
        Err(why) => format!("{key:?} {why}"),
        Ok(_) => format!("{raw:?} {}", app_problem(raw)?),
    };
    Some(why)
}

fn left_alone(key: &str, raw: &str, why: String) -> Entry {
    let label = Kind::parse(key).map_or_else(|_| key.to_string(), |k| k.label());
    Entry {
        id: EntryId::DefaultApp(key.to_string()),
        label,
        display: None,
        repo: Some(Val::App {
            id: raw.to_string(),
            name: None,
        }),
        mac: None,
        needs_root: false,
        note: Some(why),
        unreadable: Some(Unreadable::LeftAlone),
        versions: None,
    }
}

fn torn(item: &Item, all: &[Item]) -> Option<String> {
    let other = all
        .iter()
        .find(|o| o.raw.is_some() && o.same_type(item) && !o.agrees(item))?;
    let mut both = [item.kind.to_string(), other.kind.to_string()];
    both.sort();
    Some(format!("{} {TORN}", both.join(" and ")))
}

const TORN: &str = "are one type for macOS, and the repo names a different app for each";

pub fn is_torn(note: Option<&str>) -> bool {
    note.is_some_and(|why| why.ends_with(TORN))
}

fn listed(ctx: &Ctx) -> Vec<Listing> {
    let usable = |(key, app): (&String, &String)| {
        let kind = Kind::parse(key).ok()?;
        app_problem(app)
            .is_none()
            .then(|| (key.clone(), kind, Some(app.clone())))
    };
    ctx.desired.default_apps.iter().filter_map(usable).collect()
}

pub const CHOICES: &str =
    "Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist";

fn chosen(ctx: &Ctx) -> Vec<(Kind, String)> {
    let bytes = ctx.sys.read(&ctx.home.join(CHOICES)).ok().flatten();
    let Some(file) = bytes.as_deref().and_then(plistutil::try_parse_dict) else {
        return Vec::new();
    };
    let handlers = file.get("LSHandlers").and_then(Value::as_array);
    let mut out: Vec<(Kind, String)> = Vec::new();
    for handler in handlers.into_iter().flatten() {
        let text = |key: &str| handler.as_dictionary()?.get(key)?.as_string();
        let tag = text("LSHandlerContentTag").filter(|_| {
            text("LSHandlerContentTagClass").is_some_and(|c| c == "public.filename-extension")
        });
        let kind = text("LSHandlerURLScheme")
            .map(|s| format!("{s}:"))
            .or(text("LSHandlerContentType")
                .filter(|t| !t.starts_with(ALONG))
                .map(String::from))
            .or(tag.map(|t| format!(".{t}")));
        let app = ["LSHandlerRoleAll", "LSHandlerRoleViewer"]
            .into_iter()
            .find_map(|role| text(role).filter(|id| *id != "-"));
        let (Some(Ok(kind)), Some(app)) = (kind.map(|k| Kind::parse(&k)), app) else {
            continue;
        };
        if !out.iter().any(|(known, _)| *known == kind) {
            out.push((kind, app.to_string()));
        }
    }
    out
}

fn is_web_page(seen: &Seen) -> bool {
    let page = seen.type_id.as_deref();
    matches!(page, Some("public.html" | "public.xhtml"))
}

fn unlisted(all: &[Item], chosen: &[(Kind, String)], always: &[Kind]) -> Vec<Entry> {
    let browser = all.iter().find(|i| i.kind == Kind::Browser);
    let browser = browser.and_then(|i| i.seen.app.as_ref());
    let mut taken: Vec<Item> = all.iter().filter(|i| i.raw.is_some()).cloned().collect();
    let mut out = Vec::new();
    for item in all.iter().filter(|i| i.raw.is_none()) {
        let Some(now) = &item.seen.app else {
            continue;
        };
        let known = |t: &Item| t.kind == item.kind || t.same_type(item);
        let picked = chosen
            .iter()
            .any(|(kind, app)| *kind == item.kind && app.eq_ignore_ascii_case(&now.id));
        let with_browser = is_web_page(&item.seen) && browser.is_some_and(|b| b.is(now));
        if taken.iter().any(known) || !(picked && !with_browser || always.contains(&item.kind)) {
            continue;
        }
        taken.push(item.clone());
        let mut item = item.clone();
        if let (Kind::Type(_), Some(ext)) = (&item.kind, &item.seen.extension) {
            if let Ok(short) = Kind::parse(&format!(".{ext}")) {
                item.key = short.to_string();
                item.kind = short;
            }
        }
        out.push(item.entry());
    }
    out
}

pub fn all_entries(ctx: &Ctx, always: &[Kind]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mine = &ctx.desired.default_apps;
    for (key, raw) in mine {
        out.extend(unusable(key, raw).map(|why| left_alone(key, raw, why)));
    }
    let mut asked = listed(ctx);
    let chosen = chosen(ctx);
    let browser = (!chosen.is_empty()).then_some(Kind::Browser);
    let more = always
        .iter()
        .chain(&browser)
        .chain(chosen.iter().map(|(kind, _)| kind));
    for kind in more {
        if !asked.iter().any(|(_, known, _)| known == kind) {
            asked.push((kind.to_string(), kind.clone(), None));
        }
    }
    if asked.is_empty() {
        return out;
    }
    let read = match session(ctx) {
        true => survey(ctx, &asked),
        false => Err(NO_SESSION.to_string()),
    };
    match read {
        Ok(all) => {
            for item in all.iter().filter(|i| i.raw.is_some()) {
                out.push(match torn(item, &all) {
                    Some(why) => Entry {
                        note: Some(why),
                        unreadable: Some(Unreadable::LeftAlone),
                        ..item.entry()
                    },
                    None => item.entry(),
                });
            }
            out.extend(unlisted(&all, &chosen, always));
        }
        Err(why) => out.extend(asked.iter().filter_map(|(key, _, raw)| {
            let raw = raw.as_ref()?;
            Some(left_alone(key, raw, why.clone()))
        })),
    }
    out
}

fn kind_of(e: &Entry) -> Option<Kind> {
    match &e.id {
        EntryId::DefaultApp(key) => Kind::parse(key).ok(),
        _ => None,
    }
}

pub fn asks(e: &Entry) -> bool {
    kind_of(e).is_some_and(|kind| kind.asks())
}

fn not_here_yet(e: &Entry) -> bool {
    e.unreadable.is_none() && matches!(&e.repo, Some(Val::App { name: None, .. }))
}

pub fn question_note<'e>(ctx: &Ctx, sel: impl Iterator<Item = &'e Entry>) -> Option<String> {
    let sel: Vec<&Entry> = sel.collect();
    let installs = sel.iter().any(|e| e.area() == AreaKind::Packages);
    let labels: Vec<&str> = sel
        .iter()
        .filter(|e| asks(e) && (e.note.is_none() || installs && not_here_yet(e)))
        .map(|e| e.label.as_str())
        .collect();
    if labels.is_empty() {
        return None;
    }
    let which = labels.join(", ");
    Some(match may_be_asked(ctx) {
        Err(why) => format!("{which}: left out here; {why}"),
        Ok(()) if labels.len() == 1 => format!(
            "macOS asks at the screen before it changes the app for {which}; click the button that names the new app"
        ),
        Ok(()) => format!(
            "macOS asks at the screen before it changes the app for {which}, one question after the other; click the button that names the new app each time"
        ),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Set,
    Kept,
    Unanswered,
}

pub fn seconds_left(limit: u64, rounds: u64, gone: Duration) -> Option<u64> {
    let left = limit.saturating_sub(rounds.max(gone.as_secs()));
    (left > 0).then_some(left)
}

fn wait(ctx: &Ctx, kind: &Kind, app: &App, before: u64) -> Result<Outcome, String> {
    let limit = if kind.asks() { ANSWER } else { AT_ONCE };
    let first = handlers::request(ctx, kind, app)?;
    let mut question = first.saw || first.asking > before;
    let taken = |r: &handlers::Reading| {
        let now = r.kinds.first().and_then(|k| k.app.as_ref());
        now.is_some_and(|now| now.is(app))
    };
    if taken(&first) {
        return Ok(Outcome::Set);
    }
    let waiting = ui::Spinner::start(&if kind.asks() {
        format!("waiting for an answer about {}", kind.label())
    } else {
        format!("waiting for macOS to change {}", kind.label())
    });
    let mut closed = 0;
    let started = Instant::now();
    for round in 0..limit {
        let Some(left) = seconds_left(limit, round, started.elapsed()) else {
            break;
        };
        waiting.detail(&format!("{left} s left, Ctrl-C stops"));
        ctx.sys.pause(1000);
        let Ok(now) = handlers::read(ctx, std::slice::from_ref(kind), &[]) else {
            continue;
        };
        if taken(&now) {
            return Ok(Outcome::Set);
        }
        closed = match now.asking > before {
            true => 0,
            false if question => closed + 1,
            false => 0,
        };
        question |= now.asking > before;
        if closed >= 3 {
            return Ok(Outcome::Kept);
        }
    }
    Ok(Outcome::Unanswered)
}

type Change = (String, Kind, App);

struct Page {
    kind: Kind,
    old: Option<App>,
    browser: Option<App>,
}

struct Run<'a> {
    ctx: &'a Ctx<'a>,
    again: &'static str,
    done: Done,
    silent: usize,
    asked: bool,
    stayed: Vec<String>,
    page: Option<Page>,
}

impl<'a> Run<'a> {
    fn new(ctx: &'a Ctx<'a>, again: &'static str) -> Self {
        Run {
            ctx,
            again,
            done: Done::default(),
            silent: 0,
            asked: false,
            stayed: Vec::new(),
            page: None,
        }
    }

    fn miss(&mut self, label: &str, why: &str) {
        self.done.notes.push(format!("{label}: {why}"));
    }

    fn change(&mut self, key: &str, kind: &Kind, app: &App) {
        let label = kind.label();
        let read = match handlers::read(self.ctx, &[kind.clone(), Kind::Browser], &[]) {
            Ok(read) => read,
            Err(why) => return self.miss(&label, &why),
        };
        let seen = read.kinds.first().cloned().unwrap_or_default();
        if !seen.known {
            return self.miss(&label, &unknown_type(kind));
        }
        if seen.app.as_ref().is_some_and(|now| now.is(app)) {
            self.done.keys.push(key.to_string());
            return;
        }
        let page = is_web_page(&seen).then(|| Page {
            kind: kind.clone(),
            old: seen.app.clone(),
            browser: read.kinds.get(1).and_then(|k| k.app.clone()),
        });
        let old = seen.app.map(|now| now.name());
        if kind.asks() {
            if let Err(why) = self.may_ask(seen.type_id.as_deref()) {
                return self.miss(&label, &why);
            }
            ui::progress(&format!(
                "{label}: macOS asks at the screen; the button with {} changes it, the {} leaves it",
                app.name(),
                match &old {
                    Some(old) => format!("one with {old}"),
                    None => "other one, Don't Change,".into(),
                }
            ));
            self.asked = true;
        }
        match wait(self.ctx, kind, app, read.asking) {
            Err(why) => self.miss(&label, &why),
            Ok(Outcome::Set) => {
                self.silent = 0;
                self.done.keys.push(key.to_string());
                self.page = self.page.take().or(page);
            }
            Ok(stays) => {
                self.stayed.extend(seen.type_id);
                self.stays(kind, app, (old.as_deref(), stays));
            }
        }
    }

    fn may_ask(&self, type_id: Option<&str>) -> Result<(), String> {
        may_be_asked(self.ctx).map_err(|why| match self.again {
            UNDO => format!("left out; {AT_THE_SCREEN}"),
            _ => format!("left out; {why}"),
        })?;
        if type_id.is_some_and(|t| self.stayed.iter().any(|s| s == t)) {
            return Err(
                "macOS asked about this type a moment ago, and it remained unchanged".to_string(),
            );
        }
        if self.silent >= GIVES_UP {
            return Err(format!(
                "not asked for, because the questions before it were not answered; {} continues with it",
                self.again
            ));
        }
        Ok(())
    }

    fn stays(&mut self, kind: &Kind, app: &App, (old, outcome): (Option<&str>, Outcome)) {
        let kept = match old {
            Some(old) => format!("{old} remains the default app"),
            None => "there is still no default app".to_string(),
        };
        let again = format!("{} {}", self.again, shell_quote(&kind.to_string()));
        let new = app.name();
        let why = match outcome {
            _ if !kind.asks() => format!("macOS did not take {new}, {kept}"),
            Outcome::Unanswered => {
                self.silent += 1;
                format!("{kept}, because {new} was not chosen within two minutes; if the question of macOS is still open, answering it changes the app at once, and {again} asks again")
            }
            _ => {
                self.silent = 0;
                format!("{kept}, because the question of macOS was closed without a change; {again} asks again")
            }
        };
        self.miss(&kind.label(), &why);
    }

    fn all(&mut self, mut list: Vec<Change>, others: Vec<Change>, browser: Option<&App>) {
        list.sort_by_key(|(_, kind, _)| (kind.asks(), *kind != Kind::Browser));
        for (key, kind, app) in &list {
            self.change(key, kind, app);
        }
        list.retain(|(key, ..)| self.done.keys.contains(key));
        list.extend(others);
        if self.asked {
            self.went_along(&list, browser);
        }
    }

    fn went_along(&mut self, all: &[Change], listed: Option<&App>) {
        let mut kinds: Vec<Kind> = all.iter().map(|(_, kind, _)| kind.clone()).collect();
        kinds.push(Kind::Browser);
        let Ok(mut now) = handlers::read(self.ctx, &kinds, &[]) else {
            return;
        };
        let browser = now.kinds.pop().and_then(|seen| seen.app);
        let moved = browser_note(self.again, self.page.as_ref(), browser.as_ref(), listed);
        for ((key, kind, wanted), seen) in all.iter().zip(&now.kinds) {
            let Some(app) = seen.app.as_ref().filter(|app| !app.is(wanted)) else {
                continue;
            };
            self.done.keys.retain(|done| done != key);
            if moved.is_none() || *kind != Kind::Browser {
                let too = is_web_page(seen);
                let note = along_note(self.again, kind, (&app.name(), &wanted.name()), too);
                self.done.notes.push(note);
            }
        }
        self.done.notes.extend(moved);
    }
}

fn along_note(again: &str, kind: &Kind, (now, before): (&str, &str), page: bool) -> String {
    let what = match kind {
        Kind::Browser => format!("the browser changed as well and is now {now}"),
        _ => format!("{} changed as well and now open with {now}", kind.label()),
    };
    let command = format!("{again} {}", shell_quote(&kind.to_string()));
    let too = match page {
        true => format!(", and if the browser follows, macOS keeps one app for both and {CONFIG_FILE} has to name the same one"),
        false => String::new(),
    };
    format!("{what} instead of {before}; {command} changes that back{too}")
}

fn browser_note(
    again: &str,
    page: Option<&Page>,
    now: Option<&App>,
    listed: Option<&App>,
) -> Option<String> {
    let (page, now) = (page?, now?);
    let before = page.browser.as_ref().filter(|before| !before.is(now))?;
    let label = page.kind.label();
    let next = match listed {
        _ if again == UNDO => String::new(),
        Some(app) if app.is(now) => String::new(),
        Some(_) => format!("; name the same app for both in {CONFIG_FILE}"),
        None if page.old.as_ref().is_some_and(|old| old.is(before)) => format!(
            "; {UNDO} {} changes both back",
            shell_quote(&page.kind.to_string())
        ),
        None => String::new(),
    };
    Some(format!(
        "the browser changed as well and is now {} instead of {}, because macOS keeps one app for it and {label} here{next}",
        now.name(),
        before.name()
    ))
}

fn gone(id: &str) -> String {
    format!("{id} is no longer installed")
}

pub fn undo_refusal(ctx: &Ctx, key: &str, old: Option<&Value>) -> Option<String> {
    if old.is_none() {
        return Some("no app opened it before, and macOS has no way back to that".into());
    }
    let asks = Kind::parse(key).is_ok_and(|kind| kind.asks());
    (asks && may_be_asked(ctx).is_err()).then(|| AT_THE_SCREEN.to_string())
}

fn earlier_apps(sel: &[&PutBack]) -> Vec<String> {
    sel.iter()
        .filter_map(|p| p.old.as_ref()?.as_string().map(String::from))
        .collect()
}

pub fn missing(ctx: &Ctx, sel: &[&PutBack]) -> Vec<Option<String>> {
    let ids = earlier_apps(sel);
    let apps = handlers::read(ctx, &[], &ids).map_or_else(|_| Vec::new(), |r| r.apps);
    let lost = |p: &&PutBack| {
        let old = p.old.as_ref()?.as_string()?;
        let at = ids.iter().position(|id| id == old)?;
        apps.get(at)?.is_none().then(|| gone(old))
    };
    sel.iter().map(lost).collect()
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut run = Run::new(ctx, UNDO);
    let ids = earlier_apps(sel);
    let found = handlers::read(ctx, &[], &ids).map_err(|why| anyhow!(why))?;
    let mut list = Vec::new();
    for p in sel {
        let old = p.old.as_ref().and_then(Value::as_string);
        let (Some(kind), Some(old)) = (kind_of(&p.entry), old) else {
            continue;
        };
        let at = ids.iter().position(|id| id == old);
        match at.and_then(|at| found.apps[at].clone()) {
            Some(app) => list.push((p.entry.key(), kind, app)),
            None => run.miss(&p.entry.label, &gone(old)),
        }
    }
    run.all(list, Vec::new(), None);
    Ok(run.done)
}

pub fn recorded(ctx: &Ctx, key: &str) -> crate::journal::Seen {
    let kind = Kind::parse(key).ok()?;
    if !session(ctx) {
        return None;
    }
    let seen = handlers::read(ctx, &[kind], &[]).ok()?.kinds.pop()?;
    Some(seen.app.map(|app| Value::String(app.id)))
}

pub fn recorded_words(ctx: &Ctx, v: Option<&Value>) -> String {
    let Some(id) = v.and_then(Value::as_string) else {
        return "no app".into();
    };
    let found = handlers::read(ctx, &[], &[id.to_string()]).ok();
    let app = found.and_then(|mut r| r.apps.pop().flatten());
    app.map_or_else(|| id.to_string(), |app| value(&app).short())
}

type Listing = (String, Kind, Option<String>);

fn files_and_browser(ctx: &Ctx, machine: &str) -> Vec<Listing> {
    let Ok(d) = ctx.config.desired_for(machine) else {
        return Vec::new();
    };
    let file = |(key, app): (&String, &String)| {
        let kind = Kind::parse(key).ok()?;
        if !kind.is_file() && kind != Kind::Browser {
            return None;
        }
        Some((key.clone(), kind, Some(app.clone())))
    };
    d.default_apps.iter().filter_map(file).collect()
}

pub fn type_notes(ctx: &Ctx, machines: &[String]) -> Vec<String> {
    let mut lists: Vec<(&String, Vec<Listing>)> = machines
        .iter()
        .map(|m| (m, files_and_browser(ctx, m)))
        .collect();
    lists.retain(|(_, files)| files.len() > 1);
    let mut asked: Vec<Listing> = Vec::new();
    for file in lists.iter().flat_map(|(_, files)| files) {
        if !asked.contains(file) {
            asked.push(file.clone());
        }
    }
    if asked.is_empty() {
        return Vec::new();
    }
    let all = survey(ctx, &asked).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for (machine, files) in &lists {
        let here = |i: &&Item| files.iter().any(|f| f.0 == i.key && f.2 == i.raw);
        let mine: Vec<&Item> = all.iter().filter(here).collect();
        let here = **machine == ctx.machine;
        for note in browser_and_pages(&mine, here) {
            if !out.contains(&note) {
                out.push(note);
            }
        }
        for (at, a) in mine.iter().enumerate() {
            let others = mine[at + 1..].iter();
            for b in others.filter(|b| b.same_type(a) && !b.agrees(a)) {
                let note = two_apps(a, b);
                if !out.contains(&note) {
                    out.push(note);
                }
            }
        }
    }
    out
}

fn browser_and_pages(mine: &[&Item], here: bool) -> Vec<String> {
    let Some(browser) = mine.iter().find(|i| i.kind == Kind::Browser) else {
        return Vec::new();
    };
    let apart = |page: &Item| match (&page.seen.app, &browser.seen.app) {
        (Some(a), Some(b)) => here && !a.is(b),
        _ => false,
    };
    let app = |i: &Item| i.raw.clone().unwrap_or_default();
    mine.iter()
        .filter(|i| is_web_page(&i.seen) && !i.agrees(browser) && !apart(i))
        .map(|page| {
            format!(
                "{SECTION}: the repo names {} for the browser and {} for {}; newer versions of macOS keep one app for both, and there each of the two entries changes the other, so name the same app for both",
                app(browser),
                app(page),
                page.kind.label()
            )
        })
        .collect()
}

fn two_apps(a: &Item, b: &Item) -> String {
    let app = |i: &Item| i.raw.clone().unwrap_or_default();
    format!(
        "{SECTION}: {} and {} are one type for macOS, so it opens both with the same app, and the repo names {} and {}; heimr leaves both unchanged until they agree",
        a.kind,
        b.kind,
        app(a),
        app(b)
    )
}

pub fn found_here(ctx: &Ctx, name: &str) -> Option<String> {
    if !session(ctx) {
        return None;
    }
    let mut found = handlers::read(ctx, &[], &[name.to_string()]).ok()?;
    let app = found.apps.pop().flatten()?;
    app_problem(&app.id).is_none().then_some(app.id)
}

fn has_key(t: &dyn TableLike, key: &str) -> bool {
    tomlutil::nested_ref(t, &[SECTION]).is_some_and(|t| t.contains_key(key))
}

fn to_store(ctx: &Ctx, key: &str, e: &Entry) -> Result<String, String> {
    let listed = ctx.desired.default_apps.get(key);
    if let Some(raw) = listed.filter(|_| e.repo_canon() == e.mac_canon()) {
        return Ok(raw.clone());
    }
    match &e.mac {
        Some(Val::App { id, .. }) if app_problem(id).is_none() => Ok(id.clone()),
        Some(Val::App { id, .. }) => Err(format!(
            "{id} has no bundle id heimr could store; left as is"
        )),
        _ if listed.is_some() => Err(format!(
            "no app opens it on this Mac; the entry in {CONFIG_FILE} is kept"
        )),
        _ => Err(format!(
            "no app opens it on this Mac, and {CONFIG_FILE} has no word for that; left as is"
        )),
    }
}

impl Area for DefaultApps {
    fn kind(&self) -> AreaKind {
        AreaKind::DefaultApps
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        if ctx.desired.default_apps.is_empty() {
            return Ok(Vec::new());
        }
        Ok(all_entries(ctx, &[]))
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        let mut all = all_entries(ctx, &[Kind::Browser, Kind::Mail]);
        all.retain(|e| e.repo.is_none());
        all
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        let words = |v: &Option<Val>| match v {
            Some(v) => v.short(),
            None => "no app".into(),
        };
        format!("{} instead of {}", words(&e.repo), words(&e.mac))
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut run = Run::new(ctx, APPLY);
        let all = survey(ctx, &listed(ctx)).map_err(|why| anyhow!(why))?;
        let mut list = Vec::new();
        for e in sel {
            let Some(item) = all
                .iter()
                .find(|i| e.id == EntryId::DefaultApp(i.key.clone()))
            else {
                continue;
            };
            if let Some(why) = item.missing().or_else(|| torn(item, &all)) {
                run.miss(&e.label, &why);
            } else if let Some(app) = &item.app {
                list.push((e.key(), item.kind.clone(), app.clone()));
            }
        }
        let chosen = |i: &Item| {
            sel.iter()
                .any(|e| e.id == EntryId::DefaultApp(i.key.clone()))
        };
        let others = all.iter().filter(|i| i.is_set() && !chosen(i));
        let others = others.filter_map(|i| Some((i.entry().key(), i.kind.clone(), i.app.clone()?)));
        let browser = all.iter().find(|i| i.kind == Kind::Browser);
        run.all(list, others.collect(), browser.and_then(|b| b.app.as_ref()));
        Ok(run.done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::DefaultApp(key) = &e.id else {
            return None;
        };
        Some(areas::place(ctx, doc, to, &|t| has_key(t, key)))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let EntryId::DefaultApp(key) = &e.id else {
                continue;
            };
            let app = match to_store(ctx, key, e) {
                Ok(app) => app,
                Err(why) => {
                    done.notes.push(format!("{}: {why}", e.label));
                    continue;
                }
            };
            let layer = areas::place(ctx, doc, to, &|t| has_key(t, key));
            let lt = tomlutil::layer_table_mut(doc, &layer, true)
                .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
            let at = tomlutil::nested_mut(lt, &[SECTION], true)
                .ok_or_else(|| anyhow!("[{SECTION}] is not a table"))?;
            tomlutil::put(at, key, toml_edit::value(app));
            let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
                tomlutil::remove_key(t, &[SECTION], key)
            });
            let others = areas::elsewhere(ctx, doc, &|t| has_key(t, key));
            done.notes.extend(areas::layering_notes(
                ctx, &e.label, &layer, &cleared, &others,
            ));
            done.keys.push(e.key());
        }
        Ok(done)
    }
}
