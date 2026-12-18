use crate::casks::{self, quoted_after};
use crate::config::cask_name;
use crate::ctx::Ctx;
use crate::search::{Kind, Pkg};
use std::path::{Path, PathBuf};

const INDEXED: [&str; 2] = ["homebrew/core", "homebrew/cask"];
const FORMULA_DIRS: [&str; 2] = ["Formula", "HomebrewFormula"];

#[derive(Debug, Clone)]
pub struct TapPkg {
    pub tap: String,
    pub pkg: Pkg,
}

impl TapPkg {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.tap, self.pkg.name)
    }

    fn is(&self, kind: Kind, tap: &str, name: &str) -> bool {
        self.pkg.kind == kind && self.tap.eq_ignore_ascii_case(tap) && self.pkg.name == name
    }
}

fn first_quoted(text: &str, key: &str) -> String {
    let start = format!("{key} ");
    text.lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with(&start))
        .find_map(|l| quoted_after(l, key))
        .unwrap_or_default()
}

pub fn formula_from(name: &str, text: &str) -> Pkg {
    let mut p = Pkg::named(Kind::Formula, name);
    p.desc = first_quoted(text, "desc");
    p.homepage = first_quoted(text, "homepage");
    p.version = first_quoted(text, "version");
    p
}

pub fn cask_from(name: &str, text: &str) -> Pkg {
    let parsed = casks::parse_cask(text);
    let mut p = Pkg::named(Kind::Cask, name);
    p.desc = first_quoted(text, "desc");
    p.homepage = first_quoted(text, "homepage");
    p.version = parsed
        .version
        .map(|v| v.trim_start_matches(':').to_string())
        .unwrap_or_default();
    p.apps = parsed.apps;
    p.names = text
        .lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with("name "))
        .filter_map(|l| quoted_after(l, "name"))
        .collect();
    p.auto_updates = text.lines().any(|l| l.trim() == "auto_updates true");
    p.pkg = text.lines().any(|l| l.trim_start().starts_with("pkg \""));
    p
}

fn text_of(ctx: &Ctx, path: &Path) -> String {
    ctx.sys
        .read(path)
        .ok()
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn ruby_name(path: &Path) -> Option<String> {
    let rb = path.extension().is_some_and(|e| e == "rb");
    path.file_stem()
        .filter(|_| rb)
        .map(|s| s.to_string_lossy().into_owned())
}

fn names_in(ctx: &Ctx, dir: &Path) -> Vec<String> {
    ctx.sys
        .list_dir(dir)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect()
}

fn folders_in(ctx: &Ctx, dir: &Path) -> Vec<String> {
    names_in(ctx, dir)
        .into_iter()
        .filter(|n| ctx.sys.is_dir(&dir.join(n)))
        .collect()
}

fn ruby_files(ctx: &Ctx, dir: &Path) -> Vec<(String, PathBuf)> {
    ctx.sys
        .list_files(dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| ruby_name(&f).map(|n| (n, dir.join(f))))
        .collect()
}

fn top_ruby_files(ctx: &Ctx, dir: &Path) -> Vec<(String, PathBuf)> {
    names_in(ctx, dir)
        .into_iter()
        .map(|n| dir.join(n))
        .filter(|p| !ctx.sys.is_dir(p))
        .filter_map(|p| ruby_name(&p).map(|n| (n, p)))
        .collect()
}

fn formula_files(ctx: &Ctx, dir: &Path) -> Vec<(String, PathBuf)> {
    match FORMULA_DIRS
        .iter()
        .map(|d| dir.join(d))
        .find(|d| ctx.sys.is_dir(d))
    {
        Some(d) => ruby_files(ctx, &d),
        None => top_ruby_files(ctx, dir),
    }
}

fn packages_in(ctx: &Ctx, tap: &str, dir: &Path) -> Vec<TapPkg> {
    let formulae = formula_files(ctx, dir)
        .into_iter()
        .map(|(name, path)| formula_from(&name, &text_of(ctx, &path)));
    let casks = ruby_files(ctx, &dir.join(casks::DIR))
        .into_iter()
        .map(|(name, path)| cask_from(&name, &text_of(ctx, &path)));
    formulae
        .chain(casks)
        .map(|pkg| TapPkg {
            tap: tap.to_string(),
            pkg,
        })
        .collect()
}

fn taps_root(ctx: &Ctx) -> Option<PathBuf> {
    let out = ctx
        .sys
        .run("brew", &["--repository"])
        .ok()
        .filter(|o| o.ok())?;
    let root = PathBuf::from(out.stdout_str().trim()).join("Library/Taps");
    ctx.sys.is_dir(&root).then_some(root)
}

fn tapped(ctx: &Ctx) -> Vec<(String, PathBuf)> {
    let Some(root) = taps_root(ctx) else {
        return vec![];
    };
    let mut out = Vec::new();
    for user in folders_in(ctx, &root) {
        for folder in folders_in(ctx, &root.join(&user)) {
            let short = folder.strip_prefix("homebrew-").unwrap_or(&folder);
            out.push((format!("{user}/{short}"), root.join(&user).join(&folder)));
        }
    }
    out
}

pub fn own_casks_behind(ctx: &Ctx, tokens: &[&str]) -> Vec<String> {
    let Some((own, _)) = &ctx.tap else {
        return vec![];
    };
    let Some((_, dir)) = tapped(ctx)
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(own))
    else {
        return vec![];
    };
    let read = |root: &Path, token: &str| {
        let file = root.join(casks::DIR).join(format!("{token}.rb"));
        ctx.sys.read(&file).ok().flatten()
    };
    let behind = || -> Vec<String> {
        tokens
            .iter()
            .filter(|t| read(&ctx.repo, t).is_some() && read(&dir, t) != read(&ctx.repo, t))
            .map(|t| t.to_string())
            .collect()
    };
    if behind().is_empty() {
        return vec![];
    }
    let place = dir.to_string_lossy();
    let _ = ctx.sys.run_env(
        "git",
        &["-C", &place, "pull", "--ff-only", "--quiet"],
        &crate::runner::BREW_ENV,
    );
    behind()
}

pub fn remote_of(ctx: &Ctx, tap: &str) -> Option<String> {
    let (name, dir) = tapped(ctx)
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(tap))?;
    let out = ctx
        .sys
        .run(
            "git",
            &["-C", &dir.to_string_lossy(), "remote", "get-url", "origin"],
        )
        .ok()
        .filter(|o| o.ok())?;
    let url = out.stdout_str().trim().to_string();
    let (user, short) = name.split_once('/')?;
    let usual = format!("github.com/{user}/homebrew-{short}").to_lowercase();
    let plain = url.to_lowercase();
    let plain = plain.trim_end_matches(".git");
    (!url.is_empty() && !plain.ends_with(&usual)).then_some(url)
}

pub fn own_casks(ctx: &Ctx) -> Vec<TapPkg> {
    let Some((tap, _)) = &ctx.tap else {
        return vec![];
    };
    ruby_files(ctx, &ctx.repo.join(casks::DIR))
        .into_iter()
        .map(|(name, path)| TapPkg {
            tap: tap.clone(),
            pkg: cask_from(&name, &text_of(ctx, &path)),
        })
        .collect()
}

fn add_listed(ctx: &Ctx, found: &mut Vec<TapPkg>) {
    for (_, p) in ctx.config.all_packages() {
        let formulae = p.formulae.iter().map(|f| (Kind::Formula, f.as_str()));
        let casks = p.casks.iter().map(|c| (Kind::Cask, cask_name(c)));
        for (kind, full) in formulae.chain(casks) {
            let Some((tap, name)) = full.rsplit_once('/').filter(|_| !full.starts_with('-')) else {
                continue;
            };
            if !found.iter().any(|t| t.is(kind, tap, name)) {
                found.push(TapPkg {
                    tap: tap.to_string(),
                    pkg: Pkg::named(kind, name),
                });
            }
        }
    }
}

pub fn tap_packages(ctx: &Ctx) -> Vec<TapPkg> {
    let mut found = own_casks(ctx);
    let own_tap = ctx.tap.as_ref().map(|(tap, _)| tap.to_lowercase());
    for (tap, dir) in tapped(ctx) {
        let low = tap.to_lowercase();
        if INDEXED.contains(&low.as_str()) || own_tap.as_deref() == Some(low.as_str()) {
            continue;
        }
        found.extend(packages_in(ctx, &tap, &dir));
    }
    add_listed(ctx, &mut found);
    found
}

pub fn kind_of(ctx: &Ctx, full: &str) -> Option<Kind> {
    let mut kinds: Vec<Kind> = tap_packages(ctx)
        .iter()
        .filter(|t| t.full_name().eq_ignore_ascii_case(full))
        .map(|t| t.pkg.kind)
        .collect();
    kinds.dedup();
    match kinds.as_slice() {
        [kind] => Some(*kind),
        _ => None,
    }
}
