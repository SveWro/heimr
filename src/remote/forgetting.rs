use super::*;
use crate::own_keys::{self, OwnKey, Purpose};

pub(super) struct Setup<'a, 'b> {
    ctx: &'a Ctx<'b>,
    keys: Vec<Key>,
    signers: Option<PathBuf>,
    lines: usize,
    own: Vec<OwnKey>,
    signing: Vec<OwnKey>,
    in_use: Option<OwnKey>,
}

const OLD_REPORT: &str =
    "the old report remains there until `heimr fleet remove` runs on the Mac that controls this one";
const OURS: &str = "heimr namespaces=\"git\" ";

pub(crate) fn granted_keys(ctx: &Ctx) -> Vec<Key> {
    let grant = load_grant(ctx).ok().flatten();
    let keys = grant.iter().flat_map(|g| &g.keys);
    keys.filter_map(|k| parse_key(k).ok()).collect()
}

pub(crate) fn allow_without(ctx: &Ctx, gone: &[String]) -> Option<String> {
    let grant = load_grant(ctx).ok().flatten()?;
    let mut keys = granted_keys(ctx);
    keys.retain(|key| !gone.contains(&key.blob));
    let keys = keys.iter().map(|key| {
        let line = format!("{} {} {}", key.kind, key.blob, key.comment);
        format!(" --key {}", crate::output::shell_quote(line.trim_end()))
    });
    let keys: String = keys.collect();
    let limits = AllowArgs {
        mode: grant.mode.clone(),
        keys: Vec::new(),
        areas: grant.areas,
        until: None,
        poll: Some(grant.poll).filter(|secs| *secs != DEFAULT_POLL),
    };
    let limits = limits.limits();
    (!keys.is_empty()).then(|| format!("heimr remote allow --mode {}{keys}{limits}", grant.mode))
}

fn signers_file(ctx: &Ctx) -> Option<PathBuf> {
    let path = ctx.expand_home(&agent::load_policy(ctx).ok()?.signers?);
    crate::setup::in_working_copy(ctx, &path)
        .is_none()
        .then(|| ctx.sys.resolve(&path))
}

fn holds_a_key(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    lines.any(|l| !l.is_empty() && !l.starts_with('#'))
}

pub(super) fn empty_signers(ctx: &Ctx) -> Option<PathBuf> {
    let path = ctx.expand_home(&agent::load_policy(ctx).ok()?.signers?);
    let text = ctx.sys.read(&path).ok()?.unwrap_or_default();
    (!holds_a_key(&String::from_utf8_lossy(&text))).then_some(path)
}

fn text_of(ctx: &Ctx, path: &Path) -> Option<String> {
    String::from_utf8(ctx.sys.read(path).ok().flatten()?).ok()
}

fn deletable(ctx: &Ctx) -> Vec<OwnKey> {
    let mut own = own_keys::beside_the_state(ctx);
    own.retain(|k| match k.purpose {
        Purpose::Report => true,
        Purpose::Agent => !agent::has_a_job_for(ctx),
        Purpose::Direct | Purpose::Fleet => false,
    });
    own
}

fn of_the_agent(ctx: &Ctx) -> Option<OwnKey> {
    let mut own = own_keys::beside_the_state(ctx).into_iter();
    own.find(|k| k.purpose == Purpose::Agent)
        .filter(|_| agent::has_a_job_for(ctx))
}

impl<'a, 'b> Setup<'a, 'b> {
    pub(super) fn of(ctx: &'a Ctx<'b>, keys: Vec<Key>) -> Setup<'a, 'b> {
        let signers = signers_file(ctx);
        let text = signers.as_deref().and_then(|p| text_of(ctx, p));
        let lines = text.map_or(0, |t| t.lines().filter(|l| l.starts_with(OURS)).count());
        let (signing, own) =
            own_keys::apart(ctx.sys, std::slice::from_ref(&ctx.repo), deletable(ctx));
        Setup {
            ctx,
            keys,
            signers,
            lines,
            own,
            signing,
            in_use: of_the_agent(ctx),
        }
    }

    fn rows(&self) -> Vec<(String, String)> {
        let ctx = self.ctx;
        let mut rows = Vec::new();
        if let (Some(path), true) = (&self.signers, self.lines > 0) {
            rows.push((
                "signers".to_string(),
                format!(
                    "{} heimr wrote to {} {}",
                    n(self.lines, "line", "lines"),
                    ui::tilde(&ctx.home, path),
                    if self.lines == 1 {
                        "is removed"
                    } else {
                        "are removed"
                    }
                ),
            ));
        }
        for key in &self.own {
            rows.push(("key".into(), key.shown(&ctx.home)));
        }
        rows
    }

    fn tell_what_stays(&self) {
        if let Some(key) = &self.in_use {
            ui::note(&format!(
                "{} remains, because the agent on this Mac uses it; for a new one, run `heimr agent uninstall` first and then the same command again",
                ui::tilde(&self.ctx.home, &key.path)
            ));
        }
        for key in &self.signing {
            ui::note(&format!(
                "{}; once user.signingkey names another key, the same command deletes this one",
                key.kept_for_signing(&self.ctx.home)
            ));
            if key.purpose == Purpose::Agent {
                own_keys::tell_deploy_key(self.ctx, key);
            }
        }
    }

    fn drop_lines(&self) -> Result<()> {
        let (Some(path), true) = (&self.signers, self.lines > 0) else {
            return Ok(());
        };
        let Some(text) = text_of(self.ctx, path) else {
            return Ok(());
        };
        let kept: String = text
            .split_inclusive('\n')
            .filter(|l| !l.starts_with(OURS))
            .collect();
        let mode = self.ctx.sys.mode_of(path);
        self.ctx.sys.write(path, kept.as_bytes(), mode)?;
        if !holds_a_key(&kept) && agent::signatures_required(self.ctx).unwrap_or(true) {
            ui::note(&format!(
                "{} holds no key any more, so the agent applies nothing until it does; heimr agent uninstall removes the agent",
                ui::tilde(&self.ctx.home, path)
            ));
        }
        Ok(())
    }

    fn goes_without_report(&self, asked: Forget) -> Result<bool> {
        let ctx = self.ctx;
        if load_memo(ctx).published.is_none() || asked.without_report {
            return Ok(true);
        }
        if !asked.yes && ctx.sys.person(ctx.interactive) {
            ui::note(&format!(
                "the last report of this Mac is not in the repository; {OLD_REPORT}"
            ));
            let answer = ctx
                .sys
                .ask("Delete the keys without that report? y yes, n no", "no")?;
            if answer.is_some_and(|a| ui::is_yes(&a)) {
                return Ok(true);
            }
        }
        ui::warn(&format!("the keys remain, because the last report of this Mac is not in the repository; the same command tries that again, and `{}` deletes the keys anyway; {OLD_REPORT}", all_the_same(ctx, asked)));
        Ok(false)
    }

    fn delete_keys(&self, asked: Forget) -> Result<bool> {
        if self.own.is_empty() {
            return Ok(true);
        }
        if !self.goes_without_report(asked)? {
            return Ok(false);
        }
        give_up_last_report(self.ctx)?;
        for key in &self.own {
            key.delete(self.ctx.sys)?;
            if key.purpose == Purpose::Agent {
                own_keys::no_longer_for_git(self.ctx, key)?;
                own_keys::tell_deploy_key(self.ctx, key);
            }
        }
        Ok(true)
    }

    fn carry(&self, asked: Forget) -> Result<bool> {
        self.drop_lines()?;
        let whole = self.delete_keys(asked)?;
        if let Some(note) = commits_note(self.ctx, self.keys.clone()) {
            ui::note(&note);
        }
        Ok(whole)
    }
}

pub(super) fn forget(ctx: &Ctx, setups: &[Setup], asked: Forget) -> Result<i32> {
    let rows: Vec<(String, String)> = setups.iter().flat_map(Setup::rows).collect();
    setups.iter().for_each(Setup::tell_what_stays);
    if rows.is_empty() {
        for note in setups
            .iter()
            .filter_map(|s| commits_note(s.ctx, s.keys.clone()))
        {
            ui::note(&note);
        }
        if setups
            .iter()
            .all(|s| s.signing.is_empty() && s.in_use.is_none())
        {
            ui::note("no key or line of heimr for remote control is left on this Mac");
        }
        return Ok(0);
    }
    ui::facts(&rows);
    ui::blank();
    if setups
        .iter()
        .any(|s| s.own.iter().any(|k| k.purpose == Purpose::Report))
    {
        ui::note(
            "with a new key for reports, the Mac that controls this one has to trust it again",
        );
    }
    if !asked.yes && !wanted(ctx, asked)? {
        return Ok(2);
    }
    let mut code = 0;
    for setup in setups {
        if !setup.carry(asked)? {
            code = 1;
        }
    }
    Ok(code)
}

fn command(ctx: &Ctx, asked: Forget) -> String {
    let mut words = vec!["heimr remote off --forget-keys"];
    if asked.without_report {
        words.push("--without-report");
    }
    if asked.yes || !ctx.sys.person(ctx.interactive) {
        words.push("--yes");
    }
    words.join(" ")
}

fn all_the_same(ctx: &Ctx, asked: Forget) -> String {
    let asked = Forget {
        without_report: true,
        ..asked
    };
    command(ctx, asked)
}

fn wanted(ctx: &Ctx, asked: Forget) -> Result<bool> {
    if !ctx.sys.person(ctx.interactive) {
        ui::failure(&ui::Failure {
            what: "The keys and lines remain".into(),
            why: vec![
                "heimr asks before it deletes them, and there is no terminal to ask in".into(),
            ],
            commands: vec![command(ctx, asked)],
        });
        return Ok(false);
    }
    let answer = ctx.sys.ask("Delete them? y yes, n no", "no")?;
    let yes = answer.is_some_and(|a| ui::is_yes(&a));
    if !yes {
        ui::note("the keys and lines remain");
    }
    Ok(yes)
}
