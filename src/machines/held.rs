use super::hardware::{is_another_mac, only_the_number_changed};
use super::left::{question, Question};
use super::rename::follow_command;
use super::renames::{self, Renamed};
use super::settled::not_plain;
use super::who::{self, Doubt};
use crate::ctx::Ctx;
use crate::names::{self, Group};
use crate::output::{named_command, quoted_names, shell_quote};
use crate::state::State;
use crate::ui;
use anyhow::Result;
use std::collections::BTreeSet;

const PLACES: [&str; 7] = [
    "first", "second", "third", "fourth", "fifth", "sixth", "seventh",
];

const SYNC_FIRST: &str =
    "run heimr sync first, because the repository may have commits this Mac does not have yet";

const MOST_NAMES: usize = 5;

pub(super) fn on_other_hardware(name: &str) -> String {
    format!("heimr last ran on other hardware here, so this Mac is either a copy of {name} or {name} with new hardware")
}

struct Copied {
    name: String,
    has_section: bool,
    unfit: Option<String>,
}

fn copied(ctx: &Ctx, state: &State) -> Option<Copied> {
    let name = ctx.sys.computer_name().ok()?;
    let has_section = Group::Machine.has(&ctx.config, &name);
    if !is_another_mac(ctx, state) {
        return None;
    }
    let unfit = names::refuse_unusable(&ctx.config, Group::Machine, &name, None).err();
    Some(Copied {
        name,
        has_section,
        unfit: unfit.filter(|_| !has_section).map(|why| why.to_string()),
    })
}

impl Copied {
    fn after_a_rename(self, owner: &str) -> Copied {
        let unfit = if names::folded(&self.name) == names::folded(owner) {
            Some(format!("the original was called {owner} too"))
        } else if self.has_section {
            Some(format!(
                "there is a {} already",
                Group::Machine.header(&self.name)
            ))
        } else {
            self.unfit
        };
        Copied {
            has_section: false,
            unfit,
            ..self
        }
    }
}

pub struct Held {
    me: String,
    owner: String,
    recorded: String,
    doubt: Doubt,
    called_anew: bool,
    unfit: Option<String>,
    has_section: bool,
    named: bool,
    sync_first: bool,
    agent_named: bool,
    choices: Vec<String>,
    copied: Option<Copied>,
    unclear: Option<Question>,
}

pub fn held(ctx: &Ctx, state: &State) -> Option<Held> {
    held_as(ctx, state, &ctx.machine).or_else(|| called_anew(ctx, state))
}

pub fn called_anew(ctx: &Ctx, state: &State) -> Option<Held> {
    anew(ctx, state).filter(|_| !ctx.machine_explicit)
}

pub(super) fn anew(ctx: &Ctx, state: &State) -> Option<Held> {
    let me = ctx.sys.computer_name().ok()?;
    let owner = &ctx.machine;
    let has_section = Group::Machine.has(&ctx.config, &me);
    let notes = renames::here(ctx);
    let known = who::still_called(state.named(), &notes, state.owner()?);
    let same = me == *owner || (!has_section && names::folded(&me) == names::folded(owner));
    let settled = who::goes_by(state.named(), &notes, &me).is_some();
    if known != owner || same || (settled && !is_another_mac(ctx, state)) {
        return None;
    }
    if only_the_number_changed(ctx, state, &me) {
        return None;
    }
    let mut choices = vec![me.clone(), owner.clone()];
    let unfit = names::refuse_unusable(&ctx.config, Group::Machine, &me, Some(owner)).err();
    let unfit = unfit.filter(|_| !has_section);
    if has_section {
        choices.reverse();
    }
    if unfit.is_some() {
        choices.remove(0);
    }
    Some(Held {
        doubt: Doubt {
            now: owner.clone(),
            ends: Vec::new(),
            names: [&me, owner].into_iter().cloned().collect(),
            renamed: false,
            taken_by: None,
            lost: None,
        },
        me,
        recorded: owner.clone(),
        owner: owner.clone(),
        called_anew: true,
        unfit: unfit.map(|why| why.to_string()),
        has_section,
        named: false,
        sync_first: crate::repo::may_be_behind(ctx),
        agent_named: crate::agent::installed_machine(ctx).is_some(),
        choices,
        copied: copied(ctx, state),
        unclear: None,
    })
}

fn unclear(ctx: &Ctx, state: &State, (me, steps): (&String, &[Renamed])) -> Option<Held> {
    let machines = steps.iter().filter(|step| step.group == Group::Machine);
    let names = machines.flat_map(|step| [step.from.clone(), step.to.clone()]);
    let names: BTreeSet<String> = names.collect();
    let named = state.named().iter().map(|one| one.name.as_str());
    let mut own = named.chain(state.owner()).chain([me.as_str()]);
    if !own.any(|name| names.contains(name)) {
        return None;
    }
    Some(Held {
        me: me.clone(),
        owner: me.clone(),
        recorded: me.clone(),
        doubt: Doubt {
            now: me.clone(),
            ends: Vec::new(),
            names,
            renamed: true,
            taken_by: None,
            lost: None,
        },
        called_anew: false,
        unfit: None,
        has_section: Group::Machine.has(&ctx.config, me),
        named: ctx.machine_explicit,
        sync_first: false,
        agent_named: false,
        choices: Vec::new(),
        copied: None,
        unclear: Some(question(ctx, steps)),
    })
}

fn held_as(ctx: &Ctx, state: &State, me: &String) -> Option<Held> {
    let found = renames::found(ctx.sys, &ctx.repo);
    if let Some(held) = unclear(ctx, state, (me, &found.unclear)) {
        return Some(held);
    }
    let notes = found.counting;
    let doubt = who::in_doubt(state, &notes, me).or_else(|| not_plain(ctx, state, me))?;
    let has = |name: &String| Group::Machine.has(&ctx.config, name);
    let has_section = has(me);
    let mut choices = vec![doubt.now.clone()];
    let others = doubt.ends.iter().filter(|end| **end != doubt.now);
    choices.extend(others.cloned());
    if choices.iter().any(has) {
        choices.retain(has);
    } else if has_section {
        choices.truncate(1);
    } else {
        return None;
    }
    let still = |owner| who::still_called(state.named(), &notes, owner);
    let known = state.owner().map(still);
    let is_back = |owner: &str| state.owner() == Some(me) && owner == doubt.now;
    let known = known.filter(|owner| doubt.names.contains(*owner) && !is_back(owner));
    let owner = known.unwrap_or(me).to_string();
    for name in [me, &owner] {
        if has(name) && !choices.contains(name) {
            choices.push(name.clone());
        }
    }
    choices.sort_by_key(|name| !has(name));
    choices.truncate(MOST_NAMES);
    let copied = copied(ctx, state).map(|copy| copy.after_a_rename(&owner));
    Some(Held {
        me: me.clone(),
        recorded: state.owner().unwrap_or(&owner).to_string(),
        owner,
        doubt,
        called_anew: false,
        unfit: None,
        has_section,
        named: ctx.machine_explicit,
        sync_first: false,
        agent_named: copied.is_some() && crate::agent::installed_machine(ctx).is_some(),
        choices,
        copied,
        unclear: None,
    })
}

pub fn new_name(ctx: &Ctx) -> Option<String> {
    let state = State::load(ctx.sys, &ctx.state_path).ok()?;
    called_anew(ctx, &state).map(|held| held.me)
}

pub fn belongs_to_another(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    let me = ctx.machine.as_str();
    let owner = state.owner().filter(|_| ctx.machine_explicit)?;
    let notes = renames::here(ctx);
    let owner = who::still_called(state.named(), &notes, owner);
    if owner == me {
        return None;
    }
    Some(ui::Failure {
        what: format!(
            "what heimr remembers on this Mac belongs to {owner}, so it changes nothing as {me}"
        ),
        why: vec![
            "without --machine and HEIMR_MACHINE, heimr uses the name of this Mac".into(),
            format!("if this Mac is {me} now, the command below takes the name here"),
        ],
        commands: vec![follow_command(owner, me)],
    })
}

fn agent_of_another(agent: &str, owner: &str) -> ui::Failure {
    ui::Failure {
        what: format!(
            "the agent on this Mac still uses the name {agent}, and what heimr remembers here belongs to {owner}"
        ),
        why: vec![format!(
            "it sends no report and answers no request until the command gives it the name {owner}"
        )],
        commands: vec![format!(
            "heimr --machine {} agent install",
            shell_quote(owner)
        )],
    }
}

pub(super) fn speaks_for_another(ctx: &Ctx, state: &State) -> Option<ui::Failure> {
    let another = belongs_to_another(ctx, state)?;
    let owner = who::still_called(state.named(), &renames::here(ctx), state.owner()?);
    Some(match Group::Machine.has(&ctx.config, owner) {
        true => agent_of_another(&ctx.machine, owner),
        false => another,
    })
}

pub fn leftover_agent(ctx: &Ctx) -> Option<ui::Failure> {
    agent_left_behind(ctx).filter(|_| !ctx.has_no_section())
}

pub fn agent_left_behind(ctx: &Ctx) -> Option<ui::Failure> {
    let agent = crate::agent::installed_machine(ctx)?;
    let left = agent != ctx.machine && super::local::is_for(ctx, &ctx.machine);
    left.then(|| agent_of_another(&agent, &ctx.machine))
}

pub(crate) fn refuse_while_held<'n>(
    ctx: &Ctx,
    names: impl IntoIterator<Item = &'n str>,
) -> Result<bool> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let as_owner = || {
        let held = held_as(ctx, &state, &state.owner()?.to_string())?;
        (!held.doubt.names.contains(&ctx.machine)).then_some(held)
    };
    let Some(held) = held_as(ctx, &state, &ctx.machine).or_else(as_owner) else {
        return Ok(false);
    };
    let touches = names.into_iter().any(|n| held.doubt.names.contains(n));
    if touches {
        ui::failure(&held.failure());
    }
    Ok(touches)
}

pub(super) fn keep_command(old: &str, new: &str) -> String {
    named_command("heimr machine rename", &[old, new], " --keep")
}

impl Held {
    pub fn has_section(&self) -> bool {
        self.has_section || self.called_anew
    }

    pub fn if_taken_by_another(&self) -> Option<String> {
        let one = self.unclear.is_none() && self.has_one_way_on();
        one.then(|| {
            format!(
                "if another Mac took the name {}, heimr apply shows the way on",
                self.choices[0]
            )
        })
    }

    pub fn new_name(&self) -> Option<&str> {
        self.called_anew.then_some(&self.me)
    }

    fn told(&self, mac: &str) -> String {
        if self.called_anew {
            return format!(
                "macOS calls {mac} {} now, and heimr knows it as {}",
                self.me, self.owner
            );
        }
        let header = |name: &str| Group::Machine.header(name);
        let before = self.choices.iter().find(|name| **name == self.doubt.now);
        let (me, now) = (header(&self.me), before.unwrap_or(&self.choices[0]));
        if let Some(other) = self.doubt.taken_by.as_ref().filter(|_| self.me == *now) {
            let other = header(other);
            return format!("{other} was renamed to {me}, so heimr cannot determine whether that section is still for {mac}");
        }
        if let Some(name) = &self.doubt.lost {
            return format!("the repository does not show plainly whether the rename to {} holds, so heimr cannot determine which name {mac} has", header(name));
        }
        if self.me == *now {
            let between = header(self.other_name());
            return format!("{me} was renamed to {between} and back, so heimr cannot determine whether it is still for {mac}");
        }
        if self.owner == *now {
            let gone = match self.has_section {
                true => "is for another one now",
                false => "no longer exists",
            };
            return format!("{mac} took the name {now} after a rename, and {me} {gone}");
        }
        let (old, now) = (header(&self.owner), header(now));
        if !self.doubt.renamed {
            return format!("the rename to {me} was reverted, and {mac} was {now} before");
        }
        let since = match (self.has_section, self.me == self.owner) {
            (false, _) => format!("{mac} still uses the old name"),
            (true, true) => format!(
                "there is a {old} again, so heimr cannot determine which of the two is for {mac}"
            ),
            (true, false) => {
                format!("{mac} uses {me} here, so heimr cannot determine which one is for it")
            }
        };
        format!("{old} was renamed to {now}, and {since}")
    }

    fn other_name(&self) -> &str {
        let names = self.doubt.taken_by.iter().chain(&self.doubt.names);
        let mut others = names.filter(|name| **name != self.me);
        others.next().unwrap_or(&self.me)
    }

    fn command(&self, name: &str) -> String {
        if self.called_anew && name == self.owner {
            return follow_command(&self.me, name);
        }
        if self.called_anew && !self.has_section {
            return named_command("heimr machine rename", &[&self.owner, name], "");
        }
        if name != self.owner {
            return follow_command(&self.owner, name);
        }
        match (self.choices[0] == self.owner, self.me == self.owner) {
            (true, false) => follow_command(&self.me, name),
            (true, true) if self.recorded != name => follow_command(&self.recorded, name),
            (true, true) => keep_command(name, self.other_name()),
            _ => keep_command(name, &self.choices[0]),
        }
    }

    fn has_one_way_on(&self) -> bool {
        !self.has_section() && self.choices.len() == 1 && self.copied.is_none()
    }

    fn for_a_copy(&self) -> Vec<String> {
        let Some(copy) = self.copied.as_ref().filter(|copy| copy.unfit.is_none()) else {
            return Vec::new();
        };
        if copy.has_section {
            return vec![follow_command(&self.owner, &copy.name)];
        }
        let named = format!("heimr --machine {}", shell_quote(&copy.name));
        let agent = self.agent_named.then(|| format!("{named} agent install"));
        let capture = format!("{named} capture --to here");
        std::iter::once(capture).chain(agent).collect()
    }

    fn for_the_same(&self) -> Vec<(String, String)> {
        let taken = |name: &String| {
            let copy = self.copied.as_ref().filter(|copy| copy.has_section);
            copy.is_some_and(|copy| copy.name == *name)
        };
        let names = self.choices.iter().filter(|name| !taken(name));
        let ways = names.map(|name| {
            let when = match (&self.copied, *name == self.owner) {
                (None, _) => format!("if this Mac is {name}"),
                (_, true) => format!("if this Mac replaces {name} and keeps that name"),
                _ => format!(
                    "if this Mac replaces {} and is {name} from now on",
                    self.owner
                ),
            };
            (self.command(name), when)
        });
        ways.collect()
    }

    pub fn ways_on(&self) -> Vec<(String, String)> {
        if self.unclear.is_some() {
            let settles = "shows how to settle a rename that heimr is not sure about";
            return vec![("heimr commit".into(), settles.into())];
        }
        if self.has_one_way_on() {
            let takes = format!("takes the name {} on this Mac", self.choices[0]);
            return vec![(self.follow(), takes)];
        }
        let copy = self.for_a_copy().into_iter();
        copy.map(|command| (command, "if this Mac is a copy".to_string()))
            .chain(self.for_the_same())
            .collect()
    }

    fn follow(&self) -> String {
        self.command(&self.choices[0])
    }

    pub fn note(&self) -> String {
        if let Some(asked) = &self.unclear {
            return format!("{}; `heimr commit` shows what to do", asked.told);
        }
        let told = self.told("this Mac");
        if self.has_one_way_on() {
            return format!(
                "{told}; `{}` takes the name {}",
                self.follow(),
                self.choices[0]
            );
        }
        let copy = self.for_a_copy();
        let copy = (!copy.is_empty())
            .then(|| format!("`{}` if this Mac is a copy", copy.join("` and then `")));
        let same = self.for_the_same().into_iter();
        let same = same.map(|(command, when)| format!("`{command}` {when}"));
        let ways: Vec<String> = copy.into_iter().chain(same).collect();
        let told = match &self.copied {
            Some(_) => format!("{}; {told}", on_other_hardware(&self.owner)),
            None => told,
        };
        format!("{told}; {}", ways.join(", or "))
    }

    pub fn note_from_afar(&self) -> String {
        if let Some(asked) = &self.unclear {
            return format!("{}; `heimr commit` there shows what to do", asked.told);
        }
        let told = self.told("the agent's Mac");
        if self.has_one_way_on() {
            return format!("{told}; `{}` there takes the name {}; if another Mac took that name, heimr apply there shows the way on", self.follow(), self.choices[0]);
        }
        let ways = self
            .choices
            .iter()
            .zip(["there if", "if", "if", "if", "if"]);
        let ways: Vec<String> = ways
            .map(|(name, when)| format!("`{}` {when} it is {name}", self.command(name)))
            .collect();
        let first = match self.sync_first {
            true => "`heimr sync` there first, and then ",
            false => "",
        };
        format!("{told}; run {first}{}", ways.join(", or "))
    }

    pub fn other_layer(&self) -> Option<String> {
        let layer = shell_quote(&format!("machine:{}", self.me));
        (self.has_section && self.named && self.choices.first() == Some(&self.owner)).then(|| {
            format!(
                "to write into {} from this Mac, leave out --machine and add --to {layer}",
                Group::Machine.header(&self.me)
            )
        })
    }

    fn another(&self) -> String {
        let add = format!("heimr machine add {}", quoted_names(&[&self.me]));
        let keep = keep_command(&self.me, &self.choices[0]);
        format!("if another Mac took the name {}, {add} gives this one a section of its own again, and {keep} settles it then", self.choices[0])
    }

    fn failure_of_a_copy(&self, copy: &Copied) -> ui::Failure {
        let sync = self.sync_first.then(|| "heimr sync".to_string());
        let own = self.for_a_copy();
        let place = |at: usize| PLACES[at + usize::from(self.sync_first)];
        let gets = match &copy.unfit {
            Some(why) => format!(
                "if this Mac is a copy, change its name in System Settings first, because {why}"
            ),
            None => {
                let run = match own.len() {
                    2 => format!("the {} and then the {} one", place(0), place(1)),
                    _ => format!("the {} one", place(0)),
                };
                let gets = match copy.has_section {
                    true => format!("uses {} then", Group::Machine.header(&copy.name)),
                    false => "gets a section of its own".to_string(),
                };
                format!(
                    "run {run} if this Mac is a copy; it {gets}, and the original keeps its section")
            }
        };
        let same = self.for_the_same();
        let is_the_only = own.is_empty() && same.len() == 1 && sync.is_none();
        let ways = same.iter().enumerate();
        let ways: Vec<String> = ways
            .map(|(at, (_, when))| match is_the_only {
                true => format!("the command {when}"),
                false => format!("the {} one {when}", place(own.len() + at)),
            })
            .collect();
        let why = [on_other_hardware(&self.owner), self.told("this Mac")];
        let why = why
            .into_iter()
            .chain(sync.as_ref().map(|_| SYNC_FIRST.into()));
        ui::Failure {
            what: "heimr changes nothing on this Mac until it knows its section".into(),
            why: why
                .chain([gets, format!("run {}", ways.join(", or "))])
                .collect(),
            commands: sync
                .into_iter()
                .chain(own)
                .chain(same.into_iter().map(|(command, _)| command))
                .collect(),
        }
    }

    fn leads_back(&self) -> bool {
        self.doubt.lost.is_some() && self.has_one_way_on() && self.choices[0] == self.doubt.now
    }

    fn failure_when_it_leads_back(&self) -> ui::Failure {
        let before = &self.choices[0];
        let section = Group::Machine.header(before);
        ui::Failure {
            what: "heimr changes nothing on this Mac until it knows its section".into(),
            why: vec![
                self.told("this Mac"),
                format!("run the first one if {section} is still the section of this Mac, for example because the rename was reverted"),
                format!("run the second and then the third one if {section} is for another Mac now; they give this one a section of its own again"),
            ],
            commands: vec![
                self.follow(),
                format!("heimr machine add {}", quoted_names(&[&self.me])),
                keep_command(&self.me, before),
            ],
        }
    }

    fn own_section(&self) -> String {
        let named = format!("heimr --machine {}", shell_quote(&self.me));
        let capture = format!("`{named} capture --to here` gives it a section of its own");
        match self.agent_named {
            true => {
                format!("{capture}, and then `{named} agent install` gives its agent that name")
            }
            false => capture,
        }
    }

    pub fn failure(&self) -> ui::Failure {
        if let Some(asked) = &self.unclear {
            return ui::Failure {
                what: "heimr changes nothing on this Mac until it is clear whether a rename still holds"
                    .into(),
                why: [vec![asked.told.clone()], asked.ways.clone()].concat(),
                commands: Vec::new(),
            };
        }
        if let Some(copy) = &self.copied {
            return self.failure_of_a_copy(copy);
        }
        if self.leads_back() {
            return self.failure_when_it_leads_back();
        }
        let places = PLACES.iter().skip(usize::from(self.sync_first));
        let ways = self.choices.iter().zip(places);
        let ways: Vec<String> = ways
            .map(|(name, place)| format!("the {place} one if this Mac is {name}"))
            .collect();
        let run = format!("run {}", ways.join(", or "));
        let command = if self.sync_first {
            "second one"
        } else {
            "command"
        };
        let (until, why) = match self.has_section() {
            true if ways.len() == 1 => (
                "knows its section",
                vec![format!(
                    "run the {command} if this Mac is {}",
                    self.choices[0]
                )],
            ),
            true => ("knows its section", vec![run]),
            false if ways.len() == 1 => ("has its new name", vec![self.another()]),
            false => ("has its new name", vec![run, self.another()]),
        };
        let copy = (self.called_anew && !self.has_section).then(|| match &self.unfit {
            Some(why) => format!("{why}; for a name of its own, change the one in System Settings"),
            None => format!(
                "if it is another Mac to which only the files of {} were copied, {}",
                self.owner,
                self.own_section()
            ),
        });
        let sync_command = self.sync_first.then(|| "heimr sync".to_string());
        let sync = self.sync_first.then(|| SYNC_FIRST.to_string());
        ui::Failure {
            what: format!("heimr changes nothing on this Mac until it {until}"),
            why: [self.told("this Mac")]
                .into_iter()
                .chain(sync)
                .chain(why)
                .chain(copy)
                .collect(),
            commands: sync_command
                .into_iter()
                .chain(self.choices.iter().map(|name| self.command(name)))
                .collect(),
        }
    }
}
