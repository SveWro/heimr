use crate::areas::packages::{self, PackageKind};
use crate::areas::AreaKind;
use crate::config::{plain_name, same_listed};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::prune::{Here, Known};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::Result;
use toml_edit::{Array, DocumentMut, Item, Value};

const LIST: &str = "ignore";

struct Typed {
    kind: Option<PackageKind>,
    name: String,
}

fn typed(given: &str) -> Result<Typed> {
    let text = crate::unicode::composed(given.trim());
    let parted = PackageKind::ALL.into_iter().find_map(|k| {
        let rest = text.strip_prefix(k.name())?.strip_prefix(['/', ' '])?;
        Some((k, rest.trim().to_string()))
    });
    let (kind, name) = parted.map_or((None, text), |(k, rest)| (Some(k), rest));
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(ui::wrong_use(format!(
            "{given:?} is not the name of a package"
        )));
    }
    Ok(Typed { kind, name })
}

fn id_after_title(given: &Typed) -> Option<Typed> {
    let (title, id) = given.name.strip_suffix(')')?.rsplit_once(" (")?;
    let shown = given.kind == Some(PackageKind::Mas) && !title.is_empty();
    (shown && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| Typed {
        kind: given.kind,
        name: id.to_string(),
    })
}

fn same(a: &str, b: &str) -> bool {
    same_listed(PackageKind::Formula, &plain_name(a), &plain_name(b))
}

fn same_for(here: &[Known], a: &str, b: &str) -> bool {
    let (a, b) = (plain_name(a), plain_name(b));
    match here {
        [] => same(&a, &b),
        _ => here.iter().all(|k| same_listed(k.kind, &a, &b)),
    }
}

fn names_in(ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> Vec<String> {
    ctx.table(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["packages"]))
        .and_then(|p| p.get(LIST))
        .and_then(Item::as_array)
        .map(|a| a.iter().map(tomlutil::value_name).collect())
        .unwrap_or_default()
}

fn holds(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, name: &str) -> bool {
    holds_for(ctx, doc, layer, (name, &[]))
}

fn holds_for(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, (name, here): (&str, &[Known])) -> bool {
    let names = names_in(ctx, doc, layer);
    names.iter().any(|n| same_for(here, n, name))
}

fn leaves_out(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, name: &str) -> bool {
    names_in(ctx, doc, layer)
        .iter()
        .any(|n| n.strip_prefix('-').is_some_and(|n| same(n, name)))
}

fn deciding(ctx: &Ctx, doc: &DocumentMut, layers: &[Layer], name: &str) -> Option<Layer> {
    deciding_for(ctx, doc, layers, (name, &[]))
}

fn deciding_for(
    ctx: &Ctx,
    doc: &DocumentMut,
    layers: &[Layer],
    (name, here): (&str, &[Known]),
) -> Option<Layer> {
    let mut by = None;
    for layer in layers {
        if holds_for(ctx, doc, layer, (name, here)) {
            by = by.or(Some(layer.clone()));
        } else if leaves_out(ctx, doc, layer, name) {
            by = None;
        }
    }
    by
}

fn below(ctx: &Ctx, layer: &Layer) -> Vec<Layer> {
    let mut chain = match layer {
        Layer::Machine(m) => ctx.config.chain_for(m),
        _ => ctx.config.over_base(vec![Layer::Shared]),
    };
    chain.retain(|l| l != layer);
    chain
}

fn insert(doc: &mut DocumentMut, layer: &Layer, name: &str) -> Result<()> {
    let table = tomlutil::packages_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow::anyhow!("cannot open [packages] in {}", layer.label()))?;
    let array = table
        .entry(LIST)
        .or_insert(Item::Value(Value::Array(Array::new())))
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("packages.{LIST} is not an array"))?;
    tomlutil::insert_sorted(array, Value::from(name));
    Ok(())
}

fn drop_name(doc: &mut DocumentMut, layer: &Layer, gone: &dyn Fn(&str) -> bool) -> bool {
    tomlutil::layer_table_mut(doc, layer, false)
        .is_some_and(|t| packages::retain_list(t, LIST, &|v| !gone(&tomlutil::value_name(v))))
}

fn drop_exclusion(doc: &mut DocumentMut, layer: &Layer, name: &str) -> bool {
    drop_name(doc, layer, &|n| {
        n.strip_prefix('-').is_some_and(|n| same(n, name))
    })
}

fn look(ctx: &Ctx) -> Option<Here> {
    if crate::commands::switched_off(ctx, AreaKind::Packages).is_some() {
        return None;
    }
    let reading = ui::Spinner::start("reading what is installed");
    let here = crate::prune::here(ctx);
    reading.stop();
    if here.is_err() {
        ui::note(
            "heimr could not read what is installed on this Mac, so it takes the names as typed",
        );
    }
    here.ok()
}

fn spelled(typed: &Typed, found: &[Known]) -> String {
    let brew = |k: PackageKind| matches!(k, PackageKind::Formula | PackageKind::Cask);
    let from_brew = found.iter().any(|f| brew(f.kind)) || typed.kind.is_some_and(brew);
    let plain = plain_name(&typed.name);
    if from_brew {
        plain.to_lowercase()
    } else {
        plain
    }
}

fn found_here(ctx: &Ctx, here: &Here, given: &Typed) -> Vec<Known> {
    let mut found = here.named(ctx, &given.name);
    found.retain(|f| given.kind.is_none_or(|k| k == f.kind));
    found
}

fn entry_for(ctx: &Ctx, here: Option<&Here>, given: &Typed) -> Result<(String, Vec<Known>)> {
    let found = here.map_or_else(Vec::new, |here| found_here(ctx, here, given));
    if let Some(by_id) = id_after_title(given).filter(|_| found.is_empty()) {
        return entry_for(ctx, here, &by_id);
    }
    let Some(here) = here else {
        return Ok((spelled(given, &[]), Vec::new()));
    };
    let text = spelled(given, &found);
    let mut names: Vec<String> = if found.iter().any(|f| here.directly(ctx, f, &text)) {
        vec![text.clone()]
    } else {
        found.iter().map(|f| f.name.clone()).collect()
    };
    names.sort();
    names.dedup();
    if names.len() > 1 {
        let all: Vec<String> = found
            .iter()
            .map(|f| crate::output::shell_quote(&f.id()))
            .collect();
        return Err(ui::wrong_use(format!(
            "{:?} names more than one package here: {}; give the intended one in this form",
            given.name,
            all.join(", ")
        )));
    }
    let entry = names.pop().unwrap_or(text);
    let hidden = here.covered(ctx, &entry);
    Ok((entry, hidden))
}

struct Ignored {
    entry: String,
    here: Vec<Known>,
    before: Option<Layer>,
    allowed_again: bool,
}

impl Ignored {
    fn said(&self) -> String {
        match self.here.as_slice() {
            [one] if one.name == self.entry => one.label(),
            _ => self.entry.clone(),
        }
    }
}

fn ignore_one(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    (entry, here): (String, Vec<Known>),
) -> Result<Ignored> {
    let allowed_again = drop_exclusion(doc, layer, &entry);
    let wanted = (entry.as_str(), here.as_slice());
    let own = holds_for(ctx, doc, layer, wanted).then(|| layer.clone());
    let before = own.or_else(|| deciding_for(ctx, doc, &below(ctx, layer), wanted));
    if before.is_none() {
        insert(doc, layer, &entry)?;
    }
    Ok(Ignored {
        entry,
        here,
        before,
        allowed_again,
    })
}

fn labels(found: &[Known]) -> String {
    let all: Vec<String> = found.iter().map(Known::label).collect();
    all.join(", ")
}

fn tell_ignored(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, one: &Ignored) {
    let entry = &one.entry;
    for (label, kind, layers) in crate::remove::listed(ctx, doc, entry) {
        let command = format!("heimr remove {} --type {kind}", shell(entry));
        ui::note(&format!(
            "{label} is listed in {layers}, and a Mac that has it from there continues to manage it; `{command}` removes it from the list"
        ));
    }
    if one.here.len() > 1 {
        ui::note(&format!(
            "the list holds names without their kind, so {entry} covers all of these here: {}",
            labels(&one.here)
        ));
    }
    let above = ctx.above(layer);
    if ctx.rank(layer).is_some() {
        for l in above.iter().filter(|l| leaves_out(ctx, doc, l, entry)) {
            ui::note(&format!(
                "{} has \"-{entry}\", so this Mac still shows it; `heimr ignore {} --to {}` changes that",
                l.label(),
                shell(entry),
                l.label()
            ));
        }
    }
    match &one.before {
        Some(_) if one.allowed_again => ui::note(&format!(
            "\"-{entry}\" has been removed from {}, so {entry} is ignored there again",
            layer.label()
        )),
        Some(by) => ui::note(&format!("{entry} is already ignored in {}", by.label())),
        None => {}
    }
}

fn shell(name: &str) -> String {
    crate::output::shell_quote(name)
}

pub fn ignore(ctx: &Ctx, given: &[String], to: &str) -> Result<i32> {
    let layer = ctx.layer_from(to)?;
    let names = given.iter().map(|n| typed(n)).collect::<Result<Vec<_>>>()?;
    let here = look(ctx);
    let mut doc = ctx.load_doc()?;
    let mut all: Vec<Ignored> = Vec::new();
    for name in &names {
        let entry = entry_for(ctx, here.as_ref(), name)?;
        if !all.iter().any(|o| same_for(&o.here, &o.entry, &entry.0)) {
            all.push(ignore_one(ctx, &mut doc, &layer, entry)?);
        }
    }
    let changed: Vec<&Ignored> = all
        .iter()
        .filter(|o| o.before.is_none() || o.allowed_again)
        .collect();
    if !changed.is_empty() {
        ctx.save_doc(&doc)?;
    }
    for one in &all {
        tell_ignored(ctx, &doc, &layer, one);
    }
    if changed.is_empty() {
        ui::done(Mark::Skip, &format!("Nothing to change in {CONFIG_FILE}."));
        return Ok(0);
    }
    let absent = |o: &&&Ignored| o.here.is_empty() && here.is_some();
    let missing: Vec<&str> = changed
        .iter()
        .filter(absent)
        .map(|o| o.entry.as_str())
        .collect();
    if !missing.is_empty() {
        ui::note(&format!(
            "not installed on this Mac under this name: {}",
            missing.join(", ")
        ));
    }
    let said: Vec<String> = changed.iter().map(|o| o.said()).collect();
    ui::done(
        Mark::Ok,
        &format!(
            "{} now ignores {}: heimr status leaves that out, and heimr prune keeps it.",
            layer.label(),
            said.join(", ")
        ),
    );
    Ok(0)
}

struct Shown {
    entry: String,
    from: Vec<Layer>,
    excluded: Option<Layer>,
    left: Option<Layer>,
}

fn entry_to_take(
    ctx: &Ctx,
    doc: &DocumentMut,
    here: Option<&Here>,
    given: &Typed,
) -> Result<String> {
    let mut all: Vec<String> = Vec::new();
    for layer in ctx.config.over_base(ctx.every_layer()) {
        for name in names_in(ctx, doc, &layer) {
            if !name.starts_with('-') && !all.iter().any(|n| same(n, &name)) {
                all.push(name);
            }
        }
    }
    if let Some(exact) = all.iter().find(|n| same(n, &given.name)) {
        return Ok(exact.clone());
    }
    if let Ok((entry, _)) = entry_for(ctx, here, given) {
        if let Some(stored) = all.iter().find(|n| same(n, &entry)) {
            return Ok(stored.clone());
        }
    }
    all.retain(|n| match here {
        Some(here) => here.stands_for(n, &given.name, given.kind),
        None => crate::prune::alike(n, &given.name, given.kind),
    });
    match all.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(ui::not_found(format!(
            "[packages] {LIST} in {CONFIG_FILE} has no {:?}",
            given.name
        ))),
        several => Err(ui::wrong_use(format!(
            "{:?} fits more than one name on the ignore list: {}; name one of them in full",
            given.name,
            several.join(", ")
        ))),
    }
}

fn show_one(ctx: &Ctx, doc: &mut DocumentMut, entry: String, to: Option<&Layer>) -> Result<Shown> {
    let holding: Vec<Layer> = ctx
        .every_layer()
        .into_iter()
        .filter(|l| holds(ctx, doc, l, &entry))
        .collect();
    let mut from = holding.clone();
    from.retain(|l| to.map_or(ctx.rank(l).is_some(), |to| to == l));
    for layer in &from {
        drop_name(doc, layer, &|n| same(n, &entry));
    }
    let target = to.cloned().unwrap_or(Layer::Shared);
    let under = below(ctx, &target);
    let excluded =
        deciding(ctx, doc, &under, &entry).is_some() && !leaves_out(ctx, doc, &target, &entry);
    if excluded {
        insert(doc, &target, &format!("-{entry}"))?;
    }
    let elsewhere: Vec<String> = holding.iter().map(Layer::label).collect();
    if from.is_empty() && !excluded && !leaves_out(ctx, doc, &target, &entry) {
        return Err(ui::not_found(format!(
            "{entry} is on the ignore list of {}; name that layer after --to",
            elsewhere.join(", ")
        )));
    }
    Ok(Shown {
        from,
        excluded: excluded.then_some(target),
        left: deciding(ctx, doc, &ctx.chain(), &entry),
        entry,
    })
}

fn drop_leftovers(ctx: &Ctx, doc: &mut DocumentMut, entry: &str) {
    let mut every = ctx.config.over_base(ctx.every_layer());
    if every.iter().any(|l| holds(ctx, doc, l, entry)) {
        return;
    }
    every.retain(|l| *l != Layer::Base && drop_exclusion(doc, l, entry));
    if !every.is_empty() {
        let all: Vec<String> = every.iter().map(Layer::label).collect();
        ui::note(&format!(
            "removed \"-{entry}\" from {}, which has nothing left to leave out",
            all.join(", ")
        ));
    }
}

fn still_hidden(ctx: &Ctx, doc: &DocumentMut, here: &Here, one: &Shown) -> Result<Vec<String>> {
    let hidden = here.covered(ctx, &one.entry);
    let mut said = Vec::new();
    for name in crate::edit::desired_here(ctx, doc)?.ignore {
        let mut left = here.covered(ctx, &name);
        left.retain(|k| hidden.iter().any(|h| h.id() == k.id()));
        let by = deciding(ctx, doc, &ctx.chain(), &name).filter(|_| !same(&name, &one.entry));
        let (Some(by), false) = (by, left.is_empty()) else {
            continue;
        };
        said.push(format!(
            "{} still ignores {} on this Mac with {name:?}; `heimr unignore {}` removes that entry",
            by.label(),
            labels(&left),
            shell(&name)
        ));
    }
    Ok(said)
}

fn tell_shown(one: &Shown) -> (Mark, String) {
    let entry = &one.entry;
    if let Some(by) = &one.left {
        ui::note(&format!("{} still ignores {entry} on this Mac", by.label()));
    }
    let taken: Vec<String> = one.from.iter().map(Layer::label).collect();
    let out = one.excluded.as_ref().map(|l| {
        format!(
            "{} removes {entry} from the ignore list with \"-{entry}\"",
            l.label()
        )
    });
    match (taken.is_empty(), out) {
        (true, None) => (
            Mark::Skip,
            format!("{entry} is already off the ignore list."),
        ),
        (true, Some(out)) => (Mark::Ok, format!("{out}.")),
        (false, None) => (
            Mark::Ok,
            format!(
                "Removed {entry} from the ignore list in {}.",
                taken.join(", ")
            ),
        ),
        (false, Some(out)) => (
            Mark::Ok,
            format!(
                "Removed {entry} from the ignore list in {}; {out}.",
                taken.join(", ")
            ),
        ),
    }
}

pub fn unignore(ctx: &Ctx, given: &[String], to: Option<&str>) -> Result<i32> {
    let to = to.map(|to| ctx.existing_layer(to)).transpose()?;
    let names = given.iter().map(|n| typed(n)).collect::<Result<Vec<_>>>()?;
    let here = look(ctx);
    let mut doc = ctx.load_doc()?;
    let taken = names
        .iter()
        .map(|name| entry_to_take(ctx, &doc, here.as_ref(), name))
        .collect::<Result<Vec<_>>>()?;
    let mut all: Vec<Shown> = Vec::new();
    for entry in taken {
        if !all.iter().any(|o| same(&o.entry, &entry)) {
            all.push(show_one(ctx, &mut doc, entry, to.as_ref())?);
        }
    }
    for one in &all {
        drop_leftovers(ctx, &mut doc, &one.entry);
    }
    let changed = |o: &Shown| !o.from.is_empty() || o.excluded.is_some();
    if all.iter().any(changed) {
        ctx.save_doc(&doc)?;
        ui::note("heimr status shows a package again when it is installed and not listed");
    }
    if let Some(here) = &here {
        for one in &all {
            for note in still_hidden(ctx, &doc, here, one)? {
                ui::note(&note);
            }
        }
    }
    for one in &all {
        let (mark, text) = tell_shown(one);
        ui::done(mark, &text);
    }
    Ok(0)
}
