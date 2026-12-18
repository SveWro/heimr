use crate::areas::packages::{self, Installed, PackageKind};
use crate::areas::AreaKind;
use crate::by_hand::{self, Scan};
use crate::commands::names_entry;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::output::{n, shell_quote};
use crate::runner::{self, Item, Outcome, Tool};
use crate::search;
use crate::ui::{self, Failure, Mark};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
enum Way {
    Cask,
    Formula,
    AppStore,
    Code,
    Npm,
    Go(Vec<PathBuf>),
    Uv,
    Hand(Vec<PathBuf>),
}

const GROUPS: [&str; 8] = [
    "casks",
    "formulae",
    "Mac App Store apps",
    "VSCode extensions",
    "npm packages",
    "Go packages",
    "uv tools",
    "apps installed by hand",
];

impl Way {
    fn group(&self) -> &'static str {
        match self {
            Way::Cask => GROUPS[0],
            Way::Formula => GROUPS[1],
            Way::AppStore => GROUPS[2],
            Way::Code => GROUPS[3],
            Way::Npm => GROUPS[4],
            Way::Go(_) => GROUPS[5],
            Way::Uv => GROUPS[6],
            Way::Hand(_) => GROUPS[7],
        }
    }
}

#[derive(Debug, Clone)]
struct Target {
    id: EntryId,
    name: String,
    way: Way,
}

enum Refusal {
    Unknown(String),
    Listed(String),
    Ignored(String),
    Cargo(String),
    Dependency(String),
    Several(String, Vec<String>),
    Installer(PathBuf),
    Part(String, String, Vec<String>),
}

impl Refusal {
    fn failure(&self, ctx: &Ctx, zap: bool) -> Failure {
        let (what, why, commands) = match self {
            Refusal::Unknown(name) => (
                format!("No unmanaged package is named {name:?}"),
                "heimr prune takes the names that heimr status shows as unmanaged".to_string(),
                vec!["heimr status packages".to_string()],
            ),
            Refusal::Listed(id) => (
                format!("{id} is in the repo"),
                "heimr prune removes only what the repo does not list; take it out of heimr.toml first"
                    .to_string(),
                Vec::new(),
            ),
            Refusal::Ignored(name) => (
                format!("{name} is listed under [packages] ignore"),
                "prune keeps what that list names; take it out of the list first".to_string(),
                Vec::new(),
            ),
            Refusal::Cargo(name) => (
                format!("cargo/{name} is a Cargo crate"),
                format!("prune does not remove Cargo crates; run cargo uninstall {name} instead"),
                Vec::new(),
            ),
            Refusal::Dependency(name) => (
                format!("{name} was installed as a dependency"),
                "Homebrew installed it for other formulae, so heimr leaves it to Homebrew"
                    .to_string(),
                Vec::new(),
            ),
            Refusal::Several(name, ids) => (
                format!("{name:?} names more than one package"),
                format!("name one of them: {}", ids.join(", ")),
                Vec::new(),
            ),
            Refusal::Part(app, token, apps) => (
                format!("{app} is one of several apps of the cask {token}"),
                format!("heimr removes only whole casks, and this one includes {}", and_list(apps)),
                vec![format!(
                    "heimr prune {}{}",
                    shell_quote(token),
                    if zap { " --zap" } else { "" }
                )],
            ),
            Refusal::Installer(app) => (
                format!("{} came with an installer", shown(ctx, app)),
                "the installer put more on this Mac than the app, so heimr does not move it to the Trash; the uninstaller that came with it removes all of it"
                    .to_string(),
                Vec::new(),
            ),
        };
        Failure {
            what,
            why: vec![why],
            commands,
        }
    }
}

#[derive(Debug, Default)]
struct Leftovers {
    inside: Vec<PathBuf>,
    outside: Vec<PathBuf>,
    kept: Vec<PathBuf>,
    broad: Vec<String>,
    odd: Vec<String>,
    stays: Vec<PathBuf>,
    no_home: bool,
}

const KEPT: [&str; 104] = [
    ".bash_history",
    ".bash_profile",
    ".bashrc",
    ".cache",
    ".cargo",
    ".CFUserTextEncoding",
    ".config",
    ".gitconfig",
    ".gnupg",
    ".local",
    ".local/bin",
    ".local/share",
    ".local/state",
    ".npm",
    ".profile",
    ".rustup",
    ".ssh",
    ".Trash",
    ".zprofile",
    ".zsh_history",
    ".zshenv",
    ".zshrc",
    "Applications",
    "Desktop",
    "Developer",
    "Documents",
    "Downloads",
    "Library",
    "Library/Accounts",
    "Library/Application Scripts",
    "Library/Application Support",
    "Library/Application Support/AddressBook",
    "Library/Application Support/CallHistoryDB",
    "Library/Application Support/CloudDocs",
    "Library/Application Support/com.apple.sharedfilelist",
    "Library/Application Support/com.apple.TCC",
    "Library/Application Support/CrashReporter",
    "Library/Application Support/FileProvider",
    "Library/Application Support/iCloud",
    "Library/Application Support/Knowledge",
    "Library/Application Support/MobileSync",
    "Library/Assistants",
    "Library/Audio",
    "Library/Autosave Information",
    "Library/Biome",
    "Library/Caches",
    "Library/Calendars",
    "Library/CallServices",
    "Library/CloudStorage",
    "Library/ColorPickers",
    "Library/ColorSync",
    "Library/Components",
    "Library/Compositions",
    "Library/Containers",
    "Library/Contextual Menu Items",
    "Library/Cookies",
    "Library/Daemon Containers",
    "Library/Developer",
    "Library/Dictionaries",
    "Library/Documentation",
    "Library/DoNotDisturb",
    "Library/Favorites",
    "Library/FileProvider",
    "Library/Filesystems",
    "Library/Fonts",
    "Library/Frameworks",
    "Library/Group Containers",
    "Library/HTTPStorages",
    "Library/IdentityServices",
    "Library/Image Capture",
    "Library/Input Methods",
    "Library/Internet Plug-Ins",
    "Library/Keyboard",
    "Library/Keyboard Layouts",
    "Library/Keychains",
    "Library/LaunchAgents",
    "Library/Logs",
    "Library/Logs/DiagnosticReports",
    "Library/Mail",
    "Library/Messages",
    "Library/Metadata",
    "Library/Mobile Documents",
    "Library/Mobile Documents/com~apple~CloudDocs",
    "Library/Passes",
    "Library/PDF Services",
    "Library/Photos",
    "Library/PreferencePanes",
    "Library/Preferences",
    "Library/Preferences/ByHost",
    "Library/Printers",
    "Library/QuickLook",
    "Library/Reminders",
    "Library/Safari",
    "Library/Saved Application State",
    "Library/Screen Savers",
    "Library/Scripts",
    "Library/Services",
    "Library/Sharing",
    "Library/Shortcuts",
    "Library/Sounds",
    "Library/Spelling",
    "Library/Suggestions",
    "Library/WebKit",
    "Library/Workflows",
];

const OTHERS: [&str; 6] = [
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Sites",
    "Library/Voices",
];

const BROAD: usize = 10;

fn standard(rel: &Path) -> bool {
    let rel = rel.to_string_lossy().to_lowercase();
    rel.is_empty()
        || rel == ".trash"
        || rel.starts_with(".trash/")
        || KEPT
            .iter()
            .chain(OTHERS.iter())
            .any(|k| k.to_lowercase() == rel)
}

fn read_all(ctx: &Ctx) -> Result<(Installed, Scan, Vec<Entry>)> {
    let inst = packages::read_installed(ctx.sys)?;
    let idx = search::load_index(ctx.sys).ok().flatten();
    let scan = by_hand::scan(ctx, Some(&inst), idx.as_ref());
    let entries = packages::entries_from(ctx, &inst, idx.as_ref(), &scan)?;
    Ok((inst, scan, entries))
}

fn copies(scan: &Scan, e: &Entry, app: Option<&str>) -> Vec<PathBuf> {
    let Some(token) = e.id.package_of(PackageKind::Cask) else {
        return Vec::new();
    };
    if !matches!(e.mac, Some(Val::Manual(_))) {
        return Vec::new();
    }
    let mut found: Vec<PathBuf> = scan
        .apps
        .iter()
        .filter(|a| !a.listed && a.cask == token)
        .filter(|a| app.is_none_or(|name| app_name(&a.path) == name))
        .map(|a| a.path.clone())
        .collect();
    found.sort();
    found.dedup();
    found
}

fn app_names(apps: &[PathBuf]) -> Vec<String> {
    let mut names: Vec<String> = apps.iter().map(|a| app_name(a)).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn strip_kind(name: &str, kind: PackageKind) -> Option<&str> {
    name.strip_prefix(kind.name())
        .and_then(|r| r.strip_prefix('/').or_else(|| r.strip_prefix(' ')))
}

fn without_formula(name: &str) -> &str {
    strip_kind(name, PackageKind::Formula).unwrap_or(name)
}

const KINDS: [PackageKind; 8] = [
    PackageKind::Formula,
    PackageKind::Cask,
    PackageKind::Mas,
    PackageKind::Vscode,
    PackageKind::Npm,
    PackageKind::Go,
    PackageKind::Uv,
    PackageKind::Cargo,
];

fn without_kind(name: &str) -> &str {
    KINDS
        .iter()
        .find_map(|k| strip_kind(name, *k))
        .unwrap_or(name)
}

fn app_name(path: &Path) -> String {
    by_hand::bare(
        &path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

fn named_by(e: &Entry, scan: &Scan, name: &str) -> bool {
    names_entry(e, name)
        || e.id
            .package_of(PackageKind::Vscode)
            .is_some_and(|id| id.eq_ignore_ascii_case(name))
        || !copies(scan, e, Some(name)).is_empty()
}

fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

fn same_name(listed: &str, name: &str) -> bool {
    let base = |s: &str| s.split('[').next().unwrap_or(s).to_string();
    let (listed, name) = (base(listed), base(without_kind(name)));
    if listed.contains('/') && name.contains('/') {
        listed.eq_ignore_ascii_case(&name)
    } else {
        short(&listed).eq_ignore_ascii_case(short(&name))
    }
}

fn resolve(
    ctx: &Ctx,
    inst: &Installed,
    scan: &Scan,
    entries: &[Entry],
    name: &str,
) -> Result<Target, Refusal> {
    let found: Vec<&Entry> = entries.iter().filter(|e| named_by(e, scan, name)).collect();
    if let Some(e) = found.iter().find(|e| e.repo.is_some()) {
        return Err(Refusal::Listed(e.id.to_string()));
    }
    let mut ids: Vec<String> = found.iter().map(|e| e.id.to_string()).collect();
    ids.sort();
    ids.dedup();
    if ids.len() > 1 {
        return Err(Refusal::Several(name.to_string(), ids));
    }
    let Some(e) = found.first() else {
        return Err(unmatched(ctx, inst, scan, name));
    };
    let Some((kind, rest)) = e.id.package() else {
        return Err(Refusal::Unknown(name.to_string()));
    };
    let way = way_of(ctx, scan, e, (kind, rest), name)?;
    let shown = match &way {
        Way::AppStore => format!("{} ({rest})", e.display.as_deref().unwrap_or(rest)),
        Way::Hand(apps) => {
            let mut names = app_names(apps);
            if names.len() == 1 {
                names.remove(0)
            } else {
                rest.to_string()
            }
        }
        _ => rest.to_string(),
    };
    Ok(Target {
        id: e.id.clone(),
        name: shown,
        way,
    })
}

fn unmatched(ctx: &Ctx, inst: &Installed, scan: &Scan, name: &str) -> Refusal {
    let ignore = &ctx.desired.ignore;
    let ignored = ignore.iter().any(|i| same_name(i, name))
        || inst.mas.as_ref().is_some_and(|list| {
            list.iter()
                .any(|(id, title)| title == name && ignore.contains(&id.to_string()))
        })
        || scan.apps.iter().any(|a| {
            !a.listed
                && app_name(&a.path) == name
                && packages::ignores(&ctx.desired, PackageKind::Cask, &a.cask)
        });
    if ignored {
        return Refusal::Ignored(name.to_string());
    }
    if inst.formulae.contains(without_formula(name)) {
        return Refusal::Dependency(name.to_string());
    }
    Refusal::Unknown(name.to_string())
}

fn way_of(
    ctx: &Ctx,
    scan: &Scan,
    e: &Entry,
    (kind, rest): (PackageKind, &str),
    name: &str,
) -> Result<Way, Refusal> {
    Ok(match kind {
        PackageKind::Formula => Way::Formula,
        PackageKind::Cask if matches!(e.mac, Some(Val::Manual(_))) => {
            let apps = copies(scan, e, None);
            if apps.is_empty() {
                return Err(Refusal::Unknown(name.to_string()));
            }
            if let Some(app) = apps.iter().find(|a| !by_hand::receipts(ctx, a).is_empty()) {
                return Err(Refusal::Installer(app.clone()));
            }
            let names = app_names(&apps);
            if !names_entry(e, name) && names.len() > 1 {
                return Err(Refusal::Part(name.to_string(), rest.to_string(), names));
            }
            Way::Hand(apps)
        }
        PackageKind::Cask => Way::Cask,
        PackageKind::Mas => Way::AppStore,
        PackageKind::Vscode => Way::Code,
        PackageKind::Npm => Way::Npm,
        PackageKind::Go => Way::Go(Vec::new()),
        PackageKind::Uv => Way::Uv,
        PackageKind::Cargo => return Err(Refusal::Cargo(rest.to_string())),
        PackageKind::Tap => return Err(Refusal::Unknown(name.to_string())),
    })
}

fn glob(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|i| glob(&pattern[1..], &name[i..])),
        Some('?') => !name.is_empty() && glob(&pattern[1..], &name[1..]),
        Some(c) => name.first() == Some(c) && glob(&pattern[1..], &name[1..]),
    }
}

fn wild(s: &str) -> bool {
    s.contains(['*', '?', '[', '{'])
}

fn expand(ctx: &Ctx, pattern: &str) -> Option<Vec<PathBuf>> {
    if pattern.split('/').any(|part| part == "..") {
        return None;
    }
    let path = ctx.expand_home(pattern);
    let (Some(parent), Some(last)) = (path.parent(), path.file_name()) else {
        return None;
    };
    let last = last.to_string_lossy().into_owned();
    if wild(&parent.to_string_lossy()) || last.contains(['[', '{']) {
        return None;
    }
    if !wild(&last) {
        return Some(if ctx.sys.exists(&path) {
            vec![path]
        } else {
            Vec::new()
        });
    }
    let want: Vec<char> = last.chars().collect();
    Some(
        ctx.sys
            .list_dir(parent)
            .unwrap_or_default()
            .into_iter()
            .filter(|child| {
                child.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy();
                    (!n.starts_with('.') || last.starts_with('.'))
                        && glob(&want, &n.chars().collect::<Vec<_>>())
                })
            })
            .collect(),
    )
}

fn cask_artifacts(ctx: &Ctx, token: &str) -> Option<Vec<serde_json::Value>> {
    let o = ctx
        .sys
        .run_env(
            "brew",
            &["info", "--cask", "--json=v2", token],
            &runner::BREW_ENV,
        )
        .ok()
        .filter(|o| o.ok())?;
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).ok()?;
    v["casks"].get(0)?["artifacts"].as_array().cloned()
}

fn leftovers(ctx: &Ctx, token: &str, apps: &[PathBuf]) -> Option<Leftovers> {
    let artifacts = cask_artifacts(ctx, token)?;
    let patterns = zap_patterns(&artifacts);
    let home_ok = home_ok(ctx);
    let mut out = Leftovers {
        no_home: !home_ok,
        stays: staying_apps(ctx, &artifacts, apps),
        ..Leftovers::default()
    };
    for pattern in &patterns {
        let Some(found) = expand(ctx, pattern) else {
            out.odd.push(pattern.clone());
            continue;
        };
        let parent = ctx.expand_home(pattern);
        let parent = parent.parent().unwrap_or(Path::new("/"));
        let wide = parent.strip_prefix(&ctx.home).map(standard).unwrap_or(true);
        if wild(pattern) && wide && found.len() > BROAD {
            out.broad.push(pattern.clone());
            continue;
        }
        for path in found {
            match path.strip_prefix(&ctx.home) {
                _ if !home_ok => out.outside.push(path),
                Ok(rest) if standard(rest) => out.kept.push(path),
                Ok(_) => out.inside.push(path),
                Err(_) => out.outside.push(path),
            }
        }
    }
    for list in [&mut out.inside, &mut out.outside, &mut out.kept] {
        list.sort();
        list.dedup();
    }
    Some(out)
}

fn zap_patterns(artifacts: &[serde_json::Value]) -> Vec<String> {
    let mut patterns: Vec<String> = Vec::new();
    for stanza in artifacts
        .iter()
        .flat_map(|a| a["zap"].as_array().into_iter().flatten())
    {
        for key in ["trash", "delete"] {
            match &stanza[key] {
                serde_json::Value::String(s) => patterns.push(s.clone()),
                serde_json::Value::Array(list) => {
                    patterns.extend(list.iter().filter_map(|x| x.as_str()).map(String::from))
                }
                _ => {}
            }
        }
    }
    patterns
}

fn bundled_apps(ctx: &Ctx, artifacts: &[serde_json::Value]) -> Vec<PathBuf> {
    let bundles = crate::bundles::from_artifacts(artifacts);
    by_hand::installed_apps(ctx)
        .into_iter()
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                bundles
                    .iter()
                    .any(|b| b.eq_ignore_ascii_case(&n.to_string_lossy()))
            })
        })
        .collect()
}

fn staying_apps(ctx: &Ctx, artifacts: &[serde_json::Value], apps: &[PathBuf]) -> Vec<PathBuf> {
    let mut stays: Vec<PathBuf> = bundled_apps(ctx, artifacts)
        .into_iter()
        .filter(|p| !apps.contains(p))
        .collect();
    stays.sort();
    stays.dedup();
    stays
}

fn running<'a>(ctx: &Ctx, apps: &'a [PathBuf]) -> Option<Option<&'a PathBuf>> {
    let o = ctx
        .sys
        .run("ps", &["-A", "-o", "comm="])
        .ok()
        .filter(|o| o.ok())?;
    let text = o.stdout_str();
    Some(apps.iter().find(|app| {
        let inside = format!("{}/", app.display());
        text.lines().any(|l| l.trim_start().starts_with(&inside))
    }))
}

fn writable(ctx: &Ctx, app: &Path) -> bool {
    ctx.sys
        .run("test", &["-w", &app.to_string_lossy()])
        .map(|o| o.ok())
        .unwrap_or(false)
}

fn foreign(ctx: &Ctx, app: &Path) -> bool {
    let id = |cmd: &str, args: &[&str]| {
        ctx.sys
            .run(cmd, args)
            .ok()
            .filter(|o| o.ok())
            .map(|o| o.stdout_str().trim().to_string())
    };
    matches!(
        (id("stat", &["-f", "%u", &app.to_string_lossy()]), id("id", &["-u"])),
        (Some(owner), Some(me)) if owner != me
    )
}

fn app_management() -> String {
    let arrow = if ui::out().utf8 { "→" } else { ">" };
    format!("Allow it under System Settings {arrow} Privacy & Security {arrow} App Management, then reopen the terminal.")
}

fn running_failure(app: &Path, names: &[String], zap: bool) -> Failure {
    Failure {
        what: format!("{} is running", app_name(app)),
        why: vec!["quit it, then run the command again".to_string()],
        commands: vec![command(names, zap)],
    }
}

fn blocker(
    ctx: &Ctx,
    names: &[String],
    zap: bool,
    t: &Target,
    apps: &[PathBuf],
) -> Option<Failure> {
    match running(ctx, apps) {
        Some(Some(app)) => return Some(running_failure(app, names, zap)),
        None => {
            return Some(Failure {
                what: format!("heimr could not tell whether {} is running", t.name),
                why: vec!["ps did not answer, so heimr leaves the app where it is".to_string()],
                commands: vec![command(names, zap)],
            })
        }
        Some(None) => {}
    }
    let app = apps.iter().find(|a| !writable(ctx, a))?;
    Some(if foreign(ctx, app) {
        Failure {
            what: format!("{} belongs to another user", shown(ctx, app)),
            why: vec![
                "the terminal may not change it; the Finder moves it to the Trash after asking for an administrator password"
                    .to_string(),
            ],
            commands: Vec::new(),
        }
    } else {
        Failure {
            what: format!("The terminal may not move {} to the Trash", shown(ctx, app)),
            why: vec![app_management()],
            commands: Vec::new(),
        }
    })
}

fn left_in_place(ctx: &Ctx, l: &Leftovers) {
    if !l.stays.is_empty() && !l.inside.is_empty() {
        ui::note(&format!(
            "left in place, because {} of the same cask {} on this Mac: {}",
            tildes(ctx, &l.stays),
            if l.stays.len() == 1 { "stays" } else { "stay" },
            tildes(ctx, &l.inside)
        ));
    }
    if !l.kept.is_empty() {
        ui::note(&format!(
            "left in place, standard folders: {}",
            tildes(ctx, &l.kept)
        ));
    }
    if !l.outside.is_empty() {
        ui::note(&if l.no_home {
            format!(
                "left in place, because heimr cannot tell which folder is your home: {}",
                tildes(ctx, &l.outside)
            )
        } else {
            format!(
                "left in place, outside your home folder: {}",
                tildes(ctx, &l.outside)
            )
        });
    }
    if !l.broad.is_empty() {
        ui::note(&format!(
            "left in place, these patterns match too much: {}",
            l.broad.join(", ")
        ));
    }
    if !l.odd.is_empty() {
        ui::note(&format!(
            "left in place, patterns heimr does not follow: {}",
            l.odd.join(", ")
        ));
    }
}

fn command(names: &[String], zap: bool) -> String {
    let mut c = String::from("heimr prune");
    for name in names {
        c.push(' ');
        c.push_str(&shell_quote(name));
    }
    if zap {
        c.push_str(" --zap");
    }
    c.push_str(" --yes");
    c
}

fn home_ok(ctx: &Ctx) -> bool {
    ctx.home.is_absolute() && ctx.home.components().count() >= 3
}

fn shown(ctx: &Ctx, path: &Path) -> String {
    if home_ok(ctx) {
        ui::tilde(&ctx.home, path)
    } else {
        path.display().to_string()
    }
}

fn tildes(ctx: &Ctx, paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| shown(ctx, p))
        .collect::<Vec<_>>()
        .join(", ")
}

fn reason(o: &crate::system::Output) -> String {
    [o.stderr.as_str(), &o.stdout_str()]
        .iter()
        .flat_map(|t| t.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("Error:").trim().to_string())
        .unwrap_or_else(|| format!("exit {}", o.code))
}

fn trash(ctx: &Ctx, paths: &[PathBuf], stop: bool) -> Option<String> {
    let mut args: Vec<String> = if stop {
        vec!["-s".to_string()]
    } else {
        Vec::new()
    };
    args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match ctx.sys.run("/usr/bin/trash", &args) {
        Ok(o) if o.ok() => None,
        Ok(o) => Some(reason(&o)),
        Err(e) => Some(e.to_string()),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PruneOptions {
    pub zap: bool,
    pub yes: bool,
}

impl PruneOptions {
    pub fn zap(self, zap: bool) -> Self {
        PruneOptions { zap, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        PruneOptions { yes, ..self }
    }
}

pub fn named(ctx: &Ctx, names: &[String], options: PruneOptions) -> Result<i32> {
    let PruneOptions { zap, yes } = options;
    if !ctx.is_managed(AreaKind::Packages) {
        bail!("packages are not managed on this Mac (manage.packages = false); nothing to prune");
    }
    let spinner = ui::Spinner::start("reading what is installed");
    let read = read_all(ctx);
    spinner.stop();
    let (inst, scan, entries) = read?;
    let mut targets: Vec<Target> = Vec::new();
    let mut refused: Vec<Refusal> = Vec::new();
    for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        match resolve(ctx, &inst, &scan, &entries, name) {
            Ok(t) if targets.iter().any(|x| x.id == t.id) => {}
            Ok(t) => targets.push(t),
            Err(r) => refused.push(r),
        }
    }
    if !refused.is_empty() {
        for r in &refused {
            ui::failure(&r.failure(ctx, zap));
        }
        let unknown = refused.iter().all(|r| matches!(r, Refusal::Unknown(_)));
        return Ok(if unknown { 4 } else { 2 });
    }
    if targets.is_empty() {
        bail!("name the packages to remove, as heimr status shows them");
    }
    if targets.iter().any(|t| matches!(t.way, Way::Go(_))) {
        go_paths(ctx, &mut targets);
    }
    targets.sort_by_key(|t| GROUPS.iter().position(|g| *g == t.way.group()));
    let rest = leftovers_of(ctx, &targets);
    let casks = cask_facts_of(ctx, &targets);
    if zap {
        zap_notes(&targets, &casks);
    }
    if yes {
        if let Some(open) = open_cask(ctx, names, zap, &casks) {
            ui::failure(&open);
            return Ok(2);
        }
        remove(ctx, names, &targets, &rest, zap)
    } else {
        preview(ctx, names, &targets, &rest, zap)
    }
}

struct CaskFacts {
    zap: Vec<String>,
    apps: Vec<PathBuf>,
}

fn cask_facts(ctx: &Ctx, token: &str) -> Option<CaskFacts> {
    let artifacts = cask_artifacts(ctx, token)?;
    Some(CaskFacts {
        apps: bundled_apps(ctx, &artifacts),
        zap: zap_patterns(&artifacts),
    })
}

fn cask_facts_of(ctx: &Ctx, targets: &[Target]) -> Vec<(String, Option<CaskFacts>)> {
    targets
        .iter()
        .filter(|t| matches!(t.way, Way::Cask))
        .map(|t| (t.name.clone(), cask_facts(ctx, &t.name)))
        .collect()
}

fn zap_notes(targets: &[Target], casks: &[(String, Option<CaskFacts>)]) {
    for (name, facts) in casks {
        match facts {
            Some(f) if f.zap.is_empty() => ui::note(&format!(
                "{name} names no leftovers, so --zap removes nothing more"
            )),
            Some(f) => ui::note(&format!(
                "--zap lets Homebrew delete the leftovers {name} names, for good and outside your home folder too: {}",
                f.zap.join(", ")
            )),
            None => ui::note(&format!(
                "Homebrew did not say which leftovers {name} has; --zap deletes whatever its cask names"
            )),
        }
    }
    if let Some(t) = targets.iter().find(|t| matches!(t.way, Way::Formula)) {
        ui::note(&format!(
            "--zap applies to casks and apps; {} is a formula and is removed as usual",
            t.name
        ));
    }
}

fn open_cask(
    ctx: &Ctx,
    names: &[String],
    zap: bool,
    casks: &[(String, Option<CaskFacts>)],
) -> Option<Failure> {
    let apps: Vec<PathBuf> = casks
        .iter()
        .filter_map(|(_, facts)| facts.as_ref())
        .flat_map(|f| f.apps.iter().cloned())
        .collect();
    if apps.is_empty() {
        return None;
    }
    match running(ctx, &apps) {
        Some(Some(app)) => Some(running_failure(app, names, zap)),
        Some(None) => None,
        None => Some(Failure {
            what: "heimr could not tell whether an app of these casks is running".to_string(),
            why: vec!["ps did not answer, so heimr leaves the casks where they are".to_string()],
            commands: vec![command(names, zap)],
        }),
    }
}

fn go_paths(ctx: &Ctx, targets: &mut [Target]) {
    let found = packages::go_binaries(ctx.sys)
        .ok()
        .flatten()
        .unwrap_or_default();
    for t in targets.iter_mut() {
        let name = t.name.clone();
        if let Way::Go(paths) = &mut t.way {
            *paths = found
                .iter()
                .filter(|(_, module)| *module == name)
                .map(|(p, _)| p.clone())
                .collect();
        }
    }
}

fn leftovers_of(ctx: &Ctx, targets: &[Target]) -> HashMap<EntryId, Option<Leftovers>> {
    targets
        .iter()
        .filter(|t| matches!(t.way, Way::Hand(_)))
        .filter_map(|t| {
            let token = t.id.package_of(PackageKind::Cask)?;
            let Way::Hand(apps) = &t.way else {
                return None;
            };
            Some((t.id.clone(), leftovers(ctx, token, apps)))
        })
        .collect()
}

fn preview(
    ctx: &Ctx,
    names: &[String],
    targets: &[Target],
    rest: &HashMap<EntryId, Option<Leftovers>>,
    zap: bool,
) -> Result<i32> {
    let rows: Vec<(String, String)> = GROUPS
        .iter()
        .filter_map(|group| {
            let shown: Vec<String> = targets
                .iter()
                .filter(|t| t.way.group() == *group)
                .map(|t| match &t.way {
                    Way::Hand(apps) => format!("{} ({})", t.name, tildes(ctx, apps)),
                    _ => t.name.clone(),
                })
                .collect();
            (!shown.is_empty()).then(|| (group.to_string(), shown.join(", ")))
        })
        .collect();
    ui::facts(&rows);
    if targets
        .iter()
        .any(|t| matches!(t.way, Way::Formula | Way::Cask))
    {
        ui::note("Homebrew removes only what is named and leaves dependencies installed");
    }
    for t in targets {
        if let Way::Hand(apps) = &t.way {
            hand_notes(ctx, t, apps);
            leftover_notes(ctx, t, rest.get(&t.id).and_then(Option::as_ref), zap);
        }
    }
    ui::blank();
    ui::hint(&command(names, zap), "removes what is listed above");
    ui::done(Mark::Skip, "Preview only; nothing was removed.");
    Ok(2)
}

fn hand_notes(ctx: &Ctx, t: &Target, apps: &[PathBuf]) {
    ui::note(&format!(
        "{} {} to the Trash",
        tildes(ctx, apps),
        if apps.len() == 1 { "goes" } else { "go" }
    ));
    match running(ctx, apps) {
        Some(Some(app)) => ui::note(&format!(
            "{} is running; quit it before heimr moves it",
            app_name(app)
        )),
        None => ui::note(&format!(
            "heimr could not tell whether {} is running, so --yes leaves it where it is",
            t.name
        )),
        Some(None) => {}
    }
    if let Some(app) = apps.iter().find(|a| !writable(ctx, a)) {
        ui::note(&if foreign(ctx, app) {
            format!(
                "{} belongs to another user, so heimr cannot move it",
                shown(ctx, app)
            )
        } else {
            format!(
                "the terminal may not move {} yet. {}",
                shown(ctx, app),
                app_management()
            )
        });
    }
}

fn leftover_notes(ctx: &Ctx, t: &Target, leftovers: Option<&Leftovers>, zap: bool) {
    match leftovers {
        Some(l) if zap => {
            if !l.inside.is_empty() && l.stays.is_empty() {
                ui::note(&format!(
                    "--zap moves these leftovers to the Trash as well: {}",
                    tildes(ctx, &l.inside)
                ));
            }
            left_in_place(ctx, l);
        }
        Some(l) if !l.inside.is_empty() && l.stays.is_empty() => ui::note(&format!(
            "{} has {} in your home folder; --zap moves {} to the Trash as well",
            t.name,
            n(l.inside.len(), "leftover", "leftovers"),
            if l.inside.len() == 1 { "it" } else { "them" }
        )),
        None if zap => ui::note(&format!(
            "Homebrew did not say which leftovers {} has, so only the app goes to the Trash",
            t.name
        )),
        _ => {}
    }
}

fn brew_items(list: &[&Target]) -> Vec<Item> {
    list.iter()
        .map(|t| Item::new(&t.name, short(&t.name), ""))
        .collect()
}

fn still_there(ctx: &Ctx, t: &Target, after: Option<&Installed>) -> Option<bool> {
    let listed = |list: Option<&Vec<String>>, case: bool| {
        list.map(|l| {
            l.iter().any(|x| {
                if case {
                    x == &t.name
                } else {
                    x.eq_ignore_ascii_case(&t.name)
                }
            })
        })
    };
    match &t.way {
        Way::Hand(apps) => Some(apps.iter().any(|a| ctx.sys.exists(a))),
        Way::Go(paths) => Some(paths.is_empty() || paths.iter().any(|p| ctx.sys.exists(p))),
        Way::Formula => after.map(|i| i.formulae.contains(&t.name)),
        Way::Cask => after.map(|i| i.casks.contains(&t.name)),
        Way::AppStore => {
            let id: u64 = t.id.package_of(PackageKind::Mas)?.parse().ok()?;
            after?.mas.as_ref().map(|m| m.contains_key(&id))
        }
        Way::Code => listed(after?.vscode.as_ref(), false),
        Way::Npm => listed(after?.npm.as_ref(), true),
        Way::Uv => listed(after?.uv.as_ref(), true),
    }
}

fn remove(
    ctx: &Ctx,
    names: &[String],
    targets: &[Target],
    rest: &HashMap<EntryId, Option<Leftovers>>,
    zap: bool,
) -> Result<i32> {
    let blocked: Vec<Failure> = targets
        .iter()
        .filter_map(|t| match &t.way {
            Way::Hand(apps) => blocker(ctx, names, zap, t, apps),
            _ => None,
        })
        .collect();
    if !blocked.is_empty() {
        for f in &blocked {
            ui::failure(f);
        }
        return Ok(1);
    }
    let of = |way: Way| -> Vec<&Target> { targets.iter().filter(|t| t.way == way).collect() };
    let casks = of(Way::Cask);
    let apps = of(Way::AppStore);
    let mut run = Removing {
        ctx,
        targets,
        rest,
        zap,
        reported: HashMap::new(),
        reasons: HashMap::new(),
        logs: Vec::new(),
    };
    let rights = (!casks.is_empty())
        .then(|| runner::Rights::ask(ctx, "removing apps may need administrator rights"));
    run.brew(
        &casks,
        "--cask",
        rights.as_ref().is_some_and(runner::Rights::held),
    );
    drop(rights);
    run.brew(&of(Way::Formula), "--formula", false);
    let skipped = run.store_step(&apps);
    run.tools();
    let moved = run.trash_files();
    let tried: Vec<&Target> = targets
        .iter()
        .filter(|t| !skipped.iter().any(|s| s.id == t.id))
        .collect();
    let (gone, unchecked) = run.check(&tried, &moved);
    Ok(run.finish(Count {
        tried: tried.len(),
        gone,
        unchecked,
        skipped: skipped.len(),
    }))
}

type Moved = HashMap<EntryId, (usize, Vec<PathBuf>)>;

struct Removing<'a> {
    ctx: &'a Ctx<'a>,
    targets: &'a [Target],
    rest: &'a HashMap<EntryId, Option<Leftovers>>,
    zap: bool,
    reported: HashMap<EntryId, bool>,
    reasons: HashMap<EntryId, String>,
    logs: Vec<PathBuf>,
}

struct Count {
    tried: usize,
    gone: usize,
    unchecked: usize,
    skipped: usize,
}

impl Removing<'_> {
    fn remember(&mut self, list: &[&Target], run: &Result<Outcome>) {
        match run {
            Ok(o) => {
                for (t, seen) in list.iter().zip(&o.reported) {
                    *self.reported.entry(t.id.clone()).or_default() |= *seen;
                }
                self.logs.extend(o.log.clone());
            }
            Err(e) => {
                for t in list {
                    self.reasons.insert(t.id.clone(), e.to_string());
                }
            }
        }
    }

    fn brew(&mut self, list: &[&Target], kind: &str, rooted: bool) {
        if list.is_empty() {
            return;
        }
        let ctx = self.ctx;
        let mut env: Vec<(&str, &str)> = runner::BREW_ENV.to_vec();
        env.push(("HOMEBREW_NO_AUTOREMOVE", "1"));
        let mut args = vec!["uninstall", kind, "--force"];
        if self.zap && kind == "--cask" {
            args.push("--zap");
        }
        args.extend(list.iter().map(|t| t.name.as_str()));
        let items = brew_items(list);
        let run = |rooted: bool| {
            runner::run(
                ctx,
                &runner::Job {
                    tag: "prune",
                    title: "Removing",
                    tool: Tool::Brew,
                    cmd: "brew",
                    args: &args,
                    env: &env,
                    items: &items,
                    keep_root: rooted,
                },
            )
        };
        let first = run(rooted);
        let again = first
            .as_ref()
            .ok()
            .and_then(|o| runner::rights_again(ctx, o, rooted, &items));
        self.remember(list, &first);
        if let Some(_rights) = again {
            let second = run(true);
            self.remember(list, &second);
        }
    }

    fn store_step<'t>(&mut self, apps: &[&'t Target]) -> Vec<&'t Target> {
        if apps.is_empty() {
            return Vec::new();
        }
        let rights = runner::Rights::ask(
            self.ctx,
            "removing App Store apps needs administrator rights",
        );
        if !rights.held() {
            left_out_note(apps);
            return apps.to_vec();
        }
        self.app_store(apps);
        Vec::new()
    }

    fn app_store(&mut self, apps: &[&Target]) {
        let items: Vec<Item> = apps.iter().map(|t| store_item(t)).collect();
        let mas = match runner::mas_for_root(self.ctx) {
            Ok(m) => m,
            Err(why) => {
                self.remember(apps, &Err(anyhow::Error::msg(why)));
                return;
            }
        };
        let mut args = vec!["-n", mas.as_str(), "uninstall"];
        args.extend(items.iter().map(|i| i.key.as_str()));
        let run = runner::run(
            self.ctx,
            &runner::Job {
                tag: "prune",
                title: "App Store",
                tool: Tool::AppStore,
                cmd: runner::SUDO,
                args: &args,
                env: &[],
                items: &items,
                keep_root: true,
            },
        );
        self.remember(apps, &run);
    }

    fn tools(&mut self) {
        for t in self.targets {
            let (cmd, args): (&str, Vec<&str>) = match t.way {
                Way::Code => ("code", vec!["--uninstall-extension", &t.name]),
                Way::Npm => ("npm", vec!["uninstall", "-g", &t.name]),
                Way::Uv => ("uv", vec!["tool", "uninstall", &t.name]),
                _ => continue,
            };
            ui::progress(&format!("removing {}", t.name));
            match self.ctx.sys.run(cmd, &args) {
                Ok(o) if o.ok() => {}
                Ok(o) => {
                    self.reasons.insert(t.id.clone(), reason(&o));
                }
                Err(e) => {
                    self.reasons.insert(t.id.clone(), e.to_string());
                }
            }
        }
    }

    fn trash_files(&mut self) -> Moved {
        let mut moved = Moved::new();
        for t in self.targets {
            let paths = match &t.way {
                Way::Go(paths) => paths.clone(),
                Way::Hand(apps) => apps.clone(),
                _ => continue,
            };
            if paths.is_empty() {
                self.reasons.insert(
                    t.id.clone(),
                    "heimr found no program file for it".to_string(),
                );
                continue;
            }
            ui::progress(&format!("moving {} to the Trash", t.name));
            if let Some(why) = trash(self.ctx, &paths, true) {
                self.reasons.insert(t.id.clone(), why);
                continue;
            }
            if paths.iter().any(|p| self.ctx.sys.exists(p)) {
                continue;
            }
            if let Some(entry) = self.trash_leftovers(t) {
                moved.insert(t.id.clone(), entry);
            }
        }
        moved
    }

    fn leftovers(&self, t: &Target) -> Option<&Leftovers> {
        self.rest.get(&t.id).filter(|_| self.zap)?.as_ref()
    }

    fn trash_leftovers(&self, t: &Target) -> Option<(usize, Vec<PathBuf>)> {
        let l = self.leftovers(t)?;
        if !l.stays.is_empty() {
            return None;
        }
        if !l.inside.is_empty() {
            let _ = trash(self.ctx, &l.inside, false);
        }
        let stayed: Vec<PathBuf> = l
            .inside
            .iter()
            .filter(|p| self.ctx.sys.exists(p))
            .cloned()
            .collect();
        Some((l.inside.len() - stayed.len(), stayed))
    }

    fn check(&self, tried: &[&Target], moved: &Moved) -> (usize, usize) {
        let after = packages::read_installed(self.ctx.sys).ok();
        let mut gone = 0;
        let mut unchecked = 0;
        for t in tried {
            match (&t.way, still_there(self.ctx, t, after.as_ref())) {
                (Way::Hand(apps), Some(state)) => {
                    if !state {
                        gone += 1;
                    }
                    self.hand_marks(t, apps, moved);
                }
                (_, Some(false)) => {
                    gone += 1;
                    if !self.reported.get(&t.id).copied().unwrap_or(false) {
                        ui::mark(Mark::Ok, &format!("{} removed", t.name));
                    }
                }
                (_, Some(true)) => ui::mark(Mark::Fail, &self.still(t, &t.name)),
                (_, None) => {
                    unchecked += 1;
                    ui::mark(Mark::Warn, &format!("not checked: {}", t.name));
                }
            }
        }
        (gone, unchecked)
    }

    fn still(&self, t: &Target, name: &str) -> String {
        match self.reasons.get(&t.id) {
            Some(why) => format!("still there: {name} ({why})"),
            None => format!("still there: {name}"),
        }
    }

    fn hand_marks(&self, t: &Target, apps: &[PathBuf], moved: &Moved) {
        for name in app_names(apps) {
            if apps
                .iter()
                .any(|a| app_name(a).eq_ignore_ascii_case(&name) && self.ctx.sys.exists(a))
            {
                ui::mark(Mark::Fail, &self.still(t, &name));
            } else {
                ui::mark(Mark::Ok, &format!("{name} is in the Trash"));
            }
        }
        if let Some((count, stayed)) = moved.get(&t.id) {
            if *count > 0 {
                ui::note(&format!(
                    "moved {} of {} to the Trash",
                    n(*count, "leftover", "leftovers"),
                    t.name
                ));
            }
            if !stayed.is_empty() {
                ui::note(&format!(
                    "still there from {}: {}",
                    t.name,
                    tildes(self.ctx, stayed)
                ));
            }
        }
        if let Some(l) = self.leftovers(t) {
            left_in_place(self.ctx, l);
        }
    }

    fn show_logs(&mut self) {
        self.logs.sort();
        self.logs.dedup();
        for p in &self.logs {
            ui::note(&format!("the full output is in {}", shown(self.ctx, p)));
        }
    }

    fn finish(&mut self, count: Count) -> i32 {
        let Count {
            tried,
            gone,
            unchecked,
            skipped,
        } = count;
        let failed = tried - gone - unchecked;
        if failed > 0 {
            self.show_logs();
        }
        let left = left_out_text(skipped);
        if unchecked > 0 {
            ui::done(
                Mark::Warn,
                &format!(
                    "Removed {gone} of {}, but could not check {unchecked}{left}.",
                    n(tried, "package", "packages")
                ),
            );
            return 1;
        }
        if tried == 0 {
            ui::done(
                Mark::Skip,
                &format!(
                    "Nothing removed; {} {} left out.",
                    n(skipped, "App Store app", "App Store apps"),
                    if skipped == 1 { "was" } else { "were" }
                ),
            );
            return 2;
        }
        ui::done(
            if failed > 0 {
                Mark::Fail
            } else if skipped > 0 {
                Mark::Warn
            } else {
                Mark::Ok
            },
            &if failed == 0 {
                format!("Removed {}{left}.", n(gone, "package", "packages"))
            } else {
                format!("Removed {gone} of {tried}; {failed} still there{left}.")
            },
        );
        if failed > 0 {
            1
        } else if skipped > 0 {
            2
        } else {
            0
        }
    }
}

fn left_out_text(skipped: usize) -> String {
    if skipped == 0 {
        String::new()
    } else {
        format!(
            "; {} left out because no password was given",
            n(skipped, "App Store app", "App Store apps")
        )
    }
}

fn store_item(t: &Target) -> Item {
    let id =
        t.id.package_of(PackageKind::Mas)
            .map(str::to_string)
            .unwrap_or_else(|| t.id.to_string());
    let id = id.as_str();
    let label = t.name.rsplit_once(" (").map(|(n, _)| n).unwrap_or(&t.name);
    let mut item = Item::new(id, label, "");
    item.names = vec![id.to_string(), label.to_string()];
    item
}

fn left_out_note(skipped: &[&Target]) {
    ui::note(&format!(
        "left out because {} a password: {}; run heimr prune in a terminal to enter it",
        if skipped.len() == 1 {
            "it needs"
        } else {
            "they need"
        },
        skipped
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
}
