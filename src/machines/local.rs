use super::hardware::is_another_mac;
use super::{past, renames, who};
use crate::agent;
use crate::background;
use crate::commands::{labels_layer, relabel_layer};
use crate::ctx::Ctx;
use crate::names::Group;
use crate::output::shell_quote;
use crate::remote::{self, authorized};
use crate::secrets::seen::Seen;
use crate::state::State;
use crate::ui;
use anyhow::{Context, Result};
use std::path::PathBuf;

pub(super) const BEFORE_HEADLESS: &str = "what heimr headless off brings back";

pub type Names<'a> = (&'a str, &'a str);

struct Job {
    plist: PathBuf,
    content: Vec<u8>,
}

pub struct Local {
    pub state: bool,
    secrets: bool,
    before_headless: bool,
    agent: Option<Job>,
    agent_finds_itself: bool,
    poll: Option<Job>,
    background: bool,
    direct: authorized::Renamed,
    report: bool,
    pub(super) moved: bool,
}

pub(super) fn owner(ctx: &Ctx) -> Result<Option<String>> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let owner = state.owner();
    let notes = renames::here(ctx);
    let owner = owner.map(|owner| who::still_called(state.named(), &notes, owner));
    Ok(owner.map(String::from))
}

pub(crate) fn is_for(ctx: &Ctx, name: &str) -> bool {
    owner(ctx).is_ok_and(|owner| owner.as_deref() == Some(name))
}

pub(crate) fn earlier_owner(ctx: &Ctx) -> Option<String> {
    let state = State::load(ctx.sys, &ctx.state_path).ok()?;
    let (named, notes) = (state.named(), renames::here(ctx));
    let owner = state.owner()?;
    let me = Some(ctx.machine.as_str());
    let is_me = Some(who::still_called(named, &notes, owner)) == me
        || who::goes_by(named, &notes, owner) == me;
    is_me.then(|| owner.to_string())
}

pub(super) fn is_known_as(ctx: &Ctx, (old, new): Names) -> bool {
    State::load(ctx.sys, &ctx.state_path)
        .is_ok_and(|state| who::goes_by(state.named(), &renames::here(ctx), old) == Some(new))
}

fn takes_state(ctx: &Ctx, (old, new): Names, follow: bool) -> Result<bool> {
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let was_told = state.owner() == Some(old);
    let still = |name: &str| ctx.sys.computer_name().is_ok_and(|now| now == name);
    Ok(match owner(ctx)? {
        Some(owner) if owner == new => {
            let settled = is_known_as(ctx, (old, new)) && !is_another_mac(ctx, &state);
            let is_new = still(old) && !settled;
            was_told || is_new || renames::is_open(ctx, new)?
        }
        Some(owner) => owner == old,
        None => follow,
    })
}

pub(super) fn follows_already(ctx: &Ctx, now: &str) -> bool {
    let fleet = remote::load_fleet(ctx);
    let reported = fleet.trusted.contains_key(now) && !fleet.renamed.contains_key(now);
    reported || is_for(ctx, now)
}

pub(super) struct Own {
    pub name: String,
    pub proven: bool,
}

pub(super) fn own_name(ctx: &Ctx, (old, new): Names) -> Option<Own> {
    let known = [
        owner(ctx).ok().flatten(),
        agent::runs_as(ctx),
        remote::load_memo(ctx).published_as,
    ];
    let mut known: Vec<String> = known.into_iter().flatten().collect();
    if known.is_empty() {
        known.push(ctx.machine.clone());
    }
    known.retain(|name| name != old && name != new);
    let became_it =
        |name: &&String| past::went_on_as(ctx, Group::Machine, name).as_deref() == Some(new);
    if let Some(name) = known.iter().find(became_it) {
        return Some(Own {
            name: name.clone(),
            proven: true,
        });
    }
    let of_another =
        !remote::noted_before(ctx, new).is_empty() || remote::trusts(ctx, new).unwrap_or(false);
    let mut gone = known.into_iter().filter(|name| !has_section(ctx, name));
    gone.next().filter(|_| !of_another).map(|name| Own {
        name,
        proven: false,
    })
}

fn has_section(ctx: &Ctx, name: &str) -> bool {
    ctx.config.root.machine.contains_key(name)
}

pub(super) fn left_behind(ctx: &Ctx, names: Names) -> Option<Own> {
    own_name(ctx, names).filter(|own| !has_section(ctx, &own.name))
}

pub fn is_this_mac(ctx: &Ctx, (old, new): Names) -> Result<bool> {
    let owner = owner(ctx)?;
    let another = ctx
        .sys
        .computer_name()
        .is_ok_and(|name| name != ctx.machine && ctx.config.root.machine.contains_key(&name));
    let chosen = !ctx.machine_explicit || (owner.is_none() && !another);
    let open = owner.is_none() || owner.as_deref() == Some(new);
    Ok([(old, true), (new, open)].into_iter().any(|(name, open)| {
        let runs_as = || agent::named(ctx, &agent::plist_path(ctx), name);
        owner.as_deref() == Some(name)
            || (open && (runs_as() || remote::reported_as(ctx, name)))
            || (chosen && ctx.machine == name)
    }))
}

fn job(ctx: &Ctx, plist: PathBuf, (old, new): Names) -> Result<Option<Job>> {
    if !agent::named(ctx, &plist, old) {
        return Ok(None);
    }
    let content = agent::with_name(ctx, &plist, new)?;
    Ok(Some(Job { plist, content }))
}

impl Local {
    pub fn find(ctx: &Ctx, names: Names, follow: bool) -> Result<Local> {
        let (old, new) = names;
        let layers = (&Group::Machine.layer(old), &Group::Machine.layer(new));
        Ok(Local {
            state: takes_state(ctx, names, follow)?,
            secrets: Seen::open(ctx).names_mac(old),
            before_headless: labels_layer(ctx, layers.0, layers.1)?,
            agent: job(ctx, agent::plist_path(ctx), names)?,
            agent_finds_itself: agent::named(ctx, &agent::plist_path(ctx), new),
            poll: job(ctx, remote::poll_plist(ctx), names)?,
            background: agent::named(ctx, &background::plist_path(), old),
            direct: authorized::renamed(ctx, names)
                .context("the line for direct requests cannot take the new name; `heimr remote direct off` removes it, and then the rename works")?,
            report: remote::reported_as(ctx, old),
            moved: is_another_mac(ctx, &State::load(ctx.sys, &ctx.state_path)?),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.parts().is_empty()
    }

    pub fn parts(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |there: bool, what: &str| {
            if there {
                out.push(what.to_string());
            }
        };
        add(
            self.state || self.secrets,
            "what heimr remembers as in sync",
        );
        add(self.before_headless, BEFORE_HEADLESS);
        add(
            self.direct.lines > 0,
            "the line for direct requests in ~/.ssh/authorized_keys",
        );
        add(self.report, "the report for the controlling Mac");
        add(self.agent.is_some() || self.poll.is_some(), "the agent");
        add(self.background, "the background agent");
        out
    }

    pub fn carry(&self, ctx: &Ctx, names: Names) -> Result<Vec<String>> {
        let (old, new) = names;
        if self.state {
            renames::take_name(ctx, names)?;
        }
        let mut left = Vec::new();
        if self.secrets && !Seen::open(ctx).rename_mac(old, new) {
            left.push("what heimr noted about filled-in passwords still belongs to the old name; `heimr files refresh` notes it again".to_string());
        }
        if self.before_headless {
            relabel_layer(ctx, &Group::Machine.layer(old), &Group::Machine.layer(new))?;
        }
        if self.direct.lines > 0 {
            authorized::put_renamed(ctx, &self.direct)?;
        }
        if self.report {
            match self.moved {
                true => remote::give_up_last_report(ctx)?,
                false => remote::take_back(ctx, old.to_string()),
            }
        }
        left.extend(self.carry_agent(ctx, new)?);
        Ok(left)
    }

    fn carry_agent(&self, ctx: &Ctx, new: &str) -> Result<Vec<String>> {
        let install = format!("heimr --machine {} agent install", shell_quote(new));
        let mut left = Vec::new();
        if let Some(job) = &self.agent {
            ctx.sys.write(&job.plist, &job.content, Some(0o644))?;
        }
        let speaks_anew = self.agent_finds_itself && (self.state || self.report);
        if self.agent.is_some() || speaks_anew {
            if let Err(e) = agent::restart(ctx) {
                left.push(format!(
                    "the agent has the new name, but it did not start again ({e:#}); `{install}` starts it"
                ));
            }
        }
        if let Some(job) = &self.poll {
            if let Err(e) = remote::put_poll(ctx, &job.content) {
                left.push(format!(
                    "the job that looks for requests has the new name, but it did not start again ({e:#}); `{install}` starts it"
                ));
            }
        }
        if self.background {
            left.extend(renew_background(ctx, new, &install)?);
        }
        Ok(left)
    }
}

fn renew_background(ctx: &Ctx, new: &str, install: &str) -> Result<Option<String>> {
    let again = format!(
        "the background agent still has the old name, so it does nothing while nobody is logged in; `{install} --background` in a terminal gives it the new one"
    );
    if !ctx.terminal {
        return Ok(Some(again));
    }
    let mut renamed = Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(new.to_string()),
        Some(ctx.state_path.clone()),
    )?;
    renamed.interactive = ctx.interactive;
    renamed.terminal = ctx.terminal;
    Ok(background::renew(&renamed)?.map(|why| {
        ui::warn(&why);
        again
    }))
}
