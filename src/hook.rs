use crate::output::shell_quote;
use crate::repo;
use crate::system::System;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub const MARKER: &str = "HEIMR_HOOK=1";
pub const LINE: &str = "heimr check --staged";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookState {
    Missing,
    Ours,
    Foreign,
}

pub fn script(binary: &str, prefix: &str) -> String {
    let prefix = prefix.trim_matches('/');
    let repo = if prefix.is_empty() {
        "\"$root\"".to_string()
    } else {
        format!("\"$root\"/{}", shell_quote(prefix))
    };
    format!(
        r#"#!/bin/sh
{MARKER}
heimr=$(command -v heimr 2>/dev/null)
if [ -z "$heimr" ]; then
  heimr={fallback}
fi
if [ ! -x "$heimr" ]; then
  echo "heimr is not installed here; this commit is not checked" >&2
  exit 0
fi
root=$(git rev-parse --show-toplevel) || exit 0
repo={repo}
out=$("$heimr" --repo "$repo" check --staged 2>&1) || {{
  printf '%s\n' "$out" >&2
  echo "heimr check failed. Fix the problems above, or skip the check with git commit --no-verify." >&2
  exit 1
}}
"#,
        fallback = shell_quote(binary)
    )
}

fn git(sys: &dyn System, repo: &Path, args: &[&str]) -> Option<String> {
    let dir = repo.to_string_lossy().into_owned();
    let mut full = vec!["-C", dir.as_str()];
    full.extend(args);
    sys.run("git", &full)
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str().trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn own_line(prefix: &str) -> String {
    let sub = prefix.trim_end_matches('/');
    if sub.is_empty() {
        "heimr --repo \"$(git rev-parse --show-toplevel)\" check --staged".into()
    } else {
        format!("heimr --repo \"$(git rev-parse --show-toplevel)/{sub}\" check --staged")
    }
}

fn repo_prefix(sys: &dyn System, repo: &Path) -> String {
    git(sys, repo, &["rev-parse", "--show-prefix"]).unwrap_or_default()
}

pub fn path(sys: &dyn System, repo: &Path) -> Result<PathBuf> {
    if !repo::is_git(sys, repo) {
        bail!("{} is not a Git working copy", repo.display());
    }
    if let Some(shared) = git(sys, repo, &["config", "--get", "core.hooksPath"]) {
        bail!(
            "core.hooksPath is {shared}, a hooks folder other repositories may share; add `{}` to the pre-commit hook there, guarded so it only runs in this repository",
            own_line(&repo_prefix(sys, repo))
        );
    }
    let dir = git(sys, repo, &["rev-parse", "--git-path", "hooks"])
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".git/hooks"));
    let dir = if dir.is_absolute() {
        dir
    } else {
        repo.join(dir)
    };
    Ok(dir.join("pre-commit"))
}

pub fn calls_heimr(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        !l.starts_with('#') && l.contains("heimr") && l.contains("check --staged")
    })
}

pub fn state(sys: &dyn System, file: &Path) -> Result<HookState> {
    Ok(match sys.read(file)? {
        None => HookState::Missing,
        Some(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            if text.lines().any(|l| l.trim() == MARKER) {
                HookState::Ours
            } else {
                HookState::Foreign
            }
        }
    })
}

pub fn install(sys: &dyn System, repo: &Path, binary: &str) -> Result<PathBuf> {
    let file = path(sys, repo)?;
    match state(sys, &file)? {
        HookState::Foreign => {
            let text = sys
                .read(&file)?
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            if calls_heimr(&text) {
                return Ok(file);
            }
            bail!(
                "{} is a pre-commit hook of your own and stays untouched; add this line to it: {}",
                file.display(),
                own_line(&repo_prefix(sys, repo))
            )
        }
        HookState::Missing | HookState::Ours => {
            let text = script(binary, &repo_prefix(sys, repo));
            sys.write(&file, text.as_bytes(), Some(0o755))?;
            Ok(file)
        }
    }
}

pub fn install_command(sys: &dyn System, repo: &Path, binary: &str) -> Result<i32> {
    let file = install(sys, repo, binary)?;
    crate::ui::note("Git does not copy hooks into a clone; heimr init installs this one on a new Mac, and heimr hook install adds it to an existing clone");
    crate::ui::done(
        crate::ui::Mark::Ok,
        &format!(
            "{} now runs {LINE} before every commit in this clone, including commits made with a Git client.",
            file.display()
        ),
    );
    Ok(0)
}

pub fn uninstall(sys: &dyn System, repo: &Path) -> Result<i32> {
    let file = path(sys, repo)?;
    match state(sys, &file)? {
        HookState::Ours => {
            sys.remove(&file)?;
            crate::ui::done(
                crate::ui::Mark::Ok,
                &format!("Hook removed: {}.", file.display()),
            );
            Ok(0)
        }
        HookState::Foreign => {
            crate::ui::done(
                crate::ui::Mark::Warn,
                &format!(
                    "{} is not heimr's hook and stays untouched.",
                    file.display()
                ),
            );
            Ok(1)
        }
        HookState::Missing => {
            crate::ui::done(crate::ui::Mark::Skip, "No hook installed.");
            Ok(0)
        }
    }
}

pub fn describe(sys: &dyn System, repo: &Path) -> String {
    match path(sys, repo).and_then(|f| Ok((state(sys, &f)?, f))) {
        Ok((HookState::Ours, _)) => "installed, every commit in this clone is checked".into(),
        Ok((HookState::Missing, _)) => "not installed (`heimr hook install`)".into(),
        Ok((HookState::Foreign, f)) => {
            let calls = sys
                .read(&f)
                .ok()
                .flatten()
                .map(|b| calls_heimr(&String::from_utf8_lossy(&b)))
                .unwrap_or(false);
            if calls {
                "your own pre-commit hook, which calls heimr".into()
            } else {
                format!("your own pre-commit hook without `{LINE}`")
            }
        }
        Err(e) => match shared_hook_calls_heimr(sys, repo) {
            Some(dir) => {
                format!("the pre-commit hook in the shared hooks folder {dir} calls heimr")
            }
            None => format!("not available: {e}"),
        },
    }
}

fn shared_hook_calls_heimr(sys: &dyn System, repo: &Path) -> Option<String> {
    let shared = git(sys, repo, &["config", "--get", "core.hooksPath"])?;
    let home = sys.home();
    let dir = match shared.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if Path::new(&shared).is_absolute() => PathBuf::from(&shared),
        None => repo.join(&shared),
    };
    let text = sys.read(&dir.join("pre-commit")).ok()??;
    calls_heimr(&String::from_utf8_lossy(&text)).then_some(shared)
}

pub fn status(sys: &dyn System, repo: &Path) -> Result<i32> {
    crate::ui::done(
        crate::ui::Mark::Bullet,
        &format!("Hook: {}.", describe(sys, repo)),
    );
    Ok(0)
}
