use crate::base::{self, Base, Copy, BASE_FILE};
use crate::clashes;
use crate::commands;
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::output::{n, shell_quote};
use crate::projects::SINCE;
use crate::remote::git;
use crate::repo;
use crate::search;
use crate::system::System;
use crate::tomlutil;
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Context, Result};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Assigned {
    pub project: String,
    pub repo: PathBuf,
    pub base: PathBuf,
}

pub struct Options {
    pub yes: bool,
    pub interactive: bool,
    pub again: String,
    pub state: Option<PathBuf>,
}

pub type Homebrew = OnceCell<Option<search::Index>>;

pub struct Source {
    pub commit: String,
    head: String,
    pub text: String,
}

struct Change {
    project: String,
    repo: PathBuf,
    commit: String,
    text: Option<String>,
    before: Option<Vec<u8>>,
    config: Option<(Vec<u8>, String)>,
    what: String,
    doubt: Option<Doubt>,
}

enum Doubt {
    Newer,
    Unknown(String),
    Shallow(String),
    Apart(String),
}

impl Doubt {
    fn why(&self) -> String {
        let from = |commit: &str| format!("its copy comes from commit {}", base::short(commit));
        match self {
            Doubt::Newer => "its copy is newer than the base here".into(),
            Doubt::Unknown(copy) => format!(
                "{}, which the repository of the base does not have on this Mac",
                from(copy)
            ),
            Doubt::Shallow(copy) => format!(
                "{}, and the repository of the base on this Mac is a shallow clone without that commit in its history",
                from(copy)
            ),
            Doubt::Apart(copy) => format!(
                "{}, which is not in the history of the base here, because that history was rewritten or the copy comes from another branch",
                from(copy)
            ),
        }
    }

    fn way_out(&self, folder: &Path, again: &str) -> String {
        let folder = shell_quote(&folder.to_string_lossy());
        let first = match self {
            Doubt::Newer | Doubt::Unknown(_) => {
                "bring the repository of the base up to date first, or ".to_string()
            }
            Doubt::Shallow(_) => {
                format!("`git -C {folder} fetch --unshallow` brings the whole history, or ")
            }
            Doubt::Apart(_) => String::new(),
        };
        format!("{first}run `{again}` in a terminal, where heimr asks")
    }

    fn cell(&self) -> &'static str {
        match self {
            Doubt::Newer => "newer than the base here",
            Doubt::Unknown(_) | Doubt::Shallow(_) => "not known to the base here",
            Doubt::Apart(_) => "not in the history of the base here",
        }
    }
}

enum Look {
    Current(String),
    Change(Box<Change>),
}

fn bare<'a>(sys: &'a dyn System, folder: &Path) -> Result<Ctx<'a>> {
    Ctx::without_config(sys, Some(folder.to_path_buf()), None, None)
}

fn line(ctx: &Ctx, args: &[&str]) -> Result<Option<String>> {
    let answer = git(ctx, args)?;
    let text = answer.stdout_str().trim().to_string();
    Ok((answer.ok() && !text.is_empty()).then_some(text))
}

fn uncommitted(ctx: &Ctx, file: &str) -> Result<bool> {
    let status = [
        "status",
        "--porcelain",
        "--ignored",
        "--untracked-files=all",
        "--",
        &literal(file),
    ];
    let answer = git(ctx, &status)?;
    if !answer.ok() {
        bail!("git status failed: {}", answer.stderr.trim());
    }
    Ok(!answer.stdout.is_empty())
}

pub fn way_back(ctx: &Ctx) -> Option<String> {
    let committed = format!("HEAD:./{BASE_FILE}");
    let there = git(ctx, &["cat-file", "-e", &committed]).is_ok_and(|o| o.ok());
    (there && uncommitted(ctx, BASE_FILE).unwrap_or(false)).then(|| {
        format!(
            "`git -C {} checkout HEAD -- {BASE_FILE}` restores the committed file",
            shell_quote(&ctx.repo.to_string_lossy())
        )
    })
}

fn literal(file: &str) -> String {
    format!(":(literal){file}")
}

fn usable_copy(text: &str) -> Result<()> {
    let base = Base::parse(text)?;
    if base.copy != Copy::Unsigned {
        bail!(
            "{BASE_FILE} there is a copy that {} wrote; give the folder it was copied from",
            base::UPDATE
        );
    }
    let mut problems = commands::base_key_problems(&base.doc);
    problems.extend(commands::secrets_in(BASE_FILE, text));
    problems.extend(commands::text_problems(base::LABEL, &base.layer));
    if !problems.is_empty() {
        bail!("{}", problems.join("\n"));
    }
    Ok(())
}

pub fn known_names(sys: &dyn System, folder: &Path, text: &str, index: &Homebrew) -> Result<()> {
    let base = Base::parse(text)?;
    let Some(packages) = &base.layer.packages else {
        return Ok(());
    };
    let index = index.get_or_init(|| search::load_index(sys).ok().flatten());
    let unknown = index.as_ref().map_or_else(Vec::new, |index| {
        commands::unknown_packages(base::LABEL, packages, index)
    });
    if !unknown.is_empty() {
        let shown = ui::tilde(&sys.home(), folder);
        bail!("the base in {shown} cannot be used: {}", unknown.join("\n"));
    }
    Ok(())
}

pub fn source(sys: &dyn System, folder: &Path) -> Result<Source> {
    let shown = ui::tilde(&sys.home(), folder);
    if !sys.is_dir(folder) {
        bail!("there is no folder {shown}");
    }
    if sys.exists(&folder.join(CONFIG_FILE)) {
        bail!(
            "{shown} has a {CONFIG_FILE}, so heimr would take the {BASE_FILE} next to it for a copy; keep the base in a folder of its own, it may lie in the same repository"
        );
    }
    let ctx = bare(sys, folder)?;
    let Some(head) = line(&ctx, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])? else {
        bail!("{shown} is not in a Git repository with a commit; the base is copied from a commit");
    };
    if base::at(&|args| git(&ctx, args), &head)?.is_none() {
        bail!("no {BASE_FILE} is committed in {shown}");
    }
    if uncommitted(&ctx, BASE_FILE)? {
        bail!("{BASE_FILE} in {shown} has changes that are not committed");
    }
    let bytes = git(&ctx, &["show", &format!("{head}:./{BASE_FILE}")])?.stdout;
    let text = String::from_utf8(bytes)?;
    usable_copy(&text).map_err(|e| e.context(format!("the base in {shown} cannot be used")))?;
    let last = [
        "log",
        "--no-show-signature",
        "-1",
        "--format=%H",
        &head,
        "--",
        &literal(BASE_FILE),
    ];
    let commit = line(&ctx, &last)?.filter(|c| base::is_commit(c));
    Ok(Source {
        commit: commit
            .with_context(|| format!("git names no commit for {BASE_FILE} in {shown}"))?,
        head,
        text,
    })
}

fn doubt(sys: &dyn System, folder: &Path, copy: Option<&[u8]>, source: &Source) -> Option<Doubt> {
    let text = String::from_utf8_lossy(copy?);
    let copy = base::copied_from(&text)?;
    if copy == source.commit || base::same_lines(&text, &source.text) {
        return None;
    }
    let says_yes = |args: &[&str]| {
        bare(sys, folder)
            .and_then(|ctx| git(&ctx, args))
            .is_ok_and(|o| o.ok())
    };
    let leads_to =
        |older: &str, newer: &str| says_yes(&["merge-base", "--is-ancestor", older, newer]);
    let shallow = || {
        bare(sys, folder)
            .and_then(|ctx| line(&ctx, &["rev-parse", "--is-shallow-repository"]))
            .is_ok_and(|said| said.as_deref() == Some("true"))
    };
    if leads_to(&copy, &source.head) {
        None
    } else if leads_to(&source.commit, &copy) {
        Some(Doubt::Newer)
    } else if shallow() {
        Some(Doubt::Shallow(copy))
    } else if says_yes(&["cat-file", "-e", &format!("{copy}^{{commit}}")]) {
        Some(Doubt::Apart(copy))
    } else {
        Some(Doubt::Unknown(copy))
    }
}

fn busy(ctx: &Ctx) -> Option<&'static str> {
    if repo::rebasing_in(ctx.sys, &ctx.repo) {
        return Some("a rebase");
    }
    [
        ("MERGE_HEAD", "a merge"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
        ("REVERT_HEAD", "a revert"),
    ]
    .into_iter()
    .find(|(name, _)| repo::left_open(ctx.sys, &ctx.repo, name))
    .map(|(_, what)| what)
}

fn ready(ctx: &Ctx) -> Result<()> {
    if line(ctx, &["rev-parse", "--verify", "--quiet", "HEAD"])?.is_none() {
        bail!("it is not a Git working copy with a commit");
    }
    if let Some(what) = busy(ctx) {
        bail!("{what} is not finished there");
    }
    if git(ctx, &["ls-files", "--unmerged"])?.stdout_str() != "" {
        bail!("Git could not merge some files there");
    }
    if line(ctx, &["symbolic-ref", "--quiet", "HEAD"])?.is_none() {
        bail!("HEAD is detached there, so the commit would belong to no branch");
    }
    base::well_named(ctx.sys, &ctx.repo)?;
    let path = ctx.repo.join(BASE_FILE);
    if ctx.sys.is_symlink(&path) || ctx.sys.is_dir(&path) {
        bail!("{BASE_FILE} there is a symbolic link or not a plain file");
    }
    if uncommitted(ctx, BASE_FILE)? {
        let way = way_back(ctx).map_or_else(String::new, |way| format!("; {way}"));
        bail!("{BASE_FILE} has changes there that are not committed{way}");
    }
    repo::needs_identity(ctx)
}

fn with_requires(text: &str) -> Result<Option<String>> {
    let config = Config::parse(text)?;
    let enough = match config.requires() {
        None => false,
        Some(need) => {
            let older = crate::areas::packages::older(need, SINCE);
            !older.with_context(|| format!("[heimr] requires = {need:?} is not a version"))?
        }
    };
    if enough {
        return Ok(None);
    }
    let mut doc: toml_edit::DocumentMut = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .parse()
        .with_context(|| format!("cannot parse {CONFIG_FILE} for editing"))?;
    let table = doc
        .entry("heimr")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .with_context(|| format!("in {CONFIG_FILE}, heimr cannot open the table [heimr]"))?;
    tomlutil::put(table, "requires", toml_edit::value(SINCE));
    let new = tomlutil::written(text, &doc);
    if Config::parse(&new)?.requires() != Some(SINCE) {
        bail!("{CONFIG_FILE} does not take requires = {SINCE:?}");
    }
    Ok(Some(new))
}

fn loads(ctx: &Ctx, config: &Config, when: &str) -> Result<()> {
    let mut machines = config.machine_names();
    if machines.is_empty() {
        machines.push(ctx.machine.clone());
    }
    for machine in &machines {
        config
            .desired_for(machine)
            .map_err(|e| anyhow!("{when} the configuration of {machine} would not load: {e:#}"))?;
    }
    Ok(())
}

fn with_old_base(ctx: &Ctx, text: &str) -> Result<Config> {
    let held = base::read(ctx.sys, &ctx.repo).unwrap_or_default();
    Ok(Config::parse(text)?.with_base(held))
}

fn raised(ctx: &Ctx, base: &str) -> Result<Option<(Vec<u8>, String)>> {
    let path = ctx.repo.join(CONFIG_FILE);
    let bytes = ctx
        .sys
        .read(&path)?
        .with_context(|| format!("there is no {CONFIG_FILE} any more"))?;
    let text =
        String::from_utf8(bytes.clone()).with_context(|| format!("{CONFIG_FILE} is not UTF-8"))?;
    let new = with_requires(&text)?;
    let base = Arc::new(Base::parse(base)?);
    let config = Config::parse(new.as_ref().unwrap_or(&text))?.with_base(Some(base));
    loads(ctx, &config, "with this base")?;
    let clashes = clashes::appeared(&with_old_base(ctx, &text)?, &config, &ctx.machine);
    if let Some(clash) = clashes.first() {
        bail!("with this base, {}", clash.says);
    }
    let Some(new) = new else {
        return Ok(None);
    };
    if ctx.sys.is_symlink(&path) {
        bail!("{CONFIG_FILE} needs requires = {SINCE:?} and is a symbolic link there");
    }
    if uncommitted(ctx, CONFIG_FILE)? {
        bail!(
            "{CONFIG_FILE} needs requires = {SINCE:?} and has changes there that are not committed"
        );
    }
    Ok(Some((bytes, new)))
}

fn as_a_mac_it_fits<'a>(ctx: &Ctx<'a>, config: &Config, state: Option<&Path>) -> Result<Ctx<'a>> {
    let going_by = |machine: Option<String>| {
        let (repo, state) = (Some(ctx.repo.clone()), state.map(Path::to_path_buf));
        Ctx::without_config(ctx.sys, repo, machine, state)?.with_config(config.clone())
    };
    let here = going_by(None);
    match config.machine_names().into_iter().next() {
        Some(named) if here.is_err() => going_by(Some(named)),
        _ => here,
    }
}

fn refuse_known_values(
    ctx: &Ctx,
    state: Option<&Path>,
    (before, text): (&[u8], &str),
) -> Result<()> {
    let config = ctx.sys.read(&ctx.repo.join(CONFIG_FILE))?;
    let config = Config::parse(&String::from_utf8(config.unwrap_or_default())?)?;
    let config = config.with_base(Some(Arc::new(Base::parse(text)?)));
    let own = as_a_mac_it_fits(ctx, &config, state)?;
    if let Some(why) = crate::secrets::trouble(&own) {
        bail!("the base could not be checked for values of references: {why}");
    }
    let found = commands::values_brought_in(&own, BASE_FILE, (before, text.as_bytes()));
    if let Some((names, mark)) = found {
        bail!(
            "the base holds a value heimr knows for {}; remove it from {BASE_FILE} there, or {mark} if it is no secret, then commit that",
            crate::agent::listing(&names)
        );
    }
    Ok(())
}

fn value_of(text: &str) -> toml::Value {
    text.parse()
        .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
}

fn sections(old: &str, new: &str) -> Option<String> {
    let mut changed = Vec::new();
    repo::toml_diff(&value_of(old), &value_of(new), "", &mut changed);
    let shown = changed.iter().take(3).cloned().collect::<Vec<_>>();
    let more = changed.len() - shown.len();
    let rest = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    (!shown.is_empty()).then(|| format!("{}{rest}", shown.join(", ")))
}

fn describe(before: Option<&[u8]>, text: &str, raises: bool, doubt: Option<&Doubt>) -> String {
    let old = before.map(|b| String::from_utf8_lossy(b).into_owned());
    let mut parts = match old.as_deref().map(Base::parse) {
        None => vec!["first copy".to_string()],
        Some(Err(_)) => vec!["replaces a copy that does not load".to_string()],
        Some(Ok(b)) => match b.copy {
            Copy::Intact(_) => Vec::new(),
            Copy::Changed(_) => vec!["replaces a copy changed by hand".to_string()],
            Copy::Unsigned => vec!["replaces a file heimr did not write".to_string()],
        },
    };
    parts.extend(sections(old.as_deref().unwrap_or_default(), text));
    if raises {
        parts.push(format!("requires heimr {SINCE}"));
    }
    if parts.is_empty() {
        parts.push("same contents, another commit".into());
    }
    parts.splice(0..0, doubt.map(Doubt::why));
    parts.join("; ")
}

fn refuse_a_lost_folder(sys: &dyn System, a: &Assigned) -> Result<()> {
    if sys.exists(&a.repo.join(CONFIG_FILE)) {
        return Ok(());
    }
    let shown = ui::tilde(&sys.home(), &a.repo);
    let what = match sys.exists(&a.repo) {
        true => format!("there is no {CONFIG_FILE} in {shown} any more"),
        false => format!("its folder {shown} no longer exists"),
    };
    bail!(
        "{what}; `heimr projects remove {}` removes the project from the list",
        shell_quote(&a.project)
    )
}

fn look(sys: &dyn System, a: &Assigned, index: &Homebrew, state: Option<&Path>) -> Result<Look> {
    refuse_a_lost_folder(sys, a)?;
    let source = source(sys, &a.base)?;
    let ctx = bare(sys, &a.repo)?;
    ready(&ctx)?;
    let before = sys.read(&a.repo.join(BASE_FILE))?;
    let doubt = doubt(sys, &a.base, before.as_deref(), &source);
    let text = base::stamped(&source.commit, &source.text);
    let config = raised(&ctx, &text)?;
    let same = before
        .as_deref()
        .is_some_and(|old| String::from_utf8_lossy(old).replace("\r\n", "\n") == text);
    if same && config.is_none() {
        return Ok(Look::Current(source.commit));
    }
    known_names(sys, &a.base, &source.text, index)?;
    let sides = (before.as_deref().unwrap_or_default(), text.as_str());
    refuse_known_values(&ctx, state, sides)?;
    Ok(Look::Change(Box::new(Change {
        project: a.project.clone(),
        repo: a.repo.clone(),
        what: describe(before.as_deref(), &text, config.is_some(), doubt.as_ref()),
        commit: source.commit,
        text: Some(text),
        before,
        config,
        doubt,
    })))
}

fn removal(sys: &dyn System, project: &str, repo: &Path) -> Result<Change> {
    let ctx = bare(sys, repo)?;
    ready(&ctx)?;
    let before = sys
        .read(&repo.join(BASE_FILE))?
        .with_context(|| format!("there is no {BASE_FILE} any more"))?;
    let config = sys
        .read(&repo.join(CONFIG_FILE))?
        .with_context(|| format!("there is no {CONFIG_FILE} any more"))?;
    let config = Config::parse(&String::from_utf8(config)?)?;
    loads(&ctx, &config, "without its base")?;
    let old = String::from_utf8_lossy(&before).into_owned();
    let copied = Base::parse(&old)
        .ok()
        .and_then(|b| b.commit().map(String::from));
    let mut what = vec![format!("removes {BASE_FILE}")];
    what.extend(sections(&old, ""));
    Ok(Change {
        project: project.to_string(),
        repo: repo.to_path_buf(),
        commit: copied.unwrap_or_else(|| "-".into()),
        text: None,
        before: Some(before),
        config: None,
        what: what.join("; "),
        doubt: None,
    })
}

pub fn has_copy(sys: &dyn System, project: &str, repo: &Path) -> Result<bool> {
    let path = repo.join(BASE_FILE);
    if sys.exists(&path) || sys.is_symlink(&path) {
        return Ok(true);
    }
    let name = shell_quote(project);
    if !sys.is_dir(repo) {
        bail!(
            "{project} keeps its base, because the folder {} does not exist; `heimr projects remove {name}` removes the project from the list together with its base",
            ui::tilde(&sys.home(), repo)
        );
    }
    let ctx = bare(sys, repo)?;
    if line(&ctx, &["ls-tree", "HEAD", "--", BASE_FILE])?.is_some() {
        bail!(
            "{project} keeps its base, because {BASE_FILE} is missing there but still in its last commit; `heimr --project {name} commit` commits the removal, then run this command again"
        );
    }
    Ok(false)
}

pub fn remove_copy(
    sys: &dyn System,
    project: &str,
    repo: &Path,
    options: &Options,
) -> Result<Option<i32>> {
    let mut changes = vec![removal(sys, project, repo)
        .map_err(|e| anyhow!("{project} keeps its base, because {e:#}"))?];
    table(&changes);
    if !options.yes {
        if !options.interactive {
            ui::failure(&needs_yes(&options.again));
            return Ok(Some(2));
        }
        changes = ask(sys, changes)?;
        if changes.is_empty() {
            ui::done(Mark::Skip, "Nothing done.");
            return Ok(Some(2));
        }
    }
    for change in &changes {
        let what =
            write(sys, change).map_err(|e| anyhow!("{project} keeps its base, because {e:#}"))?;
        ui::mark_verbatim(Mark::Ok, &format!("{project}: {what}"));
        publish_hint(project);
    }
    Ok(None)
}

fn publish_hint(project: &str) {
    ui::hint(
        &format!("heimr --project {} commit --push", shell_quote(project)),
        "publishes it for the Macs of this project",
    );
}

fn put_back(ctx: &Ctx, change: &Change, files: &[&str]) {
    let mut unstage = vec!["reset", "--quiet", "--"];
    unstage.extend(files);
    let _ = git(ctx, &unstage);
    let path = change.repo.join(BASE_FILE);
    let _ = match &change.before {
        Some(old) => ctx.sys.write(&path, old, None),
        None => ctx.sys.remove(&path).map(|_| ()),
    };
    if let Some((old, _)) = &change.config {
        let _ = ctx.sys.write(&change.repo.join(CONFIG_FILE), old, None);
    }
    if change.before.is_some() {
        let mut same_size = vec!["add", "--force", "--"];
        same_size.extend(files);
        let _ = git(ctx, &same_size);
    }
}

fn record(ctx: &Ctx, change: &Change, files: &[&str]) -> Result<String> {
    let path = change.repo.join(BASE_FILE);
    match &change.text {
        Some(text) => ctx.sys.write(&path, text.as_bytes(), None)?,
        None => {
            ctx.sys.remove(&path)?;
        }
    }
    if let Some((_, new)) = &change.config {
        ctx.sys
            .write(&change.repo.join(CONFIG_FILE), new.as_bytes(), None)?;
    }
    let mut add = vec!["add", "--force", "--"];
    add.extend(files);
    let added = git(ctx, &add)?;
    if !added.ok() {
        bail!("git add failed: {}", added.stderr.trim());
    }
    let short = base::short(&change.commit);
    let message = match (&change.text, &change.before) {
        (None, _) => format!("heimr: remove {BASE_FILE}"),
        (_, Some(_)) => format!("heimr: update {BASE_FILE} from commit {short}"),
        (_, None) => format!("heimr: add {BASE_FILE} from commit {short}"),
    };
    repo::commit_only(ctx, &message, files)
}

fn write(sys: &dyn System, change: &Change) -> Result<String> {
    let ctx = bare(sys, &change.repo)?;
    ready(&ctx)?;
    let now = |file: &str| sys.read(&change.repo.join(file));
    let config_moved = match &change.config {
        Some((old, _)) => now(CONFIG_FILE)?.as_ref() != Some(old),
        None => false,
    };
    if config_moved || now(BASE_FILE)? != change.before {
        bail!("the files changed while this command was running; run it again");
    }
    let mut files = vec![BASE_FILE];
    if change.config.is_some() {
        files.push(CONFIG_FILE);
    }
    record(&ctx, change, &files).inspect_err(|_| put_back(&ctx, change, &files))
}

fn table(changes: &[Change]) {
    let mut t = ui::Table::new(&["project", "base", "change"]);
    for c in changes {
        t.row(vec![
            c.project.clone(),
            base::short(&c.commit).to_string(),
            c.what.clone(),
        ]);
    }
    ui::table(&t);
    let raising: Vec<&str> = changes
        .iter()
        .filter(|c| c.config.is_some())
        .map(|c| c.project.as_str())
        .collect();
    if !raising.is_empty() {
        ui::blank();
        ui::note(&format!(
            "[heimr] requires becomes {SINCE} in {}: an older heimr ignores {BASE_FILE} without a word, and with this line it stops until it is updated",
            raising.join(", ")
        ));
    }
}

fn pick(sys: &dyn System, changes: Vec<Change>) -> Result<Vec<Change>> {
    let items: Vec<ui::PickItem> = changes
        .iter()
        .map(|c| ui::PickItem {
            label: c.project.clone(),
            detail: format!("{}  {}", base::short(&c.commit), c.what),
        })
        .collect();
    let chosen = sys
        .pick_some("Which projects?", &items)?
        .unwrap_or_default();
    Ok(changes
        .into_iter()
        .zip(chosen)
        .filter_map(|(c, yes)| yes.then_some(c))
        .collect())
}

fn ask(sys: &dyn System, changes: Vec<Change>) -> Result<Vec<Change>> {
    ui::blank();
    let several = changes.len() > 1;
    let question = format!(
        "Commit this into {}? y yes, {}n no",
        n(changes.len(), "project", "projects"),
        if several { "p pick, " } else { "" }
    );
    let answer = sys.ask(&question, "no")?.unwrap_or_default().to_lowercase();
    match answer.as_str() {
        a if ui::is_yes(a) => Ok(changes),
        "p" | "pick" if several => pick(sys, changes),
        _ => Ok(Vec::new()),
    }
}

fn ask_each(sys: &dyn System, changes: Vec<Change>) -> Result<Vec<Change>> {
    let mut wanted = Vec::new();
    for change in changes {
        if let Some(doubt) = &change.doubt {
            ui::blank();
            let question = format!(
                "{}: {}. Replace it with the base from commit {} anyway? y yes, n no",
                change.project,
                doubt.why(),
                base::short(&change.commit)
            );
            let answer = sys.ask(&question, "no")?.unwrap_or_default();
            if !ui::is_yes(&answer.to_lowercase()) {
                ui::note(&format!("{} keeps its copy", change.project));
                continue;
            }
        }
        wanted.push(change);
    }
    Ok(wanted)
}

fn needs_yes(again: &str) -> ui::Failure {
    ui::Failure {
        what: "Nothing written".into(),
        why: vec![format!(
            "heimr asks before it commits into a project and {}; --yes commits what the table shows",
            ui::no_question()
        )],
        commands: vec![format!("{again} --yes")],
    }
}

fn finish(done: &[String], left: usize) -> i32 {
    for project in done {
        publish_hint(project);
    }
    let copied = format!(
        "Copied the base into {}; nothing was pushed or applied.",
        n(done.len(), "project", "projects")
    );
    match (done.len(), left) {
        (_, 0) => ui::done(Mark::Ok, &copied),
        (0, _) => ui::done(
            Mark::Fail,
            &format!("{} left out.", n(left, "project was", "projects were")),
        ),
        _ => ui::done(
            Mark::Warn,
            &format!(
                "{copied} {} left out.",
                n(left, "project was", "projects were")
            ),
        ),
    }
    i32::from(left > 0)
}

fn confirmed(sys: &dyn System, changes: Vec<Change>, yes: bool) -> Result<Vec<Change>> {
    let (doubtful, mut sure): (Vec<_>, Vec<_>) =
        changes.into_iter().partition(|c| c.doubt.is_some());
    if !yes && !sure.is_empty() {
        sure = ask(sys, sure)?;
    }
    sure.extend(ask_each(sys, doubtful)?);
    Ok(sure)
}

#[derive(Default)]
struct Looked {
    changes: Vec<Change>,
    current: usize,
    left: Vec<String>,
}

fn look_at_all(sys: &dyn System, assigned: &[Assigned], options: &Options) -> Looked {
    let mut found = Looked::default();
    let index = Homebrew::new();
    for a in assigned {
        match look(sys, a, &index, options.state.as_deref()) {
            Ok(Look::Change(c)) => match &c.doubt {
                Some(doubt) if !options.interactive => found.left.push(format!(
                    "{} is left out: {}; {}",
                    a.project,
                    doubt.why(),
                    doubt.way_out(&a.base, &options.again)
                )),
                _ => found.changes.push(*c),
            },
            Ok(Look::Current(commit)) => {
                found.current += 1;
                ui::note(&format!(
                    "{} already has the base from {}",
                    a.project,
                    base::short(&commit)
                ));
            }
            Err(e) => found.left.push(format!("{} is left out: {e:#}", a.project)),
        }
    }
    found
}

pub fn update(sys: &dyn System, assigned: &[Assigned], options: &Options) -> Result<i32> {
    let Looked {
        changes,
        current,
        left,
    } = look_at_all(sys, assigned, options);
    if !changes.is_empty() {
        table(&changes);
    }
    for why in &left {
        ui::left_out_note(why);
    }
    if changes.is_empty() {
        if left.is_empty() {
            let text = format!("{} up to date.", n(current, "project is", "projects are"));
            ui::done(Mark::Ok, &text);
            return Ok(0);
        }
        return Ok(finish(&[], left.len()));
    }
    if !options.yes && !options.interactive {
        ui::failure(&needs_yes(&options.again));
        return Ok(2);
    }
    let changes = confirmed(sys, changes, options.yes)?;
    if changes.is_empty() {
        ui::done(Mark::Skip, "Nothing done.");
        return Ok(2);
    }
    let mut done = Vec::new();
    let mut failed = left.len();
    for change in &changes {
        match write(sys, change) {
            Ok(what) => {
                ui::mark_verbatim(Mark::Ok, &format!("{}: {what}", change.project));
                done.push(change.project.clone());
            }
            Err(e) => {
                failed += 1;
                ui::mark(Mark::Fail, &format!("{}: {e:#}", change.project));
            }
        }
    }
    Ok(finish(&done, failed))
}

pub struct Standing {
    pub cell: String,
    pub note: Option<String>,
    pub behind: bool,
}

fn standing(cell: impl Into<String>) -> Standing {
    Standing {
        cell: cell.into(),
        note: None,
        behind: false,
    }
}

pub fn nowhere() -> Standing {
    standing("-")
}

pub fn stand(sys: &dyn System, repo: &Path, folder: Option<&Path>) -> Standing {
    let copy = match base::read(sys, repo) {
        Ok(copy) => copy,
        Err(e) => {
            return Standing {
                note: Some(format!("{e:#}")),
                ..standing("does not load")
            }
        }
    };
    let copied = copy.as_ref().and_then(|b| b.commit());
    let mut cell = match copy.as_ref().map(|b| &b.copy) {
        None if folder.is_none() => return standing("none"),
        None => "no copy yet".to_string(),
        Some(Copy::Intact(commit)) => base::short(commit).to_string(),
        Some(Copy::Changed(commit)) => format!("{}, changed by hand", base::short(commit)),
        Some(Copy::Unsigned) => "not from update-base".to_string(),
    };
    let Some(folder) = folder else {
        return standing(cell);
    };
    let source = match source(sys, folder) {
        Ok(source) => source,
        Err(e) => {
            return Standing {
                note: Some(format!("{e:#}")),
                ..standing(cell)
            }
        }
    };
    let file = sys.read(&repo.join(BASE_FILE)).ok().flatten();
    let doubt = doubt(sys, folder, file.as_deref(), &source);
    let behind = copied != Some(source.commit.as_str()) && doubt.is_none();
    if copied.is_some() && behind {
        cell = format!("{cell}, base is at {}", base::short(&source.commit));
    }
    if let Some(doubt) = doubt {
        cell = format!("{cell}, {}", doubt.cell());
    }
    Standing {
        behind,
        ..standing(cell)
    }
}
