use crate::areas::services::{listed_name, ServiceKind};
use crate::ctx::Ctx;
use crate::output::shell_quote;
use crate::prune::short;
use crate::runner::BREW_ENV;
use crate::ui::{self, Failure};
use serde_json::Value;
use std::path::PathBuf;

const LIST: [&str; 3] = ["services", "list", "--json"];
const LIST_SECS: u64 = 60;
pub const CHANGE_SECS: u64 = 120;
const FOR_ALL: &str = "/Library/LaunchDaemons";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Service {
    name: String,
    root: bool,
}

#[derive(Default)]
pub struct Services {
    found: Vec<Service>,
    unread: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub status: String,
    pub file: PathBuf,
    pub exit: Option<i64>,
    pub root: bool,
    pub at_login: bool,
}

impl Listed {
    fn of(ctx: &Ctx, v: &Value) -> Listed {
        let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default();
        let file = PathBuf::from(text("file"));
        let for_all = file.starts_with(FOR_ALL);
        Listed {
            name: text("name").to_string(),
            status: text("status").to_string(),
            exit: v.get("exit_code").and_then(Value::as_i64),
            root: for_all || text("user") == "root",
            at_login: file.starts_with(ctx.home.join(crate::launchd::FOLDER)),
            file,
        }
    }

    pub fn idle(&self) -> bool {
        ["", "none"].contains(&self.status.as_str())
    }

    fn holds(&self) -> bool {
        !self.idle() || self.at_login || self.file.starts_with(FOR_ALL)
    }
}

fn read(ctx: &Ctx) -> Option<Vec<Service>> {
    let mut found = list(ctx)?;
    found.retain(Listed::holds);
    let service = |s: Listed| Service {
        name: s.name,
        root: s.root,
    };
    Some(found.into_iter().map(service).collect())
}

pub fn list(ctx: &Ctx) -> Option<Vec<Listed>> {
    let out = ctx.sys.run_env_timeout("brew", &LIST, &BREW_ENV, LIST_SECS);
    let out = out.ok()?;
    let text = out.stdout_str();
    if !out.ok() {
        return None;
    }
    if text.trim().is_empty() {
        return Some(Vec::new());
    }
    let list: Vec<Value> = serde_json::from_str(&text).ok()?;
    Some(list.iter().map(|v| Listed::of(ctx, v)).collect())
}

pub fn still_declared(ctx: &Ctx, formulae: &[&str]) {
    for name in formulae.iter().map(|f| short(f)) {
        if listed_name(&ctx.desired, ServiceKind::Brew, name).is_some() {
            ui::note(&format!(
                "the repo still lists the service {name}; heimr services remove {} removes it from the list",
                shell_quote(name)
            ));
        }
    }
}

fn joined(names: &[&str]) -> String {
    names.join(", ")
}

impl Services {
    pub fn of(ctx: &Ctx, formulae: &[&str]) -> Services {
        if formulae.is_empty() {
            return Services::default();
        }
        let Some(mut found) = read(ctx) else {
            return Services {
                found: Vec::new(),
                unread: true,
            };
        };
        found.retain(|s| formulae.iter().any(|f| short(f) == s.name));
        Services {
            found,
            unread: false,
        }
    }

    fn names(&self, root: bool) -> Vec<&str> {
        let of_kind = self.found.iter().filter(|s| s.root == root);
        of_kind.map(|s| s.name.as_str()).collect()
    }

    pub fn show(&self) {
        let own = self.names(false);
        if !own.is_empty() {
            let (it, its) = match own.len() {
                1 => ("it", "its"),
                _ => ("them", "their"),
            };
            ui::note(&format!(
                "{}; heimr stops {it} and removes {its} start at login first",
                running(&own, "")
            ));
        }
        let rooted = self.names(true);
        if !rooted.is_empty() {
            ui::note(&format!(
                "{}; stop {} by hand first with `{}`",
                running(&rooted, " of root"),
                if rooted.len() == 1 { "it" } else { "them" },
                stop_line(&rooted, true)
            ));
        }
        if self.unread {
            ui::note("Homebrew did not report which services run; `brew services stop <name>` stops one before its formula is removed");
        }
    }

    fn refusal(&self) -> Option<Failure> {
        let rooted = self.names(true);
        (!rooted.is_empty()).then(|| Failure {
            what: running(&rooted, " of root"),
            why: vec![
                "heimr does not run Homebrew as root, so nothing was removed; stop it first, then run the command again".into(),
            ],
            commands: vec![stop_line(&rooted, true)],
        })
    }

    pub fn stop_first(&self, ctx: &Ctx) -> Result<Stopped, i32> {
        if let Some(failure) = self.refusal() {
            ui::failure(&failure);
            return Err(2);
        }
        self.stop(ctx).map_err(|failure| {
            ui::failure(&failure);
            1
        })
    }

    fn stop(&self, ctx: &Ctx) -> Result<Stopped, Failure> {
        let own = self.names(false);
        if own.is_empty() {
            return Ok(Stopped::default());
        }
        let mut args = vec!["services", "stop"];
        args.extend(&own);
        let spinner = ui::Spinner::start(&format!("stopping {}", joined(&own)));
        let secs = CHANGE_SECS * own.len() as u64;
        let out = ctx.sys.run_env_timeout("brew", &args, &BREW_ENV, secs);
        let left = Services::of(ctx, &own);
        spinner.stop();
        let still = left.names(false);
        if still.is_empty() && !left.unread {
            ui::mark(ui::Mark::Ok, &format!("stopped {}", joined(&own)));
            let names = own.iter().map(|s| s.to_string()).collect();
            return Ok(Stopped { names });
        }
        let stopped: Vec<&str> = match left.unread {
            true => Vec::new(),
            false => own.iter().copied().filter(|s| !still.contains(s)).collect(),
        };
        let mut why: Vec<String> = Vec::new();
        why.extend(match out {
            Ok(out) => said(&out.stderr),
            Err(e) => Some(format!("{e:#}")),
        });
        if !stopped.is_empty() {
            why.push(again(&stopped));
        }
        why.push("nothing was removed".into());
        let still = if left.unread { own } else { still };
        Err(Failure {
            what: format!("{} could not be stopped", joined(&still)),
            why,
            commands: vec![stop_line(&still, false)],
        })
    }
}

pub(crate) fn said(text: &str) -> Option<String> {
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let bare = last.trim_start_matches("Error: ");
    Some(bare.trim_start_matches("Warning: ").to_string())
}

fn stop_line(names: &[&str], root: bool) -> String {
    let sudo = if root { "sudo " } else { "" };
    format!("{sudo}brew services stop {}", names.join(" "))
}

fn running(names: &[&str], whose: &str) -> String {
    let runs = match names.len() {
        1 => "runs as a service",
        _ => "run as services",
    };
    format!("{} {runs}{whose}", joined(names))
}

fn again(names: &[&str]) -> String {
    format!(
        "{} {} stopped; `brew services start {}` starts {} again",
        joined(names),
        if names.len() == 1 { "is" } else { "are" },
        names.join(" "),
        if names.len() == 1 { "it" } else { "them" }
    )
}

#[derive(Default)]
pub struct Stopped {
    names: Vec<String>,
}

impl Stopped {
    pub fn note_left(&self, stays: impl Fn(&str) -> bool) {
        let left: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let left: Vec<&str> = left.into_iter().filter(|s| stays(s)).collect();
        if !left.is_empty() {
            ui::note(&again(&left));
        }
    }
}
