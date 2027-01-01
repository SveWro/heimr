use super::*;
use crate::copies::{self, Copy};
use crate::names::{self, Group};
use crate::only_copy;
use crate::secrets::question::{while_text_is, Text};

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
    only_new: bool,
}

impl Gathered {
    fn brings_only_new_files(&self, ctx: &Ctx, doc: &toml_edit::DocumentMut) -> bool {
        let written: Vec<&str> = self.writes.iter().map(|(rel, _)| rel.as_str()).collect();
        let new = |rel: &&str| !ctx.sys.exists(&ctx.repo.join(rel));
        let new = || {
            crate::last_commit::has_none(ctx, &written).unwrap_or_else(|| written.iter().all(new))
        };
        let same = ctx
            .load_doc()
            .is_ok_and(|now| now.to_string() == doc.to_string());
        same && self.drops.is_empty() && !written.is_empty() && new()
    }

    fn add(&mut self, done: areas::Done) {
        self.keys.extend(done.keys);
        self.left_out.extend(done.left_out);
        self.notes.extend(done.notes);
        self.drops.extend(done.drop_files);
        self.writes.extend(done.writes);
        self.modes.extend(done.modes);
        self.placed.extend(done.placed);
    }

    fn print_notes(&self, all_taken: bool) {
        for text in &self.notes {
            if all_taken && self.left_out.is_empty() {
                ui::note(text);
            } else {
                ui::left_out_note(text);
            }
        }
    }

    fn copies(&self) -> impl Iterator<Item = &str> {
        let written = self.writes.iter().map(|(rel, _)| rel);
        written.chain(&self.drops).map(String::as_str)
    }
}

fn home_file(ctx: &Ctx, layer: &Layer, at: &str) -> Option<String> {
    let dir = copies::layer_rel(ctx, layer);
    let rel = at.strip_prefix(&dir)?.strip_prefix('/')?;
    Some(rel.to_string())
}

fn raise_for_captured(
    doc: &mut toml_edit::DocumentMut,
    rows: &[&Row],
    taken: &HashSet<String>,
) -> Result<Option<String>> {
    let values = rows
        .iter()
        .filter_map(|r| match (&r.entry.id, &r.entry.mac) {
            (EntryId::Default { .. } | EntryId::AppValue { .. }, Some(Val::Plist(v))) => {
                taken.contains(&r.entry.key()).then_some(v)
            }
            _ => None,
        });
    secrets::commands::raise_for_values(doc, values)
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
        let listed = matches!(r.entry.area(), AreaKind::Packages | AreaKind::Services);
        if !(moving && listed) {
            theirs.extend(look.for_others(r, dest.as_ref()));
        }
        own.extend(look.for_here(r));
    }
    (theirs, own)
}

fn shown_value(ctx: &Ctx, v: &Option<String>) -> String {
    match v.as_deref() {
        None => "nothing".to_string(),
        Some(areas::ABSENT) => "a reset".to_string(),
        Some(s) => Veil::over(ctx).text(s),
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
                    "{}: {m} would get {} instead of {}, and this Mac would get {}{}",
                    r.entry.label,
                    shown_value(self.ctx, &after),
                    shown_value(self.ctx, &before),
                    shown_value(self.ctx, &mine),
                    other_login(&before, &after)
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
                "{}: this Mac would get {} instead of {}{}",
                r.entry.label,
                shown_value(self.ctx, &mine),
                shown_value(self.ctx, &had),
                other_login(&had, &mine)
            )
        })
    }
}

fn other_login(before: &Option<String>, after: &Option<String>) -> String {
    let (Some(before), Some(after)) = (before, after) else {
        return String::new();
    };
    crate::agent::login_suffix(before, after)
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

fn empties_a_domain(r: &Row) -> bool {
    let keys = |v| areas::defaults::whole_keys(v).map(plist::Dictionary::len);
    matches!(r.entry.id, EntryId::Domain(_))
        && keys(&r.entry.mac) == Some(0)
        && keys(&r.entry.repo).is_some_and(|n| n > 0)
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

fn print_destinations(ctx: &Ctx, chosen: &Targets) {
    print_targets(chosen, |_, dest| Some(target_cell(ctx, dest)));
}

fn print_targets(chosen: &Targets, cell: impl Fn(&Row, Option<&Layer>) -> Option<String>) {
    let mut table = ui::Table::new(&["area", "entry", "target"]);
    for (r, d) in chosen.rows.iter().zip(&chosen.dests) {
        if let Some(target) = cell(r, d.as_ref()) {
            table.row(vec![
                r.entry.area().to_string(),
                ui::truncate(&r.entry.label, 48),
                target,
            ]);
        }
    }
    ui::table(&table);
}

fn print_written(ctx: &Ctx, chosen: &Targets, got: &Gathered) {
    print_targets(chosen, |r, dest| {
        let key = r.entry.key();
        if !got.keys.contains(&key) {
            return None;
        }
        let mode = got.placed.get(&key).filter(|l| Some(*l) != dest);
        Some(match mode {
            None => target_cell(ctx, dest),
            Some(l) if same_content(r) => target_cell(ctx, Some(l)),
            Some(l) => format!("{}, mode in {}", target_cell(ctx, dest), l.label()),
        })
    });
}

fn same_content(r: &Row) -> bool {
    match (&r.entry.repo, &r.entry.mac) {
        (Some(Val::Hash(repo)), Some(Val::Hash(mac))) => {
            repo.split(' ').next() == mac.split(' ').next()
        }
        _ => false,
    }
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
    let wants_section = run.makes_a_section(ctx)?;
    let mut rows = collect(ctx, state, area, filter)?;
    remember_before_capture(&rows, state);
    run.note_empty_domains(&rows);
    let named = run.names_an_entry();
    if named
        || run.starts_a_section(&rows)
        || (run.may_offer_more() && run.selected(&rows)?.is_empty())
    {
        let more = super::undeclared(ctx, &rows, area, filter);
        run.offers_more = !named || !more.is_empty();
        rows.extend(more);
    }
    let sel = run.selected(&rows)?;
    if sel.is_empty() {
        state.save(ctx.sys)?;
        if wants_section {
            add_machine_section(ctx)?;
        }
        run.explain_nothing(&rows)?;
        if run.offers_more && !rows.is_empty() && rows.iter().all(unreadable) {
            note_unreadable(&rows);
            ui::done(
                Mark::Warn,
                "Nothing captured, because heimr could not read what this Mac has.",
            );
            return Ok(1);
        }
        note_unreadable(&rows);
        nothing(ctx, &rows, area, filter, "Nothing to capture.");
        return Ok(left_unread(rows.iter().any(damaged).into()));
    }
    if options.asks_first && !options.yes && !(ctx.interactive && ui::out().tty) {
        state.save(ctx.sys)?;
        ui::failure(&run.needs_yes(&sel));
        return Ok(2);
    }
    let mut doc = ctx.load_doc()?;
    let added_section = wants_section && crate::repo::ensure_machine(&mut doc, &ctx.machine);
    let copies = run.copies_before(&doc, &sel);
    let Some(chosen) = run.choose(&doc, sel)? else {
        state.save(ctx.sys)?;
        ui::done(Mark::Skip, "Nothing written.");
        return Ok(2);
    };
    ctx.refuse_if_edited()?;
    let mut got = run.take(&mut doc, &chosen.rows)?;
    got.only_new = got.brings_only_new_files(ctx, &doc);
    let parsed = reloaded(ctx, &mut doc)?;
    let (theirs, own) = unasked_changes(ctx, &parsed, &chosen, &got, options.move_in_sync);
    refuse_unasked(theirs, own)?;
    refuse_clashes(ctx, &doc, &chosen)?;
    refuse_linked_copies(ctx, &got)?;
    refuse_lost_copies(ctx, state, &chosen, &got)?;
    write_files(ctx, &got, copies.as_ref())?;
    save_with_section(ctx, &doc, added_section)?;
    remove_dropped(ctx, &parsed, &got)?;
    finish(ctx, state, &chosen, &got, added_section).map(left_unread)
}

fn damaged(r: &Row) -> bool {
    matches!(
        r.entry.unreadable,
        Some(Unreadable::Repo | Unreadable::Unmerged)
    )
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

    fn starts_a_section(&self, rows: &[Row]) -> bool {
        let options = &self.options;
        let hidden = self.area == Some(AreaKind::DefaultApps.name()) && rows.is_empty();
        hidden && self.filter.is_none() && options.all && !options.move_in_sync
    }

    fn may_offer_more(&self) -> bool {
        let options = &self.options;
        self.ctx.interactive && !options.yes && !options.all && !options.move_in_sync
    }

    fn leaves_out(&self, r: &Row) -> bool {
        self.explicit.is_none() && empties_a_domain(r)
    }

    fn note_empty_domains(&self, rows: &[Row]) {
        let ctx = self.ctx;
        let filter = self.filter.map(|f| super::home_short(ctx, f));
        let named = |r: &Row| filter.as_deref().is_some_and(|f| names_entry(&r.entry, f));
        for r in rows {
            let EntryId::Domain(domain) = &r.entry.id else {
                continue;
            };
            let name = crate::output::shell_quote(domain);
            let file = ctx.desired.defaults_whole.get(domain);
            let empty = areas::defaults::whole_keys(&r.entry.mac).is_some_and(|d| d.is_empty());
            let missing = file.filter(|f| !ctx.sys.exists(&ctx.repo.join(f)));
            if let Some(file) = missing.filter(|_| empty) {
                ui::left_out_note(&format!(
                    "{}. {file} is still missing, and heimr apply does nothing until it is there; run `heimr capture defaults {name}` again later, or remove the line from [defaults_whole]",
                    crate::edit::unknown_domain_note(ctx, domain)
                ));
            } else if self.leaves_out(r) && takes(r, Side::Mac, self.options.all || named(r)) {
                ui::left_out_note(&format!(
                    "{domain} has no settings on this Mac, so its file in the repo remains unchanged; `heimr apply defaults {name}` brings the settings here, and `heimr capture defaults {name} --to here` records that this Mac has none"
                ));
            }
        }
    }

    fn makes_a_section(&self, ctx: &Ctx) -> Result<bool> {
        let made = self.explicit.as_ref() == Some(&Layer::Machine(ctx.machine.clone()))
            && crate::repo::ensure_machine(&mut ctx.load_doc()?, &ctx.machine);
        if made {
            names::refuse_unusable(&ctx.config, Group::Machine, &ctx.machine, None)?;
        }
        Ok(made)
    }

    fn names_an_entry(&self) -> bool {
        self.filter.is_some()
            && self.area != Some(AreaKind::Wallpaper.name())
            && !self.options.move_in_sync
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
        sel.retain(|r| !self.leaves_out(r));
        Ok(sel)
    }

    fn to_layer(&self) -> String {
        self.options
            .to
            .map(|to| format!(" --to {}", crate::output::shell_quote(to)))
            .unwrap_or_default()
    }

    fn again(&self) -> [String; 2] {
        [scope_words(self.area, self.filter), self.to_layer()]
    }

    fn needs_yes(&self, sel: &[&Row]) -> ui::Failure {
        let private = sel.iter().filter(|r| waits_for_a_person(self.ctx, r));
        let private = private.count();
        let entries = sel.len() - private;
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
        let mut why = Vec::new();
        if private > 0 {
            why.push(format!(
                "{} with references, and heimr reads the values only while a user is at the terminal",
                n(private, "entry is a file", "entries are files")
            ));
        }
        if entries > 0 {
            again.push("--yes".into());
            why.push(format!(
                "heimr asks before writing into the repository and {}; --yes writes {}",
                ui::no_question(),
                match (entries, private) {
                    (1, 0) => "this entry".to_string(),
                    (1, _) => "the other entry".to_string(),
                    (_, 0) => format!("these {entries} entries"),
                    _ => format!("the other {entries} entries"),
                }
            ));
        }
        ui::Failure {
            what: "Nothing written".into(),
            why,
            commands: vec![again.join(" ")],
        }
    }

    fn explain_nothing(&self, rows: &[Row]) -> Result<()> {
        let all = self.options.all;
        let open = |status: Status| {
            rows.iter()
                .filter(|r| r.status == status && !self.leaves_out(r))
                .count()
        };
        let conflicts = open(Status::Conflict);
        if conflicts > 0 && !all {
            ui::left_out_note(&format!(
                "{} in conflict",
                n(conflicts, "entry is", "entries are")
            ));
            capture_hints(
                &self.again(),
                "takes this Mac's value for one of them",
                "takes this Mac's value for all of them",
            );
        }
        let first = open(Status::New);
        if first > 0 && !all {
            let verb = if first == 1 { "is" } else { "are" };
            ui::left_out_note(&format!(
                "{} {verb} new in the repo and {verb} left out",
                n(first, "entry", "entries")
            ));
            capture_hints(
                &self.again(),
                "records this Mac's side of one of them",
                "records this Mac's side of all of them",
            );
        }
        let unmanaged = count(rows, Status::Unmanaged);
        if unmanaged > 0 && self.area.is_none() {
            ui::hint(
                &format!("heimr capture <area>{}", self.to_layer()),
                &format!(
                    "adds the {} only on this Mac to the repo",
                    n(unmanaged, "entry", "entries")
                ),
            );
        }
        note_unseen_services(self.ctx, self.area, self.filter);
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
                "heimr capture{}{} --move",
                scope_words(self.area.or(Some("<area>")), self.filter),
                self.to_layer()
            ),
            &format!(
                "moves {} into {}{}",
                if elsewhere == 1 { "it" } else { "them" },
                target.label(),
                match (target, self.area) {
                    (Layer::Machine(_), Some("packages" | "services")) =>
                        "; the other Macs no longer receive what leaves the shared layer or a profile",
                    _ => "",
                }
            ),
        );
        Ok(())
    }

    fn take(&self, doc: &mut toml_edit::DocumentMut, rows: &[&Row]) -> Result<Gathered> {
        let text = Text::wanted((self.options.allow_text, self.options.yes));
        let mut got = while_text_is(self.ctx, text, || {
            capture_areas(self.ctx, doc, rows, self.explicit.as_ref())
        })?;
        got.notes.extend(raise_for_captured(doc, rows, &got.keys)?);
        for (at, data) in &got.writes {
            let below = |layer| home_file(self.ctx, &layer, at);
            if let Some(rel) = self.ctx.own_chain().into_iter().find_map(below) {
                let raised = secrets::commands::raise_for_login(doc, &rel, data)?;
                got.notes.extend(raised);
            }
        }
        Ok(got)
    }

    fn asks_for_a_layer(&self) -> bool {
        self.explicit.is_none() && self.ctx.config.root.machine.len() > 1
    }

    fn copies_before(&self, doc: &toml_edit::DocumentMut, sel: &[&Row]) -> Option<Copies> {
        let ctx = self.ctx;
        if !ctx.interactive || self.options.yes {
            return None;
        }
        let stored: Vec<&Row> = sel.iter().copied().filter(|r| has_a_copy(r)).collect();
        let mut layers = vec![self.explicit.clone()];
        if self.asks_for_a_layer() {
            layers.push(Some(Layer::Machine(ctx.machine.clone())));
            layers.push(Some(Layer::Shared));
        }
        let mut copies = Copies::default();
        for layer in &layers {
            let run = || capture_areas(ctx, &mut doc.clone(), &stored, layer.as_ref());
            let Ok(got) = while_text_is(ctx, Text::Rehearsed, run) else {
                copies.incomplete = true;
                continue;
            };
            for rel in got.copies() {
                copies.seen.insert(rel.to_string(), copy_now(ctx, rel));
            }
        }
        Some(copies)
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
            match pick_targets(ctx, chosen)? {
                Some(kept) => chosen = kept,
                None => return Ok(None),
            }
        }
        let asks = ctx.interactive && ui::out().tty && !yes;
        if asks && move_in_sync {
            print_destinations(ctx, &chosen);
            if !confirm_move(chosen.rows.len())? {
                return Ok(None);
            }
        } else if asks && self.asks_for_a_layer() {
            print_destinations(ctx, &chosen);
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

fn waits_for_a_person(ctx: &Ctx, r: &Row) -> bool {
    let EntryId::File(rel) = &r.entry.id else {
        return false;
    };
    !same_content(r) && r.entry.mac.is_some() && secrets::waits_for_a_person(ctx, rel)
}

fn in_sync_here(rows: &[Row]) -> Vec<&Row> {
    rows.iter().filter(|r| r.status == Status::InSync).collect()
}

fn capture_hints([scope, to]: &[String; 2], one: &str, every: &str) {
    ui::hints(&[
        (format!("heimr capture <area> <entry>{to}"), one.to_string()),
        (format!("heimr capture{scope} --all{to}"), every.to_string()),
    ]);
}

fn git_command(ctx: &Ctx, look: &str) -> String {
    let repo = ctx.sys.resolve(&ctx.repo);
    let inside = std::env::current_dir().is_ok_and(|dir| ctx.sys.resolve(&dir).starts_with(&repo));
    if inside {
        return format!("git {look}");
    }
    let shown = ui::tilde(&ctx.home, &ctx.repo);
    format!("git -C {} {look}", files::quoted_home(&shown))
}

fn section_added(ctx: &Ctx) {
    if ctx
        .sys
        .computer_name()
        .is_ok_and(|name| name == ctx.machine)
    {
        crate::machines::renames::note_set_up(ctx.sys, (&ctx.repo, &ctx.state_path), &ctx.machine);
    }
    ui::mark(
        Mark::Ok,
        &format!(
            "added {section} to {CONFIG_FILE}",
            section = crate::tomlutil::machine_header(&ctx.machine)
        ),
    );
    let left = crate::machines::agent_left_behind(ctx);
    for command in left.map_or(Vec::new(), |left| left.commands) {
        let gives = "gives the agent on this Mac that name too; it sends no report before that";
        ui::hint(&command, gives);
    }
}

fn save_with_section(ctx: &Ctx, doc: &toml_edit::DocumentMut, added: bool) -> Result<()> {
    ctx.save_doc(doc)?;
    if added {
        section_added(ctx);
    }
    Ok(())
}

fn add_machine_section(ctx: &Ctx) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    if crate::repo::ensure_machine(&mut doc, &ctx.machine) {
        ctx.save_doc(&doc)?;
        section_added(ctx);
    }
    Ok(())
}

fn pick_targets<'t>(ctx: &Ctx, chosen: Targets<'t>) -> Result<Option<Targets<'t>>> {
    let target = |d: &Option<Layer>| d.as_ref().map(|l| l.label()).unwrap_or_default();
    let veil = Veil::over(ctx);
    let details: Vec<String> = chosen
        .rows
        .iter()
        .zip(&chosen.dests)
        .map(|(r, d)| format!("{}  {}", target(d), detail(&veil, r)))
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

fn stays_here(ctx: &Ctx, r: &Row) -> Option<String> {
    let plist = |v: &Option<Val>| match v {
        Some(Val::Plist(v)) => Some(v.clone()),
        Some(Val::List(l)) => {
            let list = l.iter().cloned().map(plist::Value::String);
            Some(plist::Value::Array(list.collect()))
        }
        _ => None,
    };
    let mac = plist(&r.entry.mac).filter(|_| r.entry.area() != AreaKind::Files)?;
    let known = plist(&r.entry.repo);
    let why = secrets::left_here(ctx, &mac, known.as_ref())?;
    Some(format!("{} {why}", r.entry.label))
}

fn capture_areas(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    sel: &[&Row],
    explicit: Option<&Layer>,
) -> Result<Gathered> {
    let mut got = Gathered::default();
    let mut free: Vec<&Row> = Vec::new();
    for r in sel {
        match stays_here(ctx, r) {
            Some(why) => got.notes.push(why),
            None => free.push(r),
        }
    }
    for a in &areas::all() {
        let (own, rest): (Vec<&Row>, Vec<&Row>) = free
            .iter()
            .copied()
            .filter(|r| r.entry.area() == a.kind())
            .partition(|r| explicit.is_none() && absent_first_contact(r));
        if own.is_empty() && rest.is_empty() {
            continue;
        }
        if a.kind() == AreaKind::Terminal && !own.is_empty() && !rest.is_empty() {
            capture_terminal(ctx, doc, a.as_ref(), (&own, &rest), &mut got)?;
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

fn capture_terminal(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    area: &dyn areas::Area,
    (own, rest): (&[&Row], &[&Row]),
    got: &mut Gathered,
) -> Result<()> {
    let entries = |rows: &[&Row]| -> Vec<Entry> { rows.iter().map(|r| r.entry.clone()).collect() };
    let (own, rest) = (entries(own), entries(rest));
    let target = area_target(ctx, None, area.kind())?;
    got.add(area.capture(ctx, doc, &rest.iter().collect::<Vec<_>>(), target.as_ref())?);
    let here = Layer::Machine(ctx.machine.clone());
    let all: Vec<&Entry> = own.iter().chain(&rest).collect();
    let mut done = area.capture(ctx, doc, &all, Some(&here))?;
    done.keys.retain(|k| !rest.iter().any(|e| e.key() == *k));
    got.add(done);
    Ok(())
}

fn reloaded(ctx: &Ctx, doc: &mut toml_edit::DocumentMut) -> Result<crate::config::Config> {
    crate::tomlutil::keep_layer_headers(doc);
    let parsed = ctx
        .config
        .beside(&doc.to_string())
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
        (false, true) => "what other Macs receive",
        (true, false) => "what this Mac receives",
        _ => "what this Mac and other Macs receive",
    };
    let hint = if theirs.is_empty() {
        "Pick another layer with --to"
    } else {
        "Capture these entries with --to here, or select another layer with --to"
    };
    let mut all = theirs;
    all.extend(own);
    bail!(
        "this capture would change {whom} in a way that was not requested; nothing was saved:\n  {}\n{hint}",
        all.join("\n  ")
    );
}

fn refuse_clashes(ctx: &Ctx, doc: &toml_edit::DocumentMut, chosen: &Targets) -> Result<()> {
    let refused = crate::clashes::refuse_new(ctx, doc);
    let areas: HashSet<&str> = chosen.rows.iter().map(|r| r.entry.area().name()).collect();
    let area = match Vec::from_iter(areas)[..] {
        [area] => area,
        _ => "<area>",
    };
    if chosen.rows.len() < 2 {
        return refused;
    }
    refused.map_err(|e| {
        ui::wrong_use(format!(
            "{e}\n`heimr capture {area} <entry>` captures the other entries one by one"
        ))
    })
}

#[derive(Default)]
struct Copies {
    seen: HashMap<String, Option<Vec<u8>>>,
    incomplete: bool,
}

fn has_a_copy(r: &Row) -> bool {
    matches!(
        r.entry.id,
        EntryId::Domain(_)
            | EntryId::File(_)
            | EntryId::TerminalProfile(_)
            | EntryId::TerminalKey(_)
            | EntryId::Wallpaper
    )
}

fn copy_now(ctx: &Ctx, rel: &str) -> Option<Vec<u8>> {
    ctx.sys.read(&ctx.repo.join(rel)).ok().flatten()
}

fn refuse_changed_copies(ctx: &Ctx, got: &Gathered, before: &Copies) -> Result<()> {
    for rel in got.copies().filter(|rel| crate::ctx::safe_rel(rel)) {
        let now = copy_now(ctx, rel);
        let had = match before.seen.get(rel) {
            None if before.incomplete => continue,
            had => had.and_then(|b| b.as_ref()),
        };
        let same = |(at, bytes): &(String, Vec<u8>)| at == rel && Some(bytes) == now.as_ref();
        if had != now.as_ref() && !got.writes.iter().any(same) {
            bail!("{rel} changed while this command was running, so heimr wrote nothing; run the command again");
        }
    }
    Ok(())
}

fn lost_copies(ctx: &Ctx, state: &State, id: &str, got: &Gathered) -> Vec<Copy> {
    let undone = state.taken_back(&EntryId::File(id.to_string()).key());
    let decides = copies::deciding(ctx, id).map(|c| c.layer);
    let decides = decides.filter(|_| undone.is_none());
    let mut lost = Vec::new();
    for layer in ctx.own_chain() {
        let rel = format!("{}/{id}", copies::layer_rel(ctx, &layer));
        let copy = copies::copy_in(ctx, &layer, id);
        let Some(held) = copy_now(ctx, &rel).filter(|_| copy.link.is_none()) else {
            continue;
        };
        let mut writes = got.writes.iter();
        let replaced = writes.any(|(at, bytes)| *at == rel && *bytes != held);
        let goes = replaced && decides.as_ref() != Some(&layer) || got.drops.contains(&rel);
        if goes && !only_copy::came_from_here(state, id, &held) {
            lost.push(copy);
        }
    }
    lost
}

fn refuse_lost_copies(ctx: &Ctx, state: &State, chosen: &Targets, got: &Gathered) -> Result<()> {
    let mut lost: Vec<(&str, Copy)> = Vec::new();
    for r in &chosen.rows {
        if let EntryId::File(id) = &r.entry.id {
            let copies = lost_copies(ctx, state, id, got).into_iter();
            lost.extend(copies.map(|copy| (id.as_str(), copy)));
        }
    }
    let only = only_copy::look(ctx, lost.iter().map(|(id, copy)| (*id, copy)));
    if only.none() {
        return Ok(());
    }
    bail!(
        "this capture would replace or remove what only the repository folder has, in {}; nothing was saved; {}, then run the command again",
        only.named(),
        only.way_out()
    );
}

fn write_files(ctx: &Ctx, got: &Gathered, before: Option<&Copies>) -> Result<()> {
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
    if let Some(before) = before {
        refuse_changed_copies(ctx, got, before)?;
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
    let mut gone: Vec<Copy> = Vec::new();
    for rel in &got.drops {
        let rel = areas::norm_rel(rel);
        if !crate::ctx::safe_rel(&rel) || referenced.contains(&rel) || written.contains(&rel) {
            continue;
        }
        match crate::copies::repo_link(ctx, &rel) {
            Some(link) => ui::warn(&format!(
                "{rel} remains, because {} is a symbolic link and heimr removes nothing through it",
                link.display()
            )),
            None => {
                ctx.sys.remove(&ctx.repo.join(&rel))?;
                gone.extend(own_copy(ctx, &rel).map(|(_, copy)| copy));
            }
        }
    }
    copies::clear_folders(ctx, gone.iter());
    Ok(())
}

fn own_copy(ctx: &Ctx, rel: &str) -> Option<(String, Copy)> {
    ctx.own_chain().iter().find_map(|layer| {
        let dir = areas::norm_rel(&copies::layer_rel(ctx, layer));
        let id = rel.strip_prefix(&dir)?.strip_prefix('/')?;
        Some((id.to_string(), copies::copy_in(ctx, layer, id)))
    })
}

fn refuse_linked_copies(ctx: &Ctx, got: &Gathered) -> Result<()> {
    let dropped = got.drops.iter().map(|rel| areas::norm_rel(rel));
    for (id, copy) in dropped.filter_map(|rel| own_copy(ctx, &rel)) {
        let stored = std::iter::once((id.as_str(), &copy));
        if let Some(refused) = only_copy::linked(ctx, &id, stored) {
            let command = refused.commands.first().map(|c| format!("`{c}`"));
            let why = refused.why.join("; ");
            let why = why.replace("the command below", &command.unwrap_or_default());
            bail!("~/{id} was not captured, and nothing was saved; {why}");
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

fn remember(ctx: &Ctx, state: &mut State, chosen: &Targets, got: &Gathered) {
    for r in &chosen.rows {
        let key = r.entry.key();
        if !got.keys.contains(&key) {
            continue;
        }
        if let Some(canon) = areas::files::settled(ctx, &r.entry) {
            state.mark_captured(&key, canon);
        } else if matches!(r.entry.mac, Some(Val::Manual(_))) {
            state.set(&key, r.entry.mac_canon());
        } else {
            state.mark_captured(&key, r.entry.mac_canon());
        }
        if let (EntryId::File(_), Some(now)) = (&r.entry.id, state.captured(&key)) {
            state.mark_copied(&key, now.to_string());
        }
    }
}

fn finish(
    ctx: &Ctx,
    state: &mut State,
    chosen: &Targets,
    got: &Gathered,
    added_section: bool,
) -> Result<i32> {
    print_written(ctx, chosen, got);
    remember(ctx, state, chosen, got);
    state.save(ctx.sys)?;
    let missed = chosen
        .rows
        .iter()
        .filter(|r| !got.keys.contains(&r.entry.key()) && !got.left_out.contains(&r.entry.key()))
        .filter(|r| r.entry.mac.as_ref().is_some_and(|m| *m != Val::Absent))
        .count();
    got.print_notes(missed == 0);
    if missed > 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} written to {}; {} could not be captured, the notes above show the reason.",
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
    let (look, shows) = match got.only_new {
        true => ("status", "lists the new files"),
        false => ("diff", "shows what changed"),
    };
    ui::hints(&[
        (git_command(ctx, look), shows.to_string()),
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
        ui::left_out_note(&format!(
            "{} is new in the repo and lies in a folder for keys and logins, so --all leaves it out; `heimr capture {}` takes it on its own",
            r.entry.label,
            crate::output::shell_quote(&r.entry.label)
        ));
    }
    kept
}
