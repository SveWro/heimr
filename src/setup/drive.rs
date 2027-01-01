use super::before::{signing, Before};
use super::copy::{self, own_arch, parse_probe, Probe};
use super::forge::{
    confirm_web, copy, get_access, parse_remote, portable_url, remote_url, resolved_url,
    web_for_command, web_for_offer, Access, Need, Step,
};
use super::here::{agreement, Prepared};
use super::keys::{say_new_signer, signer_for};
use super::offer::{code_of, publish_offer, CODE_LENGTH};
use super::same::{
    address_there, elsewhere, move_command, origin_probe, other_repository, push_command_here,
    pushes_here, pushes_there, server_probe, Address,
};
use super::{command_line, mode_for, person_here, print_of, row, skips, yes};
use crate::agent;
use crate::areas::packages;
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::docs;
use crate::fleet;
use crate::merge::Prefer;
use crate::names::{self, Group};
use crate::output::{n, named_command, quoted_names, shell_quote};
use crate::remote::{self, Mode, Pushed, Seen, SignedReport, Signer};
use crate::repo;
use crate::select;
use crate::system::Output;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark, PickItem};
use anyhow::{bail, Context, Result};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

const SIGNED_COMMIT: &str = "Sign commits from here on";
const REPORT_TRIES: usize = 12;
const REPORT_PAUSE_MS: u64 = 5000;
const RENEWED_TRIES: usize = 4;
const SSH_FAILED: i32 = 255;
const ONE_ADDRESS: &str = "--ssh is the address of one Mac, so name exactly one machine with it";
const SOCKET_ROOM: usize = 80;
const CONTROL_SUFFIX: &str = "/heimr-ssh-0123456789abcdef/s";
const TAILSCALE_APP: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

#[derive(Debug, Clone, Default)]
pub struct AddArgs {
    pub machines: Vec<String>,
    pub except: Option<String>,
    pub profiles: Vec<String>,
    pub background: bool,
    pub ssh: Option<String>,
    pub key: Option<String>,
    pub mode: Option<String>,
    pub web: Option<String>,
    pub direct: bool,
}

fn ready_to_sign(ctx: &Ctx) -> Result<()> {
    let name = remote::remote_name(ctx);
    remote::pushed_head(ctx, &name).context(
        "mode manage needs a signed commit at the top of the repository, and it cannot be pushed right now; nothing has changed yet",
    )?;
    refuse_staged(ctx, ". Nothing has changed yet")
}

fn refuse_staged(ctx: &Ctx, end: &str) -> Result<()> {
    let staged = remote::git(ctx, &["diff", "--cached", "--name-only"])?;
    let files = remote::trimmed(&staged);
    if staged.ok() && !files.is_empty() {
        bail!(
            "files are staged in this repository ({}), and the signed commit for mode manage would take them along; commit or unstage them, then run `heimr fleet add` again{end}",
            agent::listing(&files.lines().map(String::from).collect::<Vec<_>>())
        );
    }
    Ok(())
}

fn head_here(ctx: &Ctx) -> Option<String> {
    remote::git_text(ctx, &["rev-parse", "HEAD"])
}

fn refuse_other_head(ctx: &Ctx, before: Option<&str>) -> Result<()> {
    if head_here(ctx).as_deref() != before {
        bail!("the commit at the top of this repository changed while heimr was asking, and the push would take it along; run `heimr fleet add` again");
    }
    Ok(())
}

fn sign_commits_here(ctx: &Ctx, signer: &Signer) -> Result<()> {
    let signed = signed_by(ctx, signer, "HEAD")?;
    if !signed {
        ready_to_sign(ctx)?;
    }
    let before = remote::load_fleet(ctx).signer;
    remote::remember_signer(ctx, signer)?;
    for (name, value) in signing(signer) {
        let set = remote::git(ctx, &["config", "--local", name, &value])?;
        if !set.ok() {
            bail!(
                "git config {name} failed: {}",
                remote::first_line(&set.stderr)
            );
        }
    }
    ui::mark(
        Mark::Ok,
        "Git signs the commits in this repository with that key from now on",
    );
    ui::note("the other Macs then take only commits signed by this key, so a commit from a Mac with another key waits until that key is allowed too");
    say_new_signer(ctx, before.as_ref(), signer);
    if signed {
        return push_signed(ctx);
    }
    let question =
        "Mode manage needs a signed commit at the top of the repository. Make one and push it now?";
    let head = head_here(ctx);
    if yes(ctx, question, true)? {
        refuse_staged(ctx, "")?;
        refuse_other_head(ctx, head.as_deref())?;
        signed_commit(ctx, signer)
    } else {
        ui::note("the other Macs apply nothing until a signed commit reaches them; `heimr commit --push` signs the next one");
        Ok(())
    }
}

fn unpushed(ctx: &Ctx) -> Result<usize> {
    let mut ahead = remote::git(ctx, &["rev-list", "--count", "@{u}..HEAD"])?;
    if !ahead.ok() {
        let there = match remote::pushed_branch(ctx) {
            Pushed::At(there) => there,
            Pushed::Nowhere(_) => format!("--remotes={}", remote::remote_name(ctx)),
            Pushed::Unknown => return Ok(0),
        };
        ahead = remote::git(ctx, &["rev-list", "--count", "HEAD", "--not", &there])?;
    }
    Ok(ahead.stdout_str().trim().parse().unwrap_or(0))
}

fn push_here(ctx: &Ctx) -> Result<()> {
    let (name, spec) = match remote::upstream_source(ctx) {
        Some(followed) => (followed.remote.clone(), followed.push_spec()),
        None => (remote::remote_name(ctx), "HEAD".to_string()),
    };
    let pushed = remote::git_net(ctx, &["push", "--quiet", &name, &spec])?;
    if !pushed.ok() {
        bail!(
            "git push to {name} failed: {}",
            remote::first_line(&pushed.stderr)
        );
    }
    Ok(())
}

fn push_signed(ctx: &Ctx) -> Result<()> {
    let head = head_here(ctx);
    let count = unpushed(ctx)?;
    if count == 0 {
        return Ok(());
    }
    let name = remote::remote_name(ctx);
    if count > 1 {
        let question = format!(
            "{count} commits of this Mac are not on {name} yet, the signed one at the top among them. Push them all now?"
        );
        if !yes(ctx, &question, false)? {
            ui::note("the other Macs apply nothing until the signed commit reaches them; git push sends it together with the commits below it");
            return Ok(());
        }
        refuse_other_head(ctx, head.as_deref())?;
    }
    push_here(ctx)?;
    ui::mark(
        Mark::Ok,
        "The signed commit at the top of the repository is pushed",
    );
    Ok(())
}

pub(super) fn signed_by(ctx: &Ctx, signer: &Signer, commit: &str) -> Result<bool> {
    let key = remote::parse_key(&signer.line)?;
    let file = ctx.sys.temp_file(
        "allowed-signers",
        format!("heimr namespaces=\"git\" {} {}\n", key.kind, key.blob).as_bytes(),
        0o600,
    )?;
    let setting = format!("gpg.ssh.allowedSignersFile={}", file.display());
    let checked = remote::git(
        ctx,
        &[
            "-c",
            &setting,
            "-c",
            "gpg.ssh.program=/usr/bin/ssh-keygen",
            "-c",
            "gpg.program=/usr/bin/false",
            "-c",
            "gpg.x509.program=/usr/bin/false",
            "verify-commit",
            commit,
        ],
    );
    let _ = ctx.sys.remove(&file);
    Ok(checked?.ok())
}

fn signed_commit(ctx: &Ctx, signer: &Signer) -> Result<()> {
    repo::needs_identity(ctx)?;
    let socket: Vec<(&str, &str)> = signer
        .agent
        .as_deref()
        .map(|a| ("SSH_AUTH_SOCK", a))
        .into_iter()
        .collect();
    let made = remote::git_env(
        ctx,
        &["commit", "--allow-empty", "--quiet", "-m", SIGNED_COMMIT],
        &socket,
    )?;
    if !made.ok() {
        bail!(
            "Git could not make a signed commit: {}",
            remote::first_line(&made.stderr)
        );
    }
    push_here(ctx)?;
    ui::mark(Mark::Ok, "The top of the repository is a signed commit");
    Ok(())
}

struct Plan {
    signer: Signer,
    mode: Mode,
    web: Option<String>,
    wrote: Cell<bool>,
    offered: Cell<bool>,
    agreed: Option<String>,
    background: bool,
    direct: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    Ready,
    Waiting,
    Declined,
    Failed,
}

fn no_terminal() -> i32 {
    ui::failure(&ui::Failure {
        what: "No Mac added".into(),
        why: vec![format!(
            "setting up a Mac asks questions on both Macs, so heimr fleet add needs a terminal; {}",
            ui::no_question()
        )],
        commands: Vec::new(),
    });
    2
}

fn nothing_changed() -> Result<i32> {
    ui::done(Mark::Skip, "Nothing changed.");
    Ok(2)
}

pub fn add(ctx: &Ctx, args: AddArgs) -> Result<i32> {
    if !person_here(ctx) {
        return Ok(no_terminal());
    }
    if !repo::is_git(ctx.sys, &ctx.repo) {
        bail!(
            "{} is not a Git working copy, and requests travel through its remote",
            ctx.repo.display()
        );
    }
    let Some(machines) = machines_to_add(ctx, &args)? else {
        return nothing_changed();
    };
    if let Some(target) = &args.ssh {
        fleet::check_target(target).map_err(ui::wrong_use)?;
    }
    refuse_other_profiles(ctx, &args, &machines)?;
    if let Some(given) = &args.web {
        confirm_web(ctx, given)?;
    }
    if machines.is_empty() {
        ui::done(
            Mark::Skip,
            "No Mac to add, because heimr.toml names no other Mac that still needs setting up. To set one up again, run `heimr fleet add <machine>`.",
        );
        return Ok(0);
    }
    refuse_unshared(ctx)?;
    let Some(signer) = signer_for(ctx, args.key.as_deref())? else {
        return nothing_changed();
    };
    let Some(mode) = chosen_mode(ctx, args.mode.as_deref(), &machines)? else {
        return nothing_changed();
    };
    let mut plan = Plan {
        signer,
        mode,
        web: args.web.clone(),
        wrote: Cell::new(false),
        offered: Cell::new(false),
        agreed: None,
        background: args.background,
        direct: args.direct,
    };
    let before = Before::take(ctx, mode);
    let outcomes = add_all(ctx, &args, &mut plan, &machines);
    let as_before = !plan.offered.get() && before.put_back(ctx, &plan.signer);
    match outcomes? {
        Some(outcomes) => Ok(conclude(&outcomes, &plan)),
        None if as_before => nothing_changed(),
        None => {
            ui::done(Mark::Skip, "No Mac was added.");
            Ok(2)
        }
    }
}

fn chosen_mode(ctx: &Ctx, given: Option<&str>, machines: &[String]) -> Result<Option<Mode>> {
    let so_far = match given {
        Some(_) => SoFar::default(),
        None => mode_so_far(ctx, machines),
    };
    let default = so_far.mode.unwrap_or(Mode::Settings);
    let mode = mode_for(ctx, given, default)?;
    let Some(lower) = mode.filter(|m| *m < Mode::Manage && !so_far.capped.is_empty()) else {
        return Ok(mode);
    };
    let question = format!(
        "{} may allow more than {CONFIG_FILE} does. Lower that to mode {}?",
        agent::listing(&so_far.capped),
        lower.name()
    );
    Ok(yes(ctx, &question, false)?.then_some(lower))
}

fn refuse_unshared(ctx: &Ctx) -> Result<()> {
    let none = |args: &[&str]| remote::git_text(ctx, args).is_some_and(|said| said.is_empty());
    if none(&["remote"]) {
        bail!(
            "this repository has no remote yet, and the other Macs fetch {CONFIG_FILE} from there; `git -C {} remote add origin <url>` names the Git host, and `heimr commit --push` then sends the repository",
            shell_quote(&ctx.repo.to_string_lossy())
        );
    }
    if none(&[
        "for-each-ref",
        "--count=1",
        "--format=%(refname)",
        "refs/heads",
    ]) {
        bail!("nothing is committed in this repository yet, so the other Macs cannot fetch {CONFIG_FILE} from it; `heimr commit --push` commits it and sends it");
    }
    Ok(())
}

fn add_all(
    ctx: &Ctx,
    args: &AddArgs,
    plan: &mut Plan,
    machines: &[String],
) -> Result<Option<Vec<(String, Outcome)>>> {
    if !prepare_here(ctx, args, machines, plan)? {
        return Ok(None);
    }
    plan.agreed = one_answer(ctx, machines, &plan.signer, plan.mode)?;
    each_mac(ctx, args, plan, machines).map(Some)
}

fn prepare_here(ctx: &Ctx, args: &AddArgs, machines: &[String], plan: &Plan) -> Result<bool> {
    let signer = &plan.signer;
    let before = remote::load_fleet(ctx).signer;
    let manage = plan.mode == Mode::Manage;
    let push_first = manage && matches!(remote::pushed_branch(ctx), Pushed::Nowhere(_));
    if push_first && !add_new_machine(ctx, args, machines, signer)? {
        return Ok(false);
    }
    let stored = remote::load_fleet(ctx).signer;
    if manage {
        sign_commits_here(ctx, signer)?;
    }
    let told = manage && stored.as_ref() != Some(signer);
    let before = if told { Some(signer.clone()) } else { before };
    if !push_first && !add_new_machine(ctx, args, machines, signer)? {
        return Ok(false);
    }
    remote::remember_signer(ctx, signer)?;
    say_new_signer(ctx, before.as_ref(), signer);
    Ok(true)
}

fn each_mac(
    ctx: &Ctx,
    args: &AddArgs,
    plan: &Plan,
    machines: &[String],
) -> Result<Vec<(String, Outcome)>> {
    let mut outcomes = Vec::new();
    for machine in machines {
        let outcome = match one_mac(ctx, args, plan, machine) {
            Err(e) if machines.len() > 1 => {
                ui::mark(Mark::Fail, &format!("{machine}: {e:#}"));
                Outcome::Failed
            }
            other => other?,
        };
        outcomes.push((machine.clone(), outcome));
    }
    Ok(outcomes)
}

fn one_mac(ctx: &Ctx, args: &AddArgs, plan: &Plan, machine: &str) -> Result<Outcome> {
    match address_of(ctx, args.ssh.as_deref(), machine)? {
        Some(target) => over_ssh(ctx, plan, machine, &target),
        None => by_hand(ctx, plan, machine),
    }
}

fn note_unknown_mode(machines: &str, why: &str) {
    ui::note(&format!(
        "heimr cannot determine the mode {machines} has so far ({why}); choosing a lower one reduces the permissions there"
    ));
}

#[derive(Default)]
struct SoFar {
    mode: Option<Mode>,
    capped: Vec<String>,
}

fn mode_of(ctx: &Ctx, machine: &str, seen: Option<&Seen>) -> Option<(Mode, bool)> {
    let (named, why) = match seen? {
        Seen::Trusted(report) => (report.mode.clone(), "its report names none"),
        Seen::Renamed(why) => (remote::mode_under_the_old_name(ctx, machine), why.as_str()),
        Seen::Missing => (None, "there is no report from it"),
        Seen::Untrusted(why) => (None, why.as_str()),
    };
    let Some(mode) = named.as_deref().and_then(Mode::parse) else {
        note_unknown_mode(machine, why);
        return None;
    };
    if mode < Mode::Manage && remote::cap(ctx) == Some(mode) {
        ui::note(&format!(
            "{machine} has mode {} so far, and remote under [automation] in {CONFIG_FILE} allows no more; {machine} itself may allow a higher one, and choosing a lower one removes that permission",
            mode.name()
        ));
        return Some((mode, true));
    }
    ui::note(&format!("{machine} has mode {} so far", mode.name()));
    Some((mode, false))
}

fn mode_so_far(ctx: &Ctx, machines: &[String]) -> SoFar {
    let fleet = remote::load_fleet(ctx);
    if !machines.iter().any(|m| fleet.trusted.contains_key(m)) {
        return SoFar::default();
    }
    let look = match remote::reports(ctx, machines) {
        Ok(look) => look,
        Err(e) => {
            let mut known = machines.to_vec();
            known.retain(|m| fleet.trusted.contains_key(m));
            note_unknown_mode(&agent::listing(&known), &format!("{e:#}"));
            return SoFar::default();
        }
    };
    let trusted = machines.iter().map(|m| fleet.trusted.contains_key(m));
    let modes: Vec<Option<(Mode, bool)>> = machines
        .iter()
        .zip(trusted)
        .map(|(m, trusted)| mode_of(ctx, m, look.seen.get(m).filter(|_| trusted)))
        .collect();
    let held = |mode: &Option<(Mode, bool)>| mode.is_some_and(|(_, capped)| capped);
    let capped = machines.iter().zip(&modes).filter(|(_, mode)| held(mode));
    let capped: Vec<String> = capped.map(|(m, _)| m.clone()).collect();
    let first = modes.first().copied().flatten();
    let same = capped.is_empty() && modes.iter().all(|mode| *mode == first);
    let mode = first.map(|(mode, _)| mode);
    SoFar {
        mode: mode.filter(|mode| same && *mode != Mode::Off),
        capped,
    }
}

fn machines_to_add(ctx: &Ctx, args: &AddArgs) -> Result<Option<Vec<String>>> {
    if !args.machines.is_empty() || args.except.is_some() {
        let named = named_machines(ctx, args)?;
        if args.ssh.is_some() && named.len() != 1 {
            return Err(ui::wrong_use(ONE_ADDRESS));
        }
        return Ok(Some(named));
    }
    let fleet = remote::load_fleet(ctx);
    let open: Vec<String> = ctx
        .other_machines()
        .into_iter()
        .filter(|m| !fleet.trusted.contains_key(m))
        .collect();
    if open.len() <= 1 {
        return Ok(Some(open));
    }
    if args.ssh.is_some() {
        return Err(ui::wrong_use(ONE_ADDRESS));
    }
    let rows: Vec<PickItem> = open.iter().map(|m| row(m.clone(), "")).collect();
    let Some(chosen) = ctx.sys.pick_some("Which Macs?", &rows)? else {
        return Ok(None);
    };
    let picked: Vec<String> = open
        .into_iter()
        .zip(chosen)
        .filter(|(_, on)| *on)
        .map(|(m, _)| m)
        .collect();
    Ok((!picked.is_empty()).then_some(picked))
}

fn named_machines(ctx: &Ctx, args: &AddArgs) -> Result<Vec<String>> {
    let tokens: Vec<&str> = args
        .machines
        .iter()
        .flat_map(|m| m.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    let one_new = args.ssh.is_some() && tokens.len() == 1;
    for machine in tokens.iter().filter(|t| !select::is_pattern(t)) {
        let other = spelled_otherwise(ctx, machine);
        let known = other.as_deref().unwrap_or(machine);
        if known == ctx.machine {
            return Err(ui::wrong_use(format!(
                "{known} is this Mac; heimr fleet add sets up the other Macs"
            )));
        }
        if ctx.config.controls(known) {
            return Err(ui::wrong_use(format!("{known} has control = true in {CONFIG_FILE}, so it only controls the other Macs and takes no requests")));
        }
        if let Some(other) = &other {
            return Err(ui::wrong_use(format!(
                "{CONFIG_FILE} already has {section}, and {machine} differs from it only in capital letters; run `heimr fleet add {}`",
                quoted_names(&[other]), section = tomlutil::machine_header(other))));
        }
        if !one_new && !ctx.config.root.machine.contains_key(*machine) {
            return Err(ui::wrong_use(format!(
                "{CONFIG_FILE} has no machine {machine}; it contains {}. heimr init on that Mac adds it, and heimr commit --push there publishes it",
                ctx.config.managed_machines().join(", ")
            )));
        }
    }
    let joined = (!tokens.is_empty()).then(|| tokens.join(","));
    let found = select::resolve(&ctx.config, joined.as_deref(), args.except.as_deref())
        .map_err(ui::wrong_use)?
        .unwrap_or_default();
    Ok(found.into_iter().filter(|m| *m != ctx.machine).collect())
}

fn spelled_otherwise(ctx: &Ctx, machine: &str) -> Option<String> {
    let known = &ctx.config.root.machine;
    if known.contains_key(machine) {
        return None;
    }
    let small = machine.to_lowercase();
    known
        .keys()
        .chain([&ctx.machine])
        .find(|m| m.to_lowercase() == small)
        .cloned()
}

fn refuse_other_profiles(ctx: &Ctx, args: &AddArgs, machines: &[String]) -> Result<()> {
    if args.profiles.is_empty() {
        return Ok(());
    }
    for machine in machines {
        let Some(section) = ctx.config.root.machine.get(machine) else {
            continue;
        };
        if section.profiles != args.profiles {
            let has = if section.profiles.is_empty() {
                "no profiles".to_string()
            } else {
                format!("profiles = {:?}", section.profiles)
            };
            bail!(
                "{section} is already in {CONFIG_FILE} with {has}, and heimr fleet add leaves it unchanged; change the profiles there and leave --profile out", section = tomlutil::machine_header(machine));
        }
    }
    Ok(())
}

fn one_answer(
    ctx: &Ctx,
    machines: &[String],
    signer: &Signer,
    mode: Mode,
) -> Result<Option<String>> {
    if machines.len() < 2 {
        return Ok(None);
    }
    ui::facts(&[
        ("Macs".to_string(), machines.join(", ")),
        ("mode".to_string(), mode.name().to_string()),
        ("key".to_string(), print_of(&signer.line)),
    ]);
    let question = format!(
        "Switch remote control on in mode {} for this key on all {} Macs that heimr reaches over SSH? With n, heimr asks on each Mac separately",
        mode.name(),
        machines.len()
    );
    Ok(yes(ctx, &question, false)?.then(|| agreement(mode, std::slice::from_ref(&signer.line))))
}

fn known_address(ctx: &Ctx, machine: &str) -> Option<String> {
    let fresh = ctx
        .load_doc()
        .ok()
        .and_then(|d| ctx.config.beside(&d.to_string()).ok());
    fresh.as_ref().unwrap_or(&ctx.config).ssh_for(machine)
}

pub(crate) fn new_section(
    ctx: &Ctx,
    machine: &str,
    (profiles, ssh): (&[String], Option<&str>),
) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    let table = tomlutil::layer_table_mut(&mut doc, &Layer::Machine(machine.to_string()), true)
        .with_context(|| {
            format!(
                "in {CONFIG_FILE}, heimr cannot open the table {section}",
                section = tomlutil::machine_header(machine)
            )
        })?;
    if !profiles.is_empty() {
        let list: toml_edit::Array = profiles.iter().map(String::as_str).collect();
        tomlutil::put(table, "profiles", toml_edit::value(list));
    }
    let pattern = profiles
        .iter()
        .rev()
        .find_map(|p| {
            ctx.config
                .root
                .profile
                .get(p)
                .and_then(|p| p.ssh.as_deref())
        })
        .map(|t| t.replace("{machine}", machine));
    if let Some(target) = ssh.filter(|t| pattern.as_deref() != Some(*t)) {
        tomlutil::put(table, "ssh", toml_edit::value(target));
    }
    ctx.save_doc(&doc)
}

fn add_new_machine(
    ctx: &Ctx,
    args: &AddArgs,
    machines: &[String],
    signer: &Signer,
) -> Result<bool> {
    let Some(machine) = machines
        .iter()
        .find(|m| !ctx.config.root.machine.contains_key(*m))
    else {
        return publish_section(ctx, machines, signer);
    };
    names::refuse_unusable(&ctx.config, Group::Machine, machine, None)?;
    if let Some(p) = args
        .profiles
        .iter()
        .find(|p| !ctx.config.root.profile.contains_key(*p))
    {
        return Err(ui::wrong_use(format!(
            "{CONFIG_FILE} has no profile {p}, so {machine} cannot use it"
        )));
    }
    ctx.load_doc()?;
    let listed = match args.profiles.as_slice() {
        [] => String::new(),
        [one] => format!(" with the profile {one}"),
        many => format!(" with the profiles {}", many.join(", ")),
    };
    refuse_open(&open_changes(ctx), &tomlutil::machine_header(machine))?;
    crate::machines::warn_about_earlier(ctx, machine, None);
    let head = head_here(ctx);
    let also = sent_along(ctx, "also sends", 1)?;
    let question = format!("{machine} is not in {CONFIG_FILE} yet. Add {section}{listed}, commit it and push it, so that {machine} finds its section{also}?", section = tomlutil::machine_header(machine));
    if !yes(ctx, &question, true)? {
        return Ok(false);
    }
    ctx.refuse_if_edited()?;
    refuse_open(&open_changes(ctx), &tomlutil::machine_header(machine))?;
    refuse_other_head(ctx, head.as_deref())?;
    new_section(ctx, machine, (&args.profiles, args.ssh.as_deref()))?;
    send_sections(ctx, std::slice::from_ref(machine), signer)
}

fn open_changes(ctx: &Ctx) -> Vec<String> {
    let args = [
        "-c",
        "core.quotePath=false",
        "diff",
        "--cached",
        "--name-only",
    ];
    let staged = remote::git_text(ctx, &args).unwrap_or_default();
    let mut open: Vec<String> = Vec::new();
    for file in repo::uncommitted(ctx)
        .iter()
        .map(String::as_str)
        .chain(staged.lines())
    {
        let file = file.trim_matches('"').to_string();
        if !open.contains(&file) {
            open.push(file);
        }
    }
    open
}

fn refuse_open(open: &[String], sections: &str) -> Result<()> {
    if !open.is_empty() {
        bail!(
            "changes to {} are not committed yet, and adding {sections} would commit and push them along with it; commit them or set them aside first, then run `heimr fleet add` again",
            agent::listing(open)
        );
    }
    Ok(())
}

fn sent_along(ctx: &Ctx, sends: &str, from: usize) -> Result<String> {
    let ahead = unpushed(ctx)?;
    if ahead < from {
        return Ok(String::new());
    }
    Ok(format!(
        "; the push {sends} {} of this Mac that {} not on {} yet",
        n(ahead, "commit", "commits"),
        if ahead == 1 { "is" } else { "are" },
        remote::remote_name(ctx)
    ))
}

fn text_without(text: &str, machines: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
    let mut above = Vec::new();
    if let Some(sections) = doc
        .get_mut("machine")
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        for machine in machines {
            let removed = sections.remove(machine);
            let decor = removed
                .as_ref()
                .and_then(|i| i.as_table()?.decor().prefix());
            above.extend(lines(decor.and_then(|d| d.as_str()).unwrap_or_default()));
        }
    }
    Some((lines(&doc.to_string()), above))
}

fn only_adds(ctx: &Ctx, machines: &[String]) -> Result<bool> {
    let before = remote::git_text(ctx, &["show", &format!("HEAD:./{CONFIG_FILE}")]);
    let before = before.and_then(|text| text_without(&text, machines));
    let now = text_without(&ctx.load_doc()?.to_string(), machines);
    let (Some((mut before, mut above)), Some((mut now, more))) = (before, now) else {
        return Ok(false);
    };
    above.extend(more);
    before.retain(|l| !above.contains(l));
    now.retain(|l| !above.contains(l));
    Ok(before == now)
}

fn sections_open(ctx: &Ctx, machines: &[String], sections: &str) -> Result<bool> {
    let folder = remote::git_text(ctx, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let config = format!("{folder}{CONFIG_FILE}");
    let catalog = format!("{folder}{}", docs::catalog_rel(ctx));
    let mut open = open_changes(ctx);
    let changed = open.contains(&config);
    open.retain(|p| *p != catalog);
    if changed && only_adds(ctx, machines)? {
        open.retain(|p| *p != config);
    }
    refuse_open(&open, sections)?;
    Ok(changed)
}

fn pushed_config(ctx: &Ctx, pushed: &Pushed) -> Option<String> {
    let shown = |at: &str| remote::git_text(ctx, &["show", &format!("{at}:./{CONFIG_FILE}")]);
    shown("@{u}").or_else(|| match pushed {
        Pushed::At(there) => Some(shown(there).unwrap_or_default()),
        Pushed::Nowhere(_) => {
            let branches = remote::branches_to_clone(ctx);
            Some(branches.iter().find_map(|b| shown(b)).unwrap_or_default())
        }
        Pushed::Unknown => None,
    })
}

fn publish_section(ctx: &Ctx, machines: &[String], signer: &Signer) -> Result<bool> {
    let pushed = remote::pushed_branch(ctx);
    let Some(config) = pushed_config(ctx, &pushed) else {
        return Ok(true);
    };
    let Ok(there) = Config::parse(&config) else {
        return Ok(true);
    };
    let mut missing = machines.to_vec();
    missing.retain(|m| !there.root.machine.contains_key(m));
    if missing.is_empty() {
        return Ok(true);
    }
    let one = missing.len() == 1;
    let names = agent::listing(&missing);
    let sections = sections_of(&missing);
    ctx.load_doc()?;
    let head = head_here(ctx);
    let open = sections_open(ctx, &missing, &sections)?;
    let why = match &pushed {
        Pushed::Nowhere(branch) if config.is_empty() => format!(
            "The branch {branch} is not on {} yet, so {names} cannot fetch the configuration from there.",
            remote::remote_name(ctx)
        ),
        _ => format!(
            "{sections} {} in {CONFIG_FILE} here, but not in the pushed repository, so {names} cannot find {}.",
            if one { "is" } else { "are" },
            if one { "its section" } else { "their sections" }
        ),
    };
    let (step, also) = if open {
        let step = format!("Commit {sections} and push now");
        (step, sent_along(ctx, "also sends", 1)?)
    } else {
        ("Push now".to_string(), sent_along(ctx, "sends", 2)?)
    };
    if !yes(ctx, &format!("{why} {step}{also}?"), true)? {
        return Ok(false);
    }
    ctx.refuse_if_edited()?;
    sections_open(ctx, &missing, &sections)?;
    refuse_other_head(ctx, head.as_deref())?;
    send_sections(ctx, &missing, signer)
}

fn sections_of(machines: &[String]) -> String {
    let named: Vec<String> = machines
        .iter()
        .map(|m| tomlutil::machine_header(m))
        .collect();
    agent::listing(&named)
}

fn send_sections(ctx: &Ctx, machines: &[String], signer: &Signer) -> Result<bool> {
    let before = remote::load_fleet(ctx);
    remote::remember_signer(ctx, signer)?;
    let sent = commit_sections(ctx, machines);
    if sent.is_err() {
        remote::restore_signers(ctx, &before)?;
    }
    sent.map(|()| true)
}

fn commit_sections(ctx: &Ctx, machines: &[String]) -> Result<()> {
    let fresh = repo::reload(ctx)?;
    let one = machines.len() == 1;
    let message = format!(
        "Add {} {}",
        if one { "machine" } else { "machines" },
        agent::listing(machines)
    );
    let code = repo::commit(&fresh, Some(&message), true, Prefer::Neither)?;
    if code != 0 {
        bail!(
            "{} {} in {CONFIG_FILE}, but the commit and push failed",
            sections_of(machines),
            if one { "is" } else { "are" }
        );
    }
    Ok(())
}

fn address_of(ctx: &Ctx, given: Option<&str>, machine: &str) -> Result<Option<String>> {
    let known = known_address(ctx, machine);
    let typed = match given {
        Some(address) => address.to_string(),
        None if known.is_some() => return Ok(known),
        None => asked_address(ctx, machine)?,
    };
    Ok((!typed.is_empty()).then_some(typed))
}

struct Peer {
    address: String,
    online: bool,
}

fn tailnet_peer(ctx: &Ctx, machine: &str) -> Option<Peer> {
    let shown = ["tailscale", TAILSCALE_APP].iter().find_map(|tool| {
        ctx.sys
            .run_timeout(tool, &["status", "--json"], 5)
            .ok()
            .filter(|o| o.ok())
    })?;
    let status: serde_json::Value = serde_json::from_slice(&shown.stdout).ok()?;
    let peer = status["Peer"].as_object()?.values().find(|p| {
        p["HostName"]
            .as_str()
            .is_some_and(|h| h.eq_ignore_ascii_case(machine))
    })?;
    Some(Peer {
        address: peer["TailscaleIPs"][0].as_str()?.to_string(),
        online: peer["Online"].as_bool().unwrap_or(false),
    })
}

fn asked_address(ctx: &Ctx, machine: &str) -> Result<String> {
    let peer = tailnet_peer(ctx, machine);
    if let Some(p) = peer.as_ref().filter(|p| !p.online) {
        ui::note(&format!(
            "Tailscale knows {machine} at {}, and it is offline right now",
            p.address
        ));
    }
    let default = peer
        .filter(|p| p.online)
        .map(|p| p.address)
        .unwrap_or_default();
    let without = if default.is_empty() {
        "Return if it does not"
    } else {
        "n if it does not"
    };
    let account = ctx
        .sys
        .env_var("USER")
        .map(|u| format!(", user@host when the account there is not {u}"))
        .unwrap_or_default();
    let question = format!(
        "How does this Mac reach {machine} over SSH? user@host or an alias{account}; {without}"
    );
    let answer = ctx.sys.ask(&question, &default)?.unwrap_or_default();
    if ui::is_yes(&answer) {
        if default.is_empty() {
            ui::warn(&format!(
                "{answer:?} is not an address, so {machine} is set up on that Mac itself"
            ));
            return Ok(String::new());
        }
        return Ok(default);
    }
    Ok(if ui::is_no(&answer) {
        String::new()
    } else {
        answer
    })
}

fn remember_address(ctx: &Ctx, machine: &str, target: &str) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    let layer = Layer::Machine(machine.to_string());
    let table = tomlutil::layer_table_mut(&mut doc, &layer, true).with_context(|| {
        format!(
            "in {CONFIG_FILE}, heimr cannot open the table {section}",
            section = tomlutil::machine_header(machine)
        )
    })?;
    tomlutil::put(table, "ssh", toml_edit::value(target));
    ctx.save_doc(&doc)
}

fn conclude(outcomes: &[(String, Outcome)], plan: &Plan) -> i32 {
    let named = |want: Outcome| -> Vec<String> {
        outcomes
            .iter()
            .filter(|(_, o)| *o == want)
            .map(|(m, _)| m.clone())
            .collect()
    };
    let ready = named(Outcome::Ready);
    let waiting = named(Outcome::Waiting);
    let declined = named(Outcome::Declined);
    let failed = named(Outcome::Failed);
    let mut hints: Vec<(String, String)> = Vec::new();
    if !ready.is_empty() {
        hints.push((
            "heimr fleet plan".to_string(),
            "shows what waits on each Mac".to_string(),
        ));
    }
    if !ready.is_empty() && plan.mode != Mode::Read {
        hints.push((
            "heimr fleet apply --yes".to_string(),
            "applies what changed in the repo".to_string(),
        ));
    }
    if plan.wrote.get() {
        hints.push((
            "heimr commit --push".to_string(),
            "keeps the new SSH address in the repository".to_string(),
        ));
    }
    if !hints.is_empty() {
        ui::blank();
        ui::next_steps(&hints);
    }
    conclusion(&ready, &waiting, &declined, &failed)
}

fn conclusion(ready: &[String], waiting: &[String], declined: &[String], failed: &[String]) -> i32 {
    let mut parts: Vec<String> = Vec::new();
    if !ready.is_empty() {
        parts.push(format!(
            "{} {} requests from this Mac",
            agent::listing(ready),
            if ready.len() == 1 { "takes" } else { "take" }
        ));
    }
    if !waiting.is_empty() {
        parts.push(format!("{} still to finish", agent::listing(waiting)));
    }
    if !declined.is_empty() {
        parts.push(format!("{} unchanged", agent::listing(declined)));
    }
    if !failed.is_empty() {
        parts.push(format!("{} not set up", agent::listing(failed)));
    }
    let text = format!("{}.", parts.join("; "));
    if !failed.is_empty() {
        ui::done(Mark::Fail, &text);
        1
    } else if ready.is_empty() && waiting.is_empty() {
        ui::done(Mark::Skip, &text);
        2
    } else if waiting.is_empty() && declined.is_empty() {
        ui::done(Mark::Ok, &text);
        0
    } else {
        ui::done(Mark::Step, &text);
        0
    }
}

fn control_dir(ctx: &Ctx) -> Result<PathBuf> {
    let temp = ctx.sys.temp_dir();
    let shown = temp.to_string_lossy();
    let room = shown.trim_end_matches('/').len() + CONTROL_SUFFIX.len();
    let base = if temp.is_absolute() && room <= SOCKET_ROOM {
        temp
    } else {
        ctx.home.join(".ssh")
    };
    ctx.sys.private_dir(&base, "ssh")
}

const PASSWORD_ONLY: [&str; 4] = [
    "-o",
    "PubkeyAuthentication=no",
    "-o",
    "PreferredAuthentications=keyboard-interactive,password",
];

fn open_master(ctx: &Ctx, socket: &str, target: &str, extra: &[&str]) -> Result<i32> {
    let mut args = vec![
        "-f",
        "-N",
        "-M",
        "-S",
        socket,
        "-o",
        "ControlPersist=1800",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "StrictHostKeyChecking=ask",
        "-o",
        "ForwardAgent=no",
    ];
    args.extend_from_slice(extra);
    args.push(target);
    ctx.sys.run_inherit("ssh", &args)
}

fn offers_too_many_keys(ctx: &Ctx, target: &str) -> bool {
    let args = [
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        target,
        "--",
        "true",
    ];
    ctx.sys.run_timeout("ssh", &args, 20).is_ok_and(|answer| {
        !answer.ok() && answer.stderr.contains("Too many authentication failures")
    })
}

struct Link<'a> {
    ctx: &'a Ctx<'a>,
    target: String,
    dir: PathBuf,
    socket: String,
    git_host: RefCell<(KeyThere, String)>,
    _closing: Option<ui::Closing>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyThere {
    No,
    Perhaps,
    Yes,
}

impl<'a> Link<'a> {
    fn saw(&self, ctx: &Ctx, machine: &str, ready: &Prepared) {
        if ready.reaches {
            let there = match super::forge::why_no_key(ctx, machine) {
                Some(_) => KeyThere::Perhaps,
                None => KeyThere::Yes,
            };
            *self.git_host.borrow_mut() = (there, ready.git_key.clone());
        }
    }

    fn open(ctx: &'a Ctx<'a>, target: &str) -> Result<Option<Link<'a>>> {
        fleet::check_target(target).map_err(anyhow::Error::msg)?;
        let dir = control_dir(ctx)?;
        let path = dir.join("s");
        let socket = path.to_string_lossy().into_owned();
        let exit = ["ssh", "-q", "-S", &socket, "-O", "exit", target];
        let closing = ui::close_on_interrupt(&exit, &path);
        let mut code = open_master(ctx, &socket, target, &[]);
        if matches!(code, Ok(255)) && offers_too_many_keys(ctx, target) {
            ui::note(&format!(
                "{target} hangs up before it asks for a password, because SSH offers it too many keys; trying again with the password alone"
            ));
            code = open_master(ctx, &socket, target, &PASSWORD_ONLY);
        }
        if !matches!(code, Ok(0)) {
            let _ = ctx.sys.remove_private_dir(&dir);
            return code.map(|_| None);
        }
        Ok(Some(Link {
            ctx,
            target: target.to_string(),
            dir,
            socket,
            git_host: RefCell::new((KeyThere::No, String::new())),
            _closing: closing,
        }))
    }

    fn query(&self, command: &str) -> Result<Output> {
        self.ctx.sys.run(
            "ssh",
            &[
                "-S",
                &self.socket,
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                &self.target,
                "--",
                command,
            ],
        )
    }

    fn feed(&self, command: &str, input: &[u8]) -> Result<Output> {
        self.ctx.sys.run_input(
            "ssh",
            &[
                "-S",
                &self.socket,
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                &self.target,
                "--",
                command,
            ],
            input,
        )
    }

    fn session(&self, command: &str) -> Result<i32> {
        self.ctx.sys.run_inherit(
            "ssh",
            &[
                "-t",
                "-S",
                &self.socket,
                "-o",
                "ControlMaster=no",
                &self.target,
                "--",
                command,
            ],
        )
    }
}

impl Drop for Link<'_> {
    fn drop(&mut self) {
        let _ = self
            .ctx
            .sys
            .run("ssh", &["-S", &self.socket, "-O", "exit", &self.target]);
        let _ = self.ctx.sys.remove_private_dir(&self.dir);
    }
}

pub fn there(ctx: &Ctx, machine: &str, args: &str) -> String {
    fleet::remote_command(ctx, machine, args)
}

pub(super) fn in_a_shell_there(command: &str) -> String {
    let inner = format!(
        "PATH=\"{}:$PATH\"; export PATH; {command}",
        fleet::REMOTE_PATH
    );
    format!("sh -lc {}", shell_quote(&inner))
}

pub fn pull_there(ctx: &Ctx, ssh: &str) -> String {
    in_a_shell_there(&format!(
        "{}; {}git -C \"$repo\" pull --ff-only",
        fleet::repo_there(ctx),
        with_ssh(ssh)
    ))
}

fn with_ssh(ssh: &str) -> String {
    if ssh.is_empty() {
        String::new()
    } else {
        agent::before_git(ssh)
    }
}

fn clone_there(machine: &str, url: &str, ssh: &str) -> String {
    let with = with_ssh(ssh);
    in_a_shell_there(&format!(
        "{with}heimr --machine {} init {}",
        shell_quote(machine),
        shell_quote(url)
    ))
}

fn install_command(ctx: &Ctx, machine: &str) -> Option<String> {
    let me = packages::cargo_installs(ctx.sys)
        .into_iter()
        .find(|i| i.name == "heimr");
    match me.map(|m| m.source) {
        Some(packages::CargoSource::Git { url, reference, .. }) => {
            let pinned = reference
                .filter(|(kind, _)| matches!(kind.as_str(), "tag" | "branch" | "rev"))
                .map(|(kind, value)| format!(" --{kind} {}", shell_quote(&value)))
                .unwrap_or_default();
            let url = portable_url(ctx, &url);
            let plain = crate::agent::without_login(&url);
            if plain != url {
                ui::note(&format!(
                    "the address heimr was installed from carries a login, which remains on this Mac; {machine} reads {plain} with its own"
                ));
            }
            Some(format!(
                "CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git {}{pinned} --locked heimr",
                shell_quote(&plain)
            ))
        }
        _ => packages::installer_command()
            .filter(|_| packages::from_installer(ctx.sys) || packages::from_homebrew()),
    }
}

enum There {
    Ready(Prepared),
    Missing,
    Old,
    NoRepo,
    Behind,
    Broken(String),
}

fn classify(answer: &Output) -> There {
    match answer.code {
        0 => match serde_json::from_slice::<Prepared>(&answer.stdout) {
            Ok(prepared)
                if remote::parse_key(&prepared.git_key).is_ok()
                    && remote::parse_key(&prepared.report_key).is_ok() =>
            {
                There::Ready(prepared)
            }
            Ok(_) => There::Broken("its answer names no valid key".to_string()),
            Err(e) => There::Broken(format!("its answer does not parse: {e}")),
        },
        127 => There::Missing,
        2 if answer.stderr.contains("unrecognized subcommand") => There::Old,
        _ if answer.stderr.contains("no repository found")
            || answer.stderr.contains(&format!("no {CONFIG_FILE} in")) =>
        {
            There::NoRepo
        }
        _ if answer.stderr.contains("no [machine.")
            && answer
                .stderr
                .contains(&format!("section in {CONFIG_FILE} (known")) =>
        {
            There::Behind
        }
        _ => There::Broken(fleet::remote_error(&answer.stderr)),
    }
}

fn ask_there(ctx: &Ctx, link: &Link, machine: &str) -> Result<There> {
    let spinner = ui::Spinner::start(&format!("{machine}: looking at its keys"));
    let answer = link.query(&there(ctx, machine, "remote prepare"));
    spinner.stop();
    Ok(classify(&answer?))
}

fn prepared_there(
    ctx: &Ctx,
    link: &Link,
    machine: &str,
    web: Option<&str>,
) -> Result<Option<Prepared>> {
    let mut pulled = false;
    for _ in 0..4 {
        let went_on = match ask_there(ctx, link, machine)? {
            There::Ready(prepared) => return Ok(Some(prepared)),
            There::Missing => bring_heimr(ctx, link, machine)?,
            There::Old => renew_heimr(ctx, link, machine)?,
            There::NoRepo => clone_repo_there(ctx, link, machine, web)?,
            There::Behind if pulled => {
                ui::mark(
                    Mark::Fail,
                    &format!("the copy of the repository on {machine} still has no {section}; `heimr commit --push` here sends it, if it is not pushed yet", section = tomlutil::machine_header(machine)),
                );
                false
            }
            There::Behind => {
                pulled = true;
                update_repo_there(ctx, link, machine)?
            }
            There::Broken(why) => {
                ui::mark(Mark::Fail, &format!("{machine}: {why}"));
                false
            }
        };
        if !went_on {
            return Ok(None);
        }
    }
    ui::mark(Mark::Fail, &format!("{machine} is still not ready"));
    Ok(None)
}

fn step_there(ctx: &Ctx, link: &Link, question: &str, command: &str) -> Result<bool> {
    if !yes(ctx, question, true)? {
        return Ok(false);
    }
    let code = link.session(command)?;
    if code != 0 {
        ui::mark(Mark::Fail, &format!("that step ended with exit {code}"));
    }
    Ok(code == 0)
}

fn probe_there(link: &Link, machine: &str) -> Result<Option<Probe>> {
    let answer = link.query(&copy::probe())?;
    if !answer.ok() {
        ui::mark(
            Mark::Fail,
            &format!(
                "{machine} did not answer which heimr it has: {}",
                fleet::remote_error(&answer.stderr)
            ),
        );
        return Ok(None);
    }
    let probe = parse_probe(&answer.stdout_str());
    if let Some(system) = probe.other_system() {
        ui::mark(
            Mark::Fail,
            &format!("{machine} runs {system}, and heimr works only on a Mac; nothing was installed there"),
        );
        return Ok(None);
    }
    Ok(Some(probe))
}

fn copy_heimr(ctx: &Ctx, link: &Link, machine: &str, question: &str) -> Result<bool> {
    if !yes(ctx, question, true)? {
        return Ok(false);
    }
    let binary = copy::own_binary(ctx)?;
    let spinner = ui::Spinner::start(&format!("{machine}: copying heimr"));
    let answer = link.feed(&copy::copy_command(&ctx.machine), &copy::framed(&binary));
    spinner.stop();
    let answer = answer?;
    if !answer.ok() {
        ui::mark(
            Mark::Fail,
            &format!(
                "{machine}: the copy failed: {}",
                fleet::remote_error(&answer.stderr)
            ),
        );
        return Ok(false);
    }
    ui::mark(
        Mark::Ok,
        &format!(
            "{machine}: heimr {} is in ~/{}",
            copy::own_version(),
            copy::COPIED
        ),
    );
    Ok(true)
}

fn bring_heimr(ctx: &Ctx, link: &Link, machine: &str) -> Result<bool> {
    let Some(probe) = probe_there(link, machine)? else {
        return Ok(false);
    };
    if !probe.fits() {
        ui::note(&format!(
            "{machine} runs on {}, and this heimr is built for {}, so it cannot be copied there",
            if probe.arch.is_empty() {
                "an unknown architecture"
            } else {
                probe.arch.as_str()
            },
            own_arch()
        ));
        return install_there(ctx, link, machine);
    }
    let question = format!(
        "heimr is not on {machine}. Copy this Mac's heimr {} there, to ~/{}?",
        copy::own_version(),
        copy::COPIED
    );
    copy_heimr(ctx, link, machine, &question)
}

fn renew_heimr(ctx: &Ctx, link: &Link, machine: &str) -> Result<bool> {
    let Some(probe) = probe_there(link, machine)? else {
        return Ok(false);
    };
    if probe.copied.is_some() && probe.fits() {
        let question = format!(
            "heimr on {machine} is too old for this. Copy this Mac's heimr {} over it?",
            copy::own_version()
        );
        return copy_heimr(ctx, link, machine, &question);
    }
    step_there(
        ctx,
        link,
        &format!("heimr on {machine} is too old for this. Update it now?"),
        &there(ctx, machine, "upgrade heimr --yes"),
    )
}

fn install_there(ctx: &Ctx, link: &Link, machine: &str) -> Result<bool> {
    let Some(command) = install_command(ctx, machine) else {
        ui::mark(
            Mark::Fail,
            &format!("heimr is not installed on {machine} or not on its PATH; install it there and run this again"),
        );
        return Ok(false);
    };
    step_there(
        ctx,
        link,
        &format!("heimr is not on {machine}. Install it there with {command}?"),
        &in_a_shell_there(&command),
    )
}

fn clone_repo_there(ctx: &Ctx, link: &Link, machine: &str, web: Option<&str>) -> Result<bool> {
    let Some(url) = remote_url(ctx).map(|u| portable_url(ctx, &u)) else {
        ui::mark(
            Mark::Fail,
            &format!(
                "{machine} has no copy of the repository, and this one has no remote to clone from"
            ),
        );
        return Ok(false);
    };
    let plain = crate::agent::without_login(&url);
    if plain != url {
        ui::note(&format!(
            "the address of the repository carries a login, which remains on this Mac; {machine} clones {plain} with its own"
        ));
    }
    if !tools_there(ctx, link, machine)? {
        return Ok(false);
    }
    let ssh = key_for_clone(ctx, link, machine, &plain, web)?;
    let cloned = step_there(
        ctx,
        link,
        &format!("{machine} has no copy of the repository. Clone {plain} there now?"),
        &clone_there(machine, &plain, &ssh),
    )?;
    if !cloned && prepare_for(ctx, link, machine, &plain).is_some_and(|p| p.reaches) {
        ui::note(&format!(
            "the Git host lets {machine} read the repository; once {machine} has its clone, run `heimr fleet add {}` again",
            quoted_names(&[machine])
        ));
    } else if !cloned {
        ui::note(&format!(
            "the clone needs a key on {machine} that the Git host accepts, or a repository address that {machine} can read without a key; once {machine} has its clone, run `heimr fleet add {}` again",
            quoted_names(&[machine])
        ));
    }
    Ok(cloned)
}

fn working_key_there(ctx: &Ctx, link: &Link, machine: &str) -> Option<String> {
    let followed = link.query(&origin_probe(ctx)).ok();
    let url = match followed.as_ref().and_then(address_there) {
        Some(url) => url,
        None => portable_url(ctx, &remote_url(ctx)?),
    };
    parse_remote(&url).filter(|r| r.ssh)?;
    let ready = prepare_for(ctx, link, machine, &url).filter(|p| p.reaches)?;
    Some(ready.ssh_command.replace(" -o BatchMode=yes", ""))
}

fn update_repo_there(ctx: &Ctx, link: &Link, machine: &str) -> Result<bool> {
    let ssh = working_key_there(ctx, link, machine).unwrap_or_default();
    let updated = step_there(
        ctx,
        link,
        &format!("The copy of the repository on {machine} is behind and has no {section} yet. Run git pull there now?", section = tomlutil::machine_header(machine)),
        &pull_there(ctx, &ssh),
    )?;
    if !updated {
        ui::note(&format!(
            "once the copy on {machine} has the newest commits, run `heimr fleet add {}` again",
            quoted_names(&[machine])
        ));
    }
    Ok(updated)
}

pub const TOOLS_PROBE: &str =
    "/bin/sh -c 'xcode-select -p > /dev/null 2>&1 && echo tools || echo none'";

fn tools_there(ctx: &Ctx, link: &Link, machine: &str) -> Result<bool> {
    let answer = link.query(TOOLS_PROBE)?;
    if !answer.ok() {
        ui::mark(
            Mark::Fail,
            &format!(
                "{machine} did not answer whether it has the Command Line Tools: {}",
                fleet::remote_error(&answer.stderr)
            ),
        );
        return Ok(false);
    }
    if answer.stdout_str().trim() != "none" {
        return Ok(true);
    }
    let ready = step_there(
        ctx,
        link,
        &format!("{machine} has no Command Line Tools, and Git needs them for the clone. Run heimr bootstrap there now? It installs them and Homebrew; sudo asks for the password on {machine}"),
        &in_a_shell_there("heimr bootstrap"),
    )?;
    if !ready {
        ui::note(&format!(
            "the clone needs the Command Line Tools on {machine}; once heimr bootstrap has installed them there, run `heimr fleet add {}` again",
            quoted_names(&[machine])
        ));
    }
    Ok(ready)
}

fn prepare_for(ctx: &Ctx, link: &Link, machine: &str, url: &str) -> Option<Prepared> {
    let command = there(
        ctx,
        machine,
        &format!("remote prepare --url {}", shell_quote(url)),
    );
    let answer = link.query(&command).ok()?;
    match classify(&answer) {
        There::Ready(p) => Some(p),
        _ => None,
    }
}

fn access_of(ready: Option<&Prepared>, machine: &str) -> Access {
    match ready {
        Some(p) => Access {
            reaches: p.reaches,
            pushes: p.pushes,
            why: p.why.clone(),
        },
        None => Access {
            why: format!("{machine} did not answer"),
            ..Default::default()
        },
    }
}

fn key_for_clone(
    ctx: &Ctx,
    link: &Link,
    machine: &str,
    url: &str,
    web: Option<&str>,
) -> Result<String> {
    let spinner = ui::Spinner::start(&format!(
        "{machine}: trying the repository with its own key"
    ));
    let ready = prepare_for(ctx, link, machine, url);
    spinner.stop();
    let Some(mut ready) = ready else {
        return Ok(String::new());
    };
    let asking = ready.ssh_command.replace(" -o BatchMode=yes", "");
    if !ready.reaches && ready.why.contains("Host key verification failed") {
        ui::note(&format!(
            "{machine} does not know the host key of the Git host yet, so SSH asks there whether to trust it"
        ));
        let probe = format!(
            "GIT_SSH_COMMAND={} git ls-remote --heads -- {} > /dev/null",
            shell_quote(&asking),
            shell_quote(url)
        );
        link.session(&in_a_shell_there(&probe))?;
        if let Some(again) = prepare_for(ctx, link, machine, url) {
            ready = again;
        }
    }
    link.saw(ctx, machine, &ready);
    if !ready.reaches {
        let check = || -> Result<Access> {
            Ok(access_of(
                prepare_for(ctx, link, machine, url).as_ref(),
                machine,
            ))
        };
        give_access(ctx, link, (machine, &ready, web), &check)?;
    }
    Ok(asking)
}

fn give_access(
    ctx: &Ctx,
    link: &Link,
    (machine, ready, web): (&str, &Prepared, Option<&str>),
    check: &dyn Fn() -> Result<Access>,
) -> Result<Access> {
    let line = &ready.git_key;
    if remote::leaving::was_deleted(ctx, line) {
        bail!(
            "{machine} still has the deploy key that was deleted when a Mac was to lose its access, so heimr does not offer it again; {}, which gives it a new one; if Git on {machine} signs commits with that key, set another user.signingkey there first",
            fleet::removal::new_key_for(machine)
        );
    }
    let asked = Cell::new(false);
    let note = |there| {
        *link.git_host.borrow_mut() = (there, line.clone());
        remote::leaving::note_offered_key(ctx, machine, line)
    };
    let reached = |step| match step {
        Step::Offered => {
            asked.set(true);
            match ready.reaches {
                true => Ok(()),
                false => note(KeyThere::Perhaps),
            }
        }
        Step::Added => note(KeyThere::Yes),
    };
    let need = Need {
        machine,
        line,
        web,
        reached: &reached,
    };
    let now = get_access(ctx, &need, check);
    let may_write = now.as_ref().map_or(true, |now| now.pushes);
    if asked.get() && ready.reaches && may_write {
        note(KeyThere::Yes)?;
    }
    let now = now?;
    if now.reaches && link.git_host.borrow().0 == KeyThere::Perhaps {
        link.git_host.borrow_mut().0 = KeyThere::Yes;
    }
    Ok(now)
}

fn tell_key_left(ctx: &Ctx, machine: &str, link: &Link) {
    let (there, line) = link.git_host.borrow().clone();
    let Some(key) = remote::leaving::open_key(ctx, machine, &line) else {
        return;
    };
    let fleet = remote::load_fleet(ctx);
    let trusted = fleet.trusted.contains_key(machine);
    let second = trusted && fleet.deploy_keys.contains_key(machine);
    let print = remote::fingerprint(&key);
    let which = match (trusted, second) {
        (true, true) => format!("the new deploy key of {machine}, {print},"),
        (true, false) => format!("the deploy key of {machine}, {print},"),
        (false, _) => format!("the deploy key of {machine}"),
    };
    let left = match there {
        KeyThere::No => return,
        KeyThere::Perhaps => {
            format!("if {which} is already on the Git host, it remains there")
        }
        KeyThere::Yes => format!("{which} remains on the Git host"),
    };
    let left = format!("{left}, and {machine} can use the repository with it");
    if !trusted {
        return ui::warn(&format!("{left}; {}", way_out(ctx, machine, &key)));
    }
    let left = format!(
        "{left}; {machine} remains under control as before. `{}` finishes the setup",
        named_command("heimr fleet add", &[machine], "")
    );
    if !second {
        return ui::warn(&left);
    }
    if let Some(other) = remote::leaving::also_used_by(ctx, machine, &key) {
        return ui::warn(&format!(
            "{left} with the new key; {other} uses the same one, so leave it there"
        ));
    }
    let place = super::deploy_key_place(ctx);
    ui::warn(&format!(
        "{left} with the new key; to remove it, delete the key with this fingerprint {}",
        place.words
    ));
    place.tell_doubt();
}

fn way_out(ctx: &Ctx, machine: &str, key: &remote::Key) -> String {
    if let Some(other) = remote::leaving::also_used_by(ctx, machine, key) {
        return format!("{other} uses the same one, so leave it there");
    }
    let remove = named_command("heimr fleet remove", &[machine], " --keep-section");
    match remote::report_commit(ctx, machine) {
        Ok(None) => format!("`{remove}` removes it"),
        Ok(Some(_)) => format!("{machine} also writes reports into the repository, so another Mac may control it with this key"),
        Err(_) => format!("if no other Mac controls {machine}, `{remove}` removes it"),
    }
}

fn over_ssh(ctx: &Ctx, plan: &Plan, machine: &str, target: &str) -> Result<Outcome> {
    ui::mark(Mark::Step, &format!("{machine}  {}", ui::out().dim(target)));
    let Some(link) = Link::open(ctx, target)? else {
        ui::warn(&format!(
            "SSH could not reach {machine} at {target}, so this step happens on that Mac"
        ));
        return by_hand(ctx, plan, machine);
    };
    let followed = link.query(&origin_probe(ctx)).ok();
    if let Some(other) = followed.as_ref().and_then(|a| other_repository(ctx, a)) {
        ui::mark(
            Mark::Fail,
            &format!(
                "{machine} already follows another repository, {other}; nothing was changed there"
            ),
        );
        return Ok(Outcome::Failed);
    }
    if !on_the_same_server(ctx, &link, machine, followed.as_ref())? {
        return Ok(Outcome::Failed);
    }
    let target = name_there(ctx, &link, machine, target)?;
    if known_address(ctx, machine).as_deref() != Some(target.as_str()) {
        remember_address(ctx, machine, &target)?;
        plan.wrote.set(true);
    }
    let ended = through(ctx, plan, machine, &link);
    if !matches!(ended, Ok(Outcome::Ready | Outcome::Waiting)) {
        tell_key_left(ctx, machine, &link);
    }
    ended
}

fn on_the_same_server(
    ctx: &Ctx,
    link: &Link,
    machine: &str,
    followed: Option<&Output>,
) -> Result<bool> {
    if followed.is_none_or(|answer| answer.code == SSH_FAILED) {
        return Ok(no_answer(machine));
    }
    let there = followed.and_then(address_there);
    let Some(there) = there.filter(|url| url.contains(['/', ':'])) else {
        return own_requests_leave(ctx, machine);
    };
    let Some(own) = resolved_url(ctx) else {
        return Ok(true);
    };
    let said = link.query(&server_probe(ctx, &there))?;
    if !said.ok() || pushes_there(&said).is_empty() {
        return Ok(no_answer(machine));
    }
    let (own, there) = (Address::here(ctx, &own), Address::there(&there, &said));
    if !own.same(&there)
        && !one_server(
            ctx,
            &format!("{machine} follows {}", there.shown()),
            &format!("this Mac follows {}", own.shown()),
        )?
    {
        ui::mark(
            Mark::Fail,
            &format!("{machine} keeps the address it follows, where requests from this Mac do not arrive; nothing was changed there"),
        );
        tell_move(ctx, machine, &own.url, &said);
        return Ok(false);
    }
    Ok(reports_arrive(ctx, link, machine, (&own, &there), &said)?
        && requests_arrive(ctx, machine, (&own, Some(&there)))?)
}

fn no_answer(machine: &str) -> bool {
    ui::mark(
        Mark::Fail,
        &format!("{machine} did not report which server it follows and pushes to, so heimr cannot determine whether requests and reports arrive; nothing was changed there"),
    );
    ui::note(&format!(
        "`heimr fleet add {}` asks it again",
        quoted_names(&[machine])
    ));
    false
}

fn own_requests_leave(ctx: &Ctx, machine: &str) -> Result<bool> {
    match resolved_url(ctx) {
        Some(own) => requests_arrive(ctx, machine, (&Address::here(ctx, &own), None)),
        None => Ok(true),
    }
}

fn one_server(ctx: &Ctx, one: &str, other: &str) -> Result<bool> {
    let question = format!(
        "{one}, and {other}. Do both addresses lead to the same repository on the same server?"
    );
    yes(ctx, &question, false)
}

fn reports_arrive(
    ctx: &Ctx,
    link: &Link,
    machine: &str,
    (own, there): (&Address, &Address),
    said: &Output,
) -> Result<bool> {
    let mut pushes = Vec::new();
    for url in pushes_there(said) {
        if url == there.url {
            return Ok(true);
        }
        let settings = link.query(&server_probe(ctx, &url))?;
        if !settings.ok() {
            return Ok(no_answer(machine));
        }
        pushes.push(Address::there(&url, &settings));
    }
    let Some(stray) = elsewhere(&pushes, &[own, there]) else {
        return Ok(true);
    };
    let push = format!("{machine} pushes to {}", stray.shown());
    if one_server(ctx, &push, &format!("this Mac follows {}", own.shown()))? {
        return Ok(true);
    }
    ui::mark(
        Mark::Fail,
        &format!("{machine} still pushes to that address, so its reports and answers do not arrive here; nothing was changed there"),
    );
    tell_move(ctx, machine, &own.url, said);
    Ok(false)
}

fn requests_arrive(
    ctx: &Ctx,
    machine: &str,
    (own, there): (&Address, Option<&Address>),
) -> Result<bool> {
    let pushes = pushes_here(ctx);
    let known: Vec<&Address> = there.into_iter().chain([own]).collect();
    let Some(stray) = elsewhere(&pushes, &known) else {
        return Ok(true);
    };
    let push = format!("This Mac pushes to {}", stray.shown());
    let follows = match there {
        Some(there) => format!("{machine} follows {}", there.shown()),
        None => format!("it follows {}", own.shown()),
    };
    if one_server(ctx, &push, &follows)? {
        return Ok(true);
    }
    ui::mark(
        Mark::Fail,
        &format!("requests from this Mac do not arrive on {machine} while this Mac pushes to that address; nothing was changed on {machine}"),
    );
    ui::mark(
        Mark::Step,
        &format!("This command makes this Mac push to the address it follows. Run it here, then run `heimr fleet add {}` again:", quoted_names(&[machine])),
    );
    ui::line(&command_line(&push_command_here(ctx)));
    Ok(false)
}

fn tell_move(ctx: &Ctx, machine: &str, own: &str, said: &Output) {
    let address = portable_url(ctx, own);
    ui::mark(
        Mark::Step,
        &format!("This command moves {machine} to the address of this Mac. Run it there, then run `heimr fleet add {}` here again:", quoted_names(&[machine])),
    );
    ui::line(&command_line(&move_command(
        said,
        &agent::without_login(&address),
    )));
    ui::note("git fetch there may ask about the host key of the Git host, and it may end with a refused login, because the agent has a key of its own");
    ui::note(&format!(
        "if {machine} has the newer address, run git remote set-url on this Mac instead"
    ));
}

pub const NAME_PROBE: &str = "scutil --get ComputerName";

pub fn host_name(machine: &str) -> String {
    let mut out = String::new();
    for c in machine.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if !(c == '-' && (out.is_empty() || out.ends_with('-'))) {
            out.push(c);
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "mac".to_string()
    } else {
        out
    }
}

fn renamed_target(target: &str, host: &str) -> String {
    let (user, at) = match target.rsplit_once('@') {
        Some((u, h)) => (format!("{u}@"), h),
        None => (String::new(), target),
    };
    if at.ends_with(".local") && at != format!("{host}.local") {
        format!("{user}{host}.local")
    } else {
        target.to_string()
    }
}

const MEET_TRIES: usize = 3;

fn meet(ctx: &Ctx, machine: &str, target: &str) -> Result<()> {
    ui::note(&format!(
        "SSH does not know the host key of {target} yet and may ask whether to trust it"
    ));
    for attempt in 0..MEET_TRIES {
        ctx.sys.pause(REPORT_PAUSE_MS);
        let code = ctx.sys.run_inherit(
            "ssh",
            &[
                "-o",
                "ConnectTimeout=10",
                "-o",
                "StrictHostKeyChecking=ask",
                target,
                "--",
                "true",
            ],
        )?;
        if code == 0 {
            return Ok(());
        }
        if attempt + 1 == MEET_TRIES {
            ui::warn(&format!(
                "{target} did not answer, so the fleet commands do not reach {machine} until `ssh {target}` in a terminal has accepted its host key"
            ));
        }
    }
    Ok(())
}

fn name_there(ctx: &Ctx, link: &Link, machine: &str, target: &str) -> Result<String> {
    let answer = link.query(NAME_PROBE)?;
    let name = answer.stdout_str().trim().to_string();
    if !answer.ok() || name.is_empty() || name == machine {
        return Ok(target.to_string());
    }
    let host = host_name(machine);
    let question = format!(
        "{machine} has the name {name:?}. Rename it to {machine}, with {host} as its name on the network? sudo asks for the password on {machine}"
    );
    if !yes(ctx, &question, true)? {
        ui::note(&format!("heimr on {machine} still knows it as {machine}, because the agent is started with --machine"));
        return Ok(target.to_string());
    }
    let script = format!(
        "scutil --set ComputerName {} && scutil --set LocalHostName {} && scutil --set HostName {}",
        shell_quote(machine),
        shell_quote(&host),
        shell_quote(&host)
    );
    let code = link.session(&format!("sudo sh -c {}", shell_quote(&script)))?;
    if code != 0 {
        let now = link
            .query(NAME_PROBE)
            .ok()
            .filter(|a| a.ok())
            .map(|a| a.stdout_str().trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or(name);
        ui::mark(
            Mark::Fail,
            &format!("the rename on {machine} ended with exit {code}; it has the name {now:?}"),
        );
        return Ok(target.to_string());
    }
    ui::mark(
        Mark::Ok,
        &format!("{machine} is now called {machine}, and {host} on the network"),
    );
    let renamed = renamed_target(target, &host);
    if renamed != target {
        ui::note(&format!(
            "{target} no longer answers after the rename, so heimr saves {renamed} as the new SSH address"
        ));
        meet(ctx, machine, &renamed)?;
    }
    Ok(renamed)
}

fn setup_args(plan: &Plan) -> String {
    let mut args = format!(
        "remote setup --key {} --mode {} --driven",
        shell_quote(&plan.signer.line),
        plan.mode.name()
    );
    if let Some(agreed) = &plan.agreed {
        args.push_str(&format!(" --agreed {agreed}"));
    }
    if plan.background {
        args.push_str(" --background");
    }
    args
}

fn tell_earlier_key(ctx: &Ctx, machine: &str, earlier: &remote::Key) {
    let host = super::deploy_keys(ctx);
    let mut title = earlier.comment.clone();
    if let Some(keys) = host.as_ref().filter(|keys| keys.reads()) {
        match keys.find(earlier) {
            Ok(None) => return,
            Ok(Some(found)) if !found.title.is_empty() => title = found.title,
            _ => {}
        }
    }
    let place = super::deploy_key_place(ctx);
    ui::warn(&format!(
        "{machine} came with a new deploy key; the one it had before, {title:?} with the fingerprint {}, can still read and write the repository until it is deleted {}; check first whether another Mac still uses it, for example one to which the files of {machine} were copied",
        remote::fingerprint(earlier),
        place.words
    ));
    place.tell_doubt();
}

fn note_deploy_key(ctx: &Ctx, machine: &str, line: &str) -> Result<()> {
    if let Some(earlier) = remote::leaving::remember_deploy_key(ctx, machine, line)? {
        tell_earlier_key(ctx, machine, &earlier);
    }
    Ok(())
}

fn offer_there(ctx: &Ctx, plan: &Plan, machine: &str, link: &Link) -> Result<i32> {
    let ended = link.session(&there(ctx, machine, &setup_args(plan)));
    if !matches!(ended, Ok(2)) {
        plan.offered.set(true);
    }
    ended
}

fn through(ctx: &Ctx, plan: &Plan, machine: &str, link: &Link) -> Result<Outcome> {
    let Some(ready) = prepared_there(ctx, link, machine, plan.web.as_deref())? else {
        return Ok(Outcome::Failed);
    };
    link.saw(ctx, machine, &ready);
    let mut reached = access_of(Some(&ready), machine);
    if !ready.pushes {
        let check = || -> Result<Access> {
            let answer = ask_there(ctx, link, machine)?;
            let prepared = match &answer {
                There::Ready(p) => Some(p),
                _ => None,
            };
            Ok(access_of(prepared, machine))
        };
        let wanted = (machine, &ready, plan.web.as_deref());
        reached = give_access(ctx, link, wanted, &check)?;
    }
    let mut waiting = None;
    match offer_there(ctx, plan, machine, link)? {
        0 => {}
        2 => return Ok(Outcome::Declined),
        super::here::HELD_BACK => waiting = Some(format!(
            "the agent on {machine} applies nothing until a signed commit it may take arrives; heimr remote setup there showed the reason"
        )),
        super::here::NO_SESSION => waiting = Some(format!(
            "no agent runs on {machine} yet; if no user is logged in there, `{}` runs it without a login; if another account is logged in, it starts once that account or this one logs in",
            named_command("heimr fleet add", &[machine], " --background")
        )),
        super::here::NO_BACKGROUND => waiting = Some(format!(
            "remote control is set up on {machine}, but the background agent there is not installed; heimr agent install --background on {machine} tries that step again"
        )),
        code => {
            ui::mark(
                Mark::Fail,
                &format!("heimr remote setup on {machine} ended with exit {code}"),
            );
            return Ok(Outcome::Failed);
        }
    }
    pin_reports(ctx, machine, &print_of(&ready.report_key))?;
    note_deploy_key(ctx, machine, &ready.git_key)?;
    if plan.direct {
        allow_direct(ctx, machine, link)?;
    }
    if !reached.pushes {
        ui::warn(&format!(
            "the agent on {machine} {}; once its deploy key {}, heimr doctor --remote on {machine} confirms it",
            reached.without_push(),
            if reached.reaches { "may write" } else { "is added" }
        ));
        return Ok(Outcome::Waiting);
    }
    if let Some(why) = waiting {
        ui::warn(&why);
        return Ok(Outcome::Waiting);
    }
    Ok(Outcome::Ready)
}

fn allow_direct(ctx: &Ctx, machine: &str, link: &Link) -> Result<()> {
    let line = remote::direct::public_key(ctx)?;
    let args = format!("remote direct on --key {}", shell_quote(&line));
    let code = link.session(&there(ctx, machine, &args))?;
    if code == 0 {
        let text = format!("{machine} takes direct requests from this Mac");
        ui::mark(Mark::Ok, &text);
    } else {
        ui::warn(&format!(
            "{machine} takes no direct requests, because heimr remote direct on ended there with exit {code}; requests through the repository work without it"
        ));
    }
    Ok(())
}

fn direct_comes_later(ctx: &Ctx, machine: &str) -> Result<()> {
    let line = remote::direct::public_key(ctx)?;
    ui::note(&format!(
        "--direct needs SSH; once {machine} is reachable, this command there allows it:"
    ));
    let on = format!("heimr remote direct on --key {}", shell_quote(&line));
    ui::line(&command_line(&on));
    Ok(())
}

fn by_hand(ctx: &Ctx, plan: &Plan, machine: &str) -> Result<Outcome> {
    if !own_requests_leave(ctx, machine)? {
        return Ok(Outcome::Failed);
    }
    if plan.direct {
        direct_comes_later(ctx, machine)?;
    }
    let before = remote::report_commit(ctx, machine).ok();
    let print = print_of(&plan.signer.line);
    let web = web_for_offer(ctx, plan.web.as_deref(), machine)?;
    plan.offered.set(true);
    let offered = publish_offer(ctx, &plan.signer, web.as_deref());
    let copied = copy(ctx, &plan.signer.line);
    let mut chosen = format!(" --mode {}", plan.mode.name());
    if plan.background {
        chosen.push_str(" --background");
    }
    ui::mark(
        Mark::Step,
        &format!("{machine} is set up on that Mac. Run this there:"),
    );
    match offered {
        Ok(()) => {
            ui::line(&command_line(&format!("heimr remote setup{chosen}")));
            ui::explain(
                Mark::Step,
                &format!(
                    "It finds this Mac's key in the repository and asks for the first {CODE_LENGTH} characters of its fingerprint, {}. The whole fingerprint is {print}.",
                    code_of(&print)
                ),
            );
        }
        Err(e) => {
            ui::warn(&format!(
                "the key did not reach the repository ({e:#}), so the command below carries it"
            ));
            let web = web_for_command(ctx, web)
                .map(|w| format!(" --web {}", shell_quote(&w)))
                .unwrap_or_default();
            ui::line(&command_line(&format!(
                "heimr remote setup --key {}{chosen}{web}",
                shell_quote(&plan.signer.line)
            )));
        }
    }
    if copied {
        ui::explain(
            Mark::Step,
            "The key line is on the clipboard; heimr remote setup --key takes it without the repository.",
        );
    }
    let question = format!("Return when {machine} is done; s if that comes later");
    let answer = ctx.sys.ask(&question, "")?;
    if skips(answer.as_deref()) {
        ui::note(&format!(
            "when it is done, `heimr fleet trust {}` compares the key its reports are signed with",
            quoted_names(&[machine])
        ));
        return Ok(Outcome::Waiting);
    }
    finish_by_hand(ctx, machine, before)
}

fn finish_by_hand(ctx: &Ctx, machine: &str, before: Option<Option<String>>) -> Result<Outcome> {
    let earlier = before.as_ref().and_then(Option::as_deref);
    let report = waited_report(ctx, machine, earlier);
    let commit = report.as_ref().map(|report| report.commit.as_str());
    let may_be_old = commit.is_some() && (before.is_none() || commit == earlier);
    if may_be_old && !on_the_same_server_by_hand(ctx, machine)? {
        return Ok(Outcome::Failed);
    }
    Ok(if trust_report(ctx, machine, report)? {
        Outcome::Ready
    } else {
        Outcome::Waiting
    })
}

fn on_the_same_server_by_hand(ctx: &Ctx, machine: &str) -> Result<bool> {
    let own = resolved_url(ctx).unwrap_or_else(|| remote::remote_name(ctx));
    ui::note(&format!(
        "the report from {machine} may be older than this step, so it does not show which server {machine} follows now; git remote -v in the repository folder there does; heimr asks even when nothing is wrong, because an agent sends an unchanged report again only after six hours"
    ));
    let question = format!(
        "This Mac follows {}. Does {machine} follow the same repository on the same server?",
        Address::here(ctx, &own).shown()
    );
    if yes(ctx, &question, false)? {
        return Ok(true);
    }
    ui::mark(
        Mark::Fail,
        &format!("requests from this Mac reach {machine} only when both follow the same repository on the same server"),
    );
    tell_move(ctx, machine, &own, &Output::text(0, "", ""));
    Ok(false)
}

fn waited_report(ctx: &Ctx, machine: &str, earlier: Option<&str>) -> Option<SignedReport> {
    let spinner = ui::Spinner::start(&format!("Looking for a report from {machine}"));
    let mut found = None;
    for attempt in 0..REPORT_TRIES {
        match remote::signed_report_of(ctx, machine) {
            Ok(report) => found = report,
            Err(e) => {
                ui::warn(&format!("the reports could not be read: {e:#}"));
                break;
            }
        }
        let still_earlier = |report: &SignedReport| Some(report.commit.as_str()) == earlier;
        if found
            .as_ref()
            .is_some_and(|report| !still_earlier(report) || attempt + 1 == RENEWED_TRIES)
        {
            break;
        }
        if attempt + 1 < REPORT_TRIES {
            ctx.sys.pause(REPORT_PAUSE_MS);
        }
    }
    spinner.stop();
    found
}

fn trust_report(ctx: &Ctx, machine: &str, report: Option<SignedReport>) -> Result<bool> {
    let quoted = quoted_names(&[machine]);
    let Some(print) = report.map(|report| report.print) else {
        ui::note(&format!(
            "no signed report from {machine} yet; its agent publishes one soon after heimr remote setup, and `heimr fleet trust {quoted}` then compares its key"
        ));
        return Ok(false);
    };
    let question = format!(
        "{machine}'s report is signed with {print}. Does {machine} show the same fingerprint?"
    );
    if !yes(ctx, &question, false)? {
        ui::note(&format!(
            "not trusted; heimr remote status on {machine} shows the key it signs with, and `heimr fleet trust {quoted}` compares again"
        ));
        return Ok(false);
    }
    pin_reports(ctx, machine, &print)?;
    Ok(true)
}

fn pin_reports(ctx: &Ctx, machine: &str, print: &str) -> Result<()> {
    remote::pin(ctx, machine, print)?;
    ui::mark(
        Mark::Ok,
        &format!("Reports from {machine} count only when they are signed with {print}"),
    );
    Ok(())
}

pub fn trust(ctx: &Ctx, machine: &str) -> Result<i32> {
    remote::known_machine(ctx, machine)?;
    if !person_here(ctx) {
        ui::failure(&ui::Failure {
            what: "Nothing trusted".into(),
            why: vec![format!(
                "if no fingerprint is given, heimr has to ask whether {machine} shows the same fingerprint as its report; {}",
                ui::no_question()
            )],
            commands: vec![format!(
                "heimr fleet trust {} <fingerprint>",
                quoted_names(&[machine])
            )],
        });
        return Ok(2);
    }
    let report = waited_report(ctx, machine, None);
    if trust_report(ctx, machine, report)? {
        ui::done(Mark::Ok, &format!("Reports from {machine} are trusted."));
        Ok(0)
    } else {
        ui::done(Mark::Skip, "Nothing changed.");
        Ok(2)
    }
}
