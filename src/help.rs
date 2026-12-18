use crate::ui::{self, wrap};
use clap::{Arg, Command};

const WIDTH: usize = 80;

type Examples = (&'static [&'static str], &'static [&'static str]);

const EXAMPLES: &[(&[&str], Examples)] = &[
    (
        &[""],
        (
            &[
                "heimr status",
                "heimr apply",
                "heimr capture dock --to shared",
            ],
            &["heimr <command> --help"],
        ),
    ),
    (
        &["upgrade"],
        (
            &[
                "heimr upgrade",
                "heimr upgrade ansible node",
                "heimr upgrade --except docker-desktop",
                "heimr upgrade --yes --no-quit",
            ],
            &["heimr status --outdated", "heimr apply"],
        ),
    ),
    (
        &["status"],
        (
            &[
                "heimr status",
                "heimr status dock",
                "heimr status defaults com.apple.dock",
                "heimr status --outdated",
            ],
            &["heimr diff", "heimr plan", "heimr apply", "heimr capture"],
        ),
    ),
    (
        &["diff"],
        (
            &["heimr diff", "heimr diff defaults com.apple.dock"],
            &["heimr status", "heimr capture"],
        ),
    ),
    (
        &["plan"],
        (
            &["heimr plan", "heimr plan packages", "heimr plan --all"],
            &["heimr apply", "heimr status"],
        ),
    ),
    (
        &["apply"],
        (
            &[
                "heimr apply",
                "heimr apply packages ripgrep",
                "heimr apply terminal --all",
                "heimr apply packages --replace",
            ],
            &["heimr plan", "heimr capture", "heimr status"],
        ),
    ),
    (
        &["capture"],
        (
            &[
                "heimr capture",
                "heimr capture dock --to shared",
                "heimr capture defaults com.apple.dock/tilesize --to here",
            ],
            &["heimr status", "heimr diff", "heimr commit"],
        ),
    ),
    (
        &["record"],
        (
            &[
                "heimr record",
                "heimr record --domain com.apple.dock --wait 30",
            ],
            &["heimr set", "heimr capture"],
        ),
    ),
    (
        &["search"],
        (
            &[
                "heimr search ripgrep",
                "heimr search \"Final Cut Pro\"",
                "heimr search firefox --cask",
            ],
            &["heimr add"],
        ),
    ),
    (
        &["add"],
        (
            &[
                "heimr add ripgrep",
                "heimr add firefox --to here",
                "heimr add \"Final Cut Pro\" --mas 424389933",
            ],
            &[
                "heimr search",
                "heimr remove",
                "heimr apply",
                "heimr commit",
            ],
        ),
    ),
    (
        &["remove"],
        (
            &[
                "heimr remove ripgrep",
                "heimr remove firefox --to here",
                "heimr remove jq --type cask",
            ],
            &["heimr add", "heimr prune", "heimr commit"],
        ),
    ),
    (
        &["set"],
        (
            &[
                "heimr set com.apple.dock tilesize 48",
                "heimr set com.apple.finder ShowPathbar true --to here",
            ],
            &["heimr unset", "heimr reset", "heimr record"],
        ),
    ),
    (
        &["unset"],
        (
            &[
                "heimr unset com.apple.dock tilesize",
                "heimr unset NSGlobalDomain AppleShowAllExtensions",
            ],
            &["heimr set", "heimr reset"],
        ),
    ),
    (
        &["reset"],
        (
            &[
                "heimr reset com.apple.dock autohide-delay",
                "heimr reset com.apple.finder FXPreferredViewStyle --to here",
            ],
            &["heimr set", "heimr unset"],
        ),
    ),
    (
        &["dock"],
        (
            &["heimr dock list", "heimr dock add /Applications/Safari.app"],
            &[
                "heimr dock add",
                "heimr dock remove",
                "heimr dock spacer",
                "heimr capture dock",
            ],
        ),
    ),
    (
        &["dock list"],
        (
            &["heimr dock list", "heimr dock list --machine Mini"],
            &["heimr dock add", "heimr dock remove"],
        ),
    ),
    (
        &["dock add"],
        (
            &[
                "heimr dock add /Applications/Safari.app",
                "heimr dock add ~/Downloads --right",
            ],
            &["heimr dock remove", "heimr dock spacer"],
        ),
    ),
    (
        &["dock remove"],
        (
            &[
                "heimr dock remove Safari",
                "heimr dock remove spacer --to shared",
            ],
            &["heimr dock add", "heimr dock list"],
        ),
    ),
    (
        &["dock spacer"],
        (
            &[
                "heimr dock spacer --after Safari",
                "heimr dock spacer --small --right",
            ],
            &["heimr dock add", "heimr dock list"],
        ),
    ),
    (
        &["files"],
        (
            &["heimr files list", "heimr files add ~/.zshrc"],
            &[
                "heimr files add",
                "heimr files remove",
                "heimr capture files",
            ],
        ),
    ),
    (
        &["files list"],
        (
            &["heimr files list", "heimr files list --machine Mini"],
            &["heimr files add", "heimr diff files"],
        ),
    ),
    (
        &["files add"],
        (
            &[
                "heimr files add ~/.zshrc",
                "heimr files add ~/.ssh/config --mode 600 --early",
            ],
            &["heimr files remove", "heimr capture files"],
        ),
    ),
    (
        &["files remove"],
        (
            &[
                "heimr files remove ~/.zshrc",
                "heimr files remove ~/.zshrc --to here",
            ],
            &["heimr files add"],
        ),
    ),
    (
        &["prune"],
        (
            &[
                "heimr prune",
                "heimr prune --yes",
                "heimr prune lm-studio",
                "heimr prune lm-studio --zap --yes",
            ],
            &["heimr status", "heimr add", "heimr apply"],
        ),
    ),
    (
        &["docs"],
        (&["heimr docs", "heimr docs --check"], &["heimr commit"]),
    ),
    (
        &["check"],
        (
            &["heimr check", "heimr check --staged"],
            &["heimr hook", "heimr commit"],
        ),
    ),
    (
        &["config"],
        (
            &["heimr config", "heimr config --machine Mini"],
            &["heimr status"],
        ),
    ),
    (
        &["hook", "hook install"],
        (
            &["heimr hook install", "heimr hook status"],
            &["heimr check --staged"],
        ),
    ),
    (
        &["hook uninstall"],
        (
            &["heimr hook uninstall", "heimr hook status"],
            &["heimr hook install"],
        ),
    ),
    (
        &["hook status"],
        (
            &["heimr hook status", "heimr hook status --repo ~/mac-config"],
            &["heimr hook install", "heimr check --staged"],
        ),
    ),
    (
        &["cask", "cask list"],
        (
            &["heimr cask list", "heimr cask pin nova 12.4"],
            &["heimr add", "heimr apply packages"],
        ),
    ),
    (
        &["cask pin"],
        (
            &[
                "heimr cask pin nova 12.4",
                "heimr cask pin nova 12.4 --to here",
            ],
            &["heimr cask list", "heimr apply packages"],
        ),
    ),
    (
        &["doctor"],
        (
            &[
                "heimr doctor",
                "heimr doctor --interfaces",
                "heimr doctor --remote",
                "heimr doctor --repo ~/mac-config",
            ],
            &["heimr bootstrap", "heimr apply"],
        ),
    ),
    (
        &["bootstrap"],
        (
            &[
                "heimr bootstrap",
                "heimr bootstrap --ssh-key git-host",
                "heimr bootstrap --yes",
            ],
            &["heimr init", "heimr doctor"],
        ),
    ),
    (
        &["init"],
        (
            &[
                "heimr init https://git.example.org/me/mac-config.git",
                "heimr init ~/mac-config",
                "heimr init --new",
            ],
            &["heimr bootstrap", "heimr sync"],
        ),
    ),
    (
        &["sync"],
        (
            &["heimr sync", "heimr sync --prefer remote"],
            &["heimr commit", "heimr status"],
        ),
    ),
    (
        &["commit"],
        (
            &["heimr commit", "heimr commit --push"],
            &["heimr sync", "heimr check", "heimr docs"],
        ),
    ),
    (
        &["agent key"],
        (
            &["heimr agent key", "heimr agent key --repo ~/mac-config"],
            &["heimr doctor --remote", "heimr agent install"],
        ),
    ),
    (
        &["agent", "agent status"],
        (
            &[
                "heimr agent status",
                "heimr agent install --allow defaults,dock",
            ],
            &["heimr agent run", "heimr fleet"],
        ),
    ),
    (
        &["agent run"],
        (
            &["heimr agent run", "heimr agent run --no-apply"],
            &["heimr agent status", "heimr agent install"],
        ),
    ),
    (
        &["agent install"],
        (
            &[
                "heimr agent install --allow defaults,dock",
                "heimr agent install --interval 3600 --signers ~/.ssh/allowed_signers",
                "heimr agent install --background",
            ],
            &[
                "heimr agent key",
                "heimr agent status",
                "heimr agent uninstall",
            ],
        ),
    ),
    (
        &["agent uninstall"],
        (
            &["heimr agent uninstall", "heimr agent status"],
            &["heimr agent install"],
        ),
    ),
    (
        &["fleet", "fleet status"],
        (
            &[
                "heimr fleet status",
                "heimr fleet status --machines Air,Mini",
            ],
            &["heimr fleet add", "heimr fleet plan", "heimr remote"],
        ),
    ),
    (
        &["fleet add"],
        (
            &[
                "heimr fleet add Mini --ssh me@mini.local",
                "heimr fleet add Air --mode manage",
            ],
            &["heimr fleet key", "heimr remote setup", "heimr fleet trust"],
        ),
    ),
    (
        &["fleet key"],
        (
            &[
                "heimr fleet key",
                "heimr fleet key --key ~/.ssh/control.pub",
            ],
            &["heimr fleet add", "heimr doctor --remote"],
        ),
    ),
    (
        &["fleet plan"],
        (
            &[
                "heimr fleet plan",
                "heimr fleet plan --machines @build --ssh",
            ],
            &["heimr fleet apply", "heimr fleet status", "heimr remote"],
        ),
    ),
    (
        &["fleet doctor"],
        (
            &[
                "heimr fleet doctor",
                "heimr fleet doctor --machines Air,Mini --wait 300",
            ],
            &["heimr doctor", "heimr fleet plan", "heimr remote"],
        ),
    ),
    (
        &["fleet apply"],
        (
            &[
                "heimr fleet apply --yes",
                "heimr fleet apply --machines Air --new --yes",
            ],
            &["heimr fleet plan", "heimr fleet upgrade", "heimr remote"],
        ),
    ),
    (
        &["headless", "headless on"],
        (
            &[
                "heimr headless on",
                "heimr headless on --to profile:build",
                "heimr headless on --auto-login admin",
            ],
            &[
                "heimr headless off",
                "heimr status headless",
                "heimr apply headless",
            ],
        ),
    ),
    (
        &["headless off"],
        (
            &[
                "heimr headless off",
                "heimr headless off --to profile:build",
            ],
            &["heimr headless on", "heimr status headless"],
        ),
    ),
    (
        &["fleet unlock"],
        (
            &[
                "heimr fleet unlock --machines node-03",
                "heimr fleet unlock --machines @build --wait 600",
            ],
            &["heimr fleet restart", "heimr agent install --background"],
        ),
    ),
    (
        &["fleet restart"],
        (
            &[
                "heimr fleet restart --machines node-03 --yes",
                "heimr fleet restart --machines @build --wait 0 --yes",
            ],
            &["heimr fleet unlock", "heimr fleet status"],
        ),
    ),
    (
        &["fleet trust"],
        (
            &[
                "heimr fleet trust Air",
                "heimr fleet trust Air SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98",
            ],
            &["heimr remote status", "heimr fleet status"],
        ),
    ),
    (
        &["remote", "remote status"],
        (
            &[
                "heimr remote status",
                "heimr remote allow --mode read --key ~/.ssh/control.pub",
            ],
            &["heimr remote setup", "heimr remote off", "heimr fleet"],
        ),
    ),
    (
        &["remote allow"],
        (
            &[
                "heimr remote allow --mode read --key ~/.ssh/control.pub",
                "heimr remote allow --mode settings --key ~/.ssh/control.pub --for 2h",
            ],
            &[
                "heimr remote setup",
                "heimr remote off",
                "heimr remote status",
            ],
        ),
    ),
    (
        &["remote off"],
        (
            &["heimr remote off", "heimr remote status"],
            &["heimr remote allow", "heimr remote setup"],
        ),
    ),
    (
        &["remote setup"],
        (
            &[
                "heimr remote setup",
                "heimr remote setup --mode settings --key ~/.ssh/control.pub",
            ],
            &[
                "heimr fleet add",
                "heimr remote status",
                "heimr doctor --remote",
            ],
        ),
    ),
    (
        &["release", "release trust"],
        (
            &[
                "heimr release trust ~/.ssh/heimr-release.pub",
                "heimr release trust ~/keys/laptop.pub ~/keys/build.pub",
            ],
            &["heimr upgrade", "heimr doctor --interfaces"],
        ),
    ),
    (
        &["fleet upgrade"],
        (
            &[
                "heimr fleet upgrade --yes",
                "heimr fleet upgrade --machines Air,Mini --yes --no-quit",
            ],
            &["heimr upgrade", "heimr fleet status"],
        ),
    ),
];

fn examples(path: &str) -> Examples {
    EXAMPLES
        .iter()
        .find(|(paths, _)| paths.contains(&path))
        .map(|(_, e)| *e)
        .unwrap_or((&[], &[]))
}

fn label(arg: &Arg) -> String {
    let name = arg
        .get_value_names()
        .and_then(|v| v.first())
        .map(|n| n.to_string())
        .unwrap_or_else(|| arg.get_id().to_string().to_uppercase());
    if arg.is_positional() {
        return if arg.is_required_set() {
            format!("<{name}>")
        } else {
            format!("[{name}]")
        };
    }
    let mut out = String::new();
    if let Some(s) = arg.get_short() {
        out.push_str(&format!("-{s}"));
        if arg.get_long().is_some() {
            out.push_str(", ");
        }
    }
    if let Some(l) = arg.get_long() {
        out.push_str(&format!("--{l}"));
    }
    let takes = arg.get_action().takes_values();
    if takes {
        out.push_str(&format!(" <{name}>"));
    }
    out
}

fn describe(arg: &Arg) -> String {
    let mut text = match arg.get_id().as_str() {
        "help" => "Show this help".to_string(),
        "version" if arg.get_long() == Some("version") => "Show the version number".to_string(),
        _ => arg.get_help().map(|h| h.to_string()).unwrap_or_default(),
    };
    let defaults: Vec<String> = arg
        .get_default_values()
        .iter()
        .map(|v| v.to_string_lossy().into_owned())
        .collect();
    if !defaults.is_empty() && arg.get_action().takes_values() {
        text.push_str(&format!(" (default: {})", defaults.join(", ")));
    }
    text
}

fn pairs(title: &str, rows: &[(String, String, bool)]) -> Vec<String> {
    if rows.is_empty() {
        return Vec::new();
    }
    let o = ui::out();
    let width = rows
        .iter()
        .map(|(n, _, _)| n.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = vec![String::new(), o.dim(title)];
    for (name, text, required) in rows {
        let shown = if *required {
            o.bold(name)
        } else {
            name.clone()
        };
        let pad = " ".repeat(width - name.chars().count());
        let room = WIDTH.saturating_sub(width + 4).max(30);
        let mut wrapped = wrap(text, room).into_iter();
        out.push(
            format!("  {shown}{pad}  {}", wrapped.next().unwrap_or_default())
                .trim_end()
                .to_string(),
        );
        for more in wrapped {
            out.push(format!("  {}  {more}", " ".repeat(width)));
        }
    }
    out
}

fn section(title: &str, lines: &[String]) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut out = vec![String::new(), ui::out().dim(title)];
    out.extend(lines.iter().map(|l| format!("  {l}")));
    out
}

fn takes_value(cmd: &Command, word: &str) -> bool {
    if let Some(long) = word.strip_prefix("--") {
        if long.contains('=') {
            return false;
        }
        return cmd
            .get_arguments()
            .any(|a| a.get_long() == Some(long) && a.get_action().takes_values());
    }
    let shorts: Vec<char> = word.trim_start_matches('-').chars().collect();
    for (i, c) in shorts.iter().enumerate() {
        if cmd
            .get_arguments()
            .any(|a| a.get_short() == Some(*c) && a.get_action().takes_values())
        {
            return i + 1 == shorts.len();
        }
    }
    false
}

pub fn find<'a>(root: &'a Command, args: &[String]) -> (&'a Command, Vec<String>) {
    let mut cmd = root;
    let mut path = Vec::new();
    let mut words = args.iter().skip(1);
    while let Some(w) = words.next() {
        if w == "--" {
            break;
        }
        if w.starts_with('-') && w.len() > 1 {
            if takes_value(cmd, w) {
                words.next();
            }
            continue;
        }
        if w == "help" && cmd.get_subcommands().any(|c| c.get_name() == "help") {
            continue;
        }
        match cmd.find_subcommand(w) {
            Some(sub) => {
                path.push(w.clone());
                cmd = sub;
            }
            None => break,
        }
    }
    (cmd, path)
}

pub fn render(cmd: &Command, path: &[String]) -> String {
    let key = path.join(" ");
    let mut out: Vec<String> = Vec::new();
    let about = if path.is_empty() {
        cmd.get_long_about().or(cmd.get_about())
    } else {
        cmd.get_about()
    }
    .map(|a| a.to_string())
    .unwrap_or_default();
    out.extend(wrap(&about, WIDTH));
    let usage = cmd.clone().render_usage().to_string();
    let usage = usage
        .lines()
        .map(|l| l.trim_start_matches("Usage:").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>();
    out.extend(section("USAGE", &usage));
    let visible = |a: &&Arg| !a.is_hide_set();
    let positional: Vec<(String, String, bool)> = cmd
        .get_arguments()
        .filter(visible)
        .filter(|a| a.is_positional())
        .map(|a| (label(a), describe(a), a.is_required_set()))
        .collect();
    out.extend(pairs("ARGUMENTS", &positional));
    let mut named: Vec<&Arg> = cmd
        .get_arguments()
        .filter(visible)
        .filter(|a| !a.is_positional())
        .collect();
    named.sort_by_key(|a| a.is_global_set() && !path.is_empty());
    let options: Vec<(String, String, bool)> = named
        .into_iter()
        .map(|a| (label(a), describe(a), a.is_required_set()))
        .collect();
    out.extend(pairs("OPTIONS", &options));
    let commands: Vec<(String, String, bool)> = cmd
        .get_subcommands()
        .filter(|c| !c.is_hide_set() && c.get_name() != "help")
        .map(|c| {
            (
                c.get_name().to_string(),
                c.get_about().map(|a| a.to_string()).unwrap_or_default(),
                false,
            )
        })
        .collect();
    out.extend(pairs("COMMANDS", &commands));
    let (ex, see) = examples(&key);
    let ex: Vec<String> = ex.iter().map(|e| e.to_string()).collect();
    out.extend(section("EXAMPLES", &ex));
    let see: Vec<String> = see.iter().map(|s| s.to_string()).collect();
    out.extend(section("SEE ALSO", &see));
    let mut text = out.join("\n");
    text.push('\n');
    text
}
