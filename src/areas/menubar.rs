use crate::areas::defaults::{mark_unreadable, try_read_domain};
use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::plistutil;
use crate::system::System;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use plist::Value;
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, TableLike};

pub struct Menubar;

pub const DOMAIN: &str = "com.apple.systemuiserver";
pub const LIST: &str = "menuExtras";
pub const EXTRAS_DIR: &str = "/System/Library/CoreServices/Menu Extras";

pub fn extra_path(name: &str) -> String {
    format!("{EXTRAS_DIR}/{name}.menu")
}

pub fn valid_extra(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.starts_with('.')
        && !name.chars().any(char::is_control)
}

pub fn extra_name(path: &str) -> Option<&str> {
    path.strip_prefix(EXTRAS_DIR)?
        .strip_prefix('/')?
        .strip_suffix(".menu")
        .filter(|n| valid_extra(n))
}

pub fn try_current_extras(sys: &dyn System) -> Option<Vec<String>> {
    let d = try_read_domain(sys, DOMAIN, false)?;
    Some(
        d.get(LIST)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_string().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

fn bundle_id(sys: &dyn System, name: &str) -> Option<String> {
    let info = PathBuf::from(extra_path(name)).join("Contents/Info.plist");
    let bytes = sys.read(&info).ok()??;
    plistutil::parse_dict(&bytes)
        .get("CFBundleIdentifier")
        .and_then(Value::as_string)
        .map(String::from)
}

fn mentions(t: &dyn TableLike, name: &str) -> bool {
    tomlutil::array_has(t, &["menubar"], "show_extras", name)
        || tomlutil::array_has(t, &["menubar"], "hide_extras", name)
}

fn extra_of(e: &Entry) -> Option<&str> {
    match &e.id {
        EntryId::MenuExtra(name) => Some(name),
        _ => None,
    }
}

fn on_this_mac(sys: &dyn System, name: &str) -> bool {
    sys.exists(&PathBuf::from(extra_path(name)))
}

pub fn undo_refusal(ctx: &Ctx, name: &str, old: Option<&Value>) -> Option<String> {
    (old.is_some() && !on_this_mac(ctx.sys, name))
        .then(|| format!("there is no {name}.menu on this Mac"))
}

fn unmanaged(ctx: &Ctx) -> Vec<Entry> {
    let listed = |name: &str| areas::menu_extra_value(&ctx.desired, name).is_some();
    try_current_extras(ctx.sys)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| extra_name(p))
        .filter(|name| !listed(name))
        .map(|name| Entry {
            id: EntryId::MenuExtra(name.to_string()),
            label: format!("menu extra {name}"),
            display: None,
            repo: None,
            mac: Some(Val::Present),
            needs_root: false,
            note: Some("shown".into()),
            unreadable: None,
            versions: None,
        })
        .collect()
}

impl Area for Menubar {
    fn kind(&self) -> AreaKind {
        AreaKind::Menubar
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let d = &ctx.desired;
        if d.hide_extras.is_empty() && d.show_extras.is_empty() {
            return Ok(unmanaged(ctx));
        }
        let mut out = Vec::new();
        let read = try_current_extras(ctx.sys);
        let current = read.clone().unwrap_or_default();
        let mut push = |name: &str, want: bool| {
            if !valid_extra(name) {
                crate::ui::warn(&format!(
                    "menubar {name:?} is not the name of a menu extra, skipped"
                ));
                return;
            }
            let present = current.iter().any(|p| p == &extra_path(name));
            if want && read.is_some() && !present && !on_this_mac(ctx.sys, name) {
                crate::ui::warn(&format!(
                    "menu extra {name}: there is no {name}.menu on this Mac, skipped"
                ));
                return;
            }
            out.push(Entry {
                id: EntryId::MenuExtra(name.to_string()),
                label: format!("menu extra {name}"),
                display: None,
                repo: Some(if want { Val::Present } else { Val::Absent }),
                mac: if present { Some(Val::Present) } else { None },
                needs_root: false,
                note: Some(if want {
                    "shown".into()
                } else {
                    "hidden".into()
                }),
                unreadable: None,
                versions: None,
            });
        };
        for n in &d.hide_extras {
            push(n, false);
        }
        for n in &d.show_extras {
            push(n, true);
        }
        if read.is_none() {
            mark_unreadable(&mut out);
        }
        Ok(out)
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        unmanaged(ctx)
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        let Some(name) = extra_of(e) else {
            return "?".into();
        };
        match e.repo {
            Some(Val::Absent) => {
                format!("remove {name}.menu from menuExtras, VisibleCC off, restart SystemUIServer")
            }
            _ => format!("add {name}.menu to menuExtras, restart SystemUIServer"),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        if let Some(bad) = sel
            .iter()
            .filter_map(|e| extra_of(e))
            .find(|n| !valid_extra(n))
        {
            anyhow::bail!(
                "{bad:?} is not the name of a menu extra; the menu bar was left unchanged"
            );
        }
        let Some(mut list) = try_current_extras(ctx.sys) else {
            anyhow::bail!("cannot read {DOMAIN}; the menu bar was left unchanged");
        };
        for e in sel {
            let Some(name) = extra_of(e) else {
                continue;
            };
            let path = extra_path(name);
            let show = !matches!(e.repo, Some(Val::Absent));
            if show && !on_this_mac(ctx.sys, name) {
                done.notes.push(format!(
                    "{}: there is no {name}.menu on this Mac, so it was left out",
                    e.label
                ));
                continue;
            }
            done.keys.push(e.key());
            if show {
                if !list.contains(&path) {
                    list.push(path);
                }
            } else {
                list.retain(|p| p != &path);
            }
            if let Some(id) = bundle_id(ctx.sys, name) {
                let key = format!("NSStatusItem VisibleCC {id}");
                let flag = if show { "true" } else { "false" };
                let out = ctx
                    .sys
                    .run("defaults", &["write", DOMAIN, &key, "-bool", flag])?;
                if !out.ok() {
                    done.notes
                        .push(format!("{}: {}", e.label, out.stderr.trim()));
                }
            }
        }
        if done.keys.is_empty() {
            return Ok(done);
        }
        let mut args: Vec<&str> = vec!["write", DOMAIN, LIST, "-array"];
        args.extend(list.iter().map(String::as_str));
        let out = ctx.sys.run("defaults", &args)?;
        if !out.ok() {
            anyhow::bail!("defaults write menuExtras failed: {}", out.stderr.trim());
        }
        done.followups.push(FollowUp::KillSystemUIServer);
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let name = extra_of(e)?;
        Some(areas::place(ctx, doc, to, &|t| mentions(t, name)))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let Some(name) = extra_of(e).map(str::to_string) else {
                continue;
            };
            let (add_to, remove_from) = if e.mac.is_some() {
                ("show_extras", "hide_extras")
            } else {
                ("hide_extras", "show_extras")
            };
            let layer = areas::place(ctx, doc, to, &|t| mentions(t, &name));
            let unmark = format!("-{name}");
            let lt = tomlutil::layer_table_mut(doc, &layer, true)
                .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
            let mt = tomlutil::nested_mut(lt, &["menubar"], true)
                .ok_or_else(|| anyhow!("[menubar] is not a table"))?;
            let item = mt
                .entry(add_to)
                .or_insert(Item::Value(toml_edit::Value::Array(Array::new())));
            if let Some(arr) = item.as_array_mut() {
                if !arr.iter().any(|v| v.as_str() == Some(name.as_str())) {
                    let at = arr.len();
                    tomlutil::insert_at(arr, at, toml_edit::Value::from(name.as_str()));
                }
            }
            tomlutil::remove_from_array(lt, &["menubar"], remove_from, &name);
            tomlutil::remove_from_array(lt, &["menubar"], add_to, &unmark);
            let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
                let mut hit = false;
                for list in ["show_extras", "hide_extras"] {
                    hit |= tomlutil::remove_from_array(t, &["menubar"], list, &name);
                    hit |= tomlutil::remove_from_array(t, &["menubar"], list, &unmark);
                }
                hit
            });
            let others = areas::elsewhere(ctx, doc, &|t| mentions(t, &name));
            done.notes.extend(areas::layering_notes(
                ctx, &e.label, &layer, &cleared, &others,
            ));
            done.keys.push(e.key());
        }
        Ok(done)
    }
}
