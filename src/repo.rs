use crate::commands;
use crate::copies;
use crate::ctx::{read_config, Ctx, CONFIG_FILE};
use crate::docs;
use crate::merge::Prefer;
use crate::state::State;
use crate::system::{Output, System};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

pub fn is_git(sys: &dyn System, repo: &Path) -> bool {
    sys.run(
        "git",
        &[
            "-C",
            &repo.to_string_lossy(),
            "rev-parse",
            "--is-inside-work-tree",
        ],
    )
    .map(|o| o.ok())
    .unwrap_or(false)
}

pub fn head(sys: &dyn System, repo: &Path) -> Option<String> {
    sys.run(
        "git",
        &[
            "-C",
            &repo.to_string_lossy(),
            "rev-parse",
            "--short",
            "HEAD",
        ],
    )
    .ok()
    .filter(|o| o.ok())
    .map(|o| o.stdout_str().trim().to_string())
}

pub fn ensure_machine(doc: &mut DocumentMut, machine: &str) -> bool {
    let has_machines = doc
        .get("machine")
        .and_then(|i| i.as_table())
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    if !has_machines || tomlutil::layer_table_ref(doc, &Layer::Machine(machine.into())).is_some() {
        return false;
    }
    tomlutil::layer_table_mut(doc, &Layer::Machine(machine.into()), true).is_some()
}

pub struct Init<'a> {
    pub source: Option<&'a str>,
    pub new: bool,
    pub into: Option<PathBuf>,
    pub machine: Option<String>,
    pub binary: &'a str,
}

enum Folder {
    Free,
    Leftover,
}

pub fn init(sys: &dyn System, init: Init) -> Result<i32> {
    let home = sys.home();
    let dir = init_dir(init.into.clone(), &home);
    let folder = folder_state(sys, &dir, init.new)?;
    let machine = match init.machine.clone().or_else(|| env("HEIMR_MACHINE")) {
        Some(m) => m,
        None => sys.computer_name()?,
    };
    match (init.source, folder) {
        (Some(source), Folder::Free) => clone_into(sys, source, &dir)?,
        (Some(source), Folder::Leftover) => same_clone(sys, source, &dir)?,
        (None, Folder::Free) => start_repo(sys, &dir)?,
        (None, Folder::Leftover) => {}
    }
    let started = !sys.exists(&dir.join(CONFIG_FILE));
    if started && !init.new {
        bail!(
            "the clone at {} has no {CONFIG_FILE} at its root\n`{}` writes a first one there; if this was the wrong repository, remove the folder and run heimr init again",
            ui::tilde(&home, &dir),
            init_new_command(&home, &dir)
        );
    }
    let added = if started {
        start_config(sys, &dir, &machine)?;
        false
    } else {
        add_own_section(sys, &dir, &machine)?
    };
    match crate::hook::install(sys, &dir, init.binary) {
        Ok(file) => ui::mark(
            Mark::Ok,
            &format!(
                "installed a pre-commit hook ({}): heimr check runs before every commit in this clone",
                file.display()
            ),
        ),
        Err(e) => ui::warn(&format!("no pre-commit hook installed: {e:#}")),
    }
    ui::blank();
    if started {
        ui::next_steps(&start_hints(&home, &dir));
    } else {
        ui::next_steps(&init_hints(&home, &dir, added.then_some(machine.as_str())));
    }
    ui::done(Mark::Ok, &format!("Repository ready at {}.", dir.display()));
    Ok(0)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn init_dir(into: Option<PathBuf>, home: &Path) -> PathBuf {
    into.or_else(|| env("HEIMR_REPO").map(PathBuf::from))
        .unwrap_or_else(|| home.join(".config/heimr/repo"))
}

fn init_new_command(home: &Path, dir: &Path) -> String {
    if dir == home.join(".config/heimr/repo") {
        "heimr init --new".to_string()
    } else {
        format!(
            "heimr --repo {} init --new",
            crate::output::shell_quote(&dir.to_string_lossy())
        )
    }
}

fn folder_state(sys: &dyn System, dir: &Path, new: bool) -> Result<Folder> {
    if sys.exists(&dir.join(CONFIG_FILE)) {
        bail!(
            "{} already holds a {CONFIG_FILE}; run `heimr status` there",
            dir.display()
        );
    }
    if !sys.exists(dir) || sys.list_files(dir)?.is_empty() {
        return Ok(Folder::Free);
    }
    let top = sys.exists(&dir.join(".git"));
    if !top || !is_git(sys, dir) {
        bail!(
            "{} exists and is not empty; heimr init wants an empty folder, so name another one with --repo or empty this one",
            dir.display()
        );
    }
    if !new {
        bail!(
            "{} holds a Git repository without {CONFIG_FILE}, perhaps from an earlier heimr init\n`{}` writes a first {CONFIG_FILE} there; to clone again, remove the folder first",
            ui::tilde(&sys.home(), dir),
            init_new_command(&sys.home(), dir)
        );
    }
    Ok(Folder::Leftover)
}

fn same_clone(sys: &dyn System, source: &str, dir: &Path) -> Result<()> {
    let origin = sys
        .run(
            "git",
            &["-C", &dir.to_string_lossy(), "remote", "get-url", "origin"],
        )
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str().trim().to_string())
        .unwrap_or_default();
    if origin != source {
        bail!(
            "{} holds a Git repository whose origin ({}) differs from {source}; remove the folder first, or leave the source out to start {CONFIG_FILE} in that repository",
            dir.display(),
            if origin.is_empty() {
                "not set"
            } else {
                origin.as_str()
            }
        );
    }
    ui::note(&format!(
        "{} already holds a clone of {source}, so nothing is cloned again",
        dir.display()
    ));
    Ok(())
}

fn start_repo(sys: &dyn System, dir: &Path) -> Result<()> {
    let out = sys.run("git", &["init", "--quiet", &dir.to_string_lossy()])?;
    if !out.ok() {
        bail!("git init failed: {}", said(&out));
    }
    ui::mark(
        Mark::Ok,
        &format!("started a Git repository at {}", dir.display()),
    );
    Ok(())
}

fn start_config(sys: &dyn System, dir: &Path, machine: &str) -> Result<()> {
    let mut doc = DocumentMut::new();
    if tomlutil::layer_table_mut(&mut doc, &Layer::Machine(machine.into()), true).is_none() {
        bail!("cannot write a [machine] section for {machine:?}");
    }
    tomlutil::keep_layer_headers(&mut doc);
    sys.write(&dir.join(CONFIG_FILE), doc.to_string().as_bytes(), None)?;
    ui::mark(
        Mark::Ok,
        &format!(
            "wrote a first {CONFIG_FILE} with an empty {section} section; nothing is managed yet",
            section = tomlutil::machine_header(machine)
        ),
    );
    Ok(())
}

fn clone_into(sys: &dyn System, source: &str, dir: &Path) -> Result<()> {
    ui::progress(&format!("cloning {source}"));
    let mut problems: Vec<String> = Vec::new();
    let code = sys.run_lines(
        "git",
        &["clone", source, &dir.to_string_lossy()],
        &[],
        &mut |line| {
            let Some(line) = line else {
                return;
            };
            let t = line.trim();
            if t.starts_with("fatal:") || t.starts_with("error:") {
                problems.push(t.to_string());
            }
        },
    );
    let code = code?;
    if code != 0 {
        bail!(
            "git clone failed (exit {code}){}",
            problems
                .iter()
                .map(|p| format!("\n{p}"))
                .collect::<String>()
        );
    }
    Ok(())
}

fn add_own_section(sys: &dyn System, dir: &Path, machine: &str) -> Result<bool> {
    let bytes = read_config(sys, dir)?
        .with_context(|| format!("the clone has no {CONFIG_FILE} at its root"))?;
    let mut doc: DocumentMut = String::from_utf8(bytes)?
        .parse()
        .with_context(|| format!("cannot parse {CONFIG_FILE}"))?;
    if !ensure_machine(&mut doc, machine) {
        return Ok(false);
    }
    sys.write(&dir.join(CONFIG_FILE), doc.to_string().as_bytes(), None)?;
    ui::mark(
        Mark::Ok,
        &format!(
            "added an empty {section} section for this Mac's profiles and settings",
            section = tomlutil::machine_header(machine)
        ),
    );
    Ok(true)
}

fn repo_hint(home: &Path, dir: &Path) -> Option<(String, String)> {
    (dir != home.join(".config/heimr/repo")).then(|| {
        (
            format!(
                "export HEIMR_REPO={}",
                crate::output::shell_quote(&dir.to_string_lossy())
            ),
            "finds this clone from any folder; --repo does it for one call".to_string(),
        )
    })
}

fn init_hints(home: &Path, dir: &Path, added: Option<&str>) -> Vec<(String, String)> {
    let mut next = vec![
        (
            "heimr doctor".to_string(),
            "checks this Mac before the first apply".to_string(),
        ),
        (
            "heimr status".to_string(),
            "shows what differs; on a Mac that was never compared, every difference is new and waits for a decision".to_string(),
        ),
        (
            "heimr plan --all".to_string(),
            "shows what taking the repo's side would run".to_string(),
        ),
        (
            "heimr apply --all".to_string(),
            "takes the repo's side".to_string(),
        ),
        (
            "heimr capture --all".to_string(),
            "takes this Mac's side".to_string(),
        ),
    ];
    if let Some(machine) = added {
        next.push((
            "heimr commit --push".to_string(),
            format!("records the new {section} section; until it is committed, the agent applies nothing on this Mac", section = tomlutil::machine_header(machine)),
        ));
    }
    next.extend(repo_hint(home, dir));
    next
}

fn start_hints(home: &Path, dir: &Path) -> Vec<(String, String)> {
    let mut next = vec![
        (
            "heimr capture packages".to_string(),
            "lists what is installed on this Mac; dock, defaults and the other areas work the same way".to_string(),
        ),
        (
            "heimr files add ~/.zshrc".to_string(),
            "manages a dotfile".to_string(),
        ),
        (
            "heimr status".to_string(),
            "shows repo and Mac side by side".to_string(),
        ),
        (
            "heimr commit".to_string(),
            "records the state in Git; once the folder has a remote (git remote add origin <url>), --push sends it".to_string(),
        ),
    ];
    next.extend(repo_hint(home, dir));
    next
}

pub fn signs(args: &[&str]) -> bool {
    let mut first = 0;
    while args.get(first) == Some(&"-c") {
        first += 2;
    }
    matches!(
        args.get(first),
        Some(&("commit" | "rebase" | "merge" | "cherry-pick"))
    )
}

fn git(ctx: &Ctx, args: &[&str]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let mut full: Vec<&str> = vec![
        "-C",
        &repo,
        "-c",
        "rebase.autoStash=false",
        "-c",
        "core.quotePath=false",
    ];
    full.extend(args);
    let mut env = vec![
        ("GIT_EDITOR", "true"),
        ("GIT_MERGE_AUTOEDIT", "no"),
        ("LC_ALL", "C"),
    ];
    let socket = signs(args)
        .then(|| crate::remote::commit_signing_socket(ctx))
        .flatten();
    if let Some(socket) = &socket {
        env.push(("SSH_AUTH_SOCK", socket));
    }
    ctx.sys.run_env("git", &full, &env)
}

fn said(o: &Output) -> String {
    let text = format!("{}\n{}", o.stdout_str(), o.stderr);
    let parts: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .collect();
    if parts.is_empty() {
        format!("exit {}", o.code)
    } else {
        parts.join("; ")
    }
}

struct Driver {
    attributes: PathBuf,
    tally: PathBuf,
    command: String,
}

fn add_tally(sys: &dyn System, path: &Path, decided: &[String]) -> Result<()> {
    if decided.is_empty() {
        return Ok(());
    }
    let mut text = sys
        .read(path)?
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    for d in decided {
        text.push_str(d);
        text.push('\n');
    }
    sys.write(path, text.as_bytes(), None)
}

fn read_tally(sys: &dyn System, path: &Path) -> usize {
    sys.read(path)
        .ok()
        .flatten()
        .map(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .filter(|l| !l.is_empty())
                .collect::<std::collections::HashSet<_>>()
                .len()
        })
        .unwrap_or(0)
}

fn decided_paths(b: &str, o: &str, t: &str) -> Vec<String> {
    crate::merge::merge3(b, o, t)
        .map(|m| m.conflicts.into_iter().map(|c| c.path).collect())
        .unwrap_or_default()
}

fn driver(ctx: &Ctx, prefer: Prefer) -> Result<Driver> {
    let attributes = ctx.sys.temp_file(
        "attributes",
        format!("{CONFIG_FILE} merge=heimr\n").as_bytes(),
        0o600,
    )?;
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "heimr".into());
    let tally = ctx.sys.temp_file("tally", b"", 0o600)?;
    let own = format!("{}{CONFIG_FILE}", prefix(ctx));
    let mut command = format!(
        "{} merge-driver %O %A %B --path %P --count {} --tally {}",
        crate::output::shell_quote(&exe),
        crate::output::shell_quote(&own),
        crate::output::shell_quote(&tally.to_string_lossy())
    );
    match prefer {
        Prefer::Ours => command.push_str(" --prefer remote"),
        Prefer::Theirs => command.push_str(" --prefer local"),
        Prefer::Neither => {}
    }
    Ok(Driver {
        attributes,
        tally,
        command,
    })
}

fn git_merging(ctx: &Ctx, d: &Driver, args: &[&str]) -> Result<Output> {
    let attributes = format!("core.attributesFile={}", d.attributes.display());
    let command = format!("merge.heimr.driver={}", d.command);
    let mut full: Vec<&str> = vec![
        "-c",
        &attributes,
        "-c",
        "merge.heimr.name=heimr",
        "-c",
        &command,
        "-c",
        "merge.renames=false",
        "-c",
        "merge.directoryRenames=false",
    ];
    full.extend(args);
    git(ctx, &full)
}

fn pull_by_hand(ctx: &Ctx) -> String {
    format!(
        "git -C {} -c merge.renames=false pull --rebase -s recursive",
        crate::output::shell_quote(&ctx.repo.to_string_lossy())
    )
}

fn loads(text: &str, fallback: &str) -> Result<()> {
    let c = crate::config::Config::parse(text)?;
    let mut machines = c.machine_names();
    if machines.is_empty() {
        machines.push(fallback.to_string());
    }
    for m in &machines {
        c.desired_for(m)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct MergeFiles<'a> {
    pub base: &'a Path,
    pub ours: &'a Path,
    pub theirs: &'a Path,
}

pub fn merge_driver(
    sys: &dyn System,
    files: MergeFiles,
    prefer: Prefer,
    tally: Option<&Path>,
) -> Result<i32> {
    let MergeFiles { base, ours, theirs } = files;
    let read = |p: &Path| -> Result<String> {
        sys.read(p)?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .ok_or_else(|| anyhow::anyhow!("{} does not exist", p.display()))
    };
    let (b, o, t) = (read(base)?, read(ours)?, read(theirs)?);
    let merged = match crate::merge::merge3_with(&b, &o, &t, prefer) {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "{}{CONFIG_FILE} cannot be combined: {}",
                ui::err().mark(Mark::Fail),
                ui::sanitize(&format!("{e:#}"))
            );
            return Ok(1);
        }
    };
    if !merged.conflicts.is_empty() {
        for c in &merged.conflicts {
            eprintln!(
                "{}{}",
                ui::err().mark(Mark::Fail),
                ui::sanitize(&format!("{}: {} against {}", c.path, c.ours, c.theirs))
            );
        }
        return Ok(1);
    }
    if let Err(e) = loads(&merged.text, "this") {
        eprintln!(
            "{}the combined {CONFIG_FILE} would not load: {}",
            ui::err().mark(Mark::Fail),
            ui::sanitize(&format!("{e:#}"))
        );
        return Ok(1);
    }
    sys.write(ours, merged.text.as_bytes(), None)?;
    if let (Some(path), false) = (tally, prefer == Prefer::Neither) {
        add_tally(sys, path, &decided_paths(&b, &o, &t))?;
    }
    Ok(0)
}

#[derive(Debug, Default)]
pub struct Integration {
    pub upstream: Option<String>,
    pub offline: Option<String>,
    pub detached: bool,
    pub pulled: usize,
    pub ahead: usize,
    pub rebased: bool,
    pub merged_config: bool,
    pub decided: usize,
    pub side: Option<&'static str>,
}

fn counts(ctx: &Ctx, upstream: &str) -> Result<(usize, usize)> {
    let o = git(
        ctx,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("HEAD...{upstream}"),
        ],
    )?;
    if !o.ok() {
        bail!("cannot compare with {upstream}: {}", said(&o));
    }
    let text = o.stdout_str();
    let mut parts = text
        .split_whitespace()
        .map(|p| p.parse::<usize>().unwrap_or(0));
    Ok((parts.next().unwrap_or(0), parts.next().unwrap_or(0)))
}

fn lines(o: &Output) -> Vec<String> {
    o.stdout_str()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn rebasing(ctx: &Ctx) -> bool {
    ["rebase-merge", "rebase-apply"].iter().any(|name| {
        git(ctx, &["rev-parse", "--git-path", name])
            .ok()
            .filter(|o| o.ok())
            .map(|o| {
                let p = PathBuf::from(o.stdout_str().trim());
                let p = if p.is_absolute() { p } else { ctx.repo.join(p) };
                ctx.sys.is_dir(&p)
            })
            .unwrap_or(false)
    })
}

fn prefix(ctx: &Ctx) -> String {
    git(ctx, &["rev-parse", "--show-prefix"])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim().to_string())
        .unwrap_or_default()
}

fn reload<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    let mut fresh = Ctx::load_with(
        ctx.sys,
        Some(ctx.repo.clone()),
        ctx.machine_explicit.then(|| ctx.machine.clone()),
        Some(ctx.state_path.clone()),
        true,
    )?;
    fresh.interactive = ctx.interactive;
    fresh.terminal = ctx.terminal;
    fresh.replace = ctx.replace;
    Ok(fresh)
}

fn catalog_text(ctx: &Ctx) -> Result<Option<(String, String)>> {
    let fresh = reload(ctx)?;
    let rel = match docs::catalog_path(&fresh) {
        Ok((rel, _)) => rel,
        Err(why) => {
            ui::warn(&format!("{why}; the catalog is left as it is"));
            return Ok(None);
        }
    };
    let tracked = git(ctx, &["ls-files", "--error-unmatch", "--", &rel])
        .map(|o| o.ok())
        .unwrap_or(false);
    if fresh.config.root.settings.catalog.is_none()
        && !tracked
        && !fresh.sys.exists(&fresh.repo.join(&rel))
    {
        return Ok(None);
    }
    Ok(Some((rel, docs::generate(&fresh)?)))
}

fn write_catalog(ctx: &Ctx) -> Result<Option<String>> {
    let Some((rel, text)) = catalog_text(ctx)? else {
        return Ok(None);
    };
    ctx.sys.write(&ctx.repo.join(&rel), text.as_bytes(), None)?;
    Ok(Some(rel))
}

fn abort_with(ctx: &Ctx, message: String) -> anyhow::Error {
    let _ = git(ctx, &["rebase", "--abort"]);
    anyhow::anyhow!(message)
}

fn settle_hint(ctx: &Ctx) -> String {
    format!(
        "Keep the remote's values with `heimr sync --prefer remote`, this Mac's with `heimr sync --prefer local`, or combine by hand after `{}`",
        pull_by_hand(ctx)
    )
}

fn resolve_config(ctx: &Ctx, upstream: &str, prefer: Prefer) -> Result<Vec<String>> {
    let stage = |n: u8| -> Result<Option<String>> {
        let o = git(ctx, &["show", &format!(":{n}:./{CONFIG_FILE}")])?;
        Ok(o.ok().then(|| o.stdout_str()))
    };
    let base = stage(1)?.unwrap_or_default();
    let (Some(ours), Some(theirs)) = (stage(2)?, stage(3)?) else {
        return Err(abort_with(
            ctx,
            format!(
                "{CONFIG_FILE} was removed on one side; nothing was changed. {}",
                settle_hint(ctx)
            ),
        ));
    };
    let text = combined_config(ctx, upstream, [&base, &ours, &theirs], prefer)?;
    let path = ctx.sys.resolve(&ctx.repo.join(CONFIG_FILE));
    let mode = ctx.sys.mode_of(&path);
    ctx.sys.write(&path, text.as_bytes(), mode)?;
    Ok(if prefer == Prefer::Neither {
        Vec::new()
    } else {
        decided_paths(&base, &ours, &theirs)
    })
}

fn side_of(value: &str) -> String {
    if value == "removed" {
        "removed it".into()
    } else {
        format!("has {value}")
    }
}

fn combined_config(
    ctx: &Ctx,
    upstream: &str,
    [base, ours, theirs]: [&str; 3],
    prefer: Prefer,
) -> Result<String> {
    let merged = match crate::merge::merge3_with(base, ours, theirs, prefer) {
        Ok(m) => m,
        Err(e) => {
            return Err(abort_with(
                ctx,
                format!(
                    "{CONFIG_FILE} cannot be combined automatically ({e:#}); nothing was changed"
                ),
            ))
        }
    };
    if !merged.conflicts.is_empty() {
        let list: Vec<String> = merged
            .conflicts
            .iter()
            .map(|c| {
                format!(
                    "  {}: {upstream} {}, this Mac's commit {}",
                    c.path,
                    side_of(&c.ours),
                    side_of(&c.theirs)
                )
            })
            .collect();
        return Err(abort_with(
            ctx,
            format!(
                "{CONFIG_FILE} was edited at the same place here and on {upstream}, so heimr left everything as it was, your commits included:\n{}\n{}.",
                list.join("\n"),
                settle_hint(ctx)
            ),
        ));
    }
    if let Err(e) = loads(&merged.text, &ctx.machine) {
        return Err(abort_with(
            ctx,
            format!("the combined {CONFIG_FILE} would not load ({e:#}); nothing was changed"),
        ));
    }
    Ok(merged.text)
}

struct Rebase<'a> {
    ctx: &'a Ctx<'a>,
    upstream: &'a str,
    prefer: Prefer,
    d: Driver,
}

impl Rebase<'_> {
    fn run(&self) -> Result<()> {
        let (ctx, upstream) = (self.ctx, self.upstream);
        let started = git_merging(
            ctx,
            &self.d,
            &["rebase", "-s", "recursive", "--quiet", upstream],
        )?;
        if !rebasing(ctx) {
            if started.ok() {
                return Ok(());
            }
            bail!(
                "git rebase onto {upstream} did not start: {}; nothing was changed",
                said(&started)
            );
        }
        self.unsigned(&started)?;
        let pre = prefix(ctx);
        for _ in 0..500 {
            if !rebasing(ctx) {
                return Ok(());
            }
            self.stage_resolved(&pre)?;
            self.next_step()?;
        }
        Err(abort_with(
            ctx,
            format!("git rebase onto {upstream} did not finish; nothing was changed"),
        ))
    }

    fn stage_resolved(&self, pre: &str) -> Result<()> {
        let (ctx, upstream) = (self.ctx, self.upstream);
        let config = format!("{pre}{CONFIG_FILE}");
        let conflicted = lines(&git(ctx, &["diff", "--name-only", "--diff-filter=U"])?);
        if conflicted.is_empty() {
            return Ok(());
        }
        let mut stage: Vec<String> = Vec::new();
        if conflicted.contains(&config) {
            let decided = resolve_config(ctx, upstream, self.prefer)?;
            add_tally(ctx.sys, &self.d.tally, &decided)?;
        }
        let now = ctx.reread().ok();
        let ctx = now.as_ref().unwrap_or(ctx);
        let catalog = docs::catalog_path(ctx)
            .ok()
            .map(|(rel, _)| format!("{pre}{rel}"));
        for f in &conflicted {
            if *f != config && catalog.as_ref() != Some(f) {
                return Err(abort_with(
                    ctx,
                    format!(
                        "{f} was edited here and on {upstream}, so heimr left everything as it was, your commits included. Combine the two by hand with `{}`, then run `heimr sync`",
                        pull_by_hand(ctx)
                    ),
                ));
            }
            stage.push(f.clone());
        }
        match write_catalog(ctx) {
            Ok(Some(rel)) => stage.push(format!("{pre}{rel}")),
            Ok(None) => {}
            Err(e) => {
                return Err(abort_with(
                    ctx,
                    format!("the catalog could not be regenerated ({e:#}); nothing was changed"),
                ))
            }
        }
        let specs: Vec<String> = stage.iter().map(|p| format!(":(top){p}")).collect();
        let mut add: Vec<&str> = vec!["add", "--"];
        add.extend(specs.iter().map(String::as_str));
        let added = git(ctx, &add)?;
        if !added.ok() {
            return Err(abort_with(
                ctx,
                format!("git add failed: {}; nothing was changed", said(&added)),
            ));
        }
        Ok(())
    }

    fn unsigned(&self, o: &Output) -> Result<()> {
        let text = format!("{}\n{}", o.stdout_str(), o.stderr).to_lowercase();
        if o.ok()
            || !(text.contains("failed to sign") || text.contains("failed to write commit object"))
        {
            return Ok(());
        }
        Err(abort_with(
            self.ctx,
            format!(
                "git could not sign a commit while rebasing onto {}: {}; nothing was changed",
                self.upstream,
                said(o)
            ),
        ))
    }

    fn next_step(&self) -> Result<()> {
        let ctx = self.ctx;
        let nothing = git(ctx, &["diff", "--cached", "--quiet"])?.ok();
        let step = if nothing {
            git_merging(ctx, &self.d, &["rebase", "--skip"])?
        } else {
            git_merging(ctx, &self.d, &["rebase", "--continue"])?
        };
        if rebasing(ctx) {
            self.unsigned(&step)?;
        }
        if !step.ok() && rebasing(ctx) {
            let open = lines(&git(ctx, &["diff", "--name-only", "--diff-filter=U"])?);
            if open.is_empty() {
                return Err(abort_with(
                    ctx,
                    format!(
                        "git rebase onto {} stopped: {}; nothing was changed",
                        self.upstream,
                        said(&step)
                    ),
                ));
            }
        }
        Ok(())
    }

    fn squashed(&self, base: &str, orig: &str, first: Result<()>) -> Result<Result<()>> {
        let ctx = self.ctx;
        let messages = git(
            ctx,
            &[
                "log",
                "--format=%s",
                "--reverse",
                &format!("{base}..{orig}"),
            ],
        )?;
        let subject = lines(&messages).join("; ");
        let reset = git(ctx, &["reset", "--soft", base])?;
        let made = reset.ok()
            && git(
                ctx,
                &[
                    "commit",
                    "--quiet",
                    "--no-verify",
                    "-m",
                    &format!("heimr: combined {subject}"),
                ],
            )?
            .ok();
        let mut result = first;
        if made {
            ctx.sys.write(&self.d.tally, b"", None)?;
            result = self.run();
            if result.is_ok() {
                ui::note("this Mac's commits conflicted when replayed one at a time but not as a whole, so they were combined into one commit");
            }
        }
        if result.is_err() {
            let _ = git(ctx, &["reset", "--keep", orig]);
        }
        Ok(result)
    }
}

fn touched(ctx: &Ctx, from: &str, to: &str, path: &str) -> bool {
    git(
        ctx,
        &["diff", "--name-only", &format!("{from}..{to}"), "--", path],
    )
    .map(|o| !o.stdout_str().trim().is_empty())
    .unwrap_or(false)
}

fn squashable(ctx: &Ctx, base: &str, upstream: &str, orig: &str, prefer: Prefer) -> bool {
    let many = git(ctx, &["rev-list", "--count", &format!("{base}..{orig}")])
        .ok()
        .map(|o| o.stdout_str().trim().parse::<usize>().unwrap_or(0) > 1)
        .unwrap_or(false);
    if !many || rebasing(ctx) {
        return false;
    }
    let show = |rev: &str| -> Option<String> {
        git(ctx, &["show", &format!("{rev}:./{CONFIG_FILE}")])
            .ok()
            .filter(|o| o.ok())
            .map(|o| o.stdout_str())
    };
    let (Some(b), Some(o), Some(t)) = (show(base), show(upstream), show(orig)) else {
        return false;
    };
    crate::merge::merge3_with(&b, &o, &t, prefer)
        .map(|m| m.conflicts.is_empty() && loads(&m.text, &ctx.machine).is_ok())
        .unwrap_or(false)
}

pub fn has_identity(ctx: &Ctx) -> bool {
    git(
        ctx,
        &[
            "-c",
            "user.useConfigOnly=true",
            "var",
            "GIT_COMMITTER_IDENT",
        ],
    )
    .is_ok_and(|o| o.ok())
}

pub(crate) fn needs_identity(ctx: &Ctx) -> Result<()> {
    if has_identity(ctx) {
        return Ok(());
    }
    bail!(
        "Git has no user.name or user.email for {}, and git would write the login and host name of this Mac into the commit; set both first with `git config --global user.name \"Your Name\"` and `git config --global user.email you@example.org`",
        ctx.repo.display()
    )
}

fn rebase_onto(ctx: &Ctx, upstream: &str, prefer: Prefer) -> Result<(bool, usize)> {
    needs_identity(ctx)?;
    let orig = git(ctx, &["rev-parse", "HEAD"])?
        .stdout_str()
        .trim()
        .to_string();
    let base = git(ctx, &["merge-base", "HEAD", upstream])?
        .stdout_str()
        .trim()
        .to_string();
    let both =
        touched(ctx, &base, &orig, CONFIG_FILE) && touched(ctx, &base, upstream, CONFIG_FILE);
    let rebase = Rebase {
        ctx,
        upstream,
        prefer,
        d: driver(ctx, prefer)?,
    };
    ctx.sys.write(&rebase.d.tally, b"", None)?;
    let mut result = rebase.run();
    if result.is_err() && both && squashable(ctx, &base, upstream, &orig, prefer) {
        result = rebase.squashed(&base, &orig, result)?;
    }
    let _ = ctx.sys.remove(&rebase.d.attributes);
    let decided = read_tally(ctx.sys, &rebase.d.tally);
    let _ = ctx.sys.remove(&rebase.d.tally);
    result?;
    let read = read_config(ctx.sys, &ctx.repo).inspect_err(|_| {
        let _ = git(ctx, &["reset", "--keep", &orig]);
    })?;
    let text = read
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if let Err(e) = loads(&text, &ctx.machine) {
        let _ = git(ctx, &["reset", "--keep", &orig]);
        bail!(
            "combining with {upstream} gave a {CONFIG_FILE} that does not load ({e:#}), so heimr left everything as it was, your commits included. {}",
            settle_hint(ctx)
        );
    }
    Ok((both, decided))
}

fn fetch(ctx: &Ctx) -> Result<Output> {
    let own = git(ctx, &["fetch", "--quiet"])?;
    if own.ok() {
        return Ok(own);
    }
    let Some(key) = crate::agent::load_policy(ctx)?.git_key else {
        return Ok(own);
    };
    let ssh = crate::agent::ssh_command(&ctx.expand_home(&key));
    let with_key = crate::remote::git_env(
        ctx,
        &["fetch", "--quiet"],
        &[("GIT_SSH_COMMAND", ssh.as_str())],
    )?;
    Ok(if with_key.ok() { with_key } else { own })
}

pub fn integrate(ctx: &Ctx, prefer: Prefer) -> Result<Integration> {
    let mut out = Integration::default();
    if rebasing(ctx) {
        bail!(
            "a git rebase is already in progress in {}; finish it with `git -C {repo} rebase --continue` or drop it with `git -C {repo} rebase --abort` first",
            ctx.repo.display(),
            repo = crate::output::shell_quote(&ctx.repo.to_string_lossy())
        );
    }
    let fetched = fetch(ctx)?;
    if !fetched.ok() {
        out.offline = Some(said(&fetched));
        return Ok(out);
    }
    let up = git(
        ctx,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )?;
    let Some(upstream) = up
        .ok()
        .then(|| up.stdout_str().trim().to_string())
        .filter(|u| !u.is_empty())
    else {
        out.detached = !git(ctx, &["symbolic-ref", "-q", "HEAD"])?.ok();
        return Ok(out);
    };
    out.upstream = Some(upstream.clone());
    let (ahead, behind) = counts(ctx, &upstream)?;
    out.ahead = ahead;
    if behind == 0 {
        return Ok(out);
    }
    refuse_incoming(ctx, &upstream)?;
    if ahead == 0 {
        fast_forward(ctx, &upstream, behind)?;
        out.pulled = behind;
        return Ok(out);
    }
    refuse_uncommitted(ctx, &upstream, ahead, behind)?;
    let (merged, decided) = rebase_onto(ctx, &upstream, prefer)?;
    out.merged_config = merged;
    out.decided = decided;
    out.side = match prefer {
        Prefer::Ours => Some("remote"),
        Prefer::Theirs => Some("local"),
        Prefer::Neither => None,
    };
    out.rebased = true;
    out.pulled = behind;
    let (ahead, _) = counts(ctx, &upstream)?;
    out.ahead = ahead;
    if ahead > 0 {
        if let Some(left) = refresh_catalog_commit(ctx, &upstream)? {
            out.ahead = left;
        }
    }
    Ok(out)
}

pub(crate) fn plain_config(git: &dyn Fn(&[&str]) -> Result<Output>, rev: &str) -> Result<()> {
    let listed = git(&["ls-tree", "-z", rev])?;
    for entry in listed.stdout_str().split('\0') {
        let (kind, name) = entry.split_once('\t').unwrap_or_default();
        if name.to_uppercase() != CONFIG_FILE.to_uppercase() {
            continue;
        }
        if name != CONFIG_FILE {
            bail!("the file {name} has to be called {CONFIG_FILE}, in small letters");
        }
        if !kind.starts_with("100") {
            bail!("it is a symbolic link or not a plain file");
        }
    }
    Ok(())
}

fn refuse_incoming(ctx: &Ctx, upstream: &str) -> Result<()> {
    if let Some(what) = crate::agent::unsigned_incoming(ctx, upstream)? {
        bail!(
            "{what} on {upstream} is not signed by an allowed key, and this Mac requires signed commits; heimr takes nothing from {upstream}"
        );
    }
    if let Err(e) = plain_config(&|args| git(ctx, args), upstream) {
        bail!(
            "{CONFIG_FILE} on {upstream} does not load ({e:#}), so heimr took nothing from there and this Mac stays as it was; it has to be fixed on the Mac that pushed it"
        );
    }
    Ok(())
}

fn fast_forward(ctx: &Ctx, upstream: &str, behind: usize) -> Result<()> {
    let shown = git(ctx, &["show", &format!("{upstream}:./{CONFIG_FILE}")])?;
    if let Some(e) = shown
        .ok()
        .then(|| loads(&shown.stdout_str(), &ctx.machine).err())
        .flatten()
    {
        bail!(
            "{CONFIG_FILE} on {upstream} does not load ({e:#}), so heimr took nothing from there and this Mac stays as it was; it has to be fixed on the Mac that pushed it"
        );
    }
    let m = git(
        ctx,
        &[
            "-c",
            "merge.autoStash=false",
            "merge",
            "--ff-only",
            "--quiet",
            upstream,
        ],
    )?;
    if !m.ok() {
        bail!(
            "cannot take {} from {upstream}: {}; commit your changes with `heimr commit` or discard them, then try again",
            crate::output::n(behind, "new commit", "new commits"),
            said(&m)
        );
    }
    Ok(())
}

fn refuse_uncommitted(ctx: &Ctx, upstream: &str, ahead: usize, behind: usize) -> Result<()> {
    let names = lines(&git(ctx, &["diff", "--name-only", "HEAD"])?);
    if !names.is_empty() {
        bail!(
            "{} here and {} on {upstream}, and uncommitted changes in {}; commit them (`heimr commit` takes heimr's own files) or stash them, then try again",
            crate::output::n(ahead, "local commit", "local commits"),
            crate::output::n(behind, "new commit", "new commits"),
            names.join(", ")
        );
    }
    Ok(())
}

fn refresh_catalog_commit(ctx: &Ctx, upstream: &str) -> Result<Option<usize>> {
    let Some((rel, text)) = catalog_text(ctx)? else {
        return Ok(None);
    };
    let committed = git(ctx, &["show", &format!("HEAD:./{rel}")])?;
    if committed.ok() && committed.stdout_str() == text {
        return Ok(None);
    }
    ctx.sys.write(&ctx.repo.join(&rel), text.as_bytes(), None)?;
    let _ = git(ctx, &["add", "--", &rel])?;
    let has_parent = git(ctx, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?.ok();
    let empty = has_parent && git(ctx, &["diff", "--cached", "--quiet", "HEAD~1", "--"])?.ok();
    if empty {
        let dropped = git(ctx, &["reset", "--soft", "HEAD~1"])?;
        if !dropped.ok() {
            bail!(
                "the catalog was regenerated but could not be committed: {}",
                said(&dropped)
            );
        }
        let (left, _) = counts(ctx, upstream)?;
        return Ok(Some(left));
    }
    let amended = git(
        ctx,
        &[
            "commit",
            "--amend",
            "--no-edit",
            "--no-verify",
            "--allow-empty-message",
            "--quiet",
        ],
    )?;
    if !amended.ok() {
        bail!(
            "the catalog was regenerated but could not be committed: {}",
            said(&amended)
        );
    }
    Ok(None)
}

fn describe(i: &Integration) -> Option<String> {
    let up = i.upstream.as_deref()?;
    Some(match (i.pulled, i.rebased) {
        (0, _) => format!("Up to date with {up}."),
        (n, false) => format!(
            "Took {} from {up}.",
            crate::output::n(n, "new commit", "new commits")
        ),
        (n, true) if i.ahead == 0 && i.decided > 0 && i.side == Some("remote") => format!(
            "Took {} from {up}; --prefer remote kept {up}'s value for {}, so none of this Mac's commits are left.",
            crate::output::n(n, "new commit", "new commits"),
            crate::output::n(i.decided, "entry", "entries")
        ),
        (n, true) if i.ahead == 0 => format!(
            "Took {} from {up}; this Mac's commits were already in them.",
            crate::output::n(n, "new commit", "new commits")
        ),
        (n, true) => format!(
            "Took {} from {up} and put this Mac's commits on top{}{}.",
            crate::output::n(n, "new commit", "new commits"),
            if i.merged_config {
                format!(", combining the changes in {CONFIG_FILE}")
            } else {
                String::new()
            },
            match (i.side, i.decided) {
                (Some("remote"), k) if k > 0 => format!(
                    "; --prefer remote kept {up}'s value for {}",
                    crate::output::n(k, "entry", "entries")
                ),
                (Some("local"), k) if k > 0 => format!(
                    "; --prefer local kept this Mac's value for {}",
                    crate::output::n(k, "entry", "entries")
                ),
                _ => String::new(),
            }
        ),
    })
}

pub fn sync(ctx: &Ctx, state: &mut State, prefer: Prefer) -> Result<i32> {
    let mut failed = false;
    if is_git(ctx.sys, &ctx.repo) {
        match integrate(ctx, prefer) {
            Ok(i) => {
                if let Some(e) = &i.offline {
                    ui::warn(&format!("git fetch failed ({e}); showing the local state"));
                    failed = true;
                } else if i.detached {
                    ui::warn("HEAD is detached; check out a branch to sync it");
                } else if i.upstream.is_none() {
                    ui::note("the branch has no upstream, nothing pulled");
                } else if let Some(text) = describe(&i) {
                    ui::mark(Mark::Ok, &text);
                }
                if i.ahead > 0 {
                    ui::note(&format!(
                        "{} not pushed yet",
                        crate::output::n(i.ahead, "local commit", "local commits"),
                    ));
                    ui::hint(
                        "heimr commit --push",
                        if i.ahead == 1 {
                            "pushes it"
                        } else {
                            "pushes them"
                        },
                    );
                }
            }
            Err(e) => {
                ui::warn(&format!("{e:#}"));
                ui::warn("showing the local state");
                failed = true;
            }
        }
    } else {
        ui::note(&format!(
            "{} is not a Git working copy, nothing pulled",
            ctx.repo.display()
        ));
    }
    ui::blank();
    let fresh = Ctx::load_with(
        ctx.sys,
        Some(ctx.repo.clone()),
        ctx.machine_explicit.then(|| ctx.machine.clone()),
        Some(ctx.state_path.clone()),
        false,
    )?;
    let code = commands::status(
        &fresh,
        state,
        None,
        None,
        commands::StatusOptions::default(),
    )?;
    Ok(if failed { 1 } else { code })
}

fn race(stderr: &str) -> bool {
    !stderr.contains("hook declined")
        && [
            "[rejected]",
            "fetch first",
            "non-fast-forward",
            "cannot lock ref",
            "failed to update ref",
        ]
        .iter()
        .any(|w| stderr.contains(w))
}

fn first_push(ctx: &Ctx) -> Result<()> {
    let repo = crate::output::shell_quote(&ctx.repo.to_string_lossy());
    if !git(ctx, &["remote", "get-url", "origin"])?.ok() {
        bail!("the repository has no remote to push to; `git -C {repo} remote add origin <url>` names your Git host");
    }
    let o = git(
        ctx,
        &["push", "--quiet", "--set-upstream", "origin", "HEAD"],
    )?;
    if race(&o.stderr) {
        bail!(
            "origin already has commits that are not here, so this branch was not pushed\nif they are from another Mac, clone that repository with `heimr init <url>` in place of this one; for a new setup, use an empty repository"
        );
    }
    if !o.ok() {
        bail!("git push failed: {}", said(&o));
    }
    let branch = git(ctx, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    ui::done(
        Mark::Ok,
        &format!(
            "Pushed to origin/{}; heimr sync follows it from now on.",
            branch.stdout_str().trim()
        ),
    );
    Ok(())
}

pub fn push(ctx: &Ctx, prefer: Prefer) -> Result<()> {
    for _ in 0..3 {
        let i = integrate(ctx, prefer)?;
        if let Some(e) = &i.offline {
            bail!("git fetch failed ({e}); nothing pushed");
        }
        let Some(up) = i.upstream.clone() else {
            if i.detached {
                bail!("HEAD is detached; check out a branch, then push");
            }
            return first_push(ctx);
        };
        if i.pulled > 0 {
            if let Some(text) = describe(&i) {
                ui::mark(Mark::Ok, &text);
            }
            let fresh = reload(ctx)?;
            let problems = commands::problems(&fresh)?;
            if !problems.is_empty() {
                for p in &problems {
                    ui::mark(Mark::Fail, p);
                }
                bail!("the combined configuration has problems; fix them, run `heimr commit`, then `heimr commit --push` again");
            }
        }
        if i.ahead == 0 {
            ui::done(Mark::Skip, "Nothing to push.");
            return Ok(());
        }
        let o = git(ctx, &["push", "--quiet"])?;
        if o.ok() {
            ui::done(
                Mark::Ok,
                &format!(
                    "Pushed {} to {up}.",
                    crate::output::n(i.ahead, "commit", "commits")
                ),
            );
            return Ok(());
        }
        if !race(&o.stderr) {
            bail!("git push failed: {}", said(&o));
        }
    }
    bail!("the push was rejected three times; another Mac is pushing at the same moment, try again")
}

pub fn toml_diff(old: &toml::Value, new: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    match (old, new) {
        (toml::Value::Table(a), toml::Value::Table(b)) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match (a.get(k), b.get(k)) {
                    (Some(x), Some(y)) => toml_diff(x, y, &path, out),
                    _ => out.push(path),
                }
            }
        }
        _ => {
            if old != new {
                out.push(prefix.to_string());
            }
        }
    }
}

pub fn commit_message(sys: &dyn System, repo: &Path, staged: &[String]) -> String {
    let mut changed = Vec::new();
    if staged.iter().any(|s| s == CONFIG_FILE) {
        let old = sys
            .run(
                "git",
                &[
                    "-C",
                    &repo.to_string_lossy(),
                    "show",
                    &format!("HEAD:./{CONFIG_FILE}"),
                ],
            )
            .ok()
            .filter(|o| o.ok())
            .and_then(|o| o.stdout_str().parse::<toml::Value>().ok());
        let new = sys
            .read(&repo.join(CONFIG_FILE))
            .ok()
            .flatten()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| t.parse::<toml::Value>().ok());
        if let (Some(o), Some(n)) = (old, new) {
            toml_diff(&o, &n, "", &mut changed);
        }
    }
    let others: Vec<&String> = staged
        .iter()
        .filter(|s| *s != CONFIG_FILE && !s.starts_with("docs/"))
        .collect();
    let mut parts: Vec<String> = changed.clone();
    parts.extend(others.iter().map(|s| s.to_string()));
    if parts.is_empty() {
        return "heimr: update".into();
    }
    let shown: Vec<String> = parts.iter().take(5).cloned().collect();
    let more = parts.len().saturating_sub(5);
    format!(
        "heimr: {}{}",
        shown.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    )
}

pub fn commit(ctx: &Ctx, message: Option<&str>, push: bool, prefer: Prefer) -> Result<i32> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    if !is_git(ctx.sys, &ctx.repo) {
        bail!(
            "{} is not a Git working copy; run `git init` there first",
            ctx.repo.display()
        );
    }
    if commands::check(ctx, false)? != 0 {
        bail!("fix the problems above, then commit");
    }
    let catalog = docs::catalog_rel(ctx);
    let usable = usable_catalog(ctx);
    if usable
        && (ctx.config.root.settings.catalog.is_some() || ctx.sys.exists(&ctx.repo.join(&catalog)))
    {
        docs::docs(ctx, false)?;
    }
    let mut paths = commit_paths(ctx, usable.then_some(catalog.as_str()));
    let deleted = deleted_since_head(ctx, &repo, &paths);
    paths.extend(deleted);
    refuse_staged_outside(ctx, &repo)?;
    let before = staged_files(ctx, &repo).unwrap_or_default();
    let mut args: Vec<&str> = vec!["-C", &repo, "add", "--"];
    args.extend(paths.iter().map(String::as_str));
    args.push(FINDER_FILES);
    let out = ctx.sys.run("git", &args)?;
    if !out.ok() {
        bail!("git add failed: {}", out.stderr.trim());
    }
    if !before.is_empty() {
        ui::note(&format!(
            "staged before this run and part of the commit as well: {}",
            before.join(", ")
        ));
    }
    let staged = staged_files(ctx, &repo)?;
    if staged.is_empty() {
        if push {
            ui::mark(Mark::Skip, "nothing to commit");
            self::push(ctx, prefer)?;
        } else {
            ui::done(Mark::Skip, "Nothing to commit.");
        }
        return Ok(0);
    }
    let msg = match message {
        Some(m) => m.to_string(),
        None => commit_message(ctx.sys, &ctx.repo, &staged),
    };
    needs_identity(ctx)?;
    let what = run_commit(ctx, &repo, &msg)?;
    if push {
        ui::mark_verbatim(Mark::Ok, &format!("committed: {what}"));
        self::push(ctx, prefer)?;
    } else {
        ui::done(Mark::Ok, &format!("Committed: {what}"));
    }
    Ok(0)
}

const FINDER_FILES: &str = ":(exclude,glob)**/.DS_Store";

pub fn uncommitted(ctx: &Ctx) -> Vec<String> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let paths = commit_paths(ctx, Some(docs::catalog_rel(ctx).as_str()));
    let mut args: Vec<&str> = vec![
        "-C",
        &repo,
        "-c",
        "core.quotePath=false",
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    args.push(FINDER_FILES);
    match ctx.sys.run("git", &args) {
        Ok(o) if o.ok() => o
            .stdout_str()
            .lines()
            .filter_map(|l| l.get(3..))
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn usable_catalog(ctx: &Ctx) -> bool {
    docs::catalog_path(ctx)
        .map_err(|why| ui::warn(&format!("{why}; the catalog is left as it is")))
        .is_ok()
}

fn commit_paths(ctx: &Ctx, catalog: Option<&str>) -> Vec<String> {
    let mut paths: Vec<String> = vec![CONFIG_FILE.into()];
    let mut candidates: Vec<String> = vec![
        ctx.desired.files_dir.clone(),
        crate::casks::DIR.into(),
        "files".into(),
    ];
    candidates.extend(catalog.map(String::from));
    let mut layers: Vec<Layer> = Vec::new();
    layers.extend(
        ctx.config
            .root
            .profile
            .keys()
            .map(|p| Layer::Profile(p.clone())),
    );
    layers.extend(
        ctx.config
            .root
            .machine
            .keys()
            .map(|m| Layer::Machine(m.clone())),
    );
    candidates.extend(layers.iter().map(|l| copies::layer_rel(ctx, l)));
    for (_, layer) in ctx.config.all_layers() {
        candidates.extend(layer.terminal.iter().map(|t| t.plist.clone()));
        candidates.extend(layer.defaults_whole.values().cloned());
        candidates.extend(
            layer
                .wallpaper
                .iter()
                .filter(|w| w.source == "file")
                .filter_map(|w| w.path.clone())
                .filter(|p| crate::ctx::safe_rel(p)),
        );
    }
    let (here, gone): (Vec<String>, Vec<String>) = candidates
        .into_iter()
        .partition(|p| ctx.sys.exists(&ctx.repo.join(p)));
    for p in here.into_iter().chain(still_tracked(ctx, gone)) {
        if !paths.contains(&p) {
            paths.push(p);
        }
    }
    paths
}

fn still_tracked(ctx: &Ctx, gone: Vec<String>) -> Vec<String> {
    let gone: Vec<String> = gone
        .iter()
        .filter(|p| crate::ctx::safe_rel(p))
        .map(|p| crate::areas::norm_rel(p))
        .collect();
    if gone.is_empty() {
        return gone;
    }
    let mut args: Vec<&str> = vec!["ls-files", "-z", "--"];
    args.extend(gone.iter().map(String::as_str));
    let tracked = git(ctx, &args)
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str())
        .unwrap_or_default();
    gone.into_iter()
        .filter(|p| {
            tracked.split('\0').any(|t| {
                t.strip_prefix(p.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        })
        .collect()
}

fn deleted_since_head(ctx: &Ctx, repo: &str, paths: &[String]) -> Vec<String> {
    let gone = missing_since_head(ctx, repo, paths);
    if gone.is_empty() {
        return Vec::new();
    }
    let mut args: Vec<&str> = vec![
        "-C",
        repo,
        "-c",
        "core.quotePath=false",
        "ls-files",
        "--deleted",
        "--",
    ];
    args.extend(gone.iter().map(String::as_str));
    let Ok(o) = ctx.sys.run("git", &args) else {
        return Vec::new();
    };
    if !o.ok() {
        return Vec::new();
    }
    let mut deleted: Vec<String> = Vec::new();
    for line in o
        .stdout_str()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let rel = line.to_string();
        if gone.contains(&rel) && !paths.contains(&rel) && !deleted.contains(&rel) {
            deleted.push(rel);
        }
    }
    deleted
}

fn missing_since_head(ctx: &Ctx, repo: &str, paths: &[String]) -> Vec<String> {
    let before = ctx
        .sys
        .run(
            "git",
            &["-C", repo, "show", &format!("HEAD:./{CONFIG_FILE}")],
        )
        .ok()
        .filter(|o| o.ok())
        .and_then(|o| crate::config::Config::parse(&o.stdout_str()).ok());
    let Some(before) = before else {
        return Vec::new();
    };
    let mut gone: Vec<String> = Vec::new();
    for (_, layer) in before.all_layers() {
        for p in layer
            .terminal
            .iter()
            .map(|t| crate::areas::norm_rel(&t.plist))
            .chain(
                layer
                    .defaults_whole
                    .values()
                    .map(|r| crate::areas::norm_rel(r)),
            )
        {
            if !ctx.sys.exists(&ctx.repo.join(&p)) && !paths.contains(&p) && !gone.contains(&p) {
                gone.push(p);
            }
        }
    }
    gone
}

fn refuse_staged_outside(ctx: &Ctx, repo: &str) -> Result<()> {
    let outside = staged_outside(ctx, repo)?;
    if !outside.is_empty() {
        bail!(
            "files outside {} are staged in the enclosing Git repository and would go into the commit: {}; unstage them with `git restore --staged`, then commit again",
            ctx.repo.display(),
            outside.join(", ")
        );
    }
    Ok(())
}

fn staged_outside(ctx: &Ctx, repo: &str) -> Result<Vec<String>> {
    let prefix = ctx
        .sys
        .run("git", &["-C", repo, "rev-parse", "--show-prefix"])?
        .stdout_str()
        .trim()
        .to_string();
    if prefix.is_empty() {
        return Ok(Vec::new());
    }
    let all = ctx.sys.run(
        "git",
        &[
            "-C",
            repo,
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "--name-only",
        ],
    )?;
    Ok(all
        .stdout_str()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(&prefix))
        .map(str::to_string)
        .collect())
}

fn staged_files(ctx: &Ctx, repo: &str) -> Result<Vec<String>> {
    Ok(ctx
        .sys
        .run(
            "git",
            &[
                "-C",
                repo,
                "-c",
                "core.quotePath=false",
                "diff",
                "--cached",
                "--name-only",
                "--relative",
            ],
        )?
        .stdout_str()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

fn run_commit(ctx: &Ctx, repo: &str, msg: &str) -> Result<String> {
    let socket = crate::remote::commit_signing_socket(ctx);
    let env: Vec<(&str, &str)> = socket
        .as_deref()
        .map(|s| ("SSH_AUTH_SOCK", s))
        .into_iter()
        .collect();
    let answer = ctx.sys.run_env(
        "git",
        &[
            "-C",
            repo,
            "-c",
            "user.useConfigOnly=true",
            "commit",
            "-m",
            msg,
        ],
        &env,
    )?;
    if !answer.ok() {
        let said: String = answer
            .stdout_str()
            .lines()
            .chain(answer.stderr.lines())
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .map(|l| format!("\n  {l}"))
            .collect();
        bail!("git commit failed (exit {}){said}", answer.code);
    }
    let hash = answer
        .stdout_str()
        .lines()
        .find_map(|l| {
            let inner = l.trim().strip_prefix('[')?.split(']').next()?;
            inner.split_whitespace().last().map(String::from)
        })
        .unwrap_or_default();
    Ok(if hash.is_empty() {
        msg.to_string()
    } else {
        format!("{hash} {msg}")
    })
}
