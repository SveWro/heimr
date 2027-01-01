use crate::areas::packages;
use crate::output::shell_quote;
use crate::remote::first_line;
use crate::setup;
use crate::system::System;
use crate::ui;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

const RECEIPT: &str = ".config/heimr/heimr-receipt.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    Homebrew,
    Cargo,
    Files(Vec<PathBuf>),
    Unknown(PathBuf),
}

fn in_a_cellar(path: &Path) -> bool {
    path.to_string_lossy().contains("/Cellar/heimr/")
}

pub fn installed(sys: &dyn System, exe: &Path) -> Program {
    let home = sys.home();
    let real = sys.resolve(exe);
    if in_a_cellar(&real) {
        return Program::Homebrew;
    }
    let copy = home.join(setup::COPIED);
    let marker = home.join(setup::MARKER);
    if real == sys.resolve(&copy) && sys.exists(&marker) {
        return Program::Files(vec![copy, marker]);
    }
    let cargo = sys.cargo_home().join("bin/heimr");
    if real != sys.resolve(&cargo) {
        return Program::Unknown(real);
    }
    if !packages::untracked_copy(sys, exe) {
        return Program::Cargo;
    }
    let receipt = home.join(RECEIPT);
    let receipt = Some(receipt).filter(|r| sys.exists(r));
    Program::Files(std::iter::once(cargo).chain(receipt).collect())
}

impl Program {
    pub fn command(&self, home: &Path) -> Option<String> {
        match self {
            Program::Homebrew => Some("brew uninstall heimr".into()),
            Program::Cargo => Some("cargo uninstall heimr".into()),
            Program::Files(files) => {
                let shown = files.iter().map(|f| match f.strip_prefix(home) {
                    Ok(rest) => format!("~/{}", shell_quote(&rest.to_string_lossy())),
                    Err(_) => shell_quote(&f.to_string_lossy()),
                });
                Some(format!("rm {}", shown.collect::<Vec<_>>().join(" ")))
            }
            Program::Unknown(_) => None,
        }
    }

    pub fn remove(&self, sys: &dyn System) -> Result<()> {
        let tool = |cmd: &str| {
            let spinner = ui::Spinner::start("Removing the program");
            let out = sys.run_env(
                cmd,
                &["uninstall", "heimr"],
                &[("HOMEBREW_NO_AUTOREMOVE", "1")],
            );
            spinner.stop();
            match out? {
                o if o.ok() => Ok(()),
                o => bail!("{cmd} uninstall heimr failed: {}", first_line(&o.stderr)),
            }
        };
        match self {
            Program::Homebrew => tool("brew"),
            Program::Cargo => tool("cargo"),
            Program::Files(files) => {
                for file in files.iter().rev() {
                    sys.remove(file)?;
                }
                Ok(())
            }
            Program::Unknown(path) => {
                bail!(
                    "heimr cannot determine how {} was installed",
                    path.display()
                )
            }
        }
    }
}
