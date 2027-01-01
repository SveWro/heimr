use super::folders::{self, places_in};
use super::renames::{self, at, end_of, here, Renamed};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::names::Group;
use crate::output::shell_quote;
use crate::repo;
use crate::state::State;
use crate::ui;
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeSet;

fn new_files(ctx: &Ctx, step: &Renamed) -> Vec<String> {
    let places = places_in(&ctx.config, &step.group.layer(&step.from));
    repo::new_below(ctx, &places)
}

struct Open {
    steps: Vec<(usize, Renamed)>,
    can_remember: bool,
}

impl Open {
    fn of(ctx: &Ctx, all: &[Renamed]) -> Open {
        let state = State::load(ctx.sys, &ctx.state_path);
        let known = state.as_ref().ok();
        let owner = known.and_then(State::owner);
        let is_own = |step: &Renamed| {
            let me = [Some(ctx.machine.as_str()), owner];
            step.group == Group::Machine && me.contains(&Some(&step.from))
        };
        let is_open = |step: &Renamed| known.is_none_or(|s| !s.has_no_files_since(&step.id));
        let steps = all.iter().cloned().enumerate();
        Open {
            steps: steps
                .filter(|(_, step)| is_open(step) && !is_own(step))
                .collect(),
            can_remember: known.is_some(),
        }
    }

    fn remember(&self, ctx: &Ctx) {
        let ids = self.steps.iter().map(|(_, step)| step.id.clone());
        let ids: BTreeSet<String> = ids.collect();
        if ids.is_empty() || !self.can_remember {
            return;
        }
        if let Err(e) = State::note_without_files(ctx.sys, &ctx.state_path, ids) {
            ui::warn(&format!(
                "that nothing is left under an old name could not be remembered: {e:#}"
            ));
        }
    }
}

pub fn settle_without_files(ctx: &Ctx) {
    let mut open = Open::of(ctx, &here(ctx));
    open.steps
        .retain(|(_, step)| new_files(ctx, step).is_empty());
    open.remember(ctx);
}

struct Left {
    end: String,
    files: Vec<String>,
    is_gone: bool,
}

fn by_hand(ctx: &Ctx, files: &[String], about: &str) -> String {
    let git = format!("git -C {}", shell_quote(&ctx.repo.to_string_lossy()));
    let named: Vec<String> = files.iter().map(|file| shell_quote(file)).collect();
    let named = named.join(" ");
    let commit = match repo::merging(ctx) {
        true => "commit --no-edit".to_string(),
        false => format!("commit -m {} -- {named}", shell_quote(about)),
    };
    format!("`{git} add -f -- {named}` and `{git} {commit}`")
}

fn taken_away(ctx: &Ctx, files: &[String]) -> String {
    let named: Vec<&str> = files.iter().map(String::as_str).collect();
    let listed = [&["ls-files", "--cached", "--"], &named[..]].concat();
    let staged = folders::git(ctx, &listed).map_or(0, |out| out.stdout_str().lines().count());
    if staged < files.len() {
        return format!("delete {}", files.join(" and "));
    }
    let repo = shell_quote(&ctx.repo.to_string_lossy());
    format!("run `git -C {repo} rm -q -f -- {}`", files.join(" "))
}

impl Left {
    fn failure(&self, ctx: &Ctx, (step, undone): (&Renamed, &str)) -> anyhow::Error {
        let (old, new) = (step.group.header(&step.from), step.group.header(&self.end));
        let after = places_in(&ctx.config, &step.group.layer(&self.end)).join(" or ");
        let files = crate::agent::listing(&self.files);
        if !step.group.has(&ctx.config, &step.from) {
            let lie = if self.files.len() == 1 { "lies" } else { "lie" };
            return anyhow!(
                "{old} was renamed to {new}, and {files} {lie} under the old name still, so {undone}\nmove what belongs to {new} to {after}, or remove it from the repository"
            );
        }
        let commands = by_hand(ctx, &self.files, &format!("Files for {}", step.from));
        if self.is_gone {
            return anyhow!(
                "{old} was renamed to {new}, which was removed since, and there is a {old} again, so heimr cannot determine whether {files} should go to it, and {undone}\nremove what was for the old one from the repository\ncommit what is for the new {old} with {commands}"
            );
        }
        anyhow!(
            "{old} was renamed to {new}, and there is a {old} again, so heimr cannot determine to which of the two {files} should go, and {undone}\nmove what belongs to {new} to {after}\ncommit what is for the new {old} with {commands}"
        )
    }
}

fn came_since(ctx: &Ctx, step: &Renamed, end: &str) -> Vec<String> {
    let [old, new] = [&step.from, end].map(|name| places_in(&ctx.config, &step.group.layer(name)));
    let is_there = |file: &str| ctx.sys.exists(&ctx.repo.join(file));
    let said = |args: &[&str]| {
        let out = folders::git(ctx, args).map(|out| out.stdout_str().to_string());
        out.unwrap_or_default()
    };
    let mut came = Vec::new();
    for (from, to) in old.iter().zip(&new) {
        let known = said(&["ls-tree", "-r", "-z", "--name-only", "HEAD", "--", from]);
        let changed = [
            "diff",
            "--name-only",
            "--relative",
            "-z",
            "HEAD",
            "--",
            from,
        ];
        let changed = said(&changed);
        let as_it_came = |file: &str| is_there(file) && !changed.split('\0').any(|c| c == file);
        let files = known.split('\0').filter(|file| {
            let own = file.strip_prefix(from.as_str());
            own.is_some_and(|own| as_it_came(file) && !is_there(&format!("{to}{own}")))
        });
        came.extend(files.map(String::from));
    }
    came
}

type Asked<'a> = (&'a dyn Fn(&Renamed) -> bool, &'a str);

fn refuse_what_came_since(
    ctx: &Ctx,
    [all, committed]: [&[Renamed]; 2],
    (is_asked, undone): Asked,
) -> Result<()> {
    for (place, step) in all.iter().enumerate() {
        let end = end_of(all, place);
        if !is_asked(step) || committed.contains(step) || end == step.from {
            continue;
        }
        let files = came_since(ctx, step, &end);
        if files.is_empty() {
            continue;
        }
        let (old, new) = (step.group.header(&step.from), step.group.header(&end));
        let files = crate::agent::listing(&files);
        let after = places_in(&ctx.config, &step.group.layer(&end)).join(" or ");
        bail!("{old} was renamed to {new} here, and {files} came in under the old name since, so {undone}\nmove {files} to {after}");
    }
    Ok(())
}

pub(super) struct Question {
    pub told: String,
    pub ways: Vec<String>,
}

pub(super) fn question(ctx: &Ctx, steps: &[Renamed]) -> Question {
    let step = &steps[0];
    let (old, new) = (step.group.header(&step.from), step.group.header(&step.to));
    let files = steps.iter().map(|step| renames::file_of(&step.id));
    let files: Vec<String> = files.collect();
    let git = format!("git -C {}", shell_quote(&ctx.repo.to_string_lossy()));
    let [back, gone] =
        [&step.from, &step.to].map(|name| places_in(&ctx.config, &step.group.layer(name)));
    let own = match step.group.has(&ctx.config, &step.to) {
        true => Vec::new(),
        false => repo::new_below(ctx, &gone),
    };
    let moves = match own.is_empty() {
        true => String::new(),
        false => format!(
            "move what {old} needs from {} to {}, ",
            crate::agent::listing(&own),
            back.join(" or ")
        ),
    };
    let mut ways = vec![
        format!("if the rename lies in a stash, restore it with `{git} stash pop` first"),
        format!(
            "if it was reverted, {moves}{} and run the command again",
            taken_away(ctx, &files)
        ),
    ];
    if ends_have_sections(ctx, steps) {
        ways.push(format!(
            "if it holds, for example because {old} is for another one now, keep it with {}",
            by_hand(ctx, &files, "rename")
        ));
    }
    Question {
        told: format!("{old} was renamed to {new} here, and {CONFIG_FILE} does not show plainly whether that still holds"),
        ways,
    }
}

fn ends_have_sections(ctx: &Ctx, steps: &[Renamed]) -> bool {
    steps.iter().enumerate().all(|(at, step)| {
        let goes_on = |later: &Renamed| later.group == step.group && later.from == step.to;
        steps[at + 1..].iter().any(goes_on) || step.group.has(&ctx.config, &step.to)
    })
}

pub(super) fn refuse_unclear(
    ctx: &Ctx,
    about: Option<(Group, (&str, &str))>,
    undone: &str,
) -> Result<()> {
    let steps = renames::found(ctx.sys, &ctx.repo).unclear;
    let is_asked = |step: &Renamed| {
        about.is_none_or(|(group, (old, new))| {
            let names = [step.from.as_str(), step.to.as_str()];
            step.group == group && (names.contains(&old) || names.contains(&new))
        })
    };
    if !steps.iter().any(is_asked) {
        return Ok(());
    }
    let asked = question(ctx, &steps);
    bail!("{}, so {undone}\n{}", asked.told, asked.ways.join("\n"));
}

pub(crate) fn refuse_files_of_an_old_name(ctx: &Ctx) -> Result<()> {
    refuse_unclear(ctx, None, "nothing was committed")?;
    refuse_files_in_doubt(ctx, (&|_| true, "nothing was committed"))
}

pub(super) fn refuse_to_move_files(ctx: &Ctx, group: Group, name: &str) -> Result<()> {
    let is_asked = |step: &Renamed| step.group == group && step.from == name;
    refuse_files_in_doubt(ctx, (&is_asked, "nothing was changed"))
}

fn refuse_files_in_doubt(ctx: &Ctx, (is_asked, undone): Asked) -> Result<()> {
    let all = here(ctx);
    if all.is_empty() {
        return Ok(());
    }
    let committed = ["HEAD", "MERGE_HEAD"].map(|rev| at(ctx, rev)).concat();
    refuse_what_came_since(ctx, [&all, &committed], (is_asked, undone))?;
    let mut open = Open::of(ctx, &all);
    open.steps.retain(|(_, step)| is_asked(step));
    let mut left = Vec::new();
    open.steps.retain(|(place, step)| {
        if !committed.contains(step) {
            return true;
        }
        let files = new_files(ctx, step);
        let settled = files.is_empty();
        if !settled {
            left.push((*place, files));
        }
        settled
    });
    open.remember(ctx);
    for (place, files) in left {
        let (step, end) = (&all[place], end_of(&all, place));
        let is_gone = !step.group.has(&ctx.config, &end);
        let is_there = step.group.has(&ctx.config, &step.from);
        if (is_gone && !is_there) || end == step.from {
            continue;
        }
        let left = Left {
            end,
            files,
            is_gone,
        };
        return Err(left.failure(ctx, (step, undone)));
    }
    Ok(())
}
