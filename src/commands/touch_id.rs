use super::{apply, switched_off, ApplyOptions};
use crate::areas::sudo::{self, Left, SUDO_LOCAL};
use crate::areas::AreaKind;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::EntryId;
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, Result};
use toml_edit::DocumentMut;

const KEY: &str = "touch_id";
const PAM_SUDO: &str = "/etc/pam.d/sudo";

struct Written {
    doc: DocumentMut,
    layer: Layer,
    set: bool,
}

impl Written {
    fn shown(&self, on: bool) -> String {
        let layer = self.layer.label();
        if self.set {
            format!("[sudo] {KEY} = {on} in {layer} of {CONFIG_FILE}")
        } else {
            format!("{KEY} is removed from [sudo] in {layer} of {CONFIG_FILE}")
        }
    }
}

fn own_layer(ctx: &Ctx) -> Layer {
    if ctx.config.root.machine.is_empty() {
        Layer::Shared
    } else {
        Layer::Machine(ctx.machine.clone())
    }
}

fn wanted(ctx: &Ctx, doc: &DocumentMut) -> Result<bool> {
    let config = ctx.config.beside(&doc.to_string())?;
    Ok(config.desired_for(&ctx.machine)?.sudo_touch_id)
}

fn edit(ctx: &Ctx, on: bool) -> Result<Option<Written>> {
    if ctx.desired.sudo_touch_id == on {
        return Ok(None);
    }
    let layer = own_layer(ctx);
    let mut doc = ctx.load_doc()?;
    let gone = tomlutil::layer_table_mut(&mut doc, &layer, false)
        .is_some_and(|t| tomlutil::remove_key(t, &["sudo"], KEY));
    if gone && wanted(ctx, &doc)? == on {
        let set = false;
        return Ok(Some(Written { doc, layer, set }));
    }
    let mut doc = ctx.load_doc()?;
    let table = tomlutil::layer_table_mut(&mut doc, &layer, true)
        .and_then(|t| tomlutil::nested_mut(t, &["sudo"], true))
        .ok_or_else(|| anyhow!("[sudo] in {} is not a table", layer.label()))?;
    tomlutil::put(table, KEY, toml_edit::value(on));
    let set = true;
    Ok(Some(Written { doc, layer, set }))
}

fn needs_terminal(command: &str) -> ui::Failure {
    ui::Failure {
        what: "Nothing changed".into(),
        why: vec![format!(
            "{SUDO_LOCAL} belongs to root, and heimr asks for administrator rights only in a terminal"
        )],
        commands: vec![command.into()],
    }
}

fn agreed(ctx: &Ctx, rows: &[(String, String)], yes: bool, command: &str) -> Result<bool> {
    ui::facts(rows);
    ui::blank();
    Ok(yes || crate::machines::agreed(ctx, "Do this?", command)?)
}

fn rows(written: Option<&Written>, on: bool, here: &str) -> Vec<(String, String)> {
    let mut rows = vec![("this Mac".to_string(), here.to_string())];
    rows.extend(written.map(|w| ("repository".to_string(), w.shown(on))));
    rows
}

pub fn sudo_on(ctx: &Ctx, state: &mut State, yes: bool) -> Result<i32> {
    const COMMAND: &str = "heimr sudo on";
    if let Some(off) = switched_off(ctx, AreaKind::Sudo) {
        ui::failure(&ui::Failure::from_message(&off));
        return Ok(1);
    }
    let written = edit(ctx, true)?;
    if sudo::now(ctx)?.is_some_and(|text| sudo::has_touch_id(&text)) {
        return already_on(ctx, state, written);
    }
    if !ctx.terminal {
        ui::failure(&needs_terminal(COMMAND));
        return Ok(2);
    }
    sudo::wanted_text(ctx)?;
    let here = format!("a line with pam_tid.so in {SUDO_LOCAL}");
    if !agreed(ctx, &rows(written.as_ref(), true, &here), yes, COMMAND)? {
        return Ok(2);
    }
    let options = ApplyOptions::default().all(true).yes(true);
    let area = Some(AreaKind::Sudo.name());
    let Some(written) = written else {
        return apply(&ctx.after_edit()?, state, area, None, options);
    };
    crate::edit::loads_for_every_mac(ctx, &ctx.load_doc()?, &written.doc)?;
    let wanted = ctx.config.beside(&written.doc.to_string())?;
    let done = apply(&ctx.with_config(wanted)?, state, area, None, options);
    if !matches!(done, Ok(0)) {
        ui::note(&why_not_stored(ctx, COMMAND));
        return done;
    }
    ctx.save_doc(&written.doc)?;
    commit_hint();
    done
}

fn why_not_stored(ctx: &Ctx, command: &str) -> String {
    let (why, then) = match has_line(ctx) {
        Some(true) => (
            format!(
                "the line for Touch ID is in {SUDO_LOCAL}, but heimr could not finish the file"
            ),
            format!("`{command}` stores the key once that is done"),
        ),
        Some(false) => (
            "Touch ID for sudo is not on".to_string(),
            format!("once nothing is in the way, `{command}` tries again"),
        ),
        None => (
            format!("heimr cannot read {SUDO_LOCAL}"),
            format!("once nothing is in the way, `{command}` tries again"),
        ),
    };
    format!("{CONFIG_FILE} remains unchanged, because {why}; {then}")
}

fn has_line(ctx: &Ctx) -> Option<bool> {
    let text = sudo::now(ctx).ok()?;
    Some(text.is_some_and(|text| sudo::has_touch_id(&text)))
}

fn half_off(ctx: &Ctx, why: &anyhow::Error, command: &str) -> bool {
    let why = format!("{why:#}");
    let mut commands = ui::backticked(&why);
    let there = has_line(ctx);
    let what = match there {
        Some(true) => "Touch ID for sudo remains on".to_string(),
        Some(false) => format!("Touch ID for sudo is off, but {SUDO_LOCAL} is not finished"),
        None => "heimr cannot determine whether Touch ID for sudo is still on".to_string(),
    };
    if there != Some(false) {
        commands.push(command.into());
    }
    ui::failure(&ui::Failure {
        what,
        why: vec![why],
        commands,
    });
    there == Some(false)
}

fn already_on(ctx: &Ctx, state: &mut State, written: Option<Written>) -> Result<i32> {
    let Some(written) = written else {
        ui::done(Mark::Ok, "Touch ID for sudo is already on.");
        return Ok(0);
    };
    ctx.save_doc(&written.doc)?;
    let id = EntryId::TouchId;
    super::settle_entry(&ctx.after_edit()?, state, &id)?;
    state.save(ctx.sys)?;
    commit_hint();
    ui::done(
        Mark::Ok,
        &format!("Touch ID for sudo was on already; {CONFIG_FILE} now records this."),
    );
    Ok(0)
}

fn commit_hint() {
    ui::hint("heimr commit --push", &format!("publishes {CONFIG_FILE}"));
}

pub fn sudo_off(ctx: &Ctx, state: &mut State, yes: bool) -> Result<i32> {
    const COMMAND: &str = "heimr sudo off";
    let written = edit(ctx, false)?;
    let left = sudo::without_heimr(ctx)?;
    if written.is_none() && left == Left::Nothing {
        return Ok(conclude_off(
            ctx,
            Mark::Skip,
            "Touch ID for sudo is not on.",
        ));
    }
    if left != Left::Nothing && !ctx.terminal {
        ui::failure(&needs_terminal(COMMAND));
        return Ok(2);
    }
    let here = match &left {
        Left::Nothing => format!("{SUDO_LOCAL} has no line with pam_tid.so"),
        Left::Text(_) => {
            format!(
                "the line with pam_tid.so is removed from {SUDO_LOCAL}, and the other lines remain"
            )
        }
        Left::NoFile => {
            format!("{SUDO_LOCAL} is deleted, since nothing but comments of Apple is left in it")
        }
    };
    if !agreed(ctx, &rows(written.as_ref(), false, &here), yes, COMMAND)? {
        return Ok(2);
    }
    let finished = match sudo::take_out(ctx, &left) {
        Ok(()) => true,
        Err(why) if half_off(ctx, &why, COMMAND) => false,
        Err(_) => return Ok(1),
    };
    if let Some(written) = &written {
        ctx.save_doc(&written.doc)?;
        commit_hint();
    }
    state.forget(&EntryId::TouchId.key());
    state.save(ctx.sys)?;
    if !finished {
        return Ok(1);
    }
    let off = "Touch ID for sudo is off on this Mac.";
    Ok(conclude_off(ctx, Mark::Ok, off))
}

fn conclude_off(ctx: &Ctx, mark: Mark, text: &str) -> i32 {
    if own_line_elsewhere(ctx) {
        ui::done(
            Mark::Warn,
            "heimr's part is out, but sudo still asks for Touch ID.",
        );
        return 1;
    }
    ui::done(mark, text);
    0
}

fn own_line_elsewhere(ctx: &Ctx) -> bool {
    let text = ctx.sys.read(std::path::Path::new(PAM_SUDO)).ok().flatten();
    let there = text.is_some_and(|b| sudo::has_touch_id(&String::from_utf8_lossy(&b)));
    if there {
        ui::note(&format!(
            "{PAM_SUDO} has a line with pam_tid.so of its own, which heimr never writes; as long as it is there, sudo asks for Touch ID"
        ));
    }
    there
}
