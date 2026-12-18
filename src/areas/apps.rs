use crate::areas::defaults::{try_read_domain, UNREADABLE};
use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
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
        .unwrap_or(Layer::Shared)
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
                let Some(repo) = plistutil::toml_to_plist(tv) else {
                    crate::ui::warn(&format!(
                        "apps {} {key}: dates are not supported, skipped",
                        app.name
                    ));
                    continue;
                };
                let repo = Val::Plist(ctx.expand_value(repo));
                let mac = dict
                    .as_ref()
                    .and_then(|d| d.get(key).cloned())
                    .map(|v| Val::Plist(ctx.expand_value(v)));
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
            Some(Val::Plist(v)) => match plistutil::write_value_args(v) {
                Some(rest) => format!(
                    "defaults write {} {} {}, then restart {}",
                    app.domain,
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
            let Some(Val::Plist(v)) = &e.repo else {
                continue;
            };
            let Some(rest) = plistutil::write_value_args(v) else {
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
            let mut args: Vec<&str> = vec!["write", &app.domain, key];
            args.extend(rest.iter().map(String::as_str));
            let out = ctx.sys.run("defaults", &args)?;
            if out.ok() {
                done.keys.push(e.key());
                done.followups
                    .push(FollowUp::RestartApp(app.process.clone()));
                if app.launch {
                    done.followups
                        .push(FollowUp::LaunchApp(app.process.clone()));
                }
            } else {
                done.notes.push(format!(
                    "{}: defaults failed: {}",
                    e.label,
                    out.stderr.trim()
                ));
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
                _ => run.absent(doc, e, &layer),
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
        let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(v.clone())) else {
            self.done.notes.push(format!(
                "{}: {} value cannot be stored as a scalar yet",
                e.label,
                plistutil::type_name(v)
            ));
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

    fn absent(&mut self, doc: &mut DocumentMut, e: &Entry, layer: &Layer) {
        let ctx = self.ctx;
        let Some((name, key)) = app_value(&e.id) else {
            return;
        };
        let path = ["apps", name, "values"];
        if areas::defined_below_any(ctx, doc, layer, &|t| has_value(t, name, key)) {
            self.done.notes.push(format!(
                "{}: absent on this Mac but set in a lower layer; app values have no reset, left as is",
                e.label
            ));
            return;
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
    }
}

fn domain_everywhere(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, name: &str) -> bool {
    let names_domain = |l: &Layer| {
        tomlutil::layer_table_ref(doc, l)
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
