use crate::agent::listing;
use crate::areas::files::quoted_home;
use crate::ctx::{in_git, safe_name, safe_rel, Ctx};
use crate::output::shell_quote;
use crate::system::System;
use crate::tomlutil::Layer;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct Copy {
    pub layer: Layer,
    pub path: PathBuf,
    pub link: Option<PathBuf>,
}

pub enum Folder {
    Missing,
    Linked(PathBuf),
    Files(Vec<String>),
}

pub struct LayerFolder {
    pub layer: Layer,
    pub dirs: Vec<String>,
    pub rel: String,
    pub readers: Vec<String>,
    pub folder: Folder,
}

pub fn dir_problem(dir: &str) -> Option<String> {
    let here = |c| matches!(c, std::path::Component::CurDir);
    let whole = Path::new(dir).components().all(here)
        || crate::areas::norm_rel(dir).eq_ignore_ascii_case("files");
    if in_git(dir) {
        return Some(format!(
            "files.dir {dir:?} lies in .git, where Git keeps its own files; use a folder such as files/home"
        ));
    }
    if !dir.is_empty() && !safe_rel(dir) {
        return Some(format!(
            "files.dir {dir:?} is not a folder inside the repository"
        ));
    }
    whole.then(|| {
        format!(
            "files.dir {dir:?} would mirror the whole repository into ~; use a folder such as files/home"
        )
    })
}

pub fn refuse_bad_dir(ctx: &Ctx) -> Result<()> {
    match dir_problem(&ctx.desired.files_dir) {
        Some(why) => anyhow::bail!(why),
        None => Ok(()),
    }
}

pub fn layer_rel_from(dir: &str, layer: &Layer) -> String {
    let base = dir.trim_end_matches('/').to_string();
    let parent = match base.rsplit_once('/') {
        Some((p, _)) => format!("{p}/"),
        None => String::new(),
    };
    match layer {
        Layer::Base | Layer::Shared => base,
        Layer::Profile(p) => format!("{parent}profiles/{}", safe_name(p)),
        Layer::Machine(m) => format!("{parent}machines/{}", safe_name(m)),
    }
}

pub fn layer_rel(ctx: &Ctx, layer: &Layer) -> String {
    layer_rel_from(&ctx.desired.files_dir, layer)
}

pub fn layer_dir(ctx: &Ctx, layer: &Layer) -> PathBuf {
    ctx.repo.join(layer_rel(ctx, layer))
}

fn parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|p| !p.is_empty()).collect()
}

fn first_link(sys: &dyn System, base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut at = base.to_path_buf();
    for part in parts {
        at = at.join(part);
        if sys.is_symlink(&at) {
            return Some(at);
        }
    }
    None
}

pub fn repo_link(ctx: &Ctx, rel: &str) -> Option<PathBuf> {
    link_in(ctx.sys, &ctx.repo, rel)
}

pub fn link_in(sys: &dyn System, repo: &Path, rel: &str) -> Option<PathBuf> {
    let mut folders = parts(rel);
    folders.pop()?;
    if let Some(link) = first_link(sys, repo, &folders) {
        return Some(link);
    }
    let at = repo.join(rel);
    let leaves = || {
        sys.resolve(&at)
            .strip_prefix(sys.resolve(repo))
            .map_or(true, |inside| in_git(&inside.to_string_lossy()))
    };
    (sys.is_symlink(&at) && leaves()).then_some(at)
}

pub fn mac_link(ctx: &Ctx, rel: &str) -> Option<PathBuf> {
    first_link(ctx.sys, &ctx.home, &parts(rel))
}

pub fn copy_in(ctx: &Ctx, layer: &Layer, rel: &str) -> Copy {
    let dir = layer_rel(ctx, layer);
    Copy {
        layer: layer.clone(),
        path: ctx.repo.join(&dir).join(rel),
        link: repo_link(ctx, &format!("{dir}/{rel}")),
    }
}

pub fn deciding(ctx: &Ctx, rel: &str) -> Option<Copy> {
    deciding_in(ctx, &ctx.own_chain(), rel)
}

pub fn deciding_in(ctx: &Ctx, chain: &[Layer], rel: &str) -> Option<Copy> {
    dir_problem(&ctx.desired.files_dir)
        .is_none()
        .then_some(())?;
    let holds = |l: &Layer| {
        let path = copy_in(ctx, l, rel).path;
        ctx.sys.exists(&path) && !ctx.sys.is_dir(&path)
    };
    crate::layers::deciding(chain, &holds).map(|l| copy_in(ctx, &l, rel))
}

pub fn in_any_layer(ctx: &Ctx, rel: &str) -> Vec<PathBuf> {
    if dir_problem(&ctx.desired.files_dir).is_some() {
        return Vec::new();
    }
    let shared = layer_dir(ctx, &Layer::Shared);
    let beside = |kind: &str| {
        let folder = shared.with_file_name(kind);
        ctx.sys.list_dir(&folder).unwrap_or_default()
    };
    let mut found = vec![shared.clone()];
    found.extend(["profiles", "machines"].into_iter().flat_map(beside));
    found.iter_mut().for_each(|dir| dir.push(rel));
    found.retain(|path| {
        let inside = path.strip_prefix(&ctx.repo).unwrap_or(path);
        let linked = repo_link(ctx, &inside.to_string_lossy()).is_some();
        !linked && ctx.sys.exists(path) && !ctx.sys.is_dir(path)
    });
    found
}

pub fn folder(ctx: &Ctx, dir: &str, layer: &Layer) -> Result<Folder> {
    let rel = layer_rel_from(dir, layer);
    let path = ctx.repo.join(&rel);
    if !ctx.sys.is_dir(&path) {
        return Ok(Folder::Missing);
    }
    if let Some(link) = first_link(ctx.sys, &ctx.repo, &parts(&rel)) {
        return Ok(Folder::Linked(link));
    }
    Ok(Folder::Files(
        ctx.sys
            .list_files(&path)?
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|rel| !in_git(rel))
            .collect(),
    ))
}

pub fn layer_folders(ctx: &Ctx) -> Result<Vec<LayerFolder>> {
    let dirs = ctx.config.files_dirs();
    let mut out: Vec<LayerFolder> = Vec::new();
    for layer in ctx.every_layer() {
        let mut known: Vec<(PathBuf, usize)> = Vec::new();
        for (dir, macs) in dirs.iter().filter(|(dir, _)| dir_problem(dir).is_none()) {
            let reads = |m: &&String| match &layer {
                Layer::Base | Layer::Shared => true,
                Layer::Profile(p) => ctx.config.profiles_for(m).contains(p),
                Layer::Machine(own) => own == *m,
            };
            let readers = macs.iter().filter(reads).cloned();
            let rel = layer_rel_from(dir, &layer);
            let folder = folder(ctx, dir, &layer)?;
            let place = match folder {
                Folder::Files(_) => ctx.sys.resolve(&ctx.repo.join(&rel)),
                _ => ctx.repo.join(&rel),
            };
            if let Some((_, at)) = known.iter().find(|(p, _)| *p == place) {
                let same = &mut out[*at];
                same.dirs.push(dir.clone());
                same.readers.extend(readers);
                same.readers.sort();
                continue;
            }
            known.push((place, out.len()));
            out.push(LayerFolder {
                layer: layer.clone(),
                dirs: vec![dir.clone()],
                rel,
                readers: readers.collect(),
                folder,
            });
        }
    }
    Ok(out)
}

fn is_inside(rel: &str, folder: &str) -> bool {
    let rest = rel.strip_prefix(folder);
    rest.is_some_and(|rest| rest.starts_with('/'))
}

fn macs_with_files(ctx: &Ctx) -> HashSet<String> {
    let area = crate::areas::AreaKind::Files.name();
    let takes = |mac: &String| {
        let desired = ctx.config.desired_for(mac);
        desired.map_or(true, |d| d.manage.get(area) != Some(&false))
    };
    ctx.config
        .machine_names()
        .into_iter()
        .filter(takes)
        .collect()
}

struct Stored {
    low: String,
    rel: String,
    folder: String,
    to: Option<Layer>,
}

impl Stored {
    fn way_out(&self, wanted: &str) -> String {
        let names = match is_inside(&self.low, wanted) {
            true => wanted.split('/').count(),
            false => usize::MAX,
        };
        let taken: Vec<&str> = self.rel.split('/').take(names).collect();
        let taken = taken.join("/");
        match &self.to {
            Some(layer) => format!(
                "`heimr files remove {} --to {}` takes it out",
                quoted_home(&format!("~/{taken}")),
                shell_quote(&layer.label())
            ),
            None => format!(
                "move {}/{taken} out of the repository by hand first",
                self.folder
            ),
        }
    }
}

pub struct Beside(Vec<Stored>);

impl Beside {
    pub fn of(ctx: &Ctx, layer: &Layer) -> Beside {
        let folders = layer_folders(ctx).unwrap_or_default();
        let own = layer_rel(ctx, layer);
        let takes = macs_with_files(ctx);
        let readers = folders.iter().filter(|f| f.rel == own);
        let readers = readers.flat_map(|f| &f.readers);
        let readers: HashSet<&String> = readers.filter(|r| takes.contains(*r)).collect();
        let together =
            |f: &&LayerFolder| f.rel == own || f.readers.iter().any(|r| readers.contains(r));
        let mut stored = Vec::new();
        for f in folders.iter().filter(together) {
            if let Folder::Files(files) = &f.folder {
                let linked = |rel: &str| repo_link(ctx, &format!("{}/{rel}", f.rel)).is_some();
                stored.extend(files.iter().map(|rel| Stored {
                    low: rel.to_lowercase(),
                    rel: rel.clone(),
                    folder: f.rel.clone(),
                    to: (!linked(rel)).then(|| f.layer.clone()),
                }));
            }
        }
        Beside(stored)
    }

    fn found(&self, wanted: &str, clashes: impl Fn(&str) -> bool) -> Option<String> {
        let other = self.0.iter().find(|other| clashes(&other.low))?;
        Some(format!(
            "the repository has {}/{}, and a Mac cannot have a file and a folder at once under one name; {}",
            other.folder,
            other.rel,
            other.way_out(wanted)
        ))
    }

    pub fn file(&self, rel: &str) -> Option<String> {
        let rel = rel.to_lowercase();
        self.found(&rel, |other| {
            is_inside(other, &rel) || is_inside(&rel, other)
        })
    }

    pub fn folder(&self, rel: &str) -> Option<String> {
        let rel = rel.to_lowercase();
        self.found(&rel, |other| other == rel || is_inside(&rel, other))
    }
}

fn by_name(folder: &LayerFolder) -> HashMap<String, &String> {
    match &folder.folder {
        Folder::Files(files) => files.iter().map(|rel| (rel.to_lowercase(), rel)).collect(),
        _ => HashMap::new(),
    }
}

#[derive(Default)]
pub struct Clashes {
    pub here: Vec<String>,
    pub elsewhere: Vec<String>,
}

pub fn clashes(ctx: &Ctx, folders: &[LayerFolder]) -> Clashes {
    let takes = macs_with_files(ctx);
    let held: Vec<HashMap<String, &String>> = folders.iter().map(by_name).collect();
    let mut out = Clashes::default();
    for (one, names) in folders.iter().zip(&held) {
        for (two, others) in folders.iter().zip(&held) {
            let both = one.readers.iter().filter(|r| two.readers.contains(r));
            let both: Vec<String> = both.filter(|r| takes.contains(*r)).cloned().collect();
            if both.is_empty() || one.rel == two.rel {
                continue;
            }
            let out = match both.contains(&ctx.machine) {
                true => &mut out.here,
                false => &mut out.elsewhere,
            };
            let mut told = HashSet::new();
            let mut others: Vec<(&String, &&String)> = others.iter().collect();
            others.sort();
            for (low, below) in others {
                let above = low
                    .match_indices('/')
                    .find_map(|(at, _)| names.get(&low[..at]));
                if let Some(file) = above.filter(|file| told.insert(**file)) {
                    out.push(format!(
                        "files: {}/{file} is a file, and {}/{below} lies in a folder of the same name; {} cannot have both, so take one of them out",
                        one.rel,
                        two.rel,
                        listing(&both)
                    ));
                }
            }
        }
    }
    out
}

fn links_below(ctx: &Ctx, rel: &str, out: &mut Vec<String>) {
    for path in ctx.sys.list_dir(&ctx.repo.join(rel)).unwrap_or_default() {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
            continue;
        };
        let at = format!("{rel}/{name}");
        let (link, dir) = (ctx.sys.is_symlink(&path), ctx.sys.is_dir(&path));
        if link && dir {
            out.push(format!(
                "{at} is a symbolic link to a folder, so heimr skips the files in it"
            ));
        } else if link && !ctx.sys.exists(&path) {
            out.push(format!(
                "{at} is a symbolic link to a file that does not exist, so heimr skips it"
            ));
        } else if link && repo_link(ctx, &at).is_some() {
            out.push(format!(
                "{at} is a symbolic link that leads out of the repository or into .git, so heimr does not read it"
            ));
        } else if dir && !link && !in_git(&name) {
            links_below(ctx, &at, out);
        }
    }
}

pub fn skipped_links(ctx: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    for f in layer_folders(ctx).unwrap_or_default() {
        match f.folder {
            Folder::Missing => {}
            Folder::Linked(link) => out.push(skipped_layer(&link, &f.layer)),
            Folder::Files(_) => links_below(ctx, &f.rel, &mut out),
        }
    }
    let mut seen = HashSet::new();
    out.retain(|note| seen.insert(note.clone()));
    out
}

fn skipped_layer(link: &Path, layer: &Layer) -> String {
    format!(
        "{} is a symbolic link inside the repository, so heimr skips the files of {}",
        link.display(),
        layer.label()
    )
}

pub fn sources(ctx: &Ctx) -> Result<BTreeMap<String, Layer>> {
    refuse_bad_dir(ctx)?;
    let mut out = BTreeMap::new();
    for layer in ctx.own_chain() {
        match folder(ctx, &ctx.desired.files_dir, &layer)? {
            Folder::Missing => {}
            Folder::Linked(link) => crate::ui::warn(&skipped_layer(&link, &layer)),
            Folder::Files(files) => {
                for rel in files {
                    out.insert(rel, layer.clone());
                }
            }
        }
    }
    Ok(out)
}

fn name_of(ctx: &Ctx, copy: &Copy) -> Option<String> {
    if copy.link.is_some() || ctx.sys.is_symlink(&copy.path) {
        return None;
    }
    let dir = ctx.sys.resolve(&layer_dir(ctx, &copy.layer));
    let stored = ctx.sys.resolve(&copy.path);
    let name = stored.strip_prefix(&dir).ok()?;
    Some(name.to_string_lossy().into_owned())
}

fn stored_name(ctx: &Ctx, rel: &str) -> Option<String> {
    if !safe_rel(rel) {
        return None;
    }
    name_of(ctx, &deciding(ctx, rel)?).filter(|name| name != rel)
}

pub fn spelled(ctx: &Ctx, rel: &str, to: Option<&Layer>) -> String {
    let own = to.map(|layer| copy_in(ctx, layer, rel));
    let own = own.filter(|c| ctx.sys.exists(&c.path) && !ctx.sys.is_dir(&c.path));
    match own.or_else(|| deciding(ctx, rel)) {
        Some(copy) => name_of(ctx, &copy).unwrap_or_else(|| rel.to_string()),
        None => crate::folder_add::spelled(ctx, rel),
    }
}

pub fn clear_folders<'a>(ctx: &Ctx, gone: impl Iterator<Item = &'a Copy>) {
    let mut folders: BTreeSet<PathBuf> = BTreeSet::new();
    for copy in gone {
        let top = layer_dir(ctx, &copy.layer);
        let above = copy.path.ancestors().skip(1);
        let inside = above.take_while(|at| *at != top && at.starts_with(&top));
        folders.extend(inside.map(Path::to_path_buf));
    }
    for folder in folders.iter().rev() {
        let empty = ctx.sys.list_dir(folder).is_ok_and(|held| held.is_empty());
        if empty && !ctx.sys.is_symlink(folder) {
            let _ = ctx.sys.remove(&folder.join(".DS_Store"));
            let _ = ctx.sys.run("/bin/rmdir", &[&folder.to_string_lossy()]);
        }
    }
}

pub fn add_stored_names(ctx: &mut Ctx) {
    let modes: Vec<(String, String)> = ctx
        .desired
        .files_mode
        .iter()
        .filter_map(|(rel, mode)| Some((stored_name(ctx, rel)?, mode.clone())))
        .collect();
    let stored = |list: &[String]| -> Vec<String> {
        list.iter()
            .filter_map(|rel| stored_name(ctx, rel))
            .collect()
    };
    let early = stored(&ctx.desired.files_early);
    let secrets = stored(&ctx.desired.files_secrets);
    for (rel, mode) in modes {
        ctx.desired.files_mode.entry(rel).or_insert(mode);
    }
    ctx.desired.files_early.extend(early);
    ctx.desired.files_secrets.extend(secrets);
}

pub fn all_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    if dir_problem(&ctx.desired.files_dir).is_some() {
        return Vec::new();
    }
    ctx.every_layer()
        .iter()
        .map(|l| layer_dir(ctx, l))
        .collect()
}
