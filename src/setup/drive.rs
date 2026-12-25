use super::copy::{self, own_arch, parse_probe, Probe};
use super::forge::{
    clean_web, copy, get_access, portable_url, remote_url, web_for_offer, Access, Need,
};
use super::here::{agreement, Prepared};
use super::keys::signer_for;
use super::offer::{code_of, publish_offer, CODE_LENGTH};
use super::{command_line, mode_for, person_here, print_of, row, yes};
use crate::agent;
use crate::areas::packages;
use crate::config::Config;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::fleet;
use crate::merge::Prefer;
use crate::output::{n, shell_quote};
use crate::remote::{self, Mode, Signer};
use crate::repo;
use crate::select;
use crate::system::Output;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark, PickItem};
use anyhow::{bail, Context, Result};
use std::cell::Cell;
use std::path::PathBuf;

const SIGNED_COMMIT: &str = "Sign commits from here on";
const REPORT_TRIES: usize = 12;
const REPORT_PAUSE_MS: u64 = 5000;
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
}

fn ready_to_sign(ctx: &Ctx) -> Result<()> {
    let name = remote::remote_name(ctx);
    remote::pushed_head(ctx, &name).context(
        "mode manage needs a signed commit at the top of the repository, and it cannot be pushed right now; nothing has changed yet",
    )?;
    let staged = remote::git(ctx, &["diff", "--cached", "--name-only"])?;
    let files = remote::trimmed(&staged);
    if staged.ok() && !files.is_empty() {
        bail!(
            "files are staged in this repository ({}), and the signed commit for mode manage would take them along; commit or unstage them, then run heimr fleet add again. Nothing has changed yet",
            agent::listing(&files.lines().map(String::from).collect::<Vec<_>>())
        );
    }
    Ok(())
}

fn sign_commits_here(ctx: &Ctx, signer: &Signer) -> Result<()> {
    let signed = head_signed_by(ctx, signer)?;
    if !signed {
        ready_to_sign(ctx)?;
    }
    let key = match &signer.file {
        Some(f) => f.clone(),
        None => format!("key::{}", signer.line),
    };
    for (name, value) in [
        ("gpg.format", "ssh"),
        ("user.signingkey", key.as_str()),
        ("commit.gpgsign", "true"),
    ] {
        let set = remote::git(ctx, &["config", "--local", name, value])?;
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
    if signed {
        return push_signed(ctx);
    }
    let question =
        "Mode manage needs a signed commit at the top of the repository. Make one and push it now?";
    if yes(ctx, question, true)? {
        signed_commit(ctx, signer)
    } else {
        ui::note("the other Macs hold back until a signed commit reaches them; heimr commit --push signs the next one");
        Ok(())
    }
}

fn unpushed(ctx: &Ctx) -> Result<usize> {
    let ahead = remote::git(ctx, &["rev-list", "--count", "@{u}..HEAD"])?;
    if !ahead.ok() {
        return Ok(0);
    }
    Ok(ahead.stdout_str().trim().parse().unwrap_or(0))
}

fn push_signed(ctx: &Ctx) -> Result<()> {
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
            ui::note("the other Macs hold back until the signed commit reaches them; git push sends it together with the commits below it");
            return Ok(());
        }
    }
    let pushed = remote::git_net(ctx, &["push", "--quiet", &name, "HEAD"])?;
    if !pushed.ok() {
        bail!(
            "git push to {name} failed: {}",
            remote::first_line(&pushed.stderr)
        );
    }
    ui::mark(
        Mark::Ok,
        "The signed commit at the top of the repository is pushed",
    );
    Ok(())
}

fn head_signed_by(ctx: &Ctx, signer: &Signer) -> Result<bool> {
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
            "HEAD",
        ],
    );
    let _ = ctx.sys.remove(&file);
    Ok(checked?.ok())
}

fn signed_commit(ctx: &Ctx, signer: &Signer) -> Result<()> {
    repo::needs_identity(ctx)?;
    let name = remote::remote_name(ctx);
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
    let pushed = remote::git_net(ctx, &["push", "--quiet", &name, "HEAD"])?;
    if !pushed.ok() {
        bail!(
            "git push to {name} failed: {}",
            remote::first_line(&pushed.stderr)
        );
    }
    ui::mark(Mark::Ok, "The top of the repository is a signed commit");
    Ok(())
}

struct Plan {
    signer: Signer,
    mode: Mode,
    web: Option<String>,
    wrote: Cell<bool>,
    agreed: Option<String>,
    background: bool,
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
    if let Some(given) = &args.web {
        remote::remember_web(ctx, &clean_web(given)?)?;
    }
    if machines.is_empty() {
        ui::done(
            Mark::Skip,
            "No Mac to add, because heimr.toml names no other Mac that still needs setting up. To set one up again, run heimr fleet add <machine>.",
        );
        return Ok(0);
    }
    let Some(signer) = signer_for(ctx, args.key.as_deref())? else {
        return nothing_changed();
    };
    let Some(mode) = mode_for(ctx, args.mode.as_deref(), Mode::Settings)? else {
        return nothing_changed();
    };
    if mode == Mode::Manage {
        sign_commits_here(ctx, &signer)?;
    }
    if !add_new_machine(ctx, &args, &machines)? {
        ui::done(
            Mark::Skip,
            if mode == Mode::Manage {
                "No Mac was added. Git keeps signing the commits in this repository."
            } else {
                "Nothing changed."
            },
        );
        return Ok(2);
    }
    let agreed = one_answer(ctx, &machines, &signer, mode)?;
    let plan = Plan {
        signer,
        mode,
        web: args.web.clone(),
        wrote: Cell::new(false),
        agreed,
        background: args.background,
    };
    let mut outcomes = Vec::new();
    for machine in &machines {
        let outcome = match address_of(ctx, args.ssh.as_deref(), machine)? {
            Some(target) => over_ssh(ctx, &plan, machine, &target)?,
            None => by_hand(ctx, &plan, machine)?,
        };
        outcomes.push((machine.clone(), outcome));
    }
    Ok(conclude(&outcomes, &plan))
}

fn machines_to_add(ctx: &Ctx, args: &AddArgs) -> Result<Option<Vec<String>>> {
    if !args.machines.is_empty() || args.except.is_some() {
        let named = named_machines(ctx, args)?;
        if args.ssh.is_some() && named.len() != 1 {
            bail!("--ssh is the address of one Mac, so name exactly one machine with it");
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
        bail!("--ssh is the address of one Mac, so name exactly one machine with it");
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
        if *machine == ctx.machine {
            bail!("{machine} is this Mac; heimr fleet add sets up the other Macs");
        }
        if !one_new && !ctx.config.root.machine.contains_key(*machine) {
            bail!(
                "{CONFIG_FILE} has no machine {machine}; it knows {}. heimr init on that Mac adds it, and heimr commit --push there publishes it",
                ctx.config.machine_names().join(", ")
            );
        }
    }
    let joined = (!tokens.is_empty()).then(|| tokens.join(","));
    let found = select::resolve(&ctx.config, joined.as_deref(), args.except.as_deref())
        .map_err(anyhow::Error::msg)?
        .unwrap_or_default();
    Ok(found.into_iter().filter(|m| *m != ctx.machine).collect())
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
        .and_then(|d| Config::parse(&d.to_string()).ok());
    fresh.as_ref().unwrap_or(&ctx.config).ssh_for(machine)
}

fn new_section(ctx: &Ctx, machine: &str, args: &AddArgs) -> Result<()> {
    let mut doc = ctx.load_doc()?;
    let table = tomlutil::layer_table_mut(&mut doc, &Layer::Machine(machine.to_string()), true)
        .with_context(|| {
            format!(
                "in {CONFIG_FILE}, heimr cannot open the table {section}",
                section = tomlutil::machine_header(machine)
            )
        })?;
    if !args.profiles.is_empty() {
        let list: toml_edit::Array = args.profiles.iter().map(String::as_str).collect();
        tomlutil::put(table, "profiles", toml_edit::value(list));
    }
    let pattern = args
        .profiles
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
    if let Some(target) = args
        .ssh
        .as_deref()
        .filter(|t| pattern.as_deref() != Some(*t))
    {
        tomlutil::put(table, "ssh", toml_edit::value(target));
    }
    ctx.save_doc(&doc)
}

fn add_new_machine(ctx: &Ctx, args: &AddArgs, machines: &[String]) -> Result<bool> {
    let Some(machine) = machines
        .iter()
        .find(|m| !ctx.config.root.machine.contains_key(*m))
    else {
        return Ok(true);
    };
    if let Some(p) = args
        .profiles
        .iter()
        .find(|p| !ctx.config.root.profile.contains_key(*p))
    {
        bail!("{CONFIG_FILE} has no profile {p}, so {machine} cannot use it");
    }
    let listed = match args.profiles.as_slice() {
        [] => String::new(),
        [one] => format!(" with the profile {one}"),
        many => format!(" with the profiles {}", many.join(", ")),
    };
    let open = repo::uncommitted(ctx);
    if !open.is_empty() {
        bail!(
            "changes to {} are not committed yet, and adding {section} would commit and push them along with it; commit them or set them aside first, then run heimr fleet add again",
            crate::agent::listing(&open), section = tomlutil::machine_header(machine));
    }
    let ahead = unpushed(ctx)?;
    let also = if ahead > 0 {
        format!(
            "; the push also sends {} of this Mac that {} not on {} yet",
            n(ahead, "commit", "commits"),
            if ahead == 1 { "is" } else { "are" },
            remote::remote_name(ctx)
        )
    } else {
        String::new()
    };
    let question = format!("{machine} is not in {CONFIG_FILE} yet. Add {section}{listed}, commit it and push it, so that {machine} finds its section{also}?", section = tomlutil::machine_header(machine));
    if !yes(ctx, &question, true)? {
        return Ok(false);
    }
    new_section(ctx, machine, args)?;
    let fresh = Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(ctx.machine.clone()),
        Some(ctx.state_path.clone()),
    )?;
    let code = repo::commit(
        &fresh,
        Some(&format!("Add machine {machine}")),
        true,
        Prefer::Neither,
    )?;
    if code != 0 {
        bail!(
            "{section} is in {CONFIG_FILE}, but the commit and push did not go through",
            section = tomlutil::machine_header(machine)
        );
    }
    Ok(true)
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
    Ok(if answer == "n" { String::new() } else { answer })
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
}

impl<'a> Link<'a> {
    fn open(ctx: &'a Ctx<'a>, target: &str) -> Result<Option<Link<'a>>> {
        fleet::check_target(target).map_err(anyhow::Error::msg)?;
        let dir = control_dir(ctx)?;
        let socket = dir.join("s").to_string_lossy().into_owned();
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

fn in_a_shell_there(command: &str) -> String {
    let inner = format!(
        "PATH=\"{}:$PATH\"; export PATH; {command}",
        fleet::REMOTE_PATH
    );
    format!("sh -lc {}", shell_quote(&inner))
}

fn clone_there(machine: &str, url: &str, ssh: &str) -> String {
    let with = if ssh.is_empty() {
        String::new()
    } else {
        format!("GIT_SSH_COMMAND={} ", shell_quote(ssh))
    };
    in_a_shell_there(&format!(
        "{with}heimr --machine {} init {}",
        shell_quote(machine),
        shell_quote(url)
    ))
}

fn install_command(ctx: &Ctx) -> Option<String> {
    let me = packages::cargo_installs(ctx.sys)
        .into_iter()
        .find(|i| i.name == "heimr");
    match me.map(|m| m.source) {
        Some(packages::CargoSource::Git { url, reference, .. }) => {
            let pinned = reference
                .filter(|(kind, _)| matches!(kind.as_str(), "tag" | "branch" | "rev"))
                .map(|(kind, value)| format!(" --{kind} {}", shell_quote(&value)))
                .unwrap_or_default();
            Some(format!(
                "CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git {}{pinned} --locked heimr",
                shell_quote(&portable_url(ctx, &url))
            ))
        }
        _ => packages::installer_command().filter(|_| packages::from_installer(ctx.sys)),
    }
}

enum There {
    Ready(Prepared),
    Missing,
    Old,
    NoRepo,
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
    for _ in 0..4 {
        let went_on = match ask_there(ctx, link, machine)? {
            There::Ready(prepared) => return Ok(Some(prepared)),
            There::Missing => bring_heimr(ctx, link, machine)?,
            There::Old => renew_heimr(ctx, link, machine)?,
            There::NoRepo => clone_repo_there(ctx, link, machine, web)?,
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
    let Some(command) = install_command(ctx) else {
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
    let plain = without_login(&url);
    if plain != url {
        ui::note(&format!(
            "the address of the repository carries a login, which stays on this Mac; {machine} clones {plain} with its own"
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
    if !cloned {
        ui::note(&format!(
            "the clone needs a key on {machine} that the Git host accepts, or a repository address that {machine} can read without a key; once {machine} has its clone, run heimr fleet add {} again",
            shell_quote(machine)
        ));
    }
    Ok(cloned)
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
        &format!("{machine} has no Command Line Tools, and Git needs them for the clone. Run heimr bootstrap there now? It installs them and Homebrew; sudo asks for your password on {machine}"),
        &in_a_shell_there("heimr bootstrap"),
    )?;
    if !ready {
        ui::note(&format!(
            "the clone needs the Command Line Tools on {machine}; once heimr bootstrap has installed them there, run heimr fleet add {} again",
            shell_quote(machine)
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
    if !ready.reaches {
        let check = || -> Result<Access> {
            Ok(access_of(
                prepare_for(ctx, link, machine, url).as_ref(),
                machine,
            ))
        };
        let need = Need {
            machine,
            line: &ready.git_key,
            web,
        };
        get_access(ctx, &need, &check)?;
    }
    Ok(asking)
}

fn without_login(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    if !matches!(scheme, "http" | "https") {
        return url.to_string();
    }
    let (authority, path) = match rest.find('/') {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    match authority.rsplit_once('@') {
        Some((_, host)) => format!("{scheme}://{host}{path}"),
        None => url.to_string(),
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
    let target = name_there(ctx, &link, machine, target)?;
    if known_address(ctx, machine).as_deref() != Some(target.as_str()) {
        remember_address(ctx, machine, &target)?;
        plan.wrote.set(true);
    }
    through(ctx, plan, machine, &link)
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

fn name_there(ctx: &Ctx, link: &Link, machine: &str, target: &str) -> Result<String> {
    let answer = link.query(NAME_PROBE)?;
    let name = answer.stdout_str().trim().to_string();
    if !answer.ok() || name.is_empty() || name == machine {
        return Ok(target.to_string());
    }
    let host = host_name(machine);
    let question = format!(
        "{machine} calls itself {name:?}. Name it {machine} there, with {host} on the network? sudo asks for your password on {machine}"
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
            &format!("the rename on {machine} ended with exit {code}; it calls itself {now:?}"),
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

fn through(ctx: &Ctx, plan: &Plan, machine: &str, link: &Link) -> Result<Outcome> {
    let Some(ready) = prepared_there(ctx, link, machine, plan.web.as_deref())? else {
        return Ok(Outcome::Failed);
    };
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
        let need = Need {
            machine,
            line: &ready.git_key,
            web: plan.web.as_deref(),
        };
        reached = get_access(ctx, &need, &check)?;
    }
    let mut waiting = false;
    match link.session(&there(ctx, machine, &setup_args(plan)))? {
        0 => {}
        2 => return Ok(Outcome::Declined),
        super::here::HELD_BACK => waiting = true,
        code => {
            ui::mark(
                Mark::Fail,
                &format!("heimr remote setup on {machine} ended with exit {code}"),
            );
            return Ok(Outcome::Failed);
        }
    }
    pin_reports(ctx, machine, &print_of(&ready.report_key))?;
    if !reached.pushes {
        ui::warn(&format!(
            "the agent on {machine} cannot push to the repository yet ({}), so it neither sees requests nor answers them; once its deploy key is added, heimr doctor --remote on {machine} confirms it",
            if reached.why.is_empty() { "no reason given" } else { reached.why.as_str() }
        ));
        return Ok(Outcome::Waiting);
    }
    if waiting {
        ui::warn(&format!(
            "the agent on {machine} holds back until a signed commit it may take arrives; heimr remote setup there said why"
        ));
        return Ok(Outcome::Waiting);
    }
    Ok(Outcome::Ready)
}

fn by_hand(ctx: &Ctx, plan: &Plan, machine: &str) -> Result<Outcome> {
    let print = print_of(&plan.signer.line);
    let web = web_for_offer(ctx, plan.web.as_deref())?;
    let offered = publish_offer(ctx, &plan.signer, web.as_deref());
    let copied = copy(ctx, &plan.signer.line);
    ui::mark(
        Mark::Step,
        &format!("{machine} is set up on that Mac. Run this there:"),
    );
    match offered {
        Ok(()) => {
            ui::line(&command_line("heimr remote setup"));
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
            ui::line(&command_line(&format!(
                "heimr remote setup --key {}",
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
    if answer.is_none() || answer.as_deref() == Some("s") {
        ui::note(&format!(
            "when it is done, heimr fleet trust {} compares the key its reports are signed with",
            shell_quote(machine)
        ));
        return Ok(Outcome::Waiting);
    }
    Ok(if trust_from_report(ctx, machine)? {
        Outcome::Ready
    } else {
        Outcome::Waiting
    })
}

fn waited_print(ctx: &Ctx, machine: &str) -> Option<String> {
    let spinner = ui::Spinner::start(&format!("Looking for a report from {machine}"));
    let mut found = None;
    for attempt in 0..REPORT_TRIES {
        match remote::report_print(ctx, machine) {
            Ok(print) => found = print,
            Err(e) => {
                ui::warn(&format!("the reports could not be read: {e:#}"));
                break;
            }
        }
        if found.is_some() {
            break;
        }
        if attempt + 1 < REPORT_TRIES {
            ctx.sys.pause(REPORT_PAUSE_MS);
        }
    }
    spinner.stop();
    found
}

fn trust_from_report(ctx: &Ctx, machine: &str) -> Result<bool> {
    let quoted = shell_quote(machine);
    let Some(print) = waited_print(ctx, machine) else {
        ui::note(&format!(
            "no signed report from {machine} yet; its agent publishes one soon after heimr remote setup, and heimr fleet trust {quoted} then compares its key"
        ));
        return Ok(false);
    };
    let question = format!(
        "{machine}'s report is signed with {print}. Does {machine} show the same fingerprint?"
    );
    if !yes(ctx, &question, false)? {
        ui::note(&format!(
            "not trusted; heimr remote status on {machine} shows the key it signs with, and heimr fleet trust {quoted} compares again"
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
                "without a fingerprint, heimr has to ask you to compare the key; {}",
                ui::no_question()
            )],
            commands: vec![format!(
                "heimr fleet trust {} <fingerprint>",
                shell_quote(machine)
            )],
        });
        return Ok(2);
    }
    if trust_from_report(ctx, machine)? {
        ui::done(Mark::Ok, &format!("Reports from {machine} are trusted."));
        Ok(0)
    } else {
        ui::done(Mark::Skip, "Nothing changed.");
        Ok(2)
    }
}
