use super::{open_log, write_log, Event, Item, Job, Outcome, Tool, Tracker};
use crate::agent::without_credentials;
use crate::ctx::Ctx;
use crate::ui::{self, Mark};
use anyhow::Result;
use std::ops::Range;
use std::path::Path;

const KEPT_LINES: usize = 400;

pub struct Step {
    pub args: Vec<String>,
    pub items: Range<usize>,
}

pub fn run_steps(ctx: &Ctx, job: &Job, steps: &[Step]) -> Outcome {
    let progress = ui::Progress::start(job.title, job.items.len());
    let mut track = Tracker::new(job.items.len());
    let (mut code, mut log) = (0, None);
    let mut done = 0;
    for step in steps {
        let args: Vec<&str> = step.args.iter().map(String::as_str).collect();
        let to = open_log(ctx, job.tag, job.cmd, &args);
        let names = step_names(&job.items[step.items.clone()]);
        let new = job.items[step.items.clone()].iter().all(|i| i.fresh);
        let verb = if new { "installing" } else { "updating" };
        progress.set(done, &format!("{verb} {names}"));
        let ended = run_step(ctx, job, &args, (&mut track, &progress), to.as_deref());
        log = log.or(to);
        let (step_code, lines) = ended.unwrap_or_else(|e| (127, vec![format!("{e:#}")]));
        if step_code == 0 {
            for i in step.items.clone().filter(|_| job.tool.proves_success()) {
                track.take(Event::Done(i), job.items, &progress);
            }
        } else {
            code = step_code;
            fail_step(&mut track, job, step, (step_code, &lines), &progress);
        }
        done += step.items.len();
        progress.set(done, "");
    }
    progress.stop();
    for e in &track.errors {
        ui::mark(Mark::Fail, &format!("{}: {e}", job.tool.name()));
    }
    track.outcome(code, log)
}

fn step_names(items: &[Item]) -> String {
    match items {
        [one] => one.label.clone(),
        many => crate::output::n(many.len(), "package", "packages"),
    }
}

fn run_step(
    ctx: &Ctx,
    job: &Job,
    args: &[&str],
    (track, progress): (&mut Tracker, &ui::Progress),
    log: Option<&Path>,
) -> Result<(i32, Vec<String>)> {
    let mut lines: Vec<String> = Vec::new();
    let code = ctx.sys.run_lines(job.cmd, args, job.env, &mut |line| {
        let Some(line) = line.map(without_credentials) else {
            return;
        };
        write_log(ctx, log, &ui::sanitize(&line));
        progress.trace(&line);
        for ev in job.tool.events(&line, job.items) {
            track.take(ev, job.items, progress);
        }
        if lines.len() < KEPT_LINES {
            lines.push(line);
        }
    })?;
    Ok((code, lines))
}

fn fail_step(
    track: &mut Tracker,
    job: &Job,
    step: &Step,
    (code, lines): (i32, &[String]),
    progress: &ui::Progress,
) {
    let named = step.items.clone().any(|i| track.failed[i]);
    if named {
        return;
    }
    let why = job
        .tool
        .reason(lines)
        .unwrap_or_else(|| format!("ended with exit {code}"));
    for i in step.items.clone() {
        track.take(Event::Failed(i), job.items, progress);
    }
    let names = step_names(&job.items[step.items.clone()]);
    track.take(Event::Error(format!("{names}: {why}")), job.items, progress);
}

impl Tool {
    fn proves_success(self) -> bool {
        matches!(self, Tool::Npm | Tool::Go)
    }

    fn reason(self, lines: &[String]) -> Option<String> {
        let found = match self {
            Tool::Npm => npm_reason(lines),
            Tool::Uv => uv_reason(lines),
            Tool::Go => go_reason(lines),
            _ => None,
        };
        found.or_else(|| {
            let last = lines.iter().rev().map(|l| l.trim());
            last.filter(|l| !l.is_empty()).map(String::from).next()
        })
    }
}

pub fn npm_reason(lines: &[String]) -> Option<String> {
    let said: Vec<&str> = lines
        .iter()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix("npm error").or(l.strip_prefix("npm ERR!"))
        })
        .map(str::trim)
        .collect();
    let code = said.iter().find_map(|l| l.strip_prefix("code "));
    let facts = [
        "code ",
        "errno ",
        "syscall ",
        "path ",
        "dest ",
        "command ",
        "at ",
        "A complete log",
    ];
    let text = said
        .iter()
        .find(|l| !l.is_empty() && !facts.iter().any(|f| l.starts_with(f)));
    match (code, text) {
        (Some(code), Some(text)) if text.contains(code) => Some(text.to_string()),
        (Some(code), Some(text)) => Some(format!("{code}, {text}")),
        (code, text) => text.or(code.as_ref()).map(|t| t.to_string()),
    }
}

pub fn uv_reason(lines: &[String]) -> Option<String> {
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with("error:"))?;
    let error = lines[start].trim().trim_start_matches("error:").trim();
    let cause = lines[start..]
        .iter()
        .rev()
        .find_map(|l| l.trim().strip_prefix("Caused by:"));
    Some(match cause {
        Some(cause) => format!("{error}: {}", cause.trim()),
        None => error.to_string(),
    })
}

pub fn go_reason(lines: &[String]) -> Option<String> {
    let busy = ["go: downloading ", "go: finding ", "go: extracting ", "# "];
    lines
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !busy.iter().any(|b| l.starts_with(b)))
        .map(|l| l.strip_prefix("go: ").unwrap_or(l).to_string())
}

pub fn editor_events(line: &str, items: &[Item]) -> Vec<Event> {
    let t = line.trim();
    let failed = [
        "Error while updating extension ",
        "Error while installing extension ",
    ]
    .iter()
    .find_map(|p| t.strip_prefix(p))
    .and_then(|rest| rest.split_once(": "));
    let Some((id, why)) = failed else {
        return Vec::new();
    };
    let named = items.iter().position(|i| i.key.eq_ignore_ascii_case(id));
    named
        .map(|i| vec![Event::Failed(i), Event::Error(format!("{id}: {why}"))])
        .unwrap_or_default()
}
