use super::*;
use serde::Serialize;
use std::cell::RefCell;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Pending {
    status: String,
    entry: String,
}

#[derive(Debug, Clone, Serialize)]
struct Asked {
    command: String,
    outcome: String,
    reason: Option<String>,
    sent: String,
    changed: Vec<String>,
    left: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Machine {
    machine: String,
    here: bool,
    state: &'static str,
    problem: Option<String>,
    mode: Option<String>,
    reported: Option<String>,
    heimr: Option<String>,
    macos: Option<String>,
    commit: Option<String>,
    in_sync: Option<usize>,
    apply: Option<usize>,
    capture: Option<usize>,
    conflict: Option<usize>,
    new: Option<usize>,
    unmanaged: Option<usize>,
    unread: Option<Vec<String>>,
    updates: Option<usize>,
    pending: Option<Vec<Pending>>,
    pending_more: Option<usize>,
    findings: Option<Vec<String>>,
    last_request: Option<Asked>,
}

type Found = BTreeMap<String, Machine>;

thread_local! {
    static FOUND: RefCell<Option<Found>> = const { RefCell::new(None) };
}

fn note(m: &str, change: impl FnOnce(&mut Machine)) {
    FOUND.with_borrow_mut(|found| {
        if let Some(found) = found {
            let entry = found.entry(m.to_string()).or_default();
            entry.machine = m.to_string();
            change(entry);
        }
    });
}

pub fn as_json(ctx: &Ctx, only: Option<&str>, run: impl FnOnce() -> Result<i32>) -> Result<i32> {
    let _alone = ui::json_alone();
    if let Some(code) = refuse_unknown(ctx, only) {
        if code == 0 {
            ui::json("[]");
        }
        return Ok(code);
    }
    FOUND.set(Some(Found::new()));
    let ran = run();
    let mut found = FOUND.take().unwrap_or_default();
    let code = ran?;
    for m in others(ctx, only) {
        found.entry(m.clone()).or_insert(Machine {
            machine: m,
            state: "not_asked",
            ..Default::default()
        });
    }
    let list: Vec<&Machine> = found.values().collect();
    ui::json(&serde_json::to_string_pretty(&list)?);
    Ok(code)
}

fn count(entry: &mut Machine, c: &Counts) {
    entry.in_sync = Some(c.in_sync);
    entry.apply = Some(c.apply);
    entry.capture = Some(c.capture);
    entry.conflict = Some(c.conflict);
    entry.new = Some(c.new);
    entry.unmanaged = Some(c.unmanaged);
}

fn wait_for(entry: &mut Machine, pending: Vec<Pending>, more: usize) {
    entry.pending = Some(pending);
    entry.pending_more = Some(more);
}

fn waits(status: Status) -> Option<&'static str> {
    match status {
        Status::Apply => Some("apply"),
        Status::New => Some("new"),
        Status::Conflict => Some("conflict"),
        _ => None,
    }
}

pub(super) fn here(ctx: &Ctx, rows: &[Row]) {
    note(&ctx.machine, |entry| {
        let grant = remote::load_grant(ctx).ok().flatten();
        entry.here = true;
        entry.state = "ok";
        entry.mode = Some(remote::effective(ctx, grant.as_ref()).name().to_string());
        entry.reported = Some(ui::iso(agent::now()));
        entry.heimr = Some(env!("CARGO_PKG_VERSION").into());
        entry.macos = agent::macos_version(ctx);
        entry.commit = repo::head(ctx.sys, &ctx.repo);
        entry.unread = Some(agent::unread_names(rows));
        entry.updates = commands::updates_waiting(ctx, rows);
        count(entry, &counted(rows));
        let pending = rows.iter().filter_map(|r| {
            Some(Pending {
                status: waits(r.status)?.into(),
                entry: r.entry.label.clone(),
            })
        });
        wait_for(entry, pending.collect(), 0);
    });
}

fn request(a: &Answer) -> Asked {
    Asked {
        command: a.command.clone(),
        outcome: a.outcome.clone(),
        reason: a.reason.clone(),
        sent: ui::iso(a.seq / 1000),
        changed: a.applied.clone(),
        left: a.left.clone(),
    }
}

pub(crate) fn state_of(r: &Report, now: u64) -> (&'static str, Option<String>) {
    if remote::stopped(r) {
        ("off", None)
    } else if !r.ok {
        ("failed", Some(failure(r)))
    } else if remote::stale(r, now) {
        ("stale", None)
    } else {
        ("ok", None)
    }
}

fn report(entry: &mut Machine, r: &Report) {
    entry.mode = Some(r.mode.clone().unwrap_or_else(|| "off".into()));
    entry.reported = Some(ui::iso(r.at));
    entry.heimr = Some(r.version.clone()).filter(|v| !v.is_empty());
    entry.macos = r.macos.clone();
    entry.commit = r.commit.clone();
    entry.updates = r.updates;
    entry.last_request = r.answer.as_ref().map(request);
    if r.ok && !remote::stopped(r) {
        entry.unread = Some(r.unread.clone());
        count(entry, &counts_of(r));
    }
}

pub(super) fn seen(m: &str, seen: Option<&Seen>, now: u64) {
    note(m, |entry| match seen {
        Some(Seen::Trusted(r)) => {
            (entry.state, entry.problem) = state_of(r, now);
            if entry.problem.is_none() {
                entry.problem = held_back_note(m, r);
            }
            report(entry, r);
        }
        Some(Seen::Untrusted(why)) => {
            entry.state = "not_trusted";
            entry.problem = Some(ui::as_typed(why, "heimr fleet"));
        }
        Some(Seen::Renamed(why)) => {
            entry.state = "no_report";
            entry.problem = Some(why.clone());
        }
        _ => entry.state = "no_report",
    });
}

pub(super) fn not_asked(m: &str, why: &str) {
    note(m, |entry| {
        entry.state = "not_asked";
        entry.problem = Some(why.to_string());
    });
}

pub(super) fn asked(machines: &[String]) {
    for m in machines {
        note(m, |entry| entry.state = "asked");
    }
}

pub(super) fn no_answer(m: &str, why: &str) {
    note(m, |entry| {
        entry.state = "no_answer";
        entry.problem = Some(why.to_string());
    });
}

pub(super) fn over_ssh(m: &str, counts: &Result<Counts, String>, stuck: Option<&str>) {
    match counts {
        Ok(c) => note(m, |entry| {
            entry.state = "ok";
            entry.problem = stuck.map(String::from);
            count(entry, c);
        }),
        Err(why) => no_answer(m, why),
    }
}

pub(super) fn rows_there(m: &str, said: Option<&Said>) {
    let Some(Ok(said)) = said else {
        return;
    };
    let rows = serde_json::from_slice::<Vec<serde_json::Value>>(&said.stdout).unwrap_or_default();
    let text = |r: &serde_json::Value, key: &str| r[key].as_str().map(|t| ui::foreign(t, 300));
    let unread = |r: &serde_json::Value| r["unreadable"].as_bool() == Some(true);
    note(m, |entry| {
        let left_out = rows.iter().filter(|r| unread(r));
        entry.unread = Some(left_out.filter_map(|r| text(r, "label")).collect());
        let pending = rows.iter().filter(|r| !unread(r)).filter_map(|r| {
            let status = text(r, "status")?;
            ["apply", "new", "conflict"]
                .contains(&status.as_str())
                .then_some(())?;
            let entry = text(r, "label")?;
            Some(Pending { status, entry })
        });
        wait_for(entry, pending.collect(), 0);
    });
}

fn listed(a: &Answer) -> Vec<Pending> {
    let split = |line: &String| {
        let (status, entry) = line.split_once(": ")?;
        Some(Pending {
            status: status.into(),
            entry: entry.into(),
        })
    };
    a.left.iter().filter_map(split).collect()
}

fn found_there(a: &Answer) -> Vec<String> {
    let cut = remote::left_unnamed(&a.lines) > 0;
    let last = a.lines.last().filter(|_| cut);
    let notes = a.lines.iter().filter(|l| l.starts_with("note: "));
    let notes = notes.chain(last);
    a.left.iter().chain(notes).cloned().collect()
}

pub(super) fn answered(m: &str, replies: &Replies) {
    let seen = replies.look.seen.get(m);
    let a = match replies.outcome(m) {
        None => return no_answer(m, &silence(replies.look, m, replies.wait)),
        Some(Err(why)) => return no_answer(m, &ui::as_typed(&why, "heimr fleet")),
        Some(Ok(a)) => a,
    };
    note(m, |entry| {
        if let Some(Seen::Trusted(r)) = seen {
            report(entry, r);
        }
        entry.last_request = Some(request(a));
        if a.outcome != "done" {
            entry.state = if a.outcome == "refused" {
                "refused"
            } else {
                "failed"
            };
            entry.problem = Some(answer_line(a));
            return;
        }
        entry.state = "ok";
        if let Some((there, here)) = other_commit(replies.sent_to(m), a) {
            entry.problem = Some(format!(
                "answered for commit {there} while this Mac is at {here}"
            ));
        }
        match a.command.as_str() {
            "plan" => wait_for(entry, listed(a), remote::left_unnamed(&a.left)),
            "doctor" => entry.findings = Some(found_there(a)),
            _ => {}
        }
    });
}
