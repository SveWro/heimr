use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::fleet;
use crate::output::n;
use crate::projects;
use crate::remote::{self, Seen};
use crate::system::System;
use crate::ui::{self, Mark};
use crate::{agent, agent::Report};
use anyhow::{Context, Result};
use std::path::Path;

#[derive(Default)]
struct Tally {
    rows: Vec<Vec<String>>,
    notes: Vec<String>,
    unread: Vec<String>,
    waiting: Vec<String>,
    unadvised: Vec<String>,
    failed: usize,
    asked: usize,
    silent: usize,
    look: usize,
    doubtful: usize,
}

fn open<'a>(sys: &'a dyn System, repo: &Path, machine: Option<String>) -> Result<Ctx<'a>> {
    let bytes = crate::ctx::read_config(sys, repo)?
        .with_context(|| format!("no {CONFIG_FILE} in {}", ui::tilde(&sys.home(), repo)))?;
    let config =
        Config::parse(&String::from_utf8_lossy(&bytes))?.with_base(crate::base::read(sys, repo)?);
    let mut ctx = Ctx::without_config(sys, Some(repo.to_path_buf()), machine, None)?;
    ctx.desired = config.desired_for(&ctx.machine)?;
    ctx.config = config;
    Ok(ctx)
}

fn spoken(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

fn named(text: &str, project: &str) -> String {
    text.replace("heimr fleet ", &format!("heimr --project {project} fleet "))
}

fn waits(r: &Report) -> bool {
    r.to_apply + r.to_capture + r.conflicts + r.new > 0
}

impl Tally {
    fn count(&mut self, project: &str, machine: &str, seen: Option<&Seen>) {
        self.asked += 1;
        let now = agent::now();
        let mut row = fleet::seen_row(machine, seen, now);
        let last = row.pop().unwrap_or_default();
        row.insert(0, project.to_string());
        self.rows.push(row);
        if let Some(Seen::Trusted(r)) = seen {
            let note = fleet::over_ssh_note(machine, r);
            self.notes.extend(note.map(|n| format!("{project}: {n}")));
        }
        if self.needs_look(project, machine, seen, (&last, now)) {
            self.look += 1;
            if self.waiting.last().map(String::as_str) != Some(project) {
                self.waiting.push(project.to_string());
            }
        }
    }

    fn needs_look(
        &mut self,
        project: &str,
        machine: &str,
        seen: Option<&Seen>,
        (last, now): (&str, u64),
    ) -> bool {
        match seen {
            Some(Seen::Trusted(r)) if remote::stopped(r) => {
                self.silent += 1;
                false
            }
            Some(Seen::Trusted(r)) if !r.ok => {
                self.failed += 1;
                self.notes.push(format!("{project}: {machine} {last}"));
                true
            }
            Some(Seen::Trusted(r)) if remote::stale(r, now) => {
                self.doubtful += 1;
                self.notes.push(format!(
                    "{project}: {machine} has not reported for over {}; it may be offline, or a client is holding an old report back",
                    remote::span(remote::renewed_within(r))
                ));
                true
            }
            Some(Seen::Trusted(r)) if !r.unread.is_empty() => {
                self.doubtful += 1;
                self.notes.push(format!(
                    "{project}: {machine} could not read {}, so the numbers leave it out",
                    agent::listing(&r.unread)
                ));
                true
            }
            Some(Seen::Trusted(r)) => {
                let stuck = fleet::stuck_in_overview(machine, r);
                let doubt = stuck.is_some();
                self.doubtful += usize::from(doubt);
                let notes = [
                    stuck,
                    fleet::blocked_note(machine, r),
                    fleet::login_note(machine, r),
                    fleet::secrets_note(machine, r),
                ];
                let notes = notes.into_iter().flatten();
                self.notes
                    .extend(notes.map(|note| format!("{project}: {note}")));
                doubt || waits(r)
            }
            Some(Seen::Untrusted(why)) => {
                self.doubtful += 1;
                self.notes.push(format!(
                    "{project}: {machine} is not trusted: {}",
                    named(why, project)
                ));
                true
            }
            Some(Seen::Renamed(why)) => {
                self.doubtful += 1;
                self.notes.push(format!("{project}: {machine}: {why}"));
                true
            }
            _ => {
                self.silent += 1;
                false
            }
        }
    }

    fn ask(&mut self, ctx: &Ctx, project: &str) -> Result<()> {
        if ctx.config.root.settings.advice == Some(false) {
            self.unadvised.push(project.to_string());
        }
        let machines = fleet::others(ctx, None);
        if machines.is_empty() {
            self.notes
                .push(format!("{project}: {CONFIG_FILE} lists no other Mac"));
            return Ok(());
        }
        let look = remote::reports(ctx, &machines)?;
        for m in &machines {
            self.count(project, m, look.seen.get(m));
        }
        Ok(())
    }

    fn summary(&self, projects: usize) -> (Mark, String, i32) {
        let machines = n(self.asked, "machine", "machines");
        let mut text = match (self.asked, self.look) {
            (0, _) => "No other machine to show".to_string(),
            (_, 0) if self.silent == self.asked => "No machine reports yet".to_string(),
            (_, 0) if self.silent > 0 => format!(
                "{} of {machines} {}, and nothing waits there",
                self.asked - self.silent,
                if self.asked - self.silent == 1 {
                    "reports"
                } else {
                    "report"
                }
            ),
            (_, 0) => format!("Nothing is pending on {machines}"),
            (_, look) => format!(
                "{look} of {machines} {} attention, in {}",
                if look == 1 { "needs" } else { "need" },
                spoken(&self.waiting)
            ),
        };
        if !self.unread.is_empty() {
            text = format!(
                "{} of {} could not be read. {text}",
                self.unread.len(),
                n(projects, "project", "projects")
            );
        }
        let (mark, code) = if !self.unread.is_empty() || self.failed > 0 {
            (Mark::Fail, 1)
        } else if self.doubtful > 0 {
            (Mark::Warn, 1)
        } else if self.look + self.silent > 0 || self.asked == 0 {
            (Mark::Step, 0)
        } else {
            (Mark::Ok, 0)
        };
        (mark, format!("{text}."), code)
    }
}

fn table(rows: &[Vec<String>]) -> ui::Table {
    let mut t = ui::Table::new(&[
        "project", "machine", "mode", "reported", "in sync", "apply", "capture", "conflict", "new",
    ]);
    for column in 4..9 {
        t = t.align(column, ui::Align::Right);
    }
    for row in rows {
        t.row(row.clone());
    }
    t
}

pub fn status(sys: &dyn System, machine: Option<&str>) -> Result<i32> {
    let listed = projects::listed(sys)?;
    if listed.is_empty() {
        return Ok(projects::none_listed());
    }
    let mut tally = Tally::default();
    let spinner = ui::Spinner::start("Reading the reports");
    for (name, repo) in &listed {
        spinner.detail(name);
        let asked =
            open(sys, repo, machine.map(String::from)).and_then(|ctx| tally.ask(&ctx, name));
        if let Err(e) = asked {
            tally
                .unread
                .push(format!("{name}: {}", named(&format!("{e:#}"), name)));
        }
    }
    spinner.stop();
    ui::table(&table(&tally.rows));
    for why in &tally.unread {
        let (first, rest) = why.split_once('\n').unwrap_or((why, ""));
        ui::mark(Mark::Fail, first);
        for line in rest.lines() {
            ui::explain(Mark::Fail, line);
        }
    }
    for note in &tally.notes {
        ui::note(note);
    }
    let hints: Vec<(String, String)> = tally
        .waiting
        .iter()
        .filter(|p| !tally.unadvised.contains(p))
        .map(|p| {
            (
                format!("heimr --project {p} fleet plan"),
                "asks what waits there".to_string(),
            )
        })
        .collect();
    ui::hints(&hints);
    let (mark, text, code) = tally.summary(listed.len());
    ui::done(mark, &text);
    Ok(code)
}
