use super::drive::in_a_shell_there;
use super::forge::{
    forge_behind, parse_remote, portable_url, remote_url, settled, ssh_target, Forge,
};
use crate::agent;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::fleet;
use crate::output::shell_quote;
use crate::remote;
use crate::system::Output;

pub fn origin_probe(ctx: &Ctx) -> String {
    repository_probe(ctx, None)
}

pub fn repository_probe(ctx: &Ctx, commit: Option<&str>) -> String {
    let place = commit.map_or_else(String::new, |commit| {
        format!(
            "; g() {{ git -C \"$repo\" \"$@\" 2>/dev/null; }}; if g rev-parse --git-dir >/dev/null; then if b=$(g symbolic-ref -q HEAD); then echo \"follows $(g for-each-ref --format=\"%(upstream:remotename) %(upstream:remoteref)\" \"$b\")\"; else echo \"place detached\"; fi; else echo \"place plain\"; fi; if g merge-base --is-ancestor {commit} HEAD; then echo \"has {commit}\"; elif [ \"$(g rev-parse --is-shallow-repository)\" = true ]; then echo \"place shallow\"; fi"
        )
    });
    in_a_shell_there(&format!(
        "{}; [ -e \"$repo/{CONFIG_FILE}\" ] || exit 0; echo \"url $(git -C \"$repo\" ls-remote --get-url 2>/dev/null)\"; [ \"$(git -C \"$repo\" rev-parse --is-shallow-repository)\" = true ] || git -C \"$repo\" rev-list --max-parents=0 HEAD 2>/dev/null | sed \"s/^/root /\"{place}",
        fleet::repo_there(ctx)
    ))
}

fn roots_here(ctx: &Ctx) -> Vec<String> {
    let shallow = remote::git_text(ctx, &["rev-parse", "--is-shallow-repository"]);
    if shallow.as_deref() == Some("true") {
        return Vec::new();
    }
    remote::git_text(ctx, &["rev-list", "--max-parents=0", "HEAD"])
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

fn bare(address: &str) -> &str {
    address.trim_end_matches('/').trim_end_matches(".git")
}

fn same_address(own: &str, there: &str) -> bool {
    match (parse_remote(own), parse_remote(there)) {
        (Some(a), Some(b)) => {
            let path = |p: &str| p.trim_start_matches("~/").to_lowercase();
            path(&a.path) == path(&b.path)
                && (a.host.eq_ignore_ascii_case(&b.host) || !b.host.contains('.'))
        }
        _ => bare(own) == bare(there),
    }
}

fn named(answer: &Output, label: &str) -> Vec<String> {
    answer
        .stdout_str()
        .lines()
        .filter_map(|l| l.strip_prefix(label))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

pub(super) fn address_there(answer: &Output) -> Option<String> {
    named(answer, "url ").into_iter().next()
}

pub fn server_probe(ctx: &Ctx, url: &str) -> String {
    let target = parse_remote(url).and_then(|forge| ssh_target(&forge));
    let asked = target.map_or_else(String::new, |t| format!("; ssh -G {}", shell_quote(&t)));
    in_a_shell_there(&format!(
        "{}; echo \"folder $repo\"; g() {{ git -C \"$repo\" \"$@\" 2>/dev/null; }}; b=$(g symbolic-ref -q HEAD); r=$(g config --get \"branch.${{b#refs/heads/}}.remote\"); [ -n \"${{r#.}}\" ] || {{ r=origin; [ $(g remote | wc -l) -ne 1 ] || r=$(g remote); }}; echo \"remote $r\"; g remote get-url --push --all \"$r\" | sed \"s/^/pushes /\"; g config --get-all \"remote.$r.pushurl\" | sed \"s/^/pushurl /\"; g config --get-regexp \"^url[.].*[.]pushinsteadof\" | sed \"s/^[^ ]* /instead /\"{asked}",
        fleet::repo_there(ctx)
    ))
}

fn same_port(a: &Forge, b: &Forge) -> bool {
    let hosted = ["github.com", "gitlab.com", "bitbucket.org"].contains(&a.host.as_str());
    let port = |forge: &Forge| forge.port.unwrap_or(22);
    hosted || a.ssh != b.ssh || port(a) == port(b)
}

fn shown_with_server(url: &str, behind: Option<&Forge>) -> String {
    let shown = agent::without_login(url);
    let written = parse_remote(url).map(|forge| settled(forge, ""));
    match written.zip(behind) {
        Some((written, behind)) if written.servers() != behind.servers() => {
            format!("{shown} on {}", behind.servers())
        }
        _ => shown,
    }
}

pub(super) struct Address {
    pub(super) url: String,
    behind: Option<Forge>,
}

impl Address {
    pub(super) fn here(ctx: &Ctx, url: &str) -> Address {
        Address {
            url: url.to_string(),
            behind: forge_behind(ctx, url),
        }
    }

    pub(super) fn there(url: &str, said: &Output) -> Address {
        Address {
            url: url.to_string(),
            behind: parse_remote(url).map(|forge| settled(forge, &said.stdout_str())),
        }
    }

    pub(super) fn same(&self, other: &Address) -> bool {
        match (&self.behind, &other.behind) {
            (Some(a), Some(b)) => {
                a.host == b.host && a.path.eq_ignore_ascii_case(&b.path) && same_port(a, b)
            }
            _ => bare(&self.url) == bare(&other.url),
        }
    }

    pub(super) fn shown(&self) -> String {
        shown_with_server(&self.url, self.behind.as_ref())
    }
}

pub(super) fn pushes_there(said: &Output) -> Vec<String> {
    named(said, "pushes ")
}

pub(super) fn pushes_here(ctx: &Ctx) -> Vec<Address> {
    let asked = ["remote", "get-url", "--push", "--all"];
    let name = remote::remote_name(ctx);
    let urls = remote::git_text(ctx, &[&asked[..], &[&name]].concat()).unwrap_or_default();
    urls.lines().map(|url| Address::here(ctx, url)).collect()
}

pub(super) fn push_command_here(ctx: &Ctx) -> String {
    let rules = remote::git_text(
        ctx,
        &["config", "--get-regexp", "^url[.].*[.]pushinsteadof"],
    );
    let rules = rules.unwrap_or_default();
    let url = remote_url(ctx).unwrap_or_default();
    let mut starts = rules.lines().filter_map(|rule| rule.split_once(' '));
    let name = remote::remote_name(ctx);
    let git = format!("git -C {}", shell_quote(&ctx.repo.to_string_lossy()));
    let key = shell_quote(&format!("remote.{name}.pushurl"));
    if starts.any(|(_, start)| url.starts_with(start)) {
        let from = shell_quote(&format!("remote.{name}.url"));
        return format!("{git} config --replace-all {key} \"$({git} config --get {from})\"");
    }
    format!("{git} config --unset-all {key}")
}

pub(super) fn elsewhere<'a>(pushes: &'a [Address], known: &[&Address]) -> Option<&'a Address> {
    let meets = |push: &Address| known.iter().any(|address| address.same(push));
    pushes.first().filter(|_| !pushes.iter().any(meets))
}

pub(super) fn move_command(said: &Output, address: &str) -> String {
    let first = |label: &str| named(said, label).into_iter().next();
    let folder = first("folder ").map_or_else(
        || "~/.config/heimr/repo".to_string(),
        |folder| shell_quote(&folder),
    );
    let remote = first("remote ").unwrap_or_else(|| "origin".to_string());
    let key = shell_quote(&format!("remote.{remote}.pushurl"));
    let rules = named(said, "instead ");
    let pushes = if rules.iter().any(|start| address.starts_with(start)) {
        let address = shell_quote(address);
        format!(" && git config --replace-all {key} {address}")
    } else if first("pushurl ").is_some() {
        format!(" && git config --unset-all {key}")
    } else {
        String::new()
    };
    format!(
        "cd {folder} && git remote set-url {} {}{pushes} && git fetch",
        shell_quote(&remote),
        shell_quote(address)
    )
}

#[derive(Debug, PartialEq)]
pub enum Place {
    Plain,
    Detached,
    Unfollowed,
    Follows(String),
}

#[derive(Debug, PartialEq)]
pub struct Stand {
    pub place: Place,
    pub has: bool,
    pub shallow: bool,
}

pub fn stand_there(answer: &Output) -> Option<Stand> {
    let text = answer.stdout_str();
    let place = text.lines().find_map(|line| match line {
        "place plain" => Some(Place::Plain),
        "place detached" => Some(Place::Detached),
        _ => line.strip_prefix("follows ").map(followed_branch),
    })?;
    let has = !named(answer, "has ").is_empty();
    let shallow = text.lines().any(|line| line == "place shallow");
    Some(Stand {
        place,
        has,
        shallow,
    })
}

fn followed_branch(said: &str) -> Place {
    match said.trim().split_once(' ') {
        Some((remote, branch)) if remote != "." => branch
            .strip_prefix("refs/heads/")
            .map_or(Place::Unfollowed, |b| Place::Follows(b.to_string())),
        _ => Place::Unfollowed,
    }
}

pub fn other_repository(ctx: &Ctx, answer: &Output) -> Option<String> {
    let there = named(answer, "root ");
    let here = roots_here(ctx);
    if here.iter().any(|root| there.contains(root)) {
        return None;
    }
    let url = address_there(answer).filter(|u| u.contains(['/', ':']));
    let Some(url) = url else {
        let known = !here.is_empty() && !there.is_empty();
        return known.then(|| "one without a remote".to_string());
    };
    let same = match remote_url(ctx) {
        Some(own) => same_address(&own, &url) || same_address(&portable_url(ctx, &own), &url),
        None => here.is_empty() || there.is_empty(),
    };
    (!same).then(|| agent::without_credentials(&url))
}
