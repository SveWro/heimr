use super::folders;
use super::open::{is_known, open_among, unclear};
use super::settled;
use super::who::{self, walk};
use crate::areas::files::sha256;
use crate::copies;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::names::{self, Group};
use crate::state::{Named, State};
use crate::system::System;
use crate::ui;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use toml_edit::DocumentMut;

pub(crate) const DIR: &str = ".heimr/renames";
const MOST_BYTES: usize = 4096;
const SUM: usize = 12;
const WIDEST_GAP: u64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub order: u64,
    pub id: String,
    pub group: Group,
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize)]
struct Written {
    group: String,
    from: String,
    to: String,
}

impl Renamed {
    fn read(file: &str, bytes: &[u8]) -> Option<Renamed> {
        let id = file.strip_suffix(".toml")?;
        let (order, sum) = id.split_once('-')?;
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        let plain = order.chars().all(|c| c.is_ascii_digit()) && sum.chars().all(hex);
        let fits = sum.len() == SUM && bytes.len() <= MOST_BYTES;
        if !plain || !fits {
            return None;
        }
        let said: Written = toml::from_str(std::str::from_utf8(bytes).ok()?).ok()?;
        let mut groups = [Group::Machine, Group::Profile].into_iter();
        let group = groups.find(|group| group.key() == said.group)?;
        let usable = |name: &str| names::unusable(name).is_none();
        let fits = said.from != said.to && usable(&said.from) && usable(&said.to);
        fits.then_some(Renamed {
            order: order.parse().ok()?,
            id: id.to_string(),
            group,
            from: said.from,
            to: said.to,
        })
    }

    pub fn same_names(&self, other: &Renamed) -> bool {
        (self.group, &self.from, &self.to) == (other.group, &other.from, &other.to)
    }

    pub fn shares_a_name(&self, other: &Renamed) -> bool {
        let named = |name: &String| *name == other.from || *name == other.to;
        self.group == other.group && (named(&self.from) || named(&self.to))
    }
}

pub(crate) fn in_order(mut found: Vec<Renamed>) -> Vec<Renamed> {
    found.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    found.dedup_by(|a, b| a.id == b.id);
    found
}

fn numbered_on(found: Vec<Renamed>) -> Vec<Renamed> {
    let mut found = in_order(found);
    let mut last = 0;
    found.retain(|r| {
        let follows = r.order - last <= WIDEST_GAP;
        if follows {
            last = r.order;
        }
        follows
    });
    found
}

fn is_plain(sys: &dyn System, path: &Path) -> bool {
    let is_run = sys.mode_of(path).is_some_and(|mode| mode & 0o100 != 0);
    !is_run && !sys.is_symlink(path) && !sys.is_dir(path) && !sys.is_odd(path)
}

fn files_in(sys: &dyn System, repo: &Path) -> Vec<Renamed> {
    if copies::link_in(sys, repo, &format!("{DIR}/.")).is_some() {
        return Vec::new();
    }
    let listed = sys.list_dir(&repo.join(DIR)).unwrap_or_default();
    let files = listed.iter().filter(|path| is_plain(sys, path));
    let read = files.filter_map(|path| {
        let bytes = sys.read(path).ok().flatten()?;
        Renamed::read(path.file_name()?.to_str()?, &bytes)
    });
    numbered_on(read.collect())
}

pub(super) fn file_of(id: &str) -> String {
    format!("{DIR}/{id}.toml")
}

pub(super) struct Found {
    pub counting: Vec<Renamed>,
    pub open: Vec<Renamed>,
    pub unclear: Vec<Renamed>,
}

pub(super) fn config_in(sys: &dyn System, repo: &Path) -> Option<toml::Table> {
    let bytes = sys.read(&repo.join(CONFIG_FILE)).ok().flatten()?;
    String::from_utf8(bytes).ok()?.parse().ok()
}

fn sorted(
    (sys, repo): (&dyn System, &Path),
    mut notes: Vec<Renamed>,
    now: Option<&toml::Table>,
) -> Found {
    let open = open_among((sys, repo), &notes);
    let unclear = unclear((sys, repo), &open, now);
    notes.retain(|note| !unclear.contains(note));
    Found {
        counting: notes,
        open,
        unclear,
    }
}

pub(super) fn found(sys: &dyn System, repo: &Path) -> Found {
    let notes = files_in(sys, repo);
    sorted((sys, repo), notes, config_in(sys, repo).as_ref())
}

pub(crate) fn open(ctx: &Ctx) -> Vec<Renamed> {
    found(ctx.sys, &ctx.repo).open
}

pub(crate) fn in_folder(sys: &dyn System, repo: &Path) -> Vec<Renamed> {
    found(sys, repo).counting
}

pub(crate) fn refuse_to_hide(ctx: &Ctx, doc: &DocumentMut) -> Result<()> {
    let notes = files_in(ctx.sys, &ctx.repo);
    if notes.is_empty() {
        return Ok(());
    }
    let after = doc.to_string().parse()?;
    let after = sorted((ctx.sys, &ctx.repo), notes, Some(&after)).unclear;
    let before = found(ctx.sys, &ctx.repo).unclear;
    let mut hidden = after.iter().filter(|step| !before.contains(step));
    let Some(step) = hidden.next() else {
        return Ok(());
    };
    let (old, new) = (step.group.header(&step.from), step.group.header(&step.to));
    bail!("{old} was renamed to {new} here, and after this change {CONFIG_FILE} would not show that plainly any more, so nothing was changed\nrun `heimr commit` first, then this command again");
}

pub(crate) fn here(ctx: &Ctx) -> Vec<Renamed> {
    in_folder(ctx.sys, &ctx.repo)
}

pub(crate) fn in_tree(ctx: &Ctx, tree: &str) -> Vec<Renamed> {
    let listed = folders::git(ctx, &["ls-tree", "-z", "--full-tree", tree]);
    let listed = listed.map(|out| out.stdout_str().to_string());
    let listed = listed.unwrap_or_default();
    let entries = listed.split('\0').filter_map(|entry| {
        let (facts, file) = entry.split_once('\t')?;
        Some((facts.strip_prefix("100644 blob ")?, file))
    });
    let entries: Vec<(&str, &str)> = entries.collect();
    let ids: Vec<&str> = entries.iter().map(|(id, _)| *id).collect();
    let texts = crate::commands::contents(ctx, &ids).unwrap_or_default();
    let read = entries
        .iter()
        .filter_map(|(id, file)| Renamed::read(file, texts.get(*id)?));
    numbered_on(read.collect())
}

pub(crate) fn at(ctx: &Ctx, rev: &str) -> Vec<Renamed> {
    in_tree(ctx, &format!("{rev}:./{DIR}"))
}

pub(crate) fn end_of(all: &[Renamed], place: usize) -> String {
    let first = &all[place];
    let mut end = &first.to;
    for next in all[place + 1..].iter().filter(|n| n.group == first.group) {
        if next.from == *end {
            end = &next.to;
        }
    }
    end.clone()
}

fn refuse_a_link(ctx: &Ctx) -> Result<()> {
    if let Some(link) = copies::repo_link(ctx, &format!("{DIR}/.")) {
        bail!(
            "{} is a symbolic link, and heimr notes a rename for the other Macs in {DIR} in the repository; put a folder in its place first",
            ui::tilde(&ctx.home, &link)
        );
    }
    Ok(())
}

pub(super) struct Note {
    file: String,
    text: String,
}

pub(super) fn plan(
    ctx: &Ctx,
    group: Group,
    (from, to): (&str, &str),
    doc: &DocumentMut,
) -> Result<Option<Note>> {
    let place = (ctx.sys, ctx.repo.as_path());
    if names::unusable(from).is_some() || !crate::repo::is_git(ctx.sys, &ctx.repo) {
        return Ok(None);
    }
    let mut notes = files_in(ctx.sys, &ctx.repo);
    let open = open_among(place, &notes);
    if !is_known(place, &open, (group, from)) {
        let leads_here = |note: &Renamed| note.group == group && note.to == from;
        if notes
            .iter()
            .any(|note| leads_here(note) && !open.contains(note))
        {
            let old = group.header(from);
            bail!("the last commit has the note of the rename to {old} but no {old} in {CONFIG_FILE}, so nothing was changed\nrun `heimr commit` first, then this command again");
        }
        return Ok(None);
    }
    refuse_a_link(ctx)?;
    let text = toml::to_string(&Written {
        group: group.key().to_string(),
        from: from.to_string(),
        to: to.to_string(),
    })?;
    let order = notes.last().map_or(1, |last| last.order.saturating_add(1));
    let head = crate::repo::head(ctx.sys, &ctx.repo).unwrap_or_default();
    let sum = sha256(format!("{order} {head}\n{text}").as_bytes());
    let step = Renamed {
        order,
        id: format!("{order:04}-{}", &sum[..SUM]),
        group,
        from: from.to_string(),
        to: to.to_string(),
    };
    notes.push(step.clone());
    let after = doc.to_string().parse()?;
    if sorted(place, notes, Some(&after)).unclear.contains(&step) {
        let (old, new) = (group.header(from), group.header(to));
        bail!("with what is not committed yet, {CONFIG_FILE} would not show plainly that {old} became {new}, so nothing was changed\nrun `heimr commit` first, then this command again");
    }
    let file = file_of(&step.id);
    Ok(Some(Note { file, text }))
}

impl Note {
    pub fn write(&self, ctx: &Ctx) -> Result<()> {
        let path = ctx.repo.join(&self.file);
        ctx.sys.write(&path, self.text.as_bytes(), None)?;
        let repo = ctx.repo.to_string_lossy();
        let add = ["-C", &repo, "add", "--force", "--", &self.file];
        let why = match ctx.sys.run("git", &add) {
            Ok(added) if added.ok() => return Ok(()),
            Ok(added) => added.stderr.trim().to_string(),
            Err(e) => format!("{e:#}"),
        };
        self.remove(ctx)?;
        bail!("Git did not take the note of the rename, so nothing was changed: {why}");
    }

    pub fn take_out(&self, ctx: &Ctx) -> Result<()> {
        let out = ["rm", "--cached", "--force", "--quiet", "--", &self.file];
        folders::git(ctx, &out);
        self.remove(ctx)
    }

    fn remove(&self, ctx: &Ctx) -> Result<()> {
        ctx.sys.remove(&ctx.repo.join(&self.file))?;
        let folders = Path::new(DIR).ancestors();
        for folder in folders.filter(|folder| *folder != Path::new("")) {
            let folder = ctx.repo.join(folder);
            if ctx.sys.list_dir(&folder).is_ok_and(|left| left.is_empty()) {
                ctx.sys.remove_private_dir(&folder)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn section<'t>(
    doc: &'t toml::Table,
    group: Group,
    name: &str,
) -> Option<&'t toml::Value> {
    doc.get(group.key())?.get(name)
}

pub(super) fn ends_of(ctx: &Ctx, name: &str) -> Option<Vec<String>> {
    let walk = walk((name, &[]), &here(ctx));
    let known = !walk.went_nowhere();
    known.then(|| walk.ends.into_iter().filter(|end| end != name).collect())
}

pub(super) fn lost_way_to(ctx: &Ctx, name: &str) -> Option<String> {
    let notes = here(ctx);
    let mut machines = notes.iter().filter(|note| note.group == Group::Machine);
    let last = machines.rfind(|note| note.to == name)?;
    Group::Machine
        .has(&ctx.config, &last.from)
        .then(|| last.from.clone())
}

pub(super) fn leads_to(ctx: &Ctx, (old, new): (&str, &str)) -> bool {
    old != new && walk((old, &[]), &here(ctx)).names.contains(new)
}

pub(super) fn is_open(ctx: &Ctx, name: &str) -> Result<bool> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let is_open = who::in_doubt(&state, &here(ctx), name).is_some();
    Ok(is_open || settled::not_plain(ctx, &state, name).is_some())
}

pub(super) fn went_on_as(ctx: &Ctx, (old, new): (&str, &str)) -> Result<Option<String>> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let walk = who::walk_on(state.named(), &here(ctx), old);
    let was_called = |name: &str| state.named().iter().any(|one| one.name == name);
    let asked = settled::not_plain(ctx, &state, &ctx.machine);
    let offered = asked.iter().flat_map(|doubt| &doubt.ends);
    let is_meant = offered.chain(&walk.ends).any(|end| end == new) || was_called(new);
    let is_known = is_meant || walk.went_nowhere() || state.owner() == Some(new);
    Ok(Some(walk.now).filter(|now| !is_known && Group::Machine.has(&ctx.config, now)))
}

pub(super) fn led_here_from(ctx: &Ctx, state: &State) -> Option<String> {
    let notes = here(ctx);
    let owner = who::still_called(state.named(), &notes, state.owner()?);
    let walk = who::walk_on(state.named(), &notes, owner);
    let went = walk.left_behind(&notes).next().is_some();
    (went && walk.now == ctx.machine).then(|| owner.to_string())
}

pub(crate) fn followed(ctx: &Ctx) -> Option<Named> {
    let state = State::load(ctx.sys, &ctx.state_path).ok()?;
    let old = led_here_from(ctx, &state)?;
    let mut named = who::renamed(state.named(), &here(ctx), (&old, &ctx.machine));
    settled::mark(ctx, &mut named);
    named.pop()
}

pub(super) fn take_name(ctx: &Ctx, names: (&str, &str)) -> Result<()> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let mut named = who::renamed(state.named(), &here(ctx), names);
    let computer = ctx.sys.computer_name().ok();
    let new = computer.filter(|name| !named.iter().any(|one| one.name == *name));
    if let Some(name) = new {
        named.insert(
            0,
            Named {
                name,
                ..Named::default()
            },
        );
    }
    settled::mark(ctx, &mut named);
    State::take_name(ctx.sys, &ctx.state_path, named)
}

pub(crate) fn called_now(sys: &dyn System, repo: &Path, name: &str) -> Option<String> {
    let now = walk((name, &[]), &in_folder(sys, repo)).now;
    (now != name).then_some(now)
}

pub(crate) fn note_set_up(sys: &dyn System, (repo, state): (&Path, &Path), name: &str) {
    let noted = State::load(sys, state).and_then(|known| {
        if known.owner() == Some(name) {
            return Ok(());
        }
        let first = who::set_up(&in_folder(sys, repo), name);
        State::take_name(sys, state, vec![first])
    });
    if let Err(e) = noted {
        ui::warn(&format!(
            "the name of this Mac could not be remembered: {e:#}"
        ));
    }
}
