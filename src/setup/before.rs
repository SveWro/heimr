use super::drive::signed_by;
use super::{describe_line, print_of};
use crate::agent;
use crate::ctx::Ctx;
use crate::remote::{self, Fleet, Mode, Pushed, Signer};
use crate::ui::{self, Mark};
use anyhow::{bail, Result};

const FORMAT: &str = "gpg.format";
const KEY: &str = "user.signingkey";
const SIGN: &str = "commit.gpgsign";

pub(super) fn signing(signer: &Signer) -> [(&'static str, String); 3] {
    let key = match &signer.file {
        Some(file) => file.clone(),
        None => format!("key::{}", signer.line),
    };
    [(FORMAT, "ssh".into()), (KEY, key), (SIGN, "true".into())]
}

type Tips = (Option<String>, Option<String>);

pub(super) struct Before {
    fleet: Fleet,
    git: Option<Git>,
}

struct Git {
    settings: Vec<(&'static str, Option<String>)>,
    tips: Tips,
}

fn setting(ctx: &Ctx, name: &str) -> Option<String> {
    remote::git_text(ctx, &["config", "--local", "--get", name])
}

fn tips(ctx: &Ctx) -> Tips {
    let commit = |at: &str| remote::git_text(ctx, &["rev-parse", at]);
    let pushed = match remote::pushed_branch(ctx) {
        Pushed::At(there) => commit(&there),
        _ => None,
    };
    (commit("HEAD"), pushed)
}

impl Git {
    fn take(ctx: &Ctx) -> Git {
        let settings = [FORMAT, KEY, SIGN].map(|name| (name, setting(ctx, name)));
        Git {
            settings: settings.to_vec(),
            tips: tips(ctx),
        }
    }

    fn chosen_since(&self, ctx: &Ctx, signer: &Signer) -> Vec<String> {
        let wrote = signing(signer);
        let settings = self.settings.iter().zip(wrote);
        let chosen = settings.filter(|((name, held), (_, wrote))| {
            let now = setting(ctx, name);
            now != *held && now.as_ref() != Some(wrote)
        });
        chosen.map(|((name, _), _)| name.to_string()).collect()
    }

    fn put_back(&self, ctx: &Ctx, signer: &Signer) -> Result<bool> {
        let mut changed = false;
        let chosen = self.chosen_since(ctx, signer);
        let has = |name: &str| chosen.iter().any(|c| c == name);
        for (name, held) in &self.settings {
            let stays = has(name) || (*name == FORMAT && has(KEY));
            if stays || setting(ctx, name) == *held {
                continue;
            }
            let back = match held {
                Some(value) => remote::git(ctx, &["config", "--local", name, value])?,
                None => remote::git(ctx, &["config", "--local", "--unset", name])?,
            };
            if !back.ok() {
                bail!(
                    "git config {name} failed: {}",
                    remote::first_line(&back.stderr)
                );
            }
            changed = true;
        }
        if !chosen.is_empty() {
            ui::note(&format!(
                "{} changed in the settings of this repository while heimr was running, so heimr leaves that unchanged",
                agent::listing(&chosen)
            ));
        }
        Ok(changed)
    }

    fn commits_since(&self, ctx: &Ctx, signer: &Signer) -> Vec<String> {
        let now = tips(ctx);
        if now == self.tips {
            return Vec::new();
        }
        let range = self.tips.0.as_ref().map(|head| format!("{head}..HEAD"));
        let made = range.and_then(|range| remote::git_text(ctx, &["rev-list", &range]));
        let mut commits: Vec<String> = made.unwrap_or_default().lines().map(short).collect();
        if commits.is_empty() {
            commits.extend(now.0.as_deref().map(short));
        }
        commits.retain(|commit| signed_by(ctx, signer, commit).unwrap_or(false));
        commits
    }
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

impl Before {
    pub(super) fn take(ctx: &Ctx, mode: Mode) -> Before {
        Before {
            fleet: remote::load_fleet(ctx),
            git: (mode == Mode::Manage).then(|| Git::take(ctx)),
        }
    }

    pub(super) fn put_back(&self, ctx: &Ctx, signer: &Signer) -> bool {
        if let Err(e) = self.settings_back(ctx, signer) {
            ui::warn(&format!(
                "the earlier key could not be restored: {e:#}; `heimr fleet key` chooses the key for requests"
            ));
            return false;
        }
        let git = self.git.as_ref();
        let commits = git.map_or(Vec::new(), |git| git.commits_since(ctx, signer));
        let before = self.fleet.signer.as_ref().map(|s| print_of(&s.line));
        if !commits.is_empty() && before != Some(print_of(&signer.line)) {
            tell_commits(ctx, &commits, signer);
        }
        commits.is_empty()
    }

    fn settings_back(&self, ctx: &Ctx, signer: &Signer) -> Result<()> {
        let held = self.fleet.signer.as_ref();
        let now = remote::load_fleet(ctx).signer;
        if held != Some(signer) && now.as_ref() == Some(signer) {
            remote::restore_signers(ctx, &self.fleet)?;
            match held {
                Some(old) => ui::mark(
                    Mark::Ok,
                    &format!(
                        "No Mac took the new key, so requests from this Mac are signed with {} again; --key offers the new one on the next run",
                        describe_line(&old.line)
                    ),
                ),
                None => ui::note("no Mac took the key, so heimr does not keep it for requests"),
            }
        }
        if let Some(git) = &self.git {
            if git.put_back(ctx, signer)? {
                ui::mark(
                    Mark::Ok,
                    "Git has its earlier settings for signing commits in this repository again",
                );
            }
        }
        Ok(())
    }
}

fn tell_commits(ctx: &Ctx, commits: &[String], signer: &Signer) {
    let one = commits.len() == 1;
    let (head, pushed) = tips(ctx);
    let name = remote::remote_name(ctx);
    let place = if head == pushed {
        format!("on {name}")
    } else {
        format!("here and not on {name} yet")
    };
    ui::warn(&format!(
        "{} {} {} signed with {} and {} {place}; a Mac in mode manage takes nothing from there on until it allows that key, and `heimr fleet add <machine> --mode manage --key <key>` offers it",
        if one { "commit" } else { "commits" },
        agent::listing(commits),
        if one { "is" } else { "are" },
        describe_line(&signer.line),
        if one { "remains" } else { "remain" },
    ));
}
