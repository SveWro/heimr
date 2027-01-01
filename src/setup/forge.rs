use super::forge_keys::Place;
use super::{skips, yes};
use crate::agent;
use crate::ctx::Ctx;
use crate::fleet;
use crate::output::{named_command, shell_quote};
use crate::remote;
use crate::ui::{self, Mark};
use anyhow::{bail, Result};
use std::net::{IpAddr, Ipv6Addr};

const SSH_SECS: u64 = 10;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Access {
    pub reaches: bool,
    pub pushes: bool,
    pub why: String,
}

impl Access {
    pub fn without_push(&self) -> String {
        let why = match self.why.as_str() {
            "" => "no reason given",
            why => why,
        };
        let then = match self.reaches {
            true => "it sees requests, but none of its answers arrive",
            false => "it neither sees requests nor answers them",
        };
        format!("cannot push to the repository yet ({why}), so {then}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgeKind {
    GitHub,
    GitLab,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Forge {
    pub user: Option<String>,
    pub host: String,
    pub path: String,
    pub ssh: bool,
    pub port: Option<u16>,
    pub pushes: Vec<String>,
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

    fn server(&self) -> String {
        match self.port.filter(|port| !self.ssh || *port != 22) {
            Some(port) if self.host.contains(':') => format!("[{}]:{port}", self.host),
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    pub(super) fn servers(&self) -> String {
        let mut servers = vec![self.server()];
        for other in &self.pushes {
            if !servers
                .iter()
                .any(|known| known.eq_ignore_ascii_case(other))
            {
                servers.push(other.clone());
            }
        }
        servers.join(" and ")
    }

    pub(super) fn guessed_web(&self) -> Option<String> {
        let named = self.host.contains('.') && self.host.parse::<IpAddr>().is_err();
        named.then(|| format!("https://{}", self.host))
    }

    fn certain_web(&self) -> Option<String> {
        matches!(self.host.as_str(), "github.com" | "gitlab.com")
            .then(|| format!("https://{}", self.host))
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
        let mut forge = forge_at(authority, path, ssh)?;
        if !ssh {
            let usual = if scheme == "http" { 80 } else { 443 };
            forge.port = forge.port.or(Some(usual));
        }
        return Some(forge);
    }
    if url.starts_with(['/', '.', '~']) {
        return None;
    }
    let (authority, path) = short_form(url)?;
    forge_at(authority, path, true)
}

pub(super) fn web_in(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let server = rest.split('/').next()?.rsplit('@').next()?;
    let fine = matches!(scheme, "https" | "http") && plain_server(server);
    fine.then(|| format!("{scheme}://{server}"))
}

fn plain_server(server: &str) -> bool {
    let (host, port) = match server.rsplit_once(':') {
        Some((host, port)) if !port.ends_with(']') => (host, Some(port)),
        _ => (server, None),
    };
    let bracketed = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let named = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
    let fine = match bracketed {
        Some(address) => address.parse::<Ipv6Addr>().is_ok(),
        None => !host.is_empty() && host.chars().all(named),
    };
    let digits = |port: &str| port.chars().all(|c| c.is_ascii_digit());
    fine && port.is_none_or(|port| digits(port) && port.parse::<u16>().is_ok())
}

fn server_of(web: &str) -> Option<&str> {
    web.split_once("://")?.1.split('/').next()
}

fn short_form(url: &str) -> Option<(&str, &str)> {
    let bracketed = url.starts_with('[') || url.split(':').next()?.contains("@[");
    let at = if bracketed {
        url.find("]:")? + 1
    } else {
        url.find(':')?
    };
    Some((&url[..at], &url[at + 1..]))
}

fn host_in(authority: &str) -> Option<&str> {
    let server = authority.rsplit('@').next()?;
    let inner = server.trim_start_matches('[').split(']').next()?;
    if inner.matches(':').count() > 1 {
        return Some(inner);
    }
    inner.split(':').next()
}

fn user_in(authority: &str) -> Option<String> {
    let (user, _) = authority.rsplit_once('@')?;
    Some(user.trim_start_matches('[').to_string())
}

fn port_in(authority: &str) -> Option<u16> {
    let server = authority.rsplit('@').next()?;
    let (inner, after) = server.split_once(']').unwrap_or((server, ""));
    if let Some(port) = after.strip_prefix(':') {
        return port.parse().ok();
    }
    let (_, port) = inner.split_once(':')?;
    port.parse().ok()
}

fn forge_at(authority: &str, path: &str, ssh: bool) -> Option<Forge> {
    let host = host_in(authority)?;
    let path = path.trim_matches('/');
    let path = path.strip_prefix("~/").unwrap_or(path);
    let path = path.trim_end_matches(".git");
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(Forge {
        user: user_in(authority),
        host: web_host(host),
        path: path.to_string(),
        ssh,
        port: port_in(authority),
        pushes: Vec::new(),
    })
}

fn web_host(host: &str) -> String {
    match host.to_ascii_lowercase().as_str() {
        "ssh.github.com" => "github.com".to_string(),
        "altssh.gitlab.com" => "gitlab.com".to_string(),
        "altssh.bitbucket.org" => "bitbucket.org".to_string(),
        _ => host.to_string(),
    }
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
    pub(super) reached: &'a dyn Fn(Step) -> Result<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Offered,
    Added,
}

pub(super) fn remote_url(ctx: &Ctx) -> Option<String> {
    let name = remote::remote_name(ctx);
    remote::git_text(ctx, &["config", "--get", &format!("remote.{name}.url")])
        .filter(|u| !u.is_empty())
}

pub(super) fn resolved_url(ctx: &Ctx) -> Option<String> {
    let name = remote::remote_name(ctx);
    remote::git_text(ctx, &["remote", "get-url", &name]).filter(|u| !u.is_empty())
}

fn over_ssh(url: Option<String>) -> bool {
    url.and_then(|url| parse_remote(&url))
        .is_some_and(|forge| forge.ssh)
}

fn ssh_setting(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(super) fn portable_url(ctx: &Ctx, url: &str) -> String {
    let url = url.trim();
    portable(ctx, url).unwrap_or_else(|| url.to_string())
}

fn portable(ctx: &Ctx, url: &str) -> Option<String> {
    if let Some(rest) = url.strip_prefix("ssh://") {
        let (authority, path) = rest.split_once('/')?;
        let (server, port) = match authority.rsplit_once(':') {
            Some((server, port)) if !port.ends_with(']') => (server, Some(port)),
            _ => (authority, None),
        };
        let (server, port) = server_behind(ctx, server, port)?;
        let port = port.map(|p| format!(":{p}")).unwrap_or_default();
        return Some(format!("ssh://{server}{port}/{path}"));
    }
    if url.contains("://") || url.starts_with(['/', '.', '~']) {
        return None;
    }
    let (authority, path) = short_form(url)?;
    let (server, port) = server_behind(ctx, authority, None)?;
    Some(match port {
        Some(port) => format!("ssh://{server}:{port}{}", url_path(ctx, authority, path)),
        None => format!("{server}:{path}"),
    })
}

fn server_behind(ctx: &Ctx, server: &str, port: Option<&str>) -> Option<(String, Option<String>)> {
    let (named, host) = match server.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_string()), host),
        None => (None, server),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    fleet::check_target(host).ok()?;
    let shown = ctx.sys.run("ssh", &["-G", host]).ok().filter(|o| o.ok())?;
    let shown = shown.stdout_str();
    let real = ssh_setting(&shown, "hostname ")?;
    let account = ssh_setting(&shown, "user ");
    let own = ctx.sys.env_var("USER");
    let other_account = named.is_none() && own.is_some() && account.is_some() && account != own;
    let set_port = port
        .map(String::from)
        .or_else(|| ssh_setting(&shown, "port ").filter(|p| p != "22"));
    if real.eq_ignore_ascii_case(host) && set_port.as_deref() == port && !other_account {
        return None;
    }
    let at = named
        .or(account)
        .map(|u| format!("{u}@"))
        .unwrap_or_default();
    let real = if real.contains(':') {
        format!("[{real}]")
    } else {
        real
    };
    Some((format!("{at}{real}"), set_port))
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

pub(super) fn this_forge(ctx: &Ctx) -> Option<Forge> {
    let mut forge = forge_behind(ctx, &resolved_url(ctx)?)?;
    let name = remote::remote_name(ctx);
    let asked = ["remote", "get-url", "--push", "--all", &name];
    let pushes = remote::git_text(ctx, &asked).unwrap_or_default();
    forge.pushes = pushes
        .lines()
        .filter_map(|url| Some(forge_behind(ctx, url)?.server()))
        .collect();
    Some(forge)
}

fn own_ssh(ctx: &Ctx) -> Option<String> {
    let set = |command: &String| !command.trim().is_empty();
    let named = |name: &str| ctx.sys.env_var(name).filter(set);
    named(agent::GIT_SSH)
        .or_else(|| remote::git_text(ctx, &["config", "--get", "core.sshCommand"]).filter(set))
        .or_else(|| named("GIT_SSH").map(|program| shell_quote(&program)))
}

fn said_by_ssh(ctx: &Ctx, target: &str) -> Option<String> {
    let Some(command) = own_ssh(ctx) else {
        let shown = ctx.sys.run("ssh", &["-G", target]).ok()?;
        return Some(shown.stdout_str());
    };
    let as_git_runs_it = format!("{command} \"$@\"");
    let args = ["-c", &as_git_runs_it, &command, "-G", target];
    let shown = ctx.sys.run_timeout("/bin/sh", &args, SSH_SECS).ok();
    Some(shown.map(|o| o.stdout_str()).unwrap_or_default())
}

pub(super) fn ssh_target(forge: &Forge) -> Option<String> {
    if !forge.ssh || fleet::check_target(&forge.host).is_err() {
        return None;
    }
    let user = forge.user.as_ref();
    let named = user.map(|user| format!("{user}@{}", forge.host));
    named
        .filter(|target| fleet::check_target(target).is_ok())
        .or_else(|| Some(forge.host.clone()))
}

pub(super) fn settled(mut forge: Forge, said: &str) -> Forge {
    if let Some(real) = ssh_setting(said, "hostname ") {
        forge.host = web_host(&real);
    }
    let set = ssh_setting(said, "port ").and_then(|port| port.parse().ok());
    forge.port = forge.port.or(set);
    forge.host.make_ascii_lowercase();
    forge
}

pub(super) fn forge_behind(ctx: &Ctx, url: &str) -> Option<Forge> {
    let forge = parse_remote(url)?;
    let said = match ssh_target(&forge) {
        Some(target) => said_by_ssh(ctx, &target)?,
        None => String::new(),
    };
    Some(settled(forge, &said))
}

pub(crate) fn clean_web(text: &str) -> Result<String> {
    let text = text.trim().trim_end_matches('/');
    let fine = (text.starts_with("https://") || text.starts_with("http://"))
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
        && server_of(text).is_some_and(plain_server);
    if !fine {
        bail!("{text:?} is not a web address such as https://git.example.com");
    }
    Ok(text.to_string())
}

struct Note {
    web: String,
    bound: bool,
    confirmed: bool,
}

fn note_for(ctx: &Ctx, forge: &Forge) -> Option<Note> {
    let fleet = remote::load_fleet(ctx);
    let bound = match &fleet.web_host {
        Some(host) if host.eq_ignore_ascii_case(&forge.servers()) => true,
        Some(_) => return None,
        None => false,
    };
    Some(Note {
        web: fleet.web.filter(|web| clean_web(web).is_ok())?,
        bound,
        confirmed: bound && fleet.web_confirmed,
    })
}

pub(super) fn confirmed_web(ctx: &Ctx, forge: &Forge) -> Option<String> {
    let note = note_for(ctx, forge).filter(|note| note.confirmed)?;
    Some(note.web)
}

pub(super) fn likely_web(ctx: &Ctx, forge: &Forge, offered: Option<String>) -> Option<String> {
    let note = note_for(ctx, forge);
    if let Some(note) = note.as_ref().filter(|note| note.confirmed) {
        return Some(note.web.clone());
    }
    if let Some(web) = forge.certain_web() {
        return Some(web);
    }
    let doubted = note.as_ref().is_some_and(|note| !note.bound);
    let fits = |web: &&String| doubted && names_the_host(forge, web);
    if let Some(web) = offered.as_ref().filter(fits) {
        return Some(web.clone());
    }
    let guess = match forge.ssh {
        true => forge.guessed_web(),
        false => resolved_url(ctx).and_then(|url| web_in(&url)),
    };
    [offered, note.map(|note| note.web)]
        .into_iter()
        .flatten()
        .find(|web| Some(web) != guess.as_ref())
        .or(guess)
}

pub(super) fn only_guessed(ctx: &Ctx, forge: &Forge) -> bool {
    forge.ssh && forge.certain_web().is_none() && note_for(ctx, forge).is_none()
}

fn names_the_host(forge: &Forge, web: &str) -> bool {
    let named = server_of(web).and_then(host_in);
    named.is_some_and(|name| name.eq_ignore_ascii_case(&forge.host))
}

pub(super) fn maybe_of_another_host(ctx: &Ctx, forge: &Forge, web: &str) -> bool {
    note_for(ctx, forge).is_some_and(|note| !note.bound && note.web == web)
        && !names_the_host(forge, web)
}

fn note_offered(ctx: &Ctx, forge: &Forge, web: &str) -> Result<()> {
    if note_for(ctx, forge).is_some_and(|note| note.bound && note.web == web) {
        return Ok(());
    }
    let servers = names_the_host(forge, web).then(|| forge.servers());
    remote::remember_web(ctx, web, servers.as_deref(), false)
}

pub fn confirm_web(ctx: &Ctx, given: &str) -> Result<()> {
    let web = clean_web(given)?;
    let servers = this_forge(ctx).map(|forge| forge.servers());
    remote::remember_web(ctx, &web, servers.as_deref(), true)
}

fn say_left_out(forge: &Forge, web: &str, machine: &str) {
    ui::note(&format!(
        "the offer leaves out {}, because heimr noted it without the Git host it belongs to; if it is the web address of {}, `{}` confirms it",
        ui::sanitize(web),
        ui::sanitize(&forge.servers()),
        named_command(
            "heimr fleet add",
            &[machine],
            &format!(" --web {}", ui::sanitize(&shell_quote(web)))
        )
    ));
}

pub(super) fn web_for_offer(
    ctx: &Ctx,
    given: Option<&str>,
    machine: &str,
) -> Result<Option<String>> {
    let forge = this_forge(ctx);
    let there = over_ssh(remote_url(ctx));
    if let Some(forge) = forge.as_ref().filter(|_| there) {
        let web = web_of(ctx, forge, given)?;
        let doubted = |web: &&String| maybe_of_another_host(ctx, forge, web);
        if let Some(web) = web.as_ref().filter(doubted) {
            say_left_out(forge, web, machine);
            return Ok(None);
        }
        return Ok(web);
    }
    let given = given.map(clean_web).transpose()?;
    Ok(given.or_else(|| confirmed_web(ctx, &forge?)))
}

pub(super) fn web_for_command(ctx: &Ctx, web: Option<String>) -> Option<String> {
    match this_forge(ctx) {
        Some(forge) => confirmed_web(ctx, &forge),
        None => web,
    }
}

fn web_of(ctx: &Ctx, forge: &Forge, given: Option<&str>) -> Result<Option<String>> {
    let given = given.map(clean_web).transpose()?;
    if let Some(web) = likely_web(ctx, forge, given.clone()) {
        if given.as_ref() == Some(&web) {
            note_offered(ctx, forge, &web)?;
        }
        return Ok(Some(web));
    }
    let question =
        "Web address of the Git host, such as https://git.example.com; Return if it has none";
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
                "{e:#}, so heimr continues without it; --web names it on the next run"
            ));
            return Ok(None);
        }
    };
    remote::remember_web(ctx, &web, Some(&forge.servers()), false)?;
    Ok(Some(web))
}

pub(super) fn why_no_key(ctx: &Ctx, machine: &str) -> Option<&'static str> {
    let written = over_ssh(remote_url(ctx));
    let used = match machine == ctx.machine {
        true => over_ssh(resolved_url(ctx)),
        false => written,
    };
    if used {
        return None;
    }
    Some(if written {
        "url.<base>.insteadOf in the Git configuration of this Mac turns the address of the repository into HTTPS, and a deploy key needs SSH; without that rule the agent can use one"
    } else {
        "the repository is reached over HTTPS here, and a deploy key needs an SSH remote; git remote set-url with an SSH address changes that"
    })
}

pub(super) fn get_access(
    ctx: &Ctx,
    need: &Need,
    check: &dyn Fn() -> Result<Access>,
) -> Result<Access> {
    let forge = this_forge(ctx);
    if let Some(why) = forge.as_ref().and_then(|_| why_no_key(ctx, need.machine)) {
        ui::warn(why);
        return check();
    }
    let web = match &forge {
        Some(f) => web_of(ctx, f, need.web)?,
        None => None,
    };
    (need.reached)(Step::Offered)?;
    if let Some(f) = &forge {
        if add_for_you(ctx, f, web.as_deref(), need)? {
            (need.reached)(Step::Added)?;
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
    show_deploy_key(ctx, need, forge.as_ref().zip(web.as_deref()));
    loop {
        let answer = ctx.sys.ask("Return when it is added; s skips this", "")?;
        let now = check()?;
        if skips(answer.as_deref()) {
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

fn page_to_open(ctx: &Ctx, need: &Need, forge: &Forge, web: &str) -> Option<String> {
    let just_offered = need.web == Some(web) && env_token(ctx).is_none();
    let fits = just_offered || !maybe_of_another_host(ctx, forge, web);
    fits.then(|| forge.keys_page(web))
}

fn show_deploy_key(ctx: &Ctx, need: &Need, at: Option<(&Forge, &str)>) {
    let page = at.and_then(|(forge, web)| page_to_open(ctx, need, forge, web));
    let unopened = match (at, &page) {
        (Some((forge, web)), None) => Place::at(ctx, forge, web),
        _ => Place::unknown(),
    };
    ui::mark(
        Mark::Step,
        &format!(
            "The agent on {} needs this deploy key with write access:",
            need.machine
        ),
    );
    ui::line(&format!("    {}", ui::sanitize(need.line)));
    let copied = copy(ctx, need.line);
    let opened = page.as_ref().is_some_and(|p| open_page(ctx, p));
    let clipboard = if copied {
        "The line is on the clipboard. "
    } else {
        ""
    };
    let place = match (&page, opened) {
        (Some(p), true) => format!("The page for it is open in the browser: {p}"),
        (Some(p), false) => format!("Add it at {p}"),
        (None, _) => format!("Add it {}", unopened.words),
    };
    ui::explain(Mark::Step, &format!("{clipboard}{place}"));
    if let Some(doubt) = unopened.doubt() {
        ui::note(&format!(
            "{doubt}; --web names the right one on the next run"
        ));
    }
    ui::explain(
        Mark::Step,
        "Write access lets the agent publish its report, and the branch protection of the Git host can keep deploy keys off the main branch.",
    );
}

pub(super) fn tool_ready(ctx: &Ctx, tool: &str) -> bool {
    ctx.sys
        .run(tool, &["auth", "status"])
        .map(|o| o.ok())
        .unwrap_or(false)
}

fn add_for_you(ctx: &Ctx, forge: &Forge, web: Option<&str>, need: &Need) -> Result<bool> {
    let title = super::title_for(need.machine);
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
                    "--can-push=true".to_string(),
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

fn env_token(ctx: &Ctx) -> Option<String> {
    let named = |name: &str| ctx.sys.env_var(name);
    named("FORGEJO_TOKEN").or_else(|| named("GITEA_TOKEN"))
}

pub(super) fn token_header(ctx: &Ctx) -> Option<String> {
    let token = env_token(ctx)?;
    if token
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_control())
    {
        ui::warn("the token in the environment holds characters a token cannot have, so heimr does not use it");
        return None;
    }
    Some(format!("header = \"Authorization: token {token}\"\n"))
}

fn add_with_token(
    ctx: &Ctx,
    forge: &Forge,
    web: Option<&str>,
    need: &Need,
    title: &str,
) -> Result<bool> {
    let Some(web) = web.filter(|w| w.starts_with("https://")) else {
        return Ok(false);
    };
    let Some(config) = token_header(ctx) else {
        return Ok(false);
    };
    let question = format!(
        "Add the deploy key for {} to {} at {web} with the token from the environment, with write access for its reports?",
        need.machine, forge.path
    );
    let doubt = maybe_of_another_host(ctx, forge, web);
    if doubt {
        ui::note(&format!(
            "heimr cannot determine whether {web} is the web address of {}; if it is not, answer no and name the right one with --web",
            ui::sanitize(&forge.servers())
        ));
    }
    if !yes(ctx, &question, !doubt)? {
        return Ok(false);
    }
    let url = format!(
        "{}/api/v1/repos/{}/keys",
        web.trim_end_matches('/'),
        forge.path
    );
    let body = serde_json::json!({ "title": title, "key": need.line, "read_only": false });
    let added = ctx.sys.run_input(
        "curl",
        &[
            "-gfsS",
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
        return Ok(false);
    }
    remote::remember_web(ctx, web, Some(&forge.servers()), true)?;
    Ok(true)
}
