use crate::system::System;
use crate::ui::{self, Mark};
use anyhow::{bail, Result};

pub const HOMEBREW_INSTALLER: &str =
    "https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh";

const TOOLS_INSTALLER: &str = "Install Command Line Developer Tools";
const TOOLS_INSTALLER_ID: &str = "com.apple.dt.CommandLineTools.installondemand";

fn ok(sys: &dyn System, cmd: &str, args: &[&str]) -> bool {
    sys.run(cmd, args).map(|o| o.ok()).unwrap_or(false)
}

pub fn brew_prefix(sys: &dyn System) -> &'static str {
    if sys.exists(std::path::Path::new("/opt/homebrew/bin/brew")) {
        return "/opt/homebrew";
    }
    if sys.exists(std::path::Path::new("/usr/local/bin/brew")) {
        return "/usr/local";
    }
    let arm = sys
        .run("uname", &["-m"])
        .map(|o| o.ok() && o.stdout_str().trim() == "arm64")
        .unwrap_or(true);
    if arm {
        "/opt/homebrew"
    } else {
        "/usr/local"
    }
}

pub fn homebrew_refuses(sys: &dyn System) -> bool {
    let there = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
        .iter()
        .any(|brew| sys.exists(std::path::Path::new(brew)));
    !there && intel(sys)
}

fn intel(sys: &dyn System) -> bool {
    sys.run("uname", &["-m"])
        .is_ok_and(|o| o.ok() && o.stdout_str().trim() == "x86_64")
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BootstrapOptions {
    pub interactive: bool,
    pub asks: bool,
    pub wait: bool,
    pub yes: bool,
}

impl BootstrapOptions {
    pub fn interactive(self, interactive: bool) -> Self {
        BootstrapOptions {
            interactive,
            ..self
        }
    }

    pub fn asks(self, asks: bool) -> Self {
        BootstrapOptions { asks, ..self }
    }

    pub fn wait(self, wait: bool) -> Self {
        BootstrapOptions { wait, ..self }
    }

    pub fn yes(self, yes: bool) -> Self {
        BootstrapOptions { yes, ..self }
    }
}

fn over_ssh(sys: &dyn System) -> bool {
    sys.env_var("SSH_CONNECTION").is_some()
}

pub fn run(sys: &dyn System, ssh_key: Option<&str>, options: BootstrapOptions) -> Result<i32> {
    let refused = homebrew_refuses(sys);
    let tools = command_line_tools(sys, options)?;
    let brew = if refused {
        ui::mark(
            Mark::Warn,
            "Homebrew is missing, and its installer no longer runs on Intel Macs, so heimr installs no packages here",
        );
        ui::note("everything else works; manage = { packages = false } in this Mac's section of heimr.toml leaves the packages out");
        None
    } else {
        Some(homebrew(sys, options.interactive, tools)?)
    };
    if !ok(sys, "xcode-select", &["-p"]) {
        bail!("Command Line Tools are still missing; run heimr bootstrap locally on this Mac to install them");
    }
    let mut steps = Vec::new();
    if let Some(brew) = &brew {
        steps.push(load_step(load_from_zprofile(sys, brew, options)?));
    }
    if let Some(name) = ssh_key {
        make_ssh_key(sys, name)?;
    }
    steps.extend(repository_steps());
    ui::blank();
    ui::next_steps(&steps);
    ui::done(
        Mark::Ok,
        if refused {
            "This Mac is ready for heimr, except for packages."
        } else {
            "This Mac is ready for heimr."
        },
    );
    Ok(0)
}

#[derive(Clone, Copy, PartialEq)]
enum Tools {
    Installed,
    FromHomebrew,
}

fn load_step((line, loaded): (String, bool)) -> (String, String) {
    let what = if loaded {
        "loads Homebrew in this terminal; new terminals do it themselves"
    } else {
        "loads Homebrew in this terminal; ~/.zprofile does not do it for new ones"
    };
    (line, what.to_string())
}

fn repository_steps() -> [(String, String); 3] {
    [
        ("heimr init <git url>", "clones the config repository"),
        (
            "heimr init --new",
            "starts a config repository when there is none yet",
        ),
        ("heimr status", "if the repository is already here"),
    ]
    .map(|(command, what)| (command.to_string(), what.to_string()))
}

fn command_line_tools(sys: &dyn System, options: BootstrapOptions) -> Result<Tools> {
    let BootstrapOptions {
        interactive, wait, ..
    } = options;
    if ok(sys, "xcode-select", &["-p"]) {
        ui::mark(Mark::Ok, "Command Line Tools are installed");
        return Ok(Tools::Installed);
    }
    if !interactive {
        bail!("Command Line Tools are missing; run `heimr bootstrap` in a terminal");
    }
    if over_ssh(sys) && intel(sys) {
        bail!("Command Line Tools are missing; over SSH their dialog would wait unseen on this Mac's screen, so run heimr bootstrap locally on this Mac");
    }
    if over_ssh(sys) {
        ui::note("Command Line Tools are missing; over SSH their dialog would wait unseen on this Mac's screen, so the Homebrew installer adds them");
        return Ok(Tools::FromHomebrew);
    }
    ui::progress("Command Line Tools: starting Apple's installer, confirm its window");
    let _ = sys.run("xcode-select", &["--install"]);
    let closed = wait && installer_closed(sys, 5000);
    if !ok(sys, "xcode-select", &["-p"]) {
        if closed {
            bail!("Apple's installer was closed before the Command Line Tools were installed; `heimr bootstrap` opens it again");
        }
        bail!("Command Line Tools are still missing; run `heimr bootstrap` again when Apple's installer is done");
    }
    ui::mark(Mark::Ok, "Command Line Tools are installed");
    Ok(Tools::Installed)
}

pub fn installer_closed(sys: &dyn System, millis: u64) -> bool {
    let spinner = ui::Spinner::start("waiting for the Command Line Tools installer");
    let (mut seen, mut gone) = (0, 0);
    for _ in 0..720 {
        if ok(sys, "xcode-select", &["-p"]) || gone == 3 {
            break;
        }
        let open = ok(sys, "pgrep", &["-x", TOOLS_INSTALLER]);
        if open && seen < 2 {
            let _ = sys.run("open", &["-b", TOOLS_INSTALLER_ID]);
        }
        seen += usize::from(open);
        gone = if seen > 0 && !open { gone + 1 } else { 0 };
        sys.pause(millis);
    }
    spinner.stop();
    gone == 3
}

fn homebrew(sys: &dyn System, interactive: bool, tools: Tools) -> Result<String> {
    let prefix = brew_prefix(sys);
    let brew = format!("{prefix}/bin/brew");
    if tools == Tools::Installed && sys.exists(std::path::Path::new(&brew)) {
        ui::mark(Mark::Ok, &format!("Homebrew is installed at {prefix}"));
        return Ok(brew);
    }
    if !interactive {
        bail!("Homebrew is missing; run `heimr bootstrap` in a terminal, where macOS asks for the password");
    }
    if !crate::runner::ask_password(sys, "the Homebrew installer needs administrator rights") {
        bail!("Homebrew was not installed because sudo did not grant administrator rights");
    }
    ui::progress(&format!(
        "Homebrew: running the official installer, {HOMEBREW_INSTALLER}"
    ));
    let script = format!(
        "script=\"$(curl -fsSL {HOMEBREW_INSTALLER})\" || exit; NONINTERACTIVE=1 /bin/bash -c \"$script\""
    );
    let code = sys.run_inherit("/bin/bash", &["-c", &script])?;
    if code != 0 || !sys.exists(std::path::Path::new(&brew)) {
        bail!("the Homebrew installer failed (exit {code})");
    }
    ui::mark(Mark::Ok, &format!("Homebrew is installed at {prefix}"));
    Ok(brew)
}

fn load_from_zprofile(
    sys: &dyn System,
    brew: &str,
    options: BootstrapOptions,
) -> Result<(String, bool)> {
    let zprofile = sys.home().join(".zprofile");
    let line = format!("eval \"$({brew} shellenv)\"");
    let current = sys
        .read(&zprofile)?
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if current.lines().any(|l| loads_homebrew(l, brew)) {
        ui::mark(Mark::Ok, "~/.zprofile loads Homebrew");
        return Ok((line, true));
    }
    if !may_write_zprofile(&line, options)? {
        return Ok((line, false));
    }
    let mut add = String::new();
    if !current.is_empty() && !current.ends_with('\n') {
        add.push('\n');
    }
    add.push_str(&line);
    add.push('\n');
    sys.append(&zprofile, add.as_bytes())?;
    ui::mark(Mark::Ok, &format!("added {line} to ~/.zprofile"));
    Ok((line, true))
}

fn loads_homebrew(line: &str, brew: &str) -> bool {
    let line = line.trim();
    !line.starts_with('#') && line.contains(&format!("{brew} shellenv"))
}

fn may_write_zprofile(line: &str, options: BootstrapOptions) -> Result<bool> {
    if options.yes {
        return Ok(true);
    }
    if !options.asks || ui::ui().quiet {
        ui::mark(
            Mark::Warn,
            &format!(
                "~/.zprofile does not load Homebrew, and heimr leaves the file unchanged because {}; heimr bootstrap --yes adds {line}",
                ui::no_question()
            ),
        );
        return Ok(false);
    }
    if ui::confirm(
        &format!("Add {line} to ~/.zprofile so that new terminals find Homebrew?"),
        "yes",
    )? {
        return Ok(true);
    }
    ui::note("~/.zprofile remains unchanged");
    Ok(false)
}

const KEYS_SSH_TRIES: [&str; 6] = [
    "id_rsa",
    "id_ecdsa",
    "id_ecdsa_sk",
    "id_ed25519",
    "id_ed25519_sk",
    "id_mldsa44_ed25519",
];

fn ssh_uses(sys: &dyn System, name: &str) -> bool {
    let config = sys
        .read(&sys.home().join(".ssh/config"))
        .ok()
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    KEYS_SSH_TRIES.contains(&name)
        || config.lines().any(|l| {
            let l = l.trim();
            l.to_lowercase().starts_with("identityfile")
                && l.trim_end_matches('"').ends_with(&format!("/.ssh/{name}"))
        })
}

fn make_ssh_key(sys: &dyn System, name: &str) -> Result<()> {
    let path = sys.home().join(".ssh").join(name);
    if sys.exists(&path) {
        ui::mark(Mark::Ok, &format!("~/.ssh/{name} exists"));
    } else {
        let comment = sys.computer_name().unwrap_or_else(|_| "heimr".into());
        let ssh_dir = sys.home().join(".ssh");
        if !sys.is_dir(&ssh_dir) {
            let _ = sys.run("mkdir", &["-p", &ssh_dir.to_string_lossy()]);
            let _ = sys.run("chmod", &["700", &ssh_dir.to_string_lossy()]);
        }
        let out = sys.run(
            "ssh-keygen",
            &[
                "-t",
                "ed25519",
                "-f",
                &path.to_string_lossy(),
                "-N",
                "",
                "-C",
                &comment,
            ],
        )?;
        if !out.ok() {
            bail!("ssh-keygen failed: {}", out.stderr.trim());
        }
        ui::mark(
            Mark::Ok,
            &format!("created ~/.ssh/{name}, without a passphrase"),
        );
        ui::note(&format!(
            "anyone who can read that file can use the key; ssh-keygen -p -f ~/.ssh/{name} sets a passphrase"
        ));
    }
    let pubkey = sys.read(&sys.home().join(".ssh").join(format!("{name}.pub")))?;
    let Some(k) = pubkey else {
        ui::warn(&format!(
            "~/.ssh/{name}.pub, the public key the Git host needs, is missing; ssh-keygen -y -f ~/.ssh/{name} > ~/.ssh/{name}.pub writes it again"
        ));
        return Ok(());
    };
    ui::blank();
    ui::note("run heimr init <url> after adding this public key to the Git host:");
    ui::line(&format!("  {}", String::from_utf8_lossy(&k).trim()));
    if !ssh_uses(sys, name) {
        ui::blank();
        ui::note(&format!(
            "ssh does not try a key named {name} by itself; before heimr init, add these lines to ~/.ssh/config, with the name of the Git host in the first one:"
        ));
        ui::line("  Host git.example.com");
        ui::line(&format!("    IdentityFile ~/.ssh/{name}"));
    }
    Ok(())
}
