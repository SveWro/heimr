use super::open::config_at;
use super::renames::{at, config_in, here, open, section, Renamed};
use super::who::{self, Doubt, Way};
use crate::ctx::Ctx;
use crate::names::Group;
use crate::state::{lock_path, Named, State};
use crate::ui;

fn is_plain(doc: &toml::Table, way: &Way) -> bool {
    let has = |name| section(doc, Group::Machine, name).is_some();
    has(way.to) && (way.from == way.to || !has(way.from))
}

fn are_all_in(way: &Way, notes: &[Renamed]) -> bool {
    let mut after = way.after.iter();
    after.all(|id| notes.iter().any(|note| note.id == **id))
}

fn has_arrived(ctx: &Ctx, way: &Way) -> bool {
    let head = config_at((ctx.sys, &ctx.repo), "HEAD").and_then(|text| text.parse().ok());
    head.is_some_and(|doc| is_plain(&doc, way)) && are_all_in(way, &at(ctx, "HEAD"))
}

fn is_open(ctx: &Ctx, way: &Way) -> bool {
    let open = open(ctx);
    open.iter().any(|note| way.after.contains(&note.id))
}

fn is_plain_here(ctx: &Ctx, way: &Way) -> bool {
    config_in(ctx.sys, &ctx.repo).is_some_and(|doc| is_plain(&doc, way))
}

pub(super) fn mark(ctx: &Ctx, named: &mut [Named]) {
    if let Some(last) = named.last_mut() {
        last.unsettled = !last.after.is_empty();
    }
    let waits = who::unsettled(named).is_some_and(|way| {
        is_open(ctx, &way) || (is_plain_here(ctx, &way) && !has_arrived(ctx, &way))
    });
    if let Some(last) = named.last_mut() {
        last.unsettled = waits;
    }
}

fn taken_back(ctx: &Ctx, named: &[Named]) -> Option<Vec<Named>> {
    let last = named.last()?;
    let doc = config_in(ctx.sys, &ctx.repo)?;
    let has = |name: &str| section(&doc, Group::Machine, name).is_some();
    if has(&last.name) {
        return None;
    }
    let before = named.iter().rposition(|one| has(&one.name))?;
    let mut named = named.to_vec();
    for (at, one) in named.iter_mut().enumerate().skip(before) {
        one.unsettled = at > before;
    }
    Some(named)
}

pub(super) fn not_plain(ctx: &Ctx, state: &State, name: &str) -> Option<Doubt> {
    never_arrived(ctx, state, name).or_else(|| only_by_a_note(ctx, state, name))
}

fn only_by_a_note(ctx: &Ctx, state: &State, name: &str) -> Option<Doubt> {
    let notes = here(ctx);
    let owner = who::still_called(state.named(), &notes, state.owner()?);
    let has = |name: &str| Group::Machine.has(&ctx.config, name);
    let walk = who::walk_on(state.named(), &notes, owner);
    if walk.now != name || !has(name) {
        return None;
    }
    let mut left = walk.left_behind(&notes);
    let old = left.rfind(|old| *old != name && has(old))?;
    Some(who::either(state.named(), (name, old), name))
}

fn never_arrived(ctx: &Ctx, state: &State, name: &str) -> Option<Doubt> {
    let back = taken_back(ctx, state.named());
    let named = back.as_deref().unwrap_or(state.named());
    let way = who::unsettled(named)?;
    let is_known = named.iter().any(|one| one.name == name);
    if !is_known || is_open(ctx, &way) || is_plain_here(ctx, &way) {
        return None;
    }
    Some(who::either(named, (way.from, way.to), way.to))
}

fn settled(ctx: &Ctx, named: &[Named], committed: &[Renamed]) -> Option<Vec<Named>> {
    let way = who::unsettled(named)?;
    let went_along = are_all_in(&way, committed) && are_all_in(&way, &at(ctx, "HEAD"));
    if !went_along && !has_arrived(ctx, &way) {
        return None;
    }
    let mut named = named.to_vec();
    for one in &mut named {
        one.unsettled = false;
    }
    Some(named)
}

fn as_it_stands(ctx: &Ctx, committed: &[Renamed]) -> Option<Vec<Named>> {
    let state = State::load(ctx.sys, &ctx.state_path).ok()?;
    let named = state.named();
    let now = taken_back(ctx, named).or_else(|| settled(ctx, named, committed));
    now.filter(|now| now != named)
}

pub(crate) fn settle(ctx: &Ctx, committed: &[Renamed]) {
    let Some(named) = as_it_stands(ctx, committed) else {
        return;
    };
    if let Err(e) = State::note_names(ctx.sys, &ctx.state_path, named) {
        ui::warn(&format!(
            "the name of this Mac could not be remembered: {e:#}"
        ));
    }
}

pub fn settle_the_name(ctx: &Ctx) {
    settle(ctx, &[]);
}

pub(crate) fn settle_the_name_unless_busy(ctx: &Ctx) {
    if as_it_stands(ctx, &[]).is_none() {
        return;
    }
    if let Ok(Some(_lock)) = ctx.sys.try_lock(&lock_path(&ctx.state_path)) {
        settle_the_name(ctx);
    }
}
