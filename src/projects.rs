use crate::config::Config;
use crate::ctx::{machine_in, resolve_repo, CONFIG_FILE};
use crate::output::shell_quote;
use crate::system::{Lock, System};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use crate::update_base::{self, Assigned, Options};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SINCE: &str = "0.4.0";
const LOCK_TRIES: usize = 50;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Listed {
    #[serde(default)]
    projects: BTreeMap<String, PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    bases: BTreeMap<String, PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
enum Role {
    Controls,
    Managed,
    Everyone,
    Unlisted,
    Gone,
    Broken(String),
}

pub struct Add<'a> {
    pub path: &'a str,
    pub name: Option<&'a str>,
    pub control: bool,
    pub machine: Option<String>,
    pub interactive: bool,
}

pub fn list_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/heimr/projects.json")
}

fn load(sys: &dyn System) -> Result<Listed> {
    let path = list_path(&sys.home());
    let Some(bytes) = sys.read(&path)? else {
        return Ok(Listed::default());
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        anyhow::anyhow!(
            "the list of projects {} is damaged: {e}\nmove this file to the Trash, and heimr starts an empty list; `heimr projects add <folder>` puts each repository back on it",
            ui::tilde(&sys.home(), &path)
        )
    })
}

pub(crate) fn listed(sys: &dyn System) -> Result<BTreeMap<String, PathBuf>> {
    Ok(load(sys)?.projects)
}

pub(crate) fn none_listed() -> i32 {
    ui::hint("heimr projects add <folder>", "lists a repository");
    ui::done(Mark::Skip, "No projects are listed on this Mac.");
    0
}

fn save(sys: &dyn System, listed: &Listed) -> Result<()> {
    let path = list_path(&sys.home());
    let tmp = path.with_extension("json.tmp");
    sys.write(&tmp, &serde_json::to_vec_pretty(listed)?, Some(0o600))?;
    sys.rename(&tmp, &path)
}

fn lock(sys: &dyn System) -> Result<Lock> {
    let path = list_path(&sys.home()).with_extension("lock");
    for _ in 0..LOCK_TRIES {
        if let Some(lock) = sys.try_lock(&path)? {
            return Ok(lock);
        }
        sys.pause(100);
    }
    bail!("another heimr is changing the list of projects; try again when it is done")
}

fn known(listed: &Listed) -> String {
    if listed.projects.is_empty() {
        return "no projects are listed on this Mac; heimr projects add lists one".into();
    }
    let names: Vec<&str> = listed.projects.keys().map(String::as_str).collect();
    format!("this Mac knows {}", names.join(", "))
}

fn unknown(listed: &Listed, name: &str) -> String {
    format!(
        "there is no project {}; {}",
        shell_quote(name),
        known(listed)
    )
}

fn folder_of<'a>(listed: &'a Listed, name: &str) -> Result<&'a PathBuf> {
    listed
        .projects
        .get(name)
        .ok_or_else(|| ui::not_found(unknown(listed, name)))
}

pub fn path_of(sys: &dyn System, name: &str) -> Result<PathBuf> {
    let listed = load(sys)?;
    let Some(repo) = listed.projects.get(name) else {
        return Err(ui::wrong_use(unknown(&listed, name)));
    };
    if !sys.exists(&repo.join(CONFIG_FILE)) {
        bail!(
            "the project {name} has no {CONFIG_FILE} in {} any more\nif the folder has moved, run `heimr projects remove {name}` and add it again at its new place",
            ui::tilde(&sys.home(), repo)
        );
    }
    Ok(repo.clone())
}

pub fn current(sys: &dyn System, named: Option<&str>, repo: Option<PathBuf>) -> Option<String> {
    if let Some(name) = named {
        return Some(name.to_string());
    }
    let listed = load(sys).ok()?;
    if listed.projects.is_empty() {
        return None;
    }
    let repo = sys.resolve(&resolve_repo(sys, repo, &sys.home()).ok()?);
    listed
        .projects
        .into_iter()
        .find(|(_, path)| sys.resolve(path) == repo)
        .map(|(name, _)| name)
}

fn role(sys: &dyn System, repo: &Path, machine: &str) -> Role {
    let text = match crate::ctx::read_config(sys, repo) {
        Ok(Some(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        Ok(None) => return Role::Gone,
        Err(e) => return Role::Broken(format!("{e:#}")),
    };
    let config = match Config::parse(&text) {
        Ok(c) => c,
        Err(e) => return Role::Broken(format!("{e:#}")),
    };
    if config.controls(machine) {
        Role::Controls
    } else if config.machine_names().is_empty() {
        Role::Everyone
    } else if config.root.machine.contains_key(machine) {
        Role::Managed
    } else {
        Role::Unlisted
    }
}

fn fits(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn usable_name(listed: &Listed, repo: &Path, name: Option<&str>) -> Result<String> {
    if name.is_none() {
        if let Some((same, _)) = listed.projects.iter().find(|(_, p)| p.as_path() == repo) {
            return Ok(same.clone());
        }
    }
    let folder = repo
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let chosen = name.unwrap_or(&folder);
    if fits(chosen) {
        return Ok(chosen.to_string());
    }
    Err(ui::wrong_use(format!(
        "{chosen:?} does not work as the name of a project; --name takes letters, digits, -, _ and ., and starts with a letter or digit"
    )))
}

fn is_listed(sys: &dyn System, listed: &Listed, name: &str, repo: &Path) -> Result<bool> {
    if let Some((other, _)) = listed
        .projects
        .iter()
        .find(|(n, p)| n.as_str() != name && p.as_path() == repo)
    {
        return Err(ui::wrong_use(format!(
            "{} is already the project {other}; heimr projects remove {other} frees it for another name",
            repo.display()
        )));
    }
    let alike = |(n, _): &(&String, &PathBuf)| n.to_lowercase() == name.to_lowercase();
    let taken = listed.projects.get_key_value(name);
    match taken.or_else(|| listed.projects.iter().find(alike)) {
        Some((_, path)) if path.as_path() == repo => Ok(true),
        Some((other, path)) if !sys.exists(&path.join(CONFIG_FILE)) => Err(ui::wrong_use(format!(
            "{other} is still listed in {}, which has no {CONFIG_FILE} any more; heimr projects remove {other} frees the name",
            path.display()
        ))),
        Some((other, path)) => Err(ui::wrong_use(format!(
            "{other} is already the project in {}; --name gives this one another name",
            path.display()
        ))),
        None => Ok(false),
    }
}

fn write_control(sys: &dyn System, repo: &Path, machine: &str) -> Result<()> {
    let path = sys.resolve(&repo.join(CONFIG_FILE));
    let bytes = sys
        .read(&path)?
        .with_context(|| format!("{CONFIG_FILE} vanished"))?;
    let before = String::from_utf8(bytes)?;
    let mut doc: toml_edit::DocumentMut = before
        .parse()
        .with_context(|| format!("cannot parse {CONFIG_FILE} for editing"))?;
    let table = tomlutil::layer_table_mut(&mut doc, &Layer::Machine(machine.to_string()), true)
        .with_context(|| {
            format!(
                "in {CONFIG_FILE}, heimr cannot open the table {section}",
                section = crate::tomlutil::machine_header(machine)
            )
        })?;
    tomlutil::put(table, "control", toml_edit::value(true));
    let text = tomlutil::written(&before, &doc);
    if !Config::parse(&text)?.controls(machine) {
        bail!("{CONFIG_FILE} does not take control = true for {machine}; nothing was written");
    }
    let tmp = path.with_extension("toml.tmp");
    let mode = sys.mode_of(&path).map(|m| m & 0o777);
    sys.write(&tmp, text.as_bytes(), mode)?;
    sys.rename(&tmp, &path)
}

fn wants_control(sys: &dyn System, add: &Add, role: &Role, machine: &str) -> Result<bool> {
    if add.control {
        if *role == Role::Everyone {
            bail!(
                "{CONFIG_FILE} has no [machine] sections, so a first one for {machine} would leave the other Macs without theirs; add a section for each of them first"
            );
        }
        return Ok(*role != Role::Controls);
    }
    if *role != Role::Unlisted || !add.interactive {
        return Ok(false);
    }
    ui::note(&format!(
        "{machine} has no section in this repository. With control = true in one, heimr changes only the other Macs from here. They then need heimr {SINCE} or later."
    ));
    let answer = sys.ask(
        &format!(
            "Add {section} with control = true? y yes, n no",
            section = crate::tomlutil::machine_header(machine)
        ),
        "no",
    )?;
    Ok(answer.is_some_and(|a| ui::is_yes(&a)))
}

fn usual_place(sys: &dyn System) -> PathBuf {
    sys.resolve(&sys.home().join(".config/heimr/repo"))
}

fn also_managing(sys: &dyn System, listed: &Listed, repo: &Path, machine: &str) -> Vec<String> {
    let own = usual_place(sys);
    let mut places: Vec<(String, PathBuf)> = listed
        .projects
        .iter()
        .map(|(n, p)| (n.clone(), p.clone()))
        .collect();
    if !places.iter().any(|(_, p)| *p == own) {
        places.push((ui::tilde(&sys.home(), &own), own));
    }
    places
        .into_iter()
        .filter(|(_, p)| p.as_path() != repo)
        .filter(|(_, p)| matches!(role(sys, p, machine), Role::Managed | Role::Everyone))
        .map(|(n, _)| n)
        .collect()
}

fn explain(sys: &dyn System, listed: &Listed, repo: &Path, machine: &str, add: &Add) {
    let name = add
        .name
        .map(|n| format!(" --name {}", shell_quote(n)))
        .unwrap_or_default();
    let again = format!(
        "heimr projects add {}{name} --control",
        shell_quote(add.path)
    );
    match role(sys, repo, machine) {
        Role::Unlisted => ui::hint(
            &again,
            &format!("keeps heimr from ever changing {machine} from there"),
        ),
        Role::Managed | Role::Everyone => {
            let others = also_managing(sys, listed, repo, machine);
            if !others.is_empty() {
                ui::warn(&format!(
                    "{machine} is also managed by {}; two repositories that change the same Mac overwrite each other, and control = true in one of them prevents that",
                    others.join(", ")
                ));
            }
        }
        _ => {}
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Naming {
    pub name: String,
    pub command: String,
}

pub(crate) fn with_state(sys: &dyn System, state: &Path) -> Option<Naming> {
    let its = |repo: &Path| crate::ctx::own_state_path(sys, repo) == state;
    let listed = load(sys).unwrap_or_default().projects;
    let named = listed.into_iter().find(|(_, repo)| its(repo));
    if let Some((name, _)) = named {
        let command = format!("heimr --project {}", shell_quote(&name));
        return Some(Naming { name, command });
    }
    let own = Some(usual_place(sys)).filter(|own| its(own))?;
    let command = format!("heimr --repo {}", shell_quote(&own.to_string_lossy()));
    let name = format!("in {}", ui::tilde(&sys.home(), &own));
    Some(Naming { name, command })
}

pub fn naming(sys: &dyn System, machine: &str, except: &Path) -> Vec<Naming> {
    let except = sys.resolve(except);
    let own = usual_place(sys);
    let listed = load(sys).unwrap_or_default().projects;
    let own_is_listed = listed.values().any(|repo| sys.resolve(repo) == own);
    let mut places: Vec<(Naming, PathBuf)> = listed
        .into_iter()
        .map(|(name, repo)| {
            let command = format!("heimr --project {}", shell_quote(&name));
            (Naming { name, command }, repo)
        })
        .collect();
    if !own_is_listed {
        let command = format!("heimr --repo {}", shell_quote(&own.to_string_lossy()));
        let name = ui::tilde(&sys.home(), &own);
        places.push((Naming { name, command }, own));
    }
    places
        .into_iter()
        .filter(|(_, repo)| sys.resolve(repo) != except)
        .filter(|(_, repo)| matches!(role(sys, repo, machine), Role::Managed | Role::Controls))
        .map(|(naming, _)| naming)
        .collect()
}

fn rename_free(listed: &Listed, repo: &Path, new: &str) -> Result<()> {
    if !fits(new) {
        return Err(ui::wrong_use(format!(
            "{new:?} does not work as the name of a project; a name has only letters, digits, -, _ and ., and starts with a letter or digit"
        )));
    }
    let taken = listed.projects.iter().find(|(name, path)| {
        name.as_str() == new
            || (name.to_lowercase() == new.to_lowercase() && path.as_path() != repo)
    });
    if let Some((name, path)) = taken {
        return Err(ui::wrong_use(format!(
            "{name} is already the project in {}",
            path.display()
        )));
    }
    Ok(())
}

pub fn rename(sys: &dyn System, old: &str, new: &str) -> Result<i32> {
    let _lock = lock(sys)?;
    let mut listed = load(sys)?;
    let repo = folder_of(&listed, old)?.clone();
    if old == new {
        ui::done(Mark::Skip, &format!("The project is already called {new}."));
        return Ok(0);
    }
    rename_free(&listed, &repo, new)?;
    listed.projects.remove(old);
    listed.projects.insert(new.to_string(), repo);
    if let Some(base) = listed.bases.remove(old) {
        listed.bases.insert(new.to_string(), base);
    }
    save(sys, &listed)?;
    ui::hint(
        &format!("heimr --project {} status", shell_quote(new)),
        "reaches it by the new name",
    );
    ui::done(Mark::Ok, &format!("The project {old} is called {new} now."));
    Ok(0)
}

pub fn add(sys: &dyn System, add: &Add) -> Result<i32> {
    let repo = sys.resolve(Path::new(add.path));
    let listed = load(sys)?;
    let (machine, _) = machine_in(sys, (&repo, None), add.machine.clone())?;
    let found = role(sys, &repo, &machine);
    match &found {
        Role::Gone => bail!(
            "{} has no {CONFIG_FILE}; heimr projects add takes the folder of a repository that is already on this Mac",
            repo.display()
        ),
        Role::Broken(why) => bail!("{why}"),
        _ => {}
    }
    let name = usable_name(&listed, &repo, add.name)?;
    is_listed(sys, &listed, &name, &repo)?;
    let controls = wants_control(sys, add, &found, &machine)?;
    let lock = lock(sys)?;
    let mut listed = load(sys)?;
    let before = is_listed(sys, &listed, &name, &repo)?;
    if controls {
        write_control(sys, &repo, &machine)?;
        ui::mark(
            Mark::Ok,
            &format!(
                "{section} in {CONFIG_FILE} has control = true",
                section = crate::tomlutil::machine_header(&machine)
            ),
        );
    }
    if !before {
        listed.projects.insert(name.clone(), repo.clone());
        save(sys, &listed)?;
    }
    drop(lock);
    if controls {
        ui::hint(
            &format!("heimr --project {name} commit --push"),
            &format!("publishes it; every Mac there needs heimr {SINCE} or later"),
        );
    } else {
        explain(sys, &listed, &repo, &machine, add);
    }
    ui::hint(
        &format!("heimr --project {name} fleet status"),
        "shows its Macs",
    );
    ui::done(
        Mark::Ok,
        &format!(
            "{name} is {} {}.",
            if before { "already" } else { "now" },
            ui::tilde(&sys.home(), &repo)
        ),
    );
    Ok(0)
}

pub fn list(sys: &dyn System, machine: Option<String>) -> Result<i32> {
    let listed = load(sys)?;
    if listed.projects.is_empty() {
        return Ok(none_listed());
    }
    let mut t = ui::Table::new(&["project", "repository", "this mac", "base"]);
    let (mut notes, mut behind) = (Vec::new(), Vec::new());
    for (name, repo) in &listed.projects {
        let (machine, _) = machine_in(sys, (repo, None), machine.clone())?;
        let role = role(sys, repo, &machine);
        let base = match role {
            Role::Gone => update_base::nowhere(),
            _ => update_base::stand(sys, repo, listed.bases.get(name).map(PathBuf::as_path)),
        };
        notes.extend(base.note.map(|why| format!("{name}: {why}")));
        if base.behind {
            behind.push(shell_quote(name));
        }
        let here = match role {
            Role::Controls => "only controls",
            Role::Managed | Role::Everyone => "is managed",
            Role::Unlisted => "has no section",
            Role::Gone => "folder no longer exists",
            Role::Broken(_) => "heimr.toml does not load",
        };
        t.row(vec![
            name.clone(),
            ui::tilde(&sys.home(), repo),
            here.to_string(),
            base.cell,
        ]);
    }
    ui::table(&t);
    if !notes.is_empty() {
        ui::blank();
    }
    for note in &notes {
        ui::note(note);
    }
    if !behind.is_empty() {
        ui::hint(
            &format!("{} {}", crate::base::UPDATE, behind.join(" ")),
            "copies the current base",
        );
    }
    Ok(0)
}

pub(crate) fn take_off(sys: &dyn System, name: &str) -> Result<()> {
    let _lock = lock(sys)?;
    let mut listed = load(sys)?;
    if listed.projects.remove(name).is_some() {
        listed.bases.remove(name);
        save(sys, &listed)?;
    }
    Ok(())
}

pub fn remove(sys: &dyn System, name: &str) -> Result<i32> {
    let _lock = lock(sys)?;
    let mut listed = load(sys)?;
    let Some(repo) = listed.projects.remove(name) else {
        return Err(ui::not_found(unknown(&listed, name)));
    };
    listed.bases.remove(name);
    save(sys, &listed)?;
    ui::done(
        Mark::Ok,
        &format!(
            "{name} has been removed from the list; {} remains unchanged.",
            ui::tilde(&sys.home(), &repo)
        ),
    );
    Ok(0)
}

pub fn set_base(sys: &dyn System, name: &str, folder: &str) -> Result<i32> {
    folder_of(&load(sys)?, name)?;
    let base = sys.resolve(Path::new(folder));
    let shown = ui::tilde(&sys.home(), &base);
    let source = update_base::source(sys, &base)?;
    update_base::known_names(sys, &base, &source.text, &update_base::Homebrew::new())?;
    let _lock = lock(sys)?;
    let mut listed = load(sys)?;
    folder_of(&listed, name)?;
    let same = listed.bases.insert(name.to_string(), base.clone()) == Some(base);
    if !same {
        save(sys, &listed)?;
    }
    ui::hint(
        &format!("{} {}", crate::base::UPDATE, shell_quote(name)),
        &format!(
            "copies commit {} into the project",
            crate::base::short(&source.commit)
        ),
    );
    ui::done(
        Mark::Ok,
        &format!(
            "The base of {name} is {} {shown}.",
            if same { "already" } else { "now" }
        ),
    );
    Ok(0)
}

pub struct NoBase<'a> {
    pub name: &'a str,
    pub yes: bool,
    pub interactive: bool,
}

pub fn drop_base(sys: &dyn System, drop: &NoBase) -> Result<i32> {
    let name = drop.name;
    let listed = load(sys)?;
    let repo = folder_of(&listed, name)?.clone();
    let copied = update_base::has_copy(sys, name, &repo)?;
    if !copied && !listed.bases.contains_key(name) {
        ui::done(Mark::Skip, &format!("{name} has no base."));
        return Ok(0);
    }
    if copied {
        let options = Options {
            yes: drop.yes,
            interactive: drop.interactive,
            again: format!("heimr projects base {} --none", shell_quote(name)),
            state: None,
        };
        if let Some(code) = update_base::remove_copy(sys, name, &repo, &options)? {
            return Ok(code);
        }
    }
    let _lock = lock(sys)?;
    let mut listed = load(sys)?;
    if listed.bases.remove(name).is_some() {
        save(sys, &listed)?;
    }
    ui::done(Mark::Ok, &format!("{name} has no base any more."));
    Ok(0)
}

pub struct Update<'a> {
    pub names: &'a [String],
    pub yes: bool,
    pub interactive: bool,
    pub state: Option<PathBuf>,
}

pub fn update_bases(sys: &dyn System, update: &Update) -> Result<i32> {
    let names = update.names;
    let listed = load(sys)?;
    let mut wanted: Vec<&String> = names.iter().collect();
    if names.is_empty() {
        wanted = listed
            .bases
            .keys()
            .filter(|name| listed.projects.contains_key(*name))
            .collect();
    }
    let mut assigned: Vec<Assigned> = Vec::new();
    for name in wanted {
        let repo = folder_of(&listed, name)?.clone();
        let Some(base) = listed.bases.get(name) else {
            return Err(ui::wrong_use(format!(
                "{name} has no base; heimr projects base {} <folder> gives it one",
                shell_quote(name)
            )));
        };
        if !assigned.iter().any(|a| a.project == *name) {
            assigned.push(Assigned {
                project: name.clone(),
                repo,
                base: base.clone(),
            });
        }
    }
    if assigned.is_empty() {
        ui::hint(
            "heimr projects base <project> <folder>",
            "gives a project a base",
        );
        ui::done(Mark::Skip, "No project on this Mac has a base.");
        return Ok(0);
    }
    let quoted = names.iter().map(|n| format!(" {}", shell_quote(n)));
    let again = format!("{}{}", crate::base::UPDATE, quoted.collect::<String>());
    update_base::update(
        sys,
        &assigned,
        &Options {
            yes: update.yes,
            interactive: update.interactive,
            again,
            state: update.state.clone(),
        },
    )
}
