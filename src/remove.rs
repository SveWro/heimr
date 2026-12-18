use crate::areas::packages::{self, PackageKind};
use crate::ctx::{Ctx, CONFIG_FILE};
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
    display: String,
    layers: Vec<Layer>,
}

impl Hit {
    fn label(&self) -> String {
        match self.kind {
            PackageKind::Mas => format!("App Store {} ({})", self.display, self.listed),
            k => format!("{k} {}", self.listed),
        }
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
            let lower = wanted.to_lowercase();
            let listed = listed.to_lowercase();
            listed == lower
                || (k != PackageKind::Tap && listed.rsplit('/').next() == Some(lower.as_str()))
        }
        PackageKind::Vscode => listed.eq_ignore_ascii_case(wanted),
        PackageKind::Uv | PackageKind::Cargo => {
            crate::areas::packages::same_package(kind, listed, wanted)
        }
        _ => false,
    }
}

fn list_of<'a>(doc: &'a DocumentMut, layer: &Layer, kind: PackageKind) -> Vec<&'a Value> {
    tomlutil::layer_table_ref(doc, layer)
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
        for layer in ctx.every_layer() {
            for v in list_of(doc, &layer, k) {
                let Some((listed, display)) = listed_as(k, v) else {
                    continue;
                };
                if !names(k, &listed, &display, wanted) {
                    continue;
                }
                match hits.iter_mut().find(|h| h.kind == k && h.listed == listed) {
                    Some(h) if h.layers.contains(&layer) => {}
                    Some(h) => h.layers.push(layer.clone()),
                    None => hits.push(Hit {
                        kind: k,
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
        .filter(|h| h.listed == wanted)
        .cloned()
        .collect();
    if exact.is_empty() {
        hits
    } else {
        exact
    }
}

fn one_hit(hits: Vec<Hit>, wanted: &str, kind: Option<PackageKind>) -> Result<Hit> {
    let mut hits = hits.into_iter();
    let Some(first) = hits.next() else {
        return Err(ui::not_found(match kind {
            Some(k) => format!(
                "{CONFIG_FILE} lists no {k} named {wanted:?}; `heimr status packages` shows what it lists"
            ),
            None => format!(
                "{CONFIG_FILE} lists no package named {wanted:?}; `heimr status packages` shows what it lists"
            ),
        }));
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
        if !hit.layers.contains(&layer) {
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
        .filter(|l| ctx.rank(l).is_some())
        .cloned()
        .collect();
    if own.is_empty() {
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

fn drop_exclusions(ctx: &Ctx, doc: &mut DocumentMut, hit: &Hit) -> Vec<Layer> {
    let mut cleared = Vec::new();
    for layer in ctx.every_layer() {
        let hit_here = tomlutil::layer_table_mut(doc, &layer, false)
            .map(|t| {
                packages::retain_list(t, hit.kind.list_key(), &|v| {
                    !packages::exclusion_matches(hit.kind, v, &hit.listed, &hit.display)
                })
            })
            .unwrap_or(false);
        if hit_here {
            cleared.push(layer);
        }
    }
    cleared
}

fn installed_note(ctx: &Ctx, hit: &Hit, removed: &[Layer]) {
    if !removed.iter().any(|l| ctx.rank(l).is_some()) {
        ui::note("this Mac did not use that layer, so nothing changes here");
        return;
    }
    ui::note(
        "what is installed stays installed; heimr status shows it as not in the repo from now on",
    );
    if matches!(hit.kind, PackageKind::Formula | PackageKind::Cask) {
        ui::hint(
            &format!(
                "heimr prune {}",
                crate::output::shell_quote(hit.listed.as_str())
            ),
            "previews removing it from this Mac; --yes removes it",
        );
    }
}

pub fn remove(ctx: &Ctx, removal: Removal) -> Result<i32> {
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
    let hit = one_hit(find(ctx, &doc, removal.name, kind), removal.name, kind)?;
    let layers = targets(ctx, &hit, removal.to)?;
    let removed: Vec<Layer> = layers
        .into_iter()
        .filter(|l| drop_from(&mut doc, l, &hit))
        .collect();
    let left: Vec<Layer> = hit
        .layers
        .iter()
        .filter(|l| !removed.contains(l))
        .cloned()
        .collect();
    let cleared = if left.is_empty() {
        drop_exclusions(ctx, &mut doc, &hit)
    } else {
        Vec::new()
    };
    ctx.save_doc(&doc)?;
    if removed.contains(&Layer::Shared) && !ctx.other_machines().is_empty() {
        ui::note("shared listed it, so it leaves the list of every Mac");
    }
    if !left.is_empty() {
        ui::note(&format!("{} still lists it", labels(&left)));
    }
    if !cleared.is_empty() {
        ui::note(&format!(
            "removed the exclusion -{} from {}, which has nothing left to exclude",
            hit.listed,
            labels(&cleared)
        ));
    }
    installed_note(ctx, &hit, &removed);
    ui::done(
        Mark::Ok,
        &format!(
            "Removed {} from {} in {CONFIG_FILE}.",
            hit.label(),
            labels(&removed)
        ),
    );
    Ok(0)
}
