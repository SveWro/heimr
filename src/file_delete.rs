use crate::areas::files;
use crate::copies::{self, Copy};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::output::{n, shell_quote};
use crate::secrets;
use crate::tomlutil::Layer;
use crate::trash;
use crate::ui;
use anyhow::{bail, Result};

#[derive(Clone, Copy, Debug, Default)]
pub struct Delete {
    pub force: bool,
}

pub enum Deleted {
    Gone,
    WasMissing,
    Refused(ui::Failure),
}

fn holds(ctx: &Ctx, layer: &Layer, rel: &str) -> bool {
    let path = copies::copy_in(ctx, layer, rel).path;
    ctx.sys.exists(&path) && !ctx.sys.is_dir(&path)
}

fn refused(what: String, why: &str, commands: Vec<String>) -> Result<Option<ui::Failure>> {
    Ok(Some(ui::Failure {
        what,
        why: vec![why.to_string()],
        commands,
    }))
}

fn still_provided(ctx: &Ctx, copy: &Copy, rel: &str) -> Option<Layer> {
    let mut chain = ctx.own_chain();
    chain.retain(|l| *l != copy.layer);
    crate::layers::deciding(&chain, &|l| holds(ctx, l, rel))
}

fn not_the_copy(rel: &str, unread: bool) -> Result<Option<ui::Failure>> {
    let what = if unread {
        format!("heimr could not compare ~/{rel} with the stored copy")
    } else {
        format!("~/{rel} on this Mac is not the stored copy")
    };
    let why = "it may hold something the repository does not have, so nothing was changed; --force moves it to the Trash all the same";
    refused(
        what,
        why,
        vec![
            format!("heimr diff files {}", shell_quote(rel)),
            format!(
                "heimr files remove {} --delete --force",
                files::quoted_home(&format!("~/{rel}"))
            ),
        ],
    )
}

pub fn refusal(ctx: &Ctx, rel: &str, copy: &Copy, wish: Delete) -> Result<Option<ui::Failure>> {
    let label = copy.layer.label();
    let plain = format!(
        "heimr files remove {} --to {}",
        files::quoted_home(&format!("~/{rel}")),
        shell_quote(&label)
    );
    if ctx.only_controls() || ctx.rank(&copy.layer).is_none() {
        return refused(
            format!("This Mac does not use {label}"),
            "--delete is about the file on this Mac, and that one does not come from there",
            vec![plain],
        );
    }
    if let Some(other) = still_provided(ctx, copy, rel) {
        return refused(
            format!("{} provides ~/{rel} as well", other.label()),
            "heimr apply would write the file here again; take it out there first, or leave --delete out",
            vec![plain],
        );
    }
    if let Some(link) = copies::mac_link(ctx, rel) {
        bail!(
            "{} is a symbolic link, and heimr deletes nothing through it; leave --delete out",
            link.display()
        );
    }
    if ctx.sys.is_dir(&ctx.home.join(rel)) {
        return refused(
            format!("~/{rel} on this Mac is a folder"),
            "the repository has a file of that name, and heimr deletes no folder in its place; leave --delete out",
            vec![plain],
        );
    }
    if wish.force || !ctx.sys.exists(&ctx.home.join(rel)) {
        return Ok(None);
    }
    match files::equals_copy(ctx, rel, &copy.layer)? {
        Some(true) => Ok(None),
        same => not_the_copy(rel, same.is_none()),
    }
}

pub fn delete(ctx: &Ctx, rel: &str, copy: &Copy, wish: Delete) -> Result<Deleted> {
    if let Some(why) = refusal(ctx, rel, copy, wish)? {
        return Ok(Deleted::Refused(why));
    }
    let at = ctx.home.join(rel);
    if !ctx.sys.exists(&at) {
        return Ok(Deleted::WasMissing);
    }
    if secrets::holds(ctx, rel) {
        ui::note(secrets::IN_THE_TRASH);
    }
    trash::put(ctx, &[at])?;
    secrets::forget(ctx, rel);
    Ok(Deleted::Gone)
}

fn named(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn keeps(count: usize) -> &'static str {
    if count == 1 {
        "keeps"
    } else {
        "keep"
    }
}

pub fn left_unmanaged(ctx: &Ctx, rel: &str, layer: &Layer) -> Vec<String> {
    let mut unmanaged = Vec::new();
    for machine in ctx.other_machines() {
        let mut chain = crate::layers::chain(&ctx.config.profiles_for(&machine), &machine);
        let used = chain.contains(layer);
        chain.retain(|l| l != layer);
        if used && !chain.iter().any(|l| holds(ctx, l, rel)) {
            unmanaged.push(machine);
        }
    }
    unmanaged
}

pub fn tell_elsewhere(macs: &[String], what: &str) {
    if macs.is_empty() {
        return;
    }
    let is = if what == "files" { "they are" } else { "it is" };
    ui::note(&format!(
        "{} {} the {what}; {is} no longer managed there once the new {CONFIG_FILE} arrives, and heimr deletes nothing on another Mac",
        named(macs),
        keeps(macs.len())
    ));
}

pub fn tell_some_elsewhere(macs: &[String], count: usize) {
    let (are, they) = match count {
        1 => ("is", "it stays"),
        _ => ("are", "they stay"),
    };
    ui::note(&format!(
        "{} {are} no longer managed on {} once the new {CONFIG_FILE} arrives; {they} there, and heimr deletes nothing on another Mac",
        n(count, "file", "files"),
        named(macs)
    ));
}
