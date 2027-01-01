use super::forge::{self, Forge, ForgeKind};
use crate::areas::packages::not_installed;
use crate::ctx::Ctx;
use crate::remote::{self, Key};
use crate::system::Output;
use anyhow::{anyhow, bail, Result};

const PAGES: usize = 40;
const PER_PAGE: usize = 50;
const TITLE: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployKey {
    id: u64,
    pub title: String,
}

#[derive(Debug)]
pub struct NoAnswer(String);

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoAnswer {}

const NO_ACCESS: &str = "heimr has no access to the deploy keys here";

fn reason(said: &str) -> String {
    let banner = |line: &&str| line.trim() != "ERROR";
    let lines: Vec<&str> = said.lines().filter(banner).collect();
    remote::first_line(&lines.join("\n"))
}

fn turned_down(said: &str) -> bool {
    let codes = ["HTTP ", "returned error: "]
        .iter()
        .flat_map(|mark| said.split(mark).skip(1))
        .filter_map(|rest| rest.get(..3)?.parse::<u16>().ok());
    said.contains("GraphQL: ")
        || codes
            .into_iter()
            .any(|code| (400..500).contains(&code) && ![408, 429].contains(&code))
}

enum Way {
    Gh,
    Glab,
    Token { web: String, config: String },
}

pub struct DeployKeys<'a> {
    ctx: &'a Ctx<'a>,
    forge: Forge,
    way: Option<Way>,
    confirmed: Option<String>,
    web: Option<String>,
}

pub struct Place {
    pub words: String,
    doubted: Option<String>,
}

impl Place {
    pub(super) fn unknown() -> Place {
        Place {
            words: "in the settings of the repository on the Git host".into(),
            doubted: None,
        }
    }

    pub(super) fn at(ctx: &Ctx, forge: &Forge, web: &str) -> Place {
        let page = forge.keys_page(web);
        let page = page.trim_end_matches("/new").to_string();
        if !forge::maybe_of_another_host(ctx, forge, web) {
            return Place {
                words: format!("at {page}"),
                doubted: None,
            };
        }
        Place {
            doubted: Some(page),
            ..Place::on(forge)
        }
    }

    fn on(forge: &Forge) -> Place {
        let servers = crate::ui::sanitize(&forge.servers());
        Place {
            words: format!("in the settings of the repository on {servers}"),
            doubted: None,
        }
    }

    pub(super) fn doubt(&self) -> Option<String> {
        let page = crate::ui::sanitize(self.doubted.as_ref()?);
        Some(format!("heimr noted {page} as the page for it, and cannot determine whether that is the right server"))
    }

    pub fn tell_doubt(&self) {
        if let Some(doubt) = self.doubt() {
            crate::ui::note(&doubt);
        }
    }
}

pub fn deploy_key_place(ctx: &Ctx) -> Place {
    deploy_key_place_at(ctx, None)
}

pub fn deploy_key_place_at(ctx: &Ctx, given: Option<&str>) -> Place {
    let known = deploy_keys_at(ctx, given).and_then(|keys| keys.place());
    known.unwrap_or_else(Place::unknown)
}

pub fn noted_key_place(ctx: &Ctx) -> Place {
    match forge::this_forge(ctx) {
        Some(forge) if forge::only_guessed(ctx, &forge) => Place::on(&forge),
        _ => deploy_key_place(ctx),
    }
}

pub struct Unconfirmed {
    pub servers: String,
    pub web: Option<String>,
}

pub fn title_for(machine: &str) -> String {
    format!("heimr agent {machine}")
}

fn plain(forge: &Forge) -> bool {
    let fine = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['-', '.'])
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    fine(&forge.host) && forge.path.split('/').all(fine)
}

pub fn deploy_keys<'a>(ctx: &'a Ctx<'a>) -> Option<DeployKeys<'a>> {
    deploy_keys_at(ctx, None)
}

pub fn deploy_keys_at<'a>(ctx: &'a Ctx<'a>, given: Option<&str>) -> Option<DeployKeys<'a>> {
    let forge = forge::this_forge(ctx)?;
    let given = given.map(String::from);
    let confirmed = given.or_else(|| forge::confirmed_web(ctx, &forge));
    let way = plain(&forge)
        .then(|| way(ctx, &forge, confirmed.as_deref()))
        .flatten();
    let web = confirmed.clone().or_else(|| match forge.ssh {
        true => forge::likely_web(ctx, &forge, None),
        false => forge::web_in(&forge::resolved_url(ctx)?),
    });
    Some(DeployKeys {
        ctx,
        forge,
        way,
        confirmed,
        web,
    })
}

fn way(ctx: &Ctx, forge: &Forge, web: Option<&str>) -> Option<Way> {
    match forge.kind() {
        ForgeKind::GitHub => Some(Way::Gh),
        ForgeKind::GitLab => Some(Way::Glab),
        ForgeKind::Other => {
            let web = web.filter(|w| w.starts_with("https://"))?;
            Some(Way::Token {
                web: web.trim_end_matches('/').to_string(),
                config: forge::token_header(ctx)?,
            })
        }
    }
}

impl DeployKeys<'_> {
    pub fn reads(&self) -> bool {
        self.way.is_some()
    }

    pub fn unconfirmed(&self) -> Option<Unconfirmed> {
        let other = self.forge.kind() == ForgeKind::Other && plain(&self.forge);
        if !other || self.confirmed.is_some() || forge::token_header(self.ctx).is_none() {
            return None;
        }
        let fits = |web: &&String| {
            web.starts_with("https://") && !forge::maybe_of_another_host(self.ctx, &self.forge, web)
        };
        Some(Unconfirmed {
            servers: crate::ui::sanitize(&self.forge.servers()),
            web: self.web.as_ref().filter(fits).cloned(),
        })
    }

    pub fn unproven(&self) -> Option<String> {
        let Some(Way::Token { web, .. }) = &self.way else {
            return None;
        };
        let known = forge::confirmed_web(self.ctx, &self.forge);
        if known.is_some_and(|known| known.trim_end_matches('/') == web) {
            return None;
        }
        Some(format!(
            "{} does not list it, and this Mac has not confirmed that address for {}",
            crate::ui::sanitize(web),
            crate::ui::sanitize(&self.forge.servers())
        ))
    }

    pub fn why_closed(&self) -> String {
        let other = self.forge.kind() == ForgeKind::Other && plain(&self.forge);
        let bare = |web: &String| !web.starts_with("https://");
        let confirmed = self.confirmed.as_ref().filter(|web| bare(web));
        match confirmed.filter(|_| other && forge::token_header(self.ctx).is_some()) {
            Some(web) => format!(
                "heimr sends a token only over HTTPS, and the web address {} is plain HTTP",
                crate::ui::sanitize(web)
            ),
            None => NO_ACCESS.to_string(),
        }
    }

    fn place(self) -> Option<Place> {
        Some(Place::at(self.ctx, &self.forge, &self.web?))
    }

    fn glab_path(&self) -> String {
        format!(
            "projects/{}/deploy_keys",
            self.forge.path.replace('/', "%2F")
        )
    }

    fn call(&self, page: usize, delete: Option<u64>) -> Result<Output> {
        let id = delete.map(|id| id.to_string()).unwrap_or_default();
        let path = &self.forge.path;
        let sys = self.ctx.sys;
        match (&self.way, delete) {
            (None, _) => bail!("heimr has no access to the deploy keys of {path}"),
            (Some(Way::Gh), None) => sys.run_timeout(
                "gh",
                &[
                    "repo",
                    "deploy-key",
                    "list",
                    "--repo",
                    path,
                    "--json",
                    "id,title,key",
                ],
                30,
            ),
            (Some(Way::Gh), Some(_)) => sys.run_timeout(
                "gh",
                &["repo", "deploy-key", "delete", &id, "--repo", path],
                30,
            ),
            (Some(Way::Glab), None) => {
                let list = format!("{}?per_page={PER_PAGE}&page={page}", self.glab_path());
                sys.run_timeout("glab", &["api", "--hostname", &self.forge.host, &list], 30)
            }
            (Some(Way::Glab), Some(_)) => {
                let one = format!("{}/{id}", self.glab_path());
                let host = &self.forge.host;
                sys.run_timeout(
                    "glab",
                    &["api", "--hostname", host, "--method", "DELETE", &one],
                    30,
                )
            }
            (Some(Way::Token { web, config }), _) => {
                let keys = format!("{web}/api/v1/repos/{path}/keys");
                let (method, url) = match delete {
                    Some(_) => ("DELETE", format!("{keys}/{id}")),
                    None => ("GET", format!("{keys}?limit={PER_PAGE}&page={page}")),
                };
                sys.run_input(
                    "curl",
                    &["-gfsS", "--max-time", "20", "-K", "-", "-X", method, &url],
                    config.as_bytes(),
                )
            }
        }
    }

    fn page_of(&self, page: usize) -> Result<Vec<serde_json::Value>> {
        let answer = self.call(page, None).map_err(|e| match not_installed(&e) {
            true => anyhow!("{NO_ACCESS}"),
            false => NoAnswer(format!("{e:#}")).into(),
        })?;
        if !answer.ok() {
            let said = reason(&answer.stderr);
            if turned_down(&answer.stderr) {
                bail!("{said}");
            }
            if answer.stderr.contains("gh auth login") {
                bail!("{NO_ACCESS}");
            }
            return Err(NoAnswer(said).into());
        }
        match serde_json::from_slice(&answer.stdout) {
            Ok(serde_json::Value::Array(list)) => Ok(list),
            _ => bail!("the answer of the Git host is no list of keys"),
        }
    }

    pub fn find(&self, key: &Key) -> Result<Option<DeployKey>> {
        let one_page = matches!(self.way, Some(Way::Gh));
        let mut before = Vec::new();
        for page in 1..=PAGES {
            let list = self.page_of(page)?;
            let held = |v: &&serde_json::Value| {
                v["key"].as_str().and_then(|k| k.split_whitespace().nth(1)) == Some(&key.blob)
            };
            if let Some(found) = list.iter().find(held) {
                let Some(id) = found["id"].as_u64() else {
                    bail!("the Git host names no number for the key");
                };
                let title = found["title"].as_str().unwrap_or_default();
                return Ok(Some(DeployKey {
                    id,
                    title: crate::ui::foreign(title, TITLE),
                }));
            }
            if one_page || list.is_empty() || list == before {
                return Ok(None);
            }
            before = list;
        }
        bail!("the repository has more deploy keys than heimr looks through")
    }

    pub fn delete(&self, found: &DeployKey, key: &Key) -> Result<()> {
        let answer = self.call(1, Some(found.id))?;
        if !answer.ok() {
            bail!("{}", remote::first_line(&answer.stderr));
        }
        if self.find(key)?.is_some() {
            bail!("the Git host still lists the key");
        }
        Ok(())
    }
}
