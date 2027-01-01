use super::*;
use crate::agent::LastRun;
use crate::commands::undo::TOOK_BACK;
use crate::remote::Mode;
use std::cell::RefCell;

pub enum Way {
    Repository(u64),
    Direct(direct::How),
}

pub struct Wish {
    pub way: Way,
    pub yes: bool,
    pub further: bool,
    pub again: String,
}

type Found = Result<LastRun, Stays>;

enum Stays {
    Nothing(String),
    Problem(String),
}

fn too_old(m: &str, r: &Report) -> String {
    let has = remote::heimr_there(r);
    format!("{m} runs {has}, which does not support undo from here; update heimr there first, or run heimr undo on that Mac if it has it")
}

fn found_in(m: &str, r: &Report, further: bool) -> Found {
    let problem = |why: String| Err(Stays::Problem(why));
    if remote::stopped(r) {
        return problem(format!(
            "remote control is off on {m}, so it receives no request; heimr remote setup on that Mac switches it on"
        ));
    }
    let Some(last) = &r.undo else {
        return problem(too_old(m, r));
    };
    let mode = r.mode.as_deref().and_then(Mode::parse).unwrap_or(Mode::Off);
    if mode < Mode::Settings {
        return problem(format!(
            "{m} allows mode {}, and undo needs settings",
            mode.name()
        ));
    }
    if let Some(why) = &last.why {
        return problem(format!("{m}: {why}"));
    }
    let Some(at) = last.run else {
        return Err(Stays::Nothing(format!(
            "{m} has no recorded run of heimr apply to revert"
        )));
    };
    if last.asked && further {
        return the_one_before(m, last, at);
    }
    if last.earlier && !further {
        return problem(format!(
            "{m} has reverted its last run already; --further continues with the one before it, from {}",
            agent::local_time(at)
        ));
    }
    Ok(last.clone())
}

fn the_one_before(m: &str, last: &LastRun, at: u64) -> Found {
    let Some(before) = &last.before else {
        return Err(Stays::Nothing(format!(
            "{m} has no recorded run before the one from {}, which it was asked to revert already",
            agent::local_time(at)
        )));
    };
    match &before.why {
        Some(why) => Err(Stays::Problem(format!("{m}: {why}"))),
        None => Ok(before.as_ref().clone()),
    }
}

fn found(m: &str, seen: Option<&Seen>, further: bool) -> Found {
    match seen {
        Some(Seen::Trusted(r)) => found_in(m, r, further),
        Some(Seen::Untrusted(why)) => Err(Stays::Problem(format!(
            "{m} receives no request, because heimr cannot determine which run it would revert: {}",
            ui::as_typed(why, "heimr fleet")
        ))),
        Some(Seen::Renamed(why)) => Err(Stays::Problem(format!("{m} receives no request: {why}"))),
        _ => Err(Stays::Problem(format!(
            "{m} has never reported through the repository, so it receives no request"
        ))),
    }
}

const SHOWN: usize = 12;

fn total(last: &LastRun) -> usize {
    last.total.max(last.changes.len())
}

fn left_of(m: &str, last: &LastRun) -> String {
    let text = format!("{m} was asked to revert that run before, and this is what is left of it");
    match last.before.as_ref().and_then(|before| before.run) {
        Some(at) => format!(
            "{text}; --further continues with the one before it, from {}",
            agent::local_time(at)
        ),
        None => text,
    }
}

fn preview(ready: &BTreeMap<String, LastRun>, packages: bool) {
    let mut table =
        ui::Table::new(&["machine", "run", "started by", "changes"]).align(3, ui::Align::Right);
    for (m, last) in ready {
        table.row(vec![
            m.clone(),
            last.run.map(agent::local_time).unwrap_or_default(),
            last.by.clone(),
            total(last).to_string(),
        ]);
    }
    ui::table(&table);
    for (m, last) in ready {
        ui::mark(Mark::Bullet, &format!("{m} recorded in that run:"));
        for change in last.changes.iter().take(SHOWN) {
            ui::line(&format!("    {}", ui::out().dim(change)));
        }
        let more = total(last).saturating_sub(SHOWN.min(last.changes.len()));
        if more > 0 {
            ui::line(&format!(
                "    {}",
                ui::out().dim(&format!("and {more} more"))
            ));
        }
    }
    for (m, last) in ready.iter().filter(|(_, last)| last.asked) {
        ui::note(&left_of(m, last));
    }
    if !packages && ready.values().any(|last| last.packages) {
        ui::note("packages remain installed; --packages removes them where mode manage allows it");
    }
    ui::note("what changed on a Mac since that run remains, and the answer names it");
}

fn agreed(ctx: &Ctx, only: Option<&str>, count: usize, wish: &Wish) -> Result<bool> {
    if wish.yes {
        return Ok(true);
    }
    if !ctx.sys.person(ctx.interactive) {
        let why = format!(
            "heimr asks before it reverts anything, and {}; needs --yes.",
            ui::no_question()
        );
        confirm_needed(only, "undo", &wish.again, &why);
        return Ok(false);
    }
    ui::blank();
    let question = format!("Revert these runs on {}? y yes, n no", machines(count));
    let answer = ctx.sys.ask(&question, "no")?.unwrap_or_default();
    if ui::is_yes(&answer.to_lowercase()) {
        return Ok(true);
    }
    ui::done(Mark::Skip, "Nothing done.");
    Ok(false)
}

fn look(
    ctx: &Ctx,
    (only, machines): (Option<&str>, &[String]),
    ask: &Ask,
    way: &Way,
) -> Result<Result<remote::Look, i32>> {
    match way {
        Way::Repository(_) => remote::reports(ctx, machines).map(Ok),
        Way::Direct(how) => {
            let plan = Ask {
                command: "plan",
                at: None,
                new: false,
                areas: Vec::new(),
                no_quit: false,
                runs: BTreeMap::new(),
                expires: ask.expires,
                key: ask.key.clone(),
            };
            let to_all = direct::How {
                wait: how.wait,
                rollout: Rollout {
                    parallel: how.rollout.parallel,
                    ..Default::default()
                },
                again: how.again.clone(),
            };
            direct::reports(ctx, only, plan, &to_all)
        }
    }
}

pub fn undo(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    mut ask: Ask,
    wish: Wish,
) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let mut asked = others(ctx, only);
    if asked.is_empty() {
        ui::done(
            Mark::Skip,
            "No other machine to ask; heimr undo runs on this Mac.",
        );
        return Ok(0);
    }
    let look = match look(ctx, (only, &asked), &ask, &wish.way)? {
        Ok(look) => look,
        Err(code) => return Ok(code),
    };
    let mut ready = BTreeMap::new();
    let mut problems = 0;
    if matches!(wish.way, Way::Direct(_)) {
        let all = asked.len();
        asked.retain(|m| look.seen.contains_key(m));
        problems = all - asked.len();
    }
    for m in &asked {
        match found(m, look.seen.get(m), wish.further) {
            Ok(last) => {
                ready.insert(m.clone(), last);
            }
            Err(Stays::Nothing(why)) => ui::note(&why),
            Err(Stays::Problem(why)) => {
                problems += 1;
                ui::mark(Mark::Warn, &why);
            }
        }
    }
    if ready.is_empty() {
        let mark = if problems > 0 { Mark::Warn } else { Mark::Skip };
        ui::done(mark, "Nothing reverted, and no request sent.");
        return Ok(i32::from(problems > 0));
    }
    preview(&ready, ask.areas.iter().any(|a| a == "packages"));
    let runs = ready.iter().map(|(m, last)| (m.as_str(), last.run));
    if let Some(note) = waves::undo_note(ctx, runs) {
        ui::note(&note);
    }
    if !agreed(ctx, only, ready.len(), &wish)? {
        return Ok(2);
    }
    let names: Vec<String> = ready.keys().cloned().collect();
    ask.runs = ready
        .into_iter()
        .filter_map(|(m, last)| Some((m, last.run?)))
        .collect();
    let names = names.join(",");
    let code = match wish.way {
        Way::Repository(wait) => ask_pull(ctx, state, Some(&names), ask, wait)?,
        Way::Direct(how) => direct::ask(ctx, state, Some(&names), ask, how)?,
    };
    Ok(code.max(i32::from(problems > 0)))
}

pub fn over_ssh(
    ctx: &Ctx,
    only: Option<&str>,
    (packages, yes): (bool, bool),
    rollout: Rollout,
) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let removes = if packages { " --packages" } else { "" };
    if !yes {
        return Ok(confirm_needed(
            only,
            "undo",
            &format!(" --ssh{removes}{}", rollout.flags()),
            "Runs heimr undo --yes on every reachable machine; needs --yes.",
        ));
    }
    let ends = RefCell::new(BTreeMap::new());
    let show = |job: &Job, answer: &Output, remote: Remote| {
        ends.borrow_mut().insert(
            job.machine.clone(),
            (took_there(answer), run_named(answer).flatten()),
        );
        undo_show(job, answer, remote);
    };
    let step = Step {
        args: if packages {
            "undo --packages --yes"
        } else {
            "undo --yes"
        },
        at: None,
        outcome: &undo_outcome,
        show: &show,
        before: None,
        root: &Root::Plain,
    };
    let reached = for_each_remote(ctx, only, rollout, &step)?;
    hold_the_rollout_up(ctx, &reached, &ends.into_inner());
    if reached.here {
        ui::blank();
        ui::hint("heimr undo", "reverts the last run on this Mac");
    }
    Ok(undo_summary(&reached))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Took {
    Something,
    Nothing,
    Unknown,
}

fn took_there(answer: &Output) -> Took {
    let said = answer.stdout_str();
    let count = said.lines().map(remote_mark).find_map(|l| {
        let rest = l.strip_prefix(TOOK_BACK)?;
        rest.split(' ').next()?.parse::<usize>().ok()
    });
    let last = told(answer);
    match (answer.code, count) {
        (_, Some(0)) => Took::Nothing,
        (0, None) if undo_outcome(answer) == Remote::Current => Took::Nothing,
        (0, _) | (_, Some(_)) => Took::Something,
        (2 | 127 | 255, None) => Took::Nothing,
        (_, None) if last.starts_with("Nothing undone") => Took::Nothing,
        (_, None) => Took::Unknown,
    }
}

type Ends = BTreeMap<String, (Took, Option<u64>)>;

fn hold_the_rollout_up(ctx: &Ctx, reached: &Reached, ends: &Ends) {
    let mut undone = Vec::new();
    let names: BTreeSet<&String> = ends.keys().chain(&reached.cut).collect();
    for machine in names {
        let (took, run) = ends.get(machine).unwrap_or(&(Took::Unknown, None));
        if *took == Took::Nothing && !reached.cut.contains(machine) {
            continue;
        }
        undone.push(waves::Undone {
            machine,
            run: *run,
            unsure: *took != Took::Something,
        });
    }
    match waves::note_taken_back(ctx, &undone) {
        Ok(None) => {}
        Ok(Some(note)) => ui::note(&note),
        Err(e) => ui::warn(&format!(
            "heimr could not note in the open rollout what was reverted: {e:#}"
        )),
    }
}

fn unknown_there(answer: &Output) -> bool {
    answer.code == 2 && !told(answer).starts_with("Nothing") && answer.stderr.contains("'undo'")
}

fn undo_outcome(answer: &Output) -> Remote {
    match answer.code {
        0 if told(answer).starts_with("Nothing to undo") => Remote::Current,
        0 if told(answer).starts_with("No run of heimr apply") => Remote::Current,
        0 => Remote::Done,
        _ => Remote::Failed,
    }
}

fn undo_show(job: &Job, answer: &Output, remote: Remote) {
    let (m, said) = (&job.machine, told(answer));
    shown_lines(m, answer);
    if remote != Remote::Failed {
        return ui::mark(Mark::Ok, &format!("{m}  {}", ui::out().dim(&said)));
    }
    let why = match answer.code {
        255 => unreachable_why(&job.target, &answer.stderr),
        127 => return failed_on(m, 127, None),
        _ if unknown_there(answer) => {
            "the heimr there does not support undo; update it first".to_string()
        }
        _ if said.is_empty() => remote_error(&answer.stderr),
        _ => said,
    };
    failed_on(m, answer.code, Some(&why));
}

fn undo_summary(reached: &Reached) -> i32 {
    if reached.failed > 0 {
        let text = format!(
            "{} failed, {} reverted.",
            machines(reached.failed),
            reached.done
        );
        ui::done(Mark::Fail, &text);
        return 1;
    }
    if reached.done > 0 {
        ui::done(
            Mark::Ok,
            &format!("Reverted the last run on {}.", machines(reached.done)),
        );
        return 0;
    }
    if reached.current > 0 {
        let text = format!("Nothing to revert on {}.", machines(reached.current));
        ui::done(Mark::Ok, &text);
        return 0;
    }
    ui::done(
        reached.idle_mark(),
        &format!("Nothing reverted; {} skipped.", machines(reached.skipped)),
    );
    reached.idle()
}
