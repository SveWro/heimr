use crate::ctx::{Ctx, CONFIG_FILE};
use crate::machines::held::refuse_while_held;
use crate::machines::removal::{self, tell_addresses};
use crate::machines::{agreed, files_of, listing, saved, sections, waiting_for};
use crate::names::{self, Group};
use crate::output::{named_command, quoted_names, shell_quote};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{Context, Result};
use serde::Serialize;
use toml_edit::{DocumentMut, Value};

pub use crate::machines::rename::profile as rename;

#[derive(Debug, Serialize)]
struct Listed {
    name: String,
    machines: Vec<String>,
    ssh: Option<String>,
    sets: Vec<String>,
    files: usize,
}

fn users(ctx: &Ctx, profile: &str) -> Vec<String> {
    let machines = ctx.config.root.machine.iter();
    machines
        .filter(|(_, raw)| raw.profiles.iter().any(|p| p == profile))
        .map(|(name, _)| name.clone())
        .collect()
}

fn listed(ctx: &Ctx) -> Result<Vec<Listed>> {
    let doc = ctx.load_doc()?;
    let mut out = Vec::new();
    for (name, raw) in &ctx.config.root.profile {
        let layer = Layer::Profile(name.clone());
        out.push(Listed {
            name: name.clone(),
            machines: users(ctx, name),
            ssh: raw.ssh.clone(),
            sets: sections(&doc, &layer),
            files: files_of(ctx, &layer)?,
        });
    }
    Ok(out)
}

pub fn list(ctx: &Ctx, json: bool) -> Result<i32> {
    let profiles = listed(ctx)?;
    if json {
        ui::json(&serde_json::to_string_pretty(&profiles)?);
        return Ok(0);
    }
    if profiles.is_empty() {
        ui::hint("heimr profile add <name>", "adds one");
        ui::done(Mark::Skip, &format!("{CONFIG_FILE} has no profiles."));
        return Ok(0);
    }
    let mut table = ui::Table::new(&["profile", "machines", "ssh", "sets", "files"]).fit(3);
    for p in &profiles {
        table.row(vec![
            p.name.clone(),
            listing(&p.machines),
            p.ssh.clone().unwrap_or_else(|| listing(&[])),
            listing(&p.sets),
            p.files.to_string(),
        ]);
    }
    ui::table(&table);
    Ok(0)
}

fn tell_waiting(name: &str, waiting: &[String]) {
    for place in waiting {
        ui::note(&format!(
            "{place}, and every Mac with the profile {name} receives them"
        ));
    }
}

pub fn add(ctx: &Ctx, name: &str) -> Result<i32> {
    names::refuse_unusable(&ctx.config, Group::Profile, name, None)?;
    let waiting = waiting_for(ctx, &Layer::Profile(name.to_string()))?;
    let mut doc = ctx.load_doc()?;
    let header = Group::Profile.header(name);
    tomlutil::layer_table_mut(&mut doc, &Layer::Profile(name.to_string()), true)
        .with_context(|| format!("in {CONFIG_FILE}, heimr cannot open the table {header}"))?;
    ctx.save_doc(&doc)?;
    tell_waiting(name, &waiting);
    let quoted = quoted_names(&[name]);
    ui::hint(
        &format!("heimr profile assign {quoted} <machine>"),
        "gives it to a Mac",
    );
    ui::hint(
        &format!(
            "heimr add ripgrep --to {}",
            shell_quote(&format!("profile:{name}"))
        ),
        "puts something into it",
    );
    ui::done(Mark::Ok, &format!("{header} is in {CONFIG_FILE} now."));
    Ok(0)
}

pub struct Remove<'a> {
    pub name: &'a str,
    pub unassign: bool,
    pub yes: bool,
}

fn take_from(doc: &mut DocumentMut, profile: &str, machine: &str) -> bool {
    let layer = Layer::Machine(machine.to_string());
    tomlutil::layer_table_mut(doc, &layer, false)
        .is_some_and(|table| tomlutil::remove_from_array(table, &[], "profiles", profile))
}

fn still_used(name: &str, users: &[String]) -> ui::Failure {
    let use_it = if users.len() == 1 { "uses" } else { "use" };
    ui::Failure {
        what: format!("The profile {name} is in use"),
        why: vec![
            format!("{} {use_it} it; nothing was changed", users.join(", ")),
            "--unassign takes it from them as well, and what it sets no longer applies there"
                .into(),
        ],
        commands: vec![named_command(
            "heimr profile remove",
            &[name],
            " --unassign",
        )],
    }
}

pub fn remove(ctx: &Ctx, remove: &Remove) -> Result<i32> {
    let name = remove.name;
    let users = users(ctx, name);
    let plan = removal::plan(ctx, Group::Profile, name, |doc| {
        for machine in &users {
            take_from(doc, name, machine);
        }
    })?;
    if !users.is_empty() && !remove.unassign {
        ui::failure(&still_used(name, &users));
        return Ok(1);
    }
    plan.show();
    if !users.is_empty() {
        let use_it = if users.len() == 1 { "uses" } else { "use" };
        ui::note(&format!("{} no longer {use_it} it", users.join(", ")));
    }
    plan.tell_addresses();
    let unassign = if remove.unassign { " --unassign" } else { "" };
    let command = named_command("heimr profile remove", &[name], unassign);
    let question = format!("Remove the profile {name}?");
    if !remove.yes && !agreed(ctx, &question, &command)? {
        return Ok(2);
    }
    let code = plan.carry().context("the removal stopped halfway")?;
    saved(ctx, "publishes the removal");
    let mark = if code == 0 { Mark::Ok } else { Mark::Warn };
    ui::done(
        mark,
        &format!("The profile {name} is no longer in {CONFIG_FILE}."),
    );
    Ok(code)
}

pub struct Assign<'a> {
    pub profile: &'a str,
    pub machines: &'a [String],
}

fn give_to(doc: &mut DocumentMut, profile: &str, machine: &str) -> Result<bool> {
    let header = Group::Machine.header(machine);
    let broken = || format!("in {CONFIG_FILE}, heimr cannot change the profiles of {header}");
    let layer = Layer::Machine(machine.to_string());
    let table = tomlutil::layer_table_mut(doc, &layer, false).with_context(broken)?;
    if tomlutil::array_has(table, &[], "profiles", profile) {
        return Ok(false);
    }
    if !table.contains_key("profiles") {
        tomlutil::put(table, "profiles", toml_edit::value(toml_edit::Array::new()));
    }
    let list = table
        .get_mut("profiles")
        .and_then(toml_edit::Item::as_array_mut)
        .with_context(broken)?;
    let end = list.len();
    tomlutil::insert_at(list, end, Value::from(profile));
    Ok(true)
}

fn change(
    ctx: &Ctx,
    assign: &Assign,
    edit: impl Fn(&mut DocumentMut, &str, &str) -> Result<bool>,
) -> Result<Option<Vec<String>>> {
    names::need(&ctx.config, Group::Profile, assign.profile)?;
    for machine in assign.machines {
        names::need(&ctx.config, Group::Machine, machine)?;
    }
    if refuse_while_held(ctx, assign.machines.iter().map(String::as_str))? {
        return Ok(None);
    }
    let mut doc = ctx.load_doc()?;
    let mut changed: Vec<String> = Vec::new();
    for machine in assign.machines {
        if edit(&mut doc, assign.profile, machine)? {
            changed.push(machine.clone());
        }
    }
    if changed.is_empty() {
        return Ok(Some(changed));
    }
    let after = ctx.config.beside(&doc.to_string())?;
    ctx.save_doc(&doc)?;
    tell_addresses(ctx, &after);
    if changed.contains(&ctx.machine) {
        ui::hint("heimr plan", "shows what changes on this Mac");
    }
    saved(ctx, "publishes it");
    Ok(Some(changed))
}

fn told(changed: &[String], done: &str, nothing: &str) -> i32 {
    match changed {
        [] => ui::done(Mark::Skip, nothing),
        names => ui::done(Mark::Ok, &format!("{} {done}.", names.join(", "))),
    }
    0
}

pub fn assign(ctx: &Ctx, assign: &Assign) -> Result<i32> {
    let profile = assign.profile;
    let layer = Layer::Profile(profile.to_string());
    let waiting = match users(ctx, profile).is_empty() {
        true => waiting_for(ctx, &layer).unwrap_or_default(),
        false => Vec::new(),
    };
    let Some(changed) = change(ctx, assign, give_to)? else {
        return Ok(1);
    };
    if !changed.is_empty() {
        tell_waiting(profile, &waiting);
    }
    let more = if changed.len() == 1 { "uses" } else { "use" };
    Ok(told(
        &changed,
        &format!("now {more} the profile {profile}"),
        &format!("{} had {profile} already.", assign.machines.join(", ")),
    ))
}

pub fn unassign(ctx: &Ctx, assign: &Assign) -> Result<i32> {
    let take =
        |doc: &mut DocumentMut, profile: &str, machine: &str| Ok(take_from(doc, profile, machine));
    let Some(changed) = change(ctx, assign, take)? else {
        return Ok(1);
    };
    let profile = assign.profile;
    let more = if changed.len() == 1 { "uses" } else { "use" };
    Ok(told(
        &changed,
        &format!("no longer {more} the profile {profile}"),
        &format!("{} did not use {profile}.", assign.machines.join(", ")),
    ))
}
