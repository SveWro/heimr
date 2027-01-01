use crate::agent::{self, Answer, Report};
use crate::areas::{self, AreaKind};
use crate::commands::{self, Row};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::journal;
use crate::model::Status;
use crate::output::{n, quoted_names, shell_quote};
use crate::power;
use crate::remote::{self, Ask, Checked, Request, Seen, Sent, Unpushed};
use crate::repo;
use crate::rollout::{self, Halt, Rollout};
use crate::setup::{self, Place, Stand};
use crate::state::State;
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

pub mod direct;
pub mod machine_readable;
pub mod removal;
pub mod report;
pub mod undo;
pub mod waves;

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

fn refuse_controllers(ctx: &Ctx, only: Option<&str>) -> Option<i32> {
    let Some(named) = wanted(only) else {
        if ctx.config.machine_names().is_empty() || !ctx.config.managed_machines().is_empty() {
            return None;
        }
        ui::done(
            Mark::Skip,
            &format!("{CONFIG_FILE} lists no Mac to manage yet."),
        );
        return Some(0);
    };
    let found: Vec<&str> = named
        .into_iter()
        .filter(|m| ctx.config.controls(m))
        .collect();
    if found.is_empty() {
        return None;
    }
    ui::failure(&ui::Failure {
        what: format!("{} takes no requests", found.join(", ")),
        why: vec![format!(
            "{CONFIG_FILE} has control = true for it, so it only controls the other Macs; nothing was run"
        )],
        commands: Vec::new(),
    });
    Some(2)
}

pub fn refuse_unknown(ctx: &Ctx, only: Option<&str>) -> Option<i32> {
    if let Some(code) = refuse_controllers(ctx, only) {
        return Some(code);
    }
    let unknown: Vec<String> = wanted(only)?
        .into_iter()
        .filter(|m| !ctx.config.root.machine.contains_key(*m))
        .map(shell_quote)
        .collect();
    if unknown.is_empty() {
        return None;
    }
    let known = ctx.config.managed_machines();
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
        .filter(|(_, raw)| !raw.control)
        .filter(|(m, _)| {
            wanted
                .as_ref()
                .map(|w| w.contains(&m.as_str()))
                .unwrap_or(true)
        })
        .map(|(m, _)| (m.clone(), ctx.config.ssh_for(m)))
        .collect();
    if out.is_empty() && !ctx.only_controls() {
        out.push((ctx.machine.clone(), None));
    }
    out
}

pub const REMOTE_PATH: &str = "$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin";

pub fn repo_there(ctx: &Ctx) -> String {
    let here = remote::lexical(&agent::absolute(&ctx.repo));
    let repo = match here.strip_prefix(&ctx.home) {
        Ok(rel) if !rel.as_os_str().is_empty() => {
            format!("\"$HOME\"/{}", shell_quote(&rel.to_string_lossy()))
        }
        _ => shell_quote(&here.to_string_lossy()),
    };
    format!("repo={repo}; [ -e \"$repo/{CONFIG_FILE}\" ] || repo=\"$HOME/.config/heimr/repo\"")
}

pub const FOR_FLEET: &str = "HEIMR_FLEET";
pub const NAME_RUN: &str = "HEIMR_NAME_RUN";

pub fn remote_command(ctx: &Ctx, machine: &str, args: &str) -> String {
    command_there(ctx, machine, &format!("{NAME_RUN}=1 heimr"), args)
}

pub fn terminal_command(ctx: &Ctx, machine: &str, args: &str) -> String {
    command_there(ctx, machine, &format!("{FOR_FLEET}=1 heimr"), args)
}

pub fn guarded_command(ctx: &Ctx, machine: &str, args: &str, at: &str) -> String {
    command_there(
        ctx,
        machine,
        &format!("{}{NAME_RUN}=1 heimr", waves::guard(at)),
        args,
    )
}

fn command_there(ctx: &Ctx, machine: &str, heimr: &str, args: &str) -> String {
    let repo = repo_there(ctx);
    let inner = format!(
        "PATH=\"{REMOTE_PATH}:$PATH\"; export PATH; {repo}; {heimr} --repo \"$repo\" --machine {} {args}",
        shell_quote(machine)
    );
    format!("sh -lc {}", shell_quote(&inner))
}

pub fn host_key_why(target: &str, stderr: &str) -> Option<String> {
    let refused = stderr.contains("Host key verification failed")
        || stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED");
    refused.then(|| {
        format!(
            "the host key of {target} is not known here or has changed; ssh {target} once in a terminal shows which"
        )
    })
}

const FOREIGN_LINE: usize = 300;

const UNLOCKS: &str =
    "a Mac that waits for its FileVault password gives the same answer, and heimr fleet unlock opens it";

fn unreachable_why(target: &str, stderr: &str) -> String {
    if let Some(why) = host_key_why(target, stderr) {
        return why;
    }
    if power::is_locked(stderr) {
        return "it waits for its FileVault password; heimr fleet unlock opens it".into();
    }
    if let Some(why) = power::too_many_keys(target, stderr) {
        return format!("unreachable: {why}; {UNLOCKS}");
    }
    let said = match last_line(stderr) {
        said if said.is_empty() => return "unreachable".into(),
        said => format!("unreachable: {}", ui::foreign(&said, FOREIGN_LINE)),
    };
    if power::refuses_the_key(stderr) {
        return format!("{said}; {UNLOCKS}");
    }
    said
}

pub fn ssh_args<'a>(target: &'a str, remote: &'a str) -> Vec<&'a str> {
    vec![
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=5",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "StrictHostKeyChecking=yes",
        target,
        "--",
        remote,
    ]
}

fn last_line(text: &str) -> String {
    let lines = || {
        text.trim()
            .lines()
            .filter(|l| !l.trim_start().starts_with('('))
    };
    let says_why = |l: &&str| !l.starts_with("Disconnected from ");
    lines()
        .rfind(says_why)
        .or_else(|| lines().next_back())
        .unwrap_or("")
        .to_string()
}

fn is_failure(line: &str) -> bool {
    ["FAIL ", "× ", "[x] "]
        .iter()
        .any(|mark| line.starts_with(mark))
}

pub fn remote_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let failed = lines.iter().position(|l| is_failure(l));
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

const OFF_FOR_ALL: &str = "remote = \"off\" under [automation] in heimr.toml";

const NOTHING_TO_APPLY: &str = "nothing to apply";

const UNREAD: &str = "some areas could not be read there";

fn print(results: &BTreeMap<String, Result<Counts, String>>, plan: bool, elsewhere: usize) {
    counts_table(results);
    let answered: Vec<&Counts> = results.values().filter_map(|r| r.as_ref().ok()).collect();
    let unaddressed = results
        .values()
        .filter(|r| matches!(r, Err(e) if e.starts_with("no ssh")))
        .count();
    let (mut mark, mut text) = unanswered(results.len(), answered.len(), unaddressed)
        .unwrap_or_else(|| asked_summary(&answered, unaddressed, plan));
    if elsewhere > 0 {
        let apart = elsewhere_text(elsewhere);
        text = if mark == Mark::Ok {
            apart
        } else {
            format!("{text} {apart}")
        };
        mark = Mark::Warn;
    }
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
    let failed = mark == Mark::Fail;
    (if failed { mark } else { Mark::Warn }, text)
}

fn elsewhere_text(count: usize) -> String {
    let get = if count == 1 { "does" } else { "do" };
    format!(
        "{} {get} not receive the commits of this Mac.",
        machines(count)
    )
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
) -> usize {
    if jobs.is_empty() {
        return 0;
    }
    let spinner = ui::Spinner::start(&format!("Asking {} for heimr status", machines(jobs.len())));
    let only_parallel = Rollout {
        parallel: rollout.parallel,
        ..Rollout::default()
    };
    let here = Here::read(ctx);
    let work = |job: &Job| {
        in_this_repository(ctx, &here, job, |stand| Reply {
            note: if fresh {
                sync_there(ctx, &here, job, stand).problem()
            } else {
                stuck_there(&here, job, stand)
            },
            said: Some(reach(ctx, job, "status --json", STATUS_SECS)),
        })
    };
    let mut stale = Vec::new();
    let mut elsewhere = 0;
    let mut done = |i: usize, reply: &Reply| {
        let Job { machine, target } = &jobs[i];
        let note = reply.note.as_ref().map(|n| n.text.clone());
        let counts = match &reply.said {
            Some(said) => {
                stale.extend(note.map(|text| format!("{machine} {text}")));
                let counts = counts_from(target, said);
                let apart = reply.note.as_ref().is_some_and(|n| n.failed);
                elsewhere += usize::from(apart && counts.is_ok());
                counts
            }
            None => Err(note.unwrap_or_default()),
        };
        if counts.is_ok() {
            machine_readable::rows_there(machine, reply.said.as_ref());
        }
        let stuck = reply.note.as_ref().filter(|n| n.failed);
        machine_readable::over_ssh(machine, &counts, stuck.map(|n| n.text.as_str()));
        results.insert(machine.clone(), counts);
        spinner.detail(&format!("{} of {}", i + 1, jobs.len()));
    };
    rollout::run(jobs, only_parallel, &work, &|_| false, &mut done);
    spinner.stop();
    for note in stale {
        ui::warn(&note);
    }
    elsewhere
}

fn stuck_there(here: &Here, job: &Job, stand: Option<Stand>) -> Option<Note> {
    let stand = stand.filter(|stand| !stand.has)?;
    Some(here.cause(&job.machine, &stand.place)?.works_with())
}

fn unpushed_text(unpushed: &Unpushed) -> (String, &'static str, &'static str) {
    let commits = "this Mac has commits that are not pushed";
    let end = "so the other Macs cannot take them";
    match unpushed {
        Unpushed::Waiting => (
            format!("{commits}, {end}"),
            "heimr commit --push",
            "pushes them",
        ),
        Unpushed::BranchGone(gone) => (
            format!("{commits}, and its branch {gone}, {end}"),
            "heimr sync",
            "shows how to follow a renamed branch",
        ),
    }
}

fn asked_without_push(
    ctx: &Ctx,
    results: &BTreeMap<String, Result<Counts, String>>,
    jobs: &[Job],
) -> Option<usize> {
    let answered = jobs
        .iter()
        .filter(|j| results.get(&j.machine).is_some_and(|r| r.is_ok()))
        .count();
    if answered == 0 {
        return None;
    }
    let (why, command, helps) = unpushed_text(&remote::unpushed(ctx)?);
    ui::warn(&format!("{why}; {} {helps}", ui::with_prefix(command)));
    Some(answered)
}

struct Stuck {
    why: String,
    way: Option<String>,
}

impl Stuck {
    fn new(why: impl Into<String>, way: impl Into<String>) -> Self {
        Stuck {
            why: why.into(),
            way: Some(way.into()),
        }
    }

    fn elsewhere(there: &str, here: &str) -> Self {
        Stuck::new(
            format!("its repository follows the branch {there}, while this Mac follows {here}"),
            format!(
                "`git fetch` and then `git switch {}` in the repository on that Mac make it follow {here} too",
                shell_quote(here)
            ),
        )
    }

    fn or_left_out(mut self, machine: &str, there: &str) -> Self {
        let out = format!(
            "; if it should remain on {there}, --except {} leaves it out",
            shell_quote(machine)
        );
        self.way.iter_mut().for_each(|way| way.push_str(&out));
        self
    }

    fn with_way(&self, text: String) -> String {
        match &self.way {
            Some(way) => format!("{text}; {way}"),
            None => text,
        }
    }

    fn works_with(&self) -> Note {
        Note::failed(self.with_way(format!(
            "works with the commit it has, because {}",
            self.why
        )))
    }
}

enum Synced {
    Current,
    Took(String),
    Unknown,
    Kept(String),
    Failed(String),
    Stuck(Stuck),
}

const NO_COMMITS: &str =
    "has no Git working copy, so heimr cannot determine whether the commits of this Mac are there";

fn sync_failed(why: &str) -> String {
    format!("works with the commit it has, because heimr sync failed there: {why}")
}

impl Synced {
    fn problem(self) -> Option<Note> {
        match self {
            Synced::Current | Synced::Took(_) => None,
            Synced::Unknown => Some(Note::plain(NO_COMMITS.into())),
            Synced::Kept(why) => Some(Note::plain(sync_failed(&why))),
            Synced::Failed(why) => Some(Note::failed(sync_failed(&why))),
            Synced::Stuck(stuck) => Some(stuck.works_with()),
        }
    }

    fn note(self) -> Option<Note> {
        match self {
            Synced::Took(what) => Some(Note::plain(what)),
            Synced::Failed(why) => Some(Note::stopping(format!(
                "nothing was run there; it {}",
                sync_failed(&why)
            ))),
            Synced::Stuck(stuck) => Some(Note::stopping(
                stuck.with_way(format!("{}, so nothing was run there", stuck.why)),
            )),
            other => other.problem(),
        }
    }
}

struct Here {
    commit: Option<String>,
    branch: Option<String>,
}

impl Here {
    fn read(ctx: &Ctx) -> Here {
        Here {
            commit: remote::last_pushed(ctx),
            branch: remote::followed_branch(ctx),
        }
    }

    fn cause(&self, machine: &str, place: &Place) -> Option<Stuck> {
        match place {
            Place::Plain => None,
            Place::Detached => Some(Stuck::new(agent::NO_BRANCH, agent::BRANCH_WAY)),
            Place::Unfollowed => Some(Stuck::new(agent::NO_UPSTREAM, agent::UPSTREAM_WAY)),
            Place::Follows(there) => {
                let here = self.branch.as_ref().filter(|here| *here != there)?;
                Some(Stuck::elsewhere(there, here).or_left_out(machine, there))
            }
        }
    }

    fn missing(&self) -> Stuck {
        let commit = self.commit.as_deref().unwrap_or_default();
        Stuck {
            why: format!(
                "commit {} of this Mac did not arrive there",
                commit.get(..8).unwrap_or(commit)
            ),
            way: None,
        }
    }
}

fn repository_at(ctx: &Ctx, here: &Here, target: &str) -> Said {
    let probe = setup::repository_probe(ctx, here.commit.as_deref());
    ctx.sys
        .run_timeout("ssh", &ssh_args(target, &probe), STATUS_SECS)
        .map_err(|e| format!("{e:#}"))
}

fn in_this_repository(
    ctx: &Ctx,
    here: &Here,
    job: &Job,
    run: impl FnOnce(Option<Stand>) -> Reply,
) -> Reply {
    let answer = match repository_at(ctx, here, &job.target) {
        Ok(o) if o.code != 255 => o,
        said => {
            return Reply {
                note: None,
                said: Some(said),
            }
        }
    };
    match setup::other_repository(ctx, &answer) {
        None => run(setup::stand_there(&answer)),
        Some(other) => Reply {
            note: Some(Note::failed(format!(
                "follows another repository, {other}; nothing was run there"
            ))),
            said: None,
        },
    }
}

fn commits_there(ctx: &Ctx, job: &Job) -> Said {
    let o = reach(ctx, job, "sync --no-status", STATUS_SECS)?;
    if o.code == 2 && o.stderr.contains("--no-status") {
        return reach(ctx, job, "sync", STATUS_SECS);
    }
    Ok(o)
}

fn why_stopped(stderr: &str) -> Option<String> {
    let mut why = None;
    let warned = stderr.lines().filter_map(|l| l.split_once(" WARN "));
    for text in warned.map(|(_, text)| text.trim()) {
        let reason = text.strip_suffix(repo::LOCAL_STATE);
        let said = reason.unwrap_or(text).trim_end_matches("; ");
        if !said.is_empty() && !said.contains(&format!("; {} ", repo::LOOKS_FOR)) {
            why = Some(said.to_string());
        }
        if reason.is_some() {
            break;
        }
    }
    why
}

fn sync_there(ctx: &Ctx, here: &Here, job: &Job, stand: Option<Stand>) -> Synced {
    let lacks = here.commit.is_some() && !stand.as_ref().is_some_and(|stand| stand.has);
    let failed = |why: String| {
        if lacks {
            Synced::Failed(why)
        } else {
            Synced::Kept(why)
        }
    };
    let o = match commits_there(ctx, job) {
        Ok(o) => o,
        Err(e) => return failed(e),
    };
    match o.code {
        127 => return Synced::Current,
        255 => return failed(unreachable_why(&job.target, &o.stderr)),
        _ => {}
    }
    let text = format!("{}\n{}", o.stdout_str(), o.stderr);
    let went = text.contains("Took ") || text.contains("Up to date with ");
    if o.stderr.contains(repo::DETACHED) {
        return Synced::Stuck(Stuck::new(agent::NO_BRANCH, agent::BRANCH_WAY));
    }
    if o.code != 0 && !went {
        return failed(why_stopped(&o.stderr).unwrap_or_else(|| remote_error(&o.stderr)));
    }
    let took = text
        .lines()
        .find_map(|l| l.find("Took ").map(|at| &l[at..]))
        .map(|t| t.trim_end_matches('.').replacen("Took", "took", 1));
    if let Some(stand) = stand.filter(|stand| !stand.has) {
        if stand.place == Place::Plain {
            return Synced::Unknown;
        }
        let cause = here.cause(&job.machine, &stand.place);
        let followed = went && cause.is_none() && here.branch.is_some();
        match stand_now(ctx, here, job) {
            Err(why) => return Synced::Failed(why),
            Ok(Some(now)) if now.has || (now.shallow && followed) => {}
            Ok(_) => return Synced::Stuck(cause.unwrap_or_else(|| here.missing())),
        }
    }
    took.map_or(Synced::Current, Synced::Took)
}

fn stand_now(ctx: &Ctx, here: &Here, job: &Job) -> Result<Option<Stand>, String> {
    let answer = repository_at(ctx, here, &job.target)?;
    if answer.code == 255 {
        return Err(unreachable_why(&job.target, &answer.stderr));
    }
    Ok(setup::stand_there(&answer))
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
            machine_readable::not_asked(&m, "no ssh = \"user@host\" in its [machine] section");
            results.insert(
                m,
                Err("no ssh = \"user@host\" in its [machine] section".into()),
            );
            continue;
        };
        match check_target(&target) {
            Ok(()) => jobs.push(Job { machine: m, target }),
            Err(e) => {
                machine_readable::not_asked(&m, &e);
                results.insert(m, Err(e));
            }
        }
    }
    let mut elsewhere = ask_counts(ctx, &jobs, rollout, plan, &mut results);
    if plan {
        elsewhere = asked_without_push(ctx, &results, &jobs).unwrap_or(elsewhere);
    }
    state.save(ctx.sys)?;
    print(&results, plan, elsewhere);
    let code = status_code(&results, &unaddressed, plan);
    let nobody = only.is_some() && !results.is_empty() && unaddressed.len() == results.len();
    Ok(if elsewhere > 0 || nobody { 1 } else { code })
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
    nowhere: usize,
    failed: usize,
    went: BTreeMap<String, Remote>,
    cut: BTreeSet<String>,
}

impl Reached {
    fn idle(&self) -> i32 {
        let others = self.skipped - usize::from(self.here);
        i32::from(self.nowhere > 0 && self.nowhere == others)
    }

    fn idle_mark(&self) -> Mark {
        if self.skipped > usize::from(self.here) {
            Mark::Warn
        } else {
            Mark::Skip
        }
    }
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
    at: Option<&'a str>,
    outcome: &'a dyn Fn(&Output) -> Remote,
    show: &'a dyn Fn(&Job, &Output, Remote),
    before: Option<&'a Before<'a>>,
    root: &'a Root,
}

impl Step<'_> {
    fn in_terminal(&self) -> bool {
        matches!(self.root, Root::Each)
    }
}

pub enum Root {
    Plain,
    Each,
    Once(String),
}

type Before<'a> = dyn Fn(&Here, &Job, Option<Stand>) -> Option<Note> + Sync + 'a;

struct Note {
    text: String,
    failed: bool,
    stops: bool,
}

impl Note {
    fn plain(text: String) -> Self {
        Note {
            text,
            failed: false,
            stops: false,
        }
    }

    fn failed(text: String) -> Self {
        Note {
            text,
            failed: true,
            stops: false,
        }
    }

    fn stopping(text: String) -> Self {
        Note {
            stops: true,
            ..Note::failed(text)
        }
    }
}

struct Reply {
    note: Option<Note>,
    said: Option<Said>,
}

impl Reply {
    fn remote(&self, step: &Step) -> Remote {
        if self.note.as_ref().is_some_and(|n| n.failed) {
            return Remote::Failed;
        }
        self.said
            .as_ref()
            .map_or(Remote::Failed, |said| said_outcome(said, step.outcome))
    }
}

fn said_outcome(said: &Said, outcome: &dyn Fn(&Output) -> Remote) -> Remote {
    said.as_ref().map_or(Remote::Failed, outcome)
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
            ui::mark(
                Mark::Warn,
                &format!("{m}  {}", o.dim("no SSH address, left out")),
            );
            reached.skipped += 1;
            reached.nowhere += 1;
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
        .join(log_folder(ctx))
        .join(format!("{}.log", remote::slot(machine)))
}

fn log_folder(ctx: &Ctx) -> String {
    let name = |p: Option<&std::ffi::OsStr>| p.map(|n| n.to_string_lossy().into_owned());
    let folder = name(ctx.repo.file_name()).unwrap_or_default();
    let state = name(ctx.state_path.file_stem()).unwrap_or_default();
    let mark = state.strip_prefix("state").unwrap_or_default();
    remote::slot(&format!("{folder}{mark}"))
}

fn keep_log(ctx: &Ctx, job: &Job, step: &Step, said: &Said) -> std::path::PathBuf {
    let path = log_path(ctx, &job.machine);
    let body = match said {
        Ok(o) if step.in_terminal() && o.stderr.is_empty() => format!(
            "exit {}\n\nthe output appeared in the terminal and is not kept here",
            o.code
        ),
        Ok(o) => format!(
            "exit {}\n\n{}\n{}",
            o.code,
            o.stdout_str().trim_end(),
            o.stderr.trim_end()
        ),
        Err(e) => format!("ssh did not start: {e}"),
    };
    let text = format!(
        "{}\nssh {} -- heimr {}\n{}\n",
        agent::local_time(agent::now()),
        job.target,
        step.args,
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

fn reach_as(ctx: &Ctx, job: &Job, (args, at): (&str, Option<&str>), root: &Root) -> Said {
    let failed = |e: anyhow::Error| format!("{e:#}");
    if let Some(at) = at {
        let command = guarded_command(ctx, &job.machine, args, at);
        return ctx
            .sys
            .run_timeout("ssh", &ssh_args(&job.target, &command), RUN_SECS)
            .map_err(failed);
    }
    match root {
        Root::Plain => reach(ctx, job, args, RUN_SECS),
        Root::Each => {
            let command = terminal_command(ctx, &job.machine, args);
            let code = ctx
                .sys
                .run_inherit(
                    "ssh",
                    &[
                        "-t",
                        "-o",
                        "ConnectTimeout=5",
                        "-o",
                        "ServerAliveInterval=15",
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
                .run_input_timeout(
                    "ssh",
                    &ssh_args(&job.target, &command),
                    format!("{password}\n").as_bytes(),
                    RUN_SECS,
                )
                .map_err(failed)
        }
    }
}

fn report_one(ctx: &Ctx, step: &Step, job: &Job, reply: &Reply) -> Remote {
    if let Some(note) = &reply.note {
        if note.failed {
            ui::mark(Mark::Fail, &format!("{}  {}", job.machine, note.text));
        } else {
            ui::mark(
                Mark::Step,
                &format!("{}  {}", job.machine, ui::out().dim(&note.text)),
            );
        }
    }
    let Some(said) = &reply.said else {
        return Remote::Failed;
    };
    let log = keep_log(ctx, job, step, said);
    let remote = said_outcome(said, step.outcome);
    match said {
        Ok(o) => (step.show)(job, o, remote),
        Err(e) => ui::mark(Mark::Fail, &format!("{}  ssh failed: {e}", job.machine)),
    }
    if remote == Remote::Failed && !step.in_terminal() {
        ui::line(&format!(
            "    {}",
            ui::out().dim(&ui::tilde(&ctx.home, &log))
        ));
    }
    reply.remote(step)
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
    let asks = step.in_terminal();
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
        let went = report_one(ctx, step, &jobs[i], reply);
        reached.went.insert(jobs[i].machine.clone(), went);
        tally(&mut reached, went);
        finished += 1;
        if let Some(s) = &spinner {
            s.detail(&format!("{finished} of {}", jobs.len()));
        }
    };
    let (before, args, at, root) = (step.before, step.args, step.at, step.root);
    let here = Here::read(ctx);
    let cut = Mutex::new(BTreeSet::new());
    let work = |job: &Job| {
        in_this_repository(ctx, &here, job, |stand| {
            let note = before.and_then(|before| before(&here, job, stand));
            let stopped = note.as_ref().is_some_and(|n| n.stops);
            let said = (!stopped).then(|| reach_as(ctx, job, (args, at), root));
            if said.as_ref().is_some_and(was_cut) {
                cut.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(job.machine.clone());
            }
            Reply { note, said }
        })
    };
    let failed = |reply: &Reply| reply.remote(step) == Remote::Failed;
    let result = rollout::run(&jobs, rollout, &work, &failed, &mut done);
    if let Some(s) = spinner {
        s.stop();
    }
    halt_note(&jobs, &result);
    reached.cut = cut.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(reached)
}

fn was_cut(said: &Said) -> bool {
    match said {
        Ok(o) => o.code == 255 && !remote::never_connected(&o.stderr),
        Err(_) => true,
    }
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
    let unpushed = remote::unpushed(ctx).filter(|_| !others(ctx, only).is_empty());
    if let Some(unpushed) = unpushed {
        let (why, command, _) = unpushed_text(&unpushed);
        ui::failure(&ui::Failure {
            what: "Nothing applied".into(),
            why: vec![why],
            commands: vec![command.into()],
        });
        return Ok(1);
    }
    let sync =
        |here: &Here, job: &Job, stand: Option<Stand>| sync_there(ctx, here, job, stand).note();
    let step = Step {
        args: "apply --yes",
        at: None,
        outcome: if matches!(root, Root::Each) {
            &apply_outcome_in_terminal
        } else {
            &apply_outcome
        },
        show: &|job, answer, remote| apply_show(root, job, answer, remote),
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
            reached.idle_mark(),
            &format!("Nothing applied; {} skipped.", machines(reached.skipped)),
        );
        reached.idle()
    } else {
        ui::done(Mark::Ok, &format!("Applied on {}.", machines(reached.done)));
        0
    }
}

fn apply_outcome(answer: &Output) -> Remote {
    match answer.code {
        0 => Remote::Done,
        1 if left_unread(answer).is_some() => Remote::Done,
        2 if answer.stdout_str().contains("for a decision") => Remote::Skipped,
        _ => Remote::Failed,
    }
}

fn apply_outcome_in_terminal(answer: &Output) -> Remote {
    match answer.code {
        0 | commands::ONLY_UNREADABLE => Remote::Done,
        2 => Remote::Skipped,
        _ => Remote::Failed,
    }
}

fn shown_lines(m: &str, answer: &Output) {
    let _forced = ui::force();
    let lead = if ui::ui().quiet {
        format!("{m}  ")
    } else {
        "    ".into()
    };
    let said = answer.stdout_str();
    for l in said
        .lines()
        .chain(answer.stderr.lines())
        .filter(|l| worth_showing(l) && !journal::is_for_the_fleet(l.trim()))
    {
        ui::line(&format!("{lead}{l}"));
    }
}

fn told(answer: &Output) -> String {
    answer
        .stdout_str()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !journal::is_for_the_fleet(l.trim()))
        .map(remote_mark)
        .unwrap_or("")
        .to_string()
}

fn run_named(answer: &Output) -> Option<Option<u64>> {
    let said = answer.stdout_str();
    said.lines()
        .rev()
        .find_map(|l| journal::read_name(l.trim()))
}

fn left_unread(answer: &Output) -> Option<String> {
    if answer.code == commands::ONLY_UNREADABLE {
        return Some(
            "applied; some entries were left out, heimr status there shows the reason".into(),
        );
    }
    let last = told(answer);
    let reasons = commands::REASONS_ABOVE.iter();
    let start = reasons
        .copied()
        .find_map(|end| last.strip_suffix('.')?.strip_suffix(end));
    let here = match start {
        Some(start) => format!("{start}, and heimr status on that Mac shows the reason."),
        None => last.clone(),
    };
    if last.starts_with("Nothing to apply; ")
        && (start.is_some() || last.ends_with(" not readable."))
    {
        return Some(here);
    }
    let left_out = [
        " is not readable and was left out.",
        " are not readable and were left out.",
    ];
    if start.is_none() && !left_out.iter().any(|end| last.ends_with(end)) {
        return None;
    }
    let said = answer.stdout_str();
    let differs = |l: &str| remote_mark(l).starts_with("still differs: ");
    let applied = said
        .lines()
        .rfind(|l| remote_mark(l).starts_with("Applied "))
        .filter(|_| !said.lines().any(differs))?;
    (!worth_showing(applied)).then(|| format!("{} {here}", remote_mark(applied)))
}

fn apply_show(root: &Root, job: &Job, answer: &Output, remote: Remote) {
    let m = &job.machine;
    shown_lines(m, answer);
    let told = told(answer);
    let unread = left_unread(answer);
    match (remote, unread) {
        (Remote::Skipped, _) => ui::mark(
            Mark::Warn,
            &format!("{m}  nothing applied; entries there are new or in conflict and wait for a decision at that Mac"),
        ),
        (Remote::Failed, _) if answer.code == 255 => failed_on(
            m,
            255,
            Some(&unreachable_why(&job.target, &answer.stderr)),
        ),
        (Remote::Failed, _) => {
            let rights = missing_rights(root, answer).map(String::from);
            failed_on(m, answer.code, left_undone(rights, answer).as_deref());
        }
        (_, Some(unread)) => ui::mark(Mark::Warn, &format!("{m}  {unread}")),
        _ => ui::mark(
            Mark::Ok,
            &format!(
                "{m}  {}",
                ui::out().dim(if told.is_empty() { "applied" } else { &told })
            ),
        ),
    }
}

fn left_undone(rights: Option<String>, answer: &Output) -> Option<String> {
    let stdout = answer.stdout_str();
    let asks = areas::headless::ASKS_FOR_A_PASSWORD;
    let for_a_password = asks.split_once(';').map_or(asks, |(said, _)| said);
    let at_the_screen = [
        (for_a_password, "automatic login asks for the password of its account, so a user has to run heimr apply headless --all in a terminal at the screen of that Mac, outside tmux"),
        (areas::default_apps::OVER_SSH, "macOS asks at the screen before it changes a default app, so a user has to run heimr apply default_apps at that Mac"),
    ];
    let times = at_the_screen.map(|(said, why)| (stdout.matches(said).count(), why));
    let asked: usize = times.iter().map(|(count, _)| count).sum();
    if asked == 0 {
        return rights;
    }
    let counted = rights.is_none().then_some(asked);
    let mut reasons: Vec<String> = rights.into_iter().collect();
    let left = times.iter().filter(|(count, _)| *count > 0);
    reasons.extend(left.map(|(_, why)| why.to_string()));
    reasons.extend(undone_besides(answer, counted));
    Some(reasons.join("; "))
}

fn undone_besides(answer: &Output, asked: Option<usize>) -> Option<String> {
    if answer.stderr.lines().any(is_failure) {
        let why = remote_error(&answer.stderr);
        let why = ui::foreign(&why, FOREIGN_LINE);
        return Some(format!("apply also failed there: {why}"));
    }
    let said = answer.stdout_str();
    let missed = said.lines().rev().map(remote_mark).find_map(|l| {
        let applied = l.strip_prefix("Applied ")?;
        let (_, missed) = applied
            .strip_suffix(" skipped or failed.")?
            .rsplit_once(", ")?;
        missed.parse::<usize>().ok()
    });
    let marked = said.lines().map(remote_mark);
    let differ = marked.filter(|l| l.starts_with("still differs: ")).count();
    let others = missed.unwrap_or(0).saturating_sub(asked?) + differ;
    (others > 0).then(|| {
        format!(
            "{} could not be applied there either, and heimr status on that Mac shows the reason",
            n(others, "other entry", "other entries")
        )
    })
}

fn missing_rights(root: &Root, answer: &Output) -> Option<&'static str> {
    let stdout = answer.stdout_str();
    let said = |text: &str| stdout.contains(text) || answer.stderr.contains(text);
    let asks = said("needs administrator rights; heimr apply in a terminal asks for them");
    if said("rights, and none were given") || (asks && matches!(root, Root::Once(_))) {
        return Some(
            "administrator rights were not granted on that Mac, so the password was missing or wrong",
        );
    }
    if said("sudo needs root; run") {
        return Some(
            "Touch ID for sudo there needs administrator rights, and --sudo each gives them",
        );
    }
    (asks || said("settings need root; run")).then_some(
        "some changes there need administrator rights, and --sudo each or --sudo once gives them",
    )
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
    let refresh = |_: &Here, job: &Job, _: Option<Stand>| refresh_copy(ctx, job, binary.as_deref());
    let step = Step {
        args: if no_quit {
            "upgrade --yes --no-quit"
        } else {
            "upgrade --yes"
        },
        at: None,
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

fn refresh_copy(ctx: &Ctx, job: &Job, binary: Option<&[u8]>) -> Option<Note> {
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
        return Some(Note::plain(format!(
            "the heimr copy there remains at {had}, because that machine runs {system}"
        )));
    }
    if !probe.fits() {
        return Some(Note::plain(format!(
            "the heimr copy on that Mac remains at {had}, because that Mac is {} and this heimr is built for {}",
            probe.arch,
            setup::own_arch()
        )));
    }
    let Some(binary) = binary else {
        return Some(Note::failed(
            "this heimr could not read its own executable, so the copy there remains unchanged"
                .into(),
        ));
    };
    let command = setup::copy_command(&ctx.machine);
    match ctx.sys.run_input(
        "ssh",
        &ssh_args(&job.target, &command),
        &setup::framed(binary),
    ) {
        Ok(o) if o.ok() => Some(Note::plain(format!(
            "heimr {} copied there, replacing {had}",
            setup::own_version()
        ))),
        Ok(o) => Some(Note::failed(format!(
            "copying heimr failed: {}",
            remote_error(&o.stderr)
        ))),
        Err(e) => Some(Note::failed(format!("copying heimr failed: {e:#}"))),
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
    shown_lines(m, answer);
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
        Remote::Skipped => ui::mark(Mark::Warn, &format!("{m}  {}", o.dim(&told))),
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
            reached.idle_mark(),
            &format!("Nothing upgraded; {} skipped.", machines(skipped)),
        );
        reached.idle()
    }
}

fn local_rows(ctx: &Ctx, state: &mut State) -> Result<Vec<Row>> {
    let rows = commands::collect(ctx, state, None, None)?;
    commands::remember_here(ctx, &rows, state);
    machine_readable::here(ctx, &rows);
    Ok(rows)
}

fn local_counts(ctx: &Ctx, state: &mut State) -> Result<Counts> {
    Ok(counted(&local_rows(ctx, state)?))
}

fn counted(rows: &[Row]) -> Counts {
    let mut c = Counts::default();
    for r in rows {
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
    c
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

pub(crate) fn others(ctx: &Ctx, only: Option<&str>) -> Vec<String> {
    targets(ctx, only)
        .into_iter()
        .map(|(m, _)| m)
        .filter(|m| *m != ctx.machine)
        .collect()
}

fn here_wanted(ctx: &Ctx, only: Option<&str>) -> bool {
    !ctx.only_controls()
        && wanted(only)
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
        remote::Look::default()
    } else {
        remote::reports(ctx, &machines)?
    };
    let shown = Shown {
        machines: &machines,
        look: &look,
        silent: &BTreeMap::new(),
    };
    show_reports(ctx, state, only, &shown)
}

struct Shown<'a> {
    machines: &'a [String],
    look: &'a remote::Look,
    silent: &'a BTreeMap<String, String>,
}

fn show_reports(ctx: &Ctx, state: &mut State, only: Option<&str>, shown: &Shown) -> Result<i32> {
    let Shown {
        machines,
        look,
        silent,
    } = *shown;
    let mut t = pull_table();
    let mut unread = Vec::new();
    if here_wanted(ctx, only) {
        let rows = local_rows(ctx, state)?;
        unread = agent::unread_names(&rows);
        t.row(here_row(ctx, &counted(&rows)));
    }
    let now = agent::now();
    let mut found = Pulled::default();
    for m in machines {
        if let Some(why) = silent.get(m) {
            let why = ui::as_typed(why, "heimr fleet");
            machine_readable::no_answer(m, &why);
            t.row(note_row(m, String::new(), "no answer".into(), why));
            continue;
        }
        found.count(m, look.seen.get(m), now);
        machine_readable::seen(m, look.seen.get(m), now);
        t.row(seen_row(m, look.seen.get(m), now));
    }
    state.save(ctx.sys)?;
    ui::table(&t);
    if !unread.is_empty() {
        ui::left_out_note(&format!(
            "{}: {} could not be read, so the numbers leave it out",
            ctx.machine,
            agent::listing(&unread)
        ));
    }
    let notes = [&found.unread, &found.stuck, &found.waiting];
    for note in notes.into_iter().flatten() {
        ui::left_out_note(note);
    }
    if !silent.is_empty() {
        return Ok(direct::without_answer(silent.len(), machines.len()));
    }
    if let Some(code) = odd_end(ctx, machines.len(), &found) {
        return Ok(code);
    }
    Ok(pull_summary(
        machines.len(),
        found.silent,
        found.doubtful,
        found.failed,
        found.stale,
    ))
}

fn odd_end(ctx: &Ctx, asked: usize, found: &Pulled) -> Option<i32> {
    if found.doubtful + found.failed + found.stale > 0 {
        return None;
    }
    if !found.unread.is_empty() {
        return Some(unread_done(found.unread.len()));
    }
    if !found.stuck.is_empty() {
        return Some(stuck_done(found.stuck.len(), found.unfetched));
    }
    if found.renamed > 0 {
        return Some(renamed_done(found.renamed));
    }
    let off = found.silent > 0 && switched_off_for_all(ctx);
    off.then(|| switched_off_done(asked, found.silent))
}

#[derive(Default)]
struct Pulled {
    renamed: usize,
    silent: usize,
    doubtful: usize,
    failed: usize,
    stale: usize,
    unread: Vec<String>,
    stuck: Vec<String>,
    unfetched: usize,
    waiting: Vec<String>,
}

impl Pulled {
    fn count(&mut self, m: &str, seen: Option<&Seen>, now: u64) {
        let r = match seen {
            Some(Seen::Trusted(r)) => r,
            Some(Seen::Untrusted(_)) => {
                self.doubtful += 1;
                return;
            }
            Some(Seen::Renamed(_)) => {
                self.renamed += 1;
                return;
            }
            _ => {
                self.silent += 1;
                return;
            }
        };
        self.waiting.extend(over_ssh_note(m, r));
        if remote::stopped(r) {
            self.silent += 1;
        } else if !r.ok {
            self.failed += 1;
        } else if remote::stale(r, now) {
            self.stale += 1;
        } else {
            if !r.unread.is_empty() {
                self.unread.push(format!(
                    "{m}: {} could not be read there, so the numbers leave it out",
                    agent::listing(&r.unread)
                ));
            }
            self.stuck.extend(stuck_note(m, r));
            self.waiting.extend(blocked_note(m, r));
            self.unfetched += usize::from(agent::failing_fetches(r).is_some());
            self.waiting.extend(login_note(m, r));
            self.waiting.extend(secrets_note(m, r));
        }
    }
}

fn stuck_note(m: &str, r: &agent::Report) -> Option<String> {
    apart_note(m, r).filter(|_| !r.caught_up)
}

pub(crate) fn blocked_note(m: &str, r: &agent::Report) -> Option<String> {
    let why = r.blocked.as_ref()?;
    let behind = r.behind.as_deref();
    let step = behind.and_then(|behind| behind.strip_suffix(agent::STEP_OPEN));
    let is_told = step.is_some_and(|step| why.starts_with(step)) && !r.caught_up;
    (!is_told).then(|| format!("{m}: the agent applies nothing, because {why}"))
}

fn held_back_note(m: &str, r: &agent::Report) -> Option<String> {
    let notes: Vec<String> = [stuck_note(m, r), blocked_note(m, r)]
        .into_iter()
        .flatten()
        .collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

fn apart_note(m: &str, r: &agent::Report) -> Option<String> {
    let stuck = stuck_by(r)?;
    Some(works_apart(
        m,
        match (&r.behind, &r.branch) {
            (None, Some(there)) => stuck.or_left_out(m, there),
            _ => stuck,
        },
    ))
}

pub(crate) fn stuck_in_overview(m: &str, r: &agent::Report) -> Option<String> {
    let stuck = stuck_by(r).filter(|_| !r.caught_up)?;
    Some(works_apart(m, stuck))
}

fn works_apart(m: &str, stuck: Stuck) -> String {
    if stuck.why.starts_with(agent::FETCH_FAILS) {
        return stuck.with_way(format!(
            "{m} receives no new commits, because {}",
            stuck.why
        ));
    }
    stuck.with_way(format!(
        "{m} works with other commits than the repository, because {}",
        stuck.why
    ))
}

fn stuck_by(r: &agent::Report) -> Option<Stuck> {
    Some(match (r.behind.as_deref(), &r.branch, &r.apart) {
        (Some(agent::NO_BRANCH), ..) => Stuck::new(agent::NO_BRANCH, agent::BRANCH_WAY),
        (Some(agent::NO_UPSTREAM), ..) => Stuck::new(agent::NO_UPSTREAM, agent::UPSTREAM_WAY),
        (Some(agent::NOT_PUSHED), ..) => Stuck::new(agent::NOT_PUSHED, agent::PUSH_WAY),
        (Some(why), ..) if why.ends_with(agent::STEP_OPEN) => Stuck::new(why, agent::STEP_WAY),
        (Some(why), ..) if why.starts_with(agent::FETCH_FAILS) => {
            Stuck::new(why, agent::fetch_way(why, "that Mac"))
        }
        (Some(why), ..) => Stuck::new(why, "run heimr sync on that Mac"),
        (None, Some(there), Some(here)) => Stuck::elsewhere(there, here),
        _ => return None,
    })
}

fn waits_for_login(r: &Report) -> bool {
    r.notes.iter().any(|note| note == agent::NO_SESSION)
}

pub(crate) fn login_note(m: &str, r: &Report) -> Option<String> {
    waits_for_login(r).then(|| format!("{m}: {}", agent::NO_SESSION))
}

pub(crate) fn secrets_note(m: &str, r: &Report) -> Option<String> {
    let told = r.notes.iter().any(|note| note == agent::NO_NOTES);
    told.then(|| format!("{m}: {}", agent::NO_NOTES))
}

pub(crate) fn over_ssh_note(m: &str, r: &Report) -> Option<String> {
    r.over_ssh.then(|| {
        format!("{m}: this is its last answer over SSH, because its report in the repository is older or missing; if this persists, {m} cannot push its reports or an old one was put back")
    })
}

fn switched_off_for_all(ctx: &Ctx) -> bool {
    remote::cap(ctx) == Some(remote::Mode::Off)
}

fn switched_off_done(asked: usize, silent: usize) -> i32 {
    let who = if silent == asked {
        "No other machine reports".to_string()
    } else {
        format!("{} of {} report", asked - silent, machines(asked))
    };
    ui::done(
        Mark::Step,
        &format!("{who}; {OFF_FOR_ALL} keeps remote control off on every Mac."),
    );
    0
}

fn renamed_done(count: usize) -> i32 {
    let their = if count == 1 {
        "has not reported under its"
    } else {
        "have not reported under their"
    };
    let text = format!("{} {their} new name yet.", machines(count));
    ui::done(Mark::Warn, &text);
    1
}

fn stuck_done(count: usize, unfetched: usize) -> i32 {
    ui::done(
        Mark::Warn,
        &if unfetched == count {
            let get = if count == 1 { "receives" } else { "receive" };
            format!("{} {get} no new commits.", machines(count))
        } else if unfetched > 0 {
            format!(
                "{count} machines work with other commits than the repository or receive no new ones."
            )
        } else if count == 1 {
            "1 machine works with other commits than the repository.".to_string()
        } else {
            format!("{count} machines work with other commits than the repository.")
        },
    );
    1
}

pub(crate) fn seen_row(m: &str, seen: Option<&Seen>, now: u64) -> Vec<String> {
    let (reported, last) = match seen {
        Some(Seen::Trusted(r)) => return reported_row(m, r, now),
        Some(Seen::Untrusted(why)) => ("not trusted", ui::as_typed(why, "heimr fleet")),
        Some(Seen::Renamed(why)) => ("old name", why.clone()),
        _ => ("no report", String::new()),
    };
    let mut row = vec![m.to_string(), String::new(), reported.to_string()];
    row.extend(std::iter::repeat_n(String::new(), 5));
    row.push(last);
    row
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

fn unread_text(count: usize) -> String {
    format!(
        "{} left areas out because they could not be read.",
        machines(count)
    )
}

fn unread_done(count: usize) -> i32 {
    ui::done(Mark::Warn, &unread_text(count));
    1
}

fn here_row(ctx: &Ctx, c: &Counts) -> Vec<String> {
    let grant = remote::load_grant(ctx).ok().flatten();
    vec![
        format!("{} (here)", ctx.machine),
        remote::effective(ctx, grant.as_ref()).name().to_string(),
        "now".into(),
        c.in_sync.to_string(),
        c.apply.to_string(),
        c.capture.to_string(),
        c.conflict.to_string(),
        c.new.to_string(),
        String::new(),
    ]
}

fn note_row(m: &str, mode: String, age: String, note: String) -> Vec<String> {
    let mut row = vec![m.to_string(), mode, age];
    row.extend(std::iter::repeat_n(String::new(), 5));
    row.push(note);
    row
}

fn failure(r: &Report) -> String {
    let found = |wanted: &dyn Fn(&str) -> bool| r.notes.iter().find(|note| wanted(note));
    r.why
        .as_ref()
        .or_else(|| found(&|note| note.contains("nothing applied")))
        .or(r.notes.last())
        .cloned()
        .unwrap_or_else(|| "no reason given".into())
}

pub fn reported_row(m: &str, r: &Report, now: u64) -> Vec<String> {
    let mode = r.mode.clone().unwrap_or_else(|| "off".into());
    let mut age = format!("{} ago", remote::span(now.saturating_sub(r.at)));
    if remote::stopped(r) {
        let last = match last_request(r) {
            last if last.is_empty() => String::new(),
            last => format!("; last request {last}"),
        };
        return note_row(m, mode, age, format!("stopped reporting{last}"));
    }
    if remote::stale(r, now) {
        age.push_str(" (stale)");
    }
    if !r.ok {
        return note_row(m, mode, age, format!("failed: {}", failure(r)));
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

fn pull_problem(asked: usize, doubtful: usize, failed: usize, stale: usize) -> Option<i32> {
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
        return Some(1);
    }
    if failed > 0 {
        ui::done(
            Mark::Fail,
            &format!(
                "{} of {} last reported a failed run; the last column shows the reason.",
                failed,
                machines(asked)
            ),
        );
        return Some(1);
    }
    if stale > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} not updated for too long; it may be offline, or a client is holding an old report back. A Mac that was replaced or has a new logic board needs `heimr agent install` there once.",
                if stale == 1 {
                    "1 report was".to_string()
                } else {
                    format!("{stale} reports were")
                }
            ),
        );
        return Some(1);
    }
    None
}

pub fn pull_summary(
    asked: usize,
    silent: usize,
    doubtful: usize,
    failed: usize,
    stale: usize,
) -> i32 {
    if let Some(code) = pull_problem(asked, doubtful, failed, stale) {
        return code;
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
                "{} of {} report; the others have remote control off or no agent, and {} sets them up.",
                asked - silent,
                machines(asked),
                ui::with_prefix("heimr fleet add")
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
    let wanted = machines.len();
    let mut checked = Checked::default();
    let machines = without_stopped(ctx, machines, command, &mut checked);
    if machines.is_empty() {
        return Ok(not_sent(command, "no Mac asked can take one now"));
    }
    let sent = remote::send_after(ctx, &machines, &ask, &mut checked)?;
    let machines = without_held(machines, &sent, command);
    if machines.is_empty() {
        return Ok(not_sent(
            command,
            "every Mac asked still has a request waiting",
        ));
    }
    if let Some(why) = &sent.doubt {
        return Ok(may_have_arrived(&machines, &sent, why));
    }
    machine_readable::asked(&machines);
    let left_out = only.map_or(0, |_| wanted - machines.len());
    ui::mark(
        Mark::Step,
        &format!(
            "Asked {} for {command}; the request remains valid until {}.",
            machines.join(", "),
            agent::local_time(sent.req.expires)
        ),
    );
    if wait == 0 {
        ui::blank();
        ui::hint("heimr fleet status", "shows the answers once they arrive");
        return Ok(concluded((Mark::Ok, "Request sent.".into(), 0), left_out));
    }
    let look = remote::wait_after(ctx, &machines, &sent, wait, &mut checked)?;
    let gone = replaced_unread(ctx, &machines, &look, &sent);
    let replies = Replies {
        machines: &machines,
        look: &look,
        sent: std::slice::from_ref(&sent),
        gone: &gone,
        wait,
        left_out,
        direct: false,
    };
    if command == "plan" {
        return show_plan(ctx, state, only, &replies);
    }
    Ok(show_answers(&replies))
}

fn may_have_arrived(machines: &[String], sent: &Sent, why: &remote::Doubt) -> i32 {
    let command = &sent.req.command;
    let until = agent::local_time(sent.req.expires);
    for m in machines {
        machine_readable::no_answer(m, &why.broke);
    }
    ui::failure(&ui::Failure {
        what: format!("heimr cannot determine whether the {command} request was sent"),
        why: vec![
            why.broke.clone(),
            why.after.clone(),
            format!(
                "if it arrived, {} may still take it until {until}; a new {command} request replaces it",
                machines.join(", ")
            ),
        ],
        commands: vec!["heimr fleet status".into()],
    });
    1
}

fn replaced_unread(
    ctx: &Ctx,
    machines: &[String],
    look: &remote::Look,
    sent: &Sent,
) -> remote::Instead {
    let silent: Vec<(&str, &Sent)> = machines
        .iter()
        .filter(|m| look.open.contains(*m))
        .map(|m| (m.as_str(), sent))
        .collect();
    remote::replaced(ctx, &silent)
}

fn not_sent(command: &str, why: &str) -> i32 {
    ui::done(Mark::Warn, &format!("No {command} request sent; {why}."));
    1
}

fn no_request_note(ctx: &Ctx, m: &str, why: &str) {
    machine_readable::not_asked(m, why);
    if switched_off_for_all(ctx) {
        ui::mark(
            Mark::Warn,
            &format!(
                "{OFF_FOR_ALL} keeps remote control off on every Mac, so {m} receives no request"
            ),
        );
    } else {
        ui::mark(Mark::Warn, why);
    }
}

fn without_stopped(
    ctx: &Ctx,
    machines: Vec<String>,
    command: &str,
    checked: &mut Checked,
) -> Vec<String> {
    let Ok(look) = remote::reports_since(ctx, &machines, checked) else {
        return machines;
    };
    let off = |m: &String| matches!(look.seen.get(m), Some(Seen::Trusted(r)) if remote::stopped(r));
    let (stopped, rest): (Vec<String>, Vec<String>) = machines.into_iter().partition(off);
    for m in &stopped {
        let why = format!(
            "remote control is off on {m}, so it receives no request; heimr remote setup on that Mac switches it on"
        );
        no_request_note(ctx, m, &why);
    }
    let rest = without_renamed(rest, &look);
    let trusted = remote::load_fleet(ctx).trusted;
    let unknown = |m: &String| {
        matches!(look.seen.get(m), Some(Seen::Missing))
            && !look.unfetched.contains(m)
            && !trusted.contains_key(m)
    };
    let (never, rest): (Vec<String>, Vec<String>) = rest.into_iter().partition(unknown);
    for m in &never {
        let why = format!(
            "{m} has never reported through the repository, so it receives no request; `{} {}` sets it up",
            ui::with_prefix("heimr fleet add"),
            quoted_names(&[m])
        );
        no_request_note(ctx, m, &why);
    }
    if remote::lasting(command) {
        note_apart(&rest, &look);
    }
    rest
}

fn without_renamed(machines: Vec<String>, look: &remote::Look) -> Vec<String> {
    let old = |m: &String| match look.seen.get(m) {
        Some(Seen::Renamed(why)) => Some(why),
        _ => None,
    };
    for (m, why) in machines.iter().filter_map(|m| Some((m, old(m)?))) {
        let why = format!("{m} receives no request: {why}");
        machine_readable::not_asked(m, &why);
        ui::mark(Mark::Warn, &why);
    }
    machines.into_iter().filter(|m| old(m).is_none()).collect()
}

fn note_apart(machines: &[String], look: &remote::Look) {
    for m in machines {
        match look.seen.get(m) {
            Some(Seen::Trusted(r)) if r.apart.is_some() => {
                apart_note(m, r).iter().for_each(|note| ui::note(note));
            }
            _ => {}
        }
    }
}

fn without_held(machines: Vec<String>, sent: &Sent, command: &str) -> Vec<String> {
    for (m, waiting) in &sent.held {
        let why = format!("{m} may not have taken its {waiting} request yet, so it receives no {command} request; try again after it has answered the {waiting}");
        machine_readable::not_asked(m, &why);
        ui::mark(Mark::Warn, &why);
    }
    machines
        .into_iter()
        .filter(|m| !sent.held.iter().any(|(h, _)| h == m))
        .collect()
}

const TOOK_ITS_PLACE: &str =
    "another request took its place in the repository, and no answer has arrived; that Mac may still be working on it";

fn outcome<'a>(
    look: &'a remote::Look,
    machine: &str,
    sent: &Sent,
    gone: &remote::Instead,
) -> Option<Result<&'a Answer, String>> {
    let answered = if look.open.contains(machine) {
        None
    } else {
        remote::answer_for(look.seen.get(machine), sent)
    };
    answered.or_else(|| {
        let there = gone.get(machine)?.as_deref();
        let why = remote::read_instead(look.seen.get(machine), sent, there);
        Some(Err(why.unwrap_or(TOOK_ITS_PLACE).into()))
    })
}

fn silence(look: &remote::Look, machine: &str, wait: u64) -> String {
    match look.seen.get(machine) {
        Some(Seen::Untrusted(why)) => format!(
            "no answer within {wait} s, and {}",
            ui::as_typed(why, "heimr fleet")
        ),
        _ => format!("no answer within {wait} s"),
    }
}

fn asleep_note(req: &Request) {
    ui::blank();
    ui::note(&format!(
        "a Mac that is asleep processes the request when it wakes, until {}; {} shows its answer",
        agent::local_time(req.expires),
        ui::with_prefix("heimr fleet status")
    ));
    ui::note("a Mac that does not allow the key this Mac signs with, or whose permission ran out, reports this only at its next regular agent run; heimr remote status on that Mac shows both");
}

struct Replies<'a> {
    machines: &'a [String],
    look: &'a remote::Look,
    sent: &'a [Sent],
    gone: &'a remote::Instead,
    wait: u64,
    left_out: usize,
    direct: bool,
}

impl<'a> Replies<'a> {
    fn request(&self) -> &'a Request {
        &self.sent[0].req
    }

    fn sent_to(&self, machine: &str) -> &'a Sent {
        let names_it = |s: &&Sent| s.req.machines.iter().any(|m| m == machine);
        self.sent.iter().find(names_it).unwrap_or(&self.sent[0])
    }

    fn outcome(&self, machine: &str) -> Option<Result<&'a Answer, String>> {
        outcome(self.look, machine, self.sent_to(machine), self.gone)
    }
}

fn concluded((mark, mut text, code): (Mark, String, i32), left_out: usize) -> i32 {
    if left_out == 0 {
        ui::done(mark, &text);
        return code;
    }
    text.push_str(&format!(" {} received no request.", machines(left_out)));
    ui::done(Mark::Warn, &text);
    1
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
    let logins = login_notes(replies);
    if silent > 0 {
        asleep_note(replies.request());
    }
    if refused > 0 && replies.direct {
        return Ok(direct::without_answer(refused, replies.machines.len()));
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
    Ok(concluded(plan_end(&results, logins), replies.left_out))
}

fn login_notes(replies: &Replies) -> usize {
    let mut count = 0;
    for m in replies.machines {
        let Some(Seen::Trusted(r)) = replies.look.seen.get(m) else {
            continue;
        };
        if let Some(note) = login_note(m, r) {
            ui::note(&note);
            count += 1;
        }
    }
    count
}

fn login_wait(count: usize) -> String {
    let wait = if count == 1 { "waits" } else { "wait" };
    format!("{} {wait} for a login at the screen", machines(count))
}

fn plan_end(
    results: &BTreeMap<String, Result<Counts, String>>,
    logins: usize,
) -> (Mark, String, i32) {
    let answered: Vec<&Counts> = results.values().filter_map(|r| r.as_ref().ok()).collect();
    let unread = answered.iter().filter(|c| c.unread).count();
    if unread > 0 {
        return (Mark::Warn, unread_text(unread), 1);
    }
    let pending: usize = answered.iter().map(|c| c.apply + c.conflict + c.new).sum();
    if pending > 0 {
        let waiting = answered
            .iter()
            .filter(|c| c.apply + c.conflict + c.new > 0)
            .count();
        let text = format!(
            "{} pending on {}.",
            n(pending, "change", "changes"),
            machines(waiting)
        );
        return (Mark::Step, text, 2);
    }
    let nothing = format!("Nothing to apply on {}", machines(results.len()));
    if logins > 0 {
        let text = format!("{nothing}; {}.", login_wait(logins));
        return (Mark::Step, text, 0);
    }
    (Mark::Ok, format!("{nothing}."), 0)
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
        let Some(Ok(a)) = replies.outcome(m) else {
            continue;
        };
        let Some((there, here)) = other_commit(replies.sent_to(m), a) else {
            continue;
        };
        count += 1;
        let reason = match replies.look.seen.get(m) {
            Some(Seen::Trusted(r)) if !r.ok => Some(format!("its last run failed: {}", failure(r))),
            Some(Seen::Trusted(r)) => apart_note(m, r),
            _ => None,
        };
        ui::note(&match reason {
            Some(why) => format!("{m} answered for commit {there} while this Mac is at {here}; {why}"),
            None => format!(
                "{m} answered for commit {there} while this Mac is at {here}; either this Mac's repo differs from the remote, which {} or {} here resolves, or the fetch there failed",
                ui::with_prefix("heimr commit --push"),
                ui::with_prefix("heimr sync")
            ),
        });
    }
    count
}

type PlanRow = (String, Result<Counts, String>);

fn plan_answers(replies: &Replies) -> (Vec<PlanRow>, usize, usize) {
    let Replies {
        machines,
        look,
        wait,
        ..
    } = *replies;
    let (mut refused, mut silent) = (0, 0);
    let mut rows = Vec::new();
    for m in machines {
        machine_readable::answered(m, replies);
        let seen = look.seen.get(m);
        let row = match replies.outcome(m) {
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
                Err(ui::as_typed(&why, "heimr fleet"))
            }
            None => {
                silent += 1;
                Err(silence(look, m, wait))
            }
        };
        rows.push((m.clone(), row));
    }
    (rows, refused, silent)
}

fn too_old_for(a: &Answer) -> Option<String> {
    let why = a.reason.as_deref()?;
    let unknown = why.contains("is not a request heimr knows") || why.contains("unknown field");
    (a.outcome == "refused" && unknown).then(|| {
        "refused: the heimr there is older and does not support this request; update it there first"
            .into()
    })
}

fn answer_line(a: &Answer) -> String {
    if let Some(why) = too_old_for(a) {
        return why;
    }
    if a.outcome != "done" {
        return format!(
            "{}: {}",
            a.outcome,
            a.reason.clone().unwrap_or_else(|| "no reason given".into())
        );
    }
    match a.command.as_str() {
        "apply" if a.applied.is_empty() => NOTHING_TO_APPLY.into(),
        "apply" => format!("applied {}", a.applied.len()),
        "undo" if a.applied.is_empty() => remote::NOTHING_TO_UNDO.into(),
        "undo" => format!("reverted {}", a.applied.len()),
        "upgrade" if a.applied.is_empty() => "nothing upgraded".into(),
        "upgrade" => format!("upgraded {}", a.applied.len()),
        _ => a.lines.first().cloned().unwrap_or_default(),
    }
}

fn answer_detail(a: &Answer) {
    let o = ui::out();
    let _forced = (a.outcome != "done" || left_waiting(a)).then(ui::force);
    let mut shown: Vec<String> = Vec::new();
    if a.outcome == "failed" || a.command != "doctor" {
        let said = [NOTHING_TO_APPLY, remote::NOTHING_TO_UNDO];
        let reasons = a.lines.iter().filter(|l| !said.contains(&l.as_str()));
        shown.extend(reasons.cloned());
    }
    shown.extend(a.left.iter().cloned());
    if !ui::ui().quiet {
        let mark = if a.command == "undo" { "back:" } else { "+" };
        shown.extend(a.applied.iter().map(|x| format!("{mark} {x}")));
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
    logins: usize,
}

fn show_answers(replies: &Replies) -> i32 {
    let tally = answer_marks(replies);
    let Answered {
        good,
        bad,
        silent,
        changed,
        logins,
    } = tally;
    let request = replies.request();
    if silent > 0 {
        asleep_note(request);
    }
    let later = if silent > 0 {
        format!(", {silent} not answered yet")
    } else {
        String::new()
    };
    let asked = replies.machines.len();
    if bad > 0 {
        let text = if request.command == "doctor" {
            format!("Problems on {bad} of {}{later}.", machines(asked))
        } else {
            format!("{bad} of {} did not succeed{later}.", machines(asked))
        };
        ui::done(Mark::Fail, &text);
        return 1;
    }
    if silent > 0 {
        ui::done(Mark::Warn, &format!("{good} answered, {silent} not yet."));
        return 1;
    }
    let text = match request.command.as_str() {
        "apply" => format!("Done on {}: {changed} applied", machines(good)),
        "undo" => format!("Done on {}: {changed} reverted", machines(good)),
        "upgrade" => format!("Done on {}: {changed} upgraded", machines(good)),
        _ => format!("No problem on {}", machines(good)),
    };
    let end = if logins > 0 {
        (Mark::Step, format!("{text}; {}.", login_wait(logins)), 0)
    } else {
        (Mark::Ok, format!("{text}."), 0)
    };
    concluded(end, replies.left_out)
}

fn settings_wait(replies: &Replies, machine: &str) -> bool {
    let req = replies.request();
    req.command == "apply" && waits_there(&req.areas, replies.look.seen.get(machine))
}

fn waits_there(areas: &[String], seen: Option<&Seen>) -> bool {
    let asked = areas.is_empty()
        || areas
            .iter()
            .any(|a| AreaKind::parse(a).is_some_and(AreaKind::needs_session));
    asked && matches!(seen, Some(Seen::Trusted(r)) if waits_for_login(r))
}

fn left_waiting(a: &Answer) -> bool {
    !a.left.is_empty() || (a.command == "upgrade" && !a.lines.is_empty())
}

fn good_mark(m: &str, a: &Answer, waits: bool) {
    let o = ui::out();
    let mut line = answer_line(a);
    if waits && a.applied.is_empty() {
        line.push_str(" without a login");
    }
    let mark = if waits || left_waiting(a) {
        Mark::Warn
    } else {
        Mark::Ok
    };
    ui::mark(mark, &format!("{m}  {}", o.dim(&line)));
    if waits {
        ui::line(&format!("    {}", o.dim(agent::NO_SESSION)));
    }
}

fn again_after_the_login(m: &str, replies: &Replies) {
    let req = replies.request();
    let mut again = format!("heimr fleet apply --machines {}", shell_quote(m));
    if !req.areas.is_empty() {
        again.push_str(&format!(" --areas {}", req.areas.join(",")));
    }
    if req.new {
        again.push_str(" --new");
    }
    if replies.direct {
        again.push_str(" --direct");
    }
    let text = format!("this request does not wait for it; run `{again}` after the login");
    ui::line(&format!("    {}", ui::out().dim(&text)));
}

fn answer_marks(replies: &Replies) -> Answered {
    let Replies {
        machines,
        look,
        wait,
        ..
    } = *replies;
    let o = ui::out();
    let mut tally = Answered::default();
    for m in machines {
        machine_readable::answered(m, replies);
        match replies.outcome(m) {
            None => {
                tally.silent += 1;
                ui::mark(
                    Mark::Warn,
                    &format!("{m}  {}", o.dim(&silence(look, m, wait))),
                );
            }
            Some(Err(why)) => {
                tally.bad += 1;
                let why = ui::as_typed(&why, "heimr fleet");
                ui::mark(Mark::Fail, &format!("{m}  {why}"));
            }
            Some(Ok(a)) => {
                let fine = a.outcome == "done" && (a.command != "doctor" || a.left.is_empty());
                if fine {
                    tally.good += 1;
                    tally.changed += a.applied.len();
                    let waits = settings_wait(replies, m);
                    tally.logins += usize::from(waits);
                    good_mark(m, a, waits);
                    if waits {
                        again_after_the_login(m, replies);
                    }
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
        what: match command {
            "upgrade" => "Nothing upgraded".into(),
            "undo" => "Nothing reverted".into(),
            _ => "Nothing applied".into(),
        },
        why: vec![why.to_string()],
        commands: vec![again],
    });
    2
}
