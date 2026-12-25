use crate::config::{Config, Desired, Tap};
use crate::system::System;
use crate::tomlutil::Layer;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

pub const CONFIG_FILE: &str = "heimr.toml";

const FILE_URL: &str = "file://";

pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.starts_with('~')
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
    pub tap: Option<(String, String)>,
    pub machine_explicit: bool,
    pub no_root: bool,
    pub password: Option<String>,
    pub no_session: bool,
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

fn resolve_repo(sys: &dyn System, repo: Option<PathBuf>, home: &Path) -> Result<PathBuf> {
    if let Some(r) = repo {
        return Ok(r);
    }
    if let Some(r) = env("HEIMR_REPO") {
        return Ok(PathBuf::from(r));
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
    Err(NoRepo(format!("no repository found: pass --repo, set HEIMR_REPO, or run inside a directory with {CONFIG_FILE}\n`heimr init <git url>` clones one into {}, and `heimr init --new` starts one there", crate::ui::tilde(home, &default))).into())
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
        let inside = target.strip_prefix(git_folder(sys, repo)).is_ok_and(|rel| {
            !rel.components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
        });
        if !inside {
            bail!("{CONFIG_FILE} is a symbolic link that leads out of the repository, and heimr reads nothing there; put a plain file in its place");
        }
    }
    sys.read(&path)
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

fn chosen_machine(sys: &dyn System, machine: Option<String>) -> Result<(String, bool)> {
    let chosen = machine.or_else(|| env("HEIMR_MACHINE"));
    let explicit = chosen.is_some();
    let machine = match chosen {
        Some(m) => m,
        None => sys.computer_name()?,
    };
    Ok((machine, explicit))
}

fn state_path_for(sys: &dyn System, state: Option<PathBuf>, home: &Path, repo: &Path) -> PathBuf {
    match state.or_else(|| env("HEIMR_STATE").map(PathBuf::from)) {
        Some(p) => p,
        None => default_state_path(home, &sys.resolve(repo)),
    }
}

impl<'a> Ctx<'a> {
    pub fn reread(&self) -> Result<Ctx<'a>> {
        let mut fresh = Ctx::load(
            self.sys,
            Some(self.repo.clone()),
            Some(self.machine.clone()),
            Some(self.state_path.clone()),
        )?;
        fresh.interactive = self.interactive;
        fresh.terminal = self.terminal;
        fresh.replace = self.replace;
        fresh.no_quit = self.no_quit;
        fresh.machine_explicit = self.machine_explicit;
        fresh.no_root = self.no_root;
        fresh.password.clone_from(&self.password);
        fresh.no_session = self.no_session;
        Ok(fresh)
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
        let bytes = read_config(sys, &repo)?
            .with_context(|| format!("no {CONFIG_FILE} in {}", repo.display()))?;
        let text =
            String::from_utf8(bytes).with_context(|| format!("{CONFIG_FILE} is not UTF-8"))?;
        let config = Config::parse(&text)?;
        crate::ui::set_advice(config.root.settings.advice.unwrap_or(true));
        let (machine, explicit) = chosen_machine(sys, machine)?;
        let mut desired = config.desired_for(&machine)?;
        unknown_machine(&config, &machine, explicit && !new_machine_ok)?;
        let tap = own_tap(sys, &config, &repo)?;
        if let Some(own) = &tap {
            add_own_tap(&mut desired, &config, own);
        }
        let profiles = config.profiles_for(&machine);
        let state_path = state_path_for(sys, state, &home, &repo);
        Ok(Ctx {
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
            machine_explicit: explicit,
            no_root: false,
            password: None,
            no_session: false,
            tap,
        })
    }

    pub fn without_config(
        sys: &'a dyn System,
        repo: Option<PathBuf>,
        machine: Option<String>,
        state: Option<PathBuf>,
    ) -> Result<Self> {
        let home = sys.home();
        let repo =
            resolve_repo(sys, repo, &home).unwrap_or_else(|_| home.join(".config/heimr/repo"));
        let config = Config::parse("")?;
        let (machine, explicit) = chosen_machine(sys, machine)?;
        let desired = config.desired_for(&machine)?;
        let state_path = state_path_for(sys, state, &home, &repo);
        Ok(Ctx {
            sys,
            repo,
            config,
            desired,
            machine,
            profiles: Vec::new(),
            home,
            state_path,
            interactive: false,
            terminal: false,
            replace: false,
            no_quit: false,
            machine_explicit: explicit,
            no_root: false,
            password: None,
            no_session: false,
            tap: None,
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
        text.parse::<DocumentMut>()
            .with_context(|| format!("cannot parse {CONFIG_FILE} for editing"))
    }

    pub fn save_doc(&self, doc: &DocumentMut) -> Result<()> {
        let mut out = doc.clone();
        crate::tomlutil::keep_layer_headers(&mut out);
        let path = self.sys.resolve(&self.config_path());
        let tmp = path.with_extension("toml.tmp");
        let mode = self.sys.mode_of(&path);
        self.sys.write(&tmp, out.to_string().as_bytes(), mode)?;
        self.sys.rename(&tmp, &path)
    }

    pub fn chain(&self) -> Vec<Layer> {
        crate::layers::chain(&self.profiles, &self.machine)
    }

    pub fn other_machines(&self) -> Vec<String> {
        self.config
            .root
            .machine
            .keys()
            .filter(|m| **m != self.machine)
            .cloned()
            .collect()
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
        if to == "here" {
            return Ok((Layer::Machine(self.machine.clone()), true));
        }
        let layer = Layer::parse(to).map_err(|e| crate::ui::wrong_use(e.to_string()))?;
        let known = match &layer {
            Layer::Shared => true,
            Layer::Profile(p) => self.config.root.profile.contains_key(p),
            Layer::Machine(m) => m == &self.machine || self.config.root.machine.contains_key(m),
        };
        Ok((layer, known))
    }

    pub fn machine_unknown(&self) -> bool {
        let machines = &self.config.root.machine;
        !self.machine_explicit && !machines.is_empty() && !machines.contains_key(&self.machine)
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
            Layer::Shared => None,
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
                "{} is not in {CONFIG_FILE}, but {} is; write the name as {CONFIG_FILE} has it, or add a section to {CONFIG_FILE} by hand if you want a separate layer with a name that close",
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
                "{} does not apply to this Mac ({}), so capture cannot write this Mac's state into it, only into {}. To edit another Mac's layer, use `heimr set`, `heimr add` or `heimr dock` with --to",
                layer.label(),
                self.machine,
                self.chain()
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
            Layer::Shared => "all Macs".into(),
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

    pub fn expand_value(&self, v: plist::Value) -> plist::Value {
        nested(v, &|s: String| {
            if s == "~" || s.starts_with("~/") {
                self.expand_home(&s).to_string_lossy().into_owned()
            } else if let Some(rest) = s.strip_prefix(FILE_URL).filter(|r| r.starts_with("~/")) {
                format!("{FILE_URL}{}", self.expand_home(rest).to_string_lossy())
            } else {
                s
            }
        })
    }

    pub fn contract_value(&self, v: plist::Value) -> plist::Value {
        let h = self.home.to_string_lossy();
        nested(v, &|s: String| match s.strip_prefix(h.as_ref()) {
            Some("") => "~".into(),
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
            self.home.join(rest)
        } else {
            PathBuf::from(p)
        }
    }
}

fn unknown_machine(config: &Config, machine: &str, strict: bool) -> Result<()> {
    if config.root.machine.is_empty() || config.root.machine.contains_key(machine) {
        return Ok(());
    }
    if strict {
        bail!(
            "no {section} section in {CONFIG_FILE} (known: {}); check --machine or HEIMR_MACHINE, or add the section first",
            config.machine_names().join(", "), section = crate::tomlutil::machine_header(machine));
    }
    crate::ui::warn(&format!(
        "no {section} section in {CONFIG_FILE}; known: {}\nthis Mac uses the shared layer only; `heimr capture --to here` adds one",
        config.machine_names().join(", "), section = crate::tomlutil::machine_header(machine)));
    Ok(())
}

fn own_tap(sys: &dyn System, config: &Config, repo: &Path) -> Result<Option<(String, String)>> {
    let Some(t) = &config.root.tap else {
        return Ok(None);
    };
    let url = match &t.url {
        Some(u) => u.clone(),
        None => {
            let out = sys.run(
                "git",
                &["-C", &repo.to_string_lossy(), "remote", "get-url", "origin"],
            )?;
            let u = out.stdout_str().trim().to_string();
            if !out.ok() || u.is_empty() {
                bail!(
                    "[tap] has no url and {} has no Git remote named origin",
                    repo.display()
                );
            }
            u
        }
    };
    Ok(Some((t.name.clone(), url)))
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
