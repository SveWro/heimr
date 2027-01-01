use crate::areas::services::ServiceKind;
use crate::areas::{self, packages, Done};
use crate::copies;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::exclusions::{Added, Listing};
use crate::launchd;
use crate::layers;
use crate::model::Entry;
use crate::prune::short;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use toml_edit::{Array, DocumentMut, Item, TableLike, Value};

const SECTION: &str = "services";

#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub kind: ServiceKind,
    pub name: &'a str,
}

fn names(v: &Value) -> String {
    tomlutil::value_name(v)
}

impl<'a> Place<'a> {
    pub fn of((kind, name): (ServiceKind, &'a str)) -> Place<'a> {
        Place { kind, name }
    }

    fn array<'t>(&self, t: &'t dyn TableLike) -> Option<&'t Array> {
        tomlutil::nested_ref(t, &[SECTION])?
            .get(self.kind.list_key())
            .and_then(Item::as_array)
    }

    fn lists(&self, v: &Value) -> bool {
        self.kind.same(&names(v), self.name)
    }

    fn excludes(&self, v: &Value) -> bool {
        names(v)
            .strip_prefix('-')
            .is_some_and(|n| self.kind.same(n, self.name))
    }

    pub fn listed(&self, t: &dyn TableLike) -> bool {
        self.array(t)
            .is_some_and(|a| a.iter().any(|v| self.lists(v)))
    }

    pub fn spelled(&self, t: &dyn TableLike) -> Option<String> {
        self.array(t)?.iter().find(|v| self.lists(v)).map(names)
    }

    pub fn excluded(&self, t: &dyn TableLike) -> bool {
        self.array(t)
            .is_some_and(|a| a.iter().any(|v| self.excludes(v)))
    }

    pub fn home(&self, ctx: &Ctx, doc: &DocumentMut) -> Layer {
        match self.kind {
            ServiceKind::Brew => areas::place(ctx, doc, None, &|t| self.has_formula(t)),
            ServiceKind::Agent => copies::deciding(ctx, &launchd::rel(self.name))
                .map_or(Layer::Shared, |copy| copy.layer),
        }
    }

    fn has_formula(&self, t: &dyn TableLike) -> bool {
        tomlutil::nested_ref(t, &["packages"])
            .and_then(|p| p.get("formulae"))
            .and_then(Item::as_array)
            .is_some_and(|a| {
                a.iter()
                    .any(|v| self.kind.same(short(&names(v)), self.name))
            })
    }

    fn take(&self, doc: &mut DocumentMut, layer: &Layer, gone: &dyn Fn(&Value) -> bool) -> bool {
        let Some(table) = tomlutil::layer_table_mut(doc, layer, false) else {
            return false;
        };
        let key = self.kind.list_key();
        let Some(list) = tomlutil::nested_mut(table, &[SECTION], false) else {
            return false;
        };
        let Some(array) = list.get_mut(key).and_then(Item::as_array_mut) else {
            return false;
        };
        let hit = tomlutil::remove_where(array, gone);
        let bare = array.is_empty() && !tomlutil::key_commented(list, key);
        if hit && bare {
            tomlutil::remove_key(table, &[SECTION], key);
        }
        hit
    }

    pub fn drop_line(&self, doc: &mut DocumentMut, layer: &Layer) -> bool {
        self.take(doc, layer, &|v| self.lists(v))
    }

    pub fn drop_exclusion(&self, doc: &mut DocumentMut, layer: &Layer) -> bool {
        self.take(doc, layer, &|v| self.excludes(v))
    }

    pub fn add_line(&self, doc: &mut DocumentMut, layer: &Layer, text: &str) -> Result<()> {
        let key = self.kind.list_key();
        let array = tomlutil::layer_table_mut(doc, layer, true)
            .and_then(|t| tomlutil::nested_mut(t, &[SECTION], true))
            .ok_or_else(|| anyhow!("cannot open [services] in {}", layer.label()))?
            .entry(key)
            .or_insert(Item::Value(Value::Array(Array::new())))
            .as_array_mut()
            .ok_or_else(|| anyhow!("services.{key} is not an array"))?;
        if !array.iter().any(|v| names(v) == text) {
            tomlutil::insert_sorted(array, Value::from(text));
        }
        Ok(())
    }

    fn says(&self, ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> Option<bool> {
        let t = ctx.table(doc, layer)?;
        match (self.listed(t), self.excluded(t)) {
            (_, true) => Some(false),
            (true, false) => Some(true),
            (false, false) => None,
        }
    }

    pub fn decided(&self, ctx: &Ctx, doc: &DocumentMut, chain: &[Layer]) -> Option<(Layer, bool)> {
        let says = |l: &Layer| self.says(ctx, doc, l);
        let layer = layers::deciding(chain, &|l| says(l).is_some())?;
        let lists = says(&layer)?;
        Some((layer, lists))
    }

    pub fn applies(&self, ctx: &Ctx, doc: &DocumentMut, chain: &[Layer]) -> bool {
        self.decided(ctx, doc, chain)
            .is_some_and(|(_, lists)| lists)
    }

    fn blocked(&self, ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> String {
        let label = self.kind.label(self.name);
        match self.decided(ctx, doc, &ctx.above(layer)) {
            Some((above, lists)) => format!(
                "{label}: {} still {} it and wins on this Mac; removing that would change what other Macs receive. `--to here` changes what this Mac uses",
                above.label(),
                if lists { "lists" } else { "excludes" }
            ),
            None => format!(
                "{label}: another layer still decides it on this Mac. `--to here` changes what this Mac uses"
            ),
        }
    }

    pub fn leave_out(&self, ctx: &Ctx, doc: &mut DocumentMut, layer: &Layer) -> Result<bool> {
        let upto = layers::through(&ctx.chain(), layer).unwrap_or_else(|| ctx.chain());
        if !self.applies(ctx, doc, &upto) {
            return Ok(false);
        }
        self.add_line(doc, layer, &format!("-{}", self.name))?;
        Ok(true)
    }
}

fn scope(ctx: &Ctx, layer: &Layer) -> Vec<Layer> {
    let mut all = vec![layer.clone()];
    all.extend(ctx.clearable_above(layer));
    all
}

type At<'a, 'b> = (&'a Place<'b>, &'a Layer);

pub fn take_out(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    (place, layer): At,
    e: &Entry,
    done: &mut Done,
) -> Result<()> {
    let mut removed = scope(ctx, layer);
    removed.retain(|l| place.drop_line(doc, l));
    let left_out = place.leave_out(ctx, doc, layer)?;
    if left_out {
        done.notes.push(format!(
            "{}: still listed in a lower layer, excluded in {} with \"-{}\"",
            e.label,
            layer.label(),
            place.name
        ));
    }
    if place.applies(ctx, doc, &ctx.chain()) {
        done.notes.push(place.blocked(ctx, doc, layer));
    }
    if !removed.is_empty() {
        let from: Vec<String> = removed.iter().map(Layer::label).collect();
        done.notes
            .push(format!("removed {} from {}", e.label, from.join(", ")));
    }
    if removed.is_empty() && !left_out {
        done.notes.push(format!(
            "{}: not found in {CONFIG_FILE}, nothing removed",
            e.label
        ));
        return Ok(());
    }
    done.keys.push(e.key());
    Ok(())
}

pub fn put_in(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    (place, layer, named): (&Place, &Layer, bool),
    e: &Entry,
    done: &mut Done,
) -> Result<()> {
    let says = |l: &Layer| place.says(ctx, doc, l);
    let listing = Listing {
        ctx,
        target: layer,
        label: &e.label,
        says: &says,
    };
    let stays = listing.profile_stays().filter(|_| !named);
    let above = listing.clear_exclusions();
    if let Some(why) = stays.or_else(|| above.note.clone().filter(|_| above.wins && !named)) {
        done.notes.push(why);
        done.left_out.push(e.key());
        return Ok(());
    }
    let mut cleared = above.gone;
    cleared.insert(0, layer.clone());
    cleared.retain(|l| place.drop_exclusion(doc, l));
    let upto = layers::through(&ctx.chain(), layer).unwrap_or_else(|| ctx.chain());
    let from = place.decided(ctx, doc, &upto).filter(|(_, lists)| *lists);
    let lister = from.map(|(l, _)| l);
    if lister.is_none() {
        place.add_line(doc, layer, place.name)?;
    }
    let added = Added {
        label: &e.label,
        layer,
        lister: lister.as_ref(),
        cleared: &cleared,
    };
    done.notes.push(added.note());
    done.notes.extend(above.note);
    if added.changed() {
        done.keys.push(e.key());
    } else {
        done.left_out.push(e.key());
    }
    Ok(())
}

fn lost(ctx: &Ctx, doc: &DocumentMut, e: &Entry) -> String {
    let others = ctx.other_machines();
    let after = areas::resolved_values(&ctx.config, doc, &others, &e.id).unwrap_or_default();
    let gets = |m: &str| {
        let before = ctx.config.desired_for(m).ok();
        before.is_some_and(|d| areas::entry_value(&d, &e.id).is_some())
    };
    let losing: Vec<String> = others
        .iter()
        .zip(&after)
        .filter(|(m, now)| now.is_none() && gets(m))
        .map(|(m, _)| m.clone())
        .collect();
    packages::no_longer(&others, &losing)
}

pub fn move_to(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    (place, layer): At,
    e: &Entry,
    done: &mut Done,
) -> Result<()> {
    let before = doc.to_string();
    let mut from = ctx.own_chain();
    from.retain(|l| ctx.rank(l) < ctx.rank(layer) && place.drop_line(doc, l));
    place.drop_exclusion(doc, layer);
    if !ctx.table(doc, layer).is_some_and(|t| place.listed(t)) {
        place.add_line(doc, layer, place.name)?;
    }
    let says = |l: &Layer| place.says(ctx, doc, l);
    let above = Listing {
        ctx,
        target: layer,
        label: &e.label,
        says: &says,
    }
    .clear_all();
    for l in &above.gone {
        place.drop_exclusion(doc, l);
        if place.drop_line(doc, l) {
            from.push(l.clone());
        }
    }
    done.notes.extend(above.note);
    if !from.is_empty() {
        let from: Vec<String> = from.iter().map(Layer::label).collect();
        done.notes.push(format!(
            "moved {} from {} to {}{}",
            e.label,
            from.join(", "),
            layer.label(),
            lost(ctx, doc, e)
        ));
    }
    if doc.to_string() == before {
        done.left_out.push(e.key());
    } else {
        done.keys.push(e.key());
    }
    Ok(())
}
