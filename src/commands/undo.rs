use super::*;
use crate::agent::{local_time, LastRun};
use crate::areas::services::ServiceKind;
use crate::areas::{Done, PutBack};
use crate::copies;
use crate::journal::{self, Before, Begun, Change, Look, Recorded};
use crate::only_copy;
use crate::precedence::other_names_known;
use crate::prune::{self, Leaving, PruneOptions};
use plist::Value;

#[derive(Clone, Copy, Debug, Default)]
pub struct UndoOptions {
    pub packages: bool,
    pub yes: bool,
    pub name_run: bool,
}

impl UndoOptions {
    pub fn packages(self, packages: bool) -> Self {
        UndoOptions { packages, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        UndoOptions { yes, ..self }
    }

    pub fn name_run(self, name_run: bool) -> Self {
        UndoOptions { name_run, ..self }
    }
}

enum Standing {
    Ready,
    Package(String),
    Already,
    Unfinished,
    Gone,
    Left(String),
}

fn ready_unless(refused: Option<String>) -> Standing {
    refused.map_or(Standing::Ready, Standing::Left)
}

struct Item {
    at: usize,
    put: PutBack,
    now: Option<Value>,
    standing: Standing,
}

impl Item {
    fn goes(&self) -> bool {
        matches!(
            self.standing,
            Standing::Ready | Standing::Package(_) | Standing::Unfinished
        )
    }

    fn unfinished(&self) -> bool {
        matches!(self.standing, Standing::Unfinished)
    }

    fn settled(&self) -> bool {
        matches!(self.standing, Standing::Already | Standing::Gone) || self.unfinished()
    }

    fn left(&self) -> Option<&str> {
        match &self.standing {
            Standing::Left(why) => Some(why),
            Standing::Gone => Some("not installed any more"),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Scoped {
    items: Vec<Item>,
    aside: usize,
}

type Staying = fn(&Ctx, &[&PutBack]) -> Vec<Option<String>>;

struct Undoing<'a> {
    ctx: &'a Ctx<'a>,
    area: Option<&'a str>,
    filter: Option<String>,
    options: UndoOptions,
}

#[derive(Default)]
struct Written {
    done: HashSet<usize>,
    notes: Vec<String>,
    failed: Vec<String>,
}

pub struct FromAfar<'a> {
    pub run: u64,
    pub areas: &'a [AreaKind],
    pub packages: bool,
    pub asked: &'a BTreeMap<u64, usize>,
    pub stays: &'a dyn Fn(&PutBack) -> Option<String>,
}

#[derive(Default)]
pub struct TakenBack {
    pub refused: Option<String>,
    pub back: Vec<String>,
    pub left: Vec<String>,
    pub packages: Vec<String>,
    pub elsewhere: usize,
    pub failed: Vec<String>,
    pub notes: Vec<String>,
    pub tried: usize,
}

impl TakenBack {
    fn refused(why: String) -> Self {
        TakenBack {
            refused: Some(why),
            ..Default::default()
        }
    }
}

fn labels_of(recorded: &Recorded, area: AreaKind) -> Vec<String> {
    let mine = |c: &&Change| c.id().is_some_and(|id| id.area() == area);
    recorded
        .run
        .changes
        .iter()
        .filter(mine)
        .map(|c| c.label.clone())
        .collect()
}

const DAMAGED: &str =
    "the record of the last run is damaged, and heimr undo on that Mac shows what can be done";

type Found = std::result::Result<Recorded, journal::Damaged>;

pub fn undone(ctx: &Ctx, asked: &BTreeMap<u64, usize>) -> BTreeMap<u64, usize> {
    let mut taken = journal::taken(ctx);
    for (run, count) in asked {
        let sum = taken.entry(*run).or_default();
        *sum = sum.saturating_add(*count);
    }
    taken.retain(|_, count| *count > 0);
    taken
}

pub fn last_run(ctx: &Ctx, asked: &BTreeMap<u64, usize>) -> LastRun {
    let mut runs = journal::newest_first(ctx);
    let mut last = runs.next().map(described).unwrap_or_default();
    last.taken = undone(ctx, asked);
    let Some(at) = last.run else {
        return last;
    };
    last.asked = asked.contains_key(&at);
    last.earlier = !last.asked && asked.keys().any(|taken| at < *taken);
    if last.asked {
        let open = |found: &Found| !matches!(found, Ok(r) if asked.contains_key(&r.run.at));
        last.before = runs.find(open).map(described).map(Box::new);
    }
    last
}

fn described(found: Found) -> LastRun {
    let Ok(recorded) = found else {
        return LastRun {
            why: Some(DAMAGED.into()),
            ..Default::default()
        };
    };
    let named = |c: &Change| Some(format!("{} {}", c.id()?.area(), c.label));
    let mut changes: Vec<String> = recorded.run.changes.iter().filter_map(named).collect();
    let total = changes.len();
    changes.truncate(MOST_SHOWN);
    LastRun {
        run: Some(recorded.run.at),
        by: started(&recorded),
        changes,
        total,
        packages: !labels_of(&recorded, AreaKind::Packages).is_empty(),
        ..Default::default()
    }
}

const MOST_SHOWN: usize = 100;

fn run_of(ctx: &Ctx, wish: &FromAfar) -> std::result::Result<Recorded, String> {
    let mut newest = None;
    for found in journal::newest_first(ctx) {
        let recorded = found.map_err(|_| DAMAGED.to_string())?;
        let at = recorded.run.at;
        if at == wish.run {
            return Ok(recorded);
        }
        newest = newest.or(Some(at));
        if !wish.asked.contains_key(&at) {
            break;
        }
    }
    Err(match newest {
        None => "no run of heimr apply with changes to revert is recorded on this Mac".into(),
        Some(at) => format!(
            "the request asks to revert the run of {}, and the last one recorded on this Mac is that of {}; check the recorded runs before undoing",
            local_time(wish.run),
            local_time(at)
        ),
    })
}

pub fn undo_from_afar(ctx: &Ctx, state: &mut State, wish: &FromAfar) -> Result<TakenBack> {
    let mut recorded = match run_of(ctx, wish) {
        Ok(found) => found,
        Err(why) => return Ok(TakenBack::refused(why)),
    };
    let undoing = Undoing {
        ctx,
        area: None,
        filter: None,
        options: UndoOptions::default().packages(wish.packages).yes(true),
    };
    let mut items = undoing.scoped(&recorded)?.items;
    let mut out = TakenBack::default();
    if !wish.packages {
        out.packages = labels_of(&recorded, AreaKind::Packages);
    }
    if !wish.areas.is_empty() {
        let all = items.len();
        items.retain(|i| wish.areas.contains(&i.put.entry.area()));
        out.elsewhere = all - items.len();
    }
    let going = items.iter().filter(|i| i.goes());
    let rooted =
        packages::removal_may_need_root(ctx, &going.map(|i| i.put.entry.id.clone()).collect());
    for item in items.iter_mut().filter(|i| i.goes()) {
        let needs_root = || {
            let rooted = rooted.contains(&item.put.entry.id);
            rooted.then(|| "its removal may need administrator rights".to_string())
        };
        if let Some(why) = (wish.stays)(&item.put).or_else(needs_root) {
            item.standing = Standing::Left(why);
        }
    }
    undoing.keep_login_shell(&mut items);
    let told = |i: &Item| Some(format!("{}: {}", i.left()?, i.put.entry.label));
    out.left = items.iter().filter_map(told).collect();
    out.tried = items.iter().filter(|i| i.goes()).count();
    if out.tried == 0 {
        undoing.note_back(state, &mut recorded, &items)?;
        return Ok(out);
    }
    let written = undoing.write_back(state, &mut recorded, &items, false)?;
    let done = items.iter().filter(|i| written.done.contains(&i.at));
    out.back = done.map(|i| i.put.entry.label.clone()).collect();
    out.failed = written.failed;
    let installed =
        |i: &&Item| matches!(i.standing, Standing::Package(_)) && !written.done.contains(&i.at);
    let stayed = items.iter().filter(installed);
    out.failed
        .extend(stayed.map(|i| format!("still installed: {}", i.put.entry.label)));
    out.notes = written.notes;
    Ok(out)
}

pub fn undo_list(ctx: &Ctx) -> Result<i32> {
    let (runs, damaged) = journal::runs(ctx);
    let mut table = ui::Table::new(&["run", "started by", "changes", "reverted"])
        .align(2, ui::Align::Right)
        .align(3, ui::Align::Right);
    for r in &runs {
        table.row(vec![
            local_time(r.run.at),
            started(r),
            r.run.changes.len().saturating_add(r.run.undone).to_string(),
            r.run.undone.to_string(),
        ]);
    }
    ui::table(&table);
    note_damaged(ctx, &damaged);
    if runs.is_empty() {
        ui::done(Mark::Skip, NO_RUNS);
    } else {
        ui::done(
            Mark::Ok,
            &format!(
                "{} recorded; heimr keeps the newest {}.",
                n(runs.len(), "run", "runs"),
                journal::RUNS
            ),
        );
    }
    Ok(0)
}

fn started(r: &Recorded) -> String {
    let by = r.run.by.words();
    if r.run.ended {
        by
    } else {
        format!("{by}, cut off")
    }
}

pub const TOOK_BACK: &str = "Took back ";
const NO_RUNS: &str = "No run of heimr apply with changes to revert is recorded on this Mac.";

fn note_damaged(ctx: &Ctx, damaged: &[journal::Damaged]) {
    for d in damaged {
        ui::warn(&format!(
            "{} is left out: {}",
            ui::tilde(&ctx.home, &d.path),
            d.why
        ));
    }
}

pub fn undo(
    ctx: &Ctx,
    state: &mut State,
    area: Option<&str>,
    filter: Option<&str>,
    options: UndoOptions,
) -> Result<i32> {
    check_area(area)?;
    let (runs, damaged) = journal::runs(ctx);
    note_damaged(ctx, &damaged);
    if runs.is_empty() {
        ui::done(Mark::Skip, NO_RUNS);
        return Ok(i32::from(!damaged.is_empty()));
    }
    let undoing = Undoing {
        ctx,
        area,
        filter: filter.map(|f| home_short(ctx, f)),
        options,
    };
    let mut passed = Vec::new();
    let mut runs = runs.into_iter();
    while let Some(mut recorded) = runs.next() {
        let found = undoing.scoped(&recorded)?;
        undoing.say_untold(&recorded);
        if !found.items.iter().any(Item::goes) {
            let back = undoing.note_back(state, &mut recorded, &found.items)?;
            if back && options.yes {
                passed_over(&passed);
                return undoing.stop(recorded, found, runs.len());
            }
            passed.push((recorded, found));
            continue;
        }
        passed_over(&passed);
        let (items, agreed) = undoing.choose(&recorded, found)?;
        if agreed {
            return undoing.take_back(state, &mut recorded, items);
        }
        undoing.forget_gone(&mut recorded, &items);
        return Ok(2);
    }
    undoing.nothing(&passed)
}

fn passed_over(passed: &[(Recorded, Scoped)]) {
    for (recorded, found) in passed {
        if found.aside > 0 {
            let (stay, them) = if found.aside == 1 {
                ("remains", "it")
            } else {
                ("remain", "them")
            };
            ui::left_out_note(&format!(
                "the newer run of {} installed {}, which {stay}; heimr undo --packages offers {them}",
                local_time(recorded.run.at),
                n(found.aside, "package", "packages")
            ));
        }
        let stays = |i: &&Item| matches!(i.standing, Standing::Left(_));
        let left: Vec<&Item> = found.items.iter().filter(stays).collect();
        let Some(first) = left.first() else {
            if !found.items.is_empty() {
                ui::note(&format!(
                    "the newer run of {} is already reverted",
                    local_time(recorded.run.at)
                ));
            }
            continue;
        };
        ui::left_out_note(&format!(
            "the newer run of {} keeps {} heimr cannot revert; heimr undo {} shows the reason",
            local_time(recorded.run.at),
            n(left.len(), "change", "changes"),
            crate::output::quoted_names(&[&first.put.entry.label])
        ));
    }
}

fn entry_of(change: &Change, id: EntryId, old: Option<&Value>) -> Entry {
    let back = match (&id, old) {
        (_, None) => Val::Absent,
        (EntryId::MenuExtra(_), Some(_)) => Val::Present,
        (EntryId::Service(..), Some(Value::Boolean(_))) => Val::Present,
        (EntryId::DefaultApp(_), Some(Value::String(id))) => Val::App {
            id: id.clone(),
            name: None,
        },
        (_, Some(v)) => Val::Plist(v.clone()),
    };
    Entry {
        id,
        label: change.label.clone(),
        display: change.display.clone(),
        repo: Some(back),
        mac: None,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

fn link_shown(ctx: &Ctx, put: &PutBack, value: &Value) -> String {
    let EntryId::File(rel) = &put.entry.id else {
        return "?".into();
    };
    match journal::link_part(value) {
        Some(raw) => {
            let leads = crate::links::shown(ctx, &ctx.home.join(rel), Path::new(raw));
            format!("a link to {leads}")
        }
        None => "?".into(),
    }
}

fn shown(ctx: &Ctx, put: &PutBack, value: Option<&Value>) -> String {
    let area = put.entry.area();
    if area == AreaKind::Services {
        return areas::services::recorded_words(&put.entry.id, value);
    }
    if area == AreaKind::DefaultApps {
        return areas::default_apps::recorded_words(ctx, value);
    }
    let Some(value) = value else {
        return match area {
            AreaKind::Files => "no file".into(),
            AreaKind::Menubar => "hidden".into(),
            _ => "absent".into(),
        };
    };
    match (area, value) {
        (AreaKind::Files, v) => match journal::file_parts(v) {
            Some((data, mode)) => format!("{}, mode {mode:o}", n(data.len(), "byte", "bytes")),
            None => link_shown(ctx, put, v),
        },
        (AreaKind::Menubar, _) => "shown".into(),
        (AreaKind::Dock, v) => n(
            dock::parse_tiles(Some(v), &ctx.home).len(),
            "entry",
            "entries",
        ),
        (AreaKind::Wallpaper, Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_string)
            .map(|p| p.rsplit('/').next().unwrap_or(p))
            .collect::<Vec<_>>()
            .join(", "),
        (AreaKind::Defaults, Value::Dictionary(d)) if !put.keys.is_empty() => {
            let there = put.keys.iter().filter(|k| d.contains_key(k)).count();
            format!("{there} of {}", n(put.keys.len(), "key", "keys"))
        }
        (_, v) => crate::secrets::veil::short(ctx, v),
    }
}

fn withheld(ctx: &Ctx, id: &EntryId, why: &str) -> String {
    match id.area() {
        AreaKind::Headless if ctx.sys.exists(&before_path(ctx)) => {
            format!("{why}; heimr headless off does that")
        }
        AreaKind::Sudo => {
            format!("{why}; heimr sudo off does that")
        }
        _ => why.to_string(),
    }
}

impl<'a> Undoing<'a> {
    fn packages_wanted(&self) -> bool {
        self.options.packages
            || self.area == Some(AreaKind::Packages.name())
            || self.filter.is_some()
    }

    fn standing(&self, change: &Change, put: &PutBack, now: Option<&Option<Value>>) -> Standing {
        let ctx = self.ctx;
        let id = &put.entry.id;
        if let Before::Withheld(why) = &change.before {
            return Standing::Left(withheld(ctx, id, why));
        }
        if change.before.value().is_none() {
            return Standing::Left("the record of the earlier value is damaged".into());
        }
        let Some(now) = now else {
            return Standing::Left("heimr cannot read what this Mac has now".into());
        };
        if self.is_back(put, now.as_ref()) {
            return match &change.begun {
                Some(begun) if still_owes(ctx, put, begun) => {
                    let area = owing_area(ctx, put, begun);
                    self.area_off(area).unwrap_or(Standing::Unfinished)
                }
                _ => Standing::Already,
            };
        }
        if (change.begun.is_some() || change.after.is_none())
            && areas::services::is_kept_off(id, put.old.as_ref(), now.as_ref())
        {
            return Standing::Already;
        }
        if let Some(left) = self.area_off(id.area()) {
            return left;
        }
        if !change.goes_back(ctx, id, now.as_ref()) {
            return Standing::Left(match change.after {
                Some(_) => "changed on this Mac since that run".into(),
                None => "that run was cut off, and this Mac has neither the value from before it nor the one it was writing".into(),
            });
        }
        match id {
            EntryId::Wallpaper => match areas::wallpaper::earlier_picture(ctx, put.old.as_ref()) {
                Ok(_) => Standing::Ready,
                Err(why) => Standing::Left(why),
            },
            EntryId::DefaultApp(key) => ready_unless(areas::default_apps::undo_refusal(
                ctx,
                key,
                put.old.as_ref(),
            )),
            EntryId::MenuExtra(name) => {
                ready_unless(areas::menubar::undo_refusal(ctx, name, put.old.as_ref()))
            }
            EntryId::System(key) => {
                ready_unless(areas::system::undo_refusal(ctx, key, put.old.as_ref()))
            }
            _ => Standing::Ready,
        }
    }

    fn area_off(&self, area: AreaKind) -> Option<Standing> {
        let off = switched_off(self.ctx, area)?;
        Some(Standing::Left(off.trim_end_matches('.').into()))
    }

    fn is_back(&self, put: &PutBack, now: Option<&Value>) -> bool {
        let ctx = self.ctx;
        let id = &put.entry.id;
        let mark = |v: Option<&Value>| journal::mark(ctx, id, v, &put.keys);
        if matches!(id, EntryId::Dock(_)) {
            let (tiles, _) = dock::earlier_tiles(ctx, put.old.as_ref());
            return mark(now) == mark(Some(&Value::Array(tiles)));
        }
        mark(now) == mark(put.old.as_ref())
    }

    fn holds(&self, put: &PutBack) -> bool {
        let named = |f: &String| {
            filter_matches(&put.entry, f) || put.app.as_ref().is_some_and(|a| a.domain == f.trim())
        };
        self.area.is_none_or(|a| a == put.entry.area().name())
            && self.filter.as_ref().is_none_or(named)
    }

    fn say_untold(&self, recorded: &Recorded) {
        if self.area.is_some() || self.filter.is_some() {
            return;
        }
        for change in recorded.run.changes.iter().filter(|c| c.id().is_none()) {
            ui::left_out_note(&format!(
                "left out: {}: the record does not state clearly what it belongs to",
                ui::sanitize(&change.label)
            ));
        }
    }

    fn scoped(&self, recorded: &Recorded) -> Result<Scoped> {
        let mut look = Look::new(self.ctx);
        let mut out = Scoped::default();
        for (at, change) in recorded.run.changes.iter().enumerate() {
            let Some(id) = change.id() else {
                continue;
            };
            let old = change.before.value().flatten();
            let put = PutBack {
                entry: entry_of(change, id, old.as_ref()),
                old,
                keys: change.keys.clone(),
                app: change.app.clone(),
            };
            if !self.holds(&put) {
                continue;
            }
            let package = put.entry.area() == AreaKind::Packages;
            if package && !self.packages_wanted() {
                out.aside += 1;
                continue;
            }
            let now = look.at(&put.entry.id, put.app.as_ref());
            let standing = if package {
                Standing::Already
            } else {
                self.standing(change, &put, now.as_ref())
            };
            out.items.push(Item {
                at,
                put,
                now: now.flatten(),
                standing,
            });
        }
        if let Some(f) = &self.filter {
            let f = f.trim().trim_end_matches('/');
            if out.items.iter().any(|i| i.put.entry.id == *f) {
                out.items.retain(|i| i.put.entry.id == *f);
            }
        }
        self.judge(&mut out.items, AreaKind::Terminal, areas::terminal::staying);
        let missing = areas::default_apps::missing;
        self.judge(&mut out.items, AreaKind::DefaultApps, missing);
        self.judge_packages(recorded, &mut out.items)?;
        Ok(out)
    }

    fn judge(&self, items: &mut [Item], area: AreaKind, staying: Staying) {
        let mut going: Vec<&mut Item> = items
            .iter_mut()
            .filter(|i| matches!(i.standing, Standing::Ready) && i.put.entry.area() == area)
            .collect();
        if going.is_empty() {
            return;
        }
        let sel: Vec<&PutBack> = going.iter().map(|i| &i.put).collect();
        let staying = staying(self.ctx, &sel);
        for (item, why) in going.iter_mut().zip(staying) {
            if let Some(why) = why {
                item.standing = Standing::Left(why);
            }
        }
    }

    fn shell_in_use(&self, items: &[Item]) -> Option<(String, String)> {
        if offers_shell(items) {
            return None;
        }
        let ids = items.iter().map(|i| &i.put.entry.id);
        let formulae: Vec<&str> = ids
            .filter_map(|id| id.package_of(packages::PackageKind::Formula))
            .collect();
        areas::system::login_shell_from(self.ctx.sys, &formulae)
    }

    fn keep_login_shell(&self, items: &mut [Item]) {
        let Some((formula, shell)) = self.shell_in_use(items) else {
            return;
        };
        for item in items.iter_mut().filter(|i| i.goes()) {
            if item.put.entry.id.package_of(packages::PackageKind::Formula) == Some(&formula) {
                item.standing = Standing::Left(shell_first(&shell));
            }
        }
    }

    fn packages_refused(&self) -> Option<String> {
        let unknown = if !self.ctx.config_loads() {
            "does not load".to_string()
        } else if self.ctx.has_no_section() {
            let section = crate::tomlutil::machine_header(&self.ctx.machine);
            format!("has no {section} section")
        } else {
            let off = switched_off(self.ctx, AreaKind::Packages);
            return off.map(|off| off.trim_end_matches('.').to_string());
        };
        Some(format!(
            "{CONFIG_FILE} {unknown}, so heimr cannot determine which packages it leaves unchanged"
        ))
    }

    fn judge_packages(&self, recorded: &Recorded, items: &mut [Item]) -> Result<()> {
        let shell = self.shell_in_use(items);
        let mut found: Vec<&mut Item> = items
            .iter_mut()
            .filter(|i| i.put.entry.area() == AreaKind::Packages)
            .collect();
        if found.is_empty() {
            return Ok(());
        }
        let refused = self.packages_refused();
        let mut asked = Vec::new();
        for item in &mut found {
            let id = &item.put.entry.id;
            let settled = recorded.run.changes[item.at].after.is_some();
            item.standing = if let Some(why) = &refused {
                Standing::Left(why.clone())
            } else if !settled {
                Standing::Left(
                    "that run was cut off, so heimr cannot determine whether it installed this"
                        .into(),
                )
            } else if let Some(why) = other_tool(id) {
                Standing::Left(why)
            } else if let Some((_, shell)) = shell
                .as_ref()
                .filter(|(f, _)| id.package_of(packages::PackageKind::Formula) == Some(f))
            {
                Standing::Left(shell_first(shell))
            } else {
                let name = installed_name(id);
                asked.push(name.clone());
                Standing::Package(name)
            };
        }
        if asked.is_empty() {
            return Ok(());
        }
        let answers = prune::leaving(&self.ctx.listing_no_packages(), &asked)?;
        let waiting = found
            .iter_mut()
            .filter(|i| matches!(i.standing, Standing::Package(_)));
        for (item, answer) in waiting.zip(answers) {
            item.standing = match answer {
                Leaving::Ready(id) => Standing::Package(id),
                Leaving::Gone => Standing::Gone,
                Leaving::Stays(why) => Standing::Left(why.what),
            };
        }
        Ok(())
    }
}

fn installed_name(id: &EntryId) -> String {
    match packages::without_version(id) {
        Some((kind, bare)) => format!("{kind}/{bare}"),
        None => id.to_string(),
    }
}

fn shell_first(shell: &str) -> String {
    format!(
        "{shell} is the login shell; to remove it, first switch to another shell with {}",
        areas::system::OTHER_SHELL
    )
}

fn offers_shell(items: &[Item]) -> bool {
    let shell = EntryId::System("shell".into());
    let deselected = |i: &Item| matches!(&i.standing, Standing::Left(why) if why.is_empty());
    let offered = |i: &&Item| i.goes() || deselected(i);
    items
        .iter()
        .filter(offered)
        .any(|i| i.put.entry.id == shell)
}

fn formulae_going(items: &[Item]) -> Vec<&str> {
    let going = items.iter().filter(|i| i.goes());
    going
        .filter_map(|i| i.put.entry.id.package_of(packages::PackageKind::Formula))
        .collect()
}

fn other_tool(id: &EntryId) -> Option<String> {
    match id {
        EntryId::Toolchain(name) => Some(format!(
            "heimr does not remove a Rust toolchain; rustup toolchain uninstall {name} does"
        )),
        _ => None,
    }
}

impl Undoing<'_> {
    fn choose(&self, recorded: &Recorded, found: Scoped) -> Result<(Vec<Item>, bool)> {
        let Scoped { mut items, aside } = found;
        let mut table = ui::Table::new(&["area", "entry", "now", "back to"])
            .fit(2)
            .fit(3);
        for item in items.iter().filter(|i| i.goes()) {
            let (now, back) = self.sides(item);
            table.row(vec![
                item.put.entry.area().to_string(),
                ui::truncate(&item.put.entry.label, 52),
                now,
                back,
            ]);
        }
        ui::table(&table);
        ui::note(&format!(
            "from the run of {}, started by: {}",
            local_time(recorded.run.at),
            started(recorded)
        ));
        let going = items.iter().filter(|i| i.goes()).map(|i| &i.put.entry);
        if let Some(note) = areas::default_apps::question_note(self.ctx, going) {
            ui::note(&note);
        }
        self.say_security(&items);
        say_left(&items);
        let packages = |i: &&Item| matches!(i.standing, Standing::Package(_));
        if items.iter().any(|i| packages(&i)) {
            ui::note("removing a package leaves its settings and data in place; Homebrew leaves dependencies installed");
        }
        if aside > 0 {
            ui::hint(
                "heimr undo --packages",
                &format!(
                    "also offers {} from that run",
                    n(aside, "package", "packages")
                ),
            );
        }
        let agreed = self.options.yes || self.agreed(&mut items)?;
        Ok((items, agreed))
    }

    fn say_security(&self, items: &[Item]) {
        let going: Vec<Entry> = items
            .iter()
            .filter(|i| i.goes())
            .map(|i| Entry {
                mac: i.now.clone().map(Val::Plist),
                ..i.put.entry.clone()
            })
            .collect();
        for text in areas::system::notes(self.ctx, going.iter()) {
            ui::note(&text);
        }
    }

    fn sides(&self, item: &Item) -> (String, String) {
        if item.put.entry.area() == AreaKind::Packages {
            return ("installed".into(), "not installed".into());
        }
        let shown = |v: Option<&Value>| shown(self.ctx, &item.put, v);
        let now = shown(item.now.as_ref());
        let mut back = shown(item.put.old.as_ref());
        if item.unfinished() {
            back.push_str(", not finished");
        } else if back == now {
            back.push_str(", other contents");
        }
        (now, back)
    }

    fn agreed(&self, items: &mut [Item]) -> Result<bool> {
        let sys = self.ctx.sys;
        let count = items.iter().filter(|i| i.goes()).count();
        if !sys.person(self.ctx.interactive) {
            ui::failure(&self.needs_yes(count));
            return Ok(false);
        }
        ui::blank();
        let question = format!("Undo {}?", n(count, "change", "changes"));
        let ways = if count > 1 {
            "y yes, p pick, n no"
        } else {
            "y yes, n no"
        };
        let answer = sys
            .ask(&format!("{question} {ways}"), "no")?
            .unwrap_or_default()
            .to_lowercase();
        if ui::is_yes(&answer) {
            return Ok(true);
        }
        if count > 1 && matches!(answer.as_str(), "p" | "pick") && self.picked(items)? {
            return Ok(true);
        }
        ui::done(Mark::Skip, "Nothing done.");
        Ok(false)
    }

    fn picked(&self, items: &mut [Item]) -> Result<bool> {
        let mut offered: Vec<&mut Item> = items.iter_mut().filter(|i| i.goes()).collect();
        let list: Vec<ui::PickItem> = offered
            .iter()
            .map(|i| {
                let (now, back) = self.sides(i);
                ui::PickItem {
                    label: format!("{} {}", i.put.entry.area(), i.put.entry.label),
                    detail: format!("{now}, back to {back}"),
                }
            })
            .collect();
        let Some(keep) = self.ctx.sys.pick_some("Undo which?", &list)? else {
            return Ok(false);
        };
        for (item, keep) in offered.iter_mut().zip(&keep) {
            if !keep {
                item.standing = Standing::Left(String::new());
            }
        }
        Ok(keep.contains(&true))
    }

    fn needs_yes(&self, count: usize) -> ui::Failure {
        let packages = if self.options.packages {
            " --packages"
        } else {
            ""
        };
        ui::Failure {
            what: "Nothing undone".into(),
            why: vec![format!(
                "heimr asks before writing and {}; --yes reverts {}",
                ui::no_question(),
                if count == 1 {
                    "this change".to_string()
                } else {
                    format!("these {count} changes")
                }
            )],
            commands: vec![format!(
                "heimr undo{}{packages} --yes",
                scope_words(self.area, self.filter.as_deref())
            )],
        }
    }

    fn stop(&self, recorded: Recorded, found: Scoped, older: usize) -> Result<i32> {
        if older > 0 {
            ui::note(&format!(
                "heimr stops at the run of {}, because this Mac has its earlier values already",
                local_time(recorded.run.at)
            ));
            let packages = if self.options.packages {
                " --packages"
            } else {
                ""
            };
            let scope = scope_words(self.area, self.filter.as_deref());
            ui::hint(
                &format!("heimr undo{scope}{packages}"),
                "continues with the run before it",
            );
        }
        self.nothing(&[(recorded, found)])
    }

    fn nothing(&self, passed: &[(Recorded, Scoped)]) -> Result<i32> {
        let scope = scope_words(self.area, self.filter.as_deref());
        let aside: usize = passed.iter().map(|(_, s)| s.aside).sum();
        if passed.iter().all(|(_, s)| s.items.is_empty()) && aside == 0 {
            let text = format!("no recorded run of heimr apply changed{scope}");
            if self.filter.is_some() {
                return Err(ui::not_found(text));
            }
            ui::done(Mark::Skip, &format!("Nothing to undo; {text}."));
            return Ok(0);
        }
        let mut seen = HashSet::new();
        let mut left = 0;
        for item in passed.iter().flat_map(|(_, s)| &s.items) {
            if seen.insert(item.put.entry.key()) && item.left().is_some() {
                left += 1;
                say_left(std::slice::from_ref(item));
            }
        }
        if left > 0 {
            ui::done(
                Mark::Warn,
                &format!(
                    "Nothing undone; {} left out.",
                    if left == 1 {
                        "1 change is".into()
                    } else {
                        format!("{left} changes are")
                    }
                ),
            );
            return Ok(1);
        }
        if aside > 0 {
            ui::hint(
                "heimr undo --packages",
                "offers the packages those runs installed",
            );
            ui::done(Mark::Skip, "Nothing to undo except installed packages.");
            return Ok(0);
        }
        ui::done(
            Mark::Skip,
            "Nothing to undo; this Mac already has the earlier values.",
        );
        Ok(0)
    }
}

fn say_left(items: &[Item]) {
    for item in items {
        if let Some(why) = item.left() {
            ui::left_out_note(&format!("left out: {}: {why}", item.put.entry.label));
        }
    }
}

fn put_back(ctx: &Ctx, area: AreaKind, sel: &[&PutBack]) -> Result<Done> {
    let entries: Vec<&Entry> = sel.iter().map(|p| &p.entry).collect();
    match area {
        AreaKind::Files => files::put_back(ctx, sel),
        AreaKind::Defaults | AreaKind::Apps => areas::defaults::put_back(ctx, sel),
        AreaKind::Terminal => areas::terminal::put_back(ctx, sel),
        AreaKind::Dock => dock::put_back(ctx, sel),
        AreaKind::Wallpaper => areas::wallpaper::put_back(ctx, sel),
        AreaKind::Appearance => areas::appearance::Appearance.apply(ctx, &entries),
        AreaKind::Menubar => areas::menubar::Menubar.apply(ctx, &entries),
        AreaKind::Services => areas::services::put_back(ctx, sel),
        AreaKind::DefaultApps => areas::default_apps::put_back(ctx, sel),
        AreaKind::System => areas::system::put_back(ctx, sel),
        AreaKind::Sudo | AreaKind::Packages | AreaKind::Headless => Ok(Done::default()),
    }
}

fn owed(ctx: &Ctx, put: &PutBack, begun: &Begun) -> Vec<FollowUp> {
    let reloads = |id| begun.reloads && areas::services::still_reloads(ctx, id);
    let one = match &put.entry.id {
        id @ EntryId::File(_) if reloads(id) => areas::services::reload_of(id),
        EntryId::Appearance(name) if name != "dark" => Some(FollowUp::ActivateSettings),
        EntryId::MenuExtra(_) => Some(FollowUp::KillSystemUIServer),
        EntryId::Dock(_) => Some(FollowUp::KillDock),
        _ => return areas::defaults::followups_of(put),
    };
    one.into_iter().collect()
}

fn owing_area(ctx: &Ctx, put: &PutBack, begun: &Begun) -> AreaKind {
    let reload = |f: &FollowUp| matches!(f, FollowUp::ReloadAgent(_));
    if owed(ctx, put, begun).iter().any(reload) {
        return AreaKind::Services;
    }
    put.entry.area()
}

fn still_owes(ctx: &Ctx, put: &PutBack, begun: &Begun) -> bool {
    areas::services::starts_at_login(ctx, &put.entry.id, put.old.as_ref())
        || !owed(ctx, put, begun).is_empty()
}

fn backwards() -> impl Iterator<Item = AreaKind> {
    let rest = AreaKind::ALL.into_iter();
    std::iter::once(AreaKind::Services).chain(rest.filter(|a| *a != AreaKind::Services))
}

impl Undoing<'_> {
    fn take_back(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        items: Vec<Item>,
    ) -> Result<i32> {
        let count = items.iter().filter(|i| i.goes()).count();
        if self.options.name_run {
            ui::line(&journal::named(Some(recorded.run.at)));
        }
        let written = self.write_back(state, recorded, &items, true)?;
        for note in &written.notes {
            ui::note(note);
        }
        for text in &written.failed {
            ui::mark(Mark::Fail, text);
        }
        let done = written.done.len();
        if self.still_listed(state, &items, &written) {
            ui::note("heimr status shows these entries as capture, or as conflict if the repo has changed since: heimr capture records the values this Mac has again, heimr apply with the name of an entry writes the repo's");
            self.tell_open_copies(state, &items, &written);
        }
        let whole = done == count && written.failed.is_empty();
        ui::done(
            if whole { Mark::Ok } else { Mark::Fail },
            &format!("{TOOK_BACK}{done} of {}.", n(count, "change", "changes")),
        );
        Ok(i32::from(!whole))
    }

    fn tell_open_copies(&self, state: &State, items: &[Item], written: &Written) {
        let ctx = self.ctx;
        let mut open: Vec<(&str, copies::Copy)> = Vec::new();
        for item in items.iter().filter(|i| written.done.contains(&i.at)) {
            let entry = &item.put.entry;
            let EntryId::File(rel) = &entry.id else {
                continue;
            };
            let here = ctx.sys.exists(&ctx.home.join(rel));
            if here && state.taken_back(&entry.key()).is_some() {
                open.extend(copies::deciding(ctx, rel).map(|copy| (rel.as_str(), copy)));
            }
        }
        let only = only_copy::look(ctx, open.iter().map(|(rel, copy)| (*rel, copy)));
        if !only.none() {
            ui::note(&format!(
                "heimr capture does not replace what only the repository folder has, in {}; {} first",
                only.named(),
                only.way_out()
            ));
        }
    }

    fn write_back(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        items: &[Item],
        attended: bool,
    ) -> Result<Written> {
        let mut written = Written::default();
        let mut followups = Vec::new();
        hold(self.ctx, state, recorded, items);
        state.save(self.ctx.sys)?;
        for area in backwards() {
            let mine: Vec<&Item> = items
                .iter()
                .filter(|i| matches!(i.standing, Standing::Ready) && i.put.entry.area() == area)
                .collect();
            if !mine.is_empty() {
                followups.extend(self.write_area(state, recorded, (area, &mine), &mut written)?);
            }
        }
        for item in items.iter().filter(|i| i.unfinished()) {
            let begun = recorded.run.changes[item.at].begun.as_ref();
            followups.extend(begun.map_or(Vec::new(), |begun| owed(self.ctx, &item.put, begun)));
            written.done.insert(item.at);
        }
        if !attended {
            quiet_followups(&mut followups, &mut written.notes);
        }
        let failed = run_followups(self.ctx, followups, attended);
        written.failed.extend(failed);
        self.verify(items, &mut written);
        self.keep_from_login(items, &mut written);
        let back = |i: &&Item| i.settled() || written.done.contains(&i.at);
        let gone = items.iter().filter(back).map(|i| i.put.entry.key());
        self.settle(recorded, &gone.collect());
        let packages = self.remove_packages(state, recorded, items, &mut written);
        if attended {
            journal::note_taken(self.ctx, recorded.run.at, written.done.len());
        }
        packages.map(|()| written)
    }

    fn keep_from_login(&self, items: &[Item], written: &mut Written) {
        for item in items.iter().filter(|i| written.done.contains(&i.at)) {
            let EntryId::Service(ServiceKind::Agent, label) = &item.put.entry.id else {
                continue;
            };
            if item.put.old.is_some() {
                continue;
            }
            if let Err(why) = areas::services::keep_from_login(self.ctx, label) {
                written.failed.push(format!(
                    "agent {label} is stopped and starts again at the next login: {why}"
                ));
            }
        }
    }

    fn still_listed(&self, state: &State, items: &[Item], written: &Written) -> bool {
        if !self.ctx.config_loads() || self.ctx.has_no_section() {
            return false;
        }
        let back: Vec<&Entry> = items
            .iter()
            .filter(|i| written.done.contains(&i.at))
            .map(|i| &i.put.entry)
            .collect();
        AreaKind::ALL.iter().any(|area| {
            let mine: HashSet<String> = back
                .iter()
                .filter(|e| e.area() == *area)
                .map(|e| e.key())
                .collect();
            let waits = |r: &Row| {
                matches!(r.status, Status::Capture | Status::Conflict | Status::New)
                    && mine.contains(&r.entry.key())
            };
            !mine.is_empty()
                && read_rows(self.ctx, state, Some(area.name()), &mut |_, _| {})
                    .iter()
                    .any(waits)
        })
    }

    fn write_area(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        (area, mine): (AreaKind, &[&Item]),
        written: &mut Written,
    ) -> Result<Vec<FollowUp>> {
        let ctx = self.ctx;
        ui::progress(&format!("{area}: {}", n(mine.len(), "change", "changes")));
        let mut look = Look::new(ctx);
        let mut tried: Vec<(&Item, Marks)> = Vec::new();
        for item in mine {
            let change = &mut recorded.run.changes[item.at];
            let id = &item.put.entry.id;
            let now = look.at(id, item.put.app.as_ref());
            let now = now.filter(|v| change.goes_back(ctx, id, v.as_ref()));
            let Some(now) = now else {
                written.notes.push(format!(
                    "{}: changed on this Mac since heimr read it, nothing written",
                    item.put.entry.label
                ));
                continue;
            };
            tried.push((item, marks_of(ctx, state, change, item)));
            let reloads = areas::services::reloads_after_undo(ctx, id);
            remember_written(state, change);
            take_back_everywhere(ctx, state, change, item);
            change.begun = Some(Begun {
                reloads: item.put.old.is_some() && reloads,
                found: journal::marks_of_keys(id, now.as_ref(), &item.put.keys),
            });
        }
        if tried.is_empty() {
            return Ok(Vec::new());
        }
        state.save(ctx.sys)?;
        self.note_progress(recorded);
        let sel: Vec<&PutBack> = tried.iter().map(|(item, _)| &item.put).collect();
        let done = put_back(ctx, area, &sel).unwrap_or_else(|e| {
            written.failed.push(format!("{area}: {e:#}"));
            Done::default()
        });
        tried.retain(|(item, _)| !done.keys.contains(&item.put.entry.key()));
        if let Err(e) = self.unmark_untouched(state, recorded, tried) {
            written.failed.push(format!("{area}: {e:#}"));
        }
        let back = |i: &&&Item| done.keys.contains(&i.put.entry.key());
        written.done.extend(mine.iter().filter(back).map(|i| i.at));
        written.notes.extend(done.notes);
        let reloads = |i: &&&Item| {
            let begun = recorded.run.changes[i.at].begun.as_ref();
            begun.is_some_and(|begun| begun.reloads)
        };
        let agents = mine.iter().filter(back).filter(reloads);
        let agents = agents.filter_map(|i| areas::services::reload_of(&i.put.entry.id));
        Ok(done.followups.into_iter().chain(agents).collect())
    }

    fn unmark_untouched(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        left: Vec<(&Item, Marks)>,
    ) -> Result<()> {
        let mut look = Look::new(self.ctx);
        for (item, marks) in left {
            let change = &mut recorded.run.changes[item.at];
            let id = &item.put.entry.id;
            let now = look.at(id, item.put.app.as_ref());
            if !now.is_some_and(|v| change.wrote(self.ctx, id, v.as_ref())) {
                continue;
            }
            change.begun = None;
            for (name, mark) in marks {
                match mark {
                    Some(wrote) => state.take_back(&name, wrote),
                    None => state.decide(&name),
                }
            }
        }
        state.save(self.ctx.sys)
    }

    fn verify(&self, items: &[Item], written: &mut Written) {
        let mut look = Look::new(self.ctx);
        for item in items {
            let entry = &item.put.entry;
            if !written.done.contains(&item.at) {
                continue;
            }
            let Some(now) = look.at(&entry.id, item.put.app.as_ref()) else {
                continue;
            };
            if !self.is_back(&item.put, now.as_ref()) {
                written.done.remove(&item.at);
                written.failed.push(format!(
                    "still differs: {} {} ({})",
                    entry.area(),
                    entry.label,
                    shown(self.ctx, &item.put, now.as_ref())
                ));
            }
        }
    }

    fn note_back(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        items: &[Item],
    ) -> Result<bool> {
        let settled = items.iter().filter(|i| i.settled());
        let back: HashSet<String> = settled.map(|i| i.put.entry.key()).collect();
        if back.is_empty() {
            return Ok(false);
        }
        hold(self.ctx, state, recorded, items);
        state.save(self.ctx.sys)?;
        self.settle(recorded, &back);
        Ok(true)
    }

    fn forget_gone(&self, recorded: &mut Recorded, items: &[Item]) {
        let gone: HashSet<String> = items
            .iter()
            .filter(|i| matches!(i.standing, Standing::Gone))
            .map(|i| i.put.entry.key())
            .collect();
        if !gone.is_empty() {
            self.settle(recorded, &gone);
        }
    }

    fn settle(&self, recorded: &mut Recorded, gone: &HashSet<String>) {
        let run = &mut recorded.run;
        let had = run.changes.len();
        run.changes.retain(|c| !gone.contains(&c.key));
        let gone = had - run.changes.len();
        run.undone = run.undone.saturating_add(gone);
        let commit = run.commit.clone().filter(|_| gone > 0);
        if let Some(Err(e)) = commit.map(|c| journal::note_commit_taken(self.ctx, &c)) {
            ui::warn(&format!(
                "heimr could not note that the commit was reverted: {e:#}"
            ));
        }
        self.note_progress(recorded);
    }

    fn note_progress(&self, recorded: &Recorded) {
        if let Err(e) = journal::keep_rest(self.ctx, recorded) {
            ui::warn(&format!("heimr could not note what is reverted: {e:#}"));
        }
    }

    fn remove_packages(
        &self,
        state: &mut State,
        recorded: &mut Recorded,
        items: &[Item],
        written: &mut Written,
    ) -> Result<()> {
        let mut chosen = Vec::new();
        let mut names = Vec::new();
        let shell = offers_shell(items)
            .then(|| areas::system::login_shell_from(self.ctx.sys, &formulae_going(items)))
            .flatten();
        if let Some((formula, shell)) = &shell {
            written.failed.push(format!(
                "{formula} remains, because {shell} is still the login shell"
            ));
        }
        for item in items {
            let name = item.put.entry.id.package_of(packages::PackageKind::Formula);
            if shell.is_some() && name == shell.as_ref().map(|(f, _)| f.as_str()) {
                continue;
            }
            if let Standing::Package(id) = &item.standing {
                chosen.push((item.at, item.put.entry.key()));
                names.push(id.clone());
            }
        }
        if chosen.is_empty() {
            return Ok(());
        }
        let ctx = self.ctx.listing_no_packages();
        for change in &recorded.run.changes {
            if chosen.iter().any(|(_, key)| *key == change.key) {
                remember_written(state, change);
                state.take_back(&change.key, change.wanted.clone());
            }
        }
        state.save(ctx.sys)?;
        let options = PruneOptions::default().yes(true).undoes(true);
        let pruned = prune::named_report(&ctx, &names, options).unwrap_or_else(|e| {
            written.failed.push(format!("packages: {e:#}"));
            prune::Pruned::default()
        });
        let present: HashSet<String> = pruned.present.iter().map(EntryId::to_string).collect();
        let after = prune::leaving(&ctx, &names)?;
        let mut gone = HashSet::new();
        let named = chosen.into_iter().zip(&names);
        for (((at, key), name), found) in named.zip(after) {
            if matches!(found, Leaving::Gone) && !present.contains(name) {
                written.done.insert(at);
                gone.insert(key);
            }
        }
        self.settle(recorded, &gone);
        Ok(())
    }
}

fn hold(ctx: &Ctx, state: &mut State, recorded: &Recorded, items: &[Item]) {
    if ctx.config_loads() {
        forget_unlisted_settings(ctx, state);
    }
    let same = files_in_sync(ctx, state, items);
    for item in items.iter().filter(|i| i.settled()) {
        areas::services::forget_steps_of(ctx, &item.put.entry.id);
        match same.iter().find(|r| r.entry.id == item.put.entry.id) {
            Some(row) => remember_row(row, state),
            None => take_back_everywhere(ctx, state, &recorded.run.changes[item.at], item),
        }
    }
}

fn files_in_sync(ctx: &Ctx, state: &State, items: &[Item]) -> Vec<Row> {
    let mut settled = items.iter().filter(|i| i.settled());
    let any = settled.any(|i| i.put.entry.area() == AreaKind::Files);
    if !any || !ctx.config_loads() || not_for_this_mac(ctx, state) {
        return Vec::new();
    }
    let mut rows = read_rows(ctx, state, Some(AreaKind::Files.name()), &mut |_, _| {});
    rows.retain(|r| r.status == Status::InSync);
    rows
}

type Marks = Vec<(String, Option<String>)>;

fn marks_of(ctx: &Ctx, state: &State, change: &Change, item: &Item) -> Marks {
    let mut names = other_names_known(&ctx.desired, state, &item.put);
    names.push(change.key.clone());
    let marked = |name: String| {
        let mark = state.taken_back(&name).map(String::from);
        (name, mark)
    };
    names.into_iter().map(marked).collect()
}

fn take_back_everywhere(ctx: &Ctx, state: &mut State, change: &Change, item: &Item) {
    state.take_back(&change.key, change.wanted.clone());
    for name in other_names_known(&ctx.desired, state, &item.put) {
        state.take_back(&name, change.wanted.clone());
    }
}

fn remember_written(state: &mut State, change: &Change) {
    let now = state.stamp(&change.key);
    let unsaved = now.is_none() || now == change.last;
    if unsaved && state.get(&change.key) != Some(change.wanted.as_str()) {
        state.set(&change.key, change.wanted.clone());
    }
}
