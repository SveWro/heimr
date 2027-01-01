use super::*;
use crate::areas::packages::PackageKind;
use std::ops::ControlFlow;

pub fn version_hints(
    ctx: &Ctx,
    rows: &[Row],
    newer: &[&Row],
    filter: Option<&str>,
    loose: bool,
) -> Vec<(String, String)> {
    let mut hints: Vec<(String, String)> = Vec::new();
    hints.extend(upgrade_hint(ctx, newer, filter, loose));
    let (moved, listed): (Vec<&Row>, Vec<&Row>) = newer
        .iter()
        .copied()
        .filter(|r| installed_by_hand(r) && r.status != Status::Unmanaged)
        .partition(|r| packages::misplaced(ctx, &r.entry).is_some());
    hints.extend(takeover_hint(rows, &listed, filter));
    hints.extend(moved_hint(&moved));
    hints.extend(unlisted_hint(newer));
    if newer.iter().any(|r| brew_pinned(r, PackageKind::Formula)) {
        hints.push((
            "brew unpin <formula>".to_string(),
            "lets heimr upgrade update a pinned formula".to_string(),
        ));
    }
    if newer.iter().any(|r| brew_pinned(r, PackageKind::Cask)) {
        hints.push((
            "brew unpin --cask <cask>".to_string(),
            "lets heimr upgrade update a pinned cask".to_string(),
        ));
    }
    hints
}

fn installed_by_hand(r: &Row) -> bool {
    matches!(r.entry.mac, Some(Val::Manual(_)))
}

fn held(r: &Row) -> bool {
    r.entry.versions.as_ref().is_some_and(|v| v.held)
}

fn upgrade_hint(
    ctx: &Ctx,
    newer: &[&Row],
    filter: Option<&str>,
    loose: bool,
) -> Option<(String, String)> {
    let quote = crate::output::shell_quote;
    let upgradable: Vec<&Row> = newer
        .iter()
        .copied()
        .filter(|r| !installed_by_hand(r) && !held(r))
        .collect();
    if upgradable.is_empty() {
        return None;
    }
    Some(match (filter, upgradable.as_slice()) {
        (None, _) => (
            "heimr upgrade".to_string(),
            if upgradable.len() == newer.len() {
                "updates them".to_string()
            } else {
                format!(
                    "updates {} from {}",
                    the(upgradable.len(), "the one"),
                    upgrade_sources(&upgradable)
                )
            },
        ),
        (Some(f), rows) if !loose && upgrade_takes(ctx, f, rows) => (
            format!("heimr upgrade {}", quote(f)),
            format!("updates {} listed", the(upgradable.len(), "the one")),
        ),
        (Some(_), [one]) => (
            format!("heimr upgrade {}", quote(&one.entry.id.to_string())),
            "updates the one listed".to_string(),
        ),
        (Some(_), many) if !loose => (
            many.iter()
                .map(|r| quote(&r.entry.id.to_string()))
                .fold("heimr upgrade".to_string(), |all, id| format!("{all} {id}")),
            format!("updates the {} listed", many.len()),
        ),
        (Some(_), _) => (
            "heimr upgrade <entry>".to_string(),
            "updates one of them".to_string(),
        ),
    })
}

fn upgrade_takes(ctx: &Ctx, filter: &str, rows: &[&Row]) -> bool {
    let checking = ui::Spinner::start("checking for newer versions");
    let names = resolved(ctx, &[filter.to_string()]);
    checking.stop();
    let named = |r: &&Row| names.iter().any(|n| filter_matches(&r.entry, n));
    rows.iter().all(named)
}

fn upgrade_sources(upgradable: &[&Row]) -> String {
    let source = |r: &Row| match &r.entry.id {
        EntryId::Package(PackageKind::Mas, _) => "the App Store",
        EntryId::Package(PackageKind::Cargo, _) => "cargo",
        EntryId::Toolchain(_) => "rustup",
        _ => source_name(r).unwrap_or("Homebrew"),
    };
    let sources: Vec<&str> = [
        "Homebrew",
        "the App Store",
        "rustup",
        "cargo",
        "go",
        "npm",
        "uv",
        "the editor",
    ]
    .into_iter()
    .filter(|name| upgradable.iter().any(|r| source(r) == *name))
    .collect();
    match sources.as_slice() {
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    }
}

fn takeover_hint(rows: &[Row], listed: &[&Row], filter: Option<&str>) -> Option<(String, String)> {
    if listed.is_empty() {
        return None;
    }
    let quote = crate::output::shell_quote;
    let ids = |keep: &dyn Fn(&Row) -> bool| -> HashSet<String> {
        rows.iter()
            .filter(|r| keep(r))
            .map(|r| r.entry.id.to_string())
            .collect()
    };
    let mine: HashSet<String> = listed.iter().map(|r| r.entry.id.to_string()).collect();
    let pending = ids(&|r| r.status == Status::Apply);
    let every = ids(&|r| {
        matches!(
            r.status,
            Status::Apply | Status::Capture | Status::New | Status::Conflict
        )
    });
    Some(match listed {
        [one] => (
            format!("heimr apply packages {}", quote(&one.entry.id.to_string())),
            "lets Homebrew take over the app installed by hand and offers its newer version"
                .to_string(),
        ),
        many if filter.is_none() && (pending == mine || every == mine) => (
            if many.iter().all(|r| r.status == Status::Apply) && pending == mine {
                "heimr apply packages".to_string()
            } else {
                "heimr apply packages --all".to_string()
            },
            format!(
                "lets Homebrew take over the {} apps installed by hand and offers their newer versions",
                many.len()
            ),
        ),
        _ => (
            "heimr apply packages <entry>".to_string(),
            "lets Homebrew take over one app installed by hand and offers its newer version"
                .to_string(),
        ),
    })
}

fn moved_hint(moved: &[&Row]) -> Option<(String, String)> {
    let quote = crate::output::shell_quote;
    let captured: Vec<&Row> = moved
        .iter()
        .copied()
        .filter(|r| {
            let note = r.entry.note.as_deref();
            !note.is_some_and(|n| n.contains(packages::MOVE_APPS))
        })
        .collect();
    match captured.as_slice() {
        [] => None,
        [one] => Some((
            format!("heimr capture packages {}", quote(&one.entry.id.to_string())),
            "records the folder the app is in, so apply can offer Homebrew's version".to_string(),
        )),
        _ => Some((
            "heimr capture packages <entry>".to_string(),
            "records the folder of one app installed by hand, so apply can offer Homebrew's version"
                .to_string(),
        )),
    }
}

fn unlisted_hint(newer: &[&Row]) -> Option<(String, String)> {
    let quote = crate::output::shell_quote;
    let unlisted: Vec<&Row> = newer
        .iter()
        .copied()
        .filter(|r| installed_by_hand(r) && r.status == Status::Unmanaged)
        .collect();
    match unlisted.as_slice() {
        [] => None,
        [one] => Some((
            format!(
                "heimr capture packages {}",
                quote(&one.entry.id.to_string())
            ),
            "adds the app installed by hand to the repo first".to_string(),
        )),
        _ => Some((
            "heimr capture packages <entry>".to_string(),
            "adds one app installed by hand to the repo first".to_string(),
        )),
    }
}

fn by_kind(rows: &mut [&Row]) {
    rows.sort_by_key(|r| {
        let rank = match &r.entry.id {
            EntryId::Package(PackageKind::Formula, _) => 0,
            EntryId::Package(PackageKind::Cask, _) => 1,
            EntryId::Package(PackageKind::Mas, _) => 2,
            EntryId::Toolchain(_) => 3,
            EntryId::Package(PackageKind::Cargo, _) => 4,
            EntryId::Package(PackageKind::Go, _) => 5,
            EntryId::Package(PackageKind::Npm, _) => 6,
            EntryId::Package(PackageKind::Uv, _) => 7,
            _ => 8,
        };
        (rank, shown_name(r).to_lowercase())
    });
}

fn is_kind(r: &Row, kind: PackageKind) -> bool {
    r.entry.id.package_of(kind).is_some()
}

fn version_table(ctx: &Ctx, rows: &[&Row]) -> ui::Table {
    let mut table = ui::Table::new(&["entry", "installed", "available", ""]);
    for r in rows {
        let Some(v) = r.entry.versions.as_ref() else {
            continue;
        };
        let (installed, available) = v.shown();
        table.row(vec![
            ui::truncate(&r.entry.label, 52),
            installed,
            available,
            version_tag(ctx, r).to_string(),
        ]);
    }
    table
}

pub(super) fn brew_name(r: &Row) -> String {
    let alias = r.entry.versions.as_ref().and_then(|v| v.alias.as_ref());
    if let Some(gone) = alias.filter(|a| a.gone) {
        return gone.real.clone();
    }
    match &r.entry.id {
        EntryId::Package(_, name) | EntryId::Toolchain(name) => name.clone(),
        id => id.to_string(),
    }
}

fn stays(r: &Row) -> bool {
    installed_by_hand(r) || held(r)
}

fn not_loaded(rows: &[Row]) -> Vec<String> {
    let mut ids = Vec::new();
    for r in rows {
        let note = r.entry.note.as_deref().unwrap_or_default();
        if let Some(at) = note.find(packages::NOT_LOADED) {
            ui::warn(&format!("{}: {}", r.entry.label, &note[at..]));
            ids.push(r.entry.id.to_string());
        }
    }
    ids
}

fn hold_untrusted(
    ctx: &Ctx,
    rows: &mut [Row],
    again: &str,
    left_out: &dyn Fn(&Row) -> bool,
) -> Vec<String> {
    let asked = |r: &Row| {
        is_kind(r, PackageKind::Cask) && r.entry.mac == Some(Val::Present) && !left_out(r)
    };
    let names: Vec<String> = rows.iter().filter(|r| asked(r)).map(brew_name).collect();
    if names.is_empty() {
        return vec![];
    }
    let names = packages::names_behind(ctx, PackageKind::Cask, &names);
    let full: Vec<&str> = names.iter().map(String::as_str).collect();
    let untrusted = crate::taps::untrusted_casks(ctx, &full);
    let mut ids = Vec::new();
    for (r, name) in rows.iter_mut().filter(|r| asked(r)).zip(&names) {
        let from = name.rsplit_once('/').filter(|_| untrusted.contains(name));
        let Some((tap, _)) = from else {
            continue;
        };
        let steps = crate::taps::trust_steps(ctx, tap);
        let label = &r.entry.label;
        ui::warn(&packages::needs_trust(label, (tap, &steps), again));
        ids.push(r.entry.id.to_string());
        if let Some(v) = r.entry.versions.as_mut() {
            v.outdated = false;
        }
    }
    ids
}

struct Behind {
    rows: Vec<Row>,
    deps: Vec<String>,
    unchecked: HashSet<String>,
    kept: Kept,
    tools: crate::newer::Found,
}

pub struct Survey {
    pub installed: BTreeMap<String, String>,
    pub behind: Vec<String>,
    pub unchecked: Vec<String>,
    pub kept: Vec<String>,
}

pub fn version_survey(ctx: &Ctx, state: &mut State) -> Result<Survey> {
    let Behind {
        mut rows,
        mut unchecked,
        kept,
        ..
    } = behind_now(ctx, state, &[], &Index::default())?;
    unchecked.extend(hold_untrusted(ctx, &mut rows, "upgrade", &held));
    let names = |keep: &dyn Fn(&Row) -> bool| -> Vec<String> {
        let mut v: Vec<String> = rows.iter().filter(|r| keep(r)).map(survey_name).collect();
        v.sort();
        v.dedup();
        v
    };
    let sources = unchecked.iter().filter(|id| is_source(id)).cloned();
    let mut left_out = names(&|r| unchecked.contains(&r.entry.id.to_string()));
    left_out.extend(sources);
    left_out.sort();
    Ok(Survey {
        installed: rows
            .iter()
            .filter_map(|r| {
                r.entry
                    .versions
                    .as_ref()
                    .filter(|v| !v.installed.is_empty())
                    .map(|v| (survey_name(r), v.installed.clone()))
            })
            .collect(),
        behind: names(&|r| newer_version(r).is_some()),
        unchecked: left_out,
        kept: kept_survey(&rows, &kept),
    })
}

fn kept_survey(rows: &[Row], kept: &Kept) -> Vec<String> {
    let refused = |r: &Row| {
        let reason = kept.get(&r.entry.id.to_string()).filter(|k| k.asked)?;
        Some(format!("{}; {}", survey_name(r), reason.why))
    };
    rows.iter().filter_map(refused).collect()
}

fn survey_name(r: &Row) -> String {
    match tool_kind(r) {
        Some(_) => r.entry.label.clone(),
        None => shown_name(r),
    }
}

fn behind_now(ctx: &Ctx, state: &mut State, names: &[String], index: &Index) -> Result<Behind> {
    let (mut rows, found) = collect_packages(ctx, state);
    remember_here(ctx, &rows, state);
    state.save(ctx.sys)?;
    let wanted = |e: &Entry| names.is_empty() || names.iter().any(|n| filter_matches(e, n));
    rows.retain(|r| wanted(&r.entry));
    let asked = wanted_tools(ctx, &rows, names);
    let (mut unchecked, tools) = beside_tools(ctx, &asked, &index.tools, || {
        let mut unchecked = add_app_store(ctx, &mut rows);
        unchecked.extend(not_loaded(&rows));
        unchecked.extend(add_cargo(ctx, &mut rows, &index.crates, &wanted));
        unchecked.extend(add_rustup(ctx, &mut rows, &wanted));
        unchecked
    });
    let (silent, kept) = add_tools(ctx, &mut rows, &tools);
    unchecked.extend(silent);
    let unmatched: Vec<&String> = names
        .iter()
        .filter(|n| names_tool_of_source(n) || !rows.iter().any(|r| filter_matches(&r.entry, n)))
        .collect();
    let found = if names.is_empty() {
        found?
    } else {
        found.unwrap_or_default()
    };
    let deps = found
        .into_iter()
        .filter(|d| {
            names.is_empty()
                || unmatched
                    .iter()
                    .any(|n| filter_matches(&dependency_entry(d), n))
        })
        .collect();
    Ok(Behind {
        rows,
        deps,
        unchecked: unchecked.into_iter().collect(),
        kept,
        tools,
    })
}

fn beside_tools<T>(
    ctx: &Ctx,
    wanted: &crate::newer::Wanted,
    known: &crate::newer::Known,
    others: impl FnOnce() -> T,
) -> (T, crate::newer::Found) {
    std::thread::scope(|all| {
        let tools = all.spawn(|| crate::newer::look(ctx.sys, wanted, known));
        let others = others();
        let tools = tools
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (others, tools)
    })
}

fn dependency_entry(d: &str) -> Entry {
    Entry {
        id: EntryId::Package(PackageKind::Formula, d.to_string()),
        label: format!("formula {d}"),
        display: None,
        repo: None,
        mac: Some(Val::Present),
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

fn amount(packages: usize, deps: usize) -> String {
    match (packages, deps) {
        (p, 0) => n(p, "package", "packages"),
        (0, d) => n(d, "dependency", "dependencies"),
        (p, d) => format!(
            "{} and {}",
            n(p, "package", "packages"),
            n(d, "dependency", "dependencies")
        ),
    }
}

fn left_alone(ctx: &Ctx, rows: &[Row], left: &[&Row], filter: Option<&str>) {
    if left.is_empty() {
        return;
    }
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in left {
        groups
            .entry(version_tag(ctx, r))
            .or_default()
            .push(short_name(r));
    }
    let parts: Vec<String> = groups
        .iter()
        .map(|(tag, names)| format!("{} {tag}", names.join(", ")))
        .collect();
    ui::note(&format!("left unchanged: {}", parts.join("; ")));
    let hints = version_hints(ctx, rows, left, filter, false);
    if !hints.is_empty() {
        ui::blank();
        ui::hints(&hints);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UpgradeOptions {
    pub yes: bool,
    pub no_quit: bool,
}

impl UpgradeOptions {
    pub fn yes(self, yes: bool) -> Self {
        UpgradeOptions { yes, ..self }
    }

    pub fn no_quit(self, no_quit: bool) -> Self {
        UpgradeOptions { no_quit, ..self }
    }
}

pub fn upgrade(
    ctx: &Ctx,
    state: &mut State,
    filter: Option<&str>,
    options: UpgradeOptions,
) -> Result<i32> {
    let names: Vec<String> = filter.map(String::from).into_iter().collect();
    upgrade_named(ctx, state, &names, &[], options)
}

#[derive(Debug, Default)]
pub struct Upgraded {
    pub code: i32,
    pub password: usize,
    pub heimr: Option<String>,
    pub rust: Vec<String>,
    pub done: Vec<String>,
    pub waiting: Vec<String>,
}

fn upgraded(code: i32) -> Result<Upgraded> {
    Ok(Upgraded {
        code,
        ..Default::default()
    })
}

pub fn upgrade_named(
    ctx: &Ctx,
    state: &mut State,
    names: &[String],
    except: &[String],
    options: UpgradeOptions,
) -> Result<i32> {
    if names.iter().any(|n| n.trim().is_empty()) {
        ui::failure(&ui::Failure {
            what: "Nothing upgraded".into(),
            why: vec![
                "one of the names is empty; without any name heimr upgrades everything".into(),
            ],
            commands: vec!["heimr upgrade".into()],
        });
        return Ok(2);
    }
    let except: Vec<String> = except
        .iter()
        .filter(|n| !n.trim().is_empty())
        .cloned()
        .collect();
    upgrade_report(ctx, state, names, &except, options).map(|u| u.code)
}

pub fn upgrade_report(
    ctx: &Ctx,
    state: &mut State,
    names: &[String],
    except: &[String],
    options: UpgradeOptions,
) -> Result<Upgraded> {
    let filter = (!names.is_empty()).then(|| names.join(" "));
    let filter = filter.as_deref();
    let checking = ui::Spinner::start("checking for newer versions");
    let fresh = !ctx.is_managed(AreaKind::Packages) || refresh_versions(ctx);
    let (typed, typed_except) = (names, except);
    let (names, except) = (resolved(ctx, names), resolved(ctx, except));
    let (names, except) = (names.as_slice(), except.as_slice());
    let index = Index::default();
    let behind = behind_now(ctx, state, names, &index);
    checking.stop();
    let Behind {
        mut rows,
        deps,
        mut unchecked,
        kept,
        tools,
    } = behind?;
    if !super::unread_areas().is_empty() {
        return upgraded(super::left_unread(1));
    }
    let left_out = |r: &Row| held(r) || except.iter().any(|x| filter_matches(&r.entry, x));
    unchecked.extend(hold_untrusted(ctx, &mut rows, "upgrade", &left_out));
    let own = match homebrew_heimr_left(ctx, names, except, &rows) {
        ControlFlow::Break(()) => return upgraded(2),
        ControlFlow::Continue(why) => why,
    };
    let seen = Seen {
        ctx,
        rows: &rows,
        deps: &deps,
        unchecked: &unchecked,
        kept: &kept,
    };
    if !seen.names_fit(typed, names) || !seen.except_fit(except, names) {
        return upgraded(2);
    }
    if names.is_empty() {
        let spared = |r: &Row| except.iter().any(|x| filter_matches(&r.entry, x));
        for line in kept_lines(rows.iter().filter(|r| !spared(r)), &kept) {
            ui::note(&line);
        }
    }
    let from_homebrew = names.is_empty() || !deps.is_empty() || rows.iter().any(from_homebrew);
    let mut plan = Upgrade::new(ctx, &rows, deps, except, options);
    plan.stale = !fresh && from_homebrew;
    plan.unchecked = unchecked.clone();
    plan.typed = typed.to_vec();
    plan.except = typed_except;
    plan.index = index;
    plan.tools = tools;
    leave_previews(ctx, &mut plan.looked, &plan.tools);
    let mut done = plan.carry(state, (typed, names), filter)?;
    done.heimr = done.heimr.take().or(own);
    Ok(done)
}

fn resolved(ctx: &Ctx, typed: &[String]) -> Vec<String> {
    if typed.is_empty() {
        return Vec::new();
    }
    let mut inst = ctx
        .is_managed(AreaKind::Packages)
        .then(|| packages::read_installed(ctx.sys).ok())
        .flatten();
    if let Some(inst) = &mut inst {
        packages::follow_aliases(ctx, inst);
    }
    typed
        .iter()
        .map(|name| {
            if names_source(name.trim()) {
                return name.trim().to_string();
            }
            inst.as_ref()
                .and_then(|inst| packages::entry_named(ctx, inst, name))
                .or_else(|| names_heimr(name).then(|| "cargo/heimr".to_string()))
                .unwrap_or_else(|| name.clone())
        })
        .collect()
}

fn names_source(name: &str) -> bool {
    name == "rustup" || PackageKind::parse(name).is_some()
}

fn names_tool_of_source(name: &str) -> bool {
    let homebrew = [PackageKind::Tap, PackageKind::Formula, PackageKind::Cask];
    names_source(name) && PackageKind::parse(name).is_none_or(|k| !homebrew.contains(&k))
}

fn names_heimr(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    let name = name.strip_prefix("formula/").unwrap_or(&name);
    matches!(name, "heimr" | "cargo/heimr") || name.ends_with("/tap/heimr")
}

fn homebrew_heimr_left(
    ctx: &Ctx,
    names: &[String],
    except: &[String],
    rows: &[Row],
) -> ControlFlow<(), Option<String>> {
    let own = |n: &String| names_heimr(n);
    if ctx.is_managed(AreaKind::Packages) || !packages::from_homebrew() || except.iter().any(own) {
        return ControlFlow::Continue(None);
    }
    let why = format!("heimr comes from Homebrew, and {}", packages::off_here(ctx));
    let commands = self_update_commands(ctx);
    if names.iter().any(|n| own(n) && !known(n, rows, &[])) {
        ui::failure(&ui::Failure {
            what: "heimr upgrade does not update heimr here".into(),
            why: vec![why],
            commands,
        });
        return ControlFlow::Break(());
    }
    if !names.is_empty() {
        return ControlFlow::Continue(None);
    }
    let how = commands.join(" && ");
    ui::note(&format!(
        "{why}, so heimr itself is left out; {how} updates it"
    ));
    ControlFlow::Continue(Some(format!("{why}; {how} updates it")))
}

fn refresh_versions(ctx: &Ctx) -> bool {
    crate::taps::follow_checked_copy(ctx);
    let update = ["update", "--quiet"];
    let spinner = ui::Spinner::start("Homebrew fetches the current versions");
    let fetched = ctx.sys.run_env("brew", &update, &runner::BREW_ENV);
    spinner.stop();
    let (why, log) = match fetched {
        Ok(o) => {
            let log = runner::keep_output(ctx, "upgrade", ("brew", &update), &o);
            if o.ok() {
                return true;
            }
            (error_line(&o.stderr), log)
        }
        Err(e) => (e.to_string(), None),
    };
    ui::warn(&format!(
        "brew update failed, so the versions are as of the last update: {}",
        crate::agent::without_credentials(&why)
    ));
    if let Some(log) = log {
        output_note(ctx, &log);
    }
    false
}

fn error_line(said: &str) -> String {
    let lines = || said.lines().map(str::trim).filter(|l| !l.is_empty());
    let error = lines().find_map(|l| l.strip_prefix("Error:").map(str::trim));
    error
        .or_else(|| lines().find(|l| !l.starts_with("Warning:")))
        .or_else(|| lines().next())
        .unwrap_or("no reason given")
        .to_string()
}

fn known(name: &str, rows: &[Row], deps: &[String]) -> bool {
    rows.iter().any(|r| filter_matches(&r.entry, name))
        || deps
            .iter()
            .any(|d| filter_matches(&dependency_entry(d), name))
}

struct Seen<'a> {
    ctx: &'a Ctx<'a>,
    rows: &'a [Row],
    deps: &'a [String],
    unchecked: &'a HashSet<String>,
    kept: &'a Kept,
}

impl Seen<'_> {
    fn known(&self, name: &str) -> bool {
        known(name, self.rows, self.deps)
    }

    fn is_own(&self, name: &str) -> bool {
        name == "cargo/heimr" && !packages::from_homebrew()
    }

    fn names_fit(&self, typed: &[String], names: &[String]) -> bool {
        let mut fit = true;
        for (said, name) in typed.iter().zip(names) {
            if self.is_own(name) {
                fit &= self.own_fits();
            } else if self.known(name) {
                fit &= self.installed(said, name);
            } else if AreaKind::parse(name).is_some() {
                ui::failure(&ui::Failure {
                    what: format!("{said} has no versions"),
                    why: vec!["heimr upgrade only handles packages".into()],
                    commands: vec!["heimr upgrade".into()],
                });
                return false;
            } else {
                fit &= self.name_fits(said, name);
            }
        }
        fit
    }

    fn own_fits(&self) -> bool {
        let newer = self
            .rows
            .iter()
            .any(|r| filter_matches(&r.entry, "cargo/heimr") && newer_version(r).is_some());
        if newer || self.unchecked.contains("cargo/heimr") {
            return true;
        }
        match own_copy(self.ctx) {
            OwnCopy::Followed => ui::note("heimr itself has nothing newer"),
            OwnCopy::Pinned(url) => ui::note(&format!(
                "heimr is pinned to one commit of {url}, so heimr upgrade leaves it unchanged"
            )),
            OwnCopy::Fixed { why, commands } => {
                ui::failure(&ui::Failure {
                    what: "heimr upgrade cannot update this heimr".into(),
                    why: vec![why],
                    commands,
                });
                return false;
            }
        }
        true
    }

    fn installed(&self, said: &str, name: &str) -> bool {
        let named = |r: &&Row| filter_matches(&r.entry, name);
        let missing = |r: &Row| {
            r.entry.repo.is_some() && r.entry.mac.is_none() && r.status != Status::Unreadable
        };
        let rows: Vec<&Row> = self.rows.iter().filter(named).collect();
        if rows.is_empty() || !rows.iter().all(|r| missing(r)) || known(name, &[], self.deps) {
            self.unasked_note(said, name);
            return true;
        }
        let apply = |r: &&Row| {
            let id = r.entry.id.to_string();
            format!("heimr apply packages {}", crate::output::shell_quote(&id))
        };
        ui::failure(&ui::Failure {
            what: format!("{said} is not installed on this Mac"),
            why: vec!["nothing was upgraded".into()],
            commands: rows.iter().map(apply).collect(),
        });
        false
    }

    fn unasked_note(&self, said: &str, name: &str) {
        for r in self.rows.iter().filter(|r| filter_matches(&r.entry, name)) {
            if let Some(Reason { why, .. }) = self.kept.get(&r.entry.id.to_string()) {
                ui::note(&format!(
                    "heimr upgrade leaves {} unchanged: {why}",
                    shown_name(r)
                ));
            }
        }
        self.version_note(name);
        let mut here = self
            .rows
            .iter()
            .filter(|r| r.entry.mac.is_some() && filter_matches(&r.entry, name))
            .peekable();
        if here.peek().is_some() && here.all(|r| packages::never_asked(self.ctx.sys, &r.entry.id)) {
            ui::note(&format!(
                "heimr upgrade does not check for newer versions of {said}"
            ));
        }
    }

    fn version_note(&self, name: &str) {
        let desired = &self.ctx.desired;
        for r in self.rows.iter().filter(|r| filter_matches(&r.entry, name)) {
            let told = newer_version(r).is_some()
                || r.entry.mac.is_none()
                || self.kept.contains_key(&r.entry.id.to_string());
            let fixed = r.entry.id.package().filter(|(kind, name)| {
                !told && packages::fixed_version(desired, *kind, name).is_some()
            });
            let listed = fixed.and_then(|_| packages::entry_with_version(desired, &r.entry.id));
            if let Some((_, listed)) = listed.as_ref().and_then(EntryId::package) {
                ui::note(&format!(
                    "heimr upgrade leaves {} unchanged: the repo lists it as {listed}",
                    shown_name(r)
                ));
            }
        }
    }

    fn name_fits(&self, said: &str, name: &str) -> bool {
        if !self.ctx.is_managed(AreaKind::Packages) {
            ui::failure(&ui::Failure {
                what: format!("heimr upgrade does not update {said} here"),
                why: vec![packages::off_here(self.ctx).into()],
                commands: vec![],
            });
            return false;
        }
        let mut why = vec!["nothing was upgraded".to_string()];
        match packages::standing(self.ctx, name) {
            packages::Standing::Current => {
                ui::note(&format!("{said} has nothing newer"));
                return true;
            }
            packages::Standing::Ignored(file) => {
                ui::note(&format!(
                    "{said} is on the ignore list in {file}, so heimr upgrade leaves it unchanged{}",
                    packages::off_the_list(file)
                ));
                return true;
            }
            packages::Standing::Pinned => {
                ui::note(&format!(
                    "{said} is pinned with brew pin, so heimr upgrade leaves it unchanged"
                ));
                return true;
            }
            packages::Standing::BuiltHere { name, folder } => {
                let built = self.built_words(&name, &folder);
                ui::note(&format!("{built}, so heimr upgrade leaves it unchanged"));
                return true;
            }
            packages::Standing::Namesakes(ids) => {
                why.insert(0, format!("this Mac has {}", ids.join(" and ")));
            }
            packages::Standing::Unknown => {}
        }
        ui::failure(&ui::Failure {
            what: format!("No package on this Mac is named {said:?}"),
            why,
            commands: vec!["heimr status packages --all".into()],
        });
        false
    }

    fn built_words(&self, name: &str, folder: &str) -> String {
        let folder = ui::tilde(&self.ctx.home, std::path::Path::new(folder));
        format!("cargo built {name} from {folder}")
    }

    fn except_fit(&self, except: &[String], names: &[String]) -> bool {
        except
            .iter()
            .all(|name| self.known(name) || self.spares(name, !names.is_empty()))
    }

    fn stays_anyway(&self, name: &str, standing: &packages::Standing) -> Option<String> {
        match standing {
            packages::Standing::Current => Some(format!("{name} has nothing newer")),
            packages::Standing::Ignored(file) => {
                Some(format!("{name} is on the ignore list in {file}"))
            }
            packages::Standing::Pinned => Some(format!("{name} is pinned with brew pin")),
            packages::Standing::BuiltHere { name, folder } => Some(self.built_words(name, folder)),
            packages::Standing::Namesakes(_) | packages::Standing::Unknown => None,
        }
    }

    fn spares(&self, name: &str, some_named: bool) -> bool {
        let because = |why: &str| {
            ui::note(&format!("{why}, so --except changes nothing"));
            true
        };
        if self.is_own(name) {
            return self.unchecked.contains("cargo/heimr")
                || because(match own_copy(self.ctx) {
                    OwnCopy::Followed => "heimr itself has nothing newer",
                    _ => "heimr upgrade does not update this heimr",
                });
        }
        let off = !self.ctx.is_managed(AreaKind::Packages);
        if off && (names_heimr(name) || packages::on_this_mac(self.ctx, name)) {
            return because(packages::off_here(self.ctx));
        }
        let standing = packages::standing(self.ctx, name);
        if some_named && !matches!(standing, packages::Standing::Namesakes(_)) {
            ui::note(&format!(
                "--except {name} names none of the packages this run considers"
            ));
            return true;
        }
        let mut why = vec![
            "a mistyped name would let the package be upgraded after all, so nothing was upgraded"
                .to_string(),
        ];
        if let Some(anyway) = self.stays_anyway(name, &standing) {
            return because(&anyway);
        }
        if let packages::Standing::Namesakes(ids) = standing {
            why.insert(0, format!("this Mac has {}", ids.join(" and ")));
        }
        let mut commands = Vec::new();
        if off {
            let covered = if packages::from_homebrew() {
                "the Rust toolchains"
            } else {
                "heimr and the Rust toolchains"
            };
            let reason = packages::off_here(self.ctx);
            why.push(format!("{reason}, so this run covers only {covered}"));
        } else {
            let names = "heimr status packages --all";
            why.push(format!("{names} shows the names"));
            commands.push(names.to_string());
        }
        ui::failure(&ui::Failure {
            what: format!("--except {name} names no package on this Mac"),
            why,
            commands,
        });
        false
    }
}

fn short_dependency(d: &str) -> String {
    d.rsplit('/').next().unwrap_or(d).to_string()
}

fn version_step(r: &Row) -> String {
    r.entry
        .versions
        .as_ref()
        .map(|v| {
            let (installed, available) = v.shown();
            if looks(r) {
                format!("{installed} installed, newest not known")
            } else {
                format!("{installed} to {available}")
            }
        })
        .unwrap_or_default()
}

pub(super) fn available_of(r: &Row) -> String {
    r.entry
        .versions
        .as_ref()
        .map(|v| v.shown().1)
        .unwrap_or_default()
}

fn behind_ids(after: &[Row]) -> HashSet<String> {
    after
        .iter()
        .filter(|r| newer_version(r).is_some() && !held(r))
        .map(|r| r.entry.id.to_string())
        .collect()
}

struct Upgrade<'a> {
    ctx: &'a Ctx<'a>,
    rows: &'a [Row],
    typed: Vec<String>,
    dependents: bool,
    except: &'a [String],
    options: UpgradeOptions,
    deps: Vec<String>,
    sel: Vec<&'a Row>,
    left: Vec<&'a Row>,
    looked: Vec<&'a Row>,
    tools: crate::newer::Found,
    excepted_formulae: Vec<String>,
    blocked: Vec<Blocked>,
    from: Option<RustFrom>,
    held_back: Vec<String>,
    rust: Vec<String>,
    unchecked: HashSet<String>,
    stale: bool,
    index: Index,
}

struct Finished {
    ran: Ran,
    after: Vec<Row>,
    deps_after: Vec<String>,
    unchecked: HashSet<String>,
    kept: Kept,
    unread: Vec<PackageKind>,
    password_settled: bool,
}

struct Verdict {
    behind: HashSet<String>,
    reported: HashSet<String>,
    marked_failed: HashSet<String>,
    failed: HashSet<String>,
    unknown: HashSet<String>,
    vanished: HashSet<String>,
    unchanged: HashSet<String>,
}

struct Tally {
    ran: usize,
    total: usize,
    bad: usize,
    broken: bool,
    not_run: bool,
    waits: usize,
    unknown: bool,
    store_blocked: usize,
    unchanged: usize,
}

impl<'a> Upgrade<'a> {
    fn new(
        ctx: &'a Ctx<'a>,
        rows: &'a [Row],
        deps: Vec<String>,
        except: &'a [String],
        options: UpgradeOptions,
    ) -> Self {
        let spared = |e: &Entry| except.iter().any(|x| filter_matches(e, x));
        let mut newer: Vec<&Row> = rows
            .iter()
            .filter(|r| newer_version(r).is_some() && !spared(&r.entry))
            .collect();
        by_kind(&mut newer);
        let mut excepted: Vec<String> = rows
            .iter()
            .filter(|r| (newer_version(r).is_some() || looks(r)) && spared(&r.entry))
            .map(shown_name)
            .collect();
        let (spared_deps, deps): (Vec<String>, Vec<String>) =
            deps.into_iter().partition(|d| spared(&dependency_entry(d)));
        excepted.extend(spared_deps.iter().map(|d| short_dependency(d)));
        let excepted_formulae: Vec<String> = rows
            .iter()
            .filter(|r| {
                newer_version(r).is_some() && spared(&r.entry) && is_kind(r, PackageKind::Formula)
            })
            .map(brew_name)
            .chain(spared_deps)
            .collect();
        if !excepted.is_empty() {
            ui::note(&format!("left out with --except: {}", excepted.join(", ")));
        }
        let mut sel: Vec<&Row> = newer.iter().copied().filter(|r| !stays(r)).collect();
        let left: Vec<&Row> = newer.iter().copied().filter(|r| stays(r)).collect();
        let mut looked: Vec<&Row> = rows
            .iter()
            .filter(|r| looks(r) && !spared(&r.entry))
            .collect();
        by_kind(&mut looked);
        let (blocked, from) = rust_blocked(ctx, &sel, &deps);
        sel.retain(|r| !blocked.iter().any(|b| r.entry.id == b.id.as_str()));
        let held_back = blocked.iter().map(|b| b.why.clone()).collect();
        Upgrade {
            ctx,
            rows,
            except,
            options,
            deps,
            sel,
            left,
            excepted_formulae,
            blocked,
            from,
            held_back,
            rust: Vec::new(),
            unchecked: HashSet::new(),
            stale: false,
            index: Index::default(),
            looked,
            tools: Default::default(),
            typed: Vec::new(),
            dependents: except.is_empty(),
        }
    }

    fn nothing_to_do(&self, filter: Option<&str>) -> Upgraded {
        let ctx = self.ctx;
        left_alone(ctx, self.rows, &self.left, filter);
        let rust = rust_notes(ctx, self.rows, &self.blocked, self.from.as_ref());
        if !self.held_back.is_empty() {
            ui::done(
                Mark::Warn,
                &format!(
                    "Nothing upgraded on {}; {}.",
                    ctx.machine,
                    waiting(self.held_back.len())
                ),
            );
            return Upgraded {
                code: 2,
                rust,
                waiting: self.held_back.clone(),
                ..Default::default()
            };
        }
        if let Some(gaps) = self.gaps() {
            ui::done(
                Mark::Warn,
                &format!(
                    "Nothing to upgrade on {} among what could be checked; {gaps}.",
                    ctx.machine
                ),
            );
            return Upgraded {
                code: 1,
                rust,
                ..Default::default()
            };
        }
        let mark = if self.rows.is_empty() {
            Mark::Skip
        } else {
            Mark::Ok
        };
        ui::done(mark, &format!("Nothing to upgrade on {}.", ctx.machine));
        Upgraded {
            code: 0,
            ..Default::default()
        }
    }

    fn gaps(&self) -> Option<String> {
        let packages = unchecked_amount(&self.unchecked);
        let homebrew = "brew update failed, so Homebrew may have newer versions";
        match (self.stale, packages.is_empty()) {
            (false, true) => None,
            (false, _) => Some(format!(
                "{packages} could not be checked, the warnings above show the reason"
            )),
            (true, true) => Some(homebrew.to_string()),
            (true, _) => Some(format!(
                "{homebrew}, and {packages} could not be checked, the warnings above show the reason"
            )),
        }
    }

    fn show(&mut self, filter: Option<&str>) {
        if !self.sel.is_empty() {
            ui::table(&version_table(self.ctx, &self.sel));
            ui::blank();
        }
        self.show_dependencies();
        self.show_formula_notes();
        unknown_notes(
            self.ctx,
            &self.looked,
            "heimr has it look and then shows what changed",
        );
        let casks = self.sel.iter().any(|r| is_kind(r, PackageKind::Cask));
        if casks && !self.options.no_quit {
            ui::note("Homebrew quits an app that is running before it updates it; --no-quit leaves it running");
        }
        left_alone(self.ctx, self.rows, &self.left, filter);
        self.rust = rust_notes(self.ctx, self.rows, &self.blocked, self.from.as_ref());
    }

    fn show_dependencies(&self) {
        let deps = &self.deps;
        if deps.is_empty() {
            return;
        }
        ui::note(&if self.sel.is_empty() {
            format!(
                "{} that Homebrew installed for other packages {} behind: {}",
                n(deps.len(), "dependency", "dependencies"),
                if deps.len() == 1 { "is" } else { "are" },
                deps.join(", ")
            )
        } else {
            format!(
                "and {} that Homebrew installed for them: {}",
                n(deps.len(), "dependency", "dependencies"),
                deps.join(", ")
            )
        });
    }

    fn show_formula_notes(&self) {
        let formulae = self.sel.iter().any(|r| is_kind(r, PackageKind::Formula));
        if !formulae && self.deps.is_empty() {
            return;
        }
        if self.dependents {
            ui::note("Homebrew also upgrades what these formulae need and what depends on them if it is behind, and it removes the old versions");
            return;
        }
        ui::note("Homebrew also upgrades what these formulae need if it is behind, and it removes the old versions");
        ui::note("Homebrew does not upgrade what depends on them this time");
        self.warn_needed();
    }

    fn warn_needed(&self) {
        let mut chosen: Vec<String> = self
            .sel
            .iter()
            .filter(|r| is_kind(r, PackageKind::Formula))
            .map(|r| brew_name(r))
            .collect();
        chosen.extend(self.deps.iter().cloned());
        for (needed, by) in needed_by(self.ctx, &chosen, &self.excepted_formulae) {
            ui::warn(&format!(
                "{needed} is left out, but {by} needs it, so Homebrew can still upgrade {needed} along with {by}; --except {needed},{by} leaves both"
            ));
        }
    }

    fn stopped(&self) -> Upgraded {
        Upgraded {
            code: 2,
            rust: self.rust.clone(),
            waiting: self.held_back.clone(),
            ..Default::default()
        }
    }

    fn confirm(&mut self, names: &[String]) -> Result<Option<Upgraded>> {
        if !(self.ctx.interactive && ui::out().tty) {
            self.ask_for_yes(names);
            return Ok(Some(self.stopped()));
        }
        ui::blank();
        let question = self.question();
        let several = self.sel.len() + self.looked.len() > 1;
        let answer = if several {
            ui::ask(&format!("{question} y yes, p pick, n no"), "no")?
        } else {
            ui::ask(&format!("{question} y yes, n no"), "no")?
        }
        .unwrap_or_default()
        .to_lowercase();
        let go = match answer.as_str() {
            a if ui::is_yes(a) => true,
            "p" | "pick" if several => self.pick()?,
            _ => false,
        };
        if go {
            return Ok(None);
        }
        ui::done(Mark::Skip, "Nothing done.");
        Ok(Some(self.stopped()))
    }

    fn question(&self) -> String {
        let known = self.sel.len() + self.deps.len() > 0;
        let some = amount(self.sel.len(), self.deps.len());
        match (known, self.looked.len()) {
            (true, 0) => format!("Upgrade {some}?"),
            (true, more) => format!("Upgrade {some} and look for newer versions of {more} more?"),
            (false, all) => format!("Look for newer versions of {}?", amount(all, 0)),
        }
    }

    fn yes_does(&self) -> String {
        let known = self.sel.len() + self.deps.len() > 0;
        let some = amount(self.sel.len(), self.deps.len());
        match (known, self.looked.len()) {
            (true, 0) => format!("upgrades {some}"),
            (true, more) => format!("upgrades {some} and looks for newer versions of {more} more"),
            (false, all) => format!("looks for newer versions of {}", amount(all, 0)),
        }
    }

    fn without(&self) -> Option<String> {
        (!self.except.is_empty()).then(|| {
            format!(
                "--except {}",
                crate::output::shell_quote(&self.except.join(","))
            )
        })
    }

    fn retry_hint(&self, retry: &[String], deps_still: &[&String]) {
        if retry.is_empty() && deps_still.is_empty() {
            return;
        }
        let mut again = vec!["heimr upgrade".to_string()];
        let what = if !deps_still.is_empty() {
            again.extend(self.typed.iter().map(|n| crate::output::shell_quote(n)));
            "tries again, dependencies included; the log contains the error"
        } else {
            again.extend(retry.iter().cloned());
            if retry.len() == 1 {
                "tries it again; the log contains the error"
            } else {
                "tries them again; the log contains the error"
            }
        };
        again.extend(self.without());
        if self.options.no_quit {
            again.push("--no-quit".into());
        }
        ui::blank();
        ui::hint(&again.join(" "), what);
    }

    fn ask_for_yes(&self, names: &[String]) {
        let mut again = vec!["heimr upgrade".to_string()];
        again.extend(names.iter().map(|n| crate::output::shell_quote(n)));
        again.extend(self.without());
        again.push("--yes".into());
        if self.options.no_quit {
            again.push("--no-quit".into());
        }
        ui::failure(&ui::Failure {
            what: "Nothing upgraded".into(),
            why: vec![format!(
                "heimr asks before upgrading and {}; --yes {}",
                ui::no_question(),
                self.yes_does()
            )],
            commands: vec![again.join(" ")],
        });
    }

    fn pick(&mut self) -> Result<bool> {
        let known = self.sel.len();
        let all: Vec<&Row> = self.sel.iter().chain(&self.looked).copied().collect();
        let items: Vec<ui::PickItem> = all
            .iter()
            .map(|r| ui::PickItem {
                label: r.entry.label.clone(),
                detail: version_step(r),
            })
            .collect();
        let keep: Option<Vec<usize>> = ui::pick("Upgrade which?", &items)?.map(|chosen| {
            chosen
                .iter()
                .enumerate()
                .filter(|(_, c)| **c)
                .map(|(i, _)| i)
                .collect()
        });
        let Some(keep) = keep.filter(|k| !k.is_empty()) else {
            return Ok(false);
        };
        let dropped: Vec<String> = (0..known)
            .filter(|i| !keep.contains(i) && is_kind(self.sel[*i], PackageKind::Formula))
            .map(|i| brew_name(self.sel[i]))
            .collect();
        let whole = keep.len() == all.len();
        let (sel, looked): (Vec<usize>, Vec<usize>) = keep.into_iter().partition(|i| *i < known);
        self.sel = sel.into_iter().map(|i| all[i]).collect();
        self.looked = looked.into_iter().map(|i| all[i]).collect();
        leave_previews(self.ctx, &mut self.looked, &self.tools);
        if !whole && !self.deps.is_empty() {
            ui::note(&format!(
                "left out, because only a part was chosen: {}",
                crate::output::n(self.deps.len(), "dependency", "dependencies")
            ));
            self.deps.clear();
        }
        if !dropped.is_empty() {
            self.dependents = false;
            self.excepted_formulae.extend(dropped);
            self.warn_needed();
        }
        let (blocked, from) = rust_blocked(self.ctx, &self.sel, &self.deps);
        self.sel
            .retain(|r| !blocked.iter().any(|b| r.entry.id == b.id.as_str()));
        self.held_back.extend(blocked.iter().map(|b| b.why.clone()));
        self.rust
            .extend(rust_notes(self.ctx, self.rows, &blocked, from.as_ref()));
        Ok(!self.sel.is_empty() || !self.looked.is_empty())
    }

    fn root_ids(&self) -> HashSet<String> {
        let idx = search::load_index(self.ctx.sys).ok().flatten();
        let every = packages::every_cask_may_need_root(self.ctx, idx.as_ref());
        let pkg = |r: &Row| {
            is_kind(r, PackageKind::Cask)
                && (every
                    || idx
                        .as_ref()
                        .and_then(|i| i.listed_cask(&brew_name(r)))
                        .is_some_and(|p| p.pkg))
        };
        self.sel
            .iter()
            .copied()
            .filter(|r| is_kind(r, PackageKind::Mas) || pkg(r))
            .map(|r| r.entry.id.to_string())
            .collect()
    }

    fn run_upgrades(
        &self,
        state: &mut State,
        names: &[String],
        run_sel: &[&Row],
        root_ids: &HashSet<String>,
    ) -> Result<Finished> {
        let settings = RunSettings {
            no_quit: self.options.no_quit,
            rooted: false,
            dependents: self.dependents,
            tools: &self.tools,
        };
        set_aside(self.ctx, state, run_sel)?;
        let mut ran = upgrade_runs(self.ctx, run_sel, &self.deps, settings, root_ids)?;
        let mut now = behind_now(self.ctx, state, names, &self.index)?;
        let mut password_settled = false;
        if ran.runs.iter().any(|(_, _, o)| o.password) {
            let again = for_password(run_sel, &now.rows, &ran);
            let deps_again: Vec<String> = self
                .deps
                .iter()
                .filter(|d| now.deps.contains(d))
                .cloned()
                .collect();
            let waiting: Vec<String> = again
                .iter()
                .map(|r| shown_name(r))
                .chain(deps_again.iter().cloned())
                .collect();
            let rights = (!waiting.is_empty()).then(|| {
                runner::Rights::ask(self.ctx, &runner::homebrew_asked("update", &waiting))
            });
            if rights.as_ref().is_some_and(runner::Rights::held) {
                let settings = RunSettings {
                    rooted: true,
                    ..settings
                };
                set_aside(self.ctx, state, &again)?;
                let more = upgrade_runs(self.ctx, &again, &deps_again, settings, root_ids)?;
                drop(rights);
                ran.runs.extend(more.runs);
                ran.not_run.extend(more.not_run);
                ran.waited.extend(more.waited);
                ran.store_blocked.extend(more.store_blocked);
                ran.refused = ran.refused.or(more.refused);
                ran.settled = ran.settled.or(more.settled);
                let runs = &ran.runs;
                let ran_now = |id: &String| runs.iter().any(|(ids, _, _)| ids.contains(id));
                ran.not_run.retain(|id| !ran_now(id));
                ran.waited.retain(|id| !ran_now(id));
                now = behind_now(self.ctx, state, names, &self.index)?;
            } else {
                ran.waited
                    .extend(again.iter().map(|r| r.entry.id.to_string()));
            }
            password_settled = true;
        }
        Ok(Finished {
            ran,
            after: now.rows,
            deps_after: now.deps,
            unchecked: now.unchecked,
            kept: now.kept,
            unread: now.tools.unread.into_keys().collect(),
            password_settled,
        })
    }

    fn carry(
        mut self,
        state: &mut State,
        (typed, names): (&[String], &[String]),
        filter: Option<&str>,
    ) -> Result<Upgraded> {
        if self.sel.is_empty() && self.deps.is_empty() && self.looked.is_empty() {
            return Ok(self.nothing_to_do(filter));
        }
        self.show(filter);
        if !self.options.yes {
            if let Some(stopped) = self.confirm(typed)? {
                return Ok(stopped);
            }
        }
        self.run(state, names)
    }

    fn run(mut self, state: &mut State, names: &[String]) -> Result<Upgraded> {
        let root_ids = self.root_ids();
        let run_sel: Vec<&Row> = self.sel.iter().chain(&self.looked).copied().collect();
        ui::blank();
        let finished = self.run_upgrades(state, names, &run_sel, &root_ids)?;
        let settled = settled_by_now(&self.tools, &finished);
        self.unchecked
            .retain(|id| !source_of(id).is_some_and(|k| settled.contains(&k)));
        let left_out: HashSet<String> = finished
            .ran
            .waited
            .iter()
            .filter(|id| !finished.ran.store_blocked.contains(id))
            .cloned()
            .collect();
        let verdict = Verdict::of(&finished, &run_sel);
        let done = mark_results(&run_sel, &finished, &verdict);
        let late = late_rust(self.ctx, &finished.ran, &verdict.behind);
        let tally = self.report_problems(&run_sel, &finished, &verdict, &late);
        self.kept_since(&settled, &finished);
        Ok(self.finish(tally, left_out.len(), finished.ran.refused, done))
    }

    fn kept_since(&self, settled: &[PackageKind], finished: &Finished) {
        let spared = |r: &Row| self.except.iter().any(|x| filter_matches(&r.entry, x));
        let new = |r: &&Row| tool_kind(r).is_some_and(|k| settled.contains(&k)) && !spared(r);
        for line in kept_lines(finished.after.iter().filter(new), &finished.kept) {
            ui::note(&line);
        }
    }

    fn late_notes(&mut self, finished: &Finished, late: &[Blocked]) {
        ui::blank();
        for b in late {
            ui::note(&b.why);
        }
        self.rust.extend(rust_offer(
            self.ctx,
            &finished.after,
            late,
            &rust_from(self.ctx),
        ));
    }

    fn report_problems(
        &mut self,
        run_sel: &[&Row],
        finished: &Finished,
        verdict: &Verdict,
        late: &[Blocked],
    ) -> Tally {
        let ran = &finished.ran;
        let deps_still: Vec<&String> = finished
            .deps_after
            .iter()
            .filter(|d| self.deps.contains(d))
            .collect();
        let retry = retry_ids(run_sel, verdict, late);
        dependency_result(&deps_still, &self.deps);
        let ran_count = run_sel
            .iter()
            .filter(|r| {
                let id = r.entry.id.to_string();
                !ran.not_run.contains(&id)
                    && !ran.waited.contains(&id)
                    && !verdict.unchanged.contains(&id)
            })
            .count();
        let bad = run_sel
            .iter()
            .filter(|r| verdict.behind.contains(&r.entry.id.to_string()))
            .count()
            + deps_still.len()
            + verdict.unknown.len();
        let counts =
            |o: &runner::Outcome| o.code != 0 && !(finished.password_settled && o.password);
        let broken = ran.runs.iter().any(|(_, _, o)| counts(o));
        if broken || bad > 0 {
            log_notes(self.ctx, ran, &counts);
        }
        if !late.is_empty() {
            self.late_notes(finished, late);
        }
        let waits = self.held_back.len();
        self.held_back.extend(late.iter().map(|b| b.why.clone()));
        install_hints(self.ctx, run_sel, &verdict.vanished);
        self.retry_hint(&retry, &deps_still);
        if broken && bad == 0 {
            ui::warn(
                "one of the package managers ended with an error although every package is current",
            );
        }
        Tally {
            ran: ran_count,
            total: ran_count + self.deps.len(),
            bad,
            broken,
            not_run: !ran.not_run.is_empty(),
            waits,
            unknown: !verdict.unknown.is_empty(),
            store_blocked: ran.store_blocked.len(),
            unchanged: verdict.unchanged.len(),
        }
    }

    fn finish(
        self,
        tally: Tally,
        left_out: usize,
        refused: Option<String>,
        done: Vec<String>,
    ) -> Upgraded {
        let mut reasons = finish_reasons(&tally, left_out, &unchecked_amount(&self.unchecked));
        if self.stale {
            reasons.push("brew update failed, so Homebrew may have newer versions".into());
        }
        let unchecked = !self.unchecked.is_empty() || self.stale;
        let upgraded = Upgraded {
            code: 2,
            password: left_out,
            heimr: refused,
            rust: self.rust,
            done,
            waiting: self.held_back,
        };
        let left = left_out > 0 || tally.not_run || tally.store_blocked + tally.waits > 0;
        if tally.total == 0 && (left || tally.unchanged == 0) {
            nothing_ran(&tally, left_out);
            return upgraded;
        }
        let skipped = if reasons.is_empty() {
            String::new()
        } else {
            format!("; {}", reasons.join(", "))
        };
        let mark = if tally.bad > 0 {
            Mark::Fail
        } else if tally.broken || !reasons.is_empty() {
            Mark::Warn
        } else {
            Mark::Ok
        };
        let others = match tally.unchanged {
            0 => String::new(),
            some => format!("; nothing newer for {some} more"),
        };
        let text = if tally.total == 0 {
            all_current(self.ctx, tally.unchanged, &skipped)
        } else if tally.bad == 0 {
            format!(
                "Upgraded {}{others}{skipped}.",
                amount(tally.ran, self.deps.len())
            )
        } else {
            format!(
                "Upgraded {} of {}; {} still behind{}{others}{skipped}.",
                tally.total.saturating_sub(tally.bad),
                tally.total,
                tally.bad,
                if tally.unknown { " or not checked" } else { "" }
            )
        };
        ui::done(mark, &text);
        Upgraded {
            code: if tally.bad > 0 || tally.broken || unchecked {
                1
            } else {
                0
            },
            ..upgraded
        }
    }
}

fn source_of(id: &str) -> Option<PackageKind> {
    PackageKind::parse(id.split('/').next().unwrap_or(id))
}

fn settled_by_now(before: &crate::newer::Found, finished: &Finished) -> Vec<PackageKind> {
    let open = |r: &Row| {
        looks(r)
            || (newer_version(r).is_some() && !held(r))
            || finished.unchecked.contains(&r.entry.id.to_string())
    };
    let answers = |kind: &PackageKind| {
        let mut rows = finished.after.iter();
        !finished.unread.contains(kind) && !rows.any(|r| tool_kind(r) == Some(*kind) && open(r))
    };
    before.unread.keys().copied().filter(answers).collect()
}

fn set_aside(ctx: &Ctx, state: &mut State, rows: &[&Row]) -> Result<()> {
    for r in rows.iter().filter(|r| r.status == Status::InSync) {
        state.set_aside(&r.entry.key());
    }
    state.save(ctx.sys)
}

impl Verdict {
    fn of(finished: &Finished, run_sel: &[&Row]) -> Self {
        let ran = &finished.ran;
        let mut behind = behind_ids(&finished.after);
        behind.retain(|id| !ran.not_run.contains(id) && !ran.waited.contains(id));
        behind.retain(|id| !settled(finished, id));
        let reported: HashSet<String> = ran
            .runs
            .iter()
            .flat_map(|(ids, _, o)| {
                ids.iter()
                    .zip(&o.reported)
                    .filter(|(_, r)| **r)
                    .map(|(id, _)| id.clone())
            })
            .collect();
        let mut last_try: HashMap<&str, (bool, bool)> = HashMap::new();
        for (ids, _, o) in &ran.runs {
            for (i, id) in ids.iter().enumerate() {
                let marked = o.failed.get(i).copied().unwrap_or(false);
                let silent = o.code != 0 && !o.reported.get(i).copied().unwrap_or(false);
                last_try.insert(id.as_str(), (marked, marked || silent));
            }
        }
        let marked_failed: HashSet<String> = last_try
            .iter()
            .filter(|(_, (marked, _))| *marked)
            .map(|(id, _)| id.to_string())
            .collect();
        let failed_ids: HashSet<&str> = last_try
            .iter()
            .filter(|(_, (_, failed))| *failed)
            .map(|(id, _)| *id)
            .collect();
        let reported_ok: HashSet<String> = reported.difference(&marked_failed).cloned().collect();
        let mut unknown = unknown_ids(finished, run_sel, &failed_ids, (&reported_ok, &behind));
        let vanished = vanished_ids(finished, run_sel, &unknown);
        let (unmoved, unchanged) = still_ids(finished, run_sel, &failed_ids);
        unknown.extend(unmoved);
        Verdict {
            behind,
            reported,
            marked_failed,
            failed: failed_ids.iter().map(|id| id.to_string()).collect(),
            unknown,
            vanished,
            unchanged,
        }
    }
}

fn all_current(ctx: &Ctx, looked: usize, skipped: &str) -> String {
    format!(
        "Nothing to upgrade on {}; nothing newer for {}{skipped}.",
        ctx.machine,
        amount(looked, 0)
    )
}

fn still_ids(
    finished: &Finished,
    run_sel: &[&Row],
    failed: &HashSet<&str>,
) -> (HashSet<String>, HashSet<String>) {
    run_sel
        .iter()
        .filter(|r| looks(r) && reached(r, finished).is_none())
        .map(|r| r.entry.id.to_string())
        .filter(|id| finished.after.iter().any(|a| a.entry.id == id.as_str()))
        .partition(|id| failed.contains(id.as_str()))
}

fn reached(r: &Row, finished: &Finished) -> Option<String> {
    let after = finished.after.iter().find(|a| a.entry.id == r.entry.id)?;
    let now = installed_of(after);
    (!now.is_empty() && now != installed_of(r)).then(|| now.to_string())
}

fn settled(finished: &Finished, id: &str) -> bool {
    let Some((_, wanted)) = finished.ran.settled.as_ref().filter(|(s, _)| s == id) else {
        return false;
    };
    finished
        .after
        .iter()
        .filter(|a| a.entry.id == id)
        .filter_map(|a| a.entry.versions.as_ref())
        .any(|v| v.installed == *wanted)
}

fn for_password<'a>(run_sel: &[&'a Row], after: &[Row], ran: &Ran) -> Vec<&'a Row> {
    let behind = behind_ids(after);
    let asked = |id: &String| {
        ran.waited.contains(id)
            || ran
                .runs
                .iter()
                .any(|(ids, _, o)| o.password && runner::asked_for(o, ids, id))
    };
    run_sel
        .iter()
        .copied()
        .filter(|r| {
            let id = r.entry.id.to_string();
            behind.contains(&id) && from_homebrew(r) && !ran.not_run.contains(&id) && asked(&id)
        })
        .collect()
}

fn vanished_ids(
    finished: &Finished,
    run_sel: &[&Row],
    unknown: &HashSet<String>,
) -> HashSet<String> {
    let readable = super::unread_areas().is_empty();
    run_sel
        .iter()
        .filter(|r| tool_kind(r).is_none_or(|kind| !finished.unread.contains(&kind)))
        .filter(|r| {
            let after = finished.after.iter().find(|a| a.entry.id == r.entry.id);
            let tool = from_homebrew(r) || tool_kind(r).is_some();
            after.map_or(readable && tool, |a| {
                a.status != Status::Unreadable && a.entry.mac.is_none()
            })
        })
        .map(|r| r.entry.id.to_string())
        .filter(|id| unknown.contains(id) && !finished.unchecked.contains(id))
        .collect()
}

fn from_homebrew(r: &Row) -> bool {
    is_kind(r, PackageKind::Formula) || is_kind(r, PackageKind::Cask)
}

fn install_hints(ctx: &Ctx, run_sel: &[&Row], vanished: &HashSet<String>) {
    let hints: Vec<(String, String)> = run_sel
        .iter()
        .filter(|r| vanished.contains(&r.entry.id.to_string()))
        .map(|r| {
            let quote = crate::output::shell_quote;
            let command = if r.entry.repo.is_some() {
                format!("heimr apply packages {}", quote(&r.entry.id.to_string()))
            } else if let Some(command) = install_command(ctx, r) {
                command
            } else if is_kind(r, PackageKind::Cask) {
                format!("brew install --cask {}", quote(&brew_name(r)))
            } else {
                format!("brew install --formula {}", quote(&brew_name(r)))
            };
            (command, "installs it again".to_string())
        })
        .collect();
    if !hints.is_empty() {
        ui::blank();
        ui::hints(&hints);
    }
}

fn unknown_ids(
    finished: &Finished,
    run_sel: &[&Row],
    failed_ids: &HashSet<&str>,
    seen: (&HashSet<String>, &HashSet<String>),
) -> HashSet<String> {
    let (reported, behind) = seen;
    run_sel
        .iter()
        .map(|r| r.entry.id.to_string())
        .filter(|id| {
            let lost = finished
                .after
                .iter()
                .find(|a| a.entry.id == id.as_str())
                .is_none_or(|a| a.entry.mac.is_none());
            let unchecked = finished.unchecked.contains(id);
            (unchecked || lost)
                && (failed_ids.contains(id.as_str()) || unchecked)
                && !reported.contains(id)
                && !behind.contains(id)
                && !finished.ran.not_run.contains(id)
                && !finished.ran.waited.contains(id)
        })
        .collect()
}

fn mark_results(run_sel: &[&Row], finished: &Finished, verdict: &Verdict) -> Vec<String> {
    run_sel
        .iter()
        .filter(|r| mark_one(r, finished, verdict))
        .map(|r| r.entry.id.to_string())
        .collect()
}

fn mark_one(r: &Row, finished: &Finished, verdict: &Verdict) -> bool {
    let id = r.entry.id.to_string();
    let name = shown_name(r);
    if finished.ran.not_run.contains(&id) || finished.ran.store_blocked.contains(&id) {
        ui::mark(Mark::Warn, &format!("left out: {name}"));
    } else if finished.ran.waited.contains(&id) {
        ui::mark(
            Mark::Warn,
            &format!("left out without administrator rights: {name}"),
        );
    } else if verdict.vanished.contains(&id) {
        ui::mark(
            Mark::Fail,
            &format!("no longer installed: {name}; the upgrade reported an error"),
        );
    } else if verdict.unchanged.contains(&id) {
        return false;
    } else if looks(r) && !finished.unchecked.contains(&id) {
        return mark_looked(r, finished);
    } else if verdict.unknown.contains(&id) {
        let why = if verdict.failed.contains(&id) {
            "the upgrade reported an error"
        } else {
            "the run reported nothing about it"
        };
        ui::mark(
            Mark::Warn,
            &format!("not checked: {name}; {why} and the check afterwards received no answer"),
        );
    } else if verdict.behind.contains(&id) {
        let now = finished
            .after
            .iter()
            .find(|a| a.entry.id == id.as_str())
            .and_then(newer_version)
            .unwrap_or_default();
        ui::mark(Mark::Fail, &format!("still behind: {name} ({now})"));
    } else if verdict.marked_failed.contains(&id) {
        ui::mark(
            Mark::Warn,
            &format!(
                "{name}: the upgrade reported an error, and the check afterwards shows it current"
            ),
        );
    } else {
        if !verdict.reported.contains(&id) {
            ui::mark(Mark::Ok, format!("{name} {}", available_of(r)).trim());
        }
        return true;
    }
    false
}

fn mark_looked(r: &Row, finished: &Finished) -> bool {
    let name = shown_name(r);
    let Some(now) = reached(r, finished) else {
        ui::mark(
            Mark::Fail,
            &format!("not updated: {name} {}", installed_of(r)),
        );
        return false;
    };
    ui::mark(Mark::Ok, &format!("{name} {} to {now}", installed_of(r)));
    true
}

fn late_rust(ctx: &Ctx, ran: &Ran, behind: &HashSet<String>) -> Vec<Blocked> {
    let mut late: Vec<Blocked> = Vec::new();
    for (ids, items, o) in &ran.runs {
        for ((id, item), needs) in ids.iter().zip(items).zip(&o.needs) {
            if let (Some(needs), true) = (needs, behind.contains(id)) {
                late.push(Blocked {
                    id: id.clone(),
                    why: format!(
                        "{} {} needs Rust {needs} to build",
                        item.label, item.version
                    ),
                    needs: needs.clone(),
                });
            }
        }
    }
    if !late.is_empty() {
        if let Some(active) = packages::rustc_version(ctx.sys) {
            for b in &mut late {
                b.why = format!("{}, and cargo uses {} here", b.why, release_of(&active));
            }
        }
    }
    late
}

fn dependency_result(deps_still: &[&String], deps: &[String]) {
    if !deps_still.is_empty() {
        ui::mark(
            Mark::Fail,
            &format!(
                "still behind: {} {}",
                if deps_still.len() == 1 {
                    "dependency"
                } else {
                    "dependencies"
                },
                deps_still
                    .iter()
                    .map(|d| d.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    } else if !deps.is_empty() {
        ui::mark(Mark::Ok, &n(deps.len(), "dependency", "dependencies"));
    }
}

fn output_note(ctx: &Ctx, log: &Path) {
    ui::note(&format!(
        "the full output is in {}",
        ui::tilde(&ctx.home, log)
    ));
}

fn log_notes(ctx: &Ctx, ran: &Ran, counts: &dyn Fn(&runner::Outcome) -> bool) {
    let mut seen = HashSet::new();
    for (_, _, o) in &ran.runs {
        if counts(o) {
            if let Some(p) = &o.log {
                if seen.insert(p.clone()) {
                    output_note(ctx, p);
                }
            }
        }
    }
}

fn finish_reasons(tally: &Tally, left_out: usize, unchecked: &str) -> Vec<String> {
    let mut reasons: Vec<String> = Vec::new();
    if left_out > 0 {
        reasons.push(format!(
            "{} left out because no password was given",
            n(left_out, "package", "packages")
        ));
    }
    if tally.not_run {
        reasons.push("heimr itself left out".into());
    }
    if tally.store_blocked > 0 {
        reasons.push(store_blocked(tally.store_blocked));
    }
    if tally.waits > 0 {
        reasons.push(waiting(tally.waits));
    }
    if !unchecked.is_empty() {
        reasons.push(format!("{unchecked} not checked"));
    }
    reasons
}

fn store_blocked(count: usize) -> String {
    format!(
        "{} left out because mas cannot run with administrator rights here",
        n(count, "app", "apps")
    )
}

fn nothing_ran(tally: &Tally, left_out: usize) {
    let mut why: Vec<String> = Vec::new();
    if left_out > 0 {
        why.push(format!(
            "{} {} a password, which heimr upgrade asks for in a terminal",
            n(left_out, "package", "packages"),
            if left_out == 1 { "needs" } else { "need" }
        ));
    }
    if tally.not_run {
        why.push("heimr itself was left out".into());
    }
    if tally.store_blocked > 0 {
        why.push(store_blocked(tally.store_blocked));
    }
    if tally.waits > 0 {
        why.push(waiting(tally.waits));
    }
    ui::done(
        Mark::Warn,
        &format!("Nothing upgraded; {}.", why.join("; ")),
    );
}

fn needed_by(ctx: &Ctx, chosen: &[String], excepted: &[String]) -> Vec<(String, String)> {
    if chosen.is_empty() || excepted.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["deps", "--for-each"];
    args.extend(chosen.iter().map(String::as_str));
    let Ok(out) = ctx.sys.run_env("brew", &args, &runner::BREW_ENV) else {
        return Vec::new();
    };
    if !out.ok() {
        return Vec::new();
    }
    let left: Vec<(String, String)> = packages::names_behind(ctx, PackageKind::Formula, excepted)
        .iter()
        .zip(excepted)
        .map(|(real, listed)| (short_dependency(real), short_dependency(listed)))
        .collect();
    let mut found: Vec<(String, String)> = Vec::new();
    for line in out.stdout_str().lines() {
        let Some((by, deps)) = line.split_once(':') else {
            continue;
        };
        let by = by
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or(by.trim())
            .to_string();
        for d in deps.split_whitespace() {
            let short = d.rsplit('/').next().unwrap_or(d);
            let Some((_, listed)) = left.iter().find(|(real, _)| real == short) else {
                continue;
            };
            if !found.iter().any(|(n, _)| n == listed) {
                found.push((listed.clone(), by.clone()));
            }
        }
    }
    found
}

pub(super) fn shown_name(r: &Row) -> String {
    if matches!(r.entry.id, EntryId::Toolchain(_)) {
        return r.entry.label.clone();
    }
    if let Some(app) = &r.entry.display {
        return app.clone();
    }
    short_name(r)
}

fn short_name(r: &Row) -> String {
    let name = brew_name(r);
    match tool_kind(r) {
        Some(PackageKind::Go) => crate::newer::go_program(&name).to_string(),
        Some(_) => name,
        None => name.rsplit('/').next().unwrap_or_default().to_string(),
    }
}

struct Looked {
    rows: Vec<Row>,
    loose: bool,
    unchecked: HashSet<String>,
    kept: Vec<String>,
}

fn outdated_rows(ctx: &Ctx, state: &mut State, filter: Option<&str>, json: bool) -> Result<Looked> {
    let checking = ui::Spinner::start("checking for newer versions");
    let (mut rows, mut loose) = if json {
        (collect(ctx, state, Some("packages"), filter)?, false)
    } else {
        search(ctx, state, Some("packages"), filter)?
    };
    remember_here(ctx, &rows, state);
    state.save(ctx.sys)?;
    let index = Index::default();
    let exact = |e: &Entry| filter.is_none_or(|f| filter_matches(e, f));
    let part = |e: &Entry| filter.is_some_and(|f| contains_name(e, f));
    let nothing = rows.is_empty() && !json;
    let shown = |e: &Entry| exact(e) || ((loose || nothing) && part(e));
    let names: Vec<String> = filter.map(String::from).into_iter().collect();
    let asked = wanted_tools(ctx, &rows, &names);
    let (mut unchecked, tools) = beside_tools(ctx, &asked, &index.tools, || {
        let mut unchecked: HashSet<String> = add_app_store(ctx, &mut rows).into_iter().collect();
        unchecked.extend(not_loaded(&rows));
        let known = |r: &Row| newer_version(r).is_some() && held(r);
        unchecked.extend(hold_untrusted(ctx, &mut rows, "check", &known));
        unchecked.extend(add_cargo(ctx, &mut rows, &index.crates, &shown));
        unchecked.extend(add_rustup(ctx, &mut rows, &shown));
        unchecked
    });
    let (silent, kept) = add_tools(ctx, &mut rows, &tools);
    unchecked.extend(silent);
    if nothing {
        loose = !rows.is_empty() && !rows.iter().any(|r| exact(&r.entry));
        if !loose {
            rows.retain(|r| exact(&r.entry));
            unchecked
                .retain(|id| is_source(id) || rows.iter().any(|r| r.entry.id.to_string() == *id));
        }
    }
    checking.stop();
    Ok(Looked {
        kept: kept_lines(rows.iter(), &kept),
        rows,
        loose,
        unchecked,
    })
}

pub fn outdated(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    json: bool,
) -> Result<i32> {
    if let Some(a) = area.filter(|a| *a != "packages") {
        ui::failure(&ui::Failure {
            what: format!("{a} has no versions"),
            why: vec!["only packages have versions, so --outdated lists nothing else".into()],
            commands: vec!["heimr status --outdated".into()],
        });
        return Ok(2);
    }
    let found = outdated_rows(ctx, state, filter, json)?;
    let Looked {
        rows, unchecked, ..
    } = &found;
    let mut newer: Vec<&Row> = rows.iter().filter(|r| newer_version(r).is_some()).collect();
    by_kind(&mut newer);
    let code = super::unread_code(if unchecked.is_empty() { 0 } else { 1 });
    if json {
        outdated_json(ctx, &found, &newer)?;
        return Ok(code);
    }
    if let (true, Some(f)) = (found.loose, filter) {
        ui::note(&format!(
            "No entry is named {f:?}; showing the entries that contain it"
        ));
        ui::blank();
    }
    let known = known_versions(rows, unchecked);
    let mut looked: Vec<&Row> = rows.iter().filter(|r| looks(r)).collect();
    by_kind(&mut looked);
    let looked_notes = || {
        unknown_notes(ctx, &looked, "heimr upgrade has it look");
        found.kept.iter().for_each(|line| ui::note(line));
    };
    if newer.is_empty() {
        looked_notes();
        nothing_newer(ctx, &found, filter, known);
        return Ok(code);
    }
    let hints = version_hints(ctx, rows, &newer, filter, found.loose);
    ui::table(&version_table(ctx, &newer));
    if !hints.is_empty() {
        ui::blank();
    }
    ui::hints(&hints);
    looked_notes();
    if !unchecked.is_empty() {
        ui::note(&format!(
            "could not be checked: {}",
            unchecked_names(rows, unchecked)
        ));
    }
    ui::done(Mark::Step, &newer_summary(newer.len(), known, unchecked));
    Ok(code)
}

fn outdated_json(ctx: &Ctx, found: &Looked, newer: &[&Row]) -> Result<()> {
    ui::json(&json_text(ctx, newer)?);
    if !found.unchecked.is_empty() {
        ui::warn(&format!(
            "could not be checked: {}",
            unchecked_names(&found.rows, &found.unchecked)
        ));
    }
    found.kept.iter().for_each(|line| ui::warn(line));
    Ok(())
}

fn known_versions(rows: &[Row], unchecked: &HashSet<String>) -> usize {
    rows.iter()
        .filter(|r| !unchecked.contains(&r.entry.id.to_string()))
        .filter(|r| {
            (r.entry.versions.is_some() && !looks(r))
                || (is_kind(r, PackageKind::Mas) && r.entry.mac.is_some())
        })
        .count()
}

fn nothing_newer(ctx: &Ctx, found: &Looked, filter: Option<&str>, known: usize) {
    let Looked {
        rows, unchecked, ..
    } = found;
    let others = !found.kept.is_empty() || rows.iter().any(looks);
    let text = match filter {
        Some(f) if rows.is_empty() && unchecked.is_empty() => {
            format!("Nothing matches {f:?} on {}.", ctx.machine)
        }
        _ if known == 0 && unchecked.is_empty() && rows.iter().any(looks) => {
            format!("No newer version is known on {}.", ctx.machine)
        }
        _ if known == 0 && unchecked.is_empty() && others => {
            format!("heimr upgrade has nothing to update on {}.", ctx.machine)
        }
        _ if known == 0 && unchecked.is_empty() => {
            format!("No package on {} reports a version.", ctx.machine)
        }
        _ if !unchecked.is_empty() => format!(
            "No update found on {} for {}; not checked: {}.",
            ctx.machine,
            n(known, "package", "packages"),
            unchecked_names(rows, unchecked)
        ),
        _ => format!(
            "{} is up to date on {} ({}).",
            if others {
                "Every other package"
            } else {
                "Every package"
            },
            ctx.machine,
            n(known, "package", "packages")
        ),
    };
    ui::done(
        if !unchecked.is_empty() {
            Mark::Warn
        } else if known == 0 {
            Mark::Skip
        } else {
            Mark::Ok
        },
        &text,
    );
}

fn newer_summary(newer: usize, known: usize, unchecked: &HashSet<String>) -> String {
    format!(
        "{} of {} {} a newer version{}.",
        newer,
        n(known, "package", "packages"),
        if newer == 1 { "has" } else { "have" },
        if unchecked.is_empty() {
            String::new()
        } else {
            format!("; {} could not be checked", unchecked_amount(unchecked))
        }
    )
}

fn retry_ids(run_sel: &[&Row], verdict: &Verdict, late: &[Blocked]) -> Vec<String> {
    let late_ids: HashSet<&str> = late.iter().map(|b| b.id.as_str()).collect();
    run_sel
        .iter()
        .filter(|r| {
            let id = r.entry.id.to_string();
            (verdict.behind.contains(&id) || verdict.unknown.contains(&id))
                && !verdict.vanished.contains(&id)
                && !late_ids.contains(id.as_str())
        })
        .map(|r| crate::output::shell_quote(&r.entry.id.to_string()))
        .collect()
}

fn unchecked_names(rows: &[Row], unchecked: &HashSet<String>) -> String {
    let mut names: Vec<String> = rows
        .iter()
        .filter(|r| unchecked.contains(&r.entry.id.to_string()))
        .map(shown_name)
        .chain(unchecked.iter().filter(|id| is_source(id)).cloned())
        .collect();
    names.sort();
    names.dedup();
    names.join(", ")
}
