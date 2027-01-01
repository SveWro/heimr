use super::folders::{self, pointed_to, Kept};
use super::local::is_this_mac;
use super::{count, saved};
use crate::agent;
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::last_commit::{self, InGit};
use crate::names::{self, Group};
use crate::output::quoted_names;
use crate::plistutil::{self, shown_toml};
use crate::remote;
use crate::repo;
use crate::secrets::veil::Veil;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use crate::values;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::DocumentMut;

const LONGEST_VALUE: usize = 40;
const MOST_FILES: usize = 20;

type Leaf = (Vec<String>, toml::Value);

pub struct Remove<'a> {
    pub name: &'a str,
    pub yes: bool,
    pub trust_is_gone: bool,
}

fn leaves(value: &toml::Value, path: &mut Vec<String>, out: &mut Vec<Leaf>) {
    match value {
        toml::Value::Table(table) if values::data_text(table).is_none() => {
            for (key, below) in table {
                path.push(key.clone());
                leaves(below, path, out);
                path.pop();
            }
        }
        toml::Value::Array(list) if !list.is_empty() => {
            out.extend(list.iter().map(|v| (path.clone(), v.clone())));
        }
        other => out.push((path.clone(), other.clone())),
    }
}

fn section_leaves(doc: &DocumentMut, layer: &Layer) -> Option<Vec<Leaf>> {
    let whole = toml::Value::Table(doc.to_string().parse::<toml::Table>().ok()?);
    let found = match layer {
        Layer::Base | Layer::Shared => Some(&whole),
        Layer::Profile(name) => whole.get("profile").and_then(|t| t.get(name)),
        Layer::Machine(name) => whole.get("machine").and_then(|t| t.get(name)),
    };
    let mut out = Vec::new();
    leaves(found?, &mut Vec::new(), &mut out);
    Some(out)
}

fn leaves_of(doc: &DocumentMut, layer: &Layer) -> Vec<Leaf> {
    section_leaves(doc, layer).unwrap_or_default()
}

fn mark_of((path, value): &Leaf) -> String {
    format!("{path:?} {value}")
}

fn held_elsewhere(ctx: &Ctx, doc: &DocumentMut, own: &Layer) -> BTreeSet<String> {
    let mut layers = ctx.every_layer();
    layers.retain(|l| l != own);
    let base = ctx.config.base.as_ref().map(|b| &b.doc);
    let of_base = base.into_iter().flat_map(|d| leaves_of(d, &Layer::Base));
    layers
        .iter()
        .flat_map(|l| leaves_of(doc, l))
        .chain(of_base)
        .map(|leaf| mark_of(&leaf))
        .collect()
}

fn shown_value(veil: &Veil, value: &toml::Value) -> String {
    let name = value.get("name").and_then(toml::Value::as_str);
    let plain = plistutil::toml_to_plist(value);
    if let Some(hidden) = plain.map(|v| (veil.value(&v), v)).filter(|(h, v)| h != v) {
        return plistutil::short(&hidden.0);
    }
    let text = match (value.as_str(), name) {
        (Some(text), _) | (None, Some(text)) => text.to_string(),
        (None, None) => shown_toml(value),
    };
    ui::shorten(&agent::without_secrets(&text), LONGEST_VALUE, true)
}

fn only_there(ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> Vec<String> {
    let elsewhere = held_elsewhere(ctx, doc, layer);
    let veil = Veil::over(ctx);
    let mut found: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for leaf in leaves_of(doc, layer) {
        let key = leaf.0.first().map(String::as_str).unwrap_or_default();
        if !super::ABOUT_ITSELF.contains(&key) && !elsewhere.contains(&mark_of(&leaf)) {
            found
                .entry(leaf.0)
                .or_default()
                .push(shown_value(&veil, &leaf.1));
        }
    }
    found
        .iter()
        .map(|(path, values)| format!("{}: {}", veil.key(&path.join(" ")), values.join(", ")))
        .collect()
}

fn unused_files(ctx: &Ctx, layer: &Layer, after: &Config, places: &[Place]) -> Vec<String> {
    let Some(own) = ctx.config.raw_layer(layer) else {
        return Vec::new();
    };
    let layers = after.all_layers();
    let used: BTreeSet<String> = layers.iter().flat_map(|(_, l)| pointed_to(l)).collect();
    let mut left = pointed_to(own);
    let goes = |rel: &str| places.iter().any(|p| folders::is_within(rel, &p.rel));
    left.retain(|rel| {
        crate::ctx::safe_rel(rel)
            && !used.contains(rel)
            && !goes(rel)
            && ctx.sys.exists(&ctx.repo.join(rel))
    });
    left.sort();
    left.dedup();
    left
}

fn unused(ctx: &Ctx, layer: &Layer, after: &Config, found: &Found) -> Vec<String> {
    let mut gone: Vec<String> = found.places.iter().map(|p| p.rel.clone()).collect();
    gone.extend(found.kept.iter().map(|k| k.rel.clone()));
    let mut out = unused_files(ctx, layer, after, &found.places);
    let folders = folders::unread(ctx, after, &gone).into_iter();
    out.extend(folders.map(|(rel, files)| format!("{rel} with {}", count(files))));
    out.sort();
    out
}

struct Place {
    rel: String,
    files: Vec<String>,
    unique: Vec<String>,
}

#[derive(Default)]
struct Found {
    places: Vec<Place>,
    kept: Vec<Kept>,
}

fn places(ctx: &Ctx, layer: &Layer, after: &Config) -> Result<Found> {
    let mut others: Vec<String> = Vec::new();
    for other in ctx.every_layer().iter().filter(|l| *l != layer) {
        others.extend(folders::places(ctx, other));
    }
    let mut out = Found::default();
    for rel in folders::places(ctx, layer) {
        if let Some(kept) = folders::kept_for(after, layer, &rel) {
            out.kept
                .extend(ctx.sys.exists(&ctx.repo.join(&rel)).then_some(kept));
            continue;
        }
        let files = folders::contents(ctx, &rel)?;
        if files.is_empty() {
            continue;
        }
        let read = |at: &str, file: &str| {
            let path = ctx.repo.join(at).join(file);
            ctx.sys.read(&path).ok().flatten()
        };
        let alone = |file: &&String| {
            let own = read(&rel, file);
            own.is_none() || !others.iter().any(|at| read(at, file) == own)
        };
        let unique = files.iter().filter(alone).cloned().collect();
        out.places.push(Place { rel, files, unique });
    }
    Ok(out)
}

fn assigned(doc: &DocumentMut, layer: &Layer) -> BTreeSet<String> {
    let Layer::Profile(profile) = layer else {
        return BTreeSet::new();
    };
    let machines = doc.get("machine").and_then(|m| m.as_table_like());
    machines
        .into_iter()
        .flat_map(|t| t.iter())
        .filter(|(_, item)| {
            let list = item.get("profiles").and_then(|p| p.as_array());
            list.is_some_and(|l| l.iter().any(|p| p.as_str() == Some(profile)))
        })
        .map(|(name, _)| name.to_string())
        .collect()
}

#[derive(Default)]
struct Missing {
    open: bool,
    left_out: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Uncommitted {
    pub open: Vec<String>,
    pub ignored: Vec<String>,
    pub unknown: Vec<String>,
}

struct Listed(Option<String>);

impl Listed {
    fn of(ctx: &Ctx, folder: &str) -> Listed {
        let spec = format!(":(literal){folder}");
        let args = [
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored",
            "--",
            &spec,
        ];
        Listed(folders::git(ctx, &args).map(|o| o.stdout_str().to_string()))
    }

    fn mark(&self, prefix: &str, file: &str) -> Option<&str> {
        let path = last_commit::folded(&format!("{prefix}{file}"));
        let entries = self.0.as_deref()?.split('\0');
        entries
            .filter_map(|e| e.split_at_checked(3))
            .find(|(_, at)| {
                let at = last_commit::folded(at);
                at == path || (at.ends_with('/') && path.starts_with(&at))
            })
            .map(|(mark, _)| mark)
    }

    fn ignores(&self, prefix: &str, file: &str) -> bool {
        self.mark(prefix, file) == Some("!! ")
    }
}

fn section_is_open(ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> bool {
    let Some(now) = section_leaves(doc, layer) else {
        return false;
    };
    let spec = format!("HEAD:./{CONFIG_FILE}");
    let shown = folders::git(ctx, &["show", &spec]);
    let before = shown.and_then(|o| o.stdout_str().parse::<DocumentMut>().ok());
    let marks = |leaves: &[Leaf]| -> BTreeSet<String> { leaves.iter().map(mark_of).collect() };
    let users = assigned(doc, layer);
    let held = before.is_some_and(|before| {
        section_leaves(&before, layer).is_some_and(|then| marks(&then) == marks(&now))
            && assigned(&before, layer) == users
    });
    !held
}

pub(crate) fn uncommitted(ctx: &Ctx, folder: &str, files: &[String]) -> Uncommitted {
    let named: Vec<String> = files.iter().map(|f| format!("{folder}/{f}")).collect();
    let prefix = folders::below_the_top(ctx).unwrap_or_default();
    let mut kept = last_commit::keeps(ctx, &prefix, &named);
    kept.retain(|_, kept| *kept != InGit::Yes);
    let mut found = Uncommitted::default();
    if kept.is_empty() {
        return found;
    }
    let listed = Listed::of(ctx, folder);
    for (file, kept) in kept {
        match kept {
            InGit::Unknown => found.unknown.push(file),
            _ if listed.ignores(&prefix, &file) => found.ignored.push(file),
            _ => found.open.push(file),
        }
    }
    found
}

fn missing(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, places: &[Place]) -> Missing {
    let mut missing = Missing {
        open: section_is_open(ctx, doc, layer),
        left_out: Vec::new(),
    };
    for place in places {
        let found = uncommitted(ctx, &place.rel, &place.files);
        missing.open |= !found.open.is_empty() || !found.unknown.is_empty();
        missing.left_out.extend(found.ignored);
    }
    missing
}

pub(crate) fn few(files: &[String]) -> String {
    let shown = files[..files.len().min(MOST_FILES)].join(", ");
    match files.len().saturating_sub(MOST_FILES) {
        0 => shown,
        more => format!("{shown} and {} more", count(more)),
    }
}

pub(crate) struct Removal<'a> {
    ctx: &'a Ctx<'a>,
    group: Group,
    name: &'a str,
    doc: Option<DocumentMut>,
    pub after: Config,
    sections: Vec<String>,
    only_there: Vec<String>,
    places: Vec<Place>,
    kept: Vec<Kept>,
    unused: Vec<String>,
    sets_something: bool,
    missing: Option<Missing>,
}

pub(crate) fn plan<'a>(
    ctx: &'a Ctx<'a>,
    group: Group,
    name: &'a str,
    edit: impl FnOnce(&mut DocumentMut),
) -> Result<Removal<'a>> {
    let layer = group.layer(name);
    let there = group.has(&ctx.config, name);
    if !there {
        names::refuse_stray(&ctx.config, group, name, None)?;
    }
    let before = ctx.load_doc()?;
    let mut doc = before.clone();
    edit(&mut doc);
    tomlutil::remove_section(&mut doc, group.key(), name);
    let after = ctx.config.beside(&doc.to_string())?;
    let found = places(ctx, &layer, &after)?;
    if !there && found.places.is_empty() {
        return Err(names::unknown(&ctx.config, group, name));
    }
    crate::edit::loads_for_every_mac(ctx, &before, &doc)?;
    super::renames::refuse_to_hide(ctx, &doc)?;
    let sets_something =
        !leaves_of(&before, &layer).is_empty() || !assigned(&before, &layer).is_empty();
    let git = repo::is_git(ctx.sys, &ctx.repo);
    Ok(Removal {
        ctx,
        group,
        name,
        sections: super::sections(&before, &layer),
        only_there: only_there(ctx, &before, &layer),
        unused: unused(ctx, &layer, &after, &found),
        sets_something,
        missing: git.then(|| missing(ctx, &before, &layer, &found.places)),
        doc: there.then_some(doc),
        after,
        places: found.places,
        kept: found.kept,
    })
}

impl Removal<'_> {
    pub fn show(&self) {
        let header = self.group.header(self.name);
        let mut rows: Vec<(String, String)> = Vec::new();
        if self.doc.is_some() {
            let sets = match self.sections.as_slice() {
                [] => "it sets nothing".to_string(),
                sections => format!("with {}", sections.join(", ")),
            };
            rows.push((CONFIG_FILE.into(), format!("{header} is removed, {sets}")));
        }
        for value in &self.only_there {
            rows.push(("only there".into(), value.clone()));
        }
        for place in &self.places {
            let files = count(place.files.len());
            rows.push(("to the Trash".into(), format!("{} with {files}", place.rel)));
            if !place.unique.is_empty() {
                rows.push(("only there".into(), few(&place.unique)));
            }
        }
        for kept in &self.kept {
            rows.push((
                "files".into(),
                format!("{} remains, {}", kept.rel, kept.why),
            ));
        }
        if !self.unused.is_empty() {
            rows.push(("remains unused".into(), self.unused.join(", ")));
        }
        ui::facts(&rows);
        ui::blank();
        self.tell_history();
    }

    fn tell_history(&self) {
        let Some(missing) = &self.missing else {
            if self.doc.is_some() && self.sets_something {
                ui::warn(
                    "this folder is no Git repository, so the section cannot be restored with Git",
                );
            }
            return;
        };
        if !missing.left_out.is_empty() {
            ui::warn(&format!(
                "Git ignores {}, so `heimr commit` leaves that out and only the Trash has it afterwards",
                few(&missing.left_out)
            ));
        }
        if missing.open && (self.sets_something || !self.places.is_empty()) {
            ui::warn("the last commit does not hold all of it; `heimr commit` first keeps what is missing there");
        }
        if !missing.open && missing.left_out.is_empty() {
            ui::note("the last commit holds all of it, so Git can restore it");
        }
    }

    pub fn tell_addresses(&self) {
        tell_addresses(self.ctx, &self.after);
    }

    pub fn carry(&self) -> Result<i32> {
        let ctx = self.ctx;
        if let Some(doc) = &self.doc {
            ctx.save_doc(doc)?;
        }
        if self.places.is_empty() {
            return Ok(0);
        }
        let rels: Vec<String> = self.places.iter().map(|p| p.rel.clone()).collect();
        if let Err(e) = folders::to_trash(ctx, &rels) {
            let found = folders::places_in(&self.after, &self.group.layer(self.name));
            let next = if rels.iter().all(|rel| found.contains(rel)) {
                format!(
                    "`heimr {} remove {}` tries again",
                    self.group.key(),
                    quoted_names(&[self.name])
                )
            } else {
                "no files.dir names that place any more, so delete it by hand".into()
            };
            ui::warn(&format!(
                "{} could not be moved to the Trash and remains: {e:#}; {next}",
                rels.join(", ")
            ));
            return Ok(1);
        }
        Ok(0)
    }
}

pub(crate) fn tell_addresses(ctx: &Ctx, after: &Config) {
    for name in after.machine_names() {
        let (before, now) = (ctx.config.ssh_for(&name), after.ssh_for(&name));
        if before == now || !ctx.config.root.machine.contains_key(&name) {
            continue;
        }
        let was = before.as_ref().map_or("had no SSH address".into(), |b| {
            format!("was reached at {b}")
        });
        let is = now.map_or("has none any more".into(), |a| format!("is reached at {a}"));
        if !super::warned_about_address(after, &name, before.as_deref()) {
            ui::note(&format!("{name} {was} and now {is}"));
        }
    }
}

fn refusal(ctx: &Ctx, remove: &Remove) -> Result<Option<ui::Failure>> {
    let name = remove.name;
    let quoted = quoted_names(&[name]);
    let refuse = |what: String, why: String, command: String| {
        Ok(Some(ui::Failure {
            what,
            why: vec![why, "nothing was changed".into()],
            commands: vec![command],
        }))
    };
    if !remove.trust_is_gone && remote::trusts(ctx, name)? {
        return refuse(
            format!("This Mac still controls {name}"),
            format!("it trusts the key {name} signs its reports with; heimr fleet remove ends that first and then removes the section"),
            format!("heimr fleet remove {quoted}"),
        );
    }
    let machines = &ctx.config.root.machine;
    if machines.len() == 1 && machines.contains_key(name) {
        return refuse(
            format!("{name} is the last Mac in {CONFIG_FILE}"),
            "without any [machine] section, the shared part would apply to every Mac that has this repository; add another Mac first".into(),
            "heimr machine add <name>".into(),
        );
    }
    if agent::named(ctx, &agent::plist_path(ctx), name) {
        return refuse(
            format!("The agent on this Mac runs as {name}"),
            "without the section it would stop with an error at every run".into(),
            "heimr agent uninstall".into(),
        );
    }
    if remote::load_grant(ctx)?.is_some() && is_this_mac(ctx, (name, name))? {
        return refuse(
            format!("Other Macs may still send requests to {name}"),
            "without the section this Mac could answer none of them".into(),
            "heimr remote off".into(),
        );
    }
    Ok(None)
}

pub(crate) enum Section<'a> {
    Nothing,
    Refused(ui::Failure),
    Goes(Box<Removal<'a>>),
}

pub(crate) fn section<'a>(ctx: &'a Ctx<'a>, name: &'a str) -> Result<Section<'a>> {
    let there = Group::Machine.has(&ctx.config, name);
    if !there {
        let layer = Group::Machine.layer(name);
        if places(ctx, &layer, &ctx.config)?.places.is_empty() {
            return Ok(Section::Nothing);
        }
    }
    let remove = Remove {
        name,
        yes: true,
        trust_is_gone: true,
    };
    if let Some(failure) = refusal(ctx, &remove)? {
        return Ok(Section::Refused(failure));
    }
    let plan = plan(ctx, Group::Machine, name, |_| {})?;
    Ok(Section::Goes(Box::new(plan)))
}

pub fn remove(ctx: &Ctx, remove: &Remove) -> Result<i32> {
    let name = remove.name;
    let plan = plan(ctx, Group::Machine, name, |_| {})?;
    if let Some(failure) = refusal(ctx, remove)? {
        ui::failure(&failure);
        return Ok(1);
    }
    if super::held::refuse_while_held(ctx, [name])? {
        return Ok(1);
    }
    plan.show();
    if name == ctx.machine {
        ui::note("this is the current Mac; its settings remain unchanged, and heimr changes nothing here until it has a section again");
    } else {
        ui::note(&format!(
            "{name} keeps its settings; an agent there is ended with heimr agent uninstall on {name}"
        ));
    }
    remote::leaving::tell_open_key(ctx, name);
    let command = format!("heimr machine remove {}", quoted_names(&[name]));
    if !remove.yes && !super::agreed(ctx, &format!("Remove {name}?"), &command)? {
        return Ok(2);
    }
    let code = plan.carry().context("the removal stopped halfway")?;
    saved(ctx, "publishes the removal");
    let mark = if code == 0 { Mark::Ok } else { Mark::Warn };
    ui::done(mark, &format!("{name} is no longer in {CONFIG_FILE}."));
    Ok(code)
}
