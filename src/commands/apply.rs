use super::*;
use std::ops::ControlFlow;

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
    ui::note("replacing moves the copy here aside and installs Homebrew's; if that works, the old copy goes to the Trash, otherwise heimr puts it back; settings in ~/Library are left alone");
    ui::blank();
    let question = format!(
        "Replace {} with Homebrew's?",
        n(refused.len(), "app", "apps")
    );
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
        let mut aside = app.with_file_name(format!("{name}.heimr-old"));
        let mut i = 2;
        while ctx.sys.exists(&aside) {
            aside = app.with_file_name(format!("{name}.heimr-old-{i}"));
            i += 1;
        }
        if let Err(e) = ctx.sys.rename(app, &aside) {
            ui::warn(&format!(
                "{} stays where it is: {e:#}",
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
                        "{}: Homebrew's copy is installed; the old copy stays at {}",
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
    for r in sel {
        let a = area_by_kind(areas, r.entry.area());
        let mut what = a.describe(ctx, &r.entry);
        let note = r.entry.note.as_ref();
        if let Some(n) = note.filter(|n| !n.starts_with("appdir ")) {
            what.push_str(&format!(" {}", o.dim(n)));
        }
        table.row(vec![
            r.entry.area().to_string(),
            ui::truncate(&r.entry.label, 52),
            what,
        ]);
    }
    ui::table(&table);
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
    remember_in_sync(&rows, state);
    state.save(ctx.sys)?;
    let short = filter.map(|f| super::home_short(ctx, f));
    let sel = selection(&rows, Side::Repo, all, short.as_deref());
    let waiting = undecided(&rows, &sel);
    if !json {
        config_warning(ctx);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&json_rows(&sel))?);
        let idle = sel.is_empty() && waiting == 0;
        return Ok(unread_code(if idle { 0 } else { 2 }));
    }
    if sel.is_empty() {
        if !all {
            pending_hint(&rows, &sel, &scope_words(area, filter), false);
        }
        if waiting > 0 {
            ui::done(Mark::Step, &waiting_line("Nothing to apply yet", waiting));
            return Ok(left_unread(2));
        }
        nothing(ctx, &rows, area, filter, "Nothing to apply.");
        return Ok(left_unread(0));
    }
    let areas = areas::all();
    print_plan(ctx, &areas, &sel);
    restart_note(&sel);
    dock_note(&rows, &sel);
    let root = sel.iter().filter(|r| r.entry.needs_root).count();
    ui::blank();
    if !all {
        pending_hint(&rows, &sel, &scope_words(area, filter), false);
    }
    ui::done(
        Mark::Step,
        &format!(
            "{} to apply{}.",
            n(sel.len(), "change", "changes"),
            if root > 0 {
                format!(", {root} need root")
            } else {
                String::new()
            }
        ),
    );
    Ok(left_unread(2))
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
        "{} {} into the Dock as soon as {} installed",
        waiting.join(", "),
        if waiting.len() == 1 { "goes" } else { "go" },
        if waiting.len() == 1 {
            "it is"
        } else {
            "they are"
        }
    ));
}

fn restart_note(sel: &[&Row]) {
    let reloads = |r: &&&Row| match &r.entry.id {
        EntryId::Default { domain, .. } => {
            areas::defaults::followup_for(domain) == Some(FollowUp::ActivateSettings)
        }
        EntryId::Appearance(_) => true,
        _ => false,
    };
    let dock = |r: &&&Row| matches!(&r.entry.id, EntryId::Default { domain, .. } if domain == "com.apple.dock");
    let what = match (
        sel.iter().any(|r| reloads(&r)),
        sel.iter().any(|r| dock(&r)),
    ) {
        (true, true) => "Finder, SystemUIServer, Control Center and the Dock",
        (true, false) => "Finder, SystemUIServer and Control Center",
        (false, true) => "the Dock",
        (false, false) => return,
    };
    ui::blank();
    ui::note(&format!(
        "heimr apply restarts {what} when it runs in a terminal, so that these values take effect"
    ));
}

fn left_out<'a>(rows: &'a [Row], sel: &[&Row]) -> Vec<&'a Row> {
    rows.iter()
        .filter(|r| matches!(r.status, Status::New | Status::Conflict | Status::Capture))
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
    let (entries, differ, them) = if count == 1 {
        ("entry", "differs and is", "it")
    } else {
        ("entries", "differ and are", "them")
    };
    let more = if planned > 0 { "more " } else { "" };
    let offer = if offered {
        format!("; p offers {them} too")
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
    ui::blank();
    ui::note(&left_out_line(pending.len(), sel.len(), offered));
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
    let rows = collect(ctx, state, area, filter)?;
    let unread = unread_areas();
    remember_in_sync(&rows, state);
    let run = ApplyRun {
        ctx,
        area,
        filter,
        options,
        areas: areas::all(),
    };
    let sel = match run.choose(state, &rows)? {
        ControlFlow::Continue(sel) => sel,
        ControlFlow::Break(code) => return Ok(left_unread(code)),
    };
    let (applied, mut failed) = run.apply_rows(state, &sel)?;
    let mut remaining = run.still_differing(state, &sel, &applied)?;
    if installs(&sel) {
        remaining += run.dock_newcomers(state, &rows, &mut failed)?;
    }
    let code = report_applied(&sel, &applied, &failed, remaining)?;
    if unread.is_empty() {
        return Ok(code);
    }
    ui::done(
        Mark::Warn,
        &format!(
            "{} could not be read before this run and {} left out.",
            areas::names(&unread),
            if unread.len() == 1 { "was" } else { "were" }
        ),
    );
    Ok(1)
}

struct ApplyRun<'a> {
    ctx: &'a Ctx<'a>,
    area: Option<&'a str>,
    filter: Option<&'a str>,
    options: ApplyOptions,
    areas: Vec<Box<dyn Area>>,
}

type Choice<'r> = ControlFlow<i32, Vec<&'r Row>>;

impl ApplyRun<'_> {
    fn scope(&self) -> String {
        scope_words(self.area, self.filter)
    }

    fn described(&self, r: &Row) -> String {
        area_by_kind(&self.areas, r.entry.area()).describe(self.ctx, &r.entry)
    }

    fn described_left_out(&self, r: &Row) -> String {
        format!("{}, {}", self.described(r), left_out_kind(r))
    }

    fn choose<'r>(&self, state: &mut State, rows: &'r [Row]) -> Result<Choice<'r>> {
        let ApplyOptions { all, yes } = self.options;
        let short = self.filter.map(|f| super::home_short(self.ctx, f));
        let sel = selection(rows, Side::Repo, all, short.as_deref());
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
        dock_note(rows, &sel);
        if yes && !all {
            pending_hint(rows, &sel, &self.scope(), false);
        }
        if yes {
            return Ok(ControlFlow::Continue(sel));
        }
        self.confirm(state, rows, sel, extra)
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
        let waiting = undecided(rows, &[]);
        if extra.is_empty() {
            if waiting > 0 {
                ui::done(Mark::Skip, &waiting_line("Nothing applied", waiting));
                return Ok(ControlFlow::Break(2));
            }
            nothing(ctx, rows, self.area, self.filter, "Nothing to apply.");
            return Ok(ControlFlow::Break(0));
        }
        ui::blank();
        let answer = ui::ask(
            &format!(
                "Nothing else to apply; pick from {}? p pick, n no",
                if extra.len() == 1 { "it" } else { "them" }
            ),
            "no",
        )?
        .unwrap_or_default()
        .to_lowercase();
        if !matches!(answer.as_str(), "p" | "pick") {
            if waiting > 0 {
                ui::done(Mark::Skip, &waiting_line("Nothing applied", waiting));
                return Ok(ControlFlow::Break(2));
            }
            ui::done(Mark::Skip, "Nothing to apply.");
            return Ok(ControlFlow::Break(0));
        }
        let described: Vec<String> = extra.iter().map(|r| self.described_left_out(r)).collect();
        match pick_rows(
            "Apply which?",
            extra.clone(),
            &vec![false; extra.len()],
            &|i, _| described[i].clone(),
        )? {
            Some(keep) if !keep.is_empty() => Ok(ControlFlow::Continue(
                keep.into_iter().map(|i| extra[i]).collect(),
            )),
            _ => {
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
            ui::failure(&self.needs_yes(sel.len()));
            return Ok(ControlFlow::Break(2));
        }
        if !all {
            pending_hint(rows, &sel, &self.scope(), !extra.is_empty());
        }
        ui::blank();
        let question = format!("Apply {}?", n(sel.len(), "change", "changes"));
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
        let mut again = vec!["heimr apply".to_string()];
        again.extend(self.area.map(String::from));
        again.extend(self.filter.map(crate::output::shell_quote));
        if self.options.all {
            again.push("--all".into());
        }
        again.push("--yes".into());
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
            commands: vec![again.join(" ")],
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
        let keys: HashSet<String> = moved.iter().map(|m| m.key.clone()).collect();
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

    fn still_differing(
        &self,
        state: &State,
        sel: &[&Row],
        applied: &HashSet<String>,
    ) -> Result<usize> {
        let touched: HashSet<AreaKind> = sel
            .iter()
            .filter(|r| applied.contains(&r.entry.key()))
            .map(|r| r.entry.area())
            .collect();
        let mut remaining = 0;
        for a in touched {
            for r in collect(self.ctx, state, Some(a.name()), self.filter)? {
                if applied.contains(&r.entry.key()) && r.status != Status::InSync {
                    remaining += 1;
                    ui::mark(
                        Mark::Fail,
                        &format!(
                            "still differs: {} {} ({})",
                            r.entry.area(),
                            r.entry.label,
                            detail(&r)
                        ),
                    );
                }
            }
        }
        Ok(remaining)
    }
}

fn report_applied(
    sel: &[&Row],
    applied: &HashSet<String>,
    failed: &[String],
    remaining: usize,
) -> Result<i32> {
    let skipped = sel.len() - applied.len();
    ui::done(
        if skipped > 0 || remaining > 0 {
            Mark::Fail
        } else {
            Mark::Ok
        },
        &format!(
            "Applied {} of {}{}.",
            applied.len(),
            sel.len(),
            if skipped > 0 {
                format!(", {skipped} skipped or failed")
            } else {
                String::new()
            }
        ),
    );
    if !failed.is_empty() {
        bail!(
            "{}{}",
            failed.join("\n"),
            if applied.is_empty() {
                ""
            } else {
                "\nThe other areas were applied."
            }
        );
    }
    Ok(if remaining > 0 || skipped > 0 { 1 } else { 0 })
}

pub struct Applied {
    pub keys: HashSet<String>,
    pub notes: Vec<String>,
    pub failed: Vec<String>,
    pub refused: Vec<areas::packages::Refusal>,
}

pub fn apply_selected(
    ctx: &Ctx,
    state: &mut State,
    sel: &[&Row],
    attended: bool,
) -> Result<Applied> {
    let areas = areas::all();
    let mut run = apply_areas(ctx, &areas, sel, attended);
    if !attended {
        quiet_followups(&mut run.followups, &mut run.notes);
    }
    run_followups(ctx, std::mem::take(&mut run.followups), attended);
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
        refused: run.refused,
    })
}

#[derive(Default)]
struct AreaRun {
    applied: HashSet<String>,
    followups: Vec<FollowUp>,
    notes: Vec<String>,
    failed: Vec<String>,
    refused: Vec<areas::packages::Refusal>,
}

fn apply_areas(ctx: &Ctx, areas: &[Box<dyn Area>], sel: &[&Row], attended: bool) -> AreaRun {
    let mut run = AreaRun::default();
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
        let fresh = after_installs(ctx, a.as_ref(), &mine, &run.applied);
        let mine: Vec<&Entry> = fresh.as_ref().map_or(mine, |f| f.iter().collect());
        let done = match a.apply(ctx, &mine) {
            Ok(d) => d,
            Err(e) => {
                run.failed.push(format!("{}: {e:#}", a.kind()));
                continue;
            }
        };
        run.applied.extend(done.keys);
        run.followups.extend(done.followups);
        run.notes.extend(done.notes);
        run.refused.extend(done.refused);
    }
    run
}

fn after_installs(
    ctx: &Ctx,
    area: &dyn Area,
    mine: &[&Entry],
    applied: &HashSet<String>,
) -> Option<Vec<Entry>> {
    if area.kind() != AreaKind::Dock || applied.is_empty() {
        return None;
    }
    let mut now = area.entries(ctx).ok()?;
    now.retain(|e| e.unreadable.is_none() && mine.iter().any(|m| m.key() == e.key()));
    (now.len() == mine.len()).then_some(now)
}

fn quiet_followups(followups: &mut Vec<FollowUp>, notes: &mut Vec<String>) {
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
        FollowUp::RestartApp(p) | FollowUp::LaunchApp(p) => {
            notes.push(format!(
                "{p} keeps its old values until it is restarted; unattended runs restart no apps"
            ));
            false
        }
        FollowUp::KillSystemUIServer => false,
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

fn running(ctx: &Ctx, process: &str) -> bool {
    ctx.sys
        .run("pgrep", &["-x", process])
        .map(|o| o.ok())
        .unwrap_or(false)
}

fn ancestors(ctx: &Ctx) -> Option<Vec<String>> {
    let out = ctx
        .sys
        .run("ps", &["-A", "-o", "pid=,ppid=,comm="])
        .ok()
        .filter(|o| o.ok())?;
    let mut parents: HashMap<u32, (u32, String)> = HashMap::new();
    for line in out.stdout_str().lines() {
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
    let mut chain = Vec::new();
    let mut at = std::process::id();
    while let Some((parent, comm)) = parents.remove(&at) {
        chain.push(comm);
        at = parent;
    }
    Some(chain)
}

fn is_ancestor(ancestors: &[String], process: &str) -> bool {
    let wanted = process.to_lowercase();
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

pub fn run_followups(ctx: &Ctx, followups: Vec<FollowUp>, attended: bool) {
    let mut seen: HashSet<FollowUp> = HashSet::new();
    let list: Vec<FollowUp> = followups
        .into_iter()
        .filter(|f| seen.insert(f.clone()))
        .collect();
    system_followups(ctx, &list, attended);
    let mut lineage: Option<Option<Vec<String>>> = None;
    for f in &list {
        match f {
            FollowUp::RestartApp(p) | FollowUp::LaunchApp(p) if !safe_process(p) => {
                ui::warn(&format!("{p} is not a process heimr restarts or launches"));
            }
            FollowUp::RestartApp(p) => restart_app(ctx, p, &mut lineage),
            FollowUp::LaunchApp(p) => {
                let app = Path::new("/Applications").join(format!("{p}.app"));
                if ctx.sys.exists(&app) && !running(ctx, p) {
                    ui::progress(&format!("launching {p}"));
                    let _ = ctx.sys.run("open", &["-a", p]);
                }
            }
            FollowUp::Note(n) => ui::note(n),
            _ => {}
        }
    }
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

fn restart_app(ctx: &Ctx, p: &str, lineage: &mut Option<Option<Vec<String>>>) {
    if !running(ctx, p) {
        return;
    }
    let chain = lineage.get_or_insert_with(|| ancestors(ctx));
    if chain.as_deref().is_some_and(|c| is_ancestor(c, p)) {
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
        ui::progress(&format!("restarting {p}"));
        let _ = ctx.sys.run("killall", &[p]);
        for _ in 0..20 {
            if !running(ctx, p) {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let _ = ctx.sys.run("open", &["-a", p]);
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
