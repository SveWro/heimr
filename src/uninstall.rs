use crate::ctx::Ctx;
use crate::output::{n, quoted_names, shell_quote};
use crate::own_keys::{self, OwnKey, Purpose};
use crate::system::{Lock, System};
use crate::ui::{self, Mark};
use crate::{agent, projects, remote, setup, state, trash};
use anyhow::{bail, Result};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub mod program;
mod traces;

pub use traces::files_beside;

use program::Program;
use traces::{Files, Known, Setup};

const LOCK_TRIES: usize = 50;

#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub repo: Option<PathBuf>,
    pub machine: Option<String>,
    pub state: Option<PathBuf>,
    pub state_by_the_shell: bool,
    pub all: bool,
    pub interactive: bool,
    pub terminal: bool,
}

impl Wanted {
    fn named(&self) -> bool {
        self.repo.is_some() || self.state.is_some()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Steps {
    pub dry_run: bool,
    pub yes: bool,
    pub keys: bool,
    pub program: bool,
}

#[derive(Default)]
struct Once(RefCell<BTreeSet<String>>);

impl Once {
    fn first(&self, text: &str) -> bool {
        self.0.borrow_mut().insert(text.to_string())
    }

    fn note(&self, text: &str) {
        if self.first(text) {
            ui::note(text);
        }
    }

    fn warn(&self, text: &str) {
        if self.first(text) {
            ui::warn(text);
        }
    }
}

struct Plan<'a> {
    sys: &'a dyn System,
    known: Known<'a>,
    keys: Vec<OwnKey>,
    signing: Vec<OwnKey>,
    files: Files,
    state_folders: Vec<PathBuf>,
    program: Program,
}

impl<'a> Plan<'a> {
    fn of(sys: &'a dyn System, known: Known<'a>, exe: &Path) -> Plan<'a> {
        let keys = traces::keys(sys, &known);
        let files = traces::files(sys, &known, &keys);
        let repos: Vec<PathBuf> = known.setups.iter().map(|s| s.ctx.repo.clone()).collect();
        let (signing, keys) = own_keys::apart(sys, &repos, keys);
        Plan {
            sys,
            keys,
            signing,
            files,
            state_folders: traces::state_folders(sys),
            program: program::installed(sys, exe),
            known,
        }
    }

    fn home(&self) -> PathBuf {
        self.sys.home()
    }

    fn shown(&self, path: &Path) -> String {
        ui::tilde(&self.home(), path)
    }

    fn hook_to_drop(&self, ctx: &Ctx) -> Option<PathBuf> {
        let hook = traces::hook_of(ctx)?;
        let shared = traces::worktree_with_the_hook(&self.known, ctx).is_some();
        (!shared).then_some(hook)
    }

    fn tell_shared_hook(&self, ctx: &Ctx, told: &Once) {
        let Some(hook) = traces::hook_of(ctx) else {
            return;
        };
        if let Some(repo) = traces::worktree_with_the_hook(&self.known, ctx) {
            told.note(&format!(
                "{} remains, because the worktree in {} uses it too",
                self.shown(&hook),
                self.shown(&repo)
            ));
        }
    }

    fn setup_rows(&self, setup: &Setup) -> Vec<(String, String)> {
        let ctx = &setup.ctx;
        let mut rows: Vec<(String, String)> = Vec::new();
        for job in traces::jobs(setup, self.known.whole) {
            let text = format!("{}, {}", job.what, self.shown(&job.path));
            rows.push(("launchd".into(), text));
        }
        let granted = traces::has_a_grant(ctx).then(|| remote::load_grant(ctx));
        match granted.unwrap_or(Ok(None)) {
            Ok(Some(grant)) => rows.push((
                "remote".into(),
                format!("the permission for other Macs, mode {}", grant.mode),
            )),
            Ok(None) => {}
            Err(_) => rows.push(("remote".into(), "the permission for other Macs".into())),
        }
        if remote::report_left(ctx).is_some() {
            let text = "the last report in the repository shows that remote control is off";
            rows.push(("report".into(), text.into()));
        }
        let lines = traces::direct_lines(ctx);
        if lines > 0 {
            let text = format!(
                "{} for direct requests in ~/.ssh/authorized_keys",
                n(lines, "line", "lines")
            );
            rows.push(("ssh".into(), text));
        }
        if let Some(hook) = self.hook_to_drop(ctx) {
            let mut text = self.shown(&hook);
            let trees = traces::worktrees_without_the_hook(&self.known, ctx);
            let trees: Vec<String> = trees.iter().map(|tree| self.shown(tree)).collect();
            match trees.as_slice() {
                [] => {}
                [one] => text.push_str(&format!(", which the worktree in {one} uses too")),
                more => text.push_str(&format!(
                    ", which the worktrees in {} use too",
                    more.join(" and ")
                )),
            }
            rows.push(("git hook".into(), text));
        }
        if let Some(name) = &setup.project {
            rows.push(("project".into(), format!("{name} leaves the list")));
        }
        rows
    }

    fn placed(&self, paths: &[PathBuf]) -> Vec<String> {
        let mut folders: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for path in paths {
            let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
            folders
                .entry(folder)
                .or_default()
                .push(traces::file_name(path));
        }
        let home = self.home();
        let own = [traces::folder(&home), traces::logs(&home)];
        let shown = |(folder, names): (PathBuf, Vec<String>)| {
            let place = self.shown(&folder);
            if own.contains(&folder) {
                return format!("{} in {place}", n(names.len(), "item", "items"));
            }
            format!("{} in {place}", names.join(", "))
        };
        folders.into_iter().map(shown).collect()
    }

    fn unknown(&self, path: &Path) -> bool {
        let mut setups = self.known.setups.iter();
        !setups.any(|s| traces::own_files(&s.ctx).iter().any(|p| p == path))
            && traces::is_unknown(self.sys, path)
    }

    fn file_rows(&self) -> Vec<(String, String)> {
        let files = &self.files;
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |what: &str, paths: &[PathBuf], text: &str| {
            let known = paths.iter().filter(|p| !self.unknown(p)).cloned();
            for place in self.placed(&known.collect::<Vec<_>>()) {
                rows.push((what.into(), format!("{place}, {text}")));
            }
        };
        row(
            "notes",
            &files.trash,
            "with the last-synced values, the journal for heimr undo, the agent's policy and the trust in other Macs and keys, to the Trash",
        );
        row(
            "secrets",
            &files.secrets,
            "what heimr noted about secrets in dotfiles, deleted",
        );
        row("logs", &files.logs, "to the Trash");
        for path in files.trash.iter().chain(&files.logs) {
            if self.unknown(path) {
                let place = self.shown(path.parent().unwrap_or(path));
                let name = traces::file_name(path);
                let text = format!("{name} in {place}, not from heimr, to the Trash too");
                rows.push(("other".into(), text));
            }
        }
        if let Some(hosts) = &files.hosts {
            let text = format!("{}, for heimr fleet unlock, deleted", self.shown(hosts));
            rows.push(("host keys".into(), text));
        }
        rows
    }

    fn nothing_but_the_program(&self) -> bool {
        let files = &self.files;
        let setups = &self.known.setups;
        let empty = files.trash.is_empty()
            && files.secrets.is_empty()
            && files.logs.is_empty()
            && files.hosts.is_none()
            && self.keys.is_empty();
        empty && setups.iter().all(|s| self.setup_rows(s).is_empty())
    }

    fn left(&self) -> Vec<String> {
        let mut left: Vec<String> = Vec::new();
        if self.keys.iter().any(|key| self.sys.exists(&key.path)) {
            left.push("its keys".into());
        }
        let mut setups = self.known.setups.iter();
        if setups.any(|s| traces::hook_of(&s.ctx).is_some()) {
            left.push("the Git hook".into());
        }
        let odd = self.files.odd_folders.iter();
        let noted = odd.filter(|folder| traces::holds_a_state(self.sys, folder));
        left.extend(noted.map(|folder| format!("its notes in {}", self.shown(folder))));
        left
    }

    fn tell_nothing_left(&self) {
        if !self.left().is_empty() {
            return;
        }
        ui::note(match self.known.whole {
            true => "nothing of heimr is left on this Mac besides the program",
            false => "nothing of heimr is left on this Mac for this repository",
        });
    }

    fn show(&self) {
        let several = self.known.setups.len() > 1;
        let mut shown: BTreeSet<(String, String)> = BTreeSet::new();
        for setup in &self.known.setups {
            let mut rows = self.setup_rows(setup);
            rows.retain(|row| shown.insert(row.clone()));
            if rows.is_empty() {
                continue;
            }
            if several {
                ui::line(&setup.shown());
                ui::facts_under(&rows);
            } else {
                ui::facts(&rows);
            }
        }
        ui::facts(&self.file_rows());
        ui::blank();
    }

    fn show_keys(&self, fate: &str) {
        if self.keys.is_empty() {
            return;
        }
        let rows: Vec<(String, String)> = self
            .keys
            .iter()
            .map(|k| ("key".into(), k.described(&self.home())))
            .collect();
        ui::facts(&rows);
        ui::note(fate);
        ui::blank();
    }

    fn warn_of_strangers(&self) {
        let others = n(self.known.strangers.len(), "repository", "repositories");
        match (self.known.strangers.is_empty(), self.known.whole) {
            (true, _) => {}
            (false, true) => ui::warn(&format!(
                "the notes include those of {others} whose folder heimr does not know; if one of them is still used with --repo, take out only the others, each with `heimr --repo <folder> uninstall`"
            )),
            (false, false) => ui::note(&format!(
                "the notes of {others} whose folder heimr does not know remain; `heimr uninstall --all-projects` takes everything"
            )),
        }
    }

    fn warn_first(&self) {
        self.warn_of_strangers();
        if let Some(state) = &self.known.doubtful {
            ui::warn(&format!(
                "heimr cannot determine which repository {} belongs to; if it is another one, leave out --state and HEIMR_STATE, and heimr takes the notes it keeps for {} itself",
                self.shown(state),
                self.known.setups[0].shown()
            ));
        }
        let told = Once::default();
        for setup in &self.known.setups {
            let ctx = &setup.ctx;
            let others = traces::controlled(ctx);
            if !others.is_empty() {
                told.note(&format!(
                    "this Mac controls {}, and they continue taking requests signed with its key; `heimr fleet remove {}` first ends that properly",
                    others.join(", "),
                    quoted_names(&others)
                ));
            }
            let open = remote::leaving::with_open_keys(ctx);
            if !open.is_empty() {
                told.note(&remote::leaving::open_keys_words(&open));
            }
            let foreign = traces::not_written_by_heimr(ctx);
            if !foreign.is_empty() {
                told.note(&format!(
                    "{} in {} {}",
                    foreign.join(", "),
                    self.shown(ctx.state_path.parent().unwrap_or(&ctx.state_path)),
                    if foreign.len() == 1 {
                        "remains, because heimr cannot confirm that it wrote it"
                    } else {
                        "remain, because heimr cannot confirm that it wrote them"
                    }
                ));
            }
            if ctx.sys.exists(&crate::commands::before_path(ctx)) {
                told.note("the values from before `heimr headless on` are removed too; to restore them, run `heimr headless off` first");
            }
            if let Some(hook) = traces::hook_that_calls(ctx) {
                told.warn(&format!(
                    "{} is a pre-commit hook heimr did not install that calls heimr, and it remains; commits fail there without the program until that line has been removed",
                    self.shown(&hook)
                ));
            }
            self.tell_shared_hook(ctx, &told);
            if traces::has_a_journal(ctx) {
                told.note("afterwards heimr undo has nothing left to revert");
            }
        }
        for key in &self.signing {
            ui::note(&key.kept_for_signing(&self.home()));
        }
        for path in &self.files.odd_keys {
            ui::note(&format!(
                "{} remains, because heimr cannot confirm that it made this key",
                self.shown(path)
            ));
        }
    }

    fn tell_odd_folders(&self) {
        for path in &self.files.odd_folders {
            let held = match traces::holds_a_state(self.sys, path) {
                true => " with the notes of heimr in it",
                false => "",
            };
            ui::note(&format!(
                "the folder {} remains{held}, because heimr cannot confirm that it made it",
                self.shown(path)
            ));
        }
    }

    fn warn_open_keys(&self) {
        let agents = self.keys.iter().filter(|k| k.purpose == Purpose::Agent);
        for key in agents {
            let Some(setup) = self.agent_of(key) else {
                continue;
            };
            if !self.sys.exists(&setup.ctx.config_path()) {
                continue;
            }
            let spinner = ui::Spinner::start("Trying whether the agent's key opens the repository");
            let access = setup::access(&setup.ctx, &key.path);
            spinner.stop();
            if access.reaches {
                ui::warn(&format!(
                    "{} still {} the repository, also for anyone with a copy of it, until its deploy key has been removed from the Git host",
                    self.shown(&key.path),
                    if access.pushes { "reads and writes" } else { "reads" }
                ));
            }
        }
    }

    fn lock(&self) -> Result<Vec<Lock>> {
        let mut locks = Vec::new();
        for setup in &self.known.setups {
            let ctx = &setup.ctx;
            let lock = state::lock_path(&ctx.state_path);
            if self.sys.exists(&ctx.state_path) || traces::locks(ctx).contains(&lock) {
                locks.push(self.hold(&lock)?);
            }
        }
        let strangers = self.known.strangers.iter();
        for lock in strangers.filter(|_| self.known.whole) {
            locks.push(self.hold(lock)?);
        }
        Ok(locks)
    }

    fn hold(&self, path: &Path) -> Result<Lock> {
        for _ in 0..LOCK_TRIES {
            if let Some(lock) = self.sys.try_lock(path)? {
                return Ok(lock);
            }
            self.sys.pause(100);
        }
        bail!("another heimr is at work on this Mac, so nothing was removed; try again when it is done")
    }

    fn stop_running(&self) -> Result<Option<String>> {
        let going: Vec<&Ctx> = self.known.setups.iter().map(|s| &s.ctx).collect();
        for ctx in &going {
            if traces::has_a_grant(ctx) {
                remote::end_grant(ctx)?;
            }
        }
        for setup in &self.known.setups {
            let ctx = &setup.ctx;
            if traces::jobs(setup, self.known.whole).is_empty() {
                remote::leave(ctx, &going);
            } else if let Some(why) = agent::take_down(ctx, &going)? {
                return Ok(Some(why));
            }
            if traces::still_open(ctx) {
                return Ok(Some("~/.ssh/authorized_keys still lets another Mac send direct requests; delete the line by hand".into()));
            }
            if let Some(name) = remote::report_left(ctx) {
                ui::note(&format!(
                    "the last report of {name} remains in the repository; heimr fleet remove {} on the Mac that controls this one removes it",
                    quoted_names(&[&name])
                ));
            }
        }
        Ok(None)
    }

    fn drop_hooks(&self) -> Result<()> {
        for setup in &self.known.setups {
            if let Some(hook) = self.hook_to_drop(&setup.ctx) {
                self.sys.remove(&hook)?;
            }
        }
        Ok(())
    }

    fn agent_of(&self, key: &OwnKey) -> Option<&Setup<'a>> {
        let beside = |s: &&Setup| agent::git_key_path(&s.ctx) == key.path;
        self.known.setups.iter().find(beside)
    }

    fn keep_keys(&self, for_the_keys: &str) {
        ui::note(&format!("the keys remain; `{for_the_keys}` deletes them"));
        for key in &self.keys {
            if let Some(setup) = self.agent_of(key) {
                own_keys::tell_kept_deploy_key(&setup.ctx, key);
            }
        }
    }

    fn delete_keys(&self) -> Result<()> {
        for key in &self.keys {
            key.delete(self.sys)?;
            match self.agent_of(key) {
                Some(setup) => own_keys::tell_deploy_key(&setup.ctx, key),
                None if key.purpose == Purpose::Agent => own_keys::tell_stray_deploy_key(key),
                None => {}
            }
        }
        Ok(())
    }

    fn drop_files(&self) -> Result<()> {
        let now = traces::files(self.sys, &self.known, &self.keys);
        let locks = self.locks();
        let ctx = &self.known.setups[0].ctx;
        for path in now.secrets.iter().chain(&now.hosts) {
            self.sys.remove(path)?;
        }
        let list = projects::list_path(&self.home());
        let mut notes = now.trash;
        notes.retain(|p| *p != list);
        trash::put(ctx, &notes)?;
        trash::put(ctx, &now.logs)?;
        if self.known.whole {
            let list = Some(list).filter(|p| self.sys.exists(p));
            trash::put(ctx, list.as_slice())?;
        } else {
            let names = self.known.setups.iter().filter_map(|s| s.project.as_ref());
            for name in names {
                projects::take_off(self.sys, name)?;
            }
        }
        self.drop_locks(&locks);
        Ok(())
    }

    fn own_folders(&self) -> [PathBuf; 2] {
        let home = self.home();
        [traces::folder(&home), traces::logs(&home)]
    }

    fn locks(&self) -> Vec<PathBuf> {
        let mut locks: Vec<PathBuf> = Vec::new();
        for setup in &self.known.setups {
            locks.extend(traces::locks(&setup.ctx));
        }
        if self.known.whole {
            let folders = self.own_folders();
            let noted = |f: &PathBuf| traces::noted_in(self.sys, &self.known, f);
            let all = folders.iter().flat_map(noted);
            locks.extend(all.filter(|p| p.extension().is_some_and(|e| e == "lock")));
        }
        locks
    }

    fn drop_locks(&self, locks: &[PathBuf]) {
        for lock in locks {
            let _ = self.sys.remove(lock);
        }
        let own = self.own_folders();
        let folders = self.state_folders.iter().chain(&own);
        for folder in folders.filter(|f| self.sys.is_dir(f)) {
            let _ = self.sys.run("/bin/rmdir", &[&folder.to_string_lossy()]);
        }
    }

    fn tell_what_stays(&self) {
        ui::note("settings, packages, dotfiles, login items and Touch ID for sudo remain unchanged; services heimr started continue running and start again at the next login");
        let mut folders: BTreeSet<PathBuf> = BTreeSet::new();
        for setup in &self.known.setups {
            let ctx = &setup.ctx;
            if !self.sys.exists(&ctx.repo) || !folders.insert(self.sys.resolve(&ctx.repo)) {
                continue;
            }
            match traces::open_work(ctx) {
                Some(work) => ui::warn(&format!(
                    "the repository remains in {}: {work}",
                    setup.shown()
                )),
                None => ui::note(&format!("the repository remains in {}", setup.shown())),
            }
        }
    }

    fn tell_program(&self) {
        match (self.program.command(&self.home()), &self.program) {
            (Some(command), _) => ui::note(&format!("`{command}` removes the program itself")),
            (None, Program::Unknown(path)) => ui::note(&format!(
                "the program itself is {}, and heimr cannot determine how it was installed",
                self.shown(path)
            )),
            _ => {}
        }
    }
}

fn refused(what: &str, why: &str, command: &str) -> i32 {
    ui::failure(&ui::Failure {
        what: what.into(),
        why: vec![why.into(), "nothing was changed".into()],
        commands: vec![command.into()],
    });
    2
}

fn wanted_keys(plan: &Plan, steps: Steps) -> Result<bool> {
    if plan.keys.is_empty() || steps.keys || steps.yes {
        return Ok(steps.keys);
    }
    let question = "Delete the keys too? They cannot be restored. y yes, n no";
    let answer = plan.sys.ask(question, "no")?;
    Ok(answer.is_some_and(|a| ui::is_yes(&a)))
}

fn command(wanted: &Wanted, steps: Steps) -> String {
    let mut line = "heimr uninstall".to_string();
    for (set, flag) in [
        (wanted.all, " --all-projects"),
        (steps.keys, " --keys"),
        (steps.program, " --program"),
    ] {
        if set {
            line.push_str(flag);
        }
    }
    line
}

fn fate_of_the_keys(steps: Steps) -> &'static str {
    match (steps.keys, steps.yes) {
        (true, _) => "these keys are deleted and cannot be restored",
        (false, true) => "these keys remain; --keys deletes them",
        (false, false) => "heimr asks about these keys on their own; --keys deletes them",
    }
}

fn for_the_keys(plan: &Plan, wanted: &Wanted) -> String {
    let keys = Steps {
        keys: true,
        ..Steps::default()
    };
    let line = command(wanted, keys);
    if wanted.all || wanted.repo.is_none() {
        return line;
    }
    let path = |p: &Path| shell_quote(&agent::absolute(p).to_string_lossy());
    let mut start = format!("heimr --repo {}", path(&plan.known.setups[0].ctx.repo));
    if let Some(state) = wanted.state.as_ref().filter(|_| !wanted.state_by_the_shell) {
        start.push_str(&format!(" --state {}", path(state)));
    }
    line.replacen("heimr", &start, 1)
}

fn carry(plan: &Plan, steps: Steps, keys: bool, for_the_keys: &str) -> Result<i32> {
    let locks = plan.lock()?;
    if let Some(why) = plan.stop_running()? {
        ui::warn(&why);
        ui::done(
            Mark::Fail,
            "heimr is only partly removed from this Mac; the same command continues once that is out of the way.",
        );
        return Ok(1);
    }
    plan.drop_hooks()?;
    if keys {
        plan.delete_keys()?;
    } else if !plan.keys.is_empty() {
        plan.keep_keys(for_the_keys);
    }
    plan.drop_files()?;
    drop(locks);
    finish(plan, steps)
}

fn finish(plan: &Plan, steps: Steps) -> Result<i32> {
    plan.tell_what_stays();
    let mut left = plan.left();
    let listed = |left: &[String]| match left.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => left.concat(),
    };
    let text = if steps.program {
        plan.program.remove(plan.sys)?;
        match left.is_empty() {
            true => "heimr and its program are off this Mac.".to_string(),
            false => format!(
                "heimr and its program are off this Mac, except for {}.",
                listed(&left)
            ),
        }
    } else {
        plan.tell_program();
        match (plan.known.whole, left.is_empty()) {
            (true, _) => {
                left.insert(0, "the program".into());
                format!("heimr is off this Mac, except for {}.", listed(&left))
            }
            (false, true) => "heimr no longer manages this repository here.".to_string(),
            (false, false) => format!(
                "heimr no longer manages this repository here; still there: {}.",
                listed(&left)
            ),
        }
    };
    ui::done(Mark::Ok, &text);
    Ok(0)
}

fn program_refusal(plan: &Plan, wanted: &Wanted, steps: Steps) -> Option<i32> {
    if !plan.known.whole {
        return Some(refused(
            "The program remains",
            "heimr still manages another repository on this Mac, so --program works only together with --all-projects",
            "heimr uninstall --all-projects --program",
        ));
    }
    let Program::Unknown(path) = &plan.program else {
        return None;
    };
    Some(refused(
        "heimr cannot remove its program",
        &format!(
            "it runs from {}, which neither Homebrew, Cargo, the installer nor heimr fleet put there",
            plan.shown(path)
        ),
        &command(
            wanted,
            Steps {
                program: false,
                ..steps
            },
        ),
    ))
}

pub fn run(sys: &dyn System, wanted: &Wanted, steps: Steps) -> Result<i32> {
    let exe = std::env::current_exe()?;
    let mut wanted = wanted.clone();
    wanted.repo = wanted.repo.or_else(crate::ctx::repo_from_the_shell);
    if wanted.state.is_none() {
        wanted.state = crate::ctx::state_from_the_shell();
        wanted.state_by_the_shell = wanted.state.is_some();
    }
    run_as(sys, &wanted, steps, &exe)
}

pub fn run_as(sys: &dyn System, wanted: &Wanted, steps: Steps, exe: &Path) -> Result<i32> {
    let plan = Plan::of(sys, traces::known(sys, wanted)?, exe);
    if let Some(code) = steps
        .program
        .then(|| program_refusal(&plan, wanted, steps))
        .flatten()
    {
        return Ok(code);
    }
    let empty = plan.nothing_but_the_program();
    if empty {
        plan.tell_nothing_left();
    } else {
        plan.show();
        plan.show_keys(fate_of_the_keys(steps));
    }
    plan.warn_first();
    plan.tell_odd_folders();
    plan.warn_open_keys();
    if steps.dry_run {
        plan.tell_what_stays();
        plan.tell_program();
        ui::done(Mark::Skip, "Nothing was changed; this was only a preview.");
        return Ok(0);
    }
    if empty && !steps.program {
        plan.drop_locks(&plan.locks());
        return finish(&plan, steps);
    }
    let again = command(wanted, steps);
    let ctx = &plan.known.setups[0].ctx;
    let question = match plan.known.whole {
        true => "Remove heimr from this Mac?",
        false => "Remove this repository from heimr on this Mac?",
    };
    if !steps.yes && !crate::machines::agreed(ctx, question, &again)? {
        return Ok(2);
    }
    let keys = wanted_keys(&plan, steps)?;
    carry(&plan, steps, keys, &for_the_keys(&plan, wanted))
}
