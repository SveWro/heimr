use crate::areas::packages::Installed;
use crate::ctx::Ctx;
use crate::plistutil;
use crate::search::{Index, Kind, Pkg};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub path: PathBuf,
    pub cask: String,
    pub appdir: Option<String>,
    pub listed: bool,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub apps: Vec<App>,
    pub owned: Vec<(PathBuf, String)>,
    pub managed: Vec<PathBuf>,
    pub owned_dirs: Vec<PathBuf>,
    pub toolbox: Vec<String>,
    pub ipad: Vec<String>,
    pub no_cask: Vec<PathBuf>,
}

pub fn installed_apps(ctx: &Ctx) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let is_app = |p: &Path| p.extension().map(|e| e == "app").unwrap_or(false);
    for root in [
        PathBuf::from("/Applications"),
        ctx.home.join("Applications"),
    ] {
        let Ok(children) = ctx.sys.list_dir(&root) else {
            continue;
        };
        for child in children {
            if is_app(&child) {
                out.push(child);
            } else if ctx.sys.is_dir(&child) {
                if let Ok(sub) = ctx.sys.list_dir(&child) {
                    out.extend(sub.into_iter().filter(|p| is_app(p)));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn bundle_id(ctx: &Ctx, app: &Path) -> Option<String> {
    let bytes = ctx.sys.read(&app.join("Contents/Info.plist")).ok()??;
    plistutil::parse_dict(&bytes)
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .map(String::from)
}

pub fn receipts(ctx: &Ctx, app: &Path) -> Vec<String> {
    let Ok(o) = ctx
        .sys
        .run("pkgutil", &["--file-info", &app.to_string_lossy()])
    else {
        return Vec::new();
    };
    if !o.ok() {
        return Vec::new();
    }
    o.stdout_str()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pkgid:"))
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

pub fn bare(name: &str) -> String {
    name.trim_end_matches(".app").to_string()
}

pub fn app_key(name: &str) -> String {
    bare(name).to_lowercase()
}

#[derive(Default)]
struct Names {
    files: HashSet<String>,
    display: HashSet<String>,
}

impl Names {
    fn has(&self, file: &str) -> bool {
        self.files.contains(&app_key(file)) || self.display.contains(&bare(file))
    }

    fn extend(&mut self, other: Names) {
        self.files.extend(other.files);
        self.display.extend(other.display);
    }
}

pub fn appdir_of(ctx: &Ctx, app: &Path) -> Option<String> {
    let parent = app.parent()?;
    if parent == Path::new("/Applications") {
        return None;
    }
    Some(crate::ui::tilde(&ctx.home, parent))
}

fn short(token: &str) -> &str {
    token.rsplit('/').next().unwrap_or(token)
}

pub fn scan(ctx: &Ctx, inst: Option<&Installed>, idx: Option<&Index>) -> Scan {
    let installed = installed_apps(ctx);
    let look = Lookup::new(ctx, inst, idx);
    let mut out = Scan {
        managed: installed
            .iter()
            .filter(|a| {
                look.probe_names
                    .has(&a.file_name().unwrap_or_default().to_string_lossy())
            })
            .cloned()
            .collect(),
        owned_dirs: look.owned_dirs.clone(),
        ..Scan::default()
    };
    for app in &installed {
        look.sort(&mut out, app);
    }
    out
}

struct Lookup<'a> {
    ctx: &'a Ctx<'a>,
    idx: Option<&'a Index>,
    managed_apps: Names,
    probe_names: Names,
    owned_dirs: Vec<PathBuf>,
    listed_dirs: Vec<(PathBuf, String)>,
    installed_short: HashSet<String>,
    installed_pkgids: HashSet<String>,
    blocked: HashSet<String>,
    listed_names: Vec<(String, Names)>,
    by_file: HashMap<String, String>,
    by_display: HashMap<String, String>,
    toolbox: bool,
    user_apps: PathBuf,
}

impl<'a> Lookup<'a> {
    fn new(ctx: &'a Ctx<'a>, inst: Option<&Installed>, idx: Option<&'a Index>) -> Self {
        let own = crate::casks::own_casks(ctx).unwrap_or_default();
        let names_of = |token: &str, with_display: bool| cask_names(idx, &own, token, with_display);
        let tokens: Vec<String> = inst.map(|i| i.cask_tokens.clone()).unwrap_or_default();
        let from_brew = || Names {
            files: inst
                .map(|i| i.cask_apps.iter().map(|a| app_key(a)).collect())
                .unwrap_or_default(),
            display: HashSet::new(),
        };
        let mut managed_apps = from_brew();
        let mut probe_names = from_brew();
        for t in &tokens {
            managed_apps.extend(names_of(t, true));
            probe_names.extend(names_of(t, false));
        }
        let casks: Vec<&Pkg> = tokens
            .iter()
            .filter_map(|t| idx.and_then(|i| i.get(Kind::Cask, short(t))))
            .collect();
        let (by_file, by_display) = cask_maps(idx);
        Lookup {
            ctx,
            idx,
            managed_apps,
            probe_names,
            owned_dirs: owned_dirs(ctx, &casks),
            listed_dirs: listed_dirs(ctx, idx),
            installed_short: tokens.iter().map(|t| short(t).to_string()).collect(),
            installed_pkgids: casks
                .iter()
                .flat_map(|p| p.pkgutil.iter().cloned())
                .collect(),
            blocked: casks
                .iter()
                .flat_map(|p| p.conflicts.iter().cloned())
                .collect(),
            listed_names: ctx
                .desired
                .casks
                .iter()
                .map(|c| (c.name.clone(), names_of(&c.name, true)))
                .collect(),
            by_file,
            by_display,
            toolbox: ctx.sys.is_dir(
                &ctx.home
                    .join("Library/Application Support/JetBrains/Toolbox"),
            ),
            user_apps: ctx.home.join("Applications"),
        }
    }

    fn taken(&self, cask: &str, app: &Path) -> bool {
        let Some(p) = self.idx.and_then(|i| i.get(Kind::Cask, short(cask))) else {
            return false;
        };
        let rival = p
            .conflicts
            .iter()
            .any(|c| self.installed_short.contains(short(c)))
            || self.blocked.contains(short(cask));
        rival
            || (p.pkg
                && receipts(self.ctx, app)
                    .iter()
                    .any(|id| self.installed_pkgids.contains(id)))
    }

    fn sort(&self, out: &mut Scan, app: &Path) {
        let name = app
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let from_store = self.ctx.sys.exists(&app.join("Contents/_MASReceipt"));
        if from_store || self.in_listed_dir(out, app) || self.set_aside(out, app, &name) {
            return;
        }
        let Some((cask, listed)) = self.cask_for(out, app, &name) else {
            return;
        };
        out.apps.push(App {
            path: app.to_path_buf(),
            cask,
            appdir: appdir_of(self.ctx, app),
            listed,
        });
    }

    fn in_listed_dir(&self, out: &mut Scan, app: &Path) -> bool {
        let Some((dir, cask)) = self
            .listed_dirs
            .iter()
            .find(|(dir, _)| app.starts_with(dir) && !self.owned_dirs.iter().any(|o| o == dir))
        else {
            return false;
        };
        if !out.owned.iter().any(|(x, _)| x == dir) {
            out.owned.push((dir.clone(), cask.clone()));
        }
        true
    }

    fn set_aside(&self, out: &mut Scan, app: &Path, name: &str) -> bool {
        let ctx = self.ctx;
        if self.owned_dirs.iter().any(|o| app.starts_with(o))
            || self.managed_apps.has(name)
            || ctx.sys.exists(&app.join("Contents/_MASReceipt"))
        {
            return true;
        }
        if ctx.sys.is_dir(&app.join("Wrapper")) {
            out.ipad.push(bare(name));
            return true;
        }
        if app.starts_with("/Applications/Utilities") || name == "Safari.app" {
            return true;
        }
        if self.toolbox
            && app.starts_with(&self.user_apps)
            && bundle_id(ctx, app)
                .map(|b| b.starts_with("com.jetbrains"))
                .unwrap_or(false)
        {
            out.toolbox.push(bare(name));
            return true;
        }
        false
    }

    fn cask_for(&self, out: &mut Scan, app: &Path, name: &str) -> Option<(String, bool)> {
        let listed = self
            .listed_names
            .iter()
            .find(|(_, names)| names.has(name))
            .map(|(cask, _)| cask.clone());
        if listed.as_deref().is_some_and(|c| self.taken(c, app)) {
            return None;
        }
        match listed {
            Some(cask) => Some((cask, true)),
            None => match self
                .by_file
                .get(&app_key(name))
                .or_else(|| self.by_display.get(&bare(name)))
                .cloned()
            {
                Some(cask) if self.taken(&cask, app) => None,
                Some(cask) => Some((cask, false)),
                None => {
                    out.no_cask.push(app.to_path_buf());
                    None
                }
            },
        }
    }
}

fn cask_names(
    idx: Option<&Index>,
    own: &[(String, crate::casks::CaskFile)],
    token: &str,
    with_display: bool,
) -> Names {
    let mut n = Names::default();
    if let Some(p) = idx.and_then(|i| i.get(Kind::Cask, short(token))) {
        n.files.extend(p.apps.iter().map(|a| app_key(a)));
        if with_display {
            n.display.extend(p.names.iter().cloned());
        }
    }
    if let Some((_, c)) = own.iter().find(|(tok, _)| tok == short(token)) {
        n.files.extend(c.apps.iter().map(|a| app_key(a)));
    }
    n
}

fn owned_dirs(ctx: &Ctx, casks: &[&Pkg]) -> Vec<PathBuf> {
    casks
        .iter()
        .flat_map(|p| p.owned.iter().map(|o| ctx.expand_home(o)))
        .collect()
}

fn listed_dirs(ctx: &Ctx, idx: Option<&Index>) -> Vec<(PathBuf, String)> {
    let Some(idx) = idx else {
        return Vec::new();
    };
    ctx.desired
        .casks
        .iter()
        .filter_map(|c| {
            idx.get(Kind::Cask, short(&c.name))
                .map(|p| (p, c.name.clone()))
        })
        .flat_map(|(p, name)| {
            p.owned
                .iter()
                .map(move |o| (o.clone(), name.clone()))
                .collect::<Vec<_>>()
        })
        .map(|(o, name)| (ctx.expand_home(&o), name))
        .collect()
}

fn cask_maps(idx: Option<&Index>) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut by_file: HashMap<String, String> = HashMap::new();
    let mut by_display: HashMap<String, String> = HashMap::new();
    for p in idx.map(|i| i.pkgs.as_slice()).unwrap_or_default() {
        if p.kind == Kind::Cask {
            for a in &p.apps {
                by_file.entry(app_key(a)).or_insert_with(|| p.name.clone());
            }
            for n in &p.names {
                by_display
                    .entry(n.clone())
                    .or_insert_with(|| p.name.clone());
            }
        }
    }
    (by_file, by_display)
}
