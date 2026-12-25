use super::*;

fn remember_seen(ctx: &Ctx, rows: &[Row], state: &mut State, whole: bool) {
    remember_in_sync(rows, state);
    let skipped: Vec<String> = areas::all()
        .iter()
        .filter(|a| !ctx.is_managed(a.kind()) || (ctx.no_session && a.kind().needs_session()))
        .map(|a| format!("{}/", a.kind()))
        .collect();
    if whole && unread_areas().is_empty() {
        state.keep_only(&rows.iter().map(|r| r.entry.key()).collect(), &skipped);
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
    remember_seen(ctx, &rows, state, area.is_none() && filter.is_none());
    state.save(ctx.sys)?;
    if !json {
        config_warning(ctx);
    }
    if json {
        let all: Vec<&Row> = rows.iter().collect();
        println!("{}", serde_json::to_string_pretty(&json_rows(&all))?);
        return Ok(unread_code(0));
    }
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
        search_hint(area, filter);
        ui::done(Mark::Skip, &nothing_managed(ctx, area, filter));
        return Ok(left_unread(0));
    }
    let outdated = outdated_hint(&rows, area, filter);
    if shown.is_empty() {
        if let Some(hint) = &outdated {
            ui::hints(std::slice::from_ref(hint));
        }
        ui::done(
            Mark::Ok,
            &format!(
                "Everything in sync on {} ({}).",
                ctx.machine,
                n(rows.len(), "entry", "entries")
            ),
        );
        return Ok(left_unread(0));
    }
    print_rows(&shown);
    let counts = Counts::of(&rows);
    let scope = scope_words(area, filter.filter(|_| !loose));
    let mut hints = counts.hints(&rows, &scope);
    hints.extend(outdated);
    if counts.unread > 0 || !hints.is_empty() {
        ui::blank();
    }
    if counts.unread > 0 {
        ui::note(&unreadable_note(&rows));
    }
    ui::hints(&hints);
    ui::done(counts.mark(), &counts.summary(rows.len()));
    Ok(left_unread(0))
}

fn search_hint(area: Option<&str>, filter: Option<&str>) {
    if let Some(f) = filter.filter(|_| area.is_none_or(|a| a == "packages")) {
        ui::hint(
            &format!("heimr search {}", crate::output::shell_quote(f)),
            "looks for it in Homebrew and the App Store",
        );
    }
}

fn nothing_managed(ctx: &Ctx, area: Option<&str>, filter: Option<&str>) -> String {
    match (filter, area) {
        (Some(f), _) => format!("Nothing matches {f:?} on {}.", ctx.machine),
        (None, Some(a)) => format!("Nothing is managed in {a} on {}.", ctx.machine),
        (None, None) => format!(
            "Nothing is managed for {} yet; add sections to {}.",
            ctx.machine, CONFIG_FILE
        ),
    }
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

fn print_rows(shown: &[&Row]) {
    let mut table = ui::Table::new(&["area", "entry", "status", "detail"]).fit(3);
    for r in shown {
        table.row(vec![
            r.entry.area().to_string(),
            ui::truncate(&r.entry.label, 52),
            status_word(r),
            detail(r),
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
        if self.capture > 0 {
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
            (self.unread, "not readable"),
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
            "adds them to the repo; [packages] ignore hides them".to_string(),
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
