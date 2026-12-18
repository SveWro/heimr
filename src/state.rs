use crate::system::System;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Last {
    pub value: String,
    pub at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    #[serde(default)]
    entries: BTreeMap<String, Last>,
}

#[derive(Debug, Clone)]
pub struct Reader {
    pub machine: String,
    pub only_reads: bool,
    pub named_other: bool,
}

pub struct State {
    path: PathBuf,
    data: StateFile,
    dirty: BTreeSet<String>,
    gone: BTreeSet<String>,
    unlocked: bool,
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

impl State {
    pub fn load(sys: &dyn System, path: &Path) -> Result<State> {
        let data = match sys.read(path)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| {
                    format!(
                        "cannot parse state file {}; it only records what heimr last saw in sync, so you can delete it, and heimr then treats every difference as new until you apply or capture it",
                        path.display()
                    )
                })?,
            None => StateFile::default(),
        };
        Ok(State {
            path: path.to_path_buf(),
            data,
            dirty: BTreeSet::new(),
            gone: BTreeSet::new(),
            unlocked: false,
            reader: None,
        })
    }

    pub fn read_as(&mut self, reader: Reader) {
        self.reader = Some(reader);
    }

    pub fn owner(&self) -> Option<&str> {
        self.data.machine.as_deref()
    }

    pub fn keeps_out(&self) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        if !reader.only_reads {
            return false;
        }
        match &self.data.machine {
            Some(owner) => owner != &reader.machine,
            None => reader.named_other,
        }
    }

    pub fn load_unlocked(sys: &dyn System, path: &Path) -> Result<State> {
        let mut state = State::load(sys, path)?;
        state.unlocked = true;
        Ok(state)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.data.entries.get(key).map(|l| l.value.as_str())
    }

    pub fn set(&mut self, key: &str, value: String) {
        self.data
            .entries
            .insert(key.to_string(), Last { value, at: now() });
        self.dirty.insert(key.to_string());
    }

    pub fn keep_only(
        &mut self,
        keys: &std::collections::HashSet<String>,
        spared: &[String],
    ) -> usize {
        let stale: Vec<String> = self
            .data
            .entries
            .keys()
            .filter(|k| !keys.contains(*k) && !spared.iter().any(|p| k.starts_with(p.as_str())))
            .cloned()
            .collect();
        for key in &stale {
            self.data.entries.remove(key);
            self.dirty.remove(key);
            self.gone.insert(key.clone());
        }
        stale.len()
    }

    pub fn len(&self) -> usize {
        self.data.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.entries.is_empty()
    }

    pub fn save(&mut self, sys: &dyn System) -> Result<()> {
        if (self.dirty.is_empty() && self.gone.is_empty()) || self.keeps_out() {
            return Ok(());
        }
        let _lock = if self.unlocked {
            match sys.try_lock(&lock_path(&self.path)) {
                Ok(Some(lock)) => Some(lock),
                _ => return Ok(()),
            }
        } else {
            None
        };
        let mut current: StateFile = match sys.read(&self.path)? {
            Some(bytes) => serde_json::from_slice(&bytes).with_context(|| {
                format!(
                    "cannot parse state file {}, so heimr left it as it is; it only records what heimr last saw in sync, so you can delete it",
                    self.path.display()
                )
            })?,
            None => StateFile::default(),
        };
        for key in &self.dirty {
            if let Some(last) = self.data.entries.get(key) {
                current.entries.insert(key.clone(), last.clone());
            }
        }
        for key in &self.gone {
            current.entries.remove(key);
        }
        if let Some(reader) = &self.reader {
            current.machine = Some(reader.machine.clone());
        }
        let text = serde_json::to_vec_pretty(&current)?;
        let path = sys.resolve(&self.path);
        let tmp = path.with_extension("json.tmp");
        sys.write(&tmp, &text, Some(0o600))?;
        sys.rename(&tmp, &path)?;
        self.data = current;
        self.dirty.clear();
        self.gone.clear();
        Ok(())
    }
}
