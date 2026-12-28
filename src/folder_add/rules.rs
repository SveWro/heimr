use crate::areas::files::in_key_folder;
use crate::select::matches;
use crate::ui;
use crate::unicode::composed;
use anyhow::Result;

const OPEN_IN_LIBRARY: &[&str] = &[
    "launchagents",
    "keybindings",
    "services",
    "scripts",
    "fonts",
    "keyboard layouts",
    "quicklook",
    "colors",
];

const CACHES: &[&str] = &[
    "cache",
    "caches",
    ".cache",
    "cacheddata",
    "cachedprofilesdata",
    "gpucache",
    "code cache",
    "node_modules",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".trash",
];

pub const CACHE_TAG: &str = "CACHEDIR.TAG";
pub const MADE_AGAIN: &str = "what it holds is thrown away and made again";
pub const OWN_NOTES: &str = "heimr keeps its own files about this Mac there";

const BY_MACOS: &[&str] = &[".ds_store", ".localized", "icon\r"];

pub fn is_cache(name: &str) -> bool {
    CACHES.contains(&name.to_lowercase().as_str())
}

pub fn by_macos(name: &str) -> bool {
    BY_MACOS.contains(&name.to_lowercase().as_str()) || name.starts_with("._")
}

fn lies_in(rel: &str, folder: &str) -> bool {
    let rel = rel.to_lowercase();
    let rest = rel.strip_prefix(folder);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn in_notes(rel: &str) -> bool {
    lies_in(rel, "library/application support/heimr")
}

pub fn own_folder(rel: &str) -> bool {
    in_notes(rel) || lies_in(rel, ".config/heimr")
}

fn library(rest: &str) -> Option<String> {
    let rest = rest.to_lowercase();
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let first = parts.next()?;
    let second = parts.next();
    if OPEN_IN_LIBRARY.contains(&first) {
        return None;
    }
    match (first, second) {
        ("preferences", _) => Some(
            "macOS keeps settings there and writes them back; `heimr capture defaults` and `heimr set` manage settings"
                .into(),
        ),
        ("application support", None) => {
            Some("it holds the data of every app; name the folder of one app in it".into())
        }
        ("application support", Some(_)) => None,
        _ => Some("macOS and the apps keep their own data there".into()),
    }
}

pub fn refused(rel: &str) -> Option<String> {
    let low = rel.to_lowercase();
    if own_folder(rel) {
        return Some(OWN_NOTES.into());
    }
    if in_key_folder(&format!("{rel}/")) {
        return Some(
            "it holds keys and logins; add a file in it that holds none by its own name".into(),
        );
    }
    if low == "library" {
        return Some("macOS and the apps keep their own data there; name a folder in it".into());
    }
    if let Some(why) = low.strip_prefix("library/").and_then(library) {
        return Some(why);
    }
    let first = low.split('/').next().unwrap_or_default();
    let last = low.rsplit('/').next().unwrap_or_default();
    (matches!(first, ".cache" | ".trash") || is_cache(last)).then(|| MADE_AGAIN.into())
}

const LITERAL: [(char, char); 3] = [('*', '\u{e001}'), ('?', '\u{e002}'), ('\\', '\u{e003}')];

fn as_literal(c: char) -> char {
    LITERAL.iter().find(|l| l.0 == c).map_or(c, |l| l.1)
}

fn unmasked(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        let masked = chars.next_if(|next| c == '\\' && as_literal(*next) != *next);
        out.push(match (c, masked) {
            (_, Some(next)) => as_literal(next),
            ('\\', None) => as_literal(c),
            _ => c,
        });
    }
    out
}

struct Pattern {
    given: String,
    bare: String,
    whole: bool,
    used: bool,
}

pub struct Excludes(Vec<Pattern>);

impl Excludes {
    pub fn of(given: &[String]) -> Result<Excludes> {
        let patterns = given.iter().map(|text| {
            let bare = text.strip_prefix("./").unwrap_or(text).trim_end_matches('/');
            if bare.is_empty() || bare.starts_with('/') {
                return Err(ui::wrong_use(format!(
                    "--exclude {text:?} is no name in the folder; give one such as lazy-lock.json, '*.log' or plugin/packer"
                )));
            }
            Ok(Pattern {
                given: text.clone(),
                bare: unmasked(&composed(bare)),
                whole: bare.contains('/') || text.starts_with("./"),
                used: false,
            })
        });
        patterns.collect::<Result<_>>().map(Excludes)
    }

    pub fn takes_out(&mut self, sub: &str) -> bool {
        let sub: String = composed(sub).chars().map(as_literal).collect();
        let sub = sub.as_str();
        let name = sub.rsplit('/').next().unwrap_or(sub);
        let mut out = false;
        for p in &mut self.0 {
            let fits = matches(&p.bare, if p.whole { sub } else { name });
            p.used |= fits;
            out |= fits;
        }
        out
    }

    pub fn unused(&self) -> Vec<&str> {
        let unused = self.0.iter().filter(|p| !p.used);
        unused.map(|p| p.given.as_str()).collect()
    }
}

pub fn pattern_for(sub: &str) -> String {
    let mut pattern = String::new();
    for c in sub.chars() {
        if as_literal(c) != c {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    match sub.contains('/') {
        true => pattern,
        false => format!("./{pattern}"),
    }
}
