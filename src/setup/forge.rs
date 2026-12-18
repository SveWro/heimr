use super::yes;
use crate::ctx::Ctx;
use crate::fleet;
use crate::remote;
use crate::ui::{self, Mark};
use anyhow::{bail, Result};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Access {
    pub reaches: bool,
    pub pushes: bool,
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgeKind {
    GitHub,
    GitLab,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Forge {
    pub host: String,
    pub path: String,
    pub ssh: bool,
}

impl Forge {
    pub fn kind(&self) -> ForgeKind {
        if self.host == "github.com" {
            ForgeKind::GitHub
        } else if self.host == "gitlab.com" || self.host.starts_with("gitlab.") {
            ForgeKind::GitLab
        } else {
            ForgeKind::Other
        }
    }

    fn guessed_web(&self) -> Option<String> {
        let named = self.host.contains('.') && self.host.parse::<std::net::IpAddr>().is_err();
        named.then(|| format!("https://{}", self.host))
    }

    pub fn keys_page(&self, web: &str) -> String {
        let base = web
            .trim_end_matches('/')
            .trim_end_matches(&format!("/{}", self.path));
        match self.kind() {
            ForgeKind::GitHub => format!("{base}/{}/settings/keys/new", self.path),
            ForgeKind::GitLab => format!(
                "{base}/{}/-/settings/repository#js-deploy-keys-settings",
                self.path
            ),
            ForgeKind::Other => format!("{base}/{}/settings/keys", self.path),
        }
    }
}

pub fn parse_remote(url: &str) -> Option<Forge> {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let ssh = matches!(scheme, "ssh" | "git+ssh");
        if !ssh && !matches!(scheme, "https" | "http") {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?.split(':').next()?;
        return forge_at(host, path, ssh);
    }
    if url.starts_with(['/', '.', '~']) {
        return None;
    }
    let (authority, path) = url.split_once(':')?;
    forge_at(authority.rsplit('@').next()?, path, true)
}

fn forge_at(host: &str, path: &str, ssh: bool) -> Option<Forge> {
    let path = path.trim_matches('/').trim_end_matches(".git");
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(Forge {
        host: host.to_string(),
        path: path.to_string(),
        ssh,
    })
}

fn at_the_screen(ctx: &Ctx) -> bool {
    ctx.sys.env_var("SSH_CONNECTION").is_none() && ctx.sys.env_var("SSH_TTY").is_none()
}

pub(super) fn copy(ctx: &Ctx, text: &str) -> bool {
    at_the_screen(ctx)
        && ctx
            .sys
            .run_input("pbcopy", &[], text.as_bytes())
            .map(|o| o.ok())
            .unwrap_or(false)
}

fn open_page(ctx: &Ctx, url: &str) -> bool {
    at_the_screen(ctx)
        && (url.starts_with("https://") || url.starts_with("http://"))
        && ctx.sys.run("open", &[url]).map(|o| o.ok()).unwrap_or(false)
}

pub(super) struct Need<'a> {
    pub(super) machine: &'a str,
    pub(super) line: &'a str,
    pub(super) web: Option<&'a str>,
}

pub(super) fn remote_url(ctx: &Ctx) -> Option<String> {
    let name = remote::remote_name(ctx);
    remote::git_text(ctx, &["config", "--get", &format!("remote.{name}.url")])
        .filter(|u| !u.is_empty())
}

fn ssh_setting(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(super) fn portable_url(ctx: &Ctx, url: &str) -> String {
    let url = url.trim();
    let plain = url.to_string();
    if url.contains("://") || url.starts_with(['/', '.', '~']) {
        return plain;
    }
    let Some((authority, path)) = url.split_once(':') else {
        return plain;
    };
    let (named, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_string()), host),
        None => (None, authority),
    };
    if fleet::check_target(host).is_err() {
        return plain;
    }
    let shown = match ctx.sys.run("ssh", &["-G", host]) {
        Ok(o) if o.ok() => o.stdout_str(),
        _ => return plain,
    };
    let Some(real) = ssh_setting(&shown, "hostname ").filter(|r| !r.eq_ignore_ascii_case(host))
    else {
        return plain;
    };
    let at = named
        .or_else(|| ssh_setting(&shown, "user "))
        .map(|u| format!("{u}@"))
        .unwrap_or_default();
    let real = if real.contains(':') {
        format!("[{real}]")
    } else {
        real
    };
    match ssh_setting(&shown, "port ").filter(|p| p != "22") {
        Some(port) => format!("ssh://{at}{real}:{port}{}", url_path(ctx, authority, path)),
        None => format!("{at}{real}:{path}"),
    }
}

fn url_path(ctx: &Ctx, authority: &str, path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    let in_home = format!("/~/{path}");
    let probe = format!("ssh://{authority}{in_home}");
    let answers = remote::git_net(ctx, &["ls-remote", "--heads", &probe]).is_ok_and(|o| o.ok());
    if answers {
        in_home
    } else {
        format!("/{path}")
    }
}

fn this_forge(ctx: &Ctx) -> Option<Forge> {
    let mut forge = parse_remote(&remote_url(ctx)?)?;
    if forge.ssh && fleet::check_target(&forge.host).is_ok() {
        let shown = ctx.sys.run("ssh", &["-G", &forge.host]).ok()?;
        if let Some(real) = ssh_setting(&shown.stdout_str(), "hostname ") {
            forge.host = real;
        }
    }
    Some(forge)
}

pub(super) fn clean_web(text: &str) -> Result<String> {
    let text = text.trim().trim_end_matches('/');
    let fine = (text.starts_with("https://") || text.starts_with("http://"))
        && !text.chars().any(|c| c.is_whitespace() || c.is_control());
    if !fine {
        bail!("{text:?} is not a web address such as https://git.example.com");
    }
    Ok(text.to_string())
}

pub(super) fn web_for_offer(ctx: &Ctx, given: Option<&str>) -> Result<Option<String>> {
    match this_forge(ctx).filter(|forge| forge.ssh) {
        Some(forge) => web_of(ctx, &forge, given),
        None => given.map(clean_web).transpose(),
    }
}

fn web_of(ctx: &Ctx, forge: &Forge, given: Option<&str>) -> Result<Option<String>> {
    if let Some(text) = given {
        let web = clean_web(text)?;
        remote::remember_web(ctx, &web)?;
        return Ok(Some(web));
    }
    if let Some(web) = remote::load_fleet(ctx).web {
        return Ok(Some(web));
    }
    if let Some(web) = forge.guessed_web() {
        return Ok(Some(web));
    }
    let question =
        "Web address of your Git host, such as https://git.example.com; Return if it has none";
    let typed = ctx.sys.ask(question, "")?.unwrap_or_default();
    if typed.is_empty() {
        return Ok(None);
    }
    let with_scheme = if typed.contains("://") {
        typed.clone()
    } else {
        format!("https://{typed}")
    };
    let web = match clean_web(&with_scheme) {
        Ok(web) => web,
        Err(e) => {
            ui::warn(&format!(
                "{e:#}, so heimr goes on without it; --web names it on the next run"
            ));
            return Ok(None);
        }
    };
    remote::remember_web(ctx, &web)?;
    Ok(Some(web))
}

pub(super) fn get_access(
    ctx: &Ctx,
    need: &Need,
    check: &dyn Fn() -> Result<Access>,
) -> Result<Access> {
    let forge = this_forge(ctx);
    if forge.as_ref().is_some_and(|f| !f.ssh) {
        ui::warn("the repository is reached over HTTPS here, and a deploy key needs an SSH remote; git remote set-url with an SSH address changes that");
        return check();
    }
    let web = match &forge {
        Some(f) => web_of(ctx, f, need.web)?,
        None => None,
    };
    if let Some(f) = &forge {
        if add_for_you(ctx, f, web.as_deref(), need)? {
            let now = check()?;
            if now.pushes {
                ui::mark(Mark::Ok, "The repository takes the key");
                return Ok(now);
            }
            ui::warn(&format!(
                "the key is added, and the repository still refuses it: {}",
                now.why
            ));
        }
    }
    let page = forge
        .as_ref()
        .zip(web.as_deref())
        .map(|(f, w)| f.keys_page(w));
    show_deploy_key(ctx, need, page.as_deref());
    loop {
        let answer = ctx.sys.ask("Return when it is added; s skips this", "")?;
        let now = check()?;
        if answer.is_none() || answer.as_deref() == Some("s") {
            return Ok(now);
        }
        if now.pushes {
            ui::mark(Mark::Ok, "The repository takes the key");
            return Ok(now);
        }
        ui::warn(&if now.reaches {
            format!(
                "the repository answers, but the key may not push; allow write access for it: {}",
                now.why
            )
        } else {
            format!("the repository does not take the key yet: {}", now.why)
        });
    }
}

fn show_deploy_key(ctx: &Ctx, need: &Need, page: Option<&str>) {
    ui::mark(
        Mark::Step,
        &format!(
            "The agent on {} needs this deploy key with write access:",
            need.machine
        ),
    );
    ui::line(&format!("    {}", ui::sanitize(need.line)));
    let copied = copy(ctx, need.line);
    let opened = page.is_some_and(|p| open_page(ctx, p));
    let clipboard = if copied {
        "The line is on the clipboard. "
    } else {
        ""
    };
    let place = match (page, opened) {
        (Some(p), true) => format!("The page for it is open in your browser: {p}"),
        (Some(p), false) => format!("Add it at {p}"),
        (None, _) => "Add it in the settings of the repository on your Git host".to_string(),
    };
    ui::explain(Mark::Step, &format!("{clipboard}{place}"));
    ui::explain(
        Mark::Step,
        "Write access lets the agent publish its report, and the branch protection of your Git host can keep deploy keys off the main branch.",
    );
}

fn tool_ready(ctx: &Ctx, tool: &str) -> bool {
    ctx.sys
        .run(tool, &["auth", "status"])
        .map(|o| o.ok())
        .unwrap_or(false)
}

fn add_for_you(ctx: &Ctx, forge: &Forge, web: Option<&str>, need: &Need) -> Result<bool> {
    let title = format!("heimr agent {}", need.machine);
    match forge.kind() {
        ForgeKind::GitHub if tool_ready(ctx, "gh") => {
            with_key_file(ctx, forge, need, "gh", &|file| {
                vec![
                    "repo".to_string(),
                    "deploy-key".to_string(),
                    "add".to_string(),
                    file.to_string(),
                    "--allow-write".to_string(),
                    "--title".to_string(),
                    title.clone(),
                    "--repo".to_string(),
                    forge.path.clone(),
                ]
            })
        }
        ForgeKind::GitLab if tool_ready(ctx, "glab") => {
            with_key_file(ctx, forge, need, "glab", &|file| {
                vec![
                    "deploy-key".to_string(),
                    "add".to_string(),
                    file.to_string(),
                    "--title".to_string(),
                    title.clone(),
                    "--can-push".to_string(),
                    "true".to_string(),
                    "--repo".to_string(),
                    format!("https://{}/{}", forge.host, forge.path),
                ]
            })
        }
        ForgeKind::Other => add_with_token(ctx, forge, web, need, &title),
        _ => Ok(false),
    }
}

fn with_key_file(
    ctx: &Ctx,
    forge: &Forge,
    need: &Need,
    tool: &str,
    args: &dyn Fn(&str) -> Vec<String>,
) -> Result<bool> {
    let question = format!(
        "Add the deploy key for {} to {} with {tool}, with write access for its reports?",
        need.machine, forge.path
    );
    if !yes(ctx, &question, true)? {
        return Ok(false);
    }
    let file = ctx.sys.temp_file(
        "deploy-key.pub",
        format!("{}\n", need.line).as_bytes(),
        0o600,
    )?;
    let words = args(&file.to_string_lossy());
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let added = ctx.sys.run(tool, &refs);
    let _ = ctx.sys.remove(&file);
    let added = added?;
    if !added.ok() {
        ui::warn(&format!(
            "{tool} could not add the key: {}",
            remote::first_line(&added.stderr)
        ));
    }
    Ok(added.ok())
}

fn add_with_token(
    ctx: &Ctx,
    forge: &Forge,
    web: Option<&str>,
    need: &Need,
    title: &str,
) -> Result<bool> {
    let token = ctx
        .sys
        .env_var("FORGEJO_TOKEN")
        .or_else(|| ctx.sys.env_var("GITEA_TOKEN"));
    let (Some(token), Some(web)) = (token, web.filter(|w| w.starts_with("https://"))) else {
        return Ok(false);
    };
    if token
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_control())
    {
        ui::warn("the token in the environment holds characters a token cannot have, so heimr leaves it alone");
        return Ok(false);
    }
    let question = format!(
        "Add the deploy key for {} to {} at {web} with the token from your environment, with write access for its reports?",
        need.machine, forge.path
    );
    if !yes(ctx, &question, true)? {
        return Ok(false);
    }
    let url = format!(
        "{}/api/v1/repos/{}/keys",
        web.trim_end_matches('/'),
        forge.path
    );
    let body = serde_json::json!({ "title": title, "key": need.line, "read_only": false });
    let config = format!("header = \"Authorization: token {token}\"\n");
    let added = ctx.sys.run_input(
        "curl",
        &[
            "-fsS",
            "--max-time",
            "20",
            "-K",
            "-",
            "-H",
            "Content-Type: application/json",
            "--data",
            &body.to_string(),
            &url,
        ],
        config.as_bytes(),
    )?;
    if !added.ok() {
        ui::warn(&format!(
            "{web} did not take the key: {}",
            remote::first_line(&added.stderr)
        ));
    }
    Ok(added.ok())
}
