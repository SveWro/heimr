use crate::ctx::Ctx;
use crate::ui;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const TRASH: &str = "/usr/bin/trash";

pub fn put(ctx: &Ctx, paths: &[PathBuf]) -> Result<()> {
    put_as(ctx, paths, &|path| ui::tilde(&ctx.home, path))
}

pub fn put_copy(ctx: &Ctx, path: &Path, data: &[u8]) -> Result<()> {
    let folder = ctx.sys.private_dir(&ctx.sys.temp_dir(), "undo")?;
    let copy = folder.join(path.file_name().unwrap_or_default());
    let mode = ctx.sys.mode_of(path).map(|m| m & 0o777);
    let kept = ctx.sys.write(&copy, data, mode);
    let named = |_: &Path| format!("a copy of {}", ui::tilde(&ctx.home, path));
    let put = kept.and_then(|()| put_as(ctx, &[copy], &named));
    let _ = ctx.sys.remove_private_dir(&folder);
    put
}

fn sentence(said: &str) -> Option<&str> {
    let (_, error) = said.split_once("Error Domain=")?;
    let (_, sentence) = error.split_once(" \"")?;
    let (sentence, _) = sentence.split_once("\" UserInfo=")?;
    Some(sentence)
}

fn reason(said: &str, paths: &[PathBuf], shown: &dyn Fn(&Path) -> String) -> String {
    let why = match sentence(said) {
        Some(told) => {
            let why = told.rsplit_once(" because ").map_or(told, |(_, why)| why);
            why.trim_end_matches('.').to_string()
        }
        None => paths.iter().fold(said.trim().to_string(), |text, path| {
            text.replace(&*path.to_string_lossy(), &shown(path))
        }),
    };
    ui::sanitize(&why)
}

fn put_as(ctx: &Ctx, paths: &[PathBuf], shown: &dyn Fn(&Path) -> String) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["-s".to_string()];
    args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = ctx.sys.run(TRASH, &args)?;
    let left = paths
        .iter()
        .find(|p| ctx.sys.exists(p) || ctx.sys.is_symlink(p));
    match left {
        Some(path) if out.ok() => bail!("{} was not moved to the Trash", shown(path)),
        Some(path) if out.stderr.trim().is_empty() => {
            bail!("{} was not moved to the Trash", shown(path))
        }
        Some(path) => Err(anyhow::anyhow!("{}", reason(&out.stderr, paths, shown)))
            .with_context(|| format!("{} was not moved to the Trash", shown(path))),
        None => Ok(()),
    }
}
