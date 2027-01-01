use super::folders::{self, Kept, Move};
use super::held::{keep_command, refuse_while_held};
use super::local::{self, Local, Names, Own};
use super::{count, left, past, renames, saved, warn_about_earlier};
use crate::areas::system::check as system_check;
use crate::commands::{labels_layer, relabel_layer};
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::fleet::waves;
use crate::names::{self, Group};
use crate::output::{named_command, quoted_names, shell_quote};
use crate::remote::leaving;
use crate::state::State;
use crate::ui::{self, Mark};
use crate::{power, projects, remote};
use anyhow::{bail, Result};
use toml_edit::{DocumentMut, Item, Value};

pub struct Rename<'a> {
    pub old: &'a str,
    pub new: &'a str,
    pub yes: bool,
    pub follow: bool,
}

impl<'a> Rename<'a> {
    fn names(&self) -> Names<'a> {
        (self.old, self.new)
    }

    fn command(&self, group: Group) -> String {
        let command = format!("heimr {} rename", group.key());
        let options = if self.follow { FOLLOW } else { "" };
        named_command(&command, &[self.old, self.new], options)
    }
}

const FOLLOW: &str = " --follow";

const PUBLISHES: &str = "publishes the new name; do that before the section is changed again";

pub(crate) fn follow_command(old: &str, new: &str) -> String {
    named_command("heimr machine rename", &[old, new], FOLLOW)
}

pub fn keep(ctx: &Ctx, names: Names) -> Result<i32> {
    let (old, new) = names;
    names::need(&ctx.config, Group::Machine, old)?;
    left::refuse_unclear(ctx, Some((Group::Machine, names)), "nothing was changed")?;
    let state = State::load(ctx.sys, &ctx.state_path)?;
    let known = state.owner().unwrap_or(&ctx.machine);
    if known != old {
        bail!(
            "--keep is for the Mac that continues as {old}, and heimr knows this one as {known}, so nothing was changed\n`{}` gives it the name {old}",
            follow_command(known, old)
        );
    }
    if !renames::leads_to(ctx, names) && !renames::is_open(ctx, old)? {
        bail!("heimr has no note of a rename from {old} to {new}, so there is nothing to decide; `heimr sync` fetches the ones from other Macs");
    }
    renames::take_name(ctx, (old, old))?;
    ui::done(
        Mark::Ok,
        &format!(
            "This Mac keeps the name {old} and uses {}.",
            Group::Machine.header(old)
        ),
    );
    Ok(0)
}

fn refuse_to_leave_files(ctx: &Ctx, (old, new): Names) -> Result<()> {
    if local::owner(ctx)?.as_deref() != Some(old) {
        return Ok(());
    }
    let [before, after] =
        [old, new].map(|name| folders::places_in(&ctx.config, &Group::Machine.layer(name)));
    let files = crate::repo::uncommitted_below(ctx, &before);
    if files.is_empty() {
        return Ok(());
    }
    bail!(
        "{} is for another Mac now, and uncommitted changes are in {}, so nothing was changed\nmove what belongs to this Mac to {} and revert the rest, then run the command again",
        Group::Machine.header(old),
        crate::agent::listing(&files),
        after.join(" or ")
    );
}

struct InRepo {
    doc: Option<DocumentMut>,
    note: Option<renames::Note>,
    config: Config,
    moves: Vec<Move>,
    kept: Vec<Kept>,
    users: Vec<String>,
    waiting: Vec<(String, usize)>,
    taken_again: bool,
}

fn rename_in_lists(doc: &mut DocumentMut, old: &str, new: &str) -> Vec<String> {
    let mut users = Vec::new();
    let Some(machines) = doc.get_mut("machine").and_then(Item::as_table_like_mut) else {
        return users;
    };
    for (machine, item) in machines.iter_mut() {
        let list = item
            .as_table_like_mut()
            .and_then(|t| t.get_mut("profiles"))
            .and_then(Item::as_array_mut);
        let named = list.into_iter().flat_map(|l| l.iter_mut());
        let mut hits = 0;
        for value in named.filter(|v| v.as_str() == Some(old)) {
            let decor = value.decor().clone();
            *value = Value::from(new);
            *value.decor_mut() = decor;
            hits += 1;
        }
        if hits > 0 {
            users.push(machine.get().to_string());
        }
    }
    users
}

pub(crate) fn rename_in(doc: &mut DocumentMut, group: Group, (old, new): Names) -> Vec<String> {
    if let Some(parent) = doc.as_table_mut().get_mut(group.key()) {
        crate::tomlutil::rename_key(parent, old, new);
    }
    match group {
        Group::Machine => {
            system_check::rename_in(doc, old, new);
            Vec::new()
        }
        Group::Profile => rename_in_lists(doc, old, new),
    }
}

fn renamed_doc(ctx: &Ctx, group: Group, names: Names) -> Result<(DocumentMut, Vec<String>)> {
    let mut doc = ctx.load_doc()?;
    let users = rename_in(&mut doc, group, names);
    Ok((doc, users))
}

fn refuse_to_follow(ctx: &Ctx, names: Names) -> Result<()> {
    let (old, new) = names;
    if !Group::Machine.has(&ctx.config, new) && !renames::leads_to(ctx, names) {
        bail!(
            "{CONFIG_FILE} has no {} yet, so there is nothing to follow; `heimr sync` fetches it once the Mac that renamed {old} has pushed",
            Group::Machine.header(new)
        );
    }
    if local::is_this_mac(ctx, names)? {
        let end = renames::went_on_as(ctx, names)?;
        if end.as_deref() == Some(old) {
            let keep = match renames::is_open(ctx, old)? {
                true => format!("\n`{}` settles that", keep_command(old, new)),
                false => String::new(),
            };
            bail!("{old} has its old name again and is not called {new} any more, so nothing was changed{keep}");
        }
        if let Some(end) = end {
            bail!(
                "{old} is now called {end} and not {new}, so nothing was changed\n`{}` takes the name here",
                follow_command(old, &end)
            );
        }
        return Ok(());
    }
    let Some(own) = local::own_name(ctx, names) else {
        bail!(
            "--follow is for the Mac that was called {old}, and heimr knows this one as {}, so nothing was changed; the first name has to be the one this Mac had before the rename",
            ctx.machine
        );
    };
    let when = match own.proven {
        true => String::new(),
        false => format!("if {} was renamed to {new}, ", own.name),
    };
    bail!(
        "--follow is for the Mac that was called {old}, and heimr knows this one as {}, so nothing was changed\n{when}`{}` takes the name here",
        own.name,
        follow_command(&own.name, new)
    );
}

fn is_taken_again(ctx: &Ctx, group: Group, rename: &Rename) -> Result<bool> {
    let names = rename.names();
    let (old, new) = names;
    let both = group == Group::Machine && old != new;
    if !both || !group.has(&ctx.config, old) {
        return Ok(false);
    }
    let is_there = group.has(&ctx.config, new);
    Ok(rename.follow && (is_there || renames::leads_to(ctx, names)))
}

fn was_renamed_already(ctx: &Ctx, group: Group, (old, new): Names) -> bool {
    let notes = renames::here(ctx);
    let last = notes
        .iter()
        .rposition(|note| note.group == group && note.from == old);
    last.is_some_and(|place| renames::end_of(&notes, place) == new)
}

fn both_there(ctx: &Ctx, group: Group, names: Names) -> anyhow::Error {
    let (old, new) = names;
    let what = group.key();
    let (before, after) = (group.header(old), group.header(new));
    let here = group == Group::Machine && local::is_this_mac(ctx, names).unwrap_or(false);
    let follow = if here {
        format!(
            "\nif this Mac was given the name {new} on another Mac and {before} is for a different one now, `{}` moves what heimr keeps here to {new}",
            follow_command(old, new)
        )
    } else {
        String::new()
    };
    if group == Group::Machine && was_renamed_already(ctx, group, names) {
        let trust = match here {
            true => "",
            false => "\n`heimr fleet status` names the command that trusts the renamed Mac under its new name, if this Mac controls it",
        };
        return ui::wrong_use(format!(
            "{before} was renamed to {after} already, and there is a {before} again, so nothing was changed{follow}{trust}"
        ));
    }
    ui::wrong_use(format!(
        "{after} is already in {CONFIG_FILE}{follow}\nif both sections are for the same {what}, for example after a rename on another Mac, give {after} what it needs from {before}; `heimr {what} remove {}` takes the old one out then",
        shell_quote(old)
    ))
}

fn could_be(ctx: &Ctx, rename: &Rename) -> bool {
    let is_computer = |name: String| rename.follow && name == rename.old;
    names::unusable(rename.old).is_none() || ctx.sys.computer_name().is_ok_and(is_computer)
}

fn is_fresh(ctx: &Ctx, group: Group, rename: &Rename, taken_again: bool) -> Result<bool> {
    let names = rename.names();
    let (old, new) = names;
    if old == new {
        return Err(ui::wrong_use(format!("{old} already has that name")));
    }
    if rename.follow {
        refuse_to_follow(ctx, names)?;
    }
    let fresh = group.has(&ctx.config, old) && !taken_again;
    if fresh && group.has(&ctx.config, new) {
        return Err(both_there(ctx, group, names));
    }
    if fresh {
        names::refuse_unusable(&ctx.config, group, new, Some(old))?;
    } else if !(rename.follow || group.has(&ctx.config, new)) || !could_be(ctx, rename) {
        return Err(names::unknown(&ctx.config, group, old));
    }
    Ok(fresh)
}

fn in_repo(ctx: &Ctx, group: Group, rename: &Rename) -> Result<InRepo> {
    let names = rename.names();
    let (old, new) = names;
    if crate::repo::is_git(ctx.sys, &ctx.repo) {
        crate::repo::refuse_half_moved(ctx)?;
    }
    left::refuse_unclear(ctx, Some((group, names)), "nothing was changed")?;
    let taken_again = is_taken_again(ctx, group, rename)?;
    let fresh = is_fresh(ctx, group, rename, taken_again)?;
    if crate::repo::rebasing_in(ctx.sys, &ctx.repo) {
        bail!(
            "a rebase is not finished in this repository, so nothing was changed; finish it with `{}` first",
            crate::repo::finish_rebase(&ctx.repo)
        );
    }
    let layers = (&group.layer(old), &group.layer(new));
    if taken_again {
        refuse_to_leave_files(ctx, names)?;
    }
    if !fresh {
        let (moves, _) = match taken_again {
            true => Default::default(),
            false => folders::moves(ctx, &ctx.config, layers)?,
        };
        return Ok(InRepo {
            doc: None,
            note: None,
            config: ctx.config.clone(),
            moves,
            kept: Vec::new(),
            users: Vec::new(),
            waiting: Vec::new(),
            taken_again,
        });
    }
    left::refuse_to_move_files(ctx, group, old)?;
    let (doc, users) = renamed_doc(ctx, group, names)?;
    let config = ctx.config.beside(&doc.to_string())?;
    if !group.has(&config, new) || group.has(&config, old) {
        bail!(
            "heimr cannot rename {} in {CONFIG_FILE}, so nothing was changed; change the name there by hand and run the command again",
            group.header(old)
        );
    }
    crate::edit::loads_for_every_mac(ctx, &ctx.load_doc()?, &doc)?;
    let (moves, kept) = folders::moves(ctx, &config, layers)?;
    let waiting = folders::waiting(ctx, layers, &moves)?;
    Ok(InRepo {
        note: renames::plan(ctx, group, names, &doc)?,
        doc: Some(doc),
        config,
        moves,
        kept,
        users,
        waiting,
        taken_again,
    })
}

impl InRepo {
    fn is_empty(&self) -> bool {
        self.doc.is_none() && self.moves.is_empty()
    }

    fn rows(&self, group: Group, (old, new): Names) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        if self.doc.is_some() {
            rows.push((
                CONFIG_FILE.to_string(),
                format!("{} becomes {}", group.header(old), group.header(new)),
            ));
        }
        if self.doc.is_some() && group == Group::Machine && self.names_itself(new) {
            rows.push((
                "system".into(),
                format!("computer_name is {new:?} there too"),
            ));
        }
        if !self.users.is_empty() {
            rows.push((
                "profiles".into(),
                format!("changes in the list of {}", self.users.join(", ")),
            ));
        }
        if self.taken_again {
            rows.push((
                CONFIG_FILE.to_string(),
                format!("{} remains, it is for another Mac now", group.header(old)),
            ));
        }
        for (rel, files) in &self.waiting {
            rows.push((
                "files".into(),
                format!(
                    "{rel} already holds {}, and {new} receives them",
                    count(*files)
                ),
            ));
        }
        for step in &self.moves {
            rows.push((
                "files".into(),
                format!("{} moves to {}, {}", step.from, step.to, count(step.files)),
            ));
        }
        for kept in &self.kept {
            let copy = if kept.still_read {
                String::new()
            } else {
                format!("; copy what {new} needs from it")
            };
            rows.push((
                "files".into(),
                format!("{} remains, {}{copy}", kept.rel, kept.why),
            ));
        }
        rows
    }

    fn names_itself(&self, new: &str) -> bool {
        let raw = self.config.root.machine.get(new);
        let name = raw.and_then(|r| r.layer.system.get("computer_name"));
        name.and_then(toml::Value::as_str) == Some(new)
    }

    fn rename_section(&self, ctx: &Ctx) -> Result<()> {
        let Some(doc) = &self.doc else {
            return Ok(());
        };
        let note = self.note.as_ref();
        note.map_or(Ok(()), |note| note.write(ctx))?;
        ctx.save_renamed(doc).or_else(|e| {
            note.map_or(Ok(()), |note| note.take_out(ctx))?;
            Err(e)
        })
    }

    fn move_folders(&self, ctx: &Ctx) -> Result<()> {
        self.moves
            .iter()
            .try_for_each(|step| folders::carry(ctx, step))
    }
}

struct Machine<'a> {
    ctx: &'a Ctx<'a>,
    names: Names<'a>,
    repo: InRepo,
    here: bool,
    local: Option<Local>,
    trust: bool,
    trusted: bool,
    unlock: bool,
    stale_unlock: bool,
    rollout: bool,
    report: bool,
    heimr: leaving::Heimr,
    unread: Option<String>,
    request: Option<(String, u64)>,
    computer: Option<String>,
    called_there: String,
    or_still: Vec<String>,
}

fn called_there(ctx: &Ctx, (old, new): Names, here: bool) -> (String, Vec<String>) {
    let as_it_is = (old.to_string(), Vec::new());
    if here {
        return as_it_is;
    }
    let before = remote::load_fleet(ctx).renamed.remove(old);
    let known = before.filter(|before| !before.ended).map(|b| b.name);
    if let Some(name) = known.filter(|name| name != new) {
        return (name, Vec::new());
    }
    if local::follows_already(ctx, old) {
        return as_it_is;
    }
    let mut noted = remote::noted_before(ctx, old);
    let name = past::committed_name(ctx, old, &noted).unwrap_or(as_it_is.0);
    noted.retain(|before| *before != name && before != new);
    (name, noted)
}

type LeftUnder = (Result<leaving::LastReport>, Option<(String, u64)>);

fn left_under(ctx: &Ctx, old: &str, trust: bool) -> LeftUnder {
    if !trust && !leaving::has_requests(ctx) {
        return (Ok(Default::default()), None);
    }
    let spinner = ui::Spinner::start("Looking for reports and requests under the old name");
    let last = match trust {
        true => leaving::last_report(ctx, old),
        false => Ok(Default::default()),
    };
    let request = leaving::unanswered(ctx, old);
    spinner.stop();
    (last, request)
}

fn refuse_mixed_trust(ctx: &Ctx, (old, new): Names, fresh: bool) -> Result<()> {
    if fresh && remote::knows_another(ctx, old, new)? {
        let what = match remote::trusts(ctx, new)? {
            true => "trusts the report key",
            false => "has notes",
        };
        if !remote::knows_mac(ctx, old)? {
            let (back, remove) = (
                named_command("heimr machine rename", &[new, old], ""),
                named_command("heimr fleet remove", &[new], ""),
            );
            bail!(
                "this Mac {what} of a Mac called {new}, and nothing it keeps is for {old}, so nothing was changed\n`{back}` first, if it is the same Mac and the rename was reverted; what this Mac keeps is for {old} again then\n`{remove}` first, if {new} was another Mac"
            );
        }
        bail!(
            "this Mac still {what} of another Mac that was called {new}, so nothing was changed\n`heimr fleet remove {}` ends that, and then the rename works",
            quoted_names(&[new])
        );
    }
    if let Some(print) = remote::trusts_apart(ctx, old, new)? {
        bail!(
            "this Mac trusts one report key for {old} and another for {new}, so heimr cannot determine which one to keep\n`heimr fleet trust {} {print}` takes the key of {old} for {new}, and then the rename works",
            quoted_names(&[new])
        );
    }
    Ok(())
}

fn machine_plan<'a>(ctx: &'a Ctx<'a>, rename: &Rename<'a>) -> Result<Machine<'a>> {
    let names = rename.names();
    let (old, new) = names;
    let repo = in_repo(ctx, Group::Machine, rename)?;
    let own = !repo.taken_again;
    if own {
        refuse_mixed_trust(ctx, names, repo.doc.is_some())?;
    }
    if let Some(commit) = waves::open_with(ctx, old)?.filter(|_| own) {
        bail!(
            "the rollout of commit {commit} is still open and names {old}, and it could not continue after the commit with the new name, so nothing was changed\n`heimr fleet rollout stop` ends it, and then the rename works"
        );
    }
    let here = local::is_this_mac(ctx, names)?;
    let trust = own && remote::knows_mac(ctx, old)?;
    let local = here
        .then(|| Local::find(ctx, names, rename.follow || own))
        .transpose()?;
    let stale_unlock = repo.doc.is_some() && power::knows_unlock_host(ctx, new)?;
    let (called_there, or_still) = called_there(ctx, names, here);
    let fleet = remote::load_fleet(ctx);
    let reports = trust && fleet.controls(old);
    let asked = (own && !here).then(|| left_under(ctx, old, reports));
    let (last, request) = asked.unwrap_or_else(|| (Ok(Default::default()), None));
    let unread = last.as_ref().err().map(|e| format!("{e:#}"));
    let last = last.unwrap_or_default();
    Ok(Machine {
        ctx,
        names,
        repo,
        here,
        local: local.filter(|l| !l.is_empty()),
        trust,
        trusted: trust && fleet.trusted.contains_key(old),
        unlock: own && power::unlocks(ctx, old, new)?,
        stale_unlock,
        rollout: own && waves::holds(ctx, old)?.is_some(),
        report: last.stopped,
        heimr: last.heimr,
        unread,
        request,
        computer: ctx.sys.computer_name().ok(),
        called_there,
        or_still,
    })
}

impl Machine<'_> {
    fn is_empty(&self) -> bool {
        let kept = self.trust || self.unlock || self.rollout;
        self.repo.is_empty() && self.local.is_none() && !kept
    }

    fn shell_says(&self, name: &str) -> bool {
        self.ctx.sys.env_var("HEIMR_MACHINE").as_deref() == Some(name)
    }

    fn found_by_itself(&self) -> bool {
        self.computer.as_deref() == Some(self.names.1) || self.shell_says(self.names.1)
    }

    fn is_missed_here(&self) -> bool {
        self.here && (!self.found_by_itself() || self.shell_says(self.names.0))
    }

    fn show(&self) {
        let mut rows = self.repo.rows(Group::Machine, self.names);
        if let Some(local) = &self.local {
            rows.push(("this Mac".into(), local.parts().join(", ")));
        }
        rows.extend(self.noted_row());
        if self.unlock {
            rows.push((
                "unlock".into(),
                format!(
                    "the host key {} shows before its disk is unlocked",
                    self.names.0
                ),
            ));
        }
        if self.stale_unlock {
            rows.push((
                "unlock".into(),
                format!(
                    "the host key noted for another Mac that was called {} is deleted",
                    self.names.1
                ),
            ));
        }
        if self.rollout {
            rows.push((
                "rollout".into(),
                "the name in the record of the last one".into(),
            ));
        }
        if self.report {
            let branch = remote::report_branch(self.names.0);
            rows.push((
                "report".into(),
                format!("the last one under the old name is deleted, {branch}"),
            ));
        }
        rows.extend(self.lost_request());
        ui::facts(&rows);
        ui::blank();
        if let Some(why) = &self.unread {
            ui::warn(&leaving::unread(self.names.0, why));
        }
        self.tell_address();
        self.tell_what_the_other_loses();
        if self.repo.doc.is_some() {
            warn_about_earlier(self.ctx, self.names.1, Some(self.names.0));
        }
        if self.here {
            self.tell_name();
        }
        ui::flush_hints();
    }

    fn noted_row(&self) -> Option<(String, String)> {
        let old = self.names.0;
        let open = || {
            leaving::with_open_keys(self.ctx)
                .iter()
                .any(|name| name == old)
        };
        let (what, text) = match self.trust {
            false => return None,
            true if self.trusted => ("trust", format!("the report key trusted for {old} here")),
            true if open() => ("deploy key", format!("the one heimr notes for {old} here")),
            true => ("notes", format!("what heimr noted about {old} here")),
        };
        Some((what.into(), text))
    }

    fn lost_request(&self) -> Option<(String, String)> {
        let (command, until) = self.request.as_ref()?;
        let (old, new) = self.names;
        let what = match self.report {
            true => format!("does not reach {new}; send it again"),
            false => "runs there only until the new name is published; if it has not run by then, send it again".to_string(),
        };
        let until = crate::agent::local_time(*until);
        let text =
            format!("the {command} for {old}, valid until {until}, {what} once {new} has reported");
        Some(("request".into(), text))
    }

    fn tell_address(&self) {
        let (old, new) = self.names;
        if self.repo.doc.is_none() {
            return;
        }
        let before = self.ctx.config.ssh_for(old);
        let after = self.repo.config.ssh_for(new);
        if super::warned_about_address(&self.repo.config, new, before.as_deref()) {
            return;
        }
        if let (Some(before), Some(after)) = (&before, &after) {
            if before != after {
                ui::note(&format!(
                    "a profile makes the SSH address from the name, so heimr will reach it at {after} and no longer at {before}; ssh = {before:?} under {} keeps the old one",
                    Group::Machine.header(new)
                ));
            }
        }
    }

    fn tell_name(&self) {
        let (old, new) = self.names;
        if self.shell_says(old) {
            ui::note(&format!(
                "HEIMR_MACHINE is {old:?} in this shell; change it to {new:?} where the shell sets it"
            ));
        }
        let Some(computer) = self.computer.as_deref().filter(|_| !self.found_by_itself()) else {
            return;
        };
        let known = self.local.as_ref().is_some_and(|local| local.state)
            || local::is_known_as(self.ctx, (computer, new));
        ui::note(&match known {
            true => format!("this Mac still has the name {computer:?}; heimr uses {new} for this repository anyway, and one of the two ways shown at the end makes that its name everywhere"),
            false => format!("this Mac has the name {computer:?}, and heimr finds a section by that name; it will need the name {new:?} in one of the two ways shown at the end"),
        });
    }

    fn others(&self) -> Vec<projects::Naming> {
        if !self.here {
            return Vec::new();
        }
        projects::naming(self.ctx.sys, self.names.0, &self.ctx.repo)
    }

    fn carry(&self) -> Result<Vec<String>> {
        let (ctx, (old, new)) = (self.ctx, self.names);
        self.repo.move_folders(ctx)?;
        let mut left = match &self.local {
            Some(local) => local.carry(ctx, self.names)?,
            None => Vec::new(),
        };
        if self.rollout {
            waves::rename(ctx, old, new)?;
        }
        if self.trust {
            remote::rename_trust(ctx, old, new)?;
        }
        if self.repo.doc.is_some() && !self.here {
            let _ = remote::note_rename(ctx, &self.called_there, (old, new));
        }
        if self.stale_unlock {
            power::forget_unlock_host(ctx, new)?;
        }
        if self.unlock {
            power::rename_unlock_host(ctx, old, new)?;
        }
        if self.report {
            remote::old_report_ended(ctx, new)?;
            let gone =
                leaving::drop_report(ctx, old).and_then(|()| leaving::drop_request(ctx, old));
            left.extend(gone.err().map(|e| {
                format!(
                    "the last report of {old} remains in the repository: {e:#}; `heimr fleet remove {}` tries again",
                    quoted_names(&[old])
                )
            }));
        }
        Ok(left)
    }

    fn publish(&self) -> Vec<(String, String)> {
        if self.repo.is_empty() || !crate::repo::is_git(self.ctx.sys, &self.ctx.repo) {
            return Vec::new();
        }
        let named = if self.here && (self.ctx.machine_explicit || !self.found_by_itself()) {
            format!(" --machine {}", shell_quote(self.names.1))
        } else {
            String::new()
        };
        vec![(format!("heimr{named} commit --push"), PUBLISHES.into())]
    }

    fn steps(&self) -> Vec<(String, String)> {
        let (old, new) = self.names;
        let mut rows = self.publish();
        let by_heimr = system_check::gives_the_name(&self.repo.config, new);
        if self.here && !self.found_by_itself() {
            rows.extend((!by_heimr).then(|| {
                (
                format!("sudo scutil --set ComputerName {}", shell_quote(new)),
                "gives this Mac the new name; System Settings does it too, under General, About"
                    .into(),
            )
            }));
            rows.push((
                format!("export HEIMR_MACHINE={}", shell_quote(new)),
                "instead, in the profile of the shell: the Mac keeps its name and heimr uses the new one".into(),
            ));
        }
        for project in self.others() {
            rows.push((
                format!(
                    "{} machine rename {}",
                    project.command,
                    quoted_names(&[old, new])
                ),
                format!("{} knows this Mac as {old} too", project.name),
            ));
        }
        if self.here && !self.found_by_itself() && by_heimr {
            rows.push((
                format!(
                    "heimr --machine {} apply system computer_name",
                    shell_quote(new)
                ),
                "gives this Mac the new name, from computer_name under [system]".into(),
            ));
        }
        rows
    }

    fn tell_steps(&self) {
        let steps = self.steps();
        if !steps.is_empty() {
            ui::blank();
        }
        ui::next_steps(&steps);
    }

    fn tell_the_way(&self) {
        self.tell_name();
        ui::flush_hints();
        self.tell_steps();
    }

    fn came_from_elsewhere(&self) -> bool {
        self.repo.is_empty() && remote::pushed_names(self.ctx).contains(&self.names.1.to_string())
    }

    fn runs_on_other_hardware(&self) -> bool {
        self.local.as_ref().is_some_and(|local| local.moved)
    }

    fn tell_what_the_other_loses(&self) {
        let (old, new) = self.names;
        let then = match self.repo.doc.is_some() {
            true if self.runs_on_other_hardware() => {
                format!("if {old} is still in use on another Mac, that Mac loses its section")
            }
            false if self.joins_the_original() => {
                format!("if the Mac it ran on is still in use, both continue as {new}")
            }
            _ => return,
        };
        ui::warn(&format!("heimr last ran on other hardware here; {then}"));
    }

    fn joins_the_original(&self) -> bool {
        let goes_on = local::is_for(self.ctx, self.names.1);
        self.runs_on_other_hardware() && (goes_on || renames::leads_to(self.ctx, self.names))
    }

    fn old_mac_goes_on(&self) -> bool {
        let sections = &self.ctx.config.root.machine;
        self.runs_on_other_hardware()
            || (self.repo.is_empty() && sections.contains_key(&self.called_there))
    }

    fn tell_where_it_shows(&self) {
        ui::blank();
        ui::note(&format!(
            "if the change was made on the Mac that controls this one, that Mac shows it as {} in heimr fleet status, once the agent here has run",
            self.names.1
        ));
    }

    fn tell_the_rest(&self) {
        let (old, new) = (self.called_there.as_str(), self.names.1);
        self.tell_steps();
        let mut command = format!("heimr machine rename {}", quoted_names(&[old, new]));
        let there = if old == new {
            return;
        } else if !self.here {
            command = follow_command(old, new);
            match &self.heimr {
                leaving::Heimr::Older(heimr) => format!("{old} runs {heimr}, which does not support heimr machine rename. Once the new name is published, update heimr there first, then run these two:"),
                _ => format!("On {old}, once the new name is published, run these two:"),
            }
        } else if remote::reported_as(self.ctx, new) || self.old_mac_goes_on() {
            return;
        } else if remote::load_grant(self.ctx).is_ok_and(|g| g.is_some()) {
            if self.came_from_elsewhere() {
                self.tell_where_it_shows();
                "If another Mac made the change, run these two on the one that controls this Mac:"
            } else {
                "On the Mac that controls this one, once the new name is published, run these two:"
            }
            .to_string()
        } else {
            return;
        };
        if ui::ui().quiet {
            return;
        }
        ui::blank();
        ui::line(&there);
        ui::line("  heimr sync");
        ui::line(&format!("  {command}"));
        if self.heimr == leaving::Heimr::Unsaid {
            ui::line(&format!(
                "A heimr there that is older than {} has to be updated first; it does not support heimr machine rename.",
                projects::SINCE
            ));
        }
        for earlier in &self.or_still {
            ui::line(&format!(
                "If heimr there still uses the name {earlier}, the second one is this:"
            ));
            ui::line(&format!("  {}", follow_command(earlier, new)));
        }
        if self.trusted && !self.here && !self.report {
            ui::line(&format!(
                "Once {new} has reported here, heimr fleet remove {} deletes the last report under the old name.",
                quoted_names(&[old])
            ));
        }
    }
}

fn already(group: Group, (old, new): Names) -> i32 {
    ui::done(
        Mark::Skip,
        &format!(
            "Nothing is left under the name {old}; {} is in {CONFIG_FILE}.",
            group.header(new)
        ),
    );
    0
}

fn with_a_new_name(name: &str) -> String {
    let command = named_command("heimr machine rename", &[name, "NEW"], FOLLOW);
    match command.rsplit_once(" NEW") {
        Some((start, end)) => format!("{start} <new name>{end}"),
        None => command,
    }
}

fn still_called(own: &Own, (old, new): Names) -> i32 {
    let name = &own.name;
    let command = match own.proven {
        true => follow_command(name, new),
        false => with_a_new_name(name),
    };
    ui::failure(&ui::Failure {
        what: "Nothing changed".into(),
        why: vec![format!(
            "nothing here uses the name {old}; heimr on this Mac still uses the name {name}, and {CONFIG_FILE} has no section of that name"
        )],
        commands: vec![command],
    });
    1
}

pub fn machine(ctx: &Ctx, rename: &Rename) -> Result<i32> {
    let plan = machine_plan(ctx, rename)?;
    let (old, new) = plan.names;
    if plan.repo.doc.is_some() && refuse_while_held(ctx, [old, new])? {
        return Ok(1);
    }
    if plan.is_empty() {
        if let Some(own) = local::left_behind(ctx, plan.names) {
            return Ok(still_called(&own, plan.names));
        }
        if plan.is_missed_here() {
            plan.tell_the_way();
        } else if !plan.repo.taken_again {
            names::refuse_stray(&ctx.config, Group::Machine, old, Some(new))?;
        }
        return Ok(already(Group::Machine, plan.names));
    }
    plan.show();
    let question = format!("Rename {old} to {new}?");
    if !rename.yes && !super::agreed(ctx, &question, &rename.command(Group::Machine))? {
        return Ok(2);
    }
    plan.repo.rename_section(ctx)?;
    let left = plan
        .carry()
        .map_err(|e| unfinished(e, rename, Group::Machine))?;
    for note in &left {
        ui::warn(note);
    }
    plan.tell_the_rest();
    let mark = if left.is_empty() {
        Mark::Ok
    } else {
        Mark::Warn
    };
    ui::done(mark, &format!("{old} is called {new} now."));
    Ok(i32::from(!left.is_empty()))
}

fn unfinished(e: anyhow::Error, rename: &Rename, group: Group) -> anyhow::Error {
    e.context(format!(
        "the rename stopped halfway; `{} --yes` continues where it stopped",
        rename.command(group)
    ))
}

pub fn profile(ctx: &Ctx, rename: &Rename) -> Result<i32> {
    let names = rename.names();
    let (old, new) = names;
    let plan = in_repo(ctx, Group::Profile, rename)?;
    let layers = [old, new].map(|name| Group::Profile.layer(name));
    let before = labels_layer(ctx, &layers[0], &layers[1])?;
    if plan.is_empty() && !before {
        names::refuse_stray(&ctx.config, Group::Profile, old, Some(new))?;
        return Ok(already(Group::Profile, names));
    }
    let mut rows = plan.rows(Group::Profile, names);
    if before {
        rows.push(("this Mac".into(), local::BEFORE_HEADLESS.into()));
    }
    ui::facts(&rows);
    ui::blank();
    let question = format!("Rename the profile {old} to {new}?");
    if !rename.yes && !super::agreed(ctx, &question, &rename.command(Group::Profile))? {
        return Ok(2);
    }
    plan.rename_section(ctx)?;
    plan.move_folders(ctx)
        .and_then(|()| relabel_layer(ctx, &layers[0], &layers[1]))
        .map_err(|e| unfinished(e, rename, Group::Profile))?;
    saved(ctx, PUBLISHES);
    ui::done(Mark::Ok, &format!("The profile {old} is called {new} now."));
    Ok(0)
}
