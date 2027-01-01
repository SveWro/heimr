use super::*;
use crate::agent;
use crate::areas::defaults::Write;
use crate::by_hand;
use crate::journal::{self, Origin};
use crate::remote;
use crate::unicode::{decomposed, UTF8};
use std::borrow::Borrow;
use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::time::Instant;

fn replace_apps(ctx: &Ctx, refused: &[areas::packages::Refusal], yes: bool) -> Result<Vec<Aside>> {
    if refused.is_empty() {
        return Ok(Vec::new());
    }
    let chosen: Vec<&areas::packages::Refusal> = if ctx.replace {
        refused.iter().collect()
    } else if !yes && ctx.interactive && ui::out().tty {
        ask_replace(ctx, refused)?
    } else {
        Vec::new()
    };
    Ok(chosen
        .into_iter()
        .filter_map(|r| move_aside(ctx, r))
        .collect())
}

fn ask_replace<'r>(
    ctx: &Ctx,
    refused: &'r [areas::packages::Refusal],
) -> Result<Vec<&'r areas::packages::Refusal>> {
    let mut t = ui::Table::new(&["app", "here", "homebrew"]);
    for r in refused {
        for app in &r.apps {
            t.row(vec![
                ui::tilde(&ctx.home, app),
                r.here.clone(),
                r.offered.clone(),
            ]);
        }
    }
    ui::blank();
    ui::table(&t);
    ui::blank();
    ui::note("replacing moves the copy here aside and installs Homebrew's; if that works, the old copy is moved to the Trash, otherwise heimr restores it; settings in ~/Library are left unchanged");
    ui::blank();
    let apps = refused.iter().map(|r| r.apps.len()).sum();
    let question = format!("Replace {} with Homebrew's?", n(apps, "app", "apps"));
    let answer = if refused.len() > 1 {
        ui::ask(&format!("{question} y yes, p pick, n no"), "no")?
    } else {
        ui::ask(&format!("{question} y yes, n no"), "no")?
    }
    .unwrap_or_default()
    .to_lowercase();
    Ok(match answer.as_str() {
        a if ui::is_yes(a) => refused.iter().collect(),
        "p" | "pick" if refused.len() > 1 => {
            let items: Vec<ui::PickItem> = refused
                .iter()
                .map(|r| ui::PickItem {
                    label: r.tok.clone(),
                    detail: r.summary(),
                })
                .collect();
            match ui::pick("Replace which?", &items)? {
                Some(keep) => refused
                    .iter()
                    .zip(keep)
                    .filter(|(_, k)| *k)
                    .map(|(r, _)| r)
                    .collect(),
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    })
}

fn move_aside(ctx: &Ctx, r: &areas::packages::Refusal) -> Option<Aside> {
    if let Some(odd) = r.apps.iter().find(|a| !is_bundle(a)) {
        ui::warn(&format!(
            "{} is not an app bundle, so heimr does not move it aside",
            ui::tilde(&ctx.home, odd)
        ));
        return None;
    }
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for app in &r.apps {
        let name = app
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut aside = app.with_file_name(format!("{name}{ASIDE}"));
        let mut i = 2;
        while ctx.sys.exists(&aside) {
            aside = app.with_file_name(format!("{name}{ASIDE}-{i}"));
            i += 1;
        }
        if let Err(e) = ctx.sys.rename(app, &aside) {
            ui::warn(&format!(
                "{} remains where it is: {e:#}",
                ui::tilde(&ctx.home, app)
            ));
            for (app, aside) in done.iter().rev() {
                if ctx.sys.rename(aside, app).is_err() {
                    ui::warn(&format!(
                        "{} could not be moved back; it is at {}",
                        ui::tilde(&ctx.home, app),
                        ui::tilde(&ctx.home, aside)
                    ));
                }
            }
            return None;
        }
        ui::warn(&format!(
            "moved {} aside to {} while Homebrew installs its copy",
            ui::tilde(&ctx.home, app),
            ui::tilde(&ctx.home, &aside)
        ));
        done.push((app.clone(), aside));
    }
    Some(Aside {
        key: r.key.clone(),
        tok: r.tok.clone(),
        moves: done,
    })
}

const ASIDE: &str = ".heimr-old";

pub struct LeftAside {
    pub what: String,
    pub back: Option<String>,
}

pub fn left_aside(ctx: &Ctx) -> Vec<LeftAside> {
    let found: Vec<(PathBuf, PathBuf, u32)> =
        by_hand::in_app_folders(ctx, &|p| app_of_aside(p).is_some())
            .into_iter()
            .filter_map(|aside| {
                let (app, count) = app_of_aside(&aside)?;
                Some((aside, app, count))
            })
            .collect();
    let newest = |app: &Path| {
        let copies = found.iter().filter(|(_, a, _)| a == app);
        copies.max_by_key(|(_, _, count)| *count).map(|c| &c.0)
    };
    found
        .iter()
        .map(|(aside, app, _)| described_aside(ctx, aside, app, newest(app) == Some(aside)))
        .collect()
}

fn described_aside(ctx: &Ctx, aside: &Path, app: &Path, newest: bool) -> LeftAside {
    let shown = ui::tilde(&ctx.home, aside);
    let quoted = |p: &Path| crate::output::shell_quote(&p.to_string_lossy());
    let here = ui::tilde(&ctx.home, app);
    if ctx.sys.exists(app) {
        LeftAside {
            what: format!("{shown} is an old copy heimr moved aside; {here} is there as well, so the old copy can be moved to the Trash once that one works"),
            back: None,
        }
    } else if newest {
        LeftAside {
            what: format!("{shown} is an app heimr moved aside for Homebrew's copy, and that run ended before it could restore it"),
            back: Some(format!("mv {} {}", quoted(aside), quoted(app))),
        }
    } else {
        LeftAside {
            what: format!("{shown} is an older copy heimr moved aside; it can be moved to the Trash once {here} is back and works"),
            back: None,
        }
    }
}

fn app_of_aside(path: &Path) -> Option<(PathBuf, u32)> {
    let (app, count) = path.file_name()?.to_str()?.rsplit_once(ASIDE)?;
    let count = if count.is_empty() {
        1
    } else {
        count.strip_prefix('-')?.parse().ok()?
    };
    let app = path.with_file_name(app);
    is_bundle(&app).then_some((app, count))
}

fn warn_about_asides(ctx: &Ctx) {
    for left in left_aside(ctx) {
        ui::warn(&left.what);
        if let Some(back) = left.back {
            ui::hint(&back, "restores it");
        }
    }
}

fn is_bundle(app: &std::path::Path) -> bool {
    app.extension().is_some_and(|e| e == "app") && app.file_stem().is_some_and(|s| !s.is_empty())
}

struct Aside {
    key: String,
    tok: String,
    moves: Vec<(PathBuf, PathBuf)>,
}

fn settle_asides(ctx: &Ctx, moved: Vec<Aside>, applied: &HashSet<String>) {
    for m in moved {
        if applied.contains(&m.key) {
            for (app, aside) in &m.moves {
                match ctx
                    .sys
                    .run("/usr/bin/trash", &["-s", &aside.to_string_lossy()])
                {
                    Ok(o) if o.ok() => ui::mark(
                        Mark::Ok,
                        &format!(
                            "{}: Homebrew's copy is installed; the old {} is in the Trash",
                            m.tok,
                            ui::tilde(&ctx.home, app)
                        ),
                    ),
                    _ => ui::warn(&format!(
                        "{}: Homebrew's copy is installed; the old copy remains at {}",
                        m.tok,
                        ui::tilde(&ctx.home, aside)
                    )),
                }
            }
        } else {
            for (app, aside) in m.moves.iter().rev() {
                if ctx.sys.exists(app) || ctx.sys.rename(aside, app).is_err() {
                    ui::warn(&format!(
                        "{}: Homebrew could not install its copy; the old one is at {}",
                        m.tok,
                        ui::tilde(&ctx.home, aside)
                    ));
                } else {
                    ui::mark(
                        Mark::Fail,
                        &format!(
                            "{}: Homebrew could not install its copy, the old {} is back in place",
                            m.tok,
                            ui::tilde(&ctx.home, app)
                        ),
                    );
                }
            }
        }
    }
}

fn print_plan(ctx: &Ctx, areas: &[Box<dyn Area>], sel: &[&Row]) {
    let o = ui::out();
    let mut table = ui::Table::new(&["area", "entry", "change"]).fit(2);
    let veil = Veil::over(ctx);
    for r in sel {
        let a = area_by_kind(areas, r.entry.area());
        let mut what = a.describe(ctx, &veil.row(r).entry);
        let note = r.entry.note.as_ref();
        if let Some(n) = note.filter(|n| !n.starts_with("appdir ") && !what.contains(n.as_str())) {
            let services = r.entry.area() == AreaKind::Services;
            what.push_str(if services { "; " } else { " " });
            what.push_str(&o.dim(n));
        }
        if let Some(n) = login_note(&r.entry) {
            what = format!("{n}; {what}");
        }
        table.row(vec![
            r.entry.area().to_string(),
            ui::truncate(&r.entry.label, 52),
            what,
        ]);
    }
    ui::table(&table);
    notable(ctx, sel);
}

fn notable(ctx: &Ctx, sel: &[&Row]) {
    let deleted: Vec<String> = sel
        .iter()
        .filter_map(|r| areas::defaults::deletions(ctx, &r.entry))
        .chain(areas::system::notes(ctx, sel.iter().map(|r| &r.entry)))
        .collect();
    if !deleted.is_empty() {
        ui::blank();
    }
    for text in deleted {
        ui::note(&text);
    }
}

pub fn plan(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    options: PlanOptions,
) -> Result<i32> {
    let PlanOptions { all, json } = options;
    let rows = collect(ctx, state, area, filter)?;
    remember_here(ctx, &rows, state);
    state.save(ctx.sys)?;
    let short = filter.map(|f| super::home_short(ctx, f));
    let sel = chosen(ctx, &rows, all, short.as_deref());
    let changes = changes_in(&sel);
    let waiting = undecided(&rows, &sel);
    if json {
        ui::json(&json_text(ctx, &sel)?);
        return Ok(unread_code(plan_code(&rows, &sel, changes + waiting)));
    }
    config_warning(ctx);
    if sel.is_empty() {
        note_unreadable(&rows);
        if !all {
            pending_hint(&rows, &sel, &scope_words(area, filter), false);
        }
        if waiting > 0 {
            ui::done(Mark::Step, &waiting_line("Nothing to apply yet", waiting));
            return Ok(left_unread(2));
        }
        nothing(ctx, &rows, area, filter, &nothing_to_apply(&rows));
        return Ok(left_unread(plan_code(&rows, &sel, 0)));
    }
    let areas = areas::all();
    print_plan(ctx, &areas, &sel);
    restart_note(&sel);
    reload_note(ctx, &sel);
    question_note(ctx, &sel);
    dock_note(&rows, &sel);
    ui::blank();
    note_unreadable(&rows);
    if !all {
        pending_hint(&rows, &sel, &scope_words(area, filter), false);
    }
    plan_summary(&sel, changes);
    Ok(left_unread(plan_code(&rows, &sel, changes + waiting)))
}

fn chosen<'a>(ctx: &Ctx, rows: &'a [Row], all: bool, filter: Option<&str>) -> Vec<&'a Row> {
    let mut sel = selection(rows, Side::Repo, all, filter);
    sel.extend(links_asked_for(ctx, rows, all, filter));
    sel
}

fn links_asked_for<'a>(
    ctx: &Ctx,
    rows: &'a [Row],
    all: bool,
    filter: Option<&str>,
) -> Vec<&'a Row> {
    let named = named(rows, filter);
    let asked = |r: &Row| named(r) || (all && filter.is_some());
    let linked = |r: &&Row| match &r.entry.id {
        EntryId::File(rel) => {
            r.status == Status::InSync && asked(r) && crate::links::over(ctx, rel).is_some()
        }
        _ => false,
    };
    rows.iter().filter(linked).collect()
}

fn links_that_stay(links: &[&Row]) {
    for r in links {
        ui::note(&format!(
            "{} is in sync and remains a link; `heimr apply` puts a file in its place only while a user is at this Mac",
            r.entry.label
        ));
    }
}

fn nothing_to_apply(rows: &[Row]) -> String {
    match not_readable(rows) {
        Some(left) => format!("Nothing to apply; {left}."),
        None => "Nothing to apply.".into(),
    }
}

fn changes_something(r: &Row) -> bool {
    !areas::defaults::nothing_to_import(&r.entry)
}

fn changes_in(sel: &[&Row]) -> usize {
    sel.iter().filter(|r| changes_something(r)).count()
}

fn plan_code(rows: &[Row], sel: &[&Row], open: usize) -> i32 {
    match (open, sel.is_empty()) {
        (0, true) => unreadable_code(rows, 0),
        (0, false) => 1,
        _ => 2,
    }
}

fn plan_summary(sel: &[&Row], changes: usize) {
    if changes == 0 {
        let entries = n(sel.len(), "entry", "entries");
        ui::done(
            Mark::Warn,
            &format!("Nothing to apply; the repository has no values for {entries}."),
        );
        return;
    }
    let root = sel.iter().filter(|r| r.entry.needs_root).count();
    let rights = if root > 0 {
        format!(", {root} need root")
    } else {
        String::new()
    };
    ui::done(
        Mark::Step,
        &format!("{} to apply{rights}.", n(changes, "change", "changes")),
    );
}

fn installs(sel: &[&Row]) -> bool {
    sel.iter().any(|r| r.entry.area() == AreaKind::Packages)
}

fn dock_note(rows: &[Row], sel: &[&Row]) {
    if !installs(sel) {
        return;
    }
    let waiting: Vec<&str> = rows
        .iter()
        .filter(|r| r.entry.area() == AreaKind::Dock && r.status == Status::InSync)
        .filter_map(|r| r.entry.note.as_deref()?.strip_prefix(areas::dock::SKIPPED))
        .flat_map(|apps| apps.split(", "))
        .filter(|app| !app.starts_with("other:"))
        .collect();
    if waiting.is_empty() {
        return;
    }
    ui::note(&format!(
        "{} {} to the Dock as soon as {} installed",
        waiting.join(", "),
        if waiting.len() == 1 {
            "is added"
        } else {
            "are added"
        },
        if waiting.len() == 1 {
            "it is"
        } else {
            "they are"
        }
    ));
}

fn restart_of(r: &Row) -> Option<FollowUp> {
    match &r.entry.id {
        EntryId::Default { domain, .. } => areas::defaults::followup_for(domain),
        EntryId::Domain(domain) if changes_something(r) => areas::defaults::followup_for(domain),
        EntryId::Appearance(friendly) if friendly != "dark" => Some(FollowUp::ActivateSettings),
        _ => None,
    }
}

fn reload_note(ctx: &Ctx, sel: &[&Row]) {
    let notes = areas::services::reload_notes(ctx, sel.iter().map(|r| &r.entry));
    if !notes.is_empty() {
        ui::blank();
    }
    for note in &notes {
        ui::note(note);
    }
}

fn question_note(ctx: &Ctx, sel: &[&Row]) {
    let entries = sel.iter().map(|r| &r.entry);
    if let Some(note) = areas::default_apps::question_note(ctx, entries) {
        ui::blank();
        ui::note(&note);
    }
}

fn restart_note(sel: &[&Row]) {
    let restarts: Vec<FollowUp> = sel.iter().filter_map(|r| restart_of(r)).collect();
    let what = match (
        restarts.contains(&FollowUp::ActivateSettings),
        restarts.contains(&FollowUp::KillDock),
    ) {
        (true, true) => "Finder, SystemUIServer, Control Center and the Dock",
        (true, false) => "Finder, SystemUIServer and Control Center",
        (false, true) => "the Dock",
        (false, false) => return,
    };
    ui::blank();
    ui::note(&format!(
        "heimr apply restarts {what}, so that these values take effect"
    ));
}

pub fn comes_along(sel: &[&Row]) -> impl Fn(&Entry) -> bool {
    let brought = packages::taps_of(sel.iter().map(|r| &r.entry.id));
    move |e| {
        e.repo.is_some()
            && e.mac.is_none()
            && e.id
                .package_of(packages::PackageKind::Tap)
                .is_some_and(|t| brought.contains(&t.to_lowercase()))
    }
}

fn left_out<'a>(rows: &'a [Row], sel: &[&Row]) -> Vec<&'a Row> {
    let comes_along = comes_along(sel);
    rows.iter()
        .filter(|r| matches!(r.status, Status::New | Status::Conflict | Status::Capture))
        .filter(|r| !comes_along(&r.entry))
        .filter(|r| !sel.iter().any(|s| s.entry.key() == r.entry.key()))
        .collect()
}

fn undecided(rows: &[Row], sel: &[&Row]) -> usize {
    left_out(rows, sel)
        .iter()
        .filter(|r| matches!(r.status, Status::New | Status::Conflict))
        .count()
}

fn waiting_line(start: &str, waiting: usize) -> String {
    format!(
        "{start}; {} new or in conflict and {} for a decision.",
        if waiting == 1 {
            "1 entry is".to_string()
        } else {
            format!("{waiting} entries are")
        },
        if waiting == 1 { "waits" } else { "wait" }
    )
}

const LEFT_OUT_SHOWN: usize = 12;

pub fn left_out_facts(rows: &[&Row], full: bool) -> (Vec<(String, String)>, bool) {
    let mut cut = false;
    let mut facts = Vec::new();
    for (status, key) in [
        (Status::New, "new in the repo"),
        (Status::Conflict, "in conflict"),
        (Status::Capture, "changed on this Mac"),
    ] {
        let mine: Vec<&&Row> = rows.iter().filter(|r| r.status == status).collect();
        if mine.is_empty() {
            continue;
        }
        let mut left = if full { mine.len() } else { LEFT_OUT_SHOWN };
        let mut parts: Vec<String> = Vec::new();
        for area in AreaKind::ALL {
            let labels: Vec<&str> = mine
                .iter()
                .filter(|r| r.entry.area() == area)
                .map(|r| r.entry.label.as_str())
                .collect();
            if labels.is_empty() || left == 0 {
                continue;
            }
            let take = labels.len().min(left);
            left -= take;
            parts.push(format!("{area}: {}", labels[..take].join(", ")));
        }
        let listed = mine
            .len()
            .min(if full { mine.len() } else { LEFT_OUT_SHOWN });
        let mut value = parts.join("; ");
        if listed < mine.len() {
            cut = true;
            value.push_str(&format!("; and {} more", mine.len() - listed));
        }
        facts.push((key.to_string(), value));
    }
    (facts, cut)
}

fn left_out_kind(r: &Row) -> &'static str {
    match r.status {
        Status::New => "new in the repo",
        Status::Conflict => "in conflict, the repo's side wins",
        _ => "changed on this Mac, the repo's side replaces it",
    }
}

fn left_out_line(count: usize, planned: usize, offered: bool) -> String {
    let (entries, differ, they) = if count == 1 {
        ("entry", "differs and is", "it")
    } else {
        ("entries", "differ and are", "they")
    };
    let more = if planned > 0 { "more " } else { "" };
    let offer = if offered {
        format!("; {they} can be selected with p")
    } else {
        String::new()
    };
    format!("{count} {more}{entries} {differ} left out{offer}")
}

fn pending_hint(rows: &[Row], sel: &[&Row], scope: &str, offered: bool) {
    let pending = left_out(rows, sel);
    if pending.is_empty() {
        return;
    }
    let undecided = undecided(rows, sel) > 0;
    let alone = ui::ui().quiet && undecided && !sel.is_empty();
    ui::blank();
    let _forced = alone.then(ui::force);
    let mark = if alone { Mark::Warn } else { Mark::Bullet };
    ui::mark(mark, &left_out_line(pending.len(), sel.len(), offered));
    let (facts, cut) = left_out_facts(&pending, ui::ui().wide || !ui::out().tty);
    ui::facts_under(&facts);
    if offered {
        if cut {
            ui::hint("heimr status", "lists all of them");
        }
        return;
    }
    let all = format!("heimr apply{scope} --all");
    if pending.len() == 1 {
        ui::hint(&all, "takes the repo's side for that entry too");
        return;
    }
    let mut hints = vec![
        (
            "heimr apply <area> <entry>".to_string(),
            "decides one of them for the repo".to_string(),
        ),
        (all, "takes the repo's side for all of them".to_string()),
    ];
    if cut {
        hints.push(("heimr status".to_string(), "lists all of them".to_string()));
    }
    ui::hints(&hints);
}

pub fn apply(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    options: ApplyOptions,
) -> Result<i32> {
    let found = problems(ctx)?;
    if !found.is_empty() {
        for p in &found {
            ui::mark(Mark::Fail, p);
        }
        bail!(
            "the repository has {}; nothing was applied. `heimr check` lists them again",
            n(found.len(), "problem", "problems")
        );
    }
    if area.is_none_or(|a| a == AreaKind::Packages.name()) {
        warn_about_asides(ctx);
    }
    let rows = collect(ctx, state, area, filter)?;
    let unread = unread_areas();
    remember_here(ctx, &rows, state);
    let run = ApplyRun {
        ctx,
        area,
        filter,
        options,
        areas: areas::all(),
        commit: options.commit_asked_for(ctx),
    };
    let earlier = run.earlier(&rows);
    earlier.say();
    let along = run.listed_dependencies();
    let sel = match run.choose(state, &rows)? {
        ControlFlow::Continue(sel) => sel,
        ControlFlow::Break(code) => {
            if matches!(code, 0 | ONLY_UNREADABLE) {
                packages::mark_wanted(ctx, &along);
            }
            run.say_run(None);
            return Ok(left_unread(earlier.code(&HashSet::new(), code)));
        }
    };
    let _recording = journal::begin_at(ctx, options.origin(), run.commit.clone());
    let (applied, mut failed) = run.apply_rows(state, &sel)?;
    if installs(&sel) {
        packages::mark_wanted(ctx, &run.listed_dependencies());
    } else {
        packages::mark_wanted(ctx, &along);
    }
    let differ = run.still_differing(state, &sel, &applied)?;
    let beside = match installs(&sel) {
        true => run.dock_newcomers(state, &rows, &mut failed)?,
        false => 0,
    };
    run.say_run(journal::being_recorded());
    run.say_left(&rows, &sel);
    let code = report_applied((sel.len(), applied.len()), &failed, (differ, beside))?;
    let rows = match installs(&sel) {
        true => run.services_after_installs(state, rows)?,
        false => rows,
    };
    unreadable_left_out(&rows);
    let code = earlier.code(&applied, code);
    Ok(unread_before(&unread, run.unreadable_code(&rows, code)))
}

fn unread_before(unread: &[AreaKind], code: i32) -> i32 {
    if unread.is_empty() {
        return code;
    }
    ui::done(
        Mark::Warn,
        &format!(
            "{} could not be read before this run and {} left out.",
            areas::names(unread),
            if unread.len() == 1 { "was" } else { "were" }
        ),
    );
    1
}

impl ApplyOptions {
    fn commit_asked_for(self, ctx: &Ctx) -> Option<String> {
        self.asked_by_another_mac()
            .then(|| remote::head(ctx))
            .flatten()
    }

    fn asked_by_another_mac(self) -> bool {
        self.for_fleet || self.name_run
    }

    fn origin(self) -> Origin {
        if self.for_fleet {
            Origin::Remote(None)
        } else {
            Origin::Terminal
        }
    }
}

fn service_left_alone(r: &Row) -> bool {
    r.entry.area() == AreaKind::Services && r.entry.unreadable == Some(Unreadable::LeftAlone)
}

fn unreadable_left_out(rows: &[Row]) {
    if let Some(left) = not_readable(rows) {
        note_unreadable(rows);
        let rest = match count(rows, Status::Unreadable) {
            _ if rows.iter().any(for_a_reason) => "",
            1 => " and was left out",
            _ => " and were left out",
        };
        ui::done(Mark::Warn, &format!("{left}{rest}."));
    }
}

struct ApplyRun<'a> {
    ctx: &'a Ctx<'a>,
    area: Option<&'a str>,
    filter: Option<&'a str>,
    options: ApplyOptions,
    areas: Vec<Box<dyn Area>>,
    commit: Option<String>,
}

type Choice<'r> = ControlFlow<i32, Vec<&'r Row>>;

impl ApplyRun<'_> {
    fn say_run(&self, run: Option<u64>) {
        if self.options.name_run {
            ui::line(&journal::named(run));
        }
    }

    fn say_left(&self, rows: &[Row], sel: &[&Row]) {
        let count = undecided(rows, sel) + count(rows, Status::Unreadable);
        if self.options.name_run && count > 0 {
            ui::line(&journal::left_there(count));
        }
    }

    fn earlier(&self, rows: &[Row]) -> Earlier {
        let Some(commit) = self.commit.as_ref().filter(|_| self.options.name_run) else {
            return Earlier::default();
        };
        let areas: Vec<String> = self.area.into_iter().map(String::from).collect();
        earlier_runs(self.ctx, (commit, &areas), rows)
    }

    fn say_taken_back(&self, state: &State, rows: &[Row]) {
        let commit = self.commit.as_ref().filter(|_| self.options.name_run);
        if commit.is_some_and(|commit| journal::commit_taken_back(self.ctx, commit)) {
            for r in super::taken_back(state, rows) {
                ui::line(&journal::left_as_it_was(&r.entry.label));
            }
        }
    }

    fn unreadable_code(&self, rows: &[Row], code: i32) -> i32 {
        if self.options.for_fleet && code == 0 && rows.iter().any(unreadable) {
            return ONLY_UNREADABLE;
        }
        unreadable_code(rows, code)
    }

    fn listed_dependencies(&self) -> Vec<String> {
        let packages = self.area.is_none_or(|a| a == AreaKind::Packages.name());
        if !packages || self.filter.is_some() {
            return Vec::new();
        }
        packages::listed_dependencies(self.ctx, &self.ctx.desired.formulae)
    }

    fn scope(&self) -> String {
        let mut words = scope_words(self.area, self.filter);
        if self.ctx.replace {
            words.push_str(" --replace");
        }
        if self.ctx.no_quit {
            words.push_str(" --no-quit");
        }
        if self.ctx.new_shell == areas::system::NewShell::Add {
            words.push_str(" --add-shell");
        }
        words
    }

    fn described(&self, r: &Row) -> String {
        area_by_kind(&self.areas, r.entry.area())
            .describe(self.ctx, &Veil::over(self.ctx).row(r).entry)
    }

    fn described_left_out(&self, r: &Row) -> String {
        format!("{}, {}", self.described(r), left_out_kind(r))
    }

    fn choose<'r>(&self, state: &mut State, rows: &'r [Row]) -> Result<Choice<'r>> {
        let ApplyOptions { all, yes, .. } = self.options;
        let short = self.filter.map(|f| super::home_short(self.ctx, f));
        let mut sel = selection(rows, Side::Repo, all, short.as_deref());
        let links = links_asked_for(self.ctx, rows, all, short.as_deref());
        match crate::secrets::person(self.ctx) {
            true => sel.extend(links),
            false => links_that_stay(&links),
        }
        let asking = !yes && self.ctx.interactive && ui::out().tty;
        let extra: Vec<&Row> = if asking && !all {
            left_out(rows, &sel)
        } else {
            Vec::new()
        };
        if sel.is_empty() {
            return self.pick_left_out(state, rows, extra);
        }
        print_plan(self.ctx, &self.areas, &sel);
        restart_note(&sel);
        reload_note(self.ctx, &sel);
        question_note(self.ctx, &sel);
        dock_note(rows, &sel);
        if yes && !all {
            pending_hint(rows, &sel, &self.scope(), false);
        }
        if yes {
            return Ok(ControlFlow::Continue(sel));
        }
        if changes_in(&sel) == 0 {
            return self.nothing_in(state, rows, &sel, extra);
        }
        self.confirm(state, rows, sel, extra)
    }

    fn nothing_in<'r>(
        &self,
        state: &mut State,
        rows: &'r [Row],
        sel: &[&Row],
        extra: Vec<&'r Row>,
    ) -> Result<Choice<'r>> {
        if !extra.is_empty() {
            return self.pick_left_out(state, rows, extra);
        }
        state.save(self.ctx.sys)?;
        if !self.options.all {
            pending_hint(rows, sel, &self.scope(), false);
        }
        ui::blank();
        plan_summary(sel, 0);
        let waiting = undecided(rows, sel);
        Ok(ControlFlow::Break(plan_code(rows, sel, waiting)))
    }

    fn pick_left_out<'r>(
        &self,
        state: &mut State,
        rows: &'r [Row],
        extra: Vec<&'r Row>,
    ) -> Result<Choice<'r>> {
        let ctx = self.ctx;
        state.save(ctx.sys)?;
        if !self.options.all {
            pending_hint(rows, &[], &self.scope(), !extra.is_empty());
        }
        note_unreadable(rows);
        let waiting = undecided(rows, &[]);
        if extra.is_empty() {
            self.say_taken_back(state, rows);
            if waiting > 0 {
                ui::done(Mark::Warn, &waiting_line("Nothing applied", waiting));
                return Ok(ControlFlow::Break(2));
            }
            nothing(ctx, rows, self.area, self.filter, &nothing_to_apply(rows));
            return Ok(ControlFlow::Break(self.unreadable_code(rows, 0)));
        }
        ui::blank();
        let answer = ui::ask(
            &format!(
                "Nothing else to apply; select from {}? p pick, n no",
                if extra.len() == 1 { "it" } else { "them" }
            ),
            "no",
        )?
        .unwrap_or_default()
        .to_lowercase();
        if !matches!(answer.as_str(), "p" | "pick") {
            if waiting > 0 {
                ui::done(Mark::Warn, &waiting_line("Nothing applied", waiting));
                return Ok(ControlFlow::Break(2));
            }
            nothing(ctx, rows, self.area, self.filter, &nothing_to_apply(rows));
            return Ok(ControlFlow::Break(self.unreadable_code(rows, 0)));
        }
        match self.pick_among(&[], &extra)? {
            Some(keep) => Ok(ControlFlow::Continue(keep)),
            None => {
                ui::done(Mark::Skip, "Nothing done.");
                Ok(ControlFlow::Break(2))
            }
        }
    }

    fn confirm<'r>(
        &self,
        state: &mut State,
        rows: &'r [Row],
        sel: Vec<&'r Row>,
        extra: Vec<&'r Row>,
    ) -> Result<Choice<'r>> {
        let ctx = self.ctx;
        let all = self.options.all;
        if !(ctx.interactive && ui::out().tty) {
            if !all {
                pending_hint(rows, &sel, &self.scope(), false);
            }
            state.save(ctx.sys)?;
            ui::failure(&self.needs_yes(changes_in(&sel)));
            return Ok(ControlFlow::Break(2));
        }
        if !all {
            pending_hint(rows, &sel, &self.scope(), !extra.is_empty());
        }
        ui::blank();
        let question = format!("Apply {}?", n(changes_in(&sel), "change", "changes"));
        let can_pick = sel.len() > 1 || !extra.is_empty();
        let answer = if can_pick {
            ui::ask(&format!("{question} y yes, p pick, n no"), "no")?
        } else {
            ui::ask(&format!("{question} y yes, n no"), "no")?
        }
        .unwrap_or_default()
        .to_lowercase();
        let picked = match answer.as_str() {
            a if ui::is_yes(a) => return Ok(ControlFlow::Continue(sel)),
            "p" | "pick" if can_pick => self.pick_among(&sel, &extra)?,
            _ => None,
        };
        match picked {
            Some(keep) => Ok(ControlFlow::Continue(keep)),
            None => {
                state.save(ctx.sys)?;
                ui::done(Mark::Skip, "Nothing done.");
                Ok(ControlFlow::Break(2))
            }
        }
    }

    fn pick_among<'r>(&self, sel: &[&'r Row], extra: &[&'r Row]) -> Result<Option<Vec<&'r Row>>> {
        notable(self.ctx, extra);
        let list: Vec<&Row> = sel.iter().chain(extra.iter()).copied().collect();
        let start: Vec<bool> = (0..list.len()).map(|i| i < sel.len()).collect();
        let described: Vec<String> = list
            .iter()
            .enumerate()
            .map(|(i, r)| {
                if i >= sel.len() {
                    self.described_left_out(r)
                } else {
                    self.described(r)
                }
            })
            .collect();
        let picked = pick_rows("Apply which?", list.clone(), &start, &|i, _| {
            described[i].clone()
        })?;
        Ok(match picked {
            Some(keep) if !keep.is_empty() => Some(keep.into_iter().map(|i| list[i]).collect()),
            _ => None,
        })
    }

    fn needs_yes(&self, changes: usize) -> ui::Failure {
        let all = if self.options.all { " --all" } else { "" };
        ui::Failure {
            what: "Nothing applied".into(),
            why: vec![format!(
                "heimr asks before writing and {}; --yes applies {}",
                ui::no_question(),
                if changes == 1 {
                    "this change".to_string()
                } else {
                    format!("these {changes} changes")
                }
            )],
            commands: vec![format!("heimr apply{}{all} --yes", self.scope())],
        }
    }

    fn apply_rows(
        &self,
        state: &mut State,
        sel: &[&Row],
    ) -> Result<(HashSet<String>, Vec<String>)> {
        let ctx = self.ctx;
        let Applied {
            keys: mut applied,
            mut failed,
            refused,
            ..
        } = apply_selected(ctx, state, sel, true)?;
        let moved = replace_apps(ctx, &refused, self.options.yes)?;
        if moved.is_empty() {
            return Ok((applied, failed));
        }
        let keys: HashSet<String> = refused
            .into_iter()
            .filter(|r| moved.iter().any(|m| m.key == r.key))
            .flat_map(|r| r.other_keys.into_iter().chain([r.key]))
            .collect();
        let pairs: Vec<(PathBuf, PathBuf)> =
            moved.iter().flat_map(|m| m.moves.iter().cloned()).collect();
        let guard = ui::protect_asides(&pairs);
        let second = self.apply_again(state, &keys);
        drop(guard);
        match second {
            Ok(second) => {
                applied.extend(second.keys);
                failed.extend(second.failed);
                settle_asides(ctx, moved, &applied);
                Ok((applied, failed))
            }
            Err(e) => {
                settle_asides(ctx, moved, &HashSet::new());
                Err(e)
            }
        }
    }

    fn apply_again(&self, state: &mut State, keys: &HashSet<String>) -> Result<Applied> {
        let fresh = collect(self.ctx, state, self.area, self.filter)?;
        let again: Vec<&Row> = fresh
            .iter()
            .filter(|r| keys.contains(&r.entry.key()))
            .collect();
        apply_selected(self.ctx, state, &again, true)
    }

    fn dock_newcomers(
        &self,
        state: &mut State,
        before: &[Row],
        failed: &mut Vec<String>,
    ) -> Result<usize> {
        let settled: HashSet<String> = before
            .iter()
            .filter(|r| r.entry.area() == AreaKind::Dock && r.status == Status::InSync)
            .map(|r| r.entry.key())
            .collect();
        if settled.is_empty() {
            return Ok(0);
        }
        let fresh = collect(self.ctx, state, Some(AreaKind::Dock.name()), self.filter)?;
        let sel: Vec<&Row> = fresh
            .iter()
            .filter(|r| r.status == Status::Apply && settled.contains(&r.entry.key()))
            .collect();
        if sel.is_empty() {
            return Ok(0);
        }
        let done = apply_selected(self.ctx, state, &sel, true)?;
        failed.extend(done.failed);
        self.still_differing(state, &sel, &done.keys)
    }

    fn services_after_installs(&self, state: &State, rows: Vec<Row>) -> Result<Vec<Row>> {
        if !rows.iter().any(service_left_alone) {
            return Ok(rows);
        }
        let mut fresh = collect(
            self.ctx,
            state,
            Some(AreaKind::Services.name()),
            self.filter,
        )?;
        let mut out = Vec::new();
        for row in rows {
            let now = fresh.iter().position(|f| f.entry.id == row.entry.id);
            let Some(now) = now.filter(|_| service_left_alone(&row)) else {
                out.push(row);
                continue;
            };
            let now = fresh.swap_remove(now);
            if let (EntryId::Service(_, name), Status::New | Status::Apply | Status::Conflict) =
                (&now.entry.id, now.status)
            {
                ui::note(&format!(
                    "{} could not be compared before the packages were installed; `heimr apply services {}` starts it now",
                    now.entry.label,
                    crate::output::shell_quote(name)
                ));
            }
            out.push(now);
        }
        Ok(out)
    }

    fn still_differing(
        &self,
        state: &State,
        sel: &[&Row],
        applied: &HashSet<String>,
    ) -> Result<usize> {
        let rows = differing(self.ctx, state, (sel, applied), self.filter)?;
        let veil = Veil::over(self.ctx);
        for r in &rows {
            ui::mark(
                Mark::Fail,
                &format!(
                    "still differs: {} {} ({})",
                    r.entry.area(),
                    r.entry.label,
                    detail(&veil, r)
                ),
            );
            if self.options.name_run {
                ui::line(&journal::still_differs(&r.entry.label));
            }
        }
        Ok(rows.len())
    }
}

pub fn differing(
    ctx: &Ctx,
    state: &State,
    (sel, applied): (&[&Row], &HashSet<String>),
    filter: Option<&str>,
) -> Result<Vec<Row>> {
    let touched: BTreeSet<AreaKind> = sel
        .iter()
        .filter(|r| applied.contains(&r.entry.key()))
        .map(|r| r.entry.area())
        .collect();
    let mut out = Vec::new();
    for a in touched {
        let mut rows = collect(ctx, state, Some(a.name()), filter)?;
        rows.retain(|r| applied.contains(&r.entry.key()) && r.status != Status::InSync);
        drop_versioned(ctx, &mut rows);
        out.extend(rows);
    }
    Ok(out)
}

pub struct Written {
    pub held: Vec<String>,
    pub differ: Vec<String>,
}

impl Written {
    pub fn count(&self) -> usize {
        self.held.len() + self.differ.len()
    }
}

pub fn written(
    ctx: &Ctx,
    state: &State,
    sel: &[&Row],
    applied: &HashSet<String>,
) -> Result<Written> {
    let open = differing(ctx, state, (sel, applied), None)?;
    let open: HashSet<String> = open.iter().map(|r| r.entry.key()).collect();
    let written = sel.iter().filter(|r| applied.contains(&r.entry.key()));
    let (differ, held): (Vec<&Row>, Vec<&Row>) =
        written.partition(|r| open.contains(&r.entry.key()));
    let labels = |rows: Vec<&Row>| rows.iter().map(|r| r.entry.label.clone()).collect();
    Ok(Written {
        held: labels(held),
        differ: labels(differ),
    })
}

pub fn still_differ(labels: &[String]) -> String {
    let (differ, them) = match labels.len() {
        1 => ("differs", "it"),
        _ => ("differ", "them"),
    };
    format!(
        "{} still {differ} after heimr wrote {them}: {}",
        n(labels.len(), "entry", "entries"),
        crate::agent::listing(labels)
    )
}

#[derive(Default)]
pub struct Earlier {
    pub held: BTreeMap<u64, usize>,
    differ: Vec<(String, String)>,
}

impl Earlier {
    pub fn differ_beside(&self, applied: &HashSet<String>) -> Vec<String> {
        let open = self.differ.iter().filter(|(key, _)| !applied.contains(key));
        open.map(|(_, label)| label.clone()).collect()
    }

    fn say(&self) {
        for (run, count) in &self.held {
            ui::line(&journal::applied_before(*run, *count));
        }
    }

    fn code(&self, applied: &HashSet<String>, code: i32) -> i32 {
        let open = self.differ.iter().filter(|(key, _)| !applied.contains(key));
        open.fold(code, |_, (key, label)| {
            let area = key.split('/').next().unwrap_or_default();
            ui::mark(Mark::Fail, &format!("still differs: {area} {label}"));
            ui::line(&journal::still_differs(label));
            1
        })
    }
}

pub fn earlier_runs(ctx: &Ctx, (commit, areas): (&str, &[String]), rows: &[Row]) -> Earlier {
    let runs = journal::standing_at(ctx, commit, areas);
    let written: HashSet<&String> = runs.values().flatten().collect();
    let mine = rows.iter().filter(|r| written.contains(&r.entry.key()));
    let (held, mut open): (Vec<&Row>, Vec<&Row>) = mine.partition(|r| r.status == Status::InSync);
    let mut held: HashSet<String> = held.iter().map(|r| r.entry.key()).collect();
    let all: Vec<String> = open.iter().map(|r| r.entry.key()).collect();
    drop_versioned(ctx, &mut open);
    let still = |key: &String| open.iter().any(|r| r.entry.key() == *key);
    held.extend(all.into_iter().filter(|key| !still(key)));
    let waits = |r: &&&Row| matches!(r.status, Status::Apply | Status::New | Status::Conflict);
    let differ = open.iter().filter(waits);
    let differ = differ.map(|r| (r.entry.key(), r.entry.label.clone()));
    let counted = |keys: &Vec<String>| keys.iter().filter(|key| held.contains(*key)).count();
    Earlier {
        differ: differ.collect(),
        held: runs.iter().map(|(at, keys)| (*at, counted(keys))).collect(),
    }
}

fn drop_versioned<R: Borrow<Row>>(ctx: &Ctx, rows: &mut Vec<R>) {
    let versioned = |r: &R| {
        let r = r.borrow();
        r.entry.id.package().is_some_and(|(kind, name)| {
            crate::newer::KINDS.contains(&kind) && packages::listed_version(kind, name).is_some()
        })
    };
    if !rows.iter().any(versioned) {
        return;
    }
    let Ok(installed) = packages::read_installed(ctx.sys) else {
        return;
    };
    rows.retain(|r| {
        let id = r.borrow().entry.id.package();
        id.is_none_or(|(kind, name)| installed.listed_with_version(kind, name).is_none())
    });
}

fn report_applied(
    (chosen, written): (usize, usize),
    failed: &[String],
    (differ, beside): (usize, usize),
) -> Result<i32> {
    let skipped = chosen - written;
    let mut said = format!("Applied {} of {chosen}", written.saturating_sub(differ));
    if skipped > 0 {
        said.push_str(&format!(", {skipped} skipped or failed"));
    }
    if differ > 0 {
        let verb = if differ == 1 { "differs" } else { "differ" };
        said.push_str(&format!(", {differ} still {verb}"));
    }
    let short = skipped + differ + beside > 0;
    let mark = match short || !failed.is_empty() {
        true => Mark::Fail,
        false => Mark::Ok,
    };
    ui::done(mark, &format!("{said}."));
    if !failed.is_empty() {
        bail!(
            "{}{}",
            failed.join("\n"),
            if written == 0 {
                ""
            } else {
                "\nThe other areas were applied."
            }
        );
    }
    Ok(i32::from(short))
}

pub struct Applied {
    pub keys: HashSet<String>,
    pub notes: Vec<String>,
    pub failed: Vec<String>,
    pub missed: Option<String>,
    pub refused: Vec<areas::packages::Refusal>,
}

pub fn apply_selected(
    ctx: &Ctx,
    state: &mut State,
    sel: &[&Row],
    attended: bool,
) -> Result<Applied> {
    let areas = areas::all();
    let _recording = journal::begin(ctx, Origin::of(attended));
    let mut run = apply_areas(ctx, &areas, sel, attended);
    if !attended {
        quiet_followups(&mut run.followups, &mut run.notes);
    }
    let started = |f: &FollowUp| match f {
        FollowUp::ReloadAgent(label) => run.applied.contains(&agent_key(label)),
        _ => false,
    };
    run.followups.retain(|f| !started(f));
    let failed = run_followups(ctx, std::mem::take(&mut run.followups), attended);
    run.failed.extend(failed);
    journal::after(ctx, &run.applied);
    remember_applied(ctx, &areas, sel, &run.applied, state)?;
    let incomplete = sel.iter().any(|r| !run.applied.contains(&r.entry.key()));
    let _forced = incomplete.then(ui::force);
    for n in &run.notes {
        ui::note(n);
    }
    Ok(Applied {
        keys: run.applied,
        notes: run.notes,
        failed: run.failed,
        missed: run.missed,
        refused: run.refused,
    })
}

fn agent_key(label: &str) -> String {
    EntryId::Service(areas::services::ServiceKind::Agent, label.to_string()).key()
}

#[derive(Default)]
struct AreaRun {
    applied: HashSet<String>,
    followups: Vec<FollowUp>,
    notes: Vec<String>,
    failed: Vec<String>,
    missed: Option<String>,
    refused: Vec<areas::packages::Refusal>,
}

fn apply_areas(ctx: &Ctx, areas: &[Box<dyn Area>], sel: &[&Row], attended: bool) -> AreaRun {
    let mut run = AreaRun::default();
    let mut dock = Vec::new();
    for a in areas {
        let mine: Vec<&Entry> = sel
            .iter()
            .filter(|r| r.entry.area() == a.kind())
            .map(|r| &r.entry)
            .collect();
        if mine.is_empty() {
            continue;
        }
        if attended {
            ui::progress(&format!(
                "{}: {}",
                a.kind(),
                n(mine.len(), "change", "changes")
            ));
        }
        if a.kind() == AreaKind::Packages {
            dock = dock_now(ctx, sel);
        }
        let now = reread(ctx, a.as_ref());
        let installed = run.applied.iter().any(|k| k.starts_with("packages/"));
        let seen = if a.kind() == AreaKind::Dock && installed {
            &dock
        } else {
            &now
        };
        let (mine, changed): (Vec<&Entry>, Vec<&Entry>) =
            mine.into_iter().partition(|e| as_planned(e, seen));
        let changed: Vec<String> = changed.iter().map(|e| changed_since(e)).collect();
        run.missed = run.missed.or(changed.first().cloned());
        run.notes.extend(changed);
        if mine.is_empty() {
            continue;
        }
        let fresh = after_installs(a.as_ref(), &mine, &now, &run.applied);
        let mine: Vec<&Entry> = fresh.unwrap_or(mine);
        let earlier = journal::before(ctx, &mine, &now);
        let done = match a.apply(ctx, &mine) {
            Ok(d) => d,
            Err(e) => {
                run.notes.extend(earlier);
                run.failed.push(format!("{}: {e:#}", a.kind()));
                continue;
            }
        };
        run.notes.extend(about_written(earlier, &mine, &done));
        run.missed = run.missed.or_else(|| why_missed(&mine, &done));
        run.applied.extend(done.keys);
        run.followups.extend(done.followups);
        run.notes.extend(done.notes);
        run.refused.extend(done.refused);
    }
    run
}

fn about_written(mut notes: Vec<String>, mine: &[&Entry], done: &areas::Done) -> Vec<String> {
    let missed = mine.iter().filter(|e| !done.keys.contains(&e.key()));
    let missed: Vec<String> = missed.map(|e| format!("{}: ", e.label)).collect();
    notes.retain(|note| !missed.iter().any(|label| note.starts_with(label)));
    notes
}

fn changed_since(e: &Entry) -> String {
    format!(
        "{}: changed on this Mac since heimr read it, nothing written",
        e.label
    )
}

fn why_missed(mine: &[&Entry], done: &areas::Done) -> Option<String> {
    let missed: Vec<String> = mine
        .iter()
        .filter(|e| !done.keys.contains(&e.key()))
        .map(|e| format!("{}: ", e.label))
        .collect();
    if missed.is_empty() {
        return None;
    }
    done.notes
        .iter()
        .find(|note| missed.iter().any(|label| note.starts_with(label)))
        .or(done.notes.last())
        .cloned()
}

fn dock_now(ctx: &Ctx, sel: &[&Row]) -> Vec<Entry> {
    if !sel.iter().any(|r| r.entry.area() == AreaKind::Dock) {
        return Vec::new();
    }
    areas::all()
        .iter()
        .find(|a| a.kind() == AreaKind::Dock)
        .map(|a| reread(ctx, a.as_ref()))
        .unwrap_or_default()
}

fn reread(ctx: &Ctx, area: &dyn Area) -> Vec<Entry> {
    if area.kind() == AreaKind::Packages {
        return Vec::new();
    }
    area.entries(ctx).unwrap_or_default()
}

fn as_planned(planned: &Entry, now: &[Entry]) -> bool {
    if planned.area() == AreaKind::Services {
        return true;
    }
    let Some(now) = now.iter().find(|e| e.id == planned.id) else {
        return true;
    };
    if now.unreadable.is_some() {
        return now.area() != AreaKind::Files;
    }
    let mac = now.mac_canon();
    mac == planned.mac_canon() || mac == planned.repo_canon()
}

fn after_installs<'e>(
    area: &dyn Area,
    mine: &[&'e Entry],
    now: &'e [Entry],
    applied: &HashSet<String>,
) -> Option<Vec<&'e Entry>> {
    if applied.is_empty() {
        return None;
    }
    if area.kind() == AreaKind::DefaultApps {
        let readable = |id: &EntryId| now.iter().find(|e| e.id == *id && e.unreadable.is_none());
        let found = mine.iter().map(|m| readable(&m.id).unwrap_or(m));
        return Some(found.collect());
    }
    if area.kind() != AreaKind::Dock {
        return None;
    }
    let fresh: Vec<&Entry> = now
        .iter()
        .filter(|e| e.unreadable.is_none() && mine.iter().any(|m| m.key() == e.key()))
        .collect();
    (fresh.len() == mine.len()).then_some(fresh)
}

pub(super) fn quiet_followups(followups: &mut Vec<FollowUp>, notes: &mut Vec<String>) {
    if followups.contains(&FollowUp::ActivateSettings) {
        notes.push(
            "Finder and the menu bar show the change after their next restart, at the latest after the next login"
                .into(),
        );
    } else if followups.contains(&FollowUp::KillSystemUIServer) {
        notes.push(
            "the menu bar shows the change after its next restart, at the latest after the next login".into(),
        );
    }
    followups.retain(|f| match f {
        FollowUp::RestartApp(p) | FollowUp::LaunchApp { process: p, .. } => {
            let note = format!(
                "{p} keeps its old values until it is restarted; unattended runs restart no apps"
            );
            if !notes.contains(&note) {
                notes.push(note);
            }
            false
        }
        FollowUp::KillSystemUIServer | FollowUp::WriteAgain { .. } => false,
        _ => true,
    });
}

fn remember_applied(
    ctx: &Ctx,
    areas: &[Box<dyn Area>],
    sel: &[&Row],
    applied: &HashSet<String>,
    state: &mut State,
) -> Result<()> {
    let mut now: HashMap<String, (String, String)> = HashMap::new();
    for a in areas {
        let touched = sel
            .iter()
            .any(|r| r.entry.area() == a.kind() && applied.contains(&r.entry.key()));
        if !touched {
            continue;
        }
        if let Ok(fresh) = a.entries(ctx) {
            now.extend(
                fresh
                    .iter()
                    .filter(|e| applied.contains(&e.key()) && e.unreadable.is_none())
                    .map(|e| (e.key(), (e.mac_canon(), e.repo_canon()))),
            );
        }
    }
    for r in sel {
        let key = r.entry.key();
        let Some((mac, repo)) = now.remove(&key) else {
            continue;
        };
        if mac == r.entry.repo_canon() || mac == repo {
            state.set(&key, mac);
        }
    }
    state.save(ctx.sys)
}

pub fn safe_process(name: &str) -> bool {
    const NEVER: [&str; 8] = [
        "loginwindow",
        "WindowServer",
        "launchd",
        "kernel_task",
        "sshd",
        "securityd",
        "heimr",
        "Terminal",
    ];
    !name.is_empty()
        && !name.contains('/')
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
        && !NEVER.contains(&name)
}

fn terminal_app(process: &str) -> bool {
    const TERMINALS: [&str; 12] = [
        "terminal",
        "iterm",
        "iterm2",
        "ghostty",
        "wezterm",
        "wezterm-gui",
        "alacritty",
        "kitty",
        "warp",
        "hyper",
        "tabby",
        "rio",
    ];
    TERMINALS.contains(&process.to_lowercase().as_str())
}

pub fn process_pattern(process: &str) -> String {
    let mut out = String::new();
    for c in process.chars() {
        if r"\.[(*+?{^$|)".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Default)]
struct Running {
    names: Vec<String>,
    pids: Vec<String>,
}

fn running(ctx: &Ctx, process: &str, uid: Option<&str>) -> Option<Running> {
    let mut names = vec![process.to_string(), composed(process), decomposed(process)];
    names.sort();
    names.dedup();
    let mut found = Running::default();
    for name in names {
        let pattern = process_pattern(&name);
        let mut args = uid.map_or(Vec::new(), |uid| vec!["-U", uid]);
        args.extend(["-x", &pattern]);
        let out = ctx.sys.run("pgrep", &args).ok()?;
        match out.code {
            0 => {
                let pids = out.stdout_str();
                found.pids.extend(pids.split_whitespace().map(String::from));
                found.names.push(name);
            }
            1 => {}
            _ => return None,
        }
    }
    Some(found)
}

struct Processes {
    above_here: Vec<String>,
    all: Vec<String>,
}

fn processes(ctx: &Ctx) -> Option<Processes> {
    let out = ctx
        .sys
        .run_env("ps", &["-A", "-o", "pid=,ppid=,comm="], &UTF8)
        .ok()
        .filter(|o| o.ok())?;
    let mut parents: HashMap<u32, (u32, String)> = HashMap::new();
    for line in composed(&out.stdout_str()).lines() {
        let Some((pid, rest)) = line.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let Some((ppid, comm)) = rest.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        if let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) {
            parents.insert(pid, (ppid, comm.trim().to_string()));
        }
    }
    let all = parents.values().map(|(_, comm)| comm.clone()).collect();
    let mut chain = Vec::new();
    let mut at = std::process::id();
    while let Some((parent, comm)) = parents.remove(&at) {
        chain.push(comm);
        at = parent;
    }
    Some(Processes {
        above_here: chain,
        all,
    })
}

fn is_ancestor(ancestors: &[String], process: &str) -> bool {
    let wanted = composed(process).to_lowercase();
    ancestors.iter().any(|path| {
        let path = Path::new(path);
        path.file_name()
            .is_some_and(|f| f.to_string_lossy().to_lowercase() == wanted)
            || path.components().any(|c| {
                c.as_os_str()
                    .to_string_lossy()
                    .strip_suffix(".app")
                    .is_some_and(|bundle| bundle.to_lowercase() == wanted)
            })
    })
}

#[must_use]
pub fn run_followups(ctx: &Ctx, followups: Vec<FollowUp>, attended: bool) -> Vec<String> {
    let mut seen: HashSet<FollowUp> = HashSet::new();
    let list: Vec<FollowUp> = followups
        .into_iter()
        .filter(|f| seen.insert(f.clone()))
        .collect();
    system_followups(ctx, &list, attended);
    let mut failed = Vec::new();
    let mut listed: Option<Option<Processes>> = None;
    for f in &list {
        match f {
            FollowUp::RestartApp(p) | FollowUp::LaunchApp { process: p, .. }
                if !safe_process(p) =>
            {
                ui::warn(&format!("{p} is not a process heimr restarts or launches"));
            }
            FollowUp::RestartApp(p) => restart_app(ctx, p, &mut listed, &values_of(&list, p)),
            FollowUp::LaunchApp { process, domain } => launch_app(ctx, process, domain),
            FollowUp::ReloadAgent(label) => {
                failed.extend(areas::services::reload(ctx, label).err())
            }
            FollowUp::Note(n) => ui::note(n),
            _ => {}
        }
    }
    failed
}

fn values_of<'a>(list: &'a [FollowUp], app: &str) -> Vec<&'a Write> {
    list.iter()
        .filter_map(|f| match f {
            FollowUp::WriteAgain { process, write } if process == app => Some(write),
            _ => None,
        })
        .collect()
}

fn system_followups(ctx: &Ctx, list: &[FollowUp], attended: bool) {
    let has = |f: &FollowUp| list.contains(f);
    if has(&FollowUp::ActivateSettings) {
        activate_settings(ctx, attended);
    } else if has(&FollowUp::KillSystemUIServer) {
        ui::progress("restarting SystemUIServer");
        let _ = ctx.sys.run("killall", &["SystemUIServer"]);
    }
    if has(&FollowUp::RefreshSettings) && !has(&FollowUp::ActivateSettings) {
        activate_settings(ctx, false);
    }
    if has(&FollowUp::KillDock) {
        ui::progress("restarting the Dock");
        let _ = ctx.sys.run("killall", &["Dock"]);
    }
}

fn activate_settings(ctx: &Ctx, reload: bool) {
    ui::progress(if reload {
        "activating settings: activateSettings -u, Finder, SystemUIServer and Control Center reload"
    } else {
        "activating settings: activateSettings -u"
    });
    let _ = ctx.sys.run(
        "/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings",
        &["-u"],
    );
    if reload {
        for p in ["Finder", "SystemUIServer", "ControlCenter"] {
            let _ = ctx.sys.run("killall", &[p]);
        }
    }
}

fn restart_app(ctx: &Ctx, p: &str, listed: &mut Option<Option<Processes>>, values: &[&Write]) {
    let uid = agent::uid(ctx).ok();
    let Some(found) = running(ctx, p, uid.as_deref()) else {
        ui::note(&format!(
            "heimr could not determine whether {p} is running; if it is, quit and reopen it to see the change"
        ));
        return;
    };
    if found.names.is_empty() {
        return;
    }
    let listed = listed.get_or_insert_with(|| processes(ctx)).as_ref();
    if listed.is_some_and(|l| is_ancestor(&l.above_here, p)) {
        ui::note(&format!(
            "{p} runs this heimr, so it is not restarted; quit and reopen it to see the change"
        ));
    } else if terminal_app(p) {
        ui::note(&format!(
            "{p} is a terminal app, so heimr does not restart it; quit and reopen it to see the change"
        ));
    } else if ctx.no_quit {
        ui::note(&format!(
            "{p} keeps running (--no-quit); quit and reopen it to see the change"
        ));
    } else {
        let bundles = listed.map(|l| bundles_of(&l.all, p)).unwrap_or_default();
        ui::progress(&format!("restarting {p}"));
        if quit_and_write(ctx, p, &found, uid.as_deref(), values) {
            reopen(ctx, p, &bundles);
        } else {
            ui::warn(&format!(
                "{p} has not quit after {} seconds, so heimr does not open it again; open it by hand once it has quit, and check with `heimr status` whether it saved its old values",
                QUIT_WAIT.as_secs()
            ));
        }
    }
}

fn quit_and_write(
    ctx: &Ctx,
    p: &str,
    found: &Running,
    uid: Option<&str>,
    values: &[&Write],
) -> bool {
    let mut settled = areas::apps::settled(ctx, p);
    settled.retain(|write| !values.contains(&write));
    for name in &found.names {
        let _ = ctx.sys.run("killall", &[name]);
    }
    let gone = has_quit(ctx, p, uid, &found.pids);
    for write in values.iter().copied().chain(&settled) {
        let _ = write.run(ctx);
    }
    gone
}

const QUIT_WAIT: Duration = Duration::from_secs(10);

fn has_quit(ctx: &Ctx, p: &str, uid: Option<&str>, pids: &[String]) -> bool {
    let start = Instant::now();
    loop {
        let left = running(ctx, p, uid).unwrap_or_default();
        if !left.pids.iter().any(|pid| pids.contains(pid)) {
            return true;
        }
        if start.elapsed() >= QUIT_WAIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn launch_app(ctx: &Ctx, process: &str, domain: &str) {
    let uid = agent::uid(ctx).ok();
    if running(ctx, process, uid.as_deref()).is_none_or(|found| !found.names.is_empty()) {
        return;
    }
    let plain = Path::new("/Applications").join(format!("{process}.app"));
    let by_name = ctx.sys.exists(&plain);
    let path = (!by_name)
        .then(|| app_of(ctx, process, domain))
        .flatten()
        .map(|p| p.to_string_lossy().into_owned());
    let args = match &path {
        Some(path) => vec![path.as_str()],
        None if by_name => vec!["-a", process],
        None => vec!["-b", domain],
    };
    ui::progress(&format!("launching {process}"));
    if !ctx.sys.run("open", &args).is_ok_and(|o| o.ok()) {
        ui::warn(&if by_name || path.is_some() {
            format!("{process} could not be started; open it by hand")
        } else {
            format!("heimr found no app named {process} or with the identifier {domain}, so it started nothing; open it by hand")
        });
    }
}

fn app_of(ctx: &Ctx, process: &str, domain: &str) -> Option<PathBuf> {
    let apps = by_hand::installed_apps(ctx);
    let wanted = by_hand::app_key(process);
    let named = |app: &&PathBuf| {
        app.file_name()
            .is_some_and(|n| by_hand::app_key(&n.to_string_lossy()) == wanted)
    };
    let with_id = |app: &&PathBuf| {
        by_hand::bundle_id(ctx, app).is_some_and(|id| id.eq_ignore_ascii_case(domain))
    };
    apps.iter()
        .find(named)
        .or_else(|| apps.iter().find(with_id))
        .cloned()
}

fn bundles_of(all: &[String], process: &str) -> Vec<String> {
    let inside = format!("/Contents/MacOS/{}", composed(process));
    let mut found: Vec<String> = all
        .iter()
        .filter_map(|comm| comm.strip_suffix(&inside))
        .filter(|bundle| bundle.ends_with(".app"))
        .map(String::from)
        .collect();
    found.sort();
    found.dedup();
    found
}

fn reopen(ctx: &Ctx, process: &str, bundles: &[String]) {
    let by_name = ["-a", process];
    let mut calls: Vec<Vec<&str>> = bundles.iter().map(|b| vec![b.as_str()]).collect();
    if calls.is_empty() {
        calls.push(by_name.to_vec());
    }
    let opened = |args: &Vec<&str>| ctx.sys.run("open", args).is_ok_and(|o| o.ok());
    if !calls.iter().all(opened) {
        ui::warn(&format!(
            "{process} was quit for the change and could not be opened again; open it by hand"
        ));
    }
}

fn ignored_app<'a>(installed: &'a packages::Installed, name: &str) -> Option<(u64, &'a String)> {
    let apps = installed.mas.as_ref()?;
    let by_id = name
        .parse::<u64>()
        .ok()
        .and_then(|id| apps.get(&id).map(|title| (id, title)));
    by_id.or_else(|| {
        apps.iter()
            .find(|(_, title)| title.eq_ignore_ascii_case(name))
            .map(|(id, title)| (*id, title))
    })
}

pub(super) fn ignored_lines(
    ctx: &Ctx,
    installed: &packages::Installed,
) -> (Vec<String>, Vec<String>) {
    let d = &ctx.desired;
    let mut lines = Vec::new();
    let mut kept = Vec::new();
    let mut uv: Option<Vec<(String, String)>> = None;
    for name in &d.ignore {
        let mut here = brew_ignored(installed, name);
        let app = ignored_app(installed, name);
        if let (Some((id, title)), false) = (app, d.appstore.is_empty()) {
            here.push(format!("mas {}, id: {id}", packages::rb(title)));
        }
        let extension = installed
            .vscode
            .iter()
            .flatten()
            .find(|x| x.eq_ignore_ascii_case(name));
        if let (Some(id), false) = (extension, d.vscode.is_empty()) {
            here.push(format!("vscode {}", packages::rb(&id.to_lowercase())));
        }
        for (kind, wanted, have) in [
            (packages::PackageKind::Npm, &d.npm, &installed.npm),
            (packages::PackageKind::Go, &d.go, &installed.go),
        ] {
            if !wanted.is_empty() && have.iter().flatten().any(|x| x == name) {
                here.push(format!("{kind} {}", packages::rb(name)));
            }
        }
        let uv_kind = packages::PackageKind::Uv;
        let bare = installed
            .uv
            .iter()
            .flatten()
            .find(|x| packages::ignore_matches(uv_kind, name, x));
        if let (Some(bare), false) = (bare, d.uv.is_empty()) {
            let spelled = uv.get_or_insert_with(|| packages::uv_spellings(ctx.sys));
            let dump = spelled
                .iter()
                .find(|(b, _)| b == bare)
                .map(|(_, dump)| dump.as_str())
                .unwrap_or(bare);
            here.push(format!("uv {}", packages::rb(dump)));
        }
        if !here.is_empty() {
            lines.extend(here);
            kept.push(name.clone());
        }
    }
    (lines, kept)
}

fn brew_ignored(installed: &packages::Installed, name: &str) -> Vec<String> {
    use packages::PackageKind as K;
    let mut here = Vec::new();
    for (kind, word, set) in [
        (K::Tap, "tap", &installed.taps),
        (K::Formula, "brew", &installed.formulae),
        (K::Cask, "cask", &installed.casks),
    ] {
        let mut found: Vec<&String> = set
            .iter()
            .filter(|x| packages::ignore_matches(kind, name, x))
            .collect();
        found.sort();
        here.extend(
            found
                .into_iter()
                .map(|x| format!("{word} {}", packages::rb(x))),
        );
    }
    here
}
