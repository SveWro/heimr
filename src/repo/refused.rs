use super::{below, fed, git, git_file, names, prefix, said, spelling, toplevel, Ctx};
use crate::commands::StagedProblem;
use crate::output::shell_quote;
use crate::system::Output;
use crate::ui;
use anyhow::{bail, Result};
use std::path::PathBuf;

const NOTE: &str = "heimr-refused";
const CHANGES: [&str; 4] = ["--name-only", "--no-renames", "--no-relative", "-z"];

fn asked(ctx: &Ctx, args: &[&str]) -> Option<Output> {
    git(ctx, args).ok().filter(Output::ok)
}

fn id(ctx: &Ctx, args: &[&str]) -> String {
    let told = asked(ctx, args).map(|o| o.stdout_str().trim().to_string());
    told.unwrap_or_default()
}

fn head(ctx: &Ctx) -> String {
    id(ctx, &["rev-parse", "--verify", "-q", "HEAD"])
}

fn index_now(ctx: &Ctx) -> String {
    id(ctx, &["write-tree"])
}

pub(super) struct Note {
    file: PathBuf,
    before: String,
    after: String,
    head: String,
    planned: Vec<String>,
    secrets: Vec<(String, String)>,
}

impl Note {
    pub fn of(ctx: &Ctx, before: &str, paths: &[String]) -> Option<Note> {
        let top = prefix(ctx);
        let planned = paths.iter().map(|path| {
            let path = format!("{top}{}", crate::areas::norm_rel(path));
            path.trim_end_matches('/').to_string()
        });
        let note = Note {
            file: git_file(ctx.sys, &ctx.repo, NOTE)?,
            before: before.to_string(),
            after: String::new(),
            head: head(ctx),
            planned: planned.collect(),
            secrets: Vec::new(),
        };
        note.write(ctx);
        Some(note)
    }

    fn write(&self, ctx: &Ctx) {
        let mut parts = vec![self.before.clone(), self.after.clone(), self.head.clone()];
        parts.extend(self.secrets.iter().map(|(id, path)| format!("{id} {path}")));
        parts.push(String::new());
        parts.extend(self.planned.iter().cloned());
        let _ = ctx.sys.write(&self.file, parts.join("\0").as_bytes(), None);
    }

    fn read(ctx: &Ctx) -> Option<Note> {
        let file = git_file(ctx.sys, &ctx.repo, NOTE)?;
        let text = ctx.sys.read(&file).ok()??;
        let text = String::from_utf8_lossy(&text).into_owned();
        let mut parts = text.split('\0').map(String::from);
        let mut next = || parts.next().unwrap_or_default();
        let (before, after, head) = (next(), next(), next());
        let secrets = parts.by_ref().take_while(|part| !part.is_empty());
        let secrets = secrets.filter_map(|part| {
            let (id, path) = part.split_once(' ')?;
            Some((id.to_string(), path.to_string()))
        });
        Some(Note {
            file,
            before,
            after,
            head,
            secrets: secrets.collect(),
            planned: parts.collect(),
        })
    }

    pub fn complete(&mut self, ctx: &Ctx) {
        self.after = index_now(ctx);
        self.write(ctx);
    }

    pub fn refuse(&mut self, ctx: &Ctx, problems: &[StagedProblem]) {
        let top = prefix(ctx);
        let secrets = problems.iter().filter_map(|p| p.secret.as_ref());
        let secrets = secrets.map(|(id, path)| (id.clone(), format!("{top}{path}")));
        self.secrets = secrets.collect();
        self.secrets.dedup();
        self.write(ctx);
    }

    pub fn forget(&self, ctx: &Ctx) {
        let _ = ctx.sys.remove(&self.file);
    }

    pub fn forget_if_restored(&self, ctx: &Ctx) {
        if index_now(ctx) == self.before {
            self.forget(ctx);
        }
    }

    fn plan_for(&self, path: &str) -> Option<&String> {
        let path = spelling(path);
        let holds = |plan: &&String| {
            let plan = spelling(plan);
            plan.is_empty() || path == plan || below(&path, &plan) || below(&plan, &path)
        };
        self.planned.iter().find(holds)
    }

    fn by_heimr(&self, ctx: &Ctx) -> Option<Vec<String>> {
        let since = |tree: &str| {
            let args = [&["diff-index", "--cached"][..], &CHANGES, &[tree]].concat();
            asked(ctx, &args).map(|out| names(&out))
        };
        if self.after.is_empty() {
            let mut files = since(&self.before)?;
            files.retain(|path| self.plan_for(path).is_some());
            return Some(files);
        }
        let trees = [self.before.as_str(), &self.after];
        let between = [&["diff-tree", "-r"][..], &CHANGES, &trees].concat();
        let mut files = names(&asked(ctx, &between)?);
        let changed = since(&self.after)?;
        files.retain(|path| !changed.contains(path));
        Some(files)
    }

    fn cannot_tell(&self, ctx: &Ctx, files: &[String]) -> anyhow::Error {
        let mut plans: Vec<&String> = Vec::new();
        for path in files {
            let plan = self.plan_for(path).filter(|plan| below(path, plan));
            let plan = plan.unwrap_or(path);
            if !plans.contains(&plan) {
                plans.push(plan);
            }
        }
        let how = match head(ctx).is_empty() {
            true => "rm --cached -r -f -q",
            false => "restore --staged",
        };
        let plans: Vec<String> = plans.iter().map(|p| shell_quote(p)).collect();
        anyhow::anyhow!(
            "heimr had staged files for a commit that did not go through, and Git no longer knows what was staged before that, so nothing was committed; `git -C {} {how} -- {}` takes {} back out and leaves the files as they are, and then `heimr commit` goes on",
            toplevel(ctx),
            plans.join(" "),
            crate::agent::listing(files)
        )
    }

    fn tell_committed(&self, ctx: &Ctx) {
        let held = |(id_then, path): &&(String, String)| {
            let now = format!("HEAD:{path}");
            id(ctx, &["rev-parse", "--verify", "-q", &now]) == *id_then
        };
        let held = self.secrets.iter().filter(held);
        let held: Vec<String> = held.map(|(_, path)| path.clone()).collect();
        if held.is_empty() {
            return;
        }
        let (are, them) = match held.len() {
            1 => ("is", "it"),
            _ => ("are", "them"),
        };
        ui::warn(&format!(
            "{} {are} in the last commit, although heimr had refused {them} because of a value that looks secret; the history keeps that value even if a later commit takes it out, so replace it where it came from",
            held.join(", ")
        ));
    }
}

fn staged(ctx: &Ctx) -> Result<Vec<String>> {
    let args = ["diff", "--cached", "--name-only", "--no-relative", "-z"];
    let listed = git(ctx, &args)?;
    if !listed.ok() {
        bail!("git diff failed: {}; nothing was committed", said(&listed));
    }
    Ok(names(&listed))
}

fn empty_tree(ctx: &Ctx) -> Result<String> {
    let made = fed(ctx, &["hash-object", "-t", "tree", "--stdin"], &[])?;
    if !made.ok() {
        bail!("git hash-object failed: {}", said(&made));
    }
    Ok(made.stdout_str().trim().to_string())
}

fn take_out(ctx: &Ctx, to: &str, files: &[String]) -> Result<()> {
    let specs = files.iter().map(|p| format!(":(top,literal){p}"));
    let specs: Vec<String> = specs.collect();
    let specs: Vec<&str> = specs.iter().map(String::as_str).collect();
    let from = ["--pathspec-from-file=-", "--pathspec-file-nul"];
    let out = fed(ctx, &[&["reset", "-q", to][..], &from].concat(), &specs)?;
    if !out.ok() {
        bail!(
            "heimr had staged {} for a commit that did not go through, and Git did not take that back out, so nothing was committed: {}",
            files.join(", "),
            said(&out)
        );
    }
    Ok(())
}

pub(super) fn unstage(ctx: &Ctx) -> Result<Vec<String>> {
    let Some(note) = Note::read(ctx) else {
        return Ok(Vec::new());
    };
    note.tell_committed(ctx);
    let mut staged = staged(ctx)?;
    match note.by_heimr(ctx) {
        Some(files) => staged.retain(|path| files.contains(path)),
        None => {
            staged.retain(|path| note.plan_for(path).is_some());
            if !staged.is_empty() {
                return Err(note.cannot_tell(ctx, &staged));
            }
        }
    }
    if !staged.is_empty() {
        let now = head(ctx);
        let to = match (now == note.head, now.is_empty()) {
            (true, _) => note.before.clone(),
            (false, true) => empty_tree(ctx)?,
            (false, false) => now,
        };
        take_out(ctx, &to, &staged)?;
    }
    note.forget(ctx);
    Ok(staged)
}

pub(super) fn tell(ctx: &Ctx, mut taken: Vec<String>) {
    let again = staged(ctx).unwrap_or_default();
    taken.retain(|file| !again.contains(file));
    if !taken.is_empty() {
        ui::note(&format!(
            "heimr had staged {} for a commit that did not go through and took {} back out",
            taken.join(", "),
            if taken.len() == 1 { "it" } else { "them" }
        ));
    }
}
