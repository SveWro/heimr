use super::rename::rename_in;
use super::renames::{section, Renamed, DIR};
use crate::ctx::CONFIG_FILE;
use crate::names::Group;
use crate::system::{Output, System};
use crate::{repo, tomlutil};
use std::path::Path;
use toml_edit::DocumentMut;

type Place<'a> = (&'a dyn System, &'a Path);

fn git((sys, repo): Place, args: &[&str]) -> Option<String> {
    let repo = repo.to_string_lossy();
    let all = [&["-C", &repo], args].concat();
    let out = sys.run("git", &all).ok().filter(Output::ok)?;
    Some(out.stdout_str().to_string())
}

pub(super) fn config_at(place: Place, rev: &str) -> Option<String> {
    git(place, &["show", &format!("{rev}:./{CONFIG_FILE}")])
}

pub(super) fn open_among(place: Place, notes: &[Renamed]) -> Vec<Renamed> {
    let below = format!("{DIR}/");
    let listed = |rev| git(place, &["ls-tree", "--name-only", rev, "--", &below]);
    let mut open = notes.to_vec();
    if open.is_empty() {
        return open;
    }
    match listed("HEAD") {
        Some(known) => open.retain(|note| !known.contains(&note.id)),
        None if !repo::is_git(place.0, place.1) => open.clear(),
        None => {}
    }
    if !open.is_empty() {
        let merged = listed("MERGE_HEAD").unwrap_or_default();
        open.retain(|note| !merged.contains(&note.id));
    }
    open
}

fn as_table(doc: &DocumentMut) -> toml::Table {
    doc.to_string().parse().unwrap_or_default()
}

fn after_all(mut doc: DocumentMut, open: &[Renamed]) -> toml::Table {
    for step in open {
        if section(&as_table(&doc), step.group, &step.from).is_some() {
            tomlutil::remove_section(&mut doc, step.group.key(), &step.to);
            rename_in(&mut doc, step.group, (&step.from, &step.to));
        }
    }
    as_table(&doc)
}

pub(super) fn is_known(place: Place, open: &[Renamed], (group, name): (Group, &str)) -> bool {
    let has = |text: String| match text.parse() {
        Ok(doc) => section(&after_all(doc, open), group, name).is_some(),
        Err(_) => true,
    };
    let mut configs = ["HEAD", "MERGE_HEAD"].into_iter();
    configs.any(|rev| config_at(place, rev).is_some_and(has))
}

fn chains(open: &[Renamed]) -> Vec<Vec<&Renamed>> {
    let mut all: Vec<Vec<&Renamed>> = Vec::new();
    for step in open {
        let touches = |chain: &Vec<&Renamed>| chain.iter().any(|one| one.shares_a_name(step));
        let (joined, others): (Vec<_>, Vec<_>) = all.into_iter().partition(touches);
        let mut joined = joined.concat();
        joined.push(step);
        joined.sort_by_key(|one| (one.order, &one.id));
        all = others;
        all.push(joined);
    }
    all
}

fn ways<'n>(chain: &[&'n Renamed]) -> Vec<(&'n str, &'n str)> {
    let mut ways: Vec<(&str, &str)> = Vec::new();
    for step in chain {
        match ways.iter_mut().find(|(_, end)| *end == step.from) {
            Some((_, end)) => *end = &step.to,
            None => ways.push((&step.from, &step.to)),
        }
    }
    ways
}

fn is_shown(chain: &[&Renamed], docs: [&toml::Table; 3]) -> bool {
    let ways = ways(chain);
    let mut names = chain.iter().flat_map(|step| [&*step.from, &*step.to]);
    names.all(|name| {
        let [before, moved, now] = docs.map(|doc| section(doc, chain[0].group, name));
        let starts = ways.iter().any(|(start, _)| *start == name);
        let ends = ways.iter().any(|(_, end)| *end == name);
        let stays = ways.contains(&(name, name));
        let is_new = before.is_none() || stays;
        let was_there = !starts || before.is_some();
        was_there
            && match ends {
                false => now.is_none(),
                true => now.is_some() && (is_new || (now == moved && now != before)),
            }
    })
}

pub(super) fn unclear(place: Place, open: &[Renamed], now: Option<&toml::Table>) -> Vec<Renamed> {
    if open.is_empty() {
        return Vec::new();
    }
    let before = config_at(place, "HEAD").and_then(|text| text.parse::<DocumentMut>().ok());
    let Some((before, now)) = before.zip(now) else {
        return open.to_vec();
    };
    let docs = [&as_table(&before), &after_all(before, open), now];
    let mut chains = chains(open);
    chains.retain(|chain| !is_shown(chain, docs));
    chains.into_iter().flatten().cloned().collect()
}
