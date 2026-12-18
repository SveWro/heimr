use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::plistutil::{self, try_parse_dict};
use crate::system::System;
use crate::tomlutil::{self, Layer};
use anyhow::Result;
use plist::{Dictionary, Value};
use std::collections::HashMap;
use toml_edit::{DocumentMut, TableLike};

pub struct Defaults;

pub const UNREADABLE: &str = "domain not readable";

pub fn mark_unreadable(entries: &mut [Entry]) {
    for e in entries {
        e.unreadable = Some(Unreadable::Domain);
        e.note = Some(UNREADABLE.to_string());
    }
}

pub fn valid_domain(domain: &str) -> bool {
    !domain.is_empty()
        && !domain.contains('/')
        && !domain.starts_with('~')
        && !domain.starts_with('.')
        && !domain.starts_with('-')
        && !domain.chars().any(char::is_whitespace)
}

pub fn try_read_domain(sys: &dyn System, domain: &str, host: bool) -> Option<Dictionary> {
    if !valid_domain(domain) {
        return None;
    }
    let mut args: Vec<&str> = Vec::new();
    if host {
        args.push("-currentHost");
    }
    args.extend(["export", domain, "-"]);
    match sys.run("defaults", &args) {
        Ok(o) if o.ok() => try_parse_dict(&o.stdout)
            .filter(|d| host || !d.is_empty() || !closed_container(sys, domain)),
        _ => None,
    }
}

fn closed_container(sys: &dyn System, domain: &str) -> bool {
    let container = sys.home().join("Library/Containers").join(domain);
    sys.is_dir(&container) && sys.list_dir(&container.join("Data")).is_err()
}

pub fn read_domain(sys: &dyn System, domain: &str, host: bool) -> Dictionary {
    try_read_domain(sys, domain, host).unwrap_or_default()
}

pub fn section(host: bool) -> &'static str {
    if host {
        "defaults_host"
    } else {
        "defaults"
    }
}

pub fn followup_for(domain: &str) -> Option<FollowUp> {
    if domain == "com.apple.dock" {
        Some(FollowUp::KillDock)
    } else if matches!(
        domain,
        "NSGlobalDomain"
            | ".GlobalPreferences"
            | "-g"
            | "com.apple.finder"
            | "com.apple.desktopservices"
            | "com.apple.systemuiserver"
            | "com.apple.controlcenter"
            | "com.apple.screencapture"
            | "com.apple.TextInputMenu"
            | "com.apple.Spotlight"
    ) || domain.starts_with("com.apple.menuextra")
    {
        Some(FollowUp::ActivateSettings)
    } else if domain.starts_with("com.apple.") {
        Some(FollowUp::RefreshSettings)
    } else {
        None
    }
}

fn write_args(host: bool, domain: &str, key: &str, v: &Val) -> Option<Vec<String>> {
    let mut args: Vec<String> = Vec::new();
    if host {
        args.push("-currentHost".into());
    }
    match v {
        Val::Absent => args.extend(["delete".to_string(), domain.into(), key.into()]),
        Val::Plist(p) => {
            args.extend(["write".to_string(), domain.into(), key.into()]);
            args.extend(plistutil::write_value_args(p)?);
        }
        _ => return None,
    }
    Some(args)
}

fn is_set(t: &dyn TableLike, host: bool, domain: &str, key: &str) -> bool {
    tomlutil::nested_ref(t, &[section(host), domain])
        .map(|d| d.contains_key(key))
        .unwrap_or(false)
}

fn is_defined(t: &dyn TableLike, host: bool, domain: &str, key: &str) -> bool {
    is_set(t, host, domain, key)
        || (!host
            && (tomlutil::array_has(t, &["defaults_reset"], domain, key)
                || tomlutil::array_has(t, &["defaults_reset"], domain, &format!("-{key}"))))
}

impl Area for Defaults {
    fn kind(&self) -> AreaKind {
        AreaKind::Defaults
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let mut cache: HashMap<(String, bool), Option<Dictionary>> = HashMap::new();
        let mut out = value_entries(ctx, &mut cache);
        out.extend(reset_entries(ctx, &mut cache));
        out.extend(whole_entries(ctx)?);
        Ok(out)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        if let EntryId::Domain(domain) = &e.id {
            let rel = ctx
                .desired
                .defaults_whole
                .get(domain)
                .cloned()
                .unwrap_or_default();
            return format!(
                "defaults import {domain} {}",
                shell_quote(&ctx.repo.join(rel).to_string_lossy())
            );
        }
        let EntryId::Default { host, domain, key } = &e.id else {
            return "?".into();
        };
        let host = *host;
        match e
            .repo
            .as_ref()
            .and_then(|v| write_args(host, domain, key, v))
        {
            Some(args) => format!(
                "defaults {}",
                args.iter()
                    .map(|a| shell_quote(a))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            None => "unsupported value".into(),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            if let EntryId::Domain(domain) = &e.id {
                apply_whole(ctx, e, domain, &mut done)?;
                continue;
            }
            let EntryId::Default { host, domain, key } = &e.id else {
                continue;
            };
            let host = *host;
            if !valid_domain(domain) {
                anyhow::bail!("{domain:?} is not a preference domain; nothing written");
            }
            let Some(args) = e
                .repo
                .as_ref()
                .and_then(|v| write_args(host, domain, key, v))
            else {
                done.notes
                    .push(format!("{}: unsupported value, skipped", e.label));
                continue;
            };
            let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            let out = ctx.sys.run("defaults", &refs)?;
            if out.ok() {
                done.keys.push(e.key());
                done.followups.extend(followup_for(domain));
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
        if let EntryId::Domain(domain) = &e.id {
            let has =
                |t: &dyn TableLike| areas::pointer_of(t, &["defaults_whole"], domain).is_some();
            return Some(areas::place(ctx, doc, to, &has));
        }
        let EntryId::Default { host, domain, key } = &e.id else {
            return None;
        };
        Some(areas::place(ctx, doc, to, &|t| {
            is_defined(t, *host, domain, key)
        }))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut run = DefaultsCapture {
            ctx,
            to,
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
            if let EntryId::Domain(domain) = &e.id {
                run.whole(doc, e, domain)?;
                continue;
            }
            let Some(at) = DefaultKey::of(&e.id) else {
                continue;
            };
            let layer = areas::place(ctx, doc, to, &|t| is_defined(t, at.host, at.domain, at.key));
            match &e.mac {
                Some(Val::Plist(v)) => run.present(doc, e, &layer, v)?,
                _ => run.absent(doc, e, &layer)?,
            }
        }
        Ok(run.done)
    }
}

fn value_entries(ctx: &Ctx, cache: &mut HashMap<(String, bool), Option<Dictionary>>) -> Vec<Entry> {
    let mut out = Vec::new();
    for ((domain, host), keys) in &ctx.desired.defaults {
        let dict = cache
            .entry((domain.clone(), *host))
            .or_insert_with(|| try_read_domain(ctx.sys, domain, *host));
        for (key, tv) in keys {
            let Some(repo) = plistutil::toml_to_plist(tv) else {
                crate::ui::warn(&format!(
                    "defaults {domain} {key}: dates are not supported, skipped"
                ));
                continue;
            };
            let repo = Val::Plist(ctx.expand_value(repo));
            let mac = dict
                .as_ref()
                .and_then(|d| d.get(key).cloned())
                .map(|v| Val::Plist(ctx.expand_value(v)));
            out.push(Entry {
                id: EntryId::Default {
                    host: *host,
                    domain: domain.clone(),
                    key: key.clone(),
                },
                label: format!("{domain}{} {key}", if *host { " (host)" } else { "" }),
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
    out
}

fn reset_entries(ctx: &Ctx, cache: &mut HashMap<(String, bool), Option<Dictionary>>) -> Vec<Entry> {
    let mut out = Vec::new();
    for (domain, keys) in &ctx.desired.defaults_reset {
        let dict = cache
            .entry((domain.clone(), false))
            .or_insert_with(|| try_read_domain(ctx.sys, domain, false));
        for key in keys {
            let mac = dict
                .as_ref()
                .and_then(|d| d.get(key).cloned())
                .map(|v| Val::Plist(ctx.expand_value(v)));
            out.push(Entry {
                id: EntryId::Default {
                    host: false,
                    domain: domain.clone(),
                    key: key.clone(),
                },
                label: format!("{domain} {key}"),
                display: None,
                repo: Some(Val::Absent),
                mac,
                needs_root: false,
                note: Some(if dict.is_none() {
                    UNREADABLE.to_string()
                } else {
                    "reset".to_string()
                }),
                unreadable: dict.is_none().then_some(Unreadable::Domain),
                versions: None,
            });
        }
    }
    out
}

fn whole_entries(ctx: &Ctx) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for (domain, rel) in &ctx.desired.defaults_whole {
        if !crate::ctx::safe_rel(rel) {
            crate::ui::warn(&format!(
                "defaults_whole {domain}: {rel:?} is not a path inside the repository, skipped"
            ));
            continue;
        }
        if let Some(link) = crate::copies::repo_link(ctx, rel) {
            crate::ui::warn(&format!(
                "defaults_whole {domain}: {} is a symbolic link out of the repository, skipped",
                link.display()
            ));
            continue;
        }
        let repo = match ctx.sys.read(&ctx.repo.join(rel))? {
            Some(b) => plistutil::parse(&b).unwrap_or(Value::Dictionary(Dictionary::new())),
            None => Value::Dictionary(Dictionary::new()),
        };
        let mac = try_read_domain(ctx.sys, domain, false);
        let unreadable = mac.is_none();
        out.push(Entry {
            id: EntryId::Domain(domain.clone()),
            label: format!("{domain} (whole domain)"),
            display: None,
            repo: Some(Val::Plist(repo)),
            mac: mac.map(|d| Val::Plist(Value::Dictionary(d))),
            needs_root: false,
            note: Some(if unreadable {
                format!("{rel}, {UNREADABLE}")
            } else {
                rel.clone()
            }),
            unreadable: unreadable.then_some(Unreadable::Domain),
            versions: None,
        });
    }
    Ok(out)
}

fn apply_whole(ctx: &Ctx, e: &Entry, domain: &str, done: &mut Done) -> Result<()> {
    let Some(rel) = ctx.desired.defaults_whole.get(domain) else {
        return Ok(());
    };
    if !valid_domain(domain) {
        anyhow::bail!("defaults_whole {domain:?} is not a valid domain name; nothing written");
    }
    if !crate::ctx::safe_rel(rel) {
        anyhow::bail!(
            "defaults_whole {domain:?} points to {rel:?}, which is not a path inside the repository; nothing written"
        );
    }
    if crate::copies::repo_link(ctx, rel).is_some() {
        done.notes.push(format!(
            "{}: {rel} is a symbolic link out of the repository; nothing imported",
            e.label
        ));
        return Ok(());
    }
    let path = ctx.repo.join(rel);
    if !ctx.sys.exists(&path) {
        done.notes.push(format!(
            "{}: {} is missing from the repository",
            e.label, rel
        ));
        return Ok(());
    }
    let out = ctx
        .sys
        .run("defaults", &["import", domain, &path.to_string_lossy()])?;
    if out.ok() {
        done.keys.push(e.key());
        done.followups.extend(followup_for(domain));
    } else {
        done.notes.push(format!(
            "{}: defaults import failed: {}",
            e.label,
            out.stderr.trim()
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct DefaultKey<'a> {
    host: bool,
    domain: &'a str,
    key: &'a str,
}

impl<'a> DefaultKey<'a> {
    fn of(id: &'a EntryId) -> Option<Self> {
        match id {
            EntryId::Default { host, domain, key } => Some(DefaultKey {
                host: *host,
                domain,
                key,
            }),
            _ => None,
        }
    }
}

struct DefaultsCapture<'a> {
    ctx: &'a Ctx<'a>,
    to: Option<&'a Layer>,
    done: Done,
}

impl DefaultsCapture<'_> {
    fn whole(&mut self, doc: &mut DocumentMut, e: &Entry, domain: &str) -> Result<()> {
        let ctx = self.ctx;
        let Some(effective) = ctx.desired.defaults_whole.get(domain) else {
            return Ok(());
        };
        let Some(Val::Plist(v)) = &e.mac else {
            return Ok(());
        };
        let p = areas::pointer_file(
            ctx,
            doc,
            self.to,
            areas::PointerAt {
                table: &["defaults_whole"],
                key: domain,
            },
            effective,
        )?;
        self.done
            .writes
            .push((p.rel.clone(), plistutil::to_xml(v)?));
        let others = areas::elsewhere(ctx, doc, &|t| {
            areas::pointer_of(t, &["defaults_whole"], domain).is_some()
        });
        self.done.notes.extend(areas::layering_notes(
            ctx, &e.label, &p.layer, &p.cleared, &others,
        ));
        for r in &p.orphans {
            self.done.notes.push(format!(
                "{}: {r} is no longer used and was removed",
                e.label
            ));
        }
        self.done.drop_files.extend(p.orphans.iter().cloned());
        self.done.keys.push(e.key());
        Ok(())
    }

    fn present(
        &mut self,
        doc: &mut DocumentMut,
        e: &Entry,
        layer: &Layer,
        v: &Value,
    ) -> Result<()> {
        let ctx = self.ctx;
        let Some(at) = DefaultKey::of(&e.id) else {
            return Ok(());
        };
        let DefaultKey { host, domain, key } = at;
        let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(v.clone())) else {
            self.done.notes.push(format!(
                "{}: {} values have no TOML form; use defaults_whole",
                e.label,
                plistutil::type_name(v)
            ));
            return Ok(());
        };
        tomlutil::set_default(
            doc,
            layer,
            tomlutil::DefaultsKey {
                section: section(host),
                domain,
                key,
            },
            tv,
        )?;
        if !host {
            tomlutil::remove_reset(doc, layer, domain, key);
        }
        let cleared = cleared_above(ctx, doc, layer, e, at);
        let others = areas::elsewhere(ctx, doc, &|t| is_defined(t, host, domain, key));
        self.done.notes.extend(areas::layering_notes(
            ctx, &e.label, layer, &cleared, &others,
        ));
        self.done.keys.push(e.key());
        Ok(())
    }

    fn absent(&mut self, doc: &mut DocumentMut, e: &Entry, layer: &Layer) -> Result<()> {
        let ctx = self.ctx;
        let Some(at) = DefaultKey::of(&e.id) else {
            return Ok(());
        };
        let DefaultKey { host, domain, key } = at;
        let below = areas::defined_below_any(ctx, doc, layer, &|t| is_set(t, host, domain, key));
        if below && host {
            self.done.notes.push(format!(
                "{}: absent on this Mac but set in a lower layer; host keys have no reset, left as is",
                e.label
            ));
            return Ok(());
        }
        tomlutil::remove_default(doc, layer, section(host), domain, key);
        if below {
            tomlutil::push_reset(doc, layer, domain, key)?;
        }
        let cleared = cleared_above(ctx, doc, layer, e, at);
        if below {
            self.done.notes.push(format!(
                "{}: absent on this Mac, recorded as a reset in {}",
                e.label,
                layer.label()
            ));
        } else {
            let mut from = vec![layer.label()];
            from.extend(cleared.gone.iter().cloned());
            self.done.notes.push(format!(
                "{}: absent on this Mac, removed from {}",
                e.label,
                from.join(", ")
            ));
        }
        self.done.notes.extend(areas::kept_note(&e.label, &cleared));
        self.done.keys.push(e.key());
        Ok(())
    }
}

fn cleared_above(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    e: &Entry,
    at: DefaultKey,
) -> crate::layers::Cleared {
    let DefaultKey { host, domain, key } = at;
    let sec = section(host);
    let unreset = format!("-{key}");
    areas::clear_above(ctx, doc, layer, &e.id, &|t| {
        let value = tomlutil::remove_key(t, &[sec, domain], key);
        let reset = !host && tomlutil::remove_from_array(t, &["defaults_reset"], domain, key);
        let cancel = !host && tomlutil::remove_from_array(t, &["defaults_reset"], domain, &unreset);
        value || reset || cancel
    })
}
