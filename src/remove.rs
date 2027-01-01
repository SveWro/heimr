use crate::areas::packages::{self, Leftover, PackageKind};
use crate::areas::services::{listed_name, ServiceKind};
use crate::areas::AreaKind;
use crate::config::same_listed;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::EntryId;
use crate::prune::short;
use crate::service_lists::Place;
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::Result;
use toml_edit::{DocumentMut, Item, Value};

#[derive(Clone, Copy, Debug)]
pub struct Removal<'a> {
    pub name: &'a str,
    pub kind: Option<&'a str>,
    pub to: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
struct Hit {
    kind: PackageKind,
    listed: String,
    spellings: Vec<String>,
    display: String,
    layers: Vec<Layer>,
}

impl Hit {
    fn also(&mut self, listed: String, layer: &Layer) {
        if !self.spellings.contains(&listed) {
            self.spellings.push(listed);
        }
        if !self.layers.contains(layer) {
            self.layers.push(layer.clone());
        }
    }

    fn label(&self) -> String {
        match self.kind {
            PackageKind::Mas => format!("App Store {} ({})", self.display, self.listed),
            k => format!("{k} {}", self.listed),
        }
    }

    fn in_base(&self) -> bool {
        self.layers.contains(&Layer::Base)
    }

    fn in_layers(&self) -> String {
        labels(&self.layers)
    }

    fn holds(&self, v: &Value) -> bool {
        !excludes(v) && packages::entry_matches(self.kind, v, &self.listed)
    }
}

fn labels(layers: &[Layer]) -> String {
    layers
        .iter()
        .map(Layer::label)
        .collect::<Vec<_>>()
        .join(", ")
}

fn excludes(v: &Value) -> bool {
    tomlutil::value_name(v).starts_with('-')
}

fn homebrew(kind: PackageKind) -> bool {
    matches!(
        kind,
        PackageKind::Formula | PackageKind::Cask | PackageKind::Tap
    )
}

fn listed_as(kind: PackageKind, v: &Value) -> Option<(String, String)> {
    if excludes(v) {
        return None;
    }
    let name = tomlutil::value_name(v);
    if matches!(kind, PackageKind::Formula | PackageKind::Cask) {
        let name = crate::config::plain_name(&name);
        return Some((name.clone(), name));
    }
    if kind != PackageKind::Mas {
        return Some((name.clone(), name));
    }
    let id = v
        .as_inline_table()
        .and_then(|t| t.get("id"))
        .and_then(Value::as_integer)?;
    Some((id.to_string(), name))
}

fn names(kind: PackageKind, listed: &str, display: &str, wanted: &str) -> bool {
    if listed == wanted {
        return true;
    }
    match kind {
        PackageKind::Mas => display.eq_ignore_ascii_case(wanted),
        k if homebrew(k) => {
            let w = wanted.to_lowercase();
            let plain = crate::config::plain_name(&w);
            let listed = listed.to_lowercase();
            if w != plain {
                let want = if w.starts_with("homebrew/cask/") {
                    PackageKind::Cask
                } else {
                    PackageKind::Formula
                };
                return k == want && listed == plain;
            }
            listed == plain
                || (k != PackageKind::Tap && listed.rsplit('/').next() == Some(plain.as_str()))
        }
        _ => same_listed(kind, listed, wanted),
    }
}

fn list_of<'a>(
    ctx: &'a Ctx,
    doc: &'a DocumentMut,
    layer: &Layer,
    kind: PackageKind,
) -> Vec<&'a Value> {
    ctx.table(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["packages"]))
        .and_then(|p| p.get(kind.list_key()))
        .and_then(Item::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

fn find(ctx: &Ctx, doc: &DocumentMut, wanted: &str, kind: Option<PackageKind>) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    for k in PackageKind::ALL {
        if kind.is_some_and(|only| only != k) {
            continue;
        }
        for layer in ctx.config.over_base(ctx.every_layer()) {
            for v in list_of(ctx, doc, &layer, k) {
                let Some((listed, display)) = listed_as(k, v) else {
                    continue;
                };
                if !names(k, &listed, &display, wanted) {
                    continue;
                }
                let known = hits
                    .iter_mut()
                    .find(|h| h.kind == k && same_listed(k, &h.listed, &listed));
                match known {
                    Some(h) => h.also(listed, &layer),
                    None => hits.push(Hit {
                        kind: k,
                        spellings: vec![listed.clone()],
                        listed,
                        display,
                        layers: vec![layer.clone()],
                    }),
                }
            }
        }
    }
    let exact: Vec<Hit> = hits
        .iter()
        .filter(|h| h.spellings.iter().any(|s| s == wanted))
        .cloned()
        .collect();
    if exact.is_empty() {
        hits
    } else {
        exact
    }
}

pub(crate) fn listed(
    ctx: &Ctx,
    doc: &DocumentMut,
    wanted: &str,
) -> Vec<(String, PackageKind, String)> {
    let mut hits = find(ctx, doc, wanted, None);
    for hit in &mut hits {
        if leaves_out(ctx, doc, &Layer::Shared, hit) {
            hit.layers.retain(|l| *l != Layer::Base);
        }
    }
    hits.retain(|hit| !hit.layers.is_empty());
    hits.iter()
        .map(|hit| (hit.label(), hit.kind, hit.in_layers()))
        .collect()
}

fn no_hit(ctx: &Ctx, wanted: &str, kind: Option<PackageKind>) -> anyhow::Error {
    let what = kind.map_or_else(|| "package".to_string(), |k| k.to_string());
    let file = ui::tilde(&ctx.home, &ctx.config_path());
    let shown = crate::commands::switched_off(ctx, AreaKind::Packages).is_none()
        && ctx.desired.has_packages();
    let place = if shown {
        format!("`heimr status packages --all` shows the packages of this Mac, and {file} has those of every Mac")
    } else {
        format!("{file} has the names of all listed packages")
    };
    ui::not_found(format!(
        "{CONFIG_FILE} lists no {what} named {wanted:?}; {place}"
    ))
}

fn one_hit(ctx: &Ctx, hits: Vec<Hit>, wanted: &str, kind: Option<PackageKind>) -> Result<Hit> {
    let mut hits = hits.into_iter();
    let Some(first) = hits.next() else {
        return Err(no_hit(ctx, wanted, kind));
    };
    let others: Vec<Hit> = hits.collect();
    if others.is_empty() {
        return Ok(first);
    }
    let mut all = vec![format!("{} in {}", first.label(), first.in_layers())];
    all.extend(
        others
            .iter()
            .map(|h| format!("{} in {}", h.label(), h.in_layers())),
    );
    Err(ui::wrong_use(format!(
        "{wanted:?} names more than one entry: {}; name it in full or pass --type",
        all.join("; ")
    )))
}

fn targets(ctx: &Ctx, hit: &Hit, to: Option<&str>) -> Result<Vec<Layer>> {
    if let Some(to) = to {
        let layer = ctx.existing_layer(to)?;
        if !hit.layers.contains(&layer) && !hit.in_base() {
            return Err(ui::not_found(format!(
                "{} is not listed in {}; it is in {}",
                hit.label(),
                layer.label(),
                hit.in_layers()
            )));
        }
        return Ok(vec![layer]);
    }
    let own: Vec<Layer> = hit
        .layers
        .iter()
        .filter(|l| **l != Layer::Base && ctx.rank(l).is_some())
        .cloned()
        .collect();
    if own.is_empty() && !hit.in_base() {
        return Err(ui::not_found(format!(
            "{} is listed in {}, which this Mac does not use; --to names the layer to take it from",
            hit.label(),
            hit.in_layers()
        )));
    }
    Ok(own)
}

fn drop_from(doc: &mut DocumentMut, layer: &Layer, hit: &Hit) -> bool {
    tomlutil::layer_table_mut(doc, layer, false)
        .map(|t| packages::retain_list(t, hit.kind.list_key(), &|v| !hit.holds(v)))
        .unwrap_or(false)
}

fn leaves_out(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, hit: &Hit) -> bool {
    let excluded = |v: &&Value| packages::exclusion_matches(hit.kind, v, &hit.listed, &hit.display);
    list_of(ctx, doc, layer, hit.kind).iter().any(excluded)
}

fn leave_out(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    hit: &Hit,
    to: Option<&str>,
) -> Result<Option<Layer>> {
    if !hit.in_base() {
        return Ok(None);
    }
    let layer = to.map_or(Ok(Layer::Shared), |to| ctx.existing_layer(to))?;
    if leaves_out(ctx, doc, &layer, hit) {
        return Ok(None);
    }
    let text = Value::from(format!("-{}", hit.listed));
    let added = packages::add_package(doc, &layer, hit.kind, text)?;
    Ok(added.then_some(layer))
}

fn everywhere_note(ctx: &Ctx, touched: &[Layer], removed: &[Layer]) {
    if !touched.contains(&Layer::Shared) || ctx.other_machines().is_empty() {
        return;
    }
    let why = if removed.contains(&Layer::Shared) {
        "listed it"
    } else {
        "applies to every Mac"
    };
    ui::note(&format!("shared {why}, so it leaves the list of every Mac"));
}

fn outcome(hit: &Hit, removed: &[Layer], excluded: Option<&Layer>) -> (Mark, String) {
    let left_out = excluded.map(|l| {
        format!(
            "{} leaves it out with \"-{}\", because {} lists it",
            l.label(),
            hit.listed,
            Layer::Base.label()
        )
    });
    let taken = format!("Removed {} from {}", hit.label(), labels(removed));
    match (removed.is_empty(), left_out) {
        (true, None) => (
            Mark::Skip,
            format!("{} is already left out in {CONFIG_FILE}.", hit.label()),
        ),
        (true, Some(why)) => (Mark::Ok, format!("{}: {why}.", hit.label())),
        (false, None) => (Mark::Ok, format!("{taken} in {CONFIG_FILE}.")),
        (false, Some(why)) => (Mark::Ok, format!("{taken} in {CONFIG_FILE}; {why}.")),
    }
}

fn drop_exclusions(ctx: &Ctx, doc: &mut DocumentMut, hit: &Hit) -> Vec<(String, Vec<Layer>)> {
    let mut cleared: Vec<(String, Vec<Layer>)> = Vec::new();
    for layer in ctx.every_layer() {
        let taken = tomlutil::layer_table_mut(doc, &layer, false)
            .map(|t| packages::take_exclusions(t, hit.kind, &hit.listed, &hit.display))
            .unwrap_or_default();
        for text in taken {
            match cleared.iter_mut().find(|(known, _)| *known == text) {
                Some((_, layers)) if layers.contains(&layer) => {}
                Some((_, layers)) => layers.push(layer.clone()),
                None => cleared.push((text, vec![layer.clone()])),
            }
        }
    }
    cleared
}

fn installed_note(ctx: &Ctx, hit: &Hit, removed: &[Layer], still_used: bool) {
    if !removed.iter().any(|l| ctx.rank(l).is_some()) {
        ui::note("this Mac did not use that layer, so nothing changes here");
        return;
    }
    if still_used {
        ui::note("this Mac still uses it, so nothing changes here");
        return;
    }
    if let Some(off) = crate::commands::switched_off(ctx, AreaKind::Packages) {
        ui::note(&off);
        return;
    }
    let reading = ui::Spinner::start("reading what is installed");
    let left = packages::left_after_removal(ctx, hit.kind, &hit.listed);
    reading.stop();
    match left {
        Ok(Leftover::Unlisted(name)) => {
            ui::note(
                "what is installed remains installed; heimr status shows it as not in the repo from now on",
            );
            if matches!(hit.kind, PackageKind::Formula | PackageKind::Cask) {
                ui::hint(
                    &format!("heimr prune {}", crate::output::shell_quote(&name)),
                    "previews removing it from this Mac; --yes removes it",
                );
            }
        }
        Ok(Leftover::Nothing) => {
            ui::note("it is not installed on this Mac, so nothing changes here");
        }
        Ok(Leftover::Installed) | Err(_) => ui::note("what is installed remains installed"),
    }
}

fn service_of(hit: &Hit) -> Place<'_> {
    Place::of((ServiceKind::Brew, short(&hit.listed)))
}

fn service_along(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    hit: &Hit,
    excluded: Option<&Layer>,
) -> Result<Vec<Layer>> {
    if hit.kind != PackageKind::Formula {
        return Ok(Vec::new());
    }
    match excluded {
        None | Some(Layer::Shared) => {
            crate::service_commands::take_everywhere(ctx, doc, &service_of(hit))
        }
        Some(layer) => crate::service_commands::take_from(ctx, doc, &service_of(hit), layer),
    }
}

fn service_note(ctx: &Ctx, hit: &Hit, along: &[Layer]) {
    let service = service_of(hit);
    if !along.is_empty() {
        ui::note(&format!(
            "its service leaves {} as well; what runs keeps running until heimr services stop {}",
            labels(along),
            service.name
        ));
    } else if hit.kind == PackageKind::Formula
        && listed_name(&ctx.desired, ServiceKind::Brew, service.name).is_some()
    {
        ui::note(&format!(
            "its service is still listed for this Mac; heimr services remove {} removes it from the list",
            service.name
        ));
    }
}

pub fn remove(ctx: &Ctx, state: &mut State, removal: Removal) -> Result<i32> {
    let kind = removal
        .kind
        .map(|k| {
            PackageKind::parse(k).ok_or_else(|| {
                ui::wrong_use(
                    "--type must be formula, cask, tap, mas, vscode, cargo, go, npm or uv",
                )
            })
        })
        .transpose()?;
    let mut doc = ctx.load_doc()?;
    let hit = one_hit(ctx, find(ctx, &doc, removal.name, kind), removal.name, kind)?;
    let layers = targets(ctx, &hit, removal.to)?;
    let removed: Vec<Layer> = layers
        .into_iter()
        .filter(|l| drop_from(&mut doc, l, &hit))
        .collect();
    let excluded = leave_out(ctx, &mut doc, &hit, removal.to)?;
    let left: Vec<Layer> = hit
        .layers
        .iter()
        .filter(|l| **l != Layer::Base && !removed.contains(l))
        .cloned()
        .collect();
    let cleared = match left.is_empty() && !hit.in_base() {
        true => drop_exclusions(ctx, &mut doc, &hit),
        false => Vec::new(),
    };
    let gone = left.is_empty() && (!hit.in_base() || excluded.is_some());
    let along = match gone {
        true => service_along(ctx, &mut doc, &hit, excluded.as_ref())?,
        false => Vec::new(),
    };
    let still_used = crate::search::machine_gets(ctx, &doc, &ctx.machine, hit.kind, &hit.listed)?;
    ctx.save_doc(&doc)?;
    let touched: Vec<Layer> = removed.iter().chain(&excluded).cloned().collect();
    everywhere_note(ctx, &touched, &removed);
    if !left.is_empty() {
        ui::note(&format!("{} still lists it", labels(&left)));
    }
    for (text, layers) in &cleared {
        ui::note(&format!(
            "removed the exclusion {text} from {}, which has nothing left to exclude",
            labels(layers)
        ));
    }
    service_note(ctx, &hit, &along);
    if !touched.is_empty() {
        installed_note(ctx, &hit, &touched, still_used);
    }
    let kept = hit.in_base() && still_used;
    if !kept && !left.iter().any(|l| ctx.rank(l).is_some()) {
        for listed in &hit.spellings {
            state.forget(&EntryId::Package(hit.kind, listed.clone()).key());
        }
        state.save(ctx.sys)?;
    }
    let (mark, text) = outcome(&hit, &removed, excluded.as_ref());
    ui::done(mark, &text);
    Ok(0)
}
