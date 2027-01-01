use crate::config::{RawLayer, MAX_CONFIG};
use crate::system::{Output, System};
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use toml_edit::DocumentMut;

pub const BASE_FILE: &str = "base.toml";
pub const LABEL: &str = "base";
pub const UPDATE: &str = "heimr projects update-base";

pub const SECTIONS: [&str; 11] = [
    "packages",
    "services",
    "default_apps",
    "defaults",
    "defaults_host",
    "defaults_reset",
    "defaults_host_reset",
    "appearance",
    "apps",
    "menubar",
    "dock",
];

const FROM: &str = "# heimr projects update-base wrote this copy from commit ";
const DIGEST: &str = "; sha256 of the lines below: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Copy {
    Intact(String),
    Changed(String),
    Unsigned,
}

#[derive(Debug, Clone)]
pub struct Base {
    pub layer: RawLayer,
    pub doc: DocumentMut,
    pub copy: Copy,
}

pub type Shared = Option<Arc<Base>>;

fn hex(text: &str, lengths: &[usize]) -> bool {
    lengths.contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn is_commit(text: &str) -> bool {
    hex(text, &[40, 64])
}

pub fn short(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

fn digest(rest: &str) -> String {
    format!("{:x}", Sha256::digest(rest.as_bytes()))
}

pub fn stamped(commit: &str, rest: &str) -> String {
    let rest = rest.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    format!("{FROM}{commit}{DIGEST}{}\n{rest}", digest(&rest))
}

fn copy_of(text: &str) -> Copy {
    let text = text.replace("\r\n", "\n");
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let named = first
        .strip_prefix(FROM)
        .and_then(|l| l.split_once(DIGEST))
        .filter(|(commit, sum)| is_commit(commit) && hex(sum, &[64]));
    match named {
        Some((commit, sum)) if sum == digest(rest) => Copy::Intact(commit.to_string()),
        Some((commit, _)) => Copy::Changed(commit.to_string()),
        None => Copy::Unsigned,
    }
}

pub fn same_lines(copy: &str, text: &str) -> bool {
    match copy_of(copy) {
        Copy::Intact(commit) => stamped(&commit, text) == copy.replace("\r\n", "\n"),
        Copy::Changed(_) | Copy::Unsigned => false,
    }
}

pub fn copied_from(text: &str) -> Option<String> {
    match copy_of(text) {
        Copy::Intact(commit) | Copy::Changed(commit) => Some(commit),
        Copy::Unsigned => None,
    }
}

pub fn refused_sections(doc: &DocumentMut) -> Vec<String> {
    doc.iter()
        .map(|(name, _)| name)
        .filter(|name| !SECTIONS.contains(name))
        .map(|name| format!("[{}]", toml_edit::Key::new(name)))
        .collect()
}

impl Base {
    pub fn parse(text: &str) -> Result<Base> {
        if text.len() > MAX_CONFIG {
            bail!(
                "{BASE_FILE} is {} bytes, larger than the {MAX_CONFIG} heimr reads",
                text.len()
            );
        }
        let doc: DocumentMut = text
            .parse()
            .map_err(|e: toml_edit::TomlError| crate::config::shown_where_it_runs(e.into()))
            .with_context(|| format!("cannot parse {BASE_FILE}"))?;
        let refused = refused_sections(&doc);
        if !refused.is_empty() {
            bail!(
                "{BASE_FILE} contains {}; a base takes only {}",
                refused.join(", "),
                SECTIONS.join(", ")
            );
        }
        let layer = crate::config::shared_layer(text, BASE_FILE)?;
        if let Some(problem) = crate::config::split_domains(&layer).into_iter().next() {
            bail!("{BASE_FILE}: {problem}");
        }
        Ok(Base {
            layer,
            doc,
            copy: copy_of(text),
        })
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Base> {
        let text = String::from_utf8(bytes).with_context(|| format!("{BASE_FILE} is not UTF-8"))?;
        Base::parse(&text)
    }

    pub fn only(&self, keep: &dyn Fn(&DocumentMut) -> DocumentMut) -> Result<Base> {
        Base::parse(&keep(&self.doc).to_string())
    }

    pub fn commit(&self) -> Option<&str> {
        match &self.copy {
            Copy::Intact(commit) | Copy::Changed(commit) => Some(commit),
            Copy::Unsigned => None,
        }
    }

    pub fn problem(&self) -> Option<String> {
        match &self.copy {
            Copy::Intact(_) => None,
            Copy::Changed(commit) => Some(format!(
                "{BASE_FILE} was changed after {UPDATE} copied it from commit {}; changes for this repository belong in {}, and the next copy replaces the file",
                short(commit),
                crate::ctx::CONFIG_FILE
            )),
            Copy::Unsigned => Some(format!(
                "{BASE_FILE} does not start with the line {UPDATE} writes, so heimr cannot determine where it comes from; shared sections of this repository belong in {}",
                crate::ctx::CONFIG_FILE
            )),
        }
    }
}

fn misspelled<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    names.find(|n| *n != BASE_FILE && n.to_uppercase() == BASE_FILE.to_uppercase())
}

fn wrong_name(name: &str) -> String {
    format!("the file {name} has to be called {BASE_FILE}, in small letters")
}

fn no_link() -> anyhow::Error {
    anyhow::anyhow!(
        "{BASE_FILE} is a symbolic link or not a plain file, and heimr reads only a plain file there"
    )
}

pub fn well_named(sys: &dyn System, repo: &Path) -> Result<()> {
    let listed = sys.list_dir(repo).unwrap_or_default();
    match misspelled(listed.iter().filter_map(|p| p.file_name()?.to_str())) {
        None => Ok(()),
        Some(name) => bail!("{}", wrong_name(name)),
    }
}

pub fn read(sys: &dyn System, repo: &Path) -> Result<Shared> {
    let path = repo.join(BASE_FILE);
    if sys.is_symlink(&path) || sys.is_dir(&path) {
        return Err(no_link());
    }
    well_named(sys, repo)?;
    let Some(bytes) = sys.read(&path)? else {
        return Ok(None);
    };
    Base::from_bytes(bytes).map(|b| Some(Arc::new(b)))
}

pub fn at(git: &dyn Fn(&[&str]) -> Result<Output>, rev: &str) -> Result<Shared> {
    let all = if rev.is_empty() {
        git(&["ls-files", "-z"])?
    } else {
        git(&["ls-tree", "-z", "--name-only", rev])?
    };
    if let Some(name) = misspelled(all.stdout_str().split('\0')) {
        bail!(
            "{}; Git has the file as {name}, so rename it with `git mv {name} {BASE_FILE}` and commit that",
            wrong_name(name)
        );
    }
    let shown = git(&["show", &format!("{rev}:./{BASE_FILE}")])?;
    if !shown.ok() {
        return Ok(None);
    }
    let listed = if rev.is_empty() {
        git(&["ls-files", "-s", "--", BASE_FILE])?
    } else {
        git(&["ls-tree", rev, "--", BASE_FILE])?
    };
    if !listed.ok() || !listed.stdout_str().starts_with("100") {
        return Err(no_link());
    }
    Base::from_bytes(shown.stdout).map(|b| Some(Arc::new(b)))
}

pub fn in_repo(sys: &dyn System, repo: &Path, rev: &str) -> Result<Shared> {
    let place = repo.to_string_lossy().into_owned();
    at(
        &|args| sys.run("git", &[&["-C", place.as_str()], args].concat()),
        rev,
    )
}

pub fn left_alone(layer: &str) -> String {
    format!(
        "{layer} is a copy of another repository, and {UPDATE} replaces it, so heimr writes nothing there; change it in that repository, or use --to shared for this one"
    )
}
