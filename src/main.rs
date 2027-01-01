#![warn(clippy::too_many_lines, clippy::fn_params_excessive_bools)]

use anyhow::Result;
use clap::{Parser, Subcommand};
use heimr::areas::services::ServiceKind;
use heimr::areas::system::NewShell;
use heimr::default_app_commands;
use heimr::model::DockSide;
use heimr::search::{self, Kind};
use heimr::service_commands::{self, Verb};
use heimr::system::RealSystem;
use heimr::{
    agent, bootstrap, casks, commands, ctx::Ctx, doctor, edit, fleet, hook, machines, record,
    remote, repo, setup, state::State, trusted_keys,
};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SHORT_WAIT: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(
    name = "heimr",
    version,
    about = "Synchronize Macs with a Git repository in both directions.",
    long_about = "heimr keeps a Mac in sync with a Git repository that describes its packages, services, default apps, preference keys, apps, appearance, menu bar, Terminal, Dock, wallpaper, dotfiles, Touch ID for sudo, the settings for running without a display and system values such as the computer name, the firewall and the time zone. It compares three values per entry (repo, Mac and last-synced value), applies the repo to the Mac and captures the Mac into the repo. heimr fleet asks other Macs to run plan, apply, upgrade or doctor."
)]
struct Cli {
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        help = "Repository with heimr.toml (default: HEIMR_REPO, then the current directory if it has one, then ~/.config/heimr/repo)"
    )]
    repo: Option<PathBuf>,
    #[arg(
        long,
        global = true,
        value_name = "NAME",
        help = "Repository by the name heimr projects add gave it, instead of --repo; projects, init, bootstrap and login-items take none"
    )]
    project: Option<String>,
    #[arg(
        long,
        global = true,
        value_name = "NAME",
        help = "Act as this machine (default: HEIMR_MACHINE, then the computer name)"
    )]
    machine: Option<String>,
    #[arg(
        long,
        global = true,
        value_name = "FILE",
        help = "Local last-synced state file (default: HEIMR_STATE, then under ~/Library/Application Support/heimr)"
    )]
    state: Option<PathBuf>,
    #[arg(
        long,
        global = true,
        help = "Machine-readable output, for status, plan, login-items, services list, default-app list, machine list, profile list, fleet status, fleet plan and fleet doctor"
    )]
    json: bool,
    #[arg(
        long,
        global = true,
        value_name = "WHEN",
        value_parser = ["auto", "always", "never"],
        help = "When to use color; auto follows NO_COLOR and whether the output is a terminal"
    )]
    color: Option<String>,
    #[arg(
        long,
        global = true,
        help = "Turn color off, the same as --color never"
    )]
    no_color: bool,
    #[arg(
        short,
        long,
        global = true,
        help = "Only warnings and errors, and no questions"
    )]
    quiet: bool,
    #[arg(long, global = true, help = "Never shorten a value to fit the line")]
    wide: bool,
    #[arg(
        short,
        long,
        global = true,
        help = "Show every command heimr runs and the lines brew, mas, cargo and rustup print as they come"
    )]
    verbose: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

fn early_flags(args: &[String]) -> (heimr::ui::Choice, heimr::ui::Flags) {
    use heimr::ui::Choice;
    let mut choice = Choice::Auto;
    let mut flags = heimr::ui::Flags::default();
    let mut words = args.iter().skip(1).peekable();
    while let Some(w) = words.next() {
        match w.as_str() {
            "--" => break,
            "--no-color" => choice = Choice::Never,
            "-q" | "--quiet" => flags.quiet = true,
            "--wide" => flags.wide = true,
            "-v" | "--verbose" => flags.verbose = true,
            "--color" => match words.next().map(String::as_str) {
                Some("always") => choice = Choice::Always,
                Some("never") => choice = Choice::Never,
                Some("auto") => choice = Choice::Auto,
                _ => {}
            },
            "--color=always" => choice = Choice::Always,
            "--color=never" => choice = Choice::Never,
            "--color=auto" => choice = Choice::Auto,
            _ => {}
        }
    }
    (choice, flags)
}

fn early_prefix(args: &[String]) -> String {
    let mut found: [Option<String>; 4] = Default::default();
    let mut words = args.iter().skip(1);
    while let Some(w) = words.next().filter(|w| *w != "--") {
        for (name, value) in REPEATED.iter().zip(&mut found) {
            match w.strip_prefix(name) {
                Some("") => *value = words.next().cloned(),
                Some(rest) if rest.starts_with('=') => *value = Some(rest[1..].to_string()),
                _ => continue,
            }
            break;
        }
    }
    prefix(&found)
}

fn clap_exit(e: clap::Error, args: &[String]) -> i32 {
    use clap::error::ErrorKind;
    use clap::CommandFactory;
    let mut root = Cli::command();
    root.build();
    let (cmd, path) = heimr::help::find(&root, args);
    match e.kind() {
        ErrorKind::DisplayHelp => {
            print!("{}", heimr::help::render(cmd, &path));
            0
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            eprint!("{}", heimr::help::render(cmd, &path));
            2
        }
        ErrorKind::DisplayVersion => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            0
        }
        ErrorKind::MissingRequiredArgument => {
            missing_argument(&e.to_string(), &command_base(&path))
        }
        ErrorKind::UnknownArgument => unknown_argument(&e.to_string(), &root, args),
        _ => wrong_usage(&e.to_string(), &command_base(&path)),
    }
}

fn unknown_argument(text: &str, root: &clap::Command, args: &[String]) -> i32 {
    let option = text
        .lines()
        .next()
        .and_then(|l| l.split('\'').nth(1))
        .filter(|o| o.starts_with('-') && o.len() > 1);
    let Some(option) = option else {
        let (_, path) = heimr::help::find(root, args);
        return wrong_usage(text, &command_base(&path));
    };
    let place = heimr::help::place_of(root, args, option);
    let Some((command, words)) = heimr::help::moved_behind(root, args) else {
        return wrong_usage(text, &command_base(&place));
    };
    let words: Vec<String> = words
        .iter()
        .map(|w| heimr::output::shell_quote(w))
        .collect();
    heimr::ui::failure(&heimr::ui::Failure {
        what: format!("{option} has to follow {command}"),
        why: Vec::new(),
        commands: vec![format!("heimr {}", words.join(" "))],
    });
    2
}

fn command_base(path: &[String]) -> String {
    if path.is_empty() {
        "heimr".to_string()
    } else {
        format!("heimr {}", path.join(" "))
    }
}

fn missing_argument(text: &str, base: &str) -> i32 {
    let missing: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("  ") && !l.trim().is_empty())
        .map(str::trim)
        .collect();
    let usage = text
        .lines()
        .find_map(|l| l.strip_prefix("Usage: "))
        .unwrap_or("")
        .to_string();
    heimr::ui::failure(&heimr::ui::Failure {
        what: format!("{base} is missing {}", missing.join(" ")),
        why: if usage.is_empty() {
            Vec::new()
        } else {
            vec![format!("Usage: {usage}")]
        },
        commands: vec![format!("{base} --help")],
    });
    2
}

fn wrong_usage(text: &str, base: &str) -> i32 {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let what = lines
        .next()
        .unwrap_or("wrong usage")
        .trim_start_matches("error:")
        .trim()
        .to_string();
    let why: Vec<String> = lines
        .filter(|l| !l.starts_with("Usage:") && !l.starts_with("For more information"))
        .map(|l| {
            let l = l.trim();
            if let Some(near) = l
                .strip_prefix("tip: a similar argument exists: '")
                .and_then(|r| r.strip_suffix('\''))
            {
                return format!("a similar option is {near}");
            }
            match l.strip_prefix("tip: to pass '") {
                Some(rest) => format!(
                    "a value that starts with - has to follow --, as in {}",
                    rest.split_once("' as a value, use '")
                        .map(|(_, how)| how.trim_end_matches('\''))
                        .unwrap_or(rest)
                ),
                None => l.to_string(),
            }
        })
        .collect();
    let what = match what
        .strip_prefix("unexpected argument '")
        .and_then(|r| r.strip_suffix("' found"))
    {
        Some(arg) if arg.starts_with('-') => format!("{base} has no option {arg}"),
        Some(arg) => format!("{base} takes no argument {arg:?} here"),
        None => what,
    };
    let mut commands = Vec::new();
    for l in &why {
        if let Some(rest) = l.split("similar subcommand exists: '").nth(1) {
            if let Some(name) = rest.split('\'').next() {
                commands.push(format!("{base} {name}"));
            }
        }
    }
    commands.push(format!("{base} --help"));
    heimr::ui::failure(&heimr::ui::Failure {
        what,
        why,
        commands,
    });
    2
}

const AREA_HELP: &str =
    "One of files, sudo, packages, services, default_apps, defaults, apps, appearance, menubar, terminal, dock, wallpaper, headless, system; any other word is taken as the filter";
const FILTER_HELP: &str = "An entry id, the domain or folder that holds it, a word or phrase from its label, or a package name";
const MODE_HELP: &str = "read: plan and doctor; settings: also apply settings; manage: also packages, services, default apps for mail and links, files, Terminal and upgrade, at signed commits";
const KIND_HELP: &str = "browser, mail, an extension such as .md, a scheme such as ssh: or a type such as public.plain-text";
const TO_HELP: &str = "Layer to write to: here, shared, profile:<name> or machine:<name>";
const REMOVE_FROM_HELP: &str = "Remove it from this layer only: here, shared, profile:<name> or machine:<name> (default: every layer this Mac uses)";
const PREFER_HELP: &str =
    "Which side wins when the same value changed here and on the remote: remote, or local for this Mac";
const APPLY_AREAS_HELP: &str = "Only these areas for apply, e.g. defaults,dock";
const FOR_HELP: &str = "Switch off automatically after this long, e.g. 2h or 7d";
const POLL_HELP: &str =
    "Interval between checks for requests, at least 30; with 0, every run of the agent checks (default: 60)";
const WEB_HELP: &str = "Web address of the Git host, for the page on which deploy keys are added; the token for the Git host may also be sent there";

fn area_filter(area: Option<String>, filter: Vec<String>) -> (Option<String>, Option<String>) {
    let mut words = filter;
    let area = match area {
        Some(a) if heimr::areas::AreaKind::parse(&a).is_none() => {
            words.insert(0, a);
            None
        }
        other => other,
    };
    let text = words.join(" ");
    (area, Some(text).filter(|t| !t.trim().is_empty()))
}

fn prefer(side: Option<&str>) -> Result<heimr::merge::Prefer> {
    Ok(match side {
        None => heimr::merge::Prefer::Neither,
        Some("remote") => heimr::merge::Prefer::Ours,
        Some("local") => heimr::merge::Prefer::Theirs,
        Some(other) => {
            return Err(heimr::ui::wrong_use(format!(
                "--prefer takes remote or local, and {other:?} is neither"
            )))
        }
    })
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = "Repo, Mac and last-synced value per entry, with a suggestion")]
    Status(StatusArgs),
    #[command(about = "The differing values in full, with the layer of each entry")]
    Diff {
        #[arg(help = AREA_HELP)]
        area: Option<String>,
        #[arg(help = FILTER_HELP)]
        filter: Vec<String>,
    },
    #[command(about = "What apply would run; exit 2 when there is something to do")]
    Plan(PlanArgs),
    #[command(about = "Make the Mac match the repo where the repo changed")]
    Apply(ApplyArgs),
    #[command(about = "Revert what the last apply changed on this Mac")]
    Undo(UndoArgs),
    #[command(about = "Write this Mac's side into the repo where the Mac changed")]
    Capture(CaptureArgs),
    #[command(
        about = "Upgrade outdated packages, extensions, Rust toolchains and heimr itself after a confirmation; the answer p selects individual ones"
    )]
    Upgrade(UpgradeArgs),
    #[command(
        about = "Snapshot every preference domain, wait while a setting is changed, then list the keys that changed"
    )]
    Record(RecordArgs),
    #[command(
        about = "Search Homebrew, the taps on this Mac, user-defined casks and the App Store, with source, publisher, repo and installed state"
    )]
    Search(SearchArgs),
    #[command(about = "Add a package to heimr.toml, sorted, comments kept")]
    Add(AddArgs),
    #[command(about = "Import the packages and services of a Brewfile into heimr.toml")]
    Import(ImportArgs),
    #[command(about = "Remove a package from heimr.toml without uninstalling it")]
    Remove(RemoveArgs),
    #[command(about = "Add a package that was installed intentionally to the ignore list")]
    Ignore(IgnoreArgs),
    #[command(about = "Remove a package from the ignore list")]
    Unignore(UnignoreArgs),
    #[command(about = "Set a preference key in the repo, typed like the value the Mac has")]
    Set(SetArgs),
    #[command(about = "Stop managing a preference key; the Mac keeps its value")]
    Unset(UnsetArgs),
    #[command(about = "Require a preference key to be absent (factory setting)")]
    Reset(ResetArgs),
    #[command(
        about = "Services that start at login: those of Homebrew formulae and user-defined launch agents"
    )]
    Services {
        #[command(subcommand)]
        cmd: ServicesCmd,
    },
    #[command(
        about = "Define in the repo which apps open web pages, mail, links and kinds of files"
    )]
    DefaultApp {
        #[command(subcommand)]
        cmd: DefaultAppCmd,
    },
    #[command(about = "Edit the Dock lists in the repo")]
    Dock {
        #[command(subcommand)]
        cmd: DockCmd,
    },
    #[command(about = "Manage dotfiles from ~")]
    Files {
        #[command(subcommand)]
        cmd: FilesCmd,
    },
    #[command(
        about = "Remove packages that are not in the repo, all or the ones named; preview without --yes"
    )]
    Prune(PruneArgs),
    #[command(
        about = "Write the catalog from heimr.toml to docs/catalog.md, or to the file that [settings] catalog names"
    )]
    Docs {
        #[arg(
            long,
            help = "Only report whether the catalog is up to date (exit 2 when not)"
        )]
        check: bool,
    },
    #[command(
        about = "Find problems in the repo: unknown keys, unknown packages, missing files, paths outside the repo, secrets"
    )]
    Check {
        #[arg(
            long,
            help = "Also check the staged files and load the staged heimr.toml for every machine (used by the pre-commit hook)"
        )]
        staged: bool,
    },
    #[command(about = "How the repo resolves for this machine")]
    Config,
    #[command(about = "The pre-commit hook that runs heimr check --staged in this clone")]
    Hook {
        #[command(subcommand)]
        cmd: HookCmd,
    },
    #[command(about = "Manage user-defined casks, with this repository as a Homebrew tap")]
    Cask {
        #[command(subcommand)]
        cmd: CaskCmd,
    },
    #[command(
        about = "Check the Mac before the first apply: permissions, tools, conflicts, apps installed by hand"
    )]
    Doctor {
        #[arg(
            long,
            help = "Only check whether Homebrew and mas respond the way heimr expects, and how this heimr is updated"
        )]
        interfaces: bool,
        #[arg(
            long,
            conflicts_with = "interfaces",
            help = "Only check remote control: the grant, agent, poll and keys, and whether Git reaches the repository without a prompt"
        )]
        remote: bool,
    },
    #[command(
        about = "Show the apps macOS opens at login and the programs it lets run in the background, after asking for administrator rights"
    )]
    LoginItems,
    #[command(
        about = "Remove heimr from this Mac: the agent, remote control, the Git hook, its notes, logs and keys; settings, packages, dotfiles and the repository remain"
    )]
    Uninstall(UninstallArgs),
    #[command(
        about = "Install Command Line Tools and, except on an Intel Mac, Homebrew, and prepare a key for the Git host"
    )]
    Bootstrap {
        #[arg(
            long,
            value_name = "NAME",
            help = "Create ~/.ssh/<name> for the Git host and print its public key"
        )]
        ssh_key: Option<String>,
        #[arg(long, help = "Do not wait for the Command Line Tools installer")]
        no_wait: bool,
        #[arg(
            short = 'y',
            long,
            help = "Add the line that loads Homebrew to ~/.zprofile without asking"
        )]
        yes: bool,
    },
    #[command(
        about = "Clone a config repository or start one, add this machine, install the hook"
    )]
    Init {
        #[arg(help = "Git URL or local path of the config repository")]
        source: Option<String>,
        #[arg(
            long,
            help = "Start a new repository by writing heimr.toml into a new folder, or into a clone that has none"
        )]
        new: bool,
    },
    #[command(
        about = "Name the repositories from which other Macs are controlled, and select one with --project"
    )]
    Projects {
        #[command(subcommand)]
        cmd: ProjectsCmd,
    },
    #[command(about = "List, add, rename and remove the [machine] sections of heimr.toml")]
    Machine {
        #[command(subcommand)]
        cmd: MachineCmd,
    },
    #[command(about = "List, add, rename and remove profiles, and give them to Macs")]
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    #[command(about = "Fetch, combine this Mac's commits with the new ones, then show the status")]
    Sync {
        #[arg(long, value_name = "SIDE", help = PREFER_HELP)]
        prefer: Option<String>,
        #[arg(
            long,
            help = "Take the new commits and stop, without showing what differs"
        )]
        no_status: bool,
    },
    #[command(
        about = "Run heimr check, refresh the catalog, then git add and commit with a generated message"
    )]
    Commit(CommitArgs),
    #[command(hide = true)]
    MergeDriver {
        base: PathBuf,
        ours: PathBuf,
        theirs: PathBuf,
        #[arg(long)]
        prefer: Option<String>,
        #[arg(long)]
        tally: Option<PathBuf>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        count: Option<String>,
    },
    #[command(about = "Run heimr unattended on a schedule and apply only what this Mac allows")]
    Agent {
        #[command(subcommand)]
        cmd: AgentCmd,
    },
    #[command(
        about = "Control other Macs through signed requests in the repository or over SSH, and read their reports"
    )]
    Fleet {
        #[command(subcommand)]
        cmd: FleetCmd,
    },
    #[command(about = "Let other Macs send requests to this Mac, within a mode chosen here")]
    Remote {
        #[command(subcommand)]
        cmd: RemoteCmd,
    },
    #[command(
        about = "Switch this Mac to running without a display, keyboard and mouse, and back"
    )]
    Headless {
        #[command(subcommand)]
        cmd: HeadlessCmd,
    },
    #[command(about = "Switch Touch ID for sudo on this Mac on or off, here and in the repo")]
    Sudo {
        #[command(subcommand)]
        cmd: SudoCmd,
    },
    #[command(
        about = "The keys that sign heimr's own releases, checked before heimr updates itself"
    )]
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
    },
}

#[derive(clap::Args)]
struct StatusArgs {
    #[arg(help = AREA_HELP)]
    area: Option<String>,
    #[arg(help = FILTER_HELP)]
    filter: Vec<String>,
    #[arg(short, long, help = "Show entries that are in sync as well")]
    all: bool,
    #[arg(
        long,
        conflicts_with = "all",
        help = "Only packages with a newer version, installed and available side by side"
    )]
    outdated: bool,
}

impl StatusArgs {
    fn run(self, ctx: &Ctx, state: &mut State, json: bool) -> Result<i32> {
        let (area, filter) = area_filter(self.area, self.filter);
        if self.outdated {
            return commands::outdated(ctx, state, area.as_deref(), filter.as_deref(), json);
        }
        let options = commands::StatusOptions::default()
            .show_all(self.all)
            .json(json);
        commands::status(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct PlanArgs {
    #[arg(help = AREA_HELP)]
    area: Option<String>,
    #[arg(help = FILTER_HELP)]
    filter: Vec<String>,
    #[arg(
        long,
        help = "Take the repo's side for every difference, as apply --all does: new, conflicting and locally changed entries"
    )]
    all: bool,
}

impl PlanArgs {
    fn run(self, ctx: &Ctx, state: &mut State, json: bool) -> Result<i32> {
        let (area, filter) = area_filter(self.area, self.filter);
        let options = commands::PlanOptions::default().all(self.all).json(json);
        commands::plan(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct ApplyArgs {
    #[arg(help = AREA_HELP)]
    area: Option<String>,
    #[arg(help = FILTER_HELP)]
    filter: Vec<String>,
    #[arg(
        long,
        help = "Take the repo's side for every difference, including local changes"
    )]
    all: bool,
    #[arg(short = 'y', long, help = "Do not ask before writing")]
    yes: bool,
    #[arg(
        long,
        help = "Move an app Homebrew cannot take over to the Trash and install Homebrew's"
    )]
    replace: bool,
    #[arg(
        long,
        help = "Leave apps running whose values changed; they read the new values when reopened"
    )]
    no_quit: bool,
    #[arg(
        long,
        help = "Add a login shell from Homebrew to /etc/shells without asking; with --yes alone it is not added"
    )]
    add_shell: bool,
    #[arg(long, hide = true)]
    password_stdin: bool,
}

fn password_from_stdin() -> Result<String> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

impl ApplyArgs {
    fn run(self, ctx: &mut Ctx, state: &mut State) -> Result<i32> {
        if self.password_stdin {
            ctx.password = Some(password_from_stdin()?);
        }
        let (area, filter) = area_filter(self.area, self.filter);
        ctx.replace = self.replace;
        ctx.new_shell = match (self.add_shell, self.yes) {
            (true, _) => NewShell::Add,
            (false, true) => NewShell::Leave,
            (false, false) => NewShell::Ask,
        };
        ctx.no_quit = self.no_quit;
        let options = commands::ApplyOptions::default()
            .all(self.all)
            .yes(self.yes)
            .for_fleet(is_set(heimr::fleet::FOR_FLEET))
            .name_run(is_set(heimr::fleet::NAME_RUN));
        commands::apply(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct UndoArgs {
    #[arg(help = AREA_HELP)]
    area: Option<String>,
    #[arg(help = FILTER_HELP)]
    filter: Vec<String>,
    #[arg(
        long,
        conflicts_with_all = ["area", "filter", "packages", "yes", "no_quit"],
        help = "List the recorded runs of apply and change nothing"
    )]
    list: bool,
    #[arg(long, help = "Also remove packages that run installed")]
    packages: bool,
    #[arg(short = 'y', long, help = "Do not ask before writing")]
    yes: bool,
    #[arg(
        long,
        help = "Leave apps running whose values changed; they read the old values when reopened"
    )]
    no_quit: bool,
}

impl UndoArgs {
    fn run(self, ctx: &mut Ctx, state: &mut State) -> Result<i32> {
        if self.list {
            return commands::undo_list(ctx);
        }
        let (area, filter) = area_filter(self.area, self.filter);
        ctx.no_quit = self.no_quit;
        let options = commands::UndoOptions::default()
            .packages(self.packages)
            .yes(self.yes)
            .name_run(is_set(heimr::fleet::NAME_RUN));
        commands::undo(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct CaptureArgs {
    #[arg(help = AREA_HELP)]
    area: Option<String>,
    #[arg(help = FILTER_HELP)]
    filter: Vec<String>,
    #[arg(long, help = "Take this Mac's side for every difference")]
    all: bool,
    #[arg(
        long,
        value_name = "LAYER",
        help = "Write into this layer: here (this Mac), shared (all Macs) or profile:<name>"
    )]
    to: Option<String>,
    #[arg(
        long = "move",
        help = "Also move entries that are already in sync into --to"
    )]
    move_in_sync: bool,
    #[arg(
        short = 'y',
        long,
        help = "Write without asking which entries to take or which layer to write them to"
    )]
    yes: bool,
    #[arg(
        long,
        help = "Store the new lines of a file with references without asking, even if a secret could be in there"
    )]
    allow_text: bool,
}

impl CaptureArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let (area, filter) = area_filter(self.area, self.filter);
        let options = commands::CaptureOptions::default()
            .all(self.all)
            .to(self.to.as_deref())
            .move_in_sync(self.move_in_sync)
            .yes(self.yes)
            .allow_text(self.allow_text)
            .asks_first(true);
        commands::capture_to(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct UpgradeArgs {
    #[arg(
        value_name = "NAMES",
        help = "Packages to upgrade, by name or id; a source such as npm means all it has, and none means everything that is behind"
    )]
    names: Vec<String>,
    #[arg(
        long,
        value_name = "NAMES",
        value_delimiter = ',',
        help = "Leave these packages unchanged, comma-separated"
    )]
    except: Vec<String>,
    #[arg(short = 'y', long, help = "Do not ask before upgrading")]
    yes: bool,
    #[arg(long, help = "Leave apps running while Homebrew updates them")]
    no_quit: bool,
}

impl UpgradeArgs {
    fn run(mut self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        if self.names.first().map(String::as_str) == Some("packages") {
            self.names.remove(0);
        }
        let options = commands::UpgradeOptions::default()
            .yes(self.yes)
            .no_quit(self.no_quit);
        commands::upgrade_named(ctx, state, &self.names, &self.except, options)
    }
}

#[derive(clap::Args)]
struct RecordArgs {
    #[arg(
        long,
        value_name = "SECONDS",
        help = "Pause this long instead of waiting for Return"
    )]
    wait: Option<u64>,
    #[arg(long, help = "Only list the changes and do not offer to track them")]
    no_prompt: bool,
    #[arg(long, help = "Watch one domain only")]
    domain: Option<String>,
    #[arg(
        long,
        value_name = "LAYER",
        help = "Layer to write to: here, shared or profile:<name> for one of this Mac's profiles"
    )]
    to: Option<String>,
}

impl RecordArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        record::record(
            ctx,
            self.wait,
            self.no_prompt,
            self.domain.as_deref(),
            self.to.as_deref(),
        )
    }
}

#[derive(clap::Args)]
struct SearchArgs {
    #[arg(value_parser = search_text, help = "Name, app, command or a word of the description")]
    text: String,
    #[arg(
        long,
        help = "Command-line tools and libraries only (Homebrew formulae)"
    )]
    formula: bool,
    #[arg(long, help = "Apps, fonts and whatever else Homebrew ships as a cask")]
    cask: bool,
    #[arg(long, help = "Skip the App Store lookup")]
    offline: bool,
    #[arg(
        long,
        default_value_t = search::USUAL_LIMIT,
        value_parser = search_limit,
        help = "Number of matches to show from Homebrew and from the App Store"
    )]
    limit: usize,
}

fn search_text(text: &str) -> Result<String, String> {
    match text.trim() {
        "" => Err("search needs a word to look for".into()),
        word => Ok(word.to_string()),
    }
}

fn at_least_one(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(0) | Err(_) => Err("takes a number from 1 up".into()),
        Ok(n) => Ok(n),
    }
}

fn search_limit(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(0) | Err(_) => Err("--limit takes a number from 1 up".into()),
        Ok(n) => Ok(n),
    }
}

impl SearchArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        let options = search::SearchOptions {
            kinds: self.kinds(),
            with_mas: !self.formula && !self.cask,
            offline: self.offline,
            limit: self.limit,
        };
        search::search(ctx, &self.text, options)
    }

    fn kinds(&self) -> Vec<Kind> {
        if self.formula == self.cask {
            vec![Kind::Formula, Kind::Cask]
        } else if self.formula {
            vec![Kind::Formula]
        } else {
            vec![Kind::Cask]
        }
    }
}

#[derive(clap::Args)]
struct AddArgs {
    #[arg(help = "Formula, cask, tap or tool name; a user-defined cask in Casks/ is recognized")]
    name: String,
    #[arg(
        long = "type",
        value_name = "KIND",
        help = "formula, cask, tap, vscode, cargo, go, npm or uv, if the index does not determine the type"
    )]
    kind: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        value_parser = clap::value_parser!(u64).range(1..),
        conflicts_with_all = ["kind", "appdir"],
        help = "App Store id; the name becomes the display name"
    )]
    mas: Option<u64>,
    #[arg(long, default_value = "shared", value_name = "LAYER", help = TO_HELP)]
    to: String,
    #[arg(
        long,
        value_name = "DIR",
        help = "Install the cask's app into this folder instead of /Applications"
    )]
    appdir: Option<String>,
}

impl AddArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let options = search::AddOptions::default()
            .kind(self.kind.as_deref())
            .mas_id(self.mas)
            .appdir(self.appdir.as_deref());
        search::add(ctx, state, &self.name, options, &self.to)
    }
}

#[derive(clap::Args)]
struct ImportArgs {
    #[arg(
        value_name = "BREWFILE",
        help = "The file, or - to read what another command pipes into heimr; without it ./Brewfile, ~/.Brewfile or ~/.config/homebrew/Brewfile"
    )]
    file: Option<String>,
    #[arg(long, default_value = "shared", value_name = "LAYER", help = TO_HELP)]
    to: String,
    #[arg(long, short = 'y', help = "Do not ask before writing")]
    yes: bool,
}

impl ImportArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let options = heimr::import::ImportOptions {
            file: self.file.as_deref(),
            to: &self.to,
            yes: self.yes,
        };
        heimr::import::import(ctx, state, options)
    }
}

#[derive(clap::Args)]
struct RemoveArgs {
    #[arg(help = "The package as heimr.toml lists it; an App Store app by name or id")]
    name: String,
    #[arg(
        long = "type",
        value_name = "KIND",
        help = "formula, cask, tap, mas, vscode, cargo, go, npm or uv when the name is listed as more than one"
    )]
    kind: Option<String>,
    #[arg(
        long,
        value_name = "LAYER",
        help = "Take it from this layer only: here, shared, profile:<name> or machine:<name> (default: every layer this Mac uses)"
    )]
    to: Option<String>,
}

impl RemoveArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        heimr::remove::remove(
            ctx,
            state,
            heimr::remove::Removal {
                name: &self.name,
                kind: self.kind.as_deref(),
                to: self.to.as_deref(),
            },
        )
    }
}

#[derive(clap::Args)]
struct IgnoreArgs {
    #[arg(
        required = true,
        value_name = "PACKAGE",
        help = "Packages as heimr status shows them, of any kind; an App Store app by name or id"
    )]
    names: Vec<String>,
    #[arg(long, default_value = "shared", value_name = "LAYER", help = TO_HELP)]
    to: String,
}

#[derive(clap::Args)]
struct UnignoreArgs {
    #[arg(
        required = true,
        value_name = "PACKAGE",
        help = "Packages on the ignore list"
    )]
    names: Vec<String>,
    #[arg(
        long,
        value_name = "LAYER",
        help = "Change this layer only: here, shared, profile:<name> or machine:<name> (default: every layer this Mac uses)"
    )]
    to: Option<String>,
}

#[derive(clap::Args)]
struct SetArgs {
    #[arg(
        help = "Preference domain such as com.apple.dock, or an area: appearance, default_apps, menubar, wallpaper, headless, system, sudo or manage; with --app the app's name, its domain or -"
    )]
    domain: String,
    #[arg(help = "The key, as defaults read shows it, or the name of the setting in the area")]
    key: String,
    #[arg(
        allow_negative_numbers = true,
        help = "The value; heimr types it like the Mac's value unless --type specifies otherwise"
    )]
    value: String,
    #[arg(
        long = "type",
        value_name = "TYPE",
        help = "bool, int, float, string, date, data (Base64), list or dict (both JSON) when the Mac does not have the key yet"
    )]
    kind: Option<String>,
    #[arg(
        long,
        conflicts_with = "app",
        help = "Per-host key, as defaults -currentHost writes it"
    )]
    host: bool,
    #[arg(
        long,
        value_name = "NAME",
        help = "Write under [apps.<name>.values] instead of [defaults]"
    )]
    app: Option<String>,
    #[arg(
        long = "domain",
        value_name = "DOMAIN",
        requires = "app",
        help = "Domain of a new app, when heimr should not read it from the installed one"
    )]
    app_domain: Option<String>,
    #[arg(
        long,
        value_name = "SUM",
        help = "Checksum of the picture behind heimr set wallpaper url"
    )]
    sha256: Option<String>,
    #[arg(long, value_name = "LAYER", help = TO_HELP)]
    to: Option<String>,
}

impl SetArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let setting = edit::Setting::new(&self.domain, &self.key, &self.value)
            .ty(self.kind.as_deref())
            .host(self.host)
            .app(self.app.as_deref())
            .app_domain(self.app_domain.as_deref())
            .sha256(self.sha256.as_deref());
        edit::set(ctx, state, setting, self.to.as_deref())
    }
}

#[derive(clap::Args)]
struct ResetArgs {
    #[arg(help = "Preference domain such as com.apple.dock")]
    domain: String,
    #[arg(help = "The key, as defaults read shows it")]
    key: String,
    #[arg(long, help = "Per-host key, as defaults -currentHost writes it")]
    host: bool,
    #[arg(long, value_name = "LAYER", help = TO_HELP)]
    to: Option<String>,
}

impl ResetArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let what = edit::Unsetting {
            domain: &self.domain,
            key: &self.key,
            host: self.host,
            app: None,
        };
        edit::reset_key(ctx, state, &what, self.to.as_deref())
    }
}

#[derive(clap::Args)]
struct UnsetArgs {
    #[arg(
        help = "Preference domain such as com.apple.dock, or an area; with --app the app's name, its domain or -"
    )]
    domain: String,
    #[arg(help = "The key, as defaults read shows it; only wallpaper works without one")]
    key: Option<String>,
    #[arg(
        long,
        conflicts_with = "app",
        help = "Per-host key, as defaults -currentHost writes it"
    )]
    host: bool,
    #[arg(
        long,
        value_name = "NAME",
        help = "The key is stored under [apps.<name>.values]"
    )]
    app: Option<String>,
    #[arg(
        long,
        value_name = "LAYER",
        help = REMOVE_FROM_HELP
    )]
    to: Option<String>,
}

impl UnsetArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let what = edit::Unsetting {
            domain: &self.domain,
            key: self.key.as_deref().unwrap_or_default(),
            host: self.host,
            app: self.app.as_deref(),
        };
        edit::unset_in(ctx, state, what, self.to.as_deref())
    }
}

#[derive(clap::Args)]
struct PruneArgs {
    #[arg(
        value_name = "NAME",
        help = "Remove only these, named as heimr status shows them, including apps installed by hand"
    )]
    names: Vec<String>,
    #[arg(
        long,
        help = "Also remove casks' leftover files (brew uninstall --zap); for an app installed by hand, the leftovers its cask names are moved to the Trash"
    )]
    zap: bool,
    #[arg(
        short = 'y',
        long,
        help = "Remove the packages; without it heimr only prints a preview"
    )]
    yes: bool,
}

impl PruneArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        let options = heimr::prune::PruneOptions::default()
            .zap(self.zap)
            .yes(self.yes);
        if self.names.is_empty() {
            commands::prune(ctx, options)
        } else {
            heimr::prune::named(ctx, &self.names, options)
        }
    }
}

#[derive(clap::Args)]
struct CommitArgs {
    #[arg(short, long, help = "Commit message instead of the generated one")]
    message: Option<String>,
    #[arg(long, help = "Combine with new commits on the remote, then push")]
    push: bool,
    #[arg(long, value_name = "SIDE", requires = "push", help = PREFER_HELP)]
    prefer: Option<String>,
}

impl CommitArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        repo::commit(
            ctx,
            self.message.as_deref(),
            self.push,
            prefer(self.prefer.as_deref())?,
        )
    }
}

#[derive(clap::Args)]
#[command(
    override_usage = "heimr dock move <NAME> --before <ENTRY>|--after <ENTRY>|--first|--last"
)]
#[command(group(clap::ArgGroup::new("spot").required(true).args(["before", "after", "first", "last"])))]
struct DockMoveArgs {
    #[arg(help = "App name, path or spacer; of several spacers the last one moves")]
    name: String,
    #[arg(long, value_name = "ENTRY", help = "Put it before this entry")]
    before: Option<String>,
    #[arg(long, value_name = "ENTRY", help = "Put it after this entry")]
    after: Option<String>,
    #[arg(long, help = "Put it at the beginning of its side")]
    first: bool,
    #[arg(long, help = "Put it at the end of its side")]
    last: bool,
    #[arg(long, value_name = "LAYER", help = TO_HELP)]
    to: Option<String>,
}

impl DockMoveArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let spot = match (&self.before, &self.after) {
            (Some(entry), _) => edit::DockSpot::Before(entry),
            (_, Some(entry)) => edit::DockSpot::After(entry),
            _ if self.first => edit::DockSpot::First,
            _ => edit::DockSpot::Last,
        };
        edit::dock_move(ctx, state, &self.name, spot, self.to.as_deref())
    }
}

#[derive(clap::Args)]
struct ServiceNames {
    #[arg(
        required = true,
        value_name = "NAME",
        help = "Name of the formula, or label of the launch agent (its file name without .plist)"
    )]
    names: Vec<String>,
    #[arg(long, conflicts_with = "agent", help = "The names are formulae")]
    brew: bool,
    #[arg(long, help = "The names are labels of launch agents")]
    agent: bool,
}

#[derive(Subcommand)]
enum ServicesCmd {
    #[command(about = "The services of the repo and this Mac, with layer, state and program")]
    List,
    #[command(about = "Add a service to the repo; heimr apply starts it now and at every login")]
    Add {
        #[command(flatten)]
        named: ServiceNames,
        #[arg(
            long,
            value_name = "LAYER",
            help = "Layer to write to: here, shared, profile:<name> or machine:<name> (default: the one that has the formula or the property list, else shared)"
        )]
        to: Option<String>,
    },
    #[command(about = "Remove a service from the repo; it keeps running without --stop")]
    Remove {
        #[command(flatten)]
        named: ServiceNames,
        #[arg(long, help = "Also stop it on this Mac")]
        stop: bool,
        #[arg(long, value_name = "LAYER", help = REMOVE_FROM_HELP)]
        to: Option<String>,
    },
    #[command(about = "Start a service on this Mac, now and at every login")]
    Start {
        #[command(flatten)]
        named: ServiceNames,
    },
    #[command(about = "Stop a service on this Mac, now and at every login")]
    Stop {
        #[command(flatten)]
        named: ServiceNames,
    },
    #[command(about = "Stop a service on this Mac and start it again")]
    Restart {
        #[command(flatten)]
        named: ServiceNames,
    },
}

#[derive(Subcommand)]
enum DefaultAppCmd {
    #[command(about = "The default apps of the repo and this Mac side by side, with layer")]
    List,
    #[command(about = "Specify in the repo which app opens a kind; heimr apply changes this Mac")]
    Set {
        #[arg(help = KIND_HELP)]
        kind: String,
        #[arg(help = "Name of the app, or its bundle id")]
        app: String,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
    #[command(about = "Remove a kind from the repo; this Mac keeps the app it has")]
    Unset {
        #[arg(help = KIND_HELP)]
        kind: String,
        #[arg(long, value_name = "LAYER", help = REMOVE_FROM_HELP)]
        to: Option<String>,
    },
}

#[derive(Subcommand)]
enum DockCmd {
    #[command(about = "Repo list and this Mac's Dock side by side")]
    List,
    #[command(about = "Add an app or folder to the list")]
    Add {
        #[arg(help = "Path of the app or folder, ~ allowed")]
        path: String,
        #[arg(long, value_name = "ENTRY", help = "Insert after this entry")]
        after: Option<String>,
        #[arg(
            long,
            value_name = "ENTRY",
            conflicts_with = "after",
            help = "Insert before this entry"
        )]
        before: Option<String>,
        #[arg(long, help = "The right side (folders and documents)")]
        right: bool,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
    #[command(about = "Remove an entry from the list")]
    Remove {
        #[arg(help = "App name, path or spacer")]
        name: String,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
    #[command(about = "Move an entry to another place on its side")]
    Move(DockMoveArgs),
    #[command(about = "Insert a spacer")]
    Spacer {
        #[arg(long, conflicts_with = "flex", help = "A small spacer")]
        small: bool,
        #[arg(long, help = "A flexible spacer")]
        flex: bool,
        #[arg(long, value_name = "ENTRY", help = "Insert after this entry")]
        after: Option<String>,
        #[arg(
            long,
            value_name = "ENTRY",
            conflicts_with = "after",
            help = "Insert before this entry"
        )]
        before: Option<String>,
        #[arg(long, help = "The right side")]
        right: bool,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
}

#[derive(Subcommand)]
enum CaskCmd {
    #[command(
        about = "User-defined casks under Casks/, with version, checksum and where they are listed"
    )]
    List,
    #[command(
        about = "Fetch the official cask, pin it to a version, verify the download and add it to the layer given by --to"
    )]
    Pin {
        #[arg(help = "Official cask token, e.g. nova")]
        name: String,
        #[arg(help = "Version to pin, e.g. 12.4")]
        version: String,
        #[arg(long, help = "Skip the download and write sha256 :no_check")]
        no_verify: bool,
        #[arg(long, default_value = "shared", value_name = "LAYER", help = TO_HELP)]
        to: String,
    },
}

#[derive(Subcommand)]
enum HookCmd {
    #[command(about = "Install the pre-commit hook in this clone")]
    Install,
    #[command(about = "Remove heimr's hook; a user-defined hook remains")]
    Uninstall,
    #[command(about = "Whether the hook is installed")]
    Status,
}

#[derive(Subcommand)]
enum FilesCmd {
    #[command(about = "The files heimr manages for this Mac, with layer, copy and state")]
    List,
    #[command(about = "Copy a file or a folder from ~ into the repo and manage it from now on")]
    Add {
        #[arg(help = "Path under ~, e.g. ~/.zshrc; a relative path counts from ~")]
        path: String,
        #[arg(long, value_name = "OCTAL", help = "File mode to apply, e.g. 600")]
        mode: Option<String>,
        #[arg(
            long,
            help = "Write it first among the dotfiles (for example an SSH config the others need)"
        )]
        early: bool,
        #[arg(
            long = "secret",
            value_name = "REFERENCE",
            help = "Put this reference where its value is in the file, e.g. op://Private/npm/token; repeatable"
        )]
        secrets: Vec<String>,
        #[arg(
            long,
            conflicts_with = "secrets",
            help = "Store the file as it is; secrets that heimr filled in for references have to be removed from it first"
        )]
        plain: bool,
        #[arg(
            long,
            conflicts_with = "plain",
            help = "Store the new lines of a file with references without asking, even if a secret could be in there"
        )]
        allow_text: bool,
        #[arg(
            long,
            value_name = "PATTERN",
            help = "Leave this out of a folder, e.g. lazy-lock.json or '*.log'; one with a slash inside, such as lua/tmp, counts from the folder; repeatable"
        )]
        exclude: Vec<String>,
        #[arg(
            long,
            help = "Store what a symbolic link points at, in a folder for every link to a file"
        )]
        follow: bool,
        #[arg(short = 'y', long, help = "Do not ask before adding a folder")]
        yes: bool,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
    #[command(
        about = "Write the files with references again, with the values 1Password and the keychain have now"
    )]
    Refresh {
        #[arg(
            value_name = "FILES",
            help = "Paths under ~; none means every file with references"
        )]
        files: Vec<String>,
    },
    #[command(
        about = "Stop managing a file, or every file in a folder, and remove the copies from the repo; the Mac keeps the files unless --delete is given"
    )]
    Remove {
        #[arg(help = "Path under ~, e.g. ~/.zshrc; a relative path counts from ~")]
        path: String,
        #[arg(
            long,
            value_name = "LAYER",
            help = "Layer to remove it from (default: the layer that provides it)"
        )]
        to: Option<String>,
        #[arg(
            long,
            help = "Also move the file on this Mac to the Trash, if it is the stored copy"
        )]
        delete: bool,
        #[arg(
            long,
            requires = "delete",
            help = "With --delete, move the file to the Trash even if it has changes of its own"
        )]
        force: bool,
        #[arg(
            short = 'y',
            long,
            help = "Do not ask before removing a folder or a copy that exists nowhere else"
        )]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum AgentCmd {
    #[command(
        about = "Run the agent once now; it fetches, verifies and merges, then plans, applies what this Mac allows and writes a report"
    )]
    Run {
        #[arg(long, help = "Plan and report only")]
        no_apply: bool,
    },
    #[command(about = "Install the LaunchAgent and record this Mac's policy")]
    Install {
        #[arg(
            long,
            value_name = "SECONDS",
            help = "Seconds between runs, at least 60 (default: [automation] interval, then the last install's interval, then 900)"
        )]
        interval: Option<u64>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "AREAS",
            help = "Areas this Mac lets the agent apply, e.g. defaults,dock; files, terminal, packages, services, default_apps, sudo, headless and system are never allowed"
        )]
        allow: Vec<String>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "PATTERNS",
            help = "Preference domains the agent may write through defaults and apps, e.g. 'com.apple.*,NSGlobalDomain,eu.exelban.Stats'; a list replaces the default com.apple.* and NSGlobalDomain"
        )]
        domains: Vec<String>,
        #[arg(
            long,
            help = "Apply only commits with a valid signature; needs --signers"
        )]
        require_signed: bool,
        #[arg(
            long,
            value_name = "FILE",
            help = "SSH allowed-signers file; implies --require-signed and accepts only SSH signatures"
        )]
        signers: Option<String>,
        #[arg(
            long,
            value_name = "FILE",
            help = "curl header file with credentials for notifications, mode 600"
        )]
        notify_headers: Option<String>,
        #[arg(
            long,
            value_name = "FILE",
            help = "Private key the agent and the poll use for Git, without a passphrase; heimr agent key creates one"
        )]
        git_key: Option<String>,
        #[arg(
            long,
            help = "Start from an empty policy and forget the interval of the last install; without it, every policy setting this call leaves out keeps its value from the last install"
        )]
        reset: bool,
        #[arg(
            long,
            help = "Also install a LaunchDaemon that runs the agent as this account while no user is logged in, e.g. after FileVault was unlocked over SSH; needs administrator rights"
        )]
        background: bool,
    },
    #[command(about = "Remove the LaunchAgent, and the background agent when there is one")]
    Uninstall,
    #[command(hide = true)]
    Tick,
    #[command(about = "This Mac's policy and the last report")]
    Status,
    #[command(
        about = "Create a separate Git key for the agent, without a passphrase, and show where it has to be added"
    )]
    Key,
    #[command(about = "Show the keys whose commits the agent applies, or stop trusting one")]
    Signers {
        #[arg(
            long,
            value_name = "KEY",
            help = "Remove this key from the list, given as its fingerprint, name, .pub file or key line"
        )]
        remove: Vec<String>,
        #[arg(short, long, requires = "remove", help = "Do not ask")]
        yes: bool,
    },
    #[command(hide = true)]
    Poll,
}

#[derive(clap::Args)]
struct RolloutArgs {
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        requires = "over",
        help = "With --ssh or --direct: how many machines run at the same time"
    )]
    parallel: usize,
    #[arg(
        long,
        value_name = "N",
        default_value_t = 0,
        requires = "over",
        help = "With --ssh or --direct: run this many machines first and start the rest only when none of them failed; with --direct, the rest needs a second signature"
    )]
    canary: usize,
    #[arg(
        long,
        value_name = "N",
        requires = "over",
        value_parser = at_least_one,
        help = "With --ssh or --direct: start no more machines once this many failed; with --direct, heimr proceeds in groups of --parallel machines and signs once for each"
    )]
    max_failures: Option<usize>,
}

impl RolloutArgs {
    fn rollout(&self) -> heimr::rollout::Rollout {
        heimr::rollout::Rollout {
            parallel: self.parallel,
            canary: self.canary,
            max_failures: self.max_failures,
        }
    }
}

#[derive(clap::Args)]
struct SshAskArgs {
    #[arg(
        long,
        group = "over",
        help = "Ask over SSH instead; needs ssh = \"user@host\" and a full shell there"
    )]
    ssh: bool,
    #[arg(long, group = "over", help = DIRECT_HELP)]
    direct: bool,
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        requires = "over",
        help = "With --ssh or --direct: how many machines are asked at the same time"
    )]
    parallel: usize,
}

impl SshAskArgs {
    fn rollout(&self) -> heimr::rollout::Rollout {
        asked_at_once(self.parallel)
    }
}

const DIRECT_HELP: &str = "Send the signed request straight to the Mac over SSH, with a key that opens nothing but heimr there; needs ssh = \"user@host\" and heimr fleet add --direct";

fn asked_at_once(parallel: usize) -> heimr::rollout::Rollout {
    heimr::rollout::Rollout {
        parallel,
        ..Default::default()
    }
}

#[derive(clap::Args)]
struct DirectAskArgs {
    #[arg(long, help = DIRECT_HELP)]
    direct: bool,
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        requires = "direct",
        help = "With --direct: how many machines are asked at the same time"
    )]
    parallel: usize,
}

#[derive(clap::Args)]
struct DirectStatusArgs {
    #[arg(
        long,
        value_name = "SECONDS",
        default_value_t = DEFAULT_WAIT,
        requires = "direct",
        help = "With --direct: wait this long for the answers"
    )]
    wait: u64,
    #[arg(
        long,
        value_name = "FILE",
        requires = "direct",
        help = "With --direct: SSH key that signs the request (default: the key heimr fleet key chose, then Git's user.signingkey)"
    )]
    key: Option<String>,
}

#[derive(clap::Args)]
struct PickArgs {
    #[arg(
        value_name = "MACHINE",
        help = "Only these machines, written like --machines"
    )]
    names: Vec<String>,
    #[arg(
        long,
        value_name = "NAMES",
        help = "Only these machines, comma-separated: names, patterns like node-* and @profile for every machine of a profile"
    )]
    machines: Option<String>,
    #[arg(
        long,
        value_name = "NAMES",
        help = "Leave these machines out, written like --machines"
    )]
    except: Option<String>,
    #[arg(
        long = "profile",
        value_name = "NAMES",
        value_delimiter = ',',
        help = "Every machine of these profiles, in addition to the ones --machines names"
    )]
    profiles: Vec<String>,
}

impl PickArgs {
    fn resolve(&self, ctx: &Ctx) -> std::result::Result<Option<String>, i32> {
        let machines: Vec<String> = self.machines.iter().chain(&self.names).cloned().collect();
        let machines = (!machines.is_empty()).then(|| machines.join(","));
        heimr::select::machines(
            &ctx.config,
            heimr::select::with_profiles(machines.as_deref(), &self.profiles).as_deref(),
            self.except.as_deref(),
        )
    }
}

const DEFAULT_WAIT: u64 = 120;
const DEFAULT_EXPIRES: &str = "24h";

#[derive(clap::Args)]
struct AskArgs {
    #[arg(
        long,
        value_name = "SECONDS",
        default_value_t = DEFAULT_WAIT,
        help = "Wait this long for the answers; 0 sends and returns"
    )]
    wait: u64,
    #[arg(
        long,
        value_name = "FILE",
        help = "SSH key that signs the request (default: the key heimr fleet key chose, then Git's user.signingkey)"
    )]
    key: Option<String>,
    #[arg(
        long,
        value_name = "DURATION",
        default_value = DEFAULT_EXPIRES,
        help = "How long the request remains valid, at most 7d"
    )]
    expires: String,
}

impl AskArgs {
    fn for_status(status: DirectStatusArgs) -> Self {
        AskArgs {
            wait: status.wait,
            key: status.key,
            expires: DEFAULT_EXPIRES.into(),
        }
    }

    fn refuse_with_ssh(&self, ssh: bool) -> Result<()> {
        if ssh && !self.again().is_empty() {
            return Err(heimr::ui::wrong_use(
                "--wait, --key and --expires shape a request and do nothing with --ssh",
            ));
        }
        Ok(())
    }

    fn directly(
        &self,
        rollout: heimr::rollout::Rollout,
        shape: &str,
    ) -> Result<fleet::direct::How> {
        if self.expires != DEFAULT_EXPIRES {
            return Err(heimr::ui::wrong_use(
                "--expires does nothing with --direct, because a direct request ends with the connection",
            ));
        }
        if self.wait == 0 {
            return Err(heimr::ui::wrong_use(
                "--wait 0 cannot be combined with --direct, because the answer comes over the same connection",
            ));
        }
        Ok(fleet::direct::How {
            wait: self.wait,
            rollout,
            again: format!("{shape}{}", self.again()),
        })
    }

    fn again(&self) -> String {
        let mut extra = String::new();
        if self.wait != DEFAULT_WAIT {
            extra.push_str(&format!(" --wait {}", self.wait));
        }
        if let Some(k) = &self.key {
            extra.push_str(&format!(" --key {}", heimr::output::shell_quote(k)));
        }
        if self.expires != DEFAULT_EXPIRES {
            extra.push_str(&format!(
                " --expires {}",
                heimr::output::shell_quote(&self.expires)
            ));
        }
        extra
    }

    fn ask(&self, command: &'static str) -> Result<remote::Ask> {
        let expires = remote::parse_duration(&self.expires)?;
        if expires > remote::MAX_LIFETIME {
            return Err(heimr::ui::wrong_use(format!(
                "--expires {}: a request remains valid for at most 7d",
                self.expires
            )));
        }
        Ok(remote::Ask {
            command,
            at: None,
            new: false,
            areas: Vec::new(),
            no_quit: false,
            runs: Default::default(),
            expires,
            key: self.key.clone(),
        })
    }
}

#[derive(Subcommand)]
enum FleetCmd {
    #[command(
        about = "Set up other Macs for control from this one: key, grant, agent, deploy key and trust"
    )]
    Add(FleetAddArgs),
    #[command(
        about = "End the control of other Macs: trust, report branch, requests, deploy key and their sections"
    )]
    Remove(FleetRemoveArgs),
    #[command(about = "Choose the key that signs requests from this Mac")]
    Key {
        #[arg(
            long,
            value_name = "KEY",
            help = "A public key line, a .pub file or a private key file; without it heimr lists the keys of this Mac"
        )]
        key: Option<String>,
        #[arg(
            long,
            conflicts_with = "key",
            help = "Print the public half of the key heimr uses only to deliver direct requests, and create it if there is none"
        )]
        direct: bool,
    },
    #[command(about = "Status counts of every machine, from the reports in the repository")]
    Status {
        #[command(flatten)]
        pick: PickArgs,
        #[command(flatten)]
        via: SshAskArgs,
        #[command(flatten)]
        ask: DirectStatusArgs,
        #[arg(
            long,
            conflicts_with_all = ["names", "machines", "except", "profiles", "ssh", "direct"],
            help = "The machines of every repository that heimr projects lists, in one table"
        )]
        all_projects: bool,
    },
    #[command(
        about = "What is pending on each machine: changes to apply, conflicts and new entries"
    )]
    Plan {
        #[command(flatten)]
        pick: PickArgs,
        #[command(flatten)]
        via: SshAskArgs,
        #[command(flatten)]
        ask: AskArgs,
    },
    #[command(about = "Ask each machine to run heimr doctor")]
    Doctor {
        #[command(flatten)]
        pick: PickArgs,
        #[command(flatten)]
        via: DirectAskArgs,
        #[command(flatten)]
        ask: AskArgs,
    },
    #[command(about = "Ask each machine to apply what changed in the repo")]
    Apply(FleetApplyArgs),
    #[command(
        about = "Accept reports from a machine only when this key signed them; heimr remote status on that machine shows the key's fingerprint"
    )]
    Trust {
        #[arg(value_name = "MACHINE", help = "The machine whose reports to trust")]
        name: String,
        #[arg(
            value_name = "FINGERPRINT",
            help = "The key to trust; without it heimr shows the fingerprint of the key from the machine's report and asks whether that machine shows the same one"
        )]
        fingerprint: Option<String>,
    },
    #[command(
        about = "A table of every machine for a document or a spreadsheet, from the reports in the repository"
    )]
    Report {
        #[command(flatten)]
        pick: PickArgs,
        #[arg(
            long,
            value_enum,
            default_value = "markdown",
            value_name = "FORMAT",
            help = "markdown or csv"
        )]
        format: fleet::report::Format,
    },
    #[command(
        about = "Apply one commit in waves, and start the next only if the last one succeeded"
    )]
    Rollout {
        #[command(subcommand)]
        cmd: RolloutCmd,
    },
    #[command(
        about = "Revert the last run of heimr apply on each machine, as heimr undo does there"
    )]
    Undo(FleetUndoArgs),
    #[command(about = "Ask each machine to upgrade its packages")]
    Upgrade(FleetUpgradeArgs),
    #[command(
        about = "Unlock FileVault over SSH after a restart (Apple silicon, macOS 26, Remote Login on); ssh asks for the password"
    )]
    Unlock {
        #[command(flatten)]
        pick: PickArgs,
        #[arg(
            long,
            value_name = "SECONDS",
            default_value_t = 300,
            help = "Wait this long for each Mac to finish starting"
        )]
        wait: u64,
    },
    #[command(
        about = "Restart machines over SSH, one after the other; if FileVault is on and the Mac supports it, heimr uses fdesetup authrestart so it comes back without unlocking"
    )]
    Restart {
        #[command(flatten)]
        pick: PickArgs,
        #[arg(short = 'y', long, help = "Confirm; without it nothing restarts")]
        yes: bool,
        #[arg(
            long,
            value_name = "SECONDS",
            default_value_t = heimr::power::RESTART_WAIT,
            help = "Wait this long for each Mac to come back; 0 does not wait"
        )]
        wait: u64,
    },
}

#[derive(clap::Args)]
struct FleetAddArgs {
    #[arg(
        value_name = "MACHINE",
        help = "The Macs to set up: names, patterns like node-* and @profile; without one heimr offers those not trusted yet"
    )]
    machines: Vec<String>,
    #[arg(
        long,
        value_name = "NAMES",
        help = "Leave these machines out: names, patterns like node-* and @profile"
    )]
    except: Option<String>,
    #[arg(
        long = "profile",
        value_name = "NAMES",
        value_delimiter = ',',
        help = "Profiles to put in the [machine] section heimr writes for a Mac not yet in heimr.toml"
    )]
    profiles: Vec<String>,
    #[arg(
        long,
        help = "Also install the background agent there, which runs while no user is logged in, e.g. after FileVault was unlocked over SSH; needs administrator rights there"
    )]
    background: bool,
    #[arg(
        long,
        value_name = "ADDRESS",
        help = "How this Mac reaches it: user@host or an alias, written to its [machine] section"
    )]
    ssh: Option<String>,
    #[arg(
        long,
        value_name = "KEY",
        help = "Key that signs requests: a public key line, a .pub file or a private key file"
    )]
    key: Option<String>,
    #[arg(
        long,
        value_name = "MODE",
        help = MODE_HELP
    )]
    mode: Option<String>,
    #[arg(long, value_name = "URL", help = WEB_HELP)]
    web: Option<String>,
    #[arg(
        long,
        help = "Also allow direct requests there: a key of this Mac that can start nothing but heimr over SSH"
    )]
    direct: bool,
}

#[derive(clap::Args)]
struct FleetApplyArgs {
    #[command(flatten)]
    pick: PickArgs,
    #[arg(short = 'y', long, help = "Confirm; without it nothing runs")]
    yes: bool,
    #[arg(long, help = "Also apply entries a machine has never had")]
    new: bool,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "AREAS",
        help = "Only these areas, e.g. defaults,dock"
    )]
    areas: Vec<String>,
    #[arg(
        long,
        group = "over",
        conflicts_with_all = ["new", "areas"],
        help = "Run heimr apply --yes over SSH instead; needs a full shell there"
    )]
    ssh: bool,
    #[arg(long, group = "over", help = DIRECT_HELP)]
    direct: bool,
    #[command(flatten)]
    rollout: RolloutArgs,
    #[arg(
        long,
        value_name = "HOW",
        requires = "ssh",
        value_parser = ["each", "once"],
        help = "With --ssh, for settings that need root: each asks every Mac for its password in turn, once takes one password for all of them"
    )]
    sudo: Option<String>,
    #[command(flatten)]
    ask: AskArgs,
}

fn asks_unseen(sudo: &str) -> bool {
    let quiet = heimr::ui::ui().quiet;
    if sudo == "each" {
        return quiet;
    }
    std::io::stdin().is_terminal() && (quiet || !std::io::stderr().is_terminal())
}

impl FleetApplyArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let picked = match self.pick.resolve(ctx) {
            Ok(picked) => picked,
            Err(code) => return Ok(code),
        };
        let machines = picked.as_deref();
        self.ask.refuse_with_ssh(self.ssh)?;
        let at_once = self.rollout.parallel;
        if self.sudo.as_deref() == Some("each") && !matches!(at_once, 1 | heimr::rollout::PARALLEL)
        {
            return Err(heimr::ui::wrong_use(
                "--sudo each asks on one Mac after the other, so --parallel cannot be combined with it; --sudo once runs several at the same time",
            ));
        }
        if self.ssh {
            return self.over_ssh(ctx, machines);
        }
        let how = self
            .direct
            .then(|| self.ask.directly(self.rollout.rollout(), &self.shape()))
            .transpose()?;
        if !self.yes {
            return Ok(fleet::confirm_needed(
                machines,
                "apply",
                &self.again(),
                "Asks every machine that allows it for apply; needs --yes.",
            ));
        }
        remote::check_areas(remote::Mode::Manage, &self.areas)?;
        let mut request = self.ask.ask("apply")?;
        request.new = self.new;
        request.areas = self.areas;
        match how {
            Some(how) => fleet::direct::ask(ctx, state, machines, request, how),
            None => fleet::ask_pull(ctx, state, machines, request, self.ask.wait),
        }
    }

    fn over_ssh(&self, ctx: &Ctx, machines: Option<&str>) -> Result<i32> {
        let rollout = self.rollout.rollout();
        let sudo = self.sudo.as_deref();
        let flag = sudo.map(|s| format!(" --sudo {s}")).unwrap_or_default();
        let stop = |why: &str| {
            let extra = format!(" --ssh{}{flag}", rollout.flags());
            fleet::confirm_needed(machines, "apply", &extra, why)
        };
        if !self.yes {
            return Ok(stop(
                "Runs heimr apply --yes on every reachable machine; needs --yes.",
            ));
        }
        if sudo.is_some_and(asks_unseen) {
            return Ok(stop(&format!(
                "--sudo once and --sudo each ask for a password, and {}; --sudo once also takes it from a pipe",
                heimr::ui::no_question()
            )));
        }
        let root = match sudo {
            Some("each") => fleet::Root::Each,
            Some(_) => match ctx.sys.ask_secret(
                "heimr: sudo password of the account on these Macs (it must be the same on each)",
            )? {
                Some(password) if !password.is_empty() => fleet::Root::Once(password),
                _ => {
                    heimr::ui::done(heimr::ui::Mark::Warn, "No password given, so nothing ran.");
                    return Ok(2);
                }
            },
            None => fleet::Root::Plain,
        };
        fleet::apply_with(ctx, machines, true, rollout, &root)
    }

    fn shape(&self) -> String {
        let mut extra = String::new();
        if self.new {
            extra.push_str(" --new");
        }
        if !self.areas.is_empty() {
            extra.push_str(&format!(" --areas {}", self.areas.join(",")));
        }
        extra
    }

    fn again(&self) -> String {
        let mut extra = self.shape();
        if self.direct {
            extra.push_str(&format!(" --direct{}", self.rollout.rollout().flags()));
        }
        extra.push_str(&self.ask.again());
        extra
    }
}

#[derive(clap::Args)]
struct FleetUndoArgs {
    #[command(flatten)]
    pick: PickArgs,
    #[arg(
        short = 'y',
        long,
        help = "Do not ask; required when there is no terminal"
    )]
    yes: bool,
    #[arg(
        long,
        help = "Also remove packages that run installed; needs mode manage there"
    )]
    packages: bool,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "AREAS",
        help = "Only these areas, e.g. defaults,dock"
    )]
    areas: Vec<String>,
    #[arg(
        long,
        help = "Where the last run has already been reverted, revert the one before it"
    )]
    further: bool,
    #[arg(
        long,
        group = "over",
        conflicts_with_all = ["areas", "further"],
        help = "Run heimr undo --yes over SSH instead, which reverts one more run each time; needs a full shell there"
    )]
    ssh: bool,
    #[arg(long, group = "over", help = DIRECT_HELP)]
    direct: bool,
    #[command(flatten)]
    rollout: RolloutArgs,
    #[command(flatten)]
    ask: AskArgs,
}

impl FleetUndoArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        use fleet::undo::{over_ssh, undo, Way, Wish};
        let picked = match self.pick.resolve(ctx) {
            Ok(picked) => picked,
            Err(code) => return Ok(code),
        };
        let machines = picked.as_deref();
        self.ask.refuse_with_ssh(self.ssh)?;
        let rollout = self.rollout.rollout();
        if self.ssh {
            return over_ssh(ctx, machines, (self.packages, self.yes), rollout);
        }
        remote::check_areas(remote::Mode::Manage, &self.areas)?;
        let mut request = self.ask.ask("undo")?;
        request.areas = self.wanted_areas();
        let way = if self.direct {
            Way::Direct(self.ask.directly(rollout, &self.shape())?)
        } else {
            Way::Repository(self.ask.wait)
        };
        let wish = Wish {
            way,
            yes: self.yes,
            further: self.further,
            again: self.again(),
        };
        undo(ctx, state, machines, request, wish)
    }

    fn wanted_areas(&self) -> Vec<String> {
        let packages = heimr::areas::AreaKind::Packages.name().to_string();
        let mut areas = self.areas.clone();
        if !self.packages || areas.contains(&packages) {
            return areas;
        }
        if areas.is_empty() {
            let all = remote::mode_areas(remote::Mode::Manage);
            return all.iter().map(|a| a.name().to_string()).collect();
        }
        areas.push(packages);
        areas
    }

    fn shape(&self) -> String {
        let mut extra = String::new();
        if self.packages {
            extra.push_str(" --packages");
        }
        if !self.areas.is_empty() {
            extra.push_str(&format!(" --areas {}", self.areas.join(",")));
        }
        if self.further {
            extra.push_str(" --further");
        }
        extra
    }

    fn again(&self) -> String {
        let mut extra = self.shape();
        if self.direct {
            extra.push_str(&format!(" --direct{}", self.rollout.rollout().flags()));
        }
        extra.push_str(&self.ask.again());
        extra
    }
}

#[derive(Subcommand)]
enum RolloutCmd {
    #[command(about = "Divide the machines into waves and ask the first one")]
    Start(RolloutStartArgs),
    #[command(about = "How far the rollout is, with the state of every machine")]
    Status,
    #[command(about = "Ask the next wave when every machine of the last one reported success")]
    Continue(RolloutContinueArgs),
    #[command(about = "End the rollout; machines that applied keep what they have")]
    Stop,
}

impl RolloutCmd {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        match self {
            RolloutCmd::Start(args) => args.run(ctx),
            RolloutCmd::Status => fleet::waves::status(ctx),
            RolloutCmd::Continue(args) => args.run(ctx),
            RolloutCmd::Stop => fleet::waves::stop(ctx),
        }
    }
}

#[derive(clap::Args)]
struct RolloutStartArgs {
    #[command(flatten)]
    pick: PickArgs,
    #[arg(
        long,
        value_name = "N|NAMES",
        help = "The first wave: this many machines, or the ones named here"
    )]
    first: String,
    #[arg(
        long,
        value_name = "N",
        value_parser = at_least_one,
        help = "How many machines each wave after the first has (default: all that are left)"
    )]
    wave: Option<usize>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "AREAS",
        help = "Only these areas, e.g. defaults,dock"
    )]
    areas: Vec<String>,
    #[arg(long, help = "Also apply entries a machine has never had")]
    new: bool,
    #[arg(short = 'y', long, help = "Do not ask before the first wave")]
    yes: bool,
    #[arg(
        long,
        group = "over",
        conflicts_with_all = ["new", "areas"],
        help = "Run heimr apply --yes over SSH instead; needs a full shell there"
    )]
    ssh: bool,
    #[arg(long, group = "over", help = DIRECT_HELP)]
    direct: bool,
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        value_parser = at_least_one,
        requires = "over",
        help = "With --ssh or --direct: how many machines of a wave run at the same time"
    )]
    parallel: usize,
    #[command(flatten)]
    ask: AskArgs,
}

impl RolloutStartArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        use fleet::waves::{start, Plan, Terms, Way};
        let picked = match self.pick.resolve(ctx) {
            Ok(picked) => picked,
            Err(code) => return Ok(code),
        };
        self.ask.refuse_with_ssh(self.ssh)?;
        if self.direct {
            self.ask.directly(asked_at_once(self.parallel), "")?;
        }
        remote::check_areas(remote::Mode::Manage, &self.areas)?;
        let request = self.ask.ask("apply")?;
        let plan = Plan {
            first: &self.first,
            wave: self.wave,
            yes: self.yes,
            again: self.again(picked.as_deref()),
        };
        let terms = Terms {
            way: match (self.ssh, self.direct) {
                (true, _) => Way::Ssh,
                (_, true) => Way::Direct,
                _ => Way::Repository,
            },
            areas: self.areas.clone(),
            new: self.new,
            wait: self.ask.wait,
            expires: request.expires,
            parallel: self.parallel,
            key: request.key,
        };
        start(ctx, picked.as_deref(), &plan, terms)
    }

    fn again(&self, picked: Option<&str>) -> String {
        let quote = heimr::output::shell_quote;
        let mut text = "heimr fleet rollout start".to_string();
        if let Some(names) = picked {
            text.push_str(&format!(" --machines {}", quote(names)));
        }
        text.push_str(&format!(" --first {}", quote(&self.first)));
        if let Some(n) = self.wave {
            text.push_str(&format!(" --wave {n}"));
        }
        if !self.areas.is_empty() {
            text.push_str(&format!(" --areas {}", self.areas.join(",")));
        }
        for (given, flag) in [
            (self.new, " --new"),
            (self.ssh, " --ssh"),
            (self.direct, " --direct"),
        ] {
            text.push_str(if given { flag } else { "" });
        }
        text.push_str(&asked_at_once(self.parallel).flags());
        text.push_str(&self.ask.again());
        text
    }
}

#[derive(clap::Args)]
struct RolloutContinueArgs {
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "MACHINES",
        help = "Continue without these machines of the last wave"
    )]
    skip: Vec<String>,
    #[arg(
        long,
        help = "Ask the machines of the last wave that did not report success again"
    )]
    retry: bool,
    #[arg(short = 'y', long, help = "Do not ask before the wave")]
    yes: bool,
    #[arg(
        long,
        value_name = "SECONDS",
        help = "Wait this long for the answers, from now on in this rollout"
    )]
    wait: Option<u64>,
    #[arg(
        long,
        value_name = "FILE",
        help = "SSH key that signs the requests, from now on in this rollout"
    )]
    key: Option<String>,
    #[arg(
        long,
        value_name = "DURATION",
        help = "How long the requests remain valid, at most 7d, from now on in this rollout"
    )]
    expires: Option<String>,
}

impl RolloutContinueArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        let again = self.again();
        let expires = match self.expires {
            None => None,
            Some(expires) => {
                let ask = AskArgs {
                    wait: DEFAULT_WAIT,
                    key: None,
                    expires,
                };
                Some(ask.ask("apply")?.expires)
            }
        };
        let next = fleet::waves::Next {
            skip: self.skip,
            retry: self.retry,
            yes: self.yes,
            wait: self.wait,
            expires,
            key: self.key,
            again,
        };
        fleet::waves::go_on(ctx, &next)
    }

    fn again(&self) -> String {
        let quote = heimr::output::shell_quote;
        let mut text = String::new();
        if !self.skip.is_empty() {
            text.push_str(&format!(" --skip {}", quote(&self.skip.join(","))));
        }
        text.push_str(if self.retry { " --retry" } else { "" });
        if let Some(wait) = self.wait {
            text.push_str(&format!(" --wait {wait}"));
        }
        if let Some(key) = &self.key {
            text.push_str(&format!(" --key {}", quote(key)));
        }
        if let Some(expires) = &self.expires {
            text.push_str(&format!(" --expires {}", quote(expires)));
        }
        text
    }
}

#[derive(clap::Args)]
struct FleetUpgradeArgs {
    #[command(flatten)]
    pick: PickArgs,
    #[arg(short = 'y', long, help = "Confirm; without it nothing runs")]
    yes: bool,
    #[arg(long, help = "Leave apps running while Homebrew updates them")]
    no_quit: bool,
    #[arg(
        long,
        group = "over",
        help = "Run heimr upgrade --yes over SSH instead; needs a full shell there"
    )]
    ssh: bool,
    #[arg(long, group = "over", help = DIRECT_HELP)]
    direct: bool,
    #[command(flatten)]
    rollout: RolloutArgs,
    #[command(flatten)]
    ask: AskArgs,
}

impl FleetUpgradeArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let picked = match self.pick.resolve(ctx) {
            Ok(picked) => picked,
            Err(code) => return Ok(code),
        };
        let machines = picked.as_deref();
        self.ask.refuse_with_ssh(self.ssh)?;
        if self.ssh {
            let options = commands::UpgradeOptions::default()
                .yes(self.yes)
                .no_quit(self.no_quit);
            return fleet::upgrade_ssh(ctx, machines, options, self.rollout.rollout());
        }
        let how = self
            .direct
            .then(|| self.ask.directly(self.rollout.rollout(), self.shape()))
            .transpose()?;
        if !self.no_quit {
            heimr::ui::note("Homebrew quits the apps it updates on those Macs, whenever the request arrives; --no-quit leaves them running");
        }
        if !self.yes {
            return Ok(fleet::confirm_needed(
                machines,
                "upgrade",
                &self.again(),
                "Asks every machine that allows it for upgrade; needs --yes.",
            ));
        }
        let mut request = self.ask.ask("upgrade")?;
        request.no_quit = self.no_quit;
        match how {
            Some(how) => fleet::direct::ask(ctx, state, machines, request, how),
            None => fleet::ask_pull(ctx, state, machines, request, self.ask.wait),
        }
    }

    fn shape(&self) -> &'static str {
        if self.no_quit {
            " --no-quit"
        } else {
            ""
        }
    }

    fn again(&self) -> String {
        let mut extra = self.shape().to_string();
        if self.direct {
            extra.push_str(&format!(" --direct{}", self.rollout.rollout().flags()));
        }
        extra.push_str(&self.ask.again());
        extra
    }
}

#[derive(Subcommand)]
enum SudoCmd {
    #[command(about = "Write the line for Touch ID to /etc/pam.d/sudo_local")]
    On {
        #[arg(short, long, help = "Do not ask")]
        yes: bool,
    },
    #[command(about = "Remove the line for Touch ID again; other lines remain")]
    Off {
        #[arg(short, long, help = "Do not ask")]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum HeadlessCmd {
    #[command(
        about = "No sleep, wake on network, restart after a power failure, Remote Login, Screen Sharing, no Bluetooth assistant, updates downloaded only"
    )]
    On {
        #[arg(
            long,
            value_name = "LAYER",
            help = "Layer for [headless]: here (default), shared or profile:<name> for one of this Mac's profiles"
        )]
        to: Option<String>,
        #[arg(
            long = "auto-login",
            value_name = "ACCOUNT",
            help = "Also log this account in automatically at startup; only while FileVault is off"
        )]
        auto_login: Option<String>,
    },
    #[command(about = "Restore the values this Mac had before heimr headless on")]
    Off {
        #[arg(
            long,
            value_name = "LAYER",
            help = "The layer heimr headless on wrote to: here (default), shared or profile:<name>"
        )]
        to: Option<String>,
        #[arg(
            long,
            help = "Only remove [headless] from the repo and drop the saved values; this Mac remains unchanged"
        )]
        forget: bool,
        #[arg(short, long, requires = "forget", help = "With --forget, do not ask")]
        yes: bool,
    },
}

#[derive(clap::Args)]
struct FleetRemoveArgs {
    #[arg(
        value_name = "MAC",
        required = true,
        help = "Names as in [machine.<name>]"
    )]
    names: Vec<String>,
    #[arg(long, help = "Leave the [machine] section and its files in the repo")]
    keep_section: bool,
    #[arg(
        long,
        help = "Delete its deploy key even if it reports under another name or another Mac uses the key"
    )]
    delete_key: bool,
    #[arg(
        long,
        conflicts_with = "delete_key",
        help = "Its deploy key is already deleted on the Git host; only for a key that heimr cannot check there"
    )]
    key_deleted: bool,
    #[arg(long, value_name = "URL", help = WEB_HELP)]
    web: Option<String>,
    #[arg(short, long, help = "Do not ask")]
    yes: bool,
}

impl FleetRemoveArgs {
    fn run(&self, ctx: &Ctx) -> Result<i32> {
        let remove = fleet::removal::Remove {
            names: &self.names,
            web: self.web.as_deref(),
            keep_section: self.keep_section,
            delete_key: self.delete_key,
            key_deleted: self.key_deleted,
            yes: self.yes,
        };
        fleet::removal::remove(ctx, &remove)
    }
}

#[derive(clap::Args)]
struct UninstallArgs {
    #[arg(long, help = "Show what would be removed and change nothing")]
    dry_run: bool,
    #[arg(
        long,
        help = "Remove the program too, the way it was installed: Homebrew, Cargo or the installer"
    )]
    program: bool,
    #[arg(
        long,
        help = "Also delete the SSH keys heimr made on this Mac; without it heimr asks"
    )]
    keys: bool,
    #[arg(long, help = "Every repository that heimr manages on this Mac")]
    all_projects: bool,
    #[arg(
        short,
        long,
        help = "Do not ask; the keys remain unless --keys is given"
    )]
    yes: bool,
}

impl UninstallArgs {
    fn run(&self, sys: &dyn heimr::system::System, cli: &Cli) -> Result<i32> {
        use heimr::uninstall::{run, Steps, Wanted};
        let wanted = Wanted {
            repo: cli.repo.clone(),
            machine: cli.machine.clone(),
            state: cli.state.clone(),
            all: self.all_projects,
            interactive: can_ask(cli),
            terminal: at_terminal(),
            ..Wanted::default()
        };
        let steps = Steps {
            dry_run: self.dry_run,
            yes: self.yes,
            keys: self.keys,
            program: self.program,
        };
        run(sys, &wanted, steps)
    }
}

#[derive(Subcommand)]
enum RemoteCmd {
    #[command(
        about = "Set this Mac up to take requests: key, mode, deploy key, agent and grant, step by step"
    )]
    Setup {
        #[arg(
            long = "key",
            value_name = "KEY",
            help = "Public key of the Mac that sends requests: a .pub file or the key line; without it heimr searches the repository"
        )]
        keys: Vec<String>,
        #[arg(
            long,
            value_name = "MODE",
            help = MODE_HELP
        )]
        mode: Option<String>,
        #[arg(long, value_delimiter = ',', value_name = "AREAS", help = APPLY_AREAS_HELP)]
        areas: Vec<String>,
        #[arg(long = "for", value_name = "DURATION", help = FOR_HELP)]
        until: Option<String>,
        #[arg(long, value_name = "SECONDS", help = POLL_HELP)]
        poll: Option<u64>,
        #[arg(long, value_name = "URL", help = WEB_HELP)]
        web: Option<String>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "PATTERNS",
            help = "Preference domains requests may write, e.g. 'com.apple.*,NSGlobalDomain,eu.exelban.Stats'; without it heimr asks about the ones heimr.toml sets"
        )]
        domains: Vec<String>,
        #[arg(long, hide = true)]
        driven: bool,
        #[arg(long, hide = true, requires = "driven")]
        agreed: Option<String>,
        #[arg(
            long,
            help = "Also install the background agent, which runs while no user is logged in; needs administrator rights"
        )]
        background: bool,
    },
    #[command(hide = true)]
    Prepare {
        #[arg(long, value_name = "URL")]
        url: Option<String>,
    },
    #[command(about = "Switch remote control on with a mode and the keys that may sign requests")]
    Allow {
        #[arg(
            long,
            value_name = "MODE",
            help = MODE_HELP
        )]
        mode: String,
        #[arg(
            long = "key",
            value_name = "KEY",
            help = "Public key of a Mac that may sign requests, required: a .pub file or the key line; repeat for more"
        )]
        keys: Vec<String>,
        #[arg(long, value_delimiter = ',', value_name = "AREAS", help = APPLY_AREAS_HELP)]
        areas: Vec<String>,
        #[arg(long = "for", value_name = "DURATION", help = FOR_HELP)]
        until: Option<String>,
        #[arg(long, value_name = "SECONDS", help = POLL_HELP)]
        poll: Option<u64>,
    },
    #[command(about = "Switch remote control off at once")]
    Off(OffArgs),
    #[command(about = "Mode, keys, time limit, the last requests and this Mac's report key")]
    Status,
    #[command(
        about = "Take the same signed requests over SSH too, from a key that can start nothing but heimr"
    )]
    Direct {
        #[command(subcommand)]
        cmd: DirectCmd,
    },
    #[command(hide = true)]
    Serve,
}

#[derive(Subcommand)]
enum DirectCmd {
    #[command(about = "Allow a key in ~/.ssh/authorized_keys to pass signed requests to heimr")]
    On {
        #[arg(
            long,
            value_name = "KEY",
            help = "Public key that heimr fleet key --direct shows on the other Mac: a .pub file or the key line"
        )]
        key: String,
        #[arg(
            long,
            value_name = "ADDRESSES",
            help = "Accept connections only from these addresses, e.g. 192.0.2.7,198.51.100.0/24; names are not accepted"
        )]
        from: Option<String>,
    },
    #[command(about = "Remove the lines heimr wrote to ~/.ssh/authorized_keys")]
    Off,
}

#[derive(clap::Args)]
struct OffArgs {
    #[arg(
        long,
        help = "Also delete the keys and the signer lines heimr made for remote control"
    )]
    forget_keys: bool,
    #[arg(
        short,
        long,
        requires = "forget_keys",
        help = "Delete them without asking"
    )]
    yes: bool,
    #[arg(
        long,
        requires = "forget_keys",
        help = "Delete them even if the last report of this Mac cannot be written to the repository"
    )]
    without_report: bool,
}

impl OffArgs {
    fn run(&self, ctx: &Ctx) -> Result<i32> {
        let forget = remote::Forget {
            keys: self.forget_keys,
            yes: self.yes,
            without_report: self.without_report,
        };
        remote::off_with(ctx, forget)
    }
}

#[derive(Subcommand)]
enum ProjectsCmd {
    #[command(about = "Register the folder of a repository under a name")]
    Add {
        #[arg(help = "Folder of a repository that is already on this Mac")]
        path: String,
        #[arg(
            long,
            value_name = "NAME",
            help = "Name for --project (default: the name of the folder)"
        )]
        name: Option<String>,
        #[arg(
            long,
            help = "Write control = true for this Mac into heimr.toml, so that heimr never changes it from this repository"
        )]
        control: bool,
    },
    #[command(about = "The projects of this Mac and its part in each")]
    List,
    #[command(about = "List a project under another name; its folder remains where it is")]
    Rename {
        #[arg(help = "Name as heimr projects list shows it")]
        old: String,
        #[arg(help = "New name for --project")]
        new: String,
    },
    #[command(about = "Remove a project from the list; its folder remains")]
    Remove {
        #[arg(help = "Name as heimr projects list shows it")]
        name: String,
    },
    #[command(about = "Give a project a base, the settings several projects share")]
    Base {
        #[arg(value_name = "PROJECT", help = "Name as heimr projects list shows it")]
        name: String,
        #[arg(
            help = "Folder with a committed base.toml, in a Git repository on this Mac",
            required_unless_present = "none"
        )]
        folder: Option<String>,
        #[arg(
            long,
            conflicts_with = "folder",
            help = "Remove the base, and remove base.toml from the project with a commit"
        )]
        none: bool,
        #[arg(
            long,
            short = 'y',
            conflicts_with = "folder",
            help = "With --none: commit without asking"
        )]
        yes: bool,
    },
    #[command(about = "Copy the base into the projects and commit it there")]
    UpdateBase {
        #[arg(
            value_name = "PROJECT",
            help = "Projects to update (default: all with a base)"
        )]
        projects: Vec<String>,
        #[arg(
            long,
            short = 'y',
            help = "Commit without asking, except where a copy may be newer than the base here"
        )]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum MachineCmd {
    #[command(about = "The Macs in heimr.toml, their profiles and what each sets itself")]
    List,
    #[command(about = "Add a [machine] section for a Mac")]
    Add {
        #[arg(help = "Computer name of the Mac, as System Settings shows it under General, About")]
        name: String,
        #[arg(
            long = "profile",
            value_name = "PROFILE",
            help = "Profile the Mac uses; give it several times for several"
        )]
        profiles: Vec<String>,
        #[arg(
            long,
            value_name = "DEST",
            help = "How heimr fleet reaches it, e.g. anna@studio.local"
        )]
        ssh: Option<String>,
    },
    #[command(
        about = "Give a Mac another name, in heimr.toml, in the files folders and in what heimr keeps on this Mac"
    )]
    Rename {
        #[arg(help = "Name it has in heimr.toml")]
        old: String,
        #[arg(help = "New name")]
        new: String,
        #[arg(
            long,
            help = "On a Mac whose new name was set on another Mac: leave heimr.toml unchanged and adopt the name here"
        )]
        follow: bool,
        #[arg(
            long,
            conflicts_with = "follow",
            help = "On the Mac that continues under the old name: note that the rename was for another one, and change nothing else"
        )]
        keep: bool,
        #[arg(long, short = 'y', help = "Rename without asking")]
        yes: bool,
    },
    #[command(about = "Remove the section of a Mac and its files folder from the repository")]
    Remove {
        #[arg(help = "Name it has in heimr.toml")]
        name: String,
        #[arg(long, short = 'y', help = "Remove without asking")]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    #[command(about = "The profiles in heimr.toml, the Macs that use them and what they set")]
    List,
    #[command(about = "Add an empty profile")]
    Add {
        #[arg(help = "Name of the new profile")]
        name: String,
    },
    #[command(about = "Give a profile another name, also in the list of every Mac that uses it")]
    Rename {
        #[arg(help = "Name it has in heimr.toml")]
        old: String,
        #[arg(help = "New name")]
        new: String,
        #[arg(long, short = 'y', help = "Rename without asking")]
        yes: bool,
    },
    #[command(about = "Remove a profile and its files folder from the repository")]
    Remove {
        #[arg(help = "Name it has in heimr.toml")]
        name: String,
        #[arg(long, help = "Take it from the Macs that use it as well")]
        unassign: bool,
        #[arg(long, short = 'y', help = "Remove without asking")]
        yes: bool,
    },
    #[command(about = "Give a profile to one or more Macs")]
    Assign {
        #[arg(help = "Name of the profile")]
        profile: String,
        #[arg(
            required = true,
            value_name = "MACHINE",
            help = "Macs that should use it"
        )]
        machines: Vec<String>,
    },
    #[command(about = "Take a profile from one or more Macs")]
    Unassign {
        #[arg(help = "Name of the profile")]
        profile: String,
        #[arg(
            required = true,
            value_name = "MACHINE",
            help = "Macs that should no longer use it"
        )]
        machines: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    #[command(
        about = "Update heimr only to releases signed by one of these keys; the keys named replace the list"
    )]
    Trust {
        #[arg(
            value_name = "KEY",
            required_unless_present_any = ["list", "remove"],
            conflicts_with_all = ["list", "remove"],
            help = "Public key that signs releases, as a .pub file or a key line; give several to trust more than one"
        )]
        keys: Vec<String>,
        #[arg(long, conflicts_with = "remove", help = "Show the trusted keys")]
        list: bool,
        #[arg(
            long,
            value_name = "KEY",
            help = "Stop trusting this key, given as its fingerprint, name, .pub file or key line"
        )]
        remove: Vec<String>,
        #[arg(short, long, requires = "remove", help = "Do not ask")]
        yes: bool,
    },
}

fn serves_unwatched(cmd: &Cmd) -> bool {
    let serves = matches!(
        cmd,
        Cmd::Remote {
            cmd: RemoteCmd::Serve
        }
    );
    let runs = matches!(
        cmd,
        Cmd::Agent {
            cmd: AgentCmd::Run { .. } | AgentCmd::Tick | AgentCmd::Poll
        } | Cmd::Remote {
            cmd: RemoteCmd::Setup { .. }
        }
    );
    if serves || runs {
        agent::keep_git_plain(&RealSystem);
    }
    serves
}

fn main() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let raw: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let args: Vec<String> = raw
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let (choice, early) = early_flags(&args);
    let mut cli = match Cli::try_parse_from(&raw) {
        Ok(c) => c,
        Err(e) => {
            heimr::ui::init(choice, early);
            heimr::ui::set_prefix(early_prefix(&args));
            std::process::exit(clap_exit(e, &args));
        }
    };
    heimr::ui::init(
        choice,
        heimr::ui::Flags {
            quiet: cli.quiet,
            wide: cli.wide,
            verbose: cli.verbose,
        },
    );
    let serves = serves_unwatched(&cli.cmd);
    if serves {
        std::process::exit(serve(&cli));
    }
    pick_where_you_stand(&RealSystem, &mut cli);
    heimr::ui::set_prefix(invocation(&cli));
    if let Some(name) = project_of(&cli) {
        heimr::ui::set_project(name);
    }
    heimr::ui::title_start(&title_of(&raw));
    let code = match run(cli) {
        Ok(c) => c,
        Err(e) => {
            heimr::ui::failure(&heimr::ui::Failure::from_error(&e));
            if e.downcast_ref::<heimr::ui::NotFound>().is_some() {
                4
            } else if e.downcast_ref::<heimr::ui::WrongUse>().is_some() {
                2
            } else {
                1
            }
        }
    };
    heimr::ui::finish();
    heimr::ui::title_end();
    std::process::exit(code);
}

fn serve(cli: &Cli) -> i32 {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    use remote::direct;
    let ctx = Ctx::without_config(
        &RealSystem,
        cli.repo.clone(),
        cli.machine.clone(),
        cli.state.clone(),
    );
    let Ok(mut ctx) = ctx else {
        return 1;
    };
    ctx.takes_its_name_from_the_repository();
    direct::serve(
        &ctx,
        &mut direct::Caller {
            hear: &mut || direct::hear(std::io::stdin(), direct::MAX_MESSAGE, direct::HEAR_SECS),
            say: &mut heimr::ui::reply,
        },
    )
}

fn project_of(cli: &Cli) -> Option<String> {
    let elsewhere = matches!(
        cli.cmd,
        Cmd::Projects { .. }
            | Cmd::Init { .. }
            | Cmd::Bootstrap { .. }
            | Cmd::LoginItems
            | Cmd::MergeDriver { .. }
    );
    if elsewhere || cli.cmd.all_projects() {
        return None;
    }
    heimr::projects::current(&RealSystem, cli.project.as_deref(), cli.repo.clone())
}

fn one_state_each(cli: &Cli) -> Result<()> {
    if cli.project.is_some() || cli.repo.is_some() {
        return Err(heimr::ui::wrong_use(
            "--all-projects reads every project; leave out --project and --repo",
        ));
    }
    if cli.state.is_some() || is_set("HEIMR_STATE") {
        return Err(heimr::ui::wrong_use(
            "--all-projects uses the state file of each project; leave out --state and HEIMR_STATE",
        ));
    }
    Ok(())
}

fn pick_project(sys: &dyn heimr::system::System, cli: &mut Cli) -> Result<()> {
    if cli.cmd.all_projects() {
        return one_state_each(cli);
    }
    let Some(name) = &cli.project else {
        return Ok(());
    };
    if cli.repo.is_some() {
        return Err(heimr::ui::wrong_use(
            "--project and --repo both name a repository; use one of them",
        ));
    }
    if matches!(
        cli.cmd,
        Cmd::Projects { .. } | Cmd::Init { .. } | Cmd::Bootstrap { .. } | Cmd::LoginItems
    ) {
        return Err(heimr::ui::wrong_use(
            "--project selects a listed repository, and this command works without one",
        ));
    }
    cli.repo = Some(heimr::projects::path_of(sys, name)?);
    Ok(())
}

fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

fn pick_where_you_stand(sys: &RealSystem, cli: &mut Cli) {
    let for_agent = match &cli.cmd {
        Cmd::Remote {
            cmd: RemoteCmd::Off(_) | RemoteCmd::Status,
        } => false,
        Cmd::Agent {
            cmd: AgentCmd::Uninstall | AgentCmd::Status,
        } => true,
        _ => return,
    };
    if cli.repo.is_some() || cli.project.is_some() || is_set("HEIMR_REPO") {
        return;
    }
    let Ok(usual) = Ctx::without_config(sys, None, cli.machine.clone(), cli.state.clone()) else {
        return;
    };
    let stood_in = if cli.state.is_some() || is_set("HEIMR_STATE") {
        None
    } else if for_agent {
        remote::permitted_or_worked_here(&usual)
    } else {
        remote::permitted_here(&usual)
    };
    let Some(repo) = stood_in.or_else(|| nearest_known(&usual, for_agent)) else {
        return;
    };
    if usual.sys.resolve(&repo) == usual.sys.resolve(&usual.repo) {
        return;
    }
    heimr::ui::note(&format!(
        "this is about the repository in {}",
        heimr::ui::tilde(&usual.home, &repo)
    ));
    cli.repo = Some(repo);
}

fn nearest_known(usual: &Ctx, for_agent: bool) -> Option<PathBuf> {
    let here = std::env::current_dir().is_ok_and(|dir| dir == usual.repo);
    let found = here || usual.sys.exists(&usual.config_path());
    if found || usual.sys.exists(&remote::grant_path(usual)) {
        return None;
    }
    heimr::ctx::repo_above_here(usual.sys).or_else(|| {
        let elsewhere = (!for_agent).then(|| agent::repository_elsewhere(usual))?;
        elsewhere.map(PathBuf::from)
    })
}

fn title_of(raw: &[std::ffi::OsString]) -> String {
    use clap::CommandFactory;
    let mut words = vec!["heimr".to_string()];
    if let Ok(found) = Cli::command().try_get_matches_from(raw) {
        let mut at = found.subcommand();
        while let Some((name, inner)) = at {
            words.push(name.to_string());
            at = inner.subcommand();
        }
    }
    words.join(" ")
}

const REPEATED: [&str; 4] = ["--repo", "--project", "--machine", "--state"];

fn invocation(cli: &Cli) -> String {
    let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
    prefix(&[
        path(&cli.repo),
        cli.project.clone(),
        cli.machine.clone(),
        path(&cli.state),
    ])
}

fn prefix(values: &[Option<String>; 4]) -> String {
    let mut words = vec!["heimr".to_string()];
    for (name, value) in REPEATED.iter().zip(values) {
        if let Some(value) = value {
            words.push(format!("{name} {}", heimr::output::shell_quote(value)));
        }
    }
    words.join(" ")
}

fn acquire_lock(ctx: &Ctx, cmd: &Cmd) -> Result<Option<(heimr::system::Lock, bool)>> {
    let path = heimr::state::lock_path(&ctx.state_path);
    let started = Instant::now();
    let mut waited = false;
    let mut notice = None;
    loop {
        if let Some(lock) = ctx.sys.try_lock(&path)? {
            note_holder(&path);
            return Ok(Some((lock, waited)));
        }
        waited = true;
        let behind_agent = !cmd.unattended() && agent_holds(&path);
        if started.elapsed() >= patience(cmd, behind_agent) {
            return Ok(None);
        }
        if behind_agent && notice.is_none() && started.elapsed() >= SHORT_WAIT {
            notice = Some(waiting_notice());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn patience(cmd: &Cmd, behind_agent: bool) -> Duration {
    let agent_run = matches!(
        cmd,
        Cmd::Agent {
            cmd: AgentCmd::Run { .. }
        }
    );
    match (agent_run, behind_agent) {
        (true, _) => Duration::from_secs(120),
        (false, true) => Duration::from_secs(30),
        (false, false) => SHORT_WAIT,
    }
}

fn waiting_notice() -> heimr::ui::Spinner {
    let text = "waiting for the agent to finish its run";
    if !heimr::ui::err().tty {
        heimr::ui::progress(text);
    }
    heimr::ui::Spinner::start(text)
}

fn agent_holds(path: &std::path::Path) -> bool {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .windows(2)
        .any(|w| w[0] == "agent" && matches!(w[1], "run" | "tick"))
}

fn note_holder(path: &std::path::Path) {
    let raw: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let command = title_of(&raw);
    let _ = std::fs::write(path, format!("{} {command}\n", std::process::id()));
}

fn lock_holder(ctx: &Ctx) -> String {
    let path = heimr::state::lock_path(&ctx.state_path);
    let text = std::fs::read_to_string(path).unwrap_or_default();
    match text.trim().split_once(' ') {
        Some((pid, command)) if pid.parse::<u32>().is_ok() && !command.is_empty() => {
            format!(": {command}, process {pid}")
        }
        _ => " (the agent or a second terminal)".to_string(),
    }
}

fn load_ctx<'a>(sys: &'a RealSystem, cli: &Cli, new_machine_ok: bool) -> Result<Ctx<'a>> {
    let loaded = Ctx::load_with(
        sys,
        cli.repo.clone(),
        cli.machine.clone(),
        cli.state.clone(),
        new_machine_ok,
    );
    match loaded {
        Err(e) if cli.cmd.checks_the_mac() && e.is::<heimr::ctx::NoRepo>() => Ctx::without_config(
            sys,
            cli.repo.clone(),
            cli.machine.clone(),
            cli.state.clone(),
        ),
        Err(e) if cli.cmd.works_without_config() => {
            let why = format!("{e:#}");
            heimr::ui::warn(&format!(
                "{}; this command does not need the repository and continues without it",
                why.lines().next().unwrap_or_default()
            ));
            Ctx::without_config(
                sys,
                cli.repo.clone(),
                cli.machine.clone(),
                cli.state.clone(),
            )
        }
        Err(e) if matches!(cli.cmd, Cmd::Sync { .. }) || cli.cmd.runs_by_itself() => {
            let earlier = Ctx::from_history(
                sys,
                cli.repo.clone(),
                cli.machine.clone(),
                cli.state.clone(),
            );
            let Some(ctx) = earlier else {
                return only_to_report(sys, cli).ok_or(e);
            };
            if !cli.cmd.polls() {
                heimr::ui::warn(&format!(
                    "{}; {} a newer commit first",
                    format!("{e:#}").lines().next().unwrap_or_default(),
                    repo::LOOKS_FOR
                ));
            }
            Ok(ctx)
        }
        Ok(ctx) if ctx.waits_for_section() => {
            let commits = matches!(cli.cmd, Cmd::Commit(_));
            if commits && !repo::waiting_commits_name(&ctx, &ctx.machine) {
                return Err(ctx.no_such_section());
            }
            tell_missing_section(&ctx, &cli.cmd);
            Ok(ctx)
        }
        other => other,
    }
}

fn only_to_report<'a>(sys: &'a RealSystem, cli: &Cli) -> Option<Ctx<'a>> {
    if !cli.cmd.runs_by_itself() {
        return None;
    }
    let ctx = Ctx::from_the_last_commit(
        sys,
        cli.repo.clone(),
        cli.machine.clone(),
        cli.state.clone(),
    )?;
    (!ctx.has_no_section() || agent::lost_its_section(&ctx)).then_some(ctx)
}

fn tell_missing_section(ctx: &Ctx, cmd: &Cmd) {
    let then = match cmd {
        Cmd::Sync { .. } => format!("{} it in newer commits first", repo::LOOKS_FOR),
        Cmd::Commit(_) => {
            "the commit does without one, most other commands here do not".to_string()
        }
        _ => return,
    };
    heimr::ui::warn(&format!(
        "no {section} section in {} (known: {}); {then}",
        heimr::ctx::CONFIG_FILE,
        ctx.config.machine_names().join(", "),
        section = heimr::tomlutil::machine_header(&ctx.machine)
    ));
}

fn at_terminal() -> bool {
    std::io::stdin().is_terminal()
        && (std::io::stdout().is_terminal() || std::io::stderr().is_terminal())
}

fn asks_with_a_table(cli: &Cli) -> bool {
    can_ask(cli) && heimr::ui::out().tty
}

fn can_ask(cli: &Cli) -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && !cli.quiet
}

fn as_the_agent_knows_it<'a>(ctx: Ctx<'a>) -> Result<Ctx<'a>> {
    let known =
        agent::installed_machine(&ctx).filter(|name| ctx.config.root.machine.contains_key(name));
    let Some(name) = known else {
        return Ok(ctx);
    };
    heimr::ui::note(&format!(
        "the agent on this Mac was installed as {name}, so it keeps that name"
    ));
    Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        Some(name),
        Some(ctx.state_path.clone()),
    )
}

fn with_a_new_name<'a>(ctx: Ctx<'a>, cmd: &Cmd, new_machine_ok: bool) -> Result<Option<Ctx<'a>>> {
    let Ok(state) = State::load(ctx.sys, &ctx.state_path) else {
        return Ok(Some(ctx));
    };
    let silent = cmd.runs_by_itself().then(|| machines::silent(&ctx, &state));
    if let Some(failure) = silent.flatten() {
        heimr::ui::failure(&failure);
        return Ok(None);
    }
    let held = machines::called_anew(&ctx, &state).filter(|_| new_machine_ok);
    let name = held.as_ref().and_then(|held| held.new_name());
    let Some(name) = name.filter(|name| !ctx.config.root.machine.contains_key(*name)) else {
        return Ok(Some(ctx));
    };
    let at = (Some(ctx.repo.clone()), Some(ctx.state_path.clone()));
    Ctx::load_with(ctx.sys, at.0, Some(name.into()), at.1, true).map(Some)
}

fn usable_ctx<'a>(sys: &'a RealSystem, cli: &Cli) -> Result<Option<Ctx<'a>>> {
    let new_machine_ok = matches!(&cli.cmd, Cmd::Capture(c) if c.to.as_deref() == Some("here"));
    let may_arrive = matches!(
        cli.cmd,
        Cmd::Sync { .. } | Cmd::Machine { .. } | Cmd::Commit(_) | Cmd::Undo(_)
    );
    let loaded = load_ctx(sys, cli, new_machine_ok || may_arrive)?;
    let Some(mut ctx) = with_a_new_name(loaded, &cli.cmd, new_machine_ok)? else {
        return Ok(None);
    };
    if ctx.machine_unknown() && cli.cmd.starts_the_agent() {
        ctx = as_the_agent_knows_it(ctx)?;
    }
    ctx.interactive = can_ask(cli) && !cli.cmd.unattended();
    ctx.terminal = at_terminal();
    let acts = cli.cmd.writes() || cli.cmd.unattended();
    let guarded = cli.cmd.writes() || cli.cmd.changes_this_mac();
    if let Some(name) = guarded.then(|| ctx.controller()).flatten() {
        heimr::ui::failure(&controls_only_failure(&ctx, &name));
        return Ok(None);
    }
    if let Some(text) = commands::too_old(&ctx).filter(|_| cli.cmd.writes()) {
        heimr::ui::failure(&too_old_failure(&ctx, text));
        return Ok(None);
    }
    let does_without = new_machine_ok
        || matches!(cli.cmd, Cmd::Undo(_))
        || (cli.cmd.unattended() && agent::lost_its_section(&ctx));
    if ctx.machine_unknown() && (acts || cli.cmd.starts_the_agent()) && !does_without {
        let state = State::load(sys, &ctx.state_path).ok();
        let held = state.and_then(|state| heimr::machines::held(&ctx, &state));
        heimr::ui::failure(&match held {
            Some(held) => held.failure(),
            None => unknown_machine_failure(&ctx),
        });
        return Ok(None);
    }
    Ok(Some(ctx))
}

fn load_state(sys: &RealSystem, ctx: &Ctx, cmd: &Cmd) -> Result<State> {
    let loaded = if cmd.read_only() {
        State::load_unlocked(sys, &ctx.state_path)
    } else {
        State::load(sys, &ctx.state_path)
    };
    match loaded {
        Err(e) if cmd.works_without_state() => {
            if !cmd.polls() {
                heimr::ui::warn(&format!("{e:#}; this command continues without it"));
            }
            Ok(State::empty(&ctx.state_path))
        }
        other => other,
    }
}

fn holds_back(ctx: &Ctx, state: &State, cmd: &Cmd) -> Option<heimr::ui::Failure> {
    let compares_another = cmd.read_only() && state.keeps_out();
    if cmd.goes_by_the_section() && !compares_another {
        let held = heimr::machines::held(ctx, state);
        if let Some(held) = held.filter(|held| held.has_section() || !cmd.read_only()) {
            let mut failure = held.failure();
            let layer = held.other_layer().filter(|_| cmd.takes_another_layer());
            failure.why.extend(layer);
            return Some(failure);
        }
    }
    let another = heimr::machines::belongs_to_another(ctx, state);
    another.filter(|_| cmd.needs_the_state())
}

fn refuse_json(cli: &Cli) -> Result<()> {
    if cli.json && !cli.cmd.prints_json() {
        return Err(heimr::ui::wrong_use(if cli.cmd.all_projects() {
            "--all-projects has no --json; heimr --project NAME fleet status --json prints one repository"
        } else {
            "--json is available for status, plan, login-items, services list, default-app list, machine list, profile list, fleet status, fleet plan and fleet doctor only"
        }));
    }
    Ok(())
}

fn run(mut cli: Cli) -> Result<i32> {
    refuse_json(&cli)?;
    let sys = RealSystem;
    pick_project(&sys, &mut cli)?;
    if let Some(code) = without_repo(&sys, &cli, at_terminal())? {
        return Ok(code);
    }
    let Some(mut ctx) = usable_ctx(&sys, &cli)? else {
        return Ok(1);
    };
    let exclusive = !cli.cmd.read_only();
    let _lock = if exclusive {
        match acquire_lock(&ctx, &cli.cmd)? {
            Some((file, false)) => Some(file),
            Some((file, true)) => {
                let Some(fresh) = usable_ctx(&sys, &cli)? else {
                    return Ok(1);
                };
                ctx = fresh;
                Some(file)
            }
            None if cli.cmd.unattended() => {
                heimr::ui::done(
                    heimr::ui::Mark::Skip,
                    "Another heimr run is active; this one is skipped.",
                );
                return Ok(0);
            }
            None => anyhow::bail!(
                "another heimr run is active{}; try again when it is done",
                lock_holder(&ctx)
            ),
        }
    } else {
        None
    };
    if exclusive {
        heimr::areas::services::forget_ended_steps(&ctx);
    }
    if exclusive && !cli.json {
        commands::recover_trust(&ctx);
    }
    if exclusive {
        heimr::machines::left::settle_without_files(&ctx);
        heimr::machines::settle_the_name(&ctx);
    }
    let mut state = load_state(&sys, &ctx, &cli.cmd)?;
    read_state_as(&ctx, &mut state, &cli.cmd, cli.json);
    if let Some(failure) = holds_back(&ctx, &state, &cli.cmd) {
        heimr::ui::failure(&failure);
        return Ok(1);
    }
    let settles = exclusive && cli.cmd.may_settle_the_name();
    let code = dispatch(&sys, &mut ctx, &mut state, cli.cmd, cli.json);
    if exclusive {
        heimr::machines::settle_the_name(&ctx);
    }
    if let Some(fresh) = settles.then(|| repo::with_section(&ctx)).flatten() {
        machines::note_this_mac(&fresh);
    }
    code
}

impl Cmd {
    fn writes(&self) -> bool {
        matches!(
            self,
            Cmd::Apply(_)
                | Cmd::Undo(UndoArgs { list: false, .. })
                | Cmd::Capture(_)
                | Cmd::Prune(_)
                | Cmd::Record(_)
                | Cmd::Headless { .. }
                | Cmd::Sudo { .. }
                | Cmd::Files {
                    cmd: FilesCmd::Refresh { .. }
                }
                | Cmd::Services {
                    cmd: ServicesCmd::Start { .. }
                        | ServicesCmd::Stop { .. }
                        | ServicesCmd::Restart { .. }
                        | ServicesCmd::Remove { stop: true, .. }
                }
        )
    }

    fn may_settle_the_name(&self) -> bool {
        let by_a_person = matches!(
            self,
            Cmd::Apply(_) | Cmd::Capture(_) | Cmd::Sync { .. } | Cmd::Commit(_)
        );
        by_a_person || self.unattended()
    }

    fn takes_another_layer(&self) -> bool {
        self.goes_by_the_section()
            && !self.read_only()
            && !self.writes()
            && !matches!(self, Cmd::Commit(_))
    }

    fn needs_the_state(&self) -> bool {
        matches!(
            self,
            Cmd::Apply(_)
                | Cmd::Undo(UndoArgs { list: false, .. })
                | Cmd::Files {
                    cmd: FilesCmd::Add { .. }
                }
        )
    }

    fn goes_by_the_section(&self) -> bool {
        match self {
            Cmd::Status(_) | Cmd::Diff { .. } | Cmd::Plan(_) => true,
            Cmd::Add(_)
            | Cmd::Import(_)
            | Cmd::Remove(_)
            | Cmd::Ignore(_)
            | Cmd::Unignore(_)
            | Cmd::Set(_)
            | Cmd::Unset(_)
            | Cmd::Reset(_)
            | Cmd::Services { .. }
            | Cmd::DefaultApp { .. }
            | Cmd::Dock { .. }
            | Cmd::Files { .. }
            | Cmd::Cask { .. }
            | Cmd::Commit(_) => !self.read_only(),
            _ => self.writes() && !matches!(self, Cmd::Undo(_)),
        }
    }

    fn prints_json(&self) -> bool {
        match self {
            Cmd::Status(_) | Cmd::Plan(_) | Cmd::LoginItems => true,
            Cmd::Services { cmd } => matches!(cmd, ServicesCmd::List),
            Cmd::DefaultApp { cmd } => matches!(cmd, DefaultAppCmd::List),
            Cmd::Machine { cmd } => matches!(cmd, MachineCmd::List),
            Cmd::Profile { cmd } => matches!(cmd, ProfileCmd::List),
            Cmd::Fleet { cmd } => {
                let counts = matches!(
                    cmd,
                    FleetCmd::Status { .. } | FleetCmd::Plan { .. } | FleetCmd::Doctor { .. }
                );
                counts && !self.all_projects()
            }
            _ => false,
        }
    }

    fn all_projects(&self) -> bool {
        matches!(
            self,
            Cmd::Fleet {
                cmd: FleetCmd::Status {
                    all_projects: true,
                    ..
                }
            } | Cmd::Uninstall(UninstallArgs {
                all_projects: true,
                ..
            })
        )
    }

    fn changes_this_mac(&self) -> bool {
        matches!(
            self,
            Cmd::Upgrade(_)
                | Cmd::Agent {
                    cmd: AgentCmd::Install { .. }
                }
                | Cmd::Remote {
                    cmd: RemoteCmd::Setup { .. } | RemoteCmd::Allow { .. }
                }
        ) || self.opens_direct()
    }

    fn opens_direct(&self) -> bool {
        matches!(
            self,
            Cmd::Remote {
                cmd: RemoteCmd::Direct {
                    cmd: DirectCmd::On { .. }
                }
            }
        )
    }

    fn starts_the_agent(&self) -> bool {
        self.changes_this_mac() && !matches!(self, Cmd::Upgrade(_)) && !self.opens_direct()
    }

    fn works_without_config(&self) -> bool {
        matches!(
            self,
            Cmd::Agent {
                cmd: AgentCmd::Uninstall | AgentCmd::Status
            } | Cmd::Remote {
                cmd: RemoteCmd::Off(_)
                    | RemoteCmd::Status
                    | RemoteCmd::Prepare { url: Some(_) }
                    | RemoteCmd::Direct {
                        cmd: DirectCmd::Off
                    }
            } | Cmd::Undo(_)
        )
    }

    fn works_without_state(&self) -> bool {
        match self {
            Cmd::Undo(args) => args.list,
            _ => {
                self.works_without_config()
                    || self.runs_by_itself()
                    || matches!(self, Cmd::Doctor { .. })
            }
        }
    }

    fn checks_the_mac(&self) -> bool {
        matches!(self, Cmd::Doctor { remote: false, .. })
    }

    fn polls(&self) -> bool {
        matches!(
            self,
            Cmd::Agent {
                cmd: AgentCmd::Poll
            }
        )
    }

    fn runs_by_itself(&self) -> bool {
        self.polls() || self.unattended()
    }

    fn unattended(&self) -> bool {
        matches!(
            self,
            Cmd::Agent {
                cmd: AgentCmd::Run { .. } | AgentCmd::Tick
            }
        )
    }

    fn read_only(&self) -> bool {
        match self {
            Cmd::Fleet { cmd } => !matches!(cmd, FleetCmd::Add(_) | FleetCmd::Remove(_)),
            _ => matches!(
                self,
                Cmd::Status(_)
                    | Cmd::Diff { .. }
                    | Cmd::Plan(_)
                    | Cmd::Undo(UndoArgs { list: true, .. })
                    | Cmd::Check { .. }
                    | Cmd::Config
                    | Cmd::Search(_)
                    | Cmd::Doctor { .. }
                    | Cmd::Docs { check: true }
                    | Cmd::Cask { cmd: CaskCmd::List }
                    | Cmd::Files {
                        cmd: FilesCmd::List
                    }
                    | Cmd::Dock { cmd: DockCmd::List }
                    | Cmd::Services {
                        cmd: ServicesCmd::List
                    }
                    | Cmd::DefaultApp {
                        cmd: DefaultAppCmd::List
                    }
                    | Cmd::Machine {
                        cmd: MachineCmd::List
                    }
                    | Cmd::Profile {
                        cmd: ProfileCmd::List
                    }
                    | Cmd::Hook {
                        cmd: HookCmd::Status
                    }
                    | Cmd::Agent {
                        cmd: AgentCmd::Status
                            | AgentCmd::Poll
                            | AgentCmd::Key
                            | AgentCmd::Signers { .. }
                    }
                    | Cmd::Remote {
                        cmd: RemoteCmd::Prepare { .. }
                            | RemoteCmd::Allow { .. }
                            | RemoteCmd::Off(_)
                            | RemoteCmd::Status
                            | RemoteCmd::Direct { .. }
                    }
                    | Cmd::Release { .. }
            ),
        }
    }
}

fn without_repo(sys: &dyn heimr::system::System, cli: &Cli, terminal: bool) -> Result<Option<i32>> {
    match &cli.cmd {
        Cmd::MergeDriver {
            base,
            ours,
            theirs,
            prefer: side,
            tally,
            path,
            count,
        } => {
            let counted = match (path, count) {
                (Some(p), Some(c)) => p == c,
                _ => true,
            };
            repo::merge_driver(
                sys,
                repo::MergeFiles { base, ours, theirs },
                prefer(side.as_deref())?,
                tally.as_deref().filter(|_| counted),
            )
            .map(Some)
        }
        Cmd::Init { source: None, new } if !*new => Err(heimr::ui::wrong_use(
            "heimr init takes the Git URL or path of a config repository; `heimr init --new` starts one when there is none yet",
        )),
        Cmd::Init { source, new } => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            let init = repo::Init {
                source: source.as_deref(),
                new: *new,
                into: cli.repo.clone(),
                machine: cli.machine.clone(),
                state: cli.state.clone(),
                binary: &bin,
            };
            repo::init(sys, init).map(Some)
        }
        Cmd::Bootstrap {
            ssh_key,
            no_wait,
            yes,
        } => {
            let options = bootstrap::BootstrapOptions {
                interactive: terminal,
                asks: can_ask(cli),
                wait: !no_wait,
                yes: *yes,
            };
            bootstrap::run(sys, ssh_key.as_deref(), options).map(Some)
        }
        Cmd::Projects { cmd } => projects_command(sys, cli, cmd).map(Some),
        Cmd::LoginItems => login_items_command(sys, cli).map(Some),
        Cmd::Uninstall(args) => args.run(sys, cli).map(Some),
        Cmd::Check { staged: true } => Ok(before_a_commit(sys, cli)),
        cmd if cmd.all_projects() => {
            heimr::overview::status(sys, cli.machine.as_deref()).map(Some)
        }
        _ => Ok(None),
    }
}

fn before_a_commit(sys: &dyn heimr::system::System, cli: &Cli) -> Option<i32> {
    heimr::hook::anchor_worktree(sys);
    let repo = cli.repo.as_deref()?;
    if !heimr::hook::nothing_to_check(sys, repo) {
        return None;
    }
    heimr::ui::done(
        heimr::ui::Mark::Skip,
        "This branch has no heimr.toml; nothing to check.",
    );
    Some(0)
}

fn login_items_command(sys: &dyn heimr::system::System, cli: &Cli) -> Result<i32> {
    use heimr::login_items::{show, Asks, Options};
    let asks = if can_ask(cli) {
        Asks::InTerminal
    } else {
        Asks::Never
    };
    let json = cli.json;
    show(sys, Options { json, asks })
}

fn projects_command(sys: &dyn heimr::system::System, cli: &Cli, cmd: &ProjectsCmd) -> Result<i32> {
    use heimr::projects;
    match cmd {
        ProjectsCmd::Add {
            path,
            name,
            control,
        } => projects::add(
            sys,
            &projects::Add {
                path,
                name: name.as_deref(),
                control: *control,
                machine: cli.machine.clone(),
                interactive: can_ask(cli),
            },
        ),
        ProjectsCmd::List => projects::list(sys, cli.machine.clone()),
        ProjectsCmd::Rename { old, new } => projects::rename(sys, old, new),
        ProjectsCmd::Remove { name } => projects::remove(sys, name),
        ProjectsCmd::Base {
            name, folder, yes, ..
        } => match folder {
            Some(folder) => projects::set_base(sys, name, folder),
            None => projects::drop_base(
                sys,
                &projects::NoBase {
                    name,
                    yes: *yes,
                    interactive: asks_with_a_table(cli),
                },
            ),
        },
        ProjectsCmd::UpdateBase { projects, yes } => projects::update_bases(
            sys,
            &projects::Update {
                names: projects,
                yes: *yes,
                interactive: asks_with_a_table(cli),
                state: cli.state.clone(),
            },
        ),
    }
}

fn read_state_as(ctx: &Ctx, state: &mut State, cmd: &Cmd, json: bool) {
    state.read_as(ctx.reader(cmd.read_only()));
    let shows = matches!(*cmd, Cmd::Status(_) | Cmd::Diff { .. } | Cmd::Plan(_));
    if state.keeps_out() && shows && !json {
        heimr::ui::note(&match state.owner() {
            Some(owner) => format!(
                "the state remembered on this Mac belongs to {owner}; as {} heimr compares but remembers nothing",
                ctx.machine
            ),
            None => format!(
                "{} is not this Mac's name, so heimr compares but remembers nothing",
                ctx.machine
            ),
        });
    }
}

fn controls_only_failure(ctx: &Ctx, name: &str) -> heimr::ui::Failure {
    heimr::ui::Failure {
        what: format!("{name} only controls the other Macs of this repository"),
        why: vec![format!(
            "heimr.toml in {} has control = true for it, so heimr changes nothing on this Mac from here and takes nothing from it; nothing was run",
            heimr::ui::tilde(&ctx.home, &ctx.repo)
        )],
        commands: vec!["heimr fleet status".into()],
    }
}

fn unknown_machine_failure(ctx: &Ctx) -> heimr::ui::Failure {
    let known = ctx.config.machine_names();
    let mut commands: Vec<String> = known
        .iter()
        .map(|m| format!("heimr --machine {} status", heimr::output::shell_quote(m)))
        .collect();
    commands.push("heimr capture --to here".into());
    let sections = if known.len() == 1 {
        "there is a section for"
    } else {
        "there are sections for"
    };
    heimr::ui::Failure {
        what: format!(
            "This Mac is called {:?}, and heimr.toml has no [machine] section of that name",
            ctx.machine
        ),
        why: vec![
            format!(
                "{sections} {}; without one of its own, this Mac would follow the shared layer alone, so nothing is changed",
                known.join(", ")
            ),
            "--machine or HEIMR_MACHINE names the section to use; heimr capture --to here adds one for this name".into(),
            format!(
                "if another Mac renamed the section, heimr machine rename {} <new name> follows it here",
                heimr::output::quoted_names(&[&ctx.machine])
            ),
        ],
        commands,
    }
}

fn too_old_failure(ctx: &Ctx, text: String) -> heimr::ui::Failure {
    heimr::ui::Failure {
        what: text,
        why: vec![
            format!(
                "an older heimr could misread settings it does not support yet, so {} stop; check, commit, sync and upgrade still work",
                commands::STOPPED_WHEN_TOO_OLD
            ),
            commands::unpacked_archive(ctx)
                .unwrap_or_else(|| "update heimr the way it was installed".into()),
        ],
        commands: commands::self_update_commands(ctx),
    }
}

fn headless_command(ctx: &Ctx, state: &mut State, cmd: HeadlessCmd) -> Result<i32> {
    match cmd {
        HeadlessCmd::On { to, auto_login } => {
            commands::headless_on(ctx, state, to.as_deref(), auto_login.as_deref())
        }
        HeadlessCmd::Off {
            to,
            forget: true,
            yes,
        } => commands::headless_forget(ctx, to.as_deref(), yes),
        HeadlessCmd::Off { to, .. } => commands::headless_off(ctx, to.as_deref()),
    }
}

fn dispatch(
    sys: &dyn heimr::system::System,
    ctx: &mut Ctx,
    state: &mut State,
    cmd: Cmd,
    json: bool,
) -> Result<i32> {
    match cmd {
        Cmd::Init { .. }
        | Cmd::Bootstrap { .. }
        | Cmd::MergeDriver { .. }
        | Cmd::LoginItems
        | Cmd::Uninstall(_)
        | Cmd::Projects { .. } => unreachable!(),
        Cmd::Machine { cmd } => machine_command(ctx, cmd, json),
        Cmd::Profile { cmd } => profile_command(ctx, cmd, json),
        Cmd::Cask { cmd } => cask_command(ctx, state, cmd),
        Cmd::Doctor { remote, interfaces } => {
            let checks = match (remote, interfaces) {
                (true, _) => doctor::Checks::Remote,
                (_, true) => doctor::Checks::Interfaces,
                _ => doctor::Checks::All,
            };
            doctor::doctor(ctx, checks)
        }
        Cmd::Status(args) => args.run(ctx, state, json),
        Cmd::Diff { area, filter } => {
            let (area, filter) = area_filter(area, filter);
            commands::diff(ctx, state, area.as_deref(), filter.as_deref())
        }
        Cmd::Plan(args) => args.run(ctx, state, json),
        Cmd::Apply(args) => args.run(ctx, state),
        Cmd::Undo(args) => args.run(ctx, state),
        Cmd::Upgrade(args) => args.run(ctx, state),
        Cmd::Capture(args) => args.run(ctx, state),
        Cmd::Record(args) => args.run(ctx),
        Cmd::Search(args) => args.run(ctx),
        Cmd::Add(args) => args.run(ctx, state),
        Cmd::Import(args) => args.run(ctx, state),
        Cmd::Remove(args) => args.run(ctx, state),
        Cmd::Ignore(args) => heimr::ignore::ignore(ctx, &args.names, &args.to),
        Cmd::Unignore(args) => heimr::ignore::unignore(ctx, &args.names, args.to.as_deref()),
        Cmd::Set(args) => args.run(ctx, state),
        Cmd::Unset(args) => args.run(ctx, state),
        Cmd::Reset(args) => args.run(ctx, state),
        Cmd::Dock { cmd } => dock_command(ctx, state, cmd),
        Cmd::Services { cmd } => services_command(ctx, state, cmd, json),
        Cmd::DefaultApp { cmd } => default_app_command(ctx, state, cmd, json),
        Cmd::Files { cmd } => files_command(ctx, state, cmd),
        Cmd::Prune(args) => args.run(ctx),
        Cmd::Docs { check } => heimr::docs::docs(ctx, check),
        Cmd::Check { staged } => check_command(ctx, staged),
        Cmd::Hook { cmd } => hook_command(sys, ctx, cmd),
        Cmd::Config => commands::config_info(ctx, state),
        Cmd::Sync {
            prefer: side,
            no_status,
        } => sync_command(ctx, state, side.as_deref(), no_status),
        Cmd::Commit(args) => args.run(ctx),
        Cmd::Agent { cmd } => agent_command(ctx, state, cmd),
        Cmd::Fleet { cmd } => fleet_command(ctx, state, (cmd, json)),
        Cmd::Remote { cmd } => remote_command(ctx, cmd),
        Cmd::Headless { cmd } => headless_command(ctx, state, cmd),
        Cmd::Sudo { cmd } => sudo_command(ctx, state, cmd),
        Cmd::Release { cmd } => release_command(ctx, cmd),
    }
}

fn release_command(ctx: &Ctx, cmd: ReleaseCmd) -> Result<i32> {
    let ReleaseCmd::Trust {
        keys,
        list,
        remove,
        yes,
    } = cmd;
    if list {
        return trusted_keys::list_release(ctx);
    }
    if remove.is_empty() {
        return heimr::release::trust(ctx, &keys);
    }
    let remove = trusted_keys::Remove { keys: &remove, yes };
    trusted_keys::remove_release(ctx, &remove)
}

fn sudo_command(ctx: &Ctx, state: &mut State, cmd: SudoCmd) -> Result<i32> {
    match cmd {
        SudoCmd::On { yes } => commands::sudo_on(ctx, state, yes),
        SudoCmd::Off { yes } => commands::sudo_off(ctx, state, yes),
    }
}

fn sync_command(
    ctx: &mut Ctx,
    state: &mut State,
    side: Option<&str>,
    no_status: bool,
) -> Result<i32> {
    let side = prefer(side)?;
    if no_status {
        repo::sync_commits(ctx, state, side)
    } else {
        repo::sync(ctx, state, side)
    }
}

fn machine_command(ctx: &Ctx, cmd: MachineCmd, json: bool) -> Result<i32> {
    use heimr::machines::{Add, Remove, Rename};
    match cmd {
        MachineCmd::List => machines::list(ctx, json),
        MachineCmd::Add {
            name,
            profiles,
            ssh,
        } => machines::add(
            ctx,
            &Add {
                name: &name,
                profiles: &profiles,
                ssh: ssh.as_deref(),
            },
        ),
        MachineCmd::Rename {
            old,
            new,
            keep: true,
            ..
        } => machines::keep(ctx, (&old, &new)),
        MachineCmd::Rename {
            old,
            new,
            follow,
            yes,
            ..
        } => machines::rename(
            ctx,
            &Rename {
                old: &old,
                new: &new,
                yes,
                follow,
            },
        ),
        MachineCmd::Remove { name, yes } => machines::remove(
            ctx,
            &Remove {
                name: &name,
                yes,
                trust_is_gone: false,
            },
        ),
    }
}

fn profile_command(ctx: &Ctx, cmd: ProfileCmd, json: bool) -> Result<i32> {
    use heimr::machines::Rename;
    use heimr::profiles::{self, Assign, Remove};
    match cmd {
        ProfileCmd::List => profiles::list(ctx, json),
        ProfileCmd::Add { name } => profiles::add(ctx, &name),
        ProfileCmd::Rename { old, new, yes } => profiles::rename(
            ctx,
            &Rename {
                old: &old,
                new: &new,
                yes,
                follow: false,
            },
        ),
        ProfileCmd::Remove {
            name,
            unassign,
            yes,
        } => profiles::remove(
            ctx,
            &Remove {
                name: &name,
                unassign,
                yes,
            },
        ),
        ProfileCmd::Assign { profile, machines } => profiles::assign(
            ctx,
            &Assign {
                profile: &profile,
                machines: &machines,
            },
        ),
        ProfileCmd::Unassign { profile, machines } => profiles::unassign(
            ctx,
            &Assign {
                profile: &profile,
                machines: &machines,
            },
        ),
    }
}

fn cask_command(ctx: &Ctx, state: &mut State, cmd: CaskCmd) -> Result<i32> {
    match cmd {
        CaskCmd::List => casks::list(ctx),
        CaskCmd::Pin {
            name,
            version,
            no_verify,
            to,
        } => casks::pin(
            ctx,
            state,
            casks::Pin::new(&name, &version).no_verify(no_verify),
            &to,
        ),
    }
}

fn dock_place<'a>(
    after: Option<&'a str>,
    before: Option<&'a str>,
    right: bool,
) -> edit::DockPlace<'a> {
    edit::DockPlace::default()
        .after(after)
        .before(before)
        .side(if right {
            DockSide::Right
        } else {
            DockSide::Left
        })
}

fn services_command(ctx: &Ctx, state: &mut State, cmd: ServicesCmd, json: bool) -> Result<i32> {
    let run = |state: &mut State, named: &ServiceNames, verb: Verb| {
        service_commands::run(ctx, state, named.named(), verb)
    };
    match cmd {
        ServicesCmd::List => service_commands::list(ctx, json),
        ServicesCmd::Add { named, to } => {
            service_commands::add(ctx, state, named.named(), to.as_deref())
        }
        ServicesCmd::Remove { named, stop, to } => {
            service_commands::remove(ctx, state, named.named(), to.as_deref(), stop)
        }
        ServicesCmd::Start { named } => run(state, &named, Verb::Start),
        ServicesCmd::Stop { named } => run(state, &named, Verb::Stop),
        ServicesCmd::Restart { named } => run(state, &named, Verb::Restart),
    }
}

fn default_app_command(
    ctx: &Ctx,
    state: &mut State,
    cmd: DefaultAppCmd,
    json: bool,
) -> Result<i32> {
    match cmd {
        DefaultAppCmd::List => default_app_commands::list(ctx, json),
        DefaultAppCmd::Set { kind, app, to } => {
            default_app_commands::set(ctx, state, &kind, &app, to.as_deref())
        }
        DefaultAppCmd::Unset { kind, to } => {
            default_app_commands::unset(ctx, state, &kind, to.as_deref())
        }
    }
}

impl ServiceNames {
    fn named(&self) -> service_commands::Named<'_> {
        service_commands::Named {
            names: &self.names,
            kind: match (self.brew, self.agent) {
                (true, _) => Some(ServiceKind::Brew),
                (_, true) => Some(ServiceKind::Agent),
                _ => None,
            },
        }
    }
}

fn dock_command(ctx: &Ctx, state: &mut State, cmd: DockCmd) -> Result<i32> {
    match cmd {
        DockCmd::List => edit::dock_list(ctx),
        DockCmd::Add {
            path,
            after,
            before,
            right,
            to,
        } => {
            let place = dock_place(after.as_deref(), before.as_deref(), right);
            edit::dock_add(ctx, state, &path, place, to.as_deref())
        }
        DockCmd::Move(args) => args.run(ctx, state),
        DockCmd::Remove { name, to } => edit::dock_remove(ctx, state, &name, to.as_deref()),
        DockCmd::Spacer {
            small,
            flex,
            after,
            before,
            right,
            to,
        } => {
            let kind = if small {
                "spacer:small"
            } else if flex {
                "spacer:flex"
            } else {
                "spacer"
            };
            let place = dock_place(after.as_deref(), before.as_deref(), right);
            edit::dock_spacer(ctx, state, kind, place, to.as_deref())
        }
    }
}

fn files_command(ctx: &Ctx, state: &mut State, cmd: FilesCmd) -> Result<i32> {
    match cmd {
        FilesCmd::List => edit::files_list(ctx),
        FilesCmd::Refresh { files } => heimr::secrets::commands::refresh(ctx, state, &files),
        FilesCmd::Remove {
            path,
            to,
            delete,
            force,
            yes,
        } => {
            let wish = edit::FileRemoval {
                to: to.as_deref(),
                delete: delete.then_some(heimr::file_delete::Delete { force }),
                yes,
            };
            edit::files_remove_and(ctx, state, &path, wish)
        }
        FilesCmd::Add {
            path,
            mode,
            early,
            secrets,
            plain,
            allow_text,
            exclude,
            follow,
            yes,
            to,
        } => {
            let options = edit::FileOptions::default()
                .exclude(&exclude)
                .follow(follow)
                .yes(yes)
                .mode(mode.as_deref())
                .early(early)
                .secrets(&secrets)
                .plain(plain)
                .allow_text(allow_text);
            edit::files_add(ctx, state, &path, options, to.as_deref())
        }
    }
}

fn check_command(ctx: &Ctx, staged: bool) -> Result<i32> {
    if !staged {
        for note in commands::trust_notes(ctx) {
            heimr::ui::note(&note);
        }
    }
    commands::check(ctx, staged)
}

fn hook_command(sys: &dyn heimr::system::System, ctx: &Ctx, cmd: HookCmd) -> Result<i32> {
    match cmd {
        HookCmd::Install => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            hook::install_command(ctx, &bin)
        }
        HookCmd::Uninstall => hook::uninstall(sys, &ctx.repo),
        HookCmd::Status => hook::status(sys, &ctx.repo, Some(ctx.state_path.clone())),
    }
}

fn agent_command(ctx: &mut Ctx, state: &mut State, cmd: AgentCmd) -> Result<i32> {
    match cmd {
        AgentCmd::Run { no_apply } => agent::run(ctx, state, !no_apply),
        AgentCmd::Install {
            interval,
            allow,
            domains,
            require_signed,
            signers,
            notify_headers,
            git_key,
            reset,
            background,
        } => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            let given = agent::Policy {
                allow,
                require_signed: require_signed || signers.is_some(),
                signers,
                notify_headers,
                domains,
                git_key,
                ..Default::default()
            };
            let policy = agent::carried_policy(ctx, given, reset)?;
            let interval = interval.or_else(|| reset.then(|| agent::fresh_interval(ctx)));
            let code = agent::install(ctx, interval, &bin, policy)?;
            if code != 0 || !background {
                heimr::background::tell_outdated(ctx);
                return Ok(code);
            }
            heimr::background::install(ctx, &bin)
        }
        AgentCmd::Tick => heimr::background::tick(ctx, state),
        AgentCmd::Uninstall => agent::uninstall(ctx),
        AgentCmd::Status => agent::status(ctx),
        AgentCmd::Key => agent::key(ctx),
        AgentCmd::Signers { remove, .. } if remove.is_empty() => trusted_keys::list_commits(ctx),
        AgentCmd::Signers { remove, yes } => {
            let remove = trusted_keys::Remove { keys: &remove, yes };
            trusted_keys::remove_commits(ctx, &remove)
        }
        AgentCmd::Poll => remote::poll(ctx),
    }
}

fn fleet_command(ctx: &Ctx, state: &mut State, (cmd, json): (FleetCmd, bool)) -> Result<i32> {
    match cmd {
        FleetCmd::Add(args) => setup::add(
            ctx,
            setup::AddArgs {
                machines: args.machines,
                except: args.except,
                profiles: args.profiles,
                background: args.background,
                ssh: args.ssh,
                key: args.key,
                mode: args.mode,
                web: args.web,
                direct: args.direct,
            },
        ),
        FleetCmd::Remove(args) => args.run(ctx),
        FleetCmd::Key { direct: true, .. } => remote::direct::show_key(ctx),
        FleetCmd::Key { key, .. } => setup::key(ctx, key.as_deref()),
        FleetCmd::Trust {
            name,
            fingerprint: Some(print),
        } => remote::trust(ctx, &name, &print),
        FleetCmd::Trust {
            name,
            fingerprint: None,
        } => setup::trust(ctx, &name),
        FleetCmd::Status { pick, via, ask, .. } => {
            let ask = AskArgs::for_status(ask);
            with_json(ctx, (&pick, json), |m| {
                fleet_status(ctx, state, m, (&via, &ask))
            })
        }
        FleetCmd::Plan { pick, via, ask } => with_json(ctx, (&pick, json), |m| {
            fleet_plan(ctx, state, m, (&via, &ask))
        }),
        FleetCmd::Report { pick, format } => {
            with_pick(ctx, &pick, |m| fleet::report::report(ctx, state, m, format))
        }
        FleetCmd::Doctor { pick, via, ask } => with_json(ctx, (&pick, json), |m| {
            if via.direct {
                let how = ask.directly(asked_at_once(via.parallel), "")?;
                return fleet::direct::ask(ctx, state, m, ask.ask("doctor")?, how);
            }
            fleet::ask_pull(ctx, state, m, ask.ask("doctor")?, ask.wait)
        }),
        FleetCmd::Apply(args) => args.run(ctx, state),
        FleetCmd::Rollout { cmd } => cmd.run(ctx),
        FleetCmd::Undo(args) => args.run(ctx, state),
        FleetCmd::Upgrade(args) => args.run(ctx, state),
        FleetCmd::Unlock { pick, wait } => {
            with_pick(ctx, &pick, |m| heimr::power::unlock(ctx, m, wait))
        }
        FleetCmd::Restart { pick, yes, wait } => {
            with_pick(ctx, &pick, |m| heimr::power::restart(ctx, m, yes, wait))
        }
    }
}

fn fleet_status(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    (via, ask): (&SshAskArgs, &AskArgs),
) -> Result<i32> {
    ask.refuse_with_ssh(via.ssh)?;
    if via.direct {
        let how = ask.directly(via.rollout(), "")?;
        fleet::direct::status(ctx, state, only, ask.ask("plan")?, how)
    } else if via.ssh {
        fleet::status_ssh(ctx, state, only, false, via.rollout())
    } else {
        fleet::status_pull(ctx, state, only)
    }
}

fn fleet_plan(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    (via, ask): (&SshAskArgs, &AskArgs),
) -> Result<i32> {
    ask.refuse_with_ssh(via.ssh)?;
    if via.direct {
        let how = ask.directly(via.rollout(), "")?;
        fleet::direct::ask(ctx, state, only, ask.ask("plan")?, how)
    } else if via.ssh {
        fleet::status_ssh(ctx, state, only, true, via.rollout())
    } else {
        fleet::ask_pull(ctx, state, only, ask.ask("plan")?, ask.wait)
    }
}

fn with_json(
    ctx: &Ctx,
    (pick, json): (&PickArgs, bool),
    run: impl FnOnce(Option<&str>) -> Result<i32>,
) -> Result<i32> {
    with_pick(ctx, pick, |m| {
        if json {
            fleet::machine_readable::as_json(ctx, m, || run(m))
        } else {
            run(m)
        }
    })
}

fn with_pick(
    ctx: &Ctx,
    pick: &PickArgs,
    run: impl FnOnce(Option<&str>) -> Result<i32>,
) -> Result<i32> {
    match pick.resolve(ctx) {
        Ok(picked) => run(picked.as_deref()),
        Err(code) => Ok(code),
    }
}

fn remote_command(ctx: &Ctx, cmd: RemoteCmd) -> Result<i32> {
    match cmd {
        RemoteCmd::Setup {
            keys,
            mode,
            areas,
            until,
            poll,
            web,
            domains,
            driven,
            agreed,
            background,
        } => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            let args = setup::SetupArgs {
                keys,
                mode,
                areas,
                until,
                poll,
                web,
                domains,
                driven,
                agreed,
                background,
            };
            setup::setup(ctx, args, &bin)
        }
        RemoteCmd::Prepare { url } => setup::prepare(ctx, url.as_deref()),
        RemoteCmd::Allow {
            mode,
            keys,
            areas,
            until,
            poll,
        } => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            let args = remote::AllowArgs {
                mode,
                keys,
                areas,
                until,
                poll,
            };
            remote::allow(ctx, args, &bin)
        }
        RemoteCmd::Off(args) => args.run(ctx),
        RemoteCmd::Status => remote::status(ctx),
        RemoteCmd::Direct {
            cmd: DirectCmd::On { key, from },
        } => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            let access = remote::authorized::Access { key, from };
            remote::authorized::open(ctx, &access, &bin)
        }
        RemoteCmd::Direct {
            cmd: DirectCmd::Off,
        } => remote::authorized::close(ctx),
        RemoteCmd::Serve => Err(heimr::ui::wrong_use("heimr remote serve takes no terminal")),
    }
}
