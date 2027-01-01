use super::*;

fn remember_seen(ctx: &Ctx, rows: &[Row], state: &mut State, whole: bool) -> Result<()> {
    if !not_for_this_mac(ctx, state) {
        remember_in_sync(rows, state);
        if whole {
            forget_unlisted(ctx, rows, &unread_areas(), state);
        }
    }
    state.save(ctx.sys)?;
    forget_steps_unless_busy(ctx);
    Ok(())
}

fn forget_steps_unless_busy(ctx: &Ctx) {
    if crate::journal::begun_steps(ctx).is_empty() {
        return;
    }
    let lock = ctx.sys.try_lock(&crate::state::lock_path(&ctx.state_path));
    if let Ok(Some(_lock)) = lock {
        areas::services::forget_ended_steps(ctx);
    }
}

pub fn status(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    options: StatusOptions,
) -> Result<i32> {
    let StatusOptions { show_all, json } = options;
    let (rows, loose) = if json {
        (collect(ctx, state, area, filter)?, false)
    } else {
        search(ctx, state, area, filter)?
    };
    let whole = area.is_none() && filter.is_none();
    remember_seen(ctx, &rows, state, whole)?;
    if json {
        let all: Vec<&Row> = rows.iter().collect();
        ui::json(&json_text(ctx, &all)?);
        return Ok(unread_code(0));
    }
    warn_about_the_repo(ctx, whole);
    tell_about_this_mac(ctx, state);
    if let (true, Some(f)) = (loose, filter) {
        ui::note(&format!(
            "No entry is named {f:?}; showing the entries that contain it"
        ));
        ui::blank();
    }
    let shown: Vec<&Row> = rows
        .iter()
        .filter(|r| show_all || filter.is_some() || r.status != Status::InSync || attention(r))
        .collect();
    if rows.is_empty() {
        nothing_managed(ctx, area, filter);
        return Ok(left_unread(0));
    }
    note_unseen_services(ctx, area, filter);
    let outdated = outdated_hint(&rows, area, filter);
    if shown.is_empty() {
        all_in_sync(ctx, rows.len(), outdated.as_ref());
        return Ok(left_unread(0));
    }
    print_rows(&Veil::over(ctx), &shown);
    let counts = Counts::of(&rows);
    let scope = scope_words(area, filter.filter(|_| !loose));
    let mut hints = if ctx.machine_unknown() {
        section_hints(ctx, state)
    } else {
        counts.hints(&rows, &scope)
    };
    hints.extend(outdated);
    let touch_id_off = rows.iter().any(touch_id_turned_off);
    if counts.unread > 0 || touch_id_off || !hints.is_empty() {
        ui::blank();
    }
    if counts.unread > 0 {
        ui::note(&unreadable_note(&rows));
    }
    if touch_id_off {
        ui::note(
            "Touch ID for sudo was turned off on this Mac; to leave it off, run heimr sudo off, or set [sudo] touch_id = false in heimr.toml",
        );
    }
    ui::hints(&hints);
    ui::done(counts.mark(), &counts.summary(rows.len()));
    Ok(left_unread(0))
}

fn warn_about_the_repo(ctx: &Ctx, whole: bool) {
    config_warning(ctx);
    if whole {
        crate::repo::note_older_submodules(ctx);
    }
}

fn tell_about_this_mac(ctx: &Ctx, state: &State) {
    if let Some(number) = crate::machines::number_note(ctx, state, "this Mac") {
        ui::note(&number);
    }
    if let Some(open) = crate::machines::unsettled(ctx, state) {
        ui::warn(&open.what);
        open.why.iter().for_each(|why| ui::note(why));
        for command in &open.commands {
            ui::hint(command, "settles it, and the agent continues");
        }
    }
    if let Some(left) = crate::machines::leftover_agent(ctx) {
        ui::warn(&left.what);
        left.why.iter().for_each(|why| ui::note(why));
        for command in &left.commands {
            ui::hint(command, "gives it the name");
        }
    }
    let held = crate::machines::held(ctx, state);
    if let Some(way) = held.as_ref().and_then(|held| held.if_taken_by_another()) {
        ui::note(&way);
    }
}

fn touch_id_turned_off(r: &Row) -> bool {
    r.status == Status::Capture && r.entry.area() == AreaKind::Sudo
}

fn all_in_sync(ctx: &Ctx, entries: usize, outdated: Option<&(String, String)>) {
    if let Some(hint) = outdated {
        ui::hints(std::slice::from_ref(hint));
    }
    if !unread_areas().is_empty() {
        return;
    }
    ui::done(
        Mark::Ok,
        &format!(
            "Everything in sync on {} ({}).",
            ctx.machine,
            n(entries, "entry", "entries")
        ),
    );
}

fn section_hints(ctx: &Ctx, state: &State) -> Vec<(String, String)> {
    if let Some(held) = crate::machines::held(ctx, state) {
        let ways = held.ways_on().into_iter();
        let told = |why| format!("{why}; heimr apply changes nothing before that");
        return ways.map(|(command, why)| (command, told(why))).collect();
    }
    vec![(
        "heimr capture --to here".to_string(),
        "adds a section for this Mac; heimr apply changes nothing without one".to_string(),
    )]
}

fn search_hint(area: Option<&str>, filter: Option<&str>) {
    if let Some(f) = filter.filter(|_| area.is_none_or(|a| a == "packages")) {
        ui::hint(
            &format!("heimr search {}", crate::output::shell_quote(f)),
            "looks for it in Homebrew and the App Store",
        );
    }
}

fn nothing_managed(ctx: &Ctx, area: Option<&str>, filter: Option<&str>) {
    if ctx.only_controls() {
        ui::done(Mark::Skip, &controls_only(ctx));
        return;
    }
    if let Some(off) = named_area_off(ctx, area) {
        ui::done(Mark::Skip, &off);
        return;
    }
    if filter.is_none() && !unread_areas().is_empty() {
        return;
    }
    search_hint(area, filter);
    note_unseen_services(ctx, area, filter);
    let text = match (filter, area) {
        (Some(f), _) => format!("Nothing matches {f:?} on {}.", ctx.machine),
        (None, Some(a)) => format!("Nothing is managed in {a} on {}.", ctx.machine),
        (None, None) => areas_off(ctx).unwrap_or_else(|| {
            format!(
                "Nothing is managed for {} yet; add sections to {}.",
                ctx.machine, CONFIG_FILE
            )
        }),
    };
    ui::done(Mark::Skip, &text);
}

fn outdated_hint(
    rows: &[Row],
    area: Option<&str>,
    filter: Option<&str>,
) -> Option<(String, String)> {
    let behind = rows.iter().filter(|r| newer_version(r).is_some()).count();
    if behind == 0 {
        return None;
    }
    let command = ["heimr status"]
        .into_iter()
        .chain(area)
        .map(String::from)
        .chain(filter.map(crate::output::shell_quote))
        .chain(["--outdated".to_string()])
        .collect::<Vec<_>>()
        .join(" ");
    let what = if rows
        .iter()
        .any(|r| r.entry.id.package_of(packages::PackageKind::Mas).is_some())
    {
        format!(
            "lists the {} with a newer version and asks the App Store which apps have updates",
            n(behind, "Homebrew package", "Homebrew packages")
        )
    } else if behind == 1 {
        "lists the package with a newer version".to_string()
    } else {
        format!("lists the {behind} packages with a newer version")
    };
    Some((command, what))
}

fn print_rows(veil: &Veil, shown: &[&Row]) {
    let mut table = ui::Table::new(&["area", "entry", "status", "detail"]).fit(3);
    for r in shown {
        table.row(vec![
            r.entry.area().to_string(),
            ui::truncate(&r.entry.label, 52),
            status_word(r),
            detail(veil, r),
        ]);
    }
    ui::table(&table);
}

struct Counts {
    apply: usize,
    capture: usize,
    conflict: usize,
    new: usize,
    unmanaged: usize,
    unread: usize,
    alone: usize,
    in_sync: usize,
}

impl Counts {
    fn of(rows: &[Row]) -> Counts {
        Counts {
            apply: count(rows, Status::Apply),
            capture: count(rows, Status::Capture),
            conflict: count(rows, Status::Conflict),
            new: count(rows, Status::New),
            unmanaged: count(rows, Status::Unmanaged),
            unread: count(rows, Status::Unreadable),
            alone: rows.iter().filter(|r| for_a_reason(r)).count(),
            in_sync: count(rows, Status::InSync),
        }
    }

    fn hints(&self, rows: &[Row], scope: &str) -> Vec<(String, String)> {
        let mut hints: Vec<(String, String)> = Vec::new();
        let mut hint = |c: &str, w: &str| hints.push((c.to_string(), w.to_string()));
        if self.apply > 0 {
            hint(
                &format!("heimr apply{scope}"),
                "takes the repo's side where the repo changed",
            );
        }
        if rows.iter().any(touch_id_turned_off) {
            hint(
                "heimr apply sudo touch_id",
                "turns Touch ID for sudo on again",
            );
        }
        if rows
            .iter()
            .any(|r| r.status == Status::Capture && !touch_id_turned_off(r))
        {
            hint(
                &format!("heimr capture{scope}"),
                "takes this Mac's side where the Mac changed",
            );
        }
        if self.new > 0 {
            hint(
                &format!("heimr apply{scope} --all"),
                "takes the repo's side for every difference, changes made on this Mac included",
            );
        }
        if rows
            .iter()
            .any(|r| r.status == Status::New && r.entry.area() != AreaKind::Sudo)
        {
            hint(
                &format!("heimr capture{scope} --all"),
                "takes this Mac's side for every difference, changes that came from the repo included",
            );
        }
        if self.conflict > 0 {
            hint(
                "heimr apply <area> <entry>",
                "decides one conflict for the repo",
            );
            hint(
                "heimr capture <area> <entry>",
                "decides one conflict for this Mac",
            );
        }
        if self.unmanaged > 0 {
            hints.extend(unmanaged_hints(rows));
        }
        hints
    }

    fn summary(&self, total: usize) -> String {
        let parts: Vec<String> = [
            (self.unread - self.alone, "not readable"),
            (self.alone, "left unchanged"),
            (self.apply, "to apply"),
            (self.capture, "to capture"),
            (self.conflict, "in conflict"),
            (self.new, "new"),
            (self.unmanaged, "unmanaged"),
        ]
        .into_iter()
        .filter(|(k, _)| *k > 0)
        .map(|(k, what)| format!("{k} {what}"))
        .collect();
        let entries = n(total, "entry", "entries");
        if parts.is_empty() {
            format!("{} of {entries} in sync.", self.in_sync)
        } else {
            format!(
                "{} of {entries} in sync; {}.",
                self.in_sync,
                parts.join(", ")
            )
        }
    }

    fn mark(&self) -> Mark {
        if self.conflict > 0 || self.unread > 0 {
            Mark::Warn
        } else if self.apply + self.capture + self.new > 0 {
            Mark::Step
        } else {
            Mark::Ok
        }
    }
}

fn unmanaged_hints(rows: &[Row]) -> Vec<(String, String)> {
    let mut where_: Vec<&str> = rows
        .iter()
        .filter(|r| r.status == Status::Unmanaged)
        .map(|r| r.entry.area().name())
        .collect();
    where_.sort_unstable();
    where_.dedup();
    let mut hints = vec![if where_ == ["packages"] {
        (
            "heimr capture packages".to_string(),
            "adds them to the repo; heimr ignore hides them".to_string(),
        )
    } else {
        (
            "heimr capture <area>".to_string(),
            format!(
                "adds what only this Mac has to the repo: {}",
                where_.join(", ")
            ),
        )
    }];
    if rows.iter().any(|r| {
        r.status == Status::Unmanaged
            && r.entry.area() == AreaKind::Packages
            && r.entry
                .id
                .package_of(packages::PackageKind::Cargo)
                .is_none()
    }) {
        hints.push((
            "heimr prune <name>".to_string(),
            "removes an unmanaged package from this Mac".to_string(),
        ));
    }
    hints
}

pub(super) fn status_name(r: &Row) -> &'static str {
    match r.status {
        Status::InSync => "in sync",
        Status::Apply => "apply",
        Status::Capture => "capture",
        Status::Conflict => "conflict",
        Status::New => "new",
        Status::Unmanaged => "unmanaged",
        Status::Unreadable => "unreadable",
    }
}

pub(super) fn status_word(r: &Row) -> String {
    let word = status_name(r);
    match r.status {
        Status::Conflict | Status::Unreadable => ui::out().paint(ui::Role::Error, word),
        _ => word.to_string(),
    }
}
