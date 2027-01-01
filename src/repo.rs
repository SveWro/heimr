use crate::base::{self, Shared, BASE_FILE};
use crate::commands;
use crate::config::Config;
use crate::copies;
use crate::ctx::{config_text, read_config, state_path_for, Ctx, CONFIG_FILE};
use crate::docs;
use crate::machines::folders::every_folder;
use crate::machines::held;
use crate::machines::left;
use crate::machines::meanwhile::Sides;
use crate::machines::renames::{self, Renamed};
use crate::merge::{merge3_beside, Merged, Prefer};
use crate::names;
use crate::secrets::seen::spelling;
use crate::state::State;
use crate::system::{is_abandoned, is_unfinished, Output, System};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use toml_edit::DocumentMut;

mod attributes;
mod carried;
pub(crate) mod leftovers;
mod line_ends;
mod refused;
mod rules;
mod since;

use carried::Carried;

const MOST_WAITING: usize = 100;

fn inside(sys: &dyn System, repo: &Path) -> Result<Output> {
    sys.run(
        "git",
        &[
            "-C",
            &repo.to_string_lossy(),
            "rev-parse",
            "--is-inside-work-tree",
        ],
    )
}

pub fn is_git(sys: &dyn System, repo: &Path) -> bool {
    inside(sys, repo).is_ok_and(|o| o.ok()) || git_fails(sys, repo).is_some()
}

pub fn git_fails(sys: &dyn System, repo: &Path) -> Option<String> {
    if !sys.exists(&repo.join(".git")) {
        return None;
    }
    let why = match inside(sys, repo) {
        Ok(o) if o.ok() || o.stderr.contains("not a git repository") => return None,
        Ok(o) => said(&o),
        Err(e) => format!("{e:#}"),
    };
    Some(format!("git does not work on this Mac: {why}"))
}

fn refuse_without_git(ctx: &Ctx) -> Result<()> {
    match git_fails(ctx.sys, &ctx.repo) {
        Some(why) => bail!(why),
        None => Ok(()),
    }
}

pub fn head(sys: &dyn System, repo: &Path) -> Option<String> {
    sys.run("git", &["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim().to_string())
}

pub(crate) fn whole_commit(sys: &dyn System, repo: &Path, id: &str) -> Option<String> {
    if crate::remote::full_commit(id) {
        return Some(id.to_string());
    }
    if id.len() < 7 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let place = repo.to_string_lossy();
    let git = |args: &[&str]| -> Option<String> {
        let full = [&["-C", place.as_ref(), "rev-parse"], args].concat();
        let o = sys.run("git", &full).ok().filter(Output::ok)?;
        Some(o.stdout_str().trim().to_string())
    };
    let objects = git(&[&format!("--disambiguate={id}")])?;
    let is_commit = |object: &&str| {
        let named = format!("{object}^{{commit}}");
        git(&["--verify", "--quiet", &named]).as_deref() == Some(*object)
    };
    let mut commits = objects.lines().filter(is_commit);
    let found = commits.next()?.to_string();
    commits.next().is_none().then_some(found)
}

pub fn ensure_machine(doc: &mut DocumentMut, machine: &str) -> bool {
    let has_machines = doc
        .get("machine")
        .and_then(|i| i.as_table_like())
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    if !has_machines || tomlutil::layer_table_ref(doc, &Layer::Machine(machine.into())).is_some() {
        return false;
    }
    let added = tomlutil::layer_table_mut(doc, &Layer::Machine(machine.into()), true).is_some();
    if let Some(machines) = doc.get_mut("machine") {
        tomlutil::tidy_inline(machines);
    }
    added
}

pub struct Init<'a> {
    pub source: Option<&'a str>,
    pub new: bool,
    pub into: Option<PathBuf>,
    pub machine: Option<String>,
    pub state: Option<PathBuf>,
    pub binary: &'a str,
}

enum Folder {
    Free,
    Leftover,
    EmptyClone,
}

pub fn init(sys: &dyn System, init: Init) -> Result<i32> {
    let home = sys.home();
    let dir = init_dir(init.into.clone(), &home);
    let folder = folder_state(sys, &dir, &init)?;
    let machine = match init.machine.clone().or_else(|| env("HEIMR_MACHINE")) {
        Some(m) => m,
        None => sys.computer_name()?,
    };
    match (init.source, folder) {
        (Some(source), Folder::Free) => {
            clone_into(sys, source, &dir)?;
            if !init.new {
                leave_empty_branch(sys, &dir)?;
            }
        }
        (Some(source), Folder::Leftover) => same_clone(sys, source, &dir)?,
        (Some(source), Folder::EmptyClone) => fill_clone(sys, source, &dir)?,
        (None, Folder::Free) => start_repo(sys, &dir)?,
        (None, _) => {}
    }
    let started = !sys.exists(&dir.join(CONFIG_FILE));
    if started && !init.new {
        bail!(
            "the clone at {} has no {CONFIG_FILE} at its root\n`{}` writes a first one there; if this was the wrong repository, remove the folder and run heimr init again",
            ui::tilde(&home, &dir),
            init_new_command(&home, &dir)
        );
    }
    let section = if started {
        start_config(sys, &dir, &machine)?;
        Section::There
    } else {
        add_own_section(sys, &dir, &machine)?
    };
    let state = state_path_for(sys, init.state.clone(), &home, &dir);
    renames::note_set_up(sys, (&dir, &state), &machine);
    match crate::hook::install(sys, &dir, init.binary, init.state) {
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
        let renamed = renames::called_now(sys, &dir, &machine);
        let names = (machine.as_str(), renamed.as_deref());
        ui::next_steps(&init_hints((&home, &dir), &section, names));
    }
    ui::done(Mark::Ok, &format!("Repository ready at {}.", dir.display()));
    Ok(0)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn init_dir(into: Option<PathBuf>, home: &Path) -> PathBuf {
    let dir = into
        .or_else(|| env("HEIMR_REPO").map(PathBuf::from))
        .unwrap_or_else(|| home.join(".config/heimr/repo"));
    std::path::absolute(&dir).unwrap_or(dir)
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

fn folder_state(sys: &dyn System, dir: &Path, init: &Init) -> Result<Folder> {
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
            "{} exists and is not empty; heimr init requires an empty folder, so name another one with --repo or empty this one",
            dir.display()
        );
    }
    if init.new {
        return Ok(Folder::Leftover);
    }
    let branches = branches_elsewhere(sys, dir);
    if !branches.is_empty() {
        bail!(choose_branch(sys, dir, &branches));
    }
    let again = init
        .source
        .is_some_and(|s| origin_of(sys, dir) == s && unborn(sys, dir));
    if again {
        return Ok(Folder::EmptyClone);
    }
    bail!(without_config(sys, dir));
}

fn without_config(sys: &dyn System, dir: &Path) -> String {
    format!(
        "{} holds a Git repository without {CONFIG_FILE}, perhaps from an earlier heimr init\n`{}` writes a first {CONFIG_FILE} there; to clone again, remove the folder first",
        ui::tilde(&sys.home(), dir),
        init_new_command(&sys.home(), dir)
    )
}

fn unborn(sys: &dyn System, dir: &Path) -> bool {
    let at = dir.to_string_lossy();
    let answers = |args: &[&str]| {
        let mut full: Vec<&str> = vec!["-C", &at];
        full.extend(args);
        sys.run("git", &full).is_ok_and(|o| o.ok())
    };
    answers(&["symbolic-ref", "--quiet", "HEAD"])
        && !answers(&["rev-parse", "--verify", "--quiet", "HEAD"])
}

fn fill_clone(sys: &dyn System, source: &str, dir: &Path) -> Result<()> {
    let at = dir.to_string_lossy();
    ui::progress(&format!("fetching {source}"));
    let fetched = sys.run(
        "git",
        &["-C", &at, "fetch", "--quiet", "--no-tags", "origin"],
    )?;
    if !fetched.ok() {
        bail!("git fetch failed: {}", said(&fetched));
    }
    if branches_elsewhere(sys, dir).is_empty() {
        bail!(without_config(sys, dir));
    }
    let follows = ["-C", &at, "rev-parse", "--verify", "--quiet", "@{u}"];
    if !sys.run("git", &follows)?.ok() {
        return leave_empty_branch(sys, dir);
    }
    let merged = sys.run("git", &["-C", &at, "merge", "--quiet", "--ff-only", "@{u}"])?;
    if !merged.ok() {
        bail!("git merge failed: {}", said(&merged));
    }
    Ok(())
}

fn origin_of(sys: &dyn System, dir: &Path) -> String {
    sys.run(
        "git",
        &["-C", &dir.to_string_lossy(), "remote", "get-url", "origin"],
    )
    .ok()
    .filter(Output::ok)
    .map(|o| o.stdout_str().trim().to_string())
    .unwrap_or_default()
}

fn branches_elsewhere(sys: &dyn System, dir: &Path) -> Vec<String> {
    let repo = dir.to_string_lossy();
    let git = |args: &[&str]| -> Option<Output> {
        let mut full: Vec<&str> = vec!["-C", &repo];
        full.extend(args);
        sys.run("git", &full).ok().filter(Output::ok)
    };
    if git(&["rev-parse", "--verify", "--quiet", "HEAD"]).is_some() {
        return Vec::new();
    }
    git(&["for-each-ref", "--format=%(refname)", "refs/remotes"])
        .map(|o| {
            lines(&o)
                .iter()
                .filter_map(|l| l.strip_prefix("refs/remotes/"))
                .filter(|l| !l.ends_with("/HEAD"))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn choose_branch(sys: &dyn System, dir: &Path, branches: &[String]) -> String {
    let names: Vec<&str> = branches
        .iter()
        .map(|b| b.split_once('/').map_or(b.as_str(), |(_, name)| name))
        .collect();
    format!(
        "the default branch of the clone at {} has no commits; the remote has commits on {}\nmake the one with {CONFIG_FILE} the default branch on the Git host, then remove the folder and run heimr init again",
        ui::tilde(&sys.home(), dir),
        names.join(", ")
    )
}

fn leave_empty_branch(sys: &dyn System, dir: &Path) -> Result<()> {
    let branches = branches_elsewhere(sys, dir);
    let only = match branches.as_slice() {
        [] => return Ok(()),
        [only] => only,
        _ => bail!(choose_branch(sys, dir, &branches)),
    };
    let repo = dir.to_string_lossy();
    let out = sys.run(
        "git",
        &["-C", &repo, "checkout", "--quiet", "--track", only],
    )?;
    if !out.ok() {
        bail!("git checkout of {only} failed: {}", said(&out));
    }
    ui::note(&format!(
        "the default branch of the remote has no commits, so heimr checked out {only}, the only branch there"
    ));
    Ok(())
}

fn same_clone(sys: &dyn System, source: &str, dir: &Path) -> Result<()> {
    let origin = origin_of(sys, dir);
    if origin != source {
        let login = crate::agent::login_note(&origin, source)
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        bail!(
            "{} holds a Git repository whose origin ({}) differs from {source}{login}; remove the folder first, or leave the source out to start {CONFIG_FILE} in that repository",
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
        bail!("git init failed: {}{}", said(&out), without_tools(sys));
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
            section = crate::tomlutil::machine_header(machine)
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
                + without_tools(sys)
        );
    }
    Ok(())
}

fn without_tools(sys: &dyn System) -> &'static str {
    let there = sys.run("xcode-select", &["-p"]).is_ok_and(|o| o.ok());
    if there {
        ""
    } else {
        "\nthe Command Line Tools, which bring Git, are missing; `heimr bootstrap` installs them"
    }
}

enum Section {
    There,
    Added,
    Clash(String),
}

fn add_own_section(sys: &dyn System, dir: &Path, machine: &str) -> Result<Section> {
    let bytes = read_config(sys, dir)?
        .with_context(|| format!("the clone has no {CONFIG_FILE} at its root"))?;
    let before = String::from_utf8(bytes)?;
    let mut doc: DocumentMut = before
        .parse()
        .with_context(|| format!("cannot parse {CONFIG_FILE}"))?;
    let machines = doc.get("machine").and_then(|i| i.as_table_like());
    let known: Vec<&str> = machines
        .iter()
        .flat_map(|t| t.iter())
        .map(|(name, _)| name)
        .collect();
    if let Some(known) = names::sharing_folder(&known, machine) {
        ui::warn(&names::folder_is_taken(known, machine));
        return Ok(Section::Clash(known.to_string()));
    }
    if !ensure_machine(&mut doc, machine) {
        return Ok(Section::There);
    }
    let text = tomlutil::written(&before, &doc);
    sys.write(&dir.join(CONFIG_FILE), text.as_bytes(), None)?;
    ui::mark(
        Mark::Ok,
        &format!(
            "added an empty {section} section for this Mac's profiles and settings",
            section = crate::tomlutil::machine_header(machine)
        ),
    );
    Ok(Section::Added)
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

fn ways_to_the_section(known: &str) -> [(String, String); 2] {
    let quoted = crate::output::shell_quote(known);
    [
        (
            format!("sudo scutil --set ComputerName {quoted}"),
            "gives this Mac the name of the section; System Settings does it too, under General, About".to_string(),
        ),
        (
            format!("export HEIMR_MACHINE={quoted}"),
            "instead, in the profile of the shell: the Mac keeps its name and heimr finds the section".to_string(),
        ),
    ]
}

fn ways_to_the_new_name(
    renamed: Option<&str>,
    section: &Section,
    machine: &str,
) -> Vec<(String, String)> {
    let Some(now) = renamed else {
        return Vec::new();
    };
    let follow = (
        crate::machines::rename::follow_command(machine, now),
        format!("only if this Mac is the one that is called {now} now"),
    );
    let remove = matches!(section, Section::Added).then(|| {
        (
            crate::output::named_command("heimr machine remove", &[machine], ""),
            "after that, removes the empty section again".to_string(),
        )
    });
    std::iter::once(follow).chain(remove).collect()
}

fn init_hints(
    (home, dir): (&Path, &Path),
    section: &Section,
    (machine, renamed): (&str, Option<&str>),
) -> Vec<(String, String)> {
    let mut next = match section {
        Section::Clash(known) => ways_to_the_section(known).to_vec(),
        _ => Vec::new(),
    };
    next.extend(ways_to_the_new_name(renamed, section, machine));
    next.extend([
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
    ]);
    if matches!(section, Section::Added) {
        next.push((
            "heimr commit --push".to_string(),
            format!("records the new {section} section; until it is committed, the agent applies nothing on this Mac", section = crate::tomlutil::machine_header(machine)),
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

const TAKEN_OUT: char = '-';

#[derive(Debug, Default)]
struct Tally {
    decided: BTreeSet<String>,
    taken_out: BTreeSet<String>,
}

impl Tally {
    fn leave_out_what_stands(&mut self, ctx: &Ctx) {
        let bytes = read_config(ctx.sys, &ctx.repo).ok().flatten();
        let text = bytes.and_then(|b| config_text(b).ok()).unwrap_or_default();
        if let Ok(doc) = text.parse::<DocumentMut>() {
            self.taken_out
                .retain(|path| !tomlutil::has_dotted(doc.as_item(), path));
        }
    }

    fn leave_out_what_was_gone(&mut self, ctx: &Ctx, sides: [&str; 2]) {
        let read = |side| config_at(ctx, side)?.parse::<DocumentMut>().ok();
        if let [Some(here), Some(there)] = sides.map(read) {
            let docs = [here, there];
            self.taken_out.retain(|path| {
                let mut docs = docs.iter();
                docs.any(|doc| tomlutil::has_dotted(doc.as_item(), path))
            });
        }
    }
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

fn read_tally(sys: &dyn System, path: &Path) -> Tally {
    let bytes = sys.read(path).ok().flatten().unwrap_or_default();
    let mut tally = Tally::default();
    for line in String::from_utf8_lossy(&bytes).lines() {
        match line.strip_prefix(TAKEN_OUT) {
            Some(gone) => tally.taken_out.insert(gone.to_string()),
            None => !line.is_empty() && tally.decided.insert(line.to_string()),
        };
    }
    tally
}

fn decided_paths(sides: [&str; 3], shared: &Shared, chosen: &Merged) -> Vec<String> {
    let asked = merge3_beside(sides, Prefer::Neither, shared).unwrap_or_default();
    let decided = asked.conflicts.into_iter().map(|c| c.path);
    let gone = chosen.taken_out.iter().map(|p| format!("{TAKEN_OUT}{p}"));
    decided.chain(gone).collect()
}

fn only_path(path: &str) -> String {
    let mut quoted = String::from("\"/");
    for c in path.chars() {
        match c {
            '*' | '?' | '[' => quoted.push_str("\\\\"),
            '\\' => quoted.push_str("\\\\\\"),
            '"' => quoted.push('\\'),
            _ => {}
        }
        match c {
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn base_beside(tally: &Path) -> PathBuf {
    let mut name = tally.as_os_str().to_owned();
    name.push(".base");
    PathBuf::from(name)
}

fn driver(ctx: &Ctx, prefer: Prefer, shared: &Shared) -> Result<Driver> {
    let attributes = ctx.sys.temp_file(
        "attributes",
        format!(
            "{CONFIG_FILE} merge=heimr\n{} -merge\n",
            only_path(&format!("{}{BASE_FILE}", prefix(ctx)))
        )
        .as_bytes(),
        0o600,
    )?;
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "heimr".into());
    let tally = ctx.sys.temp_file("tally", b"", 0o600)?;
    if let Some(base) = shared {
        let text = base.doc.to_string();
        let beside = base_beside(&tally);
        ctx.sys.write(&beside, text.as_bytes(), Some(0o600))?;
    }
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

pub(crate) fn finish_rebase(repo: &Path) -> String {
    format!(
        "git -C {} -c merge.renames=false rebase --continue",
        crate::output::shell_quote(&repo.to_string_lossy())
    )
}

fn rebase_by_hand(ctx: &Ctx) -> String {
    format!(
        "`git -C {} -c merge.renames=false rebase -s recursive`, going on after each conflict with `{}`",
        crate::output::shell_quote(&ctx.repo.to_string_lossy()),
        finish_rebase(&ctx.repo)
    )
}

fn loads(c: &Config, fallback: &str) -> Result<()> {
    let mut machines = c.machine_names();
    if machines.is_empty() {
        machines.push(fallback.to_string());
    }
    for m in &machines {
        c.desired_for(m)?;
    }
    Ok(())
}

fn beside_base(ctx: &Ctx, text: &str) -> Result<Config> {
    Ok(Config::parse(text)?.with_base(base::read(ctx.sys, &ctx.repo)?))
}

fn config_in(ctx: &Ctx, rev: &str, text: &str) -> Result<Config> {
    let there = base::at(&|args| git(ctx, args), rev)?;
    Ok(Config::parse(text)?.with_base(there))
}

fn usable_here(ctx: &Ctx) -> bool {
    let read = read_config(ctx.sys, &ctx.repo).ok().flatten();
    read.and_then(|bytes| config_text(bytes).ok())
        .and_then(|text| beside_base(ctx, &text).ok())
        .is_some_and(|c| {
            let machines = &c.root.machine;
            let listed = machines.is_empty() || machines.contains_key(&ctx.machine);
            c.desired_for(&ctx.machine).is_ok() && (listed || !ctx.machine_explicit)
        })
}

fn garbled(text: &str, sides: &[&[u8]]) -> bool {
    text.contains(char::REPLACEMENT_CHARACTER)
        && sides.iter().any(|s| std::str::from_utf8(s).is_err())
}

struct Entries {
    own: String,
    listed: Vec<(String, String)>,
}

struct InTheWay {
    path: String,
    why: String,
    renamed: bool,
}

fn entries(git: &dyn Fn(&[&str]) -> Result<Output>, rev: &str) -> Result<Entries> {
    let listed = if rev.is_empty() {
        git(&["ls-files", "-s", "-z", "--full-name", "--", ":(top)"])?
    } else {
        git(&["ls-tree", "-r", "-z", "--full-tree", rev])?
    };
    let prefix = git(&["rev-parse", "--show-prefix"])?;
    let prefix = prefix.stdout_str().trim_end_matches('\n').to_string();
    let listed = listed.stdout_str();
    let listed = listed.split('\0').filter_map(|e| e.split_once('\t'));
    Ok(Entries {
        own: format!("{prefix}{CONFIG_FILE}"),
        listed: listed.map(|(k, p)| (k.into(), p.into())).collect(),
    })
}

impl Entries {
    fn is_link(&self) -> bool {
        let mut own = self.listed.iter().filter(|(_, path)| *path == self.own);
        own.any(|(kind, _)| !kind.starts_with("100"))
    }

    fn above_config(&self, name: &str) -> Vec<&str> {
        let folded = |path: &str| crate::unicode::composed(path).to_uppercase();
        let mut wanted = vec![folded(name)];
        for (at, _) in self.own.match_indices('/') {
            wanted.push(folded(&format!("{}/{name}", &self.own[..at])));
        }
        let paths = self.listed.iter().map(|(_, path)| path.as_str());
        paths
            .filter(|path| wanted.contains(&folded(path)))
            .collect()
    }

    fn in_the_way(&self) -> Option<InTheWay> {
        let folded = |path: &str| crate::unicode::composed(path).to_uppercase();
        let (own, place) = (&self.own, folded(&self.own));
        let there = self.listed.iter().any(|(_, path)| path == own);
        self.listed.iter().find_map(|(_, path)| {
            let (here, shown) = (folded(path), ui::sanitize(path));
            let why = if below(&place, &here) {
                format!("{shown} is a link or a file where the folder of {CONFIG_FILE} belongs")
            } else if here == place && path != own && (there || !path.ends_with(CONFIG_FILE)) {
                format!("the file {shown} has to be called {own}, in the same letters")
            } else {
                return None;
            };
            Some(InTheWay {
                path: path.clone(),
                why,
                renamed: here == place && !there,
            })
        })
    }
}

pub(crate) fn plain_config(
    place: (&dyn System, &Path),
    git: &dyn Fn(&[&str]) -> Result<Output>,
    rev: &str,
) -> Result<()> {
    let entries = entries(git, rev)?;
    if entries.is_link() {
        bail!("it is a symbolic link or not a plain file");
    }
    if let Some(other) = entries.in_the_way() {
        bail!("{}", other.why);
    }
    match attributes::other_encoding(place, rev, &entries)? {
        Some(why) => bail!(why),
        None => Ok(()),
    }
}

pub(crate) fn not_utf8(sys: &dyn System, repo: &Path, e: anyhow::Error) -> anyhow::Error {
    let place = repo.to_string_lossy();
    let git = |args: &[&str]| sys.run("git", &[&["-C", &*place], args].concat());
    let committed = git(&["show", &format!("HEAD:./{CONFIG_FILE}")]);
    let committed = committed.is_ok_and(|o| o.ok() && std::str::from_utf8(&o.stdout).is_ok());
    if !committed || plain_config((sys, repo), &git, "").is_err() {
        return e;
    }
    let file = repo.join(CONFIG_FILE);
    let [file, place] = [file.to_string_lossy(), place].map(|p| crate::output::shell_quote(&p));
    anyhow!("{e:#}; the last commit has the file as UTF-8 still; saving it as UTF-8 in an editor keeps the local changes, and `rm {file} && git -C {place} checkout -- {CONFIG_FILE}` writes it again from that commit and discards the local changes to the file")
}

pub(crate) fn unusable_elsewhere(ctx: &Ctx) -> Option<String> {
    if !is_git(ctx.sys, &ctx.repo) {
        return None;
    }
    if ctx.sys.is_symlink(&ctx.repo.join(CONFIG_FILE)) {
        return Some(format!(
            "{CONFIG_FILE} is a symbolic link, and other Macs take no commit that has it as one; put a plain file in its place"
        ));
    }
    let mut entries = entries(&|args| git(ctx, args), "").ok()?;
    let own = entries.own.clone();
    entries.listed.retain(|(_, path)| !below(&own, path));
    let other = entries.in_the_way()?;
    let (top, path) = (toplevel(ctx), crate::output::shell_quote(&other.path));
    let way = if other.renamed {
        let own = crate::output::shell_quote(&own);
        format!("`git -C {top} mv -- {path} {own}` renames it")
    } else {
        format!("`git -C {top} rm --cached -- {path}` removes it from Git")
    };
    Some(format!(
        "{}, and other Macs take nothing from Git until that is fixed; {way}",
        other.why
    ))
}

fn earlier_config(
    sys: &dyn System,
    repo: &Path,
    good: &dyn Fn(&str, &[u8]) -> bool,
) -> Option<(String, Vec<u8>)> {
    let place = repo.to_string_lossy().into_owned();
    let git = |args: &[&str]| -> Option<Output> {
        let full = [&["-C", place.as_str()], args].concat();
        sys.run("git", &full).ok().filter(Output::ok)
    };
    let text_at = |commit: &str| -> Option<(String, Vec<u8>)> {
        let run = |args: &[&str]| sys.run("git", &[&["-C", place.as_str()], args].concat());
        plain_config((sys, repo), &run, commit).ok()?;
        let shown = git(&["show", &format!("{commit}:./{CONFIG_FILE}")])?;
        good(commit, &shown.stdout).then(|| (commit.to_string(), shown.stdout))
    };
    text_at("HEAD").or_else(|| {
        git(&[
            "log",
            "--no-show-signature",
            "--format=%H",
            "--max-count=50",
            "--",
            CONFIG_FILE,
            BASE_FILE,
        ])?
        .stdout_str()
        .lines()
        .find_map(|commit| text_at(commit.trim()))
    })
}

fn last_good_config(sys: &dyn System, repo: &Path) -> Option<(String, Config)> {
    let whole = |commit: &str, bytes: &[u8]| -> Option<Config> {
        let config = Config::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let config = config.with_base(base::in_repo(sys, repo, commit).ok()?);
        loads(&config, "this").is_ok().then_some(config)
    };
    let (commit, bytes) = earlier_config(sys, repo, &|c, b| whole(c, b).is_some())?;
    let config = whole(&commit, &bytes)?;
    Some((commit, config))
}

pub fn config_before_a_bad_commit(sys: &dyn System, repo: &Path) -> Option<Config> {
    let (commit, config) = last_good_config(sys, repo)?;
    (commit != "HEAD").then_some(config)
}

pub fn config_of_the_last_commit(sys: &dyn System, repo: &Path) -> Option<Config> {
    let (commit, config) = last_good_config(sys, repo)?;
    (commit == "HEAD").then_some(config)
}

pub(crate) fn no_config_in(sys: &dyn System, repo: &Path) -> Option<String> {
    if !sys.exists(repo) {
        return None;
    }
    let (last, _) = earlier_config(sys, repo, &|_, _| true)?;
    let place = crate::output::shell_quote(&repo.to_string_lossy());
    let back = format!("`git -C {place} checkout {last} -- {CONFIG_FILE}`");
    if last == "HEAD" {
        return Some(format!(
            "it was deleted here and not committed; {back} restores it"
        ));
    }
    Some(match removal(sys, repo) {
        Removal::NoBranch(branch) => format!("a commit removed it, and no branch is checked out here; `git -C {place} switch {branch}` returns to one, and if {CONFIG_FILE} is missing there too, heimr then shows how to restore it"),
        Removal::Followed => format!("a commit removed it; `heimr sync` takes the commit of another Mac that restores it, and {back} takes the last version from the history"),
        Removal::Alone(whose) => format!("{whose} removed it; {back} takes the last version from the history, and `heimr commit` records that"),
    })
}

enum Removal {
    NoBranch(String),
    Followed,
    Alone(&'static str),
}

fn removal(sys: &dyn System, repo: &Path) -> Removal {
    let place = repo.to_string_lossy();
    let git = |args: &[&str]| {
        let full = [&["-C", place.as_ref()], args].concat();
        let o = sys.run("git", &full).ok().filter(Output::ok)?;
        Some(o.stdout_str().trim().to_string())
    };
    let Some(head) = git(&["symbolic-ref", "-q", "HEAD"]) else {
        if rebasing_in(sys, repo) {
            return Removal::Followed;
        }
        let branches = git(&["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"]);
        let only = branches.filter(|b| !b.is_empty() && b.lines().count() == 1);
        return Removal::NoBranch(
            only.map_or("<branch>".into(), |b| crate::output::shell_quote(&b)),
        );
    };
    let format = ["log", "--no-show-signature", "--format=%H", "--max-count=1"];
    let Some(commit) = git(&[&format[..], &["--", CONFIG_FILE]].concat()) else {
        return Removal::Followed;
    };
    if git(&["rev-parse", "--verify", "--quiet", "@{u}"]).is_some() {
        return match git(&["merge-base", "--is-ancestor", &commit, "@{u}"]) {
            Some(_) => Removal::Followed,
            None => Removal::Alone("a commit of this Mac"),
        };
    }
    if git(&["for-each-ref", "--format=%(upstream)", &head]).is_none_or(|up| !up.is_empty()) {
        return Removal::Followed;
    }
    let elsewhere = git(&["for-each-ref", "--contains", &commit, "refs/remotes"]);
    Removal::Alone(if elsewhere.is_some_and(|refs| refs.is_empty()) {
        "a commit of this Mac"
    } else {
        "a commit"
    })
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
    let read = |p: &Path| -> Result<Vec<u8>> {
        sys.read(p)?
            .ok_or_else(|| anyhow::anyhow!("{} does not exist", p.display()))
    };
    let sides = [read(base)?, read(ours)?, read(theirs)?];
    let [b, o, t] = sides.each_ref().map(|s| String::from_utf8_lossy(s));
    let beside = tally.map(|tally| sys.read(&base_beside(tally)));
    let beside = beside.transpose()?.flatten().map(base::Base::from_bytes);
    let shared: Shared = beside.transpose()?.map(Arc::new);
    let merged = match merge3_beside([&b, &o, &t], prefer, &shared) {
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
    let loaded = if garbled(&merged.text, &sides.each_ref().map(Vec::as_slice)) {
        Err(anyhow::anyhow!("{CONFIG_FILE} is not UTF-8"))
    } else {
        Config::parse(&merged.text).and_then(|c| loads(&c.with_base(shared.clone()), "this"))
    };
    if let Err(e) = loaded {
        eprintln!(
            "{}the combined {CONFIG_FILE} would not load: {}",
            ui::err().mark(Mark::Fail),
            ui::sanitize(&format!("{e:#}"))
        );
        return Ok(1);
    }
    sys.write(ours, merged.text.as_bytes(), None)?;
    if let (Some(path), false) = (tally, prefer == Prefer::Neither) {
        add_tally(sys, path, &decided_paths([&b, &o, &t], &shared, &merged))?;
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
    pub taken_out: Vec<String>,
    pub side: Option<&'static str>,
    unpushed: bool,
    followed: bool,
    cancelled: bool,
    only_catalog: Option<OnlyCatalog>,
    dropped: Option<Dropped>,
}

impl Integration {
    fn unpushed() -> Self {
        Integration {
            unpushed: true,
            ..Integration::default()
        }
    }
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
        if !git(ctx, &["rev-parse", "--verify", "--quiet", "HEAD"])?.ok() {
            bail!("nothing is committed here yet, and {upstream} has commits; `heimr commit` records what is here, and the next `heimr sync` puts it on top of them");
        }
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
    rebasing_in(ctx.sys, &ctx.repo)
}

pub(crate) fn rebasing_in(sys: &dyn System, repo: &Path) -> bool {
    ["rebase-merge", "rebase-apply"]
        .iter()
        .any(|name| git_file(sys, repo, name).is_some_and(|folder| sys.is_dir(&folder)))
}

pub(crate) fn history_step(sys: &dyn System, repo: &Path) -> Option<&'static str> {
    if rebasing_in(sys, repo) {
        return Some("a rebase");
    }
    left_open(sys, repo, "BISECT_LOG").then_some("a bisect")
}

const LATELY: u64 = 3600;

fn fetched_lately(ctx: &Ctx) -> bool {
    let Some(file) = git_file(ctx.sys, &ctx.repo, "FETCH_HEAD") else {
        return false;
    };
    let got_some = ctx.sys.size_of(&file).is_some_and(|size| size > 0);
    let at = ctx.sys.changed_at(&file).filter(|_| got_some);
    at.is_some_and(|at| crate::agent::within(at, crate::agent::now(), LATELY))
}

pub(crate) fn may_be_behind(ctx: &Ctx) -> bool {
    let Ok(Some(upstream)) = upstream_name(&|args| git(ctx, args)) else {
        return false;
    };
    !fetched_lately(ctx) || counts(ctx, &upstream).is_ok_and(|(_, behind)| behind > 0)
}

pub(crate) fn left_open(sys: &dyn System, repo: &Path, name: &str) -> bool {
    git_file(sys, repo, name).is_some_and(|file| sys.exists(&file))
}

fn git_file(sys: &dyn System, repo: &Path, name: &str) -> Option<PathBuf> {
    let place = repo.to_string_lossy();
    let said = sys.run("git", &["-C", &place, "rev-parse", "--git-path", name]);
    let said = said.ok().filter(|o| o.ok())?.stdout_str();
    let path = PathBuf::from(said.trim());
    Some(if path.is_absolute() {
        path
    } else {
        repo.join(path)
    })
}

fn prefix(ctx: &Ctx) -> String {
    git(ctx, &["rev-parse", "--show-prefix"])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim_end_matches('\n').to_string())
        .unwrap_or_default()
}

pub fn reload<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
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

pub fn with_section<'a>(ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let is_missing = |ctx: &Ctx| quietly_reloaded(ctx).is_ok_and(|now| now.has_no_section());
    if ctx.has_no_section() && is_missing(ctx) {
        return None;
    }
    reload(ctx).ok()
}

fn quietly_reloaded<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    Ctx::load_with(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(ctx.machine.clone()),
        Some(ctx.state_path.clone()),
        true,
    )
}

fn catalog_text(ctx: &Ctx) -> Result<Option<(String, String)>> {
    catalog_of(&reload(ctx)?)
}

fn catalog_of(fresh: &Ctx) -> Result<Option<(String, String)>> {
    let rel = match docs::catalog_path(fresh) {
        Ok((rel, _)) => rel,
        Err(why) => {
            ui::warn(&format!("{why}; the catalog is left unchanged"));
            return Ok(None);
        }
    };
    let tracked = git(
        fresh,
        &["ls-files", "--error-unmatch", "--", &literal(&rel)],
    )
    .map(|o| o.ok())
    .unwrap_or(false);
    if fresh.config.root.settings.catalog.is_none()
        && !tracked
        && !fresh.sys.exists(&fresh.repo.join(&rel))
    {
        return Ok(None);
    }
    Ok(Some((rel, docs::generate(fresh)?)))
}

fn write_catalog(fresh: &Ctx) -> Result<Option<String>> {
    let Some((rel, text)) = catalog_of(fresh)? else {
        return Ok(None);
    };
    fresh
        .sys
        .write(&fresh.repo.join(&rel), text.as_bytes(), None)?;
    Ok(Some(rel))
}

fn abort_with(ctx: &Ctx, message: String) -> anyhow::Error {
    let _ = git(ctx, &["rebase", "--abort"]);
    anyhow::anyhow!(message)
}

fn left_rebasing(ctx: &Ctx, e: anyhow::Error) -> anyhow::Error {
    if !rebasing(ctx) {
        return e;
    }
    let taken_back = abort_with(ctx, format!("{e:#}; nothing was changed"));
    if !rebasing(ctx) {
        return taken_back;
    }
    anyhow::anyhow!(
        "{e:#}\ngit could not end the rebase either; `git -C {} rebase --abort` returns to the state before",
        crate::output::shell_quote(&ctx.repo.to_string_lossy())
    )
}

fn settle_hint(ctx: &Ctx) -> String {
    format!(
        "Keep the remote's values with `heimr sync --prefer remote`, this Mac's with `heimr sync --prefer local`, or combine by hand with {}",
        rebase_by_hand(ctx)
    )
}

fn both_bases(upstream: &str, (kept_there, kept_here): (bool, bool)) -> String {
    let removed = |by: &str, other: &str, takes: &str, keeps: &str| {
        format!(
            "{by} removed {BASE_FILE}, and {other} has a new copy of it, so heimr left everything unchanged, including the local commits. `heimr sync --prefer {takes}` removes the base, with every value that only the base sets; `heimr sync --prefer {keeps}` keeps the new copy"
        )
    };
    if !kept_there {
        return removed(upstream, "this Mac", "remote", "local");
    }
    if !kept_here {
        return removed("this Mac", upstream, "local", "remote");
    }
    format!(
        "{BASE_FILE} was replaced here and on {upstream}, so heimr left everything unchanged, including the local commits. `heimr sync --prefer remote` keeps the copy from {upstream}, `heimr sync --prefer local` this Mac's; `{}` brings the latest base afterwards",
        base::UPDATE
    )
}

fn missing_there(upstream: &str) -> String {
    format!("{CONFIG_FILE} is missing on {upstream}, so heimr took nothing from there and this Mac remains unchanged; it has to be restored on the Mac that removed it")
}

fn resolve_config(rebase: &Rebase) -> Result<Vec<String>> {
    let Rebase {
        ctx,
        upstream,
        prefer,
        ref shared,
        ..
    } = *rebase;
    let stage = |n: u8| -> Result<Option<Output>> {
        let shown = git(ctx, &["show", &format!(":{n}:./{CONFIG_FILE}")])?;
        Ok(Some(shown).filter(Output::ok))
    };
    let raw = [stage(1)?, stage(2)?, stage(3)?];
    let [base, ours, theirs] = raw.each_ref().map(|s| s.as_ref().map(Output::stdout_str));
    let base = base.unwrap_or_default();
    let Some(ours) = ours else {
        return Err(abort_with(ctx, missing_there(upstream)));
    };
    if theirs.is_none() && prefer != Prefer::Ours {
        return Err(abort_with(
            ctx,
            format!("a commit of this Mac removes {CONFIG_FILE}, and {upstream} changed it, so heimr left everything unchanged. `heimr sync --prefer remote` keeps the file from {upstream}"),
        ));
    }
    let merged = match &theirs {
        Some(theirs) => combined_config(rebase, [&base, &ours, theirs])?,
        None => Merged::whole(&ours),
    };
    let text = &merged.text;
    let sides: Vec<&[u8]> = raw.iter().flatten().map(|s| s.stdout.as_slice()).collect();
    if garbled(text, &sides) {
        return Err(abort_with(
            ctx,
            format!("{CONFIG_FILE} is not UTF-8 here or on {upstream}, so heimr left everything unchanged; it has to be corrected on the Mac that wrote it"),
        ));
    }
    let path = ctx.sys.resolve(&ctx.repo.join(CONFIG_FILE));
    let mode = ctx.sys.mode_of(&path).map(|m| m & 0o777);
    ctx.sys.write(&path, text.as_bytes(), mode)?;
    let Some(theirs) = theirs else {
        return Ok(vec![CONFIG_FILE.to_string()]);
    };
    Ok(if prefer == Prefer::Neither {
        Vec::new()
    } else {
        decided_paths([&base, &ours, &theirs], shared, &merged)
    })
}

fn side_of(value: &str) -> String {
    if value == "removed" {
        "removed it".into()
    } else if value == crate::merge::RESET {
        "resets it".into()
    } else {
        format!("has {value}")
    }
}

fn conflict_text(ctx: &Ctx, sides: &Sides, merged: &Merged) -> String {
    let upstream = sides.upstream;
    let conflicts = &merged.conflicts;
    let mut list: Vec<String> = conflicts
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
    list.extend(merged.reasons.iter().map(|r| format!("  {r}")));
    let way = match sides.way_out(&ctx.machine, conflicts.len()) {
        Some(way) => format!(
            "{way}\nTo combine by hand instead, use {}",
            rebase_by_hand(ctx)
        ),
        None => settle_hint(ctx),
    };
    format!(
        "{CONFIG_FILE} was edited at the same place here and on {upstream}, so heimr left everything unchanged, including the local commits:\n{}\n{way}.",
        list.join("\n")
    )
}

fn combined_config(rebase: &Rebase, texts: [&str; 3]) -> Result<Merged> {
    let (ctx, upstream) = (rebase.ctx, rebase.upstream);
    let [base, ours, theirs] = texts;
    let merged = match merge3_beside(texts, rebase.prefer, &rebase.shared) {
        Ok(m) => m,
        Err(e) => {
            return Err(abort_with(
                ctx,
                format!(
                    "{CONFIG_FILE} cannot be combined automatically ({}); nothing was changed",
                    crate::config::without_source(&e)
                ),
            ))
        }
    };
    let sides = Sides {
        upstream,
        base,
        ours,
        theirs,
    };
    if !merged.conflicts.is_empty() {
        let merged = crate::secrets::veil::conflicts(ctx, texts, &rebase.shared, merged);
        return Err(abort_with(ctx, conflict_text(ctx, &sides, &merged)));
    }
    let combined = beside_base(ctx, &merged.text);
    let missing = combined.as_ref().map(|c| sides.missing_profiles(c));
    let missing = missing.unwrap_or_default();
    if let Err(e) = combined.and_then(|c| loads(&c, &ctx.machine)) {
        return Err(abort_with(
            ctx,
            format!(
                "the combined {CONFIG_FILE} would not load ({e:#}); nothing was changed{missing}"
            ),
        ));
    }
    Ok(merged)
}

enum Replay {
    Whole,
    Each,
}

#[derive(Clone, Copy, PartialEq)]
enum Taken {
    Skip,
    Again,
}

const KEEP_MESSAGE: &str = "commit.cleanup=scissors";

struct Rebase<'a> {
    ctx: &'a Ctx<'a>,
    upstream: &'a str,
    onto: &'a str,
    prefer: Prefer,
    dropped: Option<&'a str>,
    shared: Shared,
    d: Driver,
}

impl Rebase<'_> {
    fn run(&self, taken: Taken) -> Result<()> {
        let (ctx, upstream) = (self.ctx, self.upstream);
        let mut args = vec!["-c", KEEP_MESSAGE, "rebase", "-s", "recursive", "--quiet"];
        if taken == Taken::Again {
            args.extend(["--reapply-cherry-picks", "--empty=drop", "-X", "ours"]);
        }
        match self.dropped {
            Some(tip) => args.extend(["--onto", self.onto, tip]),
            None => args.push(upstream),
        }
        let started = git_merging(ctx, &self.d, &args)?;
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
            self.stage_resolved(&pre)
                .and_then(|()| self.next_step())
                .map_err(|e| left_rebasing(ctx, e))?;
        }
        Err(abort_with(
            ctx,
            format!("git rebase onto {upstream} did not finish; nothing was changed"),
        ))
    }

    fn clear_tally(&self) -> Result<()> {
        self.ctx.sys.write(&self.d.tally, b"", None)
    }

    fn replay(&self, base: &str, tip: &str) -> Result<()> {
        self.run(Taken::Skip)?;
        if self.dropped.is_some() || !self.lost_value(base, tip) {
            return Ok(());
        }
        let back = git(self.ctx, &["reset", "--keep", tip])?;
        if !back.ok() {
            bail!("git reset failed: {}", said(&back));
        }
        self.clear_tally()?;
        self.run(Taken::Again)
    }

    fn lost_value(&self, base: &str, tip: &str) -> bool {
        let ctx = self.ctx;
        let known = git(ctx, &["cherry", self.upstream, tip]);
        if !known.is_ok_and(|o| lines(&o).iter().any(|l| l.starts_with("- "))) {
            return false;
        }
        let pre = prefix(ctx);
        let generated = [
            CONFIG_FILE.to_string(),
            BASE_FILE.to_string(),
            docs::catalog_rel(ctx),
        ];
        let changed = |rev: &str| differing(ctx, &["--no-renames", base, rev]);
        let (Ok(own), Ok(now)) = (changed(tip), changed("HEAD")) else {
            return false;
        };
        let settled = |f: &String| generated.iter().any(|g| *f == format!("{pre}{g}"));
        let lost = |f: &String| {
            !now.contains(f) || lost_lines(ctx, [base, "HEAD", tip], f).unwrap_or(false)
        };
        if own.iter().any(|f| !settled(f) && lost(f)) {
            return true;
        }
        let [Some(b), Some(o), Some(t)] = [base, "HEAD", tip].map(|rev| config_at(ctx, rev)) else {
            return false;
        };
        let values = |text: &str| text.parse::<toml::Value>().ok();
        merge3_beside([&b, &o, &t], Prefer::Ours, &self.shared)
            .is_ok_and(|whole| values(&whole.text) != values(&o))
    }

    fn place(&self, base: &str, orig: &str, replay: Replay) -> Result<bool> {
        let why = match replay {
            Replay::Whole => {
                "contain a merge, so they were combined into one commit with the merged result"
            }
            Replay::Each => {
                let first = self.replay(base, orig);
                if first.is_ok() || !self.squashable(base, orig) {
                    return first.map(|()| false);
                }
                if differing(self.ctx, &[base, orig])?.is_empty() {
                    return self.leave_out(orig);
                }
                "conflicted when replayed one at a time but not as a whole, so they were combined into one commit"
            }
        };
        carried::refuse_to_join(self.ctx, [base, orig, self.upstream], false)?;
        self.squashed(base, orig)?;
        ui::note(&format!("this Mac's commits {why}"));
        Ok(false)
    }

    fn squashable(&self, base: &str, orig: &str) -> bool {
        let ctx = self.ctx;
        let many = git(ctx, &["rev-list", "--count", &format!("{base}..{orig}")])
            .ok()
            .map(|o| o.stdout_str().trim().parse::<usize>().unwrap_or(0) > 1)
            .unwrap_or(false);
        if !many || rebasing(ctx) {
            return false;
        }
        let texts = [base, self.upstream, orig].map(|rev| config_at(ctx, rev));
        let [Some(b), Some(o), Some(t)] = texts else {
            return false;
        };
        let loaded = |text: &str| {
            let combined = Config::parse(text).map(|c| c.with_base(self.shared.clone()));
            combined.and_then(|c| loads(&c, &ctx.machine)).is_ok()
        };
        merge3_beside([&b, &o, &t], self.prefer, &self.shared)
            .is_ok_and(|m| m.conflicts.is_empty() && loaded(&m.text))
    }

    fn carry(&self, carried: &Carried, orig: &str) -> Result<()> {
        let ctx = self.ctx;
        let run = |args: &[&str]| -> Result<String> {
            let out = git(ctx, args)?;
            if !out.ok() {
                bail!(
                    "git {} failed: {}; nothing was changed",
                    args[0],
                    said(&out)
                );
            }
            Ok(out.stdout_str().trim().to_string())
        };
        let branch = run(&["symbolic-ref", "--quiet", "HEAD"])?;
        run(&["symbolic-ref", LEFT_BRANCH, &branch])?;
        run(&["update-ref", "-m", MOVED, "--no-deref", "HEAD", orig])?;
        let result = run(&["reset", "--keep", &carried.tip])
            .and_then(|_| self.run(Taken::Skip))
            .and_then(|()| match self.onto == self.upstream {
                true => Ok(()),
                false => self.commit_onto_upstream(),
            })
            .and_then(|()| run(&["rev-parse", "HEAD"]))
            .and_then(|done| run(&["update-ref", "-m", MOVED, &branch, &done, orig]));
        if result.is_err() {
            run(&["reset", "--keep", orig])?;
        }
        run(&["symbolic-ref", "-m", MOVED, "HEAD", &branch])?;
        run(&["symbolic-ref", "--delete", LEFT_BRANCH])?;
        result.map_err(|e| carried.explained(&e))?;
        carried.tell();
        Ok(())
    }

    fn commit_onto_upstream(&self) -> Result<()> {
        let ctx = self.ctx;
        let done = git(ctx, &["rev-parse", "HEAD"])?;
        let done = done.stdout_str().trim().to_string();
        for args in [
            &["reset", "--soft", self.upstream][..],
            &["commit", "--quiet", "--no-verify", "-C", &done],
        ] {
            let made = git(ctx, args)?;
            if !made.ok() {
                let _ = git(ctx, &["reset", "--soft", &done]);
                bail!(
                    "git {} failed: {}; nothing was changed",
                    args[0],
                    said(&made)
                );
            }
        }
        Ok(())
    }

    fn leave_out(&self, orig: &str) -> Result<bool> {
        self.clear_tally()?;
        let moved = git(self.ctx, &["reset", "--keep", self.upstream])?;
        if !moved.ok() {
            let _ = git(self.ctx, &["reset", "--keep", orig]);
            bail!("git reset failed: {}; nothing was changed", said(&moved));
        }
        Ok(true)
    }

    fn stage_resolved(&self, pre: &str) -> Result<()> {
        let (ctx, upstream) = (self.ctx, self.upstream);
        let config = format!("{pre}{CONFIG_FILE}");
        let shared = format!("{pre}{BASE_FILE}");
        let mut conflicted = unmerged(ctx)?;
        if conflicted.is_empty() {
            return Ok(());
        }
        if conflicted.contains(&shared) {
            self.settle_base(&shared)?;
            conflicted.retain(|f| *f != shared);
        }
        let mut stage: Vec<String> = Vec::new();
        if conflicted.contains(&config) {
            let decided = resolve_config(self)?;
            add_tally(ctx.sys, &self.d.tally, &decided)?;
        }
        let now = quietly_reloaded(ctx);
        let catalog = docs::catalog_path(now.as_ref().unwrap_or(ctx))
            .ok()
            .map(|(rel, _)| format!("{pre}{rel}"));
        for f in &conflicted {
            if *f != config && catalog.as_ref() != Some(f) {
                if self.was_catalog(pre, f)? {
                    self.drop_file(f)?;
                    continue;
                }
                return Err(abort_with(
                    ctx,
                    format!(
                        "{f} was edited here and on {upstream}, so heimr left everything unchanged, including the local commits. Combine the two by hand with {}, then run `heimr sync`",
                        rebase_by_hand(ctx)
                    ),
                ));
            }
            stage.push(f.clone());
        }
        match now.and_then(|now| write_catalog(&now)) {
            Ok(Some(rel)) => stage.push(format!("{pre}{rel}")),
            Ok(None) => {}
            Err(e) => {
                return Err(abort_with(
                    ctx,
                    format!("the catalog could not be regenerated ({e:#}); nothing was changed"),
                ))
            }
        }
        let specs: Vec<String> = stage.iter().map(|p| format!(":(top,literal){p}")).collect();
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

    fn settle_base(&self, file: &str) -> Result<()> {
        let ctx = self.ctx;
        let has = |stage: u8| -> Result<bool> {
            Ok(git(ctx, &["cat-file", "-e", &format!(":{stage}:{file}")])?.ok())
        };
        let (stage, side) = match self.prefer {
            Prefer::Neither => {
                let why = both_bases(self.upstream, (has(2)?, has(3)?));
                return Err(abort_with(ctx, why));
            }
            Prefer::Ours => (2, "--ours"),
            Prefer::Theirs => (3, "--theirs"),
        };
        add_tally(ctx.sys, &self.d.tally, &[BASE_FILE.to_string()])?;
        if !has(stage)? {
            return self.drop_file(file);
        }
        let spec = format!(":(top,literal){file}");
        for args in [
            ["checkout", side, "--", &spec].as_slice(),
            &["add", "--", &spec],
        ] {
            let done = git(ctx, args)?;
            if !done.ok() {
                bail!("git {} failed: {}", args[0], said(&done));
            }
        }
        Ok(())
    }

    fn was_catalog(&self, pre: &str, file: &str) -> Result<bool> {
        let ctx = self.ctx;
        let has = |n: u8| -> Result<bool> {
            Ok(git(ctx, &["cat-file", "-e", &format!(":{n}:{file}")])?.ok())
        };
        let kept_by = match (has(2)?, has(3)?) {
            (true, false) => self.upstream,
            (false, true) => "REBASE_HEAD",
            _ => return Ok(false),
        };
        Ok(catalog_at(ctx, kept_by).is_some_and(|rel| format!("{pre}{rel}") == file))
    }

    fn drop_file(&self, file: &str) -> Result<()> {
        let spec = format!(":(top,literal){file}");
        let removed = git(self.ctx, &["rm", "--quiet", "--force", "--", &spec])?;
        if !removed.ok() {
            bail!("git rm failed: {}", said(&removed));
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
            git_merging(ctx, &self.d, &["-c", KEEP_MESSAGE, "rebase", "--skip"])?
        } else {
            git_merging(ctx, &self.d, &["-c", KEEP_MESSAGE, "rebase", "--continue"])?
        };
        if rebasing(ctx) {
            self.unsigned(&step)?;
        }
        if !step.ok() && rebasing(ctx) && unmerged(ctx)?.is_empty() {
            return Err(abort_with(
                ctx,
                format!(
                    "git rebase onto {} stopped: {}; nothing was changed",
                    self.upstream,
                    said(&step)
                ),
            ));
        }
        Ok(())
    }

    fn squashed(&self, base: &str, orig: &str) -> Result<()> {
        let ctx = self.ctx;
        let messages = git(
            ctx,
            &[
                "log",
                "--no-show-signature",
                "--format=%s",
                "--reverse",
                &format!("{base}..{orig}"),
            ],
        )?;
        let message = format!("heimr: combined {}", lines(&messages).join("; "));
        let reset = git(ctx, &["reset", "--soft", base])?;
        if !reset.ok() {
            bail!("git reset failed: {}; nothing was changed", said(&reset));
        }
        let made = git(
            ctx,
            &[
                "commit",
                "--quiet",
                "--no-verify",
                "--allow-empty",
                "-m",
                &message,
            ],
        );
        if !made.as_ref().is_ok_and(Output::ok) {
            let _ = git(ctx, &["reset", "--soft", orig]);
            bail!(
                "git could not combine this Mac's commits into one: {}; nothing was changed",
                said(&made?)
            );
        }
        let result = self
            .clear_tally()
            .and_then(|()| git(ctx, &["rev-parse", "HEAD"]))
            .and_then(|tip| self.replay(base, tip.stdout_str().trim()));
        if result.is_err() {
            let _ = git(ctx, &["reset", "--keep", orig]);
        }
        result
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

fn lost_lines(ctx: &Ctx, revs: [&str; 3], file: &str) -> Result<bool> {
    let mut sides = Vec::new();
    for rev in revs {
        let blob = git(ctx, &["cat-file", "blob", &format!("{rev}:{file}")])?;
        if !blob.ok() {
            return Ok(false);
        }
        sides.push(blob.stdout);
    }
    let mut files = Vec::new();
    for side in &sides {
        files.push(ctx.sys.temp_file("side", side, 0o600)?);
    }
    let [base, now, tip] = [0, 1, 2].map(|n| files[n].to_string_lossy());
    let args = ["merge-file", "-p", "--quiet", "--ours", &now, &base, &tip];
    let merged = git(ctx, &args);
    for file in &files {
        let _ = ctx.sys.remove(file);
    }
    Ok(merged.is_ok_and(|m| m.ok() && m.stdout != sides[1]))
}

fn config_bytes(ctx: &Ctx, rev: &str) -> Option<Vec<u8>> {
    git(ctx, &["show", &format!("{rev}:./{CONFIG_FILE}")])
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout)
}

fn config_at(ctx: &Ctx, rev: &str) -> Option<String> {
    config_text(config_bytes(ctx, rev)?).ok()
}

fn open_below(ctx: &Ctx, places: &[String], (own, others): (&[String], &[String])) -> Vec<String> {
    let top = prefix(ctx);
    let mut files = uncommitted(ctx);
    let is_below = |file: &String, place: &String| below(file, &format!("{top}{place}"));
    files.retain(|file| places.iter().any(|place| is_below(file, place)));
    let mut hidden = Vec::new();
    if !own.is_empty() {
        hidden.extend(listed_in(ctx, "--others", own).unwrap_or_default());
        hidden.retain(|file| !is_unfinished(file));
    }
    if !others.is_empty() {
        hidden.extend(ignored_by_managed(ctx, others).unwrap_or_default());
    }
    for file in hidden.iter().map(|file| format!("{top}{file}")) {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    files
}

pub(crate) fn uncommitted_below(ctx: &Ctx, places: &[String]) -> Vec<String> {
    open_below(ctx, places, (places, &[]))
}

pub(crate) fn new_below(ctx: &Ctx, places: &[String]) -> Vec<String> {
    let top = prefix(ctx);
    let mut files = a_commit_would_ask_about(ctx, places);
    files.retain_mut(|file| {
        *file = file.strip_prefix(&top).unwrap_or(file).to_string();
        let at = ctx.repo.join(&*file);
        let is_in = |rev: &str| {
            let found = git(ctx, &["cat-file", "-e", &format!("{rev}:./{file}")]);
            found.is_ok_and(|out| out.ok())
        };
        let is_there = ctx.sys.exists(&at) || ctx.sys.is_symlink(&at);
        is_there && !is_in("HEAD") && !is_in("MERGE_HEAD")
    });
    files
}

fn a_commit_would_ask_about(ctx: &Ctx, places: &[String]) -> Vec<String> {
    let (managed, _) = managed_folders(ctx);
    let is_own = |place: &String| managed.contains(place);
    let (own, others): (Vec<String>, Vec<String>) = places.iter().cloned().partition(is_own);
    open_below(ctx, places, (&own, &others))
}

pub(crate) fn waits_for_commit(ctx: &Ctx, upstream: &str) -> Option<String> {
    carried::waits_for_commit(ctx, upstream)
}

pub(crate) fn table_at(ctx: &Ctx, rev: &str) -> Option<toml::Table> {
    config_at(ctx, rev)?.parse().ok()
}

fn coming_config(ctx: &Ctx, upstream: &str) -> Option<Config> {
    config_in(ctx, upstream, &config_at(ctx, upstream)?).ok()
}

fn catalog_at(ctx: &Ctx, rev: &str) -> Option<String> {
    let rel = docs::catalog_in(&coming_config(ctx, rev)?);
    docs::catalog_rule(&rel).is_none().then_some(rel)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum OnlyCatalog {
    All,
    Some,
}

fn only_catalog(ctx: &Ctx, upstream: &str, orig: &str) -> Result<Option<OnlyCatalog>> {
    let pre = prefix(ctx);
    let own = lines(&git(ctx, &["cherry", upstream, orig])?);
    let mut found = 0;
    for commit in own.iter().filter_map(|l| l.strip_prefix("+ ")) {
        let args = [
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "--no-relative",
            "-r",
            "-z",
            commit,
        ];
        let files = names(&git(ctx, &args)?);
        let catalog = catalog_at(ctx, commit).map(|rel| format!("{pre}{rel}"));
        if !files.is_empty() && files.iter().all(|f| catalog.as_ref() == Some(f)) {
            found += 1;
        }
    }
    Ok(match found {
        0 => None,
        n if n == own.len() => Some(OnlyCatalog::All),
        _ => Some(OnlyCatalog::Some),
    })
}

fn combined_base(ctx: &Ctx, [base, upstream, orig]: [&str; 3], prefer: Prefer) -> Shared {
    let changed = |rev: &str| touched(ctx, base, rev, BASE_FILE);
    let from = match (changed(upstream), changed(orig)) {
        (true, true) if prefer == Prefer::Theirs => orig,
        (true, _) => upstream,
        (false, _) => orig,
    };
    base::at(&|args| git(ctx, args), from).ok().flatten()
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

fn has_merges(ctx: &Ctx, base: &str, upstream: &str) -> Result<bool> {
    let found = git(
        ctx,
        &[
            "rev-list",
            "--merges",
            "--max-count=1",
            "HEAD",
            &format!("^{base}"),
            &format!("^{upstream}"),
        ],
    )?;
    if !found.ok() {
        bail!("cannot list this Mac's commits: {}", said(&found));
    }
    Ok(!lines(&found).is_empty())
}

struct Placed {
    merged_config: bool,
    tally: Tally,
    cancelled: bool,
}

fn keep_usable(ctx: &Ctx, upstream: &str, orig: &str) -> Result<()> {
    let bytes = read_config(ctx.sys, &ctx.repo).inspect_err(|_| {
        let _ = git(ctx, &["reset", "--keep", orig]);
    })?;
    if bytes.is_none() && config_bytes(ctx, upstream).is_some() {
        let _ = git(ctx, &["reset", "--keep", orig]);
        bail!(
            "the commits of this Mac remove {CONFIG_FILE}, so heimr left everything unchanged; `git -C {} checkout {upstream} -- {CONFIG_FILE}` restores it, and `heimr commit` records that",
            crate::output::shell_quote(&ctx.repo.to_string_lossy())
        );
    }
    let loaded = config_text(bytes.unwrap_or_default())
        .and_then(|t| beside_base(ctx, &t))
        .and_then(|c| loads(&c, &ctx.machine));
    if let Err(e) = loaded {
        let _ = git(ctx, &["reset", "--keep", orig]);
        let good =
            |rev: &str| coming_config(ctx, rev).is_some_and(|c| loads(&c, &ctx.machine).is_ok());
        bail!(
            "combining with {upstream} gave a {CONFIG_FILE} that does not load ({e:#}), so heimr left everything unchanged, including the local commits. {}",
            if !good(upstream) {
                format!("The file on {upstream} does not load by itself; it has to be fixed on the Mac that pushed it")
            } else if !good(orig) {
                "The file here does not load by itself; correct it on this Mac, run `heimr commit`, then `heimr sync`".to_string()
            } else {
                settle_hint(ctx)
            }
        );
    }
    Ok(())
}

fn rebase_onto(ctx: &Ctx, upstream: &str, prefer: Prefer, dropped: Option<&str>) -> Result<Placed> {
    needs_identity(ctx)?;
    let orig = git(ctx, &["rev-parse", "HEAD"])?
        .stdout_str()
        .trim()
        .to_string();
    let base = match dropped {
        Some(tip) => tip.to_string(),
        None => git(ctx, &["merge-base", "HEAD", upstream])?
            .stdout_str()
            .trim()
            .to_string(),
    };
    let carried = carried::needed(ctx, [&base, &orig, upstream], prefer)?;
    let merges = !base.is_empty() && has_merges(ctx, &base, upstream)?;
    if carried.is_some() {
        carried::refuse_to_join(ctx, [&base, &orig, upstream], true)?;
    }
    let both =
        touched(ctx, &base, &orig, CONFIG_FILE) && touched(ctx, &base, upstream, CONFIG_FILE);
    let shared = combined_base(ctx, [&base, upstream, &orig], prefer);
    let rebase = Rebase {
        ctx,
        upstream,
        onto: carried.as_ref().map_or(upstream, |c| &c.onto),
        prefer,
        dropped: carried.as_ref().map(|c| c.base.as_str()).or(dropped),
        d: driver(ctx, prefer, &shared)?,
        shared,
    };
    rebase.clear_tally()?;
    let replay = if merges { Replay::Whole } else { Replay::Each };
    let result = attributes::with_own_merge(ctx, || match &carried {
        Some(carried) => rebase.carry(carried, &orig).map(|()| false),
        None => rebase.place(&base, &orig, replay),
    });
    let _ = ctx.sys.remove(&rebase.d.attributes);
    let mut tally = read_tally(ctx.sys, &rebase.d.tally);
    let _ = ctx.sys.remove(&rebase.d.tally);
    let _ = ctx.sys.remove(&base_beside(&rebase.d.tally));
    let cancelled = result?;
    keep_usable(ctx, upstream, &orig)?;
    tally.leave_out_what_stands(ctx);
    if carried.is_none() {
        tally.leave_out_what_was_gone(ctx, [&orig, upstream]);
    }
    Ok(Placed {
        merged_config: both,
        tally,
        cancelled,
    })
}

fn fetch(ctx: &Ctx) -> Result<Option<Output>> {
    let source = crate::remote::upstream_source(ctx);
    let (fetched, ssh) = fetch_from(ctx, source.as_ref())?;
    if let Some((s, gone)) = source
        .as_ref()
        .and_then(|s| Some((s, s.gone(ctx, &fetched)?)))
    {
        let repo = crate::output::shell_quote(&ctx.repo.to_string_lossy());
        let (remote, spec) = (&s.remote, s.push_spec());
        let with = ssh
            .map(|s| crate::agent::before_git(&s))
            .unwrap_or_default();
        bail!(ui::EitherWay(format!(
            "{gone} ({}), so no new commits arrive from there; if it was renamed, `{with}git -C {repo} fetch {remote}` and then `git -C {repo} branch -u {remote}/<new name>` make this Mac follow it again; if it should still be there, `{with}git -C {repo} push {remote} {spec}` creates it again",
            said(&fetched)
        )));
    }
    let unpushed = source.is_some_and(|s| s.waits_for_first_push(ctx, &fetched));
    Ok((!unpushed).then_some(fetched))
}

fn fetch_from(
    ctx: &Ctx,
    source: Option<&crate::remote::Source>,
) -> Result<(Output, Option<String>)> {
    let args = crate::remote::fetch_args(source);
    let own = leftovers::fetching(ctx.sys, &ctx.repo, || git(ctx, &args))?;
    let own = crate::remote::settle(ctx, source, own)?;
    let answered = |o: &Output| o.ok() || crate::remote::Source::unknown_there(o);
    if answered(&own) || no_connection(&own.stderr) {
        return Ok((own, None));
    }
    let Some(key) = crate::agent::load_policy(ctx)?.git_key else {
        return Ok((own, None));
    };
    let ssh = crate::agent::ssh_command(&ctx.expand_home(&key));
    let env = [("GIT_SSH_COMMAND", ssh.as_str())];
    let with_key = leftovers::fetching(ctx.sys, &ctx.repo, || {
        crate::remote::git_env(ctx, &args, &env)
    })?;
    let with_key = crate::remote::settle(ctx, source, with_key)?;
    Ok(if answered(&with_key) {
        (with_key, Some(ssh))
    } else {
        (own, None)
    })
}

pub(crate) fn no_connection(stderr: &str) -> bool {
    if stderr.contains("Permission denied") {
        return false;
    }
    let reasons = [
        "Operation timed out",
        "Connection timed out",
        "Could not resolve host",
        "No route to host",
        "Network is unreachable",
        "Host is down",
        "Connection refused",
    ];
    stderr
        .lines()
        .filter(|line| !line.contains("Control socket connect"))
        .any(|line| reasons.iter().any(|why| line.contains(why)))
}

const MOVED: &str = "heimr: moved to the new name";
const LEFT_BRANCH: &str = "refs/heimr/moving";

fn refuse_what_was_left(ctx: &Ctx) -> Result<()> {
    let left = git(ctx, &["symbolic-ref", "--quiet", LEFT_BRANCH])?;
    let left = left.stdout_str().trim().to_string();
    let Some(branch) = left.strip_prefix("refs/heads/") else {
        return Ok(());
    };
    let quoted = crate::output::shell_quote;
    let repo = quoted(&ctx.repo.to_string_lossy());
    let open = rebasing(ctx);
    let changed = changed_since_the_move(ctx, open)?;
    let force = match open || differing(ctx, &["HEAD"])?.is_empty() {
        true => "",
        false => "--discard-changes ",
    };
    let switch = format!("`git -C {repo} switch {force}{}`", quoted(branch));
    let back = match open {
        true => format!("`git -C {repo} rebase --abort` and then {switch} return to {branch}"),
        false => format!("{switch} returns to {branch}"),
    };
    let way = match changed.is_empty() {
        true => format!("{back}, and then `heimr sync` starts again"),
        false => format!(
            "{} {} changed since, and `git -C {repo} stash push` keeps that first; then {back}, `heimr sync` starts again, and `git -C {repo} stash pop` restores the change",
            crate::agent::listing(&changed),
            if changed.len() == 1 { "was" } else { "were" }
        ),
    };
    bail!("heimr was stopped while it moved commits to the new name after a rename, and {branch} still has them as they were; {way}")
}

fn changed_since_the_move(ctx: &Ctx, open: bool) -> Result<Vec<String>> {
    if open {
        return differing(ctx, &[]);
    }
    let since_head = differing(ctx, &["HEAD"])?;
    let known = git(ctx, &["rev-parse", "--verify", "--quiet", "ORIG_HEAD"])?.ok();
    if !known {
        return Ok(since_head);
    }
    let since_reset = differing(ctx, &["ORIG_HEAD"])?;
    Ok(match since_reset.len() < since_head.len() {
        true => since_reset,
        false => since_head,
    })
}

fn is_detached(ctx: &Ctx) -> Result<bool> {
    let detached = !git(ctx, &["symbolic-ref", "-q", "HEAD"])?.ok();
    if detached {
        refuse_what_was_left(ctx)?;
    }
    Ok(detached)
}

fn refuse_rebase(ctx: &Ctx) -> Result<()> {
    if rebasing(ctx) {
        refuse_what_was_left(ctx)?;
        bail!(
            "a git rebase is already in progress in {}; finish it with `{}` or drop it with `git -C {repo} rebase --abort` first",
            ctx.repo.display(),
            finish_rebase(&ctx.repo),
            repo = crate::output::shell_quote(&ctx.repo.to_string_lossy())
        );
    }
    refuse_half_moved(ctx)
}

pub(crate) fn refuse_half_moved(ctx: &Ctx) -> Result<()> {
    if !is_detached(ctx)? {
        git(ctx, &["symbolic-ref", "--delete", "--quiet", LEFT_BRANCH])?;
    }
    Ok(())
}

#[derive(Debug)]
struct Dropped {
    tip: String,
    count: usize,
}

fn dropped_upstream(ctx: &Ctx, upstream: &str) -> Result<Option<Dropped>> {
    let fork = git(ctx, &["merge-base", "--fork-point", upstream, "HEAD"])?;
    let tip = fork.stdout_str().trim().to_string();
    if !fork.ok() || tip.is_empty() {
        return Ok(None);
    }
    let kept = git(ctx, &["merge-base", "--is-ancestor", &tip, upstream])?;
    if kept.code != 1 {
        return Ok(None);
    }
    let count = git(ctx, &["rev-list", "--count", &format!("{upstream}..{tip}")])?
        .stdout_str()
        .trim()
        .parse()
        .unwrap_or(0);
    Ok((count > 0).then_some(Dropped { tip, count }))
}

pub fn newer(ctx: &Ctx, than: &str, commit: &str) -> bool {
    let repo = ctx.repo.to_string_lossy();
    let at = |c: &str| -> Option<u64> {
        let shown = ctx
            .sys
            .run(
                "git",
                &[
                    "-C",
                    &repo,
                    "show",
                    "-s",
                    "--no-show-signature",
                    "--format=%ct",
                    c,
                ],
            )
            .ok()?;
        shown
            .stdout_str()
            .trim()
            .parse()
            .ok()
            .filter(|_| shown.ok())
    };
    matches!((at(than), at(commit)), (Some(old), Some(new)) if new > old)
}

fn refuse_going_back(ctx: &Ctx, upstream: &str, behind: usize, dropped: &Dropped) -> Result<()> {
    if !crate::agent::signatures_required(ctx).unwrap_or(true)
        || (behind > 0 && newer(ctx, &dropped.tip, upstream))
    {
        return Ok(());
    }
    bail!(
        "{upstream} moved back: commit {} is no longer on it, and the commit now on top is not newer. This Mac requires signed commits, so heimr does not follow it back to an older configuration; the next signed commit on {upstream} settles it",
        &dropped.tip[..dropped.tip.len().min(10)]
    );
}

fn remembered(ctx: &Ctx) -> Result<State> {
    let mut state = State::load(ctx.sys, &ctx.state_path)?;
    state.read_as(ctx.reader(true));
    Ok(state)
}

pub fn integrate(ctx: &Ctx, prefer: Prefer) -> Result<Integration> {
    integrate_into(ctx, &mut remembered(ctx)?, prefer)
}

fn settle_committed(ctx: &Ctx, renames: &[Renamed]) {
    crate::machines::settle(ctx, renames);
    let settled = remembered(ctx).and_then(|mut state| commands::settle_committed(ctx, &mut state));
    if let Err(e) = settled {
        ui::warn(&format!("what is in sync could not be remembered: {e:#}"));
    }
}

fn integrate_into(ctx: &Ctx, state: &mut State, prefer: Prefer) -> Result<Integration> {
    let mut out = Integration::default();
    refuse_rebase(ctx)?;
    let Some(fetched) = fetch(ctx)? else {
        return Ok(Integration::unpushed());
    };
    if !fetched.ok() {
        out.offline = Some(said(&fetched));
        return Ok(out);
    }
    let Some(upstream) = upstream_name(&|args| git(ctx, args))? else {
        out.detached = is_detached(ctx)?;
        return Ok(out);
    };
    out.upstream = Some(upstream.clone());
    let (ahead, behind) = counts(ctx, &upstream)?;
    out.ahead = ahead;
    let dropped = if ahead > 0 {
        dropped_upstream(ctx, &upstream)?
    } else {
        None
    };
    if behind == 0 && dropped.is_none() {
        if !crate::agent::still_has_lost(ctx, &upstream)? {
            took(ctx, &upstream)?;
        }
        return Ok(out);
    }
    refuse_removed_config(ctx, &upstream)?;
    if let Some(d) = &dropped {
        refuse_going_back(ctx, &upstream, behind, d)?;
    }
    if let Some(what) = crate::agent::unsigned_incoming(ctx, &upstream)? {
        bail!(
            "{what} on {upstream} is not signed by an allowed key, and this Mac requires signed commits; heimr takes nothing from {upstream}"
        );
    }
    refuse_open_step(ctx, &upstream)?;
    refuse_uncommitted(ctx, &upstream, ahead, behind)?;
    let coming = (ahead == 0)
        .then(|| coming_config(ctx, &upstream))
        .flatten();
    commands::settle(ctx, state, coming.as_ref())?;
    out.pulled = behind;
    if ahead == 0 {
        fast_forward(ctx, &upstream, behind)?;
        took(ctx, &upstream)?;
        return Ok(out);
    }
    put_on_top(ctx, &upstream, prefer, dropped, &mut out)?;
    took(ctx, &upstream)?;
    Ok(out)
}

pub(crate) fn upstream_name(git: &dyn Fn(&[&str]) -> Result<Output>) -> Result<Option<String>> {
    let short = git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])?;
    if !short.ok() {
        return Ok(None);
    }
    let named = |o: &Output| Some(o.stdout_str().trim().to_string()).filter(|u| !u.is_empty());
    if let Some(name) = named(&short) {
        return Ok(Some(name));
    }
    let branch = git(&["symbolic-ref", "-q", "HEAD"])?.stdout_str();
    let whole = ["for-each-ref", "--format=%(upstream)", branch.trim()];
    Ok(named(&git(&whole)?))
}

fn took(ctx: &Ctx, upstream: &str) -> Result<()> {
    let tip = git(
        ctx,
        &["rev-parse", "--verify", &format!("{upstream}^{{commit}}")],
    )?;
    let commit = tip.stdout_str().trim().to_string();
    if tip.ok() && !commit.is_empty() {
        crate::agent::accept_upstream(ctx, &commit)?;
    }
    left::settle_without_files(ctx);
    Ok(())
}

fn put_on_top(
    ctx: &Ctx,
    upstream: &str,
    prefer: Prefer,
    dropped: Option<Dropped>,
    out: &mut Integration,
) -> Result<()> {
    let tip = dropped.as_ref().map(|d| d.tip.as_str());
    if let Some(d) = &dropped {
        let (own, _) = counts(ctx, &d.tip)?;
        out.followed = own == 0;
    }
    let orig = git(ctx, &["rev-parse", "HEAD"])?;
    let placed = rebase_onto(ctx, upstream, prefer, tip)?;
    out.merged_config = placed.merged_config;
    out.decided = placed.tally.decided.len();
    out.taken_out = placed.tally.taken_out.into_iter().collect();
    out.cancelled = placed.cancelled;
    out.side = match prefer {
        Prefer::Ours => Some("remote"),
        Prefer::Theirs => Some("local"),
        Prefer::Neither => None,
    };
    out.rebased = true;
    out.dropped = dropped;
    let (ahead, _) = counts(ctx, upstream)?;
    out.ahead = ahead;
    if ahead > 0 {
        if let Some(left) = refresh_catalog_commit(ctx, upstream)? {
            out.ahead = left;
        }
    }
    if out.ahead == 0 {
        out.only_catalog = only_catalog(ctx, upstream, orig.stdout_str().trim())?;
    }
    Ok(())
}

fn refuse_removed_config(ctx: &Ctx, upstream: &str) -> Result<()> {
    if let Err(e) = plain_config((ctx.sys, &ctx.repo), &|args| git(ctx, args), upstream) {
        bail!(
            "{CONFIG_FILE} on {upstream} does not load ({e:#}), so heimr took nothing from there and this Mac remains unchanged; it has to be fixed on the Mac that pushed it"
        );
    }
    let there = |rev: &str| -> Result<bool> {
        Ok(git(ctx, &["cat-file", "-e", &format!("{rev}:./{CONFIG_FILE}")])?.ok())
    };
    let base = git(ctx, &["merge-base", "HEAD", upstream])?;
    let base = base.stdout_str().trim().to_string();
    if base.is_empty() || !there(&base)? || there(upstream)? {
        return Ok(());
    }
    bail!(missing_there(upstream))
}

fn fast_forward(ctx: &Ctx, upstream: &str, behind: usize) -> Result<()> {
    let shown = git(ctx, &["show", &format!("{upstream}:./{CONFIG_FILE}")])?;
    if let Some(e) = shown.ok().then_some(shown.stdout).and_then(|b| {
        config_text(b)
            .and_then(|t| config_in(ctx, upstream, &t))
            .and_then(|c| loads(&c, &ctx.machine))
            .err()
    }) {
        bail!(
            "{CONFIG_FILE} on {upstream} does not load ({e:#}), so heimr took nothing from there and this Mac remains unchanged; it has to be fixed on the Mac that pushed it"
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
        let new = crate::output::n(behind, "new commit", "new commits");
        let named = m.stderr.lines().filter_map(|line| line.strip_prefix('\t'));
        let named: Vec<String> = named.map(String::from).collect();
        if !named.is_empty() {
            ui::detail(&said(&m));
            bail!(
                "cannot take {new} from {upstream}, because uncommitted changes here are in {}; {}",
                named.join(", "),
                way_out(ctx, &named)
            );
        }
        bail!(
            "cannot take {new} from {upstream}: {}; {}, then try again",
            said(&m),
            if usable_here(ctx) {
                "commit the changes with `heimr commit` or discard them"
            } else {
                "commit or stash them with git"
            }
        );
    }
    Ok(())
}

fn refuse_open_step(ctx: &Ctx, upstream: &str) -> Result<()> {
    let steps = [
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ];
    let open = |(name, _): &(&str, &str)| left_open(ctx.sys, &ctx.repo, name);
    let Some((_, step)) = steps.into_iter().find(open) else {
        return Ok(());
    };
    let git = format!(
        "git -C {}",
        crate::output::shell_quote(&ctx.repo.to_string_lossy())
    );
    bail!(
        "heimr took nothing from {upstream}, because a {step} is not finished in the repository; finish it with `{git} commit` or abort it with `{git} {step} --abort`, then try again"
    )
}

fn way_out(ctx: &Ctx, names: &[String]) -> String {
    let own = uncommitted(ctx);
    let (ours, others): (Vec<&String>, Vec<&String>) = names.iter().partition(|n| own.contains(n));
    match (ours.is_empty(), others.is_empty()) {
        _ if !usable_here(ctx) => "commit or stash them with git, then try again".to_string(),
        (_, true) => "commit them with `heimr commit`, then try again".to_string(),
        (true, _) => "`heimr commit` does not take files heimr does not manage, so commit or stash them with git, then try again".to_string(),
        _ => format!(
            "`heimr commit` takes only heimr's own files, so commit or stash {} with git as well, then try again",
            others.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
        ),
    }
}

fn refuse_uncommitted(ctx: &Ctx, upstream: &str, ahead: usize, behind: usize) -> Result<()> {
    let names = match ahead {
        0 => Vec::new(),
        _ => differing(ctx, &["--ignore-submodules=dirty", "HEAD"])?,
    };
    let names = beside_behind(ctx, names);
    if names.is_empty() {
        return match waits_for_commit(ctx, upstream) {
            Some(why) => bail!("heimr took nothing from {upstream}: {why}; commit them with `heimr commit`, then try again, and heimr moves them to the new name"),
            None => Ok(()),
        };
    }
    let way = way_out(ctx, &names);
    bail!(
        "{} here and {} on {upstream}, and uncommitted changes in {}; {way}",
        crate::output::n(ahead, "local commit", "local commits"),
        crate::output::n(behind, "new commit", "new commits"),
        names.join(", ")
    )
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
    let _ = git(ctx, &["add", "--", &literal(&rel)])?;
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
    let text = describe_taken(i)?;
    let (Some(d), Some(up)) = (&i.dropped, &i.upstream) else {
        return Some(text);
    };
    let short: String = d.tip.chars().take(10).collect();
    let gone = if d.count == 1 {
        format!("commit {short} was removed from {up} and has been removed here too")
    } else {
        format!(
            "{} commits up to {short} were removed from {up} and have been removed here too",
            d.count
        )
    };
    Some(format!("{}; {gone}.", text.trim_end_matches('.')))
}

fn describe_taken(i: &Integration) -> Option<String> {
    let up = i.upstream.as_deref()?;
    Some(match (i.pulled, i.rebased) {
        (0, _) => format!("Up to date with {up}."),
        (n, rebased) if !rebased || i.followed => format!(
            "Took {} from {up}.",
            crate::output::n(n, "new commit", "new commits")
        ),
        (n, _) if i.ahead == 0 && i.decided > 0 && i.side == Some("remote") => format!(
            "Took {} from {up}; --prefer remote kept {up}'s value for {}, so none of this Mac's commits are left.",
            crate::output::n(n, "new commit", "new commits"),
            crate::output::n(i.decided, "entry", "entries")
        ),
        (n, _) if i.cancelled => format!(
            "Took {} from {up}; this Mac's commits cancelled each other out, so none of them are left.",
            crate::output::n(n, "new commit", "new commits")
        ),
        (n, _) if i.ahead == 0 => format!(
            "Took {} from {up}; this Mac's commits {}.",
            crate::output::n(n, "new commit", "new commits"),
            match i.only_catalog {
                None => "were already in them",
                Some(OnlyCatalog::All) => "only changed the generated catalog, so none of them are left",
                Some(OnlyCatalog::Some) => "were already in them or only changed the generated catalog, so none of them are left",
            }
        ),
        (n, _) => format!(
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

pub const LOOKS_FOR: &str = "heimr looks for";
pub const DETACHED: &str = "HEAD is detached; check out a branch to sync it";
pub const LOCAL_STATE: &str = "showing the local state";

fn tell_taken(i: &Integration) {
    if let Some(text) = describe(i) {
        ui::mark(Mark::Ok, &text);
    }
    if let (Some(side), false) = (i.side, i.taken_out.is_empty()) {
        let gone = i.taken_out.join(", ");
        ui::note(&format!(
            "--prefer {side} removed {gone} from {CONFIG_FILE}"
        ));
    }
}

fn can_commit(ctx: &Ctx, state: &State) -> bool {
    usable_here(ctx) && quietly_reloaded(ctx).is_ok_and(|fresh| held(&fresh, state).is_none())
}

fn tell(ctx: &Ctx, state: &State, i: &Integration) {
    if i.detached {
        ui::warn(DETACHED);
    } else if i.unpushed {
        ui::note("the branch is not on the Git host yet, nothing pulled");
    } else if i.upstream.is_none() {
        ui::note("the branch has no upstream, nothing pulled");
    } else {
        tell_taken(i);
    }
    if i.ahead == 0 {
        return;
    }
    ui::note(&format!(
        "{} not pushed yet",
        crate::output::n(i.ahead, "local commit", "local commits"),
    ));
    if can_commit(ctx, state) {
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

fn take_commits(ctx: &Ctx, state: &mut State, prefer: Prefer, status: bool) -> bool {
    if !is_git(ctx.sys, &ctx.repo) {
        ui::note(&format!(
            "{} is not a Git working copy, nothing pulled",
            ctx.repo.display()
        ));
        return false;
    }
    let i = match integrate_into(ctx, state, prefer) {
        Ok(i) => i,
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            if status {
                ui::warn(LOCAL_STATE);
            }
            return true;
        }
    };
    crate::taps::follow_checked_copy(ctx);
    if let Some(e) = &i.offline {
        let then = if status {
            format!("; {LOCAL_STATE}")
        } else {
            String::new()
        };
        ui::warn(&format!("git fetch failed ({e}){then}"));
        return true;
    }
    tell(ctx, state, &i);
    i.detached
}

fn after_the_pull<'a>(ctx: &Ctx<'a>) -> Result<Ctx<'a>> {
    Ctx::load_with(
        ctx.sys,
        Some(ctx.repo.clone()),
        ctx.machine_explicit.then(|| ctx.machine.clone()),
        Some(ctx.state_path.clone()),
        false,
    )
}

fn holds_back(fresh: &Ctx, state: &State) -> bool {
    let held = held(fresh, state).filter(|held| held.has_section());
    let held = held.map(|held| held.failure());
    held.iter().for_each(ui::failure);
    held.is_some()
}

pub fn sync_commits(ctx: &Ctx, state: &mut State, prefer: Prefer) -> Result<i32> {
    let failed = take_commits(ctx, state, prefer, false);
    let fresh = after_the_pull(ctx)?;
    let held = holds_back(&fresh, state);
    note_older_submodules(&fresh);
    Ok(i32::from(failed || held))
}

pub fn sync(ctx: &Ctx, state: &mut State, prefer: Prefer) -> Result<i32> {
    let failed = take_commits(ctx, state, prefer, true);
    ui::blank();
    let fresh = after_the_pull(ctx)?;
    if holds_back(&fresh, state) {
        return Ok(1);
    }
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
    let source = crate::remote::upstream_source(ctx);
    let remote = crate::remote::remote_name(ctx);
    if !git(ctx, &["remote", "get-url", &remote])?.ok() {
        let there = crate::remote::remotes(ctx);
        if there.len() > 1 {
            bail!(
                "the repository has the remotes {} and none of them is called origin; `git -C {repo} push --set-upstream <remote> HEAD` selects the one heimr follows from then on",
                there.join(", ")
            );
        }
        bail!("the repository has no remote to push to; `git -C {repo} remote add origin <url>` names the Git host");
    }
    let spec = source.map_or_else(|| "HEAD".to_string(), |s| s.push_spec());
    let o = git(ctx, &["push", "--quiet", "--set-upstream", &remote, &spec])?;
    if race(&o.stderr) {
        bail!(
            "{remote} already has commits that are not here, so this branch was not pushed\nif they are from another Mac, clone that repository with `heimr init <url>` in place of this one; for a new setup, use an empty repository"
        );
    }
    if !o.ok() {
        bail!("git push failed: {}", said(&o));
    }
    let there = upstream_name(&|args| git(ctx, args))?.unwrap_or(remote);
    let there = there.strip_prefix("refs/remotes/").unwrap_or(&there);
    ui::done(
        Mark::Ok,
        &format!("Pushed to {there}; heimr sync follows it from now on."),
    );
    Ok(())
}

fn push_upstream(ctx: &Ctx) -> Result<Output> {
    match crate::remote::upstream_source(ctx) {
        Some(s) => git(ctx, &["push", "--quiet", &s.remote, &s.push_spec()]),
        None => git(ctx, &["push", "--quiet"]),
    }
}

pub fn push(ctx: &Ctx, prefer: Prefer) -> Result<()> {
    push_commits(ctx, prefer)?;
    let state = State::load(ctx.sys, &ctx.state_path)?;
    if let Some(held) = held(&reload(ctx)?, &state) {
        ui::warn(&held.note());
    }
    Ok(())
}

fn push_commits(ctx: &Ctx, prefer: Prefer) -> Result<()> {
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
        if i.pulled > 0 || i.dropped.is_some() {
            tell_taken(&i);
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
        let o = push_upstream(ctx)?;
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

pub fn commit_message(sys: &dyn System, repo: &Path, staged: &[String], catalog: &str) -> String {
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
            .map(|o| {
                if o.ok() {
                    o.stdout_str()
                } else {
                    String::new()
                }
            })
            .and_then(|text| text.parse::<toml::Value>().ok());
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
        .filter(|s| *s != CONFIG_FILE && *s != catalog && !below(s, renames::DIR))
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

fn stage_noted(ctx: &Ctx, repo: &str, paths: Vec<String>) -> Result<IndexBefore> {
    let taken = refused::unstage(ctx)?;
    let mut before = staged_files(ctx, repo).unwrap_or_default();
    before.retain(|file| !below(file, renames::DIR));
    let mut index = index_before(ctx, &paths)?;
    let done = stage_all(ctx, paths, &index);
    refused::tell(ctx, taken);
    done.inspect_err(|_| index.forget_if_restored(ctx))?;
    if let Some(note) = &mut index.note {
        note.complete(ctx);
    }
    tell_staged_before(&before);
    Ok(index)
}

pub fn commit(ctx: &Ctx, message: Option<&str>, push: bool, prefer: Prefer) -> Result<i32> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    if !is_git(ctx.sys, &ctx.repo) {
        bail!(
            "{} is not a Git working copy; run `git init` there first",
            ctx.repo.display()
        );
    }
    refuse_without_git(ctx)?;
    refuse_unfinished(ctx)?;
    clear_abandoned(ctx);
    if commands::check(ctx, false)? != 0 {
        bail!("fix the problems above, then commit");
    }
    left::refuse_files_of_an_old_name(ctx)?;
    let renames = renames::open(ctx);
    let catalog = docs::catalog_rel(ctx);
    let usable = usable_catalog(ctx);
    if usable
        && (ctx.config.root.settings.catalog.is_some() || ctx.sys.exists(&ctx.repo.join(&catalog)))
    {
        docs::refresh(ctx)?;
    }
    let mut paths = commit_paths(ctx, usable.then_some(catalog.as_str()));
    let deleted = deleted_since_head(ctx, &repo, &paths);
    paths.extend(deleted);
    refuse_staged_outside(ctx, &repo)?;
    let mut index = stage_noted(ctx, &repo, paths)?;
    let staged = checked_files(ctx, &repo, &mut index)?;
    if staged.is_empty() && !merging(ctx) {
        index.forget(ctx);
        settle_committed(ctx, &renames);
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
        None if staged.is_empty() => "heimr: merge without changes".to_string(),
        None => commit_message(ctx.sys, &ctx.repo, &staged, &catalog),
    };
    line_ends::tell_converted(ctx, &staged);
    let what = needs_identity(ctx)
        .and_then(|()| run_commit(ctx, &repo, &msg, &[]))
        .inspect_err(|_| {
            restore_index(ctx, &index);
            index.forget_if_restored(ctx);
        })?;
    index.forget(ctx);
    settle_committed(ctx, &renames);
    if push {
        ui::mark_verbatim(Mark::Ok, &format!("committed: {what}"));
        self::push(ctx, prefer)?;
    } else {
        ui::done(Mark::Ok, &format!("Committed: {what}"));
    }
    Ok(0)
}

fn tell_staged_before(before: &[String]) {
    if !before.is_empty() {
        ui::note(&format!(
            "staged before this run and part of the commit as well: {}",
            before.join(", ")
        ));
    }
}

fn staged_in_another_encoding(ctx: &Ctx) -> Vec<String> {
    let mut files = attributes::encoded(&|args| git(ctx, args)).unwrap_or_default();
    files.retain(|file| {
        let place = format!(":./{file}");
        let given = |how: &str| {
            let out = git(ctx, &["cat-file", how, &place]).ok();
            out.filter(Output::ok).map(|o| without_cr(o.stdout))
        };
        let (Some(staged), Some(written)) = (given("blob"), given("--filters")) else {
            return false;
        };
        let plain = |text: &[u8]| !text.contains(&0) && std::str::from_utf8(text).is_ok();
        staged != written && plain(&written)
    });
    files
}

fn without_cr(mut text: Vec<u8>) -> Vec<u8> {
    text.retain(|byte| *byte != b'\r');
    text
}

fn unstage_encoded(ctx: &Ctx, files: &[String]) {
    let files = files.iter().map(String::as_str);
    let staged: Vec<&str> = ["--cached", "--"].into_iter().chain(files).collect();
    for file in differing(ctx, &staged).unwrap_or_default() {
        if git(
            ctx,
            &["reset", "-q", "--", &format!(":(top,literal){file}")],
        )
        .is_ok_and(|o| o.ok())
        {
            ui::note(&format!("{file} was staged in another encoding than UTF-8, so heimr took it back out of the next commit; `heimr commit` stages it again"));
        }
    }
}

fn checked_files(ctx: &Ctx, repo: &str, before: &mut IndexBefore) -> Result<Vec<String>> {
    let found = commands::staged_secrets(ctx);
    if let (Some(note), false) = (&mut before.note, found.is_empty()) {
        note.refuse(ctx, &found);
    }
    let mut problems: Vec<String> = found.into_iter().map(|p| p.text).collect();
    if let Err(e) = plain_config((ctx.sys, &ctx.repo), &|args| git(ctx, args), "") {
        problems.push(format!("staged {CONFIG_FILE}: {e:#}"));
        restore_index(ctx, before);
        let encoded = staged_in_another_encoding(ctx);
        before.forget_if_restored(ctx);
        if !encoded.is_empty() {
            unstage_encoded(ctx, &encoded);
        }
    }
    if problems.is_empty() {
        return staged_files(ctx, repo);
    }
    problems.iter().for_each(|p| ui::mark(Mark::Fail, p));
    bail!("fix the problems above, then commit");
}

pub(crate) fn top_folder(ctx: &Ctx) -> PathBuf {
    git(ctx, &["rev-parse", "--show-toplevel"])
        .ok()
        .filter(Output::ok)
        .map(|o| o.stdout_str().trim_end_matches('\n').to_string())
        .filter(|top| !top.is_empty())
        .map_or_else(|| ctx.repo.clone(), PathBuf::from)
}

fn toplevel(ctx: &Ctx) -> String {
    crate::output::shell_quote(&top_folder(ctx).to_string_lossy())
}

fn names(o: &Output) -> Vec<String> {
    o.stdout_str()
        .split('\0')
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

fn quoted(paths: &[String]) -> String {
    let quoted: Vec<String> = paths
        .iter()
        .map(|p| crate::output::shell_quote(p))
        .collect();
    quoted.join(" ")
}

fn literal(path: &str) -> String {
    format!(":(literal){path}")
}

fn literals(paths: &[String]) -> Vec<String> {
    paths.iter().map(|p| literal(p)).collect()
}

fn differing(ctx: &Ctx, against: &[&str]) -> Result<Vec<String>> {
    let mut args = vec!["diff", "--name-only", "--no-relative", "-z"];
    args.extend(against);
    Ok(names(&git(ctx, &args)?))
}

fn unmerged(ctx: &Ctx) -> Result<Vec<String>> {
    differing(ctx, &["--diff-filter=U"])
}

pub(crate) fn unmerged_among(ctx: &Ctx, copies: &[PathBuf]) -> Vec<PathBuf> {
    let folders = folders_holding(ctx, copies);
    let folders = folders.iter();
    let nested: HashSet<&Path> = folders.filter_map(|f| nested_git(ctx, f)).collect();
    let mut paths = unmerged_in(ctx, None);
    for module in nested {
        paths.extend(unmerged_in(ctx, Some(module)));
    }
    paths
}

fn folders_holding(ctx: &Ctx, copies: &[PathBuf]) -> HashSet<PathBuf> {
    let inside = |file: &Path, repo: &Path| Some(file.strip_prefix(repo).ok()?.parent()?.into());
    let listed = copies.iter().filter_map(|copy| inside(copy, &ctx.repo));
    let repo = ctx.sys.resolve(&ctx.repo);
    let links = copies.iter().filter(|copy| ctx.sys.is_symlink(copy));
    let led_to = links.filter_map(|link| inside(&ctx.sys.resolve(link), &repo));
    listed.chain(led_to).collect()
}

fn nested_git<'p>(ctx: &Ctx, inside: &'p Path) -> Option<&'p Path> {
    let below = |at: &&Path| !at.as_os_str().is_empty();
    let mut parents = inside.ancestors().take_while(below);
    parents.find(|at| ctx.sys.exists(&ctx.repo.join(at).join(".git")))
}

fn unmerged_in(ctx: &Ctx, module: Option<&Path>) -> Vec<PathBuf> {
    let folder = module.map(Path::to_string_lossy);
    let mut args = folder
        .as_deref()
        .map_or(vec![], |folder| vec!["-C", folder]);
    args.extend(["ls-files", "--unmerged", "-z"]);
    let Some(listed) = git(ctx, &args).ok().filter(Output::ok) else {
        return Vec::new();
    };
    let folder = module.map_or(ctx.repo.clone(), |module| ctx.repo.join(module));
    let mut paths: Vec<PathBuf> = names(&listed)
        .iter()
        .filter_map(|entry| entry.split_once('\t'))
        .map(|(_, path)| ctx.sys.resolve(&folder.join(path)))
        .collect();
    paths.dedup();
    paths
}

fn refuse_unfinished(ctx: &Ctx) -> Result<()> {
    let unmerged = unmerged(ctx)?;
    if unmerged.is_empty() {
        return refuse_rebase(ctx);
    }
    let top = toplevel(ctx);
    let finish = if rebasing(ctx) {
        let go_on = finish_rebase(&top_folder(ctx));
        format!("`{go_on}`; `git -C {top} rebase --abort` returns to the state before")
    } else if merging(ctx) {
        format!("`heimr commit`; `git -C {top} merge --abort` returns to the state before")
    } else {
        "`heimr commit`".to_string()
    };
    bail!(
        "Git could not merge {}, and nothing was committed\nedit what Git marked there, then run `git -C {top} add -- {}` and {finish}",
        unmerged.join(", "),
        quoted(&unmerged)
    )
}

fn config_text_at(ctx: &Ctx, commit: &str) -> Option<String> {
    let shown = git(ctx, &["show", &format!("{commit}:./{CONFIG_FILE}")]);
    let shown = shown.ok().filter(Output::ok)?;
    Some(shown.stdout_str().to_string())
}

pub fn waiting_commits_name(ctx: &Ctx, machine: &str) -> bool {
    let names = |commit: &str| {
        let config = config_text_at(ctx, commit).and_then(|t| t.parse::<toml::Table>().ok());
        let machines = config.as_ref().and_then(|c| c.get("machine"));
        machines.is_some_and(|sections| sections.get(machine).is_some())
    };
    if names("HEAD") {
        return true;
    }
    let most = format!("--max-count={MOST_WAITING}");
    let follows = ["rev-parse", "--verify", "--quiet", "@{upstream}"];
    let pushed = match git(ctx, &follows).is_ok_and(|o| o.ok()) {
        true => "@{upstream}",
        false => "--remotes",
    };
    let args = [
        "rev-list",
        &most,
        "HEAD",
        "--not",
        pushed,
        "--",
        CONFIG_FILE,
    ];
    let waiting = git(ctx, &args).ok().filter(Output::ok);
    let waiting = waiting.map(|o| o.stdout_str().to_string());
    let mut commits = waiting.iter().flat_map(|text| text.lines());
    commits.any(|commit| names(&format!("{commit}^")))
}

fn managed_folders(ctx: &Ctx) -> (Vec<String>, Vec<String>) {
    let mut folders = every_folder(&ctx.config);
    folders.retain(|rel| ctx.sys.is_dir(&ctx.repo.join(rel)));
    let own = copies::all_dirs(ctx);
    let is_own = |rel: &String| own.contains(&ctx.repo.join(rel));
    let (mut own, mut of_others): (Vec<String>, Vec<String>) =
        folders.into_iter().partition(is_own);
    own.extend(other_spellings(ctx, &own));
    of_others.extend(other_spellings(ctx, &of_others));
    (own, of_others)
}

fn other_spellings(ctx: &Ctx, paths: &[String]) -> Vec<String> {
    let ignores_case = git(ctx, &["config", "--bool", "core.ignorecase"]);
    if paths.is_empty() || !ignores_case.is_ok_and(|o| o.ok() && o.stdout_str().trim() == "true") {
        return Vec::new();
    }
    let known: Vec<String> = paths.iter().map(|p| crate::areas::norm_rel(p)).collect();
    let any_case: Vec<String> = known
        .iter()
        .map(|p| format!(":(icase,literal){p}"))
        .collect();
    let mut args = vec!["ls-files", "--cached", "--others", "-z", "--"];
    args.extend(any_case.iter().map(String::as_str));
    let listed = git(ctx, &args).ok().filter(Output::ok);
    let listed = listed.map(|o| names(&o)).unwrap_or_default();
    let mut others: Vec<String> = Vec::new();
    for path in &known {
        let depth = path.split('/').count();
        for name in listed.iter().filter(|n| *n != path && !below(n, path)) {
            let start: Vec<&str> = name.split('/').take(depth).collect();
            let start = start.join("/");
            let new = !others.contains(&start) && spelling(&start) == spelling(path);
            if new && same_place(ctx, &start, path) {
                others.push(start);
            }
        }
    }
    others
}

fn same_place(ctx: &Ctx, one: &str, other: &str) -> bool {
    let (one, other) = (ctx.repo.join(one), ctx.repo.join(other));
    let gone = !ctx.sys.exists(&one) && !ctx.sys.exists(&other);
    gone || ctx.sys.resolve(&one) == ctx.sys.resolve(&other)
}

fn is_ignored(ctx: &Ctx, rel: &str) -> bool {
    let asked = ["check-ignore", "-q", "--no-index", "--", rel];
    git(ctx, &asked).is_ok_and(|out| out.ok())
}

fn leftovers(ctx: &Ctx, how: &[&str], paths: &[String]) -> Vec<String> {
    let asked = literals(paths);
    let mut args = vec!["ls-files", "--others", "-z"];
    args.extend(how);
    args.push("--");
    args.extend(asked.iter().map(String::as_str));
    let mut left = git(ctx, &args)
        .ok()
        .filter(Output::ok)
        .map(|o| names(&o))
        .unwrap_or_default();
    left.retain(|p| is_unfinished(p));
    left
}

fn clear_abandoned(ctx: &Ctx) {
    for path in leftovers(ctx, &[], &[]).iter().filter(|p| is_abandoned(p)) {
        let _ = ctx.sys.remove(&ctx.repo.join(path));
    }
}

fn stage(ctx: &Ctx, how: &[&str], paths: &[String], apart: &[String]) -> Result<()> {
    let repo = ctx.repo.to_string_lossy();
    let mut args: Vec<&str> = vec!["-C", &repo, "add"];
    args.extend(how);
    args.extend(["--", CONFIG_FILE]);
    let others = paths.iter().filter(|p| *p != CONFIG_FILE);
    let others: Vec<String> = others.map(|p| literal(p)).collect();
    args.extend(others.iter().map(String::as_str));
    args.push(FINDER_FILES);
    let excluded: Vec<String> = leftovers(ctx, &["--exclude-standard"], paths)
        .iter()
        .chain(apart)
        .map(|p| format!(":(exclude,literal){p}"))
        .collect();
    args.extend(excluded.iter().map(String::as_str));
    let out = ctx.sys.run("git", &args)?;
    if !out.ok() {
        bail!("{ADD_FAILED}: {}", out.stderr.trim());
    }
    Ok(())
}

const ADD_FAILED: &str = "git add failed";

fn stage_all(ctx: &Ctx, mut paths: Vec<String>, index: &IndexBefore) -> Result<()> {
    let (own, of_others) = managed_folders(ctx);
    let is_above = |rel: &String| own.iter().any(|m| below(m, rel));
    let (above, beside): (Vec<String>, Vec<String>) = of_others.into_iter().partition(is_above);
    let managed = [own, above].concat();
    let mut apart = beside;
    apart.retain(|rel| !managed.iter().any(|m| below(rel, m)));
    paths.retain(|p| !apart.contains(p));
    let behind = rules::behind(ctx)?;
    if let Err(e) = stage_own(ctx, &paths, &managed, &apart) {
        restore_index(ctx, index);
        let refused = e.to_string().starts_with(ADD_FAILED);
        let named = refused
            .then(|| without_commit(ctx, &[paths, managed].concat()))
            .flatten();
        return Err(named.unwrap_or(e));
    }
    let freed = free_former_links(ctx, &rules::whole_for_git(ctx, &apart)?)?;
    let whole = rules::as_links(ctx, &rules::whole_for_git(ctx, &apart)?)?;
    stage_of_others(ctx, &whole, Some(&index.tree))?;
    keep_recorded(ctx, &behind)?;
    tell_left_in_submodules(ctx, &paths, &[managed, apart].concat())?;
    for path in &freed {
        if listed_in(ctx, "--cached", std::slice::from_ref(path))?.is_empty() {
            put_back(ctx, path, Some(&index.tree))?;
        }
    }
    Ok(())
}

fn keep_recorded(ctx: &Ctx, behind: &[rules::Behind]) -> Result<()> {
    for link in behind {
        if rules::is_recorded(ctx, link)? {
            continue;
        }
        let entry = format!("160000,{},{}{}", link.recorded, prefix(ctx), link.module);
        let kept = git(ctx, &["update-index", "--cacheinfo", &entry])?;
        if !kept.ok() {
            bail!("git update-index failed: {}", kept.stderr.trim());
        }
        tell_left_out(std::slice::from_ref(&link.module), &why_kept(ctx, link));
    }
    Ok(())
}

pub(crate) fn note_older_submodules(ctx: &Ctx) {
    for link in rules::behind(ctx).unwrap_or_default() {
        ui::note(&format!("{}: {}", link.module, why_kept(ctx, &link)));
    }
}

fn why_kept(ctx: &Ctx, link: &rules::Behind) -> String {
    let quoted = |path: &Path| crate::output::shell_quote(&path.to_string_lossy());
    let repo = quoted(&ctx.repo);
    let module = quoted(Path::new(&link.module));
    let record = format!("`git -C {repo} add -- {module}` records the one checked out here");
    if link.cut_off {
        let there = quoted(&ctx.repo.join(&link.module));
        return format!("this submodule is a shallow clone, so Git cannot determine whether the commit checked out here contains the one the repository records for it; `git -C {there} fetch --unshallow` fetches the missing history, {record} as it is");
    }
    format!("the commit checked out in this submodule does not contain the one the repository records for it; `git -C {repo} submodule update --init --merge -- {module}` brings that one in, {record} instead")
}

fn beside_behind(ctx: &Ctx, mut names: Vec<String>) -> Vec<String> {
    if names.is_empty() {
        return names;
    }
    let behind = rules::behind(ctx).unwrap_or_default();
    if behind.is_empty() {
        return names;
    }
    let (prefix, staged) = (prefix(ctx), differing(ctx, &["--cached"]));
    let staged = staged.unwrap_or_default();
    let modules = behind.iter().map(|link| format!("{prefix}{}", link.module));
    let modules: Vec<String> = modules.filter(|module| !staged.contains(module)).collect();
    names.retain(|name| !modules.contains(name));
    names
}

fn tell_left_in_submodules(ctx: &Ctx, paths: &[String], folders: &[String]) -> Result<()> {
    let left = rules::changed_in_submodules(ctx, paths, folders)?;
    let (there, stranded): (Vec<_>, Vec<_>) = left.into_iter().partition(|l| l.has_git);
    let there: Vec<String> = there.into_iter().flat_map(|l| l.files).collect();
    tell_left_out(&there, IN_A_SUBMODULE);
    let repo = crate::output::shell_quote(&ctx.repo.to_string_lossy());
    let record = if prefix(ctx).is_empty() {
        format!("git -C {repo} add .gitmodules")
    } else {
        let top = crate::output::shell_quote(&top_folder(ctx).to_string_lossy());
        format!("git -C {top} commit -m 'Remove a submodule' -- .gitmodules")
    };
    for rules::LeftThere { module, files, .. } in &stranded {
        let named = crate::output::shell_quote(module);
        tell_left_out(
            files,
            &format!("{module} is a submodule without its Git repository here; move the folder elsewhere, run `git -C {repo} submodule update --init -- {named}` and move the files back, or remove the submodule from .gitmodules and run `{record}` to commit them here"),
        );
    }
    Ok(())
}

fn without_commit(ctx: &Ctx, folders: &[String]) -> Option<anyhow::Error> {
    let mut found = listed_in(ctx, "--others", folders).ok()?;
    found.retain(|path| {
        let inside = ctx.repo.join(path).to_string_lossy().into_owned();
        let head = ["-C", &inside, "rev-parse", "--quiet", "--verify", "HEAD"];
        path.ends_with('/') && ctx.sys.run("git", &head).is_ok_and(|out| !out.ok())
    });
    (!found.is_empty()).then(|| not_committed(&[(found, HAS_ITS_OWN_GIT.to_string())]))
}

fn free_former_links(ctx: &Ctx, folders: &[String]) -> Result<Vec<String>> {
    if folders.is_empty() {
        return Ok(Vec::new());
    }
    let mut former = links_in(ctx, folders)?;
    former.retain(|path| !ctx.sys.exists(&ctx.repo.join(path).join(".git")));
    for path in &former {
        git(ctx, &["update-index", "--force-remove", "--", path])?;
    }
    Ok(former)
}

fn stage_own(ctx: &Ctx, paths: &[String], managed: &[String], apart: &[String]) -> Result<()> {
    let mut within = apart.to_vec();
    within.retain(|rel| paths.iter().any(|p| below(rel, p)) && !is_ignored(ctx, rel));
    let places = || {
        let mut places = rules::single_places(ctx, paths)?;
        places.retain(|p| !apart.iter().any(|folder| below(p, folder)));
        places.extend_from_slice(managed);
        rules::whole_for_git(ctx, &places)
    };
    let mut all = paths.to_vec();
    if !free_former_links(ctx, &places()?)?.is_empty() {
        all.extend(others_in_use(ctx, paths));
    }
    let ignored = |p: &String| is_ignored(ctx, p);
    let all = rules::as_links(ctx, &all)?;
    within = rules::beside_links(ctx, within)?;
    let (mut ignored, open): (Vec<String>, Vec<String>) = all.into_iter().partition(ignored);
    if ignored.iter().any(|p| p == CONFIG_FILE) && !is_tracked(ctx, CONFIG_FILE) {
        let config = [CONFIG_FILE.to_string()];
        force_managed_ignored(ctx, &config)?;
        refuse_left_out(ctx, &config)?;
    }
    stage(ctx, &[], &open, &within)?;
    ignored.retain(|p| is_tracked(ctx, p));
    if !ignored.is_empty() {
        stage(ctx, &["-u"], &ignored, &within)?;
    }
    if !renames::here(ctx).is_empty() {
        let notes = format!("{}/*.toml", renames::DIR);
        let forced = git(ctx, &["add", "-f", "--", &notes])?;
        if !forced.ok() {
            bail!("{ADD_FAILED}: {}", said(&forced));
        }
    }
    let places = places()?;
    force_managed_ignored(ctx, &places)?;
    refuse_left_out(ctx, &places)
}

fn below(rel: &str, folder: &str) -> bool {
    rel.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn stage_of_others(ctx: &Ctx, folders: &[String], before: Option<&str>) -> Result<()> {
    if folders.is_empty() {
        return Ok(());
    }
    if stage(ctx, &[], folders, &[]).is_ok() {
        force_managed_ignored(ctx, folders)?;
        if left_out(ctx, folders)?.is_empty() {
            return Ok(());
        }
    }
    let elsewhere = |folder: &String| {
        let mut others = folders.iter().filter(|o| spelling(o) == spelling(folder));
        !is_tracked(ctx, folder) && others.any(|o| is_tracked(ctx, o) && same_place(ctx, o, folder))
    };
    for folder in folders.iter().filter(|f| !elsewhere(f)) {
        stage_what_works(ctx, folder, before)?;
    }
    Ok(())
}

fn stage_what_works(ctx: &Ctx, folder: &String, before: Option<&str>) -> Result<()> {
    let one = std::slice::from_ref(folder);
    let nested = new_in(ctx, one).into_iter();
    let nested: Vec<String> = nested
        .filter_map(|name| name.strip_suffix('/').map(String::from))
        .collect();
    let staged = stage(ctx, &[], one, &[])
        .or_else(|_| stage(ctx, &[], one, &nested))
        .or_else(|_| stage_one_by_one(ctx, one));
    force_managed_ignored(ctx, one)?;
    let left = left_out(ctx, one)?;
    let links = links_in(ctx, one)?;
    for path in &links {
        put_back(ctx, path, before)?;
    }
    let mut failed = match &staged {
        Ok(()) => Vec::new(),
        Err(_) => changed_in(ctx, folder),
    };
    if left.is_empty() && staged.is_err() && failed.is_empty() {
        failed.push(folder.clone());
    }
    for (mut left, why) in left {
        if staged.is_err() && why == HAS_ITS_OWN_GIT {
            let is_nested = |path: &String| path.ends_with('/') || links.contains(path);
            let (repositories, files) = left.into_iter().partition(is_nested);
            left = repositories;
            failed.extend::<Vec<String>>(files);
        }
        tell_left_out(&left, &why);
    }
    if let Err(e) = staged {
        let said = format!("{e:#}");
        let said: Vec<&str> = said.split_whitespace().collect();
        tell_left_out(&failed, &said.join(" "));
    }
    Ok(())
}

fn put_back(ctx: &Ctx, path: &str, before: Option<&str>) -> Result<()> {
    let was_there = |tree: &&str| {
        let spec = format!("{tree}:./{path}");
        git(ctx, &["rev-parse", "--verify", "--quiet", &spec]).is_ok_and(|out| out.ok())
    };
    let before = before.filter(|tree| merging(ctx) || !was_there(tree));
    let at = literal(path);
    let mut args = vec!["reset", "-q"];
    args.extend(before);
    args.extend(["--", &at]);
    git(ctx, &args).map(|_| ())
}

fn tell_left_out(paths: &[String], why: &str) {
    if !paths.is_empty() {
        let listed = crate::agent::listing(paths);
        ui::warn(&format!("left out of the commit: {listed}; {why}"));
    }
}

fn stage_one_by_one(ctx: &Ctx, folder: &[String]) -> Result<()> {
    let mut new = new_in(ctx, folder);
    new.retain(|name| !name.ends_with('/'));
    if stage(ctx, &["-u"], folder, &[]).is_ok() && new.is_empty() {
        return Ok(());
    }
    let mut paths: Vec<String> = folder.iter().flat_map(|f| changed_in(ctx, f)).collect();
    paths.extend(new);
    let mut done = match paths.is_empty() {
        true => stage(ctx, &[], folder, &[]),
        false => Ok(()),
    };
    for path in paths {
        done = stage(ctx, &[], &[path], &[]).and(done);
    }
    done
}

fn changed_in(ctx: &Ctx, folder: &str) -> Vec<String> {
    let asked = [
        "diff-files",
        "--name-only",
        "--relative",
        "-z",
        "--",
        &literal(folder),
    ];
    let listed = git(ctx, &asked).ok().filter(Output::ok);
    listed.map(|o| names(&o)).unwrap_or_default()
}

fn new_in(ctx: &Ctx, folders: &[String]) -> Vec<String> {
    let folders = literals(folders);
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    args.extend(folders.iter().map(String::as_str));
    let listed = git(ctx, &args).ok().filter(Output::ok);
    let mut new = listed.map(|o| names(&o)).unwrap_or_default();
    new.retain(|p| !is_unfinished(p) && !is_finder_file(p));
    new
}

fn links_in(ctx: &Ctx, folders: &[String]) -> Result<Vec<String>> {
    let submodules = submodules(ctx)?;
    let has_files = |path: &String| {
        let files = ctx.sys.list_files(&ctx.repo.join(path));
        files.is_ok_and(|files| !files.is_empty())
    };
    Ok(listed_in(ctx, "--stage", folders)?
        .iter()
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| l.split_once('\t').map(|(_, path)| path.to_string()))
        .filter(|path| !submodules.contains(path) && has_files(path))
        .collect())
}

fn submodules(ctx: &Ctx) -> Result<Vec<String>> {
    let named = named_submodules(ctx)?.into_iter();
    Ok(named.map(|(_, path)| path).collect())
}

fn named_submodules(ctx: &Ctx) -> Result<Vec<(String, String)>> {
    let list = top_folder(ctx).join(".gitmodules");
    if !ctx.sys.exists(&list) {
        return Ok(Vec::new());
    }
    let list = list.to_string_lossy();
    let paths = r"^submodule\..*\.path$";
    let told = git(ctx, &["config", "-z", "-f", &list, "--get-regexp", paths])?;
    if told.code > 1 {
        bail!("git could not read .gitmodules: {}", told.stderr.trim());
    }
    let prefix = prefix(ctx);
    let named = names(&told).into_iter();
    let named = named.filter_map(|entry| {
        let (key, path) = entry.split_once('\n')?;
        let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
        let path = path.trim_end_matches('/').strip_prefix(&prefix)?;
        Some((name.to_string(), path.to_string()))
    });
    Ok(named.collect())
}

fn listed_in(ctx: &Ctx, how: &str, folders: &[String]) -> Result<Vec<String>> {
    matching(ctx, how, &literals(folders))
}

fn matching(ctx: &Ctx, how: &str, specs: &[String]) -> Result<Vec<String>> {
    let mut args: Vec<&str> = vec!["ls-files", how, "-z", "--"];
    args.extend(specs.iter().map(String::as_str));
    let out = git(ctx, &args)?;
    let mut found = if out.ok() { names(&out) } else { Vec::new() };
    found.retain(|entry| !is_finder_file(entry));
    Ok(found)
}

fn is_finder_file(entry: &str) -> bool {
    entry.rsplit(['/', '\t']).next() == Some(".DS_Store")
}

fn refuse_left_out(ctx: &Ctx, folders: &[String]) -> Result<()> {
    let left = left_out(ctx, folders)?;
    if left.is_empty() {
        return Ok(());
    }
    Err(not_committed(&left))
}

fn not_committed(left: &[(Vec<String>, String)]) -> anyhow::Error {
    let named = left
        .iter()
        .map(|(left, why)| format!("{}; {why}", crate::agent::listing(left)));
    anyhow!(
        "git leaves managed files out of the commit, so nothing was committed: {}",
        named.collect::<Vec<_>>().join("\n")
    )
}

fn left_out(ctx: &Ctx, folders: &[String]) -> Result<Vec<(Vec<String>, String)>> {
    let mut left = listed_in(ctx, "--others", folders)?;
    left.retain(|p| !is_unfinished(p));
    left.extend(links_in(ctx, folders)?);
    if left.is_empty() {
        return Ok(Vec::new());
    }
    let rules = rules::hiding(ctx, folders, &left)?;
    let rules: HashMap<&str, &rules::Rule> = rules.iter().map(|r| (&*r.path, r)).collect();
    let mut named: Vec<(Vec<String>, String)> = Vec::new();
    for path in left {
        let why = match rules.get(&*path) {
            Some(rules::Rule { rule, file, .. }) => format!("the rule {rule} in {file} hides them from git, and it has to change before they can be committed"),
            None => HAS_ITS_OWN_GIT.to_string(),
        };
        match named.iter_mut().find(|(_, known)| *known == why) {
            Some((paths, _)) => paths.push(path),
            None => named.push((vec![path], why)),
        }
    }
    Ok(named)
}

fn fed(ctx: &Ctx, args: &[&str], paths: &[&str]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy();
    let input: String = paths.iter().map(|p| format!("{p}\0")).collect();
    let args = [&["-C", &*repo], args].concat();
    ctx.sys.run_input("git", &args, input.as_bytes())
}

fn ignored_by_managed(ctx: &Ctx, managed: &[String]) -> Result<Vec<String>> {
    let mut args: Vec<&str> = vec![
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "-z",
        "--",
    ];
    let asked = literals(managed);
    args.extend(asked.iter().map(String::as_str));
    args.push(FINDER_FILES);
    let out = git(ctx, &args)?;
    let mut ignored = if out.ok() { names(&out) } else { Vec::new() };
    ignored.retain(|p| !is_unfinished(p) && !p.ends_with('/'));
    if ignored.is_empty() {
        return Ok(ignored);
    }
    let prefix = prefix(ctx);
    let from_managed = |source: &str| rules::from_managed(ctx, &prefix, managed, source);
    let ignored: Vec<&str> = ignored.iter().map(String::as_str).collect();
    let seen = fed(ctx, &["check-ignore", "-v", "-z", "--stdin"], &ignored)?;
    let seen = seen.stdout_str();
    let seen: Vec<&str> = seen.split('\0').collect();
    let mut forced: Vec<&str> = seen
        .chunks(4)
        .filter_map(|rule| match rule {
            [source, _, _, path] if from_managed(source) => Some(*path),
            _ => None,
        })
        .collect();
    let hidden = rules::beside_managed(ctx, managed, &forced)?;
    let hidden: HashSet<&str> = hidden.iter().map(|h| h.path.as_str()).collect();
    forced.retain(|path| !hidden.contains(path));
    Ok(forced.into_iter().map(String::from).collect())
}

fn force_managed_ignored(ctx: &Ctx, managed: &[String]) -> Result<()> {
    let forced = ignored_by_managed(ctx, managed)?;
    let forced: Vec<&str> = forced.iter().map(String::as_str).collect();
    if !forced.is_empty() {
        let add = [
            "--literal-pathspecs",
            "add",
            "-f",
            "--ignore-errors",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        fed(ctx, &add, &forced)?;
    }
    Ok(())
}

struct IndexBefore {
    tree: String,
    announced: Vec<String>,
    note: Option<refused::Note>,
}

impl IndexBefore {
    fn forget_if_restored(&self, ctx: &Ctx) {
        if let Some(note) = &self.note {
            note.forget_if_restored(ctx);
        }
    }

    fn forget(&self, ctx: &Ctx) {
        if let Some(note) = &self.note {
            note.forget(ctx);
        }
    }
}

fn index_before(ctx: &Ctx, paths: &[String]) -> Result<IndexBefore> {
    let tree = git(ctx, &["write-tree"])?;
    if !tree.ok() {
        bail!(
            "git write-tree failed: {}; nothing was committed",
            said(&tree)
        );
    }
    let tree = tree.stdout_str().trim().to_string();
    Ok(IndexBefore {
        note: refused::Note::of(ctx, &tree, paths),
        tree,
        announced: differing(ctx, &["--diff-filter=A"]).unwrap_or_default(),
    })
}

fn restore_index(ctx: &Ctx, before: &IndexBefore) {
    let _ = git(ctx, &["reset", "-q", &before.tree, "--", ":(top)"]);
    if before.announced.is_empty() {
        return;
    }
    let at = |path: &String| format!(":(top,literal){path}");
    let specs: Vec<String> = before.announced.iter().map(at).collect();
    let specs: Vec<&str> = specs.iter().map(String::as_str).collect();
    let how = ["--pathspec-from-file=-", "--pathspec-file-nul"];
    let announce = [&["add", "--intent-to-add", "--force"][..], &how].concat();
    let _ = fed(ctx, &announce, &specs);
}

const HAS_ITS_OWN_GIT: &str =
    "a folder with a .git of its own can only be committed after that .git is removed";

const IN_A_SUBMODULE: &str = "changes inside a submodule have to be committed there first";

const FINDER_FILES: &str = ":(exclude,glob)**/.DS_Store";

pub(crate) fn is_committed(ctx: &Ctx, copy: &Path) -> bool {
    let real = match ctx.sys.is_symlink(copy) {
        true => (ctx.sys.resolve(copy), ctx.sys.resolve(&ctx.repo)),
        false => (copy.to_path_buf(), ctx.repo.clone()),
    };
    let Ok(rel) = real.0.strip_prefix(&real.1) else {
        return false;
    };
    let module = rel.parent().and_then(|folder| nested_git(ctx, folder));
    let without_git = |modules: Vec<String>| {
        let rel = rel.to_string_lossy();
        modules.iter().any(|module| below(&rel, module))
    };
    if module.is_none() && submodules(ctx).map_or(true, without_git) {
        return false;
    }
    let inside = module.map_or(rel, |module| rel.strip_prefix(module).unwrap_or(rel));
    let path = literal(&inside.to_string_lossy());
    let folder = module.map(Path::to_string_lossy);
    let within = folder
        .as_deref()
        .map_or(vec![], |folder| vec!["-C", folder]);
    let how = [
        "status",
        "--porcelain",
        "--ignored",
        "--untracked-files=all",
    ];
    let args = [&within[..], &how, &["--", &path]].concat();
    let said = git(ctx, &args).ok().filter(Output::ok);
    said.is_some_and(|said| said.stdout.is_empty())
}

pub fn has_open_changes(ctx: &Ctx, rel: &str) -> Option<bool> {
    let path = literal(rel);
    let args = [
        "status",
        "--porcelain",
        "--ignored",
        "--untracked-files=all",
        "--",
        &path,
    ];
    let said = git(ctx, &args).ok().filter(Output::ok)?;
    Some(!said.stdout.is_empty())
}

pub fn uncommitted(ctx: &Ctx) -> Vec<String> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    let paths = commit_paths(ctx, Some(docs::catalog_rel(ctx).as_str()));
    let asked = literals(&rules::as_links(ctx, &paths).unwrap_or(paths));
    let mut args: Vec<&str> = vec![
        "-C",
        &repo,
        "-c",
        "core.quotePath=false",
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--ignore-submodules=dirty",
        "--untracked-files=all",
        "--",
    ];
    args.extend(asked.iter().map(String::as_str));
    args.push(FINDER_FILES);
    let found = match ctx.sys.run("git", &args) {
        Ok(o) if o.ok() => names(&o)
            .iter()
            .filter(|l| l.strip_prefix("?? ").is_none_or(|new| !is_unfinished(new)))
            .filter_map(|l| l.get(3..))
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    };
    beside_behind(ctx, found)
}

fn usable_catalog(ctx: &Ctx) -> bool {
    docs::catalog_path(ctx)
        .map_err(|why| ui::warn(&format!("{why}; the catalog is left unchanged")))
        .is_ok()
}

fn commit_paths(ctx: &Ctx, catalog: Option<&str>) -> Vec<String> {
    let mut paths: Vec<String> = vec![CONFIG_FILE.into()];
    let mut candidates: Vec<String> = vec![
        BASE_FILE.into(),
        ctx.desired.files_dir.clone(),
        crate::casks::DIR.into(),
        "files".into(),
        renames::DIR.into(),
    ];
    candidates.extend(catalog.map(String::from));
    candidates.extend(every_folder(&ctx.config));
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
    let others = others_in_use(ctx, &candidates);
    let (here, gone): (Vec<String>, Vec<String>) = candidates
        .into_iter()
        .partition(|p| ctx.sys.exists(&ctx.repo.join(p)));
    let known = here.into_iter().chain(still_tracked(ctx, gone));
    for p in known.chain(others) {
        if !paths.contains(&p) {
            paths.push(p);
        }
    }
    paths
}

fn others_in_use(ctx: &Ctx, paths: &[String]) -> Vec<String> {
    let before = config_at_head(ctx);
    let configs: Vec<&Config> = before.iter().chain([&ctx.config]).collect();
    let mut in_use = paths.to_vec();
    in_use.retain(|p| match p.as_str() {
        crate::casks::DIR => configs.iter().any(|c| c.root.tap.is_some()),
        "files" => configs.iter().any(|c| reads_below_files(c)),
        _ => true,
    });
    let mut others = other_spellings(ctx, &in_use);
    others.retain(|p| {
        is_tracked(ctx, p) || (spelling(p) != spelling("files") && !is_ignored(ctx, p))
    });
    others
}

fn is_tracked(ctx: &Ctx, rel: &str) -> bool {
    !still_tracked(ctx, vec![rel.to_string()]).is_empty()
}

fn reads_below_files(config: &Config) -> bool {
    let nobody = config.root.machine.is_empty();
    let dirs = config.files_dirs().into_iter();
    let mut read = dirs.filter(|(_, macs)| nobody || !macs.is_empty());
    read.any(|(dir, _)| below(&dir, "files"))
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
    let asked = literals(&gone);
    let mut args: Vec<&str> = vec!["ls-files", "-z", "--"];
    args.extend(asked.iter().map(String::as_str));
    let tracked = git(ctx, &args).map(|o| names(&o)).unwrap_or_default();
    gone.into_iter()
        .filter(|p| {
            tracked.iter().any(|t| {
                t.strip_prefix(p.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        })
        .collect()
}

fn deleted_since_head(ctx: &Ctx, repo: &str, paths: &[String]) -> Vec<String> {
    let gone = missing_since_head(ctx, paths);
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
        "-z",
        "--",
    ];
    let asked = literals(&gone);
    args.extend(asked.iter().map(String::as_str));
    let Ok(o) = ctx.sys.run("git", &args) else {
        return Vec::new();
    };
    if !o.ok() {
        return Vec::new();
    }
    let mut deleted: Vec<String> = Vec::new();
    for rel in names(&o) {
        let ours = gone.iter().any(|g| {
            rel.strip_prefix(g.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        if ours && !paths.contains(&rel) && !deleted.contains(&rel) {
            deleted.push(rel);
        }
    }
    deleted
}

fn config_at_head(ctx: &Ctx) -> Option<Config> {
    let config = Config::parse(&config_text_at(ctx, "HEAD")?).ok()?;
    Some(config.with_base(base::in_repo(ctx.sys, &ctx.repo, "HEAD").ok()?))
}

fn missing_since_head(ctx: &Ctx, paths: &[String]) -> Vec<String> {
    let Some(before) = config_at_head(ctx) else {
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
            .chain(
                layer
                    .wallpaper
                    .iter()
                    .filter(|w| w.source == "file")
                    .filter_map(|w| w.path.as_deref())
                    .filter(|p| crate::ctx::safe_rel(p))
                    .map(crate::areas::norm_rel),
            )
        {
            if !ctx.sys.exists(&ctx.repo.join(&p)) && !paths.contains(&p) && !gone.contains(&p) {
                gone.push(p);
            }
        }
    }
    let left: Vec<String> = earlier_places(&before)
        .into_iter()
        .filter(|p| !ctx.sys.exists(&ctx.repo.join(p)))
        .filter(|p| !paths.contains(p) && !gone.contains(p))
        .collect();
    let mut others = other_spellings(ctx, &[gone.clone(), left.clone()].concat());
    others.retain(|p| !paths.contains(p));
    gone.extend(still_tracked(ctx, left));
    gone.extend(others);
    gone
}

fn earlier_places(before: &Config) -> Vec<String> {
    let mut places: Vec<String> = before.root.settings.catalog.iter().cloned().collect();
    places.extend(every_folder(before));
    places
}

pub(crate) fn merging(ctx: &Ctx) -> bool {
    left_open(ctx.sys, &ctx.repo, "MERGE_HEAD")
}

fn refuse_staged_outside(ctx: &Ctx, repo: &str) -> Result<()> {
    if merging(ctx) {
        return Ok(());
    }
    let outside = staged_outside(ctx, repo)?;
    if !outside.is_empty() {
        bail!(
            "files outside {} are staged in the enclosing Git repository and would be included in the commit: {}; unstage them with `git -C {} restore --staged -- {}`, then commit again",
            ctx.repo.display(),
            outside.join(", "),
            toplevel(ctx),
            quoted(&outside)
        );
    }
    Ok(())
}

fn staged_outside(ctx: &Ctx, repo: &str) -> Result<Vec<String>> {
    let prefix = ctx
        .sys
        .run("git", &["-C", repo, "rev-parse", "--show-prefix"])?
        .stdout_str()
        .trim_end_matches('\n')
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
            "--no-relative",
            "-z",
        ],
    )?;
    Ok(names(&all)
        .into_iter()
        .filter(|n| !n.starts_with(&prefix))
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

pub(crate) fn commit_only(ctx: &Ctx, msg: &str, files: &[&str]) -> Result<String> {
    let only = [&["--only", "--"], files].concat();
    run_commit(ctx, &ctx.repo.to_string_lossy(), msg, &only)
}

fn run_commit(ctx: &Ctx, repo: &str, msg: &str, more: &[&str]) -> Result<String> {
    let socket = crate::remote::commit_signing_socket(ctx);
    let env: Vec<(&str, &str)> = socket
        .as_deref()
        .map(|s| ("SSH_AUTH_SOCK", s))
        .into_iter()
        .collect();
    let mut args = vec![
        "-C",
        repo,
        "-c",
        "user.useConfigOnly=true",
        "commit",
        "-m",
        msg,
    ];
    args.extend(more);
    let answer = ctx.sys.run_env("git", &args, &env)?;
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
