use super::brewfile::{Brewfile, Call, Left};
use super::names::{self, Found, Names, Said};
use crate::areas::packages::{self, PackageKind};
use crate::areas::services::ServiceKind;
use crate::config::{same_listed, Desired};
use crate::ctx::Ctx;
use crate::output::shell_quote;
use crate::prune::short;
use crate::search::desired_has;
use crate::service_lists::Place;
use crate::taps::{self, tap_key};
use crate::tomlutil::{self, Layer};
use anyhow::Result;
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, Item};

pub struct Plan {
    pub layer: Layer,
    pub fresh: Vec<Found>,
    pub starts: Vec<(usize, String)>,
    pub there: Vec<String>,
    pub left: Vec<Left>,
    pub said: Said,
}

pub fn gets(desired: &Desired, found: &Found) -> bool {
    desired_has(desired, found.kind, &found.key_name())
}

fn along(ctx: &Ctx, layer: &Layer) -> Vec<Layer> {
    match layer {
        Layer::Machine(m) => ctx.config.chain_for(m),
        Layer::Profile(p) if ctx.config.root.profile.contains_key(p) => {
            ctx.config.over_base(vec![Layer::Shared, layer.clone()])
        }
        _ => ctx.config.over_base(vec![Layer::Shared]),
    }
}

struct Planner<'a> {
    ctx: &'a Ctx<'a>,
    doc: DocumentMut,
    chain: Vec<Layer>,
    desired: Desired,
    lines: BTreeMap<usize, String>,
    plan: Plan,
}

impl Plan {
    pub fn count(&self) -> usize {
        self.fresh.len() + self.starts.len()
    }

    pub fn new_taps(&self) -> impl Iterator<Item = &Found> {
        self.fresh.iter().filter(|f| f.kind == PackageKind::Tap)
    }

    pub fn of(ctx: &Ctx, layer: Layer, file: &Brewfile) -> Result<Plan> {
        let chain = along(ctx, &layer);
        let machine = match &layer {
            Layer::Machine(m) => m.clone(),
            _ => ctx.machine.clone(),
        };
        let mut names = Names::new(ctx, &file.calls, lost_taps(ctx, file));
        let mut planner = Planner {
            ctx,
            doc: ctx.load_doc()?,
            desired: ctx.config.desired_along(&machine, &chain)?,
            chain,
            lines: file
                .calls
                .iter()
                .map(|c| (c.line, c.text.clone()))
                .collect(),
            plan: Plan {
                layer,
                fresh: Vec::new(),
                starts: Vec::new(),
                there: Vec::new(),
                left: file.left.clone(),
                said: Said::default(),
            },
        };
        let (taps, others): (Vec<&Call>, Vec<&Call>) =
            file.calls.iter().partition(|c| c.word == "tap");
        let mut found = Vec::new();
        for call in taps.into_iter().chain(others) {
            match names.find(call) {
                Ok(one) => found.extend(one),
                Err(why) => planner.leave(call.line, why),
            }
        }
        let brew = |f: &Found| matches!(f.kind, PackageKind::Formula | PackageKind::Cask);
        if names.index.is_none() && found.iter().any(brew) {
            planner.note(0, "there is no Homebrew index on this Mac, so heimr took the names as they are; `brew update` fetches the index".into());
        }
        for one in found {
            planner.take(one, &names);
        }
        planner.needed_taps();
        let mut plan = planner.plan;
        for left in &mut plan.left {
            left.text = shown(ctx, &left.text);
        }
        let notes = std::mem::take(&mut plan.said.notes);
        plan.said = std::mem::take(&mut names.said);
        plan.said.notes.extend(notes);
        plan.said
            .without(&plan.left.iter().map(|l| l.line).collect());
        plan.left.sort_by_key(|l| l.line);
        Ok(plan)
    }
}

fn shown(ctx: &Ctx, text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or_default();
    let fine = |text: &&str| names::secret_in(ctx, &[text]).is_none();
    let shown = [text, word].into_iter().find(fine);
    shown.unwrap_or("text heimr does not show").to_string()
}

fn lost_taps(ctx: &Ctx, file: &Brewfile) -> BTreeMap<String, usize> {
    let read = |tap: &str| {
        let mut calls = file.calls.iter().filter(|c| c.word == "tap");
        calls.any(|c| {
            c.given
                .first()
                .and_then(|g| g.text())
                .map(tap_key)
                .as_deref()
                == Some(tap)
        })
    };
    file.left
        .iter()
        .flat_map(|l| l.taps.iter().map(|tap| (tap_key(tap), l.line)))
        .filter(|(tap, _)| !read(tap) && !taps::known_here(ctx, tap))
        .collect()
}

impl Planner<'_> {
    fn leave(&mut self, line: usize, why: String) {
        let text = self.lines.get(&line).cloned().unwrap_or_default();
        self.plan.left.push(Left {
            line,
            text,
            why,
            taps: Vec::new(),
        });
    }

    fn note(&mut self, line: usize, text: String) {
        self.plan.said.note(line, text);
    }

    fn to(&self) -> String {
        shell_quote(&self.plan.layer.label())
    }

    fn excluded(&self, found: &Found) -> bool {
        self.ctx
            .table(&self.doc, &self.plan.layer)
            .and_then(|t| tomlutil::nested_ref(t, &["packages"]))
            .and_then(|p| p.get(found.kind.list_key()))
            .and_then(Item::as_array)
            .is_some_and(|a| {
                let key = found.key_name();
                a.iter()
                    .any(|v| packages::exclusion_matches(found.kind, v, &key, &found.name))
            })
    }

    fn earlier(&self, found: &Found) -> Option<usize> {
        let key = found.key_name();
        let same = |f: &&Found| f.kind == found.kind && same_listed(f.kind, &f.key_name(), &key);
        self.plan.fresh.iter().find(same).map(|f| f.line)
    }

    fn take(&mut self, found: Found, names: &Names) {
        let service = found.service.then(|| short(&found.name).to_string());
        let line = found.line;
        if let Some(first) = self.earlier(&found) {
            let new = service.is_some_and(|name| self.start(line, name, names));
            return match new {
                true => self.note(
                    line,
                    format!(
                        "line {line}: line {first} names {} already, so only its service is new",
                        found.name
                    ),
                ),
                false => self.leave(line, format!("line {first} names it already")),
            };
        }
        if self.excluded(&found) {
            let kind = match found.kind {
                PackageKind::Mas => format!("--mas {}", found.key_name()),
                kind => format!("--type {kind}"),
            };
            let label = self.plan.layer.label();
            let why = format!(
                "{label} leaves it out intentionally; `heimr add {} {kind} --to {}` restores it",
                shell_quote(&found.name),
                self.to()
            );
            return self.leave(line, why);
        } else if gets(&self.desired, &found) {
            self.differs(&found);
            if !self.plan.there.contains(&found.name) {
                self.plan.there.push(found.name.clone());
            }
        } else {
            self.plan.fresh.push(found);
        }
        if let Some(name) = service {
            self.start(line, name, names);
        }
    }

    fn differs(&mut self, found: &Found) {
        let casks = &self.desired.casks;
        let cask = casks
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&found.name));
        let cask = cask.filter(|_| found.kind == PackageKind::Cask);
        if let (Some(cask), Some(dir)) = (cask, &found.folder) {
            if !packages::same_folder(&self.ctx.home, cask.appdir.as_deref(), Some(dir)) {
                let now = cask.appdir.as_deref().unwrap_or("/Applications");
                let text = format!(
                    "line {}: the repo installs {} into {now}, and that remains; `heimr add {} --appdir {} --to {}` changes it",
                    found.line,
                    found.name,
                    shell_quote(&found.name),
                    shell_quote(dir),
                    self.to()
                );
                self.note(found.line, text);
            }
        }
        let taps = &self.desired.taps;
        let tap = taps.iter().find(|t| tap_key(&t.name) == found.name);
        let Some(tap) = tap.filter(|_| found.kind == PackageKind::Tap) else {
            return;
        };
        let now = tap.url.clone();
        let ssh = |url: Option<&str>| url.is_some_and(taps::over_ssh);
        if !taps::same_address(&found.name, now.as_deref(), found.url.as_deref())
            || ssh(now.as_deref()) != ssh(found.url.as_deref())
        {
            let shown =
                |url: Option<&str>| url.unwrap_or("its usual address on GitHub").to_string();
            let text = format!(
                "line {}: the repo takes the tap {} from {}, and that remains; the file has {}",
                found.line,
                found.name,
                shown(now.as_deref()),
                shown(found.url.as_deref())
            );
            self.note(found.line, crate::agent::without_secrets(&text));
        }
    }

    fn start(&mut self, line: usize, name: String, names: &Names) -> bool {
        if self.plan.starts.iter().any(|(_, n)| *n == name) {
            return false;
        }
        if names.has_no_service(&name) {
            self.note(
                line,
                format!("line {line}: the formula {name} has no service, so heimr lists none"),
            );
            return false;
        }
        let place = Place::of((ServiceKind::Brew, &name));
        let table = self.ctx.table(&self.doc, &self.plan.layer);
        if table.is_some_and(|t| place.excluded(t)) {
            self.note(line, format!(
                "line {line}: {} leaves the service {name} out intentionally; `heimr services add {} --to {}` restores it",
                self.plan.layer.label(),
                shell_quote(&name),
                self.to()
            ));
            return false;
        }
        let new = !place.applies(self.ctx, &self.doc, &self.chain);
        if new {
            self.plan.starts.push((line, name));
        }
        new
    }

    fn needed_taps(&mut self) {
        let own = self.ctx.tap.as_ref().map(|(tap, _)| tap_key(tap));
        let mut needed: Vec<Found> = Vec::new();
        let mut kept: BTreeMap<String, String> = BTreeMap::new();
        for found in &self.plan.fresh {
            let brew = matches!(found.kind, PackageKind::Formula | PackageKind::Cask);
            let Some((tap, _)) = found.name.rsplit_once('/').filter(|_| brew) else {
                continue;
            };
            let mut one = Found::plain(found.line, PackageKind::Tap, tap);
            let known = own.as_deref() == Some(tap)
                || kept.contains_key(tap)
                || needed.iter().any(|t| t.name == tap)
                || self.earlier(&one).is_some()
                || gets(&self.desired, &one)
                || self.excluded(&one);
            if known {
                continue;
            }
            match taps::listed_value(self.ctx, tap) {
                Ok(value) => one.value = value,
                Err(why) => {
                    kept.insert(tap.to_string(), why);
                    continue;
                }
            }
            let table = one.value.as_inline_table();
            let url = table.and_then(|t| t.get("url")).and_then(|u| u.as_str());
            one.url = url.map(str::to_string);
            one.detail = match &one.url {
                Some(url) => format!("from {url}, needed by {}", found.name),
                None => format!("needed by {}", found.name),
            };
            needed.push(one);
        }
        self.plan.fresh.extend(needed);
        self.leave_packages_of(&kept);
    }

    fn leave_packages_of(&mut self, kept: &BTreeMap<String, String>) {
        for found in std::mem::take(&mut self.plan.fresh) {
            let brew = matches!(found.kind, PackageKind::Formula | PackageKind::Cask);
            let tap = found.name.rsplit_once('/').filter(|_| brew);
            match tap.and_then(|(tap, _)| kept.get(tap)) {
                Some(why) => {
                    self.plan.starts.retain(|(line, _)| *line != found.line);
                    self.leave(found.line, why.clone());
                }
                None => self.plan.fresh.push(found),
            }
        }
    }
}
