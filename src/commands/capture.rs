use super::*;
use crate::copies;
use crate::only_copy;

pub fn capture(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    all: bool,
) -> Result<i32> {
    capture_to(
        ctx,
        state,
        area,
        filter,
        CaptureOptions::default().all(all).yes(true),
    )
}

struct Targets<'r> {
    rows: Vec<&'r Row>,
    dests: Vec<Option<Layer>>,
}

#[derive(Default)]
struct Gathered {
    keys: HashSet<String>,
    left_out: HashSet<String>,
    notes: Vec<String>,
    drops: Vec<String>,
    writes: Vec<(String, Vec<u8>)>,
    modes: HashMap<String, u32>,
    placed: HashMap<String, Layer>,
}

impl Gathered {
    fn add(&mut self, done: areas::Done) {
        self.keys.extend(done.keys);
        self.left_out.extend(done.left_out);
        self.notes.extend(done.notes);
        self.drops.extend(done.drop_files);
        self.writes.extend(done.writes);
        self.modes.extend(done.modes);
        self.placed.extend(done.placed);
    }
}

fn unasked_changes(
    ctx: &Ctx,
    parsed: &crate::config::Config,
    chosen: &Targets,
    got: &Gathered,
    moving: bool,
) -> (Vec<String>, Vec<String>) {
    let dests: Vec<Option<Layer>> = chosen
        .rows
        .iter()
        .zip(&chosen.dests)
        .map(|(r, d)| {
            got.placed
                .get(&r.entry.key())
                .cloned()
                .or_else(|| d.clone())
        })
        .collect();
    let look = Unasked::new(ctx, parsed, &dests);
    let mut theirs = Vec::new();
    let mut own = Vec::new();
    for (r, dest) in chosen.rows.iter().zip(&dests) {
        if !got.keys.contains(&r.entry.key()) {
            continue;
        }
        if !(moving && r.entry.area() == AreaKind::Packages) {
            theirs.extend(look.for_others(r, dest.as_ref()));
        }
        own.extend(look.for_here(r));
    }
    (theirs, own)
}

fn shown_value(v: &Option<String>) -> String {
    match v.as_deref() {
        None => "nothing".to_string(),
        Some(areas::ABSENT) => "a reset".to_string(),
        Some(s) => s.to_string(),
    }
}

fn absentish(v: &Option<String>) -> bool {
    v.is_none() || v.as_deref() == Some(areas::ABSENT)
}

struct Unasked<'a> {
    ctx: &'a Ctx<'a>,
    others: Vec<String>,
    old: Vec<Option<crate::config::Desired>>,
    new: Vec<Option<crate::config::Desired>>,
    mine_old: Option<crate::config::Desired>,
    mine_new: Option<crate::config::Desired>,
    layered: Vec<(Layer, Option<crate::config::Desired>)>,
    home: String,
}

impl<'a> Unasked<'a> {
    fn new(ctx: &'a Ctx<'a>, parsed: &crate::config::Config, dests: &[Option<Layer>]) -> Self {
        let chain = ctx.chain();
        let through = |layer: &Layer| -> Option<crate::config::Desired> {
            let layers = crate::layers::through(&chain, layer)?;
            parsed.desired_along(&ctx.machine, &layers).ok()
        };
        let others: Vec<String> = ctx
            .config
            .root
            .machine
            .keys()
            .chain(parsed.root.machine.keys())
            .filter(|m| **m != ctx.machine)
            .cloned()
            .collect::<std::collections::BTreeSet<String>>()
            .into_iter()
            .collect();
        let old = others
            .iter()
            .map(|m| ctx.config.desired_for(m).ok())
            .collect();
        let new = others.iter().map(|m| parsed.desired_for(m).ok()).collect();
        let mine_old = ctx.config.desired_for(&ctx.machine).ok();
        let mine_new = parsed.desired_for(&ctx.machine).ok();
        let mut layered: Vec<(Layer, Option<crate::config::Desired>)> = Vec::new();
        for l in dests.iter().flatten() {
            if !layered.iter().any(|(k, _)| k == l) {
                layered.push((l.clone(), through(l)));
            }
        }
        Unasked {
            ctx,
            others,
            old,
            new,
            mine_old,
            mine_new,
            layered,
            home: ctx.home.to_string_lossy().to_string(),
        }
    }

    fn value(&self, d: &Option<crate::config::Desired>, id: &EntryId) -> Option<String> {
        let home = &self.home;
        d.as_ref().and_then(|d| areas::entry_value(d, id)).map(|s| {
            if let Some(rest) = s.strip_prefix("\"~/") {
                format!("\"{home}/{rest}")
            } else if let Some(rest) = s.strip_prefix("\"~\"") {
                format!("\"{home}\"{rest}")
            } else {
                s
            }
        })
    }

    fn for_others(&self, r: &Row, dest: Option<&Layer>) -> Vec<String> {
        let id = &r.entry.id;
        let uses = |m: &str| {
            dest.map(|l| self.ctx.config.chain_for(m).contains(l))
                .unwrap_or(false)
        };
        let mine = self.value(&self.mine_new, id);
        let written = dest.and_then(|l| {
            self.layered
                .iter()
                .find(|(k, _)| k == l)
                .map(|(_, d)| self.value(d, id))
        });
        let mut theirs = Vec::new();
        for (i, m) in self.others.iter().enumerate() {
            let (before, after) = (self.value(&self.old[i], id), self.value(&self.new[i], id));
            let asked = uses(m)
                && (after == mine
                    || Some(&after) == written.as_ref()
                    || (absentish(&after) && absentish(&mine)));
            if let EntryId::AppValue { app, .. } = id {
                theirs.extend(self.domain_change(i, &r.entry.label, app));
            }
            if before != after && !asked {
                theirs.push(format!(
                    "{}: {m} would get {} instead of {}, and this Mac would get {}",
                    r.entry.label,
                    shown_value(&after),
                    shown_value(&before),
                    shown_value(&mine)
                ));
            }
        }
        theirs
    }

    fn domain_change(&self, i: usize, label: &str, app: &str) -> Option<String> {
        let domain = |d: &Option<crate::config::Desired>| {
            d.as_ref()
                .and_then(|d| d.apps.get(app))
                .map(|a| a.domain.clone())
                .filter(|x| !x.is_empty())
        };
        let (was, now) = (domain(&self.old[i])?, domain(&self.new[i])?);
        (was != now).then(|| {
            format!(
                "{label}: {} would run {app} under {now} instead of {was}",
                self.others[i]
            )
        })
    }

    fn for_here(&self, r: &Row) -> Option<String> {
        let id = &r.entry.id;
        let by_pointer = matches!(
            id,
            EntryId::TerminalProfile(_)
                | EntryId::TerminalKey(_)
                | EntryId::Wallpaper
                | EntryId::Dock(_)
                | EntryId::Domain(_)
        );
        if r.status != Status::InSync || by_pointer {
            return None;
        }
        let mine = self.value(&self.mine_new, id);
        let had = self.value(&self.mine_old, id);
        (had != mine).then(|| {
            format!(
                "{}: this Mac would get {} instead of {}",
                r.entry.label,
                shown_value(&mine),
                shown_value(&had)
            )
        })
    }
}

fn area_target(ctx: &Ctx, explicit: Option<&Layer>, area: AreaKind) -> Result<Option<Layer>> {
    if let Some(l) = explicit {
        return Ok(Some(l.clone()));
    }
    Ok(match ctx.config.capture_default(area.name())? {
        Some("machine") => Some(Layer::Machine(ctx.machine.clone())),
        Some("shared") => Some(Layer::Shared),
        _ => None,
    })
}

fn absent_first_contact(r: &Row) -> bool {
    r.status == Status::New && r.entry.mac.is_none()
}

fn row_target(ctx: &Ctx, explicit: Option<&Layer>, r: &Row) -> Result<Option<Layer>> {
    if explicit.is_none() && absent_first_contact(r) {
        return Ok(Some(Layer::Machine(ctx.machine.clone())));
    }
    area_target(ctx, explicit, r.entry.area())
}

fn destinations(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    sel: &[&Row],
    explicit: Option<&Layer>,
) -> Result<Vec<Option<Layer>>> {
    let areas = areas::all();
    let mut out = Vec::new();
    for r in sel {
        let target = row_target(ctx, explicit, r)?;
        let dest = areas
            .iter()
            .find(|a| a.kind() == r.entry.area())
            .and_then(|a| a.destination(ctx, doc, &r.entry, target.as_ref()));
        out.push(dest);
    }
    Ok(out)
}

fn origins(ctx: &Ctx, doc: &toml_edit::DocumentMut, rows: &[&Row]) -> Vec<Option<Layer>> {
    let areas = areas::all();
    rows.iter()
        .map(|r| {
            areas
                .iter()
                .find(|a| a.kind() == r.entry.area())
                .and_then(|a| a.destination(ctx, doc, &r.entry, None))
        })
        .collect()
}

fn print_destinations(ctx: &Ctx, chosen: &Targets, keep: impl Fn(&Row) -> bool) {
    let mut table = ui::Table::new(&["area", "entry", "target"]);
    for (r, d) in chosen.rows.iter().zip(&chosen.dests) {
        if keep(r) {
            table.row(vec![
                r.entry.area().to_string(),
                ui::truncate(&r.entry.label, 48),
                target_cell(ctx, d.as_ref()),
            ]);
        }
    }
    ui::table(&table);
}

fn target_cell(ctx: &Ctx, dest: Option<&Layer>) -> String {
    match dest {
        Some(l) => format!("{} {}", l.label(), ui::out().dim(&ctx.scope(l))),
        None => String::new(),
    }
}

enum Choice {
    AsShown,
    Here,
    Shared,
    Cancel,
}

fn ask_target() -> Result<Choice> {
    ui::blank();
    let Some(answer) = ui::ask(
        "Write as shown? y yes, h all to this Mac, s all to shared, n no",
        "y",
    )?
    else {
        return Ok(Choice::Cancel);
    };
    Ok(match answer.to_lowercase().as_str() {
        a if ui::is_yes(a) => Choice::AsShown,
        "h" | "here" => Choice::Here,
        "s" | "shared" => Choice::Shared,
        _ => Choice::Cancel,
    })
}

pub fn capture_to(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    options: CaptureOptions,
) -> Result<i32> {
    let mut run = CaptureRun::new(ctx, area, filter, options)?;
    let wants_section = run.explicit.as_ref() == Some(&Layer::Machine(ctx.machine.clone()))
        && crate::repo::ensure_machine(&mut ctx.load_doc()?, &ctx.machine);
    let mut rows = collect(ctx, state, area, filter)?;
    remember_in_sync(&rows, state);
    if run.may_offer_more() && run.selected(&rows)?.is_empty() {
        rows.extend(super::undeclared(ctx, &rows, area, filter));
        run.offers_more = true;
    }
    let sel = run.selected(&rows)?;
    if sel.is_empty() {
        state.save(ctx.sys)?;
        if wants_section {
            add_machine_section(ctx)?;
        }
        run.explain_nothing(&rows)?;
        nothing(ctx, &rows, area, filter, "Nothing to capture.");
        return Ok(left_unread(0));
    }
    if options.asks_first && !options.yes && !(ctx.interactive && ui::out().tty) {
        state.save(ctx.sys)?;
        ui::failure(&run.needs_yes(sel.len()));
        return Ok(2);
    }
    let mut doc = ctx.load_doc()?;
    let added_section = wants_section && crate::repo::ensure_machine(&mut doc, &ctx.machine);
    let Some(chosen) = run.choose(&doc, sel)? else {
        state.save(ctx.sys)?;
        ui::done(Mark::Skip, "Nothing written.");
        return Ok(2);
    };
    let got = capture_areas(ctx, &mut doc, &chosen.rows, run.explicit.as_ref())?;
    let parsed = reloaded(ctx, &mut doc)?;
    let (theirs, own) = unasked_changes(ctx, &parsed, &chosen, &got, options.move_in_sync);
    refuse_unasked(theirs, own)?;
    refuse_lost_copies(ctx, state, &chosen, &got)?;
    write_files(ctx, &got)?;
    ctx.save_doc(&doc)?;
    if added_section {
        section_added(ctx);
    }
    remove_dropped(ctx, &parsed, &got)?;
    finish(ctx, state, &chosen, &got, added_section).map(left_unread)
}

struct CaptureRun<'a> {
    ctx: &'a Ctx<'a>,
    area: Option<&'a str>,
    filter: Option<&'a str>,
    options: CaptureOptions<'a>,
    explicit: Option<Layer>,
    offers_more: bool,
}

impl<'a> CaptureRun<'a> {
    fn new(
        ctx: &'a Ctx<'a>,
        area: Option<&'a str>,
        filter: Option<&'a str>,
        options: CaptureOptions<'a>,
    ) -> Result<Self> {
        let explicit = options.to.map(|t| ctx.capture_layer(t)).transpose()?;
        if options.move_in_sync && (explicit.is_none() || area.is_none()) {
            return Err(crate::ui::wrong_use(
                "--move needs an area and --to: it moves entries that are already in sync into that layer",
            ));
        }
        check_area(area)?;
        Ok(CaptureRun {
            ctx,
            area,
            filter,
            options,
            explicit,
            offers_more: false,
        })
    }

    fn may_offer_more(&self) -> bool {
        let options = &self.options;
        self.ctx.interactive && !options.yes && !options.all && !options.move_in_sync
    }

    fn selected<'r>(&self, rows: &'r [Row]) -> Result<Vec<&'r Row>> {
        let moving = self.options.move_in_sync;
        let filter = self.filter.map(|f| super::home_short(self.ctx, f));
        let mut sel = selection(rows, Side::Mac, self.options.all, filter.as_deref());
        if self.options.all {
            sel = without_key_folders(sel, filter.as_deref());
        }
        if self.area.is_some() && !moving {
            sel.extend(rows.iter().filter(|r| r.status == Status::Unmanaged));
        }
        if moving {
            let doc = self.ctx.load_doc()?;
            let candidates = in_sync_here(rows);
            let origins = origins(self.ctx, &doc, &candidates);
            for (r, origin) in candidates.into_iter().zip(origins) {
                if origin.is_some() && origin != self.explicit {
                    sel.push(r);
                }
            }
        }
        Ok(sel)
    }

    fn needs_yes(&self, entries: usize) -> ui::Failure {
        let mut again = vec!["heimr capture".to_string()];
        again.extend(self.area.map(String::from));
        again.extend(self.filter.map(crate::output::shell_quote));
        if self.options.all {
            again.push("--all".into());
        }
        if let Some(to) = self.options.to {
            again.push(format!("--to {}", crate::output::shell_quote(to)));
        }
        if self.options.move_in_sync {
            again.push("--move".into());
        }
        again.push("--yes".into());
        ui::Failure {
            what: "Nothing written".into(),
            why: vec![format!(
                "heimr asks before writing into the repository and {}; --yes writes {}",
                ui::no_question(),
                if entries == 1 {
                    "this entry".to_string()
                } else {
                    format!("these {entries} entries")
                }
            )],
            commands: vec![again.join(" ")],
        }
    }

    fn explain_nothing(&self, rows: &[Row]) -> Result<()> {
        let all = self.options.all;
        let conflicts = count(rows, Status::Conflict);
        if conflicts > 0 && !all {
            ui::note(&format!(
                "{} in conflict",
                n(conflicts, "entry is", "entries are")
            ));
            capture_hints(
                &scope_words(self.area, self.filter),
                "takes this Mac's value for one of them",
                "takes this Mac's value for all of them",
            );
        }
        let first = count(rows, Status::New);
        if first > 0 && !all {
            let verb = if first == 1 { "is" } else { "are" };
            ui::note(&format!(
                "{} {verb} new in the repo and {verb} left out",
                n(first, "entry", "entries")
            ));
            capture_hints(
                &scope_words(self.area, self.filter),
                "records this Mac's side of one of them",
                "records this Mac's side of all of them",
            );
        }
        let unmanaged = count(rows, Status::Unmanaged);
        if unmanaged > 0 && self.area.is_none() {
            ui::hint(
                "heimr capture <area>",
                &format!(
                    "adds the {} only on this Mac to the repo",
                    n(unmanaged, "entry", "entries")
                ),
            );
        }
        match &self.explicit {
            Some(target) => self.move_hint(rows, target),
            None => Ok(()),
        }
    }

    fn move_hint(&self, rows: &[Row], target: &Layer) -> Result<()> {
        let doc = self.ctx.load_doc()?;
        let elsewhere = origins(self.ctx, &doc, &in_sync_here(rows))
            .into_iter()
            .filter(|o| o.is_some() && o.as_ref() != Some(target))
            .count();
        if elsewhere == 0 {
            return Ok(());
        }
        ui::note(&format!(
            "{} in sync but {} in another layer",
            n(elsewhere, "entry is", "entries are"),
            if elsewhere == 1 { "lives" } else { "live" },
        ));
        ui::hint(
            &format!(
                "heimr capture {} --to {} --move",
                self.area.unwrap_or("<area>"),
                self.options.to.unwrap_or("here")
            ),
            &format!(
                "moves {} into {}{}",
                if elsewhere == 1 { "it" } else { "them" },
                target.label(),
                match (target, self.area) {
                    (Layer::Machine(_), Some("packages")) =>
                        "; the other Macs no longer get what leaves the shared layer or a profile",
                    _ => "",
                }
            ),
        );
        Ok(())
    }

    fn choose<'r>(
        &mut self,
        doc: &toml_edit::DocumentMut,
        sel: Vec<&'r Row>,
    ) -> Result<Option<Targets<'r>>> {
        let ctx = self.ctx;
        let dests = destinations(ctx, doc, &sel, self.explicit.as_ref())?;
        let mut chosen = Targets { rows: sel, dests };
        let (yes, move_in_sync) = (self.options.yes, self.options.move_in_sync);
        if ctx.interactive && !yes && !move_in_sync && (chosen.rows.len() > 1 || self.offers_more) {
            match pick_targets(chosen)? {
                Some(kept) => chosen = kept,
                None => return Ok(None),
            }
        }
        let asks = ctx.interactive && ui::out().tty && !yes;
        if asks && move_in_sync {
            print_destinations(ctx, &chosen, |_| true);
            if !confirm_move(chosen.rows.len())? {
                return Ok(None);
            }
        } else if asks && self.explicit.is_none() && ctx.config.root.machine.len() > 1 {
            print_destinations(ctx, &chosen, |_| true);
            match ask_target()? {
                Choice::AsShown => {}
                Choice::Here => self.explicit = Some(Layer::Machine(ctx.machine.clone())),
                Choice::Shared => self.explicit = Some(Layer::Shared),
                Choice::Cancel => return Ok(None),
            }
            chosen.dests = destinations(ctx, doc, &chosen.rows, self.explicit.as_ref())?;
        }
        Ok(Some(chosen))
    }
}

fn in_sync_here(rows: &[Row]) -> Vec<&Row> {
    rows.iter()
        .filter(|r| r.status == Status::InSync && r.entry.mac.is_some())
        .collect()
}

fn capture_hints(scope: &str, one: &str, every: &str) {
    ui::hints(&[
        ("heimr capture <area> <entry>".to_string(), one.to_string()),
        (format!("heimr capture{scope} --all"), every.to_string()),
    ]);
}

fn section_added(ctx: &Ctx) {
    ui::mark(
        Mark::Ok,
        &format!(
            "added {section} to {CONFIG_FILE}",
            section = crate::tomlutil::machine_header(&ctx.machine)
        ),
    );
}

fn add_machine_section(ctx: &Ctx) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    if crate::repo::ensure_machine(&mut doc, &ctx.machine) {
        ctx.save_doc(&doc)?;
        section_added(ctx);
    }
    Ok(())
}

fn pick_targets(chosen: Targets) -> Result<Option<Targets>> {
    let target = |d: &Option<Layer>| d.as_ref().map(|l| l.label()).unwrap_or_default();
    let details: Vec<String> = chosen
        .rows
        .iter()
        .zip(&chosen.dests)
        .map(|(r, d)| format!("{}  {}", target(d), detail(r)))
        .collect();
    let start = vec![true; chosen.rows.len()];
    let picked = pick_rows("Capture which?", chosen.rows.clone(), &start, &|i, _| {
        details[i].clone()
    })?;
    Ok(match picked {
        Some(keep) if !keep.is_empty() => Some(Targets {
            rows: keep.iter().map(|i| chosen.rows[*i]).collect(),
            dests: keep.iter().map(|i| chosen.dests[*i].clone()).collect(),
        }),
        _ => None,
    })
}

fn confirm_move(entries: usize) -> Result<bool> {
    let what = if entries == 1 {
        "this entry".to_string()
    } else {
        format!("these {entries} entries")
    };
    ui::blank();
    Ok(ui::confirm(&format!("Move {what}?"), "no")?)
}

fn capture_areas(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    sel: &[&Row],
    explicit: Option<&Layer>,
) -> Result<Gathered> {
    let mut got = Gathered::default();
    for a in &areas::all() {
        let (own, rest): (Vec<&Row>, Vec<&Row>) = sel
            .iter()
            .copied()
            .filter(|r| r.entry.area() == a.kind())
            .partition(|r| explicit.is_none() && absent_first_contact(r));
        if own.is_empty() && rest.is_empty() {
            continue;
        }
        for (group, target) in [
            (own, Some(Layer::Machine(ctx.machine.clone()))),
            (rest, area_target(ctx, explicit, a.kind())?),
        ] {
            if group.is_empty() {
                continue;
            }
            let mine: Vec<&Entry> = group.iter().map(|r| &r.entry).collect();
            got.add(a.capture(ctx, doc, &mine, target.as_ref())?);
        }
    }
    Ok(got)
}

fn reloaded(ctx: &Ctx, doc: &mut toml_edit::DocumentMut) -> Result<crate::config::Config> {
    crate::tomlutil::keep_layer_headers(doc);
    let parsed = crate::config::Config::parse(&doc.to_string())
        .map_err(|e| e.context("the captured configuration would not load; nothing was saved"))?;
    let mut machines = parsed.machine_names();
    if machines.is_empty() {
        machines.push(ctx.machine.clone());
    }
    for m in &machines {
        parsed.desired_for(m).map_err(|e| {
            e.context(format!(
                "the captured configuration would not load for {m}; nothing was saved"
            ))
        })?;
    }
    Ok(parsed)
}

fn refuse_unasked(theirs: Vec<String>, own: Vec<String>) -> Result<()> {
    if theirs.is_empty() && own.is_empty() {
        return Ok(());
    }
    let whom = match (theirs.is_empty(), own.is_empty()) {
        (false, true) => "what other Macs get",
        (true, false) => "what this Mac gets",
        _ => "what this Mac and other Macs get",
    };
    let hint = if theirs.is_empty() {
        "Pick another layer with --to"
    } else {
        "Capture these entries with --to here, or pick another layer with --to"
    };
    let mut all = theirs;
    all.extend(own);
    bail!(
        "this capture would change {whom} in a way nobody asked for; nothing was saved:\n  {}\n{hint}",
        all.join("\n  ")
    );
}

fn lost_copies(ctx: &Ctx, state: &State, id: &str, got: &Gathered) -> Vec<String> {
    let decides = copies::deciding(ctx, id).map(|c| c.layer);
    let mut lost = Vec::new();
    for layer in ctx.chain() {
        let file = format!("{}/{id}", copies::layer_rel(ctx, &layer));
        let copy = copies::copy_in(ctx, &layer, id);
        let written = got.writes.iter().any(|(at, _)| *at == file);
        let goes = got.drops.contains(&file) || written && decides.as_ref() != Some(&layer);
        if goes && copy.link.is_none() && only_copy::only_there(ctx, state, id, &copy) {
            lost.push(file);
        }
    }
    lost
}

fn refuse_lost_copies(ctx: &Ctx, state: &State, chosen: &Targets, got: &Gathered) -> Result<()> {
    let mut lost = Vec::new();
    for r in &chosen.rows {
        if let EntryId::File(id) = &r.entry.id {
            lost.extend(lost_copies(ctx, state, id, got));
        }
    }
    if lost.is_empty() {
        return Ok(());
    }
    bail!(
        "this capture would replace or remove what only the repository folder has, in {}; nothing was saved; {}, then run the command again",
        lost.join(", "),
        only_copy::way_out(ctx)
    );
}

fn write_files(ctx: &Ctx, got: &Gathered) -> Result<()> {
    for (rel, _) in &got.writes {
        if !crate::ctx::safe_rel(rel) {
            bail!("{rel:?} is not a path inside the repository; nothing was saved");
        }
        if let Some(link) = crate::copies::repo_link(ctx, rel) {
            bail!(
                "{} is a symbolic link inside the repository, and heimr writes nothing through it; nothing was saved",
                link.display()
            );
        }
    }
    for (rel, bytes) in &got.writes {
        ctx.sys
            .write(&ctx.repo.join(rel), bytes, got.modes.get(rel).copied())
            .map_err(|e| e.context(format!("{CONFIG_FILE} was not saved")))?;
    }
    Ok(())
}

fn remove_dropped(ctx: &Ctx, parsed: &crate::config::Config, got: &Gathered) -> Result<()> {
    let referenced = referenced_files(parsed);
    let written: HashSet<String> = got.writes.iter().map(|(w, _)| areas::norm_rel(w)).collect();
    for rel in &got.drops {
        let rel = areas::norm_rel(rel);
        if !crate::ctx::safe_rel(&rel) || referenced.contains(&rel) || written.contains(&rel) {
            continue;
        }
        match crate::copies::repo_link(ctx, &rel) {
            Some(link) => ui::warn(&format!(
                "{rel} stays, because {} is a symbolic link and heimr removes nothing through it",
                link.display()
            )),
            None => {
                ctx.sys.remove(&ctx.repo.join(&rel))?;
            }
        }
    }
    Ok(())
}

fn referenced_files(parsed: &crate::config::Config) -> HashSet<String> {
    let mut referenced: HashSet<String> = HashSet::new();
    for (_, layer) in parsed.all_layers() {
        referenced.extend(layer.terminal.iter().map(|t| areas::norm_rel(&t.plist)));
        referenced.extend(layer.defaults_whole.values().map(|r| areas::norm_rel(r)));
        referenced.extend(
            layer
                .wallpaper
                .iter()
                .filter(|w| w.source == "file")
                .filter_map(|w| w.path.as_deref())
                .map(areas::norm_rel),
        );
    }
    referenced
}

fn finish(
    ctx: &Ctx,
    state: &mut State,
    chosen: &Targets,
    got: &Gathered,
    added_section: bool,
) -> Result<i32> {
    print_destinations(ctx, chosen, |r| got.keys.contains(&r.entry.key()));
    for r in &chosen.rows {
        if got.keys.contains(&r.entry.key()) && matches!(r.entry.mac, Some(Val::Manual(_))) {
            state.set(&r.entry.key(), r.entry.mac_canon());
        }
    }
    state.save(ctx.sys)?;
    for note in &got.notes {
        ui::note(note);
    }
    let missed = chosen
        .rows
        .iter()
        .filter(|r| !got.keys.contains(&r.entry.key()) && !got.left_out.contains(&r.entry.key()))
        .filter(|r| r.entry.mac.as_ref().is_some_and(|m| *m != Val::Absent))
        .count();
    if missed > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} written to {}; {} could not be captured, the notes above say why.",
                n(got.keys.len(), "entry", "entries"),
                ui::tilde(&ctx.home, &ctx.repo),
                n(missed, "entry", "entries")
            ),
        );
        return Ok(1);
    }
    if got.keys.is_empty() {
        let unchanged = if added_section {
            format!(
                "Nothing was captured; only {section} was added to {CONFIG_FILE}.",
                section = crate::tomlutil::machine_header(&ctx.machine)
            )
        } else {
            format!("Nothing was captured; {CONFIG_FILE} is unchanged.")
        };
        ui::done(Mark::Skip, &unchanged);
        return Ok(0);
    }
    ui::blank();
    ui::hints(&[
        ("git diff".to_string(), "shows what changed".to_string()),
        ("heimr commit".to_string(), "commits it".to_string()),
    ]);
    ui::done(
        Mark::Ok,
        &format!(
            "{} written to {}.",
            n(got.keys.len(), "entry", "entries"),
            ui::tilde(&ctx.home, &ctx.repo)
        ),
    );
    Ok(0)
}

fn in_key_folder(r: &Row) -> bool {
    r.status == Status::New
        && matches!(&r.entry.id, EntryId::File(rel) if crate::areas::files::in_key_folder(rel))
}

fn without_key_folders<'r>(sel: Vec<&'r Row>, filter: Option<&str>) -> Vec<&'r Row> {
    let named = |r: &Row| filter.is_some_and(|f| names_entry(&r.entry, f));
    let (kept, held): (Vec<&Row>, Vec<&Row>) =
        sel.into_iter().partition(|r| !in_key_folder(r) || named(r));
    for r in held {
        ui::note(&format!(
            "{} is new in the repo and lies in a folder for keys and logins, so --all leaves it out; `heimr capture {}` takes it on its own",
            r.entry.label,
            crate::output::shell_quote(&r.entry.label)
        ));
    }
    kept
}
