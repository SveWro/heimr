use crate::casks::{self, quoted_after};
use crate::config::{cask_name, default_tap, Tap};
use crate::ctx::Ctx;
use crate::output::shell_quote;
use crate::search::{Kind, Pkg};
use std::collections::BTreeSet;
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

pub(crate) fn ruby_name(path: &Path) -> Option<String> {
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

enum TrustList {
    Read(Vec<(String, String)>),
    NoSuchCommand,
    Failed,
}

fn trust_list(ctx: &Ctx) -> TrustList {
    let asked = ctx
        .sys
        .run_env("brew", &["trust", "--json=v1"], &crate::runner::BREW_ENV);
    let Ok(out) = asked else {
        return TrustList::Failed;
    };
    if !out.ok() {
        let older = ["unknown command", "invalid option"];
        let said = out.stderr.to_lowercase();
        return if older.iter().any(|words| said.contains(words)) {
            TrustList::NoSuchCommand
        } else {
            TrustList::Failed
        };
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return TrustList::Failed;
    };
    let mut list = Vec::new();
    for (key, flag) in [
        ("taps", "--tap"),
        ("formulae", "--formula"),
        ("casks", "--cask"),
        ("commands", "--command"),
    ] {
        for name in v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str())
        {
            list.push((flag.to_string(), name.to_string()));
        }
    }
    TrustList::Read(list)
}

pub(crate) fn trusted_entries(ctx: &Ctx) -> Option<Vec<(String, String)>> {
    match trust_list(ctx) {
        TrustList::Read(list) => Some(list),
        _ => None,
    }
}

pub(crate) fn remote_like(name: &str) -> bool {
    name.contains("://")
        || name.starts_with(['/', '.', '~'])
        || name
            .split_once(':')
            .is_some_and(|(host, rest)| !host.contains('/') && !rest.is_empty())
}

pub(crate) fn same_place(a: &str, b: &str) -> bool {
    place(a) == place(b)
}

fn place(url: &str) -> String {
    let low = url.trim().to_lowercase();
    let (rest, sep) = match low.split_once("://") {
        Some((_, rest)) => (rest, '/'),
        None => (low.as_str(), ':'),
    };
    let bare = match rest.split_once('@') {
        Some((user, bare)) if !user.contains('/') => bare,
        _ => rest,
    };
    let github = bare
        .strip_prefix("github.com")
        .and_then(|r| r.strip_prefix(sep))
        .map(|path| format!("https://github.com/{path}"));
    let host = bare.split(['/', ':']).next().unwrap_or_default();
    let known = ["codeberg.org", "github.com", "gitlab.com"].contains(&host);
    let full = github.unwrap_or_else(|| low.clone());
    if !known {
        return full;
    }
    let short = full.trim_end_matches('/');
    short.strip_suffix(".git").unwrap_or(short).to_string()
}

pub(crate) fn over_ssh(url: &str) -> bool {
    let low = url.trim().to_lowercase();
    match low.split_once("://") {
        Some((scheme, _)) => scheme.contains("ssh"),
        None => low
            .split_once(':')
            .is_some_and(|(host, _)| !host.contains('/')),
    }
}

pub(crate) fn same_address(tap: &str, a: Option<&str>, b: Option<&str>) -> bool {
    let (user, repo) = tap.split_once('/').unwrap_or((tap, ""));
    let usual = format!("https://github.com/{user}/homebrew-{repo}");
    same_place(a.unwrap_or(&usual), b.unwrap_or(&usual))
}

pub(crate) fn listed_here(ctx: &Ctx, tap: &str) -> bool {
    let mut listed = ctx
        .config
        .all_packages()
        .into_iter()
        .flat_map(|(_, p)| &p.taps);
    listed.any(|t| tap_key(crate::config::tap_name(t)) == tap)
}

pub(crate) fn known_here(ctx: &Ctx, tap: &str) -> bool {
    listed_here(ctx, tap) || tapped(ctx).iter().any(|(name, _)| tap_key(name) == tap)
}

pub(crate) fn tap_key(name: &str) -> String {
    let low = name.to_lowercase();
    let Some((user, repo)) = low.split_once('/') else {
        return low;
    };
    let short = ["homebrew-", "linuxbrew-"]
        .iter()
        .find_map(|p| repo.strip_prefix(p))
        .unwrap_or(repo);
    format!("{user}/{short}")
}

fn split_full(name: &str) -> Option<(String, String)> {
    let (tap, item) = name.rsplit_once('/')?;
    (tap.split('/').count() == 2).then(|| (tap_key(tap), item.to_lowercase()))
}

struct Source {
    tap: String,
    remote: String,
    custom: bool,
}

impl Source {
    fn new(tap: &str, remote: Option<String>) -> Self {
        let (user, repo) = tap.split_once('/').unwrap_or((tap, ""));
        let usual = format!("https://github.com/{user}/homebrew-{repo}");
        let remote = remote
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| usual.clone());
        Source {
            tap: tap.to_string(),
            custom: !same_place(&remote, &usual),
            remote,
        }
    }

    fn official(&self) -> bool {
        !self.custom && self.tap.starts_with("homebrew/")
    }

    fn is(&self, trusted: &str) -> bool {
        if remote_like(trusted) {
            same_place(trusted, &self.remote)
        } else {
            !self.custom && tap_key(trusted) == self.tap
        }
    }
}

pub struct TrustSteps {
    pub look: String,
    pub command: String,
}

impl TrustSteps {
    pub fn by_name(name: &str) -> Self {
        TrustSteps {
            look: "look at what it offers".into(),
            command: format!("brew trust --tap {}", shell_quote(name)),
        }
    }
}

struct Trusting<'a> {
    ctx: &'a Ctx<'a>,
    entries: Vec<(String, String)>,
    there: Vec<(String, PathBuf)>,
}

impl<'a> Trusting<'a> {
    fn new(ctx: &'a Ctx<'a>, entries: Vec<(String, String)>) -> Self {
        Trusting {
            ctx,
            entries,
            there: tapped(ctx),
        }
    }

    fn steps(&self, tap: &str) -> TrustSteps {
        let sources = self.sources(tap);
        let away = sources
            .first()
            .filter(|s| s.custom && self.tapped_at(tap).is_none());
        let Some(source) = away else {
            return TrustSteps::by_name(tap);
        };
        if crate::agent::without_secrets(&source.remote) == source.remote {
            return TrustSteps::by_name(&source.remote);
        }
        let mut listed = self.ctx.desired.taps.iter().map(|t| t.name.as_str());
        let name = listed.find(|name| tap_key(name) == tap).unwrap_or(tap);
        let steps = TrustSteps::by_name(tap);
        TrustSteps {
            look: format!(
                "add it with `heimr apply packages {}`, {}",
                shell_quote(&format!("tap/{name}")),
                steps.look
            ),
            ..steps
        }
    }

    fn tapped_at(&self, tap: &str) -> Option<&PathBuf> {
        self.there
            .iter()
            .find(|(name, _)| tap_key(name) == tap)
            .map(|(_, dir)| dir)
    }

    fn sources(&self, tap: &str) -> Vec<Source> {
        if let Some(dir) = self.tapped_at(tap) {
            return vec![Source::new(tap, origin_of(self.ctx, dir))];
        }
        let mut listed: Vec<Source> = self
            .ctx
            .desired
            .taps
            .iter()
            .filter(|t| tap_key(&t.name) == tap)
            .map(|t| Source::new(tap, t.url.clone()))
            .collect();
        if listed.is_empty() {
            listed.push(Source::new(tap, None));
        }
        listed
    }

    fn tap(&self, tap: &str) -> bool {
        let taps: Vec<&String> = self.of("--tap").collect();
        self.sources(tap)
            .iter()
            .all(|s| s.official() || taps.iter().any(|t| s.is(t)))
    }

    fn item(&self, flag: &str, tap: &str, item: &str) -> bool {
        let full = format!("{tap}/{item}");
        let named = |s: &Source| {
            self.of(flag).any(|entry| {
                let at = entry.rsplit_once('/').filter(|(_, name)| *name == item);
                *entry == full || at.is_some_and(|(place, _)| s.is(place))
            })
        };
        self.sources(tap).iter().all(named)
    }

    fn of<'t>(&'t self, flag: &'t str) -> impl Iterator<Item = &'t String> {
        let entries = self.entries.iter();
        entries
            .filter(move |(f, _)| f == flag)
            .map(|(_, name)| name)
    }
}

fn origin_of(ctx: &Ctx, dir: &Path) -> Option<String> {
    if !ctx.sys.exists(&dir.join(".git")) {
        return None;
    }
    let place = dir.to_string_lossy();
    let args = ["-C", &place, "config", "--get", "remote.origin.url"];
    let out = ctx.sys.run("git", &args).ok().filter(|o| o.ok())?;
    Some(out.stdout_str().trim().to_string())
}

fn marked_trusted(ctx: &Ctx, tap: &str) -> bool {
    let same = |t: &&Tap| tap_key(&t.name) == tap;
    let mut taps = ctx.desired.taps.iter().filter(same).peekable();
    taps.peek().is_some() && taps.all(|t| t.trusted)
}

fn trust_switched_off(ctx: &Ctx) -> bool {
    ctx.sys
        .env_var("HOMEBREW_NO_REQUIRE_TAP_TRUST")
        .is_some_and(|v| !v.trim().is_empty())
}

pub fn untrusted_casks(ctx: &Ctx, names: &[&str]) -> Vec<String> {
    let foreign: Vec<(&str, String, String)> = names
        .iter()
        .filter_map(|full| split_full(full).map(|(tap, item)| (*full, tap, item)))
        .filter(|(_, tap, _)| !marked_trusted(ctx, tap))
        .collect();
    if foreign.is_empty() || trust_switched_off(ctx) {
        return vec![];
    }
    let entries = match trust_list(ctx) {
        TrustList::Read(list) => list,
        TrustList::NoSuchCommand => return vec![],
        TrustList::Failed => vec![],
    };
    let trusting = Trusting::new(ctx, entries);
    foreign
        .into_iter()
        .filter(|(_, tap, item)| !trusting.tap(tap) && !trusting.item("--cask", tap, item))
        .map(|(full, ..)| full.to_string())
        .collect()
}

pub fn trust_steps(ctx: &Ctx, tap: &str) -> TrustSteps {
    Trusting::new(ctx, vec![]).steps(&tap_key(tap))
}

pub fn untrusted_taps(ctx: &Ctx) -> Vec<(String, TrustSteps)> {
    let d = &ctx.desired;
    let formulae = d.formulae.iter().map(|f| ("--formula", f));
    let casks = d.casks.iter().map(|c| ("--cask", &c.name));
    let items: Vec<(&str, String, String)> = formulae
        .chain(casks)
        .filter_map(|(flag, full)| split_full(full).map(|(tap, item)| (flag, tap, item)))
        .collect();
    let named = items.iter().map(|(_, tap, _)| tap.clone());
    let listed = d.taps.iter().map(|t| tap_key(&t.name));
    let foreign: BTreeSet<String> = listed
        .chain(named)
        .filter(|tap| !default_tap(tap) && !marked_trusted(ctx, tap))
        .collect();
    if foreign.is_empty() || trust_switched_off(ctx) {
        return vec![];
    }
    let Some(entries) = trusted_entries(ctx) else {
        return vec![];
    };
    let trusting = Trusting::new(ctx, entries);
    let each_trusted = |tap: &String| {
        let mut own = items.iter().filter(|(_, t, _)| t == tap).peekable();
        own.peek().is_some() && own.all(|(flag, _, item)| trusting.item(flag, tap, item))
    };
    foreign
        .into_iter()
        .filter(|tap| !trusting.tap(tap) && !each_trusted(tap))
        .map(|tap| {
            let steps = trusting.steps(&tap);
            (tap, steps)
        })
        .collect()
}

fn cask_file(ctx: &Ctx, root: &Path, token: &str) -> Option<PathBuf> {
    ruby_files(ctx, &root.join(casks::DIR))
        .into_iter()
        .find(|(name, _)| name == token)
        .map(|(_, path)| path)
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
        let file = cask_file(ctx, root, token)?;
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
    crate::answers::forget();
    behind()
}

pub fn follow_checked_copy(ctx: &Ctx) {
    let derived = ctx
        .config
        .root
        .tap
        .as_ref()
        .is_some_and(|t| t.url.is_none());
    let Some((name, url)) = ctx.tap.as_ref().filter(|_| derived) else {
        return;
    };
    let Some((_, dir)) = tapped(ctx)
        .into_iter()
        .find(|(tap, _)| tap.eq_ignore_ascii_case(name))
    else {
        return;
    };
    let place = dir.to_string_lossy();
    let git = |args: &[&str]| -> Option<String> {
        let full = [&["-C", place.as_ref()], args].concat();
        let o = ctx.sys.run("git", &full).ok().filter(|o| o.ok())?;
        Some(o.stdout_str().trim().to_string())
    };
    let current = git(&["remote", "get-url", "origin"]);
    if current.as_deref() != Some(url.as_str()) {
        if git(&["remote", "set-url", "origin", url]).is_none() {
            crate::ui::warn(&format!(
                "the tap {name} still takes its casks from {}; git -C {place} remote set-url origin {url} points it at the copy heimr checks",
                crate::agent::without_credentials(&current.unwrap_or_default())
            ));
            return;
        }
        let _ = ctx.sys.run("brew", &["trust", "--tap", name]);
        crate::ui::note(&format!(
            "the tap {name} now takes its casks from {url}, the copy heimr checks, and no longer from the remote"
        ));
    }
    if let Err(why) = match_checked_copy(&git, name) {
        crate::ui::warn(&format!(
            "the tap {name} could not be set to the commit heimr checked, because {why}; its casks may differ from those in {url}"
        ));
    }
}

fn match_checked_copy(
    git: &dyn Fn(&[&str]) -> Option<String>,
    name: &str,
) -> std::result::Result<(), &'static str> {
    git(&["fetch", "--quiet", "--no-tags", "origin", "HEAD"])
        .ok_or("git could not fetch from there")?;
    let checked = git(&["rev-parse", "FETCH_HEAD"]).ok_or("git could not read that commit")?;
    let edits = git(&["status", "--porcelain", "--untracked-files=no"])
        .ok_or("git could not read its state")?;
    if !edits.is_empty() {
        return Err("files in it were edited by hand");
    }
    if git(&["rev-parse", "HEAD"]).as_deref() == Some(checked.as_str()) {
        return Ok(());
    }
    let forward = git(&["merge-base", "--is-ancestor", "HEAD", &checked]).is_some();
    git(&["reset", "--hard", "--quiet", &checked]).ok_or("git could not change it")?;
    if !forward {
        crate::ui::note(&format!(
            "the tap {name} held commits that are not in the copy heimr checks; it is back at the checked one"
        ));
    }
    Ok(())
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
    let usual = same_address(&name, Some(&url), None) && !over_ssh(&url);
    (!url.is_empty() && !usual).then(|| crate::agent::without_login(&url))
}

pub fn listed_value(ctx: &Ctx, tap: &str) -> std::result::Result<toml_edit::Value, String> {
    let Some(url) = remote_of(ctx, tap) else {
        return Ok(tap.into());
    };
    if let Some(why) = crate::secrets::texts_left_here(ctx, &[&url]) {
        return Err(format!("the address of the tap {tap} on this Mac {why}"));
    }
    let mut t = toml_edit::InlineTable::new();
    t.insert("name", tap.into());
    t.insert("url", url.into());
    Ok(toml_edit::Value::InlineTable(t))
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
