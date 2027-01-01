use crate::areas::{packages, AreaKind};
use crate::by_hand;
use crate::ctx::Ctx;
use crate::search::{self, Kind};
use crate::system::Output;
use anyhow::Result;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    Ok,
    Note,
    Problem,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub level: Level,
    pub text: String,
    pub detail: Vec<String>,
    pub list: Vec<String>,
    pub commands: Vec<(String, String)>,
}

impl Finding {
    fn why(mut self, text: impl Into<String>) -> Finding {
        self.detail.push(text.into());
        self
    }

    fn items(mut self, list: Vec<String>) -> Finding {
        self.list = list;
        self
    }

    fn run(mut self, command: impl Into<String>, what: impl Into<String>) -> Finding {
        self.commands.push((command.into(), what.into()));
        self
    }

    pub fn full(&self) -> String {
        let mut parts = vec![self.text.clone()];
        parts.extend(self.detail.iter().cloned());
        parts.extend(self.list.iter().cloned());
        parts.extend(self.commands.iter().map(|(c, _)| c.clone()));
        parts.join(" ")
    }
}

type Tool = (&'static str, &'static str, bool, &'static str, &'static str);

fn f(level: Level, text: impl Into<String>) -> Finding {
    Finding {
        level,
        text: text.into(),
        detail: Vec::new(),
        list: Vec::new(),
        commands: Vec::new(),
    }
}

fn short(home: &Path, app: &Path) -> String {
    let shown = match app.strip_prefix("/Applications") {
        Ok(rel) => rel.display().to_string(),
        Err(_) => crate::ui::tilde(home, app),
    };
    shown.trim_end_matches(".app").to_string()
}

fn ok(ctx: &Ctx, cmd: &str, args: &[&str]) -> bool {
    ctx.sys.run(cmd, args).map(|o| o.ok()).unwrap_or(false)
}

pub fn checks(ctx: &Ctx) -> Result<Vec<Finding>> {
    checks_with(ctx, search::load_index(ctx.sys).ok().flatten())
}

fn checks_with(ctx: &Ctx, idx: Option<search::Index>) -> Result<Vec<Finding>> {
    let tools = command_line_tools(ctx);
    let has_git = tools.level == Level::Ok;
    let mut out = vec![tools];
    let has_brew = ok(ctx, "brew", &["--version"]);
    out.push(if has_brew {
        f(Level::Ok, "Homebrew is installed")
    } else {
        no_brew(ctx)
    });
    if has_brew {
        out.extend(locked_folders(ctx));
    }
    out.extend(missing_tools(ctx));
    let inst = if has_brew {
        packages::read_installed(ctx.sys).ok()
    } else {
        None
    };
    let scan = by_hand::scan(ctx, inst.as_ref(), idx.as_ref());
    if has_brew && idx.is_none() {
        out.push(
            f(
                Level::Note,
                "Homebrew has no index on this Mac yet, so apps installed by hand were not matched to casks and heimr add cannot distinguish a formula from a cask",
            )
            .run("brew update", "fetches the index"),
        );
    }
    out.push(app_management(ctx, &scan));
    out.extend(left_aside(ctx));
    out.extend(switched_off_agent(ctx));
    if let (Some(idx), Some(inst)) = (&idx, &inst) {
        out.extend(shared_commands(ctx, idx, inst));
    }
    out.extend(by_hand_findings(ctx, idx.as_ref(), &scan));
    out.extend(account(ctx));
    out.extend(login_shell(ctx));
    if has_repo(ctx) {
        out.extend(identity(ctx));
        out.extend(apply_holds(ctx));
        out.extend(crate::machines::leftover_agent(ctx).map(problem));
    } else {
        out.extend(no_repo(ctx, has_git));
    }
    out.push(by_hand_steps());
    Ok(out)
}

fn has_repo(ctx: &Ctx) -> bool {
    ctx.sys.exists(&ctx.config_path())
}

fn apply_holds(ctx: &Ctx) -> Option<Finding> {
    if ctx.only_controls() {
        return None;
    }
    let state = crate::state::State::load(ctx.sys, &ctx.state_path).ok()?;
    let held = crate::machines::held(ctx, &state).map(|held| held.failure());
    let another = || crate::machines::belongs_to_another(ctx, &state);
    held.or_else(another).map(problem)
}

fn identity(ctx: &Ctx) -> Option<Finding> {
    (!crate::repo::has_identity(ctx)).then(|| {
        f(
            Level::Note,
            format!(
                "Git has no user.name or user.email for {}; `heimr commit` needs both",
                ctx.repo.display()
            ),
        )
    })
}

fn no_repo(ctx: &Ctx, has_git: bool) -> Vec<Finding> {
    let mut out = Vec::new();
    let asks = [
        "-c",
        "user.useConfigOnly=true",
        "var",
        "GIT_COMMITTER_IDENT",
    ];
    if has_git && !ok(ctx, "git", &asks) {
        out.push(
            f(
                Level::Note,
                "Git has no user.name or user.email yet, and every commit needs both",
            )
            .run(
                "git config --global user.name \"Your Name\"",
                "sets the name",
            )
            .run(
                "git config --global user.email you@example.org",
                "sets the address",
            ),
        );
    }
    out.push(
        f(Level::Note, "There is no config repository on this Mac yet")
            .run("heimr init --new", "starts one")
            .run("heimr init <git url>", "clones an existing one"),
    );
    out
}

fn no_brew(ctx: &Ctx) -> Finding {
    let brew = format!("{}/bin/brew", crate::bootstrap::brew_prefix(ctx.sys));
    if !ctx.sys.exists(Path::new(&brew)) {
        return no_homebrew(ctx, "Homebrew is missing");
    }
    let text = format!("Homebrew is installed, but {brew} is not on the PATH of this shell");
    if !ctx.is_managed(crate::areas::AreaKind::Packages) {
        return no_homebrew(ctx, &text);
    }
    f(Level::Problem, text).run(
        format!("eval \"$({brew} shellenv)\""),
        "adds it for this shell; new ones read it from ~/.zprofile",
    )
}

fn command_line_tools(ctx: &Ctx) -> Finding {
    if ok(ctx, "xcode-select", &["-p"]) {
        f(Level::Ok, "Command Line Tools are installed")
    } else {
        let what = if crate::bootstrap::homebrew_refuses(ctx.sys) {
            "installs them"
        } else {
            "installs them and Homebrew"
        };
        f(Level::Problem, "Command Line Tools are missing")
            .run("heimr bootstrap", what)
            .run("xcode-select --install", "installs only them")
    }
}

fn missing_tools(ctx: &Ctx) -> Vec<Finding> {
    if !ctx.is_managed(crate::areas::AreaKind::Packages) {
        return Vec::new();
    }
    let d = &ctx.desired;
    let tools: [Tool; 6] = [
        (
            "mas",
            "version",
            !d.appstore.is_empty(),
            "App Store apps are listed",
            "mas",
        ),
        (
            if d.vscode.is_empty() {
                "code"
            } else {
                packages::editor(ctx.sys)
            },
            "--version",
            !d.vscode.is_empty(),
            "VS Code extensions are listed",
            "visual-studio-code",
        ),
        (
            "cargo",
            "--version",
            !d.cargo.is_empty(),
            "Cargo tools are listed",
            "rust",
        ),
        (
            "go",
            "version",
            !d.go.is_empty(),
            "Go tools are listed",
            "go",
        ),
        (
            "npm",
            "--version",
            !d.npm.is_empty(),
            "npm tools are listed",
            "node",
        ),
        (
            "uv",
            "--version",
            !d.uv.is_empty(),
            "uv tools are listed",
            "uv",
        ),
    ];
    let mut out = Vec::new();
    for (tool, arg, needed, why, package) in tools {
        if needed && !ok(ctx, tool, &[arg]) {
            out.push(missing_tool(ctx, tool, why, package));
        }
    }
    out
}

fn missing_tool(ctx: &Ctx, tool: &str, why: &str, package: &str) -> Finding {
    let listed = ctx.desired.formulae.iter().any(|x| x == package)
        || ctx.desired.casks.iter().any(|c| c.name == package);
    let x = f(Level::Note, format!("{tool} is not on PATH")).why(why);
    if listed {
        return x.why(format!(
            "the repo lists {package}, which brings it, so heimr apply installs it first"
        ));
    }
    x.why(format!(
        "Homebrew installs {package} by itself during heimr apply; the repo does not list {package}, so heimr status shows it as not in the repo afterwards. heimr prune keeps it as long as the repo lists tools that need it"
    ))
    .run(
        format!("heimr add {package}"),
        "lists it, so that it is kept and every Mac receives it",
    )
}

fn locked_folders(ctx: &Ctx) -> Option<Finding> {
    if !ctx.is_managed(crate::areas::AreaKind::Packages) {
        return None;
    }
    let args = ["doctor", "check_access_directories"];
    let said = ctx
        .sys
        .run_env_timeout("brew", &args, &crate::runner::BREW_ENV, 60)
        .ok()?;
    let text = format!("{}\n{}", said.stdout_str(), said.stderr);
    let folders: Vec<String> = text
        .lines()
        .skip_while(|l| !l.contains("not writable"))
        .skip(1)
        .take_while(|l| l.trim_start().starts_with('/'))
        .map(|l| l.trim().to_string())
        .collect();
    if folders.is_empty() {
        return None;
    }
    let quoted: Vec<String> = folders
        .iter()
        .map(|p| crate::output::shell_quote(p))
        .collect();
    let quoted = quoted.join(" ");
    Some(
        f(
            Level::Problem,
            "Homebrew cannot write into all of its folders",
        )
        .why("It installs nothing until this account owns them and has write access.")
        .items(folders)
        .run(
            format!("sudo chown -R \"$(id -un)\" {quoted}"),
            "makes this account the owner",
        )
        .run(format!("chmod u+w {quoted}"), "lets it write there"),
    )
}

fn app_management(ctx: &Ctx, scan: &by_hand::Scan) -> Finding {
    let Some(app) = scan.managed.iter().find(|a| a.starts_with("/Applications")) else {
        return f(
            Level::Note,
            "App Management could not be checked (no Homebrew-installed app found yet)",
        );
    };
    if ok(ctx, "test", &["-w", &app.to_string_lossy()]) {
        return f(Level::Ok, "The terminal may change apps (App Management)");
    }
    let arrow = if crate::ui::out().utf8 { "→" } else { ">" };
    f(
        Level::Problem,
        format!("The terminal cannot write into {}", app.display()),
    )
    .why(format!(
        "Allow it under System Settings {arrow} Privacy & Security {arrow} App Management, then reopen the terminal. Without it a failed adopt removes the app."
    ))
}

fn left_aside(ctx: &Ctx) -> Vec<Finding> {
    crate::commands::left_aside(ctx)
        .into_iter()
        .map(|left| match left.back {
            Some(back) => f(Level::Problem, left.what).run(back, "restores it"),
            None => f(Level::Note, left.what),
        })
        .collect()
}

fn shared_commands(ctx: &Ctx, idx: &search::Index, inst: &packages::Installed) -> Vec<Finding> {
    let mut out = Vec::new();
    for c in &ctx.desired.casks {
        if inst.casks.contains(&c.name) {
            continue;
        }
        let Some(p) = idx.current(Kind::Cask, &c.name) else {
            continue;
        };
        let bins: HashSet<String> = p
            .binaries
            .iter()
            .map(|b| b.rsplit('/').next().unwrap_or(b).to_string())
            .collect();
        if bins.is_empty() {
            continue;
        }
        for formula in &inst.formulae_requested {
            if let Some(fp) = idx.get(Kind::Formula, formula) {
                let shared: Vec<&String> = fp.execs.iter().filter(|e| bins.contains(*e)).collect();
                if !shared.is_empty() {
                    out.push(same_commands(formula, &c.name, &shared));
                }
            }
        }
    }
    out
}

fn same_commands(formula: &str, cask: &str, shared: &[&String]) -> Finding {
    f(
        Level::Problem,
        format!(
            "Formula {formula} and cask {cask} install the same commands ({})",
            shared
                .iter()
                .take(3)
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
    .run(
        format!("brew uninstall --formula {formula}"),
        "removes the formula so the cask can install its commands",
    )
}

fn by_hand_findings(ctx: &Ctx, idx: Option<&search::Index>, scan: &by_hand::Scan) -> Vec<Finding> {
    let home = &ctx.home;
    let mut out = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    for app in &scan.apps {
        if !app.listed && packages::ignores(&ctx.desired, packages::PackageKind::Cask, &app.cask) {
            kept.push(short(home, &app.path));
        } else if app.listed {
            out.push(listed_by_hand(ctx, idx, scan, app));
        } else {
            out.push(unmanaged_app(ctx, scan, app));
        }
    }
    for (dir, cask) in &scan.owned {
        out.push(
            f(
                Level::Note,
                format!(
                    "{} was installed by hand; the repo lists the cask {cask}",
                    crate::ui::tilde(home, dir)
                ),
            )
            .run(format!("heimr apply packages {cask}"), "installs over it"),
        );
    }
    out.extend(app_group(kept, |k| {
        format!(
            "{} installed by hand, as listed in [packages] ignore",
            crate::output::n(k, "app remains", "apps remain")
        )
    }));
    out.extend(app_group(scan.toolbox.clone(), |k| {
        format!(
            "{} from JetBrains Toolbox, which manages them itself",
            crate::output::n(k, "app comes", "apps come")
        )
    }));
    out.extend(app_group(scan.ipad.clone(), |k| {
        format!(
            "{} from the App Store, which mas cannot install",
            crate::output::n(k, "iPad app", "iPad apps")
        )
    }));
    let no_cask = scan.no_cask.iter().map(|a| short(home, a)).collect();
    out.extend(app_group(no_cask, |k| {
        format!(
            "{} installed by hand because heimr found no matching cask",
            crate::output::n(k, "app remains", "apps remain")
        )
    }));
    out
}

fn app_group(list: Vec<String>, text: impl FnOnce(usize) -> String) -> Option<Finding> {
    (!list.is_empty()).then(|| f(Level::Note, text(list.len())).items(list))
}

fn listed_by_hand(
    ctx: &Ctx,
    idx: Option<&search::Index>,
    scan: &by_hand::Scan,
    app: &by_hand::App,
) -> Finding {
    let shown = crate::ui::tilde(&ctx.home, &app.path);
    let first = packages::copy_in_its_folder(ctx, scan, app).filter(|a| a.path != app.path);
    if let Some(first) = first {
        return f(
            Level::Note,
            format!(
                "{shown} is a second copy of {}",
                crate::ui::tilde(&ctx.home, &first.path)
            ),
        )
        .why("heimr leaves it where it is; move it to the Trash if it is not needed");
    }
    let mut x = f(
        Level::Note,
        format!("{shown} is installed by hand and listed in the repo"),
    );
    if let Some(target) = packages::apps_apart(ctx, idx, scan, &app.cask) {
        return x.why(move_first(&ctx.home, &app.cask, &target));
    }
    if packages::other_folder(ctx, &app.cask, app.appdir.as_deref()).is_some() {
        if let Some(dir) = &app.appdir {
            x = x.why(format!("It needs appdir = \"{dir}\" in the cask entry."));
        }
        x = x.run(
            format!("heimr capture packages cask/{}", app.cask),
            "records its folder first",
        );
    }
    x.run(
        format!("heimr apply packages cask/{}", app.cask),
        "lets Homebrew take it over",
    )
}

fn move_first(home: &Path, cask: &str, target: &str) -> String {
    format!(
        "The apps of {cask} are in different folders; {} {} first.",
        packages::MOVE_APPS,
        crate::ui::tilde(home, Path::new(target))
    )
}

fn unmanaged_app(ctx: &Ctx, scan: &by_hand::Scan, app: &by_hand::App) -> Finding {
    let x = f(
        Level::Note,
        format!("{} is not managed", crate::ui::tilde(&ctx.home, &app.path)),
    )
    .run(
        format!("heimr capture packages cask/{}", app.cask),
        "lists it",
    );
    if let Some(folder) = packages::unlisted_apart(ctx, scan, &app.cask) {
        return x.why(move_first(&ctx.home, &app.cask, &folder));
    }
    x.run(
        format!("heimr apply packages cask/{}", app.cask),
        "lets Homebrew take it over",
    )
}

fn account(ctx: &Ctx) -> Option<Finding> {
    let want = ctx.config.root.settings.account.as_ref()?;
    let o = ctx.sys.run("id", &["-un"]).ok()?;
    let have = o.stdout_str().trim().to_string();
    (!have.is_empty() && &have != want).then(|| {
        f(
            Level::Note,
            format!("The account is {have}, but the repo expects {want}"),
        )
    })
}

fn login_shell(ctx: &Ctx) -> Option<Finding> {
    let what = crate::areas::system::shell_trouble(ctx)?;
    Some(
        f(Level::Problem, what)
            .why("new terminal windows and SSH sessions cannot start it")
            .run("chsh -s /bin/zsh", "returns to the shell of macOS"),
    )
}

fn by_hand_steps() -> Finding {
    f(Level::Note, "Some steps have to be carried out by hand").items(
        [
            "App Store sign-in",
            "Privacy & Security permissions",
            "licenses",
            "login items",
        ]
        .map(String::from)
        .to_vec(),
    )
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no reason given")
        .to_string()
}

fn borrowed_finding(
    ctx: &Ctx,
    policy: &crate::agent::Policy,
    remote: &str,
    listed: &Result<Output>,
) -> Option<Finding> {
    let (Ok(o), Some(k)) = (listed, &policy.git_key) else {
        return None;
    };
    let taken = o
        .ok()
        .then(|| crate::setup::borrowed_key(ctx, &o.stderr, &ctx.expand_home(k)))
        .flatten()?;
    Some(
        f(
            Level::Problem,
            format!("{remote} lets the agent in only with {taken}, a key from the SSH configuration of this Mac"),
        )
        .why("the agent's own key is not added there, and an unattended run cannot rely on the key of a user")
        .run(
            "heimr agent key",
            "shows the public key to add as a deploy key with write access",
        ),
    )
}

fn remote_url(ctx: &Ctx, remote: &str) -> Option<String> {
    let asked = crate::remote::git(ctx, &["ls-remote", "--get-url", remote]);
    if let Some(o) = asked.ok().filter(|o| o.ok()) {
        return Some(o.stdout_str().trim().to_string());
    }
    let bytes = ctx.sys.read(&ctx.repo.join(".git/config")).ok()??;
    let text = String::from_utf8_lossy(&bytes);
    let header = format!("[remote \"{remote}\"]");
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == header;
        } else if inside {
            if let Some(url) = line
                .strip_prefix("url")
                .map(str::trim_start)
                .and_then(|r| r.strip_prefix('='))
            {
                return Some(url.trim().to_string());
            }
        }
    }
    None
}

fn over_https(url: Option<&str>) -> bool {
    url.map(str::to_lowercase)
        .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
}

fn on_disk(url: Option<&str>) -> bool {
    url.is_some_and(|u| {
        u.starts_with("file://")
            || u.starts_with('/')
            || u.starts_with('.')
            || u.starts_with('~')
            || !(u.contains("://") || u.contains(':'))
    })
}

fn reach(ctx: &Ctx, policy: &crate::agent::Policy, on: bool) -> Vec<Finding> {
    let remote = crate::remote::remote_name(ctx);
    let ssh = match &policy.git_key {
        Some(k) => crate::agent::ssh_command(&ctx.expand_home(k)),
        None => "ssh -o BatchMode=yes -o IdentityAgent=none".to_string(),
    };
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", ssh.as_str()),
        ("LC_ALL", "C"),
    ];
    let url = remote_url(ctx, &remote);
    let https = over_https(url.as_deref());
    let local = on_disk(url.as_deref());
    let own = policy.git_key.is_some() && !https && !local;
    let told = format!("{ssh} -v");
    let telling = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_SSH_COMMAND", told.as_str()),
        ("LC_ALL", "C"),
    ];
    let listed = list_probe(ctx, &remote, &telling);
    if let Some(found) = borrowed_finding(ctx, policy, &remote, &listed) {
        return vec![found];
    }
    match listed {
        Ok(o) if o.ok() => {
            let mut out = vec![f(
                Level::Ok,
                format!(
                    "{remote} answers without a prompt{}",
                    if own { ", with the agent's own key" } else { "" }
                ),
            )];
            if on {
                out.push(trial_push(ctx, &remote, &env));
            }
            out
        }
        Ok(o) if own => vec![f(
            Level::Problem,
            format!("{remote} does not take the agent's key"),
        )
        .why(crate::remote::without_debug(&o.stderr))
        .run(
            "heimr agent key",
            "shows the public key to add as a deploy key with write access",
        )],
        Ok(o) if https => vec![https_finding(ctx, &remote, on, &o.stderr)],
        Ok(o) if local => vec![folder_finding(&remote, &o.stderr)],
        Ok(o) => vec![f(
            if on { Level::Problem } else { Level::Note },
            format!("{remote} answers only through the SSH agent or with a password, which an unattended run cannot count on"),
        )
        .why(crate::remote::without_debug(&o.stderr))
        .run("heimr agent key", "creates a key of its own for the agent")],
        Err(e) => vec![f(Level::Problem, format!("{remote} did not answer")).why(format!("{e:#}"))],
    }
}

fn folder_finding(remote: &str, said: &str) -> Finding {
    f(
        Level::Problem,
        format!("{remote} is a folder on this Mac and could not be read"),
    )
    .why(crate::remote::without_debug(said))
}

fn https_finding(ctx: &Ctx, remote: &str, on: bool, said: &str) -> Finding {
    f(
        if on { Level::Problem } else { Level::Note },
        format!("{remote} answers over HTTPS only with a password or token from the keychain, which an unattended run cannot count on"),
    )
    .why(crate::remote::without_debug(said))
    .run(
        format!(
            "git -C {} remote set-url {remote} <ssh address>",
            crate::output::shell_quote(&ctx.repo.to_string_lossy())
        ),
        "lets the agent reach it with a key of its own",
    )
}

pub fn list_probe(ctx: &Ctx, remote: &str, env: &[(&str, &str)]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    ctx.sys.run_env_timeout(
        "git",
        &["-C", &repo, "ls-remote", "--heads", remote],
        env,
        30,
    )
}

pub fn push_probe(ctx: &Ctx, remote: &str, env: &[(&str, &str)]) -> Result<Output> {
    let repo = ctx.repo.to_string_lossy().into_owned();
    ctx.sys.run_env_timeout(
        "git",
        &[
            "-C",
            &repo,
            "push",
            "--dry-run",
            "--no-verify",
            "--porcelain",
            remote,
            "HEAD:refs/heads/heimr-doctor-probe",
        ],
        env,
        30,
    )
}

fn trial_push(ctx: &Ctx, remote: &str, env: &[(&str, &str)]) -> Finding {
    let pushed = push_probe(ctx, remote, env);
    match pushed {
        Ok(p) if p.ok() => f(Level::Ok, "The agent may push its report"),
        Ok(p) => f(
            Level::Problem,
            "The agent may not push to the repository, so its reports cannot arrive",
        )
        .why(first_line(&p.stderr))
        .run("heimr agent key", "shows the key that needs write access"),
        Err(e) => f(
            Level::Problem,
            format!("{remote} did not answer a trial push"),
        )
        .why(format!("{e:#}")),
    }
}

fn sending(ctx: &Ctx) -> Vec<Finding> {
    let mut out = Vec::new();
    let others = ctx.other_machines();
    if others.is_empty() {
        return out;
    }
    let fleet = crate::remote::load_fleet(ctx);
    out.push(signing_finding(ctx, &fleet));
    let (kept, open): (Vec<String>, Vec<String>) = others
        .into_iter()
        .partition(|m| fleet.trusted.contains_key(m));
    if !kept.is_empty() {
        out.push(
            f(
                Level::Ok,
                "Reports from these Macs count only when signed with their trusted key",
            )
            .items(kept),
        );
    }
    if let Some(first) = open.first().cloned() {
        out.push(
            f(Level::Note, "Reports from these Macs are not trusted yet")
                .items(open)
                .run(
                    format!(
                        "heimr fleet trust {} <fingerprint>",
                        crate::output::quoted_names(&[&first])
                    ),
                    "pins the key that heimr remote status shows on that Mac",
                ),
        );
    }
    out
}

fn signing_finding(ctx: &Ctx, fleet: &crate::remote::Fleet) -> Finding {
    if let Some(signer) = &fleet.signer {
        let shown = crate::remote::parse_key(&signer.line)
            .map(|k| crate::remote::describe(&k))
            .unwrap_or_else(|_| signer.line.clone());
        return f(
            Level::Ok,
            format!("Requests from this Mac are signed with {shown}"),
        );
    }
    let repo = ctx.repo.to_string_lossy().into_owned();
    let config = |name: &str| {
        ctx.sys
            .run("git", &["-C", &repo, "config", "--get", name])
            .ok()
            .filter(|o| o.ok())
            .map(|o| o.stdout_str().trim().to_string())
            .filter(|v| !v.is_empty())
    };
    match (config("gpg.format"), config("user.signingkey")) {
        (Some(format), Some(key)) if format == "ssh" => f(
            Level::Ok,
            format!(
                "Requests from this Mac are signed with {}",
                key.strip_prefix("key::").unwrap_or(&key)
            ),
        ),
        _ => f(Level::Note, "This Mac has no SSH key to sign requests with")
            .why("fleet plan, doctor, apply and upgrade then need one")
            .run(
                "heimr fleet key",
                "shows the keys of this Mac and uses the selected one",
            ),
    }
}

pub fn remote_problems(ctx: &Ctx) -> Vec<String> {
    remote_checks(ctx)
        .into_iter()
        .filter(|finding| finding.level == Level::Problem)
        .map(|finding| finding.text)
        .collect()
}

fn other_state(ctx: &Ctx) -> Option<Finding> {
    let others = crate::agent::under_other_states(ctx);
    let note = crate::agent::other_state_note(ctx, &others.first()?.state_path);
    Some(
        f(
            Level::Problem,
            "The agent works with another state file than this folder, so heimr shows a setup it does not use",
        )
        .why(note)
        .run("heimr remote setup", "sets it up again for this folder")
        .run("heimr remote off", "switches remote control off"),
    )
}

fn remote_is_off(ctx: &Ctx) -> Finding {
    let kept = crate::remote::lost_permissions(ctx);
    let place = if crate::remote::takes_requests_elsewhere(ctx) {
        "for this repository"
    } else {
        "on this Mac"
    };
    let off = f(Level::Note, format!("Remote control is off {place}"));
    kept.into_iter().fold(off, Finding::why).run(
        "heimr remote setup",
        "takes a key, sets up the agent and switches remote control on",
    )
}

pub fn remote_checks(ctx: &Ctx) -> Vec<Finding> {
    use crate::agent;
    use crate::remote::{self, Mode};
    let mut out = Vec::new();
    let policy = match agent::load_policy(ctx) {
        Ok(p) => p,
        Err(e) => {
            out.push(
                f(Level::Problem, format!("{e:#}"))
                    .why("the agent does not run until it can read its policy")
                    .run(
                        "heimr agent install --reset",
                        "writes a new policy without the options of the old one",
                    ),
            );
            agent::Policy::default()
        }
    };
    let grant = match remote::load_grant(ctx) {
        Ok(g) => g,
        Err(e) => {
            out.push(f(Level::Problem, format!("{e:#}")).run(
                "heimr remote off",
                "removes the grant; heimr remote setup sets it up again",
            ));
            None
        }
    };
    let on = grant
        .as_ref()
        .is_some_and(|g| remote::effective(ctx, Some(g)) != Mode::Off);
    out.extend(other_state(ctx));
    match &grant {
        None if remote::still_on(ctx).is_some() => {}
        None => out.push(remote_is_off(ctx)),
        Some(g) => out.extend(grant_checks(ctx, g, &policy, on)),
    }
    out.extend(direct_requests(ctx, grant.is_some()));
    out.extend(installed_agent(ctx, &policy));
    if policy.git_key.is_some() && policy.signers.is_none() {
        out.push(
            f(
                Level::Note,
                "The agent pushes with a key of its own but takes unsigned commits",
            )
            .why("a key taken from one Mac could then change what every Mac applies")
            .run(
                format!("{} --signers <file>", agent::install_command(&policy)),
                "takes only commits signed by an allowed key",
            ),
        );
    }
    if crate::repo::is_git(ctx.sys, &ctx.repo) {
        out.extend(reach(ctx, &policy, on));
    }
    out.extend(sending(ctx));
    out
}

fn grant_checks(
    ctx: &Ctx,
    g: &crate::remote::Grant,
    policy: &crate::agent::Policy,
    on: bool,
) -> Vec<Finding> {
    use crate::agent;
    use crate::remote::{self, Mode};
    let mut out = vec![grant_state(ctx, g, on)];
    if on && remote::started_ahead(ctx, g) {
        out.push(
            f(
                Level::Problem,
                "This Mac refuses every request, because its count starts at a time its clock has not reached",
            )
            .why("the clock was ahead when the count began")
            .run("heimr remote setup", "starts the count again from the clock"),
        );
    }
    out.extend(agent_state(ctx, policy));
    if g.mode() == Mode::Manage && policy.signers.is_none() {
        out.push(
            f(
                Level::Problem,
                "Mode manage runs requests only at signed commits, and the agent names no allowed signers",
            )
            .run(
                format!(
                    "{} --signers <file>",
                    agent::install_command(&agent::Policy {
                        signers: None,
                        require_signed: false,
                        ..policy.clone()
                    })
                ),
                "names who may sign the commits this Mac takes",
            ),
        );
    }
    let poll = remote::poll_plist(ctx);
    let taken = agent::owner(ctx, &poll).is_some_and(|o| o != agent::Owner::Here);
    let missing = !ctx.sys.exists(&poll) || (taken && agent::unanswered(ctx).is_none());
    if g.poll > 0 && missing {
        out.push(
            f(
                Level::Problem,
                "The poll that looks for requests every minute is missing",
            )
            .run(agent::install_command(policy), "sets it up again"),
        );
    }
    out.push(report_key(ctx));
    if let Some(e) = remote::load_memo(ctx).publish_error {
        out.push(
            f(
                Level::Problem,
                "The last report did not reach the repository",
            )
            .why(e),
        );
    }
    out
}

fn direct_requests(ctx: &Ctx, granted: bool) -> Vec<Finding> {
    use crate::remote::authorized;
    let known = match authorized::known(ctx) {
        Ok(known) => known,
        Err(e) => {
            return vec![f(
                Level::Problem,
                "The line for direct requests could not be checked",
            )
            .why(format!("{e:#}"))]
        }
    };
    let mut out: Vec<Finding> = known.iter().map(|k| direct_key(ctx, k, granted)).collect();
    if granted && !known.is_empty() && authorized::remote_login(ctx) == Some(false) {
        out.push(f(Level::Problem, authorized::LOGIN_OFF));
    }
    out
}

fn direct_key(ctx: &Ctx, known: &crate::remote::authorized::Known, granted: bool) -> Finding {
    let again = "heimr remote direct on --key <key>";
    let shown = crate::ui::tilde(&ctx.home, &crate::remote::authorized::file(ctx));
    if let Some(other) = known.others.first() {
        return f(
            Level::Problem,
            "Another line allows the key for direct requests as well",
        )
        .why(format!("{}; delete it by hand", other.text(ctx)));
    }
    if !granted {
        return f(
            Level::Note,
            format!("{shown} still lists a key for direct requests, though remote control is off"),
        )
        .why("heimr refuses its requests, so the line only waits to be removed")
        .run("heimr remote direct off", "removes it");
    }
    if !known.there {
        return f(
            Level::Problem,
            format!("The line for direct requests is missing from {shown}"),
        )
        .why(format!("it was written for {}", known.key))
        .run(again, "writes it again");
    }
    if !ctx.sys.exists(Path::new(&known.program)) {
        return f(
            Level::Problem,
            format!(
                "Direct requests start {}, and there is no such file",
                known.program
            ),
        )
        .run(again, "writes the line again with the heimr that runs here");
    }
    f(
        Level::Ok,
        format!("Direct requests over SSH are allowed with {}", known.key),
    )
}

fn grant_state(ctx: &Ctx, g: &crate::remote::Grant, on: bool) -> Finding {
    use crate::agent;
    use crate::remote;
    if g.until.is_some_and(|u| u <= agent::now()) {
        return f(Level::Problem, "The grant for remote control has run out")
            .run("heimr remote setup", "switches it on again");
    }
    if !on {
        return f(
            Level::Note,
            "[automation] remote in heimr.toml keeps this Mac from taking requests",
        );
    }
    f(
        Level::Ok,
        format!(
            "Remote control is on in mode {}{}",
            remote::effective(ctx, Some(g)).name(),
            g.until
                .map(|u| format!(" until {}", agent::local_time(u)))
                .unwrap_or_default()
        ),
    )
}

fn switched_off_agent(ctx: &Ctx) -> Option<Finding> {
    use crate::agent;
    let policy = agent::load_policy(ctx).unwrap_or_default();
    agent::switched_off(ctx).then(|| {
        f(Level::Problem, agent::SWITCHED_OFF)
            .run(agent::install_command(&policy), "starts it again")
    })
}

fn installed_agent(ctx: &Ctx, policy: &crate::agent::Policy) -> Vec<Finding> {
    use crate::{agent, background};
    let mut out = Vec::new();
    match agent::owner(ctx, &agent::plist_path(ctx)) {
        Some(agent::Owner::Elsewhere(_)) => return out,
        Some(agent::Owner::Nowhere(repo)) => return vec![lost_agent(ctx, policy, &repo)],
        _ => {}
    }
    if let Some(program) = agent::missing_program(ctx) {
        out.push(
            f(
                Level::Problem,
                format!("The agent starts {program}, and there is no such file"),
            )
            .run(
                agent::install_command(policy),
                "installs it again with the heimr that runs here",
            ),
        );
    }
    out.extend(unnamed_agent(ctx));
    if background::outdated(ctx) {
        out.push(f(Level::Problem, background::OUTDATED).run(
            background::RENEW,
            "installs it again with the settings of the agent",
        ));
    }
    if background::installed(ctx) && !background::loaded(ctx) {
        out.push(
            f(Level::Problem, background::NOT_LOADED)
                .run(background::RENEW, "installs and loads it again"),
        );
    }
    out
}

fn lost_agent(ctx: &Ctx, policy: &crate::agent::Policy, repo: &str) -> Finding {
    use crate::agent;
    let found = f(
        Level::Problem,
        "The agent on this Mac does not find its repository",
    )
    .why(agent::lost_note(ctx, repo));
    if ctx.only_controls() {
        return found.run("heimr agent uninstall", "removes it");
    }
    found.run(
        agent::install_command(policy),
        "sets it up for this repository",
    )
}

fn held_back(ctx: &Ctx) -> Option<Finding> {
    let left = crate::machines::leftover_agent(ctx);
    left.or_else(|| crate::agent::hold(ctx)).map(problem)
}

fn problem(held: crate::ui::Failure) -> Finding {
    let found = f(Level::Problem, held.what);
    let found = held.why.into_iter().fold(found, Finding::why);
    let ways = held.commands.into_iter();
    ways.fold(found, |found, way| found.run(way, ""))
}

fn numbered(runs: &Ctx) -> Option<Finding> {
    let state = crate::state::State::load(runs.sys, &runs.state_path).ok()?;
    let note = crate::machines::number_note(runs, &state, "this Mac")?;
    Some(f(Level::Note, note))
}

fn unnamed_agent(ctx: &Ctx) -> Option<Finding> {
    use crate::agent;
    let machines = &ctx.config.root.machine;
    let runs = agent::as_it_runs(ctx);
    if let Some(found) = held_back(ctx).or_else(|| numbered(runs.as_ref()?)) {
        return Some(found);
    }
    let name = agent::runs_as(ctx)?;
    let both = machines.contains_key(&name) && machines.contains_key(&ctx.machine);
    if both && name != ctx.machine {
        return Some(
            f(
                Level::Problem,
                format!(
                    "The agent runs as {name}, so nothing on this Mac answers for {}",
                    ctx.machine
                ),
            )
            .run(
                format!(
                    "heimr --machine {} agent install",
                    crate::output::shell_quote(&ctx.machine)
                ),
                format!("starts it as {}", ctx.machine),
            ),
        );
    }
    (!machines.is_empty() && !machines.contains_key(&name)).then(|| {
        f(
            Level::Problem,
            format!("The agent runs as {name}, and heimr.toml has no [machine] section of that name, so every run stops"),
        )
        .run(
            "heimr --machine <name> agent install",
            "starts it with the name of the section this Mac has",
        )
    })
}

fn agent_state(ctx: &Ctx, policy: &crate::agent::Policy) -> Option<Finding> {
    use crate::agent;
    if !ctx.sys.exists(&agent::plist_path(ctx)) {
        return Some(
            f(
                Level::Problem,
                "The agent that processes requests is not installed",
            )
            .run(agent::install_command(policy), "installs it"),
        );
    }
    match agent::owner(ctx, &agent::plist_path(ctx)) {
        Some(agent::Owner::Elsewhere(repo)) => {
            let repo = crate::ui::tilde(&ctx.home, Path::new(&repo));
            return Some(
                f(
                    Level::Problem,
                    format!("The agent on this Mac works for {repo}, so no requests are processed for this repository"),
                )
                .run(agent::install_command(policy), "takes it over"),
            );
        }
        Some(agent::Owner::Nowhere(_)) => return None,
        _ => {}
    }
    if agent::loaded(ctx).ok()? {
        return None;
    }
    Some(
        f(
            Level::Problem,
            "The agent is installed, but launchd has not loaded it",
        )
        .run(
            agent::install_command(policy),
            "installs and loads it again",
        ),
    )
}

fn report_key(ctx: &Ctx) -> Finding {
    use crate::remote;
    match ctx
        .sys
        .read(&remote::report_key_public(ctx))
        .ok()
        .flatten()
        .and_then(|b| remote::parse_key(String::from_utf8_lossy(&b).trim()).ok())
    {
        Some(k) => f(
            Level::Ok,
            format!(
                "Reports from this Mac are signed with {}",
                remote::fingerprint(&k)
            ),
        )
        .why("the Mac that sends requests can pin it with heimr fleet trust"),
        None => f(
            Level::Note,
            "The key that signs this Mac's reports is created with the first report",
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    All,
    Interfaces,
    Remote,
}

pub fn doctor(ctx: &Ctx, which: Checks) -> Result<i32> {
    let findings = match which {
        Checks::Remote => remote_checks(ctx),
        Checks::Interfaces => interfaces(ctx),
        Checks::All => {
            let idx = search::load_index(ctx.sys);
            let mut all = probe_interfaces(ctx, &idx, false).unwrap_or_default();
            all.extend(checks_with(ctx, idx.ok().flatten())?);
            all
        }
    };
    let mut problems = 0;
    for x in &findings {
        let mark = match x.level {
            Level::Ok => crate::ui::Mark::Ok,
            Level::Note => crate::ui::Mark::Bullet,
            Level::Problem => {
                problems += 1;
                crate::ui::Mark::Fail
            }
        };
        let _forced = (x.level == Level::Problem).then(crate::ui::force);
        crate::ui::mark(mark, &x.text);
        for d in &x.detail {
            crate::ui::explain(mark, d);
        }
        crate::ui::items(mark, &x.list);
        crate::ui::commands(mark, &x.commands);
    }
    if problems > 0 {
        crate::ui::done(
            crate::ui::Mark::Fail,
            &format!("{}.", crate::output::n(problems, "problem", "problems")),
        );
    } else if which == Checks::Remote {
        crate::ui::done(
            crate::ui::Mark::Ok,
            "Nothing stands in the way of remote control on this Mac.",
        );
    } else if which == Checks::Interfaces {
        crate::ui::done(
            crate::ui::Mark::Ok,
            "Every tool used by heimr responds as expected.",
        );
    } else {
        crate::ui::done(
            crate::ui::Mark::Ok,
            if ctx.only_controls() {
                "No problems; this Mac only controls the others (control = true)."
            } else if has_repo(ctx) {
                "No problems; this Mac is ready for heimr apply."
            } else {
                "No problems; this Mac is ready for heimr init."
            },
        );
    }
    Ok(if problems > 0 { 1 } else { 0 })
}

const TESTED_BREW: &str = "7";
const TESTED_MAS: &str = "7";

fn json_gaps(v: &serde_json::Value) -> Vec<String> {
    let mut gaps = Vec::new();
    for list in ["formulae", "casks"] {
        if !v[list].is_array() {
            gaps.push(list.to_string());
        }
    }
    if let Some(f) = v["formulae"].as_array().and_then(|a| a.first()) {
        for key in [
            "name",
            "full_name",
            "installed",
            "versions",
            "revision",
            "outdated",
            "pinned",
            "linked_keg",
        ] {
            if f.get(key).is_none() {
                gaps.push(format!("formulae[].{key}"));
            }
        }
        if f["versions"].get("stable").is_none() {
            gaps.push("formulae[].versions.stable".into());
        }
        if let Some(i) = f["installed"].as_array().and_then(|a| a.first()) {
            for key in ["version", "installed_on_request"] {
                if i.get(key).is_none() {
                    gaps.push(format!("formulae[].installed[].{key}"));
                }
            }
        }
    }
    if let Some(c) = v["casks"].as_array().and_then(|a| a.first()) {
        for key in [
            "token",
            "full_token",
            "installed",
            "version",
            "outdated",
            "auto_updates",
            "bundle_short_version",
            "bundle_version",
        ] {
            if c.get(key).is_none() {
                gaps.push(format!("casks[].{key}"));
            }
        }
    }
    gaps
}

fn answer(ctx: &Ctx, cmd: &str, args: &[&str]) -> Option<String> {
    ctx.sys
        .run(cmd, args)
        .ok()
        .filter(|o| o.ok())
        .map(|o| format!("{}{}", o.stdout_str(), o.stderr))
}

fn ssh_url(remote: &str) -> String {
    if remote.contains("://") {
        return remote.to_string();
    }
    match remote.split_once(':') {
        Some((host, path)) if path.starts_with("~/") => format!("ssh://{host}/{path}"),
        Some((host, path)) => format!("ssh://{host}/{}", path.trim_start_matches('/')),
        None => remote.to_string(),
    }
}

pub fn interfaces(ctx: &Ctx) -> Vec<Finding> {
    let idx = search::load_index(ctx.sys);
    probe_interfaces(ctx, &idx, true).unwrap_or_else(|| {
        vec![no_homebrew(ctx, "Homebrew does not answer")]
            .into_iter()
            .chain(own_checks(ctx))
            .collect()
    })
}

fn no_homebrew(ctx: &Ctx, text: &str) -> Finding {
    if !ctx.is_managed(crate::areas::AreaKind::Packages) {
        return f(
            Level::Note,
            format!("{text}, and {}", packages::off_here(ctx)),
        );
    }
    let missing =
        f(Level::Problem, text).why("heimr installs, upgrades and removes packages through it");
    if crate::bootstrap::homebrew_refuses(ctx.sys) {
        return missing
            .why("its installer no longer runs on Intel Macs")
            .why("manage = { packages = false } in this Mac's section of heimr.toml leaves the packages out");
    }
    missing.run("heimr bootstrap", "installs it")
}

fn own_checks(ctx: &Ctx) -> Vec<Finding> {
    let mut out = Vec::new();
    out.extend(self_update_checks(ctx));
    out.extend(heimr_copies(ctx));
    out.extend(too_old_check(ctx));
    out
}

fn probe_interfaces(
    ctx: &Ctx,
    idx: &Result<Option<search::Index>>,
    index_note: bool,
) -> Option<Vec<Finding>> {
    let version = answer(ctx, "brew", &["--version"])?;
    let mut probe = BrewProbe {
        index_note,
        ..BrewProbe::default()
    };
    probe.info_json(ctx);
    probe.index(idx);
    probe.flags(ctx);
    probe.library(ctx);
    let mut out = probe.findings(&brew_version(&version));
    out.extend(mas_check(ctx));
    out.extend(own_checks(ctx));
    Some(out)
}

fn brew_version(answer: &str) -> String {
    answer
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("Homebrew "))
        .unwrap_or("?")
        .trim()
        .to_string()
}

#[derive(Default)]
struct BrewProbe {
    broken: Vec<(String, &'static str)>,
    notes: Vec<String>,
    index_note: bool,
}

impl BrewProbe {
    fn info_json(&mut self, ctx: &Ctx) {
        let problem = match ctx.sys.run("brew", &["info", "--json=v2", "--installed"]) {
            Ok(o) if o.ok() => match serde_json::from_slice::<serde_json::Value>(&o.stdout) {
                Ok(v) => {
                    let gaps = json_gaps(&v);
                    (!gaps.is_empty())
                        .then(|| format!("brew info --json=v2 lacks {}", gaps.join(", ")))
                }
                Err(_) => Some("brew info --json=v2 returns no JSON".into()),
            },
            _ => Some("brew info --json=v2 fails".into()),
        };
        if let Some(what) = problem {
            self.broken.push((
                what,
                "status, versions and upgrade read what is installed from it",
            ));
        }
    }

    fn index(&mut self, idx: &Result<Option<search::Index>>) {
        let users = "heimr search, pinned packages, casks with installers and the matching of apps installed by hand to casks all depend on it";
        match idx {
            Ok(Some(idx))
                if idx
                    .pkgs
                    .iter()
                    .any(|p| p.kind == Kind::Cask && !p.version.is_empty()) => {}
            Ok(Some(_)) => self.broken.push((
                "Homebrew's index has a form heimr does not support".into(),
                users,
            )),
            Ok(None) if self.index_note => self
                .notes
                .push("Homebrew has no index yet; brew update fetches it".into()),
            Ok(None) => {}
            Err(e) => self
                .broken
                .push((format!("Homebrew's index does not load: {e}"), users)),
        }
    }

    fn flags(&mut self, ctx: &Ctx) {
        for (args, flags, what) in [
            (
                ["bundle", "install", "--help"].as_slice(),
                ["--no-upgrade", "--verbose", "--file"].as_slice(),
                "apply runs brew bundle install with them",
            ),
            (
                ["bundle", "cleanup", "--help"].as_slice(),
                ["--force", "--zap", "--file", "--no-cargo", "--no-mas"].as_slice(),
                "prune runs brew bundle cleanup with them",
            ),
            (
                ["upgrade", "--help"].as_slice(),
                ["--formula", "--cask", "--no-quit"].as_slice(),
                "upgrade runs brew upgrade with them",
            ),
            (
                ["update", "--help"].as_slice(),
                ["--quiet"].as_slice(),
                "upgrade runs brew update with it",
            ),
        ] {
            let help = answer(ctx, "brew", args).unwrap_or_default();
            let lost: Vec<&str> = flags
                .iter()
                .copied()
                .filter(|f| !help.contains(f))
                .collect();
            if !lost.is_empty() {
                self.broken.push((
                    format!(
                        "brew {} no longer knows {}",
                        args[..args.len() - 1].join(" "),
                        lost.join(", ")
                    ),
                    what,
                ));
            }
        }
    }

    fn library(&mut self, ctx: &Ctx) {
        let Some(prefix) = answer(ctx, "brew", &["--repository"]) else {
            return;
        };
        let lib = Path::new(prefix.trim()).join("Library/Homebrew");
        let text = |path: &Path| -> String {
            ctx.sys
                .read(path)
                .ok()
                .flatten()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        let read = |file: &str| text(&lib.join(file));
        let mut command = read("system_command.rb");
        for part in ctx
            .sys
            .list_dir(&lib.join("system_command"))
            .unwrap_or_default()
        {
            command.push_str(&text(&part));
        }
        if !command.is_empty() && !command.contains("SUDO_ASKPASS") {
            self.broken.push((
                "Homebrew no longer asks for the sudo password through SUDO_ASKPASS".into(),
                "a password prompt could wait unseen behind heimr's progress bar",
            ));
        }
        if read("utils/sudo.sh").contains("--reset-timestamp")
            && !command.is_empty()
            && !command.contains("HOMEBREW_SUDO_CHECKED")
        {
            self.broken.push((
                "Homebrew resets sudo's credentials before its first sudo command, and HOMEBREW_SUDO_CHECKED no longer prevents that".into(),
                "casks with installers or uninstall scripts fail although heimr asked for administrator rights",
            ));
        }
        let config = read("env_config.rb");
        if config.is_empty() {
            return;
        }
        let lost: Vec<&str> = [
            "HOMEBREW_NO_COLOR",
            "HOMEBREW_NO_EMOJI",
            "HOMEBREW_NO_ENV_HINTS",
            "HOMEBREW_NO_AUTO_UPDATE",
        ]
        .into_iter()
        .filter(|name| !config.contains(name))
        .collect();
        if !lost.is_empty() {
            self.notes.push(format!(
                "Homebrew no longer knows {}; heimr still filters the output of Homebrew",
                lost.join(", ")
            ));
        }
    }

    fn findings(self, version: &str) -> Vec<Finding> {
        let mut out = Vec::new();
        if self.broken.is_empty() {
            let mut x = f(
                Level::Ok,
                format!("Homebrew {version} answers as heimr expects"),
            );
            if version.split('.').next() != Some(TESTED_BREW) {
                x = x.why(format!(
                    "heimr was tested with Homebrew {TESTED_BREW}.x; this version passed the same checks"
                ));
            }
            out.push(x);
        }
        for (what, why) in self.broken {
            out.push(f(Level::Problem, what).why(why).run(
                "heimr doctor --interfaces",
                "checks again after brew update",
            ));
        }
        for n in self.notes {
            out.push(f(Level::Note, n));
        }
        out
    }
}

fn mas_check(ctx: &Ctx) -> Option<Finding> {
    let v = answer(ctx, "mas", &["version"])?;
    let v = v.lines().next().unwrap_or("").trim().to_string();
    let outdated = answer(ctx, "mas", &["help", "outdated"]).unwrap_or_default();
    if !outdated.contains("--json") {
        return Some(
            f(
                Level::Problem,
                format!("mas {v} has no mas outdated --json"),
            )
            .why("upgrade and status --outdated read the App Store's updates from it"),
        );
    }
    let mut x = f(Level::Ok, format!("mas {v} answers as heimr expects"));
    if v.split('.').next() != Some(TESTED_MAS) {
        x = x.why(format!("heimr was tested with mas {TESTED_MAS}.x"));
    }
    Some(x)
}

fn self_update_checks(ctx: &Ctx) -> Vec<Finding> {
    let homebrew = packages::from_homebrew();
    let me = if homebrew {
        None
    } else {
        packages::cargo_installs(ctx.sys)
            .into_iter()
            .find(|i| i.name == "heimr")
    };
    let mut out = Vec::new();
    if homebrew && !ctx.is_managed(AreaKind::Packages) {
        let mut x = f(Level::Note, "heimr upgrade leaves this heimr unchanged").why(format!(
            "heimr comes from Homebrew, and {}",
            packages::off_here(ctx)
        ));
        for c in crate::commands::self_update_commands(ctx) {
            x = x.run(c, "updates heimr");
        }
        out.push(x);
    } else if homebrew {
        out.push(f(
            Level::Ok,
            "heimr updates through Homebrew, like every formula",
        ));
    } else if let Some(from) = crate::setup::copied_from(ctx) {
        out.push(
            f(Level::Note, "heimr upgrade leaves this heimr unchanged").why(format!(
                "heimr fleet on {from} copied it to ~/{}; heimr fleet upgrade --ssh --yes there copies a newer one",
                crate::setup::COPIED
            )),
        );
    } else if me.is_none() && packages::from_installer(ctx.sys) {
        out.push(installer_note(ctx));
    }
    match me.map(|i| i.source) {
        Some(packages::CargoSource::Git { url, reference, .. }) => {
            out.extend(git_source(ctx, &url, reference));
        }
        Some(packages::CargoSource::Registry) => out.push(registry_source()),
        Some(packages::CargoSource::Path(dir)) => out.push(path_source(ctx, &dir)),
        _ => {}
    }
    out
}

fn installer_note(ctx: &Ctx) -> Finding {
    let mut x = f(Level::Note, "heimr upgrade cannot update this heimr").why(format!(
        "it is in {} without a cargo install record, the way the installer script leaves it",
        crate::ui::tilde(&ctx.home, &ctx.sys.cargo_home().join("bin"))
    ));
    if let Some(command) = packages::installer_command() {
        x = x.run(command, "installs the newest release over it");
    }
    x
}

fn git_source(ctx: &Ctx, url: &str, reference: Option<(String, String)>) -> Vec<Finding> {
    let pinned = reference.as_ref().is_some_and(|(kind, _)| kind == "rev");
    let mut out = vec![match reference {
        Some((kind, _)) if kind == "rev" => f(
            Level::Note,
            format!(
                "heimr is pinned to one commit of {}, so heimr upgrade leaves it",
                crate::agent::without_credentials(url)
            ),
        ),
        Some((kind, branch)) if kind == "branch" => f(
            Level::Ok,
            format!(
                "heimr follows the branch {branch} of {}, commit by commit",
                crate::agent::without_credentials(url)
            ),
        ),
        Some((kind, tag)) if kind == "tag" => f(
            Level::Ok,
            format!(
                "heimr follows the releases of {}, now at the tag {tag}",
                crate::agent::without_credentials(url)
            ),
        ),
        _ => f(
            Level::Ok,
            format!(
                "heimr follows the releases of {}, or its default branch while it has none",
                crate::agent::without_credentials(url)
            ),
        ),
    }];
    if !pinned {
        out.push(signing_check(ctx));
    }
    out
}

fn signing_check(ctx: &Ctx) -> Finding {
    let keys = crate::release::signers(ctx);
    if keys.is_empty() {
        return f(
            Level::Problem,
            "heimr upgrade leaves heimr itself out: no key is trusted to sign its releases",
        )
        .why("heimr builds a new version only from a tag or commit signed by a key trusted on this Mac")
        .run(
            "heimr release trust <key.pub>",
            "names the key that signs heimr's releases",
        );
    }
    f(
        Level::Ok,
        "heimr builds a new version only when it is signed",
    )
    .items(keys.iter().map(crate::remote::describe).collect())
}

fn registry_source() -> Finding {
    f(
        Level::Ok,
        "heimr follows its releases on crates.io, which carry no signature",
    )
}

fn path_source(ctx: &Ctx, dir: &str) -> Finding {
    let remote = crate::commands::is_checkout(ctx, dir)
        .then(|| answer(ctx, "git", &["-C", dir, "remote", "get-url", "origin"]))
        .flatten()
        .map(|r| crate::agent::without_login(&ssh_url(r.trim())));
    let mut x = f(
        Level::Note,
        format!(
            "heimr is built from {}, so heimr upgrade cannot update it",
            crate::ui::tilde(&ctx.home, Path::new(dir))
        ),
    );
    if let Some(url) = remote {
        let url = crate::output::shell_quote(&url);
        x = x.run(
            format!("CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git {url} --locked heimr"),
            "installs it from its repository, which heimr upgrade can follow",
        );
    }
    x
}

fn heimr_copies(ctx: &Ctx) -> Option<Finding> {
    let found = answer(ctx, "which", &["-a", "heimr"])?;
    let mut seen: Vec<std::path::PathBuf> = Vec::new();
    let mut paths: Vec<&str> = Vec::new();
    for p in found.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let real = ctx.sys.resolve(Path::new(p));
        if !seen.contains(&real) {
            seen.push(real);
            paths.push(p);
        }
    }
    (paths.len() > 1).then(|| {
        f(
            Level::Note,
            format!(
                "heimr is installed {} times; the first on the PATH runs",
                paths.len()
            ),
        )
        .items(paths.iter().map(|p| p.to_string()).collect())
    })
}

fn too_old_check(ctx: &Ctx) -> Option<Finding> {
    let text = crate::commands::too_old(ctx)?;
    let mut x = f(Level::Problem, text).why(format!(
        "an older heimr could misread settings it does not support yet, so {} write nothing",
        crate::commands::STOPPED_WHEN_TOO_OLD
    ));
    for c in crate::commands::self_update_commands(ctx) {
        x = x.run(c, "updates heimr");
    }
    if let Some(way) = crate::commands::unpacked_archive(ctx) {
        x = x.why(way);
    }
    Some(x)
}
