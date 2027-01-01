mod brewfile;
mod names;
mod plan;
mod ruby;

pub use brewfile::{read, Brewfile, Call, Left, Literal};

use crate::areas::packages::{self, PackageKind};
use crate::areas::services::{Reader, ServiceKind};
use crate::areas::AreaKind;
use crate::commands::{switched_off, trust_note};
use crate::config::MAX_CONFIG;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::machines::{agreed, saved};
use crate::model::{EntryId, Val};
use crate::output::{n, shell_quote};
use crate::projects::SINCE;
use crate::secrets;
use crate::service_commands;
use crate::service_lists::Place;
use crate::state::State;
use crate::taps::{self, tap_key};
use crate::ui::{self, Mark};
use anyhow::{bail, Context, Result};
use names::Found;
use plan::Plan;
use std::collections::HashSet;
use std::path::PathBuf;
use toml_edit::Value;

#[derive(Debug, Clone, Copy)]
pub struct ImportOptions<'a> {
    pub file: Option<&'a str>,
    pub to: &'a str,
    pub yes: bool,
}

struct Source {
    shown: String,
    typed: String,
    text: String,
}

const STDIN: &str = "-";

pub(crate) fn store_id(value: &Value) -> i64 {
    let table = value.as_inline_table();
    let id = table.and_then(|t| t.get("id")).and_then(Value::as_integer);
    id.unwrap_or_default()
}

fn from_variable(ctx: &Ctx, variable: &str) -> Option<PathBuf> {
    let named = ctx.sys.env_var(variable).filter(|path| !path.is_empty())?;
    let path = ctx.expand_home(&named);
    let here = std::env::current_dir().ok();
    Some(here.map_or(path.clone(), |dir| dir.join(&path)))
}

fn usual_places(ctx: &Ctx) -> Vec<PathBuf> {
    let here = std::env::current_dir().ok();
    let of_homebrew = match from_variable(ctx, "XDG_CONFIG_HOME") {
        Some(dir) => dir.join("homebrew"),
        None => ctx.home.join(".homebrew"),
    };
    [
        from_variable(ctx, "HOMEBREW_BUNDLE_FILE"),
        here.map(|dir| dir.join("Brewfile")),
        from_variable(ctx, "HOMEBREW_BUNDLE_FILE_GLOBAL"),
        Some(of_homebrew.join("Brewfile")),
        Some(ctx.home.join(".Brewfile")),
        Some(ctx.home.join(".config/homebrew/Brewfile")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn usual_file(ctx: &Ctx) -> Result<PathBuf> {
    let there = |p: &PathBuf| ctx.sys.exists(p) && !ctx.sys.is_dir(p);
    let named = from_variable(ctx, "HOMEBREW_BUNDLE_FILE");
    if let Some(missing) = named.filter(|p| !there(p)) {
        return Err(ui::not_found(format!(
            "HOMEBREW_BUNDLE_FILE names {}, and there is no such file; name the file to import",
            ui::tilde(&ctx.home, &missing)
        )));
    }
    let mut found = usual_places(ctx);
    let mut seen = HashSet::new();
    found.retain(|p| there(p) && seen.insert(ctx.sys.resolve(p)));
    let mut found = found.into_iter();
    let Some(first) = found.next() else {
        return Err(ui::not_found(
            "there is no Brewfile in this folder, no ~/.Brewfile and none in ~/.homebrew or ~/.config/homebrew, and HOMEBREW_BUNDLE_FILE, HOMEBREW_BUNDLE_FILE_GLOBAL and XDG_CONFIG_HOME lead to none; name the file, or let `brew bundle dump --file=~/Brewfile` write one from what is installed",
        ));
    };
    ui::note(&format!("heimr reads {}", ui::tilde(&ctx.home, &first)));
    for other in found {
        ui::note(&format!(
            "{} exists as well, and heimr does not read it",
            ui::tilde(&ctx.home, &other)
        ));
    }
    Ok(first)
}

fn named_file(ctx: &Ctx, typed: &str) -> Result<PathBuf> {
    let path = ctx.expand_home(typed);
    let path = match ctx.sys.is_dir(&path) {
        true => path.join("Brewfile"),
        false => path,
    };
    if ctx.sys.exists(&path) {
        return Ok(path);
    }
    Err(ui::not_found(format!(
        "there is no file {}",
        ui::tilde(&ctx.home, &path)
    )))
}

fn text_of(shown: &str, bytes: Vec<u8>) -> Result<String> {
    if bytes.len() > MAX_CONFIG {
        return Err(too_large(shown));
    }
    String::from_utf8(bytes).map_err(|_| {
        ui::wrong_use(format!(
            "{shown} is not a text file in UTF-8, so it cannot be a Brewfile"
        ))
    })
}

fn too_large(shown: &str) -> anyhow::Error {
    ui::wrong_use(format!(
        "{shown} is larger than the {} MiB heimr reads, so it cannot be a Brewfile",
        MAX_CONFIG / 1024 / 1024
    ))
}

fn source(ctx: &Ctx, file: Option<&str>) -> Result<Source> {
    if file == Some(STDIN) {
        let shown = "standard input".to_string();
        let bytes = ctx.sys.input(MAX_CONFIG + 1)?;
        return Ok(Source {
            text: text_of(&shown, bytes)?,
            shown,
            typed: STDIN.into(),
        });
    }
    let path = match file {
        Some(typed) => named_file(ctx, typed)?,
        None => usual_file(ctx)?,
    };
    let shown = ui::tilde(&ctx.home, &path);
    if ctx
        .sys
        .size_of(&path)
        .is_some_and(|s| s > MAX_CONFIG as u64)
    {
        return Err(too_large(&shown));
    }
    let bytes = ctx.sys.read(&path)?;
    let bytes = bytes.with_context(|| format!("{shown} no longer exists"))?;
    Ok(Source {
        text: text_of(&shown, bytes)?,
        typed: shell_quote(&shown),
        shown,
    })
}

fn state_words(seen: Option<&Option<Val>>) -> String {
    let words = match seen {
        Some(Some(Val::Present)) => "installed",
        Some(Some(Val::Absent)) => "not installed",
        Some(Some(_)) => "installed by hand",
        _ => "",
    };
    words.into()
}

fn look(ctx: &Ctx, plan: &Plan) -> Vec<Option<Val>> {
    if ctx.rank(&plan.layer).is_none() || switched_off(ctx, AreaKind::Packages).is_some() {
        return Vec::new();
    }
    let keys: Vec<(PackageKind, String)> =
        plan.fresh.iter().map(|f| (f.kind, f.key_name())).collect();
    let wanted: Vec<(PackageKind, &str)> = keys.iter().map(|(k, n)| (*k, n.as_str())).collect();
    packages::first_looks(ctx, &wanted)
}

fn show(plan: &Plan, seen: &[Option<Val>]) {
    let mut rows: Vec<(usize, Vec<String>)> = Vec::new();
    for (at, f) in plan.fresh.iter().enumerate() {
        rows.push((
            f.line,
            vec![
                f.kind.to_string(),
                f.name.clone(),
                f.detail.clone(),
                state_words(seen.get(at)),
            ],
        ));
    }
    for (line, name) in &plan.starts {
        let row = ["service", name, "starts at login", ""];
        rows.push((*line, row.map(str::to_string).to_vec()));
    }
    rows.sort_by_key(|(line, _)| *line);
    let mut table = ui::Table::new(&["line", "type", "name", "detail", "this mac"])
        .align(0, ui::Align::Right)
        .fit(3);
    for (line, mut cells) in rows {
        cells.insert(0, line.to_string());
        if seen.is_empty() {
            cells.pop();
        }
        table.row(cells);
    }
    if !table.is_empty() {
        ui::table(&table);
        ui::blank();
    }
}

fn lines(list: &[usize]) -> String {
    let all: Vec<String> = list.iter().map(usize::to_string).collect();
    format!(
        "{} {}",
        if list.len() == 1 { "line" } else { "lines" },
        all.join(", ")
    )
}

fn shown_line(text: &str) -> String {
    ui::truncate(&crate::agent::without_secrets(&ui::flat(text)), 70)
}

fn tell(ctx: &Ctx, plan: &Plan) {
    if !plan.there.is_empty() {
        ui::note(&format!(
            "already in the repo for {}: {}",
            plan.layer.label(),
            plan.there.join(", ")
        ));
    }
    for (_, text) in &plan.said.notes {
        ui::note(text);
    }
    for (option, at) in &plan.said.options {
        ui::note(&format!(
            "{}: heimr has no setting for {option:?} and lists the entry without it",
            lines(at)
        ));
    }
    for left in &plan.left {
        ui::left_out_note(&format!(
            "line {} is left out: {}",
            left.line,
            shown_line(&left.text)
        ));
        ui::explain(Mark::Bullet, &left.why);
    }
    let foreign: Vec<&str> = plan.new_taps().map(|f| f.name.as_str()).collect();
    if !foreign.is_empty() {
        ui::warn(&format!(
            "Homebrew runs code from {} {} when it installs from there; heimr trusts no tap automatically, so check the contents first",
            if foreign.len() == 1 { "the tap" } else { "the taps" },
            foreign.join(", ")
        ));
    }
    if plan.starts.is_empty() || ctx.rank(&plan.layer).is_none() {
        return;
    }
    if let Some(off) = switched_off(ctx, AreaKind::Services) {
        ui::note(&off);
    }
}

pub fn import(ctx: &Ctx, state: &mut State, options: ImportOptions) -> Result<i32> {
    let layer = ctx.layer_from(options.to)?;
    if let Some(why) = secrets::trouble(ctx) {
        bail!("{why}; nothing was imported");
    }
    let source = source(ctx, options.file)?;
    let file = read(&source.text);
    let reading = ui::Spinner::start("reading what the repo and this Mac have");
    let plan = Plan::of(ctx, layer, &file);
    let seen = plan.as_ref().map(|p| look(ctx, p)).unwrap_or_default();
    reading.stop();
    let plan = plan?;
    if file.calls.is_empty() && file.left.is_empty() {
        ui::done(Mark::Skip, &format!("{} lists nothing.", source.shown));
        return Ok(0);
    }
    show(&plan, &seen);
    tell(ctx, &plan);
    let left = match plan.left.len() {
        0 => String::new(),
        count => format!("; {} left out", n(count, "line is", "lines are")),
    };
    if plan.count() == 0 {
        ui::done(
            Mark::Skip,
            &format!(
                "Nothing new for {} in {}{left}.",
                plan.layer.label(),
                source.shown
            ),
        );
        return Ok(0);
    }
    let entries = n(plan.count(), "entry", "entries");
    let to = plan.layer.label();
    if !options.yes {
        ui::blank();
        let command = format!("heimr import {} --to {}", source.typed, shell_quote(&to));
        if !agreed(ctx, &format!("Write {entries} to {to}?"), &command)? {
            return Ok(2);
        }
        ctx.refuse_if_edited()?;
    }
    let now = write(ctx, &plan)?;
    remember(&now, state, &plan, seen)?;
    after(&now, &plan);
    ui::done(
        Mark::Ok,
        &format!("Wrote {entries} to {to} in {CONFIG_FILE}{left}."),
    );
    Ok(0)
}

fn write<'a>(ctx: &Ctx<'a>, plan: &Plan) -> Result<Ctx<'a>> {
    let mut doc = ctx.load_doc()?;
    for found in &plan.fresh {
        packages::add_package(&mut doc, &plan.layer, found.kind, found.value.clone())?;
    }
    for (_, name) in &plan.starts {
        Place::of((ServiceKind::Brew, name)).add_line(&mut doc, &plan.layer, name)?;
    }
    if !plan.starts.is_empty() && service_commands::first_in_repo(ctx) {
        ui::note(&format!(
            "a heimr older than {SINCE} does not support [services] and applies nothing until it is updated"
        ));
    }
    ctx.save_doc(&doc)?;
    ctx.after_edit()
}

fn remember(ctx: &Ctx, state: &mut State, plan: &Plan, seen: Vec<Option<Val>>) -> Result<()> {
    if ctx.rank(&plan.layer).is_none() {
        return Ok(());
    }
    let seen = match seen.len() == plan.fresh.len() {
        true => seen,
        false => vec![None; plan.fresh.len()],
    };
    let mut wanted = Vec::new();
    for (found, seen) in plan.fresh.iter().zip(seen) {
        if !plan::gets(&ctx.desired, found) {
            continue;
        }
        if found.kind == PackageKind::Formula && seen == Some(Val::Present) {
            wanted.push(found.name.clone());
        }
        let id = EntryId::Package(found.kind, found.key_name());
        state.set(&id.key(), seen.unwrap_or(Val::Absent).canon());
    }
    if !plan.starts.is_empty() {
        let reader = Reader::new(ctx);
        for (_, name) in &plan.starts {
            let id = EntryId::Service(ServiceKind::Brew, name.clone());
            service_commands::first_state(state, &reader, &id);
        }
    }
    state.save(ctx.sys)?;
    packages::keep_formulae(ctx, &wanted);
    Ok(())
}

fn after(ctx: &Ctx, plan: &Plan) {
    let label = plan.layer.label();
    if ctx.rank(&plan.layer).is_none() {
        ui::note(&format!(
            "this Mac does not use {label}; the Macs that use it install what is new"
        ));
        saved(ctx, "sends it to the other Macs");
        return;
    }
    let out: Vec<&str> = plan
        .fresh
        .iter()
        .filter(|f| !plan::gets(&ctx.desired, f))
        .map(|f| f.name.as_str())
        .collect();
    if !out.is_empty() {
        ui::note(&format!(
            "a layer above {label} leaves out on this Mac: {}",
            out.join(", ")
        ));
    }
    let fresh: Vec<&Found> = plan.new_taps().collect();
    if !fresh.is_empty() && ctx.is_managed(AreaKind::Packages) {
        for (tap, steps) in taps::untrusted_taps(ctx) {
            if fresh.iter().any(|f| tap_key(&f.name) == tap) {
                ui::note(&trust_note(&tap, &steps));
            }
        }
    }
    match switched_off(ctx, AreaKind::Packages) {
        Some(off) => ui::note(&off),
        None => ui::hint("heimr plan", "shows what apply would install and start"),
    }
    saved(ctx, "sends it to the other Macs");
}
