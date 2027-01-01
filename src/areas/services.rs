use crate::areas::packages::{self, Installed, PackageKind};
use crate::areas::{self, Area, AreaKind, Done, FollowUp, PutBack};
use crate::config::{same_listed, Desired, RawLayer};
use crate::copies;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::journal;
use crate::launchd::{self, Job, Loaded};
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::prune::short;
use crate::runner::BREW_ENV;
use crate::search::{self, Index};
use crate::secrets;
use crate::service_lists::{self as lists, Place};
use crate::services::{self as homebrew, Listed};
use crate::tomlutil::Layer;
use crate::ui;
use anyhow::Result;
use plist::Value;
use std::cell::OnceCell;
use std::path::Path;
use toml_edit::DocumentMut;

pub const NOT_AT_LOGIN: &str = "running until logout only";
const FAILS: &str = "failing";
const OLDER: &str = "running with an older property list";
const OFF: &str = "switched off";
pub const NO_SESSION: &str =
    "this account is not logged in at the screen, and services run only in a login session";

pub const SILENT: &str = "Homebrew did not report which services there are";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ServiceKind {
    Brew,
    Agent,
}

impl ServiceKind {
    pub const ALL: [ServiceKind; 2] = [ServiceKind::Brew, ServiceKind::Agent];

    pub fn name(self) -> &'static str {
        match self {
            ServiceKind::Brew => "brew",
            ServiceKind::Agent => "agent",
        }
    }

    pub fn list_key(self) -> &'static str {
        match self {
            ServiceKind::Brew => "brew",
            ServiceKind::Agent => "agents",
        }
    }

    pub fn parse(text: &str) -> Option<ServiceKind> {
        ServiceKind::ALL.into_iter().find(|k| k.name() == text)
    }

    pub fn same(self, a: &str, b: &str) -> bool {
        match self {
            ServiceKind::Brew => same_listed(PackageKind::Formula, a, b),
            ServiceKind::Agent => a == b,
        }
    }

    pub fn label(self, name: &str) -> String {
        match self {
            ServiceKind::Brew => format!("service {name}"),
            ServiceKind::Agent => format!("agent {name}"),
        }
    }

    pub fn problem(self, name: &str) -> Option<String> {
        match self {
            ServiceKind::Agent => launchd::label_problem(name),
            ServiceKind::Brew if name.contains('/') && packages::safe_token(name) => Some(format!(
                "is the full name of a formula; a service uses the short one, {}",
                short(name)
            )),
            ServiceKind::Brew if name.starts_with('-') || !packages::safe_token(name) => {
                Some("is not the name of a formula (letters, digits and @ . _ + - only)".into())
            }
            ServiceKind::Brew => None,
        }
    }
}

pub fn listed_in(d: &Desired, kind: ServiceKind) -> &[String] {
    match kind {
        ServiceKind::Brew => &d.services_brew,
        ServiceKind::Agent => &d.services_agents,
    }
}

pub fn listed_name<'a>(d: &'a Desired, kind: ServiceKind, name: &str) -> Option<&'a String> {
    listed_in(d, kind).iter().find(|x| kind.same(x, name))
}

pub fn list_problems(layer: &str, l: &RawLayer) -> Vec<String> {
    let Some(s) = &l.services else {
        return Vec::new();
    };
    let problems = |kind: ServiceKind, list: &[String]| -> Vec<String> {
        list.iter()
            .map(|n| n.strip_prefix('-').unwrap_or(n))
            .filter_map(|n| Some((n, kind.problem(n)?)))
            .map(|(n, why)| format!("{layer}: services.{} {n:?} {why}", kind.list_key()))
            .collect()
    };
    let mut out = problems(ServiceKind::Brew, &s.brew);
    out.extend(problems(ServiceKind::Agent, &s.agents));
    out
}

pub fn label_problems(ctx: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    for layer in ctx.config.over_base(ctx.every_layer()) {
        let Some(raw) = ctx.config.raw_layer(&layer) else {
            continue;
        };
        for label in raw.services.iter().flat_map(|s| &s.agents) {
            if launchd::label_problem(label).is_some() {
                continue;
            }
            for dir in copies::all_dirs(ctx) {
                let path = dir.join(launchd::rel(label));
                let Some(why) = copy_problem(ctx, &path, label) else {
                    continue;
                };
                let shown = path.strip_prefix(&ctx.repo).unwrap_or(&path).display();
                let text = format!("{shown} {why}, and services.agents lists {label}");
                if !out.contains(&text) {
                    out.push(text);
                }
            }
        }
    }
    out
}

pub(crate) fn link_problem(ctx: &Ctx, rel: &str) -> Option<String> {
    let link = copies::mac_link(ctx, rel)?;
    Some(format!(
        "{} is a symbolic link, and heimr loads only a plain file",
        ui::tilde(&ctx.home, &link)
    ))
}

pub(crate) fn copy_problem(ctx: &Ctx, path: &Path, label: &str) -> Option<String> {
    match ctx.sys.read(path) {
        Ok(bytes) => checked_job(&bytes?, label).err(),
        Err(_) => Some("could not be read".into()),
    }
}

fn checked_job(bytes: &[u8], label: &str) -> std::result::Result<Job, String> {
    let Some(job) = Job::parse(bytes) else {
        return Err("is not a property list".into());
    };
    if job.label.as_deref() != Some(label) {
        return Err(match &job.label {
            Some(other) => format!("has the Label {:?}", ui::foreign(other, 80)),
            None => "has no Label".into(),
        });
    }
    if job.runs().is_none() {
        return Err("names no program to run".into());
    }
    Ok(job)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Runs,
    Fails,
    Older,
    UntilLogout,
    NoFile,
    Stopped,
    Off,
}

impl State {
    pub fn val(self) -> Option<Val> {
        let text = |t: &str| Some(Val::Plist(Value::String(t.into())));
        match self {
            State::Runs => Some(Val::Present),
            State::Fails => text(FAILS),
            State::Older => text(OLDER),
            State::UntilLogout | State::NoFile => text(NOT_AT_LOGIN),
            State::Stopped | State::Off => None,
        }
    }

    fn recorded(self) -> Option<Value> {
        match self {
            State::Runs | State::Fails | State::Older | State::NoFile => Some(Value::Boolean(true)),
            State::UntilLogout => Some(Value::String(NOT_AT_LOGIN.into())),
            State::Off => Some(Value::String(OFF.into())),
            State::Stopped => None,
        }
    }

    pub fn up(self) -> bool {
        !matches!(self, State::Stopped | State::Off)
    }
}

pub fn state_words(id: &EntryId, v: Option<&Val>) -> String {
    match (id, v) {
        (_, Some(Val::Plist(Value::String(s)))) => s.clone(),
        (EntryId::Service(ServiceKind::Agent, _), Some(_)) => "loaded".into(),
        (EntryId::Service(ServiceKind::Agent, _), None) => "not loaded".into(),
        (_, Some(_)) => "running".into(),
        (_, None) => "stopped".into(),
    }
}

pub fn recorded_words(id: &EntryId, v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(_) => state_words(id, Some(&Val::Present)),
        None => state_words(id, None),
    }
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub name: String,
    pub state: State,
    pub at_login: bool,
    pub runs: Option<String>,
    pub about: Option<String>,
    pub waits: Option<String>,
}

impl Seen {
    fn new(name: &str, state: State) -> Seen {
        Seen {
            name: name.to_string(),
            state,
            at_login: false,
            runs: None,
            about: None,
            waits: None,
        }
    }

    pub fn note(&self) -> Option<String> {
        let parts: Vec<&str> = [&self.about, &self.runs, &self.waits]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

pub type Reading = std::result::Result<Seen, String>;

pub struct Reader<'a> {
    ctx: &'a Ctx<'a>,
    brew: OnceCell<Option<Vec<Listed>>>,
    uid: OnceCell<Option<String>>,
    disabled: OnceCell<Vec<String>>,
    session: OnceCell<bool>,
    formulae: OnceCell<Option<Installed>>,
    index: OnceCell<Option<Index>>,
}

impl<'a> Reader<'a> {
    pub fn new(ctx: &'a Ctx<'a>) -> Self {
        Reader {
            ctx,
            brew: OnceCell::new(),
            uid: OnceCell::new(),
            disabled: OnceCell::new(),
            session: OnceCell::new(),
            formulae: OnceCell::new(),
            index: OnceCell::new(),
        }
    }

    pub fn ctx(&self) -> &'a Ctx<'a> {
        self.ctx
    }

    pub fn session(&self) -> bool {
        *self.session.get_or_init(|| {
            !self.ctx.no_session && crate::background::session_here(self.ctx.sys) != Some(false)
        })
    }

    pub fn brew_list(&self) -> Option<&Vec<Listed>> {
        self.brew.get_or_init(|| homebrew::list(self.ctx)).as_ref()
    }

    pub fn is_silent(&self) -> bool {
        self.brew_list().is_none() && self.ctx.sys.run("brew", &["--version"]).is_ok()
    }

    pub fn user(&self) -> std::result::Result<&str, String> {
        let read = || crate::agent::uid(self.ctx).ok().filter(|u| !u.is_empty());
        let uid = self.uid.get_or_init(read).as_deref();
        uid.ok_or_else(|| "macOS did not give the user id".to_string())
    }

    fn is_disabled(&self, uid: &str, label: &str) -> bool {
        self.disabled
            .get_or_init(|| launchd::disabled(self.ctx, uid))
            .iter()
            .any(|l| l == label)
    }

    fn formulae(&self) -> Option<&Installed> {
        let read = || packages::installed_formulae(self.ctx);
        self.formulae.get_or_init(read).as_ref()
    }

    pub fn installed(&self, name: &str) -> Option<bool> {
        let all = self.formulae()?;
        let mut names = all
            .versions
            .keys()
            .filter_map(|id| id.package_of(PackageKind::Formula));
        let there = names.any(|f| ServiceKind::Brew.same(short(f), name));
        Some(there || self.behind(name).is_some())
    }

    fn behind(&self, name: &str) -> Option<String> {
        let real = self.formulae()?.real_formula(name)?;
        Some(short(&real).to_string())
    }

    pub fn same_formula(&self, a: &str, b: &str) -> bool {
        ServiceKind::Brew.same(a, b)
            || self
                .behind(a)
                .is_some_and(|real| Some(real) == self.behind(b))
    }

    pub fn known(&self, name: &str) -> Option<&Listed> {
        let list = self.brew_list()?;
        let called = |name: &str| list.iter().find(|s| ServiceKind::Brew.same(&s.name, name));
        called(name).or_else(|| called(&self.behind(name)?))
    }

    pub fn listed_as(&self, service: &str) -> Option<&String> {
        let desired = &self.ctx.desired;
        listed_name(desired, ServiceKind::Brew, service).or_else(|| {
            let means = |n: &&String| self.known(n).is_some_and(|s| s.name == service);
            desired.services_brew.iter().find(means)
        })
    }

    pub fn read(&self, kind: ServiceKind, name: &str) -> Reading {
        if let Some(why) = kind.problem(name) {
            return Err(format!("{name:?} {why}"));
        }
        if !self.session() {
            return Err(NO_SESSION.into());
        }
        match kind {
            ServiceKind::Brew => self.formula(name),
            ServiceKind::Agent => self.agent(name),
        }
    }

    fn formula(&self, name: &str) -> Reading {
        if self.brew_list().is_none() {
            return Err(SILENT.into());
        }
        match self.known(name) {
            Some(s) => brew_seen(self.ctx, s),
            None => self.not_listed(name),
        }
    }

    fn not_listed(&self, name: &str) -> Reading {
        let ctx = self.ctx;
        let missing = match self.installed(name) {
            None => return Err("Homebrew did not report which formulae are installed".into()),
            Some(true) => return Err(format!("the formula {name} has no service")),
            Some(false) => format!("the formula {name} is not installed"),
        };
        let Some(formula) = self.listed_formula(name) else {
            let unless = match self.index().is_none() && !ctx.desired.formulae.is_empty() {
                true => ", unless it is another name of a formula that is listed",
                false => "",
            };
            return Err(format!(
                "{missing}, and the repo does not list it for this Mac under this name; heimr add {name} does{unless}"
            ));
        };
        if !ctx.is_managed(AreaKind::Packages) {
            return Err(format!(
                "{missing}, and packages are switched off for this Mac"
            ));
        }
        let mut seen = Seen::new(name, State::Stopped);
        seen.waits = Some(format!(
            "{missing} yet; heimr apply packages {formula} does that"
        ));
        Ok(seen)
    }

    fn index(&self) -> Option<&Index> {
        let read = || search::load_index(self.ctx.sys).ok().flatten();
        self.index.get_or_init(read).as_ref()
    }

    fn listed_formula(&self, name: &str) -> Option<&String> {
        let mut all = self.ctx.desired.formulae.iter();
        let by_name = all.find(|f| ServiceKind::Brew.same(short(f), name));
        by_name.or_else(|| {
            let index = self.index()?;
            let real = |name: &str| {
                let low = name.to_lowercase();
                let other = index.formula_aliases.get(&low);
                other
                    .or_else(|| index.formula_renames.get(&low))
                    .cloned()
                    .unwrap_or(low)
            };
            let mut all = self.ctx.desired.formulae.iter();
            all.find(|f| real(short(f)) == real(name))
        })
    }

    fn agent(&self, label: &str) -> Reading {
        let ctx = self.ctx;
        let rel = launchd::rel(label);
        if let Some(why) = link_problem(ctx, &rel) {
            return Err(why);
        }
        let bytes = match ctx.sys.read(&ctx.home.join(&rel)) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return self.agent_from_repo(label, &rel),
            Err(_) => return Err(format!("~/{rel} could not be read")),
        };
        let job = checked_job(&bytes, label).map_err(|why| format!("~/{rel} {why}"))?;
        let loaded = self.loaded(label, &rel)?;
        let off = self.is_disabled(self.user()?, label);
        let state = match &loaded {
            None if off => State::Off,
            None => State::Stopped,
            Some(_) if off => State::UntilLogout,
            Some(l) if l.differs(&job) => State::Older,
            Some(l) if l.fails() => State::Fails,
            Some(_) => State::Runs,
        };
        let mut seen = Seen::new(label, state);
        seen.at_login = !off;
        let next = || repo_program(ctx, label, &job);
        let next = (state != State::Runs).then(next).flatten();
        let words = program_words(ctx, &job);
        seen.runs = Some(next.map_or_else(|| words.clone(), |next| format!("{words}; {next}")));
        seen.about = match state {
            State::Off => Some("launchctl disable switched it off".into()),
            State::Fails => loaded.and_then(|l| l.exit),
            _ => None,
        };
        Ok(seen)
    }

    fn loaded(&self, label: &str, rel: &str) -> std::result::Result<Option<Loaded>, String> {
        let ctx = self.ctx;
        let Some(loaded) = launchd::loaded(ctx, self.user()?, label) else {
            return Err("launchctl did not report whether it is loaded".into());
        };
        let path = loaded.as_ref().and_then(|l| l.path.as_deref());
        match elsewhere(ctx, path, rel) {
            Some(other) => Err(format!("launchd has it from {other}")),
            None => Ok(loaded),
        }
    }

    fn agent_from_repo(&self, label: &str, rel: &str) -> Reading {
        let ctx = self.ctx;
        let missing = format!("there is no ~/{rel}");
        let copy = copies::deciding(ctx, rel).filter(|c| c.link.is_none());
        let Some(copy) = copy else {
            return Err(format!(
                "{missing}, neither on this Mac nor among the files of the repo"
            ));
        };
        if !ctx.is_managed(AreaKind::Files) {
            return Err(format!(
                "{missing}, and files are switched off for this Mac"
            ));
        }
        let Ok(Some(bytes)) = ctx.sys.read(&copy.path) else {
            return Err(format!("{missing}, and its copy in the repo is unreadable"));
        };
        let dir = copies::layer_rel(ctx, &copy.layer);
        let job = checked_job(&bytes, label).map_err(|why| format!("{dir}/{rel} {why}"))?;
        let state = match self.loaded(label, rel)? {
            Some(_) => State::NoFile,
            None => State::Stopped,
        };
        let mut seen = Seen::new(label, state);
        seen.runs = Some(program_words(ctx, &job));
        seen.waits = Some(format!(
            "{missing} yet; heimr apply files {} writes it",
            crate::output::shell_quote(rel)
        ));
        Ok(seen)
    }
}

fn program_words(ctx: &Ctx, job: &Job) -> String {
    let words = job.words(&ctx.home);
    let there = |p: &str| !p.starts_with('/') || ctx.sys.exists(Path::new(p));
    match job.runs() {
        Some(p) if !there(p) => format!("{words}, and that program is not there yet"),
        _ => words,
    }
}

fn repo_job(ctx: &Ctx, label: &str) -> Option<std::result::Result<Job, String>> {
    let copy = copies::deciding(ctx, &launchd::rel(label)).filter(|c| c.link.is_none())?;
    let bytes = ctx.sys.read(&copy.path).ok().flatten()?;
    Some(checked_job(&bytes, label))
}

fn repo_program(ctx: &Ctx, label: &str, here: &Job) -> Option<String> {
    if !ctx.is_managed(AreaKind::Files) {
        return None;
    }
    let there = repo_job(ctx, label)?.ok()?;
    let words = program_words(ctx, &there);
    if words != program_words(ctx, here) {
        return Some(format!("its property list in the repo {words}"));
    }
    let same = (&there.program, &there.arguments) == (&here.program, &here.arguments);
    let filled_in = secrets::listed(ctx, &launchd::rel(label));
    (!same && !filled_in).then(|| "its property list in the repo gives it other arguments".into())
}

fn elsewhere(ctx: &Ctx, path: Option<&str>, rel: &str) -> Option<String> {
    let path = Path::new(path?);
    let own = ctx.home.join(rel);
    let same = path == own || ctx.sys.resolve(path) == ctx.sys.resolve(&own);
    (!same).then(|| ui::tilde(&ctx.home, path))
}

fn brew_seen(ctx: &Ctx, s: &Listed) -> Reading {
    if s.root {
        return Err(format!(
            "root runs it for the whole Mac, and heimr leaves that unchanged; sudo brew services stop {} ends it",
            s.name
        ));
    }
    let up = if s.at_login {
        State::Runs
    } else {
        State::UntilLogout
    };
    let state = match s.status.as_str() {
        "started" | "scheduled" | "stopped" => up,
        "error" => State::Fails,
        _ if s.idle() => State::Stopped,
        other => {
            return Err(format!(
                "Homebrew gives its state as {}",
                ui::foreign(other, 24)
            ))
        }
    };
    let mut seen = Seen::new(&s.name, state);
    seen.at_login = s.at_login;
    seen.about = match s.status.as_str() {
        _ if s.idle() && s.at_login => {
            Some("not running now, but it starts at the next login".into())
        }
        "scheduled" => Some("runs on a schedule".into()),
        "stopped" => Some("loaded, and its program has ended".into()),
        "error" => s.exit.map(|code| format!("exit code {code}")),
        _ => None,
    };
    let job = ctx.sys.read(&s.file).ok().flatten();
    let job = job.as_deref().and_then(Job::parse);
    seen.runs = job
        .filter(|j| j.runs().is_some())
        .map(|j| j.words(&ctx.home));
    Ok(seen)
}

fn entry(kind: ServiceKind, name: &str, listed: bool, reading: Reading) -> Entry {
    let (mac, note, unreadable) = match reading {
        Ok(seen) => (seen.state.val(), seen.note(), None),
        Err(why) => (None, Some(why), Some(Unreadable::LeftAlone)),
    };
    Entry {
        id: EntryId::Service(kind, name.to_string()),
        label: kind.label(name),
        display: None,
        repo: listed.then_some(Val::Present),
        mac,
        needs_root: false,
        note,
        unreadable,
        versions: None,
    }
}

fn brew_may_run(ctx: &Ctx) -> bool {
    let folder = ctx.home.join(launchd::FOLDER);
    let files = ctx.sys.list_dir(&folder).unwrap_or_default();
    files.iter().any(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("homebrew.") || n.starts_with("sh.brew."))
    })
}

fn unlisted_formulae(ctx: &Ctx, reader: &Reader) -> Vec<Entry> {
    let list = reader.brew_list().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter(|s| reader.listed_as(&s.name).is_none())
        .filter(|s| ServiceKind::Brew.problem(&s.name).is_none())
        .filter_map(|s| brew_seen(ctx, s).ok())
        .filter(|seen| seen.state.up())
        .map(|seen| entry(ServiceKind::Brew, &seen.name.clone(), false, Ok(seen)))
        .collect()
}

pub fn own_agents(ctx: &Ctx) -> Vec<String> {
    if !ctx.is_managed(AreaKind::Files) || copies::dir_problem(&ctx.desired.files_dir).is_some() {
        return Vec::new();
    }
    let mut labels: Vec<String> = Vec::new();
    for layer in ctx.own_chain() {
        let dir = copies::layer_dir(ctx, &layer).join(launchd::FOLDER);
        for path in ctx.sys.list_dir(&dir).unwrap_or_default() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let rel = format!("{}/{name}", launchd::FOLDER);
            if let Some(label) = launchd::label_at(&rel) {
                if !labels.iter().any(|l| l == label) {
                    labels.push(label.to_string());
                }
            }
        }
    }
    labels.sort();
    labels
}

fn unlisted_agents(ctx: &Ctx, reader: &Reader) -> Vec<Entry> {
    own_agents(ctx)
        .iter()
        .filter(|l| listed_name(&ctx.desired, ServiceKind::Agent, l).is_none())
        .filter_map(|l| Some((l, reader.read(ServiceKind::Agent, l).ok()?)))
        .filter(|(_, seen)| seen.state.up())
        .map(|(l, seen)| entry(ServiceKind::Agent, l, false, Ok(seen)))
        .collect()
}

pub fn all_entries(ctx: &Ctx, reader: &Reader, every: bool) -> Vec<Entry> {
    let d = &ctx.desired;
    let mut out = Vec::new();
    for kind in ServiceKind::ALL {
        for name in listed_in(d, kind) {
            out.push(entry(kind, name, true, reader.read(kind, name)));
        }
    }
    if (every || asks_homebrew(ctx)) && reader.session() {
        out.extend(unlisted_formulae(ctx, reader));
    }
    out.extend(unlisted_agents(ctx, reader));
    out
}

fn asks_homebrew(ctx: &Ctx) -> bool {
    !ctx.desired.services_brew.is_empty() || brew_may_run(ctx)
}

pub fn unseen_note(ctx: &Ctx) -> Option<String> {
    if !ctx.is_managed(AreaKind::Services) || asks_homebrew(ctx) {
        return None;
    }
    let reader = Reader::new(ctx);
    let found = match reader.session() {
        true => unlisted_formulae(ctx, &reader).len(),
        false => 0,
    };
    let (run, are, them) = match found {
        0 => return None,
        1 => ("runs", "is", "it"),
        _ => ("run", "are", "them"),
    };
    Some(format!(
        "{} {run} on this Mac and {are} not in the repo; heimr services list shows {them}",
        crate::output::n(found, "service", "services")
    ))
}

fn service_of(e: &Entry) -> Option<(ServiceKind, &str)> {
    match &e.id {
        EntryId::Service(kind, name) => Some((*kind, name)),
        _ => None,
    }
}

pub fn brew(ctx: &Ctx, verb: &str, name: &str) -> std::result::Result<(), String> {
    let args = ["services", verb, name];
    match ctx
        .sys
        .run_env_timeout("brew", &args, &BREW_ENV, homebrew::CHANGE_SECS)
    {
        Ok(out) if out.ok() => Ok(()),
        Ok(out) => Err(match homebrew::said(&out.stderr) {
            Some(said) => format!("brew services {verb} failed: {}", ui::foreign(&said, 300)),
            None => format!("brew services {verb} ended with code {}", out.code),
        }),
        Err(e) => Err(format!("{e:#}")),
    }
}

fn steps_key(kind: ServiceKind, name: &str) -> String {
    format!("{}/{name}", kind.name())
}

fn in_steps(
    ctx: &Ctx,
    (kind, seen): (ServiceKind, &Seen),
    to: Option<&Value>,
    act: impl FnOnce() -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    let key = steps_key(kind, &seen.name);
    let was = cut_off(ctx, kind, seen).map_or_else(|| seen.state.recorded(), |(was, _)| was);
    journal::begin_steps(ctx, &key, was.as_ref(), to);
    act()?;
    journal::end_steps(ctx, &key);
    Ok(())
}

type Way = (Option<Value>, Option<Value>);

fn cut_off(ctx: &Ctx, kind: ServiceKind, seen: &Seen) -> Option<Way> {
    let steps = journal::begun_steps(ctx).remove(&steps_key(kind, &seen.name))?;
    let way = (steps.was.value()?, steps.to.value()?);
    is_on_the_way(seen, &way).then_some(way)
}

fn is_on_the_way(seen: &Seen, (was, to): &Way) -> bool {
    if seen.state.recorded() == *was {
        return false;
    }
    match seen.state {
        State::Stopped => to.is_some(),
        State::Off => is_loaded(to) && word(was).is_some(),
        _ => seen.at_login && word(to) == Some(NOT_AT_LOGIN),
    }
}

fn word(recorded: &Option<Value>) -> Option<&str> {
    recorded.as_ref().and_then(Value::as_string)
}

fn is_loaded(recorded: &Option<Value>) -> bool {
    recorded.is_some() && word(recorded) != Some(OFF)
}

fn way_of(ctx: &Ctx, id: &EntryId) -> Option<Way> {
    let EntryId::Service(kind, name) = id else {
        return None;
    };
    if journal::begun_steps(ctx).is_empty() {
        return None;
    }
    let seen = Reader::new(ctx).read(*kind, name).ok()?;
    cut_off(ctx, *kind, &seen)
}

pub fn before_steps(ctx: &Ctx, id: &EntryId) -> journal::Seen {
    way_of(ctx, id).map(|(was, _)| was)
}

pub fn forget_steps_of(ctx: &Ctx, id: &EntryId) {
    let EntryId::Service(kind, name) = id else {
        return;
    };
    if journal::begun_steps(ctx).is_empty() {
        return;
    }
    if let Ok(seen) = Reader::new(ctx).read(*kind, name) {
        forget_steps(ctx, *kind, &seen);
    }
}

pub fn forget_ended_steps(ctx: &Ctx) {
    let begun = journal::begun_steps(ctx);
    if begun.is_empty() {
        return;
    }
    let reader = Reader::new(ctx);
    for key in begun.keys() {
        let named =
            |kind: &ServiceKind| Some((*kind, key.strip_prefix(kind.name())?.strip_prefix('/')?));
        let ended = match ServiceKind::ALL.iter().find_map(named) {
            Some((kind, name)) => reader
                .read(kind, name)
                .is_ok_and(|seen| cut_off(ctx, kind, &seen).is_none()),
            None => true,
        };
        if ended {
            journal::end_steps(ctx, key);
        }
    }
}

pub fn forget_steps(ctx: &Ctx, kind: ServiceKind, seen: &Seen) {
    journal::end_steps(ctx, &steps_key(kind, &seen.name));
}

fn was_loaded(ctx: &Ctx, label: &str) -> bool {
    let id = EntryId::Service(ServiceKind::Agent, label.to_string());
    way_of(ctx, &id).is_some_and(|(was, to)| is_loaded(&was) && is_loaded(&to))
}

pub fn start(reader: &Reader, kind: ServiceKind, name: &str) -> std::result::Result<(), String> {
    let seen = reader.read(kind, name)?;
    if let Some(waits) = seen.waits {
        return Err(waits);
    }
    let ctx = reader.ctx;
    let to = Value::Boolean(true);
    in_steps(ctx, (kind, &seen), Some(&to), || match kind {
        ServiceKind::Brew => {
            if seen.state.up() {
                brew(ctx, "stop", &seen.name)?;
            }
            brew(ctx, "start", &seen.name)
        }
        ServiceKind::Agent => launchd::load(ctx, reader.user()?, name),
    })
}

pub fn stop(reader: &Reader, kind: ServiceKind, name: &str) -> std::result::Result<(), String> {
    let ctx = reader.ctx;
    let seen = reader.read(kind, name)?;
    forget_steps(ctx, kind, &seen);
    match kind {
        ServiceKind::Brew => brew(ctx, "stop", &seen.name),
        ServiceKind::Agent => {
            let uid = reader.user()?;
            launchd::unload(ctx, uid, name)?;
            launchd::disable(ctx, uid, name)
        }
    }
}

pub fn recorded(reader: &Reader, kind: ServiceKind, name: &str) -> journal::Seen {
    let seen = reader.read(kind, name).ok()?;
    Some(seen.state.recorded())
}

fn give_back(
    reader: &Reader,
    (kind, name): (ServiceKind, &str),
    old: Option<&Value>,
) -> std::result::Result<(), String> {
    if let Some(why) = kind.problem(name) {
        return Err(format!("{name:?} {why}"));
    }
    match reader.read(kind, name) {
        Ok(seen) if !matches!(old, Some(Value::Boolean(_))) => {
            let out = !seen.state.up();
            in_steps(reader.ctx, (kind, &seen), old, || {
                back_to(reader, (kind, name), old, out)
            })
        }
        _ => back_to(reader, (kind, name), old, false),
    }
}

fn back_to(
    reader: &Reader,
    (kind, name): (ServiceKind, &str),
    old: Option<&Value>,
    out: bool,
) -> std::result::Result<(), String> {
    let ctx = reader.ctx;
    let uid = reader.user()?;
    let known = (kind == ServiceKind::Brew).then(|| reader.known(name));
    let name = known.flatten().map_or(name, |s| s.name.as_str());
    match (kind, old.and_then(Value::as_string), old) {
        (ServiceKind::Brew, Some(NOT_AT_LOGIN), _) => {
            brew(ctx, "stop", name).and_then(|()| brew(ctx, "run", name))
        }
        (ServiceKind::Brew, _, None) => brew(ctx, "stop", name),
        (ServiceKind::Agent, Some(NOT_AT_LOGIN), _) if out => {
            launchd::load(ctx, uid, name).and_then(|()| launchd::disable(ctx, uid, name))
        }
        (ServiceKind::Agent, Some(NOT_AT_LOGIN), _) => launchd::disable(ctx, uid, name),
        (ServiceKind::Agent, Some(OFF), _) => {
            launchd::unload(ctx, uid, name).and_then(|()| launchd::disable(ctx, uid, name))
        }
        (ServiceKind::Agent, _, None) => launchd::unload(ctx, uid, name),
        (_, None, Some(_)) => start(reader, kind, name),
        _ => Err("the record of the earlier state is damaged".into()),
    }
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut done = Done::default();
    let reader = Reader::new(ctx);
    for p in sel {
        let Some(id) = service_of(&p.entry) else {
            continue;
        };
        let working = ui::Spinner::start(&format!("{} {}", id.0.name(), id.1));
        let result = give_back(&reader, id, p.old.as_ref());
        working.stop();
        match result {
            Ok(()) => done.keys.push(p.entry.key()),
            Err(why) => done.notes.push(format!("{}: {why}", p.entry.label)),
        }
    }
    Ok(done)
}

pub fn after_write(ctx: &Ctx, rel: &str) -> Option<FollowUp> {
    let label = launchd::label_at(rel).filter(|_| ctx.is_managed(AreaKind::Services))?;
    let uid = crate::agent::uid(ctx).ok()?;
    launchd::loaded(ctx, &uid, label)??;
    if listed_name(&ctx.desired, ServiceKind::Agent, label).is_some() {
        return Some(FollowUp::ReloadAgent(label.to_string()));
    }
    Some(FollowUp::Note(format!(
        "agent {label} continues with its old property list until the next login; heimr services restart {} loads the new one",
        crate::output::shell_quote(label)
    )))
}

fn agent_at(id: &EntryId) -> Option<&str> {
    match id {
        EntryId::File(rel) => launchd::label_at(rel),
        _ => None,
    }
}

pub fn reloads_after_undo(ctx: &Ctx, id: &EntryId) -> bool {
    let (EntryId::File(rel), Some(label)) = (id, agent_at(id)) else {
        return false;
    };
    matches!(after_write(ctx, rel), Some(FollowUp::ReloadAgent(_)))
        || ctx.is_managed(AreaKind::Services) && was_loaded(ctx, label)
}

pub fn still_reloads(ctx: &Ctx, id: &EntryId) -> bool {
    let (Some(label), Ok(uid)) = (agent_at(id), crate::agent::uid(ctx)) else {
        return false;
    };
    matches!(launchd::loaded(ctx, &uid, label), Some(Some(_))) || was_loaded(ctx, label)
}

pub fn after_removal(ctx: &Ctx, rel: &str) -> Option<FollowUp> {
    let label = launchd::label_at(rel).filter(|_| ctx.is_managed(AreaKind::Services))?;
    let uid = crate::agent::uid(ctx).ok()?;
    launchd::loaded(ctx, &uid, label)??;
    let mut text =
        format!("agent {label} continues to run without its property list until the next logout");
    if repo_job(ctx, label).is_some_and(|job| job.is_ok()) {
        let name = crate::output::shell_quote(label);
        text.push_str(&format!("; heimr services stop {name} ends it"));
    }
    Some(FollowUp::Note(text))
}

pub fn reload(ctx: &Ctx, label: &str) -> std::result::Result<(), String> {
    if !ctx.sys.exists(&ctx.home.join(launchd::rel(label))) {
        return Ok(());
    }
    let reader = Reader::new(ctx);
    if !reader.session() {
        ui::note(&format!(
            "agent {label} receives its new property list at the next login, because {NO_SESSION}"
        ));
        return Ok(());
    }
    ui::progress(&format!("loading agent {label} again"));
    load_again(&reader, label).map_err(|why| {
        format!("agent {label} was not loaded again with its new property list: {why}")
    })
}

fn load_again(reader: &Reader, label: &str) -> std::result::Result<(), String> {
    let kind = ServiceKind::Agent;
    let ctx = reader.ctx;
    let seen = reader.read(kind, label)?;
    let was = before_steps(ctx, &EntryId::Service(kind, label.to_string()));
    let was = was.unwrap_or_else(|| seen.state.recorded());
    let until_logout = word(&was) == Some(NOT_AT_LOGIN);
    let to = was.filter(|_| until_logout).unwrap_or(Value::Boolean(true));
    in_steps(ctx, (kind, &seen), Some(&to), || {
        let uid = reader.user()?;
        launchd::load(ctx, uid, label)?;
        if until_logout {
            launchd::disable(ctx, uid, label)?;
        }
        Ok(())
    })
}

pub fn reload_notes<'e>(ctx: &Ctx, sel: impl Iterator<Item = &'e Entry>) -> Vec<String> {
    let ids: Vec<&EntryId> = sel.map(|e| &e.id).collect();
    let mut out = Vec::new();
    for id in &ids {
        let EntryId::File(rel) = id else {
            continue;
        };
        let Some(label) = launchd::label_at(rel) else {
            continue;
        };
        let reloads = matches!(after_write(ctx, rel), Some(FollowUp::ReloadAgent(_)));
        let service = EntryId::Service(ServiceKind::Agent, label.to_string());
        let here = ctx.sys.exists(&ctx.home.join(rel));
        if !reloads && !(here && ids.contains(&&service)) {
            continue;
        }
        let Some(job) = repo_job(ctx, label) else {
            continue;
        };
        out.push(match job {
            Ok(job) if !reloads => format!(
                "heimr apply writes the new property list of agent {label} before loading it, so it {}",
                program_words(ctx, &job)
            ),
            Ok(job) => format!(
                "heimr apply loads agent {label} again with the new property list; it {}",
                program_words(ctx, &job)
            ),
            Err(why) if !reloads => {
                format!("agent {label} is not loaded, because its new property list {why}")
            }
            Err(why) => format!(
                "agent {label} continues with its old property list, because the new one {why}"
            ),
        });
    }
    out.extend(ids.iter().filter_map(|id| first_load_note(ctx, id, &ids)));
    out
}

fn first_load_note(ctx: &Ctx, id: &EntryId, all: &[&EntryId]) -> Option<String> {
    let EntryId::Service(ServiceKind::Agent, label) = id else {
        return None;
    };
    let rel = launchd::rel(label);
    let here = ctx.sys.read(&ctx.home.join(&rel)).ok().flatten();
    if here.is_some() && all.contains(&&EntryId::File(rel)) {
        return None;
    }
    let job = match here {
        Some(bytes) => checked_job(&bytes, label),
        None => repo_job(ctx, label)?,
    };
    let words = program_words(ctx, &job.ok()?);
    Some(format!("heimr apply loads agent {label}, which {words}"))
}

pub fn is_kept_off(id: &EntryId, old: Option<&Value>, now: Option<&Value>) -> bool {
    let agent = matches!(id, EntryId::Service(ServiceKind::Agent, _));
    agent && old.is_none() && now.and_then(Value::as_string) == Some(OFF)
}

pub fn reload_of(id: &EntryId) -> Option<FollowUp> {
    Some(FollowUp::ReloadAgent(agent_at(id)?.to_string()))
}

pub fn starts_at_login(ctx: &Ctx, id: &EntryId, old: Option<&Value>) -> bool {
    match id {
        EntryId::Service(ServiceKind::Agent, label) => {
            old.is_none() && ctx.sys.exists(&ctx.home.join(launchd::rel(label)))
        }
        _ => false,
    }
}

pub fn keep_from_login(ctx: &Ctx, label: &str) -> std::result::Result<(), String> {
    if !ctx.sys.exists(&ctx.home.join(launchd::rel(label))) {
        return Ok(());
    }
    launchd::disable(ctx, Reader::new(ctx).user()?, label)
}

pub struct ServicesArea;

impl Area for ServicesArea {
    fn kind(&self) -> AreaKind {
        AreaKind::Services
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        Ok(all_entries(ctx, &Reader::new(ctx), false))
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        let mut out = all_entries(ctx, &Reader::new(ctx), true);
        out.retain(|e| e.repo.is_none());
        out
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        match (service_of(e), &e.mac) {
            (Some((ServiceKind::Brew, _)), None) => "start it now and at every login".into(),
            (Some((ServiceKind::Agent, _)), None) => "load it now and at every login".into(),
            (Some((ServiceKind::Brew, _)), Some(_)) => {
                "stop it, then start it now and at every login".into()
            }
            (Some((ServiceKind::Agent, _)), Some(_)) => {
                "unload it, then load it now and at every login".into()
            }
            (None, _) => "?".into(),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        let reader = Reader::new(ctx);
        for e in sel {
            let Some((kind, name)) = service_of(e) else {
                continue;
            };
            let working = ui::Spinner::start(&format!("starting {}", e.label));
            let started = start(&reader, kind, name);
            working.stop();
            match started {
                Ok(()) => done.keys.push(e.key()),
                Err(why) => done.notes.push(format!("{}: {why}", e.label)),
            }
        }
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let place = Place::of(service_of(e)?);
        Some(match (to, e.repo.is_some()) {
            (Some(to), _) => to.clone(),
            (None, true) => areas::place(ctx, doc, None, &|t| place.listed(t)),
            (None, false) => place.home(ctx, doc),
        })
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
            let Some(place) = service_of(e).map(Place::of) else {
                continue;
            };
            let Some(layer) = self.destination(ctx, doc, e, to) else {
                continue;
            };
            let listed = e.repo.is_some();
            match &e.mac {
                None if listed => lists::take_out(ctx, doc, (&place, &layer), e, &mut done)?,
                Some(Val::Present) if listed => {
                    lists::move_to(ctx, doc, (&place, &layer), e, &mut done)?;
                }
                Some(Val::Present) => {
                    let at = (&place, &layer, to.is_some());
                    lists::put_in(ctx, doc, at, e, &mut done)?;
                }
                _ => {
                    done.notes.push(format!(
                        "{}: {}, so {CONFIG_FILE} remains unchanged",
                        e.label,
                        state_words(&e.id, e.mac.as_ref())
                    ));
                    done.left_out.push(e.key());
                }
            }
        }
        Ok(done)
    }
}
