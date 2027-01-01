use super::Wanted;
use crate::ctx::{chosen_machine, own_state_path, Ctx, CONFIG_FILE};
use crate::own_keys::{self, OwnKey};
use crate::remote::{self, authorized};
use crate::system::{is_unfinished, System};
use crate::{agent, background, fleet, hook, journal, power, projects, repo, state, ui};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const KEY_STEMS: [&str; 3] = ["remote-key", "agent-git-key", "direct-key"];
const JSON_STEMS: [(&str, &[&str]); 11] = [
    ("agent", &["allow", "require_signed"]),
    ("direct-answer", &["digest", "report", "signature"]),
    ("direct-request", &["received", "request", "signature"]),
    ("fleet", &["sent", "trusted", "seen"]),
    ("headless-before", &["layers", "repo"]),
    ("remote", &["mode", "keys"]),
    ("remote-direct", &["lines"]),
    ("remote-poll", &["tip", "kicked", "at"]),
    ("remote-state", &["seq", "published"]),
    ("rollout", &["heimr", "commit", "waves"]),
    ("unsent", &["title", "body", "kinds"]),
];
const STATE_KEYS: [&str; 1] = ["entries"];
const SIGNER_FILES: [&str; 2] = ["allowed-signers", "release-signers"];
const RELEASE_SIGNERS: [&str; 2] = [SIGNER_FILES[1], "release-signers.tmp"];
const PROJECT_LIST: [&str; 3] = ["projects.json", "projects.json.tmp", "projects.lock"];
const DAMAGED_SECRETS: &str = "secrets.damaged";
const REPORT_KEYS: [&str; 2] = ["machine", "in_sync"];
const LOG_KINDS: [&str; 3] = [".log", ".out", ".err"];
const SENT_LOGS: &str = "fleet";
const SIGNER_WORDS: &str = " namespaces=\"git\" ";
const OF_THE_STATE: [&str; 8] = [
    "json",
    "lock",
    "undo",
    "verified",
    "upstream",
    "secrets",
    "trust",
    "interfaces",
];

pub struct Setup<'a> {
    pub ctx: Ctx<'a>,
    pub project: Option<String>,
}

pub struct Known<'a> {
    pub setups: Vec<Setup<'a>>,
    pub noted: BTreeSet<PathBuf>,
    pub whole: bool,
    pub strangers: BTreeSet<PathBuf>,
    pub doubtful: Option<PathBuf>,
}

fn open<'a>(sys: &'a dyn System, wanted: &Wanted, repo: Option<PathBuf>) -> Result<Ctx<'a>> {
    let (name, explicit) = chosen_machine(sys, wanted.machine.clone())?;
    let (machine, state) = (Some(name), wanted.state.clone());
    let loaded = Ctx::load_with(sys, repo.clone(), machine.clone(), state.clone(), true);
    let mut ctx = match loaded {
        Ok(ctx) => ctx,
        Err(_) => Ctx::without_config(sys, repo, machine, state)?,
    };
    ctx.machine_explicit = explicit;
    ctx.interactive = wanted.interactive;
    ctx.terminal = wanted.terminal;
    Ok(ctx)
}

fn place(ctx: &Ctx) -> PathBuf {
    placed(ctx.sys, &ctx.state_path)
}

fn placed(sys: &dyn System, state: &Path) -> PathBuf {
    let path = agent::absolute(state);
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => sys.resolve(folder).join(name),
        _ => path,
    }
}

impl<'a> Setup<'a> {
    fn of(ctx: Ctx<'a>) -> Setup<'a> {
        let listed = projects::listed(ctx.sys).unwrap_or_default();
        let repo = ctx.sys.resolve(&ctx.repo);
        let project = listed
            .into_iter()
            .find(|(_, folder)| ctx.sys.resolve(folder) == repo)
            .map(|(name, _)| name);
        Setup { ctx, project }
    }

    fn noted(&self) -> bool {
        self.project.is_some() || !jobs(self, false).is_empty() || !own_files(&self.ctx).is_empty()
    }

    fn left_something(&self) -> bool {
        self.noted() || hook_of(&self.ctx).is_some()
    }

    fn at(&self) -> PathBuf {
        self.ctx.sys.resolve(&self.ctx.repo)
    }

    pub fn shown(&self) -> String {
        ui::tilde(&self.ctx.home, &self.ctx.repo)
    }
}

fn everything<'a>(sys: &'a dyn System, wanted: &Wanted) -> Result<Vec<Ctx<'a>>> {
    let usual = open(sys, wanted, wanted.repo.clone())?;
    let own = |repo: &Path| Wanted {
        state: Some(own_state_path(sys, repo)),
        repo: None,
        ..wanted.clone()
    };
    let plain = open(sys, &own(&usual.repo), Some(usual.repo.clone()))?;
    let mut all: Vec<Ctx<'a>> = Vec::new();
    all.extend(agent::under_other_states(&plain));
    all.extend(agent::without_a_repository(&plain));
    all.extend(agent::for_another_repository(&plain));
    let usual_place = sys.home().join(".config/heimr/repo");
    let there = sys.exists(&usual_place.join(CONFIG_FILE));
    let places = there.then_some(usual_place);
    for repo in projects::listed(sys)?.into_values().chain(places) {
        all.push(open(sys, &own(&repo), Some(repo))?);
    }
    for (repo, state) in authorized::setups_in(sys, &folder(&sys.home())) {
        let one = Wanted {
            state: Some(state),
            ..own(&repo)
        };
        all.push(open(sys, &one, Some(repo))?);
    }
    all.insert(0, usual);
    Ok(all)
}

fn refuse_the_notes_of_another(all: &[Ctx]) -> Result<()> {
    let Some((usual, others)) = all.split_first() else {
        return Ok(());
    };
    let folder = |ctx: &Ctx| ctx.sys.resolve(&ctx.repo);
    let same = |ctx: &&Ctx| place(ctx) == place(usual) && folder(ctx) != folder(usual);
    let Some(other) = others.iter().find(same) else {
        return Ok(());
    };
    let shown = |path: &Path| ui::tilde(&usual.home, path);
    Err(ui::wrong_use(format!(
        "{} holds the notes of the repository in {}, so nothing was changed\nleave out --state and HEIMR_STATE, and heimr takes the notes of {}",
        shown(&usual.state_path),
        shown(&other.repo),
        shown(&usual.repo)
    )))
}

fn doubtful(all: &[Ctx], wanted: &Wanted) -> Option<PathBuf> {
    let (usual, others) = all.split_first()?;
    let given = wanted.state.as_ref()?;
    let (sys, at) = (usual.sys, place(usual));
    let own = at == placed(sys, &own_state_path(sys, &usual.repo))
        || others.iter().any(|ctx| place(ctx) == at);
    let shared = at.parent() == Some(sys.resolve(&folder(&usual.home)).as_path());
    let odd = wanted.state_by_the_shell || shared;
    (!own && odd && sys.exists(given)).then(|| given.clone())
}

pub fn known<'a>(sys: &'a dyn System, wanted: &Wanted) -> Result<Known<'a>> {
    let mut setups: Vec<Setup> = Vec::new();
    let all = everything(sys, wanted)?;
    refuse_the_notes_of_another(&all)?;
    let doubtful = doubtful(&all, wanted);
    for mut ctx in all {
        ctx.interactive = wanted.interactive;
        ctx.terminal = wanted.terminal;
        if !setups.iter().any(|s| place(&s.ctx) == place(&ctx)) {
            setups.push(Setup::of(ctx));
        }
    }
    let own = sys.resolve(&setups[0].ctx.repo);
    let named = wanted.named() && !wanted.all;
    if named && !sys.exists(&setups[0].ctx.config_path()) && !setups[0].left_something() {
        return Err(ui::not_found(format!(
            "heimr has nothing on this Mac for {}",
            setups[0].shown()
        )));
    }
    let mut first = true;
    setups.retain(|s| std::mem::take(&mut first) || s.left_something());
    if setups.len() > 1 && !named && !setups[0].left_something() {
        setups.remove(0);
    }
    let noted = setups.iter().filter(|s| s.noted()).map(Setup::at).collect();
    let whole = wanted.all || setups.iter().all(|s| sys.resolve(&s.ctx.repo) == own) || {
        let repos: BTreeSet<PathBuf> = setups.iter().map(|s| sys.resolve(&s.ctx.repo)).collect();
        !named && repos.len() == 1
    };
    if !whole && !named {
        return Err(several(&setups));
    }
    let strangers = strangers(sys, &setups);
    let whole = whole && (wanted.all || wanted.repo.is_none() || strangers.is_empty());
    if !whole {
        setups.retain(|s| sys.resolve(&s.ctx.repo) == own);
    }
    Ok(Known {
        setups,
        noted,
        whole,
        strangers,
        doubtful,
    })
}

fn strangers(sys: &dyn System, setups: &[Setup]) -> BTreeSet<PathBuf> {
    let home = folder(&sys.home());
    let mut marks: BTreeSet<String> = listed(sys, &home)
        .iter()
        .filter_map(|p| own_mark(p))
        .collect();
    for setup in setups {
        let usual = own_state_path(sys, &setup.ctx.repo);
        for state in [place(&setup.ctx), placed(sys, &usual), usual] {
            if let Some(mark) = own_mark(&state) {
                marks.remove(&mark);
            }
        }
    }
    let known = |state: &PathBuf| {
        let mut places = setups.iter().map(|s| place(&s.ctx));
        places.any(|at| at == placed(sys, state))
    };
    let folders = state_folders(sys).into_iter();
    let states = folders.flat_map(|folder| states_in(sys, &folder));
    let unknown = states.filter(|state| !known(state));
    let marked = marks.iter().map(|m| home.join(format!("state{m}.json")));
    let all = marked.chain(unknown);
    all.map(|state| state::lock_path(&state)).collect()
}

fn states_in(sys: &dyn System, folder: &Path) -> Vec<PathBuf> {
    let mut held = listed(sys, folder);
    held.retain(|p| p.extension().is_some_and(|e| e == "json") && has_keys(sys, p, &STATE_KEYS));
    held
}

pub fn holds_a_state(sys: &dyn System, folder: &Path) -> bool {
    !states_in(sys, folder).is_empty()
}

fn holds_only_a_state(sys: &dyn System, folder: &Path) -> bool {
    let home = sys.home();
    let states = states_in(sys, folder);
    let names: BTreeSet<String> = states
        .iter()
        .flat_map(|state| written_names(state, &home))
        .collect();
    let noted = |path: &PathBuf| {
        let name = file_name(path);
        let own = names.contains(&name) || is_unfinished(&name);
        own && !is_odd_folder(sys, path)
    };
    !states.is_empty() && !sys.is_symlink(folder) && listed(sys, folder).iter().all(noted)
}

pub fn state_folders(sys: &dyn System) -> Vec<PathBuf> {
    let mut folders = listed(sys, &folder(&sys.home()));
    folders.retain(|path| holds_only_a_state(sys, path));
    folders
}

fn own_mark(path: &Path) -> Option<String> {
    let name = file_name(path);
    let stem = name.split_once('.').map_or(name.as_str(), |(stem, _)| stem);
    let (_, mark) = stem.split_at_checked(stem.len().checked_sub(9)?)?;
    let noted = || names_beside(Path::new(&format!("state{mark}.json"))).contains(&name);
    (hashed(mark) && !name.ends_with(".lock") && noted()).then(|| mark.to_string())
}

fn several(setups: &[Setup]) -> anyhow::Error {
    let mut names: Vec<String> = Vec::new();
    for setup in setups {
        let shown = match &setup.project {
            Some(name) => format!("{name} in {}", setup.shown()),
            None => setup.shown(),
        };
        if !names.contains(&shown) {
            names.push(shown);
        }
    }
    let one = setups
        .iter()
        .find_map(|s| s.project.as_deref())
        .map_or("--repo <folder>".to_string(), |name| {
            format!("--project {}", crate::output::shell_quote(name))
        });
    ui::wrong_use(format!(
        "heimr manages several repositories on this Mac: {}\n`heimr {one} uninstall` takes one of them out, `heimr uninstall --all-projects` all",
        names.join(", ")
    ))
}

pub struct Job {
    pub what: &'static str,
    pub path: PathBuf,
}

pub fn jobs(setup: &Setup, whole: bool) -> Vec<Job> {
    let ctx = &setup.ctx;
    let mine = |path: &Path| {
        ctx.sys.exists(path)
            && match agent::owner(ctx, path) {
                Some(agent::Owner::Here) => true,
                None => whole,
                Some(_) => false,
            }
    };
    let mut out = Vec::new();
    let mut add = |what, path: PathBuf| {
        if mine(&path) {
            out.push(Job { what, path });
        }
    };
    add("the agent", agent::plist_path(ctx));
    add("the job that looks for requests", remote::poll_plist(ctx));
    if background::other_account(ctx).is_none() {
        add(
            "the background agent, which needs administrator rights",
            background::plist_path(),
        );
    }
    out
}

pub fn hook_of(ctx: &Ctx) -> Option<PathBuf> {
    let file = hook::path(ctx.sys, &ctx.repo).ok()?;
    let ours = matches!(hook::state(ctx.sys, &file), Ok(hook::HookState::Ours));
    ours.then_some(file)
}

fn other_worktrees(known: &Known, ctx: &Ctx) -> Option<Vec<PathBuf>> {
    let ask = |args: &[&str]| {
        let out = remote::git(ctx, args).ok().filter(|o| o.ok());
        out.map(|o| o.stdout_str().trim_end().to_string())
    };
    let within = ask(&["rev-parse", "--show-prefix"])?;
    let all = ask(&["worktree", "list", "--porcelain"])?;
    let going = |repo: &PathBuf| {
        let mut setups = known.setups.iter();
        setups.any(|s| s.at() == ctx.sys.resolve(repo))
    };
    let trees = all
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|tree| Path::new(tree).join(&within).components().collect())
        .filter(|repo: &PathBuf| ctx.sys.exists(&repo.join(CONFIG_FILE)) && !going(repo));
    Some(trees.collect())
}

pub fn worktree_with_the_hook(known: &Known, ctx: &Ctx) -> Option<PathBuf> {
    if known.whole {
        return None;
    }
    let noted = |repo: &PathBuf| {
        known.noted.contains(&ctx.sys.resolve(repo))
            || ctx.sys.exists(&own_state_path(ctx.sys, repo))
    };
    other_worktrees(known, ctx)?.into_iter().find(noted)
}

pub fn worktrees_without_the_hook(known: &Known, ctx: &Ctx) -> Vec<PathBuf> {
    other_worktrees(known, ctx).unwrap_or_default()
}

pub fn hook_that_calls(ctx: &Ctx) -> Option<PathBuf> {
    let file = hook::path(ctx.sys, &ctx.repo).ok()?;
    let bytes = ctx.sys.read(&file).ok().flatten()?;
    let calls = hook::calls_heimr(&String::from_utf8_lossy(&bytes));
    (calls && hook_of(ctx).is_none()).then_some(file)
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn mark_of(state: &Path) -> (String, String) {
    let stem = state
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mark = stem.strip_prefix("state").unwrap_or_default().to_string();
    (stem, mark)
}

pub fn listed(sys: &dyn System, folder: &Path) -> Vec<PathBuf> {
    if !sys.is_dir(folder) {
        return Vec::new();
    }
    sys.list_dir(folder).unwrap_or_default()
}

fn names_beside(state: &Path) -> Vec<String> {
    let (stem, mark) = mark_of(state);
    let mut names: Vec<String> = Vec::new();
    for (stem, _) in JSON_STEMS {
        let path = remote::beside(state, stem);
        names.extend([file_name(&path), file_name(&path.with_extension("tmp"))]);
    }
    let kinds = OF_THE_STATE.iter().chain(&["json.tmp", DAMAGED_SECRETS]);
    names.extend(kinds.map(|kind| format!("{stem}.{kind}")));
    for key in KEY_STEMS {
        names.push(format!("{key}{mark}"));
        names.push(format!("{key}{mark}.pub"));
    }
    names.push(format!("{}{mark}", SIGNER_FILES[0]));
    for lock in ["direct-door", "direct-request", "fleet", "rollout"] {
        names.push(format!("{lock}{mark}.lock"));
    }
    names
}

fn written_names(state: &Path, home: &Path) -> Vec<String> {
    let mut names = names_beside(state);
    if state.parent() != Some(folder(home).as_path()) {
        names.extend(RELEASE_SIGNERS.map(String::from));
    }
    names
}

fn hashed(mark: &str) -> bool {
    let digits = mark.strip_prefix('-').unwrap_or_default();
    digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_marked(name: &str, mark: &str) -> bool {
    let rest = name.split_once(mark).map(|(_, rest)| rest);
    hashed(mark) && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

pub fn files_beside(ctx: &Ctx) -> Vec<PathBuf> {
    let (_, mark) = mark_of(&ctx.state_path);
    let names = written_names(&ctx.state_path, &ctx.home);
    let folder = ctx.state_path.parent().map(Path::to_path_buf);
    let mut files = listed(ctx.sys, &folder.unwrap_or_default());
    files.retain(|p| {
        let name = file_name(p);
        *p == ctx.state_path || names.contains(&name) || is_marked(&name, &mark)
    });
    files
}

fn has_keys(sys: &dyn System, path: &Path, keys: &[&str]) -> bool {
    let bytes = sys.read(path).ok().flatten().unwrap_or_default();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let one = match &value {
        serde_json::Value::Array(all) => all.first(),
        one => Some(one),
    };
    one.is_some_and(|one| keys.iter().all(|key| one.get(key).is_some()))
}

fn names_a_run_of_heimr(sys: &dyn System, lock: &Path) -> bool {
    let bytes = sys.read(lock).ok().flatten().unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let mut words = text.split_whitespace();
    let process = words.next().is_some_and(|pid| pid.parse::<u32>().is_ok());
    process && words.next() == Some("heimr")
}

fn written_by_heimr(ctx: &Ctx, path: &Path) -> bool {
    let (sys, name) = (ctx.sys, file_name(path));
    let (_, mark) = mark_of(&ctx.state_path);
    if hashed(&mark) || ctx.state_path.parent() == Some(folder(&ctx.home).as_path()) {
        return true;
    }
    if path == ctx.state_path {
        return has_keys(sys, path, &STATE_KEYS);
    }
    let stem = |(stem, _): &&(&str, &[&str])| {
        let own = remote::beside_state(ctx, stem);
        [own.with_extension("tmp"), own].contains(&path.to_path_buf())
    };
    if let Some((_, keys)) = JSON_STEMS.iter().find(stem) {
        return has_keys(sys, path, keys);
    }
    if SIGNER_FILES.iter().any(|stem| name.starts_with(stem)) {
        let bytes = sys.read(path).ok().flatten().unwrap_or_default();
        return String::from_utf8_lossy(&bytes).contains(SIGNER_WORDS);
    }
    let locked = path == state::lock_path(&ctx.state_path) && names_a_run_of_heimr(sys, path);
    locked || is_key(path) || has_keys(sys, &ctx.state_path, &STATE_KEYS)
}

pub fn own_files(ctx: &Ctx) -> Vec<PathBuf> {
    let mut files = files_beside(ctx);
    files.retain(|path| written_by_heimr(ctx, path));
    files
}

pub fn not_written_by_heimr(ctx: &Ctx) -> Vec<String> {
    let mut files = files_beside(ctx);
    files.retain(|path| !written_by_heimr(ctx, path));
    files.iter().map(|path| file_name(path)).collect()
}

pub fn has_a_grant(ctx: &Ctx) -> bool {
    own_files(ctx).contains(&remote::grant_path(ctx))
}

pub fn folder(home: &Path) -> PathBuf {
    home.join("Library/Application Support/heimr")
}

pub fn logs(home: &Path) -> PathBuf {
    home.join("Library/Logs/heimr")
}

#[derive(Default)]
pub struct Files {
    pub trash: Vec<PathBuf>,
    pub secrets: Vec<PathBuf>,
    pub logs: Vec<PathBuf>,
    pub odd_keys: Vec<PathBuf>,
    pub odd_folders: Vec<PathBuf>,
    pub hosts: Option<PathBuf>,
}

fn is_key(path: &Path) -> bool {
    let name = file_name(path);
    KEY_STEMS.iter().any(|stem| name.starts_with(stem))
}

fn logs_of(ctx: &Ctx) -> Vec<PathBuf> {
    let (_, mark) = mark_of(&ctx.state_path);
    let mut logs = listed(ctx.sys, &agent::log_dir(ctx));
    logs.retain(|p| !mark.is_empty() && file_name(p).contains(&mark));
    let sent = fleet::log_path(ctx, "x").parent().map(Path::to_path_buf);
    logs.extend(sent.filter(|p| ctx.sys.is_dir(p)));
    logs
}

fn holds_a_repo(sys: &dyn System, known: &Known, path: &Path) -> bool {
    let at = sys.resolve(path);
    let mut repos = known.setups.iter().map(|s| sys.resolve(&s.ctx.repo));
    repos.any(|repo| repo.starts_with(&at))
}

fn is_a_repo(sys: &dyn System, known: &Known, folder: &Path) -> bool {
    let at = sys.resolve(folder);
    let mut setups = known.setups.iter();
    setups.any(|s| sys.resolve(&s.ctx.repo) == at)
}

fn named_like_a_note(path: &Path) -> bool {
    let name = file_name(path);
    let mut shared = RELEASE_SIGNERS.iter().chain(&PROJECT_LIST);
    own_mark(path).is_some() || shared.any(|own| *own == name)
}

fn is_a_report(sys: &dyn System, path: &Path) -> bool {
    let name = file_name(path);
    let between = name.strip_prefix("report");
    let mark = between.and_then(|rest| rest.strip_suffix(".json"));
    mark.is_some_and(|mark| mark.is_empty() || hashed(mark) || has_keys(sys, path, &REPORT_KEYS))
}

pub fn is_unknown(sys: &dyn System, path: &Path) -> bool {
    let (name, home) = (file_name(path), sys.home());
    if is_unfinished(&name) {
        return false;
    }
    if path.parent() == Some(logs(&home).as_path()) {
        let log = LOG_KINDS.iter().any(|kind| name.ends_with(kind));
        return !log && name != SENT_LOGS && !is_a_report(sys, path);
    }
    let own = folder(&home);
    if path.parent() != Some(own.as_path()) || named_like_a_note(path) {
        return false;
    }
    let mut states = states_in(sys, &own);
    states.push(own.join("state.json"));
    !states.iter().any(|s| names_beside(s).contains(&name))
}

pub fn noted_in(sys: &dyn System, known: &Known, folder: &Path) -> Vec<PathBuf> {
    let is_a_repo = is_a_repo(sys, known, folder);
    let mut notes = listed(sys, folder);
    if !is_a_repo {
        let mut apart = state_folders(sys);
        apart.retain(|p| p.parent() == Some(folder));
        notes.extend(apart.iter().flat_map(|p| listed(sys, p)));
    }
    notes.retain(|p| {
        let kept = is_a_repo && !named_like_a_note(p);
        !kept && !is_odd_folder(sys, p) && !holds_a_repo(sys, known, p)
    });
    notes
}

fn odd_folders(sys: &dyn System, known: &Known, folder: &Path) -> Vec<PathBuf> {
    let mut odd = listed(sys, folder);
    let whole = is_a_repo(sys, known, folder);
    odd.retain(|p| {
        let of_a_state = holds_only_a_state(sys, p);
        !whole && !of_a_state && is_odd_folder(sys, p) && !holds_a_repo(sys, known, p)
    });
    odd
}

fn holds_a_config(sys: &dyn System, folder: &Path) -> bool {
    let files = sys.list_files(folder).unwrap_or_default();
    files.iter().any(|file| file.ends_with(CONFIG_FILE))
}

fn is_odd_folder(sys: &dyn System, path: &Path) -> bool {
    let name = file_name(path);
    let made = match path.parent() == Some(logs(&sys.home()).as_path()) {
        true => name == SENT_LOGS,
        false => {
            let of_the_state =
                || name.starts_with("state") || journal::holds_only_records(sys, path);
            name.ends_with(".undo") && of_the_state()
        }
    };
    sys.is_dir(path) && (!made || holds_a_config(sys, path))
}

pub fn files(sys: &dyn System, known: &Known, keys: &[OwnKey]) -> Files {
    let home = sys.home();
    let mut found = Files::default();
    let own = known.setups.iter().flat_map(|s| own_files(&s.ctx));
    let (kept, mut all): (Vec<PathBuf>, Vec<PathBuf>) =
        own.partition(|p| sys.is_dir(p) && holds_a_config(sys, p));
    if known.whole {
        for own in [folder(&home), logs(&home)] {
            found.odd_folders.extend(odd_folders(sys, known, &own));
        }
        found.odd_folders.retain(|p| !all.contains(p));
        all.extend(noted_in(sys, known, &folder(&home)));
        found.logs = noted_in(sys, known, &logs(&home));
        found.hosts = Some(home.join(power::UNLOCK_HOSTS)).filter(|p| sys.exists(p));
    }
    for setup in &known.setups {
        if !known.whole {
            found.logs.extend(logs_of(&setup.ctx));
        }
    }
    let kept = kept.into_iter().filter(|p| !holds_a_repo(sys, known, p));
    found.odd_folders.extend(kept);
    found.odd_folders.sort();
    found.odd_folders.dedup();
    all.retain(|p| !holds_a_repo(sys, known, p));
    found.logs.retain(|p| !holds_a_repo(sys, known, p));
    all.sort();
    all.dedup();
    for path in all {
        let name = file_name(&path);
        let private = name.strip_suffix(".pub").unwrap_or(&name);
        let proven = keys.iter().any(|k| k.path == path.with_file_name(private));
        if name.ends_with(".lock") || proven {
            continue;
        }
        if is_key(&path) {
            found.odd_keys.push(path);
        } else if name.ends_with(".secrets") || name.ends_with(DAMAGED_SECRETS) {
            found.secrets.push(path);
        } else {
            found.trash.push(path);
        }
    }
    found
}

pub fn keys(sys: &dyn System, known: &Known) -> Vec<OwnKey> {
    let mut out: Vec<OwnKey> = Vec::new();
    for setup in &known.setups {
        out.extend(own_keys::beside_the_state(&setup.ctx));
    }
    if known.whole {
        out.extend(own_keys::in_folder(sys, &folder(&sys.home())));
        let apart = state_folders(sys).into_iter();
        out.extend(apart.flat_map(|p| own_keys::in_folder(sys, &p)));
        out.extend(own_keys::for_the_fleet(sys));
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

pub fn open_work(ctx: &Ctx) -> Option<String> {
    if !repo::is_git(ctx.sys, &ctx.repo) {
        return Some("it is no Git repository, so this folder is the only copy".into());
    }
    let lines = |args: &[&str]| {
        let out = remote::git(ctx, args).ok().filter(|o| o.ok());
        out.map(|o| o.stdout_str().lines().map(String::from).collect::<Vec<_>>())
    };
    if lines(&["remote"]).is_some_and(|r| r.is_empty()) {
        return Some("it has no remote, so this folder is the only copy".into());
    }
    let mut parts = Vec::new();
    let files = |list: Vec<String>| crate::output::n(list.len(), "file", "files");
    match lines(&["status", "--porcelain", "--untracked-files=all"]) {
        None => return Some("Git could not determine whether all of it is pushed".into()),
        Some(changed) if !changed.is_empty() => {
            parts.push(format!("{} not committed", files(changed)))
        }
        Some(_) => {}
    }
    let ahead = lines(&["rev-list", "--branches", "HEAD", "--not", "--remotes"]);
    if let Some(ahead) = ahead.filter(|l| !l.is_empty()) {
        let commits = crate::output::n(ahead.len(), "commit", "commits");
        parts.push(format!("{commits} not pushed"));
    }
    let stashed = lines(&["stash", "list"]).filter(|l| !l.is_empty());
    if stashed.is_some() {
        parts.push("changes in git stash".into());
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

pub fn controlled(ctx: &Ctx) -> Vec<String> {
    remote::load_fleet(ctx).trusted.into_keys().collect()
}

pub fn direct_lines(ctx: &Ctx) -> usize {
    authorized::known(ctx).map_or(0, |lines| lines.iter().filter(|l| l.there).count())
}

pub fn still_open(ctx: &Ctx) -> bool {
    if !own_files(ctx).contains(&remote::beside_state(ctx, "remote-direct")) {
        return false;
    }
    authorized::known(ctx).map_or(true, |lines| {
        lines.iter().any(|l| l.there || !l.others.is_empty())
    })
}

pub fn locks(ctx: &Ctx) -> Vec<PathBuf> {
    let mut files = own_files(ctx);
    files.retain(|p| p.extension().is_some_and(|e| e == "lock"));
    files
}

pub fn has_a_journal(ctx: &Ctx) -> bool {
    !journal::runs(ctx).0.is_empty()
}
