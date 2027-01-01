use crate::areas::packages;
use crate::areas::services::{self, Reader, ServiceKind, State as Runs, NO_SESSION, SILENT};
use crate::areas::AreaKind;
use crate::commands::switched_off;
use crate::config::plain_name;
use crate::copies;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::launchd;
use crate::layers;
use crate::model::{Entry, EntryId, Status};
use crate::output::{n, shell_quote};
use crate::projects::SINCE;
use crate::prune::short;
use crate::search::{self, Kind};
use crate::service_lists::Place;
use crate::state::State;
use crate::tomlutil::Layer;
use crate::ui::{self, Failure, Mark};
use anyhow::{anyhow, Result};
use serde::Serialize;
use toml_edit::DocumentMut;

#[derive(Clone, Copy, Debug)]
pub struct Named<'a> {
    pub names: &'a [String],
    pub kind: Option<ServiceKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
}

impl Verb {
    fn name(self) -> &'static str {
        match self {
            Verb::Start => "start",
            Verb::Stop => "stop",
            Verb::Restart => "restart",
        }
    }

    fn doing(self) -> &'static str {
        match self {
            Verb::Start => "starting",
            Verb::Stop => "stopping",
            Verb::Restart => "restarting",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Verb::Start => "started",
            Verb::Stop => "stopped",
            Verb::Restart => "restarted",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Verb::Start => "Started",
            Verb::Stop => "Stopped",
            Verb::Restart => "Restarted",
        }
    }
}

fn labels(layers: &[Layer]) -> String {
    let all: Vec<String> = layers.iter().map(Layer::label).collect();
    all.join(", ")
}

fn unique(names: &[String]) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for name in names.iter().map(|n| n.trim()) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[derive(Serialize)]
struct JsonService<'a> {
    id: String,
    name: &'a str,
    kind: &'a str,
    layer: Option<String>,
    listed: bool,
    state: Option<String>,
    note: Option<String>,
}

fn state_of(e: &Entry) -> Option<String> {
    e.unreadable
        .is_none()
        .then(|| services::state_words(&e.id, e.mac.as_ref()))
}

fn listing_layer(ctx: &Ctx, doc: &DocumentMut, place: &Place) -> Option<Layer> {
    let decided = place.decided(ctx, doc, &ctx.chain())?;
    decided.1.then_some(decided.0)
}

pub fn list(ctx: &Ctx, json: bool) -> Result<i32> {
    let doc = ctx.load_doc()?;
    let reading = ui::Spinner::start("reading the services");
    let reader = Reader::new(ctx);
    let entries = services::all_entries(ctx, &reader, true);
    let silent = reader.session() && reader.is_silent();
    reading.stop();
    if silent {
        ui::warn(&format!(
            "{SILENT}, so some may run that are not shown here"
        ));
    }
    let rows: Vec<JsonService> = entries
        .iter()
        .filter_map(|e| {
            let EntryId::Service(kind, name) = &e.id else {
                return None;
            };
            let layer = listing_layer(ctx, &doc, &Place::of((*kind, name)));
            Some(JsonService {
                id: e.id.to_string(),
                name,
                kind: kind.name(),
                layer: layer.map(|l| l.label()),
                listed: e.repo.is_some(),
                state: state_of(e),
                note: e.note.as_deref().map(ui::local),
            })
        })
        .collect();
    if json {
        ui::json(&serde_json::to_string_pretty(&rows)?);
        return Ok(0);
    }
    show_list(ctx, &rows, silent);
    Ok(0)
}

fn show_list(ctx: &Ctx, rows: &[JsonService], silent: bool) {
    if let Some(off) = switched_off(ctx, AreaKind::Services) {
        ui::note(&off);
    }
    if rows.is_empty() {
        ui::hint(
            "heimr services add <name>",
            "lists the service of a formula or a launch agent",
        );
        let text = match silent {
            true => "No services are listed.",
            false => "No services are listed and none run.",
        };
        ui::done(Mark::Skip, text);
        return;
    }
    let mut table = ui::Table::new(&["service", "kind", "listed in", "this mac", "about"]);
    for r in rows {
        table.row(vec![
            r.name.to_string(),
            r.kind.to_string(),
            r.layer.clone().unwrap_or_else(|| "not in the repo".into()),
            r.state.clone().unwrap_or_else(|| "left unchanged".into()),
            r.note.clone().unwrap_or_default(),
        ]);
    }
    ui::table(&table);
    let count = rows.iter().filter(|r| r.listed).count();
    let listed = format!("{} listed for this Mac", n(count, "service", "services"));
    let text = match silent {
        true => format!("{listed}."),
        false => format!(
            "{listed}, {} running without being listed.",
            rows.len() - count
        ),
    };
    ui::done(Mark::Ok, &text);
}

struct Finder<'a> {
    ctx: &'a Ctx<'a>,
    reader: Reader<'a>,
    index: Option<search::Index>,
    elsewhere: Option<Vec<Layer>>,
}

fn chain_for(ctx: &Ctx, layer: &Layer) -> Vec<Layer> {
    match layer {
        Layer::Machine(name) => layers::chain(&ctx.config.profiles_for(name), name),
        Layer::Profile(_) => vec![Layer::Shared, layer.clone()],
        _ => vec![layer.clone()],
    }
}

struct Found {
    kind: ServiceKind,
    name: String,
    notes: Vec<String>,
}

impl Found {
    fn of(&self) -> (ServiceKind, &str) {
        (self.kind, &self.name)
    }
}

fn same_service((kind, a): (ServiceKind, &str), (other, b): (ServiceKind, &str)) -> bool {
    kind == other && kind.same(a, b)
}

impl<'a> Finder<'a> {
    fn new(ctx: &'a Ctx<'a>, target: Option<&Layer>) -> Self {
        let elsewhere = target.filter(|layer| ctx.rank(layer).is_none());
        Finder {
            elsewhere: elsewhere.map(|layer| chain_for(ctx, layer)),
            ctx,
            reader: Reader::new(ctx),
            index: search::load_index(ctx.sys).ok().flatten(),
        }
    }

    fn known(&self, name: &str) -> Option<String> {
        let service = &self.reader.known(name)?.name;
        Some(self.reader.listed_as(service).unwrap_or(service).clone())
    }

    fn formula(&self, name: &str) -> Option<&search::Pkg> {
        self.index
            .as_ref()?
            .get(Kind::Formula, &name.to_lowercase())
    }

    fn in_repo(&self, name: &str) -> bool {
        let mut formulae = self.ctx.desired.formulae.iter();
        formulae.any(|f| self.reader.same_formula(short(f), name))
    }

    fn is_formula(&self, name: &str) -> bool {
        self.known(name).is_some()
            || self.in_repo(name)
            || self.formula(name).is_some()
            || self.reader.installed(name) == Some(true)
    }

    fn copy(&self, rel: &str) -> Option<copies::Copy> {
        match &self.elsewhere {
            Some(chain) => copies::deciding_in(self.ctx, chain, rel),
            None => copies::deciding(self.ctx, rel),
        }
    }

    fn has_plist(&self, label: &str) -> bool {
        let rel = launchd::rel(label);
        launchd::label_problem(label).is_none()
            && (self.ctx.sys.exists(&self.ctx.home.join(&rel)) || self.copy(&rel).is_some())
    }

    fn kind_of(&self, typed: &str) -> Result<ServiceKind> {
        let formula = self.is_formula(short(&plain_name(typed)));
        match (formula, self.has_plist(typed)) {
            (true, true) => Err(ui::wrong_use(format!(
                "{typed:?} is both a formula and a launch agent; --brew or --agent selects one of the two"
            ))),
            (true, false) => Ok(ServiceKind::Brew),
            (false, true) => Ok(ServiceKind::Agent),
            (false, false) => Err(self.unknown(typed)),
        }
    }

    fn unknown(&self, typed: &str) -> anyhow::Error {
        if let Some(why) = ServiceKind::Agent.problem(typed) {
            if typed.contains(['.', '/']) {
                return ui::wrong_use(format!("{typed:?} {why}"));
            }
        }
        ui::not_found(format!(
            "there is no formula {typed:?} and no ~/{}; heimr services list shows what runs here",
            launchd::rel(typed)
        ))
    }

    fn all(&self, named: Named) -> Result<Vec<Found>> {
        let mut out: Vec<Found> = Vec::new();
        for typed in unique(named.names) {
            let found = self.find(typed, named.kind)?;
            if !out.iter().any(|f| same_service(f.of(), found.of())) {
                out.push(found);
            }
        }
        Ok(out)
    }

    fn find(&self, typed: &str, kind: Option<ServiceKind>) -> Result<Found> {
        match kind.map_or_else(|| self.kind_of(typed), Ok)? {
            ServiceKind::Brew => self.brew(typed),
            ServiceKind::Agent => self.agent(typed),
        }
    }

    fn brew(&self, typed: &str) -> Result<Found> {
        let plain = plain_name(typed);
        let name = short(&plain);
        if let Some(why) = ServiceKind::Brew.problem(name) {
            return Err(ui::wrong_use(format!("{typed:?} {why}")));
        }
        let mut notes = Vec::new();
        if let Some(known) = self.known(name) {
            if !self.in_repo(&known) {
                notes.push(self.formula_note(&plain, "its formula is not in the repo"));
            }
            return Ok(Found {
                kind: ServiceKind::Brew,
                name: known,
                notes,
            });
        }
        let in_index = self.formula(name);
        let tells = self
            .index
            .as_ref()
            .is_some_and(|i| i.pkgs.iter().any(|p| p.service));
        let silent = tells && in_index.is_some_and(|p| !p.service);
        let installed = self.reader.installed(name) == Some(true);
        if installed && !silent && self.reader.is_silent() {
            return Err(anyhow!("{SILENT}, so nothing was changed"));
        }
        if installed || silent {
            return Err(ui::wrong_use(format!(
                "the formula {name} has no service, so there is nothing to start"
            )));
        }
        if in_index.is_none() && !self.in_repo(name) && plain == name && self.index.is_some() {
            return Err(ui::not_found(format!(
                "Homebrew has no formula {name:?}; heimr search finds the right name"
            )));
        }
        if !self.in_repo(name) {
            notes.push(self.formula_note(&plain, "its formula is not installed"));
        }
        Ok(Found {
            kind: ServiceKind::Brew,
            name: in_index.map_or(name, |p| p.name.as_str()).to_string(),
            notes,
        })
    }

    fn formula_note(&self, plain: &str, why: &str) -> String {
        format!(
            "{why}; heimr add {} lists it as well",
            shell_quote(&plain.to_lowercase())
        )
    }

    fn agent(&self, label: &str) -> Result<Found> {
        let ctx = self.ctx;
        if let Some(why) = launchd::label_problem(label) {
            return Err(ui::wrong_use(format!("{label:?} {why}")));
        }
        let rel = launchd::rel(label);
        let on_this_mac = self.elsewhere.is_none();
        if let Some(why) = services::link_problem(ctx, &rel).filter(|_| on_this_mac) {
            return Err(ui::wrong_use(why));
        }
        let copy = self.copy(&rel);
        let paths = [
            on_this_mac.then(|| ctx.home.join(&rel)),
            copy.as_ref()
                .filter(|c| c.link.is_none())
                .map(|c| c.path.clone()),
        ];
        for path in paths.iter().flatten() {
            if let Some(why) = services::copy_problem(ctx, path, label) {
                let shown = ui::tilde(&ctx.home, path);
                return Err(ui::wrong_use(format!("{shown} {why}")));
            }
        }
        let here = ctx.sys.exists(&ctx.home.join(&rel));
        let mut notes = Vec::new();
        if copy.is_none() && here {
            notes.push(format!(
                "heimr does not manage ~/{rel} yet, so other Macs do not receive it; heimr files add {} changes that",
                shell_quote(&format!("~/{rel}"))
            ));
        }
        if copy.is_none() && !here {
            notes.push(format!(
                "there is no ~/{rel} yet, and until there is, heimr leaves the agent unchanged"
            ));
        }
        Ok(Found {
            kind: ServiceKind::Agent,
            name: label.to_string(),
            notes,
        })
    }
}

pub(crate) fn first_state(state: &mut State, reader: &Reader, id: &EntryId) {
    let EntryId::Service(kind, name) = id else {
        return;
    };
    match reader.read(*kind, name) {
        Ok(seen) => state.set(&id.key(), crate::model::canon_opt(&seen.state.val())),
        Err(_) => state.forget(&id.key()),
    }
}

fn add_one(ctx: &Ctx, doc: &mut DocumentMut, found: &Found, layer: &Layer) -> Result<bool> {
    let place = Place::of((found.kind, &found.name));
    let label = found.kind.label(&found.name);
    let upto = layers::through(&ctx.chain(), layer).unwrap_or_else(|| vec![layer.clone()]);
    let cleared = place.drop_exclusion(doc, layer);
    if let Some((from, true)) = place.decided(ctx, doc, &upto) {
        ui::mark(
            if cleared { Mark::Ok } else { Mark::Skip },
            &match cleared {
                true => format!(
                    "{label} reaches {} again from {}",
                    layer.label(),
                    from.label()
                ),
                false => format!("{label} is already in the repo for {}", from.label()),
            },
        );
    } else {
        place.add_line(doc, layer, &found.name)?;
        ui::mark(Mark::Ok, &format!("added {label} to {}", layer.label()));
    }
    for note in &found.notes {
        ui::note(note);
    }
    let here = ctx.rank(layer).is_some();
    let decided = here.then(|| place.decided(ctx, doc, &ctx.chain()));
    if let Some((above, false)) = decided.flatten() {
        ui::note(&format!("{} leaves {label} out on this Mac", above.label()));
        return Ok(false);
    }
    Ok(here)
}

pub fn add(ctx: &Ctx, state: &mut State, named: Named, to: Option<&str>) -> Result<i32> {
    let mut doc = ctx.load_doc()?;
    let given = to.map(|to| ctx.layer_from(to)).transpose()?;
    let reading = ui::Spinner::start("reading the services");
    let finder = Finder::new(ctx, given.as_ref());
    let found = finder.all(named);
    reading.stop();
    let found = found?;
    let before = doc.to_string();
    let (mut fresh, mut new) = (Vec::new(), 0);
    let mut used = false;
    for f in &found {
        let place = Place::of((f.kind, &f.name));
        let layer = given.clone().unwrap_or_else(|| place.home(ctx, &doc));
        let earlier = doc.to_string();
        used |= add_one(ctx, &mut doc, f, &layer)?;
        if doc.to_string() == earlier {
            continue;
        }
        new += 1;
        if ctx.rank(&layer).is_some() {
            fresh.push(EntryId::Service(f.kind, f.name.clone()));
        }
    }
    let changed = doc.to_string() != before;
    if changed && first_in_repo(ctx) {
        ui::note(&format!(
            "a heimr older than {SINCE} does not support [services] and applies nothing until it is updated"
        ));
    }
    if changed {
        ctx.save_doc(&doc)?;
        let now = ctx.after_edit()?;
        let reader = Reader::new(&now);
        for id in &fresh {
            first_state(state, &reader, id);
        }
        state.save(ctx.sys)?;
    }
    if used {
        next_step(ctx);
    } else {
        ui::note("this Mac does not use that entry, so nothing starts here");
    }
    ui::done(
        if changed { Mark::Ok } else { Mark::Skip },
        &match changed {
            true => format!("Listed {} in {CONFIG_FILE}.", n(new, "service", "services")),
            false => format!("Nothing to add to {CONFIG_FILE}."),
        },
    );
    Ok(0)
}

pub(crate) fn first_in_repo(ctx: &Ctx) -> bool {
    let layers = ctx.config.all_layers();
    layers.iter().all(|(_, l)| l.services.is_none()) && !needs_new_heimr(ctx)
}

pub fn needs_new_heimr(ctx: &Ctx) -> bool {
    let need = ctx.config.requires();
    need.is_some_and(|need| packages::older(need, SINCE) == Some(false))
}

fn next_step(ctx: &Ctx) {
    match switched_off(ctx, AreaKind::Services) {
        Some(off) => ui::note(&off),
        None => ui::hints(&[
            (
                "heimr plan services".into(),
                "shows what would start and which program that is".into(),
            ),
            (
                "heimr apply services".into(),
                "starts it now and at every login".into(),
            ),
        ]),
    }
}

struct Hit {
    kind: ServiceKind,
    name: String,
    layers: Vec<Layer>,
}

impl Hit {
    fn place(&self) -> Place<'_> {
        Place::of((self.kind, &self.name))
    }

    fn label(&self) -> String {
        self.kind.label(&self.name)
    }
}

fn listed(ctx: &Ctx, doc: &DocumentMut, typed: &str, kind: ServiceKind) -> Option<Hit> {
    let plain = plain_name(typed);
    let name = match kind {
        ServiceKind::Brew if ServiceKind::Brew.problem(typed).is_some() => short(&plain),
        _ => typed,
    };
    for name in [typed, name] {
        let place = Place::of((kind, name));
        let mut layers = ctx.config.over_base(ctx.every_layer());
        layers.retain(|l| ctx.table(doc, l).is_some_and(|t| place.listed(t)));
        let spelled = |l: &Layer| place.spelled(ctx.table(doc, l)?);
        if let Some(name) = layers.iter().find_map(spelled) {
            return Some(Hit { kind, name, layers });
        }
    }
    None
}

fn by_other_name(ctx: &Ctx, doc: &DocumentMut, typed: &str) -> Option<Hit> {
    let plain = plain_name(typed);
    let reader = Reader::new(ctx);
    let layers = ctx.config.all_layers();
    let lists = layers.iter().filter_map(|(_, l)| l.services.as_ref());
    let mut names = lists.flat_map(|s| &s.brew);
    let same = names.find(|n| reader.same_formula(n, short(&plain)))?;
    listed(ctx, doc, same, ServiceKind::Brew)
}

fn hit(ctx: &Ctx, doc: &DocumentMut, typed: &str, kind: Option<ServiceKind>) -> Result<Hit> {
    let mut hits: Vec<Hit> = ServiceKind::ALL
        .into_iter()
        .filter(|k| kind.is_none_or(|only| only == *k))
        .filter_map(|k| listed(ctx, doc, typed, k))
        .collect();
    if hits.len() > 1 {
        return Err(ui::wrong_use(format!(
            "{typed:?} is listed as a service of Homebrew and as a launch agent; --brew or --agent selects one of the two"
        )));
    }
    if hits.is_empty() && kind != Some(ServiceKind::Agent) {
        hits.extend(by_other_name(ctx, doc, typed));
    }
    hits.pop().ok_or_else(|| {
        ui::not_found(format!(
            "{CONFIG_FILE} lists no service {typed:?}; heimr services list shows those of this Mac"
        ))
    })
}

fn sources(ctx: &Ctx, hit: &Hit, to: Option<&Layer>) -> Result<Vec<Layer>> {
    let in_base = hit.layers.contains(&Layer::Base);
    if let Some(to) = to {
        if !hit.layers.contains(to) && !in_base {
            return Err(ui::not_found(format!(
                "{} is not listed in {}; it is in {}",
                hit.label(),
                to.label(),
                labels(&hit.layers)
            )));
        }
        return Ok(vec![to.clone()]);
    }
    let mut own = hit.layers.clone();
    own.retain(|l| *l != Layer::Base && ctx.rank(l).is_some());
    if own.is_empty() && !in_base {
        return Err(ui::not_found(format!(
            "{} is listed in {}, which this Mac does not use; --to names the layer to take it from",
            hit.label(),
            labels(&hit.layers)
        )));
    }
    Ok(own)
}

pub fn take_everywhere(ctx: &Ctx, doc: &mut DocumentMut, place: &Place) -> Result<Vec<Layer>> {
    let (mut taken, out) = take_line(ctx, doc, place, &ctx.every_layer(), None)?;
    taken.extend(out);
    Ok(taken)
}

fn lower(ctx: &Ctx, layer: &Layer) -> Vec<Layer> {
    if ctx.rank(layer).is_some() {
        return ctx.below(layer);
    }
    match layer {
        Layer::Machine(m) => layers::below(&ctx.config.chain_for(m), layer),
        _ => ctx.config.over_base(vec![Layer::Shared]),
    }
}

pub fn take_from(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    place: &Place,
    layer: &Layer,
) -> Result<Vec<Layer>> {
    let dropped = place.drop_line(doc, layer);
    let below = place.decided(ctx, doc, &lower(ctx, layer));
    let already = ctx.table(doc, layer).is_some_and(|t| place.excluded(t));
    let excludes = !already && below.is_some_and(|(_, lists)| lists);
    if excludes {
        place.add_line(doc, layer, &format!("-{}", place.name))?;
    }
    Ok(match dropped || excludes {
        true => vec![layer.clone()],
        false => Vec::new(),
    })
}

fn take_line(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    place: &Place,
    from: &[Layer],
    to: Option<&Layer>,
) -> Result<(Vec<Layer>, Option<Layer>)> {
    let mut removed = from.to_vec();
    removed.retain(|l| place.drop_line(doc, l));
    let in_base = ctx
        .table(doc, &Layer::Base)
        .is_some_and(|t| place.listed(t));
    let layer = to.cloned().unwrap_or(Layer::Shared);
    let already = ctx.table(doc, &layer).is_some_and(|t| place.excluded(t));
    if !in_base || already {
        return Ok((removed, None));
    }
    place.add_line(doc, &layer, &format!("-{}", place.name))?;
    Ok((removed, Some(layer)))
}

type Plan = (Hit, Vec<Layer>);

fn plans(ctx: &Ctx, doc: &DocumentMut, named: Named, to: Option<&Layer>) -> Result<Vec<Plan>> {
    let mut out: Vec<Plan> = Vec::new();
    for typed in unique(named.names) {
        let hit = hit(ctx, doc, typed, named.kind)?;
        let again = |(h, _): &Plan| same_service((h.kind, &h.name), (hit.kind, &hit.name));
        if !out.iter().any(again) {
            let from = sources(ctx, &hit, to)?;
            out.push((hit, from));
        }
    }
    Ok(out)
}

pub fn remove(
    ctx: &Ctx,
    state: &mut State,
    named: Named,
    to: Option<&str>,
    stop: bool,
) -> Result<i32> {
    if let Some(off) = stop.then(|| unable(ctx)).flatten() {
        ui::failure(&off);
        return Ok(2);
    }
    let mut doc = ctx.load_doc()?;
    let to = to.map(|to| ctx.existing_layer(to)).transpose()?;
    let plans = plans(ctx, &doc, named, to.as_ref())?;
    let (mut gone, mut taken) = (Vec::new(), 0);
    for (hit, from) in &plans {
        let place = hit.place();
        let (removed, out) = take_line(ctx, &mut doc, &place, from, to.as_ref())?;
        removed_line(hit, &removed, out.as_ref());
        taken += usize::from(!removed.is_empty() || out.is_some());
        if place.applies(ctx, &doc, &ctx.chain()) {
            ui::note(&format!("{} is still set for this Mac", hit.label()));
        } else {
            gone.push(hit);
        }
    }
    ctx.save_doc(&doc)?;
    for hit in &gone {
        state.forget(&EntryId::Service(hit.kind, hit.name.clone()).key());
    }
    state.save(ctx.sys)?;
    let code = after_removal(ctx, &gone, stop)?;
    let kept = stop && gone.len() < plans.len();
    if kept {
        ui::warn("what is still set for this Mac was not stopped");
    }
    let count = n(taken, "service", "services");
    match taken {
        0 => ui::done(
            Mark::Skip,
            &format!("Nothing to take out of {CONFIG_FILE}."),
        ),
        _ => ui::done(Mark::Ok, &format!("Took {count} out of {CONFIG_FILE}.")),
    }
    Ok(if kept { 1 } else { code })
}

fn removed_line(hit: &Hit, removed: &[Layer], out: Option<&Layer>) {
    let label = hit.label();
    if !removed.is_empty() {
        ui::mark(
            Mark::Ok,
            &format!("removed {label} from {}", labels(removed)),
        );
    }
    match out {
        Some(layer) => ui::mark(
            Mark::Ok,
            &format!(
                "{} leaves {label} out with \"-{}\", because {} lists it",
                layer.label(),
                hit.name,
                Layer::Base.label()
            ),
        ),
        None if removed.is_empty() => ui::mark(
            Mark::Skip,
            &format!("{label} is already left out in {CONFIG_FILE}"),
        ),
        None => {}
    }
}

fn after_removal(ctx: &Ctx, gone: &[&Hit], stop: bool) -> Result<i32> {
    let now = ctx.after_edit()?;
    let reader = Reader::new(&now);
    let mut code = 0;
    for hit in gone {
        let (up, at_login) = match reader.read(hit.kind, &hit.name) {
            Ok(seen) => (seen.state.up(), seen.at_login),
            Err(why) if stop => {
                ui::warn(&format!("{} was not stopped: {why}", hit.label()));
                code = 1;
                (false, false)
            }
            Err(_) => (false, false),
        };
        if stop && (up || at_login) {
            if !act(&reader, Verb::Stop, (hit.kind, &hit.name)) {
                code = 1;
            }
        } else if up || at_login {
            ui::note(&match up {
                true => format!("{} keeps running on this Mac", hit.label()),
                false => format!(
                    "{} is not running, but it starts at the next login",
                    hit.label()
                ),
            });
            ui::hint(
                &format!(
                    "heimr services stop {}{}",
                    flag_for(hit.kind),
                    shell_quote(&hit.name)
                ),
                "stops it, now and at the next login",
            );
        }
    }
    Ok(code)
}

fn flag_for(kind: ServiceKind) -> &'static str {
    match kind {
        ServiceKind::Brew => "",
        ServiceKind::Agent => "--agent ",
    }
}

fn unable(ctx: &Ctx) -> Option<Failure> {
    if let Some(off) = switched_off(ctx, AreaKind::Services) {
        return Some(Failure {
            what: "heimr leaves services unchanged on this Mac".into(),
            why: vec![off],
            commands: Vec::new(),
        });
    }
    (!Reader::new(ctx).session()).then(|| Failure {
        what: "services cannot be started or stopped now".into(),
        why: vec![format!(
            "{NO_SESSION}; log in at the screen, then run the command again"
        )],
        commands: Vec::new(),
    })
}

fn target(
    finder: &Finder,
    typed: &str,
    kind: Option<ServiceKind>,
) -> Result<(ServiceKind, String)> {
    let ctx = finder.ctx;
    let plain = plain_name(typed);
    let name = short(&plain);
    let wanted = |k: ServiceKind| kind.is_none_or(|only| only == k);
    let formula = wanted(ServiceKind::Brew)
        .then(|| finder.known(name))
        .flatten()
        .or_else(|| {
            let listed = services::listed_name(&ctx.desired, ServiceKind::Brew, name);
            listed.filter(|_| wanted(ServiceKind::Brew)).cloned()
        });
    let ours = services::listed_name(&ctx.desired, ServiceKind::Agent, typed).is_some()
        || services::own_agents(ctx).iter().any(|l| l == typed);
    match (formula, ours && wanted(ServiceKind::Agent)) {
        (Some(_), true) => Err(ui::wrong_use(format!(
            "{typed:?} is both a service of Homebrew and a launch agent; --brew or --agent selects one of the two"
        ))),
        (Some(name), false) => Ok((ServiceKind::Brew, name)),
        (None, true) => Ok((ServiceKind::Agent, typed.to_string())),
        (None, false) if wanted(ServiceKind::Agent) && finder.has_plist(typed) => {
            Err(ui::not_found(format!(
                "heimr does not manage the launch agent {typed}; heimr services add {} lists it first",
                shell_quote(typed)
            )))
        }
        (None, false) if wanted(ServiceKind::Brew) && finder.reader.is_silent() => {
            Err(anyhow!("{SILENT}, so nothing was changed"))
        }
        (None, false) => Err(ui::not_found(format!(
            "there is no service {typed:?} on this Mac; heimr services list shows them"
        ))),
    }
}

fn act(reader: &Reader, verb: Verb, (kind, name): (ServiceKind, &str)) -> bool {
    let label = kind.label(name);
    let working = ui::Spinner::start(&format!("{} {label}", verb.doing()));
    let done = match verb {
        Verb::Stop => services::stop(reader, kind, name),
        Verb::Start | Verb::Restart => services::start(reader, kind, name),
    };
    let now = done
        .is_ok()
        .then(|| Reader::new(reader.ctx()).read(kind, name));
    working.stop();
    if let Err(why) = done {
        ui::mark(Mark::Fail, &format!("{label}: {why}"));
        return false;
    }
    match now {
        Some(Ok(seen)) if verb == Verb::Stop && kind == ServiceKind::Brew && comes_back(&seen) => {
            ui::mark(
                Mark::Fail,
                &format!("{label}: it still starts at the next login"),
            );
            false
        }
        Some(Ok(seen)) if seen.state.up() == (verb != Verb::Stop) => {
            let about = seen.about.clone().unwrap_or_default();
            if verb != Verb::Stop && seen.state == Runs::Fails {
                ui::mark(
                    Mark::Fail,
                    &format!("{label}: {}, but it fails: {about}", verb.done()),
                );
                return false;
            }
            ui::mark(Mark::Ok, &format!("{} {label}", verb.done()));
            true
        }
        Some(Ok(seen)) => {
            let words = services::state_words(
                &EntryId::Service(kind, name.to_string()),
                seen.state.val().as_ref(),
            );
            ui::mark(Mark::Fail, &format!("{label}: it is still {words}"));
            false
        }
        _ => {
            ui::mark(
                Mark::Warn,
                &format!("{label}: no error, but heimr could not read its state afterwards"),
            );
            false
        }
    }
}

fn comes_back(seen: &services::Seen) -> bool {
    seen.at_login && !seen.state.up()
}

fn nothing_to_do(verb: Verb, now: &services::Seen) -> Option<&'static str> {
    match verb {
        Verb::Start if now.state == Runs::Runs => Some("runs already, now and at every login"),
        Verb::Stop if !now.state.up() && !now.at_login => Some("is stopped already"),
        _ => None,
    }
}

pub fn run(ctx: &Ctx, state: &mut State, named: Named, verb: Verb) -> Result<i32> {
    if let Some(failure) = unable(ctx) {
        ui::failure(&failure);
        return Ok(2);
    }
    let reading = ui::Spinner::start("reading the services");
    let finder = Finder {
        ctx,
        reader: Reader::new(ctx),
        index: None,
        elsewhere: None,
    };
    let targets: Result<Vec<(ServiceKind, String)>> = unique(named.names)
        .into_iter()
        .map(|name| target(&finder, name, named.kind))
        .collect();
    reading.stop();
    let mut targets = targets?;
    targets.sort();
    targets.dedup();
    let (mut failed, mut done) = (0, 0);
    for (kind, name) in &targets {
        let now = finder.reader.read(*kind, name).ok();
        let idle = |now: services::Seen| Some((nothing_to_do(verb, &now)?, now));
        if let Some((words, now)) = now.and_then(idle) {
            services::forget_steps(ctx, *kind, &now);
            ui::mark(Mark::Skip, &format!("{} {words}", kind.label(name)));
            continue;
        }
        if !act(&finder.reader, verb, (*kind, name)) {
            failed += 1;
            continue;
        }
        done += 1;
        let id = EntryId::Service(*kind, name.clone());
        let listed = services::listed_name(&ctx.desired, *kind, name).is_some();
        if listed && verb == Verb::Stop {
            still_listed(ctx, state, &id)?;
        } else if listed {
            crate::commands::settle_entry(ctx, state, &id)?;
        }
    }
    state.save(ctx.sys)?;
    Ok(summed_up(verb, targets.len(), done, failed))
}

fn summed_up(verb: Verb, all: usize, done: usize, failed: usize) -> i32 {
    if failed > 0 {
        let all = n(all, "service", "services");
        let text = format!("{failed} of {all} could not be {}.", verb.done());
        ui::done(Mark::Fail, &text);
        return 1;
    }
    if done == 0 {
        ui::done(Mark::Skip, &format!("Nothing to {}.", verb.name()));
        return 0;
    }
    let done = n(done, "service", "services");
    ui::done(Mark::Ok, &format!("{} {done}.", verb.summary()));
    0
}

fn still_listed(ctx: &Ctx, state: &mut State, id: &EntryId) -> Result<()> {
    let EntryId::Service(kind, name) = id else {
        return Ok(());
    };
    if crate::commands::settle_entry(ctx, state, id)? == Some(Status::Apply) {
        ui::note(&format!(
            "the repo still lists {}, so the next heimr apply starts it again",
            kind.label(name)
        ));
        ui::hint(
            &format!(
                "heimr services remove {}{}",
                flag_for(*kind),
                shell_quote(name)
            ),
            "removes it from the repo",
        );
    }
    Ok(())
}
