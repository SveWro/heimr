use crate::ctx::Ctx;
use crate::plistutil;
use crate::system::{Output, System};
use crate::ui;
use plist::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const FOLDER: &str = "Library/LaunchAgents";
pub const OWN: &str = "dev.heimr.";
const OF_HOMEBREW: [&str; 2] = ["homebrew.", "sh.brew."];
const NO_SUCH_SERVICE: i32 = 113;
const STILL_STOPPING: i32 = 36;
const STOP_WAIT: Duration = Duration::from_secs(10);
const ANSWER_SECS: u64 = 20;
const CHANGE_SECS: u64 = 60;

pub fn rel(label: &str) -> String {
    format!("{FOLDER}/{label}.plist")
}

pub fn label_at(rel: &str) -> Option<&str> {
    let name = rel.strip_prefix(FOLDER)?.strip_prefix('/')?;
    name.strip_suffix(".plist")
        .filter(|label| label_problem(label).is_none())
}

pub fn label_problem(label: &str) -> Option<String> {
    let plain = !label.is_empty()
        && !label.starts_with(['-', '.'])
        && !label.contains('/')
        && !label.chars().any(char::is_control)
        && label.trim() == label;
    if !plain {
        return Some(
            "is not the name of a property list (no paths, no leading - or ., without .plist)"
                .into(),
        );
    }
    if label.to_lowercase().ends_with(".plist") {
        return Some("ends in .plist; write the label without it".into());
    }
    if label.to_lowercase().starts_with(OWN) {
        return Some("belongs to heimr itself; heimr agent and heimr remote look after it".into());
    }
    if OF_HOMEBREW.iter().any(|p| label.starts_with(p)) {
        return Some("belongs to Homebrew; list the formula under brew instead".into());
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Job {
    pub label: Option<String>,
    pub program: Option<String>,
    pub arguments: Vec<String>,
    globs: bool,
}

impl Job {
    pub fn parse(bytes: &[u8]) -> Option<Job> {
        let d = plistutil::try_parse_dict(bytes)?;
        let text = |key: &str| d.get(key).and_then(Value::as_string).map(String::from);
        let list = d.get("ProgramArguments").and_then(Value::as_array);
        let words = list.into_iter().flatten().filter_map(Value::as_string);
        Some(Job {
            label: text("Label"),
            program: text("Program"),
            arguments: words.map(String::from).collect(),
            globs: d.get("EnableGlobbing").is_some(),
        })
    }

    pub fn runs(&self) -> Option<&str> {
        let first = self.arguments.first();
        self.program.as_ref().or(first).map(String::as_str)
    }

    pub fn words(&self, home: &Path) -> String {
        let Some(program) = self.runs() else {
            return "names no program".into();
        };
        let shown = ui::tilde(home, Path::new(program));
        match self.arguments.len().saturating_sub(1) {
            0 => format!("runs {shown}"),
            1 => format!("runs {shown} with 1 argument"),
            more => format!("runs {shown} with {more} arguments"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    pub path: Option<String>,
    pub running: bool,
    pub exit: Option<String>,
    program: Option<String>,
    arguments: Option<Vec<String>>,
}

fn plain(word: &str) -> bool {
    word.trim() == word && word.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

impl Loaded {
    pub fn parse(text: &str) -> Loaded {
        let mut out = Loaded::default();
        let mut inside: Option<bool> = None;
        for line in text.lines().skip(1) {
            let word = line.trim();
            if let Some(arguments) = inside {
                if line.starts_with("\t}") {
                    inside = None;
                } else if arguments {
                    out.arguments
                        .get_or_insert_with(Vec::new)
                        .push(word.to_string());
                }
                continue;
            }
            if word.ends_with('{') {
                inside = Some(word == "arguments = {");
                continue;
            }
            if let Some((key, value)) = word.split_once(" = ") {
                out.take(key, value.trim());
            }
        }
        out
    }

    fn take(&mut self, key: &str, value: &str) {
        match key {
            "path" => self.path = Some(value.to_string()),
            "state" => self.running = value == "running",
            "program" => self.program = Some(value.to_string()),
            "last exit code" => self.failed(value, "exit code"),
            "last terminating signal" => self.failed(value, "signal"),
            _ => {}
        }
    }

    fn failed(&mut self, value: &str, what: &str) {
        let harmless = value.starts_with('(') || value == "0" || value.starts_with("0:");
        if !harmless {
            let short = value.split(':').next().unwrap_or(value);
            self.exit = Some(format!("{what} {}", ui::foreign(short, 24)));
        }
    }

    pub fn fails(&self) -> bool {
        !self.running && self.exit.is_some()
    }

    pub fn differs(&self, job: &Job) -> bool {
        if job.globs {
            return false;
        }
        let program = match (&self.program, &job.program) {
            (Some(here), Some(there)) if plain(there) => here != there,
            _ => false,
        };
        let arguments = match &self.arguments {
            Some(here) if !job.arguments.is_empty() && job.arguments.iter().all(|a| plain(a)) => {
                *here != job.arguments
            }
            _ => false,
        };
        program || arguments
    }
}

fn target(uid: &str, label: &str) -> String {
    format!("gui/{uid}/{label}")
}

pub fn ask(sys: &dyn System, args: &[&str]) -> anyhow::Result<Output> {
    sys.run_timeout("launchctl", args, ANSWER_SECS)
}

pub fn change(sys: &dyn System, args: &[&str]) -> anyhow::Result<Output> {
    sys.run_timeout("launchctl", args, CHANGE_SECS)
}

pub fn loaded(ctx: &Ctx, uid: &str, label: &str) -> Option<Option<Loaded>> {
    let out = ask(ctx.sys, &["print", &target(uid, label)]).ok()?;
    match out.code {
        0 => Some(Some(Loaded::parse(&out.stdout_str()))),
        NO_SUCH_SERVICE => Some(None),
        _ => None,
    }
}

pub fn disabled(ctx: &Ctx, uid: &str) -> Vec<String> {
    let out = ask(ctx.sys, &["print-disabled", &format!("gui/{uid}")]).ok();
    let text = out.filter(|o| o.ok()).map(|o| o.stdout_str());
    crate::areas::headless::parse_disabled(&text.unwrap_or_default())
        .into_iter()
        .filter(|(_, on)| !on)
        .map(|(label, _)| label)
        .collect()
}

fn judged(what: &str, out: anyhow::Result<Output>) -> Result<(), String> {
    let out = match out {
        Ok(out) if out.ok() => return Ok(()),
        Ok(out) => out,
        Err(e) => return Err(format!("{e:#}")),
    };
    let first = out.stderr.lines().map(str::trim).find(|l| !l.is_empty());
    let said = first.map_or_else(|| format!("code {}", out.code), String::from);
    Err(format!("launchctl {what} failed: {said}"))
}

fn asked(ctx: &Ctx, args: &[&str]) -> Result<(), String> {
    judged(args[0], change(ctx.sys, args))
}

pub fn unload(ctx: &Ctx, uid: &str, label: &str) -> Result<(), String> {
    if loaded(ctx, uid, label) == Some(None) {
        return Ok(());
    }
    let answer = match change(ctx.sys, &["bootout", &target(uid, label)]) {
        Ok(out) if out.code == STILL_STOPPING => Ok(()),
        out => judged("bootout", out),
    };
    let start = Instant::now();
    loop {
        match loaded(ctx, uid, label) {
            Some(None) => return Ok(()),
            None => return answer,
            Some(Some(_)) if answer.is_err() || start.elapsed() > STOP_WAIT => break,
            Some(Some(_)) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    answer.and(Err(format!(
        "it is still loaded {} seconds after launchctl bootout",
        STOP_WAIT.as_secs()
    )))
}

pub fn load(ctx: &Ctx, uid: &str, label: &str) -> Result<(), String> {
    let path: PathBuf = ctx.home.join(rel(label));
    unload(ctx, uid, label)?;
    asked(ctx, &["enable", &target(uid, label)])?;
    asked(
        ctx,
        &["bootstrap", &format!("gui/{uid}"), &path.to_string_lossy()],
    )
}

pub fn disable(ctx: &Ctx, uid: &str, label: &str) -> Result<(), String> {
    asked(ctx, &["disable", &target(uid, label)])
}
