use crate::areas::packages::{self, Installed, PackageKind};
use crate::areas::system::{login_shell_from, OTHER_SHELL};
use crate::areas::AreaKind;
use crate::base::BASE_FILE;
use crate::bundles;
use crate::by_hand::{self, Scan};
use crate::commands::names_entry;
use crate::config::{same_listed, Desired};
use crate::copies;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::output::{n, shell_quote};
use crate::runner::{self, Item, Outcome, Tool};
use crate::search;
use crate::services::{self, Services};
use crate::ui::{self, Failure, Mark};
use crate::unicode::{composed, folded, same, UTF8};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, HashMap};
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
    Cargo,
    Hand(Vec<PathBuf>),
    Tap,
}

const GROUPS: [&str; 10] = [
    "casks",
    "formulae",
    "Mac App Store apps",
    "VSCode extensions",
    "npm packages",
    "Go packages",
    "uv tools",
    "Cargo crates",
    "apps installed by hand",
    "taps",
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
            Way::Cargo => GROUPS[7],
            Way::Hand(_) => GROUPS[8],
            Way::Tap => GROUPS[9],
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
    Listed(EntryId),
    Ignored(String, &'static str),
    TapKept(String, &'static str, Vec<String>),
    TapUsed(String, Vec<String>, Vec<String>),
    Dependency(String),
    Needed {
        name: String,
        users: Vec<String>,
        together: bool,
    },
    NeededCask {
        name: String,
        users: Vec<String>,
        together: bool,
    },
    Own(String),
    Unread(String, Vec<(&'static str, String)>),
    Several(String, Vec<String>),
    Installer(PathBuf),
    LoginShell(String, String),
    Part(String, String, Vec<String>),
}

type Words = (String, String, Vec<String>);

fn needed_words(name: &str, users: &[String], together: bool) -> Words {
    let way = if together {
        "Name what needs it as well, or mark"
    } else {
        "Mark"
    };
    (
        format!("{name} is needed by {}", and_list(&some_of(users))),
        format!("Homebrew does not remove a formula that others need. {way} {name} as a dependency, so that heimr status no longer lists it"),
        vec![format!(
            "brew tab --no-installed-on-request --formula {}",
            shell_quote(name)
        )],
    )
}

fn needed_cask_words(name: &str, users: &[String], together: bool) -> Words {
    let way = if together {
        "Name what needs it as well, or let"
    } else {
        "Let"
    };
    (
        format!("{name} is needed by {}", and_list(&some_of(users))),
        format!(
            "Homebrew does not remove a cask that others need. {way} heimr status leave {name} out"
        ),
        vec![format!("heimr ignore {}", shell_quote(name))],
    )
}

fn own_words(name: &str) -> Words {
    (
        format!("{name} is heimr itself"),
        "prune would leave the agent and everything else heimr set up on this Mac without a program; `heimr uninstall` takes that out first, and with --program the program as well".into(),
        vec!["heimr uninstall".into()],
    )
}

fn kept_tap_words(tap: &str, who: &str, names: &[String]) -> Words {
    (
        format!("The tap {tap} is still in use"),
        format!(
            "{who} {} from it, so the tap remains",
            and_list(&some_of(names))
        ),
        Vec::new(),
    )
}

fn used_tap_words(tap: &str, names: &[String], removable: &[String]) -> Words {
    let (are, them) = if names.len() == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    let quoted: Vec<String> = removable.iter().map(|n| shell_quote(n)).collect();
    (
        format!("The tap {tap} is still in use"),
        format!(
            "{} {are} installed from it, and Homebrew would uninstall {them} together with the tap{}",
            and_list(&some_of(names)),
            if quoted.is_empty() {
                ""
            } else {
                "; name the packages as well"
            }
        ),
        (!quoted.is_empty())
            .then(|| format!("heimr prune {}", quoted.join(" ")))
            .into_iter()
            .collect(),
    )
}

fn unread_words(name: &str, sources: &[(&'static str, String)]) -> Words {
    let from: Vec<String> = sources.iter().map(|(s, _)| s.to_string()).collect();
    (
        format!(
            "heimr could not read what is installed from {}",
            and_list(&from)
        ),
        format!("so it cannot determine whether {name:?} is installed from there"),
        sources.iter().map(|(_, command)| command.clone()).collect(),
    )
}

fn listed_words(ctx: &Ctx, id: &EntryId) -> Words {
    let what = format!("{id} is in the repo");
    let from_base = id
        .package()
        .filter(|_| ctx.config.from_base(&ctx.machine, id));
    match from_base {
        Some((kind, name)) => (
            what,
            format!("it comes from {BASE_FILE}, a copy of another repository; heimr remove leaves it out for this one"),
            vec![format!("heimr remove {} --type {kind}", shell_quote(name))],
        ),
        None => (
            what,
            "heimr prune removes only what the repo does not list; remove it from heimr.toml first"
                .to_string(),
            Vec::new(),
        ),
    }
}

fn ignored_words(name: &str, file: &str) -> Words {
    let why = if file == BASE_FILE {
        format!(
            "prune keeps what that list names, and the entry comes from {file}{}",
            packages::off_the_list(file)
        )
    } else {
        "prune keeps what that list names; remove it from the list first".to_string()
    };
    let what = format!("{name} is listed under [packages] ignore");
    (what, why, Vec::new())
}

fn shell_words(formula: &str, shell: &str) -> Words {
    (
        format!("{formula} remains, because {shell} is the login shell"),
        "without it new terminal windows and SSH sessions do not start; switch to another shell first, then prune it".into(),
        vec![OTHER_SHELL.into()],
    )
}

impl Refusal {
    fn failure(&self, ctx: &Ctx, zap: bool) -> Failure {
        let (what, why, commands) = match self {
            Refusal::Unknown(name) => (
                format!("No unmanaged package is named {name:?}"),
                "heimr prune takes the names that heimr status shows as unmanaged".to_string(),
                vec!["heimr status packages".to_string()],
            ),
            Refusal::Listed(id) => listed_words(ctx, id),
            Refusal::Ignored(name, file) => ignored_words(name, file),
            Refusal::TapKept(tap, who, names) => kept_tap_words(tap, who, names),
            Refusal::TapUsed(tap, names, removable) => used_tap_words(tap, names, removable),
            Refusal::Dependency(name) => (
                format!("{name} was installed as a dependency"),
                "Homebrew installed it for other formulae, so heimr leaves it to Homebrew"
                    .to_string(),
                Vec::new(),
            ),
            Refusal::Needed {
                name,
                users,
                together,
            } => needed_words(name, users, *together),
            Refusal::NeededCask {
                name,
                users,
                together,
            } => needed_cask_words(name, users, *together),
            Refusal::Own(name) => own_words(name),
            Refusal::Unread(name, sources) => unread_words(name, sources),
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
            Refusal::LoginShell(formula, shell) => shell_words(formula, shell),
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
    managed: Vec<PathBuf>,
    shared: BTreeMap<String, Vec<PathBuf>>,
    unknown: Vec<String>,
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

struct Seen {
    inst: Installed,
    idx: Option<search::Index>,
    scan: Scan,
    entries: Vec<Entry>,
}

fn read_all(ctx: &Ctx) -> Result<Seen> {
    let mut inst = packages::read_installed(ctx.sys)?;
    packages::follow_moves(ctx, &mut inst);
    let idx = search::load_index(ctx.sys).ok().flatten();
    let scan = by_hand::scan(ctx, Some(&inst), idx.as_ref());
    let entries = packages::entries_from(ctx, &inst, idx.as_ref(), &scan)?;
    Ok(Seen {
        inst,
        idx,
        scan,
        entries,
    })
}

pub enum Leaving {
    Ready(String),
    Gone,
    Stays(Failure),
}

pub fn leaving(ctx: &Ctx, names: &[String]) -> Result<Vec<Leaving>> {
    let seen = read_all(ctx)?;
    let mut out: Vec<Leaving> = Vec::new();
    let mut targets = Vec::new();
    for (at, name) in names.iter().enumerate() {
        out.push(match resolve(ctx, &seen, &composed(name)) {
            Ok(t) if matches!(t.way, Way::Hand(_)) => Leaving::Stays(Failure {
                what: format!("{} is installed by hand now", t.name),
                ..Failure::default()
            }),
            Ok(t) => {
                let id = t.id.to_string();
                targets.push((at, t));
                Leaving::Ready(id)
            }
            Err(Refusal::Unknown(_)) => Leaving::Gone,
            Err(why) => Leaving::Stays(why.failure(ctx, false)),
        });
    }
    targets.retain(|(at, t)| match held_open(ctx, &seen, t) {
        Some(what) => {
            out[*at] = Leaving::Stays(Failure {
                what,
                ..Failure::default()
            });
            false
        }
        None => true,
    });
    loop {
        let going: Vec<Target> = targets.iter().map(|(_, t)| t.clone()).collect();
        let kept = held_back(&seen, &going);
        if kept.is_empty() {
            return Ok(out);
        }
        for (id, why) in kept {
            targets.retain(|(at, t)| {
                let stays = t.id == id;
                if stays {
                    out[*at] = Leaving::Stays(why.failure(ctx, false));
                }
                !stays
            });
        }
    }
}

fn held_back(seen: &Seen, targets: &[Target]) -> Vec<(EntryId, Refusal)> {
    let mut kept = needed(seen, targets);
    kept.extend(taps_in_use(seen, targets));
    kept
}

fn store_apps(ctx: &Ctx, seen: &Seen, t: &Target) -> Vec<PathBuf> {
    let id = t.id.package_of(PackageKind::Mas);
    let Some(id) = id.and_then(|id| id.parse::<u64>().ok()) else {
        return Vec::new();
    };
    let listed = seen.inst.mas.as_ref().and_then(|all| all.get(&id));
    let named = listed.map(|name| by_hand::store_apps_named(ctx, name));
    match named {
        Some(found) if !found.is_empty() => found,
        _ => by_hand::store_apps_with_id(ctx, id),
    }
}

fn held_open(ctx: &Ctx, seen: &Seen, t: &Target) -> Option<String> {
    let apps = match t.way {
        Way::Cask => cask_facts(ctx, &t.name)?.apps,
        Way::AppStore => store_apps(ctx, seen, t),
        _ => return None,
    };
    if apps.is_empty() {
        return None;
    }
    match running(ctx, &apps) {
        Some(app) => app.map(|app| {
            format!(
                "{} is running; quit it, then run the command again",
                app_name(app)
            )
        }),
        None => Some("heimr could not determine whether the app is running".into()),
    }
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

fn some_of(names: &[String]) -> Vec<String> {
    const SHOWN: usize = 5;
    let mut shown: Vec<String> = names.iter().take(SHOWN).cloned().collect();
    if names.len() > SHOWN {
        shown.push(format!("{} more", names.len() - SHOWN));
    }
    shown
}

fn strip_kind(name: &str, kind: PackageKind) -> Option<&str> {
    name.strip_prefix(kind.name())
        .and_then(|r| r.strip_prefix('/').or_else(|| r.strip_prefix(' ')))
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
    names_entry(e, name) || !copies(scan, e, Some(name)).is_empty()
}

const SPELLED: [PackageKind; 4] = [
    PackageKind::Tap,
    PackageKind::Vscode,
    PackageKind::Uv,
    PackageKind::Cargo,
];

fn names_in_other_spelling(e: &Entry, name: &str) -> bool {
    e.id.package().is_some_and(|(kind, listed)| {
        SPELLED.contains(&kind) && same_listed(kind, listed, strip_kind(name, kind).unwrap_or(name))
    })
}

pub fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

pub fn is_heimr(formula: &str) -> bool {
    short(formula) == "heimr"
}

fn own_formula(e: &Entry) -> Option<&str> {
    let formula = e.id.package_of(PackageKind::Formula)?;
    (is_heimr(formula) && e.mac.is_some()).then_some(formula)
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

fn entries_for<'a>(seen: &'a Seen, name: &str, real: Option<&str>) -> Vec<&'a Entry> {
    let matching = |name: &str| -> Vec<&'a Entry> {
        seen.entries
            .iter()
            .filter(|e| named_by(e, &seen.scan, name))
            .collect()
    };
    let mut found = matching(name);
    if found.is_empty() {
        found = real.map(matching).unwrap_or_default();
        found.extend(
            seen.entries
                .iter()
                .filter(|e| names_in_other_spelling(e, name)),
        );
    }
    found
}

pub(crate) struct Known {
    pub(crate) kind: PackageKind,
    pub(crate) name: String,
    title: Option<String>,
}

impl Known {
    fn new(e: &Entry) -> Option<Known> {
        let (kind, name) = e.id.package()?;
        let here = kind != PackageKind::Tap && e.mac.is_some() && e.mac != Some(Val::Absent);
        here.then(|| Known {
            kind,
            name: name.to_string(),
            title: e.display.clone(),
        })
    }

    pub(crate) fn id(&self) -> String {
        format!("{}/{}", self.kind, self.name)
    }

    pub(crate) fn label(&self) -> String {
        match &self.title {
            Some(title) if self.kind == PackageKind::Mas => {
                format!("App Store {title} ({})", self.name)
            }
            _ => format!("{} {}", self.kind, self.name),
        }
    }
}

pub(crate) struct Here(Seen);

pub(crate) fn here(ctx: &Ctx) -> Result<Here> {
    read_all(&ctx.ignoring_no_packages()).map(Here)
}

impl Here {
    pub(crate) fn named(&self, ctx: &Ctx, name: &str) -> Vec<Known> {
        let mut found: Vec<&Entry> = Vec::new();
        for spelling in [name, &name.to_lowercase()] {
            let real = packages::entry_named(ctx, &self.0.inst, spelling);
            for e in entries_for(&self.0, spelling, real.as_deref()) {
                if !found.iter().any(|f| f.id == e.id) {
                    found.push(e);
                }
            }
        }
        let low = name.to_lowercase();
        let alike = |other: &str| other.to_lowercase() == low;
        let app = |a: &&by_hand::App| !a.listed && alike(&app_name(&a.path));
        let casks: Vec<&str> = self
            .0
            .scan
            .apps
            .iter()
            .filter(app)
            .map(|a| a.cask.as_str())
            .collect();
        for e in &self.0.entries {
            let titled = e.id.package_of(PackageKind::Mas).is_some()
                && e.display.as_deref().is_some_and(alike);
            let by_hand =
                e.id.package_of(PackageKind::Cask)
                    .is_some_and(|c| casks.contains(&c));
            if (titled || by_hand) && !found.iter().any(|f| f.id == e.id) {
                found.push(e);
            }
        }
        found.into_iter().filter_map(Known::new).collect()
    }

    pub(crate) fn covers(&self, ctx: &Ctx, found: &Known, entry: &str) -> bool {
        let mut d = ctx.desired.clone();
        d.ignore = vec![entry.to_string()];
        let by_title = found.kind == PackageKind::Mas
            && found
                .title
                .as_ref()
                .is_some_and(|t| t.eq_ignore_ascii_case(entry));
        by_title || packages::ignores_installed(&d, &self.0.inst, found.kind, &found.name)
    }

    pub(crate) fn directly(&self, ctx: &Ctx, found: &Known, entry: &str) -> bool {
        let mut d = ctx.desired.clone();
        d.ignore = vec![entry.to_string()];
        found.kind != PackageKind::Mas && packages::ignores(&d, found.kind, &found.name)
    }

    pub(crate) fn covered(&self, ctx: &Ctx, entry: &str) -> Vec<Known> {
        let all = self.0.entries.iter().filter_map(Known::new);
        all.filter(|f| self.covers(ctx, f, entry)).collect()
    }

    pub(crate) fn stands_for(&self, entry: &str, name: &str, kind: Option<PackageKind>) -> bool {
        let Seen { inst, scan, .. } = &self.0;
        let one = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let is = |k: PackageKind| kind.is_none_or(|only| only == k);
        let other_name = |aliases: &std::collections::HashMap<String, String>| {
            let real = |n: &str| aliases.get(&n.to_lowercase()).cloned();
            real(entry).is_some_and(|r| short(&r).eq_ignore_ascii_case(short(name)))
                || real(name).is_some_and(|r| short(&r).eq_ignore_ascii_case(short(entry)))
        };
        let app = |a: &by_hand::App| {
            one(&app_name(&a.path), name)
                && packages::ignore_matches(PackageKind::Cask, entry, &a.cask)
        };
        let title = |(id, title): (&u64, &String)| {
            (id.to_string() == entry && one(title, name))
                || (id.to_string() == name && one(title, entry))
        };
        alike(entry, name, kind)
            || (is(PackageKind::Formula) && other_name(&inst.formula_aliases))
            || (is(PackageKind::Cask) && other_name(&inst.cask_aliases))
            || (is(PackageKind::Cask) && scan.apps.iter().any(app))
            || (is(PackageKind::Mas) && inst.mas.iter().flatten().any(title))
    }
}

pub(crate) fn alike(entry: &str, name: &str, kind: Option<PackageKind>) -> bool {
    KINDS
        .iter()
        .filter(|k| kind.is_none_or(|only| only == **k))
        .any(|k| {
            packages::ignore_matches(*k, entry, name) || packages::ignore_matches(*k, name, entry)
        })
}

fn resolve(ctx: &Ctx, seen: &Seen, name: &str) -> Result<Target, Refusal> {
    let scan = &seen.scan;
    let real = packages::entry_named(ctx, &seen.inst, name);
    let found = entries_for(seen, name, real.as_deref());
    if let Some(own) = found.iter().find_map(|e| own_formula(e)) {
        return Err(Refusal::Own(own.to_string()));
    }
    if let Some(e) = found.iter().find(|e| e.repo.is_some()) {
        return Err(Refusal::Listed(e.id.clone()));
    }
    let mut ids: Vec<String> = found.iter().map(|e| e.id.to_string()).collect();
    ids.sort();
    ids.dedup();
    if ids.len() > 1 {
        return Err(Refusal::Several(name.to_string(), ids));
    }
    let Some(e) = found.first() else {
        return unmatched(ctx, seen, name, real.as_deref());
    };
    let Some((kind, rest)) = e.id.package() else {
        return Err(Refusal::Unknown(name.to_string()));
    };
    if let Some(listed) = packages::entry_with_version(&ctx.desired, &e.id) {
        return Err(Refusal::Listed(listed));
    }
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

fn unmatched(ctx: &Ctx, seen: &Seen, name: &str, real: Option<&str>) -> Result<Target, Refusal> {
    let Seen { inst, scan, .. } = seen;
    let real = real.map(without_kind);
    let ignored = |d: &Desired| {
        d.ignore.iter().any(|i| same_name(i, name))
            || [PackageKind::Formula, PackageKind::Cask].iter().any(|k| {
                std::iter::once(without_kind(name))
                    .chain(real)
                    .any(|n| packages::ignores_installed(d, inst, *k, n))
            })
            || SPELLED
                .iter()
                .any(|k| packages::ignores(d, *k, strip_kind(name, *k).unwrap_or(name)))
            || inst.mas.as_ref().is_some_and(|list| {
                list.iter()
                    .any(|(id, title)| same(title, name) && d.ignore.contains(&id.to_string()))
            })
            || scan.apps.iter().any(|a| {
                !a.listed
                    && app_name(&a.path) == name
                    && packages::ignores(d, PackageKind::Cask, &a.cask)
            })
    };
    if ignored(&ctx.desired) {
        let file = packages::ignoring_file(ctx, &ignored);
        return Err(Refusal::Ignored(name.to_string(), file));
    }
    if let Some(real) = real.filter(|r| came_along(inst, r)) {
        return Err(Refusal::Dependency(real.to_string()));
    }
    let tap = strip_kind(name, PackageKind::Tap).unwrap_or(name);
    if inst.has_tap(tap) {
        return tap_target(ctx, inst, tap.to_lowercase());
    }
    let unread = unread_sources(ctx, inst, name);
    if !unread.is_empty() {
        return Err(Refusal::Unread(name.to_string(), unread));
    }
    Err(Refusal::Unknown(name.to_string()))
}

fn ids_of(ids: &[EntryId]) -> Vec<String> {
    ids.iter().map(EntryId::to_string).collect()
}

fn tap_target(ctx: &Ctx, inst: &Installed, tap: String) -> Result<Target, Refusal> {
    let listed = packages::listed_from_tap(&ctx.desired, inst, &tap);
    if !listed.is_empty() {
        return Err(Refusal::TapKept(tap, "the repo lists", ids_of(&listed)));
    }
    let mut kept = packages::installed_from_tap(inst, &tap);
    kept.retain(|id| {
        id.package().is_some_and(|(kind, name)| {
            is_heimr(name) || packages::ignores_installed(&ctx.desired, inst, kind, name)
        })
    });
    if !kept.is_empty() {
        return Err(Refusal::TapKept(tap, "prune keeps", ids_of(&kept)));
    }
    Ok(Target {
        id: EntryId::Package(PackageKind::Tap, tap.clone()),
        name: tap,
        way: Way::Tap,
    })
}

fn taps_in_use(seen: &Seen, targets: &[Target]) -> Vec<(EntryId, Refusal)> {
    let taps = targets.iter().filter(|t| t.way == Way::Tap);
    let used = taps.filter_map(|t| {
        let mut left = packages::installed_from_tap(&seen.inst, &t.name);
        left.retain(|id| !targets.iter().any(|other| other.id == *id));
        if left.is_empty() {
            return None;
        }
        let mut removable = left.clone();
        removable.retain(|id| {
            let unlisted = |e: &&Entry| e.id == *id && e.repo.is_none();
            seen.entries.iter().any(|e| unlisted(&e))
        });
        let mut together = ids_of(&removable);
        if removable.len() == left.len() {
            together.push(t.id.to_string());
        }
        let refusal = Refusal::TapUsed(t.name.clone(), ids_of(&left), together);
        Some((t.id.clone(), refusal))
    });
    used.collect()
}

fn came_along(inst: &Installed, formula: &str) -> bool {
    inst.formulae.contains(formula) && !inst.formulae_requested.iter().any(|f| f == formula)
}

fn unread_sources(ctx: &Ctx, inst: &Installed, name: &str) -> Vec<(&'static str, String)> {
    let given = KINDS.into_iter().find(|k| strip_kind(name, *k).is_some());
    inst.unread()
        .into_iter()
        .filter(|(kind, _)| given.is_none_or(|g| g == *kind))
        .map(|(kind, source)| {
            let command = match kind {
                PackageKind::Vscode => {
                    format!("{} --list-extensions", packages::editor(ctx.sys))
                }
                PackageKind::Npm => "npm ls -g --depth=0".to_string(),
                PackageKind::Go => "go env".to_string(),
                PackageKind::Uv => "uv tool list".to_string(),
                _ => "mas list".to_string(),
            };
            (source, command)
        })
        .chain(unread_taps(inst, name))
        .collect()
}

fn unread_taps(inst: &Installed, name: &str) -> Option<(&'static str, String)> {
    let named = strip_kind(name, PackageKind::Tap).is_some();
    let like_one = without_kind(name) == name && name.split('/').count() == 2;
    (!inst.taps_read && (named || like_one)).then(|| ("the taps", "brew tap".to_string()))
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
        PackageKind::Cargo => Way::Cargo,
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
    let want: Vec<char> = composed(&last).chars().collect();
    Some(
        ctx.sys
            .list_dir(parent)
            .unwrap_or_default()
            .into_iter()
            .filter(|child| {
                child.file_name().is_some_and(|n| {
                    let n = composed(&n.to_string_lossy());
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

enum Found {
    Paths(Vec<PathBuf>),
    Broad,
    Odd,
}

fn found_by(ctx: &Ctx, pattern: &str) -> Found {
    let Some(found) = expand(ctx, pattern) else {
        return Found::Odd;
    };
    let parent = ctx.expand_home(pattern);
    let parent = parent.parent().unwrap_or(Path::new("/"));
    let wide = parent.strip_prefix(&ctx.home).map(standard).unwrap_or(true);
    if wild(pattern) && wide && found.len() > BROAD {
        return Found::Broad;
    }
    Found::Paths(found)
}

fn own_paths(ctx: &Ctx, patterns: &[String]) -> Vec<PathBuf> {
    patterns
        .iter()
        .filter_map(|p| match found_by(ctx, p) {
            Found::Paths(found) => Some(found),
            _ => None,
        })
        .flatten()
        .filter(|p| p.strip_prefix(&ctx.home).is_ok_and(|rest| !standard(rest)))
        .collect()
}

fn overlap(a: &Path, b: &Path) -> bool {
    let (a, b) = (folded(a), folded(b));
    a.starts_with(&b) || b.starts_with(&a)
}

#[derive(Debug, Default)]
struct Others {
    files: Vec<PathBuf>,
    casks: Vec<(String, Vec<PathBuf>)>,
    unknown: Vec<String>,
}

impl Others {
    fn read(ctx: &Ctx, seen: &Seen, going: &[&str]) -> Result<Others> {
        let mut out = Others::default();
        if ctx.is_managed(AreaKind::Files) {
            out.files = copies::sources(ctx)?
                .into_keys()
                .map(|rel| ctx.home.join(rel))
                .collect();
        }
        for cask in other_casks(ctx, seen, going) {
            let named = seen.inst.cask_zap.get(&cask).or_else(|| {
                let idx = seen.idx.as_ref()?;
                Some(&idx.get(search::Kind::Cask, short(&cask))?.zap)
            });
            match named {
                Some(patterns) => out.casks.push((cask, own_paths(ctx, patterns))),
                None => out.unknown.push(cask),
            }
        }
        Ok(out)
    }

    fn manage(&self, path: &Path) -> bool {
        self.files.iter().any(|f| overlap(f, path))
    }

    fn user_of(&self, path: &Path) -> Option<&String> {
        self.casks
            .iter()
            .find(|(_, paths)| paths.iter().any(|p| overlap(p, path)))
            .map(|(cask, _)| cask)
    }
}

fn other_casks(ctx: &Ctx, seen: &Seen, going: &[&str]) -> Vec<String> {
    let now = |listed: &str| {
        let low = listed.to_lowercase();
        let renamed = seen.idx.as_ref().and_then(|i| i.cask_renames.get(&low));
        let real = seen.inst.cask_aliases.get(&low).or(renamed);
        real.cloned().unwrap_or(low)
    };
    let by_hand = seen.scan.apps.iter().map(|a| a.cask.as_str());
    let listed = ctx.desired.casks.iter().map(|c| c.name.as_str());
    let mut all: Vec<String> = by_hand
        .chain(listed)
        .map(now)
        .chain(seen.inst.cask_tokens.iter().cloned())
        .filter(|cask| !going.contains(&cask.as_str()))
        .collect();
    all.sort();
    all.dedup();
    all
}

fn leftovers(ctx: &Ctx, token: &str, apps: &[PathBuf], others: &Others) -> Option<Leftovers> {
    let artifacts = cask_artifacts(ctx, token)?;
    let home_ok = home_ok(ctx);
    let mut out = Leftovers {
        no_home: !home_ok,
        stays: staying_apps(ctx, &artifacts, apps),
        unknown: others.unknown.clone(),
        ..Leftovers::default()
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for pattern in bundles::zap_from_artifacts(&artifacts) {
        match found_by(ctx, &pattern) {
            Found::Paths(found) => paths.extend(found),
            Found::Broad => out.broad.push(pattern),
            Found::Odd => out.odd.push(pattern),
        }
    }
    paths.sort();
    paths.dedup();
    for path in paths {
        let rest = path.strip_prefix(&ctx.home).ok().filter(|_| home_ok);
        let list = match (rest, others.user_of(&path)) {
            (None, _) => &mut out.outside,
            (Some(rest), _) if standard(rest) => &mut out.kept,
            _ if others.manage(&path) => &mut out.managed,
            (_, Some(cask)) => out.shared.entry(cask.clone()).or_default(),
            _ => &mut out.inside,
        };
        list.push(path);
    }
    Some(out)
}

fn bundled_apps(ctx: &Ctx, artifacts: &[serde_json::Value]) -> Vec<PathBuf> {
    let bundles = bundles::from_artifacts(artifacts);
    by_hand::installed_apps(ctx)
        .into_iter()
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                let n = by_hand::app_key(&n.to_string_lossy());
                bundles.iter().any(|b| by_hand::app_key(b) == n)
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
        .run_env("ps", &["-A", "-o", "comm="], &UTF8)
        .ok()
        .filter(|o| o.ok())?;
    let text = composed(&o.stdout_str());
    Some(apps.iter().find(|app| {
        let inside = composed(&format!("{}/", app.display()));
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
                what: format!("heimr could not determine whether {} is running", t.name),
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

fn it_or_them(count: usize) -> &'static str {
    if count == 1 {
        "it"
    } else {
        "them"
    }
}

fn left_in_place(ctx: &Ctx, l: &Leftovers) {
    if !l.stays.is_empty() && !l.inside.is_empty() {
        ui::note(&format!(
            "left in place, because {} of the same cask {} on this Mac: {}",
            tildes(ctx, &l.stays),
            if l.stays.len() == 1 {
                "remains"
            } else {
                "remain"
            },
            tildes(ctx, &l.inside)
        ));
    }
    if !l.managed.is_empty() {
        ui::note(&format!(
            "left in place, because heimr manages files there: {}",
            tildes(ctx, &l.managed)
        ));
    }
    for (cask, paths) in &l.shared {
        ui::note(&format!(
            "left in place, because {cask} uses {} too: {}",
            it_or_them(paths.len()),
            tildes(ctx, paths)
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
                "left in place, because heimr cannot determine where the home folder is: {}",
                tildes(ctx, &l.outside)
            )
        } else {
            format!(
                "left in place, outside the home folder: {}",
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
    pub undoes: bool,
}

impl PruneOptions {
    pub fn zap(self, zap: bool) -> Self {
        PruneOptions { zap, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        PruneOptions { yes, ..self }
    }

    pub fn undoes(self, undoes: bool) -> Self {
        PruneOptions { undoes, ..self }
    }
}

fn resolve_all(ctx: &Ctx, seen: &Seen, names: &[String]) -> (Vec<Target>, Vec<Refusal>) {
    let mut targets: Vec<Target> = Vec::new();
    let mut refused: Vec<Refusal> = Vec::new();
    for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        match resolve(ctx, seen, &composed(name)) {
            Ok(t) if targets.iter().any(|x| x.id == t.id) => {}
            Ok(t) => targets.push(t),
            Err(r) => refused.push(r),
        }
    }
    refused.extend(held_back(seen, &targets).into_iter().map(|(_, r)| r));
    let shell = login_shell_from(ctx.sys, &formulae_of(&targets));
    refused.extend(shell.map(|(formula, shell)| Refusal::LoginShell(formula, shell)));
    (targets, refused)
}

fn services_of(ctx: &Ctx, targets: &[Target]) -> Services {
    Services::of(ctx, &formulae_of(targets))
}

fn formulae_of(targets: &[Target]) -> Vec<&str> {
    let formulae = targets.iter().filter(|t| t.way == Way::Formula);
    formulae.map(|t| t.name.as_str()).collect()
}

#[derive(Debug, Default)]
pub struct Pruned {
    pub code: i32,
    pub present: Vec<EntryId>,
}

impl Pruned {
    fn stopped(code: i32) -> Result<Self> {
        Ok(Pruned {
            code,
            ..Pruned::default()
        })
    }
}

pub fn named(ctx: &Ctx, names: &[String], options: PruneOptions) -> Result<i32> {
    named_report(ctx, names, options).map(|p| p.code)
}

pub fn named_report(ctx: &Ctx, names: &[String], options: PruneOptions) -> Result<Pruned> {
    let PruneOptions { zap, yes, undoes } = options;
    if !ctx.is_managed(AreaKind::Packages) {
        bail!("packages are not managed on this Mac (manage.packages = false); nothing to prune");
    }
    let spinner = ui::Spinner::start("reading what is installed");
    let read = read_all(ctx);
    spinner.stop();
    let seen = read?;
    let (mut targets, refused) = resolve_all(ctx, &seen, names);
    if !refused.is_empty() {
        for r in &refused {
            ui::failure(&r.failure(ctx, zap));
        }
        return Pruned::stopped(refused_code(&refused));
    }
    if targets.is_empty() {
        bail!("name the packages to remove, as heimr status shows them");
    }
    if targets.iter().any(|t| matches!(t.way, Way::Go(_))) {
        go_paths(ctx, &mut targets);
    }
    targets.sort_by_key(|t| GROUPS.iter().position(|g| *g == t.way.group()));
    let going: Vec<&str> = targets
        .iter()
        .filter_map(|t| t.id.package_of(PackageKind::Cask))
        .collect();
    let others = match Others::read(ctx, &seen, &going) {
        Err(e) if zap => return Err(e),
        read => read.unwrap_or_default(),
    };
    let rest = leftovers_of(ctx, &targets, &others);
    let casks = cask_facts_of(ctx, &targets);
    if zap {
        zap_notes(ctx, &targets, &casks, &others);
    }
    let going = Going {
        targets: &targets,
        rest: &rest,
        services: &services_of(ctx, &targets),
    };
    if yes {
        let mut apps = apps_of(&casks);
        for t in targets.iter().filter(|t| t.way == Way::AppStore) {
            apps.extend(store_apps(ctx, &seen, t));
        }
        if let Some(mut open) = open_app(ctx, names, zap, &apps) {
            if undoes {
                open.commands = vec!["heimr undo --packages".into()];
            }
            ui::failure(&open);
            return Pruned::stopped(2);
        }
        remove(ctx, names, &going, zap)
    } else {
        Pruned::stopped(preview(ctx, names, &going, zap)?)
    }
}

fn can_go(seen: &Seen, name: &str, known: &mut Vec<String>) -> bool {
    if known.iter().any(|k| k == name) {
        return true;
    }
    known.push(name.to_string());
    let removable = seen.entries.iter().any(|e| {
        e.repo.is_none()
            && matches!(
                e.id.package(),
                Some((PackageKind::Formula | PackageKind::Cask, n)) if n == name
            )
    });
    let mut users = seen.inst.needed_by(name);
    users.extend(seen.inst.casks_needing(name));
    removable && users.into_iter().all(|user| can_go(seen, user, known))
}

fn needed(seen: &Seen, targets: &[Target]) -> Vec<(EntryId, Refusal)> {
    let goes = |name: &str, ways: &[Way]| {
        let mut going = targets.iter().filter(|t| ways.contains(&t.way));
        going.any(|t| t.name == name)
    };
    let needed = targets.iter().filter_map(|t| {
        let (mut users, ways): (Vec<&str>, &[Way]) = match t.way {
            Way::Formula => (seen.inst.needed_by(&t.name), &[Way::Formula, Way::Cask]),
            Way::Cask => (seen.inst.casks_needing(&t.name), &[Way::Cask]),
            _ => return None,
        };
        users.retain(|user| !goes(user, ways));
        if users.is_empty() {
            return None;
        }
        let together = users.iter().all(|u| can_go(seen, u, &mut Vec::new()));
        let name = t.name.clone();
        let users = users.into_iter().map(String::from).collect();
        let refusal = match t.way {
            Way::Cask => Refusal::NeededCask {
                name,
                users,
                together,
            },
            _ => Refusal::Needed {
                name,
                users,
                together,
            },
        };
        Some((t.id.clone(), refusal))
    });
    needed.collect()
}

fn refused_code(refused: &[Refusal]) -> i32 {
    let unread = |r: &Refusal| matches!(r, Refusal::Unread(..));
    let unknown = |r: &Refusal| matches!(r, Refusal::Unknown(_));
    if refused.iter().all(unknown) {
        4
    } else if refused.iter().all(|r| unread(r) || unknown(r)) {
        1
    } else {
        2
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
        zap: bundles::zap_from_artifacts(&artifacts),
    })
}

fn cask_facts_of(ctx: &Ctx, targets: &[Target]) -> Vec<(String, Option<CaskFacts>)> {
    targets
        .iter()
        .filter(|t| matches!(t.way, Way::Cask))
        .map(|t| (t.name.clone(), cask_facts(ctx, &t.name)))
        .collect()
}

pub fn warn_before_zap(ctx: &Ctx, names: &[String]) -> Result<()> {
    let spinner = ui::Spinner::start("reading what other apps use");
    let read = read_all(ctx);
    spinner.stop();
    let seen = read?;
    let going: Vec<&str> = seen
        .inst
        .cask_tokens
        .iter()
        .filter(|token| names.iter().any(|name| same_name(token, name)))
        .map(String::as_str)
        .collect();
    let others = Others::read(ctx, &seen, &going)?;
    let patterns: Vec<String> = going
        .iter()
        .filter_map(|token| seen.inst.cask_zap.get(*token))
        .flatten()
        .cloned()
        .collect();
    zap_warnings(ctx, &patterns, &others);
    Ok(())
}

fn zap_warnings(ctx: &Ctx, patterns: &[String], others: &Others) {
    let mut paths = own_paths(ctx, patterns);
    paths.sort();
    paths.dedup();
    if !paths.is_empty() && !others.unknown.is_empty() {
        ui::note(&format!(
            "heimr does not know which leftovers {} may have, so Homebrew may delete some of them",
            and_list(&some_of(&others.unknown))
        ));
    }
    let mut managed: Vec<PathBuf> = Vec::new();
    let mut shared: BTreeMap<&String, Vec<PathBuf>> = BTreeMap::new();
    for path in paths {
        if others.manage(&path) {
            managed.push(path);
        } else if let Some(cask) = others.user_of(&path) {
            shared.entry(cask).or_default().push(path);
        }
    }
    if !managed.is_empty() {
        ui::warn(&format!(
            "heimr manages files in {}, and Homebrew deletes them with --zap",
            tildes(ctx, &managed)
        ));
    }
    for (cask, paths) in shared {
        ui::warn(&format!(
            "{cask} uses {} too, and Homebrew deletes {} with --zap",
            tildes(ctx, &paths),
            it_or_them(paths.len())
        ));
    }
}

fn zap_notes(
    ctx: &Ctx,
    targets: &[Target],
    casks: &[(String, Option<CaskFacts>)],
    others: &Others,
) {
    for (name, facts) in casks {
        match facts {
            Some(f) if f.zap.is_empty() => ui::note(&format!(
                "{name} names no leftovers, so --zap removes nothing more"
            )),
            Some(f) => {
                ui::note(&format!(
                    "--zap lets Homebrew delete the leftovers {name} names, permanently and outside the home folder as well: {}",
                    f.zap.join(", ")
                ));
                zap_warnings(ctx, &f.zap, others);
            }
            None => ui::note(&format!(
                "Homebrew did not report which leftovers {name} has; --zap deletes whatever its cask names"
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

fn apps_of(casks: &[(String, Option<CaskFacts>)]) -> Vec<PathBuf> {
    casks
        .iter()
        .filter_map(|(_, facts)| facts.as_ref())
        .flat_map(|f| f.apps.iter().cloned())
        .collect()
}

fn open_app(ctx: &Ctx, names: &[String], zap: bool, apps: &[PathBuf]) -> Option<Failure> {
    if apps.is_empty() {
        return None;
    }
    match running(ctx, apps) {
        Some(Some(app)) => Some(running_failure(app, names, zap)),
        Some(None) => None,
        None => Some(Failure {
            what: "heimr could not determine whether one of these apps is running".to_string(),
            why: vec!["ps did not answer, so heimr leaves them where they are".to_string()],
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

fn leftovers_of(
    ctx: &Ctx,
    targets: &[Target],
    others: &Others,
) -> HashMap<EntryId, Option<Leftovers>> {
    targets
        .iter()
        .filter(|t| matches!(t.way, Way::Hand(_)))
        .filter_map(|t| {
            let token = t.id.package_of(PackageKind::Cask)?;
            let Way::Hand(apps) = &t.way else {
                return None;
            };
            Some((t.id.clone(), leftovers(ctx, token, apps, others)))
        })
        .collect()
}

fn preview(ctx: &Ctx, names: &[String], going: &Going, zap: bool) -> Result<i32> {
    let (targets, rest) = (going.targets, going.rest);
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
    going.services.show();
    services::still_declared(ctx, &formulae_of(targets));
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
        if apps.len() == 1 {
            "is moved"
        } else {
            "are moved"
        }
    ));
    match running(ctx, apps) {
        Some(Some(app)) => ui::note(&format!(
            "{} is running; quit it before heimr moves it",
            app_name(app)
        )),
        None => ui::note(&format!(
            "heimr could not determine whether {} is running, so --yes leaves it where it is",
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
                if !l.unknown.is_empty() {
                    ui::note(&format!(
                        "heimr does not know which leftovers {} may have, so check that nothing above belongs to {}",
                        and_list(&some_of(&l.unknown)),
                        it_or_them(l.unknown.len())
                    ));
                }
            }
            left_in_place(ctx, l);
        }
        Some(l) if !l.inside.is_empty() && l.stays.is_empty() => ui::note(&format!(
            "{} has {} in the home folder; --zap moves {} to the Trash as well",
            t.name,
            n(l.inside.len(), "leftover", "leftovers"),
            it_or_them(l.inside.len())
        )),
        None if zap => ui::note(&format!(
            "Homebrew did not report which leftovers {} has, so only the app is moved to the Trash",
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
        Way::Cargo => listed(after?.cargo_present.as_ref(), true),
        Way::Tap => after.filter(|i| i.taps_read).map(|i| i.has_tap(&t.name)),
    }
}

struct Going<'a> {
    targets: &'a [Target],
    rest: &'a HashMap<EntryId, Option<Leftovers>>,
    services: &'a Services,
}

fn blocked(ctx: &Ctx, names: &[String], targets: &[Target], zap: bool) -> bool {
    let blocked: Vec<Failure> = targets
        .iter()
        .filter_map(|t| match &t.way {
            Way::Hand(apps) => blocker(ctx, names, zap, t, apps),
            _ => None,
        })
        .collect();
    blocked.iter().for_each(ui::failure);
    !blocked.is_empty()
}

fn remove(ctx: &Ctx, names: &[String], going: &Going, zap: bool) -> Result<Pruned> {
    let (targets, rest) = (going.targets, going.rest);
    if blocked(ctx, names, targets, zap) {
        return Pruned::stopped(1);
    }
    let stopped = match going.services.stop_first(ctx) {
        Ok(stopped) => stopped,
        Err(code) => return Pruned::stopped(code),
    };
    services::still_declared(ctx, &formulae_of(targets));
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
        failed: HashMap::new(),
        logs: Vec::new(),
        present: Vec::new(),
    };
    run.tools();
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
    let moved = run.trash_files();
    run.untap();
    let tried: Vec<&Target> = targets
        .iter()
        .filter(|t| !skipped.iter().any(|s| s.id == t.id))
        .collect();
    let (gone, unchecked) = run.check(&tried, &moved);
    stopped.note_left(|service| run.stays(service));
    let code = run.finish(Count {
        tried: tried.len(),
        gone,
        unchecked,
        skipped: skipped.len(),
        stayed: moved.values().map(|rest| rest.stayed.len()).sum(),
    });
    Ok(Pruned {
        code,
        present: run.present,
    })
}

type Moved = HashMap<EntryId, Rest>;

struct Rest {
    moved: usize,
    stayed: Vec<PathBuf>,
    why: Option<String>,
}

struct Removing<'a> {
    ctx: &'a Ctx<'a>,
    targets: &'a [Target],
    rest: &'a HashMap<EntryId, Option<Leftovers>>,
    zap: bool,
    reported: HashMap<EntryId, bool>,
    reasons: HashMap<EntryId, String>,
    failed: HashMap<EntryId, &'static str>,
    logs: Vec<PathBuf>,
    present: Vec<EntryId>,
}

struct Count {
    tried: usize,
    gone: usize,
    unchecked: usize,
    skipped: usize,
    stayed: usize,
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
        let code = |t: &&Target| matches!(t.way, Way::Code);
        let editor = self
            .targets
            .iter()
            .find(code)
            .map(|_| packages::editor(self.ctx.sys));
        for t in self.targets {
            let (cmd, args): (&'static str, Vec<&str>) = match t.way {
                Way::Code => (
                    editor.unwrap_or("code"),
                    vec!["--uninstall-extension", &t.name],
                ),
                Way::Npm => ("npm", vec!["uninstall", "-g", &t.name]),
                Way::Uv => ("uv", vec!["tool", "uninstall", &t.name]),
                Way::Cargo => ("cargo", vec!["uninstall", &t.name]),
                _ => continue,
            };
            ui::progress(&format!("removing {}", t.name));
            let why = match self.ctx.sys.run(cmd, &args) {
                Ok(o) if o.ok() => continue,
                Ok(o) => reason(&o),
                Err(e) => e.to_string(),
            };
            self.reasons.insert(t.id.clone(), why);
            self.failed.insert(t.id.clone(), cmd);
        }
    }

    fn out_of_reach(&self, t: &Target) -> bool {
        self.failed.get(&t.id).is_some_and(|cmd| {
            let asked = self.ctx.sys.run_timeout(cmd, &["--version"], 20);
            asked.is_err_and(|e| packages::not_installed(&e))
        })
    }

    fn untap(&mut self) {
        let mut taps = self.targets.iter().filter(|t| t.way == Way::Tap).peekable();
        if taps.peek().is_none() {
            return;
        }
        let now = packages::read_installed(self.ctx.sys).ok();
        for t in taps {
            let why = match &now {
                Some(inst) => still_used(inst, &t.name).or_else(|| untapped(self.ctx, &t.name)),
                None => Some("heimr could not read what is installed from it".to_string()),
            };
            self.reasons.extend(why.map(|why| (t.id.clone(), why)));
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

    fn trash_leftovers(&self, t: &Target) -> Option<Rest> {
        let l = self.leftovers(t)?;
        if !l.stays.is_empty() {
            return None;
        }
        let why = if l.inside.is_empty() {
            None
        } else {
            trash(self.ctx, &l.inside, false)
        };
        let stayed: Vec<PathBuf> = l
            .inside
            .iter()
            .filter(|p| self.ctx.sys.exists(p))
            .cloned()
            .collect();
        Some(Rest {
            moved: l.inside.len() - stayed.len(),
            stayed,
            why,
        })
    }

    fn check(&mut self, tried: &[&Target], moved: &Moved) -> (usize, usize) {
        let after = packages::read_installed(self.ctx.sys).ok();
        let mut gone = 0;
        let mut unchecked = 0;
        for t in tried {
            let there = match still_there(self.ctx, t, after.as_ref()) {
                Some(false) => Some(self.out_of_reach(t)),
                known => known,
            };
            match (&t.way, there) {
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
                (_, Some(true)) => {
                    self.present.push(t.id.clone());
                    ui::mark(Mark::Fail, &self.still(t, &t.name));
                }
                (_, None) => {
                    unchecked += 1;
                    ui::mark(Mark::Warn, &format!("not checked: {}", t.name));
                }
            }
        }
        (gone, unchecked)
    }

    fn stays(&self, service: &str) -> bool {
        let of_service = |t: &&Target| t.way == Way::Formula && short(&t.name) == service;
        let mut formulae = self.targets.iter().filter(of_service);
        formulae.any(|t| self.present.contains(&t.id))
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
        if let Some(rest) = moved.get(&t.id) {
            if rest.moved > 0 {
                ui::note(&format!(
                    "moved {} of {} to the Trash",
                    n(rest.moved, "leftover", "leftovers"),
                    t.name
                ));
                self.unknown_users(t);
            }
            if !rest.stayed.is_empty() {
                let why = rest.why.as_ref().map(|w| format!(" ({w})"));
                ui::mark(
                    Mark::Fail,
                    &format!(
                        "still there from {}: {}{}",
                        t.name,
                        tildes(self.ctx, &rest.stayed),
                        why.unwrap_or_default()
                    ),
                );
            }
        }
        if let Some(l) = self.leftovers(t) {
            left_in_place(self.ctx, l);
        }
    }

    fn unknown_users(&self, t: &Target) {
        let unknown = self.leftovers(t).map(|l| l.unknown.as_slice());
        if let Some(casks @ [_, ..]) = unknown {
            ui::note(&format!(
                "heimr does not know which leftovers {} may have, so check the Trash if something of {} is missing",
                and_list(&some_of(casks)),
                it_or_them(casks.len())
            ));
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
            stayed,
        } = count;
        let failed = tried - gone - unchecked;
        if failed > 0 {
            self.show_logs();
        }
        let left = format!("{}{}", left_out_text(skipped), stayed_text(stayed));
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
                Mark::Warn,
                &format!(
                    "Nothing removed; {} {} left out.",
                    n(skipped, "App Store app", "App Store apps"),
                    if skipped == 1 { "was" } else { "were" }
                ),
            );
            return 2;
        }
        let (mark, code) = if failed > 0 {
            (Mark::Fail, 1)
        } else if stayed > 0 {
            (Mark::Warn, 1)
        } else if skipped > 0 {
            (Mark::Warn, 2)
        } else {
            (Mark::Ok, 0)
        };
        ui::done(
            mark,
            &if failed == 0 {
                format!("Removed {}{left}.", n(gone, "package", "packages"))
            } else {
                format!("Removed {gone} of {tried}; {failed} still there{left}.")
            },
        );
        code
    }
}

fn still_used(inst: &Installed, tap: &str) -> Option<String> {
    let left = ids_of(&packages::installed_from_tap(inst, tap));
    let (are, them) = if left.len() == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    (!left.is_empty()).then(|| {
        format!(
            "{} {are} still installed from it, and Homebrew would remove {them} too",
            and_list(&some_of(&left))
        )
    })
}

fn untapped(ctx: &Ctx, tap: &str) -> Option<String> {
    ui::progress(&format!("removing the tap {tap}"));
    match ctx.sys.run_env("brew", &["untap", tap], &runner::BREW_ENV) {
        Ok(o) if o.ok() => None,
        Ok(o) => Some(reason(&o)),
        Err(e) => Some(e.to_string()),
    }
}

fn stayed_text(stayed: usize) -> String {
    if stayed == 0 {
        String::new()
    } else {
        format!(
            "; {} could not be moved",
            n(stayed, "leftover", "leftovers")
        )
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
