use super::rules::{by_macos, is_cache, own_folder, Excludes, CACHE_TAG};
use crate::areas::files::{self, in_key_folder};
use crate::copies::{self, Beside, Copy};
use crate::ctx::{in_git, safe_rel, Ctx};
use crate::system::is_unfinished;
use crate::tomlutil::Layer;
use crate::{links, secrets, ui};
use std::path::{Path, PathBuf};

pub const MOST_FILES: usize = 2000;
pub const MOST_BYTES: u64 = 50_000_000;

pub struct Found {
    pub rel: String,
    pub sub: String,
    pub abs: PathBuf,
    pub data: Vec<u8>,
    pub target: Copy,
    pub linked: Option<String>,
}

#[derive(Default)]
pub struct Collected {
    pub fresh: Vec<Found>,
    pub same: usize,
    pub differ: Vec<String>,
    pub skipped: Vec<(&'static str, Vec<String>)>,
    pub flawed: Vec<(String, String)>,
    pub too_much: bool,
    pub bytes: u64,
}

impl Collected {
    fn skip(&mut self, why: &'static str, sub: &str) {
        let sub = ui::flat(sub);
        match self.skipped.iter_mut().find(|(known, _)| *known == why) {
            Some((_, names)) => names.push(sub),
            None => self.skipped.push((why, vec![sub])),
        }
    }
}

pub struct Walk<'a> {
    pub ctx: &'a Ctx<'a>,
    pub root: &'a str,
    pub to: Option<&'a Layer>,
    pub follow: bool,
    pub notes: Vec<PathBuf>,
    pub excludes: Excludes,
    pub beside: Beside,
    pub out: Collected,
}

const GIT: &str = "Git keeps it for itself";
const CLONE: &str = "a Git repository of its own";
const KEYS: &str = "a place for keys and logins";
const OWN: &str = "it belongs to heimr";
const MACOS: &str = "macOS keeps it for itself";
const CACHE: &str = "a cache";
const LINKS: &str = "a link, and --follow stores what it points at";
const LOST: &str = "a link that leads nowhere";
const FOLDER_LINKS: &str = "a link to a folder";
const OUTSIDE: &str = "a link that leads out of the home folder";
const REFERENCES: &str = "a file with references, which has its own copy already";

impl Walk<'_> {
    fn sub(&self, rel: &str) -> String {
        rel[self.root.len()..].trim_start_matches('/').to_string()
    }

    pub fn folder(&mut self, rel: &str) {
        let at = self.ctx.home.join(rel);
        let Ok(inside) = self.ctx.sys.list_dir(&at) else {
            let why = "is a folder heimr cannot read".to_string();
            self.out.flawed.push((self.sub(rel), why));
            return;
        };
        let hidden = at.join(".DS_Store");
        if self.ctx.sys.exists(&hidden) && !inside.contains(&hidden) {
            let name = self.sub(&format!("{rel}/.DS_Store"));
            self.out.skip(MACOS, &name);
        }
        for path in inside {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let name = self.sub(&format!("{rel}/{name}"));
                self.out.skip("its name is not UTF-8", &name);
                continue;
            };
            self.entry(&format!("{rel}/{name}"), name, &path);
            if self.out.too_much {
                return;
            }
        }
    }

    fn entry(&mut self, rel: &str, name: &str, path: &Path) {
        let sub = self.sub(rel);
        if self.excludes.takes_out(&sub) {
            return self.out.skip("--exclude names it", &sub);
        }
        if let Some(why) = self.by_name(rel, name, path) {
            return self.out.skip(why, &sub);
        }
        let link = self.ctx.sys.is_symlink(path);
        if let Some(why) = self.by_link(path).filter(|_| link) {
            return self.out.skip(why, &sub);
        }
        if self.ctx.sys.is_dir(path) {
            match self.other_place(path) {
                Some(why) => self.out.skip(why, &sub),
                None => self.folder(rel),
            }
        } else if self.ctx.sys.is_odd(path) {
            self.out.skip("no regular file", &sub);
        } else {
            self.file(rel, sub, path);
        }
    }

    fn by_name(&self, rel: &str, name: &str, path: &Path) -> Option<&'static str> {
        let control = name.chars().any(char::is_control);
        if in_git(name) {
            Some(GIT)
        } else if by_macos(name) {
            Some(MACOS)
        } else if is_unfinished(name) {
            Some(OWN)
        } else if !safe_rel(rel) || control {
            Some("heimr does not take its name")
        } else if own_folder(rel) || self.notes.contains(&self.ctx.sys.resolve(path)) {
            Some(OWN)
        } else if is_cache(name) && self.ctx.sys.is_dir(path) {
            Some(CACHE)
        } else if in_key_folder(&format!("{rel}/")) {
            Some(KEYS)
        } else {
            None
        }
    }

    fn other_place(&self, path: &Path) -> Option<&'static str> {
        let sys = self.ctx.sys;
        let notes = self.ctx.state_path.parent();
        if sys.resolve(path) == sys.resolve(&self.ctx.repo) || notes == Some(path) {
            return Some(OWN);
        }
        if sys.exists(&path.join(".git")) {
            return Some(CLONE);
        }
        sys.exists(&path.join(CACHE_TAG)).then_some(CACHE)
    }

    fn by_link(&self, path: &Path) -> Option<&'static str> {
        let sys = self.ctx.sys;
        if !sys.exists(path) {
            return Some(LOST);
        }
        if sys.is_dir(path) {
            return Some(FOLDER_LINKS);
        }
        let end = sys.resolve(path);
        if end.starts_with(sys.resolve(&self.ctx.repo)) {
            return Some(OWN);
        }
        let home = sys.resolve(&self.ctx.home);
        match end.strip_prefix(home) {
            Err(_) => Some(OUTSIDE),
            Ok(rest) if own_folder(&rest.to_string_lossy()) => Some(OWN),
            Ok(rest) if in_key_folder(&rest.to_string_lossy()) => Some(KEYS),
            Ok(_) => (!self.follow).then_some(LINKS),
        }
    }

    fn file(&mut self, rel: &str, sub: String, path: &Path) {
        let ctx = self.ctx;
        if secrets::listed(ctx, rel) {
            return self.out.skip(REFERENCES, &sub);
        }
        let size = ctx.sys.size_of(path).unwrap_or(0);
        if !self.has_copy(rel) && !self.has_room(size) {
            self.out.too_much = true;
            return;
        }
        let data = match ctx.sys.read(path) {
            Ok(Some(data)) => data,
            Ok(None) => return,
            Err(_) => return self.flawed(sub, "cannot be read".into()),
        };
        let target = match self.known(rel, &data) {
            Known::No(target) => target,
            Known::Same => {
                self.out.same += 1;
                return;
            }
            Known::Differs => return self.out.differ.push(ui::flat(&sub)),
        };
        let size = data.len() as u64;
        if !self.has_room(size) {
            self.out.too_much = true;
            return;
        }
        if let Some(why) = self.flaw(rel, path, &data, &target) {
            return self.flawed(sub, why);
        }
        self.out.bytes += size;
        let linked = links::over(ctx, rel).map(|l| l.leads);
        self.out.fresh.push(Found {
            rel: rel.to_string(),
            sub,
            abs: path.to_path_buf(),
            data,
            target,
            linked,
        });
    }

    fn has_room(&self, size: u64) -> bool {
        self.out.fresh.len() < MOST_FILES && self.out.bytes + size <= MOST_BYTES
    }

    fn has_copy(&self, rel: &str) -> bool {
        let own = copies::copy_in(self.ctx, self.to.unwrap_or(&Layer::Shared), rel);
        self.ctx.sys.exists(&own.path) || copies::deciding(self.ctx, rel).is_some()
    }

    fn flawed(&mut self, sub: String, why: String) {
        self.out.flawed.push((sub, why));
    }

    fn known(&self, rel: &str, data: &[u8]) -> Known {
        let ctx = self.ctx;
        let shared = Layer::Shared;
        let decides = copies::deciding(ctx, rel);
        let own = copies::copy_in(ctx, self.to.unwrap_or(&shared), rel);
        let holds = |c: &Copy| ctx.sys.read(&c.path).ok().flatten();
        let there = holds(&own).map(|held| held == data);
        let below = decides.as_ref().and_then(holds).map(|held| held == data);
        let from = decides.as_ref().map(|c| ctx.rank(&c.layer));
        let reaches = self.to.is_none_or(|l| from <= Some(ctx.rank(l)));
        match (there, below.filter(|_| reaches)) {
            (Some(true), _) | (None, Some(true)) => Known::Same,
            (Some(false), _) => Known::Differs,
            (None, Some(false)) if self.to.is_none() => Known::Differs,
            _ => Known::No(own),
        }
    }

    fn flaw(&self, rel: &str, path: &Path, data: &[u8], target: &Copy) -> Option<String> {
        let ctx = self.ctx;
        if let Some(link) = &target.link {
            return Some(format!(
                "would go through {}, a symbolic link inside the repository",
                ui::tilde(&ctx.home, link)
            ));
        }
        if let Some(why) = self.beside.file(rel) {
            return Some(format!("cannot be added: {why}"));
        }
        if ctx.sys.exists(&target.path) {
            return Some("has a copy in the repository heimr cannot read".into());
        }
        let end = ctx.sys.resolve(path);
        let home = ctx.sys.resolve(&ctx.home);
        let end = end.strip_prefix(home).unwrap_or(&end).to_string_lossy();
        let name = |text: &str| text.rsplit('/').next().unwrap_or_default().to_string();
        let names = [self.sub(rel), name(rel), name(&end), end.into_owned()];
        let logins = || names.iter().find_map(|n| files::credentials(n, data));
        files::secret(rel, data)
            .or_else(|| logins().map(String::from))
            .or_else(|| secrets::refuse_unlisted(ctx, rel, data).err())
    }
}

enum Known {
    No(Copy),
    Same,
    Differs,
}
