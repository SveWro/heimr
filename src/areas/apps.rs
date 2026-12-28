use crate::areas::defaults::{try_read_domain, why_unwritten, Write, UNREADABLE};
use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::config::App;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::{named_command, shell_quote};
use crate::plistutil;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use plist::Dictionary;
use std::collections::HashMap;
use toml_edit::{DocumentMut, TableLike};

pub struct Apps;

fn app_value(id: &EntryId) -> Option<(&str, &str)> {
    match id {
        EntryId::AppValue { app, key } => Some((app, key)),
        _ => None,
    }
}

fn has_value(t: &dyn TableLike, name: &str, key: &str) -> bool {
    tomlutil::nested_ref(t, &["apps", name, "values"])
        .map(|v| v.contains_key(key))
        .unwrap_or(false)
}

pub fn target(ctx: &Ctx, doc: &DocumentMut, to: Option<&Layer>, name: &str, key: &str) -> Layer {
    to.cloned()
        .or_else(|| areas::origin(ctx, doc, &|t| has_value(t, name, key)))
        .or_else(|| {
            areas::origin(ctx, doc, &|t| {
                tomlutil::nested_ref(t, &["apps", name]).is_some()
            })
        })
        .map_or(Layer::Shared, areas::writable)
}

pub fn managed<'a>(ctx: &'a Ctx) -> impl Iterator<Item = &'a App> {
    let used = ctx.is_managed(AreaKind::Apps);
    ctx.desired.apps.values().filter(move |_| used)
}

pub fn settled(ctx: &Ctx, process: &str) -> Vec<Write> {
    managed(ctx)
        .filter(|a| a.process == process)
        .flat_map(|a| settled_in(ctx, a))
        .collect()
}

fn settled_in(ctx: &Ctx, app: &App) -> Vec<Write> {
    let domain = &app.domain;
    let Some(now) = try_read_domain(ctx.sys, domain, false) else {
        return Vec::new();
    };
    let plain = ctx.is_managed(AreaKind::Defaults);
    let beside = ctx.desired.defaults.get(&(domain.clone(), false));
    let resets = ctx.desired.defaults_reset.get(domain);
    let kept = app
        .values
        .iter()
        .chain(beside.filter(|_| plain).into_iter().flatten())
        .filter_map(|(key, tv)| {
            let repo = Val::Plist(ctx.expand_value(key, plistutil::toml_to_plist(tv)?));
            let mac = Val::Plist(ctx.expand_value(key, now.get(key)?.clone()));
            (mac.canon() == repo.canon()).then_some((key, repo))
        });
    let gone = resets
        .filter(|_| plain)
        .into_iter()
        .flatten()
        .filter(|key| !now.contains_key(key))
        .map(|key| (key, Val::Absent));
    kept.chain(gone)
        .filter_map(|(key, v)| Write::of((false, domain, key), &v))
        .collect()
}

impl Area for Apps {
    fn kind(&self) -> AreaKind {
        AreaKind::Apps
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        let mut cache: HashMap<String, Option<Dictionary>> = HashMap::new();
        for app in ctx.desired.apps.values() {
            if !crate::areas::defaults::valid_domain(&app.domain) {
                crate::ui::warn(&format!(
                    "apps {}: {:?} is not a preference domain, skipped",
                    app.name, app.domain
                ));
                continue;
            }
            let dict = cache
                .entry(app.domain.clone())
                .or_insert_with(|| try_read_domain(ctx.sys, &app.domain, false));
            for (key, tv) in &app.values {
                let repo = match plistutil::from_toml(tv) {
                    Ok(repo) => repo,
                    Err(why) => {
                        crate::ui::warn(&format!("apps {} {key} holds {why}; skipped", app.name));
                        continue;
                    }
                };
                let repo = Val::Plist(ctx.expand_value(key, repo));
                let mac = dict
                    .as_ref()
                    .and_then(|d| d.get(key).cloned())
                    .map(|v| Val::Plist(ctx.expand_value(key, v)));
                out.push(Entry {
                    id: EntryId::AppValue {
                        app: app.name.clone(),
                        key: key.clone(),
                    },
                    label: format!("{} {key}", app.name),
                    display: None,
                    repo: Some(repo),
                    mac,
                    needs_root: false,
                    note: dict.is_none().then(|| UNREADABLE.to_string()),
                    unreadable: dict.is_none().then_some(Unreadable::Domain),
                    versions: None,
                });
            }
        }
        Ok(out)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        let Some((name, key)) = app_value(&e.id) else {
            return "?".into();
        };
        let Some(app) = ctx.desired.apps.get(name) else {
            return "?".into();
        };
        match &e.repo {
            Some(Val::Plist(v)) => match plistutil::shown_value_args(v) {
                Some(rest) => format!(
                    "defaults write {} {} {}, then restart {}",
                    shell_quote(&app.domain),
                    shell_quote(key),
                    rest.iter()
                        .map(|a| shell_quote(a))
                        .collect::<Vec<_>>()
                        .join(" "),
                    app.process
                ),
                None => "unsupported value".into(),
            },
            _ => "?".into(),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let Some((name, key)) = app_value(&e.id) else {
                continue;
            };
            let Some(app) = ctx.desired.apps.get(name) else {
                continue;
            };
            let Some(wanted) = &e.repo else {
                continue;
            };
            let Some(write) = Write::of((false, &app.domain, key), wanted) else {
                done.notes
                    .push(format!("{}: unsupported value, skipped", e.label));
                continue;
            };
            if !crate::areas::defaults::valid_domain(&app.domain) {
                anyhow::bail!(
                    "apps {}: {:?} is not a preference domain; nothing written",
                    app.name,
                    app.domain
                );
            }
            write.hide(ctx, wanted);
            if let Some(why) = why_unwritten(write.run(ctx)) {
                done.notes
                    .push(format!("{}: defaults failed: {why}", e.label));
            } else {
                done.keys.push(e.key());
                done.followups
                    .push(FollowUp::RestartApp(app.process.clone()));
                done.followups.push(FollowUp::WriteAgain {
                    process: app.process.clone(),
                    write,
                });
                if app.launch {
                    done.followups.push(FollowUp::LaunchApp {
                        process: app.process.clone(),
                        domain: app.domain.clone(),
                    });
                }
            }
        }
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let (name, key) = app_value(&e.id)?;
        Some(target(ctx, doc, to, name, key))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut run = AppsCapture {
            ctx,
            done: Done::default(),
        };
        for e in sel {
            if e.unreadable.is_some() {
                run.done.notes.push(format!(
                    "{}: the domain could not be read on this Mac, nothing captured",
                    e.label
                ));
                continue;
            }
            let Some((name, key)) = app_value(&e.id) else {
                continue;
            };
            let layer = target(ctx, doc, to, name, key);
            match &e.mac {
                Some(Val::Plist(v)) => run.present(doc, e, &layer, v)?,
                _ => run.absent(doc, e, &layer)?,
            }
        }
        Ok(run.done)
    }
}

struct AppsCapture<'a> {
    ctx: &'a Ctx<'a>,
    done: Done,
}

impl AppsCapture<'_> {
    fn present(
        &mut self,
        doc: &mut DocumentMut,
        e: &Entry,
        layer: &Layer,
        v: &plist::Value,
    ) -> Result<()> {
        let ctx = self.ctx;
        let Some((name, key)) = app_value(&e.id) else {
            return Ok(());
        };
        let path = ["apps", name, "values"];
        let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(key, v.clone())) else {
            self.done
                .notes
                .push(format!("{} {}", e.label, plistutil::unstorable(v)));
            return Ok(());
        };
        let has_domain = domain_everywhere(ctx, doc, layer, name);
        let domain = ctx
            .desired
            .apps
            .get(name)
            .map(|a| a.domain.clone())
            .unwrap_or_default();
        let lt = tomlutil::layer_table_mut(doc, layer, true)
            .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
        if !has_domain && !domain.is_empty() {
            let at = tomlutil::nested_mut(lt, &["apps", name], true)
                .ok_or_else(|| anyhow!("[apps.{name}] is not a table"))?;
            at.insert("domain", toml_edit::value(domain.as_str()));
        }
        let vt = tomlutil::nested_mut(lt, &path, true)
            .ok_or_else(|| anyhow!("[apps.{name}.values] is not a table"))?;
        tomlutil::put(vt, key, toml_edit::Item::Value(tv));
        let gone = areas::end_reset(lt, layer, (&domain, key));
        self.done.notes.extend(gone);
        let cleared = areas::clear_above(ctx, doc, layer, &e.id, &|t| {
            tomlutil::remove_key(t, &path, key)
        });
        let others = areas::elsewhere(ctx, doc, &|t| has_value(t, name, key));
        self.done.notes.extend(areas::layering_notes(
            ctx, &e.label, layer, &cleared, &others,
        ));
        self.done.keys.push(e.key());
        Ok(())
    }

    fn reset_over_base(&mut self, doc: &mut DocumentMut, e: &Entry, layer: &Layer) -> Result<bool> {
        let ctx = self.ctx;
        let Some((name, key)) = app_value(&e.id) else {
            return Ok(false);
        };
        let Some(app) = ctx.desired.apps.get(name) else {
            return Ok(false);
        };
        let path = ["apps", name, "values"];
        let mut trial = doc.clone();
        if let Some(lt) = tomlutil::layer_table_mut(&mut trial, layer, false) {
            tomlutil::remove_key(lt, &path, key);
        }
        areas::clear_above(ctx, &mut trial, layer, &e.id, &|t| {
            tomlutil::remove_key(t, &path, key)
        });
        tomlutil::push_reset(&mut trial, layer, &app.domain, key)?;
        let config = ctx.config.beside(&trial.to_string())?;
        let mut machines = ctx.other_machines();
        machines.push(ctx.machine.clone());
        let undone = machines.iter().any(|m| {
            config
                .desired_for(m)
                .is_ok_and(|d| d.app_undoing_reset(&app.domain, key).is_some())
        });
        if !undone {
            *doc = trial;
        }
        Ok(!undone)
    }

    fn absent(&mut self, doc: &mut DocumentMut, e: &Entry, layer: &Layer) -> Result<()> {
        let ctx = self.ctx;
        let Some((name, key)) = app_value(&e.id) else {
            return Ok(());
        };
        let path = ["apps", name, "values"];
        let domain = ctx.desired.apps.get(name).map(|a| a.domain.as_str());
        let in_base = domain.is_some_and(|d| {
            let set_there = ctx.config.base_values(&ctx.machine, d, key);
            !set_there.is_empty()
        });
        if in_base && self.reset_over_base(doc, e, layer)? {
            self.done.notes.push(format!(
                "{}: absent on this Mac, recorded as a reset in {}",
                e.label,
                layer.label()
            ));
            self.done.keys.push(e.key());
            return Ok(());
        }
        let own_layers = |t: &dyn TableLike| has_value(t, name, key);
        if in_base || areas::defined_below_any(ctx, doc, layer, &own_layers) {
            let why = if in_base && *layer == Layer::Shared {
                format!(
                    "absent on this Mac, and a reset in shared would undo the value of another Mac; left as is, `{}` records it for this Mac",
                    named_command("heimr capture apps", &[e.id.to_string()], " --to here")
                )
            } else {
                "absent on this Mac but set in a lower layer; app values have no reset, left as is"
                    .to_string()
            };
            self.done.notes.push(format!("{}: {why}", e.label));
            return Ok(());
        }
        if let Some(lt) = tomlutil::layer_table_mut(doc, layer, false) {
            tomlutil::remove_key(lt, &path, key);
        }
        let cleared = areas::clear_above(ctx, doc, layer, &e.id, &|t| {
            tomlutil::remove_key(t, &path, key)
        });
        let mut from = vec![layer.label()];
        from.extend(cleared.gone.iter().cloned());
        self.done.notes.push(format!(
            "{}: absent on this Mac, removed from {}",
            e.label,
            from.join(", ")
        ));
        self.done.notes.extend(areas::kept_note(&e.label, &cleared));
        self.done.keys.push(e.key());
        Ok(())
    }
}

fn domain_everywhere(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, name: &str) -> bool {
    let names_domain = |l: &Layer| {
        ctx.table(doc, l)
            .and_then(|t| tomlutil::nested_ref(t, &["apps", name]))
            .and_then(|a| a.get("domain"))
            .and_then(toml_edit::Item::as_str)
            .map(|d| !d.is_empty())
            .unwrap_or(false)
    };
    let mut users = vec![ctx.chain()];
    users.extend(
        ctx.other_machines()
            .iter()
            .map(|m| ctx.config.chain_for(m))
            .filter(|c| c.contains(layer)),
    );
    users.iter().all(|c| c.iter().any(names_domain))
}
