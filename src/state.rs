use crate::areas::files::sha256;
use crate::system::System;
use crate::unicode::composed;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Last {
    pub value: String,
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub after: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub knows: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsettled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mac: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    named: Vec<Named>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    renames_without_files: BTreeSet<String>,
    #[serde(default)]
    entries: BTreeMap<String, Last>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    captured: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    known_as: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    taken_back: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    copied: BTreeMap<String, String>,
}

fn compose_files<V>(kept: &mut BTreeMap<String, V>) {
    let is_old = |key: &String| key.starts_with("files/") && composed(key) != *key;
    let old: Vec<String> = kept.keys().filter(|key| is_old(key)).cloned().collect();
    for key in old {
        if let Some(value) = kept.remove(&key) {
            kept.entry(composed(&key)).or_insert(value);
        }
    }
}

impl StateFile {
    fn read(bytes: &[u8]) -> serde_json::Result<StateFile> {
        let mut data: StateFile = serde_json::from_slice(bytes)?;
        compose_files(&mut data.entries);
        for kept in [&mut data.captured, &mut data.known_as, &mut data.taken_back] {
            compose_files(kept);
        }
        data.record_owner();
        Ok(data)
    }

    fn record_owner(&mut self) {
        let Some(owner) = &self.machine else {
            return;
        };
        if self.named.iter().all(|one| one.name != *owner) {
            self.named.push(Named {
                name: owner.clone(),
                ..Named::default()
            });
        }
    }

    fn has_no_name(&self) -> bool {
        self.machine.is_none() && self.named.is_empty() && !self.entries.is_empty()
    }

    fn same_at(&self, other: &StateFile, key: &str) -> bool {
        self.entries.get(key) == other.entries.get(key)
            && self.captured.get(key) == other.captured.get(key)
            && self.known_as.get(key) == other.known_as.get(key)
            && self.taken_back.get(key) == other.taken_back.get(key)
            && self.copied.get(key) == other.copied.get(key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    Always,
    WhenFree,
    Never,
}

#[derive(Debug, Clone)]
pub struct Reader {
    pub machine: String,
    pub earlier: Option<String>,
    pub set_up: Option<Named>,
    pub only_reads: bool,
    pub claim: Claim,
}

pub struct State {
    path: PathBuf,
    data: StateFile,
    dirty: BTreeSet<String>,
    gone: BTreeSet<String>,
    marked: BTreeSet<String>,
    unlocked: Option<StateFile>,
    reader: Option<Reader>,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn lock_path(state: &Path) -> PathBuf {
    state.with_extension("lock")
}

fn write_to(sys: &dyn System, path: &Path, data: &StateFile) -> Result<()> {
    let text = serde_json::to_vec_pretty(data)?;
    let path = sys.resolve(path);
    let tmp = path.with_extension("json.tmp");
    sys.write(&tmp, &text, Some(0o600))?;
    sys.rename(&tmp, &path)
}

impl State {
    pub fn load(sys: &dyn System, path: &Path) -> Result<State> {
        let data = match sys.read(path)? {
            Some(bytes) => StateFile::read(&bytes)
                .with_context(|| {
                    format!(
                        "cannot parse state file {}; it only records what heimr last saw in sync, so it can be deleted, and heimr then treats every difference as new until that difference is applied or captured",
                        path.display()
                    )
                })?,
            None => StateFile::default(),
        };
        Ok(State {
            data,
            ..State::empty(path)
        })
    }

    pub fn empty(path: &Path) -> State {
        State {
            path: path.to_path_buf(),
            data: StateFile::default(),
            dirty: BTreeSet::new(),
            gone: BTreeSet::new(),
            marked: BTreeSet::new(),
            unlocked: None,
            reader: None,
        }
    }

    pub fn read_as(&mut self, reader: Reader) {
        self.reader = Some(reader);
    }

    pub fn owner(&self) -> Option<&str> {
        self.data.machine.as_deref()
    }

    pub fn keeps_out(&self) -> bool {
        self.keeps_out_of(&self.data)
    }

    fn keeps_out_of(&self, data: &StateFile) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        let compares = reader.only_reads && reader.claim != Claim::Always;
        match &data.machine {
            Some(owner) if owner == &reader.machine => false,
            Some(_) if data.machine == reader.earlier => false,
            Some(_) => reader.only_reads || reader.claim != Claim::Always,
            None => compares || reader.claim == Claim::Never,
        }
    }

    pub fn load_as_owner(sys: &dyn System, path: &Path, reader: Reader) -> Result<State> {
        let mut state = State::load(sys, path)?;
        state.read_as(reader);
        Ok(state)
    }

    pub fn named(&self) -> &[Named] {
        &self.data.named
    }

    pub fn named_since(&self, name: &str) -> Vec<Named> {
        let mut data = self.data.clone();
        if data.has_no_name() {
            data.machine = Some(name.to_string());
            data.record_owner();
        }
        data.named
    }

    pub fn mac(&self) -> Option<&str> {
        self.data.mac.as_deref()
    }

    pub fn settle_mac(sys: &dyn System, path: &Path) -> Result<()> {
        let mut state = State::load(sys, path)?;
        let here = sys.hardware_id();
        if here.is_none() || here == state.data.mac {
            return Ok(());
        }
        state.data.mac = here;
        write_to(sys, path, &state.data)
    }

    pub fn note_mac(sys: &dyn System, path: &Path, name: &str) -> Result<()> {
        let mut state = State::load(sys, path)?;
        state.data.machine.get_or_insert_with(|| name.to_string());
        state.data.mac = sys.hardware_id().or(state.data.mac);
        write_to(sys, path, &state.data)
    }

    pub fn take_name(sys: &dyn System, path: &Path, named: Vec<Named>) -> Result<()> {
        let mut state = State::load(sys, path)?;
        state.data.mac = sys.hardware_id().or(state.data.mac);
        state.data.machine = named.last().map(|last| last.name.clone());
        state.data.named = named;
        write_to(sys, path, &state.data)
    }

    pub fn note_names(sys: &dyn System, path: &Path, named: Vec<Named>) -> Result<()> {
        let mut state = State::load(sys, path)?;
        state.data.named = named;
        write_to(sys, path, &state.data)
    }

    pub fn has_no_files_since(&self, rename: &str) -> bool {
        self.data.renames_without_files.contains(rename)
    }

    pub fn note_without_files(sys: &dyn System, path: &Path, ids: BTreeSet<String>) -> Result<()> {
        let mut state = State::load(sys, path)?;
        if ids.is_subset(&state.data.renames_without_files) {
            return Ok(());
        }
        state.data.renames_without_files.extend(ids);
        write_to(sys, path, &state.data)
    }

    fn sign(&self, current: &mut StateFile, is_older: bool) {
        if let Some(reader) = &self.reader {
            let is_new = !is_older && current.machine.is_none() && current.named.is_empty();
            let is_other = current
                .machine
                .as_ref()
                .is_some_and(|m| *m != reader.machine);
            let set_up = reader.set_up.iter();
            let fits = |one: &&Named| is_new || (is_other && !one.after.is_empty());
            current.named.extend(set_up.filter(fits).cloned());
            current.machine = Some(reader.machine.clone());
            current.record_owner();
        }
    }

    pub fn load_unlocked(sys: &dyn System, path: &Path) -> Result<State> {
        let mut state = State::load(sys, path)?;
        state.unlocked = Some(state.data.clone());
        Ok(state)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.data.entries.get(key).map(|l| l.value.as_str())
    }

    pub fn stamp(&self, key: &str) -> Option<String> {
        let last = self.data.entries.get(key).map(|l| (&l.value, l.at));
        let captured = self.data.captured.get(key);
        if last.is_none() && captured.is_none() {
            return None;
        }
        Some(sha256(format!("{last:?} {captured:?}").as_bytes()))
    }

    pub fn captured(&self, key: &str) -> Option<&str> {
        self.data.captured.get(key).map(String::as_str)
    }

    pub fn captured_keys(&self) -> Vec<String> {
        self.data.captured.keys().cloned().collect()
    }

    pub fn last_seen(&self, key: &str, repo: &str) -> Option<&str> {
        self.captured(key)
            .filter(|c| *c == repo)
            .or_else(|| self.get(key))
    }

    pub fn taken_back(&self, key: &str) -> Option<&str> {
        self.data.taken_back.get(key).map(String::as_str)
    }

    pub fn take_back(&mut self, key: &str, wrote: String) {
        if let Some(last) = self.captured(key).map(String::from) {
            self.set(key, last);
        }
        self.data.taken_back.insert(key.to_string(), wrote);
        self.marked.insert(key.to_string());
    }

    pub fn decide(&mut self, key: &str) {
        if self.data.taken_back.remove(key).is_some() {
            self.marked.insert(key.to_string());
        }
    }

    pub fn mark_captured(&mut self, key: &str, value: String) {
        self.data.captured.insert(key.to_string(), value);
        self.marked.insert(key.to_string());
    }

    pub fn drop_captured(&mut self, key: &str) {
        if self.data.captured.remove(key).is_some() {
            self.marked.insert(key.to_string());
        }
    }

    pub fn copied(&self, key: &str) -> Option<&str> {
        self.data.copied.get(key).map(String::as_str)
    }

    pub fn mark_copied(&mut self, key: &str, value: String) {
        self.data.copied.insert(key.to_string(), value);
        self.marked.insert(key.to_string());
    }

    fn drop_copied(&mut self, key: &str) {
        if self.data.copied.remove(key).is_some() {
            self.marked.insert(key.to_string());
        }
    }

    pub fn known_as(&self, key: &str) -> Option<&str> {
        self.data.known_as.get(key).map(String::as_str)
    }

    pub fn know_as(&mut self, key: &str, name: Option<&str>) {
        if self.known_as(key) == name {
            return;
        }
        match name {
            Some(name) => self.data.known_as.insert(key.to_string(), name.to_string()),
            None => self.data.known_as.remove(key),
        };
        self.marked.insert(key.to_string());
    }

    pub fn set(&mut self, key: &str, value: String) {
        self.drop_captured(key);
        self.decide(key);
        let text = |value: &str| value.split(' ').next().map(String::from);
        if self.copied(key).and_then(text) != text(&value) {
            self.drop_copied(key);
        }
        self.data
            .entries
            .insert(key.to_string(), Last { value, at: now() });
        self.gone.remove(key);
        self.dirty.insert(key.to_string());
    }

    pub fn forget(&mut self, key: &str) {
        self.know_as(key, None);
        self.set_aside(key);
    }

    pub fn set_aside(&mut self, key: &str) {
        self.drop_captured(key);
        self.drop_copied(key);
        self.decide(key);
        if self.data.entries.remove(key).is_some() {
            self.dirty.remove(key);
            self.gone.insert(key.to_string());
        }
    }

    pub fn keep_only(
        &mut self,
        keys: &std::collections::HashSet<String>,
        spared: &[String],
    ) -> usize {
        let mut stale = self.keys();
        stale.retain(|k| !keys.contains(k) && !spared.iter().any(|p| k.starts_with(p.as_str())));
        for key in &stale {
            self.forget(key);
        }
        stale.len()
    }

    pub fn keys(&self) -> BTreeSet<String> {
        let data = &self.data;
        data.entries
            .keys()
            .chain(data.captured.keys())
            .chain(data.known_as.keys())
            .chain(data.taken_back.keys())
            .chain(data.copied.keys())
            .cloned()
            .collect()
    }

    pub fn knows(&self, key: &str) -> bool {
        self.data.entries.contains_key(key)
            || self.data.captured.contains_key(key)
            || self.data.known_as.contains_key(key)
            || self.data.taken_back.contains_key(key)
            || self.data.copied.contains_key(key)
    }

    pub fn len(&self) -> usize {
        self.data.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.entries.is_empty()
    }

    pub fn save(&mut self, sys: &dyn System) -> Result<()> {
        let unchanged = self.dirty.is_empty() && self.gone.is_empty() && self.marked.is_empty();
        if unchanged || self.keeps_out() {
            return Ok(());
        }
        if self.unlocked.is_none() {
            return self.store(sys);
        }
        let Ok(Some(_lock)) = sys.try_lock(&lock_path(&self.path)) else {
            return Ok(());
        };
        if let Err(e) = self.store(sys) {
            crate::ui::warn(&format!("what is in sync could not be remembered: {e:#}"));
        }
        Ok(())
    }

    fn store(&mut self, sys: &dyn System) -> Result<()> {
        let mut current: StateFile = match sys.read(&self.path)? {
            Some(bytes) => StateFile::read(&bytes).with_context(|| {
                format!(
                    "cannot parse state file {}, so heimr left it unchanged; it only records what heimr last saw in sync, so it can be deleted",
                    self.path.display()
                )
            })?,
            None => StateFile::default(),
        };
        let is_older = current.has_no_name();
        if let Some(loaded) = &self.unlocked {
            if self.keeps_out_of(&current) {
                return Ok(());
            }
            let same = |key: &String| current.same_at(loaded, key);
            self.dirty.retain(same);
            self.gone.retain(same);
            self.marked.retain(same);
        }
        for key in &self.dirty {
            if let Some(last) = self.data.entries.get(key) {
                current.entries.insert(key.clone(), last.clone());
            }
        }
        for key in &self.gone {
            current.entries.remove(key);
        }
        for key in &self.marked {
            match self.data.captured.get(key) {
                Some(value) => current.captured.insert(key.clone(), value.clone()),
                None => current.captured.remove(key),
            };
            match self.data.known_as.get(key) {
                Some(name) => current.known_as.insert(key.clone(), name.clone()),
                None => current.known_as.remove(key),
            };
            match self.data.taken_back.get(key) {
                Some(wrote) => current.taken_back.insert(key.clone(), wrote.clone()),
                None => current.taken_back.remove(key),
            };
            match self.data.copied.get(key) {
                Some(value) => current.copied.insert(key.clone(), value.clone()),
                None => current.copied.remove(key),
            };
        }
        self.sign(&mut current, is_older);
        write_to(sys, &self.path, &current)?;
        if self.unlocked.is_some() {
            self.unlocked = Some(current.clone());
        }
        self.data = current;
        self.dirty.clear();
        self.gone.clear();
        self.marked.clear();
        Ok(())
    }
}
