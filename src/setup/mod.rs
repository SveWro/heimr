use crate::ctx::Ctx;
use crate::remote::{self, Mode};
use crate::ui::{self, PickItem};
use anyhow::{bail, Context, Result};

mod copy;
mod drive;
mod forge;
mod here;
mod keys;
mod offer;

pub use copy::{
    copied_from, copy_command, framed, own_arch, own_binary, own_version, parse_probe, probe,
    Probe, COPIED,
};
pub use drive::{add, host_name, there, trust, AddArgs, NAME_PROBE, TOOLS_PROBE};
pub use forge::{parse_remote, Access, Forge, ForgeKind};
pub use here::{access, agreement, borrowed_key, prepare, setup, Prepared, SetupArgs, HELD_BACK};
pub use keys::{key, key_choices, signer_from, KeyChoice};
pub use offer::{read_offer, Offer};

fn person_here(ctx: &Ctx) -> bool {
    ctx.sys.person(ctx.interactive)
}

fn yes(ctx: &Ctx, question: &str, default_yes: bool) -> Result<bool> {
    let default = if default_yes { "yes" } else { "no" };
    let answer = ctx
        .sys
        .ask(&format!("{question} y yes, n no"), default)?
        .unwrap_or_default();
    Ok(ui::is_yes(&answer))
}

fn row(label: impl Into<String>, detail: impl Into<String>) -> PickItem {
    PickItem {
        label: label.into(),
        detail: detail.into(),
    }
}

fn print_of(line: &str) -> String {
    remote::parse_key(line)
        .map(|k| remote::fingerprint(&k))
        .unwrap_or_default()
}

fn describe_line(line: &str) -> String {
    remote::parse_key(line)
        .map(|k| remote::describe(&k))
        .unwrap_or_else(|_| line.to_string())
}

fn checked_mode(text: &str) -> Result<Mode> {
    let mode = Mode::parse(text)
        .with_context(|| format!("mode {text:?} is not read, settings or manage"))?;
    if mode == Mode::Off {
        bail!("heimr remote off switches remote control off");
    }
    Ok(mode)
}

fn mode_row(mode: Mode) -> &'static str {
    match mode {
        Mode::Read => "plan and doctor",
        Mode::Manage => {
            "also packages, files, Terminal and upgrade, but only when the commit is signed"
        }
        _ => "also apply settings, apps, Dock and wallpaper",
    }
}

fn mode_for(ctx: &Ctx, given: Option<&str>, default: Mode) -> Result<Option<Mode>> {
    if let Some(text) = given {
        return checked_mode(text).map(Some);
    }
    let mut order = vec![default];
    order.extend(
        [Mode::Settings, Mode::Read, Mode::Manage]
            .into_iter()
            .filter(|m| *m != default),
    );
    let rows: Vec<PickItem> = order.iter().map(|m| row(m.name(), mode_row(*m))).collect();
    let picked = ctx
        .sys
        .pick_one("How far may requests from this key go?", &rows)?;
    Ok(picked.map(|at| order[at]))
}

fn command_line(text: &str) -> String {
    format!("    {}", ui::sanitize(text))
}
