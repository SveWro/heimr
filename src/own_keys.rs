use crate::agent;
use crate::ctx::Ctx;
use crate::remote::{self, Key};
use crate::system::System;
use crate::{projects, ui};
use anyhow::{bail, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const FLEET_KEY: &str = ".ssh/heimr-fleet";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Report,
    Agent,
    Direct,
    Fleet,
}

impl Purpose {
    fn word(self) -> &'static str {
        match self {
            Purpose::Report => "report",
            Purpose::Agent => "agent",
            Purpose::Direct => "direct",
            Purpose::Fleet => "fleet",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Purpose::Report => "signs the reports of this Mac",
            Purpose::Agent => "opens the repository for the agent",
            Purpose::Direct => "sends direct requests to other Macs",
            Purpose::Fleet => "signs requests to other Macs",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnKey {
    pub purpose: Purpose,
    pub path: PathBuf,
    pub key: Key,
}

fn public(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.pub", path.to_string_lossy()))
}

fn proven(sys: &dyn System, purpose: Purpose, path: PathBuf) -> Option<OwnKey> {
    if sys.is_symlink(&path) || sys.is_symlink(&public(&path)) {
        return None;
    }
    let line = sys.read(&public(&path)).ok().flatten()?;
    let key = remote::parse_key(String::from_utf8_lossy(&line).trim()).ok()?;
    let made = format!("heimr {} ", purpose.word());
    key.comment
        .starts_with(&made)
        .then_some(OwnKey { purpose, path, key })
}

pub fn beside_the_state(ctx: &Ctx) -> Vec<OwnKey> {
    [
        (Purpose::Report, remote::report_key_path(ctx)),
        (Purpose::Agent, agent::git_key_path(ctx)),
        (Purpose::Direct, remote::direct::key_path(ctx)),
    ]
    .into_iter()
    .filter_map(|(purpose, path)| proven(ctx.sys, purpose, path))
    .collect()
}

pub fn in_folder(sys: &dyn System, folder: &Path) -> Vec<OwnKey> {
    let named = |path: &PathBuf| {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let name = name.strip_suffix(".pub")?;
        let purpose = [
            (Purpose::Report, "remote-key"),
            (Purpose::Agent, "agent-git-key"),
            (Purpose::Direct, "direct-key"),
        ]
        .into_iter()
        .find(|(_, stem)| name.starts_with(stem))?
        .0;
        proven(sys, purpose, path.with_file_name(name))
    };
    if !sys.is_dir(folder) {
        return Vec::new();
    }
    let files = sys.list_dir(folder).unwrap_or_default();
    files.iter().filter_map(named).collect()
}

pub fn for_the_fleet(sys: &dyn System) -> Option<OwnKey> {
    proven(sys, Purpose::Fleet, sys.home().join(FLEET_KEY))
}

fn signing_values(sys: &dyn System, repos: &[PathBuf]) -> Vec<String> {
    let listed = projects::listed(sys).unwrap_or_default();
    let usual = sys.home().join(".config/heimr/repo");
    let all = repos.iter().cloned().chain(listed.into_values());
    let mut values = BTreeSet::new();
    let mut take = |args: &[&str]| {
        let answer = sys.run("git", args).ok().filter(|o| o.ok());
        let text = answer.map(|o| o.stdout_str());
        values.extend(text.iter().flat_map(|t| t.lines()).map(String::from));
    };
    let repos: BTreeSet<PathBuf> = all.chain([usual]).filter(|r| sys.is_dir(r)).collect();
    for repo in repos {
        let at = repo.to_string_lossy();
        take(&["-C", &at, "config", "--get-all", "user.signingkey"]);
    }
    take(&["config", "--global", "--get-all", "user.signingkey"]);
    values.into_iter().collect()
}

fn names_key(sys: &dyn System, value: &str, key: &OwnKey) -> bool {
    let value = value.trim();
    let file = value.strip_suffix(".pub").unwrap_or(value);
    let file = match file.strip_prefix("~/") {
        Some(rest) => sys.home().join(rest),
        None => PathBuf::from(file),
    };
    let holds = |text: &str| text.contains(&key.key.blob);
    let line = sys.read(&public(&file)).ok().flatten();
    holds(value)
        || sys.resolve(&file) == sys.resolve(&key.path)
        || line.is_some_and(|l| holds(&String::from_utf8_lossy(&l)))
}

pub fn apart(sys: &dyn System, repos: &[PathBuf], keys: Vec<OwnKey>) -> (Vec<OwnKey>, Vec<OwnKey>) {
    if keys.is_empty() {
        return Default::default();
    }
    let values = signing_values(sys, repos);
    let signs = |key: &OwnKey| values.iter().any(|value| names_key(sys, value, key));
    keys.into_iter().partition(signs)
}

impl OwnKey {
    pub fn kept_for_signing(&self, home: &Path) -> String {
        format!(
            "{} remains, because Git signs the commits of a repository here with it",
            ui::tilde(home, &self.path)
        )
    }

    pub fn shown(&self, home: &Path) -> String {
        format!(
            "{} is deleted, it {}",
            ui::tilde(home, &self.path),
            self.about()
        )
    }

    pub fn described(&self, home: &Path) -> String {
        format!("{}, which {}", ui::tilde(home, &self.path), self.about())
    }

    fn about(&self) -> String {
        let meaning = self.purpose.meaning();
        format!("{meaning}, {}", remote::fingerprint(&self.key))
    }

    pub fn delete(&self, sys: &dyn System) -> Result<()> {
        sys.remove(&self.path)?;
        if sys.exists(&self.path) {
            bail!("{} is still there", ui::tilde(&sys.home(), &self.path));
        }
        sys.remove(&public(&self.path))?;
        Ok(())
    }
}

pub fn no_longer_for_git(ctx: &Ctx, gone: &OwnKey) -> Result<()> {
    let mut policy = agent::load_policy(ctx)?;
    let used = policy.git_key.as_deref().map(|k| ctx.expand_home(k));
    if used.as_deref() == Some(gone.path.as_path()) {
        policy.git_key = None;
        agent::save_policy(ctx, &policy)?;
    }
    Ok(())
}

pub fn tell_deploy_key(ctx: &Ctx, key: &OwnKey) {
    let place = crate::setup::noted_key_place(ctx);
    tell_public_half(key, &place.words);
    place.tell_doubt();
}

pub fn tell_kept_deploy_key(ctx: &Ctx, key: &OwnKey) {
    let place = crate::setup::noted_key_place(ctx);
    ui::note(&format!(
        "the public half of {} is the deploy key {:?} {}; delete it there too once the key has been removed",
        ui::tilde(&ctx.home, &key.path),
        key.key.comment,
        place.words
    ));
    place.tell_doubt();
}

pub fn tell_stray_deploy_key(key: &OwnKey) {
    let place = "in the settings of its repository, which heimr does not know on this Mac";
    tell_public_half(key, place);
}

fn tell_public_half(key: &OwnKey, place: &str) {
    ui::note(&format!(
        "its public half may still be a deploy key on the Git host; if it is and no other Mac uses the key as well, delete {:?} with the fingerprint {} {place}",
        key.key.comment,
        remote::fingerprint(&key.key)
    ));
}
