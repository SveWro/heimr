use crate::agent::{self, Answer, Report};
use crate::commands;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::Status;
use crate::output::{n, shell_quote};
use crate::remote::{self, Ask, Request, Seen, Sent};
use crate::rollout::{self, Halt, Rollout};
use crate::setup;
use crate::state::State;
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::Result;
use std::collections::BTreeMap;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counts {
    pub in_sync: usize,
    pub apply: usize,
    pub capture: usize,
    pub conflict: usize,
    pub new: usize,
    pub unmanaged: usize,
    pub unread: bool,
}

pub fn summarize_json(text: &str) -> Result<Counts> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(text)?;
    let mut c = Counts::default();
    for r in rows {
        if r["unreadable"].as_bool() == Some(true) {
            c.unread = true;
            continue;
        }
        match r["status"].as_str().unwrap_or("") {
            "in_sync" => c.in_sync += 1,
            "apply" => c.apply += 1,
            "capture" => c.capture += 1,
            "conflict" => c.conflict += 1,
            "new" => c.new += 1,
            "unmanaged" => c.unmanaged += 1,
            _ => {}
        }
    }
    Ok(c)
}

fn wanted(only: Option<&str>) -> Option<Vec<&str>> {
    only.map(|s| s.split(',').map(str::trim).collect())
}

pub fn refuse_unknown(ctx: &Ctx, only: Option<&str>) -> Option<i32> {
    let unknown: Vec<String> = wanted(only)?
        .into_iter()
        .filter(|m| !ctx.config.root.machine.contains_key(*m))
        .map(shell_quote)
        .collect();
    if unknown.is_empty() {
        return None;
    }
    let known = ctx.config.machine_names();
    ui::failure(&ui::Failure {
        what: format!(
            "{CONFIG_FILE} has no {} {}",
            if unknown.len() == 1 {
                "machine"
            } else {
                "machines"
            },
            unknown.join(", ")
        ),
        why: vec![if known.is_empty() {
            "it has no [machine] sections; nothing was run".to_string()
        } else {
            format!("it knows {}; nothing was run", known.join(", "))
        }],
        commands: Vec::new(),
    });
    Some(2)
}

pub fn targets(ctx: &Ctx, only: Option<&str>) -> Vec<(String, Option<String>)> {
    let wanted = wanted(only);
    let mut out: Vec<(String, Option<String>)> = ctx
        .config
        .root
        .machine
        .iter()
        .filter(|(m, _)| {
            wanted
                .as_ref()
                .map(|w| w.contains(&m.as_str()))
                .unwrap_or(true)
        })
        .map(|(m, _)| (m.clone(), ctx.config.ssh_for(m)))
        .collect();
    if out.is_empty() {
        out.push((ctx.machine.clone(), None));
    }
    out
}

pub const REMOTE_PATH: &str = "$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin";

pub fn remote_command(ctx: &Ctx, machine: &str, args: &str) -> String {
    let repo = match ctx.repo.strip_prefix(&ctx.home) {
        Ok(rel) if !rel.as_os_str().is_empty() => {
            format!("\"$HOME\"/{}", shell_quote(&rel.to_string_lossy()))
        }
        _ => shell_quote(&ctx.repo.to_string_lossy()),
    };
    let inner = format!(
        "PATH=\"{REMOTE_PATH}:$PATH\"; export PATH; repo={repo}; [ -e \"$repo/{CONFIG_FILE}\" ] || repo=\"$HOME/.config/heimr/repo\"; heimr --repo \"$repo\" --machine {} {args}",
        shell_quote(machine)
    );
    format!("sh -lc {}", shell_quote(&inner))
}

fn unreachable_why(target: &str, stderr: &str) -> String {
    if stderr.contains("Host key verification failed")
        || stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
    {
        return format!(
            "the host key of {target} is not known here or has changed; ssh {target} once in a terminal shows which"
        );
    }
    format!("unreachable: {}", last_line(stderr))
}

pub fn ssh_args<'a>(target: &'a str, remote: &'a str) -> Vec<&'a str> {
    vec![
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=5",
        "-o",
        "StrictHostKeyChecking=yes",
        target,
        "--",
        remote,
    ]
}

fn last_line(text: &str) -> String {
    text.trim()
        .lines()
        .rfind(|l| !l.trim_start().starts_with('('))
        .unwrap_or("")
        .to_string()
}

pub fn remote_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let failed = lines
        .iter()
        .position(|l| l.starts_with("FAIL ") || l.starts_with("× ") || l.starts_with("[x] "));
    let Some(at) = failed else {
        return last_line(stderr);
    };
    let head = lines[at]
        .split_once(' ')
        .map(|(_, rest)| rest.trim())
        .unwrap_or_default();
    let mut parts = vec![head.to_string()];
    for l in &lines[at + 1..] {
        if l.trim().is_empty() {
            break;
        }
        parts.push(l.trim().to_string());
    }
    parts.join("; ")
}

pub fn check_target(target: &str) -> Result<(), String> {
    if target.is_empty() || target.starts_with('-') || target.chars().any(char::is_whitespace) {
        return Err(format!(
            "ssh = {target:?} is not a host; use user@host or an alias from ~/.ssh/config"
        ));
    }
    Ok(())
}

fn counts_from(target: &str, said: &Said) -> Result<Counts, String> {
    match said {
        Ok(o) if o.ok() => {
            summarize_json(&o.stdout_str()).map_err(|e| format!("bad answer: {e}"))
        }
        Ok(o) if o.code == 1 && summarize_json(&o.stdout_str()).is_ok() => {
            summarize_json(&o.stdout_str())
                .map(|c| Counts { unread: true, ..c })
                .map_err(|e| format!("bad answer: {e}"))
        }
        Ok(o) if o.code == 255 => Err(unreachable_why(target, &o.stderr)),
        Ok(o) if o.code == 127 => Err(
            "reached, but heimr is not installed there or not on the PATH (~/.local/bin, ~/.cargo/bin, /opt/homebrew/bin, /usr/local/bin)".into(),
        ),
        Ok(o) => Err(format!(
            "reached, heimr failed (exit {}): {}",
            o.code,
            remote_error(&o.stderr)
        )),
        Err(e) => Err(format!("ssh failed: {e}")),
    }
}

fn counts_table(results: &BTreeMap<String, Result<Counts, String>>) {
    let failing = results
        .values()
        .any(|r| r.as_ref().map_or(true, |c| c.unread));
    let mut headers = vec![
        "machine",
        "in sync",
        "apply",
        "capture",
        "conflict",
        "new",
        "unmanaged",
    ];
    if failing {
        headers.push("problem");
    }
    let mut t = ui::Table::new(&headers);
    for column in 1..7 {
        t = t.align(column, ui::Align::Right);
    }
    for (m, r) in results {
        match r {
            Ok(c) => {
                let mut row = vec![
                    m.clone(),
                    c.in_sync.to_string(),
                    c.apply.to_string(),
                    c.capture.to_string(),
                    c.conflict.to_string(),
                    c.new.to_string(),
                    c.unmanaged.to_string(),
                ];
                if failing {
                    row.push(if c.unread {
                        UNREAD.into()
                    } else {
                        String::new()
                    });
                }
                t.row(row);
            }
            Err(e) => {
                let mut row = vec![m.clone()];
                row.extend(std::iter::repeat_n(String::new(), 6));
                row.push(e.clone());
                t.row(row);
            }
        }
    }
    ui::table(&t);
}

const UNREAD: &str = "some areas could not be read there";

fn print(results: &BTreeMap<String, Result<Counts, String>>, plan: bool) {
    counts_table(results);
    let answered: Vec<&Counts> = results.values().filter_map(|r| r.as_ref().ok()).collect();
    let unaddressed = results
        .values()
        .filter(|r| matches!(r, Err(e) if e.starts_with("no ssh")))
        .count();
    let (mut mark, mut text) = unanswered(results.len(), answered.len(), unaddressed)
        .unwrap_or_else(|| asked_summary(&answered, unaddressed, plan));
    let unread = answered.iter().filter(|c| c.unread).count();
    if unread > 0 {
        text.push_str(&format!(
            " {} left areas out because they could not be read.",
            machines(unread)
        ));
        if mark != Mark::Fail {
            mark = Mark::Warn;
        }
    }
    ui::done(mark, &text);
}

fn asked_summary(answered: &[&Counts], unaddressed: usize, plan: bool) -> (Mark, String) {
    let (mark, mut text) = pending_summary(answered, answered.len(), plan);
    if unaddressed == 0 {
        return (mark, text);
    }
    text.push_str(&format!(
        " {} without an SSH address {} not asked.",
        machines(unaddressed),
        if unaddressed == 1 { "was" } else { "were" }
    ));
    (if mark == Mark::Ok { Mark::Skip } else { mark }, text)
}

fn machines(k: usize) -> String {
    n(k, "machine", "machines")
}

fn unanswered(total: usize, answered: usize, unaddressed: usize) -> Option<(Mark, String)> {
    let silent = total - answered - unaddressed;
    if silent > 0 {
        return Some((
            Mark::Warn,
            format!("{silent} of {} did not answer.", machines(total)),
        ));
    }
    let have = if unaddressed == 1 { "has" } else { "have" };
    if unaddressed > 0 && answered == 0 {
        return Some((
            Mark::Warn,
            format!(
                "{} {have} no SSH address, so no machine was asked.",
                machines(unaddressed)
            ),
        ));
    }
    None
}

fn pending_summary(answered: &[&Counts], total: usize, plan: bool) -> (Mark, String) {
    let pending = |c: &Counts| c.apply + c.conflict + c.new + if plan { 0 } else { c.capture };
    let changes: usize = answered.iter().map(|c| pending(c)).sum();
    let waiting = answered.iter().filter(|c| pending(c) > 0).count();
    let conflicts: usize = answered.iter().map(|c| c.conflict).sum();
    if conflicts > 0 {
        (
            Mark::Warn,
            format!(
                "{} on {}.",
                n(conflicts, "conflict", "conflicts"),
                machines(answered.iter().filter(|c| c.conflict > 0).count())
            ),
        )
    } else if changes > 0 && plan {
        (
            Mark::Step,
            format!(
                "{} pending on {}.",
                n(changes, "change", "changes"),
                machines(waiting)
            ),
        )
    } else if changes > 0 {
        (
            Mark::Step,
            format!(
                "{} on {}.",
                n(changes, "entry differs", "entries differ"),
                machines(waiting)
            ),
        )
    } else if plan {
        (
            Mark::Ok,
            format!("Nothing to apply on {}.", machines(total)),
        )
    } else {
        (Mark::Ok, format!("{} in sync.", machines(total)))
    }
}

fn ask_counts(
    ctx: &Ctx,
    jobs: &[Job],
    rollout: Rollout,
    fresh: bool,
    results: &mut BTreeMap<String, Result<Counts, String>>,
) {
    if jobs.is_empty() {
        return;
    }
    let spinner = ui::Spinner::start(&format!("Asking {} for heimr status", machines(jobs.len())));
    let only_parallel = Rollout {
        parallel: rollout.parallel,
        ..Rollout::default()
    };
    let work = |job: &Job| Reply {
        note: fresh
            .then(|| sync_there(ctx, job))
            .and_then(Synced::problem),
        said: reach(ctx, job, "status --json", STATUS_SECS),
    };
    let mut stale = Vec::new();
    let mut done = |i: usize, reply: &Reply| {
        let Job { machine, target } = &jobs[i];
        results.insert(machine.clone(), counts_from(target, &reply.said));
        stale.extend(reply.note.iter().map(|why| format!("{machine} {why}")));
        spinner.detail(&format!("{} of {}", i + 1, jobs.len()));
    };
    rollout::run(jobs, only_parallel, &work, &|_| false, &mut done);
    spinner.stop();
    for note in stale {
        ui::warn(&note);
    }
}

enum Synced {
    Current,
    Took(String),
    Failed(String),
}

impl Synced {
    fn problem(self) -> Option<String> {
        match self {
            Synced::Failed(why) => Some(format!(
                "works with the commit it has, because heimr sync failed there: {why}"
            )),
            _ => None,
        }
    }

    fn note(self) -> Option<String> {
        match self {
            Synced::Took(what) => Some(what),
            other => other.problem(),
        }
    }
}

fn sync_there(ctx: &Ctx, job: &Job) -> Synced {
    let Ok(o) = reach(ctx, job, "sync", STATUS_SECS) else {
        return Synced::Current;
    };
    if matches!(o.code, 127 | 255) {
        return Synced::Current;
    }
    if o.code != 0 {
        let warned = o.stderr.lines().find_map(|l| {
            l.split_once(" WARN ")
                .map(|(_, why)| why.trim().to_string())
        });
        return Synced::Failed(warned.unwrap_or_else(|| remote_error(&o.stderr)));
    }
    let text = format!("{}\n{}", o.stdout_str(), o.stderr);
    let took = text
        .lines()
        .find_map(|l| l.find("Took ").map(|at| &l[at..]));
    took.map_or(Synced::Current, |t| {
        Synced::Took(t.trim_end_matches('.').replacen("Took", "took", 1))
    })
}

pub fn status_ssh(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    plan: bool,
    rollout: Rollout,
) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let mut results: BTreeMap<String, Result<Counts, String>> = BTreeMap::new();
    let mut unaddressed: Vec<String> = Vec::new();
    let mut jobs = Vec::new();
    for (m, ssh) in targets(ctx, only) {
        if m == ctx.machine {
            results.insert(format!("{m} (here)"), Ok(local_counts(ctx, state)?));
            continue;
        }
        let Some(target) = ssh else {
            unaddressed.push(m.clone());
            results.insert(
                m,
                Err("no ssh = \"user@host\" in its [machine] section".into()),
            );
            continue;
        };
        match check_target(&target) {
            Ok(()) => jobs.push(Job { machine: m, target }),
            Err(e) => {
                results.insert(m, Err(e));
            }
        }
    }
    ask_counts(ctx, &jobs, rollout, plan, &mut results);
    state.save(ctx.sys)?;
    print(&results, plan);
    Ok(status_code(&results, &unaddressed, plan))
}

fn status_code(
    results: &BTreeMap<String, Result<Counts, String>>,
    unaddressed: &[String],
    plan: bool,
) -> i32 {
    let pending: usize = results
        .values()
        .filter_map(|r| r.as_ref().ok())
        .map(|c| c.apply + c.conflict + c.new)
        .sum();
    let silent = results
        .iter()
        .any(|(m, r)| r.is_err() && !unaddressed.contains(m))
        || results.values().all(|r| r.is_err());
    let asked: Vec<bool> = results
        .iter()
        .filter(|(m, _)| !unaddressed.contains(m) && !m.ends_with(" (here)"))
        .map(|(_, r)| r.is_ok())
        .collect();
    let none_answered = !asked.is_empty() && !asked.contains(&true);
    let unread = results.values().any(|r| r.as_ref().is_ok_and(|c| c.unread));
    if (plan && silent) || none_answered || unread {
        1
    } else if plan && pending > 0 {
        2
    } else {
        0
    }
}

#[derive(Default)]
struct Reached {
    here: bool,
    done: usize,
    current: usize,
    skipped: usize,
    failed: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Remote {
    Done,
    Current,
    Skipped,
    Failed,
}

struct Job {
    machine: String,
    target: String,
}

type Said = Result<Output, String>;

struct Step<'a> {
    args: &'a str,
    outcome: &'a dyn Fn(&Output) -> Remote,
    show: &'a dyn Fn(&Job, &Output, Remote),
    before: Option<&'a Before<'a>>,
    root: &'a Root,
}

pub enum Root {
    Plain,
    Each,
    Once(String),
}

type Before<'a> = dyn Fn(&Job) -> Option<String> + Sync + 'a;

struct Reply {
    note: Option<String>,
    said: Said,
}

fn jobs(ctx: &Ctx, only: Option<&str>, reached: &mut Reached) -> Vec<Job> {
    let o = ui::out();
    let mut out = Vec::new();
    for (m, ssh) in targets(ctx, only) {
        if m == ctx.machine {
            ui::mark(Mark::Skip, &format!("{m}  {}", o.dim("this Mac")));
            reached.here = true;
            reached.skipped += 1;
            continue;
        }
        let Some(target) = ssh else {
            ui::mark(Mark::Skip, &format!("{m}  {}", o.dim("no SSH address")));
            reached.skipped += 1;
            continue;
        };
        if let Err(e) = check_target(&target) {
            ui::mark(Mark::Fail, &format!("{m}  {e}"));
            reached.failed += 1;
            continue;
        }
        ui::mark(Mark::Step, &format!("{m}  {}", o.dim(&target)));
        out.push(Job { machine: m, target });
    }
    out
}

fn reach(ctx: &Ctx, job: &Job, args: &str, secs: u64) -> Said {
    let command = remote_command(ctx, &job.machine, args);
    ctx.sys
        .run_timeout("ssh", &ssh_args(&job.target, &command), secs)
        .map_err(|e| format!("{e:#}"))
}

pub fn log_path(ctx: &Ctx, machine: &str) -> std::path::PathBuf {
    agent::log_dir(ctx)
        .join("fleet")
        .join(format!("{}.log", remote::slot(machine)))
}

fn keep_log(ctx: &Ctx, job: &Job, args: &str, said: &Said) -> std::path::PathBuf {
    let path = log_path(ctx, &job.machine);
    let body = match said {
        Ok(o) => format!(
            "exit {}\n\n{}\n{}",
            o.code,
            o.stdout_str().trim_end(),
            o.stderr.trim_end()
        ),
        Err(e) => format!("ssh did not start: {e}"),
    };
    let text = format!(
        "{}\nssh {} -- heimr {args}\n{}\n",
        agent::local_time(agent::now()),
        job.target,
        agent::without_credentials(&body)
    );
    let _ = ctx.sys.write(&path, text.as_bytes(), Some(0o600));
    path
}

fn running_label(args: &str, count: usize, rollout: Rollout) -> String {
    let at_once = rollout.parallel.max(1).min(count);
    let what = args.split_whitespace().next().unwrap_or(args);
    if count == 1 {
        format!("heimr {what} on 1 machine")
    } else {
        format!("heimr {what} on {}, {at_once} at a time", machines(count))
    }
}

fn tally(reached: &mut Reached, remote: Remote) {
    match remote {
        Remote::Done => reached.done += 1,
        Remote::Current => reached.current += 1,
        Remote::Skipped => reached.skipped += 1,
        Remote::Failed => reached.failed += 1,
    }
}

fn reach_as(ctx: &Ctx, job: &Job, args: &str, root: &Root) -> Said {
    let failed = |e: anyhow::Error| format!("{e:#}");
    match root {
        Root::Plain => reach(ctx, job, args, RUN_SECS),
        Root::Each => {
            let command = remote_command(ctx, &job.machine, args);
            let code = ctx
                .sys
                .run_inherit(
                    "ssh",
                    &[
                        "-t",
                        "-o",
                        "ConnectTimeout=5",
                        "-o",
                        "StrictHostKeyChecking=yes",
                        &job.target,
                        "--",
                        &command,
                    ],
                )
                .map_err(failed)?;
            Ok(Output {
                code,
                stdout: Vec::new(),
                stderr: String::new(),
            })
        }
        Root::Once(password) => {
            let command = remote_command(ctx, &job.machine, &format!("{args} --password-stdin"));
            ctx.sys
                .run_input(
                    "ssh",
                    &ssh_args(&job.target, &command),
                    format!("{password}\n").as_bytes(),
                )
                .map_err(failed)
        }
    }
}

fn report_one(ctx: &Ctx, step: &Step, job: &Job, reply: &Reply) -> Remote {
    if let Some(note) = &reply.note {
        ui::mark(
            Mark::Step,
            &format!("{}  {}", job.machine, ui::out().dim(note)),
        );
    }
    let said = &reply.said;
    let log = keep_log(ctx, job, step.args, said);
    let remote = said.as_ref().map_or(Remote::Failed, |o| (step.outcome)(o));
    match said {
        Ok(o) => (step.show)(job, o, remote),
        Err(e) => ui::mark(Mark::Fail, &format!("{}  ssh failed: {e}", job.machine)),
    }
    if remote == Remote::Failed {
        ui::line(&format!(
            "    {}",
            ui::out().dim(&ui::tilde(&ctx.home, &log))
        ));
    }
    remote
}

fn for_each_remote(
    ctx: &Ctx,
    only: Option<&str>,
    rollout: Rollout,
    step: &Step,
) -> Result<Reached> {
    let mut reached = Reached::default();
    let jobs = jobs(ctx, only, &mut reached);
    if jobs.is_empty() {
        return Ok(reached);
    }
    let asks = matches!(step.root, Root::Each);
    let rollout = if asks {
        Rollout {
            parallel: 1,
            ..rollout
        }
    } else {
        rollout
    };
    let spinner =
        (!asks).then(|| ui::Spinner::start(&running_label(step.args, jobs.len(), rollout)));
    let mut finished = 0;
    let mut done = |i: usize, reply: &Reply| {
        tally(&mut reached, report_one(ctx, step, &jobs[i], reply));
        finished += 1;
        if let Some(s) = &spinner {
            s.detail(&format!("{finished} of {}", jobs.len()));
        }
    };
    let (before, args, root) = (step.before, step.args, step.root);
    let work = |job: &Job| Reply {
        note: before.and_then(|before| before(job)),
        said: reach_as(ctx, job, args, root),
    };
    let outcome = |said: &Said| said.as_ref().map_or(Remote::Failed, |o| (step.outcome)(o));
    let failed = |reply: &Reply| outcome(&reply.said) == Remote::Failed;
    let result = rollout::run(&jobs, rollout, &work, &failed, &mut done);
    if let Some(s) = spinner {
        s.stop();
    }
    halt_note(&jobs, &result);
    Ok(reached)
}

fn halt_note(jobs: &[Job], result: &rollout::Finished<Reply>) {
    let left: Vec<&str> = jobs
        .iter()
        .zip(&result.results)
        .filter(|(_, r)| r.is_none())
        .map(|(j, _)| j.machine.as_str())
        .collect();
    let Some(halt) = result.halted.filter(|_| !left.is_empty()) else {
        return;
    };
    let why = match halt {
        Halt::Canary => "the first machines failed".to_string(),
        Halt::Failures(k) => format!("{} failed", machines(k)),
    };
    ui::warn(&format!(
        "{why}, so heimr did not start {}: {}",
        n(left.len(), "more machine", "more machines"),
        left.join(", ")
    ));
}

const STATUS_SECS: u64 = 120;
const RUN_SECS: u64 = 3600;

fn failed_on(m: &str, code: i32, why: Option<&str>) {
    match (code, why) {
        (255, Some(why)) => ui::mark(Mark::Fail, &format!("{m}  {why}")),
        (255, None) => ui::mark(Mark::Fail, &format!("{m}  unreachable")),
        (127, _) => ui::mark(
            Mark::Fail,
            &format!("{m}  heimr is not installed there or not on the PATH"),
        ),
        (c, None) => ui::mark(Mark::Fail, &format!("{m}  exit {c}")),
        (c, Some(why)) => ui::mark(Mark::Fail, &format!("{m}  exit {c}: {why}")),
    }
}

pub fn apply_with(
    ctx: &Ctx,
    only: Option<&str>,
    yes: bool,
    rollout: Rollout,
    root: &Root,
) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    if !yes {
        return Ok(confirm_needed(
            only,
            "apply",
            &format!(" --ssh{}", rollout.flags()),
            "Runs heimr apply --yes on every reachable machine; needs --yes.",
        ));
    }
    let sync = |job: &Job| sync_there(ctx, job).note();
    let step = Step {
        args: "apply --yes",
        outcome: if matches!(root, Root::Each) {
            &apply_outcome_in_terminal
        } else {
            &apply_outcome
        },
        show: &apply_show,
        before: Some(&sync),
        root,
    };
    let reached = for_each_remote(ctx, only, rollout, &step)?;
    if reached.here {
        ui::blank();
        ui::hint("heimr apply", "applies to this Mac");
    }
    Ok(apply_summary(&reached))
}

fn apply_summary(reached: &Reached) -> i32 {
    if reached.failed > 0 {
        ui::done(
            Mark::Fail,
            &format!(
                "{} failed, {} applied.",
                machines(reached.failed),
                reached.done
            ),
        );
        1
    } else if reached.done == 0 {
        ui::done(
            Mark::Skip,
            &format!("Nothing applied; {} skipped.", machines(reached.skipped)),
        );
        0
    } else {
        ui::done(Mark::Ok, &format!("Applied on {}.", machines(reached.done)));
        0
    }
}

fn apply_outcome(answer: &Output) -> Remote {
    match answer.code {
        0 => Remote::Done,
        2 if answer.stdout_str().contains("for a decision") => Remote::Skipped,
        _ => Remote::Failed,
    }
}

fn apply_outcome_in_terminal(answer: &Output) -> Remote {
    match answer.code {
        0 => Remote::Done,
        2 => Remote::Skipped,
        _ => Remote::Failed,
    }
}

fn shown_lines(answer: &Output) {
    let said = answer.stdout_str();
    for l in said
        .lines()
        .chain(answer.stderr.lines())
        .filter(|l| worth_showing(l))
    {
        ui::line(&format!("    {l}"));
    }
}

fn told(answer: &Output) -> String {
    answer
        .stdout_str()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(remote_mark)
        .unwrap_or("")
        .to_string()
}

fn apply_show(job: &Job, answer: &Output, remote: Remote) {
    let m = &job.machine;
    shown_lines(answer);
    let told = told(answer);
    match remote {
        Remote::Skipped => ui::mark(
            Mark::Warn,
            &format!("{m}  nothing applied; entries there are new or in conflict and wait for a decision at that Mac"),
        ),
        Remote::Failed if answer.code == 255 => failed_on(
            m,
            255,
            Some(&unreachable_why(&job.target, &answer.stderr)),
        ),
        Remote::Failed => failed_on(m, answer.code, refused_password(answer)),
        _ => ui::mark(
            Mark::Ok,
            &format!(
                "{m}  {}",
                ui::out().dim(if told.is_empty() { "applied" } else { &told })
            ),
        ),
    }
}

fn refused_password(answer: &Output) -> Option<&'static str> {
    let said = answer.stdout_str().contains("rights, and none were given")
        || answer.stderr.contains("rights, and none were given");
    said.then_some("that Mac got no administrator rights, so the password was missing or wrong")
}

fn remote_mark(line: &str) -> &str {
    let t = line.trim_start();
    for word in [
        "OK", "WARN", "FAIL", "--", "SKIP", "[ok]", "[!]", "[x]", "->", "[-]", "✓", "!", "×", "→",
        "·", "warning:",
    ] {
        if let Some(rest) = t.strip_prefix(word) {
            if rest.starts_with(' ') {
                return rest.trim_start();
            }
        }
    }
    t
}

fn worth_showing(line: &str) -> bool {
    let t = line.trim_start();
    let level = t.split_whitespace().nth(1).unwrap_or("");
    t.starts_with("FAIL")
        || t.starts_with("WARN")
        || t.starts_with("[x]")
        || t.starts_with("[!]")
        || t.starts_with("× ")
        || t.starts_with("warning: ")
        || matches!(level, "WARN" | "ERROR")
        || t.contains("password")
}

pub fn upgrade_ssh(
    ctx: &Ctx,
    only: Option<&str>,
    options: crate::commands::UpgradeOptions,
    rollout: Rollout,
) -> Result<i32> {
    let crate::commands::UpgradeOptions { yes, no_quit } = options;
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    if !yes {
        return Ok(upgrade_preview(ctx, only, no_quit, rollout));
    }
    let binary = setup::own_binary(ctx).ok();
    let refresh = |job: &Job| refresh_copy(ctx, job, binary.as_deref());
    let step = Step {
        args: if no_quit {
            "upgrade --yes --no-quit"
        } else {
            "upgrade --yes"
        },
        outcome: &upgrade_outcome,
        show: &upgrade_show,
        before: Some(&refresh),
        root: &Root::Plain,
    };
    let reached = for_each_remote(ctx, only, rollout, &step)?;
    if reached.here {
        ui::blank();
        ui::hint("heimr upgrade", "upgrades this Mac");
    }
    Ok(upgrade_summary(&reached))
}

fn upgrade_preview(ctx: &Ctx, only: Option<&str>, no_quit: bool, rollout: Rollout) -> i32 {
    let o = ui::out();
    for (m, ssh) in targets(ctx, only) {
        let what = if m == ctx.machine {
            "this Mac; heimr upgrade here".to_string()
        } else {
            match ssh {
                Some(t) => format!("heimr upgrade --yes over SSH {t}"),
                None => "no SSH address, left out".to_string(),
            }
        };
        ui::mark(Mark::Bullet, &format!("{m}  {}", o.dim(&what)));
    }
    ui::blank();
    confirm_needed(
        only,
        "upgrade",
        &format!(
            " --ssh{}{}",
            if no_quit { " --no-quit" } else { "" },
            rollout.flags()
        ),
        "Runs heimr upgrade --yes on every reachable machine; needs --yes.",
    )
}

fn refresh_copy(ctx: &Ctx, job: &Job, binary: Option<&[u8]>) -> Option<String> {
    let probe = ctx
        .sys
        .run_timeout("ssh", &ssh_args(&job.target, &setup::probe()), STATUS_SECS)
        .ok()
        .filter(Output::ok)?;
    let probe = setup::parse_probe(&probe.stdout_str());
    if !probe.behind() {
        return None;
    }
    let had = probe.version.clone().unwrap_or_else(|| "none".into());
    if let Some(system) = probe.other_system() {
        return Some(format!(
            "the heimr copy there stays at {had}, because that machine runs {system}"
        ));
    }
    if !probe.fits() {
        return Some(format!(
            "the heimr copy on that Mac stays at {had}, because that Mac is {} and this heimr is built for {}",
            probe.arch,
            setup::own_arch()
        ));
    }
    let Some(binary) = binary else {
        return Some(
            "this heimr could not read its own executable, so the copy there stays as it is".into(),
        );
    };
    let command = setup::copy_command(&ctx.machine);
    match ctx.sys.run_input(
        "ssh",
        &ssh_args(&job.target, &command),
        &setup::framed(binary),
    ) {
        Ok(o) if o.ok() => Some(format!(
            "heimr {} copied there, replacing {had}",
            setup::own_version()
        )),
        Ok(o) => Some(format!("copying heimr failed: {}", remote_error(&o.stderr))),
        Err(e) => Some(format!("copying heimr failed: {e:#}")),
    }
}

fn upgrade_outcome(answer: &Output) -> Remote {
    let told = told(answer);
    match answer.code {
        0 if told.starts_with("Nothing to upgrade") => Remote::Current,
        0 => Remote::Done,
        2 if told.starts_with("Nothing upgraded") => Remote::Skipped,
        _ => Remote::Failed,
    }
}

fn upgrade_show(job: &Job, answer: &Output, remote: Remote) {
    let (o, m) = (ui::out(), &job.machine);
    shown_lines(answer);
    let told = told(answer);
    match remote {
        Remote::Current => ui::mark(Mark::Ok, &format!("{m}  {}", o.dim(&told))),
        Remote::Done => ui::mark(
            Mark::Ok,
            &format!(
                "{m}  {}",
                o.dim(if told.is_empty() { "upgraded" } else { &told })
            ),
        ),
        Remote::Skipped => ui::mark(Mark::Skip, &format!("{m}  {}", o.dim(&told))),
        Remote::Failed => match answer.code {
            255 => failed_on(m, 255, Some(&unreachable_why(&job.target, &answer.stderr))),
            127 => failed_on(m, 127, None),
            c => {
                let why = if told.is_empty() {
                    remote_error(&answer.stderr)
                } else {
                    told
                };
                failed_on(m, c, Some(&why));
            }
        },
    }
}

fn upgrade_summary(reached: &Reached) -> i32 {
    let also = |count: usize, what: &str, lead: &str| {
        if count > 0 {
            format!("{lead}{count} {what}")
        } else {
            String::new()
        }
    };
    let Reached {
        done: upgraded,
        current,
        skipped,
        failed,
        ..
    } = *reached;
    if failed > 0 {
        ui::done(
            Mark::Fail,
            &format!(
                "{} failed, {} upgraded{}.",
                machines(failed),
                upgraded,
                also(current, "current", ", ")
            ),
        );
        1
    } else if upgraded > 0 {
        ui::done(
            Mark::Ok,
            &format!(
                "Upgraded on {}{}.",
                machines(upgraded),
                also(current, "current", "; ")
            ),
        );
        0
    } else if current > 0 {
        ui::done(
            Mark::Ok,
            &format!(
                "Nothing upgraded; {} current{}.",
                machines(current),
                also(skipped, "skipped", ", ")
            ),
        );
        0
    } else {
        ui::done(
            Mark::Skip,
            &format!("Nothing upgraded; {} skipped.", machines(skipped)),
        );
        0
    }
}

fn local_counts(ctx: &Ctx, state: &mut State) -> Result<Counts> {
    let rows = commands::collect(ctx, state, None, None)?;
    commands::remember_in_sync(&rows, state);
    let mut c = Counts::default();
    for r in &rows {
        match r.status {
            Status::InSync => c.in_sync += 1,
            Status::Apply => c.apply += 1,
            Status::Capture => c.capture += 1,
            Status::Conflict => c.conflict += 1,
            Status::New => c.new += 1,
            Status::Unmanaged => c.unmanaged += 1,
            Status::Unreadable => c.unread = true,
        }
    }
    c.unread = c.unread || !commands::unread_areas().is_empty();
    Ok(c)
}

fn counts_of(r: &Report) -> Counts {
    Counts {
        in_sync: r.in_sync,
        apply: r.to_apply,
        capture: r.to_capture,
        conflict: r.conflicts,
        new: r.new,
        unmanaged: r.unmanaged,
        unread: !r.unread.is_empty(),
    }
}

fn others(ctx: &Ctx, only: Option<&str>) -> Vec<String> {
    targets(ctx, only)
        .into_iter()
        .map(|(m, _)| m)
        .filter(|m| *m != ctx.machine)
        .collect()
}

fn here_wanted(ctx: &Ctx, only: Option<&str>) -> bool {
    wanted(only)
        .map(|w| w.contains(&ctx.machine.as_str()))
        .unwrap_or(true)
}

fn last_request(r: &Report) -> String {
    match &r.answer {
        None => String::new(),
        Some(a) => format!(
            "{} {}, {} ago",
            a.command,
            a.outcome,
            remote::span(agent::now().saturating_sub(a.seq / 1000))
        ),
    }
}

pub fn status_pull(ctx: &Ctx, state: &mut State, only: Option<&str>) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let machines = others(ctx, only);
    let look = if machines.is_empty() {
        remote::Look {
            seen: BTreeMap::new(),
        }
    } else {
        remote::reports(ctx, &machines)?
    };
    let mut t = pull_table();
    if here_wanted(ctx, only) {
        t.row(here_row(ctx, state)?);
    }
    let now = agent::now();
    let (mut silent, mut doubtful, mut failed) = (0, 0, 0);
    let mut unread: Vec<String> = Vec::new();
    for m in &machines {
        match look.seen.get(m) {
            Some(Seen::Trusted(r)) => {
                if !r.ok {
                    failed += 1;
                } else if !r.unread.is_empty() {
                    unread.push(format!(
                        "{m}: {} could not be read there, so the numbers leave it out",
                        agent::listing(&r.unread)
                    ));
                }
                t.row(reported_row(m, r, now));
            }
            Some(Seen::Untrusted(why)) => {
                doubtful += 1;
                let mut row = vec![m.clone(), String::new(), "not trusted".into()];
                row.extend(std::iter::repeat_n(String::new(), 5));
                row.push(why.clone());
                t.row(row);
            }
            _ => {
                silent += 1;
                let mut row = vec![m.clone(), String::new(), "no report".into()];
                row.extend(std::iter::repeat_n(String::new(), 6));
                t.row(row);
            }
        }
    }
    state.save(ctx.sys)?;
    ui::table(&t);
    for note in &unread {
        ui::note(note);
    }
    if !unread.is_empty() && doubtful + failed == 0 {
        return Ok(unread_done(unread.len()));
    }
    Ok(pull_summary(machines.len(), silent, doubtful, failed))
}

fn pull_table() -> ui::Table {
    let mut t = ui::Table::new(&[
        "machine",
        "mode",
        "reported",
        "in sync",
        "apply",
        "capture",
        "conflict",
        "new",
        "last request",
    ]);
    for column in 3..8 {
        t = t.align(column, ui::Align::Right);
    }
    t
}

fn unread_done(count: usize) -> i32 {
    ui::done(
        Mark::Warn,
        &format!(
            "{} left areas out because they could not be read.",
            machines(count)
        ),
    );
    1
}

fn here_row(ctx: &Ctx, state: &mut State) -> Result<Vec<String>> {
    let c = local_counts(ctx, state)?;
    let grant = remote::load_grant(ctx).ok().flatten();
    Ok(vec![
        format!("{} (here)", ctx.machine),
        remote::effective(ctx, grant.as_ref()).name().to_string(),
        "now".into(),
        c.in_sync.to_string(),
        c.apply.to_string(),
        c.capture.to_string(),
        c.conflict.to_string(),
        c.new.to_string(),
        String::new(),
    ])
}

pub fn reported_row(m: &str, r: &Report, now: u64) -> Vec<String> {
    let mode = r.mode.clone().unwrap_or_else(|| "off".into());
    let age = format!("{} ago", remote::span(now.saturating_sub(r.at)));
    if !r.ok {
        let why = r
            .notes
            .last()
            .cloned()
            .unwrap_or_else(|| "no reason given".into());
        let mut row = vec![m.to_string(), mode, age];
        row.extend(std::iter::repeat_n(String::new(), 5));
        row.push(format!("failed: {why}"));
        return row;
    }
    vec![
        m.to_string(),
        mode,
        age,
        r.in_sync.to_string(),
        r.to_apply.to_string(),
        r.to_capture.to_string(),
        r.conflicts.to_string(),
        r.new.to_string(),
        last_request(r),
    ]
}

pub fn pull_summary(asked: usize, silent: usize, doubtful: usize, failed: usize) -> i32 {
    if doubtful > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} not trusted and shown without numbers.",
                if doubtful == 1 {
                    "1 report is".to_string()
                } else {
                    format!("{doubtful} reports are")
                }
            ),
        );
        return 1;
    }
    if failed > 0 {
        ui::done(
            Mark::Fail,
            &format!(
                "{} of {} last reported a failed run; the last column says why.",
                failed,
                machines(asked)
            ),
        );
        return 1;
    }
    if asked == 0 {
        ui::done(
            Mark::Skip,
            "No other machine to show; only this Mac was looked at.",
        );
    } else if silent == asked {
        ui::blank();
        ui::hint(
            "heimr fleet add",
            "sets the other Macs up from here, so they report",
        );
        ui::done(
            Mark::Skip,
            "No other machine reports through the repository yet.",
        );
    } else if silent > 0 {
        ui::done(
            Mark::Step,
            &format!(
                "{} of {} report; the others have remote control off or no agent, and heimr fleet add sets them up.",
                asked - silent,
                machines(asked)
            ),
        );
    } else {
        ui::done(Mark::Ok, &format!("{} report.", machines(asked)));
    }
    0
}

pub fn ask_pull(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    ask: Ask,
    wait: u64,
) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let machines = others(ctx, only);
    let command = ask.command;
    if machines.is_empty() {
        ui::done(
            Mark::Skip,
            &format!("No other machine to ask; heimr {command} runs on this Mac."),
        );
        return Ok(0);
    }
    let sent = remote::send(ctx, &machines, &ask)?;
    let machines = without_held(machines, &sent, command);
    if machines.is_empty() {
        ui::done(
            Mark::Warn,
            &format!("No {command} request sent; every Mac asked still has a request waiting."),
        );
        return Ok(1);
    }
    ui::mark(
        Mark::Step,
        &format!(
            "Asked {} for {command}; the request stays valid until {}.",
            machines.join(", "),
            agent::local_time(sent.req.expires)
        ),
    );
    if wait == 0 {
        ui::blank();
        ui::hint("heimr fleet status", "shows the answers once they arrive");
        ui::done(Mark::Ok, "Request sent.");
        return Ok(0);
    }
    let look = remote::wait(ctx, &machines, &sent, wait)?;
    let silent: Vec<String> = machines
        .iter()
        .filter(|m| remote::answer_for(look.seen.get(*m), &sent).is_none())
        .cloned()
        .collect();
    let gone = if silent.is_empty() {
        Vec::new()
    } else {
        remote::replaced(ctx, &silent, &sent)
    };
    let replies = Replies {
        machines: &machines,
        look: &look,
        sent: &sent,
        gone: &gone,
        wait,
    };
    if command == "plan" {
        return show_plan(ctx, state, only, &replies);
    }
    Ok(show_answers(&replies))
}

fn without_held(machines: Vec<String>, sent: &Sent, command: &str) -> Vec<String> {
    for (m, waiting) in &sent.held {
        ui::note(&format!(
            "{m} may not have taken its {waiting} request yet, so it gets no {command} request; try again after it has answered the {waiting}"
        ));
    }
    machines
        .into_iter()
        .filter(|m| !sent.held.iter().any(|(h, _)| h == m))
        .collect()
}

fn outcome<'a>(
    look: &'a remote::Look,
    machine: &str,
    sent: &Sent,
    gone: &[String],
) -> Option<Result<&'a Answer, String>> {
    match remote::answer_for(look.seen.get(machine), sent) {
        None if gone.iter().any(|g| g == machine) => Some(Err(
            "the request was replaced in the repository before that Mac read it; send it again"
                .into(),
        )),
        other => other,
    }
}

fn asleep_note(req: &Request) {
    ui::blank();
    ui::note(&format!(
        "a Mac that is asleep picks the request up when it wakes, until {}; heimr fleet status shows its answer",
        agent::local_time(req.expires)
    ));
    ui::note("a Mac that does not allow the key this Mac signs with answers with a refusal only at its next regular agent run, and one whose permission ran out stays silent; heimr remote status on that Mac shows both");
}

struct Replies<'a> {
    machines: &'a [String],
    look: &'a remote::Look,
    sent: &'a Sent,
    gone: &'a [String],
    wait: u64,
}

fn show_plan(ctx: &Ctx, state: &mut State, only: Option<&str>, replies: &Replies) -> Result<i32> {
    let mut results: BTreeMap<String, Result<Counts, String>> = BTreeMap::new();
    if here_wanted(ctx, only) {
        results.insert(
            format!("{} (here)", ctx.machine),
            Ok(local_counts(ctx, state)?),
        );
        state.save(ctx.sys)?;
    }
    let (rows, refused, silent) = plan_answers(replies);
    results.extend(rows);
    counts_table(&results);
    let elsewhere = elsewhere_notes(replies);
    if silent > 0 {
        asleep_note(&replies.sent.req);
    }
    if refused + silent > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} answered, {} refused or not trusted, {} not yet.",
                replies.machines.len() - refused - silent,
                refused,
                silent
            ),
        );
        return Ok(1);
    }
    if elsewhere > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} answered for a different commit from the one here.",
                machines(elsewhere)
            ),
        );
        return Ok(1);
    }
    Ok(plan_done(&results))
}

fn plan_done(results: &BTreeMap<String, Result<Counts, String>>) -> i32 {
    let answered: Vec<&Counts> = results.values().filter_map(|r| r.as_ref().ok()).collect();
    let unread = answered.iter().filter(|c| c.unread).count();
    if unread > 0 {
        return unread_done(unread);
    }
    let pending: usize = answered.iter().map(|c| c.apply + c.conflict + c.new).sum();
    if pending > 0 {
        let waiting = answered
            .iter()
            .filter(|c| c.apply + c.conflict + c.new > 0)
            .count();
        ui::done(
            Mark::Step,
            &format!(
                "{} pending on {}.",
                n(pending, "change", "changes"),
                machines(waiting)
            ),
        );
        return 2;
    }
    ui::done(
        Mark::Ok,
        &format!("Nothing to apply on {}.", machines(results.len())),
    );
    0
}

pub fn other_commit(sent: &Sent, a: &Answer) -> Option<(String, String)> {
    let asked = sent.req.at.as_deref()?;
    let there = a.at.as_deref().filter(|t| *t != asked)?;
    let short = |c: &str| c.chars().take(7).collect::<String>();
    Some((short(there), short(asked)))
}

fn elsewhere_notes(replies: &Replies) -> usize {
    let mut count = 0;
    for m in replies.machines {
        let Some(Ok(a)) = outcome(replies.look, m, replies.sent, replies.gone) else {
            continue;
        };
        let Some((there, here)) = other_commit(replies.sent, a) else {
            continue;
        };
        count += 1;
        ui::note(&format!(
            "{m} answered for commit {there} while this Mac is at {here}; either this Mac's repo differs from the remote, which heimr commit --push or heimr sync here resolves, or the fetch there failed"
        ));
    }
    count
}

type PlanRow = (String, Result<Counts, String>);

fn plan_answers(replies: &Replies) -> (Vec<PlanRow>, usize, usize) {
    let Replies {
        machines,
        look,
        sent,
        gone,
        wait,
    } = *replies;
    let (mut refused, mut silent) = (0, 0);
    let mut rows = Vec::new();
    for m in machines {
        let seen = look.seen.get(m);
        let row = match outcome(look, m, sent, gone) {
            Some(Ok(a)) if a.outcome == "done" => match seen {
                Some(Seen::Trusted(r)) => Ok(counts_of(r)),
                _ => Err("no report".into()),
            },
            Some(Ok(a)) => {
                refused += 1;
                Err(format!(
                    "{}: {}",
                    a.outcome,
                    a.reason.clone().unwrap_or_default()
                ))
            }
            Some(Err(why)) => {
                refused += 1;
                Err(why)
            }
            None => {
                silent += 1;
                Err(format!("no answer within {wait} s"))
            }
        };
        rows.push((m.clone(), row));
    }
    (rows, refused, silent)
}

fn answer_line(a: &Answer) -> String {
    if a.outcome != "done" {
        return format!(
            "{}: {}",
            a.outcome,
            a.reason.clone().unwrap_or_else(|| "no reason given".into())
        );
    }
    match a.command.as_str() {
        "apply" if a.applied.is_empty() => "nothing to apply".into(),
        "apply" => format!("applied {}", a.applied.len()),
        "upgrade" if a.applied.is_empty() => "nothing upgraded".into(),
        "upgrade" => format!("upgraded {}", a.applied.len()),
        _ => a.lines.first().cloned().unwrap_or_default(),
    }
}

fn answer_detail(a: &Answer) {
    let o = ui::out();
    let mut shown: Vec<String> = a.applied.iter().map(|x| format!("+ {x}")).collect();
    shown.extend(a.left.iter().cloned());
    if a.outcome == "failed" {
        shown.extend(a.lines.iter().cloned());
    }
    let more = shown.len().saturating_sub(8);
    for l in shown.iter().take(8) {
        ui::line(&format!("    {}", o.dim(l)));
    }
    if more > 0 {
        ui::line(&format!("    {}", o.dim(&format!("and {more} more"))));
    }
}

#[derive(Default)]
struct Answered {
    good: usize,
    bad: usize,
    silent: usize,
    changed: usize,
}

fn show_answers(replies: &Replies) -> i32 {
    let tally = answer_marks(replies);
    let Answered {
        good,
        bad,
        silent,
        changed,
    } = tally;
    let sent = replies.sent;
    if silent > 0 {
        asleep_note(&sent.req);
    }
    let later = if silent > 0 {
        format!(", {silent} not answered yet")
    } else {
        String::new()
    };
    let asked = replies.machines.len();
    if bad > 0 {
        let text = if sent.req.command == "doctor" {
            format!("Problems on {bad} of {}{later}.", machines(asked))
        } else {
            format!("{bad} of {} did not go through{later}.", machines(asked))
        };
        ui::done(Mark::Fail, &text);
        return 1;
    }
    if silent > 0 {
        ui::done(Mark::Warn, &format!("{good} answered, {silent} not yet."));
        return 1;
    }
    let text = match sent.req.command.as_str() {
        "apply" => format!("Done on {}: {changed} applied.", machines(good)),
        "upgrade" => format!("Done on {}: {changed} upgraded.", machines(good)),
        _ => format!("No problem on {}.", machines(good)),
    };
    ui::done(Mark::Ok, &text);
    0
}

fn answer_marks(replies: &Replies) -> Answered {
    let Replies {
        machines,
        look,
        sent,
        gone,
        wait,
    } = *replies;
    let o = ui::out();
    let mut tally = Answered::default();
    for m in machines {
        match outcome(look, m, sent, gone) {
            None => {
                tally.silent += 1;
                ui::mark(
                    Mark::Warn,
                    &format!("{m}  {}", o.dim(&format!("no answer within {wait} s"))),
                );
            }
            Some(Err(why)) => {
                tally.bad += 1;
                ui::mark(Mark::Fail, &format!("{m}  {why}"));
            }
            Some(Ok(a)) => {
                let fine = a.outcome == "done" && (a.command != "doctor" || a.left.is_empty());
                if fine {
                    tally.good += 1;
                    tally.changed += a.applied.len();
                    ui::mark(Mark::Ok, &format!("{m}  {}", o.dim(&answer_line(a))));
                } else {
                    tally.bad += 1;
                    ui::mark(Mark::Fail, &format!("{m}  {}", answer_line(a)));
                }
                answer_detail(a);
            }
        }
    }
    tally
}

pub fn confirm_needed(only: Option<&str>, command: &str, extra: &str, why: &str) -> i32 {
    let mut again = match only {
        Some(m) => format!("heimr fleet {command} --machines {} --yes", shell_quote(m)),
        None => format!("heimr fleet {command} --yes"),
    };
    again.push_str(extra);
    ui::failure(&ui::Failure {
        what: if command == "upgrade" {
            "Nothing upgraded".into()
        } else {
            "Nothing applied".into()
        },
        why: vec![why.to_string()],
        commands: vec![again],
    });
    2
}
