use crate::ctx::Ctx;
use crate::system::System;
use crate::ui;
use anyhow::Result;
use std::path::Path;

pub const SHELLS: &str = "/etc/shells";
pub const OTHER_SHELL: &str = "chsh -s /bin/zsh";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NewShell {
    #[default]
    Ask,
    Add,
    Leave,
}

pub enum Place {
    Listed,
    Homebrew,
    Refused(String),
}

fn listing(sys: &dyn System) -> Result<String> {
    let text = sys.read(Path::new(SHELLS))?.unwrap_or_default();
    Ok(String::from_utf8_lossy(&text).into_owned())
}

pub fn listed(sys: &dyn System, shell: &str) -> bool {
    listing(sys).is_ok_and(|text| text.lines().any(|l| l.trim() == shell))
}

pub fn starts(sys: &dyn System, shell: &str) -> bool {
    let at = Path::new(shell);
    sys.exists(at) && !sys.is_dir(at) && sys.mode_of(at).is_some_and(|m| m & 0o111 != 0)
}

fn from_homebrew(sys: &dyn System, shell: &str) -> bool {
    let prefix = Path::new(crate::bootstrap::brew_prefix(sys));
    let below = |path: &Path| path != prefix && path.starts_with(prefix);
    below(Path::new(shell)) && below(&sys.resolve(Path::new(shell)))
}

pub fn login_shell_from(sys: &dyn System, formulae: &[&str]) -> Option<(String, String)> {
    if formulae.is_empty() {
        return None;
    }
    let shell = super::login_shell(sys)?;
    let cellar = Path::new(crate::bootstrap::brew_prefix(sys)).join("Cellar");
    let real = sys.resolve(Path::new(&shell));
    let formula = real.strip_prefix(cellar).ok()?.components().next()?;
    let formula = formula.as_os_str().to_str()?;
    let named = |f: &&str| f.rsplit('/').next() == Some(formula);
    let formula = formulae.iter().copied().find(named)?.to_string();
    Some((formula, shell))
}

pub fn place(sys: &dyn System, shell: &str) -> Place {
    if !starts(sys, shell) {
        return Place::Refused(format!(
            "{shell} is not a program on this Mac, and with a login shell that does not start, no terminal could be opened; install it first"
        ));
    }
    if listed(sys, shell) {
        return Place::Listed;
    }
    if from_homebrew(sys, shell) {
        return Place::Homebrew;
    }
    Place::Refused(format!(
        "{shell} is not in {SHELLS}, and heimr adds only shells from Homebrew there"
    ))
}

pub fn may_add(ctx: &Ctx, shell: &str) -> Result<bool> {
    match ctx.new_shell {
        NewShell::Add => return Ok(true),
        NewShell::Leave => return Ok(false),
        NewShell::Ask if !ctx.sys.person(ctx.interactive) => return Ok(false),
        NewShell::Ask => {}
    }
    ui::note(&format!(
        "macOS accepts only the shells in {SHELLS} as a login shell, and {shell} is not there"
    ));
    let question = format!("Add {shell} to {SHELLS}? y yes, n no");
    let answer = ctx.sys.ask(&question, "no")?;
    Ok(answer.is_some_and(|a| ui::is_yes(&a)))
}

pub fn line_for(sys: &dyn System, shell: &str) -> Result<Vec<u8>> {
    let text = listing(sys)?;
    let gap = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Ok(format!("{gap}{shell}\n").into_bytes())
}
