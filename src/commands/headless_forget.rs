use super::switch::{
    before_path, forget_layers, is_gone, remember_restored, saved_layers, settle_names, toml_of,
    written_keys, UPDATE_VALUES,
};
use crate::areas::headless::{self, on_mac, to_toml_value, KEYS};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::output::n;
use crate::plistutil::shown_toml;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::Result;

struct Forgetting {
    layers: Vec<Layer>,
    keys: Vec<String>,
    before: Before,
    saved: Saved,
    why: Option<String>,
}

type Before = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Copy, PartialEq)]
enum Saved {
    Goes,
    LosesLayer,
    Stays,
}

fn saved_keys(before: &Before) -> Vec<&str> {
    let keys = before.keys().map(String::as_str);
    keys.filter(|k| KEYS.contains(k)).collect()
}

fn labels(layers: &[Layer]) -> String {
    let all: Vec<String> = layers.iter().map(Layer::label).collect();
    all.join(", ")
}

fn holds_what_was_written(ctx: &Ctx, layer: &Layer, before: &Before) -> Result<bool> {
    let set = set_in(ctx, layer)?;
    let written = written_keys(before);
    Ok(!written.is_empty() && written.iter().all(|k| set.iter().any(|s| s == k)))
}

struct Written {
    gone: Vec<Layer>,
    without: Vec<Layer>,
    there: Vec<Layer>,
    maybe: Vec<Layer>,
}

impl Written {
    fn of(ctx: &Ctx, to: Option<&Layer>, before: &Before) -> Result<Written> {
        let layers = saved_layers(ctx)?;
        let (gone, there): (Vec<Layer>, Vec<Layer>) =
            layers.into_iter().partition(|l| is_gone(ctx, l));
        let mut without = gone.clone();
        for layer in &there {
            if set_in(ctx, layer)?.is_empty() {
                without.push(layer.clone());
            }
        }
        let mut maybe = Vec::new();
        for layer in ctx.own_chain().into_iter().filter(|_| !without.is_empty()) {
            let known = there.contains(&layer) || to == Some(&layer);
            if !known && holds_what_was_written(ctx, &layer, before)? {
                maybe.push(layer);
            }
        }
        Ok(Written {
            gone,
            without,
            there,
            maybe,
        })
    }

    fn may_be(&self, ctx: &Ctx, to: &Layer, before: &Before) -> Result<bool> {
        let candidate = *to != Layer::Shared && ctx.own_chain().contains(to);
        if self.gone.is_empty() || !candidate {
            return Ok(false);
        }
        holds_what_was_written(ctx, to, before)
    }

    fn fate(&self, ctx: &Ctx, to: Option<&Layer>, before: &Before) -> Result<Saved> {
        let (wrote, others) = match to {
            None => (!self.there.is_empty(), false),
            Some(to) => (self.there.contains(to), self.there.iter().any(|l| l != to)),
        };
        let all = !others && self.maybe.is_empty();
        let meant = match to {
            Some(to) if !wrote => self.may_be(ctx, to, before)?,
            _ => true,
        };
        Ok(match (all && meant, wrote) {
            (true, _) => Saved::Goes,
            (false, true) => Saved::LosesLayer,
            (false, false) => Saved::Stays,
        })
    }

    fn why(&self, ctx: &Ctx, to: Option<&Layer>) -> String {
        let gone = labels(&self.gone);
        let start = "the saved values remain, because heimr headless on";
        if !self.maybe.is_empty() {
            return format!(
                "{start} wrote to {}, which has no [headless] in {CONFIG_FILE} any more, and {} may hold that section now; if it is another section, delete {} to drop them",
                labels(&self.without),
                labels(&self.maybe),
                ui::tilde(&ctx.home, &before_path(ctx))
            );
        }
        match to {
            Some(to) if !self.there.contains(to) && self.there.is_empty() => format!(
                "{start} wrote to {gone}, which is no longer in {CONFIG_FILE}, and heimr cannot determine whether {} replaced it; `heimr headless off --forget` without --to drops them",
                to.label()
            ),
            Some(to) if !self.there.contains(to) => format!(
                "{start} wrote to {} and not to {}",
                labels(&[&self.gone[..], &self.there[..]].concat()),
                to.label()
            ),
            _ => format!("{start} also wrote to another section"),
        }
    }
}

fn fate_of_the_saved(
    ctx: &Ctx,
    to: Option<&Layer>,
    before: &Before,
) -> Result<(Saved, Option<String>)> {
    if !ctx.sys.exists(&before_path(ctx)) {
        return Ok((Saved::Stays, None));
    }
    let Ok(written) = Written::of(ctx, to, before) else {
        return Ok(match to {
            None => (Saved::Goes, None),
            Some(_) => (Saved::Stays, None),
        });
    };
    let saved = written.fate(ctx, to, before)?;
    let why = (saved != Saved::Goes).then(|| written.why(ctx, to));
    Ok((saved, why))
}

fn set_in(ctx: &Ctx, layer: &Layer) -> Result<Vec<String>> {
    let doc = ctx.load_doc()?;
    let section =
        tomlutil::layer_table_ref(&doc, layer).and_then(|t| tomlutil::nested_ref(t, &["headless"]));
    Ok(section
        .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default())
}

fn find(ctx: &Ctx, to: Option<&str>) -> Result<Forgetting> {
    let to = to.map(|to| ctx.existing_layer(to)).transpose()?;
    let before = super::switch::saved(ctx).unwrap_or_else(|_| {
        ui::warn(&format!(
            "the values in {} are damaged, so they are not shown",
            ui::tilde(&ctx.home, &before_path(ctx))
        ));
        serde_json::Map::new()
    });
    let (saved, why) = fate_of_the_saved(ctx, to.as_ref(), &before)?;
    let mut layers = match to {
        Some(to) => vec![to],
        None if before.is_empty() => vec![ctx.existing_layer("here")?],
        None => saved_layers(ctx)?,
    };
    layers.retain(|l| !is_gone(ctx, l));
    let mut keys: Vec<String> = Vec::new();
    let mut holders = Vec::new();
    for layer in layers {
        let set = set_in(ctx, &layer)?;
        if !set.is_empty() {
            holders.push(layer);
        }
        keys.extend(set);
    }
    if saved == Saved::Goes {
        keys.extend(saved_keys(&before).into_iter().map(String::from));
    }
    keys.sort();
    keys.dedup();
    Ok(Forgetting {
        layers: holders,
        keys,
        before,
        saved,
        why,
    })
}

impl Forgetting {
    fn show(&self, ctx: &Ctx) {
        let seen = headless::read(ctx.sys);
        let mut table = ui::Table::new(&["setting", "on this Mac", "saved earlier"]);
        for key in &self.keys {
            let now = match on_mac(&seen, key) {
                Ok(mac) => {
                    to_toml_value(key, mac.as_ref()).map_or("not set".into(), |v| shown_toml(&v))
                }
                Err(_) => "unreadable".into(),
            };
            let had = self.before.get(key).and_then(toml_of);
            let apart = key == "updates" && self.before.contains_key(UPDATE_VALUES);
            let none = if apart { "saved" } else { "-" };
            table.row(vec![
                ui::sanitize(key),
                ui::sanitize(&now),
                had.map_or(none.into(), |v| ui::sanitize(&shown_toml(&v))),
            ]);
        }
        ui::table(&table);
        ui::blank();
        if !self.layers.is_empty() {
            ui::note(&format!(
                "[headless] is removed from {} in {CONFIG_FILE}, and this Mac remains unchanged",
                labels(&self.layers)
            ));
        }
        match &self.why {
            Some(why) => ui::note(why),
            None if self.saved == Saved::Goes => ui::note("the saved values are removed as well; heimr headless off without --forget restores them instead"),
            None => {}
        }
        if self.layers.iter().any(|l| !matches!(l, Layer::Machine(_))) {
            ui::note("other Macs that follow this layer also remain unchanged");
        }
    }

    fn carry(&self, ctx: &Ctx) -> Result<()> {
        let mut doc = ctx.load_doc()?;
        for layer in &self.layers {
            let Some(table) = tomlutil::layer_table_mut(&mut doc, layer, false) else {
                continue;
            };
            for key in &self.keys {
                tomlutil::remove_key(table, &["headless"], key);
            }
        }
        if self.saved == Saved::LosesLayer {
            settle_names(ctx)?;
        }
        ctx.save_doc(&doc)?;
        match self.saved {
            Saved::Goes => {
                ctx.sys.remove(&before_path(ctx))?;
            }
            Saved::LosesLayer => forget_layers(ctx, &self.layers)?,
            Saved::Stays => {}
        }
        remember_restored(ctx, &self.keys)
    }
}

fn note_the_rest(ctx: &Ctx) -> Result<Vec<String>> {
    let fresh = crate::repo::reload(ctx)?;
    let mut rest = Vec::new();
    for layer in fresh.own_chain() {
        let keys = set_in(&fresh, &layer)?;
        if !keys.is_empty() {
            ui::note(&format!(
                "{} still sets {} for this Mac; heimr headless off --forget --to {} takes that out too",
                layer.label(),
                ui::sanitize(&keys.join(", ")),
                crate::output::shell_quote(&layer.label())
            ));
        }
        rest.extend(keys);
    }
    Ok(rest)
}

pub fn headless_forget(ctx: &Ctx, to: Option<&str>, yes: bool) -> Result<i32> {
    let found = find(ctx, to)?;
    if found.keys.is_empty() && found.saved != Saved::Goes {
        if let Some(why) = &found.why {
            ui::note(why);
        }
        note_the_rest(ctx)?;
        ui::done(Mark::Skip, "There is no [headless] to forget here.");
        return Ok(0);
    }
    found.show(ctx);
    ui::blank();
    let command = match to {
        Some(to) => format!(
            "heimr headless off --forget --to {}",
            crate::output::shell_quote(to)
        ),
        None => "heimr headless off --forget".into(),
    };
    if !yes && !crate::machines::agreed(ctx, "Forget these settings?", &command)? {
        return Ok(2);
    }
    found.carry(ctx)?;
    let rest = note_the_rest(ctx)?;
    let free = found.keys.iter().filter(|k| !rest.contains(k)).count();
    ui::note("sleep, power and updates are in System Settings, Energy or Battery and General; Remote Login and Screen Sharing are in General, Sharing");
    if !found.layers.is_empty() {
        ui::hint("heimr commit --push", &format!("publishes {CONFIG_FILE}"));
    }
    let text = match free {
        0 => "Forgotten there; heimr continues to manage these settings on this Mac.".to_string(),
        free => format!(
            "heimr no longer manages {}; this Mac keeps its values.",
            n(free, "headless setting", "headless settings")
        ),
    };
    ui::done(Mark::Ok, &text);
    Ok(0)
}
