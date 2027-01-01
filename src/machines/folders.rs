use crate::areas::norm_rel;
use crate::config::{Config, RawLayer};
use crate::copies::{self, dir_problem, layer_rel_from};
use crate::ctx::{safe_rel, Ctx};
use crate::names::{folded, Group};
use crate::system::Output;
use crate::tomlutil::Layer;
use crate::ui;
use crate::unicode::{composed, same};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub from: String,
    pub to: String,
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub rel: String,
    pub why: String,
    pub still_read: bool,
}

struct Used {
    rel: String,
    layer: Layer,
    readers: Vec<String>,
}

impl Used {
    fn what(&self) -> String {
        let headers = |names: &[String]| {
            let names = names.iter().map(|name| Group::Machine.header(name));
            names.collect::<Vec<_>>().join(", ")
        };
        match (&self.layer, self.readers.as_slice()) {
            (Layer::Profile(name), _) => format!("the folder of {}", Group::Profile.header(name)),
            (Layer::Machine(name), _) => format!("the folder of {}", Group::Machine.header(name)),
            (_, []) => "a files.dir of its own".into(),
            (_, readers) => format!("the files.dir of {}", headers(readers)),
        }
    }
}

fn used(config: &Config) -> Vec<Used> {
    let profiles = config.root.profile.keys().cloned().map(Layer::Profile);
    let machines = config.root.machine.keys().cloned().map(Layer::Machine);
    let layers: Vec<Layer> = profiles.chain(machines).chain([Layer::Shared]).collect();
    let mut out = Vec::new();
    for (dir, readers) in config.files_dirs() {
        if dir_problem(&dir).is_some() {
            continue;
        }
        out.extend(layers.iter().map(|layer| Used {
            rel: layer_rel_from(&dir, layer),
            layer: layer.clone(),
            readers: readers.clone(),
        }));
    }
    out
}

pub fn every_folder(config: &Config) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for Used { rel, .. } in used(config) {
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    out
}

pub(super) fn pointed_to(layer: &RawLayer) -> Vec<String> {
    let terminal = layer.terminal.iter().map(|t| t.plist.clone());
    let whole = layer.defaults_whole.values().cloned();
    let picture = layer.wallpaper.iter().filter(|w| w.source == "file");
    terminal
        .chain(whole)
        .chain(picture.filter_map(|w| w.path.clone()))
        .collect()
}

fn named_inside(after: &Config, folder: &str) -> Option<String> {
    let root = &after.root;
    let machines = root.machine.iter().map(|(name, raw)| {
        let header = Group::Machine.header(name);
        (header, &raw.layer)
    });
    let profiles = root.profile.iter().map(|(name, raw)| {
        let header = Group::Profile.header(name);
        (header, &raw.layer)
    });
    let shared = [("the shared part".to_string(), &root.shared)];
    machines
        .chain(profiles)
        .chain(shared)
        .find_map(|(who, layer)| {
            let files = pointed_to(layer).into_iter();
            let mut inside = files.filter(|rel| safe_rel(rel) && is_within(rel, folder));
            inside.next().map(|rel| format!("{who} uses {rel}"))
        })
}

pub(super) fn is_within(rel: &str, folder: &str) -> bool {
    let key = |rel: &str| composed(&norm_rel(rel)).to_lowercase();
    let (rel, folder) = (key(rel), key(folder));
    rel == folder || rel.starts_with(&format!("{folder}/"))
}

pub fn kept_for(after: &Config, own: &Layer, rel: &str) -> Option<Kept> {
    let mut others = used(after).into_iter().filter(|u| u.layer != *own);
    let kept = |why: String, still_read: bool| Kept {
        rel: rel.to_string(),
        why,
        still_read,
    };
    if let Some(other) = others.find(|u| is_within(&u.rel, rel)) {
        let reads = |name: &String| Layer::Machine(name.clone()) == *own;
        let still_read = other.layer == Layer::Shared && other.readers.iter().any(reads);
        let why = format!("because it is also {}", other.what());
        return Some(kept(why, still_read));
    }
    named_inside(after, rel).map(|user| kept(format!("because {user}"), false))
}

pub fn unread(ctx: &Ctx, after: &Config, gone: &[String]) -> Vec<(String, usize)> {
    let still = used(after);
    let mut out: Vec<(String, usize)> = Vec::new();
    for Used { rel, .. } in used(&ctx.config) {
        let read = still
            .iter()
            .any(|u| is_within(&u.rel, &rel) || is_within(&rel, &u.rel));
        if read || gone.iter().any(|g| is_within(&rel, g)) || out.iter().any(|(o, _)| *o == rel) {
            continue;
        }
        let files = contents(ctx, &rel).map_or(0, |files| files.len());
        if files > 0 {
            out.push((rel, files));
        }
    }
    out
}

pub fn places(ctx: &Ctx, layer: &Layer) -> Vec<String> {
    places_in(&ctx.config, layer)
}

pub fn places_in(config: &Config, layer: &Layer) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (dir, _) in config.files_dirs() {
        let rel = layer_rel_from(&dir, layer);
        if dir_problem(&dir).is_none() && !out.contains(&rel) {
            out.push(rel);
        }
    }
    out
}

pub fn contents(ctx: &Ctx, rel: &str) -> Result<Vec<String>> {
    let path = ctx.repo.join(rel);
    let inside = format!("{rel}/.");
    if let Some(link) = copies::repo_link(ctx, &inside) {
        if ctx.sys.exists(&path) {
            bail!(
                "{} is a symbolic link, and heimr leaves the files behind it unchanged; put a folder in its place first",
                ui::tilde(&ctx.home, &link)
            );
        }
    }
    if !ctx.sys.is_dir(&path) {
        return Ok(Vec::new());
    }
    let files = ctx.sys.list_files(&path)?;
    Ok(files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

fn last(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn alike(ctx: &Ctx, rel: &str) -> Vec<String> {
    let path = ctx.repo.join(rel);
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let listed = ctx.sys.list_dir(&folder).unwrap_or_default();
    let names = listed.iter().filter_map(|p| p.file_name());
    names
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| folded(n) == folded(last(rel)))
        .collect()
}

fn already_there(ctx: &Ctx, from: &str, to: &str) -> bool {
    let only = |names: Vec<String>| matches!(names.as_slice(), [one] if same(one, last(to)));
    folded(last(from)) == folded(last(to)) && only(alike(ctx, to))
}

fn is_taken(ctx: &Ctx, from: &str, to: &str) -> bool {
    let path = ctx.repo.join(to);
    if !ctx.sys.exists(&path) && !ctx.sys.is_symlink(&path) {
        return false;
    }
    if folded(last(from)) == folded(last(to)) {
        return alike(ctx, to).len() > 1;
    }
    !holds_nothing(ctx, &path)
}

fn holds_nothing(ctx: &Ctx, folder: &Path) -> bool {
    let real = ctx.sys.is_dir(folder) && !ctx.sys.is_symlink(folder);
    let listed = ctx.sys.list_dir(folder).ok().filter(|_| real);
    listed.is_some_and(|inside| inside.iter().all(|path| holds_nothing(ctx, path)))
}

pub fn moves(
    ctx: &Ctx,
    after: &Config,
    (old, new): (&Layer, &Layer),
) -> Result<(Vec<Move>, Vec<Kept>)> {
    let (mut out, mut stay) = (Vec::new(), Vec::new());
    for (from, to) in places(ctx, old).into_iter().zip(places(ctx, new)) {
        let files = contents(ctx, &from)?.len();
        if files == 0 || from == to || already_there(ctx, &from, &to) {
            continue;
        }
        if let Some(kept) = kept_for(after, new, &from) {
            stay.push(kept);
            continue;
        }
        if is_taken(ctx, &from, &to) {
            bail!(
                "{from} and {to} both hold files, and heimr does not mix them\nmove what is still needed from {to} into {from} and delete {to}, or the other way round, then run the command again"
            );
        }
        out.push(Move { from, to, files });
    }
    Ok((out, stay))
}

pub fn waiting(
    ctx: &Ctx,
    (old, new): (&Layer, &Layer),
    moves: &[Move],
) -> Result<Vec<(String, usize)>> {
    let mut out = Vec::new();
    for (from, to) in places(ctx, old).into_iter().zip(places(ctx, new)) {
        let moved = moves.iter().any(|step| step.to == to);
        if moved || from == to || already_there(ctx, &from, &to) {
            continue;
        }
        let files = contents(ctx, &to)?.len();
        if files > 0 {
            out.push((to, files));
        }
    }
    Ok(out)
}

pub(super) fn git(ctx: &Ctx, args: &[&str]) -> Option<Output> {
    let repo = ctx.repo.to_string_lossy();
    let mut all = vec!["-C", &repo];
    all.extend(args);
    ctx.sys.run("git", &all).ok().filter(Output::ok)
}

pub(crate) fn moved_entries(listed: &str, skip: usize, to: &str) -> String {
    let mut out = String::new();
    for entry in listed.split('\0') {
        let Some((facts, path)) = entry.split_once('\t') else {
            continue;
        };
        let rest: Vec<&str> = path.split('/').skip(skip).collect();
        let sum = facts.split(' ').nth(1).unwrap_or_default();
        let none = "0".repeat(sum.len());
        out.push_str(&format!("0 {none}\t{path}\0"));
        out.push_str(&format!("{facts}\t{to}/{}\0", rest.join("/")));
    }
    out
}

pub(crate) fn below_the_top(ctx: &Ctx) -> Option<String> {
    let prefix = git(ctx, &["rev-parse", "--show-prefix"])?;
    Some(prefix.stdout_str().trim_end_matches('\n').to_string())
}

fn follow_in_index(ctx: &Ctx, step: &Move) -> Result<()> {
    let Some(prefix) = below_the_top(ctx) else {
        return Ok(());
    };
    let spec = format!(":(literal){}", step.from);
    let args = ["ls-files", "--stage", "--full-name", "-z", "--", &spec];
    let listed = git(ctx, &args).context("git ls-files failed")?;
    let skip = format!("{prefix}{}", step.from).split('/').count();
    let to = format!("{prefix}{}", step.to);
    let entries = moved_entries(&listed.stdout_str(), skip, &to);
    if entries.is_empty() {
        return Ok(());
    }
    let repo = ctx.repo.to_string_lossy();
    let args = ["-C", &repo, "update-index", "-z", "--index-info"];
    let done = ctx.sys.run_input("git", &args, entries.as_bytes())?;
    if !done.ok() {
        bail!("git update-index failed: {}", done.stderr.trim());
    }
    Ok(())
}

fn clear_for(ctx: &Ctx, to: &Path) -> Result<()> {
    if !holds_nothing(ctx, to) {
        return Ok(());
    }
    for folder in ctx.sys.list_dir(to)? {
        clear_for(ctx, &folder)?;
        ctx.sys.run("/bin/rmdir", &[&folder.to_string_lossy()])?;
    }
    ctx.sys.remove(&to.join(".DS_Store"))?;
    Ok(())
}

pub fn carry(ctx: &Ctx, step: &Move) -> Result<()> {
    let (from, to) = (ctx.repo.join(&step.from), ctx.repo.join(&step.to));
    clear_for(ctx, &to)?;
    ctx.sys
        .rename(&from, &to)
        .with_context(|| format!("cannot move {} to {}", step.from, step.to))?;
    if let Err(e) = follow_in_index(ctx, step) {
        ui::warn(&format!(
            "the folder is at its new place, but Git still lists it at {}, which `heimr commit` puts right: {e:#}",
            step.from
        ));
    }
    Ok(())
}

pub fn to_trash(ctx: &Ctx, rels: &[String]) -> Result<()> {
    let paths: Vec<PathBuf> = rels.iter().map(|rel| ctx.repo.join(rel)).collect();
    crate::trash::put(ctx, &paths)
}
