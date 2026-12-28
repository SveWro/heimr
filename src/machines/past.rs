use super::folders;
use super::local::Names;
use crate::areas::system::check as system_check;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::names::Group;
use crate::tomlutil;
use toml_edit::DocumentMut;

const LOOKED_AT: &str = "--max-count=30";

fn committed(ctx: &Ctx, commit: &str) -> Option<DocumentMut> {
    let spec = format!("{commit}:./{CONFIG_FILE}");
    let shown = folders::git(ctx, &["show", &spec])?;
    shown.stdout_str().parse().ok()
}

fn versions(ctx: &Ctx) -> Vec<DocumentMut> {
    let args = ["log", "--format=%H", LOOKED_AT, "--", CONFIG_FILE];
    let listed = folders::git(ctx, &args).map(|o| o.stdout_str().to_string());
    let listed = listed.unwrap_or_default();
    let earlier = listed.lines().filter_map(|commit| committed(ctx, commit));
    ctx.load_doc().ok().into_iter().chain(earlier).collect()
}

pub(super) fn sections(group: Group, doc: &DocumentMut) -> toml::Table {
    let table = toml::from_str::<toml::Table>(&doc.to_string());
    match table.ok().and_then(|mut t| t.remove(group.key())) {
        Some(toml::Value::Table(machines)) => machines,
        _ => toml::Table::new(),
    }
}

fn as_named(group: Group, before: &DocumentMut, (old, new): Names) -> Option<toml::Value> {
    let mut doc = before.clone();
    let parent = doc.as_table_mut().get_mut(group.key())?;
    tomlutil::rename_key(parent, old, new);
    if group == Group::Machine {
        system_check::rename_in(&mut doc, old, new);
    }
    sections(group, &doc).remove(new)
}

pub(super) fn new_name(
    group: Group,
    before: &DocumentMut,
    after: &DocumentMut,
    old: &str,
) -> Option<String> {
    let (was, is) = (sections(group, before), sections(group, after));
    let own = was.get(old)?;
    if is.get(old) == Some(own) {
        return None;
    }
    let gone = |name: &String| name == old || !is.contains_key(name);
    let alike = |new: &str, raw: &toml::Value| {
        let named = |old: &&String| as_named(group, before, (old, new)).as_ref() == Some(raw);
        was.keys().filter(|name| gone(name)).filter(named).count()
    };
    let mut fresh = is.iter().filter(|(name, raw)| {
        !was.contains_key(*name) && as_named(group, before, (old, name)).as_ref() == Some(*raw)
    });
    let (name, raw) = fresh.next()?;
    let only = fresh.next().is_none() && alike(name, raw) == 1;
    only.then(|| name.clone())
}

pub(super) fn had_section(ctx: &Ctx, name: &str) -> bool {
    let header = format!("-S{}", tomlutil::machine_header(name));
    let args = [
        "log",
        "--max-count=1",
        "--format=%H",
        &header,
        "--",
        CONFIG_FILE,
    ];
    folders::git(ctx, &args).is_some_and(|found| !found.stdout.is_empty())
}

pub fn went_on_as(ctx: &Ctx, group: Group, name: &str) -> Option<String> {
    section_went_on_as(ctx, group, name, &|_, _| true)
}

pub fn section_went_on_as(
    ctx: &Ctx,
    group: Group,
    name: &str,
    is_meant: &dyn Fn(&toml::Value, Option<&toml::Value>) -> bool,
) -> Option<String> {
    let all = versions(ctx);
    let step = |at: usize, name: &str| new_name(group, &all[at], &all[at - 1], name);
    let meant = |at: usize| {
        let after = sections(group, &all[at - 1]);
        let before = sections(group, &all[at]);
        before
            .get(name)
            .is_some_and(|was| is_meant(was, after.get(name)))
    };
    let first = (1..all.len()).find(|at| meant(*at) && step(*at, name).is_some())?;
    let steps = (1..=first).rev();
    Some(steps.fold(name.to_string(), |now, at| step(at, &now).unwrap_or(now)))
}

pub fn committed_name(ctx: &Ctx, name: &str, noted: &[String]) -> Option<String> {
    let now = ctx.load_doc().ok()?;
    let last = committed(ctx, "HEAD")?;
    let known = sections(Group::Machine, &last);
    if known.contains_key(name) {
        return None;
    }
    let mut names = known.keys();
    names
        .find(|old| new_name(Group::Machine, &last, &now, old).as_deref() == Some(name))
        .or_else(|| noted.iter().find(|old| known.contains_key(*old)))
        .cloned()
}
