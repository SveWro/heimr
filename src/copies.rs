use crate::ctx::{safe_name, safe_rel, Ctx};
use crate::tomlutil::Layer;
use anyhow::Result;
use std::collections::BTreeMap;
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

pub fn dir_problem(dir: &str) -> Option<String> {
    let git = |part: std::path::Component| part.as_os_str().eq_ignore_ascii_case(".git");
    if Path::new(dir).components().any(git) {
        return Some(format!(
            "files.dir {dir:?} lies in .git, where Git keeps its own files; use a folder such as files/home"
        ));
    }
    (!safe_rel(dir)).then(|| format!("files.dir {dir:?} is not a folder inside the repository"))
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
        Layer::Shared => base,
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

fn first_link(ctx: &Ctx, base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut at = base.to_path_buf();
    for part in parts {
        at = at.join(part);
        if ctx.sys.is_symlink(&at) {
            return Some(at);
        }
    }
    None
}

pub fn repo_link(ctx: &Ctx, rel: &str) -> Option<PathBuf> {
    let mut folders = parts(rel);
    folders.pop()?;
    if let Some(link) = first_link(ctx, &ctx.repo, &folders) {
        return Some(link);
    }
    let at = ctx.repo.join(rel);
    let leaves =
        ctx.sys.is_symlink(&at) && !ctx.sys.resolve(&at).starts_with(ctx.sys.resolve(&ctx.repo));
    leaves.then_some(at)
}

pub fn mac_link(ctx: &Ctx, rel: &str) -> Option<PathBuf> {
    first_link(ctx, &ctx.home, &parts(rel))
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
    let holds = |l: &Layer| {
        let path = copy_in(ctx, l, rel).path;
        ctx.sys.exists(&path) && !ctx.sys.is_dir(&path)
    };
    crate::layers::deciding(&ctx.chain(), &holds).map(|l| copy_in(ctx, &l, rel))
}

pub fn folder(ctx: &Ctx, dir: &str, layer: &Layer) -> Result<Folder> {
    let rel = layer_rel_from(dir, layer);
    let path = ctx.repo.join(&rel);
    if !ctx.sys.is_dir(&path) {
        return Ok(Folder::Missing);
    }
    if let Some(link) = first_link(ctx, &ctx.repo, &parts(&rel)) {
        return Ok(Folder::Linked(link));
    }
    Ok(Folder::Files(
        ctx.sys
            .list_files(&path)?
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
    ))
}

pub fn sources(ctx: &Ctx) -> Result<BTreeMap<String, Layer>> {
    refuse_bad_dir(ctx)?;
    let mut out = BTreeMap::new();
    for layer in ctx.chain() {
        match folder(ctx, &ctx.desired.files_dir, &layer)? {
            Folder::Missing => {}
            Folder::Linked(link) => crate::ui::warn(&format!(
                "{} is a symbolic link inside the repository, so heimr skips the files of {}",
                link.display(),
                layer.label()
            )),
            Folder::Files(files) => {
                for rel in files {
                    out.insert(rel, layer.clone());
                }
            }
        }
    }
    Ok(out)
}

pub fn all_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    let mut dirs = vec![layer_dir(ctx, &Layer::Shared)];
    for p in ctx.config.root.profile.keys() {
        dirs.push(layer_dir(ctx, &Layer::Profile(p.clone())));
    }
    for m in ctx.config.root.machine.keys() {
        dirs.push(layer_dir(ctx, &Layer::Machine(m.clone())));
    }
    dirs
}
