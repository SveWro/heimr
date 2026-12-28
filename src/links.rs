use crate::copies;
use crate::ctx::Ctx;
use crate::ui;
use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct Linked {
    pub leads: String,
    pub there: bool,
}

impl Linked {
    pub fn words(&self) -> String {
        match self.there {
            true => format!("a link to {}", self.leads),
            false => format!("a link to {}, where nothing is", self.leads),
        }
    }
}

pub enum Way {
    Free,
    Over(Linked),
    Shut(PathBuf),
}

pub fn target(at: &Path, raw: &Path) -> PathBuf {
    let folder = at.parent().unwrap_or(Path::new("/"));
    let mut out = PathBuf::new();
    for part in folder.join(raw).components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn shown(ctx: &Ctx, at: &Path, raw: &Path) -> String {
    ui::flat(&ui::tilde(&ctx.home, &target(at, raw)))
}

pub fn way(ctx: &Ctx, rel: &str) -> Way {
    let Some(at) = copies::mac_link(ctx, rel) else {
        return Way::Free;
    };
    let raw = ctx.sys.read_link(&at);
    let to_a_file = at == ctx.home.join(rel) && !ctx.sys.is_dir(&at) && !ctx.sys.is_odd(&at);
    match raw.filter(|_| to_a_file) {
        Some(raw) => Way::Over(Linked {
            leads: shown(ctx, &at, &raw),
            there: ctx.sys.exists(&at),
        }),
        None => Way::Shut(at),
    }
}

pub fn over(ctx: &Ctx, rel: &str) -> Option<Linked> {
    match way(ctx, rel) {
        Way::Over(linked) => Some(linked),
        _ => None,
    }
}

pub fn write(ctx: &Ctx, rel: &str, data: &[u8], mode: Option<u32>) -> Result<()> {
    let at = ctx.home.join(rel);
    match over(ctx, rel) {
        Some(_) => {
            let had = ctx.sys.mode_of(&at).map(|m| m & 0o777);
            ctx.sys.over_link(&at, data, mode.or(had))
        }
        None => ctx.sys.write(&at, data, mode),
    }
}
