use super::renames::Renamed;
use crate::names::Group;
use crate::state::{Named, State};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq)]
pub struct Doubt {
    pub now: String,
    pub ends: Vec<String>,
    pub names: BTreeSet<String>,
    pub renamed: bool,
    pub taken_by: Option<String>,
    pub lost: Option<String>,
}

pub(super) struct Walk {
    pub now: String,
    pub ends: Vec<String>,
    pub names: BTreeSet<String>,
    path: BTreeSet<String>,
    touched: BTreeSet<String>,
    taken_by: Option<String>,
}

pub(super) fn walk<'n>(
    (from, had): (&str, &[Named]),
    notes: impl IntoIterator<Item = &'n Renamed>,
) -> Walk {
    let mut walk = Walk {
        now: from.to_string(),
        ends: vec![from.to_string()],
        names: BTreeSet::from([from.to_string()]),
        path: BTreeSet::new(),
        touched: BTreeSet::new(),
        taken_by: None,
    };
    let machines = notes.into_iter().filter(|n| n.group == Group::Machine);
    for step in machines {
        if !walk.names.contains(&step.from) {
            if step.to != walk.now || (had.is_empty() && walk.path.is_empty()) {
                continue;
            }
            walk.names.insert(step.from.clone());
            walk.taken_by = Some(step.from.clone());
            if had.iter().any(|one| one.name == step.from) {
                continue;
            }
            break;
        }
        if step.from == walk.now {
            walk.now.clone_from(&step.to);
            walk.path.insert(step.id.clone());
        }
        walk.ends.retain(|end| *end != step.from && *end != step.to);
        walk.ends.push(step.to.clone());
        walk.names.insert(step.to.clone());
        walk.touched.insert(step.id.clone());
    }
    walk
}

impl Walk {
    pub fn went_nowhere(&self) -> bool {
        self.touched.is_empty()
    }

    pub fn left_behind<'n>(
        &'n self,
        notes: &'n [Renamed],
    ) -> impl DoubleEndedIterator<Item = &'n str> {
        let taken = notes.iter().filter(|note| self.path.contains(&note.id));
        taken.map(|note| note.from.as_str())
    }

    fn doubt(self) -> Doubt {
        Doubt {
            renamed: !self.went_nowhere(),
            now: self.now,
            ends: self.ends,
            names: self.names,
            taken_by: self.taken_by,
            lost: None,
        }
    }
}

fn standing<'n>(named: &'n [Named], notes: &[Renamed]) -> &'n [Named] {
    let is_there = |id: &String| notes.iter().any(|note| note.id == *id);
    let stands = |one: &&Named| one.after.iter().all(is_there);
    &named[..named.iter().take_while(stands).count()]
}

fn since<'n>(last: &'n Named, notes: &'n [Renamed]) -> impl Iterator<Item = &'n Renamed> {
    notes.iter().filter(|note| !last.knows.contains(&note.id))
}

pub fn who(named: &[Named], notes: &[Renamed], name: &str) -> Option<Doubt> {
    let standing = standing(named, notes);
    if let Some(last) = standing.last() {
        let mut walk = walk((&last.name, standing), since(last, notes));
        if walk.now == name && walk.taken_by.is_none() {
            return None;
        }
        walk.names.extend(named.iter().map(|one| one.name.clone()));
        if walk.names.contains(name) {
            return Some(walk.doubt());
        }
    }
    let walk = walk((name, &[]), notes);
    (!walk.went_nowhere()).then(|| walk.doubt())
}

pub fn in_doubt(state: &State, notes: &[Renamed], name: &str) -> Option<Doubt> {
    who(state.named(), notes, name)
        .or_else(|| who(&state.named_since(name), notes, name))
        .or_else(|| lost_its_note(state.named(), notes, name))
}

fn lost_its_note(named: &[Named], notes: &[Renamed], name: &str) -> Option<Doubt> {
    let standing = standing(named, notes);
    named.get(standing.len())?;
    let now = standing.last().map_or(name, |last| last.name.as_str());
    let last = named.last()?.name.as_str();
    let is_known = named.iter().any(|one| one.name == name);
    (last != now && is_known).then(|| either(named, (now, last), last))
}

pub(super) fn either(named: &[Named], (now, other): (&str, &str), renamed_to: &str) -> Doubt {
    let known = named.iter().map(|one| one.name.as_str());
    Doubt {
        now: now.to_string(),
        ends: vec![now.to_string(), other.to_string()],
        names: known.chain([now, other]).map(String::from).collect(),
        renamed: false,
        taken_by: None,
        lost: Some(renamed_to.to_string()),
    }
}

pub(super) struct Way<'n> {
    pub from: &'n str,
    pub to: &'n str,
    pub after: BTreeSet<&'n String>,
}

pub(super) fn unsettled(named: &[Named]) -> Option<Way<'_>> {
    let last = named.last().filter(|last| last.unsettled)?;
    let settled = named.iter().rposition(|one| !one.unsettled);
    let since = &named[settled.map_or(0, |at| at + 1)..];
    Some(Way {
        from: &named[settled.unwrap_or(0)].name,
        to: &last.name,
        after: since.iter().flat_map(|one| &one.after).collect(),
    })
}

pub fn goes_by<'n>(named: &'n [Named], notes: &[Renamed], name: &str) -> Option<&'n str> {
    let standing = standing(named, notes);
    let had_it = standing.iter().any(|one| one.name == name);
    let last = standing.last().filter(|_| had_it);
    last.map(|last| last.name.as_str())
}

pub fn still_called<'n>(named: &'n [Named], notes: &[Renamed], owner: &'n str) -> &'n str {
    let is_last = named.last().is_some_and(|last| last.name == owner);
    let last = standing(named, notes).last().filter(|_| is_last);
    last.map_or(owner, |last| &last.name)
}

pub(crate) fn goes_on_as<'s>(
    state: &'s State,
    notes: &[Renamed],
    (name, has): (&str, &dyn Fn(&str) -> bool),
) -> Option<&'s str> {
    let owner = still_called(state.named(), notes, state.owner()?);
    let now = walk_on(state.named(), notes, owner).now;
    (owner != name && now != name && (has(owner) || now != owner)).then_some(owner)
}

pub(super) fn walk_on(named: &[Named], notes: &[Renamed], old: &str) -> Walk {
    let standing = standing(named, notes);
    match standing.last().filter(|last| last.name == old) {
        Some(last) => walk((old, standing), since(last, notes)),
        None => walk((old, &[]), notes),
    }
}

pub fn renamed(named: &[Named], notes: &[Renamed], (old, new): (&str, &str)) -> Vec<Named> {
    let walk = walk_on(named, notes, old);
    let after = match walk.names.contains(new) {
        true if walk.now == new && old != new => walk.path,
        true => walk.touched,
        false => BTreeSet::new(),
    };
    let mut all = standing(named, notes).to_vec();
    if !all.iter().any(|one| one.name == old) {
        all.push(Named {
            name: old.to_string(),
            ..Named::default()
        });
    }
    all.push(Named {
        after,
        ..set_up(notes, new)
    });
    all
}

pub fn set_up_without_doubt(notes: &[Renamed], name: &str) -> Option<Named> {
    let settled = who(&[], notes, name).is_none();
    settled.then(|| set_up(notes, name))
}

pub fn set_up(notes: &[Renamed], name: &str) -> Named {
    let machines = notes.iter().filter(|note| note.group == Group::Machine);
    Named {
        name: name.to_string(),
        after: BTreeSet::new(),
        knows: machines.map(|note| note.id.clone()).collect(),
        unsettled: false,
    }
}
