use crate::areas::files::{quoted_home, sha256};
use crate::copies::{self, Copy};
use crate::ctx::Ctx;
use crate::journal::file_parts;
use crate::last_commit;
use crate::links;
use crate::machines::removal::{few, uncommitted, Uncommitted};
use crate::model::{EntryId, Val};
use crate::repo;
use crate::secrets::{self, seen::Seen};
use crate::state::State;
use crate::trash;
use crate::ui;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct OnlyCopies {
    git: bool,
    missing: Uncommitted,
}

fn as_on_this_mac(ctx: &Ctx, rel: &str, copy: &Path) -> bool {
    let mac = ctx.home.join(rel);
    let read = |path: &Path| ctx.sys.read(path).ok().flatten();
    let into_the_repo = ctx
        .sys
        .resolve(&mac)
        .starts_with(ctx.sys.resolve(&ctx.repo));
    !into_the_repo && read(&mac).is_some_and(|mac| read(copy) == Some(mac))
}

pub fn came_from_here(state: &State, rel: &str, held: &[u8]) -> bool {
    let key = EntryId::File(rel.to_string()).key();
    let hash = Val::Hash(sha256(held)).canon();
    let is_held = |last: Option<&str>| last.is_some_and(|last| last.starts_with(&hash));
    let undone = state.taken_back(&key).is_some();
    is_held(state.captured(&key)) || !undone && is_held(state.copied(&key))
}

fn in_the_repo(ctx: &Ctx, rel: &str, held: &[u8]) -> bool {
    let mut sums = vec![sha256(held)];
    sums.extend(Seen::open(ctx).filled_from(rel, held));
    let same = |bytes: &[u8]| sums.contains(&sha256(bytes));
    let mac = ctx.sys.resolve(&ctx.home.join(rel));
    let mut stored = copies::in_any_layer(ctx, rel);
    stored.retain(|path| ctx.sys.resolve(path) != mac);
    let read = |path: &PathBuf| ctx.sys.read(path).ok().flatten();
    stored.iter().filter_map(read).any(|bytes| same(&bytes)) || last_commit::holds(ctx, rel, &same)
}

pub fn keep_from_undo(ctx: &Ctx, rel: &str, old: Option<&plist::Value>) -> Result<bool> {
    let mac = ctx.home.join(rel);
    let Some(held) = ctx.sys.read(&mac)? else {
        return Ok(false);
    };
    let back = old.and_then(file_parts).map(|(data, _)| data);
    if back == Some(held.as_slice()) || in_the_repo(ctx, rel, &held) {
        return Ok(false);
    }
    if secrets::holds(ctx, rel) {
        ui::note(secrets::IN_THE_TRASH);
    }
    match old {
        Some(_) => trash::put_copy(ctx, &mac, &held)?,
        None => trash::put(ctx, &[mac])?,
    }
    Ok(true)
}

pub fn linked<'a>(
    ctx: &Ctx,
    wanted: &str,
    stored: impl Iterator<Item = (&'a str, &'a Copy)>,
) -> Option<ui::Failure> {
    let leads = |(rel, copy): &(&str, &Copy)| {
        let mac = ctx.home.join(rel);
        ctx.sys.exists(&mac) && ctx.sys.resolve(&mac) == ctx.sys.resolve(&copy.path)
    };
    let (rel, _) = stored.filter(|s| ctx.sys.exists(&s.1.path)).find(leads)?;
    let link = copies::mac_link(ctx, rel)?;
    let link = ui::tilde(&ctx.home, &link);
    let home = quoted_home(&format!("~/{wanted}"));
    let (way, command) = match links::over(ctx, rel) {
        Some(_) if rel == wanted => (
            "the command below puts a file in its place first",
            Some(format!("heimr apply files {home}")),
        ),
        Some(_) => (
            "the command below puts files in the place of the links first",
            Some(format!("heimr apply files {home} --all")),
        ),
        None => ("put a folder with the files in its place first", None),
    };
    Some(ui::Failure {
        what: format!("~/{wanted} was not removed"),
        why: vec![format!(
            "{link} on this Mac is a link to the copy in the repository and would lead nowhere without it; {way}"
        )],
        commands: command.into_iter().collect(),
    })
}

pub fn tell_other_links<'a>(ctx: &Ctx, stored: impl Iterator<Item = &'a Copy>) {
    let ends: BTreeSet<PathBuf> = stored
        .filter(|copy| ctx.sys.exists(&copy.path))
        .map(|copy| ctx.sys.resolve(&copy.path))
        .collect();
    let folders = copies::layer_folders(ctx).unwrap_or_default();
    let known: BTreeSet<&String> = folders
        .iter()
        .filter_map(|f| match &f.folder {
            copies::Folder::Files(files) => Some(files),
            _ => None,
        })
        .flatten()
        .collect();
    let leads = |rel: &str| {
        let mac = ctx.home.join(rel);
        ctx.sys.exists(&mac) && ends.contains(&ctx.sys.resolve(&mac))
    };
    let links: Vec<String> = known
        .into_iter()
        .filter(|rel| leads(rel))
        .map(|rel| format!("~/{rel}"))
        .collect();
    let lead = match links.len() {
        0 => return,
        1 => "is a link to a copy that leaves the repository, and it leads nowhere without it",
        _ => "are links to copies that leave the repository, and they lead nowhere without them",
    };
    ui::warn(&format!("{} {lead}", few(&links)));
}

fn goes(files: &[String], not: &str, why: impl Fn(&str) -> String) {
    let (is, goes, it) = match files.len() {
        0 => return,
        1 => ("is", "is moved", "it"),
        _ => ("are", "are moved", "them"),
    };
    ui::warn(&format!(
        "{} {is} {not} the same on this Mac and {goes} to the Trash; {}",
        few(files),
        why(it)
    ));
}

pub fn look<'a>(ctx: &Ctx, stored: impl Iterator<Item = (&'a str, &'a Copy)>) -> OnlyCopies {
    let mut found = OnlyCopies {
        git: repo::is_git(ctx.sys, &ctx.repo),
        missing: Uncommitted::default(),
    };
    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rel, copy) in stored {
        let there = ctx.sys.exists(&copy.path) || ctx.sys.is_symlink(&copy.path);
        if there && !as_on_this_mac(ctx, rel, &copy.path) {
            let folder = copies::layer_rel(ctx, &copy.layer);
            folders.entry(folder).or_default().push(rel.to_string());
        }
    }
    for (folder, files) in folders {
        let more = match found.git {
            true => uncommitted(ctx, &folder, &files),
            false => Uncommitted {
                open: files.iter().map(|f| format!("{folder}/{f}")).collect(),
                ..Default::default()
            },
        };
        found.missing.open.extend(more.open);
        found.missing.ignored.extend(more.ignored);
        found.missing.unknown.extend(more.unknown);
    }
    found
}

impl OnlyCopies {
    pub fn none(&self) -> bool {
        let Uncommitted {
            open,
            ignored,
            unknown,
        } = &self.missing;
        [open, ignored, unknown]
            .iter()
            .all(|files| files.is_empty())
    }

    pub fn way_out(&self) -> &'static str {
        match self.git {
            true if self.missing.ignored.is_empty() => {
                "commit it with `heimr commit` or move it away"
            }
            true => "Git ignores it, so move it away",
            false => "this folder is no Git repository, so move it away",
        }
    }

    pub fn named(&self) -> String {
        let missing = &self.missing;
        let all = missing.open.iter().chain(&missing.ignored);
        few(&all.chain(&missing.unknown).cloned().collect::<Vec<_>>())
    }

    fn paths(&self, ctx: &Ctx) -> Vec<PathBuf> {
        let missing = &self.missing;
        let all = missing.open.iter().chain(&missing.ignored);
        all.chain(&missing.unknown)
            .map(|rel| ctx.repo.join(rel))
            .collect()
    }

    pub fn places(&self, ctx: &Ctx) -> BTreeSet<PathBuf> {
        self.paths(ctx).into_iter().collect()
    }

    pub fn tell_changed(&self, ctx: &Ctx, before: &OnlyCopies) {
        let known = before.places(ctx);
        let new = self.places(ctx).into_iter().filter(|p| !known.contains(p));
        let new: Vec<String> = new
            .map(|p| {
                p.strip_prefix(&ctx.repo)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        if !new.is_empty() {
            let goes = if new.len() == 1 {
                "is moved"
            } else {
                "are moved"
            };
            ui::warn(&format!(
                "{} changed while heimr waited for the answer and {goes} to the Trash",
                few(&new)
            ));
        }
    }

    pub fn tell(&self) {
        let Uncommitted {
            open,
            ignored,
            unknown,
        } = &self.missing;
        match self.git {
            true => goes(open, "neither in the last commit nor", |it| {
                format!("`heimr commit` first keeps {it} in Git")
            }),
            false => goes(open, "not", |it| {
                format!("this folder is no Git repository, so only the Trash has {it} afterwards")
            }),
        }
        goes(ignored, "not", |it| {
            format!("Git ignores {it}, so only the Trash has {it} afterwards")
        });
        goes(unknown, "not", |it| {
            format!("Git does not report whether the last commit has {it}")
        });
    }

    pub fn to_trash(&self, ctx: &Ctx) -> Result<()> {
        trash::put(ctx, &self.paths(ctx))
    }
}
