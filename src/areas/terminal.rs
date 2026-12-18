use crate::areas::defaults::{read_domain, try_read_domain};
use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::plistutil;
use crate::tomlutil::Layer;
use anyhow::{anyhow, bail, Result};
use plist::{Dictionary, Value};
use toml_edit::{DocumentMut, TableLike};

pub struct Terminal;

pub const DOMAIN: &str = "com.apple.Terminal";
pub const KEYS: [&str; 4] = [
    "Default Window Settings",
    "Startup Window Settings",
    "Man Page Window Settings",
    "SecureKeyboardEntry",
];

const DEFAULT_PLIST: &str = "files/defaults/com.apple.Terminal.plist";

const PROFILE_CHOICES: [&str; 3] = [
    "Default Window Settings",
    "Startup Window Settings",
    "Man Page Window Settings",
];

fn named_profile(key: &str, v: &Value) -> Option<(String, String)> {
    if !PROFILE_CHOICES.contains(&key) {
        return None;
    }
    v.as_string().map(|n| (key.to_string(), n.to_string()))
}

fn bring_along(
    prof: &mut Dictionary,
    named: &[(String, String)],
    source: &Dictionary,
    notes: &mut Vec<String>,
) {
    for (key, name) in named {
        if prof.contains_key(name) {
            continue;
        }
        if let Some(p) = source.get(name) {
            prof.insert(name.clone(), p.clone());
            notes.push(format!(
                "terminal: profile {name} came along with {key}, which names it"
            ));
        }
    }
}

fn repo_plist(ctx: &Ctx) -> Result<Option<(std::path::PathBuf, Dictionary)>> {
    let Some(rel) = &ctx.desired.terminal_plist else {
        return Ok(None);
    };
    if !crate::ctx::safe_rel(rel) {
        bail!("terminal plist {rel:?} is not a path inside the repository");
    }
    if let Some(link) = crate::copies::repo_link(ctx, rel) {
        bail!(
            "terminal plist {rel:?} lies behind the symbolic link {}",
            link.display()
        );
    }
    let path = ctx.repo.join(rel);
    let dict = match ctx.sys.read(&path)? {
        Some(bytes) => plistutil::parse_dict(&bytes),
        None => Dictionary::new(),
    };
    Ok(Some((path, dict)))
}

fn profiles(d: &Dictionary) -> Dictionary {
    d.get("Window Settings")
        .and_then(Value::as_dictionary)
        .cloned()
        .unwrap_or_default()
}

fn has_pointer(t: &dyn TableLike) -> bool {
    areas::pointer_of(t, &["terminal"], "plist").is_some()
}

impl Area for Terminal {
    fn kind(&self) -> AreaKind {
        AreaKind::Terminal
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let (repo, declared) = match repo_plist(ctx)? {
            Some((_, d)) => (d, true),
            None => (Dictionary::new(), false),
        };
        let read = try_read_domain(ctx.sys, DOMAIN, false);
        if read.is_none() && !declared {
            return Ok(vec![]);
        }
        let unread = read.is_none();
        let mac = read.unwrap_or_default();
        let (rp, mp) = (profiles(&repo), profiles(&mac));
        let mut out = Vec::new();
        for (name, v) in rp.iter() {
            out.push(terminal_entry(
                EntryId::TerminalProfile(name.clone()),
                format!("Terminal profile {name}"),
                Some(Val::Plist(v.clone())),
                mp.get(name).cloned().map(Val::Plist),
                None,
            ));
        }
        for (name, v) in mp.iter() {
            if !rp.contains_key(name) {
                out.push(terminal_entry(
                    EntryId::TerminalProfile(name.clone()),
                    format!("Terminal profile {name}"),
                    None,
                    Some(Val::Plist(v.clone())),
                    Some("only on this Mac".into()),
                ));
            }
        }
        for k in KEYS {
            let (id, label) = (EntryId::TerminalKey(k.to_string()), format!("Terminal {k}"));
            if let Some(v) = repo.get(k) {
                let mac = mac.get(k).cloned().map(Val::Plist);
                out.push(terminal_entry(
                    id,
                    label,
                    Some(Val::Plist(v.clone())),
                    mac,
                    None,
                ));
            } else if let (false, Some(v)) = (declared, mac.get(k)) {
                out.push(terminal_entry(
                    id,
                    label,
                    None,
                    Some(Val::Plist(v.clone())),
                    None,
                ));
            }
        }
        if unread {
            crate::areas::defaults::mark_unreadable(&mut out);
        }
        Ok(out)
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        let runs = match &e.repo {
            Some(Val::Plist(Value::Dictionary(d))) => d
                .get("CommandString")
                .and_then(Value::as_string)
                .map(|c| format!("; every new window runs {c:?}"))
                .unwrap_or_default(),
            _ => String::new(),
        };
        format!(
            "merge {} into {DOMAIN} and import it{runs}; quit Terminal with ⌘Q to see it",
            e.label
        )
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        if sel.is_empty() {
            return Ok(done);
        }
        let Some(mut mac) = try_read_domain(ctx.sys, DOMAIN, false) else {
            bail!("cannot read {DOMAIN}; Terminal was left alone");
        };
        let mut prof = profiles(&mac);
        let mut named = Vec::new();
        for e in sel {
            let Some(Val::Plist(v)) = &e.repo else {
                continue;
            };
            match &e.id {
                EntryId::TerminalProfile(name) => {
                    prof.insert(name.to_string(), v.clone());
                }
                EntryId::TerminalKey(k) => {
                    mac.insert(k.to_string(), v.clone());
                    named.extend(named_profile(k, v));
                }
                _ => {}
            }
        }
        if named.iter().any(|(_, n)| !prof.contains_key(n)) {
            if let Some((_, repo)) = repo_plist(ctx)? {
                bring_along(&mut prof, &named, &profiles(&repo), &mut done.notes);
            }
        }
        mac.insert("Window Settings".into(), Value::Dictionary(prof));
        let xml = plistutil::to_xml(&Value::Dictionary(mac))?;
        let file = ctx.sys.temp_file("terminal.plist", &xml, 0o600)?;
        let path = file
            .to_str()
            .ok_or_else(|| anyhow!("temp path is not UTF-8"))?;
        let out = ctx.sys.run("defaults", &["import", DOMAIN, path]);
        let _ = ctx.sys.remove(&file);
        let out = out?;
        if !out.ok() {
            bail!("defaults import {DOMAIN} failed: {}", out.stderr.trim());
        }
        done.keys.extend(sel.iter().map(|e| e.key()));
        done.followups.push(FollowUp::Note(
            "Terminal reads its profiles at start: quit it with ⌘Q and reopen it.".into(),
        ));
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        _e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        Some(areas::place(ctx, doc, to, &has_pointer))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        let effective = ctx
            .desired
            .terminal_plist
            .clone()
            .unwrap_or_else(|| DEFAULT_PLIST.to_string());
        let (changes, named) = terminal_changes(sel, &mut done);
        if done.keys.is_empty() {
            return Ok(done);
        }
        let p = areas::pointer_file(
            ctx,
            doc,
            to,
            areas::PointerAt {
                table: &["terminal"],
                key: "plist",
            },
            &effective,
        )?;
        let kept = !p.cleared.kept.is_empty();
        let base_rel = match (&p.before, kept) {
            (Some(rel), true) => Some(rel.clone()),
            (None, true) => inherited_pointer(ctx, doc, &p.layer),
            _ => None,
        };
        if p.before.is_none() && kept {
            refuse_switch(ctx, doc, sel, &p, base_rel.as_deref())?;
        }
        let mut repo = base_plist(ctx, base_rel, kept)?;
        let mut prof = profiles(&repo);
        for (kind, name, v) in changes {
            let target = if kind == "profile" {
                &mut prof
            } else {
                &mut repo
            };
            match v {
                Some(v) => {
                    target.insert(name, v);
                }
                None => {
                    target.remove(&name);
                }
            }
        }
        if named.iter().any(|(_, n)| !prof.contains_key(n)) {
            let mac = profiles(&read_domain(ctx.sys, DOMAIN, false));
            bring_along(&mut prof, &named, &mac, &mut done.notes);
        }
        repo.insert("Window Settings".into(), Value::Dictionary(prof));
        done.writes
            .push((p.rel.clone(), plistutil::to_xml(&Value::Dictionary(repo))?));
        pointer_notes(ctx, doc, &p, &effective, &mut done);
        Ok(done)
    }
}

fn pointer_notes(
    ctx: &Ctx,
    doc: &DocumentMut,
    p: &areas::Pointer,
    effective: &str,
    done: &mut Done,
) {
    if p.rel != effective {
        done.notes
            .push(format!("terminal: {} now uses {}", p.layer.label(), p.rel));
    }
    let others = areas::elsewhere(ctx, doc, &has_pointer);
    done.notes.extend(areas::layering_notes(
        ctx, "terminal", &p.layer, &p.cleared, &others,
    ));
    for r in &p.orphans {
        done.notes
            .push(format!("terminal: {r} is no longer used and was removed"));
    }
    done.drop_files.extend(p.orphans.iter().cloned());
}

fn terminal_entry(
    id: EntryId,
    label: String,
    repo: Option<Val>,
    mac: Option<Val>,
    note: Option<String>,
) -> Entry {
    Entry {
        id,
        label,
        display: None,
        repo,
        mac,
        needs_root: false,
        note,
        unreadable: None,
        versions: None,
    }
}

type Changes = Vec<(&'static str, String, Option<Value>)>;

fn terminal_changes(sel: &[&Entry], done: &mut Done) -> (Changes, Vec<(String, String)>) {
    let mut changes: Changes = Vec::new();
    let mut named = Vec::new();
    for e in sel {
        let v = match &e.mac {
            Some(Val::Plist(v)) => Some(v.clone()),
            None => None,
            Some(_) => {
                done.notes
                    .push(format!("{}: not a value heimr can take over", e.label));
                continue;
            }
        };
        match &e.id {
            EntryId::TerminalProfile(name) => {
                changes.push(("profile", name.to_string(), v));
            }
            EntryId::TerminalKey(k) => {
                if let Some(v) = &v {
                    named.extend(named_profile(k, v));
                }
                changes.push(("key", k.to_string(), v));
            }
            _ => continue,
        }
        done.keys.push(e.key());
    }
    (changes, named)
}

fn inherited_pointer(ctx: &Ctx, doc: &DocumentMut, layer: &Layer) -> Option<String> {
    ctx.below(layer).into_iter().rev().find_map(|l| {
        crate::tomlutil::layer_table_ref(doc, &l)
            .and_then(|t| areas::pointer_of(t, &["terminal"], "plist"))
    })
}

fn refuse_switch(
    ctx: &Ctx,
    doc: &DocumentMut,
    sel: &[&Entry],
    p: &areas::Pointer,
    base_rel: Option<&str>,
) -> Result<()> {
    let others = ctx.other_machines();
    let after = sel
        .first()
        .and_then(|e| areas::resolved_values(doc, &others, &e.id))
        .unwrap_or_default();
    let base = base_rel.map(areas::norm_rel);
    let moved: Vec<String> = others
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            let now = after.get(*i).cloned().flatten();
            let had = ctx
                .config
                .desired_for(m)
                .ok()
                .and_then(|d| d.terminal_plist)
                .map(|r| areas::norm_rel(&r));
            now.as_deref() == Some(p.rel.as_str()) && had != base
        })
        .map(|(_, m)| m.clone())
        .collect();
    if !moved.is_empty() {
        bail!(
            "terminal: {} has no Terminal file of its own yet, and {} would switch to one built from {}, which {} not use; nothing was saved. Capture with --to here instead",
            p.layer.label(),
            moved.join(", "),
            base.as_deref().unwrap_or("Terminal's own defaults"),
            if moved.len() == 1 { "it does" } else { "they do" }
        );
    }
    Ok(())
}

fn base_plist(ctx: &Ctx, base_rel: Option<String>, kept: bool) -> Result<Dictionary> {
    let read = |rel: &str| -> Result<Dictionary> {
        Ok(ctx
            .sys
            .read(&ctx.repo.join(rel))?
            .map(|b| plistutil::parse_dict(&b))
            .unwrap_or_default())
    };
    Ok(match (base_rel, kept) {
        (Some(rel), _) => read(&rel)?,
        (None, true) => Dictionary::new(),
        (None, false) => match repo_plist(ctx)? {
            Some((_, d)) => d,
            None => Dictionary::new(),
        },
    })
}
