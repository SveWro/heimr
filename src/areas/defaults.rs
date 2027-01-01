use crate::areas::{self, apps, Area, AreaKind, Done, FollowUp, PutBack};
use crate::config::App;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::plistutil::{self, try_parse_dict};
use crate::secrets::veil::hide_in_commands;
use crate::system::{Output, System};
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, bail, Result};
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
        Ok(o) if o.ok() => {
            try_parse_dict(&o.stdout).filter(|d| !d.is_empty() || !closed_container(sys, domain))
        }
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

fn shown_args(host: bool, domain: &str, key: &str, v: &Val) -> Option<Vec<String>> {
    let mut args = write_args(host, domain, key, v)?;
    if let Val::Plist(p) = v {
        let shown = plistutil::shown_value_args(p)?;
        args.truncate(args.len() - shown.len());
        args.extend(shown);
    }
    Some(args)
}

pub fn import_values(ctx: &Ctx, host: bool, domain: &str, dict: Dictionary) -> Result<Output> {
    Write::import(host, domain, dict)?.run(ctx)
}

const LONGEST_ARGUMENTS: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Write {
    args: Vec<String>,
    imported: Option<(String, Vec<u8>)>,
}

impl Write {
    pub fn of((host, domain, key): (bool, &str, &str), v: &Val) -> Option<Write> {
        let args = write_args(host, domain, key, v)?;
        match v {
            Val::Plist(value)
                if args.iter().map(String::len).sum::<usize>() > LONGEST_ARGUMENTS =>
            {
                Write::one((host, domain, key), value).ok()
            }
            _ => Some(Write {
                args,
                imported: None,
            }),
        }
    }

    fn one((host, domain, key): (bool, &str, &str), value: &Value) -> Result<Write> {
        let one = Dictionary::from_iter([(key.to_string(), value.clone())]);
        Write::import(host, domain, one)
    }

    fn import(host: bool, domain: &str, dict: Dictionary) -> Result<Write> {
        let xml = plistutil::to_xml(&Value::Dictionary(dict))?;
        let name = domain.rsplit('.').next().unwrap_or(domain).to_lowercase();
        let host = host.then(|| "-currentHost".to_string());
        let import = ["import".to_string(), domain.to_string()];
        Ok(Write {
            args: host.into_iter().chain(import).collect(),
            imported: Some((format!("{name}.plist"), xml)),
        })
    }

    pub fn hide(&self, ctx: &Ctx, value: &Val) {
        if let (Val::Plist(value), None) = (value, &self.imported) {
            hide_in_commands(ctx, value, &self.args);
        }
    }

    pub fn run(&self, ctx: &Ctx) -> Result<Output> {
        let mut args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let Some((name, xml)) = &self.imported else {
            return ctx.sys.run("defaults", &args);
        };
        let file = ctx.sys.temp_file(name, xml, 0o600)?;
        args.push(
            file.to_str()
                .ok_or_else(|| anyhow!("temp path is not UTF-8"))?,
        );
        let out = ctx.sys.run("defaults", &args);
        let _ = ctx.sys.remove(&file);
        out
    }
}

pub fn why_unwritten(out: Result<Output>) -> Option<String> {
    match out {
        Ok(out) if out.ok() => None,
        Ok(out) => Some(out.stderr.trim().to_string()),
        Err(why) => Some(format!("{why:#}")),
    }
}

pub fn delete_keys(ctx: &Ctx, domain: &str, keys: &[&str]) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    for key in keys {
        let why = match ctx.sys.run("defaults", &["delete", domain, key]) {
            Ok(o) if o.ok() => continue,
            Ok(o) => o.stderr.trim().to_string(),
            Err(e) => format!("{e:#}"),
        };
        failed.push((key.to_string(), why));
    }
    failed
}

fn put_back_domain(ctx: &Ctx, p: &PutBack, domain: &str, done: &mut Done) -> Result<()> {
    let old = p.old.as_ref().and_then(Value::as_dictionary);
    let old = old.cloned().unwrap_or_default();
    let gone: Vec<&str> = p
        .keys
        .iter()
        .filter(|k| !old.contains_key(k))
        .map(String::as_str)
        .collect();
    if !old.is_empty() {
        let out = import_values(ctx, false, domain, old)?;
        if !out.ok() {
            done.notes.push(format!(
                "{}: defaults import failed: {}",
                p.entry.label,
                out.stderr.trim()
            ));
            return Ok(());
        }
    }
    let there = try_read_domain(ctx.sys, domain, false);
    let gone: Vec<&str> = gone
        .into_iter()
        .filter(|k| there.as_ref().is_none_or(|d| d.contains_key(k)))
        .collect();
    let failed = delete_keys(ctx, domain, &gone);
    if failed.is_empty() {
        done.keys.push(p.entry.key());
    }
    done.notes.extend(
        failed
            .iter()
            .map(|(key, why)| format!("{}: {key} could not be deleted: {why}", p.entry.label)),
    );
    if !failed.is_empty() {
        done.followups.extend(followup_for(domain));
    }
    Ok(())
}

fn put_back_key(ctx: &Ctx, p: &PutBack, at: (bool, &str, &str), done: &mut Done) -> Result<()> {
    let value = p.old.clone().map_or(Val::Absent, Val::Plist);
    let write = match (Write::of(at, &value), &p.old) {
        (Some(write), _) => write,
        (None, Some(v)) => Write::one(at, v)?,
        (None, None) => return Ok(()),
    };
    write.hide(ctx, &value);
    if let Some(why) = why_unwritten(write.run(ctx)) {
        let label = &p.entry.label;
        done.notes.push(format!("{label}: defaults failed: {why}"));
        return Ok(());
    }
    done.keys.push(p.entry.key());
    Ok(())
}

pub fn followups_of(p: &PutBack) -> Vec<FollowUp> {
    let (host, domain, key) = match (&p.entry.id, &p.app) {
        (EntryId::Default { host, domain, key }, _) => (*host, domain, Some(key)),
        (EntryId::Domain(domain), _) => (false, domain, None),
        (EntryId::AppValue { key, .. }, Some(app)) => (false, &app.domain, Some(key)),
        _ => return Vec::new(),
    };
    let own = matches!(p.entry.id, EntryId::AppValue { .. });
    let mut out: Vec<FollowUp> = followup_for(domain).filter(|_| !own).into_iter().collect();
    if let Some(app) = &p.app {
        let process = app.process.clone();
        let value = p.old.clone().map_or(Val::Absent, Val::Plist);
        let write = key.and_then(|key| Write::of((host, domain, key), &value));
        out.extend(write.map(|write| FollowUp::WriteAgain {
            process: process.clone(),
            write,
        }));
        out.push(FollowUp::RestartApp(process));
    }
    out
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut done = Done::default();
    for p in sel {
        let domain = match (&p.entry.id, &p.app) {
            (EntryId::Default { domain, .. } | EntryId::Domain(domain), _) => domain,
            (EntryId::AppValue { .. }, Some(app)) => &app.domain,
            _ => continue,
        };
        if !valid_domain(domain) {
            bail!("{domain:?} is not a preference domain; nothing written");
        }
        let written = done.keys.len();
        match &p.entry.id {
            EntryId::Domain(_) => put_back_domain(ctx, p, domain, &mut done)?,
            EntryId::Default { host, key, .. } => {
                put_back_key(ctx, p, (*host, domain, key), &mut done)?;
            }
            EntryId::AppValue { key, .. } => {
                put_back_key(ctx, p, (false, domain, key), &mut done)?;
            }
            _ => {}
        }
        if done.keys.len() > written {
            done.followups.extend(followups_of(p));
        }
    }
    Ok(done)
}

fn resets_app<'a>(ctx: &'a Ctx, e: &Entry) -> Option<&'a App> {
    match (&e.id, &e.repo) {
        (
            EntryId::Default {
                host: false,
                domain,
                ..
            },
            Some(Val::Absent),
        ) => apps::managed(ctx).find(|a| a.domain == *domain),
        _ => None,
    }
}

fn is_set(t: &dyn TableLike, host: bool, domain: &str, key: &str) -> bool {
    tomlutil::nested_ref(t, &[section(host), domain])
        .map(|d| d.contains_key(key))
        .unwrap_or(false)
}

fn is_defined(t: &dyn TableLike, host: bool, domain: &str, key: &str) -> bool {
    tomlutil::sets_default(t, section(host), domain, key)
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
            return describe_whole(ctx, e, domain);
        }
        let EntryId::Default { host, domain, key } = &e.id else {
            return "?".into();
        };
        let host = *host;
        match e
            .repo
            .as_ref()
            .and_then(|v| shown_args(host, domain, key, v))
        {
            Some(args) => format!(
                "defaults {}{}",
                args.iter()
                    .map(|a| shell_quote(a))
                    .collect::<Vec<_>>()
                    .join(" "),
                resets_app(ctx, e)
                    .map(|app| format!(" (reset), then restart {}", app.process))
                    .unwrap_or_default()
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
            let wanted = e.repo.as_ref();
            let Some(write) = wanted.and_then(|v| Write::of((host, domain, key), v)) else {
                done.notes
                    .push(format!("{}: unsupported value, skipped", e.label));
                continue;
            };
            if let Some(value) = wanted {
                write.hide(ctx, value);
            }
            if let Some(why) = why_unwritten(write.run(ctx)) {
                done.notes
                    .push(format!("{}: defaults failed: {why}", e.label));
            } else {
                done.keys.push(e.key());
                done.followups.extend(followup_for(domain));
                if let Some(app) = resets_app(ctx, e) {
                    let process = app.process.clone();
                    done.followups.push(FollowUp::RestartApp(process.clone()));
                    done.followups.push(FollowUp::WriteAgain { process, write });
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
            let repo = match plistutil::from_toml(tv) {
                Ok(repo) => repo,
                Err(why) => {
                    crate::ui::warn(&format!("defaults {domain} {key} holds {why}; skipped"));
                    continue;
                }
            };
            let repo = Val::Plist(ctx.expand_value(key, repo));
            let mac = dict
                .as_ref()
                .and_then(|d| d.get(key).cloned())
                .map(|v| Val::Plist(ctx.expand_value(key, v)));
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
    let d = &ctx.desired;
    let of = |host: bool| {
        d.resets(host)
            .iter()
            .map(move |(dm, keys)| (host, dm, keys))
    };
    for (host, domain, keys) in of(false).chain(of(true)) {
        let dict = cache
            .entry((domain.clone(), host))
            .or_insert_with(|| try_read_domain(ctx.sys, domain, host));
        for key in keys {
            let mac = dict
                .as_ref()
                .and_then(|d| d.get(key).cloned())
                .map(|v| Val::Plist(ctx.expand_value(key, v)));
            out.push(Entry {
                id: EntryId::Default {
                    host,
                    domain: domain.clone(),
                    key: key.clone(),
                },
                label: format!("{domain}{} {key}", if host { " (host)" } else { "" }),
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
        let (repo, why) = match ctx.sys.read(&ctx.repo.join(rel))? {
            Some(b) => match plistutil::try_parse_dict(&b) {
                Some(d) => (Some(Value::Dictionary(d)), ""),
                None => {
                    let why = plistutil::why_not(&b);
                    crate::ui::warn(&format!("defaults_whole {domain}: {rel} {why}, skipped"));
                    (None, why)
                }
            },
            None => (Some(Value::Dictionary(Dictionary::new())), ""),
        };
        let mac = repo
            .as_ref()
            .and_then(|_| try_read_domain(ctx.sys, domain, false));
        let unreadable = match (&repo, &mac) {
            (None, _) => Some(Unreadable::Repo),
            (_, None) => Some(Unreadable::Domain),
            _ => None,
        };
        out.push(Entry {
            id: EntryId::Domain(domain.clone()),
            label: format!("{domain} (whole domain)"),
            display: None,
            repo: repo.map(Val::Plist),
            mac: mac.map(|d| Val::Plist(Value::Dictionary(d))),
            needs_root: false,
            note: Some(match unreadable {
                Some(Unreadable::Repo) => format!("{rel} {why}"),
                Some(_) => format!("{rel}, {UNREADABLE}"),
                None => rel.clone(),
            }),
            unreadable,
            versions: None,
        });
    }
    Ok(out)
}

pub fn whole_keys(v: &Option<Val>) -> Option<&Dictionary> {
    match v {
        Some(Val::Plist(v)) => v.as_dictionary(),
        _ => None,
    }
}

fn surplus_keys(e: &Entry) -> Vec<&str> {
    let (Some(repo), Some(mac)) = (whole_keys(&e.repo), whole_keys(&e.mac)) else {
        return Vec::new();
    };
    if repo.is_empty() {
        return Vec::new();
    }
    mac.keys()
        .filter(|k| !repo.contains_key(k))
        .map(String::as_str)
        .collect()
}

fn clears_all(file: &Dictionary, e: &Entry) -> bool {
    file.is_empty() && !whole_keys(&e.mac).is_some_and(Dictionary::is_empty)
}

pub fn nothing_to_import(e: &Entry) -> bool {
    matches!(e.id, EntryId::Domain(_))
        && whole_keys(&e.repo).is_some_and(|file| clears_all(file, e))
}

fn describe_whole(ctx: &Ctx, e: &Entry, domain: &str) -> String {
    let whole = &ctx.desired.defaults_whole;
    let rel = whole.get(domain).cloned().unwrap_or_default();
    if nothing_to_import(e) {
        let there = ctx.sys.exists(&ctx.repo.join(&rel));
        let why = if there { "empty" } else { "missing" };
        return format!("nothing, because {rel} is {why}");
    }
    let import = format!(
        "defaults import {} {}",
        shell_quote(domain),
        shell_quote(&ctx.repo.join(rel).to_string_lossy())
    );
    let surplus = surplus_keys(e);
    if surplus.is_empty() {
        return import;
    }
    let keys = crate::output::n(surplus.len(), "key", "keys");
    format!("delete {keys} after {import}")
}

pub fn deletions(ctx: &Ctx, e: &Entry) -> Option<String> {
    let EntryId::Domain(domain) = &e.id else {
        return None;
    };
    let rel = ctx.desired.defaults_whole.get(domain)?;
    let surplus = surplus_keys(e);
    if surplus.is_empty() {
        return None;
    }
    Some(format!(
        "heimr apply deletes {} of {domain} that {} not in {rel}: {}",
        crate::output::n(surplus.len(), "key", "keys"),
        if surplus.len() == 1 { "is" } else { "are" },
        surplus.join(", ")
    ))
}

fn delete_surplus(ctx: &Ctx, e: &Entry, domain: &str, file: &Dictionary) -> Vec<String> {
    let mut surplus = surplus_keys(e);
    surplus.retain(|k| !file.contains_key(k));
    if surplus.is_empty() {
        return Vec::new();
    }
    let now = try_read_domain(ctx.sys, domain, false);
    let there = |key: &str| now.as_ref().is_none_or(|d| d.contains_key(key));
    let mut failed = Vec::new();
    for key in surplus.into_iter().filter(|k| there(k)) {
        let why = match ctx.sys.run("defaults", &["delete", domain, key]) {
            Ok(o) if o.ok() => continue,
            Ok(o) => o.stderr.trim().to_string(),
            Err(e) => format!("{e:#}"),
        };
        failed.push(format!("{}: {key} could not be deleted: {why}", e.label));
    }
    failed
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
    let Some(bytes) = ctx.sys.read(&path)? else {
        done.notes.push(format!(
            "{}: {} is missing from the repository",
            e.label, rel
        ));
        return Ok(());
    };
    let Some(file) = try_parse_dict(&bytes) else {
        done.notes.push(format!(
            "{}: {rel} {}; nothing imported",
            e.label,
            plistutil::why_not(&bytes)
        ));
        return Ok(());
    };
    if clears_all(&file, e) {
        let name = shell_quote(domain);
        done.notes.push(format!(
            "{}: {rel} is empty, so heimr leaves the keys on this Mac unchanged; `heimr capture defaults {name}` records them, `defaults delete {name}` removes them all",
            e.label
        ));
        return Ok(());
    }
    let out = ctx
        .sys
        .run("defaults", &["import", domain, &path.to_string_lossy()])?;
    if out.ok() {
        let failed = delete_surplus(ctx, e, domain, &file);
        if failed.is_empty() {
            done.keys.push(e.key());
        }
        done.notes.extend(failed);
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
        let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(key, v.clone())) else {
            self.done.notes.push(format!(
                "{} {}{}",
                e.label,
                plistutil::unstorable(v),
                if host { "" } else { "; use defaults_whole" }
            ));
            return Ok(());
        };
        let place = tomlutil::DefaultsKey {
            section: section(host),
            domain,
            key,
        };
        tomlutil::set_default(doc, layer, place, tv)?;
        tomlutil::remove_reset_of(doc, layer, place);
        let cleared = cleared_above(ctx, doc, layer, e, at);
        let others = areas::elsewhere(ctx, doc, &|t| is_defined(t, host, domain, key));
        self.done.notes.extend(areas::layering_notes(
            ctx, &e.label, layer, &cleared, &others,
        ));
        self.done.keys.push(e.key());
        Ok(())
    }

    fn reset(
        &mut self,
        doc: &mut DocumentMut,
        e: &Entry,
        layer: &Layer,
        at: DefaultKey,
    ) -> Result<()> {
        let ctx = self.ctx;
        let DefaultKey { host, domain, key } = at;
        let place = tomlutil::DefaultsKey {
            section: section(host),
            domain,
            key,
        };
        tomlutil::remove_default(doc, layer, place.section, domain, key);
        tomlutil::push_reset_of(doc, layer, place)?;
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
        if e.repo == Some(Val::Absent) {
            return self.reset(doc, e, layer, at);
        }
        let below = areas::defined_below_any(ctx, doc, layer, &|t| is_set(t, host, domain, key))
            || (!host && !ctx.config.base_values(&ctx.machine, domain, key).is_empty());
        if below && host {
            self.done.notes.push(format!(
                "{}: absent on this Mac but set in a lower layer, left as is; `{}` records that it has to remain absent",
                e.label,
                crate::output::named_command("heimr reset", &[domain, key], " --host")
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
    let place = tomlutil::DefaultsKey {
        section: section(host),
        domain,
        key,
    };
    areas::clear_above(ctx, doc, layer, &e.id, &|t| {
        let value = tomlutil::remove_key(t, &[place.section, domain], key);
        tomlutil::take_reset(t, place) || value
    })
}
