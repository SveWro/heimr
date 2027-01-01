use super::held::{anew, called_anew, held, on_other_hardware, speaks_for_another};
use super::rename::follow_command;
use super::{renames, who};
use crate::ctx::Ctx;
use crate::names::{self, Group};
use crate::state::State;
use crate::{remote, ui};

fn before_the_number(name: &str) -> &str {
    let split = name.strip_suffix(')').and_then(|n| n.rsplit_once(" ("));
    let is_number = |n: &str| {
        let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        digits && !["", "1"].contains(&n.trim_start_matches('0'))
    };
    match split {
        Some((name, n)) if !name.is_empty() && is_number(n) => name,
        _ => name,
    }
}

pub(super) fn is_another_mac(ctx: &Ctx, state: &State) -> bool {
    let Some(noted) = state.mac() else {
        return false;
    };
    ctx.sys.hardware_id().is_some_and(|here| here != noted)
}

pub fn is_the_noted_mac(ctx: &Ctx, state: &State) -> bool {
    state.mac().is_some() && ctx.sys.hardware_id().as_deref() == state.mac()
}

pub(super) fn only_the_number_changed(ctx: &Ctx, state: &State, me: &str) -> bool {
    let notes = renames::here(ctx);
    let had = |name: &&str| who::goes_by(state.named(), &notes, name) == Some(&ctx.machine);
    let named = state.named().iter().map(|one| one.name.as_str());
    let mut known = std::iter::once(ctx.machine.as_str()).chain(named.filter(had));
    let base = names::folded(before_the_number(me));
    let sections = Group::Machine.all(&ctx.config);
    let taken = |name: &String| names::folded(name) == names::folded(me);
    known.any(|name| names::folded(before_the_number(name)) == base)
        && !sections.iter().any(taken)
        && is_the_noted_mac(ctx, state)
}

pub fn number_note(ctx: &Ctx, state: &State, mac: &str) -> Option<String> {
    let me = ctx.sys.computer_name().ok()?;
    let notes = renames::here(ctx);
    let known = who::still_called(state.named(), &notes, state.owner()?);
    let open = !ctx.machine_explicit && known == ctx.machine && me != ctx.machine;
    let open = open && who::goes_by(state.named(), &notes, &me).is_none();
    (open && only_the_number_changed(ctx, state, &me)).then(|| {
        format!(
            "macOS calls {mac} {me} now; only the number at the end is different, so heimr continues as {}",
            ctx.machine
        )
    })
}

pub fn stopped_here(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    if !is_another_mac(ctx, state) {
        return None;
    }
    if let Some(held) = held(ctx, state).or_else(|| anew(ctx, state)) {
        return Some(held.failure());
    }
    remote::speaks(ctx).then(|| not_settled(ctx, state))
}

fn not_settled(ctx: &Ctx, state: &State) -> ui::Failure {
    let name = &ctx.machine;
    let another = state.owner().filter(|owner| owner != name);
    let named = match ctx.machine_explicit {
        true => format!(" --machine {}", crate::output::shell_quote(name)),
        false => String::new(),
    };
    ui::Failure {
            what: format!("the agent changes nothing on this Mac until this Mac is confirmed as {name}"),
            why: vec![
                on_other_hardware(name),
                "if it is a copy, give it a name of its own in System Settings first; heimr then shows how to add a section for it".into(),
                format!("run the command if this Mac replaces {name} or has a new logic board"),
            ],
            commands: vec![match another {
                Some(owner) => follow_command(owner, name),
                None => format!("heimr{named} agent install"),
            }],
        }
}

pub fn unsettled(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    let bothered = !ctx.machine_explicit && anew(ctx, state).is_none();
    stopped_here(ctx, state).filter(|_| bothered)
}

pub fn no_right_to_speak(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    stopped_here(ctx, state).or_else(|| speaks_for_another(ctx, state))
}

pub fn silent(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    no_right_to_speak(ctx, state).or_else(|| {
        called_anew(ctx, state)?;
        let held = held(ctx, state)?;
        (!remote::may_speak_as(ctx, state, &ctx.machine)).then(|| held.failure())
    })
}

fn may_note(ctx: &Ctx, state: &mut State) -> bool {
    state.read_as(ctx.reader(false));
    if ctx.controller().is_some() || ctx.has_no_section() || state.keeps_out() {
        return false;
    }
    let notes = renames::here(ctx);
    let owner = state.owner();
    let known = owner.map(|owner| who::still_called(state.named(), &notes, owner));
    known.is_none_or(|known| known == ctx.machine)
        && held(ctx, state).is_none()
        && stopped_here(ctx, state).is_none()
}

fn followed_from(ctx: &Ctx, state: &State) -> Option<String> {
    let old = renames::led_here_from(ctx, state)?;
    let is_sure = !ctx.machine_explicit && !ctx.has_no_section();
    let is_open = || held(ctx, state).is_some() || stopped_here(ctx, state).is_some();
    (is_sure && !is_open()).then_some(old)
}

pub fn note_this_mac(ctx: &Ctx) {
    let noted = State::load(ctx.sys, &ctx.state_path).and_then(|mut state| {
        if let Some(old) = followed_from(ctx, &state) {
            return renames::take_name(ctx, (&old, &ctx.machine));
        }
        let is_noted = state.owner().is_some() && is_the_noted_mac(ctx, &state);
        if is_noted || !may_note(ctx, &mut state) {
            return Ok(());
        }
        State::note_mac(ctx.sys, &ctx.state_path, &ctx.machine)
    });
    if let Err(e) = noted {
        ui::warn(&format!(
            "the name of this Mac could not be remembered: {e:#}"
        ));
    }
}

pub fn settle_this_mac(ctx: &Ctx) -> anyhow::Result<()> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let known = [Some(ctx.machine.as_str()), None].contains(&state.owner());
    if !known || called_anew(ctx, &state).is_some() {
        return Ok(());
    }
    State::settle_mac(ctx.sys, &ctx.state_path)
}
