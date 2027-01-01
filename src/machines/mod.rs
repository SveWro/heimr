use crate::config::Config;
use crate::copies::{self, Folder};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::names::{self, Group};
use crate::output::{n, named_command, quoted_names};
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{bail, Result};
use serde::Serialize;
use toml_edit::DocumentMut;

pub mod folders;
mod hardware;
pub mod held;
pub mod left;
pub mod local;
pub mod meanwhile;
mod open;
mod past;
pub mod removal;
pub mod rename;
pub mod renames;
mod settled;
pub mod who;

pub use hardware::{
    is_the_noted_mac, no_right_to_speak, note_this_mac, number_note, settle_this_mac, silent,
    stopped_here, unsettled,
};
pub use held::{
    agent_left_behind, belongs_to_another, called_anew, held, leftover_agent, new_name,
};
pub(crate) use past::section_went_on_as;
pub use removal::{remove, Remove};
pub use rename::{keep, machine as rename, Rename};
pub use settled::settle_the_name;
pub(crate) use settled::{settle, settle_the_name_unless_busy};

const ABOUT_ITSELF: [&str; 3] = ["profiles", "ssh", "control"];

pub(crate) fn count(files: usize) -> String {
    n(files, "file", "files")
}

pub(crate) fn needs_yes(command: &str) -> ui::Failure {
    ui::Failure {
        what: "Nothing changed".into(),
        why: vec![format!(
            "heimr asks before it does this and {}; --yes does what is shown above",
            ui::no_question()
        )],
        commands: vec![crate::output::with_yes(command)],
    }
}

pub(crate) fn agreed(ctx: &Ctx, question: &str, command: &str) -> Result<bool> {
    if !ctx.sys.person(ctx.interactive) {
        ui::failure(&needs_yes(command));
        return Ok(false);
    }
    let answer = ctx.sys.ask(&format!("{question} y yes, n no"), "no")?;
    let yes = answer.is_some_and(|a| ui::is_yes(&a));
    if !yes {
        ui::done(Mark::Skip, "Nothing changed.");
    }
    Ok(yes)
}

pub(crate) fn saved(ctx: &Ctx, why: &str) {
    if crate::repo::is_git(ctx.sys, &ctx.repo) {
        ui::hint("heimr commit --push", why);
    }
}

pub(crate) fn warned_about_address(config: &Config, name: &str, before: Option<&str>) -> bool {
    let works = |address: &str| crate::fleet::check_target(address).is_ok();
    let Some(bad) = config.ssh_from_profiles(name) else {
        return false;
    };
    if works(&bad) || config.ssh_for(name).as_deref() != Some(&bad) {
        return false;
    }
    let better = before.filter(|b| works(b)).unwrap_or("user@host");
    ui::warn(&format!(
        "{bad:?}, which a profile makes from the name, does not work as an SSH address; ssh = {better:?} under {} gives {name} one that does",
        Group::Machine.header(name)
    ));
    true
}

fn called_now(ctx: &Ctx, name: &str) -> Vec<String> {
    let there = |now: &String| Group::Machine.has(&ctx.config, now);
    if let Some(mut ends) = renames::ends_of(ctx, name) {
        ends.retain(there);
        return ends;
    }
    let noted = crate::remote::noted_rename(ctx, name);
    if noted.as_ref().is_some_and(there) {
        return noted.into_iter().collect();
    }
    let since = noted.and_then(|noted| past::went_on_as(ctx, Group::Machine, &noted));
    since
        .filter(there)
        .or_else(|| past::went_on_as(ctx, Group::Machine, name).filter(there))
        .into_iter()
        .collect()
}

pub(crate) fn warn_about_earlier(ctx: &Ctx, name: &str, except: Option<&str>) {
    let since = crate::projects::SINCE;
    let until_then = match renames::ends_of(ctx, name) {
        Some(_) => format!("heimr on that Mac changes nothing until then, but one that is older than {since} takes the new section of {name} for its own and has to be updated first"),
        None => format!("without a note of that rename in the repository, heimr on that Mac takes the new section of {name} for its own until then"),
    };
    for now in called_now(ctx, name) {
        if Some(now.as_str()) == except || local::follows_already(ctx, &now) {
            continue;
        }
        ui::warn(&format!(
            "the Mac that is {now} now was called {name} before; unless that is done, run `heimr sync` and `{}` there; {until_then}",
            rename::follow_command(name, &now)
        ));
    }
}

fn warn_about_the_one_before(ctx: &Ctx, name: &str) {
    let renamed = renames::ends_of(ctx, name).is_some() || !called_now(ctx, name).is_empty();
    if !renamed && past::had_section(ctx, name) {
        ui::warn(&format!(
            "an earlier commit had {} too; if another Mac still uses that name, it takes the new section for its own, so run `heimr uninstall` there first or give the new one another name",
            Group::Machine.header(name)
        ));
    }
}

pub(crate) fn sections(doc: &DocumentMut, layer: &Layer) -> Vec<String> {
    let table = tomlutil::layer_table_ref(doc, layer);
    let keys = table.into_iter().flat_map(|t| t.iter());
    keys.map(|(key, _)| key.to_string())
        .filter(|key| !ABOUT_ITSELF.contains(&key.as_str()))
        .collect()
}

pub(crate) fn files_of(ctx: &Ctx, layer: &Layer) -> Result<usize> {
    let mut found = 0;
    for folder in copies::layer_folders(ctx)? {
        if let (true, Folder::Files(files)) = (folder.layer == *layer, &folder.folder) {
            found += files.len();
        }
    }
    Ok(found)
}

pub(crate) fn listing(names: &[String]) -> String {
    match names {
        [] => ui::out().placeholder().to_string(),
        names => names.join(", "),
    }
}

#[derive(Debug, Serialize)]
struct Listed {
    name: String,
    this_mac: bool,
    control: bool,
    profiles: Vec<String>,
    ssh: Option<String>,
    sets: Vec<String>,
    files: usize,
}

fn listed(ctx: &Ctx) -> Result<Vec<Listed>> {
    let doc = ctx.load_doc()?;
    let mut out = Vec::new();
    for (name, raw) in &ctx.config.root.machine {
        let layer = Layer::Machine(name.clone());
        out.push(Listed {
            name: name.clone(),
            this_mac: *name == ctx.machine,
            control: raw.control,
            profiles: raw.profiles.clone(),
            ssh: ctx.config.ssh_for(name),
            sets: sections(&doc, &layer),
            files: files_of(ctx, &layer)?,
        });
    }
    Ok(out)
}

pub fn list(ctx: &Ctx, json: bool) -> Result<i32> {
    let machines = listed(ctx)?;
    if json {
        ui::json(&serde_json::to_string_pretty(&machines)?);
        return Ok(0);
    }
    if machines.is_empty() {
        ui::hint(
            &format!("heimr machine add {}", quoted_names(&[&ctx.machine])),
            "gives this Mac a section",
        );
        ui::done(
            Mark::Skip,
            &format!(
                "{CONFIG_FILE} has no [machine] sections, so every Mac receives the shared part."
            ),
        );
        return Ok(0);
    }
    let mut table = ui::Table::new(&["machine", "profiles", "ssh", "sets", "files"]).fit(3);
    for m in &machines {
        let mut sets = m.sets.clone();
        if m.control {
            sets.insert(0, "only controls".into());
        }
        table.row(vec![
            if m.this_mac {
                format!("{} (here)", m.name)
            } else {
                m.name.clone()
            },
            listing(&m.profiles),
            m.ssh.clone().unwrap_or_else(|| listing(&[])),
            listing(&sets),
            m.files.to_string(),
        ]);
    }
    ui::table(&table);
    if !machines.iter().any(|m| m.this_mac) {
        ui::blank();
        ui::note(&format!("{} has no section here", ctx.machine));
    }
    Ok(0)
}

pub struct Add<'a> {
    pub name: &'a str,
    pub profiles: &'a [String],
    pub ssh: Option<&'a str>,
}

pub(crate) fn waiting_for(ctx: &Ctx, layer: &Layer) -> Result<Vec<String>> {
    let mut waiting = Vec::new();
    for place in folders::places(ctx, layer) {
        let files = folders::contents(ctx, &place)?;
        if !files.is_empty() {
            waiting.push(format!("{place} already holds {}", count(files.len())));
        }
    }
    Ok(waiting)
}

fn refuse_first(ctx: &Ctx, name: &str) -> Result<()> {
    if !ctx.config.root.machine.is_empty() || name == ctx.machine {
        return Ok(());
    }
    bail!(
        "{CONFIG_FILE} has no [machine] sections yet, so it applies to every Mac, and with a first one for {name} this Mac would lose it\n`heimr machine add {}` gives this Mac its section first",
        quoted_names(&[&ctx.machine])
    );
}

pub fn add(ctx: &Ctx, add: &Add) -> Result<i32> {
    let name = add.name;
    names::refuse_unusable(&ctx.config, Group::Machine, name, None)?;
    let mut profiles: Vec<String> = Vec::new();
    for profile in add.profiles {
        names::need(&ctx.config, Group::Profile, profile)?;
        if !profiles.contains(profile) {
            profiles.push(profile.clone());
        }
    }
    if let Some(ssh) = add.ssh {
        crate::fleet::check_target(ssh).map_err(ui::wrong_use)?;
    }
    refuse_first(ctx, name)?;
    let first = ctx.config.root.machine.is_empty();
    let layer = Layer::Machine(name.to_string());
    let waiting = waiting_for(ctx, &layer)?;
    crate::setup::new_section(ctx, name, (&profiles, add.ssh))?;
    let after = ctx.config.beside(&ctx.load_doc()?.to_string())?;
    warned_about_address(&after, name, None);
    warn_about_earlier(ctx, name, None);
    warn_about_the_one_before(ctx, name);
    if first {
        ui::note("this is the first section; from now on heimr changes only Macs that have one, so add the others too");
    }
    let whose = renames::lost_way_to(ctx, name).map(|old| {
        let (header, now) = (Group::Machine.header(&old), Group::Machine.header(name));
        let back = folders::places_in(&ctx.config, &Layer::Machine(old.clone()));
        format!(": {header} was renamed to {now}, and {CONFIG_FILE} does not have that rename any more, so move them back to {} if they are still for {old}", back.join(" or "))
    });
    let whose = whose.unwrap_or_else(|| format!(", and {name} receives them"));
    for place in waiting {
        ui::note(&format!("{place}{whose}"));
    }
    if crate::remote::trusts(ctx, name).unwrap_or(false) {
        ui::note(&format!(
            "this Mac trusts the report key of a Mac called {name}; if {name} is another one now, `{}` ends that",
            named_command("heimr fleet remove", &[name], " --keep-section")
        ));
    }
    if name == ctx.machine {
        ui::hint("heimr plan", "shows what this Mac would receive");
    } else {
        saved(
            ctx,
            &format!("publishes it, so that {name} finds its section"),
        );
    }
    ui::done(
        Mark::Ok,
        &format!("{} is in {CONFIG_FILE} now.", Group::Machine.header(name)),
    );
    Ok(0)
}
