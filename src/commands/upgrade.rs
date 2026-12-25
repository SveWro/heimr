use super::*;
use crate::areas::packages::PackageKind;

pub fn version_hints(
    ctx: &Ctx,
    rows: &[Row],
    newer: &[&Row],
    filter: Option<&str>,
    loose: bool,
) -> Vec<(String, String)> {
    let mut hints: Vec<(String, String)> = Vec::new();
    hints.extend(upgrade_hint(newer, filter, loose));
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

fn upgrade_hint(newer: &[&Row], filter: Option<&str>, loose: bool) -> Option<(String, String)> {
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
        (Some(f), _) if !loose => (
            format!("heimr upgrade {}", quote(f)),
            format!("updates {} listed", the(upgradable.len(), "the one")),
        ),
        (Some(_), [one]) => (
            format!("heimr upgrade {}", quote(&one.entry.id.to_string())),
            "updates the one listed".to_string(),
        ),
        (Some(_), _) => (
            "heimr upgrade <entry>".to_string(),
            "updates one of them".to_string(),
        ),
    })
}

fn upgrade_sources(upgradable: &[&Row]) -> String {
    let sources: Vec<&str> = [
        (
            [PackageKind::Formula, PackageKind::Cask].as_slice(),
            "Homebrew",
        ),
        ([PackageKind::Mas].as_slice(), "the App Store"),
        ([PackageKind::Cargo].as_slice(), "cargo"),
    ]
    .into_iter()
    .filter(|(kinds, _)| {
        upgradable
            .iter()
            .any(|r| kinds.iter().any(|k| is_kind(r, *k)))
    })
    .map(|(_, name)| name)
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
    match moved {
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
            _ => 5,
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
        table.row(vec![
            ui::truncate(&r.entry.label, 52),
            first_version(&v.installed),
            first_version(&v.available),
            version_tag(ctx, r).to_string(),
        ]);
    }
    table
}

pub(super) fn brew_name(r: &Row) -> String {
    match &r.entry.id {
        EntryId::Package(_, name) | EntryId::Toolchain(name) => name.clone(),
        id => id.to_string(),
    }
}

fn stays(r: &Row) -> bool {
    installed_by_hand(r) || held(r)
}

fn hold_untrusted(ctx: &Ctx, rows: &mut [Row], except: &[String]) -> Vec<String> {
    let spared = |e: &Entry| except.iter().any(|x| filter_matches(e, x));
    let newer = |r: &Row| {
        let updated = newer_version(r).is_some() && !stays(r) && !spared(&r.entry);
        updated && is_kind(r, PackageKind::Cask)
    };
    let names: Vec<String> = rows.iter().filter(|r| newer(r)).map(brew_name).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let held = crate::taps::untrusted_casks(ctx, &names);
    let mut ids = Vec::new();
    for r in rows.iter_mut().filter(|r| newer(r)) {
        let name = brew_name(r);
        if let Some((tap, _)) = name.rsplit_once('/').filter(|_| held.contains(&name)) {
            ui::warn(&packages::needs_trust(&r.entry.label, tap, "upgrade"));
            ids.push(r.entry.id.to_string());
            r.entry.versions = None;
        }
    }
    ids
}

type Behind = (Vec<Row>, Vec<String>, HashSet<String>);

pub struct Survey {
    pub installed: BTreeMap<String, String>,
    pub behind: Vec<String>,
    pub unchecked: Vec<String>,
}

pub fn version_survey(ctx: &Ctx, state: &mut State) -> Result<Survey> {
    let (rows, _, unchecked) = behind_now(ctx, state, &[])?;
    let names = |keep: &dyn Fn(&Row) -> bool| -> Vec<String> {
        let mut v: Vec<String> = rows.iter().filter(|r| keep(r)).map(shown_name).collect();
        v.sort();
        v.dedup();
        v
    };
    Ok(Survey {
        installed: rows
            .iter()
            .filter_map(|r| {
                r.entry
                    .versions
                    .as_ref()
                    .filter(|v| !v.installed.is_empty())
                    .map(|v| (shown_name(r), v.installed.clone()))
            })
            .collect(),
        behind: names(&|r| newer_version(r).is_some()),
        unchecked: names(&|r| unchecked.contains(&r.entry.id.to_string())),
    })
}

fn behind_now(ctx: &Ctx, state: &mut State, names: &[String]) -> Result<Behind> {
    let mut rows = collect(ctx, state, Some("packages"), None)?;
    remember_in_sync(&rows, state);
    state.save(ctx.sys)?;
    let wanted = |e: &Entry| names.is_empty() || names.iter().any(|n| filter_matches(e, n));
    rows.retain(|r| wanted(&r.entry));
    let mut unchecked = add_app_store(ctx, &mut rows);
    unchecked.extend(add_cargo(ctx, &mut rows, &wanted));
    unchecked.extend(add_rustup(ctx, &mut rows, &wanted));
    let unmatched: Vec<&String> = names
        .iter()
        .filter(|n| !rows.iter().any(|r| filter_matches(&r.entry, n)))
        .collect();
    let found = if !ctx.is_managed(AreaKind::Packages) {
        Vec::new()
    } else if names.is_empty() {
        packages::outdated_dependencies(ctx.sys)?
    } else if !unmatched.is_empty() {
        packages::outdated_dependencies(ctx.sys).unwrap_or_default()
    } else {
        Vec::new()
    };
    let listed: HashSet<&EntryId> = rows.iter().map(|r| &r.entry.id).collect();
    let ignored = |d: &str| packages::ignores(&ctx.desired, PackageKind::Formula, d);
    let deps = found
        .into_iter()
        .filter(|d| {
            !listed.contains(&EntryId::Package(PackageKind::Formula, d.clone()))
                && !ignored(d)
                && (names.is_empty()
                    || unmatched
                        .iter()
                        .any(|n| filter_matches(&dependency_entry(d), n)))
        })
        .collect();
    Ok((rows, deps, unchecked.into_iter().collect()))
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
        groups.entry(version_tag(ctx, r)).or_default().push(
            brew_name(r)
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
        );
    }
    let parts: Vec<String> = groups
        .iter()
        .map(|(tag, names)| format!("{} {tag}", names.join(", ")))
        .collect();
    ui::note(&format!("left as they are: {}", parts.join("; ")));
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
    upgrade_report(ctx, state, names, except, options).map(|u| u.code)
}

pub fn upgrade_report(
    ctx: &Ctx,
    state: &mut State,
    names: &[String],
    except: &[String],
    options: UpgradeOptions,
) -> Result<Upgraded> {
    let filter = if names.is_empty() {
        None
    } else {
        Some(names.join(" "))
    };
    let filter = filter.as_deref();
    let checking = ui::Spinner::start("checking for newer versions");
    if ctx.is_managed(AreaKind::Packages) {
        refresh_versions(ctx);
    }
    let behind = behind_now(ctx, state, names);
    checking.stop();
    let (mut rows, deps, mut unchecked) = behind?;
    if !names_fit(names, &rows, &deps) || !except_fit(except, names, &rows, &deps) {
        return upgraded(2);
    }
    unchecked.extend(hold_untrusted(ctx, &mut rows, except));
    let mut plan = Upgrade::new(ctx, &rows, deps, except, options);
    plan.unchecked = unchecked.len();
    if plan.sel.is_empty() && plan.deps.is_empty() {
        return Ok(plan.nothing_to_do(filter));
    }
    plan.show(filter);
    if !options.yes {
        if let Some(stopped) = plan.confirm(names)? {
            return Ok(stopped);
        }
    }
    plan.run(state, names)
}

fn refresh_versions(ctx: &Ctx) {
    let spinner = ui::Spinner::start("Homebrew fetches the current versions");
    let fetched = ctx
        .sys
        .run_env("brew", &["update", "--quiet"], &runner::BREW_ENV);
    spinner.stop();
    let why = match fetched {
        Ok(o) if o.ok() => None,
        Ok(o) => Some(
            o.stderr
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("no reason given")
                .to_string(),
        ),
        Err(e) => Some(e.to_string()),
    };
    if let Some(why) = why {
        ui::warn(&format!(
            "brew update failed, so the versions are as of the last update: {why}"
        ));
    }
}

fn known(name: &str, rows: &[Row], deps: &[String]) -> bool {
    rows.iter().any(|r| filter_matches(&r.entry, name))
        || deps
            .iter()
            .any(|d| filter_matches(&dependency_entry(d), name))
}

fn names_fit(names: &[String], rows: &[Row], deps: &[String]) -> bool {
    for name in names {
        if known(name, rows, deps) {
            continue;
        }
        if AreaKind::parse(name).is_some() {
            ui::failure(&ui::Failure {
                what: format!("{name} has no versions"),
                why: vec!["heimr upgrade only handles packages".into()],
                commands: vec!["heimr upgrade".into()],
            });
            return false;
        }
        ui::note(&format!("No package is named {name:?}"));
    }
    true
}

fn except_fit(except: &[String], names: &[String], rows: &[Row], deps: &[String]) -> bool {
    for name in except {
        if known(name, rows, deps) {
            continue;
        }
        if !names.is_empty() {
            ui::note(&format!(
                "--except {name} names none of the packages this run looks at"
            ));
            continue;
        }
        ui::failure(&ui::Failure {
            what: format!("--except {name} names no package on this Mac"),
            why: vec![
                "a mistyped name would let the package be upgraded after all, so nothing was upgraded"
                    .into(),
                "heimr status packages shows the names".into(),
            ],
            commands: vec!["heimr status packages".into()],
        });
        return false;
    }
    true
}

fn short_dependency(d: &str) -> String {
    d.rsplit('/').next().unwrap_or(d).to_string()
}

fn first_version(v: &str) -> String {
    v.split(',').next().unwrap_or(v).to_string()
}

fn version_step(r: &Row) -> String {
    r.entry
        .versions
        .as_ref()
        .map(|v| {
            format!(
                "{} to {}",
                first_version(&v.installed),
                first_version(&v.available)
            )
        })
        .unwrap_or_default()
}

pub(super) fn available_of(r: &Row) -> String {
    r.entry
        .versions
        .as_ref()
        .map(|v| first_version(&v.available))
        .unwrap_or_default()
}

fn behind_ids(after: &[Row]) -> HashSet<String> {
    after
        .iter()
        .filter(|r| newer_version(r).is_some())
        .map(|r| r.entry.id.to_string())
        .collect()
}

struct Upgrade<'a> {
    ctx: &'a Ctx<'a>,
    rows: &'a [Row],
    except: &'a [String],
    options: UpgradeOptions,
    deps: Vec<String>,
    sel: Vec<&'a Row>,
    left: Vec<&'a Row>,
    excepted_formulae: Vec<String>,
    blocked: Vec<Blocked>,
    from: Option<RustFrom>,
    held_back: Vec<String>,
    rust: Vec<String>,
    unchecked: usize,
}

struct Finished {
    ran: Ran,
    after: Vec<Row>,
    deps_after: Vec<String>,
    unchecked: HashSet<String>,
    password_settled: bool,
}

struct Verdict {
    behind: HashSet<String>,
    reported: HashSet<String>,
    marked_failed: HashSet<String>,
    failed: HashSet<String>,
    unknown: HashSet<String>,
    vanished: HashSet<String>,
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
            .filter(|r| newer_version(r).is_some() && spared(&r.entry))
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
            .map(shown_name)
            .chain(spared_deps.iter().map(|d| short_dependency(d)))
            .collect();
        if !excepted.is_empty() {
            ui::note(&format!("left out with --except: {}", excepted.join(", ")));
        }
        let mut sel: Vec<&Row> = newer.iter().copied().filter(|r| !stays(r)).collect();
        let left: Vec<&Row> = newer.iter().copied().filter(|r| stays(r)).collect();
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
            unchecked: 0,
        }
    }

    fn nothing_to_do(&self, filter: Option<&str>) -> Upgraded {
        let ctx = self.ctx;
        left_alone(ctx, self.rows, &self.left, filter);
        let rust = rust_notes(ctx, self.rows, &self.blocked, self.from.as_ref());
        if !self.held_back.is_empty() {
            ui::done(
                Mark::Skip,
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
        if self.unchecked > 0 {
            ui::done(
                Mark::Warn,
                &format!(
                    "Nothing to upgrade on {} among what could be checked; {} could not be checked, the warnings above say why.",
                    ctx.machine,
                    n(self.unchecked, "package", "packages")
                ),
            );
            return Upgraded {
                code: 1,
                rust,
                ..Default::default()
            };
        }
        let text = match filter {
            Some(f) if self.rows.is_empty() => format!("Nothing matches {f:?} on {}.", ctx.machine),
            _ => format!("Nothing to upgrade on {}.", ctx.machine),
        };
        let mark = if self.rows.is_empty() {
            Mark::Skip
        } else {
            Mark::Ok
        };
        ui::done(mark, &text);
        Upgraded {
            code: 0,
            ..Default::default()
        }
    }

    fn show(&mut self, filter: Option<&str>) {
        if !self.sel.is_empty() {
            ui::table(&version_table(self.ctx, &self.sel));
            ui::blank();
        }
        self.show_dependencies();
        self.show_formula_notes();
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
        if self.except.is_empty() {
            ui::note("Homebrew also upgrades what these formulae need and what depends on them if it is behind, and it removes the old versions");
            return;
        }
        ui::note("Homebrew also upgrades what these formulae need if it is behind, and it removes the old versions");
        ui::note("Homebrew does not upgrade what depends on them this time");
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
        let question = format!("Upgrade {}?", amount(self.sel.len(), self.deps.len()));
        let answer = if self.sel.len() > 1 {
            ui::ask(&format!("{question} y yes, p pick, n no"), "no")?
        } else {
            ui::ask(&format!("{question} y yes, n no"), "no")?
        }
        .unwrap_or_default()
        .to_lowercase();
        let go = match answer.as_str() {
            a if ui::is_yes(a) => true,
            "p" | "pick" if self.sel.len() > 1 => self.pick()?,
            _ => false,
        };
        if go {
            return Ok(None);
        }
        ui::done(Mark::Skip, "Nothing done.");
        Ok(Some(self.stopped()))
    }

    fn ask_for_yes(&self, names: &[String]) {
        let mut again = vec!["heimr upgrade".to_string()];
        again.extend(names.iter().map(|n| crate::output::shell_quote(n)));
        if !self.except.is_empty() {
            again.push(format!(
                "--except {}",
                crate::output::shell_quote(&self.except.join(","))
            ));
        }
        again.push("--yes".into());
        if self.options.no_quit {
            again.push("--no-quit".into());
        }
        ui::failure(&ui::Failure {
            what: "Nothing upgraded".into(),
            why: vec![format!(
                "heimr asks before upgrading and {}; --yes upgrades {}",
                ui::no_question(),
                amount(self.sel.len(), self.deps.len())
            )],
            commands: vec![again.join(" ")],
        });
    }

    fn pick(&mut self) -> Result<bool> {
        let items: Vec<ui::PickItem> = self
            .sel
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
        self.sel = keep.into_iter().map(|i| self.sel[i]).collect();
        self.deps.clear();
        let (blocked, from) = rust_blocked(self.ctx, &self.sel, &self.deps);
        self.sel
            .retain(|r| !blocked.iter().any(|b| r.entry.id == b.id.as_str()));
        self.held_back.extend(blocked.iter().map(|b| b.why.clone()));
        self.rust
            .extend(rust_notes(self.ctx, self.rows, &blocked, from.as_ref()));
        Ok(!self.sel.is_empty())
    }

    fn root_ids(&self) -> HashSet<String> {
        let idx = search::load_index(self.ctx.sys).ok().flatten();
        let every = packages::every_cask_may_need_root(self.ctx, idx.as_ref());
        let pkg = |r: &Row| {
            is_kind(r, PackageKind::Cask)
                && (every
                    || idx
                        .as_ref()
                        .and_then(|i| {
                            i.get(
                                search::Kind::Cask,
                                brew_name(r).rsplit('/').next().unwrap_or_default(),
                            )
                        })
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
            dependents: self.except.is_empty(),
        };
        let mut ran = upgrade_runs(self.ctx, run_sel, &self.deps, settings, root_ids)?;
        let (mut after, mut deps_after, mut unchecked) = behind_now(self.ctx, state, names)?;
        let mut password_settled = false;
        if ran.runs.iter().any(|(_, _, o)| o.password) {
            let again = for_password(run_sel, &after, &ran);
            let deps_again: Vec<String> = self
                .deps
                .iter()
                .filter(|d| deps_after.contains(d))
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
                (after, deps_after, unchecked) = behind_now(self.ctx, state, names)?;
                password_settled = true;
            } else {
                ran.waited
                    .extend(again.iter().map(|r| r.entry.id.to_string()));
                password_settled = true;
            }
        }
        Ok(Finished {
            ran,
            after,
            deps_after,
            unchecked,
            password_settled,
        })
    }

    fn run(mut self, state: &mut State, names: &[String]) -> Result<Upgraded> {
        let root_ids = self.root_ids();
        let run_sel: Vec<&Row> = self.sel.clone();
        ui::blank();
        let finished = self.run_upgrades(state, names, &run_sel, &root_ids)?;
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
        Ok(self.finish(tally, left_out.len(), finished.ran.refused, done))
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
                !ran.not_run.contains(&id) && !ran.waited.contains(&id)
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
        retry_hint(&retry, &deps_still);
        if broken && bad == 0 {
            ui::warn(
                "Homebrew or the App Store ended with an error although every package is current",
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
        }
    }

    fn finish(
        self,
        tally: Tally,
        left_out: usize,
        refused: Option<String>,
        done: Vec<String>,
    ) -> Upgraded {
        let reasons = finish_reasons(&tally, left_out, self.unchecked);
        let unchecked = self.unchecked > 0;
        let upgraded = Upgraded {
            code: 2,
            password: left_out,
            heimr: refused,
            rust: self.rust,
            done,
            waiting: self.held_back,
        };
        if tally.total == 0 {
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
        let text = if tally.bad == 0 {
            format!("Upgraded {}{skipped}.", amount(tally.ran, self.deps.len()))
        } else {
            format!(
                "Upgraded {} of {}; {} still behind{}{skipped}.",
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
        let unknown = unknown_ids(finished, run_sel, &failed_ids, (&reported_ok, &behind));
        let vanished = vanished_ids(finished, &unknown);
        Verdict {
            behind,
            reported,
            marked_failed,
            failed: failed_ids.iter().map(|id| id.to_string()).collect(),
            unknown,
            vanished,
        }
    }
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
            behind.contains(&id)
                && (is_kind(r, PackageKind::Formula) || is_kind(r, PackageKind::Cask))
                && !ran.not_run.contains(&id)
                && asked(&id)
        })
        .collect()
}

fn vanished_ids(finished: &Finished, unknown: &HashSet<String>) -> HashSet<String> {
    unknown
        .iter()
        .filter(|id| {
            !finished.unchecked.contains(*id)
                && finished
                    .after
                    .iter()
                    .find(|a| a.entry.id == id.as_str())
                    .is_some_and(|a| a.status != Status::Unreadable && a.entry.mac.is_none())
        })
        .cloned()
        .collect()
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
    } else if verdict.unknown.contains(&id) {
        let why = if verdict.failed.contains(&id) {
            "the upgrade reported an error"
        } else {
            "the run said nothing about it"
        };
        ui::mark(
            Mark::Warn,
            &format!("not checked: {name}; {why} and the check afterwards got no answer"),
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

fn log_notes(ctx: &Ctx, ran: &Ran, counts: &dyn Fn(&runner::Outcome) -> bool) {
    let mut seen = HashSet::new();
    for (_, _, o) in &ran.runs {
        if counts(o) {
            if let Some(p) = &o.log {
                if seen.insert(p.clone()) {
                    ui::note(&format!(
                        "the full output is in {}",
                        ui::tilde(&ctx.home, p)
                    ));
                }
            }
        }
    }
}

fn retry_hint(retry: &[String], deps_still: &[&String]) {
    if retry.is_empty() && deps_still.is_empty() {
        return;
    }
    ui::blank();
    if deps_still.is_empty() {
        ui::hint(
            &format!("heimr upgrade {}", retry.join(" ")),
            if retry.len() == 1 {
                "tries it again; the log says what went wrong"
            } else {
                "tries them again; the log says what went wrong"
            },
        );
    } else {
        ui::hint(
            "heimr upgrade",
            "tries again, dependencies included; the log says what went wrong",
        );
    }
}

fn finish_reasons(tally: &Tally, left_out: usize, unchecked: usize) -> Vec<String> {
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
    if unchecked > 0 {
        reasons.push(format!(
            "{} not checked",
            n(unchecked, "package", "packages")
        ));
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
        Mark::Skip,
        &format!("Nothing upgraded; {}.", why.join("; ")),
    );
}

fn needed_by(ctx: &Ctx, chosen: &[String], excepted: &[String]) -> Vec<(String, String)> {
    if chosen.is_empty() || excepted.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["deps", "--installed", "--for-each"];
    args.extend(chosen.iter().map(String::as_str));
    let Ok(out) = ctx.sys.run_env("brew", &args, &runner::BREW_ENV) else {
        return Vec::new();
    };
    if !out.ok() {
        return Vec::new();
    }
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
            if excepted.iter().any(|x| x == short) && !found.iter().any(|(n, _)| n == short) {
                found.push((short.to_string(), by.clone()));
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
    brew_name(r)
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn outdated_rows(
    ctx: &Ctx,
    state: &mut State,
    filter: Option<&str>,
    json: bool,
) -> Result<(Vec<Row>, bool, HashSet<String>)> {
    let checking = ui::Spinner::start("checking for newer versions");
    let (mut rows, loose) = if json {
        (collect(ctx, state, Some("packages"), filter)?, false)
    } else {
        search(ctx, state, Some("packages"), filter)?
    };
    remember_in_sync(&rows, state);
    state.save(ctx.sys)?;
    let mut unchecked: HashSet<String> = add_app_store(ctx, &mut rows).into_iter().collect();
    let shown = |e: &Entry| {
        filter.is_none_or(|f| filter_matches(e, f) || (loose && search_label(e).contains(f)))
    };
    unchecked.extend(add_cargo(ctx, &mut rows, &shown));
    unchecked.extend(add_rustup(ctx, &mut rows, &shown));
    checking.stop();
    Ok((rows, loose, unchecked))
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
    let (rows, loose, unchecked) = outdated_rows(ctx, state, filter, json)?;
    let mut newer: Vec<&Row> = rows.iter().filter(|r| newer_version(r).is_some()).collect();
    by_kind(&mut newer);
    let code = if unchecked.is_empty() { 0 } else { 1 };
    if json {
        outdated_json(&rows, &newer, &unchecked)?;
        return Ok(code);
    }
    if let (true, Some(f)) = (loose, filter) {
        ui::note(&format!(
            "No entry is named {f:?}; showing the entries that contain it"
        ));
        ui::blank();
    }
    let known = known_versions(&rows, &unchecked);
    if newer.is_empty() {
        nothing_newer(ctx, &rows, filter, known, &unchecked);
        return Ok(code);
    }
    ui::table(&version_table(ctx, &newer));
    let hints = version_hints(ctx, &rows, &newer, filter, loose);
    if !hints.is_empty() {
        ui::blank();
    }
    ui::hints(&hints);
    if !unchecked.is_empty() {
        ui::note(&format!(
            "could not be checked: {}",
            unchecked_names(&rows, &unchecked)
        ));
    }
    ui::done(
        Mark::Step,
        &newer_summary(newer.len(), known, unchecked.len()),
    );
    Ok(code)
}

fn outdated_json(rows: &[Row], newer: &[&Row], unchecked: &HashSet<String>) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&json_rows(newer))?);
    if !unchecked.is_empty() {
        ui::warn(&format!(
            "could not be checked: {}",
            unchecked_names(rows, unchecked)
        ));
    }
    Ok(())
}

fn known_versions(rows: &[Row], unchecked: &HashSet<String>) -> usize {
    rows.iter()
        .filter(|r| !unchecked.contains(&r.entry.id.to_string()))
        .filter(|r| {
            r.entry.versions.is_some() || (is_kind(r, PackageKind::Mas) && r.entry.mac.is_some())
        })
        .count()
}

fn nothing_newer(
    ctx: &Ctx,
    rows: &[Row],
    filter: Option<&str>,
    known: usize,
    unchecked: &HashSet<String>,
) {
    let text = match filter {
        Some(f) if rows.is_empty() => format!("Nothing matches {f:?} on {}.", ctx.machine),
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
            "Every package is up to date on {} ({}).",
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

fn newer_summary(newer: usize, known: usize, unchecked: usize) -> String {
    format!(
        "{} of {} {} a newer version{}.",
        newer,
        n(known, "package", "packages"),
        if newer == 1 { "has" } else { "have" },
        if unchecked == 0 {
            String::new()
        } else {
            format!(
                "; {} could not be checked",
                n(unchecked, "package", "packages")
            )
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
        .collect();
    names.sort();
    names.dedup();
    names.join(", ")
}
