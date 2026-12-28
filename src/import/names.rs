use super::brewfile::{Call, Literal, CASK_ARGS, NOT_MANAGED};
use crate::agent::without_login;
use crate::areas::packages::{safe_text, safe_token, same_folder, PackageKind};
use crate::areas::services::ServiceKind;
use crate::commands::{names_heimr, tool_version};
use crate::config::{default_tap, plain_name};
use crate::ctx::Ctx;
use crate::output::shell_quote;
use crate::search::{self, Index, Kind};
use crate::secrets;
use crate::taps::{self, tap_key, TapPkg};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};
use toml_edit::{InlineTable, Value};

const RETIRED_TAPS: [&str; 30] = [
    "aliases",
    "apache",
    "binary",
    "bundle",
    "cask-drivers",
    "cask-eid",
    "cask-fonts",
    "cask-versions",
    "command-not-found",
    "completions",
    "devel-only",
    "dupes",
    "emacs",
    "formula-analytics",
    "fuse",
    "games",
    "gui",
    "head-only",
    "linux-fonts",
    "livecheck",
    "nginx",
    "php",
    "portable-ruby",
    "python",
    "science",
    "services",
    "test-bot",
    "tex",
    "versions",
    "x11",
];

#[derive(Debug, Clone)]
pub struct Found {
    pub line: usize,
    pub kind: PackageKind,
    pub name: String,
    pub value: Value,
    pub detail: String,
    pub folder: Option<String>,
    pub url: Option<String>,
    pub service: bool,
}

pub fn secret_in(ctx: &Ctx, texts: &[&str]) -> Option<String> {
    secrets::texts_left_here(ctx, texts).map(|why| format!("it {why}"))
}

impl Found {
    pub fn secret(&self, ctx: &Ctx) -> Option<String> {
        let more = [&self.url, &self.folder].into_iter().flatten();
        let texts: Vec<&str> = [&self.name]
            .into_iter()
            .chain(more)
            .map(String::as_str)
            .collect();
        secret_in(ctx, &texts)
    }

    pub fn plain(line: usize, kind: PackageKind, name: &str) -> Found {
        Found {
            line,
            kind,
            name: name.to_string(),
            value: Value::from(name),
            detail: String::new(),
            folder: None,
            url: None,
            service: false,
        }
    }

    pub fn key_name(&self) -> String {
        match self.kind {
            PackageKind::Mas => super::store_id(&self.value).to_string(),
            _ => self.name.clone(),
        }
    }
}

#[derive(Default)]
pub struct Said {
    pub options: BTreeMap<String, Vec<usize>>,
    pub notes: Vec<(usize, String)>,
}

impl Said {
    pub fn note(&mut self, line: usize, text: String) {
        self.notes.push((line, text));
    }

    pub fn without(&mut self, left: &HashSet<usize>) {
        self.notes.retain(|(line, _)| !left.contains(line));
        for lines in self.options.values_mut() {
            lines.retain(|line| !left.contains(line));
        }
        self.options.retain(|_, lines| !lines.is_empty());
    }

    fn dropped(&mut self, line: usize, option: &str) {
        let lines = self.options.entry(option.to_string()).or_default();
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
}

pub struct Names<'a> {
    ctx: &'a Ctx<'a>,
    pub index: Option<Index>,
    around: OnceCell<Vec<TapPkg>>,
    taps: HashSet<String>,
    lost: BTreeMap<String, usize>,
    folder: Option<String>,
    pub said: Said,
}

fn retired(tap: &str) -> bool {
    tap.strip_prefix("homebrew/")
        .is_some_and(|name| RETIRED_TAPS.contains(&name))
}

fn official(tap: &str) -> bool {
    default_tap(tap) || retired(tap)
}

fn one_name(call: &Call) -> Result<&str, String> {
    match call.given.as_slice() {
        [Literal::Text(name)] if !name.trim().is_empty() => Ok(name.trim()),
        _ => Err("it does not name one package in quotes".into()),
    }
}

fn homebrew_name(name: &str) -> Result<String, String> {
    let name = plain_name(&name.to_lowercase());
    let parts: Vec<&str> = name.split('/').collect();
    let sound = parts
        .iter()
        .all(|p| !p.is_empty() && *p != "." && *p != "..");
    if !safe_token(&name) || name.starts_with('-') || !sound || ![1, 3].contains(&parts.len()) {
        return Err("it is not a name Homebrew uses, such as wget or user/tap/name".into());
    }
    Ok(match parts.as_slice() {
        [user, tap, short] => {
            let tap = tap_key(&format!("{user}/{tap}"));
            match official(&tap) {
                true => (*short).to_string(),
                false => format!("{tap}/{short}"),
            }
        }
        _ => name,
    })
}

fn every(text: &str, more: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
}

fn sound_tool(kind: PackageKind, name: &str) -> bool {
    let first = |text: &str| text.starts_with(|c: char| c.is_ascii_alphanumeric());
    match kind {
        PackageKind::Vscode => first(name) && every(name, "._-") && name.contains('.'),
        PackageKind::Go => {
            first(name) && every(name, "._~/+-") && name.contains('/') && !name.contains("..")
        }
        PackageKind::Npm => match name.strip_prefix('@') {
            Some(scoped) => scoped.split_once('/').is_some_and(|(scope, name)| {
                every(scope, "._~-") && first(name) && every(name, "._~-")
            }),
            None => first(name) && every(name, "._~-"),
        },
        PackageKind::Uv => {
            let (bare, extras) = name.split_once('[').unwrap_or((name, "a]"));
            let inside = extras.strip_suffix(']').unwrap_or_default();
            first(bare) && every(bare, "._-") && every(inside, "._,-")
        }
        _ => first(name) && every(name, "_-"),
    }
}

fn on(call: &Call, option: &str) -> bool {
    call.option(option).is_some_and(Literal::is_on)
}

impl<'a> Names<'a> {
    pub fn new(ctx: &'a Ctx<'a>, calls: &[Call], lost: BTreeMap<String, usize>) -> Self {
        let index = search::load_index(ctx.sys).ok().flatten();
        let listed = ctx.config.all_packages();
        let listed = listed.iter().flat_map(|(_, p)| &p.taps);
        let listed = listed.map(|t| tap_key(crate::config::tap_name(t)));
        let own = ctx.tap.iter().map(|(tap, _)| tap_key(tap));
        let named = calls.iter().filter(|c| c.word == "tap");
        let named = named.filter_map(|c| c.given.first()?.text()).map(tap_key);
        Names {
            ctx,
            index,
            around: OnceCell::new(),
            taps: listed.chain(own).chain(named).collect(),
            lost,
            folder: None,
            said: Said::default(),
        }
    }

    pub fn find(&mut self, call: &Call) -> Result<Option<Found>, String> {
        if call.word == CASK_ARGS {
            self.default_folder(call);
            return Ok(None);
        }
        if NOT_MANAGED.contains(&call.word.as_str()) {
            return Err(format!("heimr does not manage {} entries", call.word));
        }
        let found = self.entry(call);
        let name = call.given.first().and_then(Literal::text);
        if let ("tap", Err(_), Some(name)) = (call.word.as_str(), &found, name) {
            self.lost.insert(tap_key(name.trim()), call.line);
        }
        let found = found?;
        if let Some(why) = found.secret(self.ctx) {
            if found.kind == PackageKind::Tap && !taps::listed_here(self.ctx, &found.name) {
                self.lost.insert(found.name, call.line);
            }
            return Err(why);
        }
        self.options(call);
        Ok(Some(found))
    }

    fn entry(&mut self, call: &Call) -> Result<Found, String> {
        let typed = call.given.first().and_then(Literal::text);
        if let Some(why) = typed.and_then(|name| secret_in(self.ctx, &[name])) {
            return Err(why);
        }
        match call.word.as_str() {
            "tap" => self.tap(call),
            "brew" => self.formula(call),
            "cask" => self.cask(call),
            "mas" => store_app(call),
            word => match PackageKind::parse(word) {
                Some(kind) => self.tool(call, kind),
                None => Err("it is not a line heimr knows".into()),
            },
        }
    }

    fn options(&mut self, call: &Call) {
        let kept: &[&str] = match call.word.as_str() {
            "tap" => &["trusted"],
            "brew" => &["trusted", "restart_service", "start_service"],
            "cask" => &["trusted", "args"],
            "mas" => &["id"],
            _ => &["trusted"],
        };
        let off_says_nothing = ["pin", "greedy"];
        for (name, value) in &call.options {
            let empty = matches!(value, Literal::List(l) if l.is_empty());
            let silent = empty || (!value.is_on() && off_says_nothing.contains(&name.as_str()));
            if !kept.contains(&name.as_str()) && !silent {
                self.said.dropped(call.line, name);
            }
        }
    }

    fn default_folder(&mut self, call: &Call) {
        for (name, value) in &call.options {
            match (name.as_str(), value.text()) {
                ("appdir", Some(dir)) => {
                    self.folder = self.sound_folder(call.line, dir).or(self.folder.take());
                }
                _ => self.said.dropped(call.line, name),
            }
        }
    }

    fn sound_folder(&mut self, line: usize, dir: &str) -> Option<String> {
        let whole = dir.starts_with('/') || dir == "~" || dir.starts_with("~/");
        if !whole || !safe_text(dir) || dir.split('/').any(|p| p == "..") {
            self.said.dropped(line, "appdir");
            return None;
        }
        let home = self.ctx.home.to_string_lossy();
        let short = match dir.strip_prefix(home.as_ref()) {
            Some("") => "~".to_string(),
            Some(rest) if rest.starts_with('/') => format!("~{rest}"),
            _ => dir.to_string(),
        };
        Some(short)
    }

    fn tap(&mut self, call: &Call) -> Result<Found, String> {
        let (name, url) = match call.given.as_slice() {
            [Literal::Text(name)] | [Literal::Text(name), Literal::No] => (name, None),
            [Literal::Text(name), Literal::Text(url)] => (name, Some(url.trim())),
            _ => return Err("it does not name one tap in quotes".into()),
        };
        let name = tap_key(name.trim());
        let sound = name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..");
        if !safe_token(&name) || name.starts_with('-') || name.split('/').count() != 2 || !sound {
            return Err("it is not the name of a tap, such as user/tap".into());
        }
        if default_tap(&name) {
            return Err("it is part of Homebrew itself".into());
        }
        if retired(&name) {
            return Err("Homebrew has retired this tap; what it held is in Homebrew itself".into());
        }
        let mut found = Found::plain(call.line, PackageKind::Tap, &name);
        let Some(url) = url else {
            return Ok(found);
        };
        if !safe_text(url) || url.starts_with('-') || url.contains(char::is_whitespace) {
            return Err("its address is not one Git can clone from".into());
        }
        let bare = without_login(url);
        if bare != url {
            self.said.note(
                call.line,
                format!(
                    "line {}: heimr stores the address of {name} without the login in it",
                    call.line
                ),
            );
        }
        if taps::same_address(&name, Some(&bare), None) && !taps::over_ssh(&bare) {
            return Ok(found);
        }
        let mut table = InlineTable::new();
        table.insert("name", Value::from(name.as_str()));
        table.insert("url", Value::from(bare.as_str()));
        found.value = Value::InlineTable(table);
        found.detail = format!("from {bare}");
        found.url = Some(bare);
        Ok(found)
    }

    fn formula(&mut self, call: &Call) -> Result<Found, String> {
        let name = self.resolved(call, Kind::Formula)?;
        let mut found = Found::plain(call.line, PackageKind::Formula, &name);
        found.service = on(call, "restart_service") || on(call, "start_service");
        Ok(found)
    }

    fn cask(&mut self, call: &Call) -> Result<Found, String> {
        let name = self.resolved(call, Kind::Cask)?;
        let mut found = Found::plain(call.line, PackageKind::Cask, &name);
        found.folder = self.folder.clone();
        let args = match call.option("args") {
            Some(Literal::Table(args)) => args.as_slice(),
            Some(_) => {
                self.said.dropped(call.line, "args");
                &[]
            }
            None => &[],
        };
        for (arg, value) in args {
            match (arg.as_str(), value.text()) {
                ("appdir", Some(dir)) => {
                    found.folder = self.sound_folder(call.line, dir).or(found.folder);
                }
                _ => self.said.dropped(call.line, arg),
            }
        }
        let usual = |dir: &&String| same_folder(&self.ctx.home, Some(dir), None);
        if let Some(dir) = found.folder.as_ref().filter(|d| !usual(d)) {
            let mut table = InlineTable::new();
            table.insert("name", Value::from(name.as_str()));
            table.insert("appdir", Value::from(dir.as_str()));
            found.value = Value::InlineTable(table);
            found.detail = format!("into {dir}");
        }
        Ok(found)
    }

    fn resolved(&mut self, call: &Call, kind: Kind) -> Result<String, String> {
        let name = homebrew_name(one_name(call)?)?;
        if let Some((tap, _)) = name.rsplit_once('/') {
            return match self.lost.get(tap) {
                Some(line) => Err(format!(
                    "the line of its tap {tap} is left out as well (line {line}), and without it the address of the tap is unknown"
                )),
                None => Ok(name),
            };
        }
        let Some(index) = &self.index else {
            return Ok(name);
        };
        let (alias, renamed) = match kind {
            Kind::Formula => (
                index.formula_aliases.get(&name),
                index.formula_renames.get(&name),
            ),
            Kind::Cask => (None, index.cask_renames.get(&name)),
        };
        let now = match index.has(kind, &name) {
            true => name.clone(),
            false => match alias.or(renamed) {
                Some(now) => now.clone(),
                None => return self.tap_name(&name, kind),
            },
        };
        if let Some(pkg) = index.get(kind, &now) {
            if pkg.disabled {
                return Err(format!(
                    "Homebrew has disabled {now} and no longer installs it"
                ));
            }
            if pkg.deprecated {
                self.said.note(
                    call.line,
                    format!("line {}: {now} is deprecated in Homebrew", call.line),
                );
            }
        }
        if now != name {
            self.said.note(
                call.line,
                format!(
                    "line {}: {name} is called {now} today, and that is what heimr lists",
                    call.line
                ),
            );
        }
        Ok(now)
    }

    fn tap_name(&self, name: &str, kind: Kind) -> Result<String, String> {
        let around = self.around.get_or_init(|| taps::tap_packages(self.ctx));
        let mut full: Vec<(String, String)> = around
            .iter()
            .filter(|t| t.pkg.kind == kind && t.pkg.name.eq_ignore_ascii_case(name))
            .map(|t| (tap_key(&t.tap), t.full_name().to_lowercase()))
            .collect();
        full.sort();
        full.dedup();
        let known: Vec<&(String, String)> = full
            .iter()
            .filter(|(tap, _)| self.taps.contains(tap))
            .collect();
        match (known.as_slice(), full.as_slice()) {
            ([(_, name)], _) => Ok(name.clone()),
            ([], [(tap, full), ..]) => Err(format!(
                "Homebrew has no {} of that name; the tap {tap} on this Mac has one, and `heimr add {} --type {}` lists it",
                kind.package(),
                shell_quote(full),
                kind.package()
            )),
            ([], []) => Err(format!(
                "Homebrew has no {} of that name; one from a tap is written as user/tap/name",
                kind.package()
            )),
            _ => Err("more than one tap has a package of that name; write it as user/tap/name".into()),
        }
    }

    fn tool(&mut self, call: &Call, kind: PackageKind) -> Result<Found, String> {
        let typed = one_name(call)?;
        if call.option("source").is_some() {
            return Err("it comes from another source than usual, and heimr would install the package of that name from the usual one".into());
        }
        let name = tool_version(kind, typed).unwrap_or(typed);
        if !sound_tool(kind, name) {
            return Err(format!("it is not a name heimr can hand to {kind}"));
        }
        if kind == PackageKind::Cargo && names_heimr(name) {
            return Err("it names heimr itself, which heimr upgrade keeps up to date".into());
        }
        if name != typed && !typed.ends_with("@latest") {
            self.said.note(
                call.line,
                format!(
                    "line {}: heimr lists {name} without the version {}",
                    call.line,
                    &typed[name.len() + 1..]
                ),
            );
        }
        Ok(Found::plain(call.line, kind, name))
    }

    pub fn has_no_service(&self, formula: &str) -> bool {
        let Some(index) = &self.index else {
            return false;
        };
        let tells = index.pkgs.iter().any(|p| p.service);
        let known = index.get(Kind::Formula, formula);
        ServiceKind::Brew.problem(formula).is_some() || (tells && known.is_some_and(|p| !p.service))
    }
}

fn store_app(call: &Call) -> Result<Found, String> {
    let name = one_name(call)?;
    let id = match call.option("id") {
        Some(Literal::Number(id)) => i64::try_from(*id).ok(),
        Some(Literal::Text(id)) => id.parse().ok(),
        _ => None,
    };
    let Some(id) = id.filter(|id| *id > 0) else {
        return Err("it has no App Store number as id:".into());
    };
    if !safe_text(name) {
        return Err("its name holds control characters".into());
    }
    if name.starts_with('-') {
        return Err("its name starts with -, which marks an exclusion in heimr.toml".into());
    }
    let mut found = Found::plain(call.line, PackageKind::Mas, name);
    let mut table = InlineTable::new();
    table.insert("name", Value::from(name));
    table.insert("id", Value::from(id));
    found.value = Value::InlineTable(table);
    found.detail = format!("App Store {id}");
    Ok(found)
}
