#![warn(clippy::too_many_lines, clippy::fn_params_excessive_bools)]

use anyhow::Result;
use clap::{Parser, Subcommand};
use heimr::model::DockSide;
use heimr::search::{self, Kind};
use heimr::system::RealSystem;
use heimr::{
    agent, bootstrap, casks, commands, ctx::Ctx, doctor, edit, fleet, hook, record, remote, repo,
    setup, state::State,
};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SHORT_WAIT: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(
    name = "heimr",
    version,
    about = "Keep your Macs in sync with a Git repository, in both directions.",
    long_about = "heimr keeps a Mac in sync with a Git repository that describes its packages, preference keys, apps, appearance, menu bar, Terminal, Dock, wallpaper, dotfiles, Touch ID for sudo and the settings for running without a display. It compares three values per entry (repo, Mac and last-synced value), applies the repo to the Mac and captures the Mac into the repo. heimr fleet asks other Macs to run plan, apply, upgrade or doctor."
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
        help = "Machine-readable output, for status and plan"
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
        _ => wrong_usage(&e.to_string(), &command_base(&path)),
    }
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
                return format!("did you mean {near}?");
            }
            match l.strip_prefix("tip: to pass '") {
                Some(rest) => format!(
                    "a value that starts with - goes after --, as in {}",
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
    "One of files, sudo, packages, defaults, apps, appearance, menubar, terminal, dock, wallpaper, headless; any other word is taken as the filter";
const FILTER_HELP: &str = "An entry id, the domain or folder that holds it, a word or phrase from its label, or a package name";
const MODE_HELP: &str = "read: plan and doctor; settings: also apply settings; manage: also packages, files, Terminal and upgrade, at signed commits";
const TO_HELP: &str = "Layer to write to: here, shared, profile:<name> or machine:<name>";
const PREFER_HELP: &str =
    "Which side wins when the same value changed here and on the remote: remote, or local for this Mac";
const APPLY_AREAS_HELP: &str = "Only these areas for apply, e.g. defaults,dock";
const FOR_HELP: &str = "Switch off automatically after this long, e.g. 2h or 7d";
const POLL_HELP: &str = "Look for requests this often; 0 looks with each agent run (default: 60)";
const WEB_HELP: &str = "Web address of your Git host, for the page that takes deploy keys";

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
    #[command(about = "The differing values in full, with the layer each entry lives in")]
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
    #[command(about = "Write this Mac's side into the repo where the Mac changed")]
    Capture(CaptureArgs),
    #[command(
        about = "Upgrade outdated packages, Rust toolchains and heimr itself; asks first, and answering p lets you choose which"
    )]
    Upgrade(UpgradeArgs),
    #[command(
        about = "Snapshot every preference domain, wait while you change a setting, then list the keys that changed"
    )]
    Record(RecordArgs),
    #[command(
        about = "Search Homebrew, the taps on this Mac, your own casks and the App Store, with source, publisher, repo and installed state"
    )]
    Search(SearchArgs),
    #[command(about = "Add a package to heimr.toml, sorted, comments kept")]
    Add(AddArgs),
    #[command(about = "Take a package out of heimr.toml without uninstalling it")]
    Remove(RemoveArgs),
    #[command(about = "Set a preference key in the repo, typed like the value the Mac has")]
    Set(SetArgs),
    #[command(about = "Stop managing a preference key; the Mac keeps its value")]
    Unset(UnsetArgs),
    #[command(about = "Require a preference key to be absent (factory setting)")]
    Reset {
        #[arg(help = "Preference domain such as com.apple.dock")]
        domain: String,
        #[arg(help = "The key, as defaults read shows it")]
        key: String,
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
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
            help = "Also load the staged heimr.toml for every machine (used by the pre-commit hook)"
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
    #[command(about = "Manage your own casks, with this repository as a Homebrew tap")]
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
    #[command(about = "Install Command Line Tools and Homebrew, prepare a key for the Git host")]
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
    #[command(about = "Fetch, combine this Mac's commits with the new ones, then show the status")]
    Sync {
        #[arg(long, value_name = "SIDE", help = PREFER_HELP)]
        prefer: Option<String>,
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
        about = "Drive other Macs through signed requests in the repository or over SSH, and read their reports"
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
        ctx.no_quit = self.no_quit;
        let options = commands::ApplyOptions::default()
            .all(self.all)
            .yes(self.yes);
        commands::apply(ctx, state, area.as_deref(), filter.as_deref(), options)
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
        help = "Write without asking which entries to take or which layer they go to"
    )]
    yes: bool,
}

impl CaptureArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let (area, filter) = area_filter(self.area, self.filter);
        let options = commands::CaptureOptions::default()
            .all(self.all)
            .to(self.to.as_deref())
            .move_in_sync(self.move_in_sync)
            .yes(self.yes)
            .asks_first(true);
        commands::capture_to(ctx, state, area.as_deref(), filter.as_deref(), options)
    }
}

#[derive(clap::Args)]
struct UpgradeArgs {
    #[arg(
        value_name = "NAMES",
        help = "Packages to upgrade, by name or id; none means everything that is behind"
    )]
    names: Vec<String>,
    #[arg(
        long,
        value_name = "NAMES",
        value_delimiter = ',',
        help = "Leave these packages as they are, comma-separated"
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
        default_value_t = 15,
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
    #[arg(help = "Formula, cask, tap or tool name; a cask of your own in Casks/ is recognized")]
    name: String,
    #[arg(
        long = "type",
        value_name = "KIND",
        help = "formula, cask, tap, vscode, cargo, go, npm or uv when the index cannot tell"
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
    fn run(self, ctx: &Ctx) -> Result<i32> {
        heimr::remove::remove(
            ctx,
            heimr::remove::Removal {
                name: &self.name,
                kind: self.kind.as_deref(),
                to: self.to.as_deref(),
            },
        )
    }
}

#[derive(clap::Args)]
struct SetArgs {
    #[arg(
        help = "Preference domain such as com.apple.dock; with --app the app's name, its domain or -"
    )]
    domain: String,
    #[arg(help = "The key, as defaults read shows it")]
    key: String,
    #[arg(
        allow_negative_numbers = true,
        help = "The value; heimr types it like the Mac's value unless --type says otherwise"
    )]
    value: String,
    #[arg(
        long = "type",
        value_name = "TYPE",
        help = "bool, int, float or string when the Mac does not have the key yet"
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
    #[arg(long, value_name = "LAYER", help = TO_HELP)]
    to: Option<String>,
}

impl SetArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let setting = edit::Setting::new(&self.domain, &self.key, &self.value)
            .ty(self.kind.as_deref())
            .host(self.host)
            .app(self.app.as_deref());
        edit::set(ctx, state, setting, self.to.as_deref())
    }
}

#[derive(clap::Args)]
struct UnsetArgs {
    #[arg(
        help = "Preference domain such as com.apple.dock; with --app the app's name, its domain or -"
    )]
    domain: String,
    #[arg(help = "The key, as defaults read shows it")]
    key: String,
    #[arg(
        long,
        conflicts_with = "app",
        help = "Per-host key, as defaults -currentHost writes it"
    )]
    host: bool,
    #[arg(
        long,
        value_name = "NAME",
        help = "The key lives under [apps.<name>.values]"
    )]
    app: Option<String>,
    #[arg(
        long,
        value_name = "LAYER",
        help = "Remove it from this layer only: here, shared, profile:<name> or machine:<name> (default: every layer this Mac uses)"
    )]
    to: Option<String>,
}

impl UnsetArgs {
    fn run(self, ctx: &Ctx) -> Result<i32> {
        let what = edit::Unsetting {
            domain: &self.domain,
            key: &self.key,
            host: self.host,
            app: self.app.as_deref(),
        };
        edit::unset_in(ctx, what, self.to.as_deref())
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
        help = "Also remove casks' leftover files (brew uninstall --zap); for an app installed by hand, the leftovers its cask names go to the Trash"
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
        about = "Your own casks under Casks/, with version, checksum and where they are listed"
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
    #[command(about = "Remove heimr's hook; a hook of your own stays")]
    Uninstall,
    #[command(about = "Whether the hook is installed")]
    Status,
}

#[derive(Subcommand)]
enum FilesCmd {
    #[command(about = "The files heimr manages for this Mac, with layer, copy and state")]
    List,
    #[command(about = "Copy a file from ~ into the repo and manage it from now on")]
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
        #[arg(long, value_name = "LAYER", help = TO_HELP)]
        to: Option<String>,
    },
    #[command(
        about = "Stop managing a file and remove its copy from the repo; the Mac keeps the file"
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
            help = "Areas this Mac lets the agent apply, e.g. defaults,dock; files, terminal, packages, sudo and headless are never allowed"
        )]
        allow: Vec<String>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "PATTERNS",
            help = "Preference domains the agent may write through defaults and apps, e.g. com.apple.*,NSGlobalDomain,eu.exelban.Stats; a list replaces the default com.apple.* and NSGlobalDomain"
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
            help = "Start from an empty policy; without it, every policy setting this call leaves out keeps its value from the last install"
        )]
        reset: bool,
        #[arg(
            long,
            help = "Also install a LaunchDaemon that runs the agent as this account while nobody is logged in, e.g. after FileVault was unlocked over SSH; needs administrator rights"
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
        about = "Create a separate Git key for the agent, without a passphrase, and show where it goes"
    )]
    Key,
    #[command(hide = true)]
    Poll,
}

#[derive(clap::Args)]
struct RolloutArgs {
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        requires = "ssh",
        help = "With --ssh: how many machines run at the same time"
    )]
    parallel: usize,
    #[arg(
        long,
        value_name = "N",
        default_value_t = 0,
        requires = "ssh",
        help = "With --ssh: run this many machines first and start the rest only when none of them failed"
    )]
    canary: usize,
    #[arg(
        long,
        value_name = "N",
        requires = "ssh",
        value_parser = at_least_one,
        help = "With --ssh: start no more machines once this many failed"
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
        help = "Ask over SSH instead; needs ssh = \"user@host\" and a full shell there"
    )]
    ssh: bool,
    #[arg(
        long,
        value_name = "N",
        default_value_t = heimr::rollout::PARALLEL,
        requires = "ssh",
        help = "With --ssh: how many machines are asked at the same time"
    )]
    parallel: usize,
}

impl SshAskArgs {
    fn rollout(&self) -> heimr::rollout::Rollout {
        heimr::rollout::Rollout {
            parallel: self.parallel,
            ..Default::default()
        }
    }
}

#[derive(clap::Args)]
struct PickArgs {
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
}

impl PickArgs {
    fn resolve(&self, ctx: &Ctx) -> std::result::Result<Option<String>, i32> {
        heimr::select::machines(
            &ctx.config,
            self.machines.as_deref(),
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
        help = "How long the request stays valid, at most 7d"
    )]
    expires: String,
}

impl AskArgs {
    fn refuse_with_ssh(&self, ssh: bool) -> Result<()> {
        if ssh && !self.again().is_empty() {
            return Err(heimr::ui::wrong_use(
                "--wait, --key and --expires shape a request and do nothing with --ssh",
            ));
        }
        Ok(())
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
                "--expires {}: a request stays valid for at most 7d",
                self.expires
            )));
        }
        Ok(remote::Ask {
            command,
            new: false,
            areas: Vec::new(),
            no_quit: false,
            expires,
            key: self.key.clone(),
        })
    }
}

#[derive(Subcommand)]
enum FleetCmd {
    #[command(
        about = "Set up other Macs so this one can drive them: key, grant, agent, deploy key and trust"
    )]
    Add(FleetAddArgs),
    #[command(about = "Choose the key that signs requests from this Mac")]
    Key {
        #[arg(
            long,
            value_name = "KEY",
            help = "A public key line, a .pub file or a private key file; without it heimr lists the keys of this Mac"
        )]
        key: Option<String>,
    },
    #[command(about = "Status counts of every machine, from the reports in the repository")]
    Status {
        #[command(flatten)]
        pick: PickArgs,
        #[command(flatten)]
        via: SshAskArgs,
    },
    #[command(about = "What waits on each machine: changes to apply, conflicts and new entries")]
    Plan {
        #[command(flatten)]
        pick: PickArgs,
        #[command(flatten)]
        via: SshAskArgs,
        #[command(flatten)]
        ask: AskArgs,
    },
    #[command(about = "Ask each machine for heimr doctor")]
    Doctor {
        #[command(flatten)]
        pick: PickArgs,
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
            help = "The key to trust; without it heimr reads the key from the machine's report and asks you to compare"
        )]
        fingerprint: Option<String>,
    },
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
            default_value_t = 600,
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
        help = "Also install the background agent there, which runs while nobody is logged in, e.g. after FileVault was unlocked over SSH; needs administrator rights there"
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
        conflicts_with_all = ["new", "areas"],
        help = "Run heimr apply --yes over SSH instead; needs a full shell there"
    )]
    ssh: bool,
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

impl FleetApplyArgs {
    fn run(self, ctx: &Ctx, state: &mut State) -> Result<i32> {
        let picked = match self.pick.resolve(ctx) {
            Ok(picked) => picked,
            Err(code) => return Ok(code),
        };
        let machines = picked.as_deref();
        self.ask.refuse_with_ssh(self.ssh)?;
        if self.ssh && !self.yes {
            let sudo = self
                .sudo
                .as_deref()
                .map(|s| format!(" --sudo {s}"))
                .unwrap_or_default();
            return Ok(fleet::confirm_needed(
                machines,
                "apply",
                &format!(" --ssh{}{sudo}", self.rollout.rollout().flags()),
                "Runs heimr apply --yes on every reachable machine; needs --yes.",
            ));
        }
        if self.ssh {
            let root = match self.sudo.as_deref().filter(|_| self.yes) {
                Some("each") => fleet::Root::Each,
                Some(_) => match ctx.sys.ask_secret(
                    "heimr: sudo password of the account on these Macs (it must be the same on each)",
                )? {
                    Some(password) if !password.is_empty() => fleet::Root::Once(password),
                    _ => {
                        heimr::ui::done(
                            heimr::ui::Mark::Skip,
                            "No password given, so nothing ran.",
                        );
                        return Ok(2);
                    }
                },
                None => fleet::Root::Plain,
            };
            return fleet::apply_with(ctx, machines, self.yes, self.rollout.rollout(), &root);
        }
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
        fleet::ask_pull(ctx, state, machines, request, self.ask.wait)
    }

    fn again(&self) -> String {
        let mut extra = String::new();
        if self.new {
            extra.push_str(" --new");
        }
        if !self.areas.is_empty() {
            extra.push_str(&format!(" --areas {}", self.areas.join(",")));
        }
        extra.push_str(&self.ask.again());
        extra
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
        help = "Run heimr upgrade --yes over SSH instead; needs a full shell there"
    )]
    ssh: bool,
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
        if !self.no_quit {
            heimr::ui::note("Homebrew quits the apps it updates on those Macs, whenever the request arrives; --no-quit leaves them running");
        }
        if !self.yes {
            let mut extra = if self.no_quit {
                " --no-quit".to_string()
            } else {
                String::new()
            };
            extra.push_str(&self.ask.again());
            return Ok(fleet::confirm_needed(
                machines,
                "upgrade",
                &extra,
                "Asks every machine that allows it for upgrade; needs --yes.",
            ));
        }
        let mut request = self.ask.ask("upgrade")?;
        request.no_quit = self.no_quit;
        fleet::ask_pull(ctx, state, machines, request, self.ask.wait)
    }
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
            help = "Where [headless] goes: here (default), shared or profile:<name>"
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
    },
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
            help = "Public key of the Mac that sends requests: a .pub file or the key line; without it heimr looks in the repository"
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
            help = "Preference domains requests may write, e.g. com.apple.*,NSGlobalDomain,eu.exelban.Stats; without it heimr asks about the ones heimr.toml sets"
        )]
        domains: Vec<String>,
        #[arg(long, hide = true)]
        driven: bool,
        #[arg(long, hide = true, requires = "driven")]
        agreed: Option<String>,
        #[arg(
            long,
            help = "Also install the background agent, which runs while nobody is logged in; needs administrator rights"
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
            help = "Public key of a Mac that may sign requests: a .pub file or the key line; repeat for more"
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
    Off,
    #[command(about = "Mode, keys, time limit, the last requests and this Mac's report key")]
    Status,
}

#[derive(Subcommand)]
enum ReleaseCmd {
    #[command(
        about = "Update heimr only to releases signed by one of these keys; the keys named replace the list"
    )]
    Trust {
        #[arg(
            value_name = "KEY",
            required = true,
            help = "Public key that signs releases, as a .pub file or a key line; give several to trust more than one"
        )]
        keys: Vec<String>,
    },
}

fn keep_unwatched_git_plain(cmd: &Cmd) {
    let runs = matches!(
        cmd,
        Cmd::Agent {
            cmd: AgentCmd::Run { .. } | AgentCmd::Tick | AgentCmd::Poll
        } | Cmd::Remote {
            cmd: RemoteCmd::Setup { .. }
        }
    );
    if runs {
        agent::keep_git_plain();
    }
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
    let cli = match Cli::try_parse_from(&raw) {
        Ok(c) => c,
        Err(e) => {
            heimr::ui::init(choice, early);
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
    keep_unwatched_git_plain(&cli.cmd);
    heimr::ui::set_prefix(invocation(&cli));
    heimr::ui::title_start(&title_of(&raw));
    let code = match run(cli) {
        Ok(c) => c,
        Err(e) => {
            heimr::ui::failure(&heimr::ui::Failure::from_message(&format!("{e:#}")));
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

fn invocation(cli: &Cli) -> String {
    use heimr::output::shell_quote;
    let mut words = vec!["heimr".to_string()];
    if let Some(r) = &cli.repo {
        words.push(format!("--repo {}", shell_quote(&r.to_string_lossy())));
    }
    if let Some(m) = &cli.machine {
        words.push(format!("--machine {}", shell_quote(m)));
    }
    if let Some(s) = &cli.state {
        words.push(format!("--state {}", shell_quote(&s.to_string_lossy())));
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
    let command: Vec<String> = std::env::args().skip(1).collect();
    let _ = std::fs::write(
        path,
        format!("{} heimr {}\n", std::process::id(), command.join(" ")),
    );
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
                "{}; this command does not need the repository and goes on without it",
                why.lines().next().unwrap_or_default()
            ));
            Ctx::without_config(
                sys,
                cli.repo.clone(),
                cli.machine.clone(),
                cli.state.clone(),
            )
        }
        other => other,
    }
}

fn at_terminal() -> bool {
    std::io::stdin().is_terminal()
        && (std::io::stdout().is_terminal() || std::io::stderr().is_terminal())
}

fn usable_ctx<'a>(sys: &'a RealSystem, cli: &Cli) -> Result<Option<Ctx<'a>>> {
    let new_machine_ok = matches!(&cli.cmd, Cmd::Capture(c) if c.to.as_deref() == Some("here"));
    let mut ctx = load_ctx(sys, cli, new_machine_ok)?;
    ctx.interactive =
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && !cli.quiet;
    ctx.terminal = at_terminal();
    if let Some(text) = commands::too_old(&ctx).filter(|_| cli.cmd.writes()) {
        heimr::ui::failure(&too_old_failure(&ctx, text));
        return Ok(None);
    }
    let acts = cli.cmd.writes() || cli.cmd.unattended();
    if ctx.machine_unknown() && acts && !new_machine_ok {
        heimr::ui::failure(&unknown_machine_failure(&ctx));
        return Ok(None);
    }
    Ok(Some(ctx))
}

fn run(cli: Cli) -> Result<i32> {
    if cli.json && !matches!(cli.cmd, Cmd::Status(_) | Cmd::Plan(_)) {
        return Err(heimr::ui::wrong_use(
            "--json is available for status and plan only",
        ));
    }
    let sys = RealSystem;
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
    let mut state = if exclusive {
        State::load(&sys, &ctx.state_path)?
    } else {
        State::load_unlocked(&sys, &ctx.state_path)?
    };
    read_state_as(&sys, &ctx, &mut state, &cli.cmd, cli.json);
    dispatch(&sys, &mut ctx, &mut state, cli.cmd, cli.json)
}

impl Cmd {
    fn writes(&self) -> bool {
        matches!(
            self,
            Cmd::Apply(_) | Cmd::Capture(_) | Cmd::Prune(_) | Cmd::Record(_) | Cmd::Headless { .. }
        )
    }

    fn works_without_config(&self) -> bool {
        matches!(
            self,
            Cmd::Agent {
                cmd: AgentCmd::Uninstall | AgentCmd::Status
            } | Cmd::Remote {
                cmd: RemoteCmd::Off | RemoteCmd::Status | RemoteCmd::Prepare { url: Some(_) }
            }
        )
    }

    fn checks_the_mac(&self) -> bool {
        matches!(self, Cmd::Doctor { remote: false, .. })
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
            Cmd::Fleet { cmd } => !matches!(cmd, FleetCmd::Add(_)),
            _ => matches!(
                self,
                Cmd::Status(_)
                    | Cmd::Diff { .. }
                    | Cmd::Plan(_)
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
                    | Cmd::Hook {
                        cmd: HookCmd::Status
                    }
                    | Cmd::Agent {
                        cmd: AgentCmd::Status | AgentCmd::Poll | AgentCmd::Key
                    }
                    | Cmd::Remote {
                        cmd: RemoteCmd::Prepare { .. }
                            | RemoteCmd::Allow { .. }
                            | RemoteCmd::Off
                            | RemoteCmd::Status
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
                wait: !no_wait,
                yes: *yes,
            };
            bootstrap::run(sys, ssh_key.as_deref(), options).map(Some)
        }
        _ => Ok(None),
    }
}

fn read_state_as(
    sys: &dyn heimr::system::System,
    ctx: &Ctx,
    state: &mut State,
    cmd: &Cmd,
    json: bool,
) {
    state.read_as(heimr::state::Reader {
        machine: ctx.machine.clone(),
        only_reads: cmd.read_only(),
        named_other: ctx.machine_explicit
            && sys.computer_name().is_ok_and(|name| name != ctx.machine),
    });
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
        ],
        commands,
    }
}

fn too_old_failure(ctx: &Ctx, text: String) -> heimr::ui::Failure {
    heimr::ui::Failure {
        what: text,
        why: vec![
            "an older heimr could misread settings it does not know yet, so apply, capture, prune, record and headless stop; check, commit, sync and upgrade still work"
                .into(),
            "update heimr the way it was installed".into(),
        ],
        commands: commands::self_update_commands(ctx),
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
        Cmd::Init { .. } | Cmd::Bootstrap { .. } | Cmd::MergeDriver { .. } => unreachable!(),
        Cmd::Cask { cmd } => cask_command(ctx, state, cmd),
        Cmd::Doctor { remote: true, .. } => doctor::doctor(ctx, doctor::Checks::Remote),
        Cmd::Doctor {
            interfaces: true, ..
        } => doctor::doctor(ctx, doctor::Checks::Interfaces),
        Cmd::Doctor { .. } => doctor::doctor(ctx, doctor::Checks::All),
        Cmd::Status(args) => args.run(ctx, state, json),
        Cmd::Diff { area, filter } => {
            let (area, filter) = area_filter(area, filter);
            commands::diff(ctx, state, area.as_deref(), filter.as_deref())
        }
        Cmd::Plan(args) => args.run(ctx, state, json),
        Cmd::Apply(args) => args.run(ctx, state),
        Cmd::Upgrade(args) => args.run(ctx, state),
        Cmd::Capture(args) => args.run(ctx, state),
        Cmd::Record(args) => args.run(ctx),
        Cmd::Search(args) => args.run(ctx),
        Cmd::Add(args) => args.run(ctx, state),
        Cmd::Remove(args) => args.run(ctx),
        Cmd::Set(args) => args.run(ctx, state),
        Cmd::Unset(args) => args.run(ctx),
        Cmd::Reset { domain, key, to } => edit::reset(ctx, state, &domain, &key, to.as_deref()),
        Cmd::Dock { cmd } => dock_command(ctx, state, cmd),
        Cmd::Files { cmd } => files_command(ctx, state, cmd),
        Cmd::Prune(args) => args.run(ctx),
        Cmd::Docs { check } => heimr::docs::docs(ctx, check),
        Cmd::Check { staged } => commands::check(ctx, staged),
        Cmd::Hook { cmd } => hook_command(sys, ctx, cmd),
        Cmd::Config => commands::config_info(ctx, state),
        Cmd::Sync { prefer: side } => repo::sync(ctx, state, prefer(side.as_deref())?),
        Cmd::Commit(args) => args.run(ctx),
        Cmd::Agent { cmd } => agent_command(ctx, state, cmd),
        Cmd::Fleet { cmd } => fleet_command(ctx, state, cmd),
        Cmd::Remote { cmd } => remote_command(ctx, cmd),
        Cmd::Headless { cmd } => match cmd {
            HeadlessCmd::On { to, auto_login } => {
                commands::headless_on(ctx, state, to.as_deref(), auto_login.as_deref())
            }
            HeadlessCmd::Off { to } => commands::headless_off(ctx, to.as_deref()),
        },
        Cmd::Release { cmd } => match cmd {
            ReleaseCmd::Trust { keys } => heimr::release::trust(ctx, &keys),
        },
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
        FilesCmd::Remove { path, to } => edit::files_remove(ctx, &path, to.as_deref()),
        FilesCmd::Add {
            path,
            mode,
            early,
            to,
        } => {
            let options = edit::FileOptions::default()
                .mode(mode.as_deref())
                .early(early);
            edit::files_add(ctx, state, &path, options, to.as_deref())
        }
    }
}

fn hook_command(sys: &dyn heimr::system::System, ctx: &Ctx, cmd: HookCmd) -> Result<i32> {
    match cmd {
        HookCmd::Install => {
            let bin = std::env::current_exe()?.to_string_lossy().into_owned();
            hook::install_command(sys, &ctx.repo, &bin)
        }
        HookCmd::Uninstall => hook::uninstall(sys, &ctx.repo),
        HookCmd::Status => hook::status(sys, &ctx.repo),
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
            let code = agent::install(ctx, interval, &bin, policy)?;
            if code != 0 || !background {
                return Ok(code);
            }
            heimr::background::install(ctx, &bin)
        }
        AgentCmd::Tick => heimr::background::tick(ctx, state),
        AgentCmd::Uninstall => agent::uninstall(ctx),
        AgentCmd::Status => agent::status(ctx),
        AgentCmd::Key => agent::key(ctx),
        AgentCmd::Poll => remote::poll(ctx),
    }
}

fn fleet_command(ctx: &Ctx, state: &mut State, cmd: FleetCmd) -> Result<i32> {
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
            },
        ),
        FleetCmd::Key { key } => setup::key(ctx, key.as_deref()),
        FleetCmd::Trust {
            name,
            fingerprint: Some(print),
        } => remote::trust(ctx, &name, &print),
        FleetCmd::Trust {
            name,
            fingerprint: None,
        } => setup::trust(ctx, &name),
        FleetCmd::Status { pick, via } => with_pick(ctx, &pick, |m| {
            if via.ssh {
                fleet::status_ssh(ctx, state, m, false, via.rollout())
            } else {
                fleet::status_pull(ctx, state, m)
            }
        }),
        FleetCmd::Plan { pick, via, ask } => with_pick(ctx, &pick, |m| {
            ask.refuse_with_ssh(via.ssh)?;
            if via.ssh {
                fleet::status_ssh(ctx, state, m, true, via.rollout())
            } else {
                fleet::ask_pull(ctx, state, m, ask.ask("plan")?, ask.wait)
            }
        }),
        FleetCmd::Doctor { pick, ask } => with_pick(ctx, &pick, |m| {
            fleet::ask_pull(ctx, state, m, ask.ask("doctor")?, ask.wait)
        }),
        FleetCmd::Apply(args) => args.run(ctx, state),
        FleetCmd::Upgrade(args) => args.run(ctx, state),
        FleetCmd::Unlock { pick, wait } => {
            with_pick(ctx, &pick, |m| heimr::power::unlock(ctx, m, wait))
        }
        FleetCmd::Restart { pick, yes, wait } => {
            with_pick(ctx, &pick, |m| heimr::power::restart(ctx, m, yes, wait))
        }
    }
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
        RemoteCmd::Off => remote::off(ctx),
        RemoteCmd::Status => remote::status(ctx),
    }
}
