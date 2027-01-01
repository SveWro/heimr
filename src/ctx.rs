use crate::config::{Config, Desired, Tap};
use crate::machines::{held, local, renames, who};
use crate::state::{Claim, Reader};
use crate::system::System;
use crate::tomlutil::Layer;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toml_edit::DocumentMut;

pub const CONFIG_FILE: &str = "heimr.toml";

const FILE_URL: &str = "file://";

pub fn in_git(rel: &str) -> bool {
    Path::new(rel)
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
}

pub fn safe_rel(rel: &str) -> bool {
    !rel.starts_with('~') && safe_in_home(rel)
}

pub(crate) fn safe_in_home(rel: &str) -> bool {
    !rel.is_empty()
        && !in_git(rel)
        && !rel.starts_with('/')
        && !rel.contains('\0')
        && !Path::new(rel).components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
}

pub fn safe_name(name: &str) -> String {
    let cleaned = name.replace('/', "-");
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "_".to_string()
    } else {
        cleaned
    }
}

pub fn in_home(home: &Path, rest: &str) -> PathBuf {
    home.join(rest.trim_start_matches('/'))
}

pub struct Ctx<'a> {
    pub sys: &'a dyn System,
    pub repo: PathBuf,
    pub config: Config,
    pub desired: Desired,
    pub machine: String,
    pub profiles: Vec<String>,
    pub home: PathBuf,
    pub state_path: PathBuf,
    pub interactive: bool,
    pub terminal: bool,
    pub replace: bool,
    pub no_quit: bool,
    pub new_shell: crate::areas::system::NewShell,
    pub tap: Option<(String, String)>,
    pub machine_explicit: bool,
    pub no_root: bool,
    pub password: Option<String>,
    pub no_session: bool,
    loaded: Mutex<Option<Vec<u8>>>,
    pub(crate) secrets: Mutex<crate::secrets::reader::Known>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

#[derive(Debug)]
pub struct NoRepo(String);

impl std::fmt::Display for NoRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoRepo {}

pub(crate) fn resolve_repo(
    sys: &dyn System,
    repo: Option<PathBuf>,
    home: &Path,
) -> Result<PathBuf> {
    if let Some(r) = repo {
        return Ok(r);
    }
    if let Some(r) = repo_from_the_shell() {
        return Ok(r);
    }
    if let Ok(cwd) = std::env::current_dir() {
        if sys.exists(&cwd.join(CONFIG_FILE)) {
            return Ok(cwd);
        }
    }
    let default = home.join(".config/heimr/repo");
    if sys.exists(&default.join(CONFIG_FILE)) {
        return Ok(default);
    }
    if let Some((dir, why)) = left_without_config(sys, &default) {
        let place = crate::ui::tilde(home, &dir);
        return Err(NoRepo(format!("no {CONFIG_FILE} in {place}\n{why}")).into());
    }
    Err(NoRepo(format!("no repository found: pass --repo, set HEIMR_REPO, or run inside a directory with {CONFIG_FILE}\n`heimr init <git url>` clones one into {}, and `heimr init --new` starts one there", crate::ui::tilde(home, &default))).into())
}

fn left_without_config(sys: &dyn System, default: &Path) -> Option<(PathBuf, String)> {
    here_without_config(sys).or_else(|| {
        let why = crate::repo::no_config_in(sys, default)?;
        Some((default.to_path_buf(), why))
    })
}

fn here_without_config(sys: &dyn System) -> Option<(PathBuf, String)> {
    let here = std::env::current_dir().ok()?;
    if !sys.exists(&here.join(".git")) || sys.exists(&here.join(CONFIG_FILE)) {
        return None;
    }
    crate::repo::no_config_in(sys, &here).map(|why| (here, why))
}

pub fn repo_above_here(sys: &dyn System) -> Option<PathBuf> {
    let nearest = folders_up_to_a_repo(sys).pop()?;
    sys.exists(&nearest.join(CONFIG_FILE)).then_some(nearest)
}

pub(crate) fn folders_up_to_a_repo(sys: &dyn System) -> Vec<PathBuf> {
    let here = std::env::current_dir().unwrap_or_default();
    let mut folders = Vec::new();
    for dir in here.ancestors() {
        folders.push(dir.to_path_buf());
        if sys.exists(&dir.join(CONFIG_FILE)) {
            break;
        }
    }
    folders
}

pub(crate) fn config_text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).with_context(|| format!("{CONFIG_FILE} is not UTF-8"))
}

fn git_folder(sys: &dyn System, repo: &Path) -> PathBuf {
    let place = repo.to_string_lossy();
    let asked = sys.run("git", &["-C", &place, "rev-parse", "--show-toplevel"]);
    let top = asked.ok().filter(|o| o.ok()).map(|o| o.stdout_str());
    let top = top.as_deref().map(|t| t.trim_end_matches('\n'));
    sys.resolve(top.filter(|t| !t.is_empty()).map_or(repo, Path::new))
}

pub(crate) fn read_config(sys: &dyn System, repo: &Path) -> Result<Option<Vec<u8>>> {
    let path = repo.join(CONFIG_FILE);
    if sys.is_symlink(&path) {
        let target = sys.resolve(&path);
        let inside = target
            .strip_prefix(git_folder(sys, repo))
            .is_ok_and(|rel| !in_git(&rel.to_string_lossy()));
        if !inside {
            bail!("{CONFIG_FILE} is a symbolic link that leads out of the repository, and heimr reads nothing there; put a plain file in its place");
        }
    }
    sys.read(&path)
}

fn known_repo(sys: &dyn System, repo: Option<PathBuf>) -> PathBuf {
    let home = sys.home();
    resolve_repo(sys, repo, &home).unwrap_or_else(|_| {
        let default = home.join(".config/heimr/repo");
        left_without_config(sys, &default).map_or(default, |(dir, _)| dir)
    })
}

pub fn typo_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

fn default_state_path(home: &Path, repo: &Path) -> PathBuf {
    let mut h = Sha256::new();
    h.update(repo.to_string_lossy().as_bytes());
    let hex = format!("{:x}", h.finalize());
    home.join("Library/Application Support/heimr")
        .join(format!("state-{}.json", &hex[..8]))
}

pub(crate) fn own_state_path(sys: &dyn System, repo: &Path) -> PathBuf {
    default_state_path(&sys.home(), &sys.resolve(repo))
}

pub(crate) fn other_state(
    sys: &dyn System,
    repo: &Path,
    state: Option<PathBuf>,
) -> Option<PathBuf> {
    let path = state_path_for(sys, state, &sys.home(), repo);
    (path != own_state_path(sys, repo)).then_some(path)
}

pub(crate) fn repo_from_the_shell() -> Option<PathBuf> {
    env("HEIMR_REPO").map(PathBuf::from)
}

pub(crate) fn state_from_the_shell() -> Option<PathBuf> {
    env("HEIMR_STATE").map(PathBuf::from)
}

pub(crate) fn chosen_machine(sys: &dyn System, machine: Option<String>) -> Result<(String, bool)> {
    let chosen = machine.or_else(|| env("HEIMR_MACHINE"));
    let explicit = chosen.is_some();
    let machine = match chosen {
        Some(m) => m,
        None => sys.computer_name()?,
    };
    Ok((machine, explicit))
}

fn known_machine(
    sys: &dyn System,
    machine: Option<String>,
    (repo, state): (&Path, &Path),
    config: Option<&Config>,
) -> Result<(String, bool)> {
    let (name, explicit) = chosen_machine(sys, machine)?;
    if explicit {
        return Ok((name, explicit));
    }
    Ok((found_as(sys, name, (repo, state), config), explicit))
}

fn found_as(
    sys: &dyn System,
    name: String,
    (repo, state): (&Path, &Path),
    config: Option<&Config>,
) -> String {
    let Ok(state) = crate::state::State::load(sys, state) else {
        return name;
    };
    if state.named().is_empty() && state.owner().is_none_or(|owner| owner == name) {
        return name;
    }
    let notes = renames::in_folder(sys, repo);
    let has = |name: &str| config.is_some_and(|c| c.root.machine.contains_key(name));
    let since = who::goes_by(state.named(), &notes, &name)
        .or_else(|| who::goes_on_as(&state, &notes, (&name, &has)));
    since.map_or(name, String::from)
}

pub(crate) fn machine_in(
    sys: &dyn System,
    (repo, state): (&Path, Option<PathBuf>),
    machine: Option<String>,
) -> Result<(String, bool)> {
    let state = state_path_for(sys, state, &sys.home(), repo);
    known_machine(sys, machine, (repo, &state), None)
}

pub(crate) fn state_path_for(
    sys: &dyn System,
    state: Option<PathBuf>,
    home: &Path,
    repo: &Path,
) -> PathBuf {
    match state.or_else(state_from_the_shell) {
        Some(p) => crate::agent::absolute(&p),
        None => default_state_path(home, &sys.resolve(repo)),
    }
}

impl<'a> Ctx<'a> {
    pub fn reader(&self, only_reads: bool) -> Reader {
        let itself = self.sys.computer_name().ok();
        let itself = itself.filter(|name| self.machine_explicit && *name != self.machine);
        let itself = itself.filter(|_| !local::is_for(self, &self.machine));
        Reader {
            machine: self.machine.clone(),
            earlier: local::earlier_owner(self),
            set_up: renames::followed(self)
                .or_else(|| who::set_up_without_doubt(&renames::here(self), &self.machine)),
            only_reads,
            claim: match itself {
                None => Claim::Always,
                Some(name) if self.config.root.machine.contains_key(&name) => Claim::Never,
                Some(_) => Claim::WhenFree,
            },
        }
    }

    pub fn reread(&self) -> Result<Ctx<'a>> {
        let mut fresh = Ctx::load(
            self.sys,
            Some(self.repo.clone()),
            self.machine_explicit.then(|| self.machine.clone()),
            Some(self.state_path.clone()),
        )?;
        fresh.interactive = self.interactive;
        fresh.terminal = self.terminal;
        fresh.replace = self.replace;
        fresh.no_quit = self.no_quit;
        fresh.new_shell = self.new_shell;
        fresh.no_root = self.no_root;
        fresh.password.clone_from(&self.password);
        fresh.no_session = self.no_session;
        Ok(fresh)
    }

    pub fn after_edit(&self) -> Result<Ctx<'a>> {
        self.with_config(self.config.beside(&self.load_doc()?.to_string())?)
    }

    pub(crate) fn with_config(&self, config: Config) -> Result<Ctx<'a>> {
        let config = config.with_files(self.sys, &self.repo);
        let mut desired = config.desired_for(&self.machine)?;
        if let Some(own) = &self.tap {
            add_own_tap(&mut desired, &config, own);
        }
        let mut ctx = Ctx {
            sys: self.sys,
            repo: self.repo.clone(),
            profiles: config.profiles_for(&self.machine),
            config,
            desired,
            machine: self.machine.clone(),
            home: self.home.clone(),
            state_path: self.state_path.clone(),
            password: self.password.clone(),
            tap: self.tap.clone(),
            loaded: Mutex::default(),
            secrets: Mutex::default(),
            ..*self
        };
        crate::copies::add_stored_names(&mut ctx);
        Ok(ctx)
    }

    pub(crate) fn listing_no_packages(&self) -> Ctx<'a> {
        let desired = Desired {
            formulae: Vec::new(),
            casks: Vec::new(),
            appstore: Vec::new(),
            vscode: Vec::new(),
            cargo: Vec::new(),
            go: Vec::new(),
            npm: Vec::new(),
            uv: Vec::new(),
            taps: Vec::new(),
            ..self.desired.clone()
        };
        self.wanting(desired)
    }

    pub(crate) fn ignoring_no_packages(&self) -> Ctx<'a> {
        self.wanting(Desired {
            ignore: Vec::new(),
            ..self.desired.clone()
        })
    }

    fn wanting(&self, desired: Desired) -> Ctx<'a> {
        Ctx {
            sys: self.sys,
            repo: self.repo.clone(),
            profiles: self.profiles.clone(),
            config: self.config.clone(),
            desired,
            machine: self.machine.clone(),
            home: self.home.clone(),
            state_path: self.state_path.clone(),
            password: self.password.clone(),
            tap: self.tap.clone(),
            loaded: Mutex::default(),
            secrets: Mutex::default(),
            ..*self
        }
    }

    pub(crate) fn config_loads(&self) -> bool {
        let loaded = || -> Result<()> {
            let bytes = read_config(self.sys, &self.repo)?.unwrap_or_default();
            let base = crate::base::read(self.sys, &self.repo)?;
            let config = Config::parse(&config_text(bytes)?)?.with_base(base);
            self.with_config(config).map(|_| ())
        };
        self.sys.exists(&self.config_path()) && loaded().is_ok()
    }

    pub fn load(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Result<Self> {
        Self::load_with(sys, repo, machine, state, false)
    }

    pub fn load_with(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
        new_machine_ok: bool,
    ) -> Result<Self> {
        let home = sys.home();
        let repo = resolve_repo(sys, repo, &home)?;
        let bytes = read_config(sys, &repo)?.with_context(|| {
            let why = crate::repo::no_config_in(sys, &repo)
                .map(|why| format!("\n{why}"))
                .unwrap_or_default();
            format!("no {CONFIG_FILE} in {}{why}", repo.display())
        })?;
        let text = config_text(bytes).map_err(|e| crate::repo::not_utf8(sys, &repo, e))?;
        let config = Config::parse(&text)?
            .with_base(crate::base::read(sys, &repo)?)
            .with_files(sys, &repo);
        crate::ui::set_advice(config.root.settings.advice.unwrap_or(true));
        let state_path = state_path_for(sys, state, &home, &repo);
        let (machine, explicit) = known_machine(sys, machine, (&repo, &state_path), Some(&config))?;
        let mut desired = config.desired_for(&machine)?;
        let tap = own_tap(sys, &config, &repo);
        if let Some(own) = &tap {
            add_own_tap(&mut desired, &config, own);
        }
        let profiles = config.profiles_for(&machine);
        let mut ctx = Ctx {
            sys,
            repo,
            config,
            desired,
            machine,
            profiles,
            home,
            state_path,
            interactive: false,
            terminal: false,
            replace: false,
            no_quit: false,
            new_shell: Default::default(),
            machine_explicit: explicit,
            no_root: false,
            password: None,
            no_session: false,
            tap,
            loaded: Mutex::default(),
            secrets: Mutex::default(),
        };
        if ctx.has_no_section() && !(explicit && new_machine_ok) {
            ctx.tell_unknown_machine()?;
        }
        crate::copies::add_stored_names(&mut ctx);
        Ok(ctx)
    }

    fn tell_unknown_machine(&self) -> Result<()> {
        crate::machines::settle_the_name_unless_busy(self);
        let state = crate::state::State::load(self.sys, &self.state_path);
        let held = state.ok().and_then(|s| held(self, &s));
        let held = held.map(|held| held.note());
        if self.machine_explicit {
            let e = self.no_such_section();
            return Err(match held {
                Some(note) => anyhow::anyhow!("{e:#}\n{note}"),
                None => e,
            });
        }
        let machine = &self.machine;
        let way = held.unwrap_or_else(|| {
            format!(
                "`heimr capture --to here` adds one, and after a rename on another Mac `heimr machine rename {} <new name>` follows it here",
                crate::output::quoted_names(&[machine])
            )
        });
        crate::ui::warn(&format!(
            "no {} section in {CONFIG_FILE}; known: {}\nthis Mac uses the shared layer only; {way}",
            crate::tomlutil::machine_header(machine),
            self.config.machine_names().join(", ")
        ));
        Ok(())
    }

    pub fn without_config(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Result<Self> {
        let repo = known_repo(sys, repo);
        Self::from_config(sys, repo, Config::parse("")?, machine, state)
    }

    pub fn with_default_state(sys: &'a dyn System, repo: PathBuf, machine: &str) -> Result<Self> {
        let state = default_state_path(&sys.home(), &sys.resolve(&repo));
        Self::without_config(sys, Some(repo), Some(machine.to_string()), Some(state))
    }

    pub fn from_history(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Option<Self> {
        let repo = known_repo(sys, repo);
        let config = crate::repo::config_before_a_bad_commit(sys, &repo)?;
        Self::from_config(sys, repo, config, machine, state).ok()
    }

    pub fn from_the_last_commit(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Option<Self> {
        let repo = known_repo(sys, repo);
        let config = crate::repo::config_of_the_last_commit(sys, &repo)?;
        Self::from_config(sys, repo, config, machine, state).ok()
    }

    fn from_config(
        sys: &'a dyn System,
        repo: PathBuf,
        config: Config,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Result<Self> {
        let home = sys.home();
        let state_path = state_path_for(sys, state, &home, &repo);
        let (machine, explicit) = known_machine(sys, machine, (&repo, &state_path), Some(&config))?;
        let config = config.with_files(sys, &repo);
        let desired = config.desired_for(&machine)?;
        Ok(Ctx {
            sys,
            tap: own_tap(sys, &config, &repo),
            profiles: config.profiles_for(&machine),
            repo,
            config,
            desired,
            machine,
            home,
            state_path,
            interactive: false,
            terminal: false,
            replace: false,
            no_quit: false,
            new_shell: Default::default(),
            machine_explicit: explicit,
            no_root: false,
            password: None,
            no_session: false,
            loaded: Mutex::default(),
            secrets: Mutex::default(),
        })
    }

    pub fn config_path(&self) -> PathBuf {
        self.repo.join(CONFIG_FILE)
    }

    pub fn load_doc(&self) -> Result<DocumentMut> {
        let bytes = self
            .sys
            .read(&self.config_path())?
            .with_context(|| format!("{CONFIG_FILE} vanished"))?;
        let text = String::from_utf8(bytes)?;
        let doc = text
            .parse::<DocumentMut>()
            .with_context(|| format!("cannot parse {CONFIG_FILE} for editing"))?;
        self.remember_loaded(text.into_bytes());
        Ok(doc)
    }

    fn remember_loaded(&self, bytes: Vec<u8>) {
        *self.loaded.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
    }

    pub fn refuse_if_edited(&self) -> Result<()> {
        let now = self.sys.read(&self.config_path())?;
        let loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.is_some() && *loaded != now {
            bail!("{CONFIG_FILE} changed while this command was running, so heimr did not write it; run the command again");
        }
        Ok(())
    }

    pub fn save_doc(&self, doc: &DocumentMut) -> Result<()> {
        crate::clashes::refuse_new(self, doc)?;
        self.save_as(doc, crate::tomlutil::written)
    }

    pub fn save_renamed(&self, doc: &DocumentMut) -> Result<()> {
        self.save_as(doc, crate::tomlutil::written_renamed)
    }

    fn save_as(&self, doc: &DocumentMut, written: fn(&str, &DocumentMut) -> String) -> Result<()> {
        self.refuse_if_edited()?;
        if let Ok(before) = self.load_doc() {
            crate::edit::loads_for_every_mac(self, &before, doc)?;
        }
        renames::refuse_to_hide(self, doc)?;
        let path = self.sys.resolve(&self.config_path());
        let before = self.sys.read(&path)?.unwrap_or_default();
        let text = written(&String::from_utf8_lossy(&before), doc);
        let tmp = path.with_extension("toml.tmp");
        let mode = self.sys.mode_of(&path).map(|m| m & 0o777);
        self.sys.write(&tmp, text.as_bytes(), mode)?;
        self.sys.rename(&tmp, &path).inspect_err(|_| {
            let _ = self.sys.remove(&tmp);
        })?;
        self.remember_loaded(text.into_bytes());
        Ok(())
    }

    pub fn chain(&self) -> Vec<Layer> {
        self.config
            .over_base(crate::layers::chain(&self.profiles, &self.machine))
    }

    pub fn table<'t>(
        &'t self,
        doc: &'t DocumentMut,
        layer: &Layer,
    ) -> Option<&'t dyn toml_edit::TableLike> {
        self.config.table(doc, layer)
    }

    pub fn own_chain(&self) -> Vec<Layer> {
        let mut own = self.chain();
        own.retain(|l| *l != Layer::Base);
        own
    }

    pub fn other_machines(&self) -> Vec<String> {
        self.config
            .root
            .machine
            .keys()
            .filter(|m| **m != self.machine && !self.config.controls(m))
            .cloned()
            .collect()
    }

    pub fn only_controls(&self) -> bool {
        self.config.controls(&self.machine)
    }

    pub fn controller(&self) -> Option<String> {
        if self.only_controls() {
            return Some(self.machine.clone());
        }
        let at = (self.repo.as_path(), self.state_path.as_path());
        let itself = known_machine(self.sys, None, at, Some(&self.config));
        let computer = self.sys.computer_name().ok();
        let computer = computer.filter(|_| env("HEIMR_MACHINE").is_some());
        [itself.ok().map(|(name, _)| name), computer]
            .into_iter()
            .flatten()
            .find(|name| self.config.controls(name))
    }

    pub fn rank(&self, layer: &Layer) -> Option<usize> {
        crate::layers::rank(&self.chain(), layer)
    }

    pub fn clearable_above(&self, layer: &Layer) -> Vec<Layer> {
        self.above(layer)
            .into_iter()
            .filter(|l| match (l, layer) {
                (Layer::Profile(p), Layer::Profile(q)) => self
                    .config
                    .root
                    .machine
                    .values()
                    .filter(|m| m.profiles.contains(p))
                    .all(|m| m.profiles.contains(q)),
                _ => true,
            })
            .collect()
    }

    pub fn above(&self, layer: &Layer) -> Vec<Layer> {
        crate::layers::above(&self.chain(), layer)
    }

    pub fn below(&self, layer: &Layer) -> Vec<Layer> {
        crate::layers::below(&self.chain(), layer)
    }

    fn named_layer(&self, to: &str) -> Result<(Layer, bool)> {
        if to == "here" && self.only_controls() {
            return Err(crate::ui::wrong_use(format!(
                "the section of {} takes nothing, because it only controls the other Macs; name another layer with --to",
                self.machine
            )));
        }
        let own = Layer::Machine(self.machine.clone());
        let layer = match to {
            "here" => own.clone(),
            _ => Layer::parse(to).map_err(|e| crate::ui::wrong_use(e.to_string()))?,
        };
        if layer == own {
            self.refuse_shared_folder()?;
            return Ok((own, true));
        }
        let known = match &layer {
            Layer::Base => false,
            Layer::Shared => true,
            Layer::Profile(p) => self.config.root.profile.contains_key(p),
            Layer::Machine(m) => self.config.root.machine.contains_key(m),
        };
        Ok((layer, known))
    }

    fn refuse_shared_folder(&self) -> Result<()> {
        let known: Vec<&str> = self
            .config
            .root
            .machine
            .keys()
            .map(String::as_str)
            .collect();
        match crate::names::sharing_folder(&known, &self.machine) {
            Some(known) => bail!(
                "{}\n`export HEIMR_MACHINE={}` uses the section that is there",
                crate::names::folder_is_taken(known, &self.machine),
                crate::output::shell_quote(known)
            ),
            None => Ok(()),
        }
    }

    pub fn has_no_section(&self) -> bool {
        let machines = &self.config.root.machine;
        !machines.is_empty() && !machines.contains_key(&self.machine)
    }

    pub(crate) fn name_for_a_job(&self) -> Option<&str> {
        let own = self.sys.computer_name().ok();
        let found = || self.name_found((&self.repo, &self.state_path));
        let finds_itself =
            own.as_ref() == Some(&self.machine) && found().as_ref() == Some(&self.machine);
        (self.machine_explicit && !finds_itself).then_some(&self.machine)
    }

    pub(crate) fn name_found(&self, at: (&Path, &Path)) -> Option<String> {
        let own = self.sys.computer_name().ok()?;
        Some(found_as(self.sys, own, at, Some(&self.config)))
    }

    pub fn takes_its_name_from_the_repository(&mut self) {
        let loaded = || -> Result<Config> {
            let bytes = read_config(self.sys, &self.repo)?.unwrap_or_default();
            let base = crate::base::read(self.sys, &self.repo)?;
            Ok(Config::parse(&config_text(bytes)?)?.with_base(base))
        };
        let Some(config) = loaded().ok().filter(|_| !self.machine_explicit) else {
            return;
        };
        let at = (self.repo.as_path(), self.state_path.as_path());
        if let Ok((name, _)) = known_machine(self.sys, None, at, Some(&config)) {
            self.machine = name;
        }
    }

    pub fn machine_unknown(&self) -> bool {
        !self.machine_explicit && self.has_no_section()
    }

    pub fn no_such_section(&self) -> anyhow::Error {
        no_such_section(&self.config, &self.machine)
    }

    pub fn waits_for_section(&self) -> bool {
        self.machine_explicit && self.has_no_section()
    }

    pub fn every_layer(&self) -> Vec<Layer> {
        let mut all = vec![Layer::Shared];
        all.extend(self.config.root.profile.keys().cloned().map(Layer::Profile));
        all.extend(self.config.root.machine.keys().cloned().map(Layer::Machine));
        all
    }

    pub fn existing_layer(&self, to: &str) -> Result<Layer> {
        let (layer, known) = self.named_layer(to)?;
        if !known {
            return Err(crate::ui::wrong_use(format!(
                "{} is not in {CONFIG_FILE}; its layers are {}",
                layer.label(),
                self.every_layer()
                    .iter()
                    .map(Layer::label)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        Ok(layer)
    }

    fn announce_new(layer: &Layer) {
        crate::ui::progress(&format!(
            "{} is not in {CONFIG_FILE} yet; a change there creates it",
            layer.label()
        ));
    }

    fn near_layer(&self, layer: &Layer) -> Option<Layer> {
        let near = |name: &str, known: &String| {
            let (a, b) = (name.to_lowercase(), known.to_lowercase());
            a == b || (a.chars().count() >= 3 && typo_distance(&a, &b) <= 1)
        };
        match layer {
            Layer::Base | Layer::Shared => None,
            Layer::Profile(p) => self
                .config
                .root
                .profile
                .keys()
                .find(|k| near(p, k))
                .map(|k| Layer::Profile(k.clone())),
            Layer::Machine(m) => self
                .config
                .root
                .machine
                .keys()
                .find(|k| near(m, k))
                .map(|k| Layer::Machine(k.clone())),
        }
    }

    pub fn layer_from(&self, to: &str) -> Result<Layer> {
        let (layer, known) = self.named_layer(to)?;
        if known {
            return Ok(layer);
        }
        if let Some(near) = self.near_layer(&layer) {
            return Err(crate::ui::wrong_use(format!(
                "{} is not in {CONFIG_FILE}, but {} is; write the name as {CONFIG_FILE} has it, or add a section to {CONFIG_FILE} by hand if a separate layer with this similar name is intended",
                layer.label(),
                near.label()
            )));
        }
        Self::announce_new(&layer);
        Ok(layer)
    }

    pub fn capture_layer(&self, to: &str) -> Result<Layer> {
        let (layer, known) = self.named_layer(to)?;
        if self.rank(&layer).is_some() && !known {
            Self::announce_new(&layer);
        }
        if self.rank(&layer).is_none() {
            bail!(
                "{} does not apply to this Mac ({}), and the values of this Mac only fit into {}. To edit another Mac's layer, use `heimr set`, `heimr add` or `heimr dock` with --to",
                layer.label(),
                self.machine,
                self.own_chain()
                    .iter()
                    .map(|l| l.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Ok(layer)
    }

    pub fn scope(&self, layer: &Layer) -> String {
        match layer {
            Layer::Base | Layer::Shared => "all Macs".into(),
            Layer::Profile(p) => format!("Macs with the profile {p}"),
            Layer::Machine(m) if m == &self.machine => "this Mac only".into(),
            Layer::Machine(m) => format!("{m} only"),
        }
    }

    pub fn is_managed(&self, area: crate::areas::AreaKind) -> bool {
        self.desired
            .manage
            .get(area.name())
            .copied()
            .unwrap_or(true)
    }

    pub fn expand_value(&self, key: &str, v: plist::Value) -> plist::Value {
        let home = self.home.to_string_lossy();
        let within = |s: &str| {
            s.strip_prefix('~')
                .filter(|rest| rest.starts_with('/'))
                .map(|rest| format!("{}{rest}", home.trim_end_matches('/')))
        };
        let shortcut = |s: &str| s == "~/" && key == MENU_SHORTCUTS;
        nested(v, &|s: String| {
            if shortcut(&s) {
                s
            } else if s == "~" {
                home.clone().into_owned()
            } else if let Some(path) = within(&s) {
                path
            } else if let Some(path) = s.strip_prefix(FILE_URL).and_then(within) {
                format!("{FILE_URL}{path}")
            } else {
                s
            }
        })
    }

    pub fn contract_value(&self, key: &str, v: plist::Value) -> plist::Value {
        let h = self.home.to_string_lossy();
        nested(v, &|s: String| match s.strip_prefix(h.as_ref()) {
            Some("") => "~".into(),
            Some("/") if key == MENU_SHORTCUTS => s,
            Some(rest) if rest.starts_with('/') => format!("~{rest}"),
            _ => match s
                .strip_prefix(FILE_URL)
                .and_then(|r| r.strip_prefix(h.as_ref()))
            {
                Some(rest) if rest.starts_with('/') => format!("{FILE_URL}~{rest}"),
                _ => s,
            },
        })
    }

    pub fn expand_home(&self, p: &str) -> PathBuf {
        if p == "~" {
            self.home.clone()
        } else if let Some(rest) = p.strip_prefix("~/") {
            in_home(&self.home, rest)
        } else {
            PathBuf::from(p)
        }
    }
}

fn no_such_section(config: &Config, machine: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "no {section} section in {CONFIG_FILE} (known: {}); check --machine or HEIMR_MACHINE, or add the section first",
        config.machine_names().join(", "),
        section = crate::tomlutil::machine_header(machine)
    )
}

fn own_tap(sys: &dyn System, config: &Config, repo: &Path) -> Option<(String, String)> {
    let t = config.root.tap.as_ref()?;
    let url = match &t.url {
        Some(u) => u.clone(),
        None => top_of(sys, repo).unwrap_or_else(|| repo.to_string_lossy().into_owned()),
    };
    Some((t.name.clone(), url))
}

fn top_of(sys: &dyn System, repo: &Path) -> Option<String> {
    let args = [
        "-C",
        &repo.to_string_lossy(),
        "rev-parse",
        "--show-toplevel",
    ];
    let top = sys.run("git", &args).ok().filter(|o| o.ok())?;
    Some(top.stdout_str().trim().to_string()).filter(|t| !t.is_empty())
}

fn add_own_tap(desired: &mut Desired, config: &Config, (name, url): &(String, String)) {
    let derived = config
        .root
        .tap
        .as_ref()
        .map(|t| t.url.is_none())
        .unwrap_or(false);
    match desired.taps.iter_mut().find(|t| &t.name == name) {
        Some(own) => {
            own.url = Some(url.clone());
            own.trusted = derived;
        }
        None => desired.taps.insert(
            0,
            Tap {
                name: name.clone(),
                url: Some(url.clone()),
                trusted: derived,
            },
        ),
    }
}

const MENU_SHORTCUTS: &str = "NSUserKeyEquivalents";

fn nested(v: plist::Value, each: &dyn Fn(String) -> String) -> plist::Value {
    match v {
        plist::Value::String(s) => plist::Value::String(each(s)),
        plist::Value::Array(items) => {
            plist::Value::Array(items.into_iter().map(|i| nested(i, each)).collect())
        }
        plist::Value::Dictionary(d) => {
            plist::Value::Dictionary(d.into_iter().map(|(k, i)| (k, nested(i, each))).collect())
        }
        other => other,
    }
}
